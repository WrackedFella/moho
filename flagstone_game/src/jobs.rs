//! What a pawn does on its own: take a marked block, walk to it, dig it.
//!
//! Runs inside the tick from sim state alone, and answers with plain actions; the caller applies
//! them through the pawn's own physics step and mining action, the ones a possessed pawn uses.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId};
use crate::selection::PAWN_HALF_EXTENTS;

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint after which a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// Counts the ticks a walk has gone without getting closer to its waypoint.
#[derive(Clone, Debug, Default)]
pub struct StallGuard {
    ticks: u32,
}

/// A pawn's current job.
#[derive(Clone, Debug, Default)]
pub enum Job {
    /// Nothing to do: looks for a mark to take.
    #[default]
    Idle,
    /// Walking to, or digging, a claimed mark.
    Mine {
        /// The marked block.
        mark: BlockPos,
        /// The cells to walk through, ending at the stand cell.
        route: Vec<BlockPos>,
        /// The waypoint being walked to; past the end of `route` the pawn digs.
        next: usize,
        stall: StallGuard,
    },
}

/// Where a pawn is: its capsule centre, which is also its eye, and the way it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub center: Vec3,
    /// Radians; `0.0` faces +Z and the angle grows toward +X.
    pub yaw: f32,
}

impl Pose {
    /// The bottom of the capsule.
    pub fn feet(&self) -> Vec3 {
        self.center - Vec3::Y * PAWN_HALF_EXTENTS.y
    }
}

/// What a pawn should do this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    /// Stay put.
    Wait,
    /// Walk toward `to`, the centre of the waypoint cell.
    Walk { to: Vec3 },
    /// Dig `block` by aiming at `aim`, a point on one of its exposed faces.
    Dig { block: BlockPos, aim: Vec3 },
}

/// One tick of walking: a turn and a forward command in `-1.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    pub yaw_delta: f32,
    pub forward: f32,
}

/// Whether a pawn standing in `cell` digs `block` from inside the mining reach: at most one
/// column away in x and z, with its feet from one cell below the block to two above it.
pub fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let _ = (block, cell);
    todo!("SG-F4-03: the stand cell window")
}

/// Advances the job of the pawn `id` by one tick.
///
/// An idle pawn takes the nearest unclaimed mark that has an exposed face and a route to a
/// stand cell, equips its tool and starts walking; a mine job follows its route and, past the
/// last waypoint, digs. A mark that is gone, or a waypoint that cannot be stood on any more,
/// releases the claim and leaves the pawn idle.
pub fn step(
    id: PawnId,
    pawn: &mut Pawn,
    pose: &Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    let _ = (id, pawn, pose, marks, grid);
    todo!("SG-F4-03: the job loop")
}

