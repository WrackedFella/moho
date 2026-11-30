//! What an idle pawn does on its own: claim a marked block, walk to it over the ground and
//! dig it, one tick at a time from sim state.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::{Vec2, Vec3};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{self, ROUTE_NODE_BUDGET, feet_cell, standable};

/// Routes an idle pawn searches for in one tick before it leaves the rest to the next.
const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// How far off its heading a pawn may be and still walk rather than turn in place.
const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;

/// Distance a walk must close on its waypoint to count as progress, in metres.
const PROGRESS: f32 = 0.01;

/// The six face directions of a block.
const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint before the pawn gives the mark up.
pub const STALL_TICKS: u32 = 120;

/// The fastest turn, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// What a pawn is doing on its own.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Looking for a mark to take. `resume_after` is the last mark a tick that ran out of
    /// route attempts tried; the next tick continues after it.
    Idle { resume_after: Option<BlockPos> },
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

impl Default for Job {
    fn default() -> Self {
        Self::Idle { resume_after: None }
    }
}

/// Counts the ticks a walk has made no progress.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StallGuard {
    best: Option<f32>,
    ticks: u32,
}

impl StallGuard {
    /// Records the distance left to the waypoint; whether the walk has stalled.
    fn stalled(&mut self, distance: f32) -> bool {
        match self.best {
            Some(best) if distance >= best - PROGRESS => self.ticks += 1,
            _ => {
                self.best = Some(distance);
                self.ticks = 0;
            }
        }
        self.ticks >= STALL_TICKS
    }
}

/// Where a pawn is: its feet, its eye (the capsule centre) and its facing, 0 along +Z and
/// positive toward +X.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub eye: Vec3,
    pub yaw: f32,
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    Walk { to: Vec3 },
    Dig { block: BlockPos, aim: Vec3 },
}

/// A tick's turn and walk, as plain numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    pub yaw_delta: f32,
    pub forward: f32,
}

/// Whether `block` has a face open to the air.
fn exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    FACES.iter().any(|&face| !grid.is_solid_at(block + face))
}

/// Cells a pawn digs `block` from: beside it, within one column, with the feet from one
/// below to two above it. Never its own column, so the dig is always inside the reach.
fn is_stand_cell(cell: BlockPos, block: BlockPos) -> bool {
    let (dx, dz) = ((cell.x - block.x).abs(), (cell.z - block.z).abs());
    dx <= 1 && dz <= 1 && (dx, dz) != (0, 0) && (block.y - 1..=block.y + 2).contains(&cell.y)
}

/// The centre of the cell's floor.
fn waypoint_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

