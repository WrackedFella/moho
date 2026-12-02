//! What a pawn does on its own: take a marked block, walk to it, dig it.
//!
//! Runs inside the tick from sim state alone, and answers with plain actions; the caller applies
//! them through the pawn's own physics step and mining action, the ones a possessed pawn uses.

use std::f32::consts::{PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing;
use crate::selection::PAWN_HALF_EXTENTS;

/// A pawn walks only once its target is within this angle of dead ahead: 60 degrees.
const WALK_CONE: f32 = PI / 3.0;

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint after which a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = TAU;

/// The marks one idle pawn tries to route to in a tick; the rest wait for the next.
const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// How much closer to a waypoint counts as progress, in metres.
const PROGRESS_STEP: f32 = 0.01;

/// A target within this many metres has no heading worth turning to.
const HEADING_DEADZONE: f32 = 1e-4;

/// Counts the ticks a walk has gone without getting closer to its waypoint.
#[derive(Clone, Debug)]
pub struct StallGuard {
    ticks: u32,
    closest: f32,
}

impl Default for StallGuard {
    fn default() -> Self {
        Self {
            ticks: 0,
            closest: f32::INFINITY,
        }
    }
}

impl StallGuard {
    /// Records the distance left to the waypoint; `true` once more than `STALL_TICKS` ticks
    /// have passed without it getting shorter.
    fn stalled(&mut self, distance: f32) -> bool {
        if distance < self.closest - PROGRESS_STEP {
            self.closest = distance;
            self.ticks = 0;
        } else {
            self.ticks += 1;
        }
        self.ticks > STALL_TICKS
    }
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
    let offset = cell - block;
    offset.x.abs() <= 1 && offset.z.abs() <= 1 && (-1..=2).contains(&offset.y)
}

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// The faces of `block` with air beyond them.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    FACES
        .into_iter()
        .filter(move |&face| !grid.is_solid_at(block + face))
}

fn has_exposed_face(grid: &VoxelGrid, block: BlockPos) -> bool {
    exposed_faces(grid, block).next().is_some()
}

/// The centre of the exposed face of `block` nearest `eye`.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    exposed_faces(grid, block)
        .map(|face| centre + face.as_vec3() * 0.5)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    (a - b).with_y(0.0).length()
}

fn cell_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

