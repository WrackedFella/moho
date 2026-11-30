//! What an idle pawn does on its own: take a marked block, walk to it and dig it.
//!
//! Everything here is plain values. The caller owns the physics body, reads its pose into a
//! [`Pose`], applies the returned [`JobAction`] through the pawn's own actions and feeds the
//! result back in on the next tick.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::{Vec2, Vec3};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};
use crate::selection::PAWN_HALF_EXTENTS;

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint after which the walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// The angle to the target within which a pawn walks rather than turns in place.
pub const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;

/// Route searches an idle pawn may start in one tick.
pub const MAX_ROUTE_ATTEMPTS: usize = 4;

/// Where a pawn stands: the capsule's centre, which is also where its eye is, and which way it
/// faces. Yaw `0.0` faces `+Z` and grows toward `+X`, like the first-person view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub yaw: f32,
}

impl Pose {
    /// The point on the ground under the capsule.
    pub fn feet(&self) -> Vec3 {
        self.position - Vec3::Y * PAWN_HALF_EXTENTS.y
    }

    pub fn eye(&self) -> Vec3 {
        self.position
    }
}

/// Watches a walk for lack of progress.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StallGuard {
    best_distance: Option<f32>,
    ticks: u32,
}

/// A walk must close in on its waypoint by at least this much to count as progress.
const PROGRESS: f32 = 1e-3;

impl StallGuard {
    /// Records the distance left to the waypoint; true once `STALL_TICKS` ticks have passed
    /// without it shrinking.
    fn observe(&mut self, distance: f32) -> bool {
        if self
            .best_distance
            .is_none_or(|best| distance < best - PROGRESS)
        {
            self.best_distance = Some(distance);
            self.ticks = 0;
        } else {
            self.ticks += 1;
        }
        self.ticks >= STALL_TICKS
    }
}

/// A pawn's current occupation.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking to, then digging, the marked block `mark`.
    Mine {
        mark: BlockPos,
        /// The cells to walk through, the stand cell last.
        route: Vec<BlockPos>,
        /// The waypoint being walked to.
        next: usize,
        stall: StallGuard,
    },
}

/// What the caller should do for the pawn this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, a point at feet level.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming from the eye at `aim`.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// How to move the body for one tick toward a target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkStep {
    /// Radians to turn this tick, positive toward `+X` from `+Z`.
    pub yaw_delta: f32,
    /// Walking input, `0.0` to `1.0`.
    pub forward: f32,
}

/// Advances the job of pawn `id` by one tick and says what to do about it.
///
/// An idle pawn claims the nearest reachable unclaimed mark and equips its tool; a working
/// pawn follows its route, digs from the stand cell, and lets go of a mark that vanished, a
/// route that broke or a walk that stalled.
pub fn step(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if pawn.job == Job::Idle {
        claim_a_mark(id, pawn, pose, marks, grid);
    }
    let Job::Mine {
        mark,
        route,
        next,
        stall,
    } = &mut pawn.job
    else {
        return JobAction::Wait;
    };
    let mark = *mark;

    if !marks.contains(mark.to_array()) {
        pawn.job = Job::Idle;
        return JobAction::Wait;
    }
    let feet = pose.feet();
    if *next < route.len() && horizontal_distance(feet, waypoint(route[*next])) <= ARRIVE_RADIUS {
        *next += 1;
        *stall = StallGuard::default();
    }
    if let Some(&cell) = route.get(*next) {
        let broken = !standable(grid, cell);
        let stalled = stall.observe(horizontal_distance(feet, waypoint(cell)));
        if broken || stalled {
            marks.release(mark.to_array());
            pawn.job = Job::Idle;
            return JobAction::Wait;
        }
        return JobAction::Walk { to: waypoint(cell) };
    }
    if let Some(aim) = nearest_exposed_face(grid, mark, pose.eye()) {
        return JobAction::Dig { block: mark, aim };
    }
    marks.release(mark.to_array());
    pawn.job = Job::Idle;
    JobAction::Wait
}

/// Where the feet are when standing in `cell`: its centre, at its floor.
fn waypoint(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// Whether a pawn standing in `cell` can dig `block`: within one column of it in x and z, with
/// the feet from one below it to two above, so the dig is inside `MINE_REACH`.
fn is_stand_cell(grid: &VoxelGrid, cell: BlockPos, block: BlockPos) -> bool {
    (cell.x - block.x).abs() <= 1
        && (cell.z - block.z).abs() <= 1
        && (block.y - 1..=block.y + 2).contains(&cell.y)
        && standable(grid, cell)
}

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

fn is_exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    FACES.iter().any(|&face| !grid.is_solid_at(block + face))
}

