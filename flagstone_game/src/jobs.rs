//! What an idle pawn does on its own: take a marked block, walk to it, dig it.
//!
//! Runs inside the tick from sim state. [`step`] only decides; the caller applies the
//! [`JobAction`] through the pawn's own actions (a character move, [`crate::pawn::Pawn::dig`]).

use std::f32::consts::{PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{self, ROUTE_NODE_BUDGET, feet_cell, standable};
use crate::selection::PAWN_HALF_EXTENTS;

/// How close, horizontally in metres, the feet must be to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward the current waypoint before the pawn gives up its claim.
pub const STALL_TICKS: u32 = 120;

/// How fast a pawn turns, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// A pawn walks at full speed once the target is within this angle, in radians, of its facing,
/// and turns on the spot otherwise.
pub const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;

/// Where a pawn stands and which way it faces. `yaw` is the physics yaw: 0 faces +Z, positive
/// turns toward +X.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The point under the capsule's centre where the feet are.
    pub feet: Vec3,
    pub yaw: f32,
}

/// Counts the ticks a walking pawn has made no progress, to catch one that is stuck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StallGuard {
    /// The nearest, in metres, the pawn has been to the current waypoint.
    pub best_distance: f32,
    /// Ticks since it last got nearer.
    pub stalled_ticks: u32,
}

impl Default for StallGuard {
    fn default() -> Self {
        Self {
            best_distance: f32::INFINITY,
            stalled_ticks: 0,
        }
    }
}

/// What a pawn is doing on its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking to a stand cell beside the marked block `mark`, then digging it.
    Mine {
        mark: BlockPos,
        /// The cells to walk, from the first step to the stand cell.
        route: Vec<BlockPos>,
        /// The waypoint being walked to; `route.len()` once all are reached.
        next: usize,
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, the centre of the current waypoint cell.
    Walk {
        to: Vec3,
    },
    /// Dig `block`, aiming from the eye at `aim`, the centre of its exposed face nearest the eye.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// The turn and walk a pawn makes in one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to turn this tick, positive toward +X.
    pub yaw_delta: f32,
    /// Forward axis, 0 to 1.
    pub forward: f32,
}

/// Advances the job of pawn `id` one tick and says what to do about it.
///
/// An idle pawn claims the nearest reachable unclaimed mark with an exposed face and equips its
/// tool; a pawn mining walks its route and digs from the stand cell. A cancelled or dug mark, a
/// waypoint that stopped being standable, or [`STALL_TICKS`] without progress sends the pawn
/// back to idle, releasing any claim but leaving the mark.
pub fn step(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if matches!(pawn.job, Job::Idle) && !claim_nearest(id, pawn, pose, marks, grid) {
        return JobAction::Wait;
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
    let key = mark.to_array();
    let progress = Progress { route, next, stall };
    let outcome = mine_step(pose, grid, marks.contains(key), *mark, progress);
    if !matches!(outcome, Some(JobAction::Walk { .. })) {
        pawn.job = Job::Idle;
        if marks.claimed_by(key) == Some(id) {
            marks.release(key);
        }
    }
    outcome.unwrap_or(JobAction::Wait)
}

/// The turn and walk that take a pawn at `pose` toward `to`, turning at most [`TURN_RATE`] and
/// walking only when `to` is within [`WALK_CONE`] of its facing. Only the horizontal offset counts.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let offset = to - pose.feet;
    if offset.x.hypot(offset.z) < MIN_STEER_DISTANCE {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let wanted = offset.x.atan2(offset.z);
    let error = (wanted - pose.yaw + PI).rem_euclid(TAU) - PI;
    let most = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: error.clamp(-most, most),
        forward: if error.abs() <= WALK_CONE { 1.0 } else { 0.0 },
    }
}

/// Route searches an idle pawn makes in one tick.
const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Nearer than this to the target, in metres, there is no direction to steer in.
const MIN_STEER_DISTANCE: f32 = 1e-4;

/// How much nearer, in metres, counts as progress toward a waypoint.
const PROGRESS_EPSILON: f32 = 1e-4;

/// How far along its route a mining pawn is: the route, the waypoint it is walking to and its
/// stall count.
struct Progress<'a> {
    route: &'a [BlockPos],
    next: &'a mut usize,
    stall: &'a mut StallGuard,
}

/// The centres of the faces of `block` that touch air.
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

/// Whether a pawn standing in `cell` digs `block` from inside the mining reach: a standable cell
/// within one column of it, with the feet from one below to two above it. Not the cell on top of
/// the block: a pawn digging its own ground would be left hanging.
fn is_stand_cell(grid: &VoxelGrid, block: BlockPos, cell: BlockPos) -> bool {
    cell != block + BlockPos::Y
        && (cell.x - block.x).abs() <= 1
        && (cell.z - block.z).abs() <= 1
        && (block.y - 1..=block.y + 2).contains(&cell.y)
        && standable(grid, cell)
}

fn horizontal_distance(feet: Vec3, cell: BlockPos) -> f32 {
    (feet.x - (cell.x as f32 + 0.5)).hypot(feet.z - (cell.z as f32 + 0.5))
}

