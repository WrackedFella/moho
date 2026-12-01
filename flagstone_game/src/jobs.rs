//! What a pawn does when nobody possesses it: take a marked block, walk to it and dig it.
//!
//! The job loop reads the marks, the grid and the pawn's pose and produces a walk step or a
//! dig; the caller applies them through the pawn's own actions (ADR-0021). Nothing here moves
//! a body or touches the grid.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::colony::MineMarks;
use crate::pawn::{Pawn, PawnId};

/// How close, horizontally, the feet must come to a waypoint's centre to have reached it.
pub const ARRIVE_RADIUS: f32 = 0.35;

/// Ticks without progress toward a waypoint after which a walk is given up.
pub const STALL_TICKS: u32 = 120;

/// The fastest a pawn turns, in radians per second: one full turn per second.
pub const TURN_RATE: f32 = std::f32::consts::TAU;

/// The most route searches an idle pawn starts in one tick.
pub const MAX_ROUTE_ATTEMPTS_PER_TICK: usize = 4;

/// Where a pawn is: the cell-space feet, the eye the dig starts from and the facing.
///
/// `yaw` is the simulation's: `0` faces `+Z` and a positive turn goes toward `+X`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: Vec3,
    pub eye: Vec3,
    pub yaw: f32,
}

/// Counts the ticks a walk has made no progress toward its waypoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StallGuard {
    ticks_without_progress: u32,
}

/// What a pawn is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Idle,
    /// Walking `route` to dig the block at `mark`, now heading for `route[next]`.
    Mine {
        mark: [i32; 3],
        route: Vec<BlockPos>,
        next: usize,
        stall: StallGuard,
    },
}

/// What the pawn does this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobAction {
    /// Nothing: stay where it is.
    Wait,
    /// Walk toward `to`, the centre of the current waypoint's cell.
    Walk { to: Vec3 },
    /// Dig `block` by casting from the eye toward `aim`, the centre of its exposed face
    /// nearest the eye.
    Dig { block: BlockPos, aim: Vec3 },
}

/// The turn and walk one tick asks of the character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkStep {
    /// Radians to add to the yaw this tick; positive turns toward `+X` from `+Z`.
    pub yaw_delta: f32,
    /// `1.0` to walk at full speed, `0.0` to turn on the spot.
    pub forward: f32,
}

/// Whether a pawn standing with its feet in `cell` can dig the block at `block` from there:
/// `cell` is standable, within one column of the block in x and z, with the feet from one
/// below to two above the block's cell. Every such cell is inside the mining reach.
pub fn is_stand_cell(_grid: &VoxelGrid, _block: BlockPos, _cell: BlockPos) -> bool {
    todo!("SG-F4-03: stand cells")
}

/// Runs one tick of `pawn`'s job: claims a mark when idle, follows the route when mining,
/// and releases the claim when the mark is gone, a waypoint cannot be stood on or the walk
/// has stalled.
pub fn step(
    _id: PawnId,
    _pawn: &mut Pawn,
    _pose: Pose,
    _marks: &mut MineMarks,
    _grid: &VoxelGrid,
) -> JobAction {
    todo!("SG-F4-03: the job loop")
}

