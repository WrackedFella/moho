//! What a pawn does on its own: take a marked block, walk to it over the ground, dig it.
//!
//! The functions here read sim state and answer with an action; applying the action (the
//! physics step, the mining) is the caller's, so a job uses the same actions a possessed
//! pawn does.

use std::f32::consts::{PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::{Vec2, Vec3};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};

/// How close, horizontally, the feet must be to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;
/// Ticks without progress toward a waypoint before the pawn gives up its mark.
pub const STALL_TICKS: u32 = 120;
/// The fastest a pawn turns, in radians per second: one full turn.
pub const TURN_RATE: f32 = TAU;

/// What a pawn is doing.
#[derive(Debug, Clone, Default)]
pub enum Job {
    #[default]
    Idle,
    /// Walking the `route` to a cell from which `mark` can be dug; `next` is the waypoint
    /// being walked to, and past the last one the pawn digs.
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// Counts the ticks a walk has made no progress.
#[derive(Debug, Clone, Default)]
pub struct StallGuard {
    /// Ticks since the pawn last got closer to its waypoint.
    still_ticks: u32,
    /// The closest the pawn has been to its waypoint.
    closest: Option<f32>,
}

impl StallGuard {
    /// Records the distance to the waypoint this tick; `true` once the pawn has made no
    /// progress for [`STALL_TICKS`].
    fn stalled_at(&mut self, distance: f32) -> bool {
        if self
            .closest
            .is_none_or(|closest| distance < closest - PROGRESS)
        {
            self.closest = Some(distance);
            self.still_ticks = 0;
        } else {
            self.still_ticks += 1;
        }
        self.still_ticks >= STALL_TICKS
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Least distance closer to a waypoint that counts as progress, in world units.
const PROGRESS: f32 = 1e-3;
/// Pawns hold off steering forward until the target is within this angle of straight ahead.
const WALK_ANGLE: f32 = std::f32::consts::FRAC_PI_3;
/// Route searches an idle pawn makes in one tick.
const ROUTE_ATTEMPTS: usize = 4;

/// Where a pawn stands and looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// The point on the ground under the pawn.
    pub feet: Vec3,
    /// The point mining starts from.
    pub eye: Vec3,
    /// Facing in radians; 0 faces +Z and positive turns toward +X.
    pub yaw: f32,
}

/// What the pawn should do this tick.
#[derive(Debug, Clone, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, the centre of a cell at the height of its floor.
    Walk {
        to: Vec3,
    },
    /// Dig `block`, aiming the mining ray at `aim` on its surface.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// One tick of turning and walking, in the units of the character command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkStep {
    /// Turn this tick, in radians; positive turns from +Z toward +X.
    pub yaw_delta: f32,
    /// Walk axis, 0 (stand) to 1 (full speed).
    pub forward: f32,
}

/// Advances the job of pawn `id` by one tick. An idle pawn takes the nearest marked block
/// it can route to (equipping its tool); a pawn with a mark walks to it and digs it; a
/// mark that is gone, a waypoint that stopped being standable or a stalled walk puts the
/// pawn back to idle with its claim released.
pub fn step(
    job: &mut Job,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if matches!(job, Job::Idle) {
        match take_nearest_mark(pawn, id, pose, marks, grid) {
            Some(started) => *job = started,
            None => return JobAction::Wait,
        }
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
    let block = *mark;
    if let Some(action) = work_on(block, route, next, stall, pose, marks, grid) {
        return action;
    }
    marks.release(block.to_array());
    *job = Job::Idle;
    JobAction::Wait
}

/// One tick of a pawn working `block`; `None` when the job is over without a dig: the mark
/// is gone, the walk is blocked or the walk has stalled.
fn work_on(
    block: BlockPos,
    route: &[BlockPos],
    next: &mut usize,
    stall: &mut StallGuard,
    pose: Pose,
    marks: &MineMarks,
    grid: &VoxelGrid,
) -> Option<JobAction> {
    if !marks.contains(block.to_array()) || !grid.is_solid_at(block) {
        return None;
    }
    while route.get(*next).is_some_and(|waypoint| {
        horizontal_distance(pose.feet, centre_of(*waypoint)) <= ARRIVE_RADIUS
    }) {
        *next += 1;
        stall.reset();
    }
    let Some(&waypoint) = route.get(*next) else {
        return dig_aim(block, pose, grid).map(|aim| JobAction::Dig { block, aim });
    };
    if !standable(grid, waypoint)
        || stall.stalled_at(horizontal_distance(pose.feet, centre_of(waypoint)))
    {
        return None;
    }
    Some(JobAction::Walk {
        to: centre_of(waypoint),
    })
}

/// The marked block nearest the pawn's feet that has an open face and a route to a cell it
/// can be dug from, claimed for `id`, with the pawn's tool in hand.
fn take_nearest_mark(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> Option<Job> {
    let from = feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .filter(|pos| !marks.tried_by(id).contains(pos))
        .map(BlockPos::from_array)
        .filter(|block| grid.is_solid_at(*block) && is_exposed(*block, grid))
        .collect();
    candidates.sort_by_key(|block| (*block - from).length_squared());
    let more_to_try = candidates.len() > ROUTE_ATTEMPTS;
    for block in candidates.into_iter().take(ROUTE_ATTEMPTS) {
        marks.note_tried(id, block.to_array());
        let Some(route) = route(
            grid,
            from,
            |cell| can_dig_from(block, cell),
            block,
            ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if marks.claim(block.to_array(), id) {
            marks.forget_tried(id);
            pawn.select_slot(TOOL_SLOT);
            return Some(Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            });
        }
    }
    // With marks left untried the next tick goes on past the ones tried; with none left it
    // starts over from the nearest.
    if !more_to_try {
        marks.forget_tried(id);
    }
    None
}

/// Whether a pawn standing in `cell` digs `block` from within the mining reach: within one
/// column in x and z, with the feet from one cell below to two above it. Never from the
/// block's own column: a pawn digging the ground under its feet would hang in the air.
fn can_dig_from(block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell - block;
    (offset.x != 0 || offset.z != 0)
        && offset.x.abs() <= 1
        && offset.z.abs() <= 1
        && (-1..=2).contains(&offset.y)
}

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// The directions of the faces of `block` that no solid block covers.
fn open_faces(block: BlockPos, grid: &VoxelGrid) -> impl Iterator<Item = BlockPos> + '_ {
    FACES
        .into_iter()
        .filter(move |face| !grid.is_solid_at(block + *face))
}

fn is_exposed(block: BlockPos, grid: &VoxelGrid) -> bool {
    open_faces(block, grid).next().is_some()
}

/// The centre of the open face of `block` nearest the eye.
fn dig_aim(block: BlockPos, pose: Pose, grid: &VoxelGrid) -> Option<Vec3> {
    let middle = block.as_vec3() + Vec3::splat(0.5);
    open_faces(block, grid)
        .map(|face| middle + face.as_vec3() * 0.5)
        .min_by(|a, b| {
            (*a - pose.eye)
                .length_squared()
                .total_cmp(&(*b - pose.eye).length_squared())
        })
}

/// The middle of `cell` across, at the height of its floor.
fn centre_of(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// The turn and walk that bring a pawn at `pose` toward `to`: a turn of at most
/// [`TURN_RATE`] over one simulation tick, and a walk only once the target is near ahead.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.feet.x, to.z - pose.feet.z);
    if dx.hypot(dz) < PROGRESS {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let off = (dx.atan2(dz) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let most = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: off.clamp(-most, most),
        forward: if off.abs() <= WALK_ANGLE { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use proptest::prelude::*;
    use std::f32::consts::{FRAC_PI_2, PI};
    use std::ops::RangeInclusive;

    const ID: PawnId = PawnId(0);
    const EYE_HEIGHT: f32 = 1.15;
    const ORE: u32 = 7;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn pose_at(feet: Vec3, yaw: f32) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw,
        }
    }

    fn standing_in(cell: BlockPos) -> Pose {
        pose_at(
            Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5),
            0.0,
        )
    }

    /// One layer of ground at `y = 0`, so the walkable cells are at `y = 1`.
    fn floor(xs: RangeInclusive<i32>, zs: RangeInclusive<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    /// A pawn, its job and the colony's marks standing in a world.
    struct Rig {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
        job: Job,
        pose: Pose,
    }

    /// What a pawn did from its first step to its dig.
    struct Dug {
        walks: Vec<Vec3>,
        block: BlockPos,
        aim: Vec3,
        eye: Vec3,
    }

    impl Rig {
        fn new(grid: VoxelGrid, standing: BlockPos) -> Self {
            Self {
                grid,
                marks: MineMarks::default(),
                pawn: Pawn::default(),
                job: Job::Idle,
                pose: standing_in(standing),
            }
        }

        fn flat(standing: BlockPos) -> Self {
            Self::new(floor(0..=15, 0..=15), standing)
        }

        fn mark(&mut self, block: BlockPos) {
            self.marks.toggle(block.to_array());
        }

        fn pillar(&mut self, block: BlockPos) {
            self.grid.mutator().place(block, 1, Some(ORE));
        }

        fn step(&mut self) -> JobAction {
            step(
                &mut self.job,
                &mut self.pawn,
                ID,
                self.pose,
                &mut self.marks,
                &self.grid,
            )
        }

        fn claimed_by(&self, block: BlockPos) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(pos, _)| *pos == block.to_array())
                .expect("the block is marked")
                .1
                .claimed_by
        }

        fn is_idle(&self) -> bool {
            matches!(self.job, Job::Idle)
        }

        fn mining(&self) -> Option<BlockPos> {
            match &self.job {
                Job::Mine { mark, .. } => Some(*mark),
                Job::Idle => None,
            }
        }

        /// Steps until the pawn digs, teleporting it to each waypoint it walks to.
        fn drive_to_dig(&mut self, limit: usize) -> Option<Dug> {
            let mut walks = Vec::new();
            for _ in 0..limit {
                match self.step() {
                    JobAction::Wait => {}
                    JobAction::Walk { to } => {
                        walks.push(to);
                        self.pose = pose_at(to, self.pose.yaw);
                    }
                    JobAction::Dig { block, aim } => {
                        return Some(Dug {
                            walks,
                            block,
                            aim,
                            eye: self.pose.eye,
                        });
                    }
                }
            }
            None
        }
    }

    /// A rig whose pawn stands at `standing` and has already claimed `block`, with the job
    /// at its dig.
    fn at_the_dig(block: BlockPos, standing: BlockPos) -> Rig {
        let mut rig = Rig::flat(standing);
        rig.pillar(block);
        rig.mark(block);
        assert!(rig.marks.claim(block.to_array(), ID));
        rig.job = Job::Mine {
            mark: block,
            route: Vec::new(),
            next: 0,
            stall: StallGuard::default(),
        };
        rig
    }

    fn assert_near(actual: Vec3, expected: Vec3) {
        assert!(
            (actual - expected).length() < 1e-3,
            "expected {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut rig = Rig::flat(cell(2, 1, 2));

        let action = rig.step();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
    }

    /// Two layers of ground (`y = 0` and `y = 1`), so the walkable cells are at `y = 2`.
    fn two_layer_floor() -> VoxelGrid {
        let mut grid = floor(0..=15, 0..=15);
        for x in 0..=15 {
            for z in 0..=15 {
                grid.mutator().place(cell(x, 1, z), 1, None);
            }
        }
        grid
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut rig = Rig::new(two_layer_floor(), cell(2, 2, 2));
        let buried = cell(5, 1, 5);
        rig.pillar(cell(5, 2, 5));
        rig.mark(buried);

        let action = rig.step();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert_eq!(rig.claimed_by(buried), None);
        assert!(
            crate::routing::standable(&rig.grid, cell(4, 2, 5)),
            "a stand cell beside the buried block is open, so only its cover rejects it"
        );
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = floor(0..=14, 0..=2);
        for x in 9..=11 {
            for z in 4..=6 {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        let mut rig = Rig::new(grid, cell(10, 1, 1));
        let (island, near, far) = (cell(10, 1, 4), cell(14, 1, 1), cell(3, 1, 1));
        for block in [island, near, far] {
            rig.pillar(block);
            rig.mark(block);
        }
        rig.pawn.select_slot(3);
        assert_eq!(rig.pawn.equipped_tool, None, "the setup puts the tool away");

        rig.step();

        assert_eq!(
            rig.mining(),
            Some(near),
            "the island is closer but cut off; the far mark sorts first by key but is farther"
        );
        assert_eq!(rig.claimed_by(near), Some(ID));
        assert_eq!(rig.claimed_by(island), None);
        assert_eq!(rig.claimed_by(far), None);
        assert_eq!(rig.pawn.equipped_tool, Some(crate::tools::STARTING_TOOL));
        assert_eq!(rig.pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let block = cell(8, 1, 2);
        rig.pillar(block);
        rig.mark(block);

        let dug = rig
            .drive_to_dig(60)
            .expect("the pawn reaches the block over open floor");

        let centres: Vec<Vec3> = (3..=7)
            .map(|x| Vec3::new(x as f32 + 0.5, 1.0, 2.5))
            .collect();
        assert_eq!(dug.walks, centres, "one walk per cell, nearest stand cell");
        assert_eq!(dug.block, block);
        assert_near(rig.pose.feet, Vec3::new(7.5, 1.0, 2.5));
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(8, 1, 2);
        let cases = [
            ("from the west", cell(7, 1, 2), Vec3::new(8.0, 1.5, 2.5)),
            ("from the east", cell(9, 1, 2), Vec3::new(9.0, 1.5, 2.5)),
            ("from on top", cell(8, 2, 2), Vec3::new(8.5, 2.0, 2.5)),
        ];
        let mut covered = at_the_dig(block, cell(7, 2, 2));
        for cover in [cell(7, 1, 2), cell(8, 2, 2), cell(8, 1, 3)] {
            covered.pillar(cover);
        }
        let covered_action = covered.step();
        let JobAction::Dig { aim, .. } = covered_action else {
            panic!("covered faces: expected a dig, got {covered_action:?}");
        };
        assert_near(aim, Vec3::new(8.5, 1.5, 2.0));

        for (name, standing, face_centre) in cases {
            let mut rig = at_the_dig(block, standing);

            let action = rig.step();

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("{name}: expected a dig, got {action:?}");
            };
            assert_eq!(dug, block, "{name}");
            assert_near(aim, face_centre);
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let block = cell(10, 1, 2);
        rig.pillar(block);
        rig.mark(block);
        rig.step();
        let walking = rig.step();
        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(rig.mining(), Some(block));

        rig.marks.toggle(block.to_array());
        let action = rig.step();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let (mine, theirs) = (cell(10, 1, 2), cell(12, 1, 12));
        for block in [mine, theirs] {
            rig.pillar(block);
            rig.mark(block);
        }
        assert!(rig.marks.claim(theirs.to_array(), PawnId(1)));
        rig.step();
        assert_eq!(rig.mining(), Some(mine));

        rig.grid.mutator().remove(mine);
        rig.marks.block_removed(mine.to_array());
        let action = rig.step();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert_eq!(
            rig.claimed_by(theirs),
            Some(PawnId(1)),
            "another pawn's claim is not ours to free"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let (taken, free) = (cell(6, 1, 2), cell(12, 1, 2));
        for block in [taken, free] {
            rig.pillar(block);
            rig.mark(block);
        }
        assert!(rig.marks.claim(taken.to_array(), PawnId(1)));

        rig.step();

        assert_eq!(
            rig.mining(),
            Some(free),
            "the nearer mark is another pawn's"
        );
        assert_eq!(rig.claimed_by(taken), Some(PawnId(1)));
        assert_eq!(rig.claimed_by(free), Some(ID));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let block = cell(10, 1, 2);
        rig.pillar(block);
        rig.mark(block);
        let window = STALL_TICKS as usize - 1..=STALL_TICKS as usize + 3;

        let gave_up_on_step = (1..=STALL_TICKS as usize + 20).find(|_| {
            rig.step();
            rig.is_idle()
        });

        let step = gave_up_on_step.expect("a pawn that never moves gives up");
        assert!(
            window.contains(&step),
            "gave up on step {step}, expected within {window:?}"
        );
        assert!(rig.marks.contains(block.to_array()), "the mark stays");
        assert_eq!(rig.claimed_by(block), None, "and is free again");
    }

    #[test]
    fn steady_progress_never_stalls_the_walk() {
        let mut rig = Rig::new(floor(0..=40, 0..=4), cell(1, 1, 2));
        let block = cell(38, 1, 2);
        rig.pillar(block);
        rig.mark(block);
        let crawl = 0.05;

        let mut dug = None;
        for tick in 0..2_000 {
            match rig.step() {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    let toward = Vec3::new(to.x - rig.pose.feet.x, 0.0, to.z - rig.pose.feet.z);
                    let moved = toward.clamp_length_max(crawl);
                    rig.pose = pose_at(
                        Vec3::new(rig.pose.feet.x + moved.x, to.y, rig.pose.feet.z + moved.z),
                        0.0,
                    );
                }
                JobAction::Dig { block, .. } => {
                    dug = Some((tick, block));
                    break;
                }
            }
            assert_eq!(rig.mining(), Some(block), "gave up at tick {tick}");
        }

        let (tick, dug_block) = dug.expect("a pawn making progress arrives");
        assert_eq!(dug_block, block);
        assert!(
            tick > STALL_TICKS as usize * 2,
            "the walk outlasts the stall limit, tick {tick}"
        );
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let block = cell(10, 1, 2);
        rig.pillar(block);
        rig.mark(block);
        let walking_to = (0..5)
            .find_map(|_| match rig.step() {
                JobAction::Walk { to } => Some(to),
                _ => None,
            })
            .expect("the pawn starts walking");

        let waypoint = cell(
            walking_to.x.floor() as i32,
            walking_to.y as i32,
            walking_to.z.floor() as i32,
        );
        rig.grid.mutator().remove(waypoint - cell(0, 1, 0));
        let action = rig.step();

        assert_eq!(action, JobAction::Wait);
        assert!(rig.is_idle());
        assert!(rig.marks.contains(block.to_array()), "the mark stays");
        assert_eq!(rig.claimed_by(block), None);
    }

    fn pose_facing(yaw: f32) -> Pose {
        pose_at(Vec3::new(10.5, 1.0, 10.5), yaw)
    }

    /// A point `distance` away from `pose`, `angle` radians from straight ahead toward +X.
    fn off_axis(pose: Pose, angle: f32, distance: f32) -> Vec3 {
        let heading = pose.yaw + angle;
        pose.feet + Vec3::new(heading.sin(), 0.0, heading.cos()) * distance
    }

    fn max_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let cases = [
            ("a quarter turn to the right", 0.3, FRAC_PI_2, max_turn()),
            ("a quarter turn to the left", 0.3, -FRAC_PI_2, -max_turn()),
            ("mostly behind, to the right", 0.0, 0.9 * PI, max_turn()),
            ("mostly behind, to the left", 0.0, -0.9 * PI, -max_turn()),
            ("from another heading", 1.0, 1.0 + FRAC_PI_2, max_turn()),
            ("across the wrap-around", 3.0, -3.0, max_turn()),
            ("a hair to the right", 0.0, 0.004, 0.004),
            ("a hair to the left", 0.0, -0.004, -0.004),
            ("dead ahead", 0.5, 0.5, 0.0),
        ];

        for (name, yaw, heading, expected) in cases {
            let pose = pose_facing(yaw);
            let to = pose.feet + Vec3::new(heading.sin(), 0.0, heading.cos()) * 5.0;

            let walk = steer(pose, to);

            assert!(
                (walk.yaw_delta - expected).abs() < 1e-4,
                "{name}: turned {} not {expected}",
                walk.yaw_delta
            );
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let pose = pose_facing(0.0);
        let cases = [
            ("dead ahead", 0.0, 1.0),
            ("20 degrees off", 20.0_f32.to_radians(), 1.0),
            ("45 degrees off", -45.0_f32.to_radians(), 1.0),
            ("80 degrees off", 80.0_f32.to_radians(), 0.0),
            ("120 degrees off", -120.0_f32.to_radians(), 0.0),
            ("behind", PI, 0.0),
        ];

        for (name, angle, forward) in cases {
            let walk = steer(pose, off_axis(pose, angle, 5.0));

            assert_eq!(walk.forward, forward, "{name}");
        }
    }

    #[test]
    fn a_pawn_standing_on_its_marked_block_steps_aside_before_digging() {
        let mut rig = Rig::flat(cell(5, 1, 5));
        let block = cell(5, 0, 5);
        rig.mark(block);

        let dug = rig
            .drive_to_dig(60)
            .expect("the pawn digs the block from beside it");

        assert_eq!(dug.block, block);
        assert!(!dug.walks.is_empty(), "the pawn walked off the block first");
        let stood = crate::routing::feet_cell(rig.pose.feet);
        assert!(
            stood.x != block.x || stood.z != block.z,
            "dug the floor it stands on, from {stood:?}"
        );
    }

    #[test]
    fn four_unreachable_marks_nearer_than_a_reachable_one_do_not_starve_it() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let floating = [cell(3, 6, 3), cell(4, 6, 3), cell(3, 6, 4), cell(4, 6, 4)];
        let reachable = cell(12, 1, 12);
        for block in floating {
            rig.pillar(block);
            rig.mark(block);
        }
        rig.pillar(reachable);
        rig.mark(reachable);

        let claimed_on = (1..=3).find(|_| {
            rig.step();
            rig.mining().is_some()
        });

        assert!(claimed_on.is_some(), "the reachable mark was never taken");
        assert_eq!(rig.mining(), Some(reachable));
        for block in floating {
            assert_eq!(rig.claimed_by(block), None);
        }
    }

    #[test]
    fn the_search_starts_over_from_the_nearest_mark_once_every_mark_was_tried() {
        let mut rig = Rig::flat(cell(2, 1, 2));
        let floating = cell(3, 6, 3);
        rig.pillar(floating);
        rig.mark(floating);
        for _ in 0..3 {
            assert_eq!(rig.step(), JobAction::Wait);
        }
        let late = cell(12, 1, 12);
        rig.pillar(late);
        rig.mark(late);

        let claimed_on = (1..=3).find(|_| {
            rig.step();
            rig.mining().is_some()
        });

        assert!(claimed_on.is_some(), "a mark added later is never tried");
        assert_eq!(rig.mining(), Some(late));
    }

    proptest! {
        #[test]
        fn no_stand_cell_is_directly_above_the_block(
            bx in 3..=13i32,
            bz in 3..=13i32,
            sx in -1..=1i32,
            sz in -1..=1i32,
        ) {
            let mut rig = Rig::flat(cell(bx + sx, 1, bz + sz));
            let block = cell(bx, 0, bz);
            rig.mark(block);

            let dug = rig.drive_to_dig(200).expect("the floor routes to any block on it");

            prop_assert_eq!(dug.block, block);
            let stood = crate::routing::feet_cell(rig.pose.feet);
            prop_assert!(stood.x != bx || stood.z != bz, "dug from above, at {stood:?}");
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            bx in 3..=13i32,
            bz in 3..=13i32,
            rise in -1..=2i32,
        ) {
            // The surface is at y = 2. A rise of -1 marks the bottom of a one-block pit,
            // 0 the surface block, 1 and 2 the top of a pillar on it.
            let mut rig = Rig::new(two_layer_floor(), cell(2, 2, 2));
            let block = cell(bx, if rise < 0 { 0 } else { 1 + rise }, bz);
            if rise < 0 {
                rig.grid.mutator().remove(cell(bx, 1, bz));
            }
            for y in 2..=1 + rise {
                rig.pillar(cell(bx, y, bz));
            }
            rig.mark(block);

            let dug = rig.drive_to_dig(200).expect("the floor routes to any block on it");

            prop_assert_eq!(dug.block, block);
            let centre = block.as_vec3() + Vec3::splat(0.5);
            prop_assert!((dug.eye - centre).length() <= MINE_REACH, "block out of reach");
            prop_assert!((dug.eye - dug.aim).length() <= MINE_REACH, "aim out of reach");
            let (low, high) = (block.as_vec3() - Vec3::splat(1e-3), block.as_vec3() + Vec3::splat(1.001));
            prop_assert!(
                dug.aim.cmpge(low).all() && dug.aim.cmple(high).all(),
                "aim {:?} is not on the block",
                dug.aim
            );
            let stood = crate::routing::feet_cell(rig.pose.feet);
            prop_assert!((stood.x - bx).abs() <= 1 && (stood.z - bz).abs() <= 1);
            prop_assert!((-1..=2).contains(&(stood.y - block.y)), "feet at {stood:?}");
        }
    }

    #[test]
    fn a_walk_creeping_in_by_exactly_the_progress_distance_stalls() {
        let mut guard = StallGuard::default();
        guard.stalled_at(1.0);

        let verdicts: Vec<bool> = (0..STALL_TICKS)
            .map(|_| guard.stalled_at(1.0 - PROGRESS))
            .collect();

        let last = verdicts.len() - 1;
        assert!(verdicts[..last].iter().all(|stalled| !stalled));
        assert!(verdicts[last], "no progress for the whole of STALL_TICKS");
    }

    #[test]
    fn a_walk_closing_in_every_tick_never_stalls() {
        let mut guard = StallGuard::default();

        for tick in 0..STALL_TICKS * 3 {
            let stalled = guard.stalled_at(100.0 - tick as f32 * 0.01);

            assert!(!stalled, "stalled at tick {tick} while closing in");
        }
    }

    #[test]
    fn a_pawn_standing_on_its_first_waypoint_walks_on_to_the_next() {
        let mut rig = at_the_dig(cell(6, 1, 2), cell(2, 1, 2));
        rig.job = Job::Mine {
            mark: cell(6, 1, 2),
            route: vec![cell(2, 1, 2), cell(5, 1, 2)],
            next: 0,
            stall: StallGuard::default(),
        };

        let action = rig.step();

        assert_eq!(
            action,
            JobAction::Walk {
                to: centre_of(cell(5, 1, 2))
            }
        );
    }

    #[test]
    fn a_search_that_tried_every_mark_in_one_tick_starts_over_the_next() {
        let mut rig = Rig::flat(cell(2, 10, 2));
        let floating = [cell(3, 6, 3), cell(4, 6, 3), cell(3, 6, 4), cell(4, 6, 4)];
        for block in floating {
            rig.pillar(block);
            rig.mark(block);
        }

        let action = rig.step();

        assert_eq!(action, JobAction::Wait);
        assert!(
            rig.marks.tried_by(ID).is_empty(),
            "all four marks were tried, so the next search starts from the nearest"
        );
    }

    #[test]
    fn a_search_leaves_the_marks_it_had_no_time_for_untried() {
        let mut rig = Rig::flat(cell(2, 10, 2));
        let floating = [
            cell(3, 6, 3),
            cell(4, 6, 3),
            cell(3, 6, 4),
            cell(4, 6, 4),
            cell(5, 6, 5),
        ];
        for block in floating {
            rig.pillar(block);
            rig.mark(block);
        }

        rig.step();

        assert_eq!(rig.marks.tried_by(ID).len(), 4);
    }

    #[test]
    fn the_dig_aims_at_the_face_toward_the_eye_from_every_side() {
        let mut grid = VoxelGrid::new(16);
        let block = cell(4, 4, 4);
        grid.mutator().place(block, 1, None);
        let middle = block.as_vec3() + Vec3::splat(0.5);
        let eyes = FACES
            .iter()
            .map(|face| (middle + face.as_vec3() * 6.0, *face))
            .chain([
                (middle + Vec3::new(3.0, 5.0, -2.0), BlockPos::Y),
                (middle + Vec3::new(-5.0, 2.0, 1.0), BlockPos::NEG_X),
                (middle + Vec3::new(1.0, -2.0, -6.0), BlockPos::NEG_Z),
                (middle + Vec3::new(2.0, 1.0, 7.0), BlockPos::Z),
            ]);

        for (eye, face) in eyes {
            let pose = Pose {
                feet: eye - Vec3::Y * EYE_HEIGHT,
                eye,
                yaw: 0.0,
            };

            let aim = dig_aim(block, pose, &grid).expect("every face is open");

            assert_near(aim, middle + face.as_vec3() * 0.5);
        }
    }

    #[test]
    fn steer_stands_still_inside_the_progress_distance_and_steers_at_its_edge() {
        let pose = pose_at(Vec3::ZERO, 0.0);
        let still = WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };

        let on_it = steer(pose, Vec3::ZERO);
        let beside = steer(pose, Vec3::new(PROGRESS * 0.1, 0.0, 0.0));
        let at_the_edge = steer(pose, Vec3::new(0.0, 0.0, PROGRESS));

        assert_eq!(on_it, still);
        assert_eq!(beside, still);
        assert_eq!(
            at_the_edge.forward, 1.0,
            "a target ahead at the edge is walked to"
        );
    }
}
