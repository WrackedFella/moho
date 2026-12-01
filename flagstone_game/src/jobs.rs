//! What an idle pawn does on its own: take a marked block, walk to it and dig it.

use std::f32::consts::{FRAC_PI_3, PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::inventory::Inventory;
use crate::pawn::{MineOutcome, Pawn, PawnId, TOOL_SLOT};
use crate::routing;

/// How close, horizontally, the feet must be to a waypoint's centre to have reached it, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint before the pawn gives up its claim.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = TAU;

/// Marks tried for a route in one tick; the rest wait for the next.
const MAX_ROUTE_ATTEMPTS: usize = 4;

/// Within this angle of facing the target a pawn walks; beyond it, it turns in place.
const FACING_CONE: f32 = FRAC_PI_3;

/// The least a walk must close on its waypoint, in metres, to count as progress.
const PROGRESS: f32 = 1e-4;

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// Tracks whether a walk toward a waypoint is making progress.
#[derive(Clone, Debug, PartialEq)]
pub struct StallGuard {
    best_distance: f32,
    ticks: u32,
}

impl Default for StallGuard {
    fn default() -> Self {
        Self {
            best_distance: f32::INFINITY,
            ticks: 0,
        }
    }
}

impl StallGuard {
    /// Records this tick's distance to the waypoint; true once [`STALL_TICKS`] ticks have
    /// passed without getting closer than the best so far.
    fn stalled(&mut self, distance: f32) -> bool {
        if distance < self.best_distance - PROGRESS {
            self.best_distance = distance;
            self.ticks = 0;
            false
        } else {
            self.ticks += 1;
            self.ticks >= STALL_TICKS
        }
    }
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking `route` to a cell it can dig `mark` from, then digging it.
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        /// The waypoint being walked to; past the end of `route`, the pawn is at the stand cell.
        next: usize,
        stall: StallGuard,
    },
}

/// Where a pawn is: the feet, the eye the dig starts from and the facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub eye: Vec3,
    /// Facing in radians; 0 faces +Z and positive turns toward +X.
    pub yaw: f32,
}

/// What the pawn does this tick, for the game to apply through the pawn's own actions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward the centre of a waypoint cell.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming at `aim`, a point on its exposed face.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// How to move the character this tick to head for a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Turn this tick, in radians; positive turns from +Z toward +X.
    pub yaw_delta: f32,
    /// Forward axis, 0 to 1.
    pub forward: f32,
}

/// Advances `pawn`'s job one tick. `id` is the pawn's identity on the marks it claims.
///
/// Idle: claims the nearest reachable unclaimed mark with an exposed face, equips the tool and
/// starts walking to a cell it can dig from. Mining: follows the route, digs from the stand cell,
/// and lets go of the claim, leaving the mark, when the route breaks or the walk stalls.
pub fn step(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if pawn.job == Job::Idle && !claim_nearest(pawn, id, pose, marks, grid) {
        return JobAction::Wait;
    }
    follow(pawn, pose, marks, grid)
}

/// How to turn and walk from `pose` to head for `to`: turn toward it at [`TURN_RATE`], and walk
/// at full speed only once within 60 degrees of facing it.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.feet.x, to.z - pose.feet.z);
    if dx.hypot(dz) < f32::EPSILON {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let error = (dx.atan2(dz) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let most_turn = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: error.clamp(-most_turn, most_turn),
        forward: if error.abs() <= FACING_CONE { 1.0 } else { 0.0 },
    }
}

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// The centre of the cell a waypoint names, at the height of its floor.
fn centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn is_exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    FACES.iter().any(|&face| !grid.is_solid_at(block + face))
}

/// Whether a pawn standing in `cell` can dig `block`: a cell in one of the eight columns
/// around it, never its own, and from one below to two above it, so the dig is always inside
/// the mining reach and the pawn never digs the ground out from under itself.
fn can_dig_from(grid: &VoxelGrid, cell: BlockPos, block: BlockPos) -> bool {
    (cell.x - block.x).abs() <= 1
        && (cell.z - block.z).abs() <= 1
        && (cell.x != block.x || cell.z != block.z)
        && (block.y - 1..=block.y + 2).contains(&cell.y)
        && routing::standable(grid, cell)
}

/// The centre of the exposed face of `block` nearest `eye`.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    let middle = block.as_vec3() + Vec3::splat(0.5);
    FACES
        .iter()
        .filter(|&&face| !grid.is_solid_at(block + face))
        .map(|&face| middle + face.as_vec3() * 0.5)
        .min_by(|a, b| a.distance(eye).total_cmp(&b.distance(eye)))
}

