use moho_physics::CharacterCommand;

use crate::sim::*;
use crate::test_support::{
    DT, arena_with_controls, long_floor, mag, rifle_from, run_until_settled, test_config,
    world_with,
};

const FLOOR: (Vec3, Vec3) = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));

fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
    // These tests are about where the muzzle sits and the line from it; a kick would turn the
    // view between shots.
    config.accuracy.kick_per_shot = 0.0;
    config.move_settings.max_speed = 1.0;
    config.move_settings.friction = 100.0;
    config.move_settings.ground_accel = 1000.0;
    config
}

/// A sim with the player at the origin facing +Z, settled on the floor of `world`.
fn settled(world: PhysicsWorld, dummies: &[Vec3], config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::new(world, Vec3::ZERO, dummies, config);
    for _ in 0..5 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    sim.drain_feedback();
    sim
}

fn pull(simple: bool) -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        simple,
        ..SearchlightCommand::default()
    }
}

/// The configured offset in world axes for a level view facing +Z, where right is -X.
fn level_offset(config: &SimConfig) -> Vec3 {
    let muzzle = config.muzzle;
    Vec3::new(-muzzle.side(), -muzzle.down(), muzzle.forward())
}

fn near(a: Vec3, b: Vec3, tolerance: f32) -> bool {
    a.distance(b) < tolerance
}

fn impacts(feedback: &[Feedback]) -> Vec<Vec3> {
    feedback
        .iter()
        .filter_map(|fb| match fb {
            Feedback::Impact { point, .. } => Some(*point),
            _ => None,
        })
        .collect()
}

fn hits(feedback: &[Feedback]) -> Vec<(u16, BodyPart)> {
    feedback
        .iter()
        .filter_map(|fb| match fb {
            Feedback::Hit { target, part, .. } => Some((*target, *part)),
            _ => None,
        })
        .collect()
}

/// Fires `simple` or in flight and returns the feedback until the shot has landed: the firing
/// tick alone in Simple, else every tick until no round is in the air.
fn shoot(sim: &mut SearchlightSim, simple: bool) -> Vec<Feedback> {
    if simple {
        sim.tick(&pull(true), DT);
        sim.drain_feedback()
    } else {
        run_until_settled(sim, &pull(false))
    }
}

#[test]
fn a_fired_round_starts_right_of_below_and_ahead_of_the_eye() {
    let config = config();
    let offset = config.muzzle;
    let mut sim = settled(long_floor(), &[], config);
    let eye = sim.player_eye();

    sim.tick(&pull(false), DT);

    let &[trace] = sim.round_traces() else {
        panic!("expected one trace: {:?}", sim.round_traces());
    };
    let from = trace.from - eye;
    assert!(
        (-from.x - offset.side()).abs() < 1e-4,
        "right of the eye (-X facing +Z) by {}, got {from:?}",
        offset.side()
    );
    assert!(
        (-from.y - offset.down()).abs() < 1e-4,
        "below the eye by {}, got {from:?}",
        offset.down()
    );
    assert!(
        (from.z - offset.forward()).abs() < 1e-4,
        "ahead of the eye by {}, got {from:?}",
        offset.forward()
    );
    let in_flight = sim.rounds_in_flight();
    assert_eq!(in_flight.len(), 1);
    assert!(near(in_flight[0].flight.position, trace.from, 1e-4));
}

#[test]
fn a_settled_simple_shot_strikes_the_crosshair_point_at_each_distance() {
    for distance in [5.0, 20.0, 50.0] {
        let wall = (
            Vec3::new(-10.0, 0.0, distance),
            Vec3::new(10.0, 4.0, distance + 0.5),
        );
        let mut sim = settled(world_with(&[FLOOR, wall]), &[], config());
        let eye = sim.player_eye();

        let feedback = shoot(&mut sim, true);

        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{distance} m: {feedback:?}");
        let crosshair_point = Vec3::new(eye.x, eye.y, distance);
        assert!(
            near(struck[0], crosshair_point, 0.01),
            "{distance} m: struck {:?}, the crosshair is on {crosshair_point:?}",
            struck[0]
        );
    }
}

