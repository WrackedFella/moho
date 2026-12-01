//! What a pawn does on its own: take a marked block, walk to it, dig it.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::Pawn;

/// How close, horizontally, the feet must be to a waypoint's centre to have reached it, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward the current waypoint before a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// Routes an idle pawn tries in one tick.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Watches a walk for lack of progress.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StallGuard {
    pub ticks_without_progress: u32,
    pub closest: Option<f32>,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking to, then digging, the marked block `mark`.
    Mine {
        mark: [i32; 3],
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// Where a pawn is: the cell of its feet, its eye, its facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub eye: Vec3,
    pub yaw: f32,
}

/// What the job wants done this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    Walk { to: Vec3 },
    Dig { block: BlockPos, aim: Vec3 },
}

/// A turn and a walk for one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to turn, positive from +Z toward +X.
    pub yaw_delta: f32,
    /// Walk axis along the facing, `0.0` to `1.0`.
    pub forward: f32,
}

/// Whether a pawn standing in `cell` can dig `block` from there, ground aside.
pub fn is_stand_cell(_block: BlockPos, _cell: BlockPos) -> bool {
    todo!("jobs::is_stand_cell")
}

/// Advances `job` one tick: takes, walks to or digs a marked block.
pub fn step(
    _job: &mut Job,
    _pawn: &mut Pawn,
    _pose: Pose,
    _marks: &mut MineMarks,
    _grid: &VoxelGrid,
) -> JobAction {
    todo!("jobs::step")
}

