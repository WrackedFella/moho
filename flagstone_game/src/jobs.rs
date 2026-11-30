//! What an idle pawn does on its own: take a marked block, walk to it, dig it.
//!
//! Plain data in, one action out; the binary applies the action through the physics step and
//! [`Pawn::dig`](crate::pawn::Pawn::dig), the same ones a possessed pawn uses.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use std::f32::consts::{PI, TAU};

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};

/// How close, horizontally in metres, the feet must come to a waypoint's centre to have
/// reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint before the pawn gives its mark up.
pub const STALL_TICKS: u32 = 120;

/// Turning speed in radians per second: one turn a second.
pub const TURN_RATE: f32 = TAU;

/// Marks an idle pawn tries to route to in one tick.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Least distance, in metres, that counts as progress toward a waypoint.
const PROGRESS_EPSILON: f32 = 1e-4;

/// How far off its target a pawn may face and still walk: 60 degrees.
const FACING_LIMIT: f32 = PI / 3.0;

/// What a pawn is doing on its own.
#[derive(Clone, Debug, Default)]
pub enum Job {
    #[default]
    Idle,
    /// Walking to, then digging, the claimed mark at `mark`.
    Mine {
        mark: BlockPos,
        /// The cells to walk, in order, ending at the stand cell.
        route: Vec<BlockPos>,
        /// The waypoint being walked to; past the last, the pawn digs.
        next: usize,
        stall: StallGuard,
    },
}

/// Watches a walk for lack of progress.
#[derive(Clone, Debug, Default)]
pub struct StallGuard {
    pub ticks: u32,
    pub closest: Option<f32>,
}

impl StallGuard {
    /// Records the distance still to go; `true` once it has not shrunk for [`STALL_TICKS`].
    pub fn observe(&mut self, gap: f32) -> bool {
        if self
            .closest
            .is_none_or(|closest| gap < closest - PROGRESS_EPSILON)
        {
            self.closest = Some(gap);
            self.ticks = 0;
            false
        } else {
            self.ticks += 1;
            self.ticks >= STALL_TICKS
        }
    }
}

/// Where a pawn is, as the job loop reads it.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    /// The point on the ground under the pawn.
    pub feet: Vec3,
    /// The point a dig starts from.
    pub eye: Vec3,
    /// Facing in radians; 0 faces +Z and positive turns toward +X.
    pub yaw: f32,
}

/// What a pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`, the centre of a waypoint at ground level.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming at `aim`, a point on its surface.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// A tick's walking input: turn, then move along the facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Turn this tick, in radians.
    pub yaw_delta: f32,
    /// Forward axis, 0 to 1.
    pub forward: f32,
}

/// Whether a pawn standing in `cell` digs `block` from there: within one column of it in x
/// and z, with the feet from one below to two above it.
pub fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    (cell.x - block.x).abs() <= 1
        && (cell.z - block.z).abs() <= 1
        && (-1..=2).contains(&(cell.y - block.y))
}

const FACES: [BlockPos; 6] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 1, 0),
    BlockPos::new(0, -1, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// The offsets of the faces of `block` that `grid` leaves exposed.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    FACES
        .into_iter()
        .filter(move |&face| !grid.is_solid_at(block + face))
}

/// The centre of the face of `block` that `grid` leaves exposed and that lies nearest `eye`.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    exposed_faces(grid, block)
        .map(|face| centre + face.as_vec3() * 0.5)
        .min_by(|a, b| {
            eye.distance_squared(*a)
                .total_cmp(&eye.distance_squared(*b))
        })
}

/// Ends the pawn's job, freeing the claim it held; the mark stays.
pub fn end_job(pawn: &mut Pawn, marks: &mut MineMarks) {
    if let Job::Mine { mark, .. } = std::mem::take(&mut pawn.job) {
        marks.release(mark.to_array());
    }
}