/// Takes the nearest unclaimed, exposed mark the pawn can route to, trying at most
/// `ROUTE_ATTEMPTS_PER_TICK` marks; the job to hold afterwards.
fn claim_a_mark(
    resume_after: Option<BlockPos>,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> Job {
    let feet = feet_cell(pose.feet);
    let mut candidates: Vec<[i32; 3]> = marks
        .unclaimed()
        .filter(|pos| exposed(grid, BlockPos::from_array(*pos)))
        .collect();
    candidates.sort_by_key(|pos| ((BlockPos::from_array(*pos) - feet).length_squared(), *pos));
    let first = resume_after
        .and_then(|tried| candidates.iter().position(|pos| *pos == tried.to_array()))
        .map_or(0, |index| index + 1);

    let mut last_tried = None;
    for pos in candidates.iter().skip(first).take(ROUTE_ATTEMPTS_PER_TICK) {
        let block = BlockPos::from_array(*pos);
        let found = routing::route(
            grid,
            feet,
            |cell| is_stand_cell(cell, block),
            block,
            ROUTE_NODE_BUDGET,
        );
        if let Some(route) = found {
            marks.claim(*pos, id);
            pawn.select_slot(TOOL_SLOT);
            return Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
        }
        last_tried = Some(block);
    }
    let more_to_try = first + ROUTE_ATTEMPTS_PER_TICK < candidates.len();
    Job::Idle {
        resume_after: last_tried.filter(|_| more_to_try),
    }
}

/// Gives the claim on `block` up and goes back to looking.
fn give_up(job: &mut Job, marks: &mut MineMarks, block: BlockPos) -> JobAction {
    marks.release(block.to_array());
    *job = Job::default();
    JobAction::Wait
}

/// Runs one tick of `job` for `pawn`.
///
/// An idle pawn takes a mark and walks on the same tick. A pawn on a mark walks its route,
/// then digs; the dig ends the job and releases the claim. A mark that is gone, covered or
/// out of reach by a route that broke or a walk that stalled sends the pawn back to idle.
pub fn step(
    job: &mut Job,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if let Job::Idle { resume_after } = *job {
        *job = claim_a_mark(resume_after, pawn, id, pose, marks, grid);
    }
    let Job::Mine {
        mark,
        route,
        next,
        stall,
    } = &mut *job
    else {
        return JobAction::Wait;
    };
    let block = *mark;
    if !marks.contains(block.to_array()) {
        *job = Job::default();
        return JobAction::Wait;
    }
    if !exposed(grid, block) {
        return give_up(job, marks, block);
    }

    while let Some(&cell) = route.get(*next) {
        let centre = waypoint_centre(cell);
        let away = Vec2::new(pose.feet.x - centre.x, pose.feet.z - centre.z).length();
        if away > ARRIVE_RADIUS {
            break;
        }
        *next += 1;
        *stall = StallGuard::default();
    }

    if let Some(&cell) = route.get(*next) {
        let centre = waypoint_centre(cell);
        let away = Vec2::new(pose.feet.x - centre.x, pose.feet.z - centre.z).length();
        if !standable(grid, cell) || stall.stalled(away) {
            return give_up(job, marks, block);
        }
        return JobAction::Walk { to: centre };
    }

    let middle = block.as_vec3() + Vec3::splat(0.5);
    let aim = FACES
        .iter()
        .filter(|&&face| !grid.is_solid_at(block + face))
        .map(|&face| middle + face.as_vec3() * 0.5)
        .min_by(|a, b| a.distance(pose.eye).total_cmp(&b.distance(pose.eye)))
        .unwrap_or(middle);
    give_up(job, marks, block);
    JobAction::Dig { block, aim }
}

/// The turn and walk that bring a pawn at `pose` toward `to`: turn at `TURN_RATE`, never
/// past the target, and walk at full speed once within 60 degrees of facing it.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.feet.x, to.z - pose.feet.z);
    if dx.hypot(dz) < 1e-4 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let off = (dx.atan2(dz) - pose.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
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
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const SIDE: i32 = 20;
    const PAWN: PawnId = PawnId(0);
    /// The height of the capsule centre over the feet.
    const EYE_HEIGHT: f32 = 1.15;

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Ground of four blocks over `SIDE` x `SIDE`: its walking surface is the cells at y = 4.
    fn platform() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(at(0, 0, 0), at(SIDE - 1, 3, SIDE - 1), 0);
        grid
    }

    fn fill(grid: &mut VoxelGrid, min: BlockPos, max: BlockPos) {
        grid.mutator().fill_region(min, max, 1);
    }

    /// Feet resting just above the floor of `cell`, facing +Z.
    fn standing_in(cell: BlockPos) -> Pose {
        pose_at(Vec3::new(
            cell.x as f32 + 0.5,
            cell.y as f32 + 0.01,
            cell.z as f32 + 0.5,
        ))
    }

    fn pose_at(feet: Vec3) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    struct World {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
        job: Job,
    }

    impl World {
        fn new(grid: VoxelGrid) -> Self {
            Self {
                grid,
                marks: MineMarks::default(),
                pawn: Pawn::default(),
                job: Job::default(),
            }
        }

        fn mark(&mut self, pos: BlockPos) {
            self.marks.toggle(pos.to_array());
        }

        fn step(&mut self, pose: Pose) -> JobAction {
            step(
                &mut self.job,
                &mut self.pawn,
                PAWN,
                pose,
                &mut self.marks,
                &self.grid,
            )
        }

        fn claimed_by(&self, pos: BlockPos) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(marked, _)| *marked == pos.to_array())
                .and_then(|(_, mark)| mark.claimed_by)
        }

        fn is_mining(&self) -> bool {
            matches!(self.job, Job::Mine { .. })
        }

        fn route(&self) -> Vec<BlockPos> {
            match &self.job {
                Job::Mine { route, .. } => route.clone(),
                other @ Job::Idle { .. } => panic!("not mining: {other:?}"),
            }
        }

        /// Feet on the surface under the horizontal position of `to`.
        fn feet_under(&self, to: Vec3) -> Vec3 {
            let (x, z) = (to.x.floor() as i32, to.z.floor() as i32);
            let top = (0..40)
                .rev()
                .find(|&y| self.grid.is_solid_at(at(x, y, z)))
                .expect("ground under the waypoint");
            Vec3::new(to.x, top as f32 + 1.01, to.z)
        }
    }

    struct Driven {
        targets: Vec<Vec3>,
        block: BlockPos,
        aim: Vec3,
        pose: Pose,
    }

    /// Steps the job with the pawn teleporting onto every waypoint it is told to walk to,
    /// until it digs.
    fn drive(world: &mut World, start: BlockPos) -> Driven {
        let mut pose = standing_in(start);
        let mut targets = Vec::new();
        for _ in 0..200 {
            match world.step(pose) {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    targets.push(to);
                    pose = pose_at(world.feet_under(to));
                }
                JobAction::Dig { block, aim } => {
                    return Driven {
                        targets,
                        block,
                        aim,
                        pose,
                    };
                }
            }
        }
        panic!("the pawn never dug; walked {targets:?}");
    }

    fn horizontal(v: Vec3) -> (f32, f32) {
        (v.x, v.z)
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut world = World::new(platform());

        let action = world.step(standing_in(at(5, 4, 5)));

        assert_eq!(action, JobAction::Wait);
        assert!(!world.is_mining());
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = platform();
        let capped = at(5, 3, 5);
        fill(&mut grid, at(5, 4, 5), at(5, 4, 5));
        let mut world = World::new(grid);
        world.mark(capped);

        let actions: Vec<JobAction> = (0..3)
            .map(|_| world.step(standing_in(at(4, 4, 5))))
            .collect();

        assert!(actions.iter().all(|a| *a == JobAction::Wait), "{actions:?}");
        assert!(!world.is_mining());
        assert_eq!(world.claimed_by(capped), None);
        assert!(world.marks.contains(capped.to_array()), "the mark stays");
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = platform();
        let enclosed = at(8, 3, 14);
        fill(&mut grid, at(7, 4, 13), at(9, 5, 13));
        fill(&mut grid, at(7, 4, 15), at(9, 5, 15));
        fill(&mut grid, at(7, 4, 14), at(7, 5, 14));
        fill(&mut grid, at(9, 4, 14), at(9, 5, 14));
        let (near, far) = (at(14, 3, 14), at(3, 3, 2));
        let mut world = World::new(grid);
        for pos in [enclosed, near, far] {
            world.mark(pos);
        }
        world.pawn.select_slot(3);
        assert_eq!(world.pawn.equipped_tool, None, "setup: no tool in hand");

        world.step(standing_in(at(3, 4, 14)));

        match &world.job {
            Job::Mine { mark, .. } => assert_eq!(*mark, near, "the nearest one it can reach"),
            other @ Job::Idle { .. } => panic!("not mining: {other:?}"),
        }
        assert_eq!(world.claimed_by(near), Some(PAWN));
        assert_eq!(world.claimed_by(enclosed), None);
        assert_eq!(world.claimed_by(far), None);
        assert_eq!(world.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(world.pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut world = World::new(platform());
        let block = at(9, 3, 10);
        world.mark(block);
        world.marks.claim(block.to_array(), PawnId(1));

        let action = world.step(standing_in(at(5, 4, 10)));

        assert_eq!(action, JobAction::Wait);
        assert!(!world.is_mining());
        assert_eq!(world.claimed_by(block), Some(PawnId(1)), "still theirs");
    }

    #[test]
    fn at_most_four_routes_are_tried_a_tick_and_the_search_resumes_past_them() {
        for (dead_ends, claimed_on_first_tick) in [(3, true), (4, false)] {
            let mut grid = platform();
            let mut enclosed = Vec::new();
            for cx in [2, 6, 10, 14].into_iter().take(dead_ends) {
                fill(&mut grid, at(cx - 1, 4, 5), at(cx + 1, 5, 5));
                fill(&mut grid, at(cx - 1, 4, 7), at(cx + 1, 5, 7));
                fill(&mut grid, at(cx - 1, 4, 6), at(cx - 1, 5, 6));
                fill(&mut grid, at(cx + 1, 4, 6), at(cx + 1, 5, 6));
                enclosed.push(at(cx, 3, 6));
            }
            let reachable = at(10, 3, 18);
            let mut world = World::new(grid);
            for pos in enclosed.iter().copied().chain([reachable]) {
                world.mark(pos);
            }
            let pose = standing_in(at(10, 4, 2));

            world.step(pose);
            let after_one_tick = world.claimed_by(reachable);
            world.step(pose);
            let after_two_ticks = world.claimed_by(reachable);

            let first = claimed_on_first_tick.then_some(PAWN);
            assert_eq!(after_one_tick, first, "{dead_ends} dead ends, tick 1");
            assert_eq!(after_two_ticks, Some(PAWN), "{dead_ends} dead ends, tick 2");
        }
    }

    #[test]
    fn two_equidistant_reachable_marks_go_to_the_lower_key() {
        let (low, high) = (at(9, 3, 8), at(9, 3, 12));
        let mut world = World::new(platform());
        world.mark(high);
        world.mark(low);

        world.step(standing_in(at(5, 4, 10)));

        match &world.job {
            Job::Mine { mark, .. } => assert_eq!(*mark, low),
            other @ Job::Idle { .. } => panic!("not mining: {other:?}"),
        }
        assert_eq!(world.claimed_by(high), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut world = World::new(platform());
        let block = at(9, 3, 10);
        world.mark(block);
        let start = at(5, 4, 10);

        let driven = drive(&mut world, start);

        let start_centre = (5.5, 10.5);
        let walked: Vec<(f32, f32)> = driven
            .targets
            .iter()
            .map(|to| horizontal(*to))
            .filter(|xz| *xz != start_centre)
            .collect();
        assert_eq!(walked, [(6.5, 10.5), (7.5, 10.5), (8.5, 10.5)]);
        assert_eq!(driven.block, block);
        let feet = driven.pose.feet;
        assert_eq!(
            (feet.x.floor(), feet.z.floor()),
            (8.0, 10.0),
            "digs from the nearest stand cell, {feet:?}"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = at(10, 4, 8);
        let cases = [
            ("beside it", at(9, 4, 8), Vec3::new(10.0, 4.5, 8.5)),
            ("on top of it", at(10, 5, 8), Vec3::new(10.5, 5.0, 8.5)),
        ];

        for (case, stand, expected) in cases {
            let mut grid = platform();
            fill(&mut grid, block, block);
            let mut world = World::new(grid);
            world.mark(block);
            world.marks.claim(block.to_array(), PAWN);
            world.job = Job::Mine {
                mark: block,
                route: Vec::new(),
                next: 0,
                stall: StallGuard::default(),
            };

            let action = world.step(standing_in(stand));

            match action {
                JobAction::Dig { block: dug, aim } => {
                    assert_eq!(dug, block, "{case}");
                    assert!(aim.distance(expected) < 1e-4, "{case}: aims at {aim}");
                }
                other => panic!("{case}: {other:?}"),
            }
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            bx in 8..=18i32,
            bz in 2..=17i32,
            top in 3..=5i32,
        ) {
            let mut grid = platform();
            fill(&mut grid, at(bx, 4, bz), at(bx, top, bz));
            let block = at(bx, top, bz);
            let mut world = World::new(grid);
            world.mark(block);

            let driven = drive(&mut world, at(3, 4, 10));

            let centre = Vec3::new(bx as f32 + 0.5, top as f32 + 0.5, bz as f32 + 0.5);
            prop_assert_eq!(driven.block, block);
            prop_assert!(driven.pose.eye.distance(driven.aim) <= MINE_REACH);
            prop_assert!(driven.pose.eye.distance(centre) <= MINE_REACH);
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        for dug_by_another in [false, true] {
            let mut world = World::new(platform());
            let block = at(14, 3, 10);
            world.mark(block);
            let pose = standing_in(at(5, 4, 10));
            let first = world.step(pose);
            assert!(
                world.is_mining(),
                "setup: the pawn took the mark, {first:?}"
            );
            if dug_by_another {
                world.grid.mutator().remove(block);
                world.marks.block_removed(block.to_array());
            } else {
                world.marks.toggle(block.to_array());
            }

            let action = world.step(pose);

            assert_eq!(
                action,
                JobAction::Wait,
                "dug by another: {dug_by_another}, nothing to walk to"
            );
            assert!(!world.is_mining(), "dug by another: {dug_by_another}");
            assert!(!world.marks.contains(block.to_array()));
        }
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut world = World::new(platform());
        let block = at(14, 3, 10);
        world.mark(block);
        let pose = standing_in(at(5, 4, 10));
        let mut released_at = None;

        for tick in 1..=STALL_TICKS + 20 {
            world.step(pose);
            if !world.is_mining() {
                released_at = Some(tick);
                break;
            }
        }

        let tick = released_at.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS - 2..=STALL_TICKS + 3).contains(&tick),
            "gave up after {tick} ticks"
        );
        assert_eq!(world.claimed_by(block), None);
        assert!(world.marks.contains(block.to_array()), "the mark stays");
    }

    #[test]
    fn progress_toward_the_waypoint_restarts_the_stall_count() {
        let mut world = World::new(platform());
        let block = at(14, 3, 10);
        world.mark(block);
        let start = standing_in(at(5, 4, 10));
        world.step(start);
        let first = world.route()[0];
        let waypoint = Vec3::new(first.x as f32 + 0.5, start.feet.y, first.z as f32 + 0.5);
        let nearer = pose_at(start.feet.lerp(waypoint, 0.5));

        for _ in 0..STALL_TICKS - 20 {
            world.step(start);
        }
        for _ in 0..STALL_TICKS - 20 {
            world.step(nearer);
        }

        assert!(
            world.is_mining(),
            "half a stall of waiting on each side of a step forward"
        );
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut world = World::new(platform());
        let block = at(14, 3, 10);
        world.mark(block);
        let pose = standing_in(at(5, 4, 10));
        world.step(pose);
        let waypoint = world.route()[0];
        fill(&mut world.grid, waypoint, waypoint);

        let action = world.step(pose);

        assert_eq!(action, JobAction::Wait);
        assert!(!world.is_mining());
        assert_eq!(world.claimed_by(block), None);
        assert!(world.marks.contains(block.to_array()), "the mark stays");
    }

    fn pose_facing(yaw: f32) -> Pose {
        Pose {
            yaw,
            ..standing_in(at(5, 4, 5))
        }
    }

    /// A point five metres from the feet along heading `angle` (0 along +Z, positive toward +X).
    fn toward(pose: Pose, angle: f32) -> Vec3 {
        pose.feet + Vec3::new(angle.sin(), 0.0, angle.cos()) * 5.0
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let per_tick = TURN_RATE / TICK_HZ as f32;
        let facing = pose_facing(0.0);
        let tilted = pose_facing(1.0);
        let behind_the_seam = pose_facing(3.0);

        let right = steer(facing, toward(facing, 1.5));
        let left = steer(facing, toward(facing, -1.5));
        let nearly = steer(facing, toward(facing, 0.01));
        let on_target = steer(tilted, toward(tilted, 1.0));
        let across_pi = steer(behind_the_seam, toward(behind_the_seam, -3.0));

        assert!((right.yaw_delta - per_tick).abs() < 1e-4, "{right:?}");
        assert!((left.yaw_delta + per_tick).abs() < 1e-4, "{left:?}");
        assert!((nearly.yaw_delta - 0.01).abs() < 1e-4, "no overshoot");
        assert!(on_target.yaw_delta.abs() < 1e-4, "{on_target:?}");
        assert!(
            across_pi.yaw_delta > 0.0 && across_pi.yaw_delta <= per_tick + 1e-4,
            "the short way round: {across_pi:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let facing = pose_facing(0.0);
        let angles = [
            (0.0, 1.0),
            (30f32.to_radians(), 1.0),
            (-50f32.to_radians(), 1.0),
            (70f32.to_radians(), 0.0),
            (-100f32.to_radians(), 0.0),
            (std::f32::consts::PI, 0.0),
        ];

        for (angle, expected) in angles {
            let walk = steer(facing, toward(facing, angle));

            assert_eq!(walk.forward, expected, "target at {angle} rad: {walk:?}");
        }
    }
}
