//! What an idle pawn does on its own: take a marked block, walk to it over the ground, dig it.
//!
//! The functions here decide; the caller applies the decision through the pawn's own actions
//! (the character controller for a [`WalkStep`], [`Pawn::dig`](crate::pawn::Pawn::dig) for a
//! dig), so an AI pawn and a possessed one act the same way.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId};

/// How close, horizontally, the feet must come to a waypoint centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint before a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// Marks an idle pawn may try to route to in one tick.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Height of the pawn's eye above its feet: the centre of its capsule, where the first-person
/// eye is.
pub const EYE_HEIGHT: f32 = 1.15;

/// Where a pawn is: its feet and which way it faces (yaw 0 faces +Z, positive turns toward +X).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub yaw: f32,
}

impl Pose {
    pub fn eye(self) -> Vec3 {
        self.feet + Vec3::Y * EYE_HEIGHT
    }
}

/// The progress watch on a walk: the closest the feet have come to the current waypoint and
/// how many ticks ago that was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StallGuard {
    /// The smallest distance to the waypoint seen so far.
    pub best: f32,
    /// Ticks since `best` last improved.
    pub ticks: u32,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Still looking for a mark to take: a tick tries at most [`ROUTE_ATTEMPTS_PER_TICK`] marks,
    /// and `resume` is how many of the candidates, nearest first, earlier ticks already tried, so
    /// the next tick goes on from there. Back to `Idle` once a mark is claimed or all were tried.
    Searching { resume: usize },
    /// Walking the `route` to dig the claimed `mark`; `next` is the waypoint being walked to.
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// What a job wants done this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward the world point `to`.
    Walk {
        to: Vec3,
    },
    /// Dig `block` from the eye toward `aim`.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// One tick's walking intent: a turn in radians and a forward axis from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    pub yaw_delta: f32,
    pub forward: f32,
}

/// Advances `job` one tick for the pawn `id` standing at `pose`.
///
/// `job` is taken out of `pawn` for the call, because it reads and edits the rest of the pawn
/// (the equipped tool) alongside it.
///
/// An idle pawn tries at most [`ROUTE_ATTEMPTS_PER_TICK`] marks per call; the search cursor lives
/// in [`Job::Searching`].
pub fn step(
    _job: &mut Job,
    _pawn: &mut Pawn,
    _id: PawnId,
    _pose: Pose,
    _marks: &mut MineMarks,
    _grid: &VoxelGrid,
) -> JobAction {
    todo!("jobs::step")
}

