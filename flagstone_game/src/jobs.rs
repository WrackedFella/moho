//! A pawn's own work while nobody possesses it: take a marked block, walk to it over the
//! ground, and dig it with the action a possessed pawn has. The loop reads sim state and
//! returns what to do; the caller applies it through the pawn's physics and mining action.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::TICK_HZ;
use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, flat_distance, route_with, standable};

/// How close, horizontally, the feet must be to a waypoint's centre to have reached it, in metres.
pub const ARRIVE_RADIUS: f32 = 0.35;
/// Ticks without progress toward a waypoint before the job gives the mark back.
pub const STALL_TICKS: u32 = 120;
/// How fast a pawn turns, in radians per second: one full turn a second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;
/// The capsule centre's height above the feet, where the eye of a possessed pawn is.
pub const EYE_HEIGHT: f32 = 1.15;
/// Marks an idle pawn tries to route to in one tick; the rest wait for the next.
pub const ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Where a pawn stands and which way it faces. Yaw `0` faces `+Z` and a positive yaw turns
/// toward `+X`, as the character controller's does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub yaw: f32,
}

impl Pose {
    /// The capsule centre, from which a pawn digs.
    pub fn eye(&self) -> Vec3 {
        self.feet + Vec3::Y * EYE_HEIGHT
    }
}

/// Ticks spent without getting closer to the current waypoint.
#[derive(Clone, Debug, Default)]
pub struct StallGuard {
    /// Ticks since the feet last came closer to the waypoint.
    pub ticks: u32,
    /// The closest the feet have been to the current waypoint, horizontally.
    pub nearest: Option<f32>,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default)]
pub enum Job {
    #[default]
    Idle,
    /// Walking to, then digging, the marked block `mark` along `route`; `next` indexes the
    /// waypoint being walked to. `digging` is set on the tick the dig is ordered, and the next
    /// tick ends the job whatever the dig removed.
    Mine {
        mark: BlockPos,
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
        digging: bool,
    },
}

/// Where an idle pawn's search for a mark to claim resumes: after the marks it has already
/// tried, so a few unreachable marks near it cannot hide a reachable one further off.
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchCursor(Option<(i64, [i32; 3])>);

/// What the pawn should do this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk toward `to`: the centre of a waypoint cell, at the cell's floor height.
    Walk {
        to: Vec3,
    },
    /// Dig `block` by aiming from the eye at `aim`, a point on one of its exposed faces.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// One tick of steering: turn, then walk forward if facing the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw.
    pub yaw_delta: f32,
    /// `1.0` to walk at full speed, `0.0` to stand and turn.
    pub forward: f32,
}

/// Whether `cell` is a place to dig `block` from, by position alone: within one column of
/// the block in x and z, with the feet between one cell below and two above it. Whether a
/// pawn can stand there is [`crate::routing::standable`]'s question.
pub fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let offset = cell - block;
    offset.x.abs() <= 1 && offset.z.abs() <= 1 && (-1..=2).contains(&offset.y)
}

const FACES: [BlockPos; 6] = [
    BlockPos::new(-1, 0, 0),
    BlockPos::new(1, 0, 0),
    BlockPos::new(0, -1, 0),
    BlockPos::new(0, 1, 0),
    BlockPos::new(0, 0, -1),
    BlockPos::new(0, 0, 1),
];

fn exposed_faces(grid: &VoxelGrid, block: BlockPos) -> impl Iterator<Item = BlockPos> {
    FACES
        .into_iter()
        .filter(move |face| !grid.is_solid_at(block + *face))
}

/// The centre of the block's exposed face nearest `eye`.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    exposed_faces(grid, block)
        .map(|face| block.as_vec3() + Vec3::splat(0.5) + face.as_vec3() * 0.5)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

/// The centre of `cell`, at its floor height.
fn waypoint(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(a: Vec3, b: Vec3) -> f32 {
    (a - b).with_y(0.0).length()
}

fn squared_distance(a: BlockPos, b: [i32; 3]) -> i64 {
    (BlockPos::from_array(b) - a).as_i64vec3().length_squared()
}

fn is_exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    exposed_faces(grid, block).next().is_some()
}

/// A cell to dig `block` from. The one on top of the block is left out: a pawn digging its
/// own footing would fall.
fn is_dig_spot(block: BlockPos, cell: BlockPos) -> bool {
    is_stand_cell(block, cell) && !(cell.x == block.x && cell.z == block.z && cell.y > block.y)
}

