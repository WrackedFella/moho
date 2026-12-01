//! Cover for an enemy under fire: choosing a free cover point, and checking that a tagged
//! point works as cover against the player right now.

use glam::Vec3;
use moho_physics::PhysicsWorld;

use crate::brain::{CoverOffer, EnemyTuning, flat_distance};
use crate::shot::{ShotRay, resolve_shot};
use crate::tag::SurfaceTag;

const STEP_PAST_CHARACTER: f32 = 0.01;
/// How far below a chase goal `floor_below` looks for the floor, in metres.
const FLOOR_PROBE_RANGE: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Threat {
    pub eye: Vec3,
    pub aim: Vec3,
}

/// The nearest of `points` within `range` metres of `from` that is not in `taken` and that
/// `accepts`; ties go to the lower index.
pub fn pick(
    points: &[Vec3],
    taken: &[usize],
    from: Vec3,
    range: f32,
    accepts: impl Fn(usize) -> bool,
) -> Option<CoverOffer> {
    let mut candidates: Vec<(usize, Vec3, f32)> = points
        .iter()
        .copied()
        .enumerate()
        .map(|(index, point)| (index, point, flat_distance(from, point)))
        .filter(|&(index, _, distance)| distance <= range && !taken.contains(&index))
        .collect();
    // Stable sort keeps ties in index order; `accepts` may cast rays, so it runs only
    // until the nearest acceptable point is found.
    candidates.sort_by(|a, b| a.2.total_cmp(&b.2));
    candidates
        .into_iter()
        .find(|&(index, _, _)| accepts(index))
        .map(|(index, position, _)| CoverOffer { index, position })
}

/// The enemy and the threat a cover search is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seeker {
    /// Where the enemy stands.
    pub from: Vec3,
    pub threat: Threat,
    /// Metres from a firing position to the enemy's eye there.
    pub enemy_eye: f32,
}

/// The nearest free firing position among `points` for `seeker`: a point the player cannot
/// see an enemy's body at, from which the enemy can shoot the player, and that `reaches`
/// says the enemy can walk to.
pub fn offer(
    world: &PhysicsWorld,
    points: &[Vec3],
    taken: &[usize],
    seeker: Seeker,
    tuning: &EnemyTuning,
    reaches: impl Fn(Vec3) -> bool,
) -> Option<CoverOffer> {
    let Seeker {
        from,
        threat,
        enemy_eye,
    } = seeker;
    let _ = &reaches;
    pick(points, taken, from, tuning.cover_range, |index| {
        let point = points[index];
        let hidden = world_blocks(
            world,
            threat.eye,
            point + Vec3::Y * tuning.cover_hide_height,
        );
        hidden && !world_blocks(world, point + Vec3::Y * enemy_eye, threat.aim)
    })
}

/// Whether a struck surface is level geometry or a placed control, as opposed to a character.
const fn is_static_geometry(tag: SurfaceTag) -> bool {
    matches!(tag, SurfaceTag::World | SurfaceTag::Control(_))
}

/// Whether level geometry lies between `from` and `to`. Characters do not count, and a
/// ray starting inside one (the player's eye is inside the head volume) passes through it.
pub(crate) fn world_blocks(world: &PhysicsWorld, from: Vec3, to: Vec3) -> bool {
    let direction = (to - from).normalize_or_zero();
    let mut origin = from;
    loop {
        let remaining = origin.distance(to);
        let ray = ShotRay {
            origin,
            direction,
            range: remaining,
            ignore: None,
        };
        let Some(strike) = resolve_shot(world, ray) else {
            return false;
        };
        if is_static_geometry(strike.tag) {
            return true;
        }
        origin = strike.point + direction * STEP_PAST_CHARACTER;
    }
}