/// The turn and walk that bring a pawn at `pose` toward the world point `to`.
pub fn steer(_pose: Pose, _to: Vec3) -> WalkStep {
    todo!("jobs::steer")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::routing::standable;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const ME: PawnId = PawnId(0);
    const ORE: u32 = 7;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// A floor of blocks at `y = 0` over `x, z` in `0..16`; pawns stand in the cells at `y = 1`.
    fn ground() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(cell(0, 0, 0), cell(15, 0, 15), 1);
        grid
    }

    /// The pose of a pawn standing at the centre of `cell`.
    fn standing_in(cell: BlockPos) -> Pose {
        Pose {
            feet: centre_of(cell),
            yaw: 0.0,
        }
    }

    fn centre_of(cell: BlockPos) -> Vec3 {
        cell.as_vec3() + Vec3::new(0.5, 0.0, 0.5)
    }

    /// An ore block on the ground, marked.
    fn marked_ore(grid: &mut VoxelGrid, marks: &mut MineMarks, at: BlockPos) {
        grid.mutator().place(at, 1, Some(ORE));
        marks.toggle(at.to_array());
    }

    /// What the colony's marks say about the block at a position.
    #[derive(Debug, PartialEq)]
    enum Mark {
        Absent,
        Free,
        ClaimedBy(PawnId),
    }

    fn claimed_by(marks: &MineMarks, at: BlockPos) -> Mark {
        marks
            .iter()
            .find(|(pos, _)| *pos == at.to_array())
            .map_or(Mark::Absent, |(_, mark)| {
                mark.claimed_by.map_or(Mark::Free, Mark::ClaimedBy)
            })
    }

    fn job_of(pawn: &Pawn) -> &Job {
        &pawn.job
    }

    /// One tick of `pawn`'s own job.
    fn tick(
        pawn: &mut Pawn,
        id: PawnId,
        pose: Pose,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
    ) -> JobAction {
        let mut job = std::mem::take(&mut pawn.job);
        let action = step(&mut job, pawn, id, pose, marks, grid);
        pawn.job = job;
        action
    }

    /// Runs the job with a pawn that stands on each waypoint the tick it is told to walk to.
    /// Returns where it stood, every cell it walked to, and the dig it ended with.
    fn walk_and_dig(
        pawn: &mut Pawn,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
        mut pose: Pose,
    ) -> (Pose, Vec<Vec3>, JobAction) {
        let mut waited = 0;
        let mut walked = Vec::new();
        for _ in 0..300 {
            match tick(pawn, ME, pose, marks, grid) {
                JobAction::Wait => {
                    waited += 1;
                    assert!(waited <= 2, "the pawn keeps waiting at {pose:?}");
                }
                JobAction::Walk { to } => {
                    walked.push(to);
                    pose.feet = to;
                }
                dig @ JobAction::Dig { .. } => return (pose, walked, dig),
            }
        }
        panic!("the pawn never dug; it walked {walked:?}");
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = ground();
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        let action = tick(&mut pawn, ME, standing_in(cell(5, 1, 5)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(*job_of(&pawn), Job::Idle);
        assert_eq!(pawn.selected_slot, 3, "an idle pawn keeps what it holds");
        assert_eq!(pawn.equipped_tool, None);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let buried = cell(6, 1, 2);
        grid.mutator().place(buried, 1, Some(ORE));
        marks.toggle(buried.to_array());
        for around in [
            cell(5, 1, 2),
            cell(7, 1, 2),
            cell(6, 1, 1),
            cell(6, 1, 3),
            cell(6, 2, 2),
        ] {
            grid.mutator().place(around, 1, None);
        }
        let mut pawn = Pawn::default();

        let action = tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(*job_of(&pawn), Job::Idle);
        assert_eq!(claimed_by(&marks, buried), Mark::Free);
    }

    #[test]
    fn a_mark_that_gains_an_exposed_face_is_claimed() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let buried = cell(6, 1, 2);
        grid.mutator().place(buried, 1, Some(ORE));
        marks.toggle(buried.to_array());
        for around in [
            cell(5, 1, 2),
            cell(7, 1, 2),
            cell(6, 1, 1),
            cell(6, 1, 3),
            cell(6, 2, 2),
        ] {
            grid.mutator().place(around, 1, None);
        }
        let mut pawn = Pawn::default();
        tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);
        grid.mutator().remove(cell(6, 2, 2));

        tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, buried), Mark::ClaimedBy(ME));
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let (near, far) = (cell(10, 1, 12), cell(3, 1, 3));
        marked_ore(&mut grid, &mut marks, near);
        marked_ore(&mut grid, &mut marks, far);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        tick(
            &mut pawn,
            ME,
            standing_in(cell(12, 1, 12)),
            &mut marks,
            &grid,
        );

        assert_eq!(
            claimed_by(&marks, near),
            Mark::ClaimedBy(ME),
            "the nearer mark"
        );
        assert_eq!(claimed_by(&marks, far), Mark::Free, "the other stays free");
        assert!(
            matches!(job_of(&pawn), Job::Mine { mark, .. } if *mark == near),
            "{:?}",
            pawn.job
        );
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
    }

    #[test]
    fn an_unreachable_mark_is_skipped_for_a_reachable_one() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        grid.mutator().fill_region(cell(5, 1, 0), cell(5, 2, 15), 1);
        let walled_off = cell(6, 1, 2);
        let reachable = cell(2, 1, 12);
        marked_ore(&mut grid, &mut marks, walled_off);
        marked_ore(&mut grid, &mut marks, reachable);
        let mut pawn = Pawn::default();

        tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, walled_off), Mark::Free);
        assert_eq!(claimed_by(&marks, reachable), Mark::ClaimedBy(ME));
    }

    #[test]
    fn a_pawn_behind_four_unreachable_marks_still_reaches_the_fifth() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        grid.mutator().fill_region(cell(8, 1, 0), cell(8, 2, 15), 1);
        let walled_off: Vec<BlockPos> = (2..6).map(|z| cell(9, 1, z)).collect();
        for block in &walled_off {
            marked_ore(&mut grid, &mut marks, *block);
        }
        let reachable = cell(2, 1, 14);
        marked_ore(&mut grid, &mut marks, reachable);
        let mut pawn = Pawn::default();
        let pose = standing_in(cell(2, 1, 2));

        let first = tick(&mut pawn, ME, pose, &mut marks, &grid);
        let mut claimed_on = None;
        for ticks in 2..=6 {
            tick(&mut pawn, ME, pose, &mut marks, &grid);
            if claimed_by(&marks, reachable) == Mark::ClaimedBy(ME) {
                claimed_on = Some(ticks);
                break;
            }
        }

        assert_eq!(
            first,
            JobAction::Wait,
            "four route attempts is the most a tick spends"
        );
        assert!(
            claimed_on.is_some(),
            "the search never got past the unreachable marks"
        );
        for block in walled_off {
            assert_eq!(claimed_by(&marks, block), Mark::Free, "{block}");
        }
    }

    #[test]
    fn two_marks_at_equal_distance_go_to_the_lower_key() {
        let cases = [
            ("along x", cell(6, 1, 8), cell(10, 1, 8)),
            ("along z", cell(8, 1, 6), cell(8, 1, 10)),
        ];

        for (name, lower, higher) in cases {
            let mut grid = ground();
            let mut marks = MineMarks::default();
            marked_ore(&mut grid, &mut marks, higher);
            marked_ore(&mut grid, &mut marks, lower);
            let mut pawn = Pawn::default();

            tick(&mut pawn, ME, standing_in(cell(8, 1, 8)), &mut marks, &grid);

            assert_eq!(claimed_by(&marks, lower), Mark::ClaimedBy(ME), "{name}");
            assert_eq!(claimed_by(&marks, higher), Mark::Free, "{name}");
        }
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(6, 1, 2);
        marked_ore(&mut grid, &mut marks, block);
        let mut pawn = Pawn::default();

        let (at, walked, dug) =
            walk_and_dig(&mut pawn, &mut marks, &grid, standing_in(cell(2, 1, 2)));

        assert_eq!(
            crate::routing::feet_cell(at.feet),
            cell(5, 1, 2),
            "the nearest stand cell"
        );
        assert!(
            !walked.is_empty(),
            "the stand cell is not where the pawn started"
        );
        let mut previous = centre_of(cell(2, 1, 2));
        for to in &walked {
            let waypoint = crate::routing::feet_cell(*to);
            assert!(standable(&grid, waypoint), "walks over {waypoint}");
            let centre = centre_of(waypoint);
            assert!(
                (to.x - centre.x).abs() < 1e-4 && (to.z - centre.z).abs() < 1e-4,
                "{to} is not over the centre of {waypoint}"
            );
            assert!(previous.distance(*to) <= 1.0 + 1e-4, "one cell at a time");
            previous = *to;
        }
        assert!(
            matches!(dug, JobAction::Dig { block: b, .. } if b == block),
            "{dug:?}"
        );
    }

    #[test]
    fn a_pawn_already_at_a_stand_cell_digs_without_walking() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(6, 1, 2);
        marked_ore(&mut grid, &mut marks, block);
        let mut pawn = Pawn::default();

        let (_, walked, dug) =
            walk_and_dig(&mut pawn, &mut marks, &grid, standing_in(cell(5, 1, 2)));

        assert!(walked.is_empty(), "{walked:?}");
        assert!(
            matches!(dug, JobAction::Dig { block: b, .. } if b == block),
            "{dug:?}"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(6, 1, 2);
        let cases = [
            ("from the west", cell(5, 1, 2), Vec3::new(6.0, 1.5, 2.5)),
            ("from on top", cell(6, 2, 2), Vec3::new(6.5, 2.0, 2.5)),
        ];

        for (name, stand, expected_aim) in cases {
            let mut grid = ground();
            let mut marks = MineMarks::default();
            marked_ore(&mut grid, &mut marks, block);
            marks.claim(block.to_array(), ME);
            let mut pawn = Pawn {
                job: Job::Mine {
                    mark: block,
                    route: vec![stand],
                    next: 0,
                    stall: StallGuard::default(),
                },
                ..Pawn::default()
            };

            let action = tick(&mut pawn, ME, standing_in(stand), &mut marks, &grid);

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("{name}: expected a dig, got {action:?}");
            };
            assert_eq!(dug, block, "{name}");
            assert!(aim.distance(expected_aim) < 1e-4, "{name}: aimed at {aim}");
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        type Vanish = fn(&mut VoxelGrid, &mut MineMarks, BlockPos);
        let cancelled: Vanish = |_, marks, block| {
            marks.toggle(block.to_array());
        };
        let dug_by_another: Vanish = |grid, marks, block| {
            grid.mutator().remove(block);
            marks.block_removed(block.to_array());
        };

        for (name, vanish) in [("cancelled", cancelled), ("dug by another", dug_by_another)] {
            let mut grid = ground();
            let mut marks = MineMarks::default();
            let block = cell(12, 1, 12);
            marked_ore(&mut grid, &mut marks, block);
            let mut pawn = Pawn::default();
            let pose = standing_in(cell(2, 1, 2));
            tick(&mut pawn, ME, pose, &mut marks, &grid);
            assert!(
                matches!(job_of(&pawn), Job::Mine { .. }),
                "{name}: the pawn took the job"
            );
            vanish(&mut grid, &mut marks, block);

            let action = tick(&mut pawn, ME, pose, &mut marks, &grid);

            assert_eq!(action, JobAction::Wait, "{name}: the pawn stops walking");
            assert_eq!(*job_of(&pawn), Job::Idle, "{name}");
            assert_eq!(
                claimed_by(&marks, block),
                Mark::Absent,
                "{name}: the mark is gone, not re-held"
            );
        }
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(6, 1, 2);
        marked_ore(&mut grid, &mut marks, block);
        marks.claim(block.to_array(), ME);
        let mut second = Pawn::default();

        let action = tick(
            &mut second,
            PawnId(1),
            standing_in(cell(5, 1, 2)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(*job_of(&second), Job::Idle);
        assert_eq!(
            claimed_by(&marks, block),
            Mark::ClaimedBy(ME),
            "the first pawn keeps it"
        );
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(12, 1, 12);
        marked_ore(&mut grid, &mut marks, block);
        let mut pawn = Pawn::default();
        let pose = standing_in(cell(2, 1, 2));
        let mut released_at = None;

        for ticks in 1..=2 * STALL_TICKS {
            let action = tick(&mut pawn, ME, pose, &mut marks, &grid);
            if *job_of(&pawn) == Job::Idle {
                assert_eq!(action, JobAction::Wait, "tick {ticks}");
                released_at = Some(ticks);
                break;
            }
        }

        let ticks = released_at.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS..=STALL_TICKS + 3).contains(&ticks),
            "gave up after {ticks} ticks"
        );
        assert_eq!(
            claimed_by(&marks, block),
            Mark::Free,
            "the mark stays, free"
        );
    }

    #[test]
    fn a_walk_that_makes_progress_is_not_stalled() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(14, 1, 14);
        marked_ore(&mut grid, &mut marks, block);
        let mut pawn = Pawn::default();
        let mut pose = standing_in(cell(1, 1, 1));

        for ticks in 0..300 {
            let action = tick(&mut pawn, ME, pose, &mut marks, &grid);

            let JobAction::Walk { to } = action else {
                panic!("tick {ticks}: expected a walk, got {action:?}");
            };
            let toward = Vec3::new(to.x - pose.feet.x, 0.0, to.z - pose.feet.z);
            pose.feet += toward.clamp_length_max(0.05);
        }

        assert_eq!(claimed_by(&marks, block), Mark::ClaimedBy(ME));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(12, 1, 12);
        marked_ore(&mut grid, &mut marks, block);
        let mut pawn = Pawn::default();
        let pose = standing_in(cell(2, 1, 2));
        tick(&mut pawn, ME, pose, &mut marks, &grid);
        let Job::Mine { route, next, .. } = job_of(&pawn) else {
            panic!("the pawn took the job: {:?}", pawn.job);
        };
        let waypoint = route[*next];
        grid.mutator().place(waypoint + BlockPos::Y, 1, None);
        assert!(!standable(&grid, waypoint), "the waypoint is blocked now");

        let action = tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(*job_of(&pawn), Job::Idle);
        assert_eq!(
            claimed_by(&marks, block),
            Mark::Free,
            "the mark stays, free"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block_x in 2..=13i32,
            block_z in 2..=13i32,
            column in 1..=2i32,
            block_height in 0..2i32,
            start in (0..16i32, 0..16i32),
        ) {
            let block = cell(block_x, 1 + block_height.min(column - 1), block_z);
            prop_assume!(start != (block_x, block_z));
            let mut grid = ground();
            grid.mutator()
                .fill_region(cell(block_x, 1, block_z), cell(block_x, column, block_z), 1);
            let mut marks = MineMarks::default();
            marks.toggle(block.to_array());
            let mut pawn = Pawn::default();

            let (at, _, dug) =
                walk_and_dig(&mut pawn, &mut marks, &grid, standing_in(cell(start.0, 1, start.1)));

            let stand = crate::routing::feet_cell(at.feet);
            let JobAction::Dig { block: dug_block, aim } = dug else {
                panic!("not a dig: {dug:?}");
            };
            prop_assert_eq!(dug_block, block);
            prop_assert!((stand.x - block.x).abs() <= 1, "{stand} beside {block}");
            prop_assert!((stand.z - block.z).abs() <= 1, "{stand} beside {block}");
            prop_assert!((-1..=2).contains(&(stand.y - block.y)), "{stand} beside {block}");
            prop_assert!(
                at.eye().distance(aim) <= MINE_REACH,
                "the eye at {} is too far from {aim}",
                at.eye()
            );
        }
    }

    fn facing(yaw: f32, bearing: f32) -> (Pose, Vec3) {
        let pose = Pose {
            feet: Vec3::new(4.0, 1.0, 4.0),
            yaw,
        };
        let to = pose.feet + Vec3::new(bearing.sin(), 0.0, bearing.cos()) * 5.0;
        (pose, to)
    }

    fn max_turn() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let cases = [
            ("a quarter turn to the right", 0.0, quarter, max_turn()),
            ("a quarter turn to the left", 0.0, -quarter, -max_turn()),
            (
                "directly behind",
                0.0,
                std::f32::consts::PI - 0.01,
                max_turn(),
            ),
            ("a hair to the right", 0.0, 0.01, 0.01),
            ("a hair to the left", 0.0, -0.01, -0.01),
            ("straight ahead", 0.0, 0.0, 0.0),
            ("the short way over the seam", 3.0, -3.0, max_turn()),
            ("the short way back over the seam", -3.0, 3.0, -max_turn()),
            ("a turn already made", 1.0, 1.0, 0.0),
        ];

        for (name, yaw, bearing, expected) in cases {
            let (pose, to) = facing(yaw, bearing);

            let walk = steer(pose, to);

            assert!(
                (walk.yaw_delta - expected).abs() < 1e-3,
                "{name}: turned {} instead of {expected}",
                walk.yaw_delta
            );
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let cases = [
            ("straight ahead", 0.0, 1.0),
            ("30 degrees right", 30f32.to_radians(), 1.0),
            ("30 degrees left", -30f32.to_radians(), 1.0),
            ("55 degrees right", 55f32.to_radians(), 1.0),
            ("55 degrees left", -55f32.to_radians(), 1.0),
            ("65 degrees right", 65f32.to_radians(), 0.0),
            ("65 degrees left", -65f32.to_radians(), 0.0),
            ("90 degrees right", 90f32.to_radians(), 0.0),
            ("90 degrees left", -90f32.to_radians(), 0.0),
            ("directly behind", 179f32.to_radians(), 0.0),
        ];

        for (name, bearing, forward) in cases {
            let (pose, to) = facing(0.0, bearing);

            let walk = steer(pose, to);

            assert_eq!(walk.forward, forward, "{name}");
        }
    }

    #[test]
    fn steer_ignores_the_height_of_the_target() {
        let (pose, to) = facing(0.0, 0.5);

        let level = steer(pose, to);
        let above = steer(pose, to + Vec3::Y * 3.0);

        assert_eq!(level, above);
    }

    #[test]
    fn steer_turns_by_the_bearing_not_the_slope_to_a_target_above() {
        let (pose, to) = facing(0.0, 0.05);

        let walk = steer(pose, to + Vec3::Y * 3.0);

        assert!(
            (walk.yaw_delta - 0.05).abs() < 1e-4,
            "turned {} for a bearing of 0.05",
            walk.yaw_delta
        );
    }

    #[test]
    fn steer_walks_toward_a_target_far_above_when_the_bearing_is_ahead() {
        let (pose, to) = facing(0.0, 50f32.to_radians());

        let walk = steer(pose, to + Vec3::Y * 20.0);

        assert_eq!(walk.forward, 1.0, "50 degrees off, however high the target");
    }
}