/// Gives an idle pawn the nearest unclaimed, exposed, reachable mark, trying at most
/// [`ROUTE_ATTEMPTS_PER_TICK`] marks and resuming past them next tick. Whether it got one.
fn claim_nearest(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> bool {
    let from = feet_cell(pose.feet);
    let mut candidates: Vec<(i64, [i32; 3])> = marks
        .unclaimed()
        .filter(|&key| {
            let block = BlockPos::from_array(key);
            grid.is_solid_at(block) && exposed_faces(grid, block).next().is_some()
        })
        .map(|key| {
            let away = (BlockPos::from_array(key) - from).as_i64vec3();
            (away.length_squared(), key)
        })
        .collect();
    candidates.sort_unstable();
    if candidates.is_empty() {
        pawn.search_cursor = None;
        return false;
    }
    let first = pawn
        .search_cursor
        .and_then(|after| candidates.iter().position(|&(_, key)| key == after))
        .map_or(0, |tried| (tried + 1) % candidates.len());
    let attempts = candidates.len().min(ROUTE_ATTEMPTS_PER_TICK);
    for offset in 0..attempts {
        let (_, key) = candidates[(first + offset) % candidates.len()];
        let block = BlockPos::from_array(key);
        let found = routing::route(
            grid,
            from,
            |cell| is_stand_cell(grid, block, cell),
            block,
            ROUTE_NODE_BUDGET,
        );
        if let Some(route) = found
            && marks.claim(key, id)
        {
            pawn.select_slot(TOOL_SLOT);
            pawn.job = Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
            pawn.search_cursor = None;
            return true;
        }
    }
    pawn.search_cursor = (attempts < candidates.len())
        .then(|| candidates[(first + attempts - 1) % candidates.len()].1);
    false
}

/// One tick of a mining job: `None` when the mark is gone or the way is broken or stuck,
/// otherwise a walk along the route, or a dig past its last waypoint.
fn mine_step(
    pose: Pose,
    grid: &VoxelGrid,
    still_marked: bool,
    mark: BlockPos,
    progress: Progress,
) -> Option<JobAction> {
    let Progress { route, next, stall } = progress;
    if !still_marked || !grid.is_solid_at(mark) || exposed_faces(grid, mark).next().is_none() {
        return None;
    }
    while let Some(&waypoint) = route.get(*next)
        && horizontal_distance(pose.feet, waypoint) <= ARRIVE_RADIUS
    {
        *next += 1;
        *stall = StallGuard::default();
    }
    let Some(&waypoint) = route.get(*next) else {
        let eye = pose.feet + Vec3::Y * PAWN_HALF_EXTENTS.y;
        return exposed_faces(grid, mark)
            .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
            .map(|aim| JobAction::Dig { block: mark, aim });
    };
    if !standable(grid, waypoint) {
        return None;
    }
    let distance = horizontal_distance(pose.feet, waypoint);
    if distance < stall.best_distance - PROGRESS_EPSILON {
        stall.best_distance = distance;
        stall.stalled_ticks = 0;
    } else {
        stall.stalled_ticks += 1;
    }
    if stall.stalled_ticks >= STALL_TICKS {
        return None;
    }
    Some(JobAction::Walk {
        to: Vec3::new(
            waypoint.x as f32 + 0.5,
            waypoint.y as f32,
            waypoint.z as f32 + 0.5,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::routing::standable;
    use crate::selection::PLAYER_PAWN;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const EYE_HEIGHT: f32 = 1.15;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn place(grid: &mut VoxelGrid, blocks: &[(i32, i32, i32)]) {
        for &(x, y, z) in blocks {
            grid.mutator().place(cell(x, y, z), 1, None);
        }
    }

    /// Ground blocks at `y = 0` over `0..16` in x and z.
    fn world() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..16 {
            for z in 0..16 {
                place(&mut grid, &[(x, 0, z)]);
            }
        }
        grid
    }

    /// The pose of a pawn standing at the centre of `at`, facing +Z.
    fn standing(at: BlockPos) -> Pose {
        Pose {
            feet: centre(at),
            yaw: 0.0,
        }
    }

    /// The point at the foot of the middle of `at`.
    fn centre(at: BlockPos) -> Vec3 {
        Vec3::new(at.x as f32 + 0.5, at.y as f32, at.z as f32 + 0.5)
    }

    fn marks_at(positions: &[[i32; 3]]) -> MineMarks {
        let mut marks = MineMarks::default();
        for &pos in positions {
            marks.toggle(pos);
        }
        marks
    }

    fn holder(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(marked, _)| *marked == pos)
            .expect("the block is marked")
            .1
            .claimed_by
    }

    fn eye_of(pose: Pose) -> Vec3 {
        pose.feet + Vec3::Y * EYE_HEIGHT
    }

    fn walk_target(action: JobAction) -> Vec3 {
        match action {
            JobAction::Walk { to } => to,
            other => panic!("expected a walk, got {other:?}"),
        }
    }

    fn mining_route(pawn: &Pawn) -> (BlockPos, Vec<BlockPos>, usize) {
        match &pawn.job {
            Job::Mine {
                mark, route, next, ..
            } => (*mark, route.clone(), *next),
            Job::Idle => panic!("the pawn has no job"),
        }
    }

    /// A pawn at `start` that has claimed the pillar at (8, 1, 2) on a flat world, with the
    /// world it walks and the marks it holds.
    fn claimed_pillar(start: BlockPos) -> (Pawn, MineMarks, VoxelGrid, Pose, JobAction) {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2)]);
        let mut marks = marks_at(&[[8, 1, 2]]);
        let mut pawn = Pawn::default();
        let pose = standing(start);

        let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        assert!(
            matches!(pawn.job, Job::Mine { .. }),
            "setup: the pawn claims the pillar, {action:?}"
        );
        (pawn, marks, grid, pose, action)
    }

    fn assert_released(pawn: &Pawn, marks: &MineMarks, action: JobAction, why: &str) {
        assert_eq!(action, JobAction::Wait, "{why}");
        assert_eq!(pawn.job, Job::Idle, "{why}");
        assert_eq!(holder(marks, [8, 1, 2]), None, "{why}: the claim is freed");
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2)]);
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        let pose = standing(cell(2, 1, 2));

        let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(pawn.selected_slot, 3, "nothing to dig, nothing equipped");
        marks.toggle([8, 1, 2]);
        let with_a_mark = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        assert!(
            matches!(with_a_mark, JobAction::Walk { .. }),
            "a mark gets the same idle pawn walking: {with_a_mark:?}"
        );
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = world();
        // A ground block with solid above and below and ground on its four sides: the cells
        // around it are open ground a pawn can reach, yet no face of the block is exposed.
        place(&mut grid, &[(7, 1, 7), (7, -1, 7), (13, 1, 2)]);
        let buried = [7, 0, 7];
        let mut marks = marks_at(&[buried]);
        let mut pawn = Pawn::default();
        let pose = standing(cell(2, 1, 2));

        let alone = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(alone, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(holder(&marks, buried), None);
        marks.toggle([13, 1, 2]);
        step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        let (mark, _, _) = mining_route(&pawn);
        assert_eq!(mark, cell(13, 1, 2), "the buried mark is passed over");
        assert_eq!(holder(&marks, buried), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2), (14, 1, 2)]);
        // A platform nearer than the pillars, across a gap no pawn can cross.
        for x in -4..=-2 {
            place(&mut grid, &[(x, 0, 2)]);
        }
        place(&mut grid, &[(-3, 1, 2)]);
        let mut marks = marks_at(&[[14, 1, 2], [8, 1, 2], [-3, 1, 2]]);
        let mut pawn = Pawn::default();
        pawn.select_slot(4);
        assert_eq!(pawn.equipped_tool, None, "setup: the tool is put away");

        let action = step(
            PLAYER_PAWN,
            &mut pawn,
            standing(cell(2, 1, 2)),
            &mut marks,
            &grid,
        );

        let (mark, route, next) = mining_route(&pawn);
        assert_eq!(
            mark,
            cell(8, 1, 2),
            "nearer than 14, and -3 cannot be reached"
        );
        assert_eq!(
            route.last(),
            Some(&cell(7, 1, 2)),
            "the stand cell beside it"
        );
        assert_eq!(route.first(), Some(&cell(3, 1, 2)));
        assert_eq!(next, 0);
        let to = walk_target(action);
        assert_eq!(
            (to.x, to.z),
            (3.5, 2.5),
            "toward the first waypoint's centre"
        );
        assert_eq!(holder(&marks, [8, 1, 2]), Some(PLAYER_PAWN));
        assert_eq!(holder(&marks, [14, 1, 2]), None);
        assert_eq!(holder(&marks, [-3, 1, 2]), None);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn route_attempts_are_capped_per_tick_without_starving_a_farther_mark() {
        let mut grid = world();
        // Five pillars on a platform nearer than the reachable one, across a gap.
        let island: Vec<[i32; 3]> = (3..=7).map(|z| [-3, 1, z]).collect();
        for x in -4..=-2 {
            for z in 3..=7 {
                place(&mut grid, &[(x, 0, z)]);
            }
        }
        for &[x, y, z] in &island {
            place(&mut grid, &[(x, y, z)]);
        }
        place(&mut grid, &[(13, 1, 6)]);
        let mut marks = marks_at(&island);
        marks.toggle([13, 1, 6]);
        let mut pawn = Pawn::default();
        let pose = standing(cell(2, 1, 6));

        let first = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(first, JobAction::Wait, "four attempts spent, the rest wait");
        assert_eq!(pawn.job, Job::Idle);
        let mut claimed_on = None;
        for tick_number in 2..=10 {
            step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
            if matches!(pawn.job, Job::Mine { .. }) {
                claimed_on = Some(tick_number);
                break;
            }
        }
        let claimed_on = claimed_on.expect("later ticks reach the reachable mark");
        assert!(claimed_on <= 4, "claimed on tick {claimed_on}");
        let (mark, _, _) = mining_route(&pawn);
        assert_eq!(mark, cell(13, 1, 6));
        for pos in island {
            assert_eq!(holder(&marks, pos), None, "{pos:?} is unreachable");
        }
    }

    #[test]
    fn a_pawn_standing_on_the_mark_walks_off_before_digging() {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2)]);
        let on_top = cell(8, 2, 2);
        let mut marks = marks_at(&[[8, 1, 2]]);
        let mut pawn = Pawn::default();
        let mut pose = standing(on_top);
        assert!(standable(&grid, on_top), "setup: the pillar is ground");

        let mut action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        let mut dug_from = None;
        for _ in 0..20 {
            match action {
                JobAction::Walk { .. } => {
                    let (_, route, next) = mining_route(&pawn);
                    pose.feet = centre(route[next]);
                }
                JobAction::Dig { .. } => {
                    dug_from = Some(feet_cell(pose.feet));
                    break;
                }
                JobAction::Wait => panic!("the pawn gave up"),
            }
            action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        }

        let dug_from = dug_from.expect("the pawn digs once beside the block");
        assert_ne!(dug_from, on_top, "digging the ground under its own feet");
        assert_eq!(dug_from.y, 1, "from the ground beside the pillar");
    }

    /// A grid with ground blocks at `y = 0` over the given ranges.
    fn ground_over(xs: std::ops::Range<i32>, zs: std::ops::Range<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                place(&mut grid, &[(x, 0, z)]);
            }
        }
        grid
    }

    /// Steps a pawn that moves to each waypoint it is sent to, until it digs. The cells it
    /// was sent to, and the cell and block of the dig.
    fn drive(
        pawn: &mut Pawn,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
        mut pose: Pose,
    ) -> (Vec<BlockPos>, Option<(BlockPos, BlockPos)>) {
        let mut visited = Vec::new();
        for _ in 0..200 {
            match step(PLAYER_PAWN, pawn, pose, marks, grid) {
                JobAction::Walk { .. } => {
                    let (_, route, next) = mining_route(pawn);
                    visited.push(route[next]);
                    pose.feet = centre(route[next]);
                }
                JobAction::Dig { block, .. } => {
                    return (visited, Some((feet_cell(pose.feet), block)));
                }
                JobAction::Wait => return (visited, None),
            }
        }
        (visited, None)
    }

    #[test]
    fn a_pawn_walks_and_digs_across_negative_coordinates() {
        let mut grid = ground_over(-12..4, -12..4);
        place(&mut grid, &[(-8, 1, -5)]);
        let mut marks = marks_at(&[[-8, 1, -5]]);
        let mut pawn = Pawn::default();
        let pose = Pose {
            feet: Vec3::new(-3.2, 1.0, -5.7),
            yaw: 0.0,
        };
        assert_eq!(feet_cell(pose.feet), cell(-4, 1, -6), "setup: floors");

        let (visited, dug) = drive(&mut pawn, &mut marks, &grid, pose);

        let (from, block) = dug.expect("the pawn digs");
        assert_eq!(block, cell(-8, 1, -5));
        assert!(
            (from.x - block.x).abs() <= 1 && (from.z - block.z).abs() <= 1,
            "dug from {from}"
        );
        assert!(!visited.is_empty());
        assert!(visited.iter().all(|&c| standable(&grid, c)), "{visited:?}");
        assert_eq!(
            visited[0],
            cell(-5, 1, -6),
            "the first step from (-4, 1, -6)"
        );
    }

    #[test]
    fn a_pawn_just_west_of_zero_starts_from_the_cell_it_stands_in() {
        let mut grid = ground_over(-4..10, 0..6);
        place(&mut grid, &[(5, 1, 2)]);
        let mut marks = marks_at(&[[5, 1, 2]]);
        let mut pawn = Pawn::default();
        let pose = Pose {
            feet: Vec3::new(-0.2, 1.0, 2.5),
            yaw: 0.0,
        };

        let first = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        let to = walk_target(first);
        assert_eq!((to.x, to.z), (0.5, 2.5), "from cell -1, the next is cell 0");
    }

    #[test]
    fn unloaded_terrain_leaves_the_pawn_waiting() {
        let empty = VoxelGrid::new(16);
        let mut loose_mark = ground_over(0..16, 0..16);
        let mut marks = marks_at(&[[8, 1, 2]]);
        let pose = standing(cell(2, 1, 2));

        for grid in [&empty, &loose_mark] {
            let mut pawn = Pawn::default();
            for _ in 0..10 {
                let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, grid);

                assert_eq!(action, JobAction::Wait);
                assert_eq!(pawn.job, Job::Idle);
                assert_eq!(holder(&marks, [8, 1, 2]), None, "nothing is claimed");
            }
        }
        // The control: the block loads and the same pawn takes the mark.
        place(&mut loose_mark, &[(8, 1, 2)]);
        let mut pawn = Pawn::default();
        step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &loose_mark);
        assert!(matches!(pawn.job, Job::Mine { .. }));
    }

    #[test]
    fn a_two_deep_hole_across_the_way_leaves_the_mark_unclaimed() {
        let mut grid = ground_over(0..16, 0..16);
        for x in 0..16 {
            for z in 0..16 {
                place(&mut grid, &[(x, -1, z)]);
            }
        }
        for z in 0..16 {
            for y in [-1, 0] {
                grid.mutator().remove(cell(5, y, z));
            }
        }
        place(&mut grid, &[(8, 1, 2)]);
        let mut marks = marks_at(&[[8, 1, 2]]);
        let mut pawn = Pawn::default();

        let action = step(
            PLAYER_PAWN,
            &mut pawn,
            standing(cell(2, 1, 2)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(holder(&marks, [8, 1, 2]), None);
    }

    #[test]
    fn a_one_deep_trench_is_walked_down_and_up() {
        let mut grid = ground_over(0..16, 0..16);
        for z in 0..16 {
            grid.mutator().remove(cell(5, 0, z));
            place(&mut grid, &[(5, -1, z)]);
        }
        place(&mut grid, &[(8, 1, 2)]);
        let mut marks = marks_at(&[[8, 1, 2]]);
        let mut pawn = Pawn::default();

        let (visited, dug) = drive(&mut pawn, &mut marks, &grid, standing(cell(2, 1, 2)));

        assert!(
            visited.contains(&cell(5, 0, 2)),
            "down into the trench: {visited:?}"
        );
        assert!(dug.is_some(), "and up out of it to dig");
    }

    #[test]
    fn equidistant_marks_go_to_the_lesser_key() {
        let mut grid = world();
        place(&mut grid, &[(6, 1, 2), (6, 1, 10)]);
        let mut marks = marks_at(&[[6, 1, 10], [6, 1, 2]]);
        let mut pawn = Pawn::default();

        step(
            PLAYER_PAWN,
            &mut pawn,
            standing(cell(6, 1, 6)),
            &mut marks,
            &grid,
        );

        let (mark, _, _) = mining_route(&pawn);
        assert_eq!(mark, cell(6, 1, 2));
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let (mut pawn, mut marks, grid, mut pose, mut action) = claimed_pillar(cell(2, 1, 2));
        let (_, route, _) = mining_route(&pawn);
        let mut visited = Vec::new();

        for _ in 0..route.len() + 2 {
            let JobAction::Walk { to } = action else {
                break;
            };
            visited.push((to.x, to.z));
            pose.feet = Vec3::new(to.x, pose.feet.y, to.z);
            action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        }

        let expected: Vec<(f32, f32)> = (3..=7).map(|x| (x as f32 + 0.5, 2.5)).collect();
        assert_eq!(visited, expected, "each waypoint's centre, in order");
        let JobAction::Dig { block, .. } = action else {
            panic!("expected the dig after the last waypoint, got {action:?}");
        };
        assert_eq!(block, cell(8, 1, 2));
        assert_eq!(pawn.job, Job::Idle, "the dig ends the job");
        assert_eq!(holder(&marks, [8, 1, 2]), None, "and frees the claim");
        assert!(
            marks.contains([8, 1, 2]),
            "the mark stays until the block goes"
        );
    }

    #[test]
    fn a_waypoint_counts_as_reached_within_the_arrive_radius() {
        let (mut pawn, mut marks, grid, _, _) = claimed_pillar(cell(2, 1, 2));
        let first = centre(cell(3, 1, 2));
        let near = |dx: f32, dy: f32| Pose {
            feet: first + Vec3::new(dx, dy, 0.0),
            yaw: 0.0,
        };

        let outside = step(
            PLAYER_PAWN,
            &mut pawn,
            near(-(ARRIVE_RADIUS + 0.05), 0.0),
            &mut marks,
            &grid,
        );
        // Half a metre above the waypoint: only the horizontal distance counts.
        let inside = step(
            PLAYER_PAWN,
            &mut pawn,
            near(-(ARRIVE_RADIUS - 0.05), 0.5),
            &mut marks,
            &grid,
        );

        assert_eq!(
            walk_target(outside).x,
            first.x,
            "still walking to the first"
        );
        assert_eq!(walk_target(inside).x, first.x + 1.0, "on to the second");
        let (_, _, next) = mining_route(&pawn);
        assert_eq!(next, 1);
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(8, 1, 2);
        // (feet, extra solid block, expected aim) around a pillar at (8, 1, 2).
        let cases = [
            ((7.5, 1.0, 2.5), None, (8.0, 1.5, 2.5)),
            ((9.5, 1.0, 2.5), None, (9.0, 1.5, 2.5)),
            ((8.5, 1.0, 1.5), None, (8.5, 1.5, 2.0)),
            ((8.5, 1.0, 3.5), None, (8.5, 1.5, 3.0)),
            ((8.5, 2.0, 2.5), None, (8.5, 2.0, 2.5)),
            // The west face is covered, so the next nearest face is the north one.
            ((7.3, 1.0, 1.5), Some((7, 1, 2)), (8.5, 1.5, 2.0)),
        ];

        for (feet, cover, expected) in cases {
            let mut grid = world();
            place(&mut grid, &[(8, 1, 2)]);
            if let Some(cover) = cover {
                place(&mut grid, &[cover]);
            }
            let mut marks = marks_at(&[[8, 1, 2]]);
            let mut pawn = Pawn::default();
            let pose = Pose {
                feet: Vec3::new(feet.0, feet.1, feet.2),
                yaw: 0.0,
            };
            let stand = Vec3::new(feet.0.floor(), feet.1, feet.2.floor());
            marks.claim([8, 1, 2], PLAYER_PAWN);
            pawn.job = Job::Mine {
                mark: block,
                route: vec![cell(stand.x as i32, stand.y as i32, stand.z as i32)],
                next: 1,
                stall: StallGuard::default(),
            };

            let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("{feet:?}: expected a dig, got {action:?}");
            };
            assert_eq!(dug, block, "{feet:?}");
            let expected = Vec3::new(expected.0, expected.1, expected.2);
            assert!(
                aim.distance(expected) < 1e-4,
                "{feet:?}: aimed at {aim}, expected {expected}"
            );
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        for dug_by_another in [false, true] {
            let (mut pawn, mut marks, mut grid, pose, _) = claimed_pillar(cell(2, 1, 2));
            if dug_by_another {
                grid.mutator().remove(cell(8, 1, 2));
                marks.block_removed([8, 1, 2]);
            } else {
                marks.toggle([8, 1, 2]);
            }

            let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

            let how = if dug_by_another { "dug" } else { "cancelled" };
            assert_eq!(action, JobAction::Wait, "{how}");
            assert_eq!(pawn.job, Job::Idle, "{how}");
            assert!(!marks.contains([8, 1, 2]), "{how}: the mark stays gone");
            assert_eq!(
                grid.is_solid_at(cell(8, 1, 2)),
                !dug_by_another,
                "{how}: cancelling digs nothing"
            );
        }
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2), (12, 1, 2)]);
        let mut marks = marks_at(&[[8, 1, 2]]);
        marks.claim([8, 1, 2], PawnId(0));
        let mut second = Pawn::default();
        let pose = standing(cell(2, 1, 2));

        let alone = step(PawnId(1), &mut second, pose, &mut marks, &grid);

        assert_eq!(alone, JobAction::Wait);
        assert_eq!(second.job, Job::Idle);
        assert_eq!(
            holder(&marks, [8, 1, 2]),
            Some(PawnId(0)),
            "the claim stands"
        );
        marks.toggle([12, 1, 2]);
        step(PawnId(1), &mut second, pose, &mut marks, &grid);
        let (mark, _, _) = mining_route(&second);
        assert_eq!(
            mark,
            cell(12, 1, 2),
            "an unclaimed mark is still open to it"
        );
        assert_eq!(holder(&marks, [12, 1, 2]), Some(PawnId(1)));
        assert_eq!(holder(&marks, [8, 1, 2]), Some(PawnId(0)));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let (mut pawn, mut marks, grid, pose, _) = claimed_pillar(cell(2, 1, 2));
        let mut first_idle = None;

        for call in 2..STALL_TICKS + 20 {
            let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
            if pawn.job == Job::Idle {
                assert_released(&pawn, &marks, action, "the stall");
                first_idle = Some(call);
                break;
            }
            assert!(
                matches!(action, JobAction::Walk { .. }),
                "call {call}: {action:?}"
            );
        }

        let call = first_idle.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS - 1..=STALL_TICKS + 2).contains(&call),
            "gave up on call {call}, expected about {STALL_TICKS}"
        );
        assert!(marks.contains([8, 1, 2]), "the mark stays for another try");
    }

    #[test]
    fn progress_toward_the_waypoint_restarts_the_stall_count() {
        let (mut pawn, mut marks, grid, pose, _) = claimed_pillar(cell(2, 1, 2));
        let closer = Pose {
            feet: pose.feet + Vec3::new(0.5, 0.0, 0.0),
            yaw: 0.0,
        };

        for _ in 0..STALL_TICKS - 20 {
            step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        }
        for _ in 0..STALL_TICKS - 20 {
            step(PLAYER_PAWN, &mut pawn, closer, &mut marks, &grid);
        }

        assert!(
            matches!(pawn.job, Job::Mine { .. }),
            "a pawn that got nearer is not stalled"
        );
        assert_eq!(holder(&marks, [8, 1, 2]), Some(PLAYER_PAWN));
        let mut gave_up = false;
        for _ in 0..STALL_TICKS + 5 {
            step(PLAYER_PAWN, &mut pawn, closer, &mut marks, &grid);
            gave_up |= pawn.job == Job::Idle;
        }
        assert!(gave_up, "and one that then stops again is");
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let (mut pawn, mut marks, mut grid, pose, _) = claimed_pillar(cell(2, 1, 2));
        grid.mutator().remove(cell(3, 0, 2));
        assert!(
            !standable(&grid, cell(3, 1, 2)),
            "setup: the first waypoint is a hole"
        );

        let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        assert_released(&pawn, &marks, action, "the hole");
        assert!(marks.contains([8, 1, 2]), "the mark stays");
    }

    /// The angle from +Z toward +X of the offset `(dx, dz)`, as the physics yaw measures it.
    fn bearing(dx: f32, dz: f32) -> f32 {
        dx.atan2(dz)
    }

    /// `angle` wrapped into `(-pi, pi]`.
    fn wrapped(angle: f32) -> f32 {
        let tau = std::f32::consts::TAU;
        let a = angle.rem_euclid(tau);
        if a > std::f32::consts::PI { a - tau } else { a }
    }

    proptest! {
        #[test]
        fn steer_turns_toward_the_target_no_faster_than_the_turn_rate(
            yaw in -7.0f32..7.0,
            dx in -10.0f32..10.0,
            dz in -10.0f32..10.0,
            dy in -3.0f32..3.0,
        ) {
            prop_assume!(dx.hypot(dz) > 0.5);
            let max_turn = TURN_RATE / TICK_HZ as f32;
            let pose = Pose { feet: Vec3::new(1.0, 2.0, 3.0), yaw };
            let error = wrapped(bearing(dx, dz) - yaw);

            let step = steer(pose, pose.feet + Vec3::new(dx, dy, dz));

            prop_assert!(step.yaw_delta.abs() <= max_turn + 1e-5, "{} past {}", step.yaw_delta, max_turn);
            if error.abs() > max_turn + 1e-4 {
                prop_assert!(
                    (step.yaw_delta - max_turn.copysign(error)).abs() < 1e-5,
                    "far off: turns at the full rate the right way, {} for error {}",
                    step.yaw_delta,
                    error
                );
            } else if error.abs() < max_turn - 1e-4 {
                prop_assert!(
                    (step.yaw_delta - error).abs() < 1e-4,
                    "close: turns exactly onto it, {} for error {}",
                    step.yaw_delta,
                    error
                );
            }
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        // Facing and bearing of the target, in degrees from +Z toward +X, and whether the
        // pawn walks.
        let cases = [
            (0.0, 0.0, true),
            (0.0, 30.0, true),
            (0.0, -30.0, true),
            (0.0, 50.0, true),
            (0.0, -50.0, true),
            (0.0, 75.0, false),
            (0.0, -75.0, false),
            (0.0, 90.0, false),
            (0.0, 180.0, false),
            (90.0, 90.0, true),
            (90.0, 0.0, false),
            (90.0, 180.0, false),
            (-90.0, -90.0, true),
            (-90.0, 0.0, false),
            (180.0, 180.0, true),
            (170.0, -170.0, true),
            (170.0, 0.0, false),
        ];

        for (facing, bearing, walks) in cases {
            let pose = Pose {
                feet: Vec3::new(4.0, 1.0, 4.0),
                yaw: f32::to_radians(facing),
            };
            let angle = f32::to_radians(bearing);
            let to = pose.feet + Vec3::new(angle.sin() * 5.0, 0.5, angle.cos() * 5.0);

            let step = steer(pose, to);

            assert_eq!(
                step.forward,
                if walks { 1.0 } else { 0.0 },
                "facing {facing}, target at {bearing}"
            );
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            (bx, bz) in (1..15i32, 1..15i32),
            height in 1..=2i32,
            (sx, sz) in (0..16i32, 0..16i32),
        ) {
            prop_assume!(bx != sx || bz != sz);
            let mut grid = world();
            for y in 1..=height {
                place(&mut grid, &[(bx, y, bz)]);
            }
            let mut marks = marks_at(&[[bx, height, bz]]);
            let mut pawn = Pawn::default();
            let mut pose = standing(cell(sx, 1, sz));

            let mut dug = None;
            for _ in 0..200 {
                match step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid) {
                    JobAction::Walk { .. } => {
                        let (_, route, next) = mining_route(&pawn);
                        pose.feet = centre(route[next]);
                    }
                    JobAction::Dig { block, aim } => {
                        dug = Some((block, aim));
                        break;
                    }
                    JobAction::Wait => {}
                }
            }

            let (block, aim) = dug.expect("a pawn on open ground reaches a dig");
            prop_assert_eq!(block, cell(bx, height, bz));
            let eye = eye_of(pose);
            let block_centre = block.as_vec3() + Vec3::splat(0.5);
            prop_assert!(eye.distance(block_centre) <= MINE_REACH, "eye {} to block {}", eye, block_centre);
            prop_assert!(eye.distance(aim) <= MINE_REACH, "eye {} to aim {}", eye, aim);
        }
    }

    #[test]
    fn steer_ignores_a_target_closer_than_the_minimum_distance_and_follows_one_at_it() {
        let pose = Pose {
            feet: Vec3::ZERO,
            yaw: 0.0,
        };
        let most = TURN_RATE / TICK_HZ as f32;
        let still = WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };

        let below = steer(pose, Vec3::new(MIN_STEER_DISTANCE * 0.9, 0.0, 0.0));
        let at = steer(pose, Vec3::new(MIN_STEER_DISTANCE, 0.0, 0.0));
        let above = steer(pose, Vec3::new(MIN_STEER_DISTANCE * 10.0, 0.0, 0.0));
        let on_it = steer(pose, Vec3::ZERO);

        assert_eq!(below, still);
        assert_eq!(on_it, still);
        for step in [at, above] {
            assert_eq!(
                step,
                WalkStep {
                    yaw_delta: most,
                    forward: 0.0
                },
                "a target due east turns at the full rate and is not walked to yet"
            );
        }
    }

    #[test]
    fn a_stand_cell_reaches_two_above_the_block_and_no_further() {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2), (7, 1, 2), (7, 2, 2)]);
        let mut taller = world();
        place(&mut taller, &[(8, 1, 2), (7, 1, 2), (7, 2, 2), (7, 3, 2)]);
        let block = cell(8, 1, 2);

        assert!(is_stand_cell(&grid, block, cell(7, 3, 2)), "feet two up");
        assert!(
            !is_stand_cell(&taller, block, cell(7, 4, 2)),
            "feet three up is out of reach"
        );
        assert!(
            !is_stand_cell(&grid, block, cell(8, 2, 2)),
            "never the cell on top"
        );
    }

    #[test]
    fn the_nearest_mark_is_the_one_nearer_the_pawn_whichever_side_it_lies() {
        let mut grid = world();
        place(&mut grid, &[(2, 1, 10), (12, 1, 10)]);
        let mut marks = marks_at(&[[2, 1, 10], [12, 1, 10]]);
        let mut pawn = Pawn::default();

        step(
            PLAYER_PAWN,
            &mut pawn,
            standing(cell(10, 1, 10)),
            &mut marks,
            &grid,
        );

        let (mark, _, _) = mining_route(&pawn);
        assert_eq!(mark, cell(12, 1, 10), "two away, not eight");
    }

    /// Ground over x -4..16 and z 0..16, with a marked pillar at (-3, 1, z) for each `z` on the
    /// island at x -4..=-2, a one-cell gap from the rest.
    fn island_world(zs: std::ops::RangeInclusive<i32>) -> (VoxelGrid, MineMarks) {
        let mut grid = world();
        let mut marks = MineMarks::default();
        for x in -4..=-2 {
            for z in 0..16 {
                place(&mut grid, &[(x, 0, z)]);
            }
        }
        for z in zs {
            place(&mut grid, &[(-3, 1, z)]);
            marks.toggle([-3, 1, z]);
        }
        (grid, marks)
    }

    #[test]
    fn the_search_resumes_after_the_marks_it_tried_and_gives_the_cursor_up_when_none_remain() {
        let (mut grid, mut marks) = island_world(3..=9);
        place(&mut grid, &[(13, 1, 6)]);
        marks.toggle([13, 1, 6]);
        let mut pawn = Pawn::default();
        let pose = standing(cell(2, 1, 6));

        let first = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(first, JobAction::Wait);
        assert_eq!(
            pawn.search_cursor,
            Some([-3, 1, 4]),
            "the fourth nearest was the last tried"
        );
        let second = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        assert!(
            matches!(second, JobAction::Walk { .. }),
            "the next four tried begin with the fifth, and the reachable mark is the eighth: {second:?}"
        );
        assert_eq!(mining_route(&pawn).0, cell(13, 1, 6));
        assert_eq!(pawn.search_cursor, None, "a claim ends the search");

        let (grid, mut marks) = island_world(5..=7);
        let mut pawn = Pawn::default();
        let few = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);
        assert_eq!(few, JobAction::Wait);
        assert_eq!(
            pawn.search_cursor, None,
            "every mark was tried, so the next tick starts over"
        );
    }

    /// A pawn that has claimed the pillar at (8, 1, 2), with `(0, 1, 0)` as its first waypoint.
    fn walking_to_the_corner() -> (Pawn, MineMarks, VoxelGrid) {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2)]);
        let mut marks = marks_at(&[[8, 1, 2]]);
        marks.claim([8, 1, 2], PLAYER_PAWN);
        let pawn = Pawn {
            job: Job::Mine {
                mark: cell(8, 1, 2),
                route: vec![cell(0, 1, 0), cell(5, 1, 0)],
                next: 0,
                stall: StallGuard::default(),
            },
            ..Pawn::default()
        };
        (pawn, marks, grid)
    }

    fn stall_of(pawn: &Pawn) -> StallGuard {
        match &pawn.job {
            Job::Mine { stall, .. } => *stall,
            Job::Idle => panic!("the pawn has no job"),
        }
    }

    /// A pose `distance` metres west of the centre of cell (0, 1, 0).
    fn from_the_corner(distance: f32) -> Pose {
        Pose {
            feet: Vec3::new(0.5 - distance, 1.0, 0.5),
            yaw: 0.0,
        }
    }

    #[test]
    fn the_stall_guard_counts_only_ticks_that_get_no_nearer() {
        let (mut pawn, mut marks, grid) = walking_to_the_corner();
        let mut guard_after = |distance: f32| {
            step(
                PLAYER_PAWN,
                &mut pawn,
                from_the_corner(distance),
                &mut marks,
                &grid,
            );
            stall_of(&pawn)
        };

        let first = guard_after(1.0);
        let same = guard_after(1.0);
        let farther = guard_after(1.25);
        let nearer = guard_after(0.5);

        assert_eq!((first.best_distance, first.stalled_ticks), (1.0, 0));
        assert_eq!((same.best_distance, same.stalled_ticks), (1.0, 1));
        assert_eq!((farther.best_distance, farther.stalled_ticks), (1.0, 2));
        assert_eq!((nearer.best_distance, nearer.stalled_ticks), (0.5, 0));
    }

    #[test]
    fn getting_nearer_by_exactly_the_progress_epsilon_is_not_progress() {
        let (mut pawn, mut marks, grid) = walking_to_the_corner();
        let edge = 1.0 - PROGRESS_EPSILON;
        let pose = from_the_corner(edge);
        assert_eq!(
            horizontal_distance(pose.feet, cell(0, 1, 0)),
            edge,
            "setup: the pose is exactly the epsilon nearer"
        );
        if let Job::Mine { stall, .. } = &mut pawn.job {
            *stall = StallGuard {
                best_distance: 1.0,
                stalled_ticks: 5,
            };
        }

        step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        let guard = stall_of(&pawn);
        assert_eq!((guard.best_distance, guard.stalled_ticks), (1.0, 6));
    }

    /// A change to the world that ends a claimed job.
    type Change = fn(&mut VoxelGrid, &mut MineMarks);

    #[test]
    fn each_reason_alone_ends_the_job_before_the_pawn_takes_another_step() {
        let cancelled = |_: &mut VoxelGrid, marks: &mut MineMarks| {
            marks.toggle([8, 1, 2]);
        };
        let removed = |grid: &mut VoxelGrid, _: &mut MineMarks| {
            grid.mutator().remove(cell(8, 1, 2));
        };
        let buried = |grid: &mut VoxelGrid, _: &mut MineMarks| {
            place(
                grid,
                &[(7, 1, 2), (9, 1, 2), (8, 1, 1), (8, 1, 3), (8, 2, 2)],
            );
        };
        let reasons: [(&str, Change); 3] = [
            ("the mark is cancelled", cancelled),
            ("the block is gone from the grid", removed),
            ("the block is walled in", buried),
        ];

        for (why, change) in reasons {
            let (mut pawn, mut marks, mut grid, pose, _) = claimed_pillar(cell(2, 1, 2));
            change(&mut grid, &mut marks);

            let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

            assert_eq!(action, JobAction::Wait, "{why}");
            assert_eq!(pawn.job, Job::Idle, "{why}");
            assert_eq!(holder_if_marked(&marks, [8, 1, 2]), None, "{why}");
        }
    }

    /// Who holds `pos`, or `None` when it is not marked or not held.
    fn holder_if_marked(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(marked, _)| *marked == pos)
            .and_then(|(_, mark)| mark.claimed_by)
    }

    #[test]
    fn a_pawn_close_to_a_face_digs_the_top_when_its_eye_is_level_with_it() {
        let mut grid = world();
        place(&mut grid, &[(8, 1, 2)]);
        let mut marks = marks_at(&[[8, 1, 2]]);
        marks.claim([8, 1, 2], PLAYER_PAWN);
        let mut pawn = Pawn {
            job: Job::Mine {
                mark: cell(8, 1, 2),
                route: vec![cell(7, 1, 2)],
                next: 1,
                stall: StallGuard::default(),
            },
            ..Pawn::default()
        };
        let pose = Pose {
            feet: Vec3::new(7.9, 1.0, 2.5),
            yaw: 0.0,
        };

        let action = step(PLAYER_PAWN, &mut pawn, pose, &mut marks, &grid);

        let JobAction::Dig { aim, .. } = action else {
            panic!("expected a dig, got {action:?}");
        };
        assert!(
            aim.distance(Vec3::new(8.5, 2.0, 2.5)) < 1e-4,
            "the eye at {} is nearer the top face than the west one, aimed at {aim}",
            eye_of(pose)
        );
    }
}