/// The centre of the face of `block` that borders air and lies nearest `eye`.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    FACES
        .iter()
        .filter(|&&face| !grid.is_solid_at(block + face))
        .map(|&face| centre + face.as_vec3() * 0.5)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

/// Claims the nearest routable unclaimed mark, if any, trying at most `MAX_ROUTE_ATTEMPTS`
/// of them and picking up next tick after the ones tried.
fn claim_a_mark(id: PawnId, pawn: &mut Pawn, pose: Pose, marks: &mut MineMarks, grid: &VoxelGrid) {
    let start = feet_cell(pose.feet());
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|&block| is_exposed(grid, block))
        .collect();
    candidates.sort_by_key(|block| (block - start).length_squared());

    let tried = pawn.search_cursor.min(candidates.len());
    let attempts = &candidates[tried..];
    for (offset, &block) in attempts.iter().take(MAX_ROUTE_ATTEMPTS).enumerate() {
        let walk = route(
            grid,
            start,
            |cell| is_stand_cell(grid, cell, block),
            block,
            ROUTE_NODE_BUDGET,
        );
        if let Some(route) = walk
            && marks.claim(block.to_array(), id)
        {
            pawn.select_slot(TOOL_SLOT);
            pawn.job = Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
            pawn.search_cursor = 0;
            return;
        }
        pawn.search_cursor = tried + offset + 1;
    }
    if pawn.search_cursor >= candidates.len() {
        pawn.search_cursor = 0;
    }
}

