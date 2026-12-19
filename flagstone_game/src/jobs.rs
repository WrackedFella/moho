//! What an idle pawn does on its own: take a marked block, walk to it and dig it.

use std::f32::consts::{FRAC_PI_3, PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};

/// Most marks an idle pawn searches a route for in one tick.
const CLAIM_ATTEMPTS: usize = 4;
/// Closer than this to a waypoint a pawn counts as having made no progress toward it.
const PROGRESS: f32 = 1e-4;
/// How far off its heading a pawn may be and still walk rather than turn in place.
const FACING_LIMIT: f32 = FRAC_PI_3;

/// How close, horizontally, the feet must be to a waypoint's centre for it to count as reached.
pub const ARRIVE_RADIUS: f32 = 0.35;
/// Ticks without progress toward a waypoint before the pawn gives its claim up.
pub const STALL_TICKS: u32 = 120;
/// The fastest a pawn turns, in radians per second: one full turn.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// Where a pawn stands and looks, as the physics character reports it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The point between the pawn's feet.
    pub feet: Vec3,
    /// The eye, where a dig starts.
    pub eye: Vec3,
    /// Facing in radians; 0 faces +Z and positive turns toward +X.
    pub yaw: f32,
}

/// One tick of walking: the turn to make and how much of full speed to walk at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    pub yaw_delta: f32,
    pub forward: f32,
}

/// What a pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, a point on the ground at a waypoint's centre.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming at `aim`, a point on its surface.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// Counts ticks without progress toward the current waypoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StallGuard {
    ticks: u32,
    nearest: Option<f32>,
}

impl StallGuard {
    /// Records a tick spent `distance` from the waypoint; true once `STALL_TICKS` ticks in a
    /// row brought the pawn no closer.
    fn stalled(&mut self, distance: f32) -> bool {
        if self
            .nearest
            .is_none_or(|nearest| distance < nearest - PROGRESS)
        {
            self.nearest = Some(distance);
            self.ticks = 0;
        } else {
            self.ticks += 1;
        }
        self.ticks >= STALL_TICKS
    }
}

/// A pawn's current task.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// Advances `job` one tick for the pawn `id` standing at `pose` and says what to do.
///
/// An idle pawn claims the nearest reachable unclaimed mark and equips its tool; a mining pawn
/// follows its route and digs from a cell it can reach the block from. A mark that is gone, a
/// waypoint that is no longer standable or a walk that makes no progress release the claim and
/// leave the pawn idle.
pub fn step(
    job: &mut Job,
    pawn: &mut Pawn,
    id: PawnId,
    pose: &Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if matches!(job, Job::Idle) {
        *job = claim_nearest(pawn, id, pose, marks, grid).unwrap_or(Job::Idle);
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

    let still_there = marks.contains(mark.to_array()) && grid.is_solid_at(mark);
    let action = if still_there {
        follow(mark, route, next, stall, pose, grid)
    } else {
        None
    };
    action.unwrap_or_else(|| {
        marks.release(mark.to_array());
        *job = Job::Idle;
        JobAction::Wait
    })
}

/// Where a pawn walks: the centre of the cell's floor.
fn floor_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

/// Whether a pawn standing in `cell` digs `block` from within [`MINE_REACH`]: within one column
/// of it, with its feet from one below to two above it.
fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell - block;
    offset.x.abs() <= 1 && offset.z.abs() <= 1 && (-1..=2).contains(&offset.y)
}

/// The faces of `block` that border air, as `(centre)` points.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = Vec3> + '_ {
    const DIRECTIONS: [BlockPos; 6] = [
        BlockPos::X,
        BlockPos::NEG_X,
        BlockPos::Y,
        BlockPos::NEG_Y,
        BlockPos::Z,
        BlockPos::NEG_Z,
    ];
    DIRECTIONS
        .into_iter()
        .filter(move |&direction| !grid.is_solid_at(block + direction))
        .map(move |direction| block.as_vec3() + Vec3::splat(0.5) + direction.as_vec3() * 0.5)
}

