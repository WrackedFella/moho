//! What a pawn does when nobody possesses it: take a marked block, walk to it and dig it.
//!
//! The job loop reads the marks, the grid and the pawn's pose and produces a walk step or a
//! dig; the caller applies them through the pawn's own actions (ADR-0021). Nothing here moves
//! a body or touches the grid.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::{Vec2, Vec3};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};

/// How much closer than its best a walk must get to count as progress, in metres.
const PROGRESS_STEP: f32 = 0.01;

/// A pawn walks only while the target is within this angle of straight ahead.
const FACING_LIMIT: f32 = std::f32::consts::FRAC_PI_3;

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint after which a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// The most route searches an idle pawn starts in one tick.
pub const MAX_ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Where a pawn is: the cell-space feet, the eye the dig starts from and the facing.
///
/// `yaw` is the simulation's: `0` faces `+Z` and a positive turn goes toward `+X`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub eye: Vec3,
    pub yaw: f32,
}

/// Counts the ticks a walk has made no progress toward its waypoint.
#[derive(Clone, Debug, PartialEq)]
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
    /// Notes the distance left to the waypoint this tick and returns how many ticks in a row
    /// have brought the pawn no closer than [`PROGRESS_STEP`] under its best.
    fn record(&mut self, distance: f32) -> u32 {
        if distance < self.closest - PROGRESS_STEP {
            self.closest = distance;
            self.ticks_without_progress = 0;
        } else {
            self.ticks_without_progress += 1;
        }
        self.ticks_without_progress
    }
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking `route` to dig the block at `mark`, now heading for `route[next]`.
    Mine {
        mark: [i32; 3],
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    /// Nothing: stay where it is.
    Wait,
    /// Walk toward `to`, the centre of the current waypoint's cell.
    Walk { to: Vec3 },
    /// Dig `block` by casting from the eye toward `aim`, the centre of its exposed face
    /// nearest the eye.
    Dig { block: BlockPos, aim: Vec3 },
}

/// The turn and walk one tick asks of the character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw this tick; positive turns toward `+X` from `+Z`.
    pub yaw_delta: f32,
    /// `1.0` to walk at full speed, `0.0` to turn on the spot.
    pub forward: f32,
}

/// Whether a pawn standing with its feet in `cell` can dig the block at `block` from there:
/// `cell` is standable, within one column of the block in x and z, with the feet from one
/// below to two above the block's cell. Every such cell is inside the mining reach.
pub fn is_stand_cell(grid: &VoxelGrid, block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell - block;
    offset.x.abs() <= 1
        && offset.z.abs() <= 1
        && (-1..=2).contains(&offset.y)
        && standable(grid, cell)
}

/// Runs one tick of `pawn`'s job: claims a mark when idle, follows the route when mining,
/// and releases the claim when a waypoint cannot be stood on or the walk has stalled. A
/// mark that is gone, or held by another pawn, ends the job with nothing to release.
pub fn step(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if pawn.job == Job::Idle && !claim_nearest(id, pawn, pose, marks, grid) {
        return JobAction::Wait;
    }
    let Job::Mine {
        mark,
        route,
        mut next,
        mut stall,
    } = std::mem::take(&mut pawn.job)
    else {
        return JobAction::Wait;
    };
    if marks.claimed_by(mark) != Some(id) {
        return JobAction::Wait;
    }
    if !has_exposed_face(grid, BlockPos::from_array(mark)) {
        marks.release(mark);
        return JobAction::Wait;
    }

    while route
        .get(next)
        .is_some_and(|&cell| horizontal_distance(pose.feet, cell_centre(cell)) <= ARRIVE_RADIUS)
    {
        next += 1;
        stall = StallGuard::default();
    }
    if let Some(&waypoint) = route.get(next) {
        let distance = horizontal_distance(pose.feet, cell_centre(waypoint));
        if !standable(grid, waypoint) || stall.record(distance) >= STALL_TICKS {
            marks.release(mark);
            return JobAction::Wait;
        }
        pawn.job = Job::Mine {
            mark,
            route,
            next,
            stall,
        };
        return JobAction::Walk {
            to: cell_centre(waypoint),
        };
    }

    let block = BlockPos::from_array(mark);
    let Some(aim) = nearest_exposed_face(grid, block, pose.eye) else {
        marks.release(mark);
        return JobAction::Wait;
    };
    pawn.job = Job::Mine {
        mark,
        route,
        next,
        stall,
    };
    JobAction::Dig { block, aim }
}