#[test]
fn a_settled_flying_round_lands_on_the_crosshair_point_less_its_drop() {
    let distance = 20.0;
    let wall = (
        Vec3::new(-10.0, 0.0, distance),
        Vec3::new(10.0, 4.0, distance + 0.5),
    );
    let mut sim = settled(world_with(&[FLOOR, wall]), &[], config());
    let eye = sim.player_eye();

    let feedback = shoot(&mut sim, false);

    let struck = impacts(&feedback);
    assert_eq!(struck.len(), 1, "{feedback:?}");
    // The test round leaves at 940 m/s and the 1/s drag sheds under 5% over 20 m, so it
    // never travels slower than this on the way; the longest flight gives the largest drop.
    let slowest_speed = 900.0_f32;
    let drop = 0.5 * 18.0 * (distance / slowest_speed).powi(2);
    assert!(
        (struck[0].x - eye.x).abs() < 0.01,
        "off the crosshair sideways: {:?}",
        struck[0]
    );
    assert!(
        struck[0].y <= eye.y + 0.01 && struck[0].y >= eye.y - drop - 0.01,
        "struck at height {}, the crosshair is at {} with {drop} m of drop",
        struck[0].y,
        eye.y
    );
    assert!((struck[0].z - distance).abs() < 0.01, "{:?}", struck[0]);
}

#[test]
fn a_shot_aimed_at_a_dummys_head_hits_its_head_in_both_modes() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        let mut sim = settled(world_with(&[FLOOR]), &[Vec3::new(0.0, 0.0, 20.0)], config());

        let feedback = shoot(&mut sim, simple);

        assert_eq!(hits(&feedback), [(0, BodyPart::Head)], "{mode}");
    }
}

#[test]
fn a_muzzle_inside_a_wall_lip_the_eye_clears_strikes_the_lip_at_once() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        let config = config();
        let offset = level_offset(&config);
        let lip = (Vec3::new(-5.0, 0.0, 0.5), Vec3::new(5.0, 1.5, 1.5));
        let dummy = Vec3::new(0.0, 0.0, 10.0);
        let mut sim = settled(world_with(&[FLOOR, lip]), &[dummy], config);
        let eye = sim.player_eye();
        let health = sim.dummy_body(0).expect("a dummy stands").health();
        assert!(eye.y > 1.5, "the eye clears the lip: {eye:?}");

        let feedback = shoot(&mut sim, simple);

        assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
        assert_eq!(
            sim.dummy_body(0).expect("a dummy stands").health(),
            health,
            "{mode}"
        );
        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
        let along = (0.5 - eye.z) / offset.z;
        let on_the_lip = eye + offset * along;
        assert!(
            near(struck[0], on_the_lip, 0.01),
            "{mode}: struck {:?}, the eye-to-muzzle line meets the lip at {on_the_lip:?}",
            struck[0]
        );
        if simple {
            assert!(sim.rounds_in_flight().is_empty(), "{mode}");
        }
    }
}

#[test]
fn a_muzzle_past_a_wall_the_player_hugs_strikes_the_wall_at_once() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        let config = config();
        let offset = level_offset(&config);
        let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));
        let dummy = Vec3::new(0.0, 0.0, 3.0);
        let mut sim = settled(world_with(&[FLOOR, wall]), &[dummy], config);
        let eye = sim.player_eye();
        let health = sim.dummy_body(0).expect("a dummy stands").health();
        assert!(offset.z > 0.53, "the muzzle is past the wall");

        let feedback = shoot(&mut sim, simple);

        assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
        assert_eq!(
            sim.dummy_body(0).expect("a dummy stands").health(),
            health,
            "{mode}"
        );
        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
        let on_the_near_face = eye + offset * ((0.43 - eye.z) / offset.z);
        assert!(
            near(struck[0], on_the_near_face, 0.01),
            "{mode}: struck {:?}, the eye-to-muzzle line meets the near face at {on_the_near_face:?}",
            struck[0]
        );
        if simple {
            assert!(sim.rounds_in_flight().is_empty(), "{mode}");
        }
    }
}