/// Tries the marks nobody has claimed, nearest first, up to [`ROUTE_ATTEMPTS_PER_TICK`] of
/// them, and takes the first with a route to a dig spot. Whether a mark was taken.
fn claim_a_mark(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> bool {
    let feet = feet_cell(pose.feet);
    let resume = pawn.search.0;
    let mut candidates: Vec<(i64, [i32; 3])> = marks
        .unclaimed()
        .filter(|pos| is_exposed(grid, BlockPos::from_array(*pos)))
        .map(|pos| (squared_distance(feet, pos), pos))
        .filter(|candidate| resume.is_none_or(|resume| *candidate > resume))
        .collect();
    candidates.sort_unstable();
    let mut tried = 0;
    for candidate in candidates {
        let block = BlockPos::from_array(candidate.1);
        let route = route_with(
            grid,
            feet,
            |cell| is_dig_spot(block, cell),
            |cell| flat_distance(cell, block).saturating_sub(MAX_SPOT_DISTANCE),
            ROUTE_NODE_BUDGET,
        );
        if let Some(route) = route
            && marks.claim(candidate.1, id)
        {
            pawn.select_slot(TOOL_SLOT);
            pawn.job = Job::Mine {
                mark: block,
                route,
                next: 0,
                stall: StallGuard::default(),
                digging: false,
            };
            pawn.search = SearchCursor::default();
            return true;
        }
        tried += 1;
        if tried == ROUTE_ATTEMPTS_PER_TICK {
            pawn.search = SearchCursor(Some(candidate));
            return false;
        }
    }
    pawn.search = SearchCursor::default();
    false
}

/// The farthest a dig spot is from its block by horizontal Manhattan distance: one column
/// across in x and one in z.
const MAX_SPOT_DISTANCE: u32 = 2;

/// One tick of a claimed job. A job that is over gives the claim back and waits.
fn mine(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    /// Frees the claim only if it is still this pawn's: a mark cancelled and made again, or
    /// taken by another pawn, is not ours to release.
    fn give_back(marks: &mut MineMarks, key: [i32; 3], id: PawnId) {
        if marks.claimed_by(key) == Some(id) {
            marks.release(key);
        }
    }

    let Job::Mine {
        mark,
        route,
        mut next,
        mut stall,
        digging,
    } = std::mem::take(&mut pawn.job)
    else {
        return JobAction::Wait;
    };
    let key = mark.to_array();
    let over = digging
        || marks.claimed_by(key) != Some(id)
        || !is_exposed(grid, mark)
        || route[next..].iter().any(|cell| !standable(grid, *cell));
    if over {
        give_back(marks, key, id);
        return JobAction::Wait;
    }

    while let Some(cell) = route.get(next)
        && horizontal_distance(pose.feet, waypoint(*cell)) <= ARRIVE_RADIUS
    {
        next += 1;
        stall = StallGuard::default();
    }

    let Some(cell) = route.get(next) else {
        let Some(aim) = nearest_exposed_face(grid, mark, pose.eye()) else {
            give_back(marks, key, id);
            return JobAction::Wait;
        };
        pawn.job = Job::Mine {
            mark,
            route,
            next,
            stall,
            digging: true,
        };
        return JobAction::Dig { block: mark, aim };
    };

    let to = waypoint(*cell);
    let distance = horizontal_distance(pose.feet, to);
    match stall.nearest {
        Some(nearest) if distance >= nearest - PROGRESS_EPSILON => stall.ticks += 1,
        _ => {
            stall.nearest = Some(distance);
            stall.ticks = 0;
        }
    }
    if stall.ticks >= STALL_TICKS {
        give_back(marks, key, id);
        return JobAction::Wait;
    }
    pawn.job = Job::Mine {
        mark,
        route,
        next,
        stall,
        digging,
    };
    JobAction::Walk { to }
}

/// How much closer than before the feet must get to count as progress, in metres.
const PROGRESS_EPSILON: f32 = 1e-4;

/// Runs one tick of `pawn`'s job from `pose`, claiming and releasing marks in `marks`, and
/// returns what to do.
///
/// Idle: the marks nobody has claimed are tried nearest the feet first, skipping any with no
/// air next to them; the first that routes to a stand cell is claimed, the tool equipped and
/// the job started. Mining: a mark that is gone releases the pawn; otherwise it walks the
/// route, then digs. A waypoint that stopped being standable, or [`STALL_TICKS`] without
/// getting closer to the current one, gives the claim back and leaves the mark.
pub fn step(
    pawn: &mut Pawn,
    id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    if matches!(pawn.job, Job::Idle) && !claim_a_mark(pawn, id, pose, marks, grid) {
        return JobAction::Wait;
    }
    mine(pawn, id, pose, marks, grid)
}

/// The widest angle off its heading at which a pawn still walks, in radians: 60 degrees.
const WALK_CONE: f32 = std::f32::consts::FRAC_PI_3;

/// How to steer from `pose` toward `to` this tick: turn toward it at [`TURN_RATE`], never
/// past it, and walk only when already facing within 60 degrees of it.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    use std::f32::consts::{PI, TAU};
    let away = to - pose.feet;
    if away.x == 0.0 && away.z == 0.0 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let off = (away.x.atan2(away.z) - pose.yaw + PI).rem_euclid(TAU) - PI;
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
    use crate::pawn::MINE_REACH;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const PAWN: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn centre(x: i32, y: i32, z: i32) -> Vec3 {
        Vec3::new(x as f32 + 0.5, y as f32, z as f32 + 0.5)
    }

    fn place(grid: &mut VoxelGrid, at: BlockPos) {
        grid.mutator().place(at, 1, None);
    }

    /// Ground one block thick at `y = 0` over 12 by 12, an idle pawn at `feet`, no marks.
    struct Scene {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
        pose: Pose,
    }

    impl Scene {
        fn new(feet: Vec3) -> Self {
            let mut grid = VoxelGrid::new(16);
            for x in 0..12 {
                for z in 0..12 {
                    place(&mut grid, cell(x, 0, z));
                }
            }
            Self {
                grid,
                marks: MineMarks::default(),
                pawn: Pawn::default(),
                pose: Pose { feet, yaw: 0.0 },
            }
        }

        fn at_the_west_end() -> Self {
            Self::new(centre(1, 1, 5))
        }

        /// A solid block that is also marked for mining.
        fn mark(&mut self, at: BlockPos) {
            place(&mut self.grid, at);
            self.marks.toggle(at.to_array());
        }

        fn step(&mut self) -> JobAction {
            step(&mut self.pawn, PAWN, self.pose, &mut self.marks, &self.grid)
        }

        fn claimant(&self, at: BlockPos) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(pos, _)| *pos == at.to_array())
                .and_then(|(_, mark)| mark.claimed_by)
        }

        fn is_idle(&self) -> bool {
            matches!(self.pawn.job, Job::Idle)
        }

        /// Steps until the pawn digs, putting its feet on every waypoint it walks to. Returns
        /// the waypoints and the dig.
        fn walk_to_the_dig(&mut self) -> (Vec<Vec3>, JobAction) {
            let mut waypoints = Vec::new();
            for _ in 0..60 {
                match self.step() {
                    JobAction::Walk { to } => {
                        waypoints.push(to);
                        self.pose.feet = to;
                    }
                    dig @ JobAction::Dig { .. } => return (waypoints, dig),
                    JobAction::Wait => {}
                }
            }
            panic!("the pawn never dug; walked {waypoints:?}");
        }
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut scene = Scene::at_the_west_end();

        let action = scene.step();

        assert_eq!(action, JobAction::Wait);
        assert!(scene.is_idle());
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut scene = Scene::at_the_west_end();
        // A ground block with ground on its four sides and blocks above and below: all six
        // faces covered, yet (4, 1, 5) beside it is a stand cell the pawn can reach.
        place(&mut scene.grid, cell(5, 1, 5));
        place(&mut scene.grid, cell(5, -1, 5));
        scene.marks.toggle([5, 0, 5]);

        let action = scene.step();

        assert_eq!(action, JobAction::Wait);
        assert!(scene.is_idle());
        assert_eq!(scene.claimant(cell(5, 0, 5)), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut scene = Scene::new(centre(9, 1, 5));
        scene.mark(cell(7, 1, 5));
        scene.mark(cell(1, 1, 5));
        scene.pawn.select_slot(3);
        assert_eq!(scene.pawn.equipped_tool, None);

        let action = scene.step();

        assert!(!matches!(action, JobAction::Dig { .. }), "{action:?}");
        assert_eq!(scene.claimant(cell(7, 1, 5)), Some(PAWN));
        assert_eq!(scene.claimant(cell(1, 1, 5)), None);
        assert!(
            matches!(&scene.pawn.job, Job::Mine { mark, .. } if *mark == cell(7, 1, 5)),
            "{:?}",
            scene.pawn.job
        );
        assert_eq!(scene.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(scene.pawn.selected_slot, crate::pawn::TOOL_SLOT);
    }

    #[test]
    fn an_unreachable_nearer_mark_is_passed_over_for_a_reachable_one() {
        let mut scene = Scene::new(centre(5, 1, 5));
        for x in 0..12 {
            scene.grid.mutator().remove(cell(x, 0, 7));
        }
        scene.mark(cell(5, 1, 9));
        scene.mark(cell(1, 1, 2));

        scene.step();

        assert_eq!(scene.claimant(cell(5, 1, 9)), None, "across the gap");
        assert_eq!(scene.claimant(cell(1, 1, 2)), Some(PAWN));
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(6, 1, 5));

        let (waypoints, dig) = scene.walk_to_the_dig();

        assert!(
            matches!(dig, JobAction::Dig { block, .. } if block == cell(6, 1, 5)),
            "{dig:?}"
        );
        assert_eq!(waypoints.last(), Some(&centre(5, 1, 5)), "{waypoints:?}");
        let mut distinct = waypoints.clone();
        distinct.dedup();
        assert!(distinct.len() >= 4, "{waypoints:?}");
        assert!(
            waypoints
                .iter()
                .all(|w| w.y == 1.0 && w.z == 5.5 && (1.5..=5.5).contains(&w.x)),
            "a straight walk along the ground: {waypoints:?}"
        );
    }

    #[test]
    fn a_waypoint_within_the_arrive_radius_counts_as_reached() {
        let walking_to = |offset: Vec3| {
            let mut scene = Scene::at_the_west_end();
            scene.mark(cell(8, 1, 5));
            scene.step();
            scene.step();
            scene.pose.feet = centre(2, 1, 5) + offset;
            scene.step()
        };

        let inside = ARRIVE_RADIUS - 0.05;
        let outside = ARRIVE_RADIUS + 0.05;
        // (case, feet offset from the waypoint's centre, the waypoint walked to next)
        let table = [
            ("on the waypoint", Vec3::ZERO, 3),
            ("just inside along x", Vec3::new(inside, 0.0, 0.0), 3),
            ("above the waypoint", Vec3::new(0.0, 0.9, 0.0), 3),
            ("just outside along x", Vec3::new(outside, 0.0, 0.0), 2),
            ("just outside along z", Vec3::new(0.0, 0.0, outside), 2),
            ("diagonal, 0.42 m away", Vec3::new(0.3, 0.0, 0.3), 2),
        ];

        for (case, offset, waypoint_x) in table {
            let action = walking_to(offset);

            let expected = JobAction::Walk {
                to: centre(waypoint_x, 1, 5),
            };
            assert_eq!(action, expected, "{case}");
        }
        let mut unmoved = Scene::at_the_west_end();
        unmoved.mark(cell(8, 1, 5));
        unmoved.step();
        let repeated: Vec<_> = (0..5).map(|_| unmoved.step()).collect();
        let first_waypoint = JobAction::Walk {
            to: centre(2, 1, 5),
        };
        assert_eq!(
            repeated,
            vec![first_waypoint; 5],
            "a pawn that has not moved"
        );
    }

    fn aim_from_the_stand_cell(feet: Vec3, block: BlockPos) -> Vec3 {
        let mut scene = Scene::new(feet);
        scene.mark(block);
        match scene.walk_to_the_dig() {
            (_, JobAction::Dig { aim, .. }) => aim,
            (_, other) => panic!("expected a dig, got {other:?}"),
        }
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let from_the_west = aim_from_the_stand_cell(centre(1, 1, 5), cell(6, 1, 5));
        let from_the_east = aim_from_the_stand_cell(centre(10, 1, 5), cell(6, 1, 5));

        let west_face = Vec3::new(6.0, 1.5, 5.5);
        let east_face = Vec3::new(7.0, 1.5, 5.5);
        assert!(from_the_west.distance(west_face) < 1e-4, "{from_the_west}");
        assert!(from_the_east.distance(east_face) < 1e-4, "{from_the_east}");
    }

    #[test]
    fn the_dig_never_aims_at_a_face_that_is_covered() {
        // The pawn stands on a pillar at (6, 2, 5) beside the marked (7, 1, 5), so the eye is
        // at (6.5, 3.15, 5.5). The faces by distance: top 2.32 and west 2.97 (both covered),
        // then north 3.97 (covered) and south 3.97, then east 4.97. Only the south face,
        // (7.5, 1.5, 5.0), is both exposed and nearest.
        let mut scene = Scene::new(centre(6, 2, 5));
        place(&mut scene.grid, cell(6, 1, 5));
        scene.mark(cell(7, 1, 5));
        place(&mut scene.grid, cell(7, 2, 5));
        place(&mut scene.grid, cell(7, 1, 6));

        let (_, dig) = scene.walk_to_the_dig();

        let JobAction::Dig { block, aim } = dig else {
            panic!("expected a dig, got {dig:?}");
        };
        assert_eq!(block, cell(7, 1, 5));
        assert!(
            aim.distance(Vec3::new(7.5, 1.5, 5.0)) < 1e-4,
            "aimed at {aim}, not the exposed face nearest the eye"
        );
    }

    #[test]
    fn the_dig_happens_within_the_mining_reach() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(10, 1, 9));

        let (_, dig) = scene.walk_to_the_dig();

        let JobAction::Dig { block, aim } = dig else {
            panic!("expected a dig, got {dig:?}");
        };
        let eye = scene.pose.eye();
        assert_eq!(block, cell(10, 1, 9));
        assert!(
            eye.distance(aim) <= MINE_REACH,
            "{} m to {aim}",
            eye.distance(aim)
        );
        assert!(
            eye.distance(Vec3::new(10.5, 1.5, 9.5)) <= MINE_REACH,
            "block centre {} m from the eye",
            eye.distance(Vec3::new(10.5, 1.5, 9.5))
        );
    }

    #[test]
    fn stand_cells_are_the_block_neighbourhood_columns_at_reachable_heights() {
        let block = cell(10, 20, -4);
        let inside = [
            (-1, -1, -1),
            (1, 2, 1),
            (0, 0, 0),
            (0, -1, 0),
            (1, 1, -1),
            (-1, 2, 0),
        ];
        let outside = [
            (2, 0, 0),
            (-2, 0, 0),
            (0, 0, 2),
            (0, 0, -2),
            (0, -2, 0),
            (0, 3, 0),
            (3, 3, 3),
        ];

        for (dx, dy, dz) in inside {
            assert!(
                is_stand_cell(block, block + cell(dx, dy, dz)),
                "{dx} {dy} {dz} should be a stand cell"
            );
        }
        for (dx, dy, dz) in outside {
            assert!(
                !is_stand_cell(block, block + cell(dx, dy, dz)),
                "{dx} {dy} {dz} should not be a stand cell"
            );
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (-500i32..500, -500i32..500, -500i32..500),
            offset in (-4i32..=4, -4i32..=4, -4i32..=4),
        ) {
            let block = cell(block.0, block.1, block.2);
            let stand = block + cell(offset.0, offset.1, offset.2);

            if is_stand_cell(block, stand) {
                let feet_corners = (0..8).map(|bits| {
                    stand.as_vec3()
                        + Vec3::new((bits & 1) as f32, (bits >> 1 & 1) as f32, (bits >> 2 & 1) as f32)
                });
                let block_corners: Vec<Vec3> = (0..8)
                    .map(|bits| {
                        block.as_vec3()
                            + Vec3::new((bits & 1) as f32, (bits >> 1 & 1) as f32, (bits >> 2 & 1) as f32)
                    })
                    .collect();
                for feet in feet_corners {
                    let eye = Pose { feet, yaw: 0.0 }.eye();
                    for corner in &block_corners {
                        prop_assert!(
                            eye.distance(*corner) <= MINE_REACH,
                            "eye {eye} to corner {corner} of {block}"
                        );
                    }
                }
            }
        }
    }

    /// A pawn walking to the mark at (6, 1, 5) when `lose_the_mark` happens, and the tick after.
    fn walking_pawn_after(lose_the_mark: impl FnOnce(&mut Scene)) -> (Scene, JobAction) {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(6, 1, 5));
        scene.step();
        let walking = scene.step();
        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");

        lose_the_mark(&mut scene);
        let action = scene.step();
        (scene, action)
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let (scene, action) = walking_pawn_after(|scene| {
            scene.marks.toggle([6, 1, 5]);
        });

        assert_eq!(action, JobAction::Wait);
        assert!(scene.is_idle(), "{:?}", scene.pawn.job);
        assert_eq!(scene.marks.iter().count(), 0);
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let (scene, action) = walking_pawn_after(|scene| {
            scene.grid.mutator().remove(cell(6, 1, 5));
            scene.marks.block_removed([6, 1, 5]);
        });

        assert_eq!(action, JobAction::Wait);
        assert!(scene.is_idle(), "{:?}", scene.pawn.job);
        assert_eq!(scene.marks.iter().count(), 0);
    }

    #[test]
    fn the_dig_ends_the_job_even_when_another_block_went_and_the_mark_stays() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(6, 1, 5));
        place(&mut scene.grid, cell(6, 1, 6));
        let (_, dig) = scene.walk_to_the_dig();
        assert!(matches!(dig, JobAction::Dig { .. }), "{dig:?}");

        scene.grid.mutator().remove(cell(6, 1, 6));
        let after = scene.step();

        assert_eq!(after, JobAction::Wait);
        assert!(scene.is_idle(), "{:?}", scene.pawn.job);
        assert!(scene.marks.contains([6, 1, 5]), "the mark stays");
        assert_eq!(scene.claimant(cell(6, 1, 5)), None);
    }

    #[test]
    fn four_unreachable_marks_do_not_starve_a_reachable_fifth() {
        let mut scene = Scene::new(centre(5, 1, 5));
        for x in 0..12 {
            scene.grid.mutator().remove(cell(x, 0, 7));
        }
        for x in [1, 3, 7, 9] {
            scene.mark(cell(x, 1, 9));
        }
        scene.mark(cell(11, 1, 0));

        scene.step();
        let claimed_on_the_first_tick = scene.claimant(cell(11, 1, 0));
        for _ in 0..5 {
            scene.step();
        }

        assert_eq!(
            claimed_on_the_first_tick, None,
            "at most four attempts a tick"
        );
        assert_eq!(
            scene.claimant(cell(11, 1, 0)),
            Some(PAWN),
            "a later tick tries the marks after the four it tried"
        );
    }

    #[test]
    fn marks_at_equal_distance_are_tried_in_key_order() {
        let mut scene = Scene::new(centre(5, 1, 5));
        scene.mark(cell(7, 1, 5));
        scene.mark(cell(3, 1, 5));

        scene.step();

        assert_eq!(scene.claimant(cell(3, 1, 5)), Some(PAWN));
        assert_eq!(scene.claimant(cell(7, 1, 5)), None);
    }

    #[test]
    fn the_pawn_digs_from_the_stand_cell_nearest_by_route_not_by_distance() {
        let mut scene = Scene::at_the_west_end();
        for z in 1..12 {
            place(&mut scene.grid, cell(3, 1, z));
            place(&mut scene.grid, cell(3, 2, z));
        }
        scene.mark(cell(6, 1, 5));

        let (waypoints, dig) = scene.walk_to_the_dig();

        assert!(
            matches!(dig, JobAction::Dig { block, .. } if block == cell(6, 1, 5)),
            "{dig:?}"
        );
        assert_eq!(
            waypoints.last(),
            Some(&centre(5, 1, 4)),
            "the opening is at z = 0, so (5, 1, 4) is the nearest stand cell by the way round"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(6, 1, 5));
        scene.marks.claim([6, 1, 5], PawnId(1));

        let action = scene.step();

        assert_eq!(action, JobAction::Wait);
        assert!(scene.is_idle());
        assert_eq!(scene.claimant(cell(6, 1, 5)), Some(PawnId(1)));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(6, 1, 5));
        scene.step();
        let mut ticks = 0;

        while !scene.is_idle() && ticks < 3 * STALL_TICKS {
            scene.step();
            ticks += 1;
        }

        assert!(
            (STALL_TICKS - 1..=STALL_TICKS + 2).contains(&ticks),
            "released after {ticks} stalled ticks"
        );
        assert!(scene.marks.contains([6, 1, 5]), "the mark stays");
        assert_eq!(scene.claimant(cell(6, 1, 5)), None);
    }

    #[test]
    fn progress_toward_the_waypoint_resets_the_stall() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(8, 1, 5));
        scene.step();

        for _ in 0..6 {
            for _ in 0..STALL_TICKS / 2 {
                scene.step();
            }
            scene.pose.feet.x += 0.05;
        }

        assert!(
            matches!(scene.pawn.job, Job::Mine { .. }),
            "{:?}",
            scene.pawn.job
        );
        assert_eq!(scene.claimant(cell(8, 1, 5)), Some(PAWN));
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(8, 1, 5));
        scene.step();
        scene.step();

        scene.grid.mutator().remove(cell(3, 0, 5));
        let action = scene.step();

        assert_eq!(action, JobAction::Wait);
        assert!(scene.is_idle(), "{:?}", scene.pawn.job);
        assert!(scene.marks.contains([8, 1, 5]), "the mark stays");
        assert_eq!(scene.claimant(cell(8, 1, 5)), None);
    }

    #[test]
    fn a_mark_cancelled_and_made_again_is_not_walked_to_unclaimed() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(6, 1, 5));
        scene.step();
        let walking = scene.step();
        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");

        scene.marks.toggle([6, 1, 5]);
        scene.marks.toggle([6, 1, 5]);
        let action = scene.step();

        let holds_it = scene.claimant(cell(6, 1, 5)) == Some(PAWN);
        assert!(holds_it || scene.is_idle(), "{:?}", scene.pawn.job);
        if !holds_it {
            assert_eq!(
                action,
                JobAction::Wait,
                "walking to a mark it no longer holds"
            );
        }
    }

    #[test]
    fn a_pawn_standing_on_the_marked_block_digs_from_a_neighbouring_spot() {
        let mut scene = Scene::new(centre(5, 2, 5));
        scene.mark(cell(5, 1, 5));

        let (_, dig) = scene.walk_to_the_dig();

        let JobAction::Dig { block, .. } = dig else {
            panic!("expected a dig, got {dig:?}");
        };
        let spot = feet_cell(scene.pose.feet);
        assert_eq!(block, cell(5, 1, 5));
        assert_ne!(spot, cell(5, 2, 5), "digging its own footing");
        assert!(is_dig_spot(block, spot), "{spot}");
    }

    #[test]
    fn a_pawn_already_at_a_dig_spot_digs_on_the_claim_tick() {
        let mut scene = Scene::new(centre(5, 1, 5));
        scene.mark(cell(6, 1, 5));

        let first = scene.step();

        assert!(
            matches!(first, JobAction::Dig { block, .. } if block == cell(6, 1, 5)),
            "{first:?}"
        );
        assert_eq!(scene.claimant(cell(6, 1, 5)), Some(PAWN));

        let after = scene.step();

        assert_eq!(after, JobAction::Wait);
        assert!(scene.is_idle());
        assert!(scene.marks.contains([6, 1, 5]));
        assert_eq!(scene.claimant(cell(6, 1, 5)), None);
    }

    #[test]
    fn a_claim_on_stepped_ground_walks_to_the_nearest_dig_spot_by_route() {
        let heights = [
            [1, 1, 1, 1, 1, 1, 2, 3],
            [1, 1, 1, 1, 2, 2, 3, 3],
            [2, 2, 2, 1, 3, 4, 4, 4],
            [1, 2, 1, 2, 4, 5, 5, 5],
            [2, 3, 2, 3, 3, 4, 5, 6],
            [3, 3, 4, 4, 5, 5, 6, 7],
            [2, 3, 5, 4, 4, 4, 4, 5],
            [2, 4, 6, 5, 6, 5, 6, 7],
        ];
        let build = || {
            let mut grid = VoxelGrid::new(16);
            for (x, column) in heights.iter().enumerate() {
                for (z, height) in column.iter().enumerate() {
                    for y in 0..*height {
                        place(&mut grid, cell(x as i32, y, z as i32));
                    }
                }
            }
            grid
        };
        let grid = build();
        let mut worse = Vec::new();
        for (sx, start_column) in heights.iter().enumerate() {
            for (sz, start_height) in start_column.iter().enumerate() {
                let start = cell(sx as i32, *start_height, sz as i32);
                for (x, column) in heights.iter().enumerate() {
                    for (z, height) in column.iter().enumerate() {
                        let block = cell(x as i32, height - 1, z as i32);
                        let shortest = route_with(
                            &grid,
                            start,
                            |c| is_dig_spot(block, c),
                            |_| 0,
                            ROUTE_NODE_BUDGET,
                        )
                        .map(|r| r.len());
                        let mut scene = Scene::new(centre(start.x, start.y, start.z));
                        scene.grid = build();
                        scene.marks.toggle(block.to_array());

                        scene.step();

                        let claimed = match scene.pawn.job {
                            Job::Mine { ref route, .. } => Some(route.len()),
                            Job::Idle => None,
                        };
                        if claimed != shortest {
                            worse.push((start, block, claimed, shortest));
                        }
                    }
                }
            }
        }
        assert!(worse.is_empty(), "(block, claimed, shortest): {worse:?}");
    }

    #[test]
    fn the_eye_is_the_eye_height_above_the_feet() {
        let pose = Pose {
            feet: Vec3::new(1.0, 2.0, 3.0),
            yaw: 0.4,
        };

        let eye = pose.eye();

        assert!(
            eye.distance(Vec3::new(1.0, 2.0 + EYE_HEIGHT, 3.0)) < 1e-6,
            "{eye}"
        );
    }

    #[test]
    fn a_block_open_on_one_face_only_is_exposed_and_aimed_at_through_that_face() {
        const DIRECTIONS: [(i32, i32, i32); 6] = [
            (-1, 0, 0),
            (1, 0, 0),
            (0, -1, 0),
            (0, 1, 0),
            (0, 0, -1),
            (0, 0, 1),
        ];
        let block = cell(5, 5, 5);
        let centre = Vec3::new(5.5, 5.5, 5.5);

        for open in DIRECTIONS {
            let mut grid = VoxelGrid::new(16);
            place(&mut grid, block);
            for other in DIRECTIONS.into_iter().filter(|other| *other != open) {
                place(&mut grid, block + cell(other.0, other.1, other.2));
            }
            let open_face = Vec3::new(open.0 as f32, open.1 as f32, open.2 as f32);

            let exposed = is_exposed(&grid, block);
            let aim = nearest_exposed_face(&grid, block, centre + open_face * 3.0);

            assert!(exposed, "{open:?} open but the block reads as buried");
            let aim = aim.unwrap_or_else(|| panic!("{open:?} open but nothing to aim at"));
            assert!(
                aim.distance(centre + open_face * 0.5) < 1e-4,
                "{open:?}: aimed at {aim}"
            );
        }
        let mut buried = VoxelGrid::new(16);
        place(&mut buried, block);
        for other in DIRECTIONS {
            place(&mut buried, block + cell(other.0, other.1, other.2));
        }
        assert!(!is_exposed(&buried, block));
    }

    #[test]
    fn only_the_cells_above_the_block_in_its_own_column_are_not_dig_spots() {
        let block = cell(5, 5, 5);
        // (offset, is a dig spot); the rule is by position, standability is routing's.
        let table = [
            ((0, 1, 0), false),
            ((0, 2, 0), false),
            ((0, 0, 0), true),
            ((0, -1, 0), true),
            ((1, 1, 0), true),
            ((-1, 2, -1), true),
            ((2, 0, 0), false),
        ];

        for ((dx, dy, dz), expected) in table {
            let spot = block + cell(dx, dy, dz);

            assert_eq!(is_dig_spot(block, spot), expected, "{dx} {dy} {dz}");
        }
    }

    #[test]
    fn the_search_resumes_after_the_marks_already_tried_not_on_the_last_of_them() {
        let mut scene = Scene::new(centre(5, 1, 5));
        for x in 0..12 {
            scene.grid.mutator().remove(cell(x, 0, 7));
        }
        // Seven marks across the gap, nearest first, then one that can be reached.
        for x in [5, 4, 6, 3, 7, 2, 8] {
            scene.mark(cell(x, 1, 9));
        }
        scene.mark(cell(11, 1, 0));

        scene.step();
        let after_one_tick = scene.claimant(cell(11, 1, 0));
        scene.step();

        assert_eq!(after_one_tick, None);
        assert_eq!(
            scene.claimant(cell(11, 1, 0)),
            Some(PAWN),
            "the second tick tries the fifth to eighth marks, not the fourth again"
        );
    }

    #[test]
    fn a_pawn_that_keeps_approaching_is_not_released_as_stalled() {
        let mut scene = Scene::at_the_west_end();
        scene.mark(cell(8, 1, 5));
        scene.step();

        for _ in 0..STALL_TICKS + 5 {
            scene.pose.feet.x += 0.004;
            let action = scene.step();
            assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        }

        assert_eq!(scene.claimant(cell(8, 1, 5)), Some(PAWN));
        assert!(matches!(scene.pawn.job, Job::Mine { .. }));
    }

    #[test]
    fn steer_reads_the_bearing_from_the_feet_not_from_the_origin() {
        use std::f32::consts::FRAC_PI_2;
        let cap = TURN_RATE / TICK_HZ as f32;
        let feet = Vec3::new(10.0, 3.0, -4.0);
        let from = |yaw: f32| Pose { feet, yaw };
        let toward = |x: f32, z: f32| feet + Vec3::new(x, 0.0, z);

        let exactly_east = steer(from(0.0), toward(5.0, 0.0));
        let exactly_north = steer(from(0.0), toward(0.0, 5.0));
        let straight_behind = steer(from(0.0), toward(0.0, -5.0));
        let on_the_spot = steer(from(0.0), feet);
        let straight_above = steer(from(0.0), feet + Vec3::new(0.0, 4.0, 0.0));
        let on_heading = steer(from(0.7), toward(0.7_f32.sin() * 3.0, 0.7_f32.cos() * 3.0));
        let wrapped_left = steer(
            from(3.0),
            toward((-3.0_f32).sin() * 4.0, (-3.0_f32).cos() * 4.0),
        );
        let slightly_left = steer(
            from(FRAC_PI_2),
            toward((FRAC_PI_2 - 0.03).sin(), (FRAC_PI_2 - 0.03).cos()),
        );

        assert!(
            (exactly_east.yaw_delta - cap).abs() < 1e-4,
            "{exactly_east:?}"
        );
        assert_eq!(exactly_east.forward, 0.0);
        assert!(exactly_north.yaw_delta.abs() < 1e-4, "{exactly_north:?}");
        assert_eq!(exactly_north.forward, 1.0);
        assert!((straight_behind.yaw_delta.abs() - cap).abs() < 1e-4);
        assert_eq!(straight_behind.forward, 0.0);
        assert_eq!((on_the_spot.yaw_delta, on_the_spot.forward), (0.0, 0.0));
        assert_eq!(
            (straight_above.yaw_delta, straight_above.forward),
            (0.0, 0.0)
        );
        assert!(on_heading.yaw_delta.abs() < 1e-4, "{on_heading:?}");
        assert_eq!(on_heading.forward, 1.0);
        assert!(
            (wrapped_left.yaw_delta - cap).abs() < 1e-4,
            "{wrapped_left:?}"
        );
        assert!(
            (slightly_left.yaw_delta + 0.03).abs() < 1e-4,
            "{slightly_left:?}"
        );
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            feet: Vec3::ZERO,
            yaw,
        }
    }

    /// A point five metres from the origin in the direction `angle` from `+Z` toward `+X`.
    fn bearing(angle: f32) -> Vec3 {
        Vec3::new(angle.sin(), 0.0, angle.cos()) * 5.0
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        use std::f32::consts::{FRAC_PI_2, PI};
        let cap = TURN_RATE / TICK_HZ as f32;
        // (yaw, bearing of the target, the turn expected)
        let table = [
            (0.0, FRAC_PI_2, cap),
            (0.0, -FRAC_PI_2, -cap),
            (0.0, 0.05, 0.05),
            (0.0, -0.05, -0.05),
            (1.0, 1.0 + 0.02, 0.02),
            (3.0, -3.0, cap),
            (-3.0, 3.0, -cap),
        ];

        for (yaw, target, expected) in table {
            let step = steer(facing(yaw), bearing(target));

            assert!(
                (step.yaw_delta - expected).abs() < 1e-4,
                "yaw {yaw} toward {target}: turned {}, expected {expected}",
                step.yaw_delta
            );
        }
        let behind = steer(facing(0.0), bearing(PI));
        assert!(
            (behind.yaw_delta.abs() - cap).abs() < 1e-4,
            "{}",
            behind.yaw_delta
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        use std::f32::consts::PI;
        // (yaw, bearing of the target in degrees from +Z toward +X, forward)
        let table = [
            (0.0, 0.0, 1.0),
            (0.0, 30.0, 1.0),
            (0.0, -30.0, 1.0),
            (0.0, 90.0, 0.0),
            (0.0, -90.0, 0.0),
            (0.0, 180.0, 0.0),
        ];

        for (yaw, degrees, forward) in table {
            let step = steer(facing(yaw), bearing(degrees * PI / 180.0));

            assert_eq!(step.forward, forward, "target {degrees} degrees off");
        }
        // Facing 3.0 rad, a target at -3.0 rad is 0.28 rad away across the +-pi seam.
        let across_the_seam = steer(facing(3.0), bearing(-3.0));
        assert_eq!(across_the_seam.forward, 1.0, "the angle wraps at pi");
    }
}