/// Ends the dig `block`'s job just made: the pawn goes idle and lets go of the mark. A dig
/// that removed something puts its yield into the colony's `stock` and drops the mark of the
/// block it removed, which may be a neighbour of `block` on a slope, directly rather than
/// waiting for the removal event to drain.
pub fn finish_dig(
    pawn: &mut Pawn,
    marks: &mut MineMarks,
    stock: &mut Inventory,
    block: BlockPos,
    outcome: Option<&MineOutcome>,
) {
    pawn.job = Job::Idle;
    marks.release(block.to_array());
    let Some(outcome) = outcome else {
        return;
    };
    if let Some(yielded) = outcome.yield_ {
        stock.add(yielded.resource_id, yielded.amount);
    }
    marks.block_removed(outcome.block_pos.to_array());
}

/// Takes the nearest unclaimed mark with an exposed face that routes to a cell it can be dug
/// from, trying at most [`MAX_ROUTE_ATTEMPTS`] marks; true when a job started.
fn claim_nearest(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> bool {
    let here = routing::feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .into_iter()
        .map(BlockPos::from_array)
        .filter(|&block| is_exposed(grid, block))
        .collect();
    candidates.sort_by_key(|&block| (here - block).length_squared());
    for block in candidates.into_iter().take(MAX_ROUTE_ATTEMPTS) {
        let Some(route) = routing::route(
            grid,
            here,
            |cell| can_dig_from(grid, cell, block),
            block,
            routing::ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        marks.claim(block.to_array(), id);
        tracing::info!(pawn = id.0, block = ?block.to_array(), waypoints = route.len(), "pawn claimed mark");
        pawn.select_slot(TOOL_SLOT);
        pawn.job = Job::Mine {
            mark: block,
            route,
            next: 0,
            stall: StallGuard::default(),
        };
        return true;
    }
    false
}

/// Advances a mining job: on to the next waypoint, a walk toward it, or the dig. Gives the
/// claim up, leaving the mark, when the route has broken or the walk has stalled.
fn follow(pawn: &mut Pawn, pose: Pose, marks: &mut MineMarks, grid: &VoxelGrid) -> JobAction {
    let Job::Mine {
        mark,
        route,
        mut next,
        mut stall,
    } = std::mem::take(&mut pawn.job)
    else {
        return JobAction::Wait;
    };
    let key = mark.to_array();
    if !marks.contains(key) {
        tracing::debug!(block = ?key, "mark is gone; the job ends");
        return JobAction::Wait;
    }
    while let Some(&waypoint) = route.get(next)
        && horizontal(pose.feet, centre(waypoint)) <= ARRIVE_RADIUS
    {
        next += 1;
        stall = StallGuard::default();
    }
    let action = if let Some(&waypoint) = route.get(next) {
        if !routing::standable(grid, waypoint) {
            tracing::warn!(block = ?key, waypoint = ?waypoint.to_array(), "waypoint no longer standable; releasing mark");
            marks.release(key);
            return JobAction::Wait;
        }
        if stall.stalled(horizontal(pose.feet, centre(waypoint))) {
            tracing::warn!(block = ?key, waypoint = ?waypoint.to_array(), "walk stalled; releasing mark");
            marks.release(key);
            return JobAction::Wait;
        }
        JobAction::Walk {
            to: centre(waypoint),
        }
    } else {
        let Some(aim) = nearest_exposed_face(grid, mark, pose.eye) else {
            tracing::debug!(block = ?key, "mark has no exposed face; releasing it");
            marks.release(key);
            return JobAction::Wait;
        };
        JobAction::Dig { block: mark, aim }
    };
    pawn.job = Job::Mine {
        mark,
        route,
        next,
        stall,
    };
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    /// The capsule centre's height above the feet.
    const EYE: f32 = 1.15;
    const ME: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn pose_at(x: f32, y: f32, z: f32, yaw: f32) -> Pose {
        Pose {
            feet: Vec3::new(x, y, z),
            eye: Vec3::new(x, y + EYE, z),
            yaw,
        }
    }

    fn standing_in(at: BlockPos) -> Pose {
        pose_at(at.x as f32 + 0.5, at.y as f32, at.z as f32 + 0.5, 0.0)
    }

    fn floor(size: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..size {
            for z in 0..size {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn place(grid: &mut VoxelGrid, at: BlockPos) {
        grid.mutator().place(at, 1, None);
    }

    /// Solid ground and a pillar block on it at `(x, 1, z)`.
    fn pillar(grid: &mut VoxelGrid, x: i32, z: i32) -> [i32; 3] {
        place(grid, cell(x, 1, z));
        [x, 1, z]
    }

    /// A pillar at `(x, 1, z)` inside a two-block wall two cells away on every side, so no
    /// cell it could be dug from can be walked to.
    fn walled_pillar(grid: &mut VoxelGrid, x: i32, z: i32) -> [i32; 3] {
        for dx in -2..=2_i32 {
            for dz in -2..=2_i32 {
                if dx.abs().max(dz.abs()) == 2 {
                    place(grid, cell(x + dx, 1, z + dz));
                    place(grid, cell(x + dx, 2, z + dz));
                }
            }
        }
        pillar(grid, x, z)
    }

    fn marked(cells: &[[i32; 3]]) -> MineMarks {
        let mut marks = MineMarks::default();
        for &at in cells {
            marks.toggle(at);
        }
        marks
    }

    fn claimed_by(marks: &MineMarks, at: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(pos, _)| *pos == at)
            .expect("the block is marked")
            .1
            .claimed_by
    }

    fn arrived_at(pawn: &Pawn, to: Vec3) -> Pose {
        let Job::Mine { route, next, .. } = &pawn.job else {
            panic!("the pawn is not mining: {:?}", pawn.job);
        };
        pose_at(to.x, route[*next].y as f32, to.z, 0.0)
    }

    /// Plays the job from `pose`, teleporting the pawn to each waypoint it walks to, until it
    /// digs (returning the dig and where the pawn stood) or waits.
    fn walk_to_the_dig(
        pawn: &mut Pawn,
        mut pose: Pose,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
    ) -> Option<(BlockPos, Vec3, Pose)> {
        for _ in 0..300 {
            match step(pawn, ME, pose, marks, grid) {
                JobAction::Wait => return None,
                JobAction::Walk { to } => pose = arrived_at(pawn, to),
                JobAction::Dig { block, aim } => return Some((block, aim, pose)),
            }
        }
        panic!("the pawn neither dug nor gave up in 300 ticks");
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = floor(16);
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();

        let action = step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = VoxelGrid::new(16);
        for x in 0..16 {
            for y in 0..=2 {
                for z in 0..16 {
                    place(&mut grid, cell(x, y, z));
                }
            }
        }
        let buried = [8, 1, 8];
        let mut marks = marked(&[buried]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, standing_in(cell(2, 3, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, buried), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = floor(16);
        let near = pillar(&mut grid, 6, 2);
        let far = pillar(&mut grid, 1, 14);
        assert!(far < near, "the far mark has the smaller key");
        let mut marks = marked(&[far, near]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        assert_eq!(pawn.equipped_tool, None);

        let action = step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        let JobAction::Walk { to } = action else {
            panic!("expected a walk, got {action:?}");
        };
        assert!(
            (to.x - 3.5).abs() < 1e-4 && (to.z - 2.5).abs() < 1e-4,
            "{to:?}"
        );
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
        let Job::Mine {
            mark, route, next, ..
        } = &pawn.job
        else {
            panic!("the pawn did not start mining: {:?}", pawn.job);
        };
        assert_eq!(*mark, cell(6, 1, 2));
        assert_eq!(*route, [cell(3, 1, 2), cell(4, 1, 2), cell(5, 1, 2)]);
        assert_eq!(*next, 0);
        assert_eq!(claimed_by(&marks, near), Some(ME));
        assert_eq!(claimed_by(&marks, far), None, "one mark at a time");
    }

    #[test]
    fn equally_near_marks_go_to_the_lower_key() {
        let mut grid = floor(16);
        let lower = pillar(&mut grid, 4, 2);
        let higher = pillar(&mut grid, 12, 2);
        let mut marks = marked(&[higher, lower]);
        let mut pawn = Pawn::default();

        step(&mut pawn, ME, standing_in(cell(8, 1, 2)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, lower), Some(ME));
        assert_eq!(claimed_by(&marks, higher), None);
    }

    #[test]
    fn an_unroutable_nearer_mark_is_skipped_for_a_reachable_one() {
        let mut grid = floor(24);
        let walled = walled_pillar(&mut grid, 8, 8);
        let open = pillar(&mut grid, 20, 20);
        let mut marks = marked(&[walled, open]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        assert_eq!(claimed_by(&marks, walled), None);
        assert_eq!(claimed_by(&marks, open), Some(ME));
    }

    #[test]
    fn at_most_four_routes_are_tried_in_a_tick() {
        let mut grid = floor(32);
        let walled =
            [(7, 7), (7, 15), (15, 7), (15, 15)].map(|(x, z)| walled_pillar(&mut grid, x, z));
        let open = pillar(&mut grid, 28, 28);

        let mut three_then_open = marked(&[walled[0], walled[1], walled[2], open]);
        let mut early = Pawn::default();
        let found = step(
            &mut early,
            ME,
            standing_in(cell(2, 1, 2)),
            &mut three_then_open,
            &grid,
        );
        let mut four_then_open = marked(&[walled[0], walled[1], walled[2], walled[3], open]);
        let mut late = Pawn::default();
        let starved = step(
            &mut late,
            ME,
            standing_in(cell(2, 1, 2)),
            &mut four_then_open,
            &grid,
        );

        assert!(
            matches!(found, JobAction::Walk { .. }),
            "the fourth route is still tried: {found:?}"
        );
        assert_eq!(claimed_by(&three_then_open, open), Some(ME));
        assert_eq!(starved, JobAction::Wait, "the fifth route waits a tick");
        assert_eq!(late.job, Job::Idle);
        assert_eq!(claimed_by(&four_then_open, open), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 6, 2);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = standing_in(cell(2, 1, 2));
        let mut walked = Vec::new();

        let dug = loop {
            match step(&mut pawn, ME, pose, &mut marks, &grid) {
                JobAction::Walk { to } => {
                    walked.push(to);
                    pose = arrived_at(&pawn, to);
                }
                JobAction::Dig { block, aim } => break (block, aim, pose),
                JobAction::Wait => panic!("the pawn gave up after {walked:?}"),
            }
            assert!(walked.len() < 20, "never arrived: {walked:?}");
        };

        let centres: Vec<(f32, f32)> = walked.iter().map(|to| (to.x, to.z)).collect();
        assert_eq!(centres, [(3.5, 2.5), (4.5, 2.5), (5.5, 2.5)]);
        let (dug_block, _aim, stood) = dug;
        assert_eq!(dug_block, cell(6, 1, 2));
        assert_eq!(stood.feet, Vec3::new(5.5, 1.0, 2.5));
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let from_the_west = (cell(2, 1, 8), Vec3::new(8.0, 1.5, 8.5));
        let from_the_east = (cell(14, 1, 8), Vec3::new(9.0, 1.5, 8.5));
        let from_the_south = (cell(8, 1, 2), Vec3::new(8.5, 1.5, 8.0));
        let from_the_north = (cell(8, 1, 14), Vec3::new(8.5, 1.5, 9.0));

        for (start, face_centre) in [from_the_west, from_the_east, from_the_south, from_the_north] {
            let mut grid = floor(16);
            let block = pillar(&mut grid, 8, 8);
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();

            let (dug, aim, _) = walk_to_the_dig(&mut pawn, standing_in(start), &mut marks, &grid)
                .expect("the pillar can be dug");

            assert_eq!(dug, cell(8, 1, 8), "from {start}");
            assert!(
                aim.distance(face_centre) < 1e-4,
                "from {start}: aimed at {aim}"
            );
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        type Vanish = fn(&mut MineMarks, &mut VoxelGrid, [i32; 3]);
        let cancelled: Vanish = |marks, _, block| {
            marks.toggle(block);
        };
        let dug_by_another: Vanish = |marks, grid, block| {
            grid.mutator().remove(cell(block[0], block[1], block[2]));
            marks.block_removed(block);
        };

        for (name, vanish) in [("cancelled", cancelled), ("dug by another", dug_by_another)] {
            let mut grid = floor(16);
            let block = pillar(&mut grid, 12, 2);
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();
            let first = step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);
            assert!(matches!(first, JobAction::Walk { .. }), "{name}: {first:?}");
            vanish(&mut marks, &mut grid, block);

            let action = step(&mut pawn, ME, standing_in(cell(3, 1, 2)), &mut marks, &grid);

            assert_eq!(action, JobAction::Wait, "{name}: the pawn stops walking");
            assert_eq!(pawn.job, Job::Idle, "{name}");
            assert!(!marks.contains(block), "{name}: the mark stays gone");
        }
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 6, 2);
        let mut marks = marked(&[block]);
        marks.claim(block, PawnId(1));
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(
            claimed_by(&marks, block),
            Some(PawnId(1)),
            "the first claim stands"
        );
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 12, 2);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let stuck = standing_in(cell(2, 1, 2));
        let mut gave_up_at = None;

        for tick in 0..STALL_TICKS + 10 {
            if step(&mut pawn, ME, stuck, &mut marks, &grid) == JobAction::Wait {
                gave_up_at = Some(tick);
                break;
            }
        }

        let tick = gave_up_at.expect("the pawn gave up on a walk that went nowhere");
        assert!(
            (STALL_TICKS - 5..=STALL_TICKS + 5).contains(&tick),
            "gave up at tick {tick}, not after about {STALL_TICKS}"
        );
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains(block), "the mark stays");
        assert_eq!(claimed_by(&marks, block), None, "and is free to take again");
    }

    #[test]
    fn a_walk_that_keeps_progressing_is_not_a_stall() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 12, 2);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = standing_in(cell(2, 1, 2));
        let mut ticks = 0;

        // A slow walker: 0.005 m a tick, so every waypoint takes more than the stall window.
        let dug = loop {
            ticks += 1;
            match step(&mut pawn, ME, pose, &mut marks, &grid) {
                JobAction::Walk { to } => {
                    let toward = Vec3::new(to.x - pose.feet.x, 0.0, to.z - pose.feet.z);
                    pose.feet += toward.normalize_or_zero() * 0.005;
                    pose.eye = pose.feet + Vec3::Y * EYE;
                }
                JobAction::Dig { block, .. } => break block,
                JobAction::Wait => {
                    panic!("gave up on a walk that was making progress, tick {ticks}")
                }
            }
            assert!(ticks < 5000, "never arrived");
        };

        assert_eq!(dug, cell(12, 1, 2));
        assert!(
            ticks > 3 * STALL_TICKS,
            "each waypoint took longer than the stall window: {ticks} ticks"
        );
    }

    #[test]
    fn a_waypoint_counts_as_reached_inside_the_arrive_radius_only() {
        let first_action = |distance: f32| {
            let mut grid = floor(16);
            let block = pillar(&mut grid, 12, 2);
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();
            step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);
            let near_the_waypoint = pose_at(3.5 - distance, 1.0, 2.5, 0.0);
            step(&mut pawn, ME, near_the_waypoint, &mut marks, &grid)
        };

        let inside = first_action(0.3);
        let outside = first_action(0.4);

        let JobAction::Walk { to: onward } = inside else {
            panic!("{inside:?}");
        };
        let JobAction::Walk { to: same } = outside else {
            panic!("{outside:?}");
        };
        assert!(
            (onward.x - 4.5).abs() < 1e-4,
            "0.3 m away has arrived: {onward:?}"
        );
        assert!((same.x - 3.5).abs() < 1e-4, "0.4 m away has not: {same:?}");
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 12, 2);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let pose = standing_in(cell(2, 1, 2));
        let first = step(&mut pawn, ME, pose, &mut marks, &grid);
        assert!(matches!(first, JobAction::Walk { .. }), "{first:?}");
        let Job::Mine { route, next, .. } = &pawn.job else {
            panic!("not mining: {:?}", pawn.job);
        };
        let ahead = route[*next];
        grid.mutator().remove(ahead - BlockPos::Y);

        let action = step(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains(block), "the mark stays");
        assert_eq!(claimed_by(&marks, block), None);
    }

    #[test]
    fn every_stand_cell_is_within_the_mining_reach() {
        proptest!(|(
            heights in proptest::collection::vec(0u8..4, 64),
            mark_at in (0usize..8, 0usize..8),
            start_at in (0usize..8, 0usize..8),
        )| {
            let mut grid = VoxelGrid::new(16);
            for x in 0..8usize {
                for z in 0..8usize {
                    for y in 0..=i32::from(heights[x * 8 + z]) {
                        place(&mut grid, cell(x as i32, y, z as i32));
                    }
                }
            }
            let top = |(x, z): (usize, usize)| i32::from(heights[x * 8 + z]);
            let block = [mark_at.0 as i32, top(mark_at), mark_at.1 as i32];
            let start = cell(start_at.0 as i32, top(start_at) + 1, start_at.1 as i32);
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();

            let dug = walk_to_the_dig(&mut pawn, standing_in(start), &mut marks, &grid);

            if let Some((dug_block, aim, stood)) = dug {
                let centre = Vec3::new(dug_block.x as f32 + 0.5, dug_block.y as f32 + 0.5, dug_block.z as f32 + 0.5);
                prop_assert!(stood.eye.distance(centre) <= MINE_REACH, "block centre {} m away", stood.eye.distance(centre));
                prop_assert!(stood.eye.distance(aim) <= MINE_REACH, "aim point {} m away", stood.eye.distance(aim));
            }
        });
    }

    fn steer_from_yaw(yaw: f32, to: Vec3) -> WalkStep {
        steer(pose_at(0.0, 1.0, 0.0, yaw), to)
    }

    fn per_tick_limit() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let limit = per_tick_limit();
        let right = steer_from_yaw(0.0, Vec3::new(10.0, 1.0, 0.0));
        let left = steer_from_yaw(0.0, Vec3::new(-10.0, 1.0, 0.0));
        let behind = steer_from_yaw(0.0, Vec3::new(0.0, 1.0, -10.0));
        let near_straight = steer_from_yaw(0.0, Vec3::new(10.0 * 0.01_f32.tan(), 1.0, 10.0));
        let across_the_seam = steer_from_yaw(
            3.0,
            Vec3::new(-10.0 * 3.0_f32.sin(), 1.0, 10.0 * 3.0_f32.cos()),
        );
        let ahead_already = steer_from_yaw(
            0.5,
            Vec3::new(0.5_f32.sin() * 10.0, 1.0, 0.5_f32.cos() * 10.0),
        );

        assert!((right.yaw_delta - limit).abs() < 1e-5, "{right:?}");
        assert!((left.yaw_delta + limit).abs() < 1e-5, "{left:?}");
        assert!((behind.yaw_delta.abs() - limit).abs() < 1e-5, "{behind:?}");
        assert!(
            (near_straight.yaw_delta - 0.01).abs() < 1e-4,
            "a turn smaller than the limit is not overshot: {near_straight:?}"
        );
        assert!(
            across_the_seam.yaw_delta > 0.0,
            "from 3.0 rad to just past -pi the short way round is increasing: {across_the_seam:?}"
        );
        assert!(across_the_seam.yaw_delta <= limit + 1e-5);
        assert!(ahead_already.yaw_delta.abs() < 1e-4, "{ahead_already:?}");
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let straight = steer_from_yaw(0.0, Vec3::new(0.0, 1.0, 10.0));
        let off_by_30 = steer_from_yaw(0.0, Vec3::new(5.0, 1.0, 5.0 * 3.0_f32.sqrt()));
        let off_by_90 = steer_from_yaw(0.0, Vec3::new(10.0, 1.0, 0.0));
        let behind = steer_from_yaw(0.0, Vec3::new(0.0, 1.0, -10.0));
        let at = |degrees: f32| {
            let angle = degrees.to_radians();
            steer_from_yaw(0.0, Vec3::new(10.0 * angle.sin(), 1.0, 10.0 * angle.cos()))
        };

        assert_eq!(straight.forward, 1.0);
        assert_eq!(off_by_30.forward, 1.0);
        assert_eq!(at(55.0).forward, 1.0, "inside the 60 degree cone");
        assert_eq!(at(65.0).forward, 0.0, "outside the cone, turns in place");
        assert_eq!(at(-55.0).forward, 1.0, "the cone is symmetric");
        assert_eq!(at(-65.0).forward, 0.0);
        assert_eq!(off_by_90.forward, 0.0, "turns in place");
        assert_eq!(behind.forward, 0.0, "turns in place");
        assert!(
            off_by_90.yaw_delta > 0.0,
            "and the turn is toward the target"
        );
    }

    #[test]
    fn a_pawn_on_negative_ground_walks_to_cell_centres_and_digs() {
        let mut grid = VoxelGrid::new(16);
        for x in -4..4 {
            for z in -4..4 {
                place(&mut grid, cell(x, 0, z));
            }
        }
        let block = pillar(&mut grid, -4, -2);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let start = pose_at(-0.5, 1.0, -0.5, 0.0);

        let first = step(&mut pawn, ME, start, &mut marks, &grid);

        let JobAction::Walk { to } = first else {
            panic!("expected a walk, got {first:?}");
        };
        let Job::Mine { route, .. } = &pawn.job else {
            panic!("not mining: {:?}", pawn.job);
        };
        assert_eq!(claimed_by(&marks, block), Some(ME));
        assert_eq!(
            (to.x, to.z),
            (route[0].x as f32 + 0.5, route[0].z as f32 + 0.5),
            "the waypoint is the centre of its cell"
        );
        assert_eq!(
            (route[0] - cell(-1, 1, -1)).abs().x + (route[0] - cell(-1, 1, -1)).abs().z,
            1,
            "the route starts beside cell (-1, 1, -1): {route:?}"
        );
        let (dug, _, stood) =
            walk_to_the_dig(&mut Pawn::default(), start, &mut marks_for(block), &grid)
                .expect("the block can be dug");
        let stood_in = crate::routing::feet_cell(stood.feet);
        assert_eq!(dug, cell(-4, 1, -2));
        assert!(
            (stood_in.x - dug.x).abs() <= 1 && (stood_in.z - dug.z).abs() <= 1,
            "dug from {stood_in}"
        );
    }

    fn marks_for(block: [i32; 3]) -> MineMarks {
        marked(&[block])
    }

    #[test]
    fn a_pawn_in_mid_air_claims_nothing_and_waits() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 6, 2);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, standing_in(cell(2, 6, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, block), None);
        assert!(marks.contains(block));
    }

    #[test]
    fn finishing_a_dig_ends_the_job_stocks_the_yield_and_drops_the_removed_mark() {
        use crate::inventory::ResourceYield;
        let mark = [6, 1, 2];
        let neighbour = [6, 0, 2];
        let removed = |at: [i32; 3], resource: Option<u32>| MineOutcome {
            block_pos: BlockPos::from_array(at),
            old_material_id: 1,
            distance: 2.0,
            yield_: resource.map(|resource_id| ResourceYield {
                resource_id,
                amount: 1,
            }),
        };
        let claimed = || {
            let mut pawn = Pawn::default();
            let mut marks = marked(&[mark, neighbour]);
            marks.claim(mark, ME);
            pawn.job = Job::Mine {
                mark: BlockPos::from_array(mark),
                route: Vec::new(),
                next: 0,
                stall: StallGuard::default(),
            };
            (pawn, marks)
        };

        let (mut pawn, mut marks) = claimed();
        let mut stock = Inventory::default();
        finish_dig(
            &mut pawn,
            &mut marks,
            &mut stock,
            BlockPos::from_array(mark),
            Some(&removed(mark, Some(7))),
        );
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(stock.count(7), 1);
        assert!(!marks.contains(mark), "the dug block's mark is dropped");
        assert!(marks.contains(neighbour));
        assert!(pawn.inventory.is_empty(), "the colony gets the yield");

        let (mut pawn, mut marks) = claimed();
        let mut stock = Inventory::default();
        finish_dig(
            &mut pawn,
            &mut marks,
            &mut stock,
            BlockPos::from_array(mark),
            Some(&removed(neighbour, None)),
        );
        assert_eq!(pawn.job, Job::Idle);
        assert!(stock.is_empty(), "a plain block yields nothing");
        assert!(
            !marks.contains(neighbour),
            "the block that went loses its mark"
        );
        assert_eq!(
            claimed_by(&marks, mark),
            None,
            "the surviving mark is freed"
        );

        let (mut pawn, mut marks) = claimed();
        let mut stock = Inventory::default();
        finish_dig(
            &mut pawn,
            &mut marks,
            &mut stock,
            BlockPos::from_array(mark),
            None,
        );
        assert_eq!(pawn.job, Job::Idle);
        assert!(stock.is_empty());
        assert!(marks.contains(mark) && marks.contains(neighbour));
        assert_eq!(claimed_by(&marks, mark), None);
    }

    #[test]
    fn a_step_closer_by_exactly_the_progress_margin_is_not_progress() {
        let mut guard = StallGuard::default();
        assert!(!guard.stalled(1.0));

        let verdicts: Vec<bool> = (0..STALL_TICKS)
            .map(|_| guard.stalled(1.0 - PROGRESS))
            .collect();

        assert_eq!(
            verdicts.iter().filter(|&&stalled| stalled).count(),
            1,
            "only the last tick of the window stalls"
        );
        assert!(verdicts[STALL_TICKS as usize - 1]);
    }

    #[test]
    fn steer_aims_from_the_pawn_not_from_the_origin() {
        let facing_x = Pose {
            yaw: std::f32::consts::FRAC_PI_2,
            ..pose_at(5.0, 1.0, 5.0, 0.0)
        };
        let along_x = steer(facing_x, Vec3::new(8.0, 1.0, 5.0));
        let along_z = steer(pose_at(5.0, 1.0, 5.0, 0.0), Vec3::new(5.0, 1.0, 9.0));
        let on_the_spot = steer(pose_at(5.0, 1.0, 5.0, 1.0), Vec3::new(5.0, 2.0, 5.0));
        let a_hair_away = steer(
            pose_at(0.0, 1.0, 0.0, 0.0),
            Vec3::new(f32::EPSILON, 1.0, 0.0),
        );

        assert!(along_x.yaw_delta.abs() < 1e-4, "{along_x:?}");
        assert_eq!(along_x.forward, 1.0);
        assert!(along_z.yaw_delta.abs() < 1e-4, "{along_z:?}");
        assert_eq!(along_z.forward, 1.0);
        assert_eq!(
            on_the_spot,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            },
            "nothing to turn toward"
        );
        assert!(
            a_hair_away.yaw_delta > 0.0,
            "a target one epsilon away is still a direction: {a_hair_away:?}"
        );
    }

    #[test]
    fn a_block_one_below_the_feet_is_dug_from_the_floor() {
        let mut grid = floor(16);
        place(&mut grid, cell(8, 1, 8));
        let top = [8, 2, 8];
        place(&mut grid, cell(8, 2, 8));
        let mut marks = marked(&[top]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        assert_eq!(claimed_by(&marks, top), Some(ME));
    }

    #[test]
    fn a_block_two_below_the_feet_is_dug_from_a_platform() {
        let mut grid = VoxelGrid::new(16);
        for x in 0..=7 {
            for y in 0..=2 {
                for z in 0..16 {
                    place(&mut grid, cell(x, y, z));
                }
            }
        }
        let low = pillar(&mut grid, 8, 8);
        let mut marks = marked(&[low]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, standing_in(cell(3, 3, 8)), &mut marks, &grid);

        assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        let Job::Mine { route, .. } = &pawn.job else {
            panic!("not mining: {:?}", pawn.job);
        };
        assert_eq!(route.last().map(|c| c.y), Some(3));
    }

    #[test]
    fn the_dig_aims_only_at_faces_that_are_open() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 8, 8);
        place(&mut grid, cell(9, 1, 8));
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();

        let (_, aim, _) = walk_to_the_dig(&mut pawn, standing_in(cell(2, 1, 8)), &mut marks, &grid)
            .expect("the pillar can be dug");

        assert!(
            aim.distance(Vec3::new(8.0, 1.5, 8.5)) < 1e-4,
            "the west face, with the east one walled: {aim}"
        );
    }

    #[test]
    fn nearness_is_measured_from_the_pawn_wherever_it_stands() {
        let mut grid = floor(16);
        let near = pillar(&mut grid, 14, 12);
        let far = pillar(&mut grid, 3, 3);
        let mut marks = marked(&[far, near]);
        let mut pawn = Pawn::default();

        step(
            &mut pawn,
            ME,
            standing_in(cell(12, 1, 12)),
            &mut marks,
            &grid,
        );

        assert_eq!(claimed_by(&marks, near), Some(ME));
        assert_eq!(claimed_by(&marks, far), None);
    }

    #[test]
    fn the_block_under_the_pawn_is_dug_from_the_next_column() {
        let grid = floor(16);
        let under = [8, 0, 8];
        let mut marks = marked(&[under]);
        let mut pawn = Pawn::default();
        let start = standing_in(cell(8, 1, 8));

        let first = step(&mut pawn, ME, start, &mut marks, &grid);

        assert!(
            matches!(first, JobAction::Walk { .. }),
            "the pawn must step off first: {first:?}"
        );
        let Job::Mine { route, .. } = &pawn.job else {
            panic!("not mining: {:?}", pawn.job);
        };
        assert_eq!(route.len(), 1, "one cell over: {route:?}");
        let (dug, _, stood) =
            walk_to_the_dig(&mut Pawn::default(), start, &mut marks_for(under), &grid)
                .expect("the block can be dug");
        let stood_in = routing::feet_cell(stood.feet);
        assert_eq!(dug, cell(8, 0, 8));
        assert!(
            (stood_in.x, stood_in.z) != (8, 8),
            "the pawn dug from its own column: {stood_in}"
        );
    }

    #[test]
    fn a_pillar_is_dug_from_the_next_column() {
        let mut grid = floor(16);
        let block = pillar(&mut grid, 8, 8);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();

        let (_, _, stood) =
            walk_to_the_dig(&mut pawn, standing_in(cell(2, 1, 8)), &mut marks, &grid)
                .expect("the pillar can be dug");

        let stood_in = routing::feet_cell(stood.feet);
        assert_eq!((stood_in.x - 8).abs().max((stood_in.z - 8).abs()), 1);
    }
}