#[test]
fn a_lip_several_metres_out_that_the_eye_line_clears_takes_the_aimed_round() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        let config = config();
        let offset = level_offset(&config);
        let lip = (
            Vec3::new(-5.0, 0.0, 3.0),
            Vec3::new(5.0, config.character_body.standing.eye_height - 0.1, 4.0),
        );
        let dummy = Vec3::new(0.0, 0.0, 10.0);
        let mut sim = settled(world_with(&[FLOOR, lip]), &[dummy], config);
        let eye = sim.player_eye();
        assert!(eye.y > lip.1.y, "the eye line clears the lip: {eye:?}");
        let health = sim.dummy_body(0).expect("a dummy stands").health();

        let feedback = shoot(&mut sim, simple);

        assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
        assert_eq!(
            sim.dummy_body(0).expect("a dummy stands").health(),
            health,
            "{mode}"
        );
        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
        // The crosshair is on the dummy's head, whose front face is 0.12 m short of 10 m.
        let muzzle = eye + offset;
        let aim = Vec3::new(eye.x, eye.y, 10.0 - 0.12);
        let on_the_lip = muzzle + (aim - muzzle) * ((3.0 - muzzle.z) / (aim.z - muzzle.z));
        assert!(
            near(struck[0], on_the_lip, 0.02),
            "{mode}: struck {:?}, the muzzle-to-aim line meets the lip at {on_the_lip:?}",
            struck[0]
        );
    }
}

#[test]
fn a_turned_and_pitched_view_places_the_muzzle_in_its_own_basis() {
    let config = config();
    let offset = config.muzzle;
    let mut sim = settled(long_floor(), &[], config);
    let (yaw, pitch) = (std::f32::consts::FRAC_PI_2, 0.3_f32);
    sim.tick(
        &SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                pitch_delta: pitch,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        },
        DT,
    );
    sim.drain_feedback();
    let state = sim.player();
    let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
    let eye = sim.player_eye();
    assert!(
        forward.x > 0.9 && forward.y > 0.25,
        "the view turned to +X and looks up: {forward:?}"
    );

    sim.tick(&pull(false), DT);

    // Hand-computed: at yaw 90 degrees the view faces +X, so right (forward x Y) is +Z; the
    // pitch tips forward up and the view's up back toward -X.
    let (sin, cos) = (pitch.sin(), pitch.cos());
    let forward = Vec3::new(cos, sin, 0.0);
    let right = Vec3::new(0.0, 0.0, 1.0);
    let up = Vec3::new(-sin, cos, 0.0);
    let expected = eye + right * offset.side() - up * offset.down() + forward * offset.forward();
    let &[trace] = sim.round_traces() else {
        panic!("expected one trace: {:?}", sim.round_traces());
    };
    assert!(
        near(trace.from, expected, 1e-4),
        "left from {:?}, expected {expected:?}",
        trace.from
    );
}

#[test]
fn a_near_miss_is_counted_along_the_muzzle_line_not_the_eye_line() {
    let mut config = config();
    config.enemy.near_miss_radius = 1.5;
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    // Nothing is under the crosshair, so the shot runs from the muzzle toward the point 100 m
    // out. At the enemy's 12 m the eye line passes 1.53 m from its centre (outside the
    // 1.5 m radius) and the muzzle line 1.34 m from it (inside).
    let enemy = Vec3::new(-1.35, 0.0, 12.0);
    let arena = crate::test_support::arena_with(&[], Vec3::ZERO, &[enemy], &[enemy]);
    let mut sim = SearchlightSim::start(arena, config);
    for _ in 0..5 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    sim.drain_feedback();

    sim.tick(&pull(true), DT);

    let target = &sim.targets[sim.dummy_count];
    assert!(
        target.near_misses > 0 || target.under_fire.is_some(),
        "the shot from the muzzle passed the enemy within its radius and was not counted"
    );
}

#[test]
fn with_nothing_under_the_crosshair_the_round_flies_through_the_convergence_point() {
    let config = config();
    let offset = level_offset(&config);
    let mut sim = settled(long_floor(), &[], config);
    let eye = sim.player_eye();

    sim.tick(&pull(false), DT);

    let &[trace] = sim.round_traces() else {
        panic!("expected one trace: {:?}", sim.round_traces());
    };
    let muzzle = eye + offset;
    let convergence_point = eye + Vec3::Z * 100.0;
    let heading = trace.heading.normalize();
    let to_point = convergence_point - muzzle;
    assert!(to_point.dot(heading) > 0.0, "{heading:?}");
    let miss = to_point.cross(heading).length();
    assert!(
        miss < 1e-3,
        "the heading {heading:?} from {muzzle:?} passes {miss} m from {convergence_point:?}"
    );
}