/// The level surface straight below `from`, or `from` itself when none is within
/// `FLOOR_PROBE_RANGE`. A sighting taken at a jump apex is too high above the floor for the
/// navmesh to snap, so path queries use this point instead. Characters are passed through.
pub(crate) fn floor_below(world: &PhysicsWorld, from: Vec3) -> Vec3 {
    let mut origin = from;
    loop {
        let ray = ShotRay {
            origin,
            direction: Vec3::NEG_Y,
            range: FLOOR_PROBE_RANGE - (from.y - origin.y),
            ignore: None,
        };
        let Some(strike) = resolve_shot(world, ray) else {
            return from;
        };
        if is_static_geometry(strike.tag) {
            return strike.point;
        }
        let next = strike.point + Vec3::NEG_Y * STEP_PAST_CHARACTER;
        debug_assert!(next.y < origin.y, "the floor probe must keep falling");
        origin = next;
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::test_support::{enemy_tuning, world_with};
    use crate::tuning::SHIPPED_BODY;
    use moho_physics::CharacterSpawn;

    const FLOOR: (Vec3, Vec3) = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));

    fn at(x: f32) -> Vec3 {
        Vec3::new(x, 0.0, 0.0)
    }

    fn accept_all(_: usize) -> bool {
        true
    }

    fn offered(index: usize, position: Vec3) -> Option<CoverOffer> {
        Some(CoverOffer { index, position })
    }

    #[test]
    fn pick_takes_the_nearest_acceptable_free_point() {
        let points = [at(10.0), at(3.0), at(6.0), at(-4.0)];

        let picked = pick(&points, &[], Vec3::ZERO, 15.0, accept_all);

        assert_eq!(picked, offered(1, at(3.0)));
    }

    #[test]
    fn pick_measures_from_the_given_position() {
        let points = [at(0.0), at(9.0), at(20.0)];

        let picked = pick(&points, &[], at(12.0), 15.0, accept_all);

        assert_eq!(picked, offered(1, at(9.0)));
    }

    #[test]
    fn pick_skips_taken_rejected_and_out_of_range_points() {
        let points = [at(1.0), at(2.0), at(3.0), at(20.0), at(9.0)];

        let picked = pick(&points, &[0], Vec3::ZERO, 15.0, |index| {
            index != 1 && index != 2
        });

        assert_eq!(picked, offered(4, at(9.0)));
    }

    #[test]
    fn pick_gives_nothing_when_every_point_is_taken_rejected_or_out_of_range() {
        let points = [at(1.0), at(2.0), at(20.0)];

        let picked = pick(&points, &[0], Vec3::ZERO, 15.0, |index| index != 1);

        assert_eq!(picked, None);
        assert_eq!(pick(&[], &[], Vec3::ZERO, 15.0, accept_all), None);
    }

    #[test]
    fn pick_includes_a_point_exactly_at_the_range_and_excludes_one_beyond() {
        let on_the_edge = pick(&[at(5.0)], &[], Vec3::ZERO, 5.0, accept_all);
        let just_beyond = pick(&[at(5.01)], &[], Vec3::ZERO, 5.0, accept_all);

        assert_eq!(on_the_edge, offered(0, at(5.0)));
        assert_eq!(just_beyond, None);
    }

    #[test]
    fn pick_ties_go_to_the_lower_index() {
        let forward_first = [at(3.0), at(-3.0), at(3.0)];
        let backward_first = [at(-3.0), at(3.0)];

        let first = pick(&forward_first, &[], Vec3::ZERO, 15.0, accept_all);
        let second = pick(&backward_first, &[], Vec3::ZERO, 15.0, accept_all);
        let lower_rejected = pick(&forward_first, &[], Vec3::ZERO, 15.0, |index| index != 0);

        assert_eq!(first, offered(0, at(3.0)));
        assert_eq!(second, offered(0, at(-3.0)));
        assert_eq!(lower_rejected, offered(1, at(-3.0)));
    }

    proptest! {
        #[test]
        fn pick_never_returns_a_taken_rejected_or_out_of_range_point_and_returns_the_nearest(
            xs in prop::collection::vec(-40.0_f32..40.0, 0..12),
            taken in prop::collection::vec(0_usize..14, 0..6),
            accepted in prop::collection::vec(any::<bool>(), 12),
            from_x in -40.0_f32..40.0,
            range in 0.0_f32..50.0,
        ) {
            let points: Vec<Vec3> = xs.iter().map(|&x| at(x)).collect();
            let from = at(from_x);
            let distance = |index: usize| (points[index].x - from_x).abs();
            let valid = |index: usize| !taken.contains(&index) && accepted[index];

            let picked = pick(&points, &taken, from, range, |index| accepted[index]);

            let candidates: Vec<usize> = (0..points.len())
                .filter(|&index| valid(index) && distance(index) <= range - 1e-3)
                .collect();
            match picked {
                Some(offer) => {
                    prop_assert!(offer.index < points.len());
                    prop_assert!(!taken.contains(&offer.index), "{offer:?} is taken");
                    prop_assert!(accepted[offer.index], "{offer:?} is rejected");
                    prop_assert!(distance(offer.index) <= range + 1e-3, "{offer:?} is out of range");
                    prop_assert_eq!(offer.position, points[offer.index]);
                    for &other in &candidates {
                        prop_assert!(
                            distance(offer.index) <= distance(other) + 1e-3,
                            "{} is nearer than {offer:?}", other
                        );
                    }
                }
                None => prop_assert!(candidates.is_empty(), "{candidates:?} were available"),
            }
        }
    }

    const PLAYER: Threat = Threat {
        eye: Vec3::new(0.0, 1.63, 0.0),
        aim: Vec3::new(0.0, 0.915, 0.0),
    };
    const ENEMY_EYE: f32 = 1.5;
    const MARKER: Vec3 = Vec3::new(0.0, 0.0, 10.0);

    /// A wall 8 m from the player and 2 m short of the marker.
    fn wall_of_height(top: f32) -> (Vec3, Vec3) {
        (Vec3::new(-5.0, 0.0, 8.0), Vec3::new(5.0, top, 8.5))
    }

    fn offer_at_the_marker(
        boxes: &[(Vec3, Vec3)],
        taken: &[usize],
        enemy_eye: f32,
        tuning: &EnemyTuning,
    ) -> Option<CoverOffer> {
        let world = world_with(boxes);
        offer(
            &world,
            &[MARKER],
            taken,
            Seeker {
                from: Vec3::new(0.0, 0.915, 12.0),
                threat: PLAYER,
                enemy_eye,
            },
            tuning,
            reachable,
        )
    }

    fn reachable(_: Vec3) -> bool {
        true
    }

    fn seeker_at(from: Vec3) -> Seeker {
        Seeker {
            from,
            threat: PLAYER,
            enemy_eye: ENEMY_EYE,
        }
    }

    #[test]
    fn a_point_behind_a_low_wall_is_a_firing_position() {
        let boxes = [FLOOR, wall_of_height(1.2)];

        let offered_point = offer_at_the_marker(&boxes, &[], ENEMY_EYE, &enemy_tuning());

        assert_eq!(offered_point, offered(0, MARKER));
    }

    #[test]
    fn a_point_in_the_open_is_not_cover() {
        let open = [FLOOR];
        let shielded = [FLOOR, wall_of_height(1.2)];

        let in_the_open = offer_at_the_marker(&open, &[], ENEMY_EYE, &enemy_tuning());
        let behind_a_wall = offer_at_the_marker(&shielded, &[], ENEMY_EYE, &enemy_tuning());

        assert_eq!(in_the_open, None);
        assert!(
            behind_a_wall.is_some(),
            "the control point is not cover either"
        );
    }

    #[test]
    fn a_point_behind_a_full_wall_gives_no_shot() {
        let full = [FLOOR, wall_of_height(4.0)];
        let low = [FLOOR, wall_of_height(1.2)];

        let behind_full = offer_at_the_marker(&full, &[], ENEMY_EYE, &enemy_tuning());
        let behind_low = offer_at_the_marker(&low, &[], ENEMY_EYE, &enemy_tuning());

        assert_eq!(behind_full, None);
        assert!(
            behind_low.is_some(),
            "the control point is not cover either"
        );
    }

    #[test]
    fn a_point_whose_shooting_eye_sits_below_the_wall_top_gives_no_shot() {
        let boxes = [FLOOR, wall_of_height(1.2)];

        let eye_over_the_wall = offer_at_the_marker(&boxes, &[], 1.5, &enemy_tuning());
        let eye_under_the_wall = offer_at_the_marker(&boxes, &[], 0.6, &enemy_tuning());

        assert!(eye_over_the_wall.is_some());
        assert_eq!(eye_under_the_wall, None);
    }

    #[test]
    fn a_hide_height_above_the_wall_top_is_not_hidden() {
        let boxes = [FLOOR, wall_of_height(1.2)];
        let mut tall = enemy_tuning();
        tall.cover_hide_height = 1.6;

        let hidden = offer_at_the_marker(&boxes, &[], ENEMY_EYE, &enemy_tuning());
        let seen = offer_at_the_marker(&boxes, &[], ENEMY_EYE, &tall);

        assert!(hidden.is_some());
        assert_eq!(seen, None);
    }

    #[test]
    fn a_firing_position_another_enemy_holds_is_not_offered() {
        let boxes = [FLOOR, wall_of_height(1.2)];

        let free = offer_at_the_marker(&boxes, &[], ENEMY_EYE, &enemy_tuning());
        let held = offer_at_the_marker(&boxes, &[0], ENEMY_EYE, &enemy_tuning());

        assert!(free.is_some());
        assert_eq!(held, None);
    }

    #[test]
    fn a_firing_position_beyond_the_cover_range_is_not_offered() {
        let boxes = [FLOOR, wall_of_height(1.2)];
        let world = world_with(&boxes);
        let mut tuning = enemy_tuning();
        tuning.cover_range = 5.0;
        let from = |z: f32| Vec3::new(0.0, 0.0, z);

        let near = offer(
            &world,
            &[MARKER],
            &[],
            seeker_at(from(15.0)),
            &tuning,
            reachable,
        );
        let far = offer(
            &world,
            &[MARKER],
            &[],
            seeker_at(from(15.5)),
            &tuning,
            reachable,
        );

        assert_eq!(near, offered(0, MARKER));
        assert_eq!(far, None);
    }

    /// `FLOOR` plus a wall across the z axis from `wall_z`, `thickness` metres deep, and the
    /// player's hit volumes around a body at the origin.
    fn world_with_player_and_wall(wall_z: f32, thickness: f32) -> PhysicsWorld {
        let mut world = world_with(&[
            FLOOR,
            (
                Vec3::new(-2.0, 0.0, wall_z),
                Vec3::new(2.0, 4.0, wall_z + thickness),
            ),
        ]);
        let body = world.add_character(CharacterSpawn {
            body: SHIPPED_BODY,
            ..CharacterSpawn::from(Vec3::new(0.0, 0.915, 0.0))
        });
        world
            .set_hit_volumes(body, &crate::sim::player_hit_volumes())
            .expect("the body was added a moment ago");
        world.step(crate::test_support::DT);
        world
    }

    const PLAYER_HEAD: Vec3 = Vec3::new(0.0, 1.63, 0.0);

    #[test]
    fn a_ray_leaving_the_head_it_starts_in_still_sees_a_thin_wall_just_beyond() {
        let world = world_with_player_and_wall(0.5, 0.02);

        let blocked = world_blocks(&world, PLAYER_HEAD, Vec3::new(0.0, 1.63, 3.0));

        assert!(blocked);
    }

    #[test]
    fn a_ray_crossing_a_character_still_sees_a_thin_wall_just_beyond() {
        let world = world_with_player_and_wall(0.5, 0.02);

        let blocked = world_blocks(
            &world,
            Vec3::new(0.0, 1.63, -3.0),
            Vec3::new(0.0, 1.63, 3.0),
        );

        assert!(blocked);
    }

    #[test]
    fn a_ray_through_a_character_reaches_a_wall_far_behind() {
        let world = world_with_player_and_wall(8.0, 0.5);

        let blocked = world_blocks(
            &world,
            Vec3::new(0.0, 1.63, -3.0),
            Vec3::new(0.0, 1.63, 12.0),
        );

        assert!(blocked);
    }

    #[test]
    fn a_ray_through_a_character_with_no_wall_in_the_way_is_not_blocked() {
        let world = world_with_player_and_wall(8.0, 0.5);

        let from_the_head = world_blocks(&world, PLAYER_HEAD, Vec3::new(0.0, 1.63, 6.0));
        let across_it = world_blocks(
            &world,
            Vec3::new(0.0, 1.63, -3.0),
            Vec3::new(0.0, 1.63, 6.0),
        );

        assert!(!from_the_head);
        assert!(!across_it);
    }

    #[test]
    fn floor_below_drops_a_point_through_a_standing_character_to_the_floor() {
        let world = world_with_player_and_wall(8.0, 0.5);
        let apex = Vec3::new(0.0, 3.0, 0.0);

        let dropped = floor_below(&world, apex);

        assert!(dropped.distance(Vec3::ZERO) < 1e-3, "landed at {dropped:?}");
    }

    #[test]
    fn floor_below_keeps_the_horizontal_position_over_open_floor() {
        let world = world_with(&[FLOOR]);

        let dropped = floor_below(&world, Vec3::new(4.0, 1.5, -7.0));

        assert!(
            dropped.distance(Vec3::new(4.0, 0.0, -7.0)) < 1e-3,
            "landed at {dropped:?}"
        );
    }

    /// A floor whose top is at `floor_top` and a player's hit volumes around a body centred at
    /// `height`.
    fn world_with_character_over(floor_top: f32, height: f32) -> PhysicsWorld {
        let mut world = world_with(&[(
            Vec3::new(-30.0, floor_top - 1.0, -30.0),
            Vec3::new(30.0, floor_top, 30.0),
        )]);
        let body = world.add_character(CharacterSpawn {
            body: SHIPPED_BODY,
            ..CharacterSpawn::from(Vec3::new(0.0, height, 0.0))
        });
        world
            .set_hit_volumes(body, &crate::sim::player_hit_volumes())
            .expect("the body was added a moment ago");
        world.step(crate::test_support::DT);
        world
    }

    #[test]
    fn floor_below_counts_the_whole_fall_through_a_hovering_character_against_its_range() {
        let world = world_with_character_over(0.0, 14.0);
        let apex = Vec3::new(0.0, 40.0, 0.0);

        let dropped = floor_below(&world, apex);

        assert!(dropped.distance(Vec3::ZERO) < 1e-3, "landed at {dropped:?}");
    }

    #[test]
    fn floor_below_finds_a_floor_just_inside_its_range_measured_from_the_start_point() {
        let probe = world_with_character_over(0.0, 0.0);
        let down = ShotRay {
            origin: Vec3::new(0.0, 5.0, 0.0),
            direction: Vec3::NEG_Y,
            range: 10.0,
            ignore: None,
        };
        let top = resolve_shot(&probe, down)
            .expect("the character is below the probe")
            .point
            .y;
        let from = Vec3::new(0.0, top + 0.5, 0.0);
        let floor_top = top - (FLOOR_PROBE_RANGE - 0.75);
        let world = world_with_character_over(floor_top, 0.0);

        let dropped = floor_below(&world, from);

        assert!(
            (dropped.y - floor_top).abs() < 1e-3,
            "found {dropped:?}, the floor is at {floor_top}"
        );
    }

    #[test]
    fn floor_below_gives_up_on_a_floor_beyond_its_range_even_after_passing_a_character() {
        let world = world_with_character_over(0.0, 0.915);
        let too_high = Vec3::new(0.0, FLOOR_PROBE_RANGE + 1.0, 0.0);

        let dropped = floor_below(&world, too_high);

        assert_eq!(dropped, too_high);
    }

    #[test]
    fn floor_below_returns_the_input_when_nothing_is_below() {
        let world = world_with(&[FLOOR]);
        let off_the_floor = Vec3::new(100.0, 2.0, 0.0);
        let beyond_range = Vec3::new(0.0, FLOOR_PROBE_RANGE + 5.0, 0.0);

        assert_eq!(floor_below(&world, off_the_floor), off_the_floor);
        assert_eq!(floor_below(&world, beyond_range), beyond_range);
    }

    /// `FLOOR` plus one box tagged `Control(0)`.
    fn world_with_control(min: Vec3, max: Vec3) -> PhysicsWorld {
        let mut world = world_with(&[FLOOR]);
        world.set_world_mesh(
            moho_render_api::WorldMeshId(1),
            &crate::test_support::box_mesh(min, max),
            SurfaceTag::Control(0).into(),
        );
        world.step(crate::test_support::DT);
        world
    }

    #[test]
    fn a_control_post_between_the_enemy_and_the_player_hides_a_cover_point() {
        let (min, max) = wall_of_height(1.2);
        let world = world_with_control(min, max);

        let picked = offer(
            &world,
            &[MARKER],
            &[],
            seeker_at(Vec3::new(0.0, 0.915, 12.0)),
            &enemy_tuning(),
            reachable,
        );

        assert_eq!(picked, offered(0, MARKER));
    }

    #[test]
    fn a_control_post_blocks_the_line_of_fire_like_a_wall() {
        let (min, max) = wall_of_height(4.0);
        let world = world_with_control(min, max);

        let blocked = world_blocks(&world, PLAYER.eye, Vec3::new(0.0, 1.63, 12.0));

        assert!(blocked);
    }

    #[test]
    fn floor_below_stops_on_the_top_of_a_control_post() {
        let world = world_with_control(Vec3::new(-0.2, 0.0, -0.2), Vec3::new(0.2, 1.2, 0.2));

        let dropped = floor_below(&world, Vec3::new(0.0, 3.0, 0.0));

        assert!(
            dropped.distance(Vec3::new(0.0, 1.2, 0.0)) < 1e-3,
            "landed at {dropped:?}"
        );
    }

    #[test]
    fn the_nearest_of_two_firing_positions_is_offered() {
        let boxes = [FLOOR, wall_of_height(1.2)];
        let world = world_with(&boxes);
        let points = [Vec3::new(4.0, 0.0, 10.0), Vec3::new(1.0, 0.0, 10.0)];

        let picked = offer(
            &world,
            &points,
            &[],
            seeker_at(Vec3::new(0.0, 0.915, 12.0)),
            &enemy_tuning(),
            reachable,
        );

        assert_eq!(picked, offered(1, points[1]));
    }

    #[test]
    fn offer_skips_a_point_that_is_not_reachable() {
        let boxes = [FLOOR, wall_of_height(1.2)];
        let world = world_with(&boxes);
        let near = Vec3::new(1.0, 0.0, 10.0);
        let far = Vec3::new(4.0, 0.0, 10.0);
        let walkable = |point: Vec3| point != near;

        let picked = offer(
            &world,
            &[near, far],
            &[],
            seeker_at(Vec3::new(0.0, 0.915, 12.0)),
            &enemy_tuning(),
            walkable,
        );
        let none_reachable = offer(
            &world,
            &[near, far],
            &[],
            seeker_at(Vec3::new(0.0, 0.915, 12.0)),
            &enemy_tuning(),
            |_| false,
        );

        assert_eq!(picked, offered(1, far));
        assert_eq!(none_reachable, None);
    }
}