/// Takes the nearest unclaimed mark with an exposed face that a route reaches, and equips the
/// tool for it. Tries at most [`CLAIM_ATTEMPTS`] marks a tick.
fn claim_nearest(
    pawn: &mut Pawn,
    id: PawnId,
    pose: &Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> Option<Job> {
    let from = feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|&block| exposed_faces(grid, block).next().is_some())
        .collect();
    candidates.sort_by_key(|&block| (block - from).length_squared());

    for block in candidates.into_iter().take(CLAIM_ATTEMPTS) {
        let Some(route) = route(
            grid,
            from,
            |cell| is_stand_cell(block, cell),
            block,
            ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if marks.claim(block.to_array(), id) {
            pawn.select_slot(TOOL_SLOT);
            return Some(Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            });
        }
    }
    None
}

/// One tick of a claimed mark: the walk to its stand cell and then the dig. `None` when the
/// job cannot go on and the claim is to be given up.
fn follow(
    mark: BlockPos,
    route: &[BlockPos],
    next: &mut usize,
    stall: &mut StallGuard,
    pose: &Pose,
    grid: &VoxelGrid,
) -> Option<JobAction> {
    while let Some(&waypoint) = route.get(*next) {
        let gap = (floor_centre(waypoint) - pose.feet).with_y(0.0).length();
        if gap > ARRIVE_RADIUS {
            break;
        }
        *next += 1;
        *stall = StallGuard::default();
    }
    let Some(&waypoint) = route.get(*next) else {
        let aim = exposed_faces(grid, mark).min_by(|a, b| {
            a.distance_squared(pose.eye)
                .total_cmp(&b.distance_squared(pose.eye))
        })?;
        return Some(JobAction::Dig { block: mark, aim });
    };
    if !standable(grid, waypoint) {
        return None;
    }
    let target = floor_centre(waypoint);
    if stall.stalled((target - pose.feet).with_y(0.0).length()) {
        return None;
    }
    Some(JobAction::Walk { to: target })
}

