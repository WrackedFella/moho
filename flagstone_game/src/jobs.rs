//! A pawn's job loop: claim a marked block, walk the route to a cell that can reach it, dig.
//!
//! Everything here is plain data and pure steps over the sim state; the caller applies the
//! returned action through the pawn's own movement and mining.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use std::f32::consts::{PI, TAU};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing;

/// How close, horizontally in metres, the feet must come to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks of no progress toward a waypoint after which the pawn gives its claim up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// How much closer, in metres, a pawn must come to a waypoint to count as making progress.
const PROGRESS: f32 = 0.001;

/// How far off its heading a pawn may be and still walk rather than turn in place.
const WALK_CONE: f32 = PI / 3.0;

/// Whether a pawn is making progress toward its current waypoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StallGuard {
    /// The closest the pawn has come to the waypoint it is walking to.
    pub best_distance: Option<f32>,
    /// Consecutive ticks without progress.
    pub ticks: u32,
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

/// Where a pawn is and which way it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    /// The eye, which is the centre of the character capsule.
    pub eye: Vec3,
    /// Radians; `0` faces `+Z` and a positive turn swings toward `+X`.
    pub yaw: f32,
}

/// What the glue does with a pawn this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, the centre of a waypoint at feet height.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming from the eye at `aim`.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// The walking input that carries a pawn toward a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw this tick.
    pub yaw_delta: f32,
    /// Forward input, `1.0` for full speed and `0.0` for turning on the spot.
    pub forward: f32,
}

/// Whether a pawn with its feet in `cell` can dig the block `block` from within the mining
/// reach: within one column of it in x and z, feet from one below to two above it.
pub fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell.saturating_sub(block);
    offset.x.abs() <= 1 && offset.z.abs() <= 1 && (-1..=2).contains(&offset.y)
}

/// The six face directions of a block.
const FACES: [BlockPos; 6] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 1, 0),
    BlockPos::new(0, -1, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// The centres of the faces of `block` that have air beyond them.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = Vec3> + '_ {
    FACES
        .into_iter()
        .filter(move |&face| !grid.is_solid_at(block.saturating_add(face)))
        .map(move |face| block.as_vec3() + Vec3::splat(0.5) + face.as_vec3() * 0.5)
}

/// The centre of the waypoint `cell` at feet height.
fn waypoint_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    (a - b).with_y(0.0).length()
}

/// Advances pawn `id`'s job one tick from `pose` over `marks` and `grid`.
pub fn step(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    match std::mem::take(&mut pawn.job) {
        Job::Idle => claim_nearest(id, pawn, pose, marks, grid),
        Job::Mine {
            mark,
            route,
            next,
            stall,
        } => {
            let walk = Walk {
                mark,
                route,
                next,
                stall,
            };
            advance(id, pawn, pose, marks, grid, walk)
        }
    }
}

/// Route attempts an idle pawn spends in one tick.
const ROUTE_ATTEMPTS: usize = 4;

