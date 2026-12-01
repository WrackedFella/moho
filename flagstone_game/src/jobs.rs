//! What an idle pawn does by itself: claim a marked block, walk to it over the ground and dig it.

use std::f32::consts::{PI, TAU};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::{Vec2, Vec3};

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId, TOOL_SLOT};
use crate::routing::{ROUTE_NODE_BUDGET, feet_cell, route, standable};

/// How close, horizontally in metres, the feet must be to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress towards the current waypoint after which a walk is abandoned.
pub const STALL_TICKS: u32 = 120;

/// The most route searches one [`step`] call runs for an idle pawn.
pub const MAX_ROUTE_ATTEMPTS: usize = 4;

/// How fast a pawn turns, in radians per second: one full turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// The angle off its facing, in radians, within which a pawn walks rather than turns in place.
pub const FACING_LIMIT: f32 = std::f32::consts::FRAC_PI_3;

/// Height of the pawn's eye above its feet in metres: the capsule centre.
pub const EYE_HEIGHT: f32 = 1.15;

/// Detects a walk that is not getting closer to its waypoint.
#[derive(Clone, Debug, PartialEq)]
pub struct StallGuard {
    best: f32,
    ticks: u32,
}

/// Closer than this to the best distance so far does not count as progress, in metres.
const PROGRESS_EPSILON: f32 = 1e-3;

impl Default for StallGuard {
    fn default() -> Self {
        Self {
            best: f32::INFINITY,
            ticks: 0,
        }
    }
}

impl StallGuard {
    /// Records this tick's distance to the waypoint; true once `STALL_TICKS` ticks in a row
    /// have brought the pawn no closer than its best.
    fn stalled(&mut self, distance: f32) -> bool {
        if distance < self.best - PROGRESS_EPSILON {
            self.best = distance;
            self.ticks = 0;
            return false;
        }
        self.ticks += 1;
        self.ticks >= STALL_TICKS
    }
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking `route` (cells to stand in, the stand cell last) to dig the block at `mark`;
    /// `next` is the waypoint being walked to.
    Mine {
        mark: [i32; 3],
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// Where a pawn stands and which way it faces, in the strategy world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The bottom of the capsule.
    pub feet: Vec3,
    /// Radians; `0.0` faces +Z and the angle grows towards +X.
    pub yaw: f32,
}

/// What a pawn should do this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    Wait,
    /// Walk towards `to`, the centre of a standable cell at its floor.
    Walk {
        to: Vec3,
    },
    /// Dig `block`, aiming at the point `aim` on its surface.
    Dig {
        block: BlockPos,
        aim: Vec3,
    },
}

/// How to move for one tick to head for a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw this tick.
    pub yaw_delta: f32,
    /// `1.0` to walk forward at full speed, `0.0` to stand and turn.
    pub forward: f32,
}

/// Advances `pawn`'s job by one tick and says what the pawn should do.
///
/// `job` is the pawn's own job, taken out of the pawn for the call. An idle pawn tries the
/// unclaimed, exposed marks nearest to its feet first, running at most
/// [`MAX_ROUTE_ATTEMPTS`] route searches in the call; the first that routes is claimed for
/// `pawn_id`, the tool is equipped, and the same call goes on to walk or dig. A walking pawn
/// advances past each waypoint its feet have reached, then walks to the next, or digs once
/// past the last. The job goes back to idle with the claim released (the mark stays) when the
/// mark is gone, the current waypoint stops being standable, or the walk stalls; and when a
/// `Dig` is returned.
pub fn step(
    job: &mut Job,
    pawn: &mut Pawn,
    pawn_id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> JobAction {
    // The job is taken out, so every exit that leaves it idle just returns.
    let (mark, route, mut next, mut stall) = match std::mem::take(job) {
        Job::Mine {
            mark,
            route,
            next,
            stall,
        } => (mark, route, next, stall),
        Job::Idle => {
            let Some((mark, route)) = claim_nearest(pawn_id, pose, marks, grid) else {
                return JobAction::Wait;
            };
            pawn.select_slot(TOOL_SLOT);
            (mark, route, 0, StallGuard::default())
        }
    };

    if !marks.contains(mark) {
        return JobAction::Wait;
    }
    while next < route.len()
        && horizontal_distance(pose.feet, waypoint(route[next])) <= ARRIVE_RADIUS
    {
        next += 1;
        stall = StallGuard::default();
    }
    let Some(&cell) = route.get(next) else {
        let block = BlockPos::from_array(mark);
        let eye = pose.feet + Vec3::Y * EYE_HEIGHT;
        marks.release(mark);
        return nearest_exposed_face(grid, block, eye)
            .map_or(JobAction::Wait, |aim| JobAction::Dig { block, aim });
    };
    let to = waypoint(cell);
    if !standable(grid, cell) || stall.stalled(horizontal_distance(pose.feet, to)) {
        marks.release(mark);
        return JobAction::Wait;
    }
    *job = Job::Mine {
        mark,
        route,
        next,
        stall,
    };
    JobAction::Walk { to }
}

/// The standing place of `cell`: its centre, at the floor.
fn waypoint(cell: BlockPos) -> Vec3 {
    Vec3::new(cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5)
}

fn horizontal_distance(feet: Vec3, to: Vec3) -> f32 {
    Vec2::new(feet.x - to.x, feet.z - to.z).length()
}

const FACE_DIRECTIONS: [BlockPos; 6] = [
    BlockPos::NEG_X,
    BlockPos::X,
    BlockPos::NEG_Y,
    BlockPos::Y,
    BlockPos::NEG_Z,
    BlockPos::Z,
];

/// Whether `block` is solid with at least one air neighbour.
fn is_exposed(grid: &VoxelGrid, block: BlockPos) -> bool {
    grid.is_solid_at(block)
        && FACE_DIRECTIONS
            .iter()
            .any(|&dir| !grid.is_solid_at(block + dir))
}

/// The centre of the exposed face of `block` nearest `eye`.
fn nearest_exposed_face(grid: &VoxelGrid, block: BlockPos, eye: Vec3) -> Option<Vec3> {
    let centre = block.as_vec3() + Vec3::splat(0.5);
    FACE_DIRECTIONS
        .iter()
        .filter(|&&dir| !grid.is_solid_at(block + dir))
        .map(|&dir| centre + dir.as_vec3() * 0.5)
        .min_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)))
}

