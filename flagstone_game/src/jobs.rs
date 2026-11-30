//! A pawn's own work: claim a marked block, walk to it, dig it. The job loop reads sim state
//! and answers with one action per tick; the caller applies it through the same character
//! step and mining action a possessed pawn uses.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId};
use crate::selection::PAWN_HALF_EXTENTS;

/// How close, horizontally and in metres, the feet must be to a waypoint's centre to have
/// reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;
/// Ticks without progress toward a waypoint before the pawn gives the mark up.
pub const STALL_TICKS: u32 = 120;
/// Turning speed in radians per second: one full turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;
/// The pawn walks at full speed once the target is within this angle of its facing.
pub const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;
/// Route searches an idle pawn makes in one tick.
pub const MAX_ROUTE_ATTEMPTS: usize = 4;

/// Where the pawn is: its capsule centre (the eye) and facing.
///
/// Facing `yaw` looks along `(sin yaw, 0, cos yaw)`; a turn adds to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub center: Vec3,
    pub yaw: f32,
}

impl Pose {
    /// Where the pawn's feet are.
    pub fn feet(&self) -> Vec3 {
        self.center - Vec3::Y * PAWN_HALF_EXTENTS.y
    }
}

/// Detects a walk that is going nowhere.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StallGuard {
    ticks: u32,
    closest: f32,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking the route to a stand cell beside the marked block, then digging it.
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, the centre of the current waypoint cell at foot level.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming from the eye at `aim`.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// One tick of walking: radians to turn and how much of full speed to walk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    pub yaw_delta: f32,
    pub forward: f32,
}

/// Runs one tick of `pawn`'s job.
///
/// An idle pawn claims the nearest reachable unclaimed mark for `id`, equips its tool and
/// starts walking. A pawn on a job walks its route and digs from the stand cell; it gives the
/// mark up (the mark stays) when the way is blocked or the walk stalls, and drops the job
/// when the mark is gone.
pub fn step(
    _pawn: &mut Pawn,
    _id: PawnId,
    _pose: Pose,
    _marks: &mut MineMarks,
    _grid: &VoxelGrid,
) -> JobAction {
    JobAction::Wait
}