/// Claims the nearest marked block with an exposed face and a route to a cell that can dig it.
fn claim_nearest(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    let start = routing::feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks.unclaimed().map(BlockPos::from).collect();
    // A stable sort keeps key order among marks at the same distance. The distance is squared
    // in `f64`, since integers overflow between cells at the ends of the coordinate range; the
    // bits of a non-negative float order as the float does.
    candidates.sort_by_cached_key(|&block| {
        block
            .as_dvec3()
            .distance_squared(start.as_dvec3())
            .to_bits()
    });
    let exposed = candidates
        .into_iter()
        .filter(|&block| exposed_faces(grid, block).next().is_some());
    for block in exposed.take(ROUTE_ATTEMPTS) {
        let Some(route) = routing::route(
            grid,
            start,
            |cell| is_stand_cell(block, cell),
            block,
            routing::ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if !marks.claim(block.to_array(), id) {
            continue;
        }
        pawn.select_slot(TOOL_SLOT);
        pawn.job = Job::Mine {
            mark: block,
            route,
            next: 0,
            stall: StallGuard::default(),
        };
        break;
    }
    JobAction::Wait
}

/// Ends a pawn's job on `mark`: frees the claim and returns the pawn to idling. The mark stays
/// if its block does.
pub fn finish(pawn: &mut Pawn, marks: &mut MineMarks, mark: BlockPos) {
    marks.release(mark.to_array());
    pawn.job = Job::Idle;
}

/// Gives the job up and waits this tick.
fn release(pawn: &mut Pawn, marks: &mut MineMarks, mark: BlockPos) -> JobAction {
    finish(pawn, marks, mark);
    JobAction::Wait
}

/// The fields of [`Job::Mine`], taken apart so the job can be rebuilt.
struct Walk {
    mark: BlockPos,
    route: Vec<BlockPos>,
    next: usize,
    stall: StallGuard,
}

fn advance(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
    walk: Walk,
) -> JobAction {
    let Walk {
        mark,
        route,
        mut next,
        mut stall,
    } = walk;
    // A mark cancelled and marked again is a new order, which this claim does not hold.
    if !marks.is_claimed_by(mark.to_array(), id) || !grid.is_solid_at(mark) {
        return release(pawn, marks, mark);
    }
    let arrived = route
        .get(next..)
        .unwrap_or_default()
        .iter()
        .take_while(|&&cell| horizontal_distance(pose.feet, waypoint_centre(cell)) <= ARRIVE_RADIUS)
        .count();
    if arrived > 0 {
        next += arrived;
        stall = StallGuard::default();
    }
    let action = if let Some(&cell) = route.get(next) {
        if !routing::standable(grid, cell) {
            return release(pawn, marks, mark);
        }
        let to = waypoint_centre(cell);
        let distance = horizontal_distance(pose.feet, to);
        if stall
            .best_distance
            .is_none_or(|best| distance < best - PROGRESS)
        {
            stall.best_distance = Some(distance);
            stall.ticks = 0;
        } else {
            stall.ticks += 1;
        }
        if stall.ticks >= STALL_TICKS {
            return release(pawn, marks, mark);
        }
        JobAction::Walk { to }
    } else {
        let nearest = exposed_faces(grid, mark)
            .min_by(|a, b| a.distance(pose.eye).total_cmp(&b.distance(pose.eye)));
        let Some(aim) = nearest else {
            return release(pawn, marks, mark);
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

/// The turn and forward input that bring a pawn at `pose` toward `to`.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let offset = to - pose.feet;
    let wanted = offset.x.atan2(offset.z);
    let delta = (wanted - pose.yaw + PI).rem_euclid(TAU) - PI;
    let fastest = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: delta.clamp(-fastest, fastest),
        forward: if delta.abs() <= WALK_CONE { 1.0 } else { 0.0 },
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

    const MATERIAL: u32 = 1;
    const ORE: u32 = 7;
    const ME: PawnId = PawnId(0);

    /// A floor at `y = 0` over `x` in `0..12` and `z` in `0..5`; feet stand at `y = 1`.
    fn world() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(BlockPos::new(0, 0, 0), BlockPos::new(11, 0, 4), MATERIAL);
        grid
    }

    fn place(grid: &mut VoxelGrid, pos: [i32; 3]) {
        grid.mutator()
            .place(BlockPos::from(pos), MATERIAL, Some(ORE));
    }

    fn pose_at(x: f32, z: f32) -> Pose {
        let feet = Vec3::new(x, 1.0, z);
        Pose {
            feet,
            eye: feet + Vec3::Y * PAWN_HALF_EXTENTS.y,
            yaw: 0.0,
        }
    }

    fn waypoint(x: i32, z: i32) -> BlockPos {
        BlockPos::new(x, 1, z)
    }

    fn claimed_by(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(at, _)| *at == pos)
            .expect("the block is marked")
            .1
            .claimed_by
    }

    fn mining(mark: [i32; 3], route: &[BlockPos], next: usize) -> Job {
        Job::Mine {
            mark: BlockPos::from(mark),
            route: route.to_vec(),
            next,
            stall: StallGuard::default(),
        }
    }

    /// A pawn already holding a claim on `mark` and walking `route` from `next`.
    fn claimed_walk(
        marks: &mut MineMarks,
        mark: [i32; 3],
        route: &[BlockPos],
        next: usize,
    ) -> Pawn {
        marks.toggle(mark);
        assert!(marks.claim(mark, ME), "the mark is free to claim");
        Pawn {
            job: mining(mark, route, next),
            ..Pawn::default()
        }
    }

    fn horizontal(at: Vec3) -> (f32, f32) {
        (at.x, at.z)
    }

    fn assert_close(actual: (f32, f32), expected: (f32, f32)) {
        assert!(
            (actual.0 - expected.0).abs() < 1e-4 && (actual.1 - expected.1).abs() < 1e-4,
            "expected {expected:?}, got {actual:?}"
        );
    }

    fn walk_target(action: JobAction) -> Vec3 {
        match action {
            JobAction::Walk { to } => to,
            other => panic!("expected a walk, got {other:?}"),
        }
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = world();
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();

        let action = step(ME, &mut pawn, pose_at(2.5, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = world();
        grid.mutator()
            .fill_region(BlockPos::new(4, 1, 1), BlockPos::new(6, 3, 3), MATERIAL);
        let mut marks = MineMarks::default();
        place(&mut grid, [10, 1, 2]);
        marks.toggle([5, 2, 2]);
        marks.toggle([10, 1, 2]);
        let mut pawn = Pawn::default();

        step(ME, &mut pawn, pose_at(1.5, 2.5), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(10, 1, 2)),
            "the exposed mark is the job, the buried one skipped: {:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, [10, 1, 2]), Some(ME));
        assert_eq!(claimed_by(&marks, [5, 2, 2]), None);
    }

    #[test]
    fn a_lone_mark_with_no_exposed_face_leaves_the_pawn_waiting() {
        let mut grid = world();
        grid.mutator()
            .fill_region(BlockPos::new(4, 1, 1), BlockPos::new(6, 3, 3), MATERIAL);
        let mut marks = MineMarks::default();
        marks.toggle([5, 2, 2]);
        let mut pawn = Pawn::default();

        let action = step(ME, &mut pawn, pose_at(1.5, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, [5, 2, 2]), None);
    }

    #[test]
    fn a_nearer_mark_with_no_route_is_passed_over_for_a_farther_reachable_one() {
        let mut grid = world();
        grid.mutator()
            .fill_region(BlockPos::new(3, 1, 0), BlockPos::new(3, 3, 4), MATERIAL);
        place(&mut grid, [2, 1, 2]);
        place(&mut grid, [9, 1, 2]);
        let mut marks = MineMarks::default();
        marks.toggle([2, 1, 2]);
        marks.toggle([9, 1, 2]);
        let mut pawn = Pawn::default();

        step(ME, &mut pawn, pose_at(5.5, 2.5), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(9, 1, 2)),
            "{:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, [2, 1, 2]), None);
    }

    #[test]
    fn marks_at_equal_distance_are_taken_in_key_order() {
        let mut grid = world();
        place(&mut grid, [3, 1, 2]);
        place(&mut grid, [7, 1, 2]);
        let mut marks = MineMarks::default();
        marks.toggle([7, 1, 2]);
        marks.toggle([3, 1, 2]);
        let mut pawn = Pawn::default();

        step(ME, &mut pawn, pose_at(5.5, 2.5), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(3, 1, 2)),
            "{:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, [7, 1, 2]), None);
    }

    #[test]
    fn at_most_four_unreachable_marks_are_tried_in_a_tick() {
        let mut grid = world();
        grid.mutator()
            .fill_region(BlockPos::new(2, 1, 0), BlockPos::new(2, 3, 4), MATERIAL);
        for z in 0..5 {
            place(&mut grid, [0, 1, z]);
        }
        place(&mut grid, [10, 1, 2]);
        let mut marks = MineMarks::default();
        for z in 0..5 {
            marks.toggle([0, 1, z]);
        }
        marks.toggle([10, 1, 2]);
        let mut pawn = Pawn::default();
        let pose = pose_at(4.5, 2.5);

        let action = step(ME, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(
            action,
            JobAction::Wait,
            "the budget is spent on the first tick"
        );
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, [10, 1, 2]), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = world();
        place(&mut grid, [3, 1, 2]);
        place(&mut grid, [9, 1, 2]);
        let mut marks = MineMarks::default();
        marks.toggle([3, 1, 2]);
        marks.toggle([9, 1, 2]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        assert_eq!(pawn.equipped_tool, None);

        step(ME, &mut pawn, pose_at(10.5, 2.5), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, route, .. }
                if *mark == BlockPos::new(9, 1, 2) && *route == [BlockPos::new(10, 1, 2)]),
            "the nearer mark, from the stand cell the pawn is already in: {:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, [9, 1, 2]), Some(ME));
        assert_eq!(
            claimed_by(&marks, [3, 1, 2]),
            None,
            "the far one stays free"
        );
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = world();
        place(&mut grid, [5, 1, 2]);
        let mut marks = MineMarks::default();
        marks.toggle([5, 1, 2]);
        assert!(marks.claim([5, 1, 2], PawnId(1)));
        let mut pawn = Pawn::default();

        let action = step(ME, &mut pawn, pose_at(2.5, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, [5, 1, 2]), Some(PawnId(1)));
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = world();
        place(&mut grid, [4, 1, 2]);
        let mut marks = MineMarks::default();
        let route: Vec<BlockPos> = (0..=3).map(|x| waypoint(x, 2)).collect();
        let mut pawn = claimed_walk(&mut marks, [4, 1, 2], &route, 0);

        let at_start = step(ME, &mut pawn, pose_at(0.5, 2.5), &mut marks, &grid);
        let on_the_way = step(ME, &mut pawn, pose_at(1.0, 2.5), &mut marks, &grid);
        let at_second = step(ME, &mut pawn, pose_at(1.5, 2.5), &mut marks, &grid);
        let at_third = step(ME, &mut pawn, pose_at(2.5, 2.5), &mut marks, &grid);
        let at_stand_cell = step(ME, &mut pawn, pose_at(3.5, 2.5), &mut marks, &grid);

        assert_close(horizontal(walk_target(at_start)), (1.5, 2.5));
        assert_close(horizontal(walk_target(on_the_way)), (1.5, 2.5));
        assert_close(horizontal(walk_target(at_second)), (2.5, 2.5));
        assert_close(horizontal(walk_target(at_third)), (3.5, 2.5));
        assert!(
            matches!(at_stand_cell, JobAction::Dig { block, .. } if block == BlockPos::new(4, 1, 2)),
            "{at_stand_cell:?}"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut open = world();
        place(&mut open, [4, 1, 2]);
        let mut walled = world();
        place(&mut walled, [4, 1, 2]);
        walled
            .mutator()
            .place(BlockPos::new(4, 1, 1), MATERIAL, None);
        let on_the_wall = BlockPos::new(4, 2, 1);
        let feet = Vec3::new(4.5, 2.0, 1.5);
        let wall_pose = Pose {
            feet,
            eye: feet + Vec3::Y * PAWN_HALF_EXTENTS.y,
            yaw: 0.0,
        };
        let aim_for = |grid: &VoxelGrid, stand: BlockPos, pose: Pose| {
            let mut marks = MineMarks::default();
            let mut pawn = claimed_walk(&mut marks, [4, 1, 2], &[stand], 1);
            match step(ME, &mut pawn, pose, &mut marks, grid) {
                JobAction::Dig { aim, .. } => aim,
                other => panic!("expected a dig, got {other:?}"),
            }
        };

        let facing_the_eye = aim_for(&open, waypoint(4, 1), pose_at(4.5, 1.5));
        let over_the_wall = aim_for(&walled, on_the_wall, wall_pose);

        assert!(
            facing_the_eye.distance(Vec3::new(4.5, 1.5, 2.0)) < 1e-4,
            "the near side face: {facing_the_eye}"
        );
        assert!(
            over_the_wall.distance(Vec3::new(4.5, 2.0, 2.5)) < 1e-4,
            "the blocked face is skipped for the top: {over_the_wall}"
        );
    }

    #[test]
    fn the_stand_cell_rule_is_one_column_and_one_below_to_two_above() {
        let block = BlockPos::new(10, 5, -3);
        let at =
            |dx: i32, dy: i32, dz: i32| is_stand_cell(block, block + BlockPos::new(dx, dy, dz));

        for dy in -1..=2 {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    assert!(at(dx, dy, dz), "offset ({dx}, {dy}, {dz}) can dig");
                }
            }
        }
        assert!(!at(2, 0, 0) && !at(-2, 0, 0), "two columns away in x");
        assert!(!at(0, 0, 2) && !at(0, 0, -2), "two columns away in z");
        assert!(!at(0, -2, 0), "two below");
        assert!(!at(0, 3, 0), "three above");
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (-50..50_i32, -50..50_i32, -50..50_i32),
            offset in (-4..=4_i32, -4..=4_i32, -4..=4_i32),
        ) {
            let block = BlockPos::new(block.0, block.1, block.2);
            let cell = block + BlockPos::new(offset.0, offset.1, offset.2);

            if is_stand_cell(block, cell) {
                let eye = Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
                    + Vec3::Y * PAWN_HALF_EXTENTS.y;
                let centre = block.as_vec3() + Vec3::splat(0.5);
                prop_assert!(
                    eye.distance(centre) <= MINE_REACH,
                    "{cell} reaches {block} from {}",
                    eye.distance(centre)
                );
            }
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut grid = world();
        place(&mut grid, [7, 1, 2]);
        let mut marks = MineMarks::default();
        let route: Vec<BlockPos> = (1..=6).map(|x| waypoint(x, 2)).collect();
        let mut pawn = claimed_walk(&mut marks, [7, 1, 2], &route, 2);
        marks.toggle([7, 1, 2]);

        let action = step(ME, &mut pawn, pose_at(3.0, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(!marks.contains([7, 1, 2]));
        assert!(grid.is_solid_at(BlockPos::new(7, 1, 2)), "the block stays");
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut grid = world();
        place(&mut grid, [7, 1, 2]);
        let mut marks = MineMarks::default();
        let route: Vec<BlockPos> = (1..=6).map(|x| waypoint(x, 2)).collect();
        let mut pawn = claimed_walk(&mut marks, [7, 1, 2], &route, 2);
        grid.mutator().remove(BlockPos::new(7, 1, 2));
        marks.block_removed([7, 1, 2]);

        let action = step(ME, &mut pawn, pose_at(3.0, 2.5), &mut marks, &grid);

        assert!(
            !matches!(action, JobAction::Dig { .. } | JobAction::Walk { .. }),
            "{action:?}"
        );
        assert_eq!(pawn.job, Job::Idle);
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = world();
        place(&mut grid, [10, 1, 2]);
        let mut marks = MineMarks::default();
        let route = [waypoint(1, 2), waypoint(9, 2)];
        let mut pawn = claimed_walk(&mut marks, [10, 1, 2], &route, 0);
        let mut released_at = None;

        for tick in 1..=STALL_TICKS + 2 {
            let action = step(ME, &mut pawn, pose_at(0.5, 2.5), &mut marks, &grid);
            if pawn.job == Job::Idle {
                assert_eq!(action, JobAction::Wait);
                released_at = Some(tick);
                break;
            }
        }

        let released_at = released_at.expect("the pawn gives up on a walk that goes nowhere");
        assert!(
            (STALL_TICKS..=STALL_TICKS + 1).contains(&released_at),
            "released after {released_at} ticks"
        );
        assert!(marks.contains([10, 1, 2]), "the mark stays");
        assert_eq!(claimed_by(&marks, [10, 1, 2]), None, "the claim is gone");
    }

    #[test]
    fn a_walk_that_makes_progress_is_never_stalled() {
        let mut grid = world();
        place(&mut grid, [10, 1, 2]);
        let mut marks = MineMarks::default();
        let route = [waypoint(1, 2), waypoint(9, 2)];
        let mut pawn = claimed_walk(&mut marks, [10, 1, 2], &route, 1);

        for tick in 0..STALL_TICKS + 30 {
            let x = 0.5 + 0.05 * tick as f32;
            let action = step(ME, &mut pawn, pose_at(x, 2.5), &mut marks, &grid);
            assert_close(horizontal(walk_target(action)), (9.5, 2.5));
        }

        assert!(matches!(pawn.job, Job::Mine { .. }));
        assert_eq!(claimed_by(&marks, [10, 1, 2]), Some(ME));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = world();
        place(&mut grid, [4, 1, 2]);
        grid.mutator().remove(BlockPos::new(2, 0, 2));
        let mut marks = MineMarks::default();
        let route: Vec<BlockPos> = (1..=3).map(|x| waypoint(x, 2)).collect();
        let mut pawn = claimed_walk(&mut marks, [4, 1, 2], &route, 1);

        let action = step(ME, &mut pawn, pose_at(1.5, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains([4, 1, 2]), "the mark stays");
        assert_eq!(claimed_by(&marks, [4, 1, 2]), None);
    }

    #[test]
    fn a_cancelled_and_remarked_mark_is_not_dug_on_the_old_claim() {
        let mut grid = world();
        place(&mut grid, [7, 1, 2]);
        let mut marks = MineMarks::default();
        let route: Vec<BlockPos> = (1..=6).map(|x| waypoint(x, 2)).collect();
        let mut pawn = claimed_walk(&mut marks, [7, 1, 2], &route, 2);
        marks.toggle([7, 1, 2]);
        marks.toggle([7, 1, 2]);

        let action = step(ME, &mut pawn, pose_at(3.0, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, [7, 1, 2]), None);
        step(ME, &mut pawn, pose_at(3.0, 2.5), &mut marks, &grid);
        assert!(matches!(pawn.job, Job::Mine { .. }), "{:?}", pawn.job);
        assert_eq!(claimed_by(&marks, [7, 1, 2]), Some(ME));
    }

    #[test]
    fn a_mark_far_beyond_the_squared_distance_range_is_ordered_after_a_near_one() {
        let mut grid = world();
        place(&mut grid, [3, 1, 2]);
        let mut marks = MineMarks::default();
        marks.toggle([50_000, 1, 2]);
        marks.toggle([3, 1, 2]);
        let mut pawn = Pawn::default();

        step(ME, &mut pawn, pose_at(0.5, 2.5), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == BlockPos::new(3, 1, 2)),
            "{:?}",
            pawn.job
        );
    }

    #[test]
    fn marks_at_the_edge_of_the_coordinate_range_do_not_overflow_the_ordering() {
        let grid = world();
        let mut marks = MineMarks::default();
        marks.toggle([i32::MAX, i32::MAX, i32::MAX]);
        marks.toggle([i32::MIN, i32::MIN, i32::MIN]);
        let mut pawn = Pawn::default();

        let action = step(ME, &mut pawn, pose_at(0.5, 2.5), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
    }

    /// A buried block at (4, 2, 2) with only the cell `opened` cleared beside it, and the aim
    /// a dig from a pawn past its route takes.
    fn aim_with_only_open(opened: [i32; 3]) -> Vec3 {
        let mut grid = world();
        grid.mutator()
            .fill_region(BlockPos::new(3, 1, 1), BlockPos::new(5, 3, 3), MATERIAL);
        grid.mutator().remove(BlockPos::from(opened));
        let mut marks = MineMarks::default();
        let mut pawn = claimed_walk(&mut marks, [4, 2, 2], &[waypoint(2, 2)], 1);
        match step(ME, &mut pawn, pose_at(2.5, 2.5), &mut marks, &grid) {
            JobAction::Dig { aim, .. } => aim,
            other => panic!("expected a dig, got {other:?}"),
        }
    }

    #[test]
    fn a_block_open_only_on_its_negative_x_face_is_dug_from_that_face() {
        let aim = aim_with_only_open([3, 2, 2]);

        assert!(aim.distance(Vec3::new(4.0, 2.5, 2.5)) < 1e-4, "{aim}");
    }

    #[test]
    fn a_block_open_only_underneath_is_dug_from_its_bottom_face() {
        let aim = aim_with_only_open([4, 1, 2]);

        assert!(aim.distance(Vec3::new(4.5, 2.0, 2.5)) < 1e-4, "{aim}");
    }

    #[test]
    fn a_step_closer_by_exactly_the_progress_threshold_still_counts_as_stalled() {
        let mut grid = world();
        place(&mut grid, [2, 1, 2]);
        let mut marks = MineMarks::default();
        let mut pawn = claimed_walk(&mut marks, [2, 1, 2], &[waypoint(1, 2)], 0);
        let centre = Vec3::new(1.5, 1.0, 2.5);
        let target = 1.0_f32 - PROGRESS;
        let exact = (0..40_000)
            .map(|ulps| f32::from_bits(0.5_f32.to_bits() + ulps))
            .find(|&x| horizontal_distance(Vec3::new(x, 1.0, 2.5), centre) == target)
            .expect("some position is exactly the threshold closer");

        step(ME, &mut pawn, pose_at(0.5, 2.5), &mut marks, &grid);
        step(ME, &mut pawn, pose_at(exact, 2.5), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { stall, .. } if stall.ticks == 1),
            "{:?}",
            pawn.job
        );
    }

    #[test]
    fn steer_aims_from_where_the_pawn_stands_not_from_the_origin() {
        let feet = Vec3::new(5.0, 1.0, 5.0);
        let pose = Pose {
            feet,
            eye: feet + Vec3::Y,
            yaw: 0.0,
        };

        let ahead = steer(pose, Vec3::new(5.0, 1.0, 10.0));
        let to_the_right = steer(pose, Vec3::new(10.0, 1.0, 5.0));

        assert_eq!(ahead.yaw_delta, 0.0);
        assert_eq!(ahead.forward, 1.0);
        assert!((to_the_right.yaw_delta - per_tick_turn()).abs() < 1e-5);
    }

    fn per_tick_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    /// A target `distance` away, `degrees` clockwise of the `+Z` a pose at yaw `0` faces.
    fn bearing(degrees: f32, distance: f32) -> Vec3 {
        let angle = degrees.to_radians();
        Vec3::new(angle.sin() * distance, 1.0, angle.cos() * distance)
    }

    fn at_yaw(yaw: f32) -> Pose {
        Pose {
            yaw,
            ..pose_at(0.0, 0.0)
        }
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let pose = at_yaw(0.0);

        let right = steer(pose, bearing(90.0, 5.0));
        let left = steer(pose, bearing(-90.0, 5.0));
        let nearly_ahead = steer(pose, bearing(3.0, 5.0));
        let across_the_seam = steer(at_yaw(3.0), Vec3::new(-0.14, 1.0, -0.99) * 5.0);

        assert!(
            (right.yaw_delta - per_tick_turn()).abs() < 1e-5,
            "{right:?}"
        );
        assert!((left.yaw_delta + per_tick_turn()).abs() < 1e-5, "{left:?}");
        assert!(
            (nearly_ahead.yaw_delta - 3.0_f32.to_radians()).abs() < 1e-4,
            "no overshoot: {nearly_ahead:?}"
        );
        assert!(
            (across_the_seam.yaw_delta - per_tick_turn()).abs() < 1e-5,
            "the short way round the seam at pi: {across_the_seam:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let pose = at_yaw(0.0);

        let ahead = steer(pose, bearing(0.0, 5.0));
        let near_the_edge = steer(pose, bearing(59.0, 5.0));
        let past_the_edge = steer(pose, bearing(61.0, 5.0));
        let behind = steer(pose, bearing(180.0, 5.0));

        assert_eq!(ahead.forward, 1.0);
        assert_eq!(ahead.yaw_delta, 0.0);
        assert_eq!(near_the_edge.forward, 1.0);
        assert_eq!(past_the_edge.forward, 0.0);
        assert!(past_the_edge.yaw_delta > 0.0, "it turns in place");
        assert_eq!(behind.forward, 0.0);
    }
}