/// Whether a pawn standing in `cell` digs `block` from within the mining reach: one column
/// either way in x and z, feet from one below to two above it.
fn is_stand_cell(block: BlockPos, cell: BlockPos) -> bool {
    let off = cell - block;
    off.x.abs() <= 1 && off.z.abs() <= 1 && (-1..=2).contains(&off.y)
}

/// Claims the nearest unclaimed exposed mark that routes to a stand cell, trying at most
/// [`MAX_ROUTE_ATTEMPTS`] routes, and returns the job that walks to it.
fn claim_nearest(
    pawn_id: PawnId,
    pose: Pose,
    marks: &mut MineMarks,
    grid: &VoxelGrid,
) -> Option<([i32; 3], Vec<BlockPos>)> {
    let start = feet_cell(pose.feet);
    let mut candidates: Vec<[i32; 3]> = marks
        .unclaimed()
        .filter(|&pos| is_exposed(grid, BlockPos::from_array(pos)))
        .collect();
    // Stable, so equal distances stay in key order.
    candidates.sort_by_key(|&pos| (BlockPos::from_array(pos) - start).length_squared());
    for pos in candidates.into_iter().take(MAX_ROUTE_ATTEMPTS) {
        let block = BlockPos::from_array(pos);
        let Some(route) = route(
            grid,
            start,
            |cell| is_stand_cell(block, cell),
            block,
            ROUTE_NODE_BUDGET,
        ) else {
            continue;
        };
        if marks.claim(pos, pawn_id) {
            return Some((pos, route));
        }
    }
    None
}

