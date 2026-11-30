//! What an idle pawn does on its own: take a marked block, walk to it and dig it.
//!
//! The job loop is plain data in, plain data out: [`step`] reads the marks, the grid and
//! the pawn's pose and answers with a [`JobAction`]; the caller applies the action with
//! the physics step and [`crate::pawn::Pawn::dig`], the same ones a possessed pawn uses.
//! No randomness is involved.

use std::f32::consts::{FRAC_PI_3, PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};

/// How much closer to a waypoint than ever before counts as progress, in metres.
const PROGRESS_EPSILON: f32 = 0.01;

/// A horizontal distance under this has no direction to steer toward, in metres.
const NO_DIRECTION: f32 = 1e-4;

/// How close, horizontally, the feet must come to a waypoint's centre to have arrived, in
/// metres.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without getting closer to the current waypoint before a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians a second: one full turn.
pub const TURN_RATE: f32 = TAU;

/// A pawn walks at full speed once the target is within this angle of where it faces, and
/// turns in place otherwise.
pub const WALK_CONE: f32 = FRAC_PI_3;

/// The marks one idle pawn tries to route to in one tick.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// The eye's height above the feet, in metres: the character capsule's centre.
pub const EYE_HEIGHT: f32 = 1.15;

/// Where a pawn stands and which way it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The point under the capsule, in world space.
    pub feet: Vec3,
    /// Facing in radians; 0 faces +Z and positive turns toward +X.
    pub yaw: f32,
}

/// One tick of walking for the physics step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// The turn to make this tick, in radians.
    pub yaw_delta: f32,
    /// The move along the facing, `0.0` to stand and `1.0` for full walking speed.
    pub forward: f32,
}

/// Watches a walk for lack of progress toward the current waypoint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StallGuard {
    closest: f32,
    ticks_without_progress: u32,
}

impl Default for StallGuard {
    fn default() -> Self {
        Self {
            closest: f32::INFINITY,
            ticks_without_progress: 0,
        }
    }
}

impl StallGuard {
    /// Records the distance to the waypoint this tick; `true` once [`STALL_TICKS`] ticks have
    /// passed without getting closer than before by [`PROGRESS_EPSILON`].
    fn stalled(&mut self, distance: f32) -> bool {
        if distance < self.closest - PROGRESS_EPSILON {
            self.closest = distance;
            self.ticks_without_progress = 0;
        } else {
            self.ticks_without_progress += 1;
        }
        self.ticks_without_progress >= STALL_TICKS
    }
}

/// What a pawn is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Looking for a mark to take.
    Idle {
        /// How many of the nearest-first candidates earlier ticks tried without finding a
        /// route; the next tick resumes after them, wrapping to the nearest once past the
        /// last. `0` after a job ends.
        tried: usize,
    },
    /// Walking to a claimed mark, then digging it.
    Mine {
        /// The marked block.
        mark: BlockPos,
        /// The cells to walk through, ending at the stand cell.
        route: Vec<BlockPos>,
        /// Which of `route` the pawn is heading for.
        next: usize,
        stall: StallGuard,
    },
}

impl Default for Job {
    fn default() -> Self {
        Self::Idle { tried: 0 }
    }
}

/// What the caller does for the pawn this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    /// Nothing: stay put.
    Wait,
    /// Walk toward `to`, a waypoint's centre at feet level.
    Walk { to: Vec3 },
    /// Dig `block`, aiming at `aim` on its exposed face.
    Dig { block: BlockPos, aim: Vec3 },
}

/// Advances `job` one tick and returns what the pawn does.
///
/// Idle: the marks are taken in order of distance from the pawn's feet cell (ties by key
/// order), skipping claimed marks and marks with no air next to them. The first that routes
/// to a stand cell is claimed under `id`, the tool is equipped and the job starts; at most
/// [`ROUTE_ATTEMPTS_PER_TICK`] marks are routed per tick, and the next tick resumes after the
/// ones already tried (`Job::Idle::tried`). A stand cell is a standable cell
/// within one column of the block in x and z with feet between one below and two above it.
///
/// Mine: when the mark is gone the job ends. Otherwise the pawn walks the waypoints, then
/// digs; the dig ends the job and releases the claim. A waypoint that stopped being
/// standable, or [`STALL_TICKS`] ticks without getting closer to the current one, releases
/// the claim and ends the job; the mark stays.
pub fn step(
    job: &mut Job,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if let Job::Idle { tried } = *job {
        *job = take_a_mark(tried, pawn, id, pose, marks, grid);
    }
    let Job::Mine {
        mark,
        route,
        next,
        stall,
    } = job
    else {
        return JobAction::Wait;
    };
    let mark = *mark;
    let action = mine_step(mark, route, next, stall, pose, marks, grid);
    if matches!(action, JobAction::Walk { .. }) {
        return action;
    }
    marks.release(mark.to_array());
    *job = Job::default();
    action
}

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

