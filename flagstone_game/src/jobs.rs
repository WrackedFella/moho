//! A pawn's own work: claim a marked block, walk to it, dig it. The job loop reads sim state
//! and answers with one action per tick; the caller applies it through the same character
//! step and mining action a possessed pawn uses.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};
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
    /// The capsule centre, which is the eye.
    pub center: Vec3,
    /// Facing in radians.
    pub yaw: f32,
}

impl Pose {
    /// Where the pawn's feet are.
    pub fn feet(&self) -> Vec3 {
        self.center - Vec3::Y * PAWN_HALF_EXTENTS.y
    }
}

/// Detects a walk that is going nowhere: it reports a stall once the pawn has gone
/// [`STALL_TICKS`] ticks without getting closer to its waypoint. A fresh guard starts over.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StallGuard {
    ticks: u32,
    closest: Option<f32>,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    /// Nothing claimed; the pawn looks for a mark to take.
    #[default]
    Idle,
    /// Walking the route to a stand cell beside the marked block, then digging it. The pawn
    /// holds the claim on `mark` for as long as the job lasts.
    Mine {
        /// The marked block.
        mark: BlockPos,
        /// The cells to walk through, ending at the stand cell.
        route: Vec<BlockPos>,
        /// Index in `route` of the waypoint being walked to.
        next: usize,
        /// Watches the walk to the current waypoint.
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    /// Stay put: nothing to do, or the job just ended.
    Wait,
    /// Walk toward `to`, the centre of the current waypoint cell at foot level.
    Walk { to: Vec3 },
    /// Dig `block` by aiming from the eye at `aim`.
    Dig { block: BlockPos, aim: Vec3 },
}

/// One tick of walking: radians to turn and how much of full speed to walk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw this tick, at most [`TURN_RATE`] per second.
    pub yaw_delta: f32,
    /// Share of walking speed, `0.0` or `1.0`.
    pub forward: f32,
}

/// The six directions to a block's neighbours.
const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// Runs one tick of `pawn`'s job.
///
/// An idle pawn claims the nearest reachable unclaimed mark for `id`, equips its tool and
/// starts walking. A pawn on a job walks its route and digs from the stand cell; it gives the
/// mark up (the mark stays) when the way is blocked or the walk stalls, and drops the job
/// when the mark is gone.
pub fn step(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    match std::mem::take(&mut pawn.job) {
        Job::Idle => {
            start_job(pawn, id, pose, marks, grid);
            JobAction::Wait
        }
        mining @ Job::Mine { .. } => step_mine(pawn, id, pose, marks, grid, mining),
    }
}