/// How to turn and walk from `pose` towards `to` for one tick.
pub fn steer(pose: Pose, to: Vec3) -> WalkStep {
    let offset = Vec2::new(to.x - pose.feet.x, to.z - pose.feet.z);
    if offset.length() < 1e-4 {
        return WalkStep {
            yaw_delta: 0.0,
            forward: 0.0,
        };
    }
    let wanted = offset.x.atan2(offset.y);
    let off_by = (wanted - pose.yaw + PI).rem_euclid(TAU) - PI;
    let most = TURN_RATE / crate::TICK_HZ as f32;
    WalkStep {
        yaw_delta: off_by.clamp(-most, most),
        forward: f32::from(off_by.abs() <= FACING_LIMIT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const WIDTH: i32 = 16;
    const ID: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn solid(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 1, None);
    }

    fn ground(width: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..width {
            for z in 0..width {
                solid(&mut grid, x, 0, z);
            }
        }
        grid
    }

    fn floor() -> VoxelGrid {
        ground(WIDTH)
    }

    /// Cuts a moat round the 3 by 3 platform centred on column `(x, z)` and puts a block on the
    /// platform's middle: a block no pawn can walk up to.
    fn island(grid: &mut VoxelGrid, x: i32, z: i32) -> [i32; 3] {
        for ix in x - 2..=x + 2 {
            for iz in z - 2..=z + 2 {
                if (ix - x).abs() == 2 || (iz - z).abs() == 2 {
                    grid.mutator().remove(cell(ix, 0, iz));
                }
            }
        }
        solid(grid, x, 1, z);
        [x, 1, z]
    }

    fn marks_on(positions: &[[i32; 3]]) -> MineMarks {
        let mut marks = MineMarks::default();
        for &pos in positions {
            marks.toggle(pos);
        }
        marks
    }

    /// The pose of a pawn standing at the centre of feet cell `(x, y, z)`, facing +Z.
    fn standing(x: i32, y: i32, z: i32) -> Pose {
        Pose {
            feet: Vec3::new(x as f32 + 0.5, y as f32, z as f32 + 0.5),
            yaw: 0.0,
        }
    }

    fn claimed_by(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(at, _)| *at == pos)
            .and_then(|(_, mark)| mark.claimed_by)
    }

    fn unclaimed(marks: &MineMarks) -> Vec<[i32; 3]> {
        marks.unclaimed().collect()
    }

    fn mine_target(job: &Job) -> Option<[i32; 3]> {
        match job {
            Job::Mine { mark, .. } => Some(*mark),
            Job::Idle => None,
        }
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let grid = floor();
        let mut marks = MineMarks::default();
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        let action = step(
            &mut job,
            &mut pawn,
            ID,
            standing(2, 1, 2),
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(job, Job::Idle);
    }

    /// A block at `(x, 1, z)` with solid blocks on its four sides and above, on the floor: no
    /// face is exposed, yet a stand cell such as `(x - 1, 2, z)` is reachable.
    fn bury(grid: &mut VoxelGrid, x: i32, z: i32) -> [i32; 3] {
        for (dx, dy, dz) in [
            (0, 0, 0),
            (-1, 0, 0),
            (1, 0, 0),
            (0, 0, -1),
            (0, 0, 1),
            (0, 1, 0),
        ] {
            solid(grid, x + dx, 1 + dy, z + dz);
        }
        [x, 1, z]
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        let mut lone_grid = floor();
        let lone = bury(&mut lone_grid, 6, 6);
        let mut lone_marks = marks_on(&[lone]);
        let (mut lone_job, mut lone_pawn) = (Job::default(), Pawn::default());
        let mut grid = floor();
        let buried: Vec<[i32; 3]> = [(6, 6), (6, 10), (10, 6), (10, 10)]
            .into_iter()
            .map(|(x, z)| bury(&mut grid, x, z))
            .collect();
        solid(&mut grid, 14, 1, 1);
        let open = [14, 1, 1];
        let mut marks = marks_on(&[buried.clone(), vec![open]].concat());
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        let alone = step(
            &mut lone_job,
            &mut lone_pawn,
            ID,
            standing(1, 1, 1),
            &mut lone_marks,
            &lone_grid,
        );
        step(
            &mut job,
            &mut pawn,
            ID,
            standing(1, 1, 1),
            &mut marks,
            &grid,
        );

        assert_eq!(alone, JobAction::Wait, "a buried block is not dug");
        assert_eq!(lone_job, Job::Idle);
        assert_eq!(unclaimed(&lone_marks), [lone]);
        assert_eq!(
            mine_target(&job),
            Some(open),
            "four nearer buried marks use no route attempt"
        );
        for pos in buried {
            assert_eq!(claimed_by(&marks, pos), None, "{pos:?}");
        }
        assert_eq!(claimed_by(&marks, open), Some(ID));
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let mut grid = floor();
        let cut_off = island(&mut grid, 6, 6);
        solid(&mut grid, 12, 1, 2);
        let reachable = [12, 1, 2];
        let mut marks = marks_on(&[cut_off, reachable]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        pawn.select_slot(3);

        let action = step(
            &mut job,
            &mut pawn,
            ID,
            standing(1, 1, 1),
            &mut marks,
            &grid,
        );

        assert_eq!(mine_target(&job), Some(reachable));
        assert_eq!(claimed_by(&marks, reachable), Some(ID));
        assert_eq!(claimed_by(&marks, cut_off), None);
        assert_eq!(unclaimed(&marks), [cut_off]);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
        assert_eq!(
            action,
            JobAction::Walk {
                to: Vec3::new(2.5, 1.0, 1.5)
            },
            "the first step of the way to the cell beside the block"
        );
    }

    #[test]
    fn the_nearest_mark_by_distance_from_the_feet_is_claimed_first() {
        let mut grid = floor();
        solid(&mut grid, 3, 1, 12);
        solid(&mut grid, 8, 1, 3);
        let mut marks = marks_on(&[[3, 1, 12], [8, 1, 3]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        step(
            &mut job,
            &mut pawn,
            ID,
            standing(2, 1, 2),
            &mut marks,
            &grid,
        );

        assert_eq!(mine_target(&job), Some([8, 1, 3]));
        assert_eq!(unclaimed(&marks), [[3, 1, 12]]);
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 3);
        let mark = [8, 1, 3];
        let mut marks = marks_on(&[mark]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let mut pose = standing(2, 1, 2);
        let mut walked = Vec::new();
        let mut dug = None;

        for _ in 0..30 {
            match step(&mut job, &mut pawn, ID, pose, &mut marks, &grid) {
                JobAction::Wait => {}
                JobAction::Walk { to } => {
                    walked.push(to);
                    pose.feet = to;
                }
                JobAction::Dig { block, aim } => {
                    dug = Some((block, aim));
                    break;
                }
            }
        }

        let expected: Vec<Vec3> = (3..=7)
            .map(|x| Vec3::new(x as f32 + 0.5, 1.0, 2.5))
            .collect();
        assert_eq!(
            walked, expected,
            "straight along the row, one cell at a time"
        );
        let (block, aim) = dug.expect("the pawn digs once it has arrived");
        assert_eq!(block, cell(8, 1, 3));
        assert!(
            (8.0..=9.0).contains(&aim.x)
                && (1.0..=2.0).contains(&aim.y)
                && (3.0..=4.0).contains(&aim.z),
            "the aim {aim} is on the block"
        );
        assert_eq!(job, Job::Idle, "a dig ends the job");
        assert_eq!(
            unclaimed(&marks),
            [mark],
            "the mark stays until the block goes"
        );
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let rows = [
            ("from the west", (7, 1, 2), Vec3::new(8.0, 1.5, 2.5)),
            ("from the south", (8, 1, 1), Vec3::new(8.5, 1.5, 2.0)),
            ("from on top", (8, 2, 2), Vec3::new(8.5, 2.0, 2.5)),
        ];

        for (name, (x, y, z), expected) in rows {
            let mut grid = floor();
            solid(&mut grid, 8, 1, 2);
            let mut marks = marks_on(&[[8, 1, 2]]);
            let (mut job, mut pawn) = (Job::default(), Pawn::default());

            let action = step(
                &mut job,
                &mut pawn,
                ID,
                standing(x, y, z),
                &mut marks,
                &grid,
            );

            assert_eq!(
                action,
                JobAction::Dig {
                    block: cell(8, 1, 2),
                    aim: expected
                },
                "{name}"
            );
        }
    }

    #[test]
    fn a_pawn_outside_the_stand_area_walks_before_it_digs() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 2);
        let mut marks = marks_on(&[[8, 1, 2]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        let action = step(
            &mut job,
            &mut pawn,
            ID,
            standing(6, 1, 2),
            &mut marks,
            &grid,
        );

        assert_eq!(
            action,
            JobAction::Walk {
                to: Vec3::new(7.5, 1.0, 2.5)
            },
            "two columns away is not a stand cell"
        );
        assert_eq!(claimed_by(&marks, [8, 1, 2]), Some(ID));
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            bx in -6..6_i32,
            by in 1..6_i32,
            bz in -6..6_i32,
            dx in -1..=1_i32,
            dy in -1..=2_i32,
            dz in -1..=1_i32,
        ) {
            let block = cell(bx, by, bz);
            let stand = block + cell(dx, dy, dz);
            let mut grid = VoxelGrid::new(16);
            grid.mutator().place(block, 1, None);
            grid.mutator().place(stand - cell(0, 1, 0), 1, None);
            prop_assume!(crate::routing::standable(&grid, stand));
            let mut marks = marks_on(&[block.to_array()]);
            let pose = Pose {
                feet: Vec3::new(stand.x as f32 + 0.5, stand.y as f32, stand.z as f32 + 0.5),
                yaw: 0.0,
            };
            let (mut job, mut pawn) = (Job::default(), Pawn::default());

            let action = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);

            match action {
                JobAction::Dig { block: dug, aim } => {
                    prop_assert_eq!(dug, block);
                    let eye = pose.feet + Vec3::Y * EYE_HEIGHT;
                    prop_assert!(
                        eye.distance(aim) <= MINE_REACH,
                        "eye {eye} to aim {aim} is out of reach"
                    );
                    let on_exposed_face = (0..3).any(|axis| {
                        let origin = [block.x, block.y, block.z][axis] as f32;
                        [(origin, -1), (origin + 1.0, 1)].into_iter().any(|(plane, outward)| {
                            let mut across = [0; 3];
                            across[axis] = outward;
                            let beyond = block + cell(across[0], across[1], across[2]);
                            (aim[axis] - plane).abs() < 1e-4
                                && !grid.is_solid_at(beyond)
                                && (0..3).filter(|&other| other != axis).all(|other| {
                                    let low = [block.x, block.y, block.z][other] as f32;
                                    (low - 1e-4..=low + 1.0 + 1e-4).contains(&aim[other])
                                })
                        })
                    });
                    prop_assert!(on_exposed_face, "aim {aim} is not on an exposed face of {block:?}");
                }
                other => prop_assert!(false, "a pawn on a stand cell digs, not {other:?}"),
            }
        }
    }

    #[test]
    fn a_waypoint_is_reached_within_the_arrive_radius_horizontally() {
        let rows = [
            ("0.3 m off and 0.5 m high", Vec3::new(0.3, 0.5, 0.0), 4.5),
            ("0.3 m off to the side", Vec3::new(0.0, 0.0, -0.3), 4.5),
            ("0.2 m off in both", Vec3::new(0.2, 0.0, 0.2), 4.5),
            ("0.4 m off", Vec3::new(0.4, 0.0, 0.0), 3.5),
            ("0.4 m off behind", Vec3::new(-0.4, 0.0, 0.0), 3.5),
        ];

        for (name, off, expected_x) in rows {
            let mut grid = floor();
            solid(&mut grid, 8, 1, 3);
            let mut marks = marks_on(&[[8, 1, 3]]);
            let (mut job, mut pawn) = (Job::default(), Pawn::default());
            step(
                &mut job,
                &mut pawn,
                ID,
                standing(2, 1, 2),
                &mut marks,
                &grid,
            );
            let pose = Pose {
                feet: Vec3::new(3.5, 1.0, 2.5) + off,
                yaw: 0.0,
            };

            let action = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);

            assert_eq!(
                action,
                JobAction::Walk {
                    to: Vec3::new(expected_x, 1.0, 2.5)
                },
                "{name}"
            );
        }
    }

    #[test]
    fn a_pawn_three_cells_above_the_block_walks_to_a_proper_stand_cell() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 2);
        for y in 1..=3 {
            solid(&mut grid, 7, y, 2);
        }
        for y in 1..=2 {
            solid(&mut grid, 6, y, 2);
        }
        solid(&mut grid, 5, 1, 2);
        let mut marks = marks_on(&[[8, 1, 2]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        let action = step(
            &mut job,
            &mut pawn,
            ID,
            standing(7, 4, 2),
            &mut marks,
            &grid,
        );

        assert_eq!(
            action,
            JobAction::Walk {
                to: Vec3::new(6.5, 3.0, 2.5)
            },
            "feet three above the block are outside the stand window"
        );
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 3);
        let mut marks = marks_on(&[[8, 1, 3]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let pose = standing(2, 1, 2);
        let walking = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);
        marks.toggle([8, 1, 3]);

        let after = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);

        assert!(matches!(walking, JobAction::Walk { .. }), "{walking:?}");
        assert_eq!(after, JobAction::Wait);
        assert_eq!(job, Job::Idle);
        assert_eq!(marks.iter().count(), 0);
    }

    #[test]
    fn a_mark_dug_by_another_pawn_releases_the_claim() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 3);
        solid(&mut grid, 14, 1, 14);
        let mut marks = marks_on(&[[8, 1, 3], [14, 1, 14]]);
        assert!(marks.claim([14, 1, 14], PawnId(1)));
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let pose = standing(2, 1, 2);
        step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);
        assert_eq!(claimed_by(&marks, [8, 1, 3]), Some(ID));
        grid.mutator().remove(cell(8, 1, 3));
        marks.block_removed([8, 1, 3]);

        let after = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(after, JobAction::Wait);
        assert_eq!(job, Job::Idle);
        assert_eq!(
            claimed_by(&marks, [14, 1, 14]),
            Some(PawnId(1)),
            "another pawn's claim is not touched"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 3);
        let mut marks = marks_on(&[[8, 1, 3]]);
        let pose = standing(2, 1, 2);
        let (mut first_job, mut first) = (Job::default(), Pawn::default());
        let (mut second_job, mut second) = (Job::default(), Pawn::default());
        step(&mut first_job, &mut first, ID, pose, &mut marks, &grid);

        let action = step(
            &mut second_job,
            &mut second,
            PawnId(1),
            pose,
            &mut marks,
            &grid,
        );

        assert_eq!(action, JobAction::Wait);
        assert_eq!(second_job, Job::Idle);
        assert_eq!(claimed_by(&marks, [8, 1, 3]), Some(ID));
        assert_eq!(mine_target(&first_job), Some([8, 1, 3]));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 3);
        let mut marks = marks_on(&[[8, 1, 3]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let pose = standing(2, 1, 2);
        let mut released_at = None;

        for call in 0..STALL_TICKS + 5 {
            let action = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);
            if job == Job::Idle {
                assert_eq!(action, JobAction::Wait);
                released_at = Some(call);
                break;
            }
            assert!(matches!(action, JobAction::Walk { .. }), "{action:?}");
        }

        let released_at = released_at.expect("a pawn that never moves gives up");
        assert!(
            (STALL_TICKS - 2..=STALL_TICKS + 2).contains(&released_at),
            "released after {released_at} calls"
        );
        assert!(marks.contains([8, 1, 3]), "the mark stays");
        assert_eq!(claimed_by(&marks, [8, 1, 3]), None, "but is free again");
    }

    #[test]
    fn progress_keeps_the_stall_guard_from_firing() {
        let mut grid = ground(24);
        solid(&mut grid, 20, 1, 3);
        let mut marks = marks_on(&[[20, 1, 3]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let mut pose = standing(1, 1, 2);

        for call in 0..STALL_TICKS * 3 {
            let action = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);
            let JobAction::Walk { to } = action else {
                panic!("call {call}: {action:?}");
            };
            let toward = Vec3::new(to.x - pose.feet.x, 0.0, to.z - pose.feet.z);
            pose.feet += toward.normalize_or_zero() * toward.length().min(0.02);
        }

        assert_eq!(mine_target(&job), Some([20, 1, 3]));
        assert!(pose.feet.x > 4.0, "the pawn kept walking: {}", pose.feet);
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 3);
        let mut marks = marks_on(&[[8, 1, 3]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let pose = standing(2, 1, 2);
        let walking = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);
        assert_eq!(
            walking,
            JobAction::Walk {
                to: Vec3::new(3.5, 1.0, 2.5)
            }
        );
        grid.mutator().remove(cell(3, 0, 2));

        let after = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(after, JobAction::Wait);
        assert_eq!(job, Job::Idle);
        assert!(marks.contains([8, 1, 3]), "the mark stays");
        assert_eq!(claimed_by(&marks, [8, 1, 3]), None);
    }

    /// A 40 by 40 floor with `islands` cut-off marks near the pawn's start at `(1, 1, 1)` and one
    /// reachable mark far beyond them; returns the grid and every mark, nearest first.
    fn islands_then_a_reachable_mark(islands: usize) -> (VoxelGrid, Vec<[i32; 3]>) {
        let mut grid = ground(40);
        let mut marks: Vec<[i32; 3]> = (0..islands)
            .map(|i| island(&mut grid, 4, 4 + 6 * i as i32))
            .collect();
        solid(&mut grid, 36, 1, 36);
        marks.push([36, 1, 36]);
        (grid, marks)
    }

    #[test]
    fn four_unreachable_marks_use_up_the_tick_and_the_rest_wait() {
        let (grid, positions) = islands_then_a_reachable_mark(4);
        let mut marks = marks_on(&positions);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        let action = step(
            &mut job,
            &mut pawn,
            ID,
            standing(1, 1, 1),
            &mut marks,
            &grid,
        );

        assert_eq!(
            action,
            JobAction::Wait,
            "the fifth mark is not tried this tick"
        );
        assert_eq!(job, Job::Idle);
        assert_eq!(unclaimed(&marks).len(), 5);
    }

    #[test]
    fn a_mark_reached_on_the_fourth_attempt_is_claimed() {
        let (grid, positions) = islands_then_a_reachable_mark(3);
        let mut marks = marks_on(&positions);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        step(
            &mut job,
            &mut pawn,
            ID,
            standing(1, 1, 1),
            &mut marks,
            &grid,
        );

        assert_eq!(mine_target(&job), Some([36, 1, 36]));
        assert_eq!(claimed_by(&marks, [36, 1, 36]), Some(ID));
    }

    fn target_at(angle: f32) -> Vec3 {
        Vec3::new(angle.sin() * 5.0, 1.0, angle.cos() * 5.0)
    }

    fn facing(yaw: f32) -> Pose {
        Pose {
            feet: Vec3::new(0.0, 1.0, 0.0),
            yaw,
        }
    }

    fn most_per_tick() -> f32 {
        TURN_RATE / crate::TICK_HZ as f32
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let rows = [
            ("far to the right", 0.0, 0.5, most_per_tick()),
            ("far to the left", 0.0, -0.5, -most_per_tick()),
            ("directly behind", 0.0, 3.0, most_per_tick()),
            ("a little to the right", 0.0, 0.05, 0.05),
            ("a little to the left", 0.0, -0.02, -0.02),
            (
                "across the wrap",
                3.1,
                -3.1,
                2.0 * std::f32::consts::PI - 6.2,
            ),
            ("already aimed", 0.7, 0.7, 0.0),
        ];

        for (name, yaw, angle, expected) in rows {
            let walk = steer(facing(yaw), target_at(angle));

            assert!(
                (walk.yaw_delta - expected).abs() < 1e-4,
                "{name}: turned {} not {expected}",
                walk.yaw_delta
            );
        }
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let rows = [
            ("dead ahead", 0.0, 1.0),
            ("28 degrees right", 0.5, 1.0),
            ("57 degrees left", -1.0, 1.0),
            ("63 degrees right", 1.1, 0.0),
            ("69 degrees left", -1.2, 0.0),
            ("behind", 3.0, 0.0),
        ];

        for (name, angle, forward) in rows {
            let walk = steer(facing(0.0), target_at(angle));

            assert_eq!(walk.forward, forward, "{name}");
        }
    }

    #[test]
    fn steer_ignores_height_and_a_target_underfoot_does_not_turn() {
        let level = steer(facing(0.0), Vec3::new(0.0, 1.0, 5.0));
        let above = steer(facing(0.0), Vec3::new(0.0, 9.0, 5.0));
        let underfoot = steer(facing(0.4), Vec3::new(0.0, 1.0, 0.0));

        assert_eq!(level, above);
        assert_eq!(underfoot.yaw_delta, 0.0);
        assert!(underfoot.forward.is_finite());
    }

    /// Steps a pawn, moving it onto each waypoint it is sent to, until it digs; the block it
    /// dug and the feet it dug from.
    fn walk_until_dig(
        job: &mut Job,
        pawn: &mut Pawn,
        mut pose: Pose,
        marks: &mut MineMarks,
        grid: &VoxelGrid,
    ) -> Option<(BlockPos, Vec3)> {
        for _ in 0..80 {
            match step(job, pawn, ID, pose, marks, grid) {
                JobAction::Wait => {}
                JobAction::Walk { to } => pose.feet = to,
                JobAction::Dig { block, .. } => return Some((block, pose.feet)),
            }
        }
        None
    }

    #[test]
    fn marks_at_the_edge_of_the_ground_are_dug_from_cells_on_the_ground() {
        let mut grid = floor();
        solid(&mut grid, 0, 1, 0);
        solid(&mut grid, 0, 1, 7);
        let mut marks = marks_on(&[[0, 1, 0], [0, 1, 7]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        let mut pose = standing(5, 1, 5);
        let mut dug = Vec::new();

        for _ in 0..2 {
            let (block, from) = walk_until_dig(&mut job, &mut pawn, pose, &mut marks, &grid)
                .expect("the pawn digs the edge block");
            grid.mutator().remove(block);
            marks.block_removed(block.to_array());
            pose.feet = from;
            dug.push((block, feet_cell(from)));
        }

        assert_eq!(dug.len(), 2);
        for (block, from) in dug {
            assert!(
                from.x >= 0 && from.z >= 0 && from.y == 1,
                "{block:?} dug from {from:?}, off the ground"
            );
            assert!(
                crate::routing::standable(&floor(), from),
                "{from:?} is not a place to stand"
            );
        }
    }

    #[test]
    fn a_ground_level_mark_is_dug_from_the_surface() {
        let grid = floor();
        let mut marks = marks_on(&[[4, 0, 4]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());

        let dug = walk_until_dig(&mut job, &mut pawn, standing(1, 1, 1), &mut marks, &grid);

        let (block, from) = dug.expect("the pawn digs the ground block");
        let from = feet_cell(from);
        assert_eq!(block, cell(4, 0, 4));
        assert_eq!(from.y, 1);
        assert!((0..WIDTH).contains(&from.x) && (0..WIDTH).contains(&from.z));
    }

    #[test]
    fn steer_takes_the_short_way_round_the_yaw_wrap() {
        let walk = steer(facing(3.0), target_at(-3.0));

        assert!(
            (walk.yaw_delta - most_per_tick()).abs() < 1e-6,
            "turned {} not the clamped +{}",
            walk.yaw_delta,
            most_per_tick()
        );
        assert_eq!(
            walk.forward, 1.0,
            "0.28 rad off is within the 60 degree rule"
        );
    }

    #[test]
    fn steer_gives_the_same_turn_for_yaws_beyond_a_full_turn() {
        let tau = std::f32::consts::TAU;
        for bearing in [1.0_f32, -2.0, 0.05] {
            for (yaw, wrapped) in [(7.0, 7.0 - tau), (-7.0, -7.0 + tau)] {
                let beyond = steer(facing(yaw), target_at(bearing));
                let within = steer(facing(wrapped), target_at(bearing));

                assert!(
                    (beyond.yaw_delta - within.yaw_delta).abs() < 1e-4,
                    "yaw {yaw}, bearing {bearing}: {} vs {}",
                    beyond.yaw_delta,
                    within.yaw_delta
                );
                assert_eq!(
                    beyond.forward, within.forward,
                    "yaw {yaw}, bearing {bearing}"
                );
            }
        }
    }

    #[test]
    fn the_stall_guard_fires_after_exactly_the_stall_ticks_without_progress() {
        let mut guard = StallGuard::default();
        guard.stalled(2.0);

        for call in 1..STALL_TICKS {
            assert!(!guard.stalled(2.0), "fired early at call {call}");
        }

        assert!(guard.stalled(2.0));
    }

    #[test]
    fn progress_of_no_more_than_the_epsilon_does_not_count() {
        let mut guard = StallGuard::default();
        guard.stalled(1.0);
        let barely = 1.0 - PROGRESS_EPSILON;

        for call in 1..STALL_TICKS {
            assert!(!guard.stalled(barely), "fired early at call {call}");
        }

        assert!(guard.stalled(barely), "the barely-closer distance reset it");
    }

    #[test]
    fn steady_progress_never_stalls_the_guard() {
        let mut guard = StallGuard::default();

        for call in 0..1000 {
            let distance = 100.0 - 0.01 * call as f32;
            assert!(!guard.stalled(distance), "fired at call {call}");
        }
    }

    #[test]
    fn the_dig_aim_is_chosen_from_the_eye_height_above_the_feet() {
        let mut grid = floor();
        solid(&mut grid, 8, 1, 2);
        let mut marks = marks_on(&[[8, 1, 2]]);
        let (mut job, mut pawn) = (Job::default(), Pawn::default());
        // An eye 1.15 m above feet at 1.5 is at 2.65, nearer the top face than the west
        // one; below 2.5 the west face would be nearer.
        let pose = Pose {
            feet: Vec3::new(7.5, 1.5, 2.5),
            yaw: 0.0,
        };

        let action = step(&mut job, &mut pawn, ID, pose, &mut marks, &grid);

        assert_eq!(
            action,
            JobAction::Dig {
                block: cell(8, 1, 2),
                aim: Vec3::new(8.5, 2.0, 2.5)
            }
        );
    }

    #[test]
    fn the_nearest_mark_is_measured_from_the_feet_in_every_direction() {
        let rows = [
            (
                "nearer on the far side",
                [4, 1, 10],
                [13, 1, 10],
                [13, 1, 10],
            ),
            ("nearer on the low side", [3, 1, 10], [8, 1, 10], [8, 1, 10]),
            ("nearer in z", [10, 1, 3], [10, 1, 8], [10, 1, 8]),
        ];

        for (name, first, second, nearest) in rows {
            let mut grid = ground(24);
            solid(&mut grid, first[0], first[1], first[2]);
            solid(&mut grid, second[0], second[1], second[2]);
            let mut marks = marks_on(&[first, second]);
            let (mut job, mut pawn) = (Job::default(), Pawn::default());

            step(
                &mut job,
                &mut pawn,
                ID,
                standing(10, 1, 10),
                &mut marks,
                &grid,
            );

            assert_eq!(mine_target(&job), Some(nearest), "{name}");
        }
    }

    #[test]
    fn steer_aims_from_the_feet_whatever_the_quadrant() {
        let most = most_per_tick();
        let feet_rows = [
            Vec3::new(5.0, 1.0, 5.0),
            Vec3::new(-7.0, 1.0, -3.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let bearings = [0.05_f32, -0.05, 0.3, -0.3, 1.2, -1.2, 2.0, -2.0, 3.0, -3.0];

        for feet in feet_rows {
            for bearing in bearings {
                let to = feet + Vec3::new(bearing.sin() * 5.0, 0.0, bearing.cos() * 5.0);

                let walk = steer(Pose { feet, yaw: 0.0 }, to);

                assert!(
                    (walk.yaw_delta - bearing.clamp(-most, most)).abs() < 1e-3,
                    "feet {feet}, bearing {bearing}: turned {}",
                    walk.yaw_delta
                );
                assert_eq!(
                    walk.forward,
                    f32::from(bearing.abs() <= FACING_LIMIT),
                    "feet {feet}, bearing {bearing}"
                );
            }
        }
    }

    #[test]
    fn steer_treats_a_target_under_a_tenth_of_a_millimetre_as_underfoot() {
        let at_the_limit = steer(facing(0.0), Vec3::new(1e-4, 1.0, 0.0));
        let under = steer(facing(0.0), Vec3::new(0.9e-4, 1.0, 0.0));

        assert!(at_the_limit.yaw_delta > 0.0, "{at_the_limit:?}");
        assert_eq!(under.yaw_delta, 0.0);
        assert_eq!(under.forward, 0.0);
    }
}