fn eye_of(pose: Pose) -> Vec3 {
    pose.feet + Vec3::Y * EYE_HEIGHT
}

/// Whether any face of `block` has air beyond it.
fn is_exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    FACES.iter().any(|dir| !grid.is_solid_at(block + *dir))
}

/// The horizontal (x, z) vector from `from` to `to`.
fn flat_gap(from: Vec3, to: Vec3) -> glam::Vec2 {
    glam::Vec2::new(to.x - from.x, to.z - from.z)
}

/// The centre of the face of `block` that has air beyond it and is nearest `eye`; `None`
/// when the block is buried.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    FACES
        .iter()
        .filter(|dir| !grid.is_solid_at(block + **dir))
        .map(|dir| block.as_vec3() + Vec3::splat(0.5) + dir.as_vec3() * 0.5)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

/// The centre of `cell` at feet level, where a waypoint in it sits.
fn waypoint_centre(cell: BlockPos) -> Vec3 {
    cell.as_vec3() + Vec3::new(0.5, 0.0, 0.5)
}

/// Whether a pawn standing in `cell` digs `block` from within reach: a standable cell within
/// one column of it with feet between one below and two above it, other than on top of the
/// block itself.
fn is_stand_cell(grid: &VoxelGrid, block: BlockPos, cell: BlockPos) -> bool {
    (cell.x - block.x).abs() <= 1
        && (cell.z - block.z).abs() <= 1
        && (block.y - 1..=block.y + 2).contains(&cell.y)
        && cell != block + BlockPos::Y
        && standable(grid, cell)
}

/// Claims the first mark, nearest first, that routes to a stand cell; idle again, remembering
/// how far down the candidates it got, when none does.
fn take_a_mark(
    tried: usize,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> Job {
    let here = feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|block| is_exposed(grid, *block))
        .collect();
    candidates.sort_by_key(|block| (*block - here).length_squared());

    let mut tried_now = tried;
    for &block in candidates.iter().skip(tried).take(ROUTE_ATTEMPTS_PER_TICK) {
        tried_now += 1;
        let found = route(
            grid,
            here,
            |cell| is_stand_cell(grid, block, cell),
            block,
            ROUTE_NODE_BUDGET,
        );
        if let Some(route) = found {
            let claimed = marks.claim(block.to_array(), id);
            debug_assert!(claimed, "an unclaimed mark can be claimed");
            pawn.select_slot(TOOL_SLOT);
            return Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
        }
    }
    Job::Idle {
        tried: if tried_now < candidates.len() {
            tried_now
        } else {
            0
        },
    }
}

/// One tick of a mine job: `Wait` or `Dig` end it, `Walk` goes on.
fn mine_step(
    mark: BlockPos,
    route: &[BlockPos],
    next: &mut usize,
    stall: &mut StallGuard,
    pose: Pose,
    marks: &MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if !marks.contains(mark.to_array()) {
        return JobAction::Wait;
    }
    let Some(aim) = nearest_exposed_face(grid, mark, eye_of(pose)) else {
        return JobAction::Wait;
    };
    if !route[*next..].iter().all(|cell| standable(grid, *cell)) {
        return JobAction::Wait;
    }
    let apart = |cell: BlockPos| flat_gap(pose.feet, waypoint_centre(cell)).length();
    while route
        .get(*next)
        .is_some_and(|cell| apart(*cell) <= ARRIVE_RADIUS)
    {
        *next += 1;
        *stall = StallGuard::default();
    }
    let Some(&cell) = route.get(*next) else {
        return JobAction::Dig { block: mark, aim };
    };
    if stall.stalled(apart(cell)) {
        return JobAction::Wait;
    }
    JobAction::Walk {
        to: waypoint_centre(cell),
    }
}

