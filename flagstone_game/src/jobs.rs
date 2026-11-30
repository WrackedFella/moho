//! The pawn's job loop: claiming a marked block, walking the route to it and digging.
//!
//! Everything here is plain data and plain numbers; the game maps a [`JobAction`] onto the
//! physics character and the mining action.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};
use crate::selection::PAWN_HALF_EXTENTS;

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint after which the walk is abandoned.
pub const STALL_TICKS: u32 = 120;

/// Turning speed in radians per second: one full turn a second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// Height of the eye above the feet: the capsule's centre.
pub const EYE_HEIGHT: f32 = PAWN_HALF_EXTENTS.y;

/// Where a pawn is: its feet and which way it faces (yaw 0 faces +Z, positive turns toward +X).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub yaw: f32,
}

/// Watches a walk for lack of progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StallGuard {
    /// The smallest distance to the waypoint seen so far.
    pub best: f32,
    /// Ticks since `best` last improved.
    pub idle_ticks: u32,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking `route` to dig the marked block `mark`; `next` indexes the waypoint being walked to.
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// What the game does for the pawn this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`: the waypoint cell's horizontal centre at feet height.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming at `aim`.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// One tick of turning and walking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to turn this tick; positive turns toward +X.
    pub yaw_delta: f32,
    /// Walk axis, 0 to 1.
    pub forward: f32,
}

/// Advances the pawn's job one tick.
///
/// An idle pawn claims the nearest reachable unclaimed mark that has an exposed face,
/// equips its tool and continues as if it had been mining. A mining pawn gives the mark up
/// when it is gone, a waypoint stops being standable or the walk stalls; the mark stays
/// for another pawn. Past the last waypoint it returns [`JobAction::Dig`], which ends the
/// job and releases the claim.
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
    // A mark cancelled and set again is a new order that this pawn does not hold.
    if marks.claimed_by(key) != Some(id) {
        return JobAction::Wait;
    }
    if !exposed(grid, mark) {
        marks.release(key);
        return JobAction::Wait;
    }

    let advanced_from = next;
    while route
        .get(next)
        .is_some_and(|&cell| horizontal_distance(pose.feet, centre_of(cell)) <= ARRIVE_RADIUS)
    {
        next += 1;
    }
    let Some(&waypoint) = route.get(next) else {
        marks.release(key);
        return JobAction::Dig {
            block: mark,
            aim: nearest_exposed_face(grid, mark, pose.feet + Vec3::Y * EYE_HEIGHT),
        };
    };
    if !standable(grid, waypoint) {
        marks.release(key);
        return JobAction::Wait;
    }

    let to = centre_of(waypoint);
    let distance = horizontal_distance(pose.feet, to);
    if next != advanced_from || distance < stall.best {
        stall = StallGuard {
            best: distance,
            idle_ticks: 0,
        };
    } else {
        stall.idle_ticks += 1;
        if stall.idle_ticks >= STALL_TICKS {
            marks.release(key);
            return JobAction::Wait;
        }
    }
    pawn.job = Job::Mine {
        mark,
        route,
        next,
        stall,
    };
    JobAction::Walk { to }
}