/// Takes the nearest mark that routes to a stand cell, trying at most
/// [`ROUTE_ATTEMPTS_PER_TICK`] of them.
fn claim_nearest(pawn: &mut Pawn, id: PawnId, pose: Pose, marks: &mut MineMarks, grid: &VoxelGrid) {
    let here = feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|&block| exposed_faces(grid, block).next().is_some())
        .collect();
    candidates.sort_by_key(|&block| (block.distance_squared(here), block.to_array()));

    for block in candidates.into_iter().take(ROUTE_ATTEMPTS_PER_TICK) {
        let found = route(
            grid,
            here,
            |cell| is_stand_cell(block, cell),
            block,
            ROUTE_NODE_BUDGET,
        );
        if let Some(route) = found
            && marks.claim(block.to_array(), id)
        {
            pawn.select_slot(TOOL_SLOT);
            pawn.job = Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
            return;
        }
    }
}

/// The centre of a waypoint cell at ground level.
fn waypoint_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

/// Advances the job of `pawn`, which is `id`, by one tick and says what it does.
pub fn step(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if matches!(pawn.job, Job::Idle) {
        claim_nearest(pawn, id, pose, marks, grid);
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

    // Frees the claim only when it is ours; the mark stays.
    let give_up = |pawn: &mut Pawn, marks: &mut MineMarks| {
        if marks.claimed_by(mark.to_array()) == Some(id) {
            marks.release(mark.to_array());
        }
        pawn.job = Job::Idle;
        JobAction::Wait
    };
    // A mark cancelled and made again is a new, unclaimed one: take it back or let it go,
    // but never work one that another pawn could claim.
    let ours = marks.claimed_by(mark.to_array()) == Some(id) || marks.claim(mark.to_array(), id);
    if !ours || !grid.is_solid_at(mark) {
        return give_up(pawn, marks);
    }

    let action = loop {
        let Some(&waypoint) = route.get(next) else {
            let Some(aim) = nearest_exposed_face(grid, mark, pose.eye) else {
                return give_up(pawn, marks);
            };
            break JobAction::Dig { block: mark, aim };
        };
        if !standable(grid, waypoint) {
            return give_up(pawn, marks);
        }
        let centre = waypoint_centre(waypoint);
        let gap = Vec3::new(pose.feet.x - centre.x, 0.0, pose.feet.z - centre.z).length();
        if gap <= ARRIVE_RADIUS {
            next += 1;
            stall = StallGuard::default();
            continue;
        }
        if stall.observe(gap) {
            return give_up(pawn, marks);
        }
        break JobAction::Walk { to: centre };
    };

    pawn.job = Job::Mine {
        mark,
        route,
        next,
        stall,
    };
    action
}

/// The walking input that turns `pose` toward `to` and moves once it faces it.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.feet.x, to.z - pose.feet.z);
    if dx == 0.0 && dz == 0.0 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let gap = (dx.atan2(dz) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let limit = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: gap.clamp(-limit, limit),
        forward: if gap.abs() < FACING_LIMIT { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;
    use std::f32::consts::{PI, TAU};

    /// The capsule centre sits this far above the feet.
    const EYE_HEIGHT: f32 = 1.15;
    const ME: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn pose_on(feet: Vec3) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    /// A pawn standing in the middle of `cell`.
    fn pose_in(cell: BlockPos) -> Pose {
        pose_on(Vec3::new(
            cell.x as f32 + 0.5,
            cell.y as f32,
            cell.z as f32 + 0.5,
        ))
    }

    /// A one-block floor at `y = 0`, `size` blocks on a side; standing cells have `y = 1`.
    fn flat(size: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..size {
            for z in 0..size {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn marks_at(blocks: &[BlockPos]) -> MineMarks {
        let mut marks = MineMarks::default();
        for block in blocks {
            marks.toggle(block.to_array());
        }
        marks
    }

    fn claimant(marks: &MineMarks, block: BlockPos) -> Option<PawnId> {
        marks
            .iter()
            .find(|(pos, _)| *pos == block.to_array())
            .expect("the block is marked")
            .1
            .claimed_by
    }

    fn mining(pawn: &Pawn) -> Option<BlockPos> {
        match &pawn.job {
            Job::Mine { mark, .. } => Some(*mark),
            Job::Idle => None,
        }
    }

    fn route_of(pawn: &Pawn) -> Vec<BlockPos> {
        match &pawn.job {
            Job::Mine { route, .. } => route.clone(),
            Job::Idle => panic!("the pawn has no job"),
        }
    }

    /// A pawn already claiming `block`, with nowhere left to walk.
    fn pawn_at_its_stand_cell(marks: &mut MineMarks, block: BlockPos) -> Pawn {
        assert!(marks.claim(block.to_array(), ME), "the block is marked");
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
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = flat(12);
        let mut marks = MineMarks::default();
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, pose_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(pawn.job, Job::Idle));
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut grid = VoxelGrid::new(16);
        for x in 0..12 {
            for y in 0..3 {
                for z in 0..12 {
                    grid.mutator().place(cell(x, y, z), 1, None);
                }
            }
        }
        let buried = cell(5, 1, 5);
        let mut marks = marks_at(&[buried]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, pose_in(cell(2, 3, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(pawn.job, Job::Idle));
        assert_eq!(claimant(&marks, buried), None);
        assert_eq!(marks.unclaimed().collect::<Vec<_>>(), [buried.to_array()]);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let grid = flat(20);
        let (near, far) = (cell(10, 0, 0), cell(3, 0, 0));
        let mut marks = marks_at(&[far, near]);
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        step(&mut pawn, ME, pose_in(cell(14, 1, 0)), &mut marks, &grid);

        assert_eq!(mining(&pawn), Some(near));
        assert_eq!(claimant(&marks, near), Some(ME));
        assert_eq!(claimant(&marks, far), None);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn equally_near_marks_are_taken_in_key_order() {
        let grid = flat(20);
        let (first, second) = (cell(0, 0, 3), cell(3, 0, 0));
        let mut marks = marks_at(&[second, first]);
        let mut pawn = Pawn::default();

        step(&mut pawn, ME, pose_in(cell(0, 1, 0)), &mut marks, &grid);

        assert_eq!(mining(&pawn), Some(first));
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let grid = flat(20);
        let block = cell(5, 0, 2);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = pose_in(cell(0, 1, 0));
        let mut walked = Vec::new();
        let mut dug = None;

        for _ in 0..40 {
            match step(&mut pawn, ME, pose, &mut marks, &grid) {
                JobAction::Walk { to } => {
                    walked.push(to);
                    pose = pose_on(to);
                }
                JobAction::Dig { block, aim } => {
                    dug = Some((block, aim));
                    break;
                }
                JobAction::Wait => {}
            }
        }

        let cells: Vec<BlockPos> = walked
            .iter()
            .map(|to| crate::routing::feet_cell(*to))
            .collect();
        assert_eq!(cells.len(), 5, "one waypoint per step: {cells:?}");
        assert_eq!(cells.last(), Some(&cell(4, 1, 1)), "the nearest stand cell");
        let mut previous = cell(0, 1, 0);
        for waypoint in &cells {
            let across = (waypoint.x - previous.x).abs() + (waypoint.z - previous.z).abs();
            assert_eq!(across, 1, "{waypoint:?} after {previous:?}");
            previous = *waypoint;
        }
        for to in &walked {
            assert!((to.x.fract() - 0.5).abs() < 1e-4 && (to.z.fract() - 0.5).abs() < 1e-4);
        }
        let (dug_block, aim) = dug.expect("the pawn digs after the last waypoint");
        assert_eq!(dug_block, block);
        assert!(
            aim.distance(Vec3::new(5.5, 1.0, 2.5)) < 1e-4,
            "the top face, the exposed one nearest the eye: {aim:?}"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let mut grid = flat(12);
        let pillar = cell(5, 1, 2);
        grid.mutator().place(pillar, 1, None);
        let faces = [
            (Vec3::new(7.0, 1.5, 2.5), Vec3::new(6.0, 1.5, 2.5)),
            (Vec3::new(3.0, 1.5, 2.5), Vec3::new(5.0, 1.5, 2.5)),
            (Vec3::new(5.5, 1.5, 5.0), Vec3::new(5.5, 1.5, 3.0)),
            (Vec3::new(5.5, 1.5, 0.0), Vec3::new(5.5, 1.5, 2.0)),
            (Vec3::new(5.5, 4.0, 2.5), Vec3::new(5.5, 2.0, 2.5)),
        ];

        for (eye, expected) in faces {
            let mut marks = marks_at(&[pillar]);
            let mut pawn = pawn_at_its_stand_cell(&mut marks, pillar);
            let pose = Pose {
                eye,
                ..pose_in(cell(6, 1, 2))
            };

            let action = step(&mut pawn, ME, pose, &mut marks, &grid);

            let JobAction::Dig { block, aim } = action else {
                panic!("eye {eye:?}: expected a dig, got {action:?}");
            };
            assert_eq!(block, pillar);
            assert!(aim.distance(expected) < 1e-4, "eye {eye:?}: aim {aim:?}");
        }
    }

    #[test]
    fn a_face_another_block_covers_is_not_aimed_at() {
        let mut grid = flat(12);
        let pillar = cell(5, 1, 2);
        grid.mutator().place(pillar, 1, None);
        grid.mutator().place(cell(6, 1, 2), 1, None);
        let mut marks = marks_at(&[pillar]);
        let mut pawn = pawn_at_its_stand_cell(&mut marks, pillar);
        let pose = Pose {
            eye: Vec3::new(6.5, 2.4, 2.5),
            ..pose_in(cell(6, 2, 2))
        };

        let action = step(&mut pawn, ME, pose, &mut marks, &grid);

        let JobAction::Dig { aim, .. } = action else {
            panic!("expected a dig, got {action:?}");
        };
        assert!(
            aim.distance(Vec3::new(5.5, 2.0, 2.5)) < 1e-4,
            "the covered +x face is nearer but not exposed: {aim:?}"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let grid = flat(12);
        let block = cell(4, 0, 4);
        let mut marks = marks_at(&[block]);
        let mut first = Pawn::default();
        let mut second = Pawn::default();
        step(&mut first, ME, pose_in(cell(1, 1, 1)), &mut marks, &grid);

        let action = step(
            &mut second,
            PawnId(1),
            pose_in(cell(5, 1, 5)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(second.job, Job::Idle));
        assert_eq!(claimant(&marks, block), Some(ME));
        assert_eq!(mining(&first), Some(block));
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let grid = flat(20);
        let block = cell(15, 0, 0);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        step(&mut pawn, ME, pose, &mut marks, &grid);
        let walking = step(&mut pawn, ME, pose, &mut marks, &grid);
        marks.toggle(block.to_array());

        let action = step(&mut pawn, ME, pose, &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(action, JobAction::Wait);
        assert!(matches!(pawn.job, Job::Idle));
        assert!(!marks.contains(block.to_array()), "the cancel stands");
    }

    #[test]
    fn a_mark_cancelled_and_made_again_is_never_worked_unclaimed() {
        let grid = flat(20);
        let block = cell(15, 0, 0);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        step(&mut pawn, ME, pose, &mut marks, &grid);
        marks.toggle(block.to_array());
        marks.toggle(block.to_array());

        step(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(mining(&pawn), Some(block), "the pawn lets the mark go");
        assert_eq!(claimant(&marks, block), Some(ME), "worked without a claim");
        assert!(
            !marks.claim(block.to_array(), PawnId(1)),
            "a second pawn took the mark the first still works"
        );
    }

    #[test]
    fn steer_takes_the_short_way_across_the_seam() {
        let pose = facing(3.0);

        let walk = steer(pose, target_at(pose, -3.0));

        assert!(walk.yaw_delta > 0.0, "turned the long way: {walk:?}");
        assert!((walk.yaw_delta - per_tick_limit()).abs() < 1e-5, "{walk:?}");
    }

    #[test]
    fn standing_on_the_marked_block_digs_its_top_face_at_once() {
        let grid = flat(12);
        let block = cell(5, 0, 5);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();

        let action = step(&mut pawn, ME, pose_in(cell(5, 1, 5)), &mut marks, &grid);

        let JobAction::Dig { block: dug, aim } = action else {
            panic!("expected a dig, got {action:?}");
        };
        assert_eq!(dug, block);
        assert!(aim.distance(Vec3::new(5.5, 1.0, 5.5)) < 1e-4, "{aim:?}");
        assert_eq!(claimant(&marks, block), Some(ME));
    }

    #[test]
    fn a_gap_that_shrinks_by_only_the_epsilon_is_not_progress() {
        let mut guard = StallGuard::default();
        let first = guard.observe(1.0);

        let second = guard.observe(1.0 - PROGRESS_EPSILON);

        assert!(!first && !second);
        assert_eq!(guard.ticks, 1, "the epsilon step counted as progress");
        assert_eq!(guard.closest, Some(1.0));
    }

    #[test]
    fn a_block_exposed_only_below_is_dug_from_its_underside() {
        let mut grid = VoxelGrid::new(16);
        for x in 4..=6 {
            for y in 1..=3 {
                for z in 4..=6 {
                    grid.mutator().place(cell(x, y, z), 1, None);
                }
            }
        }
        let block = cell(5, 1, 5);
        let mut marks = marks_at(&[block]);
        let mut pawn = pawn_at_its_stand_cell(&mut marks, block);
        let pose = Pose {
            eye: Vec3::new(5.5, -1.0, 5.5),
            ..pose_in(cell(5, 0, 5))
        };

        let action = step(&mut pawn, ME, pose, &mut marks, &grid);

        let JobAction::Dig { aim, .. } = action else {
            panic!("expected a dig, got {action:?}");
        };
        assert!(aim.distance(Vec3::new(5.5, 1.0, 5.5)) < 1e-4, "{aim:?}");
    }

    #[test]
    fn ending_a_job_frees_the_claim_and_the_pawn() {
        let block = cell(5, 0, 5);
        let mut marks = marks_at(&[block]);
        let mut pawn = pawn_at_its_stand_cell(&mut marks, block);

        end_job(&mut pawn, &mut marks);

        assert!(matches!(pawn.job, Job::Idle));
        assert_eq!(claimant(&marks, block), None);
        assert!(marks.contains(block.to_array()), "the mark stays");
    }

    #[test]
    fn arriving_at_a_waypoint_moves_on_to_the_next_without_hanging() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let grid = flat(20);
            let block = cell(15, 0, 0);
            let mut marks = marks_at(&[block]);
            let mut pawn = Pawn::default();
            step(&mut pawn, ME, pose_in(cell(0, 1, 0)), &mut marks, &grid);
            let route = route_of(&pawn);

            let action = step(&mut pawn, ME, pose_in(route[0]), &mut marks, &grid);

            sender
                .send((action, route))
                .expect("the test is waiting for the step");
        });

        let (action, route) = receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the step at a waypoint never returned");

        assert_eq!(
            action,
            JobAction::Walk {
                to: Vec3::new(
                    route[1].x as f32 + 0.5,
                    route[1].y as f32,
                    route[1].z as f32 + 0.5
                )
            }
        );
    }

    #[test]
    fn steer_does_nothing_at_its_own_feet_but_heads_for_axis_aligned_targets() {
        let at = |yaw: f32, dx: f32, dz: f32| {
            let pose = facing(yaw);
            steer(pose, pose.feet + Vec3::new(dx, 0.0, dz))
        };

        let on_the_spot = at(1.0, 0.0, 0.0);
        let along_z = at(0.05, 0.0, 3.0);
        let along_x = at(0.0, 3.0, 0.0);

        assert_eq!(
            on_the_spot,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            }
        );
        assert!((along_z.yaw_delta + 0.05).abs() < 1e-4, "{along_z:?}");
        assert_eq!(along_z.forward, 1.0);
        assert!(
            (along_x.yaw_delta - per_tick_limit()).abs() < 1e-5,
            "{along_x:?}"
        );
        assert_eq!(along_x.forward, 0.0);
    }

    #[test]
    fn steer_turns_in_place_at_exactly_the_facing_limit() {
        // The gap steer computes is not exactly 60 degrees for most yaws: find a yaw whose
        // computed gap is the limit itself.
        let yaw = (-64..=64)
            .map(|offset: i32| {
                f32::from_bits((-FACING_LIMIT).to_bits().wrapping_add_signed(offset))
            })
            .find(|&yaw| (0.0 - yaw + PI).rem_euclid(TAU) - PI == FACING_LIMIT)
            .expect("some yaw near -60 degrees gives a gap of exactly the limit");
        let pose = facing(yaw);

        let walk = steer(pose, pose.feet + Vec3::new(0.0, 0.0, 3.0));

        assert_eq!(
            walk.forward, 0.0,
            "exactly 60 degrees off still turns in place"
        );
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut grid = flat(20);
        let block = cell(15, 0, 0);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        step(&mut pawn, ME, pose, &mut marks, &grid);
        grid.mutator().remove(block);
        marks.block_removed(block.to_array());

        let action = step(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(pawn.job, Job::Idle));
        assert_eq!(marks.iter().count(), 0);
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let grid = flat(20);
        let block = cell(15, 0, 0);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        let mut released_after = None;

        for ticks in 1..=STALL_TICKS + 5 {
            step(&mut pawn, ME, pose, &mut marks, &grid);
            if matches!(pawn.job, Job::Idle) {
                released_after = Some(ticks);
                break;
            }
        }

        let ticks = released_after.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS - 1..=STALL_TICKS + 2).contains(&ticks),
            "gave up after {ticks} ticks"
        );
        assert!(marks.contains(block.to_array()), "the mark stays");
        assert_eq!(claimant(&marks, block), None, "and is free to take again");
    }

    #[test]
    fn a_pawn_that_keeps_closing_on_its_waypoint_is_not_stalled() {
        let grid = flat(24);
        let block = cell(20, 0, 0);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let mut pose = pose_in(cell(0, 1, 0));

        for _ in 0..3 * STALL_TICKS {
            let action = step(&mut pawn, ME, pose, &mut marks, &grid);
            if let JobAction::Walk { to } = action {
                pose = pose_on(pose.feet + (to - pose.feet).normalize() * 0.005);
            } else {
                assert!(
                    matches!(pawn.job, Job::Mine { .. }),
                    "a walking pawn keeps its job: {action:?}"
                );
            }
        }

        assert_eq!(mining(&pawn), Some(block));
        assert_eq!(claimant(&marks, block), Some(ME));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = flat(20);
        let block = cell(15, 0, 0);
        let mut marks = marks_at(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        step(&mut pawn, ME, pose, &mut marks, &grid);
        let waypoint = route_of(&pawn)[0];
        grid.mutator().place(waypoint, 1, None);

        let action = step(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert!(matches!(pawn.job, Job::Idle));
        assert!(marks.contains(block.to_array()), "the mark stays");
        assert_eq!(claimant(&marks, block), None);
    }

    #[test]
    fn a_pawn_tries_only_a_few_marks_a_tick() {
        let mut grid = flat(20);
        let reachable = cell(15, 0, 0);
        let mut floating = Vec::new();
        for x in 1..=4 {
            grid.mutator().place(cell(x, 10, 0), 1, None);
            floating.push(cell(x, 10, 0));
        }
        let pose = pose_in(cell(0, 1, 0));
        let mut all = floating.clone();
        all.push(reachable);
        let mut crowded = marks_at(&all);
        let mut spared = marks_at(&all[1..]);
        let (mut busy, mut fresh) = (Pawn::default(), Pawn::default());

        let after_four_misses = step(&mut busy, ME, pose, &mut crowded, &grid);
        let after_three_misses = step(&mut fresh, ME, pose, &mut spared, &grid);

        assert_eq!(ROUTE_ATTEMPTS_PER_TICK, 4);
        assert_eq!(after_four_misses, JobAction::Wait);
        assert!(matches!(busy.job, Job::Idle));
        assert_eq!(
            crowded.unclaimed().count(),
            all.len(),
            "nothing was claimed"
        );
        assert!(!matches!(after_three_misses, JobAction::Wait));
        assert_eq!(mining(&fresh), Some(reachable));
    }

    #[test]
    fn a_stand_cell_is_within_one_column_and_from_a_block_below_to_two_above() {
        let block = cell(10, 5, -3);

        let inside =
            |dx: i32, dy: i32, dz: i32| is_stand_cell(block, cell(10 + dx, 5 + dy, -3 + dz));

        assert!(inside(1, 0, 1) && inside(-1, 0, -1) && inside(0, 0, 0));
        assert!(inside(0, -1, 0), "a block below is the lowest");
        assert!(inside(0, 2, 0), "two above is the highest");
        assert!(!inside(0, -2, 0));
        assert!(!inside(0, 3, 0));
        assert!(!inside(2, 0, 0));
        assert!(!inside(-2, 0, 0));
        assert!(!inside(0, 0, 2));
        assert!(!inside(0, 0, -2));
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (-50..50_i32, -50..50_i32, -50..50_i32),
            offset in (-1..=1_i32, -1..=2_i32, -1..=1_i32),
        ) {
            let block = cell(block.0, block.1, block.2);
            let stand = cell(block.x + offset.0, block.y + offset.1, block.z + offset.2);
            prop_assert!(is_stand_cell(block, stand), "{:?} for {:?}", stand, block);

            let eye = Vec3::new(stand.x as f32 + 0.5, stand.y as f32 + EYE_HEIGHT, stand.z as f32 + 0.5);
            let farthest_face = Vec3::new(block.x as f32 + 0.5, block.y as f32 + 0.5, block.z as f32 + 0.5);

            prop_assert!(eye.distance(farthest_face) + 1.0 <= MINE_REACH);
        }
    }

    /// The signed shortest turn from `from` to `to`, in `-PI..=PI`.
    fn shortest_turn(from: f32, to: f32) -> f32 {
        (to - from + PI).rem_euclid(TAU) - PI
    }

    fn per_tick_limit() -> f32 {
        TURN_RATE / TICK_HZ as f32
    }

    /// A target `3` m from `pose` in direction `heading`, 0 being +Z.
    fn target_at(pose: Pose, heading: f32) -> Vec3 {
        pose.feet + Vec3::new(heading.sin(), 0.0, heading.cos()) * 3.0
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            yaw,
            ..pose_in(cell(0, 1, 0))
        }
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let limit = per_tick_limit();
        let pose = facing(0.0);

        let right = steer(pose, target_at(pose, PI / 2.0));
        let left = steer(pose, target_at(pose, -PI / 2.0));
        let nearly_there = steer(pose, target_at(pose, 0.03));
        let across_the_seam = steer(facing(6.1), target_at(facing(6.1), 0.1));

        assert!((right.yaw_delta - limit).abs() < 1e-5, "{right:?}");
        assert!((left.yaw_delta + limit).abs() < 1e-5, "{left:?}");
        assert!(
            (nearly_there.yaw_delta - 0.03).abs() < 1e-4,
            "a small angle is closed exactly, not overshot: {nearly_there:?}"
        );
        assert!(
            (across_the_seam.yaw_delta - limit).abs() < 1e-5,
            "6.1 rad to 0.1 rad is a short turn up through TAU: {across_the_seam:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let pose = facing(0.0);
        let at = |degrees: f32| steer(pose, target_at(pose, degrees.to_radians())).forward;

        for degrees in [0.0, 30.0, -30.0, 55.0, -55.0] {
            assert_eq!(at(degrees), 1.0, "{degrees} degrees off");
        }
        for degrees in [65.0, -65.0, 90.0, 135.0, 180.0] {
            assert_eq!(at(degrees), 0.0, "{degrees} degrees off turns in place");
        }
    }

    proptest! {
        #[test]
        fn steer_closes_the_gap_by_at_most_the_turn_rate(
            yaw in -7.0..7.0_f32,
            heading in -PI..PI,
        ) {
            let pose = facing(yaw);
            let gap = shortest_turn(yaw, heading);

            let walk = steer(pose, target_at(pose, heading));

            prop_assert!(walk.yaw_delta.abs() <= per_tick_limit() + 1e-5);
            prop_assert!((walk.yaw_delta - gap.clamp(-per_tick_limit(), per_tick_limit())).abs() < 1e-4);
            prop_assert!((0.0..=1.0).contains(&walk.forward));
        }
    }
}