/// The turn and walk that take a pawn at `pose` toward `to` for one tick.
pub fn steer(_pose: Pose, _to: Vec3) -> WalkStep {
    todo!("jobs::steer")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, PawnId};
    use crate::tools::STARTING_TOOL;

    const ME: PawnId = PawnId(0);
    const EYE_HEIGHT: f32 = 1.15;
    const TOLERANCE: f32 = 1e-4;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Solid ground at `y = 0` over `x` in `0..width`, `z` in `0..depth`.
    fn floor(width: i32, depth: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(cell(0, 0, 0), cell(width - 1, 0, depth - 1), 0);
        grid
    }

    /// A pose at the centre of `at`, feet on its floor, facing +Z.
    fn pose_at(at: BlockPos) -> Pose {
        let feet = Vec3::new(at.x as f32 + 0.5, at.y as f32, at.z as f32 + 0.5);
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    fn pose_of(feet: Vec3) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    /// `grid` with a plain block on the floor at `at`, marked.
    fn mark_block(grid: &mut VoxelGrid, marks: &mut MineMarks, at: BlockPos) {
        grid.mutator().place(at, 1, None);
        marks.toggle(at.to_array());
    }

    fn claimed_by(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|&(marked, _)| marked == pos)
            .and_then(|(_, mark)| mark.claimed_by)
    }

    fn is_marked(marks: &MineMarks, pos: [i32; 3]) -> bool {
        marks.iter().any(|(marked, _)| marked == pos)
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < TOLERANCE
    }

    struct Scene {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
        job: Job,
    }

    impl Scene {
        /// An open floor with a plain block marked at `(5, 1, 5)`.
        fn with_one_mark() -> Self {
            let mut grid = floor(20, 12);
            let mut marks = MineMarks::default();
            mark_block(&mut grid, &mut marks, cell(5, 1, 5));
            Self {
                grid,
                marks,
                pawn: Pawn::default(),
                job: Job::Idle,
            }
        }

        fn step(&mut self, pose: Pose) -> JobAction {
            step(
                &mut self.job,
                &mut self.pawn,
                pose,
                &mut self.marks,
                &self.grid,
            )
        }
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = floor(10, 10);
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();
        let mut job = Job::Idle;

        let action = step(
            &mut job,
            &mut pawn,
            pose_at(cell(1, 1, 1)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = floor(10, 10);
        grid.mutator().fill_region(cell(0, 1, 0), cell(9, 1, 9), 0);
        let mut marks = MineMarks::default();
        marks.toggle([5, 0, 5]);
        let mut pawn = Pawn::default();
        let mut job = Job::Idle;

        let action = step(
            &mut job,
            &mut pawn,
            pose_at(cell(1, 2, 5)),
            &mut marks,
            &grid,
        );

        assert_eq!(
            action,
            JobAction::Wait,
            "the buried block has stand cells on the floor"
        );
        assert_eq!(job, Job::Idle);
        assert_eq!(claimed_by(&marks, [5, 0, 5]), None);
        assert!(is_marked(&marks, [5, 0, 5]), "the order stands");
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut scene = Scene::with_one_mark();
        scene.marks.toggle([15, 1, 5]);
        scene.grid.mutator().place(cell(15, 1, 5), 1, None);
        scene.pawn.select_slot(3);
        assert_eq!(scene.pawn.equipped_tool, None);

        let action = scene.step(pose_at(cell(18, 1, 5)));

        let Job::Mine { mark, route, .. } = &scene.job else {
            panic!("the pawn took no job: {:?}", scene.job);
        };
        assert_eq!(
            *mark,
            [15, 1, 5],
            "the nearer mark, though second in key order"
        );
        assert_eq!(route.last(), Some(&cell(16, 1, 5)), "ends beside the block");
        assert_eq!(claimed_by(&scene.marks, [15, 1, 5]), Some(ME));
        assert_eq!(claimed_by(&scene.marks, [5, 1, 5]), None);
        assert_eq!(scene.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(scene.pawn.selected_slot, crate::pawn::TOOL_SLOT);
        let JobAction::Walk { to } = action else {
            panic!("expected a first step toward the block, got {action:?}");
        };
        assert!(near(to, Vec3::new(17.5, 1.0, 5.5)), "{to:?}");
    }

    /// Ground at x `5..=14` and an island at x `0..=2`, a gap of two cells between: the island's
    /// marks are first in key order and nearest the pawn, and cannot be reached.
    fn island_and_mainland() -> (VoxelGrid, MineMarks) {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(cell(5, 0, 0), cell(14, 0, 11), 0);
        grid.mutator().fill_region(cell(0, 0, 0), cell(2, 0, 11), 0);
        (grid, MineMarks::default())
    }

    #[test]
    fn an_unreachable_mark_is_skipped_for_the_next_nearest() {
        let (mut grid, mut marks) = island_and_mainland();
        mark_block(&mut grid, &mut marks, cell(1, 1, 5));
        mark_block(&mut grid, &mut marks, cell(12, 1, 10));
        let mut pawn = Pawn::default();
        let mut job = Job::Idle;

        step(
            &mut job,
            &mut pawn,
            pose_at(cell(6, 1, 5)),
            &mut marks,
            &grid,
        );

        let Job::Mine { mark, .. } = &job else {
            panic!("the pawn took no job: {job:?}");
        };
        assert_eq!(
            *mark,
            [12, 1, 10],
            "the island across the gap is out of reach"
        );
        assert_eq!(claimed_by(&marks, [12, 1, 10]), Some(ME));
        assert_eq!(claimed_by(&marks, [1, 1, 5]), None);
    }

    #[test]
    fn five_unreachable_marks_use_the_tick_and_the_next_tick_resumes_after_them() {
        let (mut grid, mut marks) = island_and_mainland();
        for z in [2, 4, 6, 8, 10] {
            mark_block(&mut grid, &mut marks, cell(1, 1, z));
        }
        mark_block(&mut grid, &mut marks, cell(14, 1, 5));
        let mut pawn = Pawn::default();
        let mut job = Job::Idle;
        let pose = pose_at(cell(6, 1, 5));

        let first = step(&mut job, &mut pawn, pose, &mut marks, &grid);

        assert_eq!(
            first,
            JobAction::Wait,
            "four attempts are spent on the first tick"
        );
        assert_eq!(job, Job::Idle);
        assert_eq!(claimed_by(&marks, [14, 1, 5]), None);
        for _ in 0..2 {
            step(&mut job, &mut pawn, pose, &mut marks, &grid);
        }
        assert!(
            matches!(&job, Job::Mine { mark, .. } if *mark == [14, 1, 5]),
            "the reachable mark is claimed within two more ticks: {job:?}"
        );
    }

    #[test]
    fn two_marks_at_equal_distance_go_to_the_lower_key() {
        let mut scene = Scene::with_one_mark();
        scene.marks.block_removed([5, 1, 5]);
        scene.grid.mutator().remove(cell(5, 1, 5));
        for x in [3, 7] {
            mark_block(&mut scene.grid, &mut scene.marks, cell(x, 1, 5));
        }

        scene.step(pose_at(cell(5, 1, 5)));

        assert!(
            matches!(&scene.job, Job::Mine { mark, .. } if *mark == [3, 1, 5]),
            "{:?}",
            scene.job
        );
        assert_eq!(claimed_by(&scene.marks, [7, 1, 5]), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut scene = Scene::with_one_mark();
        let mut pose = pose_at(cell(1, 1, 5));
        let mut waypoints = Vec::new();

        let dig = loop {
            assert!(waypoints.len() < 20, "never arrived: {waypoints:?}");
            match scene.step(pose) {
                JobAction::Walk { to } => {
                    waypoints.push(to);
                    pose = pose_of(to);
                }
                JobAction::Dig { block, aim } => break (block, aim),
                JobAction::Wait => panic!("the pawn waited after {waypoints:?}"),
            }
        };

        let expected: Vec<Vec3> = (2..=4)
            .map(|x| Vec3::new(x as f32 + 0.5, 1.0, 5.5))
            .collect();
        assert_eq!(waypoints, expected);
        assert_eq!(dig.0, cell(5, 1, 5));
        assert!(
            near(pose.feet, Vec3::new(4.5, 1.0, 5.5)),
            "dug from {:?}",
            pose.feet
        );
        assert!(
            dig.1.distance(Vec3::new(5.5, 1.5, 5.5)) <= 0.75,
            "the aim {:?} is on the block",
            dig.1
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let aim_from = |stand: BlockPos| {
            let mut scene = Scene::with_one_mark();
            assert!(scene.marks.claim([5, 1, 5], ME));
            scene.job = Job::Mine {
                mark: [5, 1, 5],
                route: vec![stand],
                next: 0,
                stall: StallGuard::default(),
            };
            match scene.step(pose_at(stand)) {
                JobAction::Dig { block, aim } => {
                    assert_eq!(block, cell(5, 1, 5));
                    aim
                }
                other => panic!("expected a dig from {stand}, got {other:?}"),
            }
        };

        let from_the_west = aim_from(cell(4, 1, 5));
        let from_the_east = aim_from(cell(6, 1, 5));
        let from_on_top = aim_from(cell(5, 2, 5));

        assert!(
            near(from_the_west, Vec3::new(5.0, 1.5, 5.5)),
            "{from_the_west:?}"
        );
        assert!(
            near(from_the_east, Vec3::new(6.0, 1.5, 5.5)),
            "{from_the_east:?}"
        );
        assert!(
            near(from_on_top, Vec3::new(5.5, 2.0, 5.5)),
            "{from_on_top:?}"
        );
    }

    #[test]
    fn stand_cells_are_within_one_column_and_a_few_blocks_of_height() {
        let block = cell(10, 20, 30);
        let inside = [
            cell(9, 19, 29),
            cell(11, 22, 31),
            cell(10, 20, 30),
            cell(10, 21, 29),
        ];
        let outside = [
            cell(12, 20, 30),
            cell(8, 20, 30),
            cell(10, 20, 32),
            cell(10, 20, 28),
            cell(10, 23, 30),
            cell(10, 18, 30),
        ];

        for stand in inside {
            assert!(is_stand_cell(block, stand), "{stand} should do");
        }
        for stand in outside {
            assert!(!is_stand_cell(block, stand), "{stand} should not do");
        }
    }

    #[test]
    fn every_stand_cell_is_within_the_mining_reach() {
        for (bx, by, bz) in [(0, 0, 0), (-7, 12, 3), (100, -4, -100)] {
            let block = cell(bx, by, bz);
            let centre = Vec3::new(bx as f32 + 0.5, by as f32 + 0.5, bz as f32 + 0.5);
            let mut accepted = 0;
            for (dx, dy, dz) in offsets_around_a_block() {
                let stand = cell(bx + dx, by + dy, bz + dz);
                if !is_stand_cell(block, stand) {
                    continue;
                }
                accepted += 1;
                let eye = Vec3::new(
                    stand.x as f32 + 0.5,
                    stand.y as f32 + EYE_HEIGHT,
                    stand.z as f32 + 0.5,
                );

                assert!(
                    eye.distance(centre) <= MINE_REACH,
                    "{stand} is {} from {block}",
                    eye.distance(centre)
                );
            }
            assert_eq!(accepted, 36, "3 x 3 columns, four heights, around {block}");
        }
    }

    fn offsets_around_a_block() -> impl Iterator<Item = (i32, i32, i32)> {
        (-6..=6).flat_map(|dx| (-6..=6).flat_map(move |dy| (-6..=6).map(move |dz| (dx, dy, dz))))
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut scene = Scene::with_one_mark();
        let first = scene.step(pose_at(cell(1, 1, 5)));
        assert!(matches!(first, JobAction::Walk { .. }), "{first:?}");
        scene.marks.toggle([5, 1, 5]);

        let action = scene.step(pose_of(Vec3::new(2.5, 1.0, 5.5)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(scene.job, Job::Idle);
        assert!(!is_marked(&scene.marks, [5, 1, 5]));
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut scene = Scene::with_one_mark();
        scene.step(pose_at(cell(1, 1, 5)));
        assert_eq!(claimed_by(&scene.marks, [5, 1, 5]), Some(ME));
        scene.grid.mutator().remove(cell(5, 1, 5));
        scene.marks.block_removed([5, 1, 5]);

        let action = scene.step(pose_of(Vec3::new(2.5, 1.0, 5.5)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(scene.job, Job::Idle);
        assert!(!is_marked(&scene.marks, [5, 1, 5]));
    }

    #[test]
    fn a_marked_block_that_is_already_air_is_not_dug() {
        let mut scene = Scene::with_one_mark();
        scene.step(pose_at(cell(1, 1, 5)));
        scene.grid.mutator().remove(cell(5, 1, 5));

        let action = scene.step(pose_of(Vec3::new(2.5, 1.0, 5.5)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(scene.job, Job::Idle);
        assert!(
            is_marked(&scene.marks, [5, 1, 5]),
            "the mark stays for the bus to drop"
        );
        assert_eq!(
            claimed_by(&scene.marks, [5, 1, 5]),
            None,
            "the claim is freed"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut scene = Scene::with_one_mark();
        assert!(scene.marks.claim([5, 1, 5], PawnId(7)));

        let action = scene.step(pose_at(cell(1, 1, 5)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(scene.job, Job::Idle);
        assert_eq!(claimed_by(&scene.marks, [5, 1, 5]), Some(PawnId(7)));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut scene = Scene::with_one_mark();
        let pose = pose_at(cell(1, 1, 5));
        let mut ticks = 0;

        while ticks == 0 || scene.job != Job::Idle {
            ticks += 1;
            assert!(
                ticks <= STALL_TICKS + 2,
                "still walking after {ticks} ticks"
            );
            scene.step(pose);
        }

        assert!(ticks >= STALL_TICKS, "gave up after only {ticks} ticks");
        assert!(is_marked(&scene.marks, [5, 1, 5]), "the mark stays");
        assert_eq!(claimed_by(&scene.marks, [5, 1, 5]), None);
    }

    #[test]
    fn a_walk_that_makes_progress_never_stalls() {
        let mut scene = Scene::with_one_mark();
        let mut pose = pose_at(cell(1, 1, 5));
        let crawl = 0.02;

        for _ in 0..(STALL_TICKS * 2) {
            if let JobAction::Walk { to } = scene.step(pose) {
                let toward = (to - pose.feet).with_y(0.0).normalize_or_zero();
                pose = pose_of(pose.feet + toward * crawl);
            }

            assert!(
                matches!(scene.job, Job::Mine { .. }),
                "gave up while moving"
            );
        }
    }

    #[test]
    fn a_walk_that_crawls_under_the_progress_threshold_stalls() {
        let mut scene = Scene::with_one_mark();
        let mut pose = pose_at(cell(1, 1, 5));
        let crawl = 0.005;
        let mut ticks = 0;

        while ticks == 0 || scene.job != Job::Idle {
            ticks += 1;
            assert!(
                ticks <= STALL_TICKS + 2,
                "still walking after {ticks} ticks"
            );
            if let JobAction::Walk { to } = scene.step(pose) {
                let toward = (to - pose.feet).with_y(0.0).normalize_or_zero();
                pose = pose_of(pose.feet + toward * crawl);
            }
        }

        assert!(ticks >= STALL_TICKS, "gave up after only {ticks} ticks");
        assert_eq!(claimed_by(&scene.marks, [5, 1, 5]), None);
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut scene = Scene::with_one_mark();
        let first = scene.step(pose_at(cell(1, 1, 5)));
        assert!(matches!(first, JobAction::Walk { .. }), "{first:?}");
        scene.grid.mutator().place(cell(2, 3, 5), 1, None);

        let action = scene.step(pose_at(cell(1, 1, 5)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(scene.job, Job::Idle);
        assert!(is_marked(&scene.marks, [5, 1, 5]), "the mark stays");
        assert_eq!(claimed_by(&scene.marks, [5, 1, 5]), None);
    }

    fn to_the_side(degrees: f32) -> Vec3 {
        let angle = degrees.to_radians();
        Vec3::new(angle.sin(), 0.0, angle.cos()) * 5.0
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            feet: Vec3::ZERO,
            eye: Vec3::Y * EYE_HEIGHT,
            yaw,
        }
    }

    fn most_a_tick_can_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let max = most_a_tick_can_turn();

        let right = steer(facing(0.0), to_the_side(90.0)).yaw_delta;
        let left = steer(facing(0.0), to_the_side(-90.0)).yaw_delta;
        let behind = steer(facing(0.0), to_the_side(180.0)).yaw_delta;
        let slight = steer(facing(0.0), to_the_side(2.0)).yaw_delta;
        let across_the_seam = steer(facing(3.1), to_the_side(-178.0)).yaw_delta;
        let level_target = steer(facing(0.0), Vec3::new(0.0, 40.0, 5.0)).yaw_delta;

        assert!((right - max).abs() < TOLERANCE, "right {right}, max {max}");
        assert!((left + max).abs() < TOLERANCE, "left {left}");
        assert!(behind.abs() <= max + TOLERANCE, "behind {behind}");
        assert!(behind.abs() > max - TOLERANCE, "behind {behind}");
        assert!(
            (slight - 2.0_f32.to_radians()).abs() < TOLERANCE,
            "a small angle is closed exactly, not overshot: {slight}"
        );
        assert!(
            (across_the_seam - ((-178.0_f32).to_radians() - 3.1 + std::f32::consts::TAU)).abs()
                < TOLERANCE,
            "from yaw 3.1 the short way to -178 degrees is up through pi: {across_the_seam}"
        );
        assert!(
            level_target.abs() < TOLERANCE,
            "height is not a bearing: {level_target}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let forward_at = |degrees: f32| steer(facing(0.0), to_the_side(degrees)).forward;

        assert_eq!(forward_at(0.0), 1.0);
        assert_eq!(forward_at(59.0), 1.0);
        assert_eq!(forward_at(-59.0), 1.0);
        assert_eq!(forward_at(61.0), 0.0);
        assert_eq!(forward_at(-61.0), 0.0);
        assert_eq!(forward_at(90.0), 0.0);
        assert_eq!(forward_at(180.0), 0.0);
        assert_eq!(steer(facing(1.0), to_the_side(100.0)).forward, 1.0);
        assert_eq!(steer(facing(1.0), to_the_side(130.0)).forward, 0.0);
    }
}