/// Takes the nearest unclaimed mark that has an exposed face and a route to a stand cell.
fn take_a_mark(id: PawnId, pawn: &mut Pawn, pose: &Pose, marks: &mut MineMarks, grid: &VoxelGrid) {
    let feet = routing::feet_cell(pose.feet());
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|&block| grid.is_solid_at(block) && has_exposed_face(grid, block))
        .collect();
    // Stable, so equally near marks stay in key order.
    candidates.sort_by_key(|&block| (block - feet).length_squared());
    for block in candidates.into_iter().take(ROUTE_ATTEMPTS_PER_TICK) {
        let Some(route) = routing::route(
            grid,
            feet,
            |cell| is_stand_cell(block, cell),
            block,
            routing::ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if marks.claim(block.to_array(), id) {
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
    if matches!(pawn.job, Job::Idle) {
        take_a_mark(id, pawn, pose, marks, grid);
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

    // A mark that is gone, or was cancelled and made again, or now belongs to another pawn,
    // is no longer ours: drop the job without touching a claim that is not ours.
    if marks.holder(mark.to_array()) != Some(id) {
        return JobAction::Wait;
    }
    let feet = pose.feet();
    if let Some(&waypoint) = route.get(next)
        && horizontal_distance(feet, cell_centre(waypoint)) <= ARRIVE_RADIUS
    {
        next += 1;
        stall = StallGuard::default();
    }

    let action = match route.get(next) {
        Some(&waypoint) => {
            let to = cell_centre(waypoint);
            (routing::standable(grid, waypoint) && !stall.stalled(horizontal_distance(feet, to)))
                .then_some(JobAction::Walk { to })
        }
        None => nearest_exposed_face(grid, mark, pose.center)
            .map(|aim| JobAction::Dig { block: mark, aim }),
    };
    if let Some(action) = action {
        pawn.job = Job::Mine {
            mark,
            route,
            next,
            stall,
        };
        action
    } else {
        marks.release(mark.to_array());
        JobAction::Wait
    }
}

/// The walk that gets a pawn at `pose` toward `to`: turn toward it at [`TURN_RATE`] and walk at
/// full speed once it is within 60 degrees of dead ahead, otherwise turn in place.
pub fn steer(pose: &Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.center.x, to.z - pose.center.z);
    if dx.hypot(dz) < HEADING_DEADZONE {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let off = (dx.atan2(dz) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let per_tick = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: off.clamp(-per_tick, per_tick),
        forward: if off.abs() < WALK_CONE { 1.0 } else { 0.0 },
    }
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

    #[test]
    fn a_step_closer_counts_as_progress_only_beyond_the_progress_step() {
        let mut guard = StallGuard::default();
        guard.stalled(1.0);

        guard.stalled(1.0 - PROGRESS_STEP);
        let (ticks_at_the_step, closest_at_the_step) = (guard.ticks, guard.closest);
        guard.stalled(1.0 - 2.0 * PROGRESS_STEP);

        assert_eq!(
            ticks_at_the_step, 1,
            "a gain of exactly the step is not progress"
        );
        assert_eq!(closest_at_the_step, 1.0);
        assert_eq!(guard.ticks, 0, "a bigger gain is");
        assert_eq!(guard.closest, 1.0 - 2.0 * PROGRESS_STEP);
    }

    #[test]
    fn the_feet_are_the_capsule_half_height_below_the_centre() {
        let pose = Pose {
            center: Vec3::new(1.0, 5.0, -2.0),
            yaw: 0.3,
        };

        let feet = pose.feet();

        assert!(feet.distance(Vec3::new(1.0, 5.0 - PAWN_HALF_EXTENTS.y, -2.0)) < 1e-6);
    }

    #[test]
    fn a_walk_aims_at_the_centre_of_the_waypoint_cell() {
        let grid = ground();
        for (mark, waypoint) in [
            (cell(8, 0, 0), cell(1, 1, 0)),
            (cell(-6, 0, 0), cell(-1, 1, 0)),
        ] {
            let mut marks = marked(&[mark]);
            let mut pawn = Pawn::default();

            let action = step(ID, &mut pawn, &pose_in(cell(0, 1, 0)), &mut marks, &grid);

            let JobAction::Walk { to } = action else {
                panic!("not a walk: {action:?}");
            };
            let centre = Vec3::new(
                waypoint.x as f32 + 0.5,
                waypoint.y as f32,
                waypoint.z as f32 + 0.5,
            );
            assert!(
                to.distance(centre) < 1e-6,
                "{to:?} is not the centre {centre:?}"
            );
        }
    }

    fn pawn_at(x: f32, z: f32, yaw: f32) -> Pose {
        Pose {
            center: Vec3::new(x, 2.2, z),
            yaw,
        }
    }

    #[test]
    fn steer_reads_the_target_relative_to_where_the_pawn_stands() {
        let pose = pawn_at(3.0, 4.0, 0.0);

        let straight_ahead = steer(&pose, Vec3::new(3.0, 1.0, 9.0));
        let due_east = steer(&pose, Vec3::new(8.0, 1.0, 4.0));

        assert!(straight_ahead.yaw_delta.abs() < 1e-5, "{straight_ahead:?}");
        assert_eq!(straight_ahead.forward, 1.0);
        assert!(
            (due_east.yaw_delta - TICK_TURN).abs() < 1e-5,
            "{due_east:?}"
        );
        assert_eq!(
            due_east.forward, 0.0,
            "a quarter turn off is turned to, not walked to"
        );
    }

    #[test]
    fn steer_takes_the_yaw_off_the_heading_not_onto_it() {
        let pose = pawn_at(0.0, 0.0, 0.5);

        let to_the_left = steer(&pose, Vec3::new(0.0, 1.0, 5.0));
        let ahead = steer(
            &pose,
            Vec3::new(0.5_f32.sin() * 5.0, 1.0, 0.5_f32.cos() * 5.0),
        );

        assert!(
            (to_the_left.yaw_delta + TICK_TURN).abs() < 1e-5,
            "{to_the_left:?}"
        );
        assert_eq!(to_the_left.forward, 1.0, "half a radian is inside the cone");
        assert!(ahead.yaw_delta.abs() < 1e-5, "{ahead:?}");
    }

    #[test]
    fn steer_ignores_a_target_inside_the_deadzone_and_not_one_on_its_edge() {
        let pose = pawn_at(0.0, 0.0, 0.0);
        let inside = steer(&pose, Vec3::new(0.0, 1.0, HEADING_DEADZONE / 2.0));
        let on_the_edge = steer(
            &facing(std::f32::consts::FRAC_PI_2),
            Vec3::new(HEADING_DEADZONE, 1.0, 0.0),
        );

        assert_eq!(
            inside,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            }
        );
        assert_eq!(
            on_the_edge.forward, 1.0,
            "a target at the deadzone's edge has a heading"
        );
    }

    #[test]
    fn a_target_exactly_on_the_walk_cone_edge_is_turned_to_not_walked_to() {
        let pose = facing(0.0);
        let near_the_edge = (PI / 3.0).tan().to_bits();
        let mut on_the_edge = 0;

        for bits in near_the_edge - 300..=near_the_edge + 300 {
            let to = Vec3::new(f32::from_bits(bits), 1.0, 1.0);
            let off = (to.x.atan2(to.z) - pose.yaw + PI).rem_euclid(TAU) - PI;
            if off.abs() == WALK_CONE {
                on_the_edge += 1;
                assert_eq!(steer(&pose, to).forward, 0.0, "target at {to:?}");
            }
        }

        assert!(on_the_edge > 0, "no target landed exactly on the edge");
    }

    const OTHER: PawnId = PawnId(1);

    #[test]
    fn a_mark_cancelled_and_marked_again_is_not_the_pawns_any_more() {
        let grid = ground();
        let block = cell(8, 0, 0);
        // Walking, and already standing at the stand cell, ready to dig.
        for start in [cell(0, 1, 0), cell(7, 1, 0)] {
            let mut marks = marked(&[block]);
            let mut pawn = Pawn::default();
            let mut other = Pawn::default();
            let pose = pose_in(start);
            step(ID, &mut pawn, &pose, &mut marks, &grid);
            step(ID, &mut pawn, &pose, &mut marks, &grid);

            marks.toggle(block.to_array());
            marks.toggle(block.to_array());
            let action = step(ID, &mut pawn, &pose, &mut marks, &grid);

            assert_eq!(action, JobAction::Wait, "from {start}");
            assert!(is_idle(&pawn), "from {start}");
            assert_eq!(claimed_by(&marks, block), None, "from {start}");
            step(OTHER, &mut other, &pose, &mut marks, &grid);
            assert_eq!(claimed_by(&marks, block), Some(OTHER), "from {start}");
            assert!(matches!(other.job, Job::Mine { mark, .. } if mark == block));
        }
    }

    #[test]
    fn a_mark_claimed_by_another_pawn_is_not_dug_or_released_by_the_old_holder() {
        let grid = ground();
        let block = cell(8, 0, 0);
        let mut marks = marked(&[block]);
        let mut pawn = Pawn::default();
        let pose = pose_in(cell(0, 1, 0));
        step(ID, &mut pawn, &pose, &mut marks, &grid);
        marks.release(block.to_array());
        marks.claim(block.to_array(), OTHER);

        let action = step(ID, &mut pawn, &pose, &mut marks, &grid);
        let again = step(ID, &mut pawn, &pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(again, JobAction::Wait, "and does not take it either");
        assert!(is_idle(&pawn));
        assert_eq!(
            claimed_by(&marks, block),
            Some(OTHER),
            "their claim is untouched"
        );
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