/// How to turn and walk from `pose` toward `to`: turn at [`TURN_RATE`] (clamped per tick),
/// walk at full speed once `to` is within [`WALK_CONE`] of the facing, else turn in place.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let flat = flat_gap(pose.feet, to);
    if flat.length() < NO_DIRECTION {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let wanted = flat.x.atan2(flat.y);
    let off = (wanted - pose.yaw + PI).rem_euclid(TAU) - PI;
    let per_tick = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: off.clamp(-per_tick, per_tick),
        forward: if off.abs() <= WALK_CONE { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const ID: PawnId = PawnId(7);

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// The centre of `cell` at feet level, where a waypoint in it sits.
    fn centre(cell: BlockPos) -> Vec3 {
        Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
    }

    /// Ground one block thick, so feet cells are at y = 1.
    fn ground() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().fill_region(at(-8, 0, -8), at(30, 0, 8), 0);
        grid
    }

    fn place(grid: &mut VoxelGrid, cell: BlockPos) {
        grid.mutator().place(cell, 0, None);
    }

    struct Rig {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
        job: Job,
        id: PawnId,
        pose: Pose,
    }

    impl Rig {
        /// A pawn standing at the centre of cell (0, 1, 0) of open ground, with `marked`
        /// blocks marked.
        fn with_marks(marked: &[[i32; 3]]) -> Self {
            let mut marks = MineMarks::default();
            let mut grid = ground();
            for pos in marked {
                marks.toggle(*pos);
                place(&mut grid, at(pos[0], pos[1], pos[2]));
            }
            Self {
                grid,
                marks,
                pawn: Pawn::default(),
                job: Job::default(),
                id: ID,
                pose: Pose {
                    feet: centre(at(0, 1, 0)),
                    yaw: 0.0,
                },
            }
        }

        fn tick(&mut self) -> JobAction {
            step(
                &mut self.job,
                &mut self.pawn,
                self.id,
                self.pose,
                &mut self.marks,
                &self.grid,
            )
        }

        fn is_idle(&self) -> bool {
            matches!(self.job, Job::Idle { .. })
        }

        fn claimed_by(&self, pos: [i32; 3]) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(marked, _)| *marked == pos)
                .and_then(|(_, mark)| mark.claimed_by)
        }

        /// Ticks, moving the pawn onto each waypoint it is sent to, until it digs.
        /// Returns the waypoints it walked to and the dig.
        fn walk_to_the_dig(&mut self) -> (Vec<Vec3>, JobAction) {
            let mut walked = Vec::new();
            for _ in 0..300 {
                match self.tick() {
                    JobAction::Walk { to } => {
                        walked.push(to);
                        self.pose.feet = to;
                    }
                    JobAction::Wait => {}
                    dig @ JobAction::Dig { .. } => return (walked, dig),
                }
            }
            panic!("the pawn never dug; it walked to {walked:?}");
        }
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut rig = Rig::with_marks(&[]);
        rig.pawn.select_slot(3);

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert_eq!(
            rig.pawn.selected_slot, 3,
            "nothing to dig, nothing equipped"
        );
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut rig = Rig::with_marks(&[[7, 1, 0]]);
        for neighbour in [
            at(6, 1, 0),
            at(8, 1, 0),
            at(7, 1, -1),
            at(7, 1, 1),
            at(7, 2, 0),
        ] {
            place(&mut rig.grid, neighbour);
        }

        let buried = rig.tick();

        assert_eq!(buried, JobAction::Wait);
        assert!(rig.is_idle());
        assert_eq!(rig.claimed_by([7, 1, 0]), None);

        rig.grid.mutator().remove(at(7, 2, 0));
        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(7, 1, 0)),
            "uncovering a face makes the mark takeable: {:?}",
            rig.job
        );
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut rig = Rig::with_marks(&[[12, 1, 0], [6, 1, 0], [20, 1, 0], [-12, 1, 0]]);
        rig.pawn.select_slot(3);
        assert_eq!(rig.pawn.equipped_tool, None, "setup: the tool is put away");

        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(6, 1, 0)),
            "{:?}",
            rig.job
        );
        assert_eq!(rig.claimed_by([6, 1, 0]), Some(ID));
        assert_eq!(rig.claimed_by([12, 1, 0]), None);
        assert_eq!(rig.claimed_by([20, 1, 0]), None);
        assert_eq!(
            rig.claimed_by([-12, 1, 0]),
            None,
            "first by key, not nearest"
        );
        assert_eq!(rig.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(rig.pawn.selected_slot, crate::pawn::TOOL_SLOT);
    }

    #[test]
    fn equally_distant_marks_are_taken_in_key_order() {
        let mut rig = Rig::with_marks(&[[6, 1, 0], [-6, 1, 0]]);

        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(-6, 1, 0)),
            "{:?}",
            rig.job
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut rig = Rig::with_marks(&[[6, 1, 0]]);
        rig.id = PawnId(2);
        rig.marks.claim([6, 1, 0], PawnId(1));

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert_eq!(rig.claimed_by([6, 1, 0]), Some(PawnId(1)));

        rig.marks.toggle([12, 1, 0]);
        place(&mut rig.grid, at(12, 1, 0));
        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(12, 1, 0)),
            "an unclaimed mark is still taken: {:?}",
            rig.job
        );
        assert_eq!(rig.claimed_by([12, 1, 0]), Some(PawnId(2)));
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut rig = Rig::with_marks(&[[6, 1, 0]]);
        place(&mut rig.grid, at(6, 1, 0));

        let (mut walked, dig) = rig.walk_to_the_dig();

        walked.retain(|to| *to != centre(at(0, 1, 0)));
        let expected: Vec<Vec3> = (1..=5).map(|x| centre(at(x, 1, 0))).collect();
        assert_eq!(walked, expected);
        assert!(
            matches!(dig, JobAction::Dig { block, .. } if block == at(6, 1, 0)),
            "{dig:?}"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut rig = Rig::with_marks(&[[6, 1, 0]]);
        place(&mut rig.grid, at(6, 1, 0));

        let (_, dig) = rig.walk_to_the_dig();

        let eye = centre(at(5, 1, 0)) + Vec3::Y * EYE_HEIGHT;
        assert_eq!(
            rig.pose.feet,
            centre(at(5, 1, 0)),
            "setup: dug from the cell beside it"
        );
        assert_eq!(
            dig,
            JobAction::Dig {
                block: at(6, 1, 0),
                aim: Vec3::new(6.0, 1.5, 0.5),
            },
            "the face toward the pawn, not the top, from an eye at {eye:?}"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            bx in 2i32..=20,
            bz in -4i32..=4,
            height in 1i32..=2,
        ) {
            let mut rig = Rig::with_marks(&[]);
            for y in 1..=height {
                place(&mut rig.grid, at(bx, y, bz));
            }
            let block = at(bx, height, bz);
            rig.marks.toggle(block.to_array());

            let (_, dig) = rig.walk_to_the_dig();

            let JobAction::Dig { block: dug, aim } = dig else {
                unreachable!("walk_to_the_dig returns a dig");
            };
            let cell = crate::routing::feet_cell(rig.pose.feet);
            let eye = rig.pose.feet + Vec3::Y * EYE_HEIGHT;
            prop_assert_eq!(dug, block);
            prop_assert!((cell.x - bx).abs() <= 1 && (cell.z - bz).abs() <= 1, "{cell} beside {block}");
            prop_assert!(cell.y >= block.y - 1 && cell.y <= block.y + 2, "{cell} beside {block}");
            prop_assert!(
                eye.distance(aim) <= crate::pawn::MINE_REACH,
                "aim {aim} is {} m from the eye",
                eye.distance(aim)
            );
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut rig = Rig::with_marks(&[[12, 1, 0]]);
        for _ in 0..3 {
            if let JobAction::Walk { to } = rig.tick() {
                rig.pose.feet = to;
            }
        }
        assert!(!rig.is_idle(), "setup: the pawn is on its way");

        rig.marks.toggle([12, 1, 0]);
        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert!(!rig.marks.contains([12, 1, 0]));
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut rig = Rig::with_marks(&[[12, 1, 0], [20, 1, 0]]);
        place(&mut rig.grid, at(12, 1, 0));
        for _ in 0..3 {
            if let JobAction::Walk { to } = rig.tick() {
                rig.pose.feet = to;
            }
        }
        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(12, 1, 0)),
            "setup: heading for the nearer mark"
        );

        rig.grid.mutator().remove(at(12, 1, 0));
        rig.marks.block_removed([12, 1, 0]);
        let released = rig.tick();
        rig.tick();

        assert_eq!(released, JobAction::Wait);
        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(20, 1, 0)),
            "free again, the pawn takes the next mark: {:?}",
            rig.job
        );
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut rig = Rig::with_marks(&[[6, 1, 0]]);
        let mut ticks = 0;

        let action = loop {
            ticks += 1;
            let action = rig.tick();
            if rig.is_idle() {
                break action;
            }
            assert!(
                ticks < STALL_TICKS + 10,
                "never gave up on a pawn that cannot move"
            );
        };

        assert!(
            ticks + 2 >= STALL_TICKS && ticks <= STALL_TICKS + 3,
            "gave up after {ticks} ticks"
        );
        assert_eq!(action, JobAction::Wait);
        assert!(rig.marks.contains([6, 1, 0]), "the mark stays");
        assert_eq!(rig.claimed_by([6, 1, 0]), None, "the claim is let go");
    }

    #[test]
    fn steady_progress_never_trips_the_stall_guard() {
        let mut rig = Rig::with_marks(&[[28, 1, 0]]);
        place(&mut rig.grid, at(28, 1, 0));
        let speed = 0.08;
        let mut ticks = 0;

        let dig = loop {
            ticks += 1;
            assert!(ticks < 1000, "never arrived");
            match rig.tick() {
                JobAction::Walk { to } => {
                    let toward = to - rig.pose.feet;
                    rig.pose.feet += toward.clamp_length_max(speed);
                }
                JobAction::Wait => {}
                dig @ JobAction::Dig { .. } => break dig,
            }
            assert!(
                !rig.is_idle(),
                "gave up after {ticks} ticks of steady walking"
            );
        };

        assert!(
            ticks > STALL_TICKS,
            "setup: the walk outlasts the stall limit"
        );
        assert!(matches!(dig, JobAction::Dig { block, .. } if block == at(28, 1, 0)));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut rig = Rig::with_marks(&[[12, 1, 0]]);
        let mut first = None;
        for _ in 0..5 {
            if let JobAction::Walk { to } = rig.tick() {
                first = Some(to);
                break;
            }
        }
        let first = first.expect("the pawn sets off within a few ticks");
        rig.pose.feet = first;
        assert!(
            matches!(rig.tick(), JobAction::Walk { .. }),
            "setup: still walking after the first waypoint"
        );
        assert!(!rig.is_idle(), "setup: the pawn is on its way");

        place(&mut rig.grid, at(4, 1, 0));
        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert!(rig.marks.contains([12, 1, 0]), "the mark stays");
        assert_eq!(rig.claimed_by([12, 1, 0]), None);
    }

    #[test]
    fn no_more_than_four_marks_are_tried_in_a_tick() {
        let floating = [[1, 4, 0], [2, 4, 0], [3, 4, 0], [4, 4, 0]];
        let mut rig = Rig::with_marks(&[[12, 1, 0]]);
        for pos in floating {
            rig.marks.toggle(pos);
            place(&mut rig.grid, at(pos[0], pos[1], pos[2]));
        }

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle(), "four unreachable marks use up the tick");
        assert_eq!(rig.claimed_by([12, 1, 0]), None);

        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(12, 1, 0)),
            "the next tick resumes after the four already tried: {:?}",
            rig.job
        );
    }

    #[test]
    fn the_pawn_arrives_within_the_radius_horizontally_whatever_the_height() {
        let mut rig = Rig::with_marks(&[[12, 1, 0]]);
        let mut first = None;
        for _ in 0..5 {
            if let JobAction::Walk { to } = rig.tick() {
                first = Some(to);
                break;
            }
        }
        let to = first.expect("the pawn sets off within a few ticks");

        rig.pose.feet = to - Vec3::X * 0.4;
        let outside = rig.tick();
        rig.pose.feet = to - Vec3::X * 0.3 + Vec3::Y * 0.4;
        let inside = rig.tick();

        const { assert!(ARRIVE_RADIUS > 0.3 && ARRIVE_RADIUS < 0.4) };
        assert_eq!(
            outside,
            JobAction::Walk { to },
            "0.4 m short has not arrived"
        );
        assert_eq!(
            inside,
            JobAction::Walk { to: to + Vec3::X },
            "0.3 m short, 0.4 m high, has arrived: on to the next waypoint"
        );
    }

    #[test]
    fn the_dig_ends_the_job_releases_the_claim_and_keeps_the_mark() {
        let mut rig = Rig::with_marks(&[[6, 1, 0]]);

        let (_, dig) = rig.walk_to_the_dig();

        assert!(matches!(dig, JobAction::Dig { .. }), "{dig:?}");
        assert!(rig.is_idle(), "{:?}", rig.job);
        assert_eq!(rig.claimed_by([6, 1, 0]), None);
        assert!(
            rig.marks.contains([6, 1, 0]),
            "the mark goes when the block does"
        );
    }

    #[test]
    fn the_fourth_nearest_mark_is_tried_in_the_first_tick() {
        let floating = [[1, 4, 0], [2, 4, 0], [3, 4, 0]];
        let mut rig = Rig::with_marks(&[[12, 1, 0]]);
        for pos in floating {
            rig.marks.toggle(pos);
            place(&mut rig.grid, at(pos[0], pos[1], pos[2]));
        }

        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(12, 1, 0)),
            "{:?}",
            rig.job
        );
        for pos in floating {
            assert_eq!(rig.claimed_by(pos), None, "{pos:?} cannot be reached");
        }
    }

    fn max_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    /// A pose at the origin facing `yaw`, and a target `distance` metres away along `bearing`.
    fn steer_toward(yaw: f32, bearing: f32) -> WalkStep {
        let pose = Pose {
            feet: Vec3::ZERO,
            yaw,
        };
        let to = Vec3::new(bearing.sin(), 0.0, bearing.cos()) * 5.0;
        steer(pose, to)
    }

    fn assert_near(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let right = steer_toward(0.0, std::f32::consts::FRAC_PI_2);
        let left = steer_toward(0.0, -std::f32::consts::FRAC_PI_2);
        let behind = steer_toward(0.0, std::f32::consts::PI);
        let nearly_there = steer_toward(0.0, 3.0_f32.to_radians());
        let across_the_seam = steer_toward(3.1, -3.1);

        assert_near(right.yaw_delta, max_turn(), "a target to the right");
        assert_near(left.yaw_delta, -max_turn(), "a target to the left");
        assert_near(behind.yaw_delta.abs(), max_turn(), "a target behind");
        assert_near(
            nearly_there.yaw_delta,
            3.0_f32.to_radians(),
            "a small turn is not rounded up",
        );
        assert_near(
            across_the_seam.yaw_delta,
            2.0 * std::f32::consts::PI - 6.2,
            "turns the short way past +-pi",
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let ahead = steer_toward(0.0, 0.0);
        let inside_the_cone = steer_toward(0.0, 50.0_f32.to_radians());
        let outside_the_cone = steer_toward(0.0, 70.0_f32.to_radians());
        let behind = steer_toward(0.0, std::f32::consts::PI);

        assert_near(ahead.forward, 1.0, "straight ahead");
        assert_near(ahead.yaw_delta, 0.0, "no turn when facing it");
        assert_near(inside_the_cone.forward, 1.0, "50 degrees off");
        assert_near(
            outside_the_cone.forward,
            0.0,
            "70 degrees off turns in place",
        );
        assert_near(behind.forward, 0.0, "directly behind");
    }

    #[test]
    fn steering_to_the_spot_under_the_feet_does_nothing() {
        let pose = Pose {
            feet: Vec3::new(2.5, 1.0, 2.5),
            yaw: 1.0,
        };

        let walk = steer(pose, Vec3::new(2.5, 1.0, 2.5));

        assert_eq!(
            walk,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            }
        );
    }

    #[test]
    fn steer_turns_the_short_way_across_the_seam_from_either_side() {
        use std::f32::consts::PI;

        let upward = steer_toward(PI - 0.05, -(PI - 0.05));
        let downward = steer_toward(-(PI - 0.05), PI - 0.05);

        assert_near(upward.yaw_delta, 0.1, "closing the gap upward");
        assert_near(downward.yaw_delta, -0.1, "closing the gap downward");
        assert_near(upward.forward, 1.0, "0.1 rad off is inside the cone");
        assert_near(downward.forward, 1.0, "0.1 rad off is inside the cone");
    }

    #[test]
    fn one_pawn_digs_a_queue_of_marks_without_being_reset() {
        let mut rig = Rig::with_marks(&[[6, 1, 0], [12, 1, 0]]);
        let (_, first) = rig.walk_to_the_dig();
        assert!(matches!(first, JobAction::Dig { block, .. } if block == at(6, 1, 0)));
        rig.grid.mutator().remove(at(6, 1, 0));
        rig.marks.block_removed([6, 1, 0]);

        rig.tick();

        assert!(
            matches!(rig.job, Job::Mine { mark, .. } if mark == at(12, 1, 0)),
            "{:?}",
            rig.job
        );
        assert_eq!(rig.claimed_by([12, 1, 0]), Some(ID));
        let (_, second) = rig.walk_to_the_dig();
        assert!(matches!(second, JobAction::Dig { block, .. } if block == at(12, 1, 0)));
        assert!(rig.is_idle());
    }
}
