//! A pawn's own work: the job it holds, one step of it per tick, and the steering that walks it.
//!
//! The functions here read the marks, the grid and the pawn's pose and say what the pawn does
//! next; the caller applies it through the pawn's own actions (the physics step and
//! [`Pawn::dig`]).

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId};

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint before the walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// Where a pawn is: its feet, its eye (the capsule centre) and the way it faces (0 is +Z,
/// positive turns toward +X).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub eye: Vec3,
    pub yaw: f32,
}

/// Watches a walk for lack of progress.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StallGuard {
    best_distance: f32,
    ticks_without_progress: u32,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking to, and then digging, the marked block `mark`.
    Mine {
        mark: BlockPos,
        /// The cells to walk, from where the pawn was to the stand cell.
        route: Vec<BlockPos>,
        /// The waypoint being walked to.
        next: usize,
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, a point on the ground.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming at `aim`, a point on its exposed face.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// A turn and a stride for one tick; plain numbers the caller maps to its controller.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WalkStep {
    /// Radians to turn, positive toward +X.
    pub yaw_delta: f32,
    /// 0 to stand still, 1 to walk at full speed.
    pub forward: f32,
}

/// Advances `job` one tick: takes a mark when idle, walks its route, digs at the end of it.
/// `job` is the pawn's own, taken out of it for the call.
pub fn step(
    _job: &mut Job,
    _pawn: &mut Pawn,
    _id: PawnId,
    _pose: Pose,
    _marks: &mut MineMarks,
    _grid: &VoxelGrid,
) -> JobAction {
    todo!("job step")
}