/// Route attempts an idle pawn makes in one tick.
const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Starts the job on the nearest reachable unclaimed exposed mark; whether it did.
///
/// Marks it found no route to are remembered, so the next tick's attempts go to the marks
/// after them; once every candidate has been tried the search starts over from the nearest.
fn claim_nearest(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> bool {
    if marks.unclaimed().next().is_none() {
        return false;
    }
    let feet = feet_cell(pose.feet);
    let mut candidates: Vec<[i32; 3]> = marks
        .unclaimed()
        .filter(|&key| exposed(grid, BlockPos::from_array(key)))
        .collect();
    // Stable, so equally near marks stay in key order.
    candidates.sort_by_key(|&key| (BlockPos::from_array(key) - feet).length_squared());
    pawn.unreachable_marks
        .retain(|key| candidates.contains(key));
    let mut fresh: Vec<[i32; 3]> = candidates
        .iter()
        .copied()
        .filter(|key| !pawn.unreachable_marks.contains(key))
        .collect();
    if fresh.is_empty() {
        pawn.unreachable_marks.clear();
        fresh = candidates;
    }

    for key in fresh.into_iter().take(ROUTE_ATTEMPTS_PER_TICK) {
        let block = BlockPos::from_array(key);
        let found = route(
            grid,
            feet,
            |cell| is_stand_cell(block, cell),
            block,
            ROUTE_NODE_BUDGET,
        );
        let Some(route) = found else {
            pawn.unreachable_marks.push(key);
            continue;
        };
        if !marks.claim(key, id) {
            continue;
        }
        pawn.select_slot(TOOL_SLOT);
        pawn.unreachable_marks.clear();
        pawn.job = Job::Mine {
            mark: block,
            route,
            next: 0,
            stall: StallGuard {
                best: f32::INFINITY,
                idle_ticks: 0,
            },
        };
        return true;
    }
    false
}

/// Whether feet in `cell` can dig `block`: within one column of it, from one cell below to one
/// above, and never on top of it, where the pawn would dig its own ground. A cell two above
/// would put the pawn on a floor its dig ray to a cliff face crosses.
fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell - block;
    offset.x.abs() <= 1
        && offset.z.abs() <= 1
        && (-1..=1).contains(&offset.y)
        && cell != block + BlockPos::Y
}

const SIDES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

fn exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    SIDES.iter().any(|&side| !grid.is_solid_at(block + side))
}

/// The centre of the face of `block` nearest `eye` that is not covered by a solid block.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Vec3 {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    SIDES
        .iter()
        .filter(|&&side| !grid.is_solid_at(block + side))
        .map(|&side| centre + side.as_vec3() * 0.5)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
        .unwrap_or(centre)
}