/// Starts the job on the nearest unclaimed mark that routes to a stand cell, trying at most
/// [`MAX_ROUTE_ATTEMPTS_PER_TICK`] marks. Marks that failed to route are skipped on the
/// following ticks until every candidate has been tried. `true` when a job was started.
fn claim_nearest(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> bool {
    let here = feet_cell(pose.feet);
    let mut candidates: Vec<[i32; 3]> = marks
        .unclaimed()
        .filter(|mark| !pawn.unroutable.contains(mark))
        .filter(|&mark| has_exposed_face(grid, BlockPos::from_array(mark)))
        .collect();
    if candidates.is_empty() {
        pawn.unroutable.clear();
        return false;
    }
    candidates.sort_by_key(|&mark| (BlockPos::from_array(mark) - here).length_squared());

    for mark in candidates.into_iter().take(MAX_ROUTE_ATTEMPTS_PER_TICK) {
        let block = BlockPos::from_array(mark);
        let found = route(
            grid,
            here,
            // Never the cell on top of the block: digging it would drop the pawn.
            |cell| cell != block + BlockPos::Y && is_stand_cell(grid, block, cell),
            block,
            ROUTE_NODE_BUDGET,
        );
        let Some(route) = found else {
            pawn.unroutable.push(mark);
            continue;
        };
        if !marks.claim(mark, id) {
            continue;
        }
        pawn.select_slot(TOOL_SLOT);
        pawn.unroutable.clear();
        pawn.job = Job::Mine {
            mark,
            route,
            next: 0,
            stall: StallGuard::default(),
        };
        return true;
    }
    false
}

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// A solid block with air against at least one face: one a pawn can dig.
fn has_exposed_face(grid: &VoxelGrid, block: BlockPos) -> bool {
    exposed_faces(grid, block).next().is_some()
}

/// The centres of the faces of the solid block at `block` that have air against them.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = Vec3> {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    let solid = grid.is_solid_at(block);
    FACES
        .into_iter()
        .filter(move |&face| solid && !grid.is_solid_at(block + face))
        .map(move |face| centre + face.as_vec3() * 0.5)
}

/// The centre of the face of `block` nearest `eye` that has air against it.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    exposed_faces(grid, block)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