/// The turn and walk that bring a pawn at `pose` toward `to`, for one tick: at most
/// [`TURN_RATE`] of turning, walking at full speed once within 60 degrees of facing `to`.
pub fn steer(pose: &Pose, to: Vec3) -> WalkStep {
    let heading = to - pose.feet;
    if heading.x.hypot(heading.z) < f32::EPSILON {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let gap = (heading.x.atan2(heading.z) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let per_tick = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: gap.clamp(-per_tick, per_tick),
        forward: if gap.abs() <= FACING_LIMIT { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::MINE_REACH;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const ME: PawnId = PawnId(0);
    const GROUND: i32 = 0;
    const FEET: i32 = 1;
    const EYE_HEIGHT: f32 = 1.15;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn flat(xs: std::ops::RangeInclusive<i32>, zs: std::ops::RangeInclusive<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                grid.mutator().place(cell(x, GROUND, z), 1, None);
            }
        }
        grid
    }

    fn open_ground() -> VoxelGrid {
        flat(-2..=12, -2..=12)
    }

    fn place(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 1, None);
    }

    /// The centre of `cell`'s floor, where a pawn standing in it has its feet.
    fn floor_centre(cell: BlockPos) -> Vec3 {
        Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
    }

    fn pose_at(feet: Vec3) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    fn turn_per_tick() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    /// One pawn, its marks and the world it works in.
    struct Rig {
        job: Job,
        pawn: Pawn,
        marks: MineMarks,
        grid: VoxelGrid,
        pose: Pose,
    }

    impl Rig {
        fn new(grid: VoxelGrid, marked: &[[i32; 3]], standing_in: BlockPos) -> Self {
            let mut marks = MineMarks::default();
            for pos in marked {
                marks.toggle(*pos);
            }
            Self {
                job: Job::Idle,
                pawn: Pawn::default(),
                marks,
                grid,
                pose: pose_at(floor_centre(standing_in)),
            }
        }

        fn tick(&mut self) -> JobAction {
            step(
                &mut self.job,
                &mut self.pawn,
                ME,
                &self.pose,
                &mut self.marks,
                &self.grid,
            )
        }

        fn stand_at(&mut self, feet: Vec3) {
            self.pose = pose_at(feet);
        }

        fn claimed_by(&self, pos: [i32; 3]) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(marked, _)| *marked == pos)
                .and_then(|(_, mark)| mark.claimed_by)
        }

        fn is_mining(&self) -> bool {
            matches!(self.job, Job::Mine { .. })
        }

        /// Walks the pawn to each waypoint the job asks for, until it digs or `ticks` pass.
        fn work(&mut self, ticks: usize) -> (Vec<Vec3>, Option<(BlockPos, Vec3)>) {
            let mut walked: Vec<Vec3> = Vec::new();
            for _ in 0..ticks {
                match self.tick() {
                    JobAction::Wait => {}
                    JobAction::Walk { to } => {
                        if walked.last() != Some(&to) {
                            walked.push(to);
                        }
                        self.stand_at(to);
                    }
                    JobAction::Dig { block, aim } => return (walked, Some((block, aim))),
                }
            }
            (walked, None)
        }
    }

    /// A job already at its stand cell, about to dig `mark`, with the eye at `eye`.
    fn digging(grid: VoxelGrid, mark: BlockPos, eye: Vec3) -> Rig {
        let mut rig = Rig::new(grid, &[mark.to_array()], cell(0, FEET, 0));
        rig.job = Job::Mine {
            mark,
            route: Vec::new(),
            next: 0,
            stall: StallGuard::default(),
        };
        rig.pose.eye = eye;
        rig
    }

    fn assert_near(actual: Vec3, expected: Vec3, what: &str) {
        assert!(
            actual.distance(expected) < 1e-4,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut rig = Rig::new(open_ground(), &[], cell(0, FEET, 0));
        rig.pawn.select_slot(3);

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(rig.job, Job::Idle));
        assert_eq!(rig.pawn.equipped_tool, None, "nothing to dig, no tool out");
    }

    /// Open ground with the ground block at (3, 0, 0) walled in on all six sides, though (2, 1, 0)
    /// next to it is a cell a pawn could stand in.
    fn buried_ground_block() -> (VoxelGrid, [i32; 3]) {
        let mut grid = open_ground();
        place(&mut grid, 3, GROUND - 1, 0);
        place(&mut grid, 3, FEET, 0);
        (grid, [3, GROUND, 0])
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let (grid, buried) = buried_ground_block();
        let mut rig = Rig::new(grid, &[buried], cell(0, FEET, 0));

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(rig.job, Job::Idle));
        assert_eq!(rig.claimed_by(buried), None);
        assert!(rig.marks.contains(buried), "the mark stays for later");
    }

    #[test]
    fn a_buried_mark_does_not_hide_an_exposed_one_behind_it() {
        let (mut grid, buried) = buried_ground_block();
        let exposed = [9, FEET, 0];
        place(&mut grid, 9, FEET, 0);
        let mut rig = Rig::new(grid, &[buried, exposed], cell(0, FEET, 0));

        rig.tick();

        assert_eq!(rig.claimed_by(exposed), Some(ME));
        assert_eq!(rig.claimed_by(buried), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = open_ground();
        place(&mut grid, 4, FEET, 0);
        place(&mut grid, 9, FEET, 0);
        let near = [4, FEET, 0];
        let far = [9, FEET, 0];
        let mut rig = Rig::new(grid, &[far, near], cell(0, FEET, 0));
        rig.pawn.select_slot(3);

        rig.tick();

        assert!(
            matches!(&rig.job, Job::Mine { mark, .. } if *mark == cell(4, FEET, 0)),
            "{:?}",
            rig.job
        );
        assert_eq!(rig.claimed_by(near), Some(ME));
        assert_eq!(rig.claimed_by(far), None, "one block at a time");
        assert_eq!(rig.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(rig.pawn.selected_slot, crate::pawn::TOOL_SLOT);
    }

    #[test]
    fn an_unreachable_nearest_mark_is_skipped_for_a_reachable_one() {
        let mut grid = flat(0..=9, 0..=0);
        place(&mut grid, 5, FEET, 0);
        place(&mut grid, 5, FEET + 1, 0);
        place(&mut grid, 7, FEET, 0);
        place(&mut grid, 0, FEET, 0);
        let behind_the_wall = [7, FEET, 0];
        let reachable = [0, FEET, 0];
        let mut rig = Rig::new(grid, &[behind_the_wall, reachable], cell(4, FEET, 0));

        rig.tick();

        assert_eq!(rig.claimed_by(reachable), Some(ME));
        assert_eq!(rig.claimed_by(behind_the_wall), None);
    }

    #[test]
    fn a_mark_no_route_reaches_is_not_claimed() {
        let mut grid = flat(0..=9, 0..=0);
        place(&mut grid, 5, FEET, 0);
        place(&mut grid, 5, FEET + 1, 0);
        place(&mut grid, 7, FEET, 0);
        let behind_the_wall = [7, FEET, 0];
        let mut rig = Rig::new(grid, &[behind_the_wall], cell(4, FEET, 0));

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(rig.job, Job::Idle));
        assert_eq!(rig.claimed_by(behind_the_wall), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = open_ground();
        place(&mut grid, 4, FEET, 0);
        let mut rig = Rig::new(grid, &[[4, FEET, 0]], cell(0, FEET, 0));

        let (walked, dug) = rig.work(30);

        let waypoints: Vec<Vec3> = (1..=3).map(|x| floor_centre(cell(x, FEET, 0))).collect();
        assert_eq!(walked, waypoints);
        let (block, _) = dug.expect("the pawn digs once it has walked the route");
        assert_eq!(block, cell(4, FEET, 0));
        assert_eq!(
            crate::routing::feet_cell(rig.pose.feet),
            cell(3, FEET, 0),
            "from the nearest stand cell"
        );
    }

    #[test]
    fn a_waypoint_counts_as_reached_within_the_arrive_radius() {
        let first = floor_centre(cell(1, FEET, 0));
        let second = floor_centre(cell(2, FEET, 0));
        let cases = [
            (ARRIVE_RADIUS - 0.05, 0.0, second, "just inside"),
            (ARRIVE_RADIUS + 0.05, 0.0, first, "just outside"),
            (0.3, 0.5, second, "inside horizontally, half a metre higher"),
        ];

        for (distance, higher, expected, name) in cases {
            let mut rig = Rig::new(block_world(), &[[4, FEET, 0]], cell(0, FEET, 0));
            rig.tick();
            rig.stand_at(first - Vec3::X * distance + Vec3::Y * higher);

            let action = rig.tick();

            assert_eq!(action, JobAction::Walk { to: expected }, "{name}");
        }
    }

    /// Open ground with one block standing at (4, 1, 0).
    fn block_world() -> VoxelGrid {
        let mut grid = open_ground();
        place(&mut grid, 4, FEET, 0);
        grid
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(4, FEET, 0);
        let mut grid_with_a_wall = block_world();
        place(&mut grid_with_a_wall, 3, FEET, 0);
        let cases = [
            (
                block_world(),
                Vec3::new(3.5, 2.15, 0.5),
                Vec3::new(4.0, 1.5, 0.5),
                "from the west",
            ),
            (
                block_world(),
                Vec3::new(4.5, 5.0, 0.5),
                Vec3::new(4.5, 2.0, 0.5),
                "from above",
            ),
            (
                block_world(),
                Vec3::new(4.5, 1.5, 3.0),
                Vec3::new(4.5, 1.5, 1.0),
                "from +z",
            ),
            (
                grid_with_a_wall,
                Vec3::new(2.0, 1.9, 0.5),
                Vec3::new(4.5, 2.0, 0.5),
                "from the west behind a wall: the covered face is no target",
            ),
        ];

        for (grid, eye, face, name) in cases {
            let mut rig = digging(grid, block, eye);

            let action = rig.tick();

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("{name}: expected a dig, got {action:?}");
            };
            assert_eq!(dug, block, "{name}");
            assert_near(aim, face, name);
        }
    }

    fn height_maps() -> impl Strategy<Value = Vec<Vec<i32>>> {
        proptest::collection::vec(proptest::collection::vec(1..=2i32, 6), 6)
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            heights in height_maps(),
            mark_at in (0..6usize, 0..6usize),
            pawn_at in (0..6usize, 0..6usize),
        ) {
            let mut grid = VoxelGrid::new(16);
            for (x, row) in heights.iter().enumerate() {
                for (z, &height) in row.iter().enumerate() {
                    for y in 0..height {
                        grid.mutator().place(cell(x as i32, y, z as i32), 1, None);
                    }
                }
            }
            let block = cell(
                mark_at.0 as i32,
                heights[mark_at.0][mark_at.1] - 1,
                mark_at.1 as i32,
            );
            let start = cell(
                pawn_at.0 as i32,
                heights[pawn_at.0][pawn_at.1],
                pawn_at.1 as i32,
            );
            let mut rig = Rig::new(grid, &[block.to_array()], start);

            let (_, dug) = rig.work(80);

            let Some((dug_block, aim)) = dug else {
                return Err(TestCaseError::reject("the pawn could not reach the block"));
            };
            let stand = crate::routing::feet_cell(rig.pose.feet);
            let offset = stand - dug_block;
            prop_assert_eq!(dug_block, block);
            prop_assert!(offset.x.abs() <= 1 && offset.z.abs() <= 1, "{:?} from {:?}", block, stand);
            prop_assert!((-1..=2).contains(&offset.y), "{:?} from {:?}", block, stand);
            prop_assert!(rig.pose.eye.distance(aim) <= MINE_REACH);
            prop_assert!(rig.pose.eye.distance(floor_centre(block) + Vec3::Y * 0.5) <= MINE_REACH);
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        type Vanish = fn(&mut Rig, [i32; 3]);
        let mark = [4, FEET, 0];
        let cancelled: Vanish = |rig, mark| {
            rig.marks.toggle(mark);
        };
        let dug_by_another: Vanish = |rig, mark| {
            rig.grid.mutator().remove(BlockPos::from_array(mark));
            rig.marks.block_removed(mark);
        };

        for (name, vanish) in [("cancelled", cancelled), ("dug by another", dug_by_another)] {
            let mut rig = Rig::new(block_world(), &[mark], cell(0, FEET, 0));
            rig.tick();
            rig.stand_at(floor_centre(cell(1, FEET, 0)));
            assert!(
                rig.is_mining(),
                "{name}: setup: the pawn has taken the mark"
            );
            vanish(&mut rig, mark);

            let action = rig.tick();

            assert_eq!(action, JobAction::Wait, "{name}");
            assert!(matches!(rig.job, Job::Idle), "{name}");
            assert!(!rig.marks.contains(mark), "{name}");
            assert_eq!(rig.marks.iter().count(), 0, "{name}: no claim lingers");
        }
    }

    #[test]
    fn equally_distant_marks_go_to_the_lower_key() {
        let mut grid = open_ground();
        place(&mut grid, 4, FEET, 3);
        place(&mut grid, 4, FEET, -3);
        let (lower, higher) = ([4, FEET, -3], [4, FEET, 3]);
        let mut rig = Rig::new(grid, &[higher, lower], cell(0, FEET, 0));

        rig.tick();

        assert_eq!(rig.claimed_by(lower), Some(ME));
        assert_eq!(rig.claimed_by(higher), None);
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = open_ground();
        place(&mut grid, 4, FEET, 0);
        let mark = [4, FEET, 0];
        let mut rig = Rig::new(grid, &[mark], cell(0, FEET, 0));
        assert!(
            rig.marks.claim(mark, PawnId(1)),
            "setup: another pawn has it"
        );

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(rig.job, Job::Idle));
        assert_eq!(rig.claimed_by(mark), Some(PawnId(1)));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = open_ground();
        place(&mut grid, 4, FEET, 0);
        let mark = [4, FEET, 0];
        let mut rig = Rig::new(grid, &[mark], cell(0, FEET, 0));
        let mut released_at = None;

        for tick in 1..=STALL_TICKS + 10 {
            rig.tick();
            if tick > 1 && !rig.is_mining() {
                released_at = Some(tick);
                break;
            }
        }

        let released_at = released_at.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS..=STALL_TICKS + 3).contains(&released_at),
            "gave up after {released_at} ticks"
        );
        assert!(rig.marks.contains(mark), "the mark stays");
        assert_eq!(rig.claimed_by(mark), None, "and is free to take again");
    }

    #[test]
    fn a_walk_that_keeps_closing_in_never_stalls() {
        let mut grid = open_ground();
        place(&mut grid, 6, FEET, 0);
        let mut rig = Rig::new(grid, &[[6, FEET, 0]], cell(0, FEET, 0));
        rig.tick();

        for _ in 0..8 {
            for _ in 0..50 {
                rig.tick();
            }
            rig.pose.feet += Vec3::X * 0.01;
        }

        assert!(rig.is_mining(), "slow progress is still progress");
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = flat(0..=9, 0..=0);
        place(&mut grid, 6, FEET, 0);
        let mark = [6, FEET, 0];
        let mut rig = Rig::new(grid, &[mark], cell(0, FEET, 0));
        rig.tick();
        assert!(rig.is_mining(), "setup: the pawn has taken the mark");
        place(&mut rig.grid, 1, FEET + 2, 0);

        let action = rig.tick();

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(rig.job, Job::Idle));
        assert!(rig.marks.contains(mark), "the mark stays");
        assert_eq!(rig.claimed_by(mark), None);
    }

    fn target_at(pose: &Pose, angle: f32) -> Vec3 {
        pose.feet + Vec3::new(angle.sin(), 0.0, angle.cos()) * 3.0
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let pose = pose_at(Vec3::new(0.5, 1.0, 0.5));
        let turned_from = |yaw: f32, angle: f32| {
            let pose = Pose { yaw, ..pose };
            steer(&pose, target_at(&pose, angle)).yaw_delta
        };
        let max = turn_per_tick();

        assert!(
            (turned_from(0.0, 1.5) - max).abs() < 1e-5,
            "full speed to the right"
        );
        assert!(
            (turned_from(0.0, -1.5) + max).abs() < 1e-5,
            "full speed to the left"
        );
        assert!((turned_from(0.0, 0.01) - 0.01).abs() < 1e-5, "no overshoot");
        assert!(turned_from(0.0, 0.0).abs() < 1e-5, "already facing it");
        assert!(
            (turned_from(3.1, -3.1) - (std::f32::consts::TAU - 6.2)).abs() < 1e-4,
            "the short way round across the +-pi seam"
        );
        assert!((turned_from(-3.1, 3.1) + (std::f32::consts::TAU - 6.2)).abs() < 1e-4);
        assert!(max > 0.0 && max < 0.2, "one turn a second is {max} a tick");
    }

    proptest! {
        #[test]
        fn steer_never_turns_past_the_turn_rate_or_the_target(
            yaw in -10.0..10.0f32,
            angle in -10.0..10.0f32,
        ) {
            let pose = Pose { yaw, ..pose_at(Vec3::new(0.5, 1.0, 0.5)) };

            let step = steer(&pose, target_at(&pose, angle));

            prop_assert!(step.yaw_delta.abs() <= turn_per_tick() + 1e-5);
            let gap = (angle - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            prop_assert!(step.yaw_delta.abs() <= gap.abs() + 1e-4, "turned {} for a gap of {gap}", step.yaw_delta);
            prop_assert!(step.yaw_delta * gap >= -1e-6, "turned away from the target");
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let pose = pose_at(Vec3::new(0.5, 1.0, 0.5));
        let forward_for =
            |degrees: f32| steer(&pose, target_at(&pose, degrees.to_radians())).forward;

        assert_eq!(forward_for(0.0), 1.0, "dead ahead");
        assert_eq!(forward_for(59.0), 1.0, "inside sixty degrees");
        assert_eq!(forward_for(-59.0), 1.0);
        assert_eq!(
            forward_for(61.0),
            0.0,
            "outside sixty degrees: turn in place"
        );
        assert_eq!(forward_for(-61.0), 0.0);
        assert_eq!(forward_for(180.0), 0.0, "behind");
    }
}