#[test]
fn a_leaned_muzzle_turns_with_the_view_roll() {
    for side in [LeanSide::Right, LeanSide::Left] {
        let config = config();
        let tuning = config.lean;
        let offset = level_offset(&config);
        let mut sim = settled(long_floor(), &[], config);
        let leaning = SearchlightCommand {
            lean: Some(side),
            ..SearchlightCommand::default()
        };
        for _ in 0..40 {
            sim.tick(&leaning, DT);
        }
        sim.drain_feedback();

        sim.tick(
            &SearchlightCommand {
                fire: true,
                ..leaning
            },
            DT,
        );

        let lean = sim.player_lean();
        assert_eq!(lean.amount().abs(), 1.0, "{side:?}: a full lean");
        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        let rolled = Quat::from_axis_angle(Vec3::Z, lean.roll(&tuning)) * offset;
        let expected = sim.player_eye() + rolled;
        assert!(
            near(trace.from, expected, 1e-4),
            "{side:?}: left from {:?}, expected {expected:?}",
            trace.from
        );
    }
}

/// A sim whose eye is level with the centre of dummy 0's torso, the player at the origin
/// facing +Z and the dummy standing on `z`, with a wall 3 m out behind it.
fn torso_level_sim_with_dummy_at(z: f32) -> SearchlightSim {
    let mut config = config();
    crate::test_support::set_eye_above_centre(&mut config, 0.25);
    let behind = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.5));
    settled(
        world_with(&[FLOOR, behind]),
        &[Vec3::new(0.0, 0.0, z)],
        config,
    )
}

#[test]
fn a_muzzle_inside_a_body_at_point_blank_hits_that_body_once_and_nothing_behind_it() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        // The torso's front face is 0.12 m short of the dummy's centre: 0.6 m from the eye.
        let mut sim = torso_level_sim_with_dummy_at(0.72);

        let feedback = shoot(&mut sim, simple);

        assert_eq!(
            hits(&feedback),
            [(0, BodyPart::Torso)],
            "{mode}: {feedback:?}"
        );
        assert_eq!(impacts(&feedback), [], "{mode}");
    }
}

#[test]
fn a_body_nearer_than_the_floor_but_beyond_the_muzzle_is_hit() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        // The torso's front face is 0.95 m out: past the muzzle (0.87 m), short of the 1 m
        // floor, so the aim point is clamped to 1 m, inside the body.
        let mut sim = torso_level_sim_with_dummy_at(1.07);

        let feedback = shoot(&mut sim, simple);

        assert_eq!(
            hits(&feedback),
            [(0, BodyPart::Torso)],
            "{mode}: {feedback:?}"
        );
        assert_eq!(impacts(&feedback), [], "{mode}");
    }
}

/// Fires from a view pitched by `pitch_delta` (clamped by the sim) standing in the open and
/// returns the first trace of the round when it flies, with all feedback until it landed.
fn fire_pitched(pitch_delta: f32, simple: bool) -> (Option<RoundTrace>, Vec<Feedback>) {
    let mut sim = settled(world_with(&[FLOOR]), &[], config());
    let look = SearchlightCommand {
        movement: CharacterCommand {
            pitch_delta,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&look, DT);
    sim.drain_feedback();
    sim.tick(&pull(simple), DT);
    let first = sim.round_traces().first().copied();
    let mut feedback = sim.drain_feedback();
    for _ in 0..600 {
        if sim.rounds_in_flight().is_empty() {
            break;
        }
        sim.tick(&SearchlightCommand::default(), DT);
        feedback.extend(sim.drain_feedback());
    }
    (first, feedback)
}

#[test]
fn looking_straight_down_the_round_strikes_the_floor_not_the_player() {
    for (mode, simple) in [("simple", true), ("flight", false)] {
        let (first, feedback) = fire_pitched(-10.0, simple);

        if let Some(trace) = first {
            assert!(
                trace.from.is_finite() && trace.heading.is_finite(),
                "{mode}: {trace:?}"
            );
        } else {
            assert!(simple, "{mode}: no round flew");
        }
        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
        assert!(struck[0].is_finite(), "{mode}: {:?}", struck[0]);
        assert!(
            struck[0].y.abs() < 0.05,
            "{mode}: not on the floor: {:?}",
            struck[0]
        );
        assert!(
            struck[0].x.abs() < 2.0 && struck[0].z.abs() < 2.0,
            "{mode}: not below the player: {:?}",
            struck[0]
        );
        assert_eq!(hits(&feedback), [], "{mode}");
    }
}

#[test]
fn looking_straight_up_the_round_flies_with_a_finite_heading() {
    let (first, _) = fire_pitched(10.0, false);

    let trace = first.expect("a round flew");
    assert!(trace.from.is_finite(), "{trace:?}");
    assert!(
        trace.heading.is_finite() && trace.heading.length() > 0.0,
        "{trace:?}"
    );
    assert!(trace.heading.normalize().y > 0.99, "{trace:?}");
}

#[test]
fn looking_straight_up_a_simple_shot_is_finite_and_strikes_nothing() {
    let (_, feedback) = fire_pitched(10.0, true);

    assert!(feedback.contains(&Feedback::Fired), "{feedback:?}");
    assert_eq!(impacts(&feedback), []);
    assert_eq!(hits(&feedback), []);
}

#[test]
fn a_turned_and_fully_leaned_simple_shot_strikes_the_crosshair_point() {
    let mut sim = settled(
        world_with(&[
            FLOOR,
            (Vec3::new(10.0, 0.0, -10.0), Vec3::new(10.5, 4.0, 10.0)),
        ]),
        &[],
        config(),
    );
    let turn_and_lean = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: std::f32::consts::FRAC_PI_2,
            ..CharacterCommand::default()
        },
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    sim.tick(&turn_and_lean, DT);
    let leaning = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..40 {
        sim.tick(&leaning, DT);
    }
    sim.drain_feedback();
    assert_eq!(sim.player_lean().amount(), 1.0, "a full lean");
    let eye = sim.player_eye();

    sim.tick(
        &SearchlightCommand {
            fire: true,
            simple: true,
            ..leaning
        },
        DT,
    );

    let feedback = sim.drain_feedback();
    let struck = impacts(&feedback);
    assert_eq!(struck.len(), 1, "{feedback:?}");
    let crosshair_point = Vec3::new(10.0, eye.y, eye.z);
    assert!(
        near(struck[0], crosshair_point, 0.01),
        "struck {:?}, the crosshair is on {crosshair_point:?}",
        struck[0]
    );
}