/// The middle of `cell` at feet level.
fn cell_centre(cell: BlockPos) -> Vec3 {
    cell.as_vec3() + Vec3::new(0.5, 0.0, 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// The turn and walk that bring a pawn at `pose` toward `to`: turn at [`TURN_RATE`] (clamped
/// to one tick's worth), walk only once the target is within 60 degrees of straight ahead.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let offset = Vec2::new(to.x - pose.feet.x, to.z - pose.feet.z);
    if offset.length() < f32::EPSILON {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let bearing = offset.x.atan2(offset.y);
    let turn = (bearing - pose.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    let max_turn = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: turn.clamp(-max_turn, max_turn),
        forward: if turn.abs() <= FACING_LIMIT { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::selection::PAWN_HALF_EXTENTS;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const EYE_HEIGHT: f32 = PAWN_HALF_EXTENTS.y;
    const WALK_SPEED: f32 = 4.0;
    const ME: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// A one-block floor at `y = 0` over 16 by 16: pawns stand in the cells at `y = 1`, with
    /// their feet at `y = 1.0`.
    fn floor() -> Vec<BlockPos> {
        (0..16)
            .flat_map(|x| (0..16).map(move |z| cell(x, 0, z)))
            .collect()
    }

    fn pose(feet: Vec3) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    /// The feet of a pawn standing at the middle of `at`.
    fn standing_in(at: BlockPos) -> Vec3 {
        Vec3::new(at.x as f32 + 0.5, at.y as f32, at.z as f32 + 0.5)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    /// The floor, whatever else is built on it, the marks, and one pawn.
    struct Rig {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
    }

    impl Rig {
        fn new(built: &[BlockPos], marked: &[[i32; 3]]) -> Self {
            let mut grid = VoxelGrid::new(16);
            for &pos in floor().iter().chain(built) {
                grid.mutator().place(pos, 1, None);
            }
            let mut marks = MineMarks::default();
            for &pos in marked {
                marks.toggle(pos);
            }
            Self {
                grid,
                marks,
                pawn: Pawn::default(),
            }
        }

        fn step_as(&mut self, id: PawnId, at: Pose) -> JobAction {
            step(id, &mut self.pawn, at, &mut self.marks, &self.grid)
        }

        fn step_at(&mut self, feet: Vec3) -> JobAction {
            self.step_as(ME, pose(feet))
        }

        fn claimed_by(&self, mark: [i32; 3]) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(pos, _)| *pos == mark)
                .and_then(|(_, state)| state.claimed_by)
        }

        /// Starts the job of digging `mark` along `route` as if it had been claimed.
        fn mining(&mut self, mark: [i32; 3], route: Vec<BlockPos>) {
            assert!(self.marks.claim(mark, ME), "the mark is free to claim");
            self.pawn.job = Job::Mine {
                mark,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
        }
    }

    const NEAR: [i32; 3] = [6, 1, 1];
    const START: BlockPos = BlockPos::new(1, 1, 1);

    fn start_feet() -> Vec3 {
        standing_in(START)
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut rig = Rig::new(&[], &[]);

        let action = rig.step_at(start_feet());

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        // (6, 1, 6) under a plus of blocks and the floor: (5, 1, 5) is a reachable stand cell
        // for it, so only an exposed-face check keeps it unclaimed.
        let plus = [
            cell(6, 1, 6),
            cell(5, 1, 6),
            cell(7, 1, 6),
            cell(6, 1, 5),
            cell(6, 1, 7),
            cell(6, 2, 6),
        ];
        let buried = [6, 1, 6];
        let mut rig = Rig::new(&plus, &[buried]);

        let action = rig.step_at(standing_in(cell(1, 1, 6)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert_eq!(rig.claimed_by(buried), None);

        let on_the_side = [5, 1, 6];
        rig.marks.toggle(on_the_side);

        rig.step_at(standing_in(cell(1, 1, 6)));

        assert_eq!(
            rig.claimed_by(on_the_side),
            Some(ME),
            "the buried one was skipped"
        );
        assert_eq!(rig.claimed_by(buried), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let built = [cell(6, 1, 1), cell(12, 1, 1), cell(2, 4, 1)];
        let floating = [2, 4, 1];
        let far = [12, 1, 1];
        let mut rig = Rig::new(&built, &[floating, NEAR, far]);
        rig.pawn.select_slot(3);
        assert_eq!(rig.pawn.equipped_tool, None);

        rig.step_at(start_feet());

        assert_eq!(rig.claimed_by(NEAR), Some(ME));
        assert_eq!(rig.claimed_by(far), None, "one mark at a time");
        assert_eq!(rig.claimed_by(floating), None, "closer, but no way to it");
        assert_eq!(rig.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(rig.pawn.selected_slot, TOOL_SLOT);
        let Job::Mine { mark, route, .. } = &rig.pawn.job else {
            panic!("the pawn took a job: {:?}", rig.pawn.job);
        };
        assert_eq!(*mark, NEAR);
        assert_eq!(route.first(), Some(&START));
        assert_eq!(
            route.last(),
            Some(&cell(5, 1, 1)),
            "the nearest cell to dig from"
        );
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());
        let mut walked_to = Vec::new();

        for x in 1..=4 {
            let action = rig.step_at(standing_in(cell(x, 1, 1)));
            let JobAction::Walk { to } = action else {
                panic!("expected a walk from x = {x}, got {action:?}");
            };
            walked_to.push(to);
        }
        let at_the_stand_cell = rig.step_at(standing_in(cell(5, 1, 1)));

        for (to, x) in walked_to.iter().zip(2..=5) {
            let expected = standing_in(cell(x, 1, 1));
            assert!(
                near(to.x, expected.x) && near(to.z, expected.z),
                "heading for the centre of ({x}, 1, 1), got {to}"
            );
            assert!((1.0..=2.0).contains(&to.y), "at feet level: {to}");
        }
        let JobAction::Dig { block, .. } = at_the_stand_cell else {
            panic!("expected a dig, got {at_the_stand_cell:?}");
        };
        assert_eq!(block, cell(6, 1, 1));
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(6, 1, 1);
        let cases = [
            (
                "west of it",
                cell(5, 1, 1),
                vec![],
                Vec3::new(6.0, 1.5, 1.5),
            ),
            (
                "on top of it",
                cell(6, 2, 1),
                vec![],
                Vec3::new(6.5, 2.0, 1.5),
            ),
            (
                "south of it",
                cell(6, 1, 3),
                vec![],
                Vec3::new(6.5, 1.5, 2.0),
            ),
            (
                "south of it, behind a wall",
                cell(6, 1, 3),
                vec![cell(6, 1, 2)],
                Vec3::new(6.5, 2.0, 1.5),
            ),
        ];

        for (name, stand, extra, expected) in cases {
            let mut built = vec![block];
            built.extend(extra);
            let mut rig = Rig::new(&built, &[NEAR]);
            rig.mining(NEAR, vec![stand]);

            let action = rig.step_at(standing_in(stand));

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("{name}: expected a dig, got {action:?}");
            };
            assert_eq!(dug, block, "{name}");
            assert!(
                aim.distance(expected) < 1e-4,
                "{name}: aimed at {aim}, wanted {expected}"
            );
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (0..14i32, 1..4i32, 0..14i32),
            offset in (-3..=3i32, -3..=4i32, -3..=3i32),
            bumps in proptest::collection::vec((0..14i32, 1..=3i32, 0..14i32), 0..12),
        ) {
            let block = cell(block.0, block.1, block.2);
            let at = cell(block.x + offset.0, block.y + offset.1, block.z + offset.2);
            let mut rig = Rig::new(&[], &[]);
            for (x, y, z) in bumps {
                rig.grid.mutator().place(cell(x, y, z), 1, None);
            }
            rig.grid.mutator().place(block, 1, None);

            let stands = is_stand_cell(&rig.grid, block, at);

            let in_the_box = offset.0.abs() <= 1 && offset.2.abs() <= 1 && (-1..=2).contains(&offset.1);
            prop_assert_eq!(stands, in_the_box && crate::routing::standable(&rig.grid, at));
            if stands {
                let eye = standing_in(at) + Vec3::Y * EYE_HEIGHT;
                let centre = Vec3::new(block.x as f32 + 0.5, block.y as f32 + 0.5, block.z as f32 + 0.5);
                prop_assert!(
                    eye.distance(centre) <= MINE_REACH,
                    "{at} digs {block} from {} away", eye.distance(centre)
                );
            }
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        type MakeItGo = fn(&mut Rig);
        let gone: [(&str, MakeItGo); 2] = [
            ("cancelled by the player", |rig| {
                rig.marks.toggle(NEAR);
            }),
            ("dug by another pawn", |rig| {
                rig.grid.mutator().remove(cell(6, 1, 1));
                rig.marks.block_removed(NEAR);
            }),
        ];

        for (name, make_it_go) in gone {
            let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
            rig.step_at(start_feet());
            let walking = rig.step_at(standing_in(cell(2, 1, 1)));
            assert!(
                matches!(walking, JobAction::Walk { .. }),
                "{name}: {walking:?}"
            );

            make_it_go(&mut rig);
            let after = rig.step_at(standing_in(cell(3, 1, 1)));

            assert_eq!(after, JobAction::Wait, "{name}");
            assert_eq!(rig.pawn.job, Job::Idle, "{name}");
            assert!(!rig.marks.contains(NEAR), "{name}: the mark stays gone");
        }
    }

    #[test]
    fn at_most_the_route_attempt_cap_of_unreachable_marks_is_tried_per_tick() {
        let unreachable = [[1, 4, 1], [3, 4, 1], [2, 4, 0], [2, 4, 2], [0, 4, 1]];
        assert!(unreachable.len() > MAX_ROUTE_ATTEMPTS_PER_TICK);
        let mut built: Vec<BlockPos> = unreachable.iter().map(|&[x, y, z]| cell(x, y, z)).collect();
        built.push(cell(6, 1, 1));
        let mut marked = unreachable.to_vec();
        marked.push(NEAR);
        let mut rig = Rig::new(&built, &marked);

        let first = rig.step_at(start_feet());

        assert_eq!(first, JobAction::Wait, "the cap ends the first tick");
        assert_eq!(
            rig.claimed_by(NEAR),
            None,
            "the reachable mark is not reached yet"
        );
        assert_eq!(rig.pawn.job, Job::Idle);

        let mut claimed_after = None;
        for tick in 2..=4 {
            rig.step_at(start_feet());
            if rig.claimed_by(NEAR) == Some(ME) {
                claimed_after = Some(tick);
                break;
            }
        }

        assert!(
            claimed_after.is_some(),
            "later ticks reach the reachable mark"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let built = [cell(6, 1, 1), cell(12, 1, 1)];
        let other = [12, 1, 1];
        let mut rig = Rig::new(&built, &[NEAR]);
        assert!(rig.marks.claim(NEAR, PawnId(1)));

        let alone = rig.step_as(ME, pose(start_feet()));

        assert_eq!(alone, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert_eq!(
            rig.claimed_by(NEAR),
            Some(PawnId(1)),
            "the first claim stands"
        );

        rig.marks.toggle(other);
        rig.step_as(ME, pose(start_feet()));

        assert_eq!(
            rig.claimed_by(other),
            Some(ME),
            "the free mark is taken instead"
        );
        assert_eq!(rig.claimed_by(NEAR), Some(PawnId(1)));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());
        let mut held = 1;

        while matches!(rig.pawn.job, Job::Mine { .. }) && held < STALL_TICKS + 20 {
            rig.step_at(start_feet());
            held += 1;
        }

        assert_eq!(rig.pawn.job, Job::Idle, "released after {held} ticks");
        assert!(
            held.abs_diff(STALL_TICKS) <= 3,
            "released after {held} ticks, not about {STALL_TICKS}"
        );
        assert!(rig.marks.contains(NEAR), "the mark stays");
        assert_eq!(rig.claimed_by(NEAR), None, "but no pawn holds it");
    }

    #[test]
    fn a_walk_that_makes_progress_is_never_stalled() {
        let far = [14, 1, 1];
        let mut rig = Rig::new(&[cell(14, 1, 1)], &[far]);
        let mut feet = start_feet();
        let step_length = WALK_SPEED / TICK_HZ as f32;
        let mut ticks = 0;

        let dug = loop {
            ticks += 1;
            assert!(ticks < 400, "never arrived");
            match rig.step_at(feet) {
                JobAction::Walk { to } => {
                    let toward = Vec3::new(to.x - feet.x, 0.0, to.z - feet.z);
                    feet += toward.clamp_length_max(step_length);
                }
                JobAction::Dig { block, .. } => break block,
                JobAction::Wait => panic!("gave up after {ticks} ticks at {feet}"),
            }
        };

        assert_eq!(dug, cell(14, 1, 1));
        assert!(
            ticks > STALL_TICKS,
            "the walk outlasted the stall limit: {ticks} ticks"
        );
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());

        rig.grid.mutator().remove(cell(2, 0, 1));
        let after = rig.step_at(start_feet());

        assert_eq!(after, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert!(rig.marks.contains(NEAR), "the mark stays");
        assert_eq!(rig.claimed_by(NEAR), None);
    }

    /// One tick's turn at the full rate.
    const MAX_TURN: f32 = TURN_RATE / TICK_HZ as f32;

    fn facing(yaw: f32) -> Pose {
        Pose {
            feet: Vec3::ZERO,
            eye: Vec3::Y * EYE_HEIGHT,
            yaw,
        }
    }

    /// A point `distance` away on the bearing `angle`, `0` being `+Z` and positive toward `+X`.
    fn bearing(angle: f32, distance: f32) -> Vec3 {
        Vec3::new(angle.sin() * distance, 0.0, angle.cos() * distance)
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let nearly_ahead = 0.05;

        let right = steer(facing(0.0), bearing(quarter, 5.0));
        let left = steer(facing(0.0), bearing(-quarter, 5.0));
        let behind_right = steer(facing(0.0), bearing(170f32.to_radians(), 5.0));
        let wrapping = steer(facing(3.0), bearing(-3.0, 5.0));
        let small = steer(facing(0.0), bearing(nearly_ahead, 5.0));
        let small_from_a_heading = steer(facing(1.0), bearing(1.0 - nearly_ahead, 5.0));

        assert!(near(right.yaw_delta, MAX_TURN), "{right:?} vs {MAX_TURN}");
        assert!(near(left.yaw_delta, -MAX_TURN), "{left:?}");
        assert!(near(behind_right.yaw_delta, MAX_TURN), "{behind_right:?}");
        assert!(
            near(wrapping.yaw_delta, MAX_TURN),
            "the short way round from 3.0 to -3.0 is up through pi: {wrapping:?}"
        );
        assert!(
            near(small.yaw_delta, nearly_ahead),
            "turns exactly onto it: {small:?}"
        );
        assert!(
            near(small_from_a_heading.yaw_delta, -nearly_ahead),
            "{small_from_a_heading:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let sixty = 60f32.to_radians();

        let ahead = steer(facing(0.0), bearing(0.0, 5.0));
        let just_inside = steer(facing(0.0), bearing(sixty - 0.02, 5.0));
        let just_outside = steer(facing(0.0), bearing(sixty + 0.02, 5.0));
        let to_the_left = steer(facing(0.0), bearing(-(sixty + 0.02), 5.0));
        let behind = steer(facing(0.0), bearing(std::f32::consts::PI - 0.1, 5.0));

        assert!(near(ahead.forward, 1.0), "{ahead:?}");
        assert!(near(just_inside.forward, 1.0), "{just_inside:?}");
        assert!(near(just_outside.forward, 0.0), "{just_outside:?}");
        assert!(near(to_the_left.forward, 0.0), "{to_the_left:?}");
        assert!(near(behind.forward, 0.0), "{behind:?}");
    }

    #[test]
    fn a_pawn_on_top_of_its_marked_block_walks_to_another_stand_cell() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        let on_top = cell(6, 2, 1);

        let action = rig.step_at(standing_in(on_top));

        let JobAction::Walk { to } = action else {
            panic!("a pawn digging its own ground must walk off it first, got {action:?}");
        };
        let Job::Mine { route, .. } = &rig.pawn.job else {
            panic!("the pawn took the mark: {:?}", rig.pawn.job);
        };
        assert_ne!(
            route.last(),
            Some(&on_top),
            "the stand cell is not the block's top"
        );
        let start = standing_in(on_top);
        assert!(
            !(near(to.x, start.x) && near(to.z, start.z)),
            "walks to a different cell, not {to}"
        );
    }

    #[test]
    fn a_pawn_hanging_in_the_air_claims_nothing() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);

        let action = rig.step_at(standing_in(cell(1, 5, 1)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert_eq!(rig.claimed_by(NEAR), None);
        assert!(rig.marks.contains(NEAR));
    }

    #[test]
    fn a_cancelled_mark_that_is_marked_again_is_claimed_afresh() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());
        assert_eq!(rig.claimed_by(NEAR), Some(ME), "setup: the pawn holds it");

        rig.marks.toggle(NEAR);
        let after_cancel = rig.step_at(standing_in(cell(2, 1, 1)));
        rig.marks.toggle(NEAR);
        let unclaimed_again = rig.claimed_by(NEAR);
        rig.step_at(standing_in(cell(2, 1, 1)));

        assert_eq!(after_cancel, JobAction::Wait);
        assert_eq!(unclaimed_again, None, "the new mark starts free");
        assert_eq!(rig.claimed_by(NEAR), Some(ME), "and the idle pawn takes it");
        assert!(matches!(rig.pawn.job, Job::Mine { mark, .. } if mark == NEAR));
    }

    #[test]
    fn a_mark_buried_mid_walk_releases_the_pawn_and_keeps_the_mark() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());
        let walking = rig.step_at(standing_in(cell(2, 1, 1)));
        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");

        for around in [
            cell(5, 1, 1),
            cell(7, 1, 1),
            cell(6, 1, 0),
            cell(6, 1, 2),
            cell(6, 2, 1),
        ] {
            rig.grid.mutator().place(around, 1, None);
        }
        let after = rig.step_at(standing_in(cell(3, 1, 1)));

        assert_eq!(after, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert!(rig.marks.contains(NEAR), "the mark stays");
        assert_eq!(rig.claimed_by(NEAR), None, "but is free");
    }

    #[test]
    fn steer_takes_the_short_way_across_the_seam_in_both_directions() {
        let up_through_pi = steer(facing(3.0), bearing(-3.0, 5.0));
        let down_through_pi = steer(facing(-3.0), bearing(3.0, 5.0));
        let straight_behind = steer(facing(0.0), bearing(std::f32::consts::PI, 5.0));

        assert!(near(up_through_pi.yaw_delta, MAX_TURN), "{up_through_pi:?}");
        assert!(
            near(down_through_pi.yaw_delta, -MAX_TURN),
            "{down_through_pi:?}"
        );
        assert!(near(straight_behind.forward, 0.0), "{straight_behind:?}");
        assert!(
            near(straight_behind.yaw_delta.abs(), MAX_TURN),
            "{straight_behind:?}"
        );
    }

    #[test]
    fn a_mark_that_was_unreachable_is_claimed_once_the_way_is_opened() {
        let ring: Vec<BlockPos> = (3..=5)
            .flat_map(|x| (7..=9).map(move |z| (x, z)))
            .filter(|&(x, z)| (x, z) != (4, 8))
            .flat_map(|(x, z)| [cell(x, 1, z), cell(x, 2, z)])
            .collect();
        let enclosed = [4, 1, 8];
        let reachable = [12, 1, 1];
        let mut built = ring;
        built.extend([cell(4, 1, 8), cell(12, 1, 1)]);
        let mut rig = Rig::new(&built, &[enclosed, reachable]);

        rig.step_at(start_feet());
        assert_eq!(
            rig.claimed_by(reachable),
            Some(ME),
            "the reachable one is taken"
        );
        assert_eq!(rig.claimed_by(enclosed), None);
        rig.grid.mutator().remove(cell(12, 1, 1));
        rig.marks.block_removed(reachable);
        rig.pawn.job = Job::Idle;
        rig.step_at(start_feet());
        assert_eq!(rig.claimed_by(enclosed), None, "still walled in");

        rig.grid.mutator().remove(cell(3, 1, 8));
        rig.grid.mutator().remove(cell(3, 2, 8));
        let mut claimed_after = None;
        for tick in 1..=3 {
            rig.step_at(start_feet());
            if rig.claimed_by(enclosed) == Some(ME) {
                claimed_after = Some(tick);
                break;
            }
        }

        assert!(claimed_after.is_some(), "the opened mark is never taken");
    }

    #[test]
    fn a_stall_guard_counts_ticks_that_gain_less_than_the_progress_step() {
        let mut guard = StallGuard::default();

        let first = guard.record(1.0);
        let better = guard.record(0.5);
        let barely_closer = guard.record(0.5 - PROGRESS_STEP / 2.0);
        let exactly_a_step_closer = guard.record(0.5 - PROGRESS_STEP);
        let clearly_closer = guard.record(0.4);

        assert_eq!(first, 0, "the first distance is progress");
        assert_eq!(better, 0);
        assert_eq!(barely_closer, 1, "half a step is not progress");
        assert_eq!(
            exactly_a_step_closer, 2,
            "a whole step under the best is not yet progress"
        );
        assert_eq!(clearly_closer, 0, "progress resets the count");
    }

    #[test]
    fn the_nearer_of_two_marks_on_opposite_sides_is_claimed_first() {
        let near = [10, 1, 8];
        let far = [3, 1, 8];
        let mut rig = Rig::new(&[cell(10, 1, 8), cell(3, 1, 8)], &[far, near]);

        rig.step_at(standing_in(cell(8, 1, 8)));

        assert_eq!(rig.claimed_by(near), Some(ME));
        assert_eq!(rig.claimed_by(far), None);
    }

    #[test]
    fn steer_reads_the_target_relative_to_the_feet_on_each_axis() {
        let feet = Vec3::new(3.0, 1.0, -2.0);
        let at = Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        };
        let a_little_right = feet + Vec3::new(0.2, 0.0, 5.0);

        let step = steer(at, a_little_right);

        let bearing = 0.2_f32.atan2(5.0);
        assert!(near(step.yaw_delta, bearing), "{step:?} vs {bearing}");
        assert!(near(step.forward, 1.0), "{step:?}");
    }

    #[test]
    fn steer_stands_still_on_the_target_and_turns_toward_one_barely_off_it() {
        let turned = Pose {
            yaw: 1.0,
            ..facing(1.0)
        };

        let on_it = steer(turned, Vec3::ZERO);
        let barely_off = steer(facing(0.0), Vec3::new(f32::EPSILON, 0.0, 0.0));

        assert_eq!(
            on_it,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            }
        );
        assert!(near(barely_off.yaw_delta, MAX_TURN), "{barely_off:?}");
    }
}