/// Claims the nearest reachable unclaimed mark, if any, and starts the job on it.
fn start_job(pawn: &mut Pawn, id: PawnId, pose: Pose, marks: &mut MineMarks, grid: &VoxelGrid) {
    let here = feet_cell(pose.feet());
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|&block| exposed_faces(grid, block).next().is_some())
        .collect();
    candidates.sort_by_key(|&block| (block - here).as_i64vec3().length_squared());
    for block in candidates.into_iter().take(MAX_ROUTE_ATTEMPTS) {
        // Never the cell above the block: digging it would remove the pawn's own footing.
        let is_stand_cell = |cell: BlockPos| {
            cell != block + BlockPos::Y
                && (cell.x - block.x).abs() <= 1
                && (cell.z - block.z).abs() <= 1
                && (block.y - 1..=block.y + 2).contains(&cell.y)
                && standable(grid, cell)
        };
        let Some(route) = route(grid, here, is_stand_cell, block, ROUTE_NODE_BUDGET) else {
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

/// One tick of a mining job, which `pawn.job` has been taken out for: it is put back only
/// when the pawn is still walking.
fn step_mine(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
    job: Job,
) -> JobAction {
    let Job::Mine {
        mark,
        route,
        mut next,
        mut stall,
    } = job
    else {
        return JobAction::Wait;
    };
    // A mark that is gone, or now held by nobody or by another pawn (cancelled and marked
    // again, say), is not this pawn's any more; its claim is not this pawn's to release.
    if marks.claimed_by(mark.to_array()) != Some(id) {
        return JobAction::Wait;
    }
    let give_up = |marks: &mut MineMarks| {
        marks.release(mark.to_array());
        JobAction::Wait
    };
    let feet = pose.feet();
    while let Some(&waypoint) = route.get(next) {
        if !standable(grid, waypoint) {
            return give_up(marks);
        }
        let target = Vec3::new(
            waypoint.x as f32 + 0.5,
            waypoint.y as f32,
            waypoint.z as f32 + 0.5,
        );
        let distance = Vec3::new(target.x - feet.x, 0.0, target.z - feet.z).length();
        if distance <= ARRIVE_RADIUS {
            next += 1;
            stall = StallGuard::default();
            continue;
        }
        if stall.stalled(distance) {
            return give_up(marks);
        }
        pawn.job = Job::Mine {
            mark,
            route,
            next,
            stall,
        };
        return JobAction::Walk { to: target };
    }
    // Digging ends the job either way; the mark stays until the block is gone.
    marks.release(mark.to_array());
    nearest_face_centre(grid, mark, pose.center)
        .map_or(JobAction::Wait, |aim| JobAction::Dig { block: mark, aim })
}

/// The centres of `block`'s faces that open onto air.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = Vec3> + '_ {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    FACES
        .into_iter()
        .filter(move |&dir| !grid.is_solid_at(block + dir))
        .map(move |dir| centre + dir.as_vec3() * 0.5)
}

/// The centre of the exposed face of `block` nearest `eye`.
fn nearest_face_centre(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    exposed_faces(grid, block)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

impl StallGuard {
    /// Records this tick's distance to the waypoint; `true` once it has gone `STALL_TICKS`
    /// ticks without getting closer.
    fn stalled(&mut self, distance: f32) -> bool {
        if self
            .closest
            .is_none_or(|closest| distance < closest - PROGRESS)
        {
            self.closest = Some(distance);
            self.ticks = 0;
        } else {
            self.ticks += 1;
        }
        self.ticks >= STALL_TICKS
    }
}

/// Closer than this, in metres, is not progress.
const PROGRESS: f32 = 1e-3;

/// How to turn and walk this tick to get from `pose` toward `to`.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.center.x, to.z - pose.center.z);
    if dx.hypot(dz) < 1e-4 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let error = (dx.atan2(dz) - pose.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    let most = TURN_RATE / crate::TICK_HZ as f32;
    WalkStep {
        yaw_delta: error.clamp(-most, most),
        forward: if error.abs() <= WALK_CONE { 1.0 } else { 0.0 },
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
                put(&mut grid, cell(x, GROUND - 2, z));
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
    fn a_pawn_standing_on_the_marked_block_walks_off_it_before_digging() {
        let grid = ground(12, 12);
        let block = cell(6, GROUND, 6);
        let on_top = block + BlockPos::Y;
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();
        let start = standing(on_top);

        step(&mut pawn, ID, start, &mut marks, &grid);

        let Job::Mine { route, .. } = &pawn.job else {
            panic!("the pawn took the job: {:?}", pawn.job);
        };
        assert!(!route.is_empty(), "it must walk off its footing");
        assert_ne!(route.last(), Some(&on_top));
        let (_, dug) = drive(&mut pawn, &mut marks, &grid, start, 200);
        let (dug_block, _, at) = dug.expect("the pawn digs");
        assert_eq!(dug_block, block);
        assert_ne!(feet_cell(at.feet()), on_top, "dug from its own footing");
    }

    #[test]
    fn a_mark_only_reachable_down_a_two_block_drop_is_not_claimed() {
        let mut grid = ground(12, 8);
        for x in 0..6 {
            for z in 0..8 {
                put(&mut grid, cell(x, GROUND + 1, z));
                put(&mut grid, cell(x, GROUND + 2, z));
            }
        }
        let block = cell(8, FEET, 3);
        put(&mut grid, block);
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();

        let action = step(
            &mut pawn,
            ID,
            standing(cell(3, FEET + 2, 3)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, block), None);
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
    fn a_mark_cancelled_and_marked_again_is_claimed_afresh() {
        let (grid, mut marks, mut pawn, block, pose) = walking_pawn();
        marks.toggle(block.to_array());
        marks.toggle(block.to_array());
        assert_eq!(claimed_by(&marks, block), None, "setup: a fresh mark");

        let action = step(&mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait, "the old job is over");
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, block), None);
        step(&mut pawn, ID, pose, &mut marks, &grid);
        assert_eq!(
            claimed_by(&marks, block),
            Some(ID),
            "claimed again next tick"
        );
        assert!(matches!(&pawn.job, Job::Mine { mark, .. } if *mark == block));
    }

    #[test]
    fn a_mark_claimed_by_another_pawn_ends_this_pawns_job_and_keeps_that_claim() {
        let (grid, mut marks, mut pawn, block, pose) = walking_pawn();
        let other = PawnId(1);
        marks.release(block.to_array());
        assert!(marks.claim(block.to_array(), other), "setup: taken over");

        let action = step(&mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(pawn.job, Job::Idle);
        assert_eq!(claimed_by(&marks, block), Some(other));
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

    fn facing_at(center: Vec3, yaw: f32) -> Pose {
        Pose { center, yaw }
    }

    #[test]
    fn the_feet_are_a_half_height_below_the_eye() {
        let pose = facing_at(Vec3::new(1.0, 5.15, -3.0), 0.0);

        let feet = pose.feet();

        assert!(
            feet.distance(Vec3::new(1.0, 5.15 - 1.15, -3.0)) < 1e-5,
            "{feet}"
        );
    }

    #[test]
    fn steer_aims_from_where_the_pawn_stands_not_from_the_origin() {
        let centre = Vec3::new(10.0, 1.15, -4.0);
        let cases = [
            (0.0, 0.5_f32, 0.5_f32),
            (0.0, -0.8, -PER_TICK_TURN),
            (1.0, 1.0 + 0.03, 0.03),
            (-2.0, -2.0 - 0.7, -PER_TICK_TURN),
        ];
        for (yaw, wanted, expected) in cases {
            let target = centre + heading(wanted, 6.0);

            let walk = steer(facing_at(centre, yaw), target);

            let clamped = expected.clamp(-PER_TICK_TURN, PER_TICK_TURN);
            assert!(
                (walk.yaw_delta - clamped).abs() < 1e-4,
                "yaw {yaw} toward {wanted}: {walk:?}, wanted {clamped}"
            );
        }
    }

    #[test]
    fn steer_wraps_the_error_the_short_way_in_both_directions() {
        let centre = Vec3::new(-7.0, 1.15, 5.0);
        let from_west = steer(facing_at(centre, -3.0), centre + heading(3.0, 4.0));
        let from_east = steer(facing_at(centre, 3.0), centre + heading(-3.0, 4.0));
        let small_wrap = steer(facing_at(centre, 3.1), centre + heading(-3.1, 4.0));

        assert!(
            (from_west.yaw_delta + PER_TICK_TURN).abs() < 1e-5,
            "{from_west:?}"
        );
        assert!(
            (from_east.yaw_delta - PER_TICK_TURN).abs() < 1e-5,
            "{from_east:?}"
        );
        let across = std::f32::consts::TAU - 6.2;
        assert!(
            (small_wrap.yaw_delta - across).abs() < 1e-4,
            "{small_wrap:?} should turn {across}"
        );
    }

    #[test]
    fn steer_does_nothing_at_the_target_and_turns_just_beyond_it() {
        let centre = Vec3::new(0.0, 1.15, 0.0);
        let here = steer(facing_at(centre, 1.0), Vec3::new(0.0, 9.0, 0.0));
        let beside = steer(facing_at(centre, 0.0), Vec3::new(1e-4, 0.0, 0.0));

        assert_eq!(
            here,
            WalkStep {
                yaw_delta: 0.0,
                forward: 0.0
            }
        );
        assert!(
            (beside.yaw_delta - PER_TICK_TURN).abs() < 1e-5,
            "{beside:?}"
        );
    }

    #[test]
    fn steer_walks_up_to_the_cone_edge_and_not_past_it() {
        let centre = Vec3::new(3.0, 1.15, 3.0);
        for sign in [1.0_f32, -1.0] {
            let inside = steer(
                facing_at(centre, 0.0),
                centre + heading(sign * (WALK_CONE - 1e-3), 5.0),
            );
            let outside = steer(
                facing_at(centre, 0.0),
                centre + heading(sign * (WALK_CONE + 1e-3), 5.0),
            );

            assert_eq!(inside.forward, 1.0, "{inside:?}");
            assert_eq!(outside.forward, 0.0, "{outside:?}");
        }
    }

    #[test]
    fn a_stall_counts_from_the_last_real_progress() {
        let mut guard = StallGuard::default();
        assert!(!guard.stalled(1.0));
        for _ in 0..STALL_TICKS - 20 {
            assert!(!guard.stalled(1.0));
        }

        assert!(
            !guard.stalled(0.99),
            "a clear step closer starts the count over"
        );

        for tick in 1..STALL_TICKS {
            assert!(!guard.stalled(0.99), "tick {tick} after the progress");
        }
        assert!(guard.stalled(0.99), "STALL_TICKS ticks without progress");
    }

    #[test]
    fn closing_in_by_no_more_than_the_progress_threshold_is_not_progress() {
        let mut guard = StallGuard::default();
        guard.stalled(1.0);
        for _ in 0..STALL_TICKS - 20 {
            guard.stalled(1.0);
        }

        let creeping = [1.0 - 5e-4, 1.0 - PROGRESS, 1.0];
        for distance in creeping {
            assert!(!guard.stalled(distance));
        }

        for _ in 0..STALL_TICKS - (STALL_TICKS - 20) - 3 - 1 {
            assert!(!guard.stalled(1.0));
        }
        assert!(guard.stalled(1.0), "the creep did not reset the count");
    }

    #[test]
    fn the_waypoint_index_advances_across_several_waypoints() {
        let grid = ground(12, 6);
        let block = cell(8, FEET, 2);
        let mut marks = marks_on(&[block]);
        assert!(marks.claim(block.to_array(), ID), "setup: the claim");
        let route: Vec<_> = (2..=6).map(|x| cell(x, FEET, 2)).collect();
        let mut pawn = Pawn {
            job: Job::Mine {
                mark: block,
                route,
                next: 2,
                stall: StallGuard::default(),
            },
            ..Pawn::default()
        };

        let action = step(&mut pawn, ID, standing(cell(4, FEET, 2)), &mut marks, &grid);

        assert_eq!(
            action,
            JobAction::Walk {
                to: centre_of(cell(5, FEET, 2))
            }
        );
        assert!(
            matches!(&pawn.job, Job::Mine { next: 3, .. }),
            "arrived at waypoint 2: {:?}",
            pawn.job
        );
    }

    #[test]
    fn a_cell_well_above_the_block_is_not_a_stand_cell() {
        let mut grid = ground(12, 12);
        for y in FEET..=FEET + 2 {
            put(&mut grid, cell(7, y, 6));
        }
        let block = cell(6, FEET, 6);
        put(&mut grid, block);
        let mut marks = marks_on(&[block]);
        let mut pawn = Pawn::default();

        let action = step(
            &mut pawn,
            ID,
            standing(cell(7, FEET + 3, 6)),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(
            pawn.job,
            Job::Idle,
            "a pillar top three above the ground is out of reach"
        );
        assert_eq!(claimed_by(&marks, block), None);
    }
}
