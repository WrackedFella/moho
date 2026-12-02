//! What an idle pawn does with the colony's mining marks: take one, walk to it, dig it.
//!
//! [`step`] reads the marks, the grid and the pawn's pose and names the next action; the
//! caller applies it with the same physics step and mining action a possessed pawn uses.

use std::f32::consts::{PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::{Vec2, Vec3};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};
use crate::selection::{PAWN_HALF_EXTENTS, PawnId};

/// How close, horizontally, the feet must come to a waypoint's centre to have arrived, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;
/// Ticks without progress toward a waypoint before the pawn gives the mark up.
pub const STALL_TICKS: u32 = 120;
/// The fastest a pawn turns, in radians per second: one turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;
/// How far from facing the target a pawn may be and still walk, in radians.
pub const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;
/// Route searches one idle pawn starts in a tick.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;
/// Height of the capsule centre, where the eye is, above the feet.
pub const EYE_HEIGHT: f32 = PAWN_HALF_EXTENTS.y;

/// Where a pawn stands and which way it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    /// Radians; `0.0` faces +Z and the angle grows toward +X, so facing is `(sin, 0, cos)`.
    pub yaw: f32,
}

impl Pose {
    /// The capsule centre, where a dig starts from.
    pub fn eye(&self) -> Vec3 {
        self.feet + Vec3::Y * EYE_HEIGHT
    }
}

/// Watches a walk for lack of progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StallGuard {
    /// The least distance to the waypoint seen so far.
    best: Option<f32>,
    /// Ticks since the distance last dropped below `best`.
    stalled_ticks: u32,
}

impl StallGuard {
    /// Records this tick's distance to the waypoint; true once it has not dropped below the
    /// best seen for [`STALL_TICKS`] ticks.
    fn stalled(&mut self, distance: f32) -> bool {
        if self.best.is_none_or(|best| distance < best) {
            self.best = Some(distance);
            self.stalled_ticks = 0;
        } else {
            self.stalled_ticks += 1;
        }
        self.stalled_ticks >= STALL_TICKS
    }
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking the `route` to a stand cell beside the marked block, then digging it.
    Mine {
        mark: [i32; 3],
        route: Vec<BlockPos>,
        /// Index in `route` of the waypoint being walked to.
        next: usize,
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, the centre of a cell at its feet height.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming from the eye at `aim`.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// One tick of a pawn's turn and walk toward a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw this tick.
    pub yaw_delta: f32,
    /// Walking speed as a fraction of full speed, `0.0..=1.0`.
    pub forward: f32,
}

/// Whether a pawn standing in `cell` can dig `block` from there: within one column of it in
/// x and z, with its feet from one below to two above the block. Says nothing of whether the
/// cell can be stood on.
pub fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell - block;
    offset.x.abs() <= 1 && offset.z.abs() <= 1 && (-1..=2).contains(&offset.y)
}

/// The cell centre at feet height, which a walk aims for.
fn waypoint_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

const FACE_DIRECTIONS: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// The centres of `block`'s faces that no solid block covers.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = Vec3> + '_ {
    FACE_DIRECTIONS
        .into_iter()
        .filter(move |&dir| !grid.is_solid_at(block + dir))
        .map(move |dir| block.as_vec3() + Vec3::splat(0.5) + dir.as_vec3() * 0.5)
}