#[test]
fn a_moving_shot_scatters_around_the_muzzle_to_crosshair_line() {
    let mut config = config();
    // Narrower than the 0.01 rad between the eye line and the muzzle line at the wall, so a
    // shot scattered around the wrong line is outside the spread every time.
    config.accuracy.walk_spread = 0.005;
    // Rapid fire would widen the cone past that gap; this test is about walking spread.
    config.accuracy.per_shot = 0.0;
    let offset = level_offset(&config);
    let wall = (Vec3::new(-30.0, 0.0, 30.0), Vec3::new(30.0, 4.0, 30.5));
    let mut sim = settled(world_with(&[FLOOR, wall]), &[], config);
    let stride = |fire: bool| SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        fire,
        ..SearchlightCommand::default()
    };
    for _ in 0..10 {
        sim.tick(&stride(false), DT);
    }
    let mut shots = 0;
    let mut widest = 0.0_f32;

    for _ in 0..150 {
        sim.tick(&stride(true), DT);
        if !sim.drain_feedback().contains(&Feedback::Fired) {
            continue;
        }
        shots += 1;
        let eye = sim.player_eye();
        let line = (Vec3::new(eye.x, eye.y, 30.0) - (eye + offset)).normalize();
        let shot = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity
            .normalize();
        let angle = shot.dot(line).clamp(-1.0, 1.0).acos();
        assert!(
            angle <= sim.player_spread() + 1e-4,
            "shot {shots}: {angle} rad off the muzzle line, spread {}",
            sim.player_spread()
        );
        widest = widest.max(angle);
    }

    assert!(shots >= 30, "only {shots} shots fired");
    assert!(widest > 0.0, "a walking shot never scattered");
}

#[test]
fn use_still_reaches_from_the_eye() {
    let post = |distance: f32| {
        (
            Vec3::new(-0.3, 0.0, distance),
            Vec3::new(0.3, 2.0, distance + 0.4),
        )
    };
    let sim_with_post = |distance: f32| {
        let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], &[post(distance)]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
        sim.tick(&SearchlightCommand::default(), DT);
        sim
    };
    let within = sim_with_post(1.95);
    let beyond = sim_with_post(2.1);

    let (origin, _, strike) = within
        .use_ray(USE_REACH)
        .expect("a living player has a use ray");

    assert_eq!(origin, within.player_eye());
    let strike = strike.expect("the post is within reach of the eye");
    assert!(
        (strike.distance - 1.95).abs() < 1e-3,
        "measured from the eye, not the muzzle: {}",
        strike.distance
    );
    assert_eq!(within.use_target(), Some(UseTarget::Control(0)));
    assert_eq!(beyond.control_in_reach(), None, "2.1 m from the eye");
    assert_eq!(beyond.use_target(), None);
}