/// How to turn and walk from `pose` toward `to`.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let offset = to - pose.feet();
    if Vec2::new(offset.x, offset.z).length() < 1e-4 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let wanted = offset.x.atan2(offset.z);
    let error = (wanted - pose.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    let most = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: error.clamp(-most, most),
        forward: if error.abs() <= WALK_CONE { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::MINE_REACH;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const ID: PawnId = PawnId(0);

    /// One block of ground (`y = 0`) over `x` in `0..=max_x` and `z` in `0..=max_z`.
    fn ground(max_x: i32, max_z: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..=max_x {
            for z in 0..=max_z {
                grid.mutator().place(BlockPos::new(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn block(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn place(grid: &mut VoxelGrid, at: BlockPos) {
        grid.mutator().place(at, 1, None);
    }

    /// Where the feet are when standing in `cell`: its centre, at the cell's floor.
    fn centre(cell: BlockPos) -> Vec3 {
        Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
    }

    fn standing_in(cell: BlockPos) -> Pose {
        Pose {
            position: centre(cell) + Vec3::Y * PAWN_HALF_EXTENTS.y,
            yaw: 0.0,
        }
    }

    fn marked(positions: &[BlockPos]) -> MineMarks {
        let mut marks = MineMarks::default();
        for pos in positions {
            marks.toggle(pos.to_array());
        }
        marks
    }

    fn claimed_by(marks: &MineMarks, pos: BlockPos) -> Option<PawnId> {
        marks
            .iter()
            .find(|&(p, _)| p == pos.to_array())
            .and_then(|(_, mark)| mark.claimed_by)
    }

    fn working(pawn: &Pawn) -> (BlockPos, Vec<BlockPos>, usize) {
        match &pawn.job {
            Job::Mine {
                mark, route, next, ..
            } => (*mark, route.clone(), *next),
            Job::Idle => panic!("the pawn has no job"),
        }
    }

    /// What a run of ticks did: the points walked to, in order, and the dig that ended it.
    struct Run {
        /// The route the pawn took on, once it had one.
        route: Vec<BlockPos>,
        walks: Vec<Vec3>,
        dig: Option<(BlockPos, Vec3)>,
        pose: Pose,
    }

    /// Steps the job, moving the pawn to each point it is told to walk to, until it digs.
    fn walk_until_dig(
        pawn: &mut Pawn,
        start: Pose,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
    ) -> Run {
        let mut run = Run {
            route: Vec::new(),
            walks: Vec::new(),
            dig: None,
            pose: start,
        };
        for _ in 0..80 {
            let action = step(ID, pawn, run.pose, marks, grid);
            if let Job::Mine { route, .. } = &pawn.job
                && run.route.is_empty()
            {
                run.route.clone_from(route);
            }
            match action {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    run.walks.push(to);
                    run.pose.position = to + Vec3::Y * PAWN_HALF_EXTENTS.y;
                }
                JobAction::Dig { block, aim } => {
                    run.dig = Some((block, aim));
                    break;
                }
            }
        }
        run
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = ground(8, 6);
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();

        let action = step(
            ID,
            &mut pawn,
            standing_in(block(1, 1, 3)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = ground(10, 6);
        for around in [
            block(5, 1, 3),
            block(7, 1, 3),
            block(6, 1, 2),
            block(6, 1, 4),
            block(6, 2, 3),
        ] {
            place(&mut grid, around);
        }
        place(&mut grid, block(6, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        let pose = standing_in(block(1, 1, 3));

        let first = step(ID, &mut pawn, pose, &mut marks, &grid);
        let second = step(ID, &mut pawn, pose, &mut marks, &grid);

        assert_eq!((first, second), (JobAction::Wait, JobAction::Wait));
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, block(6, 1, 3)), None);
        assert!(marks.contains([6, 1, 3]), "the mark stays");
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = ground(14, 6);
        for at in [block(6, 1, 3), block(11, 1, 3)] {
            place(&mut grid, at);
        }
        let mut marks = marked(&[block(11, 1, 3), block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        assert_eq!(pawn.equipped_tool, None, "the pawn starts without its tool");

        let first = step(
            ID,
            &mut pawn,
            standing_in(block(13, 1, 3)),
            &mut marks,
            &grid,
        );

        assert!(!matches!(first, JobAction::Dig { .. }), "{first:?}");
        let (mark, route, _) = working(&pawn);
        assert_eq!(
            mark,
            block(11, 1, 3),
            "the nearer mark, though it sorts after the other"
        );
        assert_eq!(claimed_by(&marks, block(11, 1, 3)), Some(ID));
        assert_eq!(claimed_by(&marks, block(6, 1, 3)), None);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(
            route.first(),
            Some(&block(13, 1, 3)),
            "from where it stands"
        );
        assert_eq!(
            route.last(),
            Some(&block(12, 1, 3)),
            "to the nearest stand cell"
        );
    }

    #[test]
    fn a_mark_with_no_route_is_skipped_for_the_next_nearest() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        place(&mut grid, block(11, 1, 3));
        place(&mut grid, block(13, 1, 3));
        // A floating pillar nobody can climb to, nearer than the other mark by both the
        // straight-line and the grid-step distance.
        place(&mut grid, block(4, 2, 3));
        place(&mut grid, block(4, 3, 3));
        let mut marks = marked(&[block(4, 3, 3), block(13, 1, 3)]);
        let mut pawn = Pawn::default();

        step(
            ID,
            &mut pawn,
            standing_in(block(1, 1, 3)),
            &mut marks,
            &grid,
        );

        let (mark, _, _) = working(&pawn);
        assert_eq!(mark, block(13, 1, 3));
        assert_eq!(claimed_by(&marks, block(4, 3, 3)), None);
    }

    #[test]
    fn a_tick_starts_at_most_four_route_searches() {
        /// `unreachable` floating marks nearer than the one mark a pawn can walk to; returns
        /// the job after tick one and after tick two.
        fn jobs_after_two_ticks(unreachable: i32) -> (Job, Job) {
            let mut grid = ground(36, 6);
            place(&mut grid, block(30, 1, 3));
            let mut positions = vec![block(30, 1, 3)];
            for i in 0..unreachable {
                let x = 4 + 2 * i;
                place(&mut grid, block(x, 9, 3));
                place(&mut grid, block(x, 10, 3));
                positions.push(block(x, 10, 3));
            }
            let mut marks = marked(&positions);
            let mut pawn = Pawn::default();
            let pose = standing_in(block(1, 1, 3));

            step(ID, &mut pawn, pose, &mut marks, &grid);
            let after_one = pawn.job.clone();
            step(ID, &mut pawn, pose, &mut marks, &grid);
            (after_one, pawn.job.clone())
        }

        let (three_first, _) = jobs_after_two_ticks(3);
        let (four_first, four_second) = jobs_after_two_ticks(4);

        assert!(
            matches!(&three_first, Job::Mine { mark, .. } if *mark == block(30, 1, 3)),
            "the fourth search finds the reachable mark: {three_first:?}"
        );
        assert_eq!(four_first, Job::Idle, "four searches found nothing");
        assert!(
            matches!(&four_second, Job::Mine { mark, .. } if *mark == block(30, 1, 3)),
            "the next tick got to the reachable one: {four_second:?}"
        );
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        let start = standing_in(block(1, 1, 3));

        let run = walk_until_dig(&mut pawn, start, &mut marks, &grid);

        let expected: Vec<Vec3> = run.route.iter().skip(1).copied().map(centre).collect();
        assert_eq!(run.route.len(), 5, "x 1 to 5 along z 3");
        assert_eq!(
            run.walks, expected,
            "every waypoint after the start, in order"
        );
        let (dug, _) = run.dig.expect("the pawn digs once it has arrived");
        assert_eq!(dug, block(6, 1, 3));
        assert!(
            run.pose.feet().distance(centre(block(5, 1, 3))) < 1e-4,
            "from the stand cell, not {}",
            run.pose.feet()
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut flat = ground(10, 6);
        place(&mut flat, block(6, 1, 3));
        let mut with_step = ground(10, 6);
        place(&mut with_step, block(6, 1, 3));
        place(&mut with_step, block(5, 1, 3));

        let level = walk_until_dig(
            &mut Pawn::default(),
            standing_in(block(5, 1, 3)),
            &mut marked(&[block(6, 1, 3)]),
            &flat,
        );
        let above = walk_until_dig(
            &mut Pawn::default(),
            standing_in(block(5, 2, 3)),
            &mut marked(&[block(6, 1, 3)]),
            &with_step,
        );

        let (_, level_aim) = level.dig.expect("digs from the ground");
        let (_, above_aim) = above.dig.expect("digs from the neighbour's top");
        assert!(
            level_aim.distance(Vec3::new(6.0, 1.5, 3.5)) < 1e-4,
            "the face toward the pawn: {level_aim}"
        );
        assert!(
            above_aim.distance(Vec3::new(6.5, 2.0, 3.5)) < 1e-4,
            "the neighbour hides the near side, so the top: {above_aim}"
        );
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        let mut pose = standing_in(block(1, 1, 3));
        step(ID, &mut pawn, pose, &mut marks, &grid);
        let walking = step(ID, &mut pawn, pose, &mut marks, &grid);
        if let JobAction::Walk { to } = walking {
            pose.position = to + Vec3::Y * PAWN_HALF_EXTENTS.y;
        }
        assert!(matches!(pawn.job, Job::Mine { .. }), "the pawn is working");
        assert!(matches!(walking, JobAction::Walk { .. }), "and walking");

        marks.toggle([6, 1, 3]);
        let action = step(ID, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(grid.is_solid_at(block(6, 1, 3)), "cancelling digs nothing");
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        let pose = standing_in(block(1, 1, 3));
        step(ID, &mut pawn, pose, &mut marks, &grid);
        step(ID, &mut pawn, pose, &mut marks, &grid);
        assert!(matches!(pawn.job, Job::Mine { .. }), "the pawn is working");

        grid.mutator().remove(block(6, 1, 3));
        marks.block_removed([6, 1, 3]);
        let action = step(ID, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(marks.unclaimed().count(), 0);
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        place(&mut grid, block(11, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        marks.claim([6, 1, 3], PawnId(1));
        let mut pawn = Pawn::default();
        let pose = standing_in(block(1, 1, 3));

        let alone = step(ID, &mut pawn, pose, &mut marks, &grid);
        marks.toggle([11, 1, 3]);
        step(ID, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(alone, JobAction::Wait);
        let (mark, _, _) = working(&pawn);
        assert_eq!(mark, block(11, 1, 3), "the free mark, not the claimed one");
        assert_eq!(claimed_by(&marks, block(6, 1, 3)), Some(PawnId(1)));
        assert_eq!(claimed_by(&marks, block(11, 1, 3)), Some(ID));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        let pose = standing_in(block(1, 1, 3));
        step(ID, &mut pawn, pose, &mut marks, &grid);
        assert!(matches!(pawn.job, Job::Mine { .. }), "the pawn is working");

        let mut released_at = None;
        for tick in 1..=STALL_TICKS + 20 {
            step(ID, &mut pawn, pose, &mut marks, &grid);
            if pawn.job == Job::Idle {
                released_at = Some(tick);
                break;
            }
        }

        let released_at = released_at.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS - 10..=STALL_TICKS + 10).contains(&released_at),
            "gave up after {released_at} ticks"
        );
        assert!(marks.contains([6, 1, 3]), "the mark stays");
        assert_eq!(claimed_by(&marks, block(6, 1, 3)), None, "but is free");
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = ground(14, 6);
        place(&mut grid, block(6, 1, 3));
        let mut marks = marked(&[block(6, 1, 3)]);
        let mut pawn = Pawn::default();
        let pose = standing_in(block(1, 1, 3));
        step(ID, &mut pawn, pose, &mut marks, &grid);
        step(ID, &mut pawn, pose, &mut marks, &grid);
        let (_, route, next) = working(&pawn);
        let target = route[next];

        grid.mutator()
            .remove(block(target.x, target.y - 1, target.z));
        let action = step(ID, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains([6, 1, 3]), "the mark stays");
        assert_eq!(claimed_by(&marks, block(6, 1, 3)), None, "but is free");
    }

    /// The most a pawn turns in one tick.
    fn max_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            position: Vec3::new(0.0, PAWN_HALF_EXTENTS.y, 0.0),
            yaw,
        }
    }

    /// A point 5 m from the origin in the direction `yaw` faces.
    fn ahead_at(yaw: f32) -> Vec3 {
        Vec3::new(5.0 * yaw.sin(), 0.0, 5.0 * yaw.cos())
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let rows = [
            ("a quarter turn right", 0.0, ahead_at(1.5), max_turn()),
            ("a quarter turn left", 0.0, ahead_at(-1.5), -max_turn()),
            ("a small error is closed exactly", 0.0, ahead_at(0.01), 0.01),
            (
                "across the wrap, the short way",
                3.0,
                ahead_at(-3.0),
                max_turn(),
            ),
        ];

        for (row, yaw, target, expected) in rows {
            let step = steer(facing(yaw), target);

            assert!(
                (step.yaw_delta - expected).abs() < 1e-4,
                "{row}: turned {} not {expected}",
                step.yaw_delta
            );
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let rows = [
            ("dead ahead", 0.0, 1.0),
            ("a little off", 0.3, 1.0),
            ("just inside the cone", 50.0_f32.to_radians(), 1.0),
            ("just outside the cone", 70.0_f32.to_radians(), 0.0),
            ("to the side", 1.5, 0.0),
            ("behind", 3.0, 0.0),
            ("to the other side", -1.5, 0.0),
        ];

        for (row, error, expected) in rows {
            let step = steer(facing(0.0), ahead_at(error));

            assert_eq!(step.forward, expected, "{row}");
        }
    }

    #[test]
    fn steer_at_the_target_neither_turns_nor_walks() {
        let pose = facing(1.0);

        let step = steer(pose, pose.feet());

        assert_eq!(step.yaw_delta, 0.0);
        assert_eq!(step.forward, 0.0);
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            bx in 6..=12i32,
            bz in 1..=5i32,
            height in 1..=2i32,
            sx in 0..=3i32,
            sz in 0..=6i32,
        ) {
            let mut grid = ground(16, 6);
            for y in 1..=height {
                place(&mut grid, block(bx, y, bz));
            }
            let target = block(bx, height, bz);
            let mut marks = marked(&[target]);
            let mut pawn = Pawn::default();

            let run = walk_until_dig(&mut pawn, standing_in(block(sx, 1, sz)), &mut marks, &grid);

            let (dug, aim) = run.dig.expect("a reachable mark gets dug");
            prop_assert_eq!(dug, target);
            let eye = run.pose.eye();
            prop_assert!(eye.distance(aim) <= MINE_REACH, "aim {aim} from {eye}");
            prop_assert!(
                eye.distance(centre(target) + Vec3::Y * 0.5) <= MINE_REACH,
                "block from {eye}"
            );
            let feet = run.pose.feet();
            prop_assert!((feet.x.floor() as i32 - bx).abs() <= 1);
            prop_assert!((feet.z.floor() as i32 - bz).abs() <= 1);
            prop_assert!(feet.y >= (height - 1) as f32 && feet.y <= (height + 2) as f32);
        }
    }
}