/// The turn and walk that bring a pawn at `pose` toward `to`: turn at [`TURN_RATE`] (clamped
/// to one tick's worth), walk only once the target is within 60 degrees of straight ahead.
pub fn steer(_pose: Pose, _to: Vec3) -> WalkStep {
    todo!("SG-F4-03: steering")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICK_HZ;
    use crate::pawn::{MINE_REACH, TOOL_SLOT};
    use crate::selection::PAWN_HALF_EXTENTS;
    use crate::tools::STARTING_TOOL;
    use proptest::prelude::*;

    const EYE_HEIGHT: f32 = PAWN_HALF_EXTENTS.y;
    const WALK_SPEED: f32 = 4.0;
    const ME: PawnId = PawnId(0);

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// A one-block floor at `y = 0` over 16 by 16: pawns stand in the cells at `y = 1`, with
    /// their feet at `y = 1.0`.
    fn floor() -> Vec<BlockPos> {
        (0..16)
            .flat_map(|x| (0..16).map(move |z| cell(x, 0, z)))
            .collect()
    }

    fn pose(feet: Vec3) -> Pose {
        Pose {
            feet,
            eye: feet + Vec3::Y * EYE_HEIGHT,
            yaw: 0.0,
        }
    }

    /// The feet of a pawn standing at the middle of `at`.
    fn standing_in(at: BlockPos) -> Vec3 {
        Vec3::new(at.x as f32 + 0.5, at.y as f32, at.z as f32 + 0.5)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    /// The floor, whatever else is built on it, the marks, and one pawn.
    struct Rig {
        grid: VoxelGrid,
        marks: MineMarks,
        pawn: Pawn,
    }

    impl Rig {
        fn new(built: &[BlockPos], marked: &[[i32; 3]]) -> Self {
            let mut grid = VoxelGrid::new(16);
            for &pos in floor().iter().chain(built) {
                grid.mutator().place(pos, 1, None);
            }
            let mut marks = MineMarks::default();
            for &pos in marked {
                marks.toggle(pos);
            }
            Self {
                grid,
                marks,
                pawn: Pawn::default(),
            }
        }

        fn step_as(&mut self, id: PawnId, at: Pose) -> JobAction {
            step(id, &mut self.pawn, at, &mut self.marks, &self.grid)
        }

        fn step_at(&mut self, feet: Vec3) -> JobAction {
            self.step_as(ME, pose(feet))
        }

        fn claimed_by(&self, mark: [i32; 3]) -> Option<PawnId> {
            self.marks
                .iter()
                .find(|(pos, _)| *pos == mark)
                .and_then(|(_, state)| state.claimed_by)
        }

        /// Starts the job of digging `mark` along `route` as if it had been claimed.
        fn mining(&mut self, mark: [i32; 3], route: Vec<BlockPos>) {
            assert!(self.marks.claim(mark, ME), "the mark is free to claim");
            self.pawn.job = Job::Mine {
                mark,
                route,
                next: 0,
                stall: StallGuard::default(),
            };
        }
    }

    const NEAR: [i32; 3] = [6, 1, 1];
    const START: BlockPos = BlockPos::new(1, 1, 1);

    fn start_feet() -> Vec3 {
        standing_in(START)
    }

    #[test]
    fn no_marks_leaves_the_pawn_waiting() {
        let mut rig = Rig::new(&[], &[]);

        let action = rig.step_at(start_feet());

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
    }

    #[test]
    fn a_mark_with_no_exposed_face_is_not_claimed() {
        // (6, 1, 6) under a plus of blocks and the floor: (5, 1, 5) is a reachable stand cell
        // for it, so only an exposed-face check keeps it unclaimed.
        let plus = [
            cell(6, 1, 6),
            cell(5, 1, 6),
            cell(7, 1, 6),
            cell(6, 1, 5),
            cell(6, 1, 7),
            cell(6, 2, 6),
        ];
        let buried = [6, 1, 6];
        let mut rig = Rig::new(&plus, &[buried]);

        let action = rig.step_at(standing_in(cell(1, 1, 6)));

        assert_eq!(action, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert_eq!(rig.claimed_by(buried), None);

        let on_the_side = [5, 1, 6];
        rig.marks.toggle(on_the_side);

        rig.step_at(standing_in(cell(1, 1, 6)));

        assert_eq!(
            rig.claimed_by(on_the_side),
            Some(ME),
            "the buried one was skipped"
        );
        assert_eq!(rig.claimed_by(buried), None);
    }

    #[test]
    fn an_idle_pawn_claims_the_nearest_reachable_mark_and_equips_the_tool() {
        let built = [cell(6, 1, 1), cell(12, 1, 1), cell(2, 4, 1)];
        let floating = [2, 4, 1];
        let far = [12, 1, 1];
        let mut rig = Rig::new(&built, &[floating, NEAR, far]);
        rig.pawn.select_slot(3);
        assert_eq!(rig.pawn.equipped_tool, None);

        rig.step_at(start_feet());

        assert_eq!(rig.claimed_by(NEAR), Some(ME));
        assert_eq!(rig.claimed_by(far), None, "one mark at a time");
        assert_eq!(rig.claimed_by(floating), None, "closer, but no way to it");
        assert_eq!(rig.pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(rig.pawn.selected_slot, TOOL_SLOT);
        let Job::Mine { mark, route, .. } = &rig.pawn.job else {
            panic!("the pawn took a job: {:?}", rig.pawn.job);
        };
        assert_eq!(*mark, NEAR);
        assert_eq!(route.first(), Some(&START));
        assert_eq!(
            route.last(),
            Some(&cell(5, 1, 1)),
            "the nearest cell to dig from"
        );
    }

    #[test]
    fn the_pawn_walks_the_waypoints_then_digs_from_the_stand_cell() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());
        let mut walked_to = Vec::new();

        for x in 1..=4 {
            let action = rig.step_at(standing_in(cell(x, 1, 1)));
            let JobAction::Walk { to } = action else {
                panic!("expected a walk from x = {x}, got {action:?}");
            };
            walked_to.push(to);
        }
        let at_the_stand_cell = rig.step_at(standing_in(cell(5, 1, 1)));

        for (to, x) in walked_to.iter().zip(2..=5) {
            let expected = standing_in(cell(x, 1, 1));
            assert!(
                near(to.x, expected.x) && near(to.z, expected.z),
                "heading for the centre of ({x}, 1, 1), got {to}"
            );
            assert!((1.0..=2.0).contains(&to.y), "at feet level: {to}");
        }
        let JobAction::Dig { block, .. } = at_the_stand_cell else {
            panic!("expected a dig, got {at_the_stand_cell:?}");
        };
        assert_eq!(block, cell(6, 1, 1));
    }

    #[test]
    fn the_dig_aims_at_the_exposed_face_nearest_the_eye() {
        let block = cell(6, 1, 1);
        let cases = [
            (
                "west of it",
                cell(5, 1, 1),
                vec![],
                Vec3::new(6.0, 1.5, 1.5),
            ),
            (
                "on top of it",
                cell(6, 2, 1),
                vec![],
                Vec3::new(6.5, 2.0, 1.5),
            ),
            (
                "south of it",
                cell(6, 1, 3),
                vec![],
                Vec3::new(6.5, 1.5, 2.0),
            ),
            (
                "south of it, behind a wall",
                cell(6, 1, 3),
                vec![cell(6, 1, 2)],
                Vec3::new(6.5, 2.0, 1.5),
            ),
        ];

        for (name, stand, extra, expected) in cases {
            let mut built = vec![block];
            built.extend(extra);
            let mut rig = Rig::new(&built, &[NEAR]);
            rig.mining(NEAR, vec![stand]);

            let action = rig.step_at(standing_in(stand));

            let JobAction::Dig { block: dug, aim } = action else {
                panic!("{name}: expected a dig, got {action:?}");
            };
            assert_eq!(dug, block, "{name}");
            assert!(
                aim.distance(expected) < 1e-4,
                "{name}: aimed at {aim}, wanted {expected}"
            );
        }
    }

    proptest! {
        #[test]
        fn every_stand_cell_is_within_the_mining_reach(
            block in (0..14i32, 1..4i32, 0..14i32),
            offset in (-3..=3i32, -3..=4i32, -3..=3i32),
            bumps in proptest::collection::vec((0..14i32, 1..=3i32, 0..14i32), 0..12),
        ) {
            let block = cell(block.0, block.1, block.2);
            let at = cell(block.x + offset.0, block.y + offset.1, block.z + offset.2);
            let mut rig = Rig::new(&[], &[]);
            for (x, y, z) in bumps {
                rig.grid.mutator().place(cell(x, y, z), 1, None);
            }
            rig.grid.mutator().place(block, 1, None);

            let stands = is_stand_cell(&rig.grid, block, at);

            let in_the_box = offset.0.abs() <= 1 && offset.2.abs() <= 1 && (-1..=2).contains(&offset.1);
            prop_assert_eq!(stands, in_the_box && crate::routing::standable(&rig.grid, at));
            if stands {
                let eye = standing_in(at) + Vec3::Y * EYE_HEIGHT;
                let centre = Vec3::new(block.x as f32 + 0.5, block.y as f32 + 0.5, block.z as f32 + 0.5);
                prop_assert!(
                    eye.distance(centre) <= MINE_REACH,
                    "{at} digs {block} from {} away", eye.distance(centre)
                );
            }
        }
    }

    #[test]
    fn a_cancelled_mark_releases_the_pawn_mid_walk() {
        let gone: [(&str, fn(&mut Rig)); 2] = [
            ("cancelled by the player", |rig| {
                rig.marks.toggle(NEAR);
            }),
            ("dug by another pawn", |rig| {
                rig.grid.mutator().remove(cell(6, 1, 1));
                rig.marks.block_removed(NEAR);
            }),
        ];

        for (name, make_it_go) in gone {
            let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
            rig.step_at(start_feet());
            let walking = rig.step_at(standing_in(cell(2, 1, 1)));
            assert!(
                matches!(walking, JobAction::Walk { .. }),
                "{name}: {walking:?}"
            );

            make_it_go(&mut rig);
            let after = rig.step_at(standing_in(cell(3, 1, 1)));

            assert_eq!(after, JobAction::Wait, "{name}");
            assert_eq!(rig.pawn.job, Job::Idle, "{name}");
            assert!(!rig.marks.contains(NEAR), "{name}: the mark stays gone");
        }
    }

    #[test]
    fn at_most_the_route_attempt_cap_of_unreachable_marks_is_tried_per_tick() {
        let unreachable = [[1, 4, 1], [3, 4, 1], [2, 4, 0], [2, 4, 2], [0, 4, 1]];
        assert!(unreachable.len() > MAX_ROUTE_ATTEMPTS_PER_TICK);
        let mut built: Vec<BlockPos> = unreachable.iter().map(|&[x, y, z]| cell(x, y, z)).collect();
        built.push(cell(6, 1, 1));
        let mut marked = unreachable.to_vec();
        marked.push(NEAR);
        let mut rig = Rig::new(&built, &marked);

        let first = rig.step_at(start_feet());

        assert_eq!(first, JobAction::Wait, "the cap ends the first tick");
        assert_eq!(
            rig.claimed_by(NEAR),
            None,
            "the reachable mark is not reached yet"
        );
        assert_eq!(rig.pawn.job, Job::Idle);

        let mut claimed_after = None;
        for tick in 2..=4 {
            rig.step_at(start_feet());
            if rig.claimed_by(NEAR) == Some(ME) {
                claimed_after = Some(tick);
                break;
            }
        }

        assert!(
            claimed_after.is_some(),
            "later ticks reach the reachable mark"
        );
    }

    #[test]
    fn a_claimed_mark_is_not_offered_to_a_second_pawn() {
        let built = [cell(6, 1, 1), cell(12, 1, 1)];
        let other = [12, 1, 1];
        let mut rig = Rig::new(&built, &[NEAR]);
        assert!(rig.marks.claim(NEAR, PawnId(1)));

        let alone = rig.step_as(ME, pose(start_feet()));

        assert_eq!(alone, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert_eq!(
            rig.claimed_by(NEAR),
            Some(PawnId(1)),
            "the first claim stands"
        );

        rig.marks.toggle(other);
        rig.step_as(ME, pose(start_feet()));

        assert_eq!(
            rig.claimed_by(other),
            Some(ME),
            "the free mark is taken instead"
        );
        assert_eq!(rig.claimed_by(NEAR), Some(PawnId(1)));
    }

    #[test]
    fn a_stalled_walk_releases_the_claim_and_keeps_the_mark() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());
        let mut held = 1;

        while matches!(rig.pawn.job, Job::Mine { .. }) && held < STALL_TICKS + 20 {
            rig.step_at(start_feet());
            held += 1;
        }

        assert_eq!(rig.pawn.job, Job::Idle, "released after {held} ticks");
        assert!(
            held.abs_diff(STALL_TICKS) <= 3,
            "released after {held} ticks, not about {STALL_TICKS}"
        );
        assert!(rig.marks.contains(NEAR), "the mark stays");
        assert_eq!(rig.claimed_by(NEAR), None, "but no pawn holds it");
    }

    #[test]
    fn a_walk_that_makes_progress_is_never_stalled() {
        let far = [14, 1, 1];
        let mut rig = Rig::new(&[cell(14, 1, 1)], &[far]);
        let mut feet = start_feet();
        let step_length = WALK_SPEED / TICK_HZ as f32;
        let mut ticks = 0;

        let dug = loop {
            ticks += 1;
            assert!(ticks < 400, "never arrived");
            match rig.step_at(feet) {
                JobAction::Walk { to } => {
                    let toward = Vec3::new(to.x - feet.x, 0.0, to.z - feet.z);
                    feet += toward.clamp_length_max(step_length);
                }
                JobAction::Dig { block, .. } => break block,
                JobAction::Wait => panic!("gave up after {ticks} ticks at {feet}"),
            }
        };

        assert_eq!(dug, cell(14, 1, 1));
        assert!(
            ticks > STALL_TICKS,
            "the walk outlasted the stall limit: {ticks} ticks"
        );
    }

    #[test]
    fn a_waypoint_that_stops_being_standable_releases_the_claim() {
        let mut rig = Rig::new(&[cell(6, 1, 1)], &[NEAR]);
        rig.step_at(start_feet());

        rig.grid.mutator().remove(cell(2, 0, 1));
        let after = rig.step_at(start_feet());

        assert_eq!(after, JobAction::Wait);
        assert_eq!(rig.pawn.job, Job::Idle);
        assert!(rig.marks.contains(NEAR), "the mark stays");
        assert_eq!(rig.claimed_by(NEAR), None);
    }

    /// One tick's turn at the full rate.
    const MAX_TURN: f32 = TURN_RATE / TICK_HZ as f32;

    fn facing(yaw: f32) -> Pose {
        Pose {
            feet: Vec3::ZERO,
            eye: Vec3::Y * EYE_HEIGHT,
            yaw,
        }
    }

    /// A point `distance` away on the bearing `angle`, `0` being `+Z` and positive toward `+X`.
    fn bearing(angle: f32, distance: f32) -> Vec3 {
        Vec3::new(angle.sin() * distance, 0.0, angle.cos() * distance)
    }

    #[test]
    fn steer_turns_toward_the_target_no_faster_than_the_turn_rate() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let nearly_ahead = 0.05;

        let right = steer(facing(0.0), bearing(quarter, 5.0));
        let left = steer(facing(0.0), bearing(-quarter, 5.0));
        let behind_right = steer(facing(0.0), bearing(170f32.to_radians(), 5.0));
        let wrapping = steer(facing(3.0), bearing(-3.0, 5.0));
        let small = steer(facing(0.0), bearing(nearly_ahead, 5.0));
        let small_from_a_heading = steer(facing(1.0), bearing(1.0 - nearly_ahead, 5.0));

        assert!(near(right.yaw_delta, MAX_TURN), "{right:?} vs {MAX_TURN}");
        assert!(near(left.yaw_delta, -MAX_TURN), "{left:?}");
        assert!(near(behind_right.yaw_delta, MAX_TURN), "{behind_right:?}");
        assert!(
            near(wrapping.yaw_delta, MAX_TURN),
            "the short way round from 3.0 to -3.0 is up through pi: {wrapping:?}"
        );
        assert!(
            near(small.yaw_delta, nearly_ahead),
            "turns exactly onto it: {small:?}"
        );
        assert!(
            near(small_from_a_heading.yaw_delta, -nearly_ahead),
            "{small_from_a_heading:?}"
        );
    }

    #[test]
    fn steer_walks_only_when_facing_the_target() {
        let sixty = 60f32.to_radians();

        let ahead = steer(facing(0.0), bearing(0.0, 5.0));
        let just_inside = steer(facing(0.0), bearing(sixty - 0.02, 5.0));
        let just_outside = steer(facing(0.0), bearing(sixty + 0.02, 5.0));
        let to_the_left = steer(facing(0.0), bearing(-(sixty + 0.02), 5.0));
        let behind = steer(facing(0.0), bearing(std::f32::consts::PI - 0.1, 5.0));

        assert!(near(ahead.forward, 1.0), "{ahead:?}");
        assert!(near(just_inside.forward, 1.0), "{just_inside:?}");
        assert!(near(just_outside.forward, 0.0), "{just_outside:?}");
        assert!(near(to_the_left.forward, 0.0), "{to_the_left:?}");
        assert!(near(behind.forward, 0.0), "{behind:?}");
    }
}