/// Looks for the nearest mark this pawn can reach and takes it. Makes at most
/// [`ROUTE_ATTEMPTS_PER_TICK`] route searches; the pawn resumes after them next tick.
fn claim_a_mark(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> bool {
    let from = feet_cell(pose.feet);
    let mut candidates: Vec<[i32; 3]> = marks
        .unclaimed()
        .filter(|&mark| exposed_faces(grid, BlockPos::from(mark)).next().is_some())
        .collect();
    candidates.sort_by_key(|&mark| (BlockPos::from(mark) - from).length_squared());

    let first = if pawn.search_from() < candidates.len() {
        pawn.search_from()
    } else {
        0
    };
    let attempted = candidates.iter().skip(first).take(ROUTE_ATTEMPTS_PER_TICK);
    for &mark in attempted {
        let block = BlockPos::from(mark);
        let Some(route) = route(
            grid,
            from,
            |cell| is_stand_cell(block, cell),
            block,
            ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if !marks.claim(mark, id) {
            continue;
        }
        pawn.select_slot(TOOL_SLOT);
        pawn.resume_search_from(0);
        pawn.job = Job::Mine {
            mark,
            route,
            next: 0,
            stall: StallGuard::default(),
        };
        return true;
    }
    let next_first = first + ROUTE_ATTEMPTS_PER_TICK;
    pawn.resume_search_from(if next_first < candidates.len() {
        next_first
    } else {
        0
    });
    false
}

/// Ends the pawn's job: releases the claim on its mark, if it holds one, and goes idle. The
/// mark itself stays.
pub fn end_job(pawn: &mut Pawn, marks: &mut MineMarks) {
    if let Job::Mine { mark, .. } = &pawn.job {
        marks.release(*mark);
    }
    pawn.job = Job::Idle;
}

/// After a dig that found nothing: the next search for a mark starts past the nearest one, so a
/// mark the pawn cannot dig does not keep it from the others.
pub fn pass_over_missed_mark(pawn: &mut Pawn) {
    pawn.resume_search_from(1);
}

/// One tick of a pawn on a mine job.
fn mine_tick(pawn: &mut Pawn, pose: Pose, marks: &mut MineMarks, grid: &VoxelGrid) -> JobAction {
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
    // `None` gives the claim up: the mark is gone, the way is blocked, the walk has stalled or
    // no face is left to dig.
    let action = if marks.contains(mark) {
        if let Some(&waypoint) = route.get(*next)
            && horizontal_distance(pose.feet, waypoint_centre(waypoint)) <= ARRIVE_RADIUS
        {
            *next += 1;
            *stall = StallGuard::default();
        }
        if let Some(&waypoint) = route.get(*next) {
            let to = waypoint_centre(waypoint);
            (standable(grid, waypoint) && !stall.stalled(horizontal_distance(pose.feet, to)))
                .then_some(JobAction::Walk { to })
        } else {
            let block = BlockPos::from(mark);
            let eye = pose.eye();
            exposed_faces(grid, block)
                .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
                .map(|aim| JobAction::Dig { block, aim })
        }
    } else {
        None
    };
    action.unwrap_or_else(|| {
        end_job(pawn, marks);
        JobAction::Wait
    })
}

/// Advances the job of pawn `id` one tick and names what it does now.
///
/// An idle pawn takes the nearest unclaimed, exposed, reachable mark and equips its tool; a
/// pawn on a mine job follows its route and digs from the stand cell. A mark that is gone,
/// a waypoint that cannot be stood on or no progress for [`STALL_TICKS`] gives the claim up and
/// leaves the pawn idle.
pub fn step(
    id: PawnId,
    pawn: &mut Pawn,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if pawn.job == Job::Idle && !claim_a_mark(id, pawn, pose, marks, grid) {
        return JobAction::Wait;
    }
    mine_tick(pawn, pose, marks, grid)
}

/// How a pawn at `pose` turns and walks to reach `to`: it turns toward the target at
/// [`TURN_RATE`], at most one tick's worth, and walks at full speed once within [`WALK_CONE`]
/// of facing it, else turns in place.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let offset = to - pose.feet;
    if offset.x == 0.0 && offset.z == 0.0 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let wanted = (offset.x.atan2(offset.z) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let per_tick = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: wanted.clamp(-per_tick, per_tick),
        forward: if wanted.abs() <= WALK_CONE { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::MINE_REACH;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const A: PawnId = PawnId(0);
    const B: PawnId = PawnId(1);

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Ground one block thick at y = 0 from -8 to 8; the feet stand at y = 1.
    fn flat_world() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in -8..=8 {
            for z in -8..=8 {
                grid.mutator().place(at(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn place_ore(grid: &mut VoxelGrid, pos: BlockPos) {
        grid.mutator().place(pos, 1, Some(7));
    }

    fn centre(x: i32, y: i32, z: i32) -> Vec3 {
        Vec3::new(x as f32 + 0.5, y as f32, z as f32 + 0.5)
    }

    /// A pose standing in the middle of cell `(x, y, z)`, facing +Z.
    fn standing(x: i32, y: i32, z: i32) -> Pose {
        Pose {
            feet: centre(x, y, z),
            yaw: 0.0,
        }
    }

    fn marks_at(positions: &[[i32; 3]]) -> MineMarks {
        let mut marks = MineMarks::default();
        for &pos in positions {
            marks.toggle(pos);
        }
        marks
    }

    fn claimed_by(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(marked, _)| *marked == pos)
            .and_then(|(_, mark)| mark.claimed_by)
    }

    fn any_claim(marks: &MineMarks) -> bool {
        marks.iter().any(|(_, mark)| mark.claimed_by.is_some())
    }

    fn is_idle(pawn: &Pawn) -> bool {
        pawn.job == Job::Idle
    }

    /// Steps until a `Dig` (at most `limit` ticks), moving the pawn onto each waypoint the
    /// moment it is asked to walk there; returns the distinct walk targets and the dig.
    fn walk_and_dig(
        pawn: &mut Pawn,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
        mut pose: Pose,
        limit: usize,
    ) -> (Vec<Vec3>, Option<(BlockPos, Vec3, Pose)>) {
        let mut targets: Vec<Vec3> = Vec::new();
        for _ in 0..limit {
            match step(A, pawn, pose, marks, grid) {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    if targets.last() != Some(&to) {
                        targets.push(to);
                    }
                    pose.feet = to;
                }
                JobAction::Dig { block, aim } => return (targets, Some((block, aim, pose))),
            }
        }
        (targets, None)
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = flat_world();
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();

        let action = step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(is_idle(&pawn));
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        // Ground three blocks thick: the marked block is buried, while the cells beside it on
        // the surface are standable and reachable, so only the exposed-face rule can refuse it.
        let mut grid = flat_world();
        for x in -8..=8 {
            for z in -8..=8 {
                for y in -2..=-1 {
                    place_ore(&mut grid, at(x, y, z));
                }
            }
        }
        let mut marks = marks_at(&[[4, -1, 0]]);
        let mut pawn = Pawn::default();

        let action = step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert!(!any_claim(&marks));
        assert!(marks.contains([4, -1, 0]), "the mark stays");
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(3, 1, 0));
        place_ore(&mut grid, at(-7, 1, 0));
        let mut marks = marks_at(&[[-7, 1, 0], [3, 1, 0]]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, [3, 1, 0]), Some(A));
        assert_eq!(claimed_by(&marks, [-7, 1, 0]), None);
        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == [3, 1, 0]),
            "{:?}",
            pawn.job
        );
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
    }

    #[test]
    fn equidistant_marks_are_taken_in_key_order() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        place_ore(&mut grid, at(-4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0], [-4, 1, 0]]);
        let mut pawn = Pawn::default();

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, [-4, 1, 0]), Some(A));
        assert_eq!(claimed_by(&marks, [4, 1, 0]), None);
    }

    #[test]
    fn an_unreachable_mark_is_passed_over_for_a_reachable_one() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(-2, 1, 0));
        place_ore(&mut grid, at(6, 1, 0));
        // A two-high ring around the nearer block's neighbourhood walls the pawn off from it.
        for x in -3..=-1 {
            for z in -1..=1 {
                if (x, z) != (-2, 0) {
                    for y in 1..=2 {
                        place_ore(&mut grid, at(x, y, z));
                    }
                }
            }
        }
        let mut marks = marks_at(&[[-2, 1, 0], [6, 1, 0]]);
        let mut pawn = Pawn::default();

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, [-2, 1, 0]), None);
        assert_eq!(claimed_by(&marks, [6, 1, 0]), Some(A));
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();

        let (targets, dug) = walk_and_dig(&mut pawn, &mut marks, &grid, standing(0, 1, 0), 20);

        assert_eq!(targets, [centre(1, 1, 0), centre(2, 1, 0), centre(3, 1, 0)]);
        let (block, _, pose) = dug.expect("the pawn digs once it has walked the route");
        assert_eq!(block, at(4, 1, 0));
        assert_eq!(feet_cell_of(pose), at(3, 1, 0));
    }

    fn feet_cell_of(pose: Pose) -> BlockPos {
        at(
            pose.feet.x.floor() as i32,
            pose.feet.y.floor() as i32,
            pose.feet.z.floor() as i32,
        )
    }

    #[test]
    fn a_waiting_walker_is_told_the_same_waypoint_again() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let pose = standing(0, 1, 0);
        step(A, &mut pawn, pose, &mut marks, &grid);

        let first = step(A, &mut pawn, pose, &mut marks, &grid);
        let second = step(A, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(
            first,
            JobAction::Walk {
                to: centre(1, 1, 0)
            }
        );
        assert_eq!(second, first);
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let dig_from = |feet: Vec3| {
            let mut marks = marks_at(&[[4, 1, 0]]);
            let mut pawn = Pawn::default();
            pawn.job = Job::Mine {
                mark: [4, 1, 0],
                route: Vec::new(),
                next: 0,
                stall: StallGuard::default(),
            };
            step(A, &mut pawn, Pose { feet, yaw: 0.0 }, &mut marks, &grid)
        };

        let from_the_west = dig_from(centre(3, 1, 0));
        let from_the_east = dig_from(centre(5, 1, 0));
        let from_above = dig_from(Vec3::new(4.5, 3.0, 0.5));
        let from_the_north = dig_from(centre(4, 1, 1));

        let aim = |dug: JobAction| match dug {
            JobAction::Dig { block, aim } => {
                assert_eq!(block, at(4, 1, 0));
                aim
            }
            other => panic!("expected a dig, got {other:?}"),
        };
        assert!(aim(from_the_west).distance(Vec3::new(4.0, 1.5, 0.5)) < 1e-4);
        assert!(aim(from_the_east).distance(Vec3::new(5.0, 1.5, 0.5)) < 1e-4);
        assert!(aim(from_above).distance(Vec3::new(4.5, 2.0, 0.5)) < 1e-4);
        assert!(aim(from_the_north).distance(Vec3::new(4.5, 1.5, 1.0)) < 1e-4);
    }

    #[test]
    fn the_dig_skips_a_face_another_block_covers() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        place_ore(&mut grid, at(3, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        pawn.job = Job::Mine {
            mark: [4, 1, 0],
            route: Vec::new(),
            next: 0,
            stall: StallGuard::default(),
        };
        // Standing on the floor two cells west: the covered west face is the nearest of the
        // block's faces to the eye, the top the nearest of those left.
        let pose = Pose {
            feet: Vec3::new(2.5, 1.0, 0.7),
            yaw: 0.0,
        };

        let action = step(A, &mut pawn, pose, &mut marks, &grid);

        let JobAction::Dig { aim, .. } = action else {
            panic!("expected a dig, got {action:?}");
        };
        assert!(
            aim.distance(Vec3::new(4.5, 2.0, 0.5)) < 1e-4,
            "the west face is covered, so the top face is aimed at: {aim}"
        );
    }

    #[test]
    fn stand_cells_are_the_columns_around_the_block_and_the_height_band() {
        let block = at(10, 5, -3);

        let inside: Vec<_> = [
            at(10, 5, -3),
            at(9, 5, -3),
            at(11, 5, -2),
            at(9, 4, -4),
            at(11, 7, -4),
        ]
        .into_iter()
        .map(|cell| is_stand_cell(block, cell))
        .collect();
        let outside: Vec<_> = [
            at(12, 5, -3),
            at(8, 5, -3),
            at(10, 5, -1),
            at(10, 5, -5),
            at(10, 3, -3),
            at(10, 8, -3),
        ]
        .into_iter()
        .map(|cell| is_stand_cell(block, cell))
        .collect();

        assert!(inside.iter().all(|&yes| yes), "{inside:?}");
        assert!(outside.iter().all(|&yes| !yes), "{outside:?}");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(3000))]

        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (-50..50i32, -50..50i32, -50..50i32),
            offset in (-6..=6i32, -6..=6i32, -6..=6i32),
        ) {
            let block = at(block.0, block.1, block.2);
            let cell = block + at(offset.0, offset.1, offset.2);
            if is_stand_cell(block, cell) {
                let eye = Pose { feet: centre(cell.x, cell.y, cell.z), yaw: 0.0 }.eye();

                let farthest_corner = (0..8)
                    .map(|corner| {
                        block.as_vec3()
                            + Vec3::new((corner & 1) as f32, ((corner >> 1) & 1) as f32, ((corner >> 2) & 1) as f32)
                    })
                    .map(|corner| corner.distance(eye))
                    .fold(0.0_f32, f32::max);

                prop_assert!(
                    farthest_corner <= MINE_REACH,
                    "a dig from {cell} at {block} reaches {farthest_corner} m"
                );
            }
        }
    }

    #[test]
    fn at_most_four_route_attempts_are_made_in_a_tick() {
        let mut grid = flat_world();
        // Five blocks floating three high: nearer than the far mark, with no way up to them.
        let floating = [[1, 3, 1], [2, 3, 1], [1, 3, -1], [2, 3, -1], [3, 3, 0]];
        for [x, y, z] in floating {
            place_ore(&mut grid, at(x, y, z));
        }
        place_ore(&mut grid, at(7, 1, 0));
        let mut all = floating.to_vec();
        all.push([7, 1, 0]);
        let mut marks = marks_at(&all);
        let mut pawn = Pawn::default();
        assert_eq!(ROUTE_ATTEMPTS_PER_TICK, 4);

        let first = step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);
        let after_first = (is_idle(&pawn), any_claim(&marks));
        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(first, JobAction::Wait, "four failed searches use the tick");
        assert_eq!(after_first, (true, false));
        assert_eq!(
            claimed_by(&marks, [7, 1, 0]),
            Some(A),
            "the next tick reaches the fifth and sixth marks"
        );
    }

    #[test]
    fn arrival_is_horizontal_only() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let route = vec![at(1, 1, 0), at(2, 1, 0), at(3, 1, 0)];
        let walking_from = |feet: Vec3| {
            let mut marks = marks_at(&[[4, 1, 0]]);
            let mut pawn = Pawn::default();
            pawn.job = Job::Mine {
                mark: [4, 1, 0],
                route: route.clone(),
                next: 0,
                stall: StallGuard::default(),
            };
            step(A, &mut pawn, Pose { feet, yaw: 0.0 }, &mut marks, &grid)
        };

        // 0.3 m off horizontally and 0.4 m off vertically: arrived at the first waypoint.
        let near = walking_from(Vec3::new(1.5 + 0.3, 1.4, 0.5));
        // 0.5 m off horizontally: not yet.
        let far = walking_from(Vec3::new(1.5 + 0.5, 1.0, 0.5));

        assert_eq!(
            near,
            JobAction::Walk {
                to: centre(2, 1, 0)
            }
        );
        assert_eq!(
            far,
            JobAction::Walk {
                to: centre(1, 1, 0)
            }
        );
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let pose = standing(0, 1, 0);
        step(A, &mut pawn, pose, &mut marks, &grid);
        let walking = step(A, &mut pawn, pose, &mut marks, &grid);
        marks.toggle([4, 1, 0]);

        let after = step(A, &mut pawn, pose, &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(after, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert!(!marks.contains([4, 1, 0]), "the mark is not brought back");
        assert!(grid.is_solid_at(at(4, 1, 0)), "the block is not removed");
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let pose = standing(0, 1, 0);
        step(A, &mut pawn, pose, &mut marks, &grid);
        grid.mutator().remove(at(4, 1, 0));
        marks.block_removed([4, 1, 0]);

        let after = step(A, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(after, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert!(!any_claim(&marks));
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let (mut first, mut second) = (Pawn::default(), Pawn::default());
        step(A, &mut first, standing(0, 1, 0), &mut marks, &grid);

        let action = step(B, &mut second, standing(0, 1, 1), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(is_idle(&second));
        assert_eq!(claimed_by(&marks, [4, 1, 0]), Some(A), "still the first's");
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let pose = standing(0, 1, 0);

        let mut released_on = None;
        for tick in 1..=STALL_TICKS + 5 {
            step(A, &mut pawn, pose, &mut marks, &grid);
            if is_idle(&pawn) {
                released_on = Some(tick);
                break;
            }
        }

        let released_on = released_on.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS..=STALL_TICKS + 2).contains(&released_on),
            "gave up on tick {released_on}"
        );
        assert!(marks.contains([4, 1, 0]), "the mark stays");
        assert_eq!(claimed_by(&marks, [4, 1, 0]), None);
    }

    #[test]
    fn progress_toward_the_waypoint_keeps_the_claim() {
        // The rule: progress is the horizontal distance to the current waypoint dropping below
        // the best seen so far; any strict decrease resets the stall counter.
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let mut pose = standing(0, 1, 0);

        for tick in 0..3 * STALL_TICKS {
            if tick % 100 == 99 {
                pose.feet.x += 0.1;
            }
            step(A, &mut pawn, pose, &mut marks, &grid);
        }

        assert!(!is_idle(&pawn), "a slow walker is still walking");
        assert_eq!(claimed_by(&marks, [4, 1, 0]), Some(A));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let pose = standing(0, 1, 0);
        step(A, &mut pawn, pose, &mut marks, &grid);
        let walking = step(A, &mut pawn, pose, &mut marks, &grid);
        grid.mutator().place(at(1, 1, 0), 1, None);

        let after = step(A, &mut pawn, pose, &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(after, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert!(marks.contains([4, 1, 0]), "the mark stays");
        assert_eq!(claimed_by(&marks, [4, 1, 0]), None);
    }

    fn per_tick_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    /// A target 5 m ahead of `from` along `yaw`.
    fn target_along(from: Vec3, yaw: f32) -> Vec3 {
        from + Vec3::new(yaw.sin(), 0.0, yaw.cos()) * 5.0
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let feet = Vec3::new(0.0, 1.0, 0.0);
        let facing = |yaw: f32| Pose { feet, yaw };
        let limit = per_tick_turn();

        let far_right = steer(facing(0.0), target_along(feet, 1.5));
        let far_left = steer(facing(0.0), target_along(feet, -1.5));
        let nearly_there = steer(facing(0.0), target_along(feet, 0.01));
        let across_the_wrap = steer(facing(3.0), target_along(feet, -3.0));

        assert!((far_right.yaw_delta - limit).abs() < 1e-5, "{far_right:?}");
        assert!((far_left.yaw_delta + limit).abs() < 1e-5, "{far_left:?}");
        assert!(
            (nearly_there.yaw_delta - 0.01).abs() < 1e-4,
            "a small turn is made whole, not overshot: {nearly_there:?}"
        );
        assert!(
            (across_the_wrap.yaw_delta - limit).abs() < 1e-5,
            "the short way round passes through pi: {across_the_wrap:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let feet = Vec3::new(0.0, 1.0, 0.0);
        let pose = Pose { feet, yaw: 0.0 };
        let off_by = |degrees: f32| steer(pose, target_along(feet, degrees.to_radians()));

        let straight = off_by(0.0);
        let near_the_edge = off_by(59.0);
        let past_the_edge = off_by(61.0);
        let sideways = off_by(90.0);
        let behind = off_by(180.0);

        assert_eq!(straight.forward, 1.0);
        assert_eq!(near_the_edge.forward, 1.0);
        assert_eq!(past_the_edge.forward, 0.0, "turn in place first");
        assert_eq!(sideways.forward, 0.0);
        assert_eq!(behind.forward, 0.0);
        assert!(straight.yaw_delta.abs() < 1e-5, "nothing to turn");
    }

    #[test]
    fn a_mark_under_the_pawns_own_feet_is_dug_without_a_walk() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(0, 1, 0));
        let mut marks = marks_at(&[[0, 1, 0]]);
        let mut pawn = Pawn::default();

        let action = step(A, &mut pawn, standing(0, 2, 0), &mut marks, &grid);

        let JobAction::Dig { block, aim } = action else {
            panic!("expected a dig without walking, got {action:?}");
        };
        assert_eq!(block, at(0, 1, 0));
        assert!(
            aim.distance(Vec3::new(0.5, 2.0, 0.5)) < 1e-4,
            "the top face is the only exposed one: {aim}"
        );
    }

    #[test]
    fn a_mark_at_head_height_in_a_neighbouring_column_is_dug_without_a_walk() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(1, 2, 0));
        let mut marks = marks_at(&[[1, 2, 0]]);
        let mut pawn = Pawn::default();

        let action = step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert!(
            matches!(action, JobAction::Dig { block, .. } if block == at(1, 2, 0)),
            "{action:?}"
        );
    }

    #[test]
    fn the_dig_from_each_side_removes_exactly_the_marked_block() {
        let neighbours = [(3, 0), (5, 0), (4, -1), (4, 1)];
        for (x, z) in neighbours {
            let mut grid = flat_world();
            place_ore(&mut grid, at(4, 1, 0));
            let mut marks = marks_at(&[[4, 1, 0]]);
            let mut pawn = Pawn::default();
            let pose = standing(x, 1, z);

            let action = step(A, &mut pawn, pose, &mut marks, &grid);

            let JobAction::Dig { block, aim } = action else {
                panic!("from ({x}, {z}) expected a dig, got {action:?}");
            };
            assert_eq!(block, at(4, 1, 0));
            let outcome = pawn
                .dig(
                    &mut grid,
                    pose.eye(),
                    (aim - pose.eye()).normalize(),
                    MINE_REACH,
                )
                .unwrap_or_else(|| panic!("from ({x}, {z}) the dig hit nothing"));
            assert_eq!(outcome.block_pos, at(4, 1, 0), "from ({x}, {z})");
        }
    }

    #[test]
    fn each_waypoint_gets_a_fresh_stall_budget() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        pawn.job = Job::Mine {
            mark: [4, 1, 0],
            route: vec![at(1, 1, 0), at(2, 1, 0), at(3, 1, 0)],
            next: 0,
            stall: StallGuard::default(),
        };
        let start = standing(0, 1, 0);
        let on_the_first_waypoint = standing(1, 1, 0);

        for _ in 0..STALL_TICKS - 20 {
            step(A, &mut pawn, start, &mut marks, &grid);
        }
        step(A, &mut pawn, on_the_first_waypoint, &mut marks, &grid);
        for _ in 0..STALL_TICKS - 20 {
            step(A, &mut pawn, on_the_first_waypoint, &mut marks, &grid);
        }
        let still_walking = !is_idle(&pawn);
        let mut gave_up = false;
        for _ in 0..40 {
            step(A, &mut pawn, on_the_first_waypoint, &mut marks, &grid);
            gave_up |= is_idle(&pawn);
        }

        assert!(
            still_walking,
            "the second waypoint's budget started when the first was reached"
        );
        assert!(gave_up, "and runs out on its own");
    }

    #[test]
    fn after_a_missed_dig_the_next_claim_skips_the_nearest_mark() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(3, 1, 0));
        place_ore(&mut grid, at(6, 1, 0));
        let mut marks = marks_at(&[[3, 1, 0], [6, 1, 0]]);
        let mut pawn = Pawn::default();
        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);
        assert_eq!(
            claimed_by(&marks, [3, 1, 0]),
            Some(A),
            "setup: nearest first"
        );
        end_job(&mut pawn, &mut marks);
        pass_over_missed_mark(&mut pawn);

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, [6, 1, 0]), Some(A));
        assert_eq!(claimed_by(&marks, [3, 1, 0]), None);
    }

    #[test]
    fn after_a_missed_dig_the_only_mark_is_tried_again() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(3, 1, 0));
        let mut marks = marks_at(&[[3, 1, 0]]);
        let mut pawn = Pawn::default();
        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);
        end_job(&mut pawn, &mut marks);
        pass_over_missed_mark(&mut pawn);

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, [3, 1, 0]), Some(A));
    }

    #[test]
    fn the_eye_is_the_capsule_centre_above_the_feet() {
        let pose = Pose {
            feet: Vec3::new(2.0, 3.0, 4.0),
            yaw: 0.3,
        };

        let eye = pose.eye();

        assert!(
            eye.distance(Vec3::new(2.0, 3.0 + 1.15, 4.0)) < 1e-5,
            "{eye}"
        );
    }

    #[test]
    fn a_pawn_that_keeps_closing_in_never_gives_up() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let mut pose = standing(0, 1, 0);
        let mut went_idle = false;

        for _ in 0..3 * STALL_TICKS {
            pose.feet.x += 0.002;
            step(A, &mut pawn, pose, &mut marks, &grid);
            went_idle |= is_idle(&pawn);
        }

        assert!(
            !went_idle,
            "a pawn getting nearer every tick is not stalled"
        );
    }

    #[test]
    fn a_pawn_that_backs_away_gives_up() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(4, 1, 0));
        let mut marks = marks_at(&[[4, 1, 0]]);
        let mut pawn = Pawn::default();
        let mut pose = standing(0, 1, 0);
        let mut went_idle = false;

        for _ in 0..2 * STALL_TICKS {
            pose.feet.x -= 0.01;
            step(A, &mut pawn, pose, &mut marks, &grid);
            went_idle |= is_idle(&pawn);
        }

        assert!(went_idle, "walking away from the waypoint is no progress");
    }

    #[test]
    fn the_nearest_mark_is_nearest_to_where_the_pawn_stands() {
        let mut grid = flat_world();
        place_ore(&mut grid, at(3, 1, 0));
        place_ore(&mut grid, at(-5, 1, 0));
        let mut marks = marks_at(&[[3, 1, 0], [-5, 1, 0]]);
        let mut pawn = Pawn::default();

        step(A, &mut pawn, standing(6, 1, 0), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, [3, 1, 0]), Some(A));
        assert_eq!(claimed_by(&marks, [-5, 1, 0]), None);
    }

    const FLOATING: [[i32; 3]; 5] = [[1, 3, 1], [2, 3, 1], [1, 3, -1], [2, 3, -1], [3, 3, 0]];

    #[test]
    fn a_search_cursor_past_the_end_of_a_shrunken_list_starts_over() {
        let mut grid = flat_world();
        for [x, y, z] in FLOATING {
            place_ore(&mut grid, at(x, y, z));
        }
        place_ore(&mut grid, at(7, 1, 0));
        let mut all = FLOATING.to_vec();
        all.push([7, 1, 0]);
        let mut marks = marks_at(&all);
        let mut pawn = Pawn::default();
        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);
        marks.toggle([3, 3, 0]);
        marks.toggle([2, 3, -1]);

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(
            claimed_by(&marks, [7, 1, 0]),
            Some(A),
            "the four marks left are tried from the first"
        );
    }

    #[test]
    fn a_full_pass_of_failures_starts_the_next_search_from_the_nearest() {
        let mut grid = flat_world();
        for [x, y, z] in &FLOATING[..4] {
            place_ore(&mut grid, at(*x, *y, *z));
        }
        let mut marks = marks_at(&FLOATING[..4]);
        let mut pawn = Pawn::default();
        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);
        place_ore(&mut grid, at(2, 1, 0));
        marks.toggle([2, 1, 0]);

        step(A, &mut pawn, standing(0, 1, 0), &mut marks, &grid);

        assert_eq!(
            claimed_by(&marks, [2, 1, 0]),
            Some(A),
            "a new nearest mark is not skipped by an old cursor"
        );
    }

    #[test]
    fn steer_aims_from_the_feet_wherever_they_are() {
        let feet = Vec3::new(10.0, 1.0, -4.0);

        let step = steer(Pose { feet, yaw: 0.95 }, target_along(feet, 1.0));

        assert!((step.yaw_delta - 0.05).abs() < 1e-4, "{step:?}");
    }

    #[test]
    fn steer_stands_still_for_a_target_straight_above_or_below() {
        let feet = Vec3::new(0.0, 1.0, 0.0);

        let above = steer(Pose { feet, yaw: 1.0 }, Vec3::new(0.0, 5.0, 0.0));

        assert_eq!(
            above,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            }
        );
    }

    #[test]
    fn steer_turns_toward_a_target_on_an_axis() {
        let feet = Vec3::new(0.0, 1.0, 0.0);
        let limit = per_tick_turn();

        let along_x = steer(Pose { feet, yaw: 0.0 }, Vec3::new(5.0, 1.0, 0.0));
        let along_z = steer(Pose { feet, yaw: 0.5 }, Vec3::new(0.0, 1.0, 5.0));

        assert!((along_x.yaw_delta - limit).abs() < 1e-5, "{along_x:?}");
        assert!(
            (along_z.yaw_delta + 0.5_f32.min(limit)).abs() < 1e-5,
            "{along_z:?}"
        );
        assert_eq!(along_z.forward, 1.0);
    }

    #[test]
    fn steer_takes_the_short_way_across_the_yaw_wrap() {
        let feet = Vec3::new(0.0, 1.0, 0.0);
        let limit = per_tick_turn();

        let upward = steer(Pose { feet, yaw: 3.1 }, target_along(feet, -3.1));
        let downward = steer(Pose { feet, yaw: -3.1 }, target_along(feet, 3.1));

        let gap = TAU - 6.2;
        assert!((upward.yaw_delta - gap).abs() < 1e-4, "{upward:?}");
        assert!((downward.yaw_delta + gap).abs() < 1e-4, "{downward:?}");
        assert!(upward.yaw_delta.abs() <= limit + 1e-6);
        assert!(downward.yaw_delta.abs() <= limit + 1e-6);
        assert_eq!(upward.forward, 1.0, "nearly facing it, so it walks");
    }
}