/// The walk that gets a pawn at `pose` toward `to`: turn toward it at [`TURN_RATE`] and walk at
/// full speed once it is within 60 degrees of dead ahead, otherwise turn in place.
pub fn steer(pose: &Pose, to: Vec3) -> WalkStep {
    let _ = (pose, to);
    todo!("SG-F4-03: steering")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const ID: PawnId = PawnId(0);
    const TICK_TURN: f32 = TURN_RATE / TICK_HZ as f32;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Flat ground, its top block at `y = 0`, so pawns stand at `y = 1`.
    fn ground() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in -8..=20 {
            for z in -4..=4 {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn marked(blocks: &[BlockPos]) -> MineMarks {
        let mut marks = MineMarks::default();
        for block in blocks {
            marks.toggle(block.to_array());
        }
        marks
    }

    /// A pawn standing in `cell`, as the physics settles it: a hair above the ground.
    fn pose_in(cell: BlockPos) -> Pose {
        Pose {
            center: Vec3::new(
                cell.x as f32 + 0.5,
                cell.y as f32 + 0.05 + PAWN_HALF_EXTENTS.y,
                cell.z as f32 + 0.5,
            ),
            yaw: 0.0,
        }
    }

    fn claimed_by(marks: &MineMarks, block: BlockPos) -> Option<PawnId> {
        marks
            .iter()
            .find(|(pos, _)| *pos == block.to_array())
            .and_then(|(_, mark)| mark.claimed_by)
    }

    fn is_idle(pawn: &Pawn) -> bool {
        matches!(pawn.job, Job::Idle)
    }

    /// Steps until the job asks for a dig, putting the pawn on every waypoint it is sent to.
    /// Returns the waypoints' cells in the order they were walked, and the dig.
    fn walk_to_the_dig(
        pawn: &mut Pawn,
        pose: &mut Pose,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
    ) -> (Vec<(i32, i32)>, JobAction) {
        let mut waypoints: Vec<(i32, i32)> = Vec::new();
        for _ in 0..200 {
            match step(ID, pawn, pose, marks, grid) {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    let waypoint = (to.x.floor() as i32, to.z.floor() as i32);
                    if waypoints.last() != Some(&waypoint) {
                        waypoints.push(waypoint);
                    }
                    pose.center.x = to.x;
                    pose.center.z = to.z;
                }
                dig @ JobAction::Dig { .. } => return (waypoints, dig),
            }
        }
        panic!("no dig within 200 ticks, walked {waypoints:?}");
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = ground();
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        let action = step(ID, &mut pawn, &pose_in(cell(0, 1, 0)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert_eq!(pawn.equipped_tool, None, "nothing to dig, nothing equipped");
    }

    /// Boxes `block` in on all six sides. Its diagonal neighbours stay open, so a stand cell
    /// within a column of it exists and is reachable: only the missing face keeps it unclaimed.
    fn bury(grid: &mut VoxelGrid, block: BlockPos) {
        grid.mutator().place(block, 1, None);
        for side in [
            BlockPos::X,
            BlockPos::NEG_X,
            BlockPos::Y,
            BlockPos::NEG_Y,
            BlockPos::Z,
            BlockPos::NEG_Z,
        ] {
            grid.mutator().place(block + side, 1, None);
        }
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = ground();
        let buried = cell(5, 2, 0);
        bury(&mut grid, buried);
        let mut marks = marked(&[buried]);
        let mut pawn = Pawn::default();

        let action = step(ID, &mut pawn, &pose_in(cell(0, 1, 0)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert_eq!(claimed_by(&marks, buried), None);
        assert!(marks.contains(buried.to_array()), "the mark stays");
    }

    #[test]
    fn a_buried_mark_does_not_hold_up_a_reachable_one() {
        let mut grid = ground();
        let buried = cell(3, 2, 0);
        bury(&mut grid, buried);
        let open = cell(10, 1, -2);
        grid.mutator().place(open, 1, None);
        let mut marks = marked(&[buried, open]);
        let mut pawn = Pawn::default();

        step(ID, &mut pawn, &pose_in(cell(0, 1, 0)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, buried), None);
        assert_eq!(claimed_by(&marks, open), Some(ID));
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = ground();
        // Nearer than the others but afloat: nothing to stand on beside it. The nearest
        // reachable mark sorts after the farther one, so key order alone would pick wrong.
        let afloat = cell(15, 4, 1);
        let near = cell(12, 1, 0);
        let far = cell(8, 1, 0);
        for block in [afloat, near, far] {
            grid.mutator().place(block, 1, None);
        }
        let mut marks = marked(&[afloat, near, far]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        step(ID, &mut pawn, &pose_in(cell(16, 1, 0)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, near), Some(ID));
        assert_eq!(claimed_by(&marks, far), None);
        assert_eq!(claimed_by(&marks, afloat), None);
        assert!(matches!(pawn.job, Job::Mine { mark, .. } if mark == near));
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn equally_near_marks_are_taken_in_key_order() {
        let grid = ground();
        let (west, east) = (cell(-4, 0, 0), cell(4, 0, 0));
        let mut marks = marked(&[east, west]);
        let mut pawn = Pawn::default();

        step(ID, &mut pawn, &pose_in(cell(0, 1, 0)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, west), Some(ID));
        assert_eq!(claimed_by(&marks, east), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let grid = ground();
        let block = cell(8, 0, 0);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = pose_in(cell(0, 1, 0));

        let (waypoints, dig) = walk_to_the_dig(&mut pawn, &mut pose, &mut marks, &grid);

        let along_the_row: Vec<(i32, i32)> = (1..=7).map(|x| (x, 0)).collect();
        assert_eq!(
            waypoints, along_the_row,
            "one waypoint per cell, no skipping"
        );
        assert!(
            matches!(dig, JobAction::Dig { block: dug, .. } if dug == block),
            "{dig:?}"
        );
        assert_eq!(
            claimed_by(&marks, block),
            Some(ID),
            "the claim holds until it is dug"
        );
    }

    #[test]
    fn a_pawn_already_at_a_stand_cell_digs_without_walking() {
        let grid = ground();
        let block = cell(8, 0, 0);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = pose_in(cell(7, 1, 0));

        let (waypoints, dig) = walk_to_the_dig(&mut pawn, &mut pose, &mut marks, &grid);

        assert!(waypoints.is_empty(), "{waypoints:?}");
        assert!(matches!(dig, JobAction::Dig { block: dug, .. } if dug == block));
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut grid = ground();
        let pillar = cell(8, 1, 0);
        grid.mutator().place(pillar, 1, None);
        let cases = [
            (cell(7, 1, 0), Vec3::new(8.0, 1.5, 0.5), "west"),
            (cell(9, 1, 0), Vec3::new(9.0, 1.5, 0.5), "east"),
            (cell(8, 1, -1), Vec3::new(8.5, 1.5, 0.0), "north"),
            (cell(8, 1, 1), Vec3::new(8.5, 1.5, 1.0), "south"),
        ];

        for (stand, expected, side) in cases {
            let mut marks = marked(&[pillar]);
            let mut pawn = Pawn::default();
            let mut pose = pose_in(stand);

            let (_, dig) = walk_to_the_dig(&mut pawn, &mut pose, &mut marks, &grid);

            let JobAction::Dig { block, aim } = dig else {
                panic!("not a dig: {dig:?}");
            };
            assert_eq!(block, pillar);
            assert!(
                aim.distance(expected) < 1e-4,
                "{side}: aimed at {aim:?}, not the face at {expected:?}"
            );
            assert!(
                aim.distance(pose.center) <= MINE_REACH,
                "{side}: the aim is out of reach"
            );
        }
    }

    #[test]
    fn a_dig_inside_a_ridge_aims_at_a_face_that_is_open() {
        // From the diagonal cell the west and north faces tie, 1.32 m from the eye each; a
        // neighbour covering one leaves the other.
        let block = cell(8, 1, 0);
        let cases = [
            (cell(7, 1, 0), "west", Vec3::new(8.5, 1.5, 0.0), "north"),
            (cell(8, 1, -1), "north", Vec3::new(8.0, 1.5, 0.5), "west"),
        ];

        for (cover, covered, expected, open) in cases {
            let mut grid = ground();
            grid.mutator().place(block, 1, None);
            grid.mutator().place(cover, 1, None);
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();
            let mut pose = pose_in(cell(7, 1, -1));

            let (_, dig) = walk_to_the_dig(&mut pawn, &mut pose, &mut marks, &grid);

            let JobAction::Dig { aim, .. } = dig else {
                panic!("not a dig: {dig:?}");
            };
            assert!(
                aim.distance(expected) < 1e-4,
                "the {covered} face is covered, so the {open} face: {aim:?}"
            );
        }
    }

    #[test]
    fn a_walk_that_makes_progress_is_not_given_up() {
        let grid = ground();
        let block = cell(19, 0, 0);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = pose_in(cell(0, 1, 0));
        let mut dug = false;

        for _ in 0..1500 {
            match step(ID, &mut pawn, &pose, &mut marks, &grid) {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    let toward = Vec3::new(to.x - pose.center.x, 0.0, to.z - pose.center.z);
                    pose.center += toward.clamp_length_max(0.05);
                }
                JobAction::Dig { .. } => {
                    dug = true;
                    break;
                }
            }
            assert!(
                !is_idle(&pawn),
                "the walk was given up at {:?}",
                pose.center
            );
        }

        assert!(dug, "the pawn never got there: {:?}", pose.center);
        assert!(
            pose.center.x > 17.0,
            "far more than {STALL_TICKS} ticks of walking: {:?}",
            pose.center
        );
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        // The mark disappears because the player cancels it, or because another pawn digs it.
        for dug_by_another in [false, true] {
            let mut grid = ground();
            let block = cell(8, 0, 0);
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();
            let pose = pose_in(cell(0, 1, 0));
            step(ID, &mut pawn, &pose, &mut marks, &grid);
            let walking = step(ID, &mut pawn, &pose, &mut marks, &grid);
            assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");

            if dug_by_another {
                grid.mutator().remove(block);
                marks.block_removed(block.to_array());
            } else {
                marks.toggle(block.to_array());
            }
            let action = step(ID, &mut pawn, &pose, &mut marks, &grid);

            assert_eq!(action, JobAction::Wait, "dug by another: {dug_by_another}");
            assert!(is_idle(&pawn), "dug by another: {dug_by_another}");
            assert!(
                !marks.contains(block.to_array()),
                "the mark stays gone, dug by another: {dug_by_another}"
            );
        }
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let grid = ground();
        let near = cell(6, 0, 0);
        let far = cell(12, 0, 0);
        let mut marks = marked(&[near, far]);
        let (mut first, mut second) = (Pawn::default(), Pawn::default());
        let pose = pose_in(cell(0, 1, 0));
        step(ID, &mut first, &pose, &mut marks, &grid);

        step(PawnId(1), &mut second, &pose, &mut marks, &grid);

        assert_eq!(
            claimed_by(&marks, near),
            Some(ID),
            "the first pawn keeps it"
        );
        assert_eq!(
            claimed_by(&marks, far),
            Some(PawnId(1)),
            "the second takes the next"
        );
        assert!(matches!(second.job, Job::Mine { mark, .. } if mark == far));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let grid = ground();
        let block = cell(8, 0, 0);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));

        for _ in 1..STALL_TICKS {
            step(ID, &mut pawn, &pose, &mut marks, &grid);
        }
        let still_held = claimed_by(&marks, block);
        let still_mining = !is_idle(&pawn);
        for _ in STALL_TICKS..=STALL_TICKS + 2 {
            step(ID, &mut pawn, &pose, &mut marks, &grid);
        }

        assert!(
            still_mining,
            "given up before {STALL_TICKS} ticks without progress"
        );
        assert_eq!(still_held, Some(ID), "the claim is held until then");
        assert!(is_idle(&pawn), "a pawn that never moves gives up");
        assert!(marks.contains(block.to_array()), "the mark stays");
        assert_eq!(claimed_by(&marks, block), None, "and is free again");
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = ground();
        let block = cell(8, 0, 0);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        step(ID, &mut pawn, &pose, &mut marks, &grid);
        let JobAction::Walk { to } = step(ID, &mut pawn, &pose, &mut marks, &grid) else {
            panic!("the pawn should be walking");
        };

        grid.mutator()
            .remove(cell(to.x.floor() as i32, 0, to.z.floor() as i32));
        let action = step(ID, &mut pawn, &pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(is_idle(&pawn));
        assert!(marks.contains(block.to_array()), "the mark stays");
        assert_eq!(claimed_by(&marks, block), None);
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            center: Vec3::new(0.0, 2.2, 0.0),
            yaw,
        }
    }

    /// A point `distance` away from the origin along the heading `yaw`.
    fn along(yaw: f32, distance: f32) -> Vec3 {
        Vec3::new(yaw.sin() * distance, 1.0, yaw.cos() * distance)
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let small = 0.02;

        let right = steer(&facing(0.0), along(quarter, 5.0));
        let left = steer(&facing(0.0), along(-quarter, 5.0));
        let nearly_there = steer(&facing(0.0), along(small, 5.0));
        let behind = steer(&facing(0.0), along(std::f32::consts::PI * 0.99, 5.0));
        let across_the_seam = steer(&facing(3.0), along(-3.0, 5.0));

        assert!((right.yaw_delta - TICK_TURN).abs() < 1e-5, "{right:?}");
        assert!((left.yaw_delta + TICK_TURN).abs() < 1e-5, "{left:?}");
        assert!(
            (nearly_there.yaw_delta - small).abs() < 1e-4,
            "turns exactly the remaining angle, no overshoot: {nearly_there:?}"
        );
        assert!(
            (behind.yaw_delta.abs() - TICK_TURN).abs() < 1e-5,
            "{behind:?}"
        );
        assert!(
            (across_the_seam.yaw_delta - TICK_TURN).abs() < 1e-5,
            "3.0 to -3.0 is a short turn through pi, upward: {across_the_seam:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        // (the pawn's yaw, the target's heading offset from it, expected forward)
        let cases = [
            (0.0, 0.0, 1.0),
            (0.0, 55.0_f32.to_radians(), 1.0),
            (0.0, -55.0_f32.to_radians(), 1.0),
            (0.0, 65.0_f32.to_radians(), 0.0),
            (0.0, -65.0_f32.to_radians(), 0.0),
            (0.0, std::f32::consts::PI, 0.0),
            (1.0, 0.0, 1.0),
            (1.0, 55.0_f32.to_radians(), 1.0),
            (1.0, 65.0_f32.to_radians(), 0.0),
            (1.0, std::f32::consts::PI, 0.0),
        ];

        for (yaw, offset, forward) in cases {
            let step = steer(&facing(yaw), along(yaw + offset, 5.0));

            assert_eq!(
                step.forward, forward,
                "pawn at yaw {yaw}, target {offset} rad off its heading"
            );
        }
    }

    #[test]
    fn steer_ignores_height_and_stands_still_on_the_target() {
        let pose = facing(0.0);

        let above = steer(&pose, Vec3::new(0.0, 9.0, 5.0));
        let on_it = steer(&pose, Vec3::new(0.0, 1.0, 0.0));

        assert_eq!(above.forward, 1.0);
        assert!(above.yaw_delta.abs() < 1e-4);
        assert!(on_it.yaw_delta.is_finite());
    }

    #[test]
    fn stand_cells_are_the_three_by_three_columns_from_one_below_to_two_above() {
        let block = cell(10, 5, -3);

        let stand = |dx: i32, dy: i32, dz: i32| is_stand_cell(block, block + cell(dx, dy, dz));

        assert!(stand(0, 1, 0), "on top");
        assert!(stand(-1, -1, 1), "the low corner");
        assert!(stand(1, 2, -1), "the high corner");
        assert!(!stand(2, 1, 0), "two columns away in x");
        assert!(!stand(0, 1, -2), "two columns away in z");
        assert!(!stand(0, -2, 0), "feet two below");
        assert!(!stand(0, 3, 0), "feet three above");
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (-500..500_i32, -50..50_i32, -500..500_i32),
            offset in (-1..=1_i32, -1..=2_i32, -1..=1_i32),
        ) {
            let block = cell(block.0, block.1, block.2);
            let stand = block + cell(offset.0, offset.1, offset.2);
            prop_assert!(is_stand_cell(block, stand), "{stand} is inside the window of {block}");

            let eye = pose_in(stand).center;
            let farthest = (0..8)
                .map(|corner| {
                    let at = block + cell(corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
                    at.as_vec3().distance(eye)
                })
                .fold(0.0_f32, f32::max);

            prop_assert!(
                farthest + ARRIVE_RADIUS <= MINE_REACH,
                "the far corner of {block} is {farthest} m from the eye in {stand}"
            );
        }
    }
}
