//! What an idle pawn does on its own: take a marked block, walk to it over the ground, dig it.
//!
//! The functions here decide; the caller applies the decision through the pawn's own actions
//! (the character controller for a [`WalkStep`], [`Pawn::dig`](crate::pawn::Pawn::dig) for a
//! dig), so an AI pawn and a possessed one act the same way.

use std::f32::consts::{PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{MINE_REACH, Pawn, PawnId, TOOL_SLOT};
use crate::raycast::raycast_surface;
use crate::routing::{self, ROUTE_NODE_BUDGET, feet_cell};
use crate::selection::PAWN_HALF_EXTENTS;

/// The walk turns this far at most from a bearing and still counts as facing it: 60 degrees.
const FACING_LIMIT: f32 = PI / 3.0;

/// How much closer to its waypoint a walk must get to count as progress, in metres.
const PROGRESS_EPSILON: f32 = 0.01;

/// How close, horizontally, the feet must come to a waypoint centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint before a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one turn per second.
pub const TURN_RATE: f32 = TAU;

/// Marks an idle pawn may try to route to in one tick.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Height of the pawn's eye above its feet: the centre of its capsule, where the first-person
/// eye is.
pub const EYE_HEIGHT: f32 = PAWN_HALF_EXTENTS.y;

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
    job: &mut Job,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    match std::mem::take(job) {
        Job::Idle => search(job, 0, pawn, id, pose, marks, grid),
        Job::Searching { resume } => search(job, resume, pawn, id, pose, marks, grid),
        Job::Mine {
            mark,
            route,
            next,
            stall,
        } => walk_to_dig(
            job,
            Walking {
                mark,
                route,
                next,
                stall,
            },
            pose,
            marks,
            grid,
        ),
    }
}

/// The turn and walk that bring a pawn at `pose` toward the world point `to`.
///
/// Only the bearing on the ground matters: the turn is the shortest way round to it, at most
/// [`TURN_RATE`] per tick, and the pawn walks at full speed once it is within 60 degrees of it.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let (dx, dz) = (to.x - pose.feet.x, to.z - pose.feet.z);
    if dx.hypot(dz) < 1e-4 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let turn = (dx.atan2(dz) - pose.yaw + PI).rem_euclid(TAU) - PI;
    let most = TURN_RATE / TICK_HZ as f32;
    WalkStep {
        yaw_delta: turn.clamp(-most, most),
        forward: if turn.abs() <= FACING_LIMIT { 1.0 } else { 0.0 },
    }
}

/// The state of a [`Job::Mine`] while it is being advanced.
struct Walking {
    mark: BlockPos,
    route: Vec<BlockPos>,
    next: usize,
    stall: StallGuard,
}

const FACES: [BlockPos; 6] = [
    BlockPos::X,
    BlockPos::NEG_X,
    BlockPos::Y,
    BlockPos::NEG_Y,
    BlockPos::Z,
    BlockPos::NEG_Z,
];

/// The centres of the faces of `block` that border air.
fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = Vec3> + '_ {
    FACES
        .into_iter()
        .filter(move |&face| !grid.is_solid_at(block + face))
        .map(move |face| block.as_vec3() + Vec3::splat(0.5) + face.as_vec3() * 0.5)
}

/// A cell a pawn digs `block` from: within one column of it and with its feet between one below
/// and two above it, so the dig is always inside the mining reach. Never the cell on top of the
/// block: digging it would take the pawn's own floor.
fn is_stand_cell(cell: BlockPos, block: BlockPos) -> bool {
    cell != block + BlockPos::Y
        && (cell.x - block.x).abs() <= 1
        && (cell.z - block.z).abs() <= 1
        && (-1..=2).contains(&(cell.y - block.y))
}