/// How to turn and walk this tick to get from `pose` toward `to`.
pub fn steer(_pose: Pose, _to: Vec3) -> WalkStep {
    WalkStep {
        yaw_delta: 0.0,
        forward: 0.0,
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
    const GROUND: i32 = 4;
    const FEET: i32 = GROUND + 1;
    const PER_TICK_TURN: f32 = TURN_RATE / TICK_HZ as f32;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn ground(width: i32, depth: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..width {
            for z in 0..depth {
                grid.mutator().place(cell(x, GROUND, z), 1, None);
            }
        }
        grid
    }

    fn put(grid: &mut VoxelGrid, pos: BlockPos) {
        grid.mutator().place(pos, 1, None);
    }

    /// A pawn standing with its feet at the centre of `feet_cell`.
    fn standing(feet_cell: BlockPos) -> Pose {
        Pose {
            center: Vec3::new(
                feet_cell.x as f32 + 0.5,
                feet_cell.y as f32 + PAWN_HALF_EXTENTS.y,
                feet_cell.z as f32 + 0.5,
            ),
            yaw: 0.0,
        }
    }

    fn pose_at_feet(feet: Vec3) -> Pose {
        Pose {
            center: feet + Vec3::Y * PAWN_HALF_EXTENTS.y,
            yaw: 0.0,
        }
    }

    fn marks_on(positions: &[BlockPos]) -> MineMarks {
        let mut marks = MineMarks::default();
        for pos in positions {
            marks.toggle(pos.to_array());
        }
        marks
    }

    fn claimed_by(marks: &MineMarks, pos: BlockPos) -> Option<PawnId> {
        marks
            .iter()
            .find(|(at, _)| *at == pos.to_array())
            .and_then(|(_, mark)| mark.claimed_by)
    }

    fn horizontal(a: Vec3, b: Vec3) -> f32 {
        Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
    }

    fn centre_of(c: BlockPos) -> Vec3 {
        Vec3::new(c.x as f32 + 0.5, c.y as f32, c.z as f32 + 0.5)
    }

    /// Runs the pawn's job, moving it onto each waypoint as it is asked to walk there.
    /// Returns the walk targets and the dig, if the job got that far.
    fn drive(
        pawn: &mut Pawn,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
        mut pose: Pose,
        max_ticks: usize,
    ) -> (Vec<Vec3>, Option<(BlockPos, Vec3, Pose)>) {
        let mut walked: Vec<Vec3> = Vec::new();
        for _ in 0..max_ticks {
            match step(pawn, ID, pose, marks, grid) {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    if walked
                        .last()
                        .is_none_or(|last| horizontal(*last, to) > 1e-4)
                    {
                        walked.push(to);
                    }
                    pose = pose_at_feet(to);
                }
                JobAction::Dig { block, aim } => return (walked, Some((block, aim, pose))),
            }
        }
        (walked, None)
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = ground(8, 8);
        let mut pawn = Pawn::default();
        let mut marks = MineMarks::default();

        let action = step(&mut pawn, ID, standing(cell(2, FEET, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = ground(10, 10);
        for x in 0..10 {
            for z in 0..10 {
                put(&mut grid, cell(x, GROUND - 1, z));
            }
        }
        let buried = cell(6, GROUND - 1, 6);
        let open = cell(0, FEET, 0);
        put(&mut grid, open);
        let mut marks = marks_on(&[buried, open]);
        let mut pawn = Pawn::default();

        step(&mut pawn, ID, standing(cell(4, FEET, 5)), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == open),
            "the nearer buried mark is skipped for the open one: {:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, buried), None);
        assert_eq!(claimed_by(&marks, open), Some(ID));
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = ground(16, 6);
        let (near, far) = (cell(12, FEET, 2), cell(3, FEET, 2));
        put(&mut grid, near);
        put(&mut grid, far);
        let mut marks = marks_on(&[near, far]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);
        assert_eq!(pawn.equipped_tool, None, "setup: the tool is put away");

        step(
            &mut pawn,
            ID,
            standing(cell(10, FEET, 2)),
            &mut marks,
            &grid,
        );

        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, crate::pawn::TOOL_SLOT);
        let Job::Mine { mark, route, .. } = &pawn.job else {
            panic!("the pawn took a job: {:?}", pawn.job);
        };
        assert_eq!(*mark, near, "nearest by distance, not by key order");
        assert_eq!(claimed_by(&marks, near), Some(ID));
        assert_eq!(claimed_by(&marks, far), None);
        let stand = route.last().copied().unwrap_or(cell(10, FEET, 2));
        assert!(
            (stand.x - near.x).abs() <= 1 && (stand.z - near.z).abs() <= 1,
            "the route ends within a column of the block: {stand}"
        );
    }

    #[test]
    fn an_unreachable_mark_is_left_unclaimed() {
        let mut grid = ground(12, 12);
        for z in 0..12 {
            put(&mut grid, cell(5, FEET, z));
            put(&mut grid, cell(5, FEET + 1, z));
        }
        let beyond = cell(7, FEET, 2);
        let reachable = cell(0, FEET, 9);
        put(&mut grid, beyond);
        put(&mut grid, reachable);
        let mut marks = marks_on(&[beyond, reachable]);
        let mut pawn = Pawn::default();

        step(&mut pawn, ID, standing(cell(4, FEET, 2)), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == reachable),
            "the walled-off nearer mark is passed over: {:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, beyond), None);
        assert_eq!(claimed_by(&marks, reachable), Some(ID));
    }

    #[test]
    fn an_unreachable_mark_alone_leaves_the_pawn_waiting() {
        let mut grid = ground(12, 6);
        for z in 0..6 {
            put(&mut grid, cell(5, FEET, z));
            put(&mut grid, cell(5, FEET + 1, z));
        }
        let beyond = cell(9, FEET, 2);
        put(&mut grid, beyond);
        let mut marks = marks_on(&[beyond]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ID, standing(cell(1, FEET, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, beyond), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = ground(16, 6);
        let block = cell(12, FEET, 2);
        put(&mut grid, block);
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();

        let (walked, dug) = drive(
            &mut pawn,
            &mut marks,
            &grid,
            standing(cell(4, FEET, 2)),
            200,
        );

        let (dug_block, _, at) = dug.expect("the pawn reached the block and dug");
        assert_eq!(dug_block, block);
        assert!(
            walked.len() >= 5,
            "the way is walked cell by cell: {walked:?}"
        );
        for pair in walked.windows(2) {
            let step = (pair[1].x - pair[0].x).abs() + (pair[1].z - pair[0].z).abs();
            assert!((step - 1.0).abs() < 1e-3, "adjacent waypoints: {pair:?}");
        }
        let feet = at.feet();
        assert!(
            (feet.x - block.x as f32 - 0.5).abs() <= 1.0 + 1e-3
                && (feet.z - block.z as f32 - 0.5).abs() <= 1.0 + 1e-3,
            "dug from beside the block, not from afar: {feet}"
        );
        assert!(horizontal(walked[0], standing(cell(4, FEET, 2)).feet()) < 1.5);
        assert_eq!(
            walked.len(),
            7,
            "seven cells from x 4 to the stand cell: {walked:?}"
        );
        let last = walked[walked.len() - 1];
        assert!(
            (last.x - 11.5).abs() < 1e-3 && (last.z - 2.5).abs() < 1e-3,
            "the stand cell is the one in front of the block: {last}"
        );
    }

    #[test]
    fn a_block_flush_with_the_ground_is_routed_to_and_dug_from_above() {
        let grid = ground(12, 12);
        let block = cell(6, GROUND, 6);
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();

        let (_, dug) = drive(
            &mut pawn,
            &mut marks,
            &grid,
            standing(cell(2, FEET, 6)),
            200,
        );

        let (dug_block, aim, at) = dug.expect("the pawn digs a block in the ground");
        assert_eq!(dug_block, block);
        assert!(
            aim.distance(Vec3::new(6.5, FEET as f32, 6.5)) < 1e-4,
            "only the top face is exposed: {aim}"
        );
        assert!(at.center.distance(aim) <= MINE_REACH);
    }

    #[test]
    fn the_stand_cell_is_the_nearest_by_route_length_not_by_distance() {
        let mut grid = ground(16, 6);
        let block = cell(12, FEET, 2);
        put(&mut grid, block);
        for z in 0..=3 {
            put(&mut grid, cell(10, FEET, z));
            put(&mut grid, cell(10, FEET + 1, z));
        }
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();

        let (walked, dug) = drive(
            &mut pawn,
            &mut marks,
            &grid,
            standing(cell(8, FEET, 2)),
            300,
        );

        assert!(dug.is_some(), "the pawn digs");
        assert_eq!(
            walked.len(),
            6,
            "round the wall to the near corner: {walked:?}"
        );
        let last = walked[walked.len() - 1];
        assert!(
            (last.x - 11.5).abs() < 1e-3 && (last.z - 3.5).abs() < 1e-3,
            "the cheapest stand cell is (11, 3): {last}"
        );
    }

    #[test]
    fn two_marks_at_the_same_distance_go_to_the_first_in_key_order() {
        let mut grid = ground(16, 12);
        let (west, east) = (cell(3, FEET, 6), cell(9, FEET, 6));
        put(&mut grid, west);
        put(&mut grid, east);
        let mut marks = marks_on(&[east, west]);
        let mut pawn = Pawn::default();

        step(&mut pawn, ID, standing(cell(6, FEET, 6)), &mut marks, &grid);

        assert!(
            matches!(&pawn.job, Job::Mine { mark, .. } if *mark == west),
            "{:?}",
            pawn.job
        );
        assert_eq!(claimed_by(&marks, east), None);
    }

    /// A pawn that has walked its whole route to `block` and is ready to dig.
    fn at_the_stand_cell(block: BlockPos) -> Pawn {
        Pawn {
            job: Job::Mine {
                mark: block,
                route: Vec::new(),
                next: 0,
                stall: StallGuard::default(),
            },
            ..Pawn::default()
        }
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(6, FEET, 2);
        let cases = [
            (cell(5, FEET, 2), Vec3::new(6.0, 5.5, 2.5)),
            (cell(7, FEET, 2), Vec3::new(7.0, 5.5, 2.5)),
            (cell(6, FEET, 1), Vec3::new(6.5, 5.5, 2.0)),
            (cell(6, FEET, 3), Vec3::new(6.5, 5.5, 3.0)),
        ];
        for (stand, face) in cases {
            let mut grid = ground(12, 6);
            put(&mut grid, block);
            let mut marks = marks_on(&[block]);
            marks.claim(block.to_array(), ID);
            let mut pawn = at_the_stand_cell(block);

            let action = step(&mut pawn, ID, standing(stand), &mut marks, &grid);

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("at the stand cell {stand} the pawn digs: {action:?}");
            };
            assert_eq!(dug, block);
            assert!(
                aim.distance(face) < 1e-4,
                "from {stand} aim {aim}, not {face}"
            );
        }
    }

    #[test]
    fn the_dig_aims_at_the_top_face_from_above() {
        let mut grid = ground(12, 6);
        let block = cell(6, FEET, 2);
        put(&mut grid, block);
        let mut marks = marks_on(&[block]);
        marks.claim(block.to_array(), ID);
        let mut pawn = at_the_stand_cell(block);
        let eye_over_block = Pose {
            center: Vec3::new(6.5, 8.0, 2.5),
            yaw: 0.0,
        };

        let action = step(&mut pawn, ID, eye_over_block, &mut marks, &grid);

        let JobAction::Dig { aim, .. } = action else {
            panic!("the pawn digs: {action:?}");
        };
        assert!(aim.distance(Vec3::new(6.5, 6.0, 2.5)) < 1e-4, "aim {aim}");
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            (bx, bz) in (2..14_i32, 2..14_i32),
            height in 1..=2_i32,
            (sx, sz) in (0..16_i32, 0..16_i32),
        ) {
            let mut grid = ground(16, 16);
            for y in FEET..FEET + height {
                put(&mut grid, cell(bx, y, bz));
            }
            let block = cell(bx, FEET + height - 1, bz);
            prop_assume!(!(sx == bx && sz == bz));
            let mut marks = marks_on(&[block]);
            let mut pawn = Pawn::default();

            let (_, dug) = drive(&mut pawn, &mut marks, &grid, standing(cell(sx, FEET, sz)), 400);

            let (dug_block, aim, at) = dug.ok_or_else(|| TestCaseError::fail("the pawn never dug"))?;
            prop_assert_eq!(dug_block, block);
            prop_assert!(
                at.center.distance(aim) <= MINE_REACH,
                "aim {} is {} from the eye {}",
                aim,
                at.center.distance(aim),
                at.center
            );
            prop_assert!(
                at.center.distance(centre_of(block) + Vec3::Y * 0.5) <= MINE_REACH,
                "the block's centre is out of reach from {}",
                at.center
            );
        }
    }

    /// A pawn already walking to a block, one waypoint in.
    fn walking_pawn() -> (VoxelGrid, MineMarks, Pawn, BlockPos, Pose) {
        let mut grid = ground(16, 6);
        let block = cell(12, FEET, 2);
        put(&mut grid, block);
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();
        let pose = standing(cell(4, FEET, 2));
        let first = step(&mut pawn, ID, pose, &mut marks, &grid);
        assert!(
            matches!(first, JobAction::Walk { .. } | JobAction::Wait),
            "setup: the pawn starts the walk: {first:?}"
        );
        assert!(matches!(pawn.job, Job::Mine { .. }), "setup: a job is held");
        (grid, marks, pawn, block, pose)
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let (grid, mut marks, mut pawn, block, pose) = walking_pawn();
        let walking = step(&mut pawn, ID, pose, &mut marks, &grid);
        assert!(
            matches!(walking, JobAction::Walk { .. }),
            "setup: {walking:?}"
        );

        marks.toggle(block.to_array());
        let action = step(&mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(
            !marks.contains(block.to_array()),
            "the mark stays cancelled"
        );
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let (mut grid, mut marks, mut pawn, block, pose) = walking_pawn();
        let other = cell(3, FEET, 4);
        put(&mut grid, other);
        marks.toggle(other.to_array());
        grid.mutator().remove(block);
        marks.block_removed(block.to_array());

        let action = step(&mut pawn, ID, pose, &mut marks, &grid);

        assert!(
            !matches!(action, JobAction::Dig { block: dug, .. } if dug == block),
            "no dig of a block that is gone: {action:?}"
        );
        assert!(
            !matches!(&pawn.job, Job::Mine { mark, .. } if *mark == block),
            "the job on the gone block is dropped: {:?}",
            pawn.job
        );
        assert!(!marks.contains(block.to_array()));
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = ground(12, 6);
        let block = cell(6, FEET, 2);
        put(&mut grid, block);
        let mut marks = marks_on(&[block]);
        let first = PawnId(1);
        assert!(
            marks.claim(block.to_array(), first),
            "setup: pawn 1 holds it"
        );
        let mut second = Pawn::default();

        let action = step(
            &mut second,
            ID,
            standing(cell(3, FEET, 2)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(second.job, Job::Idle);
        assert_eq!(claimed_by(&marks, block), Some(first));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let (grid, mut marks, mut pawn, block, pose) = walking_pawn();
        let mut released_at = None;

        for tick in 1..=STALL_TICKS + 10 {
            let action = step(&mut pawn, ID, pose, &mut marks, &grid);
            if action == JobAction::Wait && pawn.job == Job::Idle {
                released_at = Some(tick);
                break;
            }
        }

        let tick = released_at.expect("a pawn that never moves gives the mark up");
        assert!(
            tick >= STALL_TICKS - 20,
            "not before the stall limit: released on tick {tick}"
        );
        assert!(marks.contains(block.to_array()), "the mark stays");
        assert_eq!(claimed_by(&marks, block), None, "the claim is freed");
    }

    #[test]
    fn a_walk_that_keeps_closing_in_is_not_a_stall() {
        let (grid, mut marks, mut pawn, block, _) = walking_pawn();
        let mut feet = Vec3::new(4.5, FEET as f32, 2.5);

        let mut dug = false;
        let mut ticks = 0;
        for _ in 0..STALL_TICKS * 8 {
            ticks += 1;
            match step(&mut pawn, ID, pose_at_feet(feet), &mut marks, &grid) {
                JobAction::Walk { to } => {
                    let toward = Vec3::new(to.x - feet.x, 0.0, to.z - feet.z);
                    feet += toward.normalize_or_zero() * toward.length().min(0.02);
                }
                JobAction::Dig { block: b, .. } => {
                    assert_eq!(b, block);
                    dug = true;
                    break;
                }
                JobAction::Wait => {}
            }
        }

        assert!(
            dug,
            "a slow but steady walk reaches the block: {:?}",
            pawn.job
        );
        assert!(
            ticks > STALL_TICKS,
            "setup: the whole job outlasts the stall limit ({ticks} ticks)"
        );
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let (mut grid, mut marks, mut pawn, block, pose) = walking_pawn();
        let Job::Mine { route, next, .. } = pawn.job.clone() else {
            panic!("setup: a job is held");
        };
        put(&mut grid, route[next]);

        let action = step(&mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert!(marks.contains(block.to_array()), "the mark stays");
        assert_eq!(claimed_by(&marks, block), None);
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            center: Vec3::new(0.0, 1.15, 0.0),
            yaw,
        }
    }

    /// A target `distance` metres from the origin along the heading `yaw`.
    fn heading(yaw: f32, distance: f32) -> Vec3 {
        Vec3::new(yaw.sin() * distance, 0.0, yaw.cos() * distance)
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let right = steer(facing(0.0), heading(1.2, 5.0));
        let left = steer(facing(0.0), heading(-1.2, 5.0));
        let nearly = steer(facing(0.0), heading(0.01, 5.0));
        let across_the_seam = steer(facing(3.0), heading(-3.0, 5.0));

        assert!((right.yaw_delta - PER_TICK_TURN).abs() < 1e-5, "{right:?}");
        assert!((left.yaw_delta + PER_TICK_TURN).abs() < 1e-5, "{left:?}");
        assert!(
            (nearly.yaw_delta - 0.01).abs() < 1e-5,
            "no overshoot: {nearly:?}"
        );
        assert!(
            (across_the_seam.yaw_delta - PER_TICK_TURN).abs() < 1e-5,
            "the short way round: {across_the_seam:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let cone = WALK_CONE;
        let ahead = steer(facing(0.0), heading(0.0, 5.0));
        let inside = steer(facing(0.0), heading(cone - 0.05, 5.0));
        let outside = steer(facing(0.0), heading(cone + 0.05, 5.0));
        let behind = steer(facing(0.0), heading(3.0, 5.0));

        assert!((ahead.forward - 1.0).abs() < 1e-6, "{ahead:?}");
        assert!((inside.forward - 1.0).abs() < 1e-6, "{inside:?}");
        assert_eq!(outside.forward, 0.0, "{outside:?}");
        assert_eq!(behind.forward, 0.0, "{behind:?}");
        assert!(
            outside.yaw_delta > 0.0,
            "it still turns in place: {outside:?}"
        );
    }

    #[test]
    fn steer_walks_straight_when_already_facing() {
        let target = heading(0.7, 5.0);

        let step_to = steer(facing(0.7), target);

        assert!(step_to.yaw_delta.abs() < 1e-5, "{step_to:?}");
        assert!((step_to.forward - 1.0).abs() < 1e-6, "{step_to:?}");
    }
}