/// How to turn and walk from `pose` toward `to`.
pub fn steer(_pose: Pose, _to: Vec3) -> WalkStep {
    todo!("steering")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::routing::{feet_cell, standable};
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const EYE_HEIGHT: f32 = 1.15;
    const ID: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn pose_at(c: BlockPos) -> Pose {
        let feet = Vec3::new(c.x as f32 + 0.5, c.y as f32, c.z as f32 + 0.5);
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    /// One layer of ground over x and z in `0..16`, feet cells at y = 1.
    fn flat() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(cell(0, 0, 0), cell(15, 0, 15), 1);
        grid
    }

    struct Rig {
        grid: VoxelGrid,
        pawn: Pawn,
        marks: MineMarks,
        job: Job,
    }

    impl Rig {
        fn new(grid: VoxelGrid) -> Self {
            Self {
                grid,
                pawn: Pawn::default(),
                marks: MineMarks::default(),
                job: Job::Idle,
            }
        }

        /// A block on the ground at `at`, marked for mining.
        fn mark_block(&mut self, at: BlockPos) {
            self.grid.mutator().place(at, 1, None);
            self.marks.toggle(at.to_array());
        }

        fn tick(&mut self, pose: Pose) -> JobAction {
            step(
                &mut self.job,
                &mut self.pawn,
                ID,
                pose,
                &mut self.marks,
                &self.grid,
            )
        }

        fn claim_of(&self, at: BlockPos) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(pos, _)| *pos == at.to_array())
                .and_then(|(_, mark)| mark.claimed_by)
        }

        fn mined(&self) -> Option<BlockPos> {
            match &self.job {
                Job::Mine { mark, .. } => Some(*mark),
                Job::Idle => None,
            }
        }

        fn route(&self) -> Vec<BlockPos> {
            match &self.job {
                Job::Mine { route, .. } => route.clone(),
                Job::Idle => panic!("the pawn has no job"),
            }
        }
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut rig = Rig::new(flat());

        let action = rig.tick(pose_at(cell(2, 1, 2)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut rig = Rig::new(flat());
        let buried = cell(8, 1, 2);
        rig.mark_block(buried);
        for cover in [
            cell(7, 1, 2),
            cell(9, 1, 2),
            cell(8, 1, 1),
            cell(8, 1, 3),
            cell(8, 2, 2),
        ] {
            rig.grid.mutator().place(cover, 1, None);
        }
        assert!(
            standable(&rig.grid, cell(7, 2, 2)),
            "a stand cell is in reach, so only the exposed face rule stops the claim"
        );

        let action = rig.tick(pose_at(cell(2, 1, 2)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.job, Job::Idle);
        assert_eq!(rig.claim_of(buried), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut rig = Rig::new(flat());
        let near = cell(8, 1, 2);
        let far = cell(1, 1, 14);
        let floating = cell(3, 5, 2);
        rig.mark_block(near);
        rig.mark_block(far);
        rig.mark_block(floating);
        rig.pawn.select_slot(3);
        assert_eq!(rig.pawn.equipped_tool, None, "the tool starts unequipped");

        rig.tick(pose_at(cell(2, 1, 2)));

        assert_eq!(rig.mined(), Some(near), "the nearest mark it can route to");
        assert_eq!(rig.claim_of(near), Some(ID));
        assert_eq!(rig.claim_of(far), None, "only one mark is taken");
        assert_eq!(
            rig.claim_of(floating),
            None,
            "a closer mark with no way to it is skipped, not claimed"
        );
        assert_eq!(rig.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(rig.pawn.selected_slot, TOOL_SLOT);
        assert_eq!(rig.route().last().map(|c| c.y), Some(1));
    }

    #[test]
    fn marks_at_equal_distance_are_claimed_in_key_order() {
        let mut rig = Rig::new(flat());
        let (low, high) = (cell(4, 1, 8), cell(12, 1, 8));
        rig.mark_block(high);
        rig.mark_block(low);

        rig.tick(pose_at(cell(8, 1, 8)));

        assert_eq!(rig.mined(), Some(low), "the lowest key wins a tie");
        assert_eq!(rig.claim_of(high), None);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut rig = Rig::new(flat());
        let block = cell(8, 1, 2);
        rig.mark_block(block);
        let mut pose = pose_at(cell(2, 1, 2));
        let mut walked: Vec<BlockPos> = Vec::new();
        let mut dug = None;

        for _ in 0..60 {
            match rig.tick(pose) {
                JobAction::Walk { to } => {
                    assert!(dug.is_none(), "no walking after the dig");
                    let target = feet_cell(to);
                    assert!(standable(&rig.grid, target), "{target:?} is not ground");
                    if walked.last() != Some(&target) {
                        walked.push(target);
                    }
                    pose.feet = to;
                    pose.eye = to + Vec3::Y * EYE_HEIGHT;
                }
                JobAction::Dig { block, .. } => {
                    dug = Some((block, feet_cell(pose.feet)));
                    break;
                }
                JobAction::Wait => panic!("a claimed mark is no reason to wait"),
            }
        }

        let walked: Vec<BlockPos> = walked.into_iter().filter(|c| *c != cell(2, 1, 2)).collect();
        let expected: Vec<BlockPos> = (3..=7).map(|x| cell(x, 1, 2)).collect();
        assert_eq!(walked, expected, "the way, one cell at a time");
        assert_eq!(dug, Some((block, cell(7, 1, 2))), "dug from the stand cell");
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(8, 1, 2);
        let cases = [
            ("beside the block", cell(7, 1, 2), Vec3::new(8.0, 1.5, 2.5)),
            ("on top of it", cell(8, 2, 2), Vec3::new(8.5, 2.0, 2.5)),
        ];

        for (name, stand, expected) in cases {
            let mut rig = Rig::new(flat());
            rig.mark_block(block);
            rig.marks.claim(block.to_array(), ID);
            rig.job = Job::Mine {
                mark: block,
                route: vec![stand],
                next: 0,
                stall: StallGuard::default(),
            };

            let action = rig.tick(pose_at(stand));

            match action {
                JobAction::Dig { block: dug, aim } => {
                    assert_eq!(dug, block, "{name}");
                    assert!(aim.distance(expected) < 1e-4, "{name}: aimed at {aim}");
                }
                other => panic!("{name}: expected a dig, got {other:?}"),
            }
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            heights in proptest::collection::vec(1..=2i32, 100),
            (bx, bz) in (2..8i32, 2..8i32),
        ) {
            let mut grid = VoxelGrid::new(16);
            for (i, &h) in heights.iter().enumerate() {
                let (x, z) = (i as i32 % 10, i as i32 / 10);
                grid.mutator().fill_region(cell(x, 0, z), cell(x, h - 1, z), 1);
            }
            let block = cell(bx, heights[(bz * 10 + bx) as usize] - 1, bz);
            let start = cell(0, heights[0], 0);
            let mut rig = Rig::new(grid);
            rig.marks.toggle(block.to_array());

            rig.tick(pose_at(start));

            prop_assert_eq!(rig.mined(), Some(block), "an open top face on gentle ground");
            let stand = *rig.route().last().expect("a route has a last cell");
            prop_assert!((stand.x - block.x).abs() <= 1 && (stand.z - block.z).abs() <= 1,
                "stand {:?} is more than a column from {:?}", stand, block);
            prop_assert!((block.y - 1..=block.y + 2).contains(&stand.y),
                "stand {:?} is not within a block below to two above {:?}", stand, block);
            let last = rig.route().len() - 1;
            if let Job::Mine { next, .. } = &mut rig.job {
                *next = last;
            }
            match rig.tick(pose_at(stand)) {
                JobAction::Dig { aim, .. } => {
                    let eye = pose_at(stand).eye;
                    prop_assert!(eye.distance(aim) <= MINE_REACH,
                        "aim {:?} is {} m from the eye", aim, eye.distance(aim));
                }
                other => prop_assert!(false, "expected a dig, got {:?}", other),
            }
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut rig = Rig::new(flat());
        let block = cell(8, 1, 2);
        rig.mark_block(block);
        let pose = pose_at(cell(2, 1, 2));
        rig.tick(pose);
        rig.tick(pose);
        assert_eq!(rig.mined(), Some(block), "walking to it");

        rig.marks.toggle(block.to_array());
        let action = rig.tick(pose);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.job, Job::Idle);
        assert!(rig.grid.is_solid_at(block), "cancelling digs nothing");
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut rig = Rig::new(flat());
        let block = cell(8, 1, 2);
        rig.mark_block(block);
        let pose = pose_at(cell(2, 1, 2));
        rig.tick(pose);
        rig.tick(pose);

        rig.grid.mutator().remove(block);
        rig.marks.block_removed(block.to_array());
        let action = rig.tick(pose);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.job, Job::Idle);
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut rig = Rig::new(flat());
        let block = cell(8, 1, 2);
        rig.mark_block(block);
        rig.marks.claim(block.to_array(), PawnId(0));
        let mut second = Pawn::default();
        let mut job = Job::Idle;

        let action = step(
            &mut job,
            &mut second,
            PawnId(1),
            pose_at(cell(7, 1, 2)),
            &mut rig.marks,
            &rig.grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(job, Job::Idle);
        assert_eq!(
            rig.claim_of(block),
            Some(PawnId(0)),
            "the first claim holds"
        );
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut rig = Rig::new(flat());
        let block = cell(8, 1, 2);
        rig.mark_block(block);
        let pose = pose_at(cell(2, 1, 2));
        rig.tick(pose);
        let mut released = None;

        for tick in 1..=STALL_TICKS + 10 {
            let action = rig.tick(pose);
            if rig.job == Job::Idle {
                released = Some((tick, action));
                break;
            }
        }

        let (tick, action) = released.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS - 2..=STALL_TICKS + 4).contains(&tick),
            "gave up after {tick} ticks, not about {STALL_TICKS}"
        );
        assert_eq!(action, JobAction::Wait);
        assert!(rig.marks.contains(block.to_array()), "the mark stays");
        assert_eq!(rig.claim_of(block), None, "and is free to take again");
    }

    #[test]
    fn a_walk_that_keeps_making_progress_is_never_stalled() {
        let mut rig = Rig::new(flat());
        let block = cell(14, 1, 2);
        rig.mark_block(block);
        let mut pose = pose_at(cell(2, 1, 2));

        // 11 m at 2 cm a tick takes 550 ticks, so the pawn cannot arrive inside the window.
        for tick in 0..2 * STALL_TICKS {
            if let JobAction::Walk { to } = rig.tick(pose) {
                let toward = Vec3::new(to.x - pose.feet.x, 0.0, to.z - pose.feet.z);
                let stride = toward.clamp_length_max(0.02);
                pose.feet += stride;
                pose.eye += stride;
            }
            assert_eq!(rig.mined(), Some(block), "gave up at tick {tick}");
        }
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut rig = Rig::new(flat());
        let block = cell(8, 1, 2);
        rig.mark_block(block);
        let pose = pose_at(cell(2, 1, 2));
        rig.tick(pose);
        rig.tick(pose);
        for x in 3..=6 {
            rig.grid.mutator().place(cell(x, 1, 2), 1, None);
        }

        let mut released = false;
        for _ in 0..3 {
            rig.tick(pose);
            if rig.job == Job::Idle {
                released = true;
                break;
            }
        }

        assert!(released, "the walk is dropped within a few ticks");
        assert!(rig.marks.contains(block.to_array()), "the mark stays");
        assert_eq!(rig.claim_of(block), None);
    }

    fn pose_facing(yaw: f32) -> Pose {
        Pose {
            yaw,
            ..pose_at(cell(2, 1, 2))
        }
    }

    fn target_at(pose: Pose, angle: f32) -> Vec3 {
        pose.feet + Vec3::new(angle.sin(), 0.0, angle.cos()) * 5.0
    }

    fn wrapped(angle: f32) -> f32 {
        (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let most = TURN_RATE / TICK_HZ as f32;
        let cases = [
            (0.0, 0.05, 0.05),
            (0.0, 1.0, most),
            (0.0, -1.0, -most),
            (0.0, std::f32::consts::FRAC_PI_2, most),
            (1.0, 1.02, 0.02),
            (3.0, -3.0, most),
            (-3.0, 3.0, -most),
        ];

        for (yaw, angle, expected) in cases {
            let pose = pose_facing(yaw);

            let walk = steer(pose, target_at(pose, angle));

            assert!(
                (walk.yaw_delta - expected).abs() < 1e-4,
                "facing {yaw}, target at {angle}: turned {} not {expected}",
                walk.yaw_delta
            );
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let cases = [
            (0.0, 1.0),
            (0.5, 1.0),
            (-0.5, 1.0),
            (1.0, 1.0),
            (1.1, 0.0),
            (-1.1, 0.0),
            (std::f32::consts::FRAC_PI_2, 0.0),
            (3.0, 0.0),
        ];

        for (error, expected) in cases {
            let pose = pose_facing(0.4);

            let walk = steer(pose, target_at(pose, wrapped(0.4 + error)));

            assert!(
                (walk.forward - expected).abs() < 1e-6,
                "{error} rad off: forward {} not {expected}",
                walk.forward
            );
        }
    }

    #[test]
    fn steer_at_the_target_stays_finite() {
        let pose = pose_facing(0.4);

        let walk = steer(pose, pose.feet);

        assert!(
            walk.yaw_delta.is_finite() && walk.forward.is_finite(),
            "{walk:?}"
        );
    }
}