/// The point a pawn with its eye at `eye` aims at to dig `block`: the centre of the exposed face
/// nearest the eye. `None` when no face is exposed.
fn dig_aim(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    exposed_faces(grid, block)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

/// Whether a pawn standing in `cell` digs `block` itself: the ray [`Pawn::dig`] casts toward
/// [`dig_aim`] first hits `block`, not a floor or a wall in front of it.
fn digs_the_block_from(grid: &VoxelGrid, cell: BlockPos, block: BlockPos) -> bool {
    let eye = Pose {
        feet: waypoint_centre(cell),
        yaw: 0.0,
    }
    .eye();
    dig_aim(grid, block, eye)
        .and_then(|aim| raycast_surface(grid, eye, aim - eye, MINE_REACH))
        .is_some_and(|hit| hit.block_pos == block)
}

fn waypoint_centre(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn ground_distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// Drops the claim on `mark` and goes idle; the mark stays for any pawn to take.
fn give_up(job: &mut Job, marks: &mut MineMarks, mark: BlockPos) -> JobAction {
    marks.release(mark.to_array());
    *job = Job::Idle;
    JobAction::Wait
}

/// Takes the nearest reachable unclaimed mark, trying at most [`ROUTE_ATTEMPTS_PER_TICK`] marks
/// from the `resume`th candidate on.
fn search(
    job: &mut Job,
    resume: usize,
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    let feet = feet_cell(pose.feet);
    let mut candidates: Vec<BlockPos> = marks
        .unclaimed()
        .map(BlockPos::from_array)
        .filter(|&block| grid.is_solid_at(block) && exposed_faces(grid, block).next().is_some())
        .collect();
    candidates.sort_by_key(|&block| (block - feet).length_squared());
    let first = if resume < candidates.len() { resume } else { 0 };
    for (index, &block) in candidates.iter().enumerate().skip(first) {
        if index - first >= ROUTE_ATTEMPTS_PER_TICK {
            *job = Job::Searching { resume: index };
            return JobAction::Wait;
        }
        let Some(route) = routing::route(
            grid,
            feet,
            |cell| is_stand_cell(cell, block) && digs_the_block_from(grid, cell, block),
            block,
            ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if !marks.claim(block.to_array(), id) {
            continue;
        }
        pawn.select_slot(TOOL_SLOT);
        let walking = Walking {
            mark: block,
            route,
            next: 0,
            stall: StallGuard::default(),
        };
        return walk_to_dig(job, walking, pose, marks, grid);
    }
    *job = Job::Idle;
    JobAction::Wait
}

/// Advances a claimed walk: on to the next waypoint once the feet are at this one, the dig once
/// the last is reached, and out of the job when the mark is gone, a waypoint is blocked or the
/// walk makes no progress.
fn walk_to_dig(
    job: &mut Job,
    mut walking: Walking,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    let mark = walking.mark;
    if !marks.contains(mark.to_array()) || !grid.is_solid_at(mark) {
        return give_up(job, marks, mark);
    }
    if walking
        .route
        .get(walking.next)
        .is_some_and(|&cell| !routing::standable(grid, cell))
    {
        return give_up(job, marks, mark);
    }
    while let Some(&cell) = walking.route.get(walking.next)
        && ground_distance(pose.feet, waypoint_centre(cell)) <= ARRIVE_RADIUS
    {
        walking.next += 1;
        walking.stall = StallGuard::default();
    }
    let Some(&cell) = walking.route.get(walking.next) else {
        let eye = pose.eye();
        let Some(aim) = dig_aim(grid, mark, eye) else {
            return give_up(job, marks, mark);
        };
        *job = Job::Mine {
            mark,
            route: walking.route,
            next: walking.next,
            stall: walking.stall,
        };
        return JobAction::Dig { block: mark, aim };
    };
    let to = waypoint_centre(cell);
    let distance = ground_distance(pose.feet, to);
    if walking.stall.best <= 0.0 || distance < walking.stall.best - PROGRESS_EPSILON {
        walking.stall = StallGuard {
            best: distance,
            ticks: 0,
        };
    } else {
        walking.stall.ticks += 1;
    }
    if walking.stall.ticks >= STALL_TICKS {
        return give_up(job, marks, mark);
    }
    *job = Job::Mine {
        mark,
        route: walking.route,
        next: walking.next,
        stall: walking.stall,
    };
    JobAction::Walk { to }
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

    #[test]
    fn a_pawn_on_top_of_its_marked_block_steps_off_before_digging() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(6, 1, 2);
        marked_ore(&mut grid, &mut marks, block);
        let on_top = block + BlockPos::Y;
        assert!(standable(&grid, on_top), "the block is a place to stand");
        let mut pawn = Pawn::default();

        let (at, walked, dug) = walk_and_dig(&mut pawn, &mut marks, &grid, standing_in(on_top));

        let stand = crate::routing::feet_cell(at.feet);
        assert_ne!(stand, on_top, "dug its own floor out from under it");
        assert!(!walked.is_empty(), "the pawn stepped off the block first");
        assert!(
            matches!(dug, JobAction::Dig { block: b, .. } if b == block),
            "{dug:?}"
        );
    }

    #[test]
    fn a_search_cursor_past_a_shrunken_list_starts_again_from_the_nearest() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        grid.mutator().fill_region(cell(8, 1, 0), cell(8, 2, 15), 1);
        let walled_off = cell(10, 1, 2);
        let reachable = cell(2, 1, 12);
        marked_ore(&mut grid, &mut marks, walled_off);
        marked_ore(&mut grid, &mut marks, reachable);
        let mut pawn = Pawn {
            job: Job::Searching { resume: 3 },
            ..Pawn::default()
        };

        tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, reachable), Mark::ClaimedBy(ME));
        assert_eq!(claimed_by(&marks, walled_off), Mark::Free);
    }

    #[test]
    fn steer_turns_the_short_way_across_the_seam_under_the_turn_rate() {
        let cases = [
            ("positive side", 3.1, -3.1, 2.0 * PI - 6.2),
            ("negative side", -3.1, 3.1, -(2.0 * PI - 6.2)),
        ];

        for (name, yaw, bearing, expected) in cases {
            let (pose, to) = facing(yaw, bearing);

            let walk = steer(pose, to);

            assert!(
                expected.abs() < max_turn(),
                "{name}: the case is under the max"
            );
            assert!(
                (walk.yaw_delta - expected).abs() < 1e-3,
                "{name}: turned {} instead of {expected}",
                walk.yaw_delta
            );
            assert_eq!(walk.forward, 1.0, "{name}");
        }
    }

    #[test]
    fn the_eye_is_the_eye_height_above_the_feet() {
        let pose = Pose {
            feet: Vec3::new(1.0, 2.0, 3.0),
            yaw: 0.7,
        };

        assert_eq!(pose.eye(), Vec3::new(1.0, 2.0 + EYE_HEIGHT, 3.0));
    }

    #[test]
    fn steer_toward_its_own_feet_neither_turns_nor_walks() {
        let pose = Pose {
            feet: Vec3::new(4.0, 1.0, 4.0),
            yaw: 1.0,
        };

        for offset in [
            Vec3::ZERO,
            Vec3::new(1e-5, 0.0, 0.0),
            Vec3::new(0.0, 5.0, 1e-5),
        ] {
            let walk = steer(pose, pose.feet + offset);

            assert_eq!(
                walk,
                WalkStep {
                    yaw_delta: 0.0,
                    forward: 0.0
                },
                "{offset}"
            );
        }
    }

    #[test]
    fn stand_cells_are_one_column_around_and_from_one_below_to_two_above() {
        let block = cell(6, 3, 2);
        let cases = [
            ("beside, level", cell(5, 3, 2), true),
            ("one below", cell(5, 2, 2), true),
            ("two above", cell(7, 5, 3), true),
            ("two above, same column", cell(6, 5, 2), true),
            ("two below", cell(5, 1, 2), false),
            ("three above", cell(5, 6, 2), false),
            ("two columns away in x", cell(8, 3, 2), false),
            ("two columns away in z", cell(6, 3, 4), false),
            ("two columns the other way in x", cell(4, 3, 2), false),
            ("two columns the other way in z", cell(6, 3, 0), false),
            ("directly on top", cell(6, 4, 2), false),
        ];

        for (name, stand, expected) in cases {
            assert_eq!(is_stand_cell(stand, block), expected, "{name}");
        }
    }

    /// A two-high plateau over `x` in `8..12` and `z` in `4..12` on the ground, its lower block
    /// at `(8, 1, 8)` marked and exposed only to the west, and a pawn on top at `(9, 3, 8)`, whose
    /// nearest view of the mark's face is through the plateau's own top.
    fn cliff_with_the_pawn_on_top() -> (VoxelGrid, MineMarks, BlockPos, Pose) {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        grid.mutator()
            .fill_region(cell(8, 1, 4), cell(11, 2, 11), 1);
        let mark = cell(8, 1, 8);
        marks.toggle(mark.to_array());
        (grid, marks, mark, standing_in(cell(9, 3, 8)))
    }

    #[test]
    fn a_pawn_on_a_cliff_top_walks_down_to_dig_the_mark_at_its_foot() {
        let (mut grid, mut marks, mark, pose) = cliff_with_the_pawn_on_top();
        grid.mutator().place(cell(12, 1, 8), 1, None);
        let mut pawn = Pawn::default();

        let (at, _, action) = walk_and_dig(&mut pawn, &mut marks, &grid, pose);

        let JobAction::Dig { block, aim } = action else {
            unreachable!("walk_and_dig ends on a dig");
        };
        assert_eq!(block, mark);
        let first_hit = crate::raycast::raycast_surface(&grid, at.eye(), aim - at.eye(), 8.0);
        assert_eq!(
            first_hit.map(|hit| hit.block_pos),
            Some(mark),
            "the dig from {at:?} must hit the mark, not what is in front of it"
        );
        assert!(at.feet.y < 2.0, "the pawn dug from {at:?}, above the mark");
    }

    #[test]
    fn exposed_faces_are_the_centres_of_all_six_sides_of_a_lone_block() {
        let mut grid = VoxelGrid::new(16);
        let block = cell(3, 4, 5);
        grid.mutator().place(block, 1, None);

        let faces: Vec<Vec3> = exposed_faces(&grid, block).collect();

        assert_eq!(
            faces,
            vec![
                Vec3::new(4.0, 4.5, 5.5),
                Vec3::new(3.0, 4.5, 5.5),
                Vec3::new(3.5, 5.0, 5.5),
                Vec3::new(3.5, 4.0, 5.5),
                Vec3::new(3.5, 4.5, 6.0),
                Vec3::new(3.5, 4.5, 5.0),
            ]
        );
    }

    #[test]
    fn exposed_faces_leave_out_the_sides_that_border_a_solid_block() {
        let mut grid = VoxelGrid::new(16);
        let block = cell(3, 4, 5);
        for solid in [block, block + BlockPos::X, block + BlockPos::NEG_Y] {
            grid.mutator().place(solid, 1, None);
        }

        let faces: Vec<Vec3> = exposed_faces(&grid, block).collect();

        assert_eq!(
            faces,
            vec![
                Vec3::new(3.0, 4.5, 5.5),
                Vec3::new(3.5, 5.0, 5.5),
                Vec3::new(3.5, 4.5, 6.0),
                Vec3::new(3.5, 4.5, 5.0),
            ]
        );
    }

    #[test]
    fn a_stand_cell_whose_dig_ray_hits_the_floor_is_not_a_goal_but_one_at_the_foot_is() {
        let (grid, _, mark, _) = cliff_with_the_pawn_on_top();
        let on_top = cell(9, 3, 8);
        let at_the_foot = cell(7, 1, 8);

        assert!(is_stand_cell(on_top, mark));
        assert!(!digs_the_block_from(&grid, on_top, mark));
        assert!(is_stand_cell(at_the_foot, mark));
        assert!(digs_the_block_from(&grid, at_the_foot, mark));
    }

    #[test]
    fn a_pawn_with_a_clear_line_to_the_mark_still_walks_into_the_column_around_it() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let mark = cell(8, 1, 8);
        marked_ore(&mut grid, &mut marks, mark);
        let mut pawn = Pawn::default();
        let far = standing_in(cell(11, 1, 8));
        assert!(!is_stand_cell(feet_cell(far.feet), mark));
        assert!(digs_the_block_from(&grid, feet_cell(far.feet), mark));

        let (at, walked, _) = walk_and_dig(&mut pawn, &mut marks, &grid, far);

        assert!(!walked.is_empty(), "the pawn dug from where it stood");
        assert!((at.feet.x - 8.5).abs() <= 1.0, "dug from {at:?}");
        assert!((at.feet.z - 8.5).abs() <= 1.0, "dug from {at:?}");
    }

    #[test]
    fn marks_on_blocks_already_gone_do_not_use_up_the_attempts_of_a_tick() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        for x in 3..7 {
            marks.toggle(cell(x, 1, 3).to_array());
        }
        let real = cell(12, 1, 12);
        marked_ore(&mut grid, &mut marks, real);
        let mut pawn = Pawn::default();

        tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, real), Mark::ClaimedBy(ME));
    }

    #[test]
    fn a_mark_seen_only_through_the_pawns_floor_stays_unclaimed_when_there_is_no_way_down() {
        let (grid, mut marks, mark, pose) = cliff_with_the_pawn_on_top();
        let mut pawn = Pawn::default();

        let action = tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(*job_of(&pawn), Job::Idle);
        assert_eq!(claimed_by(&marks, mark), Mark::Free);
    }

    #[test]
    fn a_search_that_tried_four_marks_goes_on_with_the_fifth_on_the_next_tick() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        grid.mutator().fill_region(cell(8, 1, 0), cell(8, 2, 15), 1);
        for z in 2..6 {
            marked_ore(&mut grid, &mut marks, cell(9, 1, z));
        }
        let reachable = cell(2, 1, 14);
        marked_ore(&mut grid, &mut marks, reachable);
        let mut pawn = Pawn::default();
        let pose = standing_in(cell(2, 1, 2));

        tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(claimed_by(&marks, reachable), Mark::Free, "not on tick 1");
        assert_eq!(*job_of(&pawn), Job::Searching { resume: 4 });

        tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(
            claimed_by(&marks, reachable),
            Mark::ClaimedBy(ME),
            "on tick 2"
        );
    }

    #[test]
    fn four_unreachable_marks_are_all_tried_in_one_tick_and_then_the_search_ends() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        grid.mutator().fill_region(cell(8, 1, 0), cell(8, 2, 15), 1);
        for z in 2..6 {
            marked_ore(&mut grid, &mut marks, cell(9, 1, z));
        }
        let mut pawn = Pawn::default();

        let action = tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(action, JobAction::Wait);
        assert_eq!(*job_of(&pawn), Job::Idle, "nothing left to try");
    }

    #[test]
    fn a_search_cursor_at_the_end_of_the_list_starts_again_from_the_nearest() {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let near = cell(3, 1, 3);
        let far = cell(2, 1, 12);
        marked_ore(&mut grid, &mut marks, near);
        marked_ore(&mut grid, &mut marks, far);
        let mut pawn = Pawn {
            job: Job::Searching { resume: 2 },
            ..Pawn::default()
        };

        tick(&mut pawn, ME, standing_in(cell(2, 1, 2)), &mut marks, &grid);

        assert_eq!(claimed_by(&marks, near), Mark::ClaimedBy(ME));
    }

    /// A pawn already walking to a block, at the start of a long route, with `stall` as its
    /// progress record, and the pose that is `distance` from its waypoint.
    fn walking_with(stall: StallGuard, distance: f32) -> (Pawn, Pose, MineMarks, VoxelGrid) {
        let mut grid = ground();
        let mut marks = MineMarks::default();
        let block = cell(12, 1, 12);
        marked_ore(&mut grid, &mut marks, block);
        marks.claim(block.to_array(), ME);
        let waypoint = cell(5, 1, 2);
        let pawn = Pawn {
            job: Job::Mine {
                mark: block,
                route: vec![waypoint],
                next: 0,
                stall,
            },
            ..Pawn::default()
        };
        let mut pose = standing_in(waypoint);
        pose.feet.x -= distance;
        (pawn, pose, marks, grid)
    }

    fn stall_of(pawn: &Pawn) -> StallGuard {
        match job_of(pawn) {
            Job::Mine { stall, .. } => *stall,
            other => panic!("not walking: {other:?}"),
        }
    }

    #[test]
    fn the_first_walking_tick_records_the_distance_without_counting_a_stall() {
        let (mut pawn, pose, mut marks, grid) = walking_with(StallGuard::default(), 3.0);

        let action = tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        assert_eq!(
            stall_of(&pawn),
            StallGuard {
                best: 3.0,
                ticks: 0
            }
        );
    }

    #[test]
    fn progress_beyond_the_epsilon_resets_the_stall_count() {
        let record = StallGuard {
            best: 3.5,
            ticks: 50,
        };
        let (mut pawn, pose, mut marks, grid) = walking_with(record, 3.0);

        tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(
            stall_of(&pawn),
            StallGuard {
                best: 3.0,
                ticks: 0
            }
        );
    }

    #[test]
    fn progress_within_the_epsilon_counts_a_stall_tick() {
        let record = StallGuard {
            best: 3.005,
            ticks: 50,
        };
        let (mut pawn, pose, mut marks, grid) = walking_with(record, 3.0);

        tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(
            stall_of(&pawn),
            StallGuard {
                best: 3.005,
                ticks: 51
            }
        );
    }

    #[test]
    fn no_progress_counts_a_stall_tick() {
        let record = StallGuard {
            best: 3.0,
            ticks: 7,
        };
        let (mut pawn, pose, mut marks, grid) = walking_with(record, 3.0);

        tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(
            stall_of(&pawn),
            StallGuard {
                best: 3.0,
                ticks: 8
            }
        );
    }

    #[test]
    fn progress_of_exactly_the_epsilon_is_not_progress() {
        let found = [1.0f32, 2.0, 3.0, 4.0, 0.5, 1.5, 2.5]
            .into_iter()
            .map(|distance| (distance, distance + PROGRESS_EPSILON))
            .find(|&(distance, best)| best - PROGRESS_EPSILON == distance);
        let (distance, best) = found.expect("some distance round-trips through the epsilon");
        let record = StallGuard { best, ticks: 5 };
        let (mut pawn, pose, mut marks, grid) = walking_with(record, distance);

        tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert_eq!(stall_of(&pawn), StallGuard { best, ticks: 6 });
    }

    #[test]
    fn a_walk_without_progress_is_given_up_at_exactly_the_stall_limit() {
        let record = StallGuard {
            best: 3.0,
            ticks: STALL_TICKS - 2,
        };
        let (mut pawn, pose, mut marks, grid) = walking_with(record, 3.0);

        let one_short = tick(&mut pawn, ME, pose, &mut marks, &grid);
        let still_walking = matches!(job_of(&pawn), Job::Mine { .. });
        let at_the_limit = tick(&mut pawn, ME, pose, &mut marks, &grid);

        assert!(matches!(one_short, JobAction::Walk { .. }), "{one_short:?}");
        assert!(still_walking, "one tick under the limit keeps walking");
        assert_eq!(at_the_limit, JobAction::Wait);
        assert_eq!(*job_of(&pawn), Job::Idle);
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