/// The waypoint cell's horizontal centre at feet height.
fn centre_of(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// Facing within which a pawn walks rather than turns in place.
const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;

/// Turns toward `to` at [`TURN_RATE`] and walks once within 60 degrees of facing it.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    use std::f32::consts::{PI, TAU};
    let wanted = (to.x - pose.feet.x).atan2(to.z - pose.feet.z);
    let error = (wanted - pose.yaw + PI).rem_euclid(TAU) - PI;
    let most = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: error.clamp(-most, most),
        forward: if error.abs() < WALK_CONE { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::routing::feet_cell;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const ME: PawnId = PawnId(0);

    fn place(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(BlockPos::new(x, y, z), 1, None);
    }

    /// Ground at y = 0 over x in -3..=15 and z in -3..=3.
    fn flat() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in -3..=15 {
            for z in -3..=3 {
                place(&mut grid, x, 0, z);
            }
        }
        grid
    }

    /// Standing in the middle of cell `(x, y, z)`, facing +Z.
    fn standing_in(x: i32, y: i32, z: i32) -> Pose {
        Pose {
            feet: Vec3::new(x as f32 + 0.5, y as f32, z as f32 + 0.5),
            yaw: 0.0,
        }
    }

    /// Marks the block at `(x, y, z)`, placing it first: a mark never outlives its block.
    fn marked(grid: &mut VoxelGrid, marks: &mut MineMarks, x: i32, y: i32, z: i32) {
        place(grid, x, y, z);
        marks.toggle([x, y, z]);
    }

    fn eye(pose: Pose) -> Vec3 {
        pose.feet + Vec3::Y * EYE_HEIGHT
    }

    /// Steps like a walker that always reaches the waypoint it is sent to, until the job
    /// asks for anything but a walk; returns every action, the last one included.
    fn walk_it_out(
        pawn: &mut Pawn,
        pose: &mut Pose,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
    ) -> Vec<JobAction> {
        let mut actions = Vec::new();
        for _ in 0..200 {
            let action = step(pawn, ME, *pose, marks, grid);
            actions.push(action);
            match action {
                JobAction::Walk { to } => pose.feet = to,
                _ => break,
            }
        }
        actions
    }

    fn unclaimed(marks: &MineMarks) -> Vec<[i32; 3]> {
        marks.unclaimed().collect()
    }

    fn approx(a: Vec3, b: Vec3) -> bool {
        a.abs_diff_eq(b, 1e-4)
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = flat();
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        let mut marks = MineMarks::default();

        let action = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(pawn.selected_slot, 3, "an idle pawn keeps what it holds");
        assert_eq!(pawn.equipped_tool, None);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = flat();
        for x in 2..=4 {
            for y in 1..=2 {
                for z in -1..=1 {
                    place(&mut grid, x, y, z);
                }
            }
        }
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);

        let buried = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);
        marked(&mut grid, &mut marks, 9, 1, 0);
        let with_another = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);

        assert_eq!(buried, JobAction::Wait);
        assert_eq!(
            unclaimed(&marks),
            [[3, 1, 0]],
            "only the buried mark is left"
        );
        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(9, 1, 0)),
            "the exposed mark was taken, got {:?} after {with_another:?}",
            pawn.job
        );
    }

    #[test]
    fn an_unreachable_mark_is_left_unclaimed() {
        let mut grid = flat();
        for z in -3..=3 {
            place(&mut grid, 2, 1, z);
            place(&mut grid, 2, 2, z);
        }
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 6, 1, 0);

        let action = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(unclaimed(&marks), [[6, 1, 0]]);
        assert_eq!(pawn.equipped_tool, None, "no claim, no tool");
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        let mut marks = MineMarks::default();
        for x in [3, 10, 14] {
            marked(&mut grid, &mut marks, x, 1, 0);
        }

        let action = step(&mut pawn, ME, standing_in(7, 1, 0), &mut marks, &grid);

        assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(10, 1, 0)),
            "{:?}",
            pawn.job
        );
        assert_eq!(unclaimed(&marks), [[3, 1, 0], [14, 1, 0]]);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn equally_near_marks_are_claimed_in_key_order() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 4, 1, 2);
        marked(&mut grid, &mut marks, 4, 1, -2);

        step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(4, 1, -2)),
            "{:?}",
            pawn.job
        );
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);
        let mut pose = standing_in(0, 1, 0);

        let actions = walk_it_out(&mut pawn, &mut pose, &mut marks, &grid);

        let [
            JobAction::Walk { to: first },
            JobAction::Walk { to: second },
            JobAction::Dig { block, aim },
        ] = actions.as_slice()
        else {
            panic!("expected two walks and a dig, got {actions:?}");
        };
        assert!(approx(*first, Vec3::new(1.5, 1.0, 0.5)), "{first}");
        assert!(approx(*second, Vec3::new(2.5, 1.0, 0.5)), "{second}");
        assert_eq!(*block, BlockPos::new(3, 1, 0));
        assert!(approx(*aim, Vec3::new(3.0, 1.5, 0.5)), "{aim}");
        assert_eq!(pawn.job, Job::Idle, "the dig ends the job");
        assert_eq!(
            unclaimed(&marks),
            [[3, 1, 0]],
            "the claim is released, the mark stays"
        );
    }

    #[test]
    fn a_pawn_already_at_a_stand_cell_digs_at_once() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);

        let action = step(&mut pawn, ME, standing_in(2, 1, 0), &mut marks, &grid);

        assert!(
            matches!(action, JobAction::Dig { block, .. } if block == BlockPos::new(3, 1, 0)),
            "{action:?}"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut grid = flat();
        place(&mut grid, 3, 1, 0);
        place(&mut grid, 3, 2, 0);
        let block = BlockPos::new(3, 1, 0);
        // (standing feet, the centre of the face nearest the eye)
        let table = [
            ("west", Vec3::new(2.5, 1.0, 0.5), Vec3::new(3.0, 1.5, 0.5)),
            (
                "north, the top being covered",
                Vec3::new(3.5, 1.0, -0.5),
                Vec3::new(3.5, 1.5, 0.0),
            ),
            ("south", Vec3::new(3.5, 1.0, 1.5), Vec3::new(3.5, 1.5, 1.0)),
            ("east", Vec3::new(4.5, 1.0, 0.5), Vec3::new(4.0, 1.5, 0.5)),
        ];

        for (case, feet, face) in table {
            let mut pawn = Pawn {
                job: Job::Mine {
                    mark: block,
                    route: Vec::new(),
                    next: 0,
                    stall: StallGuard::default(),
                },
                ..Pawn::default()
            };
            let mut marks = MineMarks::default();
            marked(&mut grid, &mut marks, 3, 1, 0);
            assert!(marks.claim([3, 1, 0], ME), "{case}: setup claims the mark");

            let action = step(&mut pawn, ME, Pose { feet, yaw: 0.0 }, &mut marks, &grid);

            let JobAction::Dig { aim, .. } = action else {
                panic!("{case}: expected a dig, got {action:?}");
            };
            assert!(approx(aim, face), "{case}: aimed at {aim}, wanted {face}");
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 8, 1, 0);
        let walking = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);
        marks.toggle([8, 1, 0]);

        let after = step(&mut pawn, ME, standing_in(1, 1, 0), &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(after, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(!marks.contains([8, 1, 0]));
        assert!(unclaimed(&marks).is_empty());
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 8, 1, 0);
        step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);
        grid.mutator().remove(BlockPos::new(8, 1, 0));
        marks.block_removed([8, 1, 0]);

        let after = step(&mut pawn, ME, standing_in(1, 1, 0), &mut marks, &grid);

        assert_eq!(after, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(unclaimed(&marks).is_empty());
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 5, 1, 0);
        assert!(
            marks.claim([5, 1, 0], PawnId(1)),
            "setup: another pawn holds it"
        );

        let while_held = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);
        marks.release([5, 1, 0]);
        let once_free = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);

        assert_eq!(while_held, JobAction::Wait);
        assert!(matches!(once_free, JobAction::Walk { .. }), "{once_free:?}");
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 9, 1, 0);
        let pose = standing_in(0, 1, 0);
        let mut actions = vec![step(&mut pawn, ME, pose, &mut marks, &grid)];

        for _ in 1..STALL_TICKS {
            actions.push(step(&mut pawn, ME, pose, &mut marks, &grid));
        }
        let before_the_limit = pawn.job.clone();
        let at_the_limit = step(&mut pawn, ME, pose, &mut marks, &grid);

        assert!(
            actions.iter().all(|a| matches!(a, JobAction::Walk { .. })),
            "still trying until the limit: {actions:?}"
        );
        assert!(matches!(before_the_limit, Job::Mine { .. }));
        assert_eq!(at_the_limit, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains([9, 1, 0]), "the mark stays");
        assert_eq!(unclaimed(&marks), [[9, 1, 0]], "and is free to take");
    }

    #[test]
    fn slow_progress_is_not_a_stall() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 9, 1, 0);
        let mut pose = standing_in(0, 1, 0);

        let mut actions = Vec::new();
        for _ in 0..150 {
            actions.push(step(&mut pawn, ME, pose, &mut marks, &grid));
            pose.feet.x += 0.004;
        }

        assert!(
            actions.iter().all(|a| matches!(a, JobAction::Walk { .. })),
            "creeping closer each tick keeps the job: {actions:?}"
        );
        assert!(matches!(pawn.job, Job::Mine { .. }));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 9, 1, 0);
        let walking = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);
        place(&mut grid, 1, 1, 0);

        let after = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(after, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains([9, 1, 0]), "the mark stays");
        assert_eq!(unclaimed(&marks), [[9, 1, 0]]);
    }

    const PER_TICK: f32 = TURN_RATE / TICK_HZ as f32;

    /// A point `distance` away from the origin at heading `yaw`.
    fn heading(yaw: f32, distance: f32) -> Vec3 {
        Vec3::new(yaw.sin(), 0.0, yaw.cos()) * distance
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            feet: Vec3::ZERO,
            yaw,
        }
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let table = [
            (
                "a quarter turn to the east",
                0.0,
                heading(FRAC_PI_2, 5.0),
                PER_TICK,
            ),
            (
                "a quarter turn to the west",
                0.0,
                heading(-FRAC_PI_2, 5.0),
                -PER_TICK,
            ),
            (
                "a small error is closed exactly",
                0.0,
                heading(0.05, 5.0),
                0.05,
            ),
            ("a small error to the west", 0.0, heading(-0.05, 5.0), -0.05),
            (
                "the short way across the wrap",
                3.0,
                heading(-3.0, 5.0),
                PER_TICK,
            ),
            (
                "the short way back across the wrap",
                -3.0,
                heading(3.0, 5.0),
                -PER_TICK,
            ),
            ("already facing it", 1.0, heading(1.0, 5.0), 0.0),
        ];

        for (case, yaw, target, expected) in table {
            let walk = steer(facing(yaw), target);

            assert!(
                (walk.yaw_delta - expected).abs() < 1e-4,
                "{case}: turned {} wanted {expected}",
                walk.yaw_delta
            );
        }
        assert!(
            (TURN_RATE - std::f32::consts::TAU).abs() < 1e-6,
            "one turn a second"
        );
    }

    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let table = [
            ("dead ahead", 0.0, 1.0),
            ("30 degrees to the east", 30f32.to_radians(), 1.0),
            ("59 degrees to the east", 59f32.to_radians(), 1.0),
            ("59 degrees to the west", -59f32.to_radians(), 1.0),
            ("61 degrees to the east", 61f32.to_radians(), 0.0),
            ("61 degrees to the west", -61f32.to_radians(), 0.0),
            ("behind", std::f32::consts::PI, 0.0),
        ];

        for (case, angle, forward) in table {
            let walk = steer(facing(0.0), heading(angle, 5.0));

            assert_eq!(walk.forward, forward, "{case}");
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block_x in 3i32..=11,
            block_z in -2i32..=2,
            tower in 1i32..=2,
            start_x in 0i32..=2,
            start_z in -2i32..=2,
        ) {
            let mut grid = flat();
            for y in 1..=tower {
                place(&mut grid, block_x, y, block_z);
            }
            let mut pawn = Pawn::default();
            let mut marks = MineMarks::default();
            marked(&mut grid, &mut marks, block_x, tower, block_z);
            let mut pose = standing_in(start_x, 1, start_z);

            let actions = walk_it_out(&mut pawn, &mut pose, &mut marks, &grid);

            let Some(JobAction::Dig { block, aim }) = actions.last().copied() else {
                return Err(TestCaseError::fail(format!("never dug: {actions:?}")));
            };
            let stand = feet_cell(pose.feet);
            let top = BlockPos::new(block_x, tower, block_z);
            prop_assert_eq!(block, top);
            prop_assert!((stand.x - block_x).abs() <= 1 && (stand.z - block_z).abs() <= 1, "{stand} is not beside {top}");
            prop_assert!((-1..=2).contains(&(stand.y - top.y)), "{stand} is too high or low for {top}");
            prop_assert!(stand != top + BlockPos::Y, "standing on the mark");
            prop_assert!(eye(pose).distance(aim) <= MINE_REACH, "aim {aim} out of reach");
            prop_assert!(
                eye(pose).distance(top.as_vec3() + Vec3::splat(0.5)) <= MINE_REACH,
                "block out of reach"
            );
        }
    }

    #[test]
    fn a_pawn_never_stands_on_the_block_it_digs() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);
        let on_the_mark = standing_in(3, 2, 0);

        let action = step(&mut pawn, ME, on_the_mark, &mut marks, &grid);

        assert!(
            matches!(action, JobAction::Walk { .. }),
            "the pawn steps off the block it digs before digging: {action:?}"
        );
    }

    #[test]
    fn at_most_four_routes_are_tried_a_tick_and_the_next_tick_resumes_after_them() {
        let mut grid = VoxelGrid::new(16);
        for x in -12..=15 {
            for z in -3..=3 {
                place(&mut grid, x, 0, z);
            }
        }
        for z in -3..=3 {
            place(&mut grid, 1, 1, z);
            place(&mut grid, 1, 2, z);
        }
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        for z in -2..=2 {
            marked(&mut grid, &mut marks, 2, 1, z);
        }
        marked(&mut grid, &mut marks, -10, 1, 0);
        let pose = standing_in(0, 1, 0);

        let first = step(&mut pawn, ME, pose, &mut marks, &grid);
        let mut later = Vec::new();
        for _ in 0..4 {
            later.push(step(&mut pawn, ME, pose, &mut marks, &grid));
        }

        assert_eq!(first, JobAction::Wait, "four failed routes use the tick up");
        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(-10, 1, 0)),
            "the reachable mark starved behind the unreachable ones: {:?} after {later:?}",
            pawn.job
        );
    }

    #[test]
    fn a_mark_cancelled_and_set_again_is_no_longer_the_pawns() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 9, 1, 0);
        let walking = step(&mut pawn, ME, standing_in(0, 1, 0), &mut marks, &grid);
        marks.toggle([9, 1, 0]);
        marks.toggle([9, 1, 0]);

        let after = step(&mut pawn, ME, standing_in(1, 1, 0), &mut marks, &grid);
        let fresh = (pawn.job.clone(), unclaimed(&marks));
        let again = step(&mut pawn, ME, standing_in(1, 1, 0), &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(
            after,
            JobAction::Wait,
            "the claim was lost with the old mark"
        );
        assert_eq!(fresh.0, Job::Idle);
        assert_eq!(fresh.1, [[9, 1, 0]], "the new mark is left free");
        assert!(matches!(again, JobAction::Walk { .. }), "{again:?}");
        assert_eq!(marks.claimed_by([9, 1, 0]), Some(ME), "claimed afresh");
    }

    #[test]
    fn steer_turns_the_short_way_across_the_seam() {
        let table = [
            ("yaw 3.0 to bearing -3.0", 3.0, -3.0, 1.0),
            ("yaw -3.0 to bearing 3.0", -3.0, 3.0, -1.0),
        ];

        for (case, yaw, bearing, sign) in table {
            let walk = steer(facing(yaw), heading(bearing, 5.0));

            assert!(walk.yaw_delta * sign > 0.0, "{case}: {}", walk.yaw_delta);
            assert!(
                walk.yaw_delta.abs() <= PER_TICK + 1e-6,
                "{case}: {}",
                walk.yaw_delta
            );
        }
    }

    #[test]
    fn steer_toward_a_target_exactly_behind_turns_a_clamped_amount_and_does_not_walk() {
        let walk = steer(facing(0.0), Vec3::new(0.0, 0.0, -5.0));

        assert!(walk.yaw_delta.is_finite());
        assert!(
            (walk.yaw_delta.abs() - PER_TICK).abs() < 1e-5,
            "{}",
            walk.yaw_delta
        );
        assert_eq!(walk.forward, 0.0);
    }

    #[test]
    fn a_pawn_sunk_into_the_ground_routes_from_the_cell_above() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);
        let sunk = Pose {
            feet: Vec3::new(0.5, 0.5, 0.5),
            yaw: 0.0,
        };

        let action = step(&mut pawn, ME, sunk, &mut marks, &grid);

        assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        let Job::Mine { route, .. } = &pawn.job else {
            panic!("no job after {action:?}");
        };
        assert_eq!(route.first(), Some(&BlockPos::new(0, 1, 0)));
    }

    #[test]
    fn a_dig_releases_the_claim_and_the_next_step_takes_the_mark_again() {
        let mut grid = flat();
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);
        let pose = standing_in(2, 1, 0);

        let first = step(&mut pawn, ME, pose, &mut marks, &grid);
        let after_first = (pawn.job.clone(), marks.claimed_by([3, 1, 0]));
        let second = step(&mut pawn, ME, pose, &mut marks, &grid);

        let block = BlockPos::new(3, 1, 0);
        assert!(
            matches!(first, JobAction::Dig { block: b, .. } if b == block),
            "{first:?}"
        );
        assert_eq!(after_first, (Job::Idle, None));
        assert!(
            matches!(second, JobAction::Dig { block: b, .. } if b == block),
            "{second:?}"
        );
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(marks.claimed_by([3, 1, 0]), None, "no claim leaked");
        assert!(marks.contains([3, 1, 0]), "no mark lost");
    }

    /// A block at (5, 5, 5) with a solid neighbour on every side but `open`.
    fn shell(open: Option<BlockPos>) -> (VoxelGrid, BlockPos) {
        let mut grid = VoxelGrid::new(16);
        let block = BlockPos::new(5, 5, 5);
        place(&mut grid, block.x, block.y, block.z);
        for side in SIDES {
            if Some(side) != open {
                let at = block + side;
                place(&mut grid, at.x, at.y, at.z);
            }
        }
        (grid, block)
    }

    #[test]
    fn a_block_is_exposed_by_any_one_open_side_and_a_buried_one_is_not() {
        for open in SIDES {
            let (grid, block) = shell(Some(open));

            assert!(exposed(&grid, block), "open side {open}");
        }
        let (buried, block) = shell(None);
        assert!(!exposed(&buried, block));
    }

    #[test]
    fn the_dig_aims_at_the_only_open_face_whichever_side_it_is() {
        for open in SIDES {
            let (grid, block) = shell(Some(open));
            let eye = block.as_vec3() + Vec3::new(0.5, 4.0, -3.0);

            let aim = nearest_exposed_face(&grid, block, eye);

            let face = block.as_vec3() + Vec3::splat(0.5) + open.as_vec3() * 0.5;
            assert!(approx(aim, face), "open side {open}: aimed at {aim}");
        }
    }

    #[test]
    fn the_aim_depends_on_how_high_the_eye_is_above_the_feet() {
        let mut grid = flat();
        place(&mut grid, 3, 1, 0);
        let block = BlockPos::new(3, 1, 0);
        // From 1.5 m west the near face is 1.5 m away and the top 2 m; a high enough eye is
        // nearer the top.
        let table = [
            (
                "a low eye aims at the west face",
                1.0,
                Vec3::new(3.0, 1.5, 0.5),
            ),
            ("a high eye aims at the top", 2.4, Vec3::new(3.5, 2.0, 0.5)),
        ];

        for (case, feet_y, face) in table {
            let mut pawn = Pawn {
                job: Job::Mine {
                    mark: block,
                    route: Vec::new(),
                    next: 0,
                    stall: StallGuard::default(),
                },
                ..Pawn::default()
            };
            let mut marks = MineMarks::default();
            marks.toggle([3, 1, 0]);
            marks.claim([3, 1, 0], ME);
            let feet = Vec3::new(1.5, feet_y, 0.5);

            let action = step(&mut pawn, ME, Pose { feet, yaw: 0.0 }, &mut marks, &grid);

            let JobAction::Dig { aim, .. } = action else {
                panic!("{case}: {action:?}");
            };
            assert!(approx(aim, face), "{case}: aimed at {aim}");
        }
    }

    #[test]
    fn steer_closes_a_small_error_from_any_facing() {
        let table = [
            ("yaw 1.0 to bearing 0.98", 1.0, 0.98, -0.02),
            ("yaw -1.0 to bearing -0.98", -1.0, -0.98, 0.02),
            ("yaw 1.0 to bearing 1.03", 1.0, 1.03, 0.03),
            ("yaw 0.3 to bearing 0.3", 0.3, 0.3, 0.0),
            (
                "yaw 2.0 to bearing -2.0 (across the seam)",
                2.0,
                -2.0,
                PER_TICK,
            ),
        ];

        for (case, yaw, bearing, expected) in table {
            let walk = steer(facing(yaw), heading(bearing, 5.0));

            assert!(
                (walk.yaw_delta - expected).abs() < 1e-4,
                "{case}: turned {} wanted {expected}",
                walk.yaw_delta
            );
        }
    }

    #[test]
    fn steer_bears_on_the_target_from_wherever_the_pawn_stands() {
        let table = [
            ("east of the origin", Vec3::new(10.0, 0.0, -4.0)),
            ("west of the origin", Vec3::new(-7.0, 2.0, 6.0)),
            ("south-west", Vec3::new(-3.0, 0.0, -9.0)),
        ];

        for (case, feet) in table {
            let pose = Pose { feet, yaw: 1.0 };

            let closing = steer(pose, feet + heading(0.98, 5.0));
            let walking = steer(pose, feet + heading(1.0, 5.0));
            let turning = steer(pose, feet + heading(1.0 + 2.0, 5.0));

            assert!(
                (closing.yaw_delta + 0.02).abs() < 1e-4,
                "{case}: {closing:?}"
            );
            assert_eq!(walking.forward, 1.0, "{case}");
            assert_eq!(turning.forward, 0.0, "{case}");
            assert!(
                (turning.yaw_delta - PER_TICK).abs() < 1e-5,
                "{case}: {turning:?}"
            );
        }
    }

    #[test]
    fn steer_walks_within_the_cone_whichever_way_the_pawn_faces() {
        let cone = std::f32::consts::FRAC_PI_3;
        let table = [
            ("just inside, east of yaw 1.0", 1.0, 1.0 + cone - 0.001, 1.0),
            (
                "just outside, east of yaw 1.0",
                1.0,
                1.0 + cone + 0.001,
                0.0,
            ),
            ("just inside, west of yaw 1.0", 1.0, 1.0 - cone + 0.001, 1.0),
            (
                "just outside, west of yaw 1.0",
                1.0,
                1.0 - cone - 0.001,
                0.0,
            ),
            (
                "just inside, east of yaw -1.0",
                -1.0,
                -1.0 + cone - 0.001,
                1.0,
            ),
            (
                "just outside, west of yaw -1.0",
                -1.0,
                -1.0 - cone - 0.001,
                0.0,
            ),
        ];

        for (case, yaw, bearing, forward) in table {
            let walk = steer(facing(yaw), heading(bearing, 5.0));

            assert_eq!(walk.forward, forward, "{case}");
        }
    }

    #[test]
    fn a_pawn_on_a_plateau_never_digs_the_floor_under_its_feet_to_reach_a_cliff_block() {
        // Solid to y = 2 for x <= 3, a drop to the ground at y = 0 beyond; the marked block is
        // the cliff face (3, 1, 0), open only toward the drop.
        let mut grid = VoxelGrid::new(16);
        for x in -3..=8 {
            for z in -3..=3 {
                let top = if x <= 3 { 2 } else { 0 };
                for y in 0..=top {
                    place(&mut grid, x, y, z);
                }
            }
        }
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();
        marked(&mut grid, &mut marks, 3, 1, 0);
        let on_the_plateau = standing_in(2, 3, 0);

        let action = step(&mut pawn, ME, on_the_plateau, &mut marks, &grid);

        if let JobAction::Dig { block, aim } = action {
            let eye = eye(on_the_plateau);
            let dug = pawn
                .dig(&mut grid, eye, (aim - eye).normalize(), MINE_REACH)
                .expect("the dig hits something");
            assert_eq!(
                dug.block_pos, block,
                "the dig took another block than the mark"
            );
            assert!(
                grid.is_solid_at(BlockPos::new(2, 2, 0)),
                "the floor under the pawn is gone"
            );
        }
    }
}
