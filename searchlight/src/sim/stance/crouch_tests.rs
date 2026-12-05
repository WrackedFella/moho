use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, flat_floor, long_floor};

#[test]
fn crouching_lowers_the_eye_every_tick_then_rests_at_crouched_height() {
    let mut sim = settled_on(flat_floor());
    let mut eyes = vec![sim.player_eye().y];

    sim.tick(&crouch_press(), DT);
    eyes.push(sim.player_eye().y);
    for _ in 1..CROUCH_TICKS {
        sim.tick(&idle(), DT);
        eyes.push(sim.player_eye().y);
    }
    hold(&mut sim, &idle(), SETTLE_TICKS);

    assert!(
        (eyes[0] - STANDING_EYE).abs() < EYE_TOLERANCE,
        "the eye starts at standing height, got {}",
        eyes[0]
    );
    for (tick, pair) in eyes.windows(2).enumerate() {
        assert!(
            pair[1] < pair[0] - 1e-4,
            "tick {}: the eye went from {} to {}",
            tick + 1,
            pair[0],
            pair[1]
        );
    }
    assert!(
        (eyes[CROUCH_TICKS] - CROUCHED_EYE).abs() < EYE_TOLERANCE,
        "the eye is at crouched height as the leg ends, got {}",
        eyes[CROUCH_TICKS]
    );
    assert!(
        (sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE,
        "the eye rests at crouched height, got {}",
        sim.player_eye().y
    );
    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
}

#[test]
fn a_second_crouch_press_stands_the_player_up() {
    let mut sim = crouched_on(flat_floor());
    let mut eyes = vec![sim.player_eye().y];

    sim.tick(&crouch_press(), DT);
    eyes.push(sim.player_eye().y);
    for _ in 1..CROUCH_TICKS {
        sim.tick(&idle(), DT);
        eyes.push(sim.player_eye().y);
    }

    for (tick, pair) in eyes.windows(2).enumerate() {
        assert!(
            pair[1] > pair[0] + 1e-4,
            "tick {}: the eye went from {} to {}",
            tick + 1,
            pair[0],
            pair[1]
        );
    }
    assert!(
        (eyes[CROUCH_TICKS] - STANDING_EYE).abs() < EYE_TOLERANCE,
        "after the crouch time the eye is at standing height, got {}",
        eyes[CROUCH_TICKS]
    );
    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
}

#[test]
fn pressing_crouch_mid_leg_turns_the_eye_back_toward_standing() {
    let mut sim = settled_on(flat_floor());
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), 8);
    let lowest = sim.player_eye().y;
    let mut eyes = Vec::new();

    sim.tick(&crouch_press(), DT);
    eyes.push(sim.player_eye().y);
    for _ in 1..CROUCH_TICKS {
        sim.tick(&idle(), DT);
        eyes.push(sim.player_eye().y);
    }

    assert!(
        lowest < STANDING_EYE - 0.1 && lowest > CROUCHED_EYE + 0.1,
        "the first leg is part-way down, got {lowest}"
    );
    assert!(
        eyes[0] > lowest,
        "the eye rises on the tick of the second press: {lowest} then {}",
        eyes[0]
    );
    assert!(
        eyes.windows(2).all(|pair| pair[1] >= pair[0]),
        "the eye never dips again: {eyes:?}"
    );
    assert!(
        (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
        "the player is standing again, got {}",
        sim.player_eye().y
    );
    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
}

#[test]
fn walking_crouched_covers_less_ground_than_walking_standing() {
    let mut standing = settled_on(long_floor());
    let mut crouched = crouched_on(long_floor());

    let upright = covered(&mut standing, &walking(None), 60);
    let low = covered(&mut crouched, &walking(None), 60);

    assert!(upright > 3.0, "the standing player barely moved: {upright}");
    assert!(
        low > upright * 0.45 && low < upright * 0.55,
        "crouched {low} m vs standing {upright} m: half the pace"
    );
}

#[test]
fn a_crouched_player_has_a_stance_scale_of_half_on_movement_speed() {
    let mut crouched = crouched_on(flat_floor());
    let mut standing = settled_on(flat_floor());
    crouched.tick(&walking(None), DT);
    standing.tick(&walking(None), DT);

    assert_eq!(
        movement_speed(&crouched, SourceLabel::Stance),
        [Verb::Scale(0.5)]
    );
    assert_eq!(movement_speed(&standing, SourceLabel::Stance), []);
    assert!((crouched.stat(Stat::MovementSpeed) - 0.5).abs() < 1e-5);
}

#[test]
fn a_crouched_leaning_player_moves_at_both_scales_multiplied() {
    let mut sim = crouched_on(flat_floor());

    sim.tick(&walking(Some(LeanSide::Left)), DT);

    assert!((sim.stat(Stat::MovementSpeed) - 0.25).abs() < 1e-5);
}

#[test]
fn a_crouched_player_walks_under_a_1_2_m_overhang() {
    let mut standing = settled_on(overhang_world());
    let mut crouched = crouched_on(overhang_world());

    hold(&mut standing, &walking(None), 120);
    walk_to(&mut crouched, 5.6);

    assert!(
        standing.player().position.z < 2.0,
        "a standing player walked into the overhang, it is at {:?}",
        standing.player().position
    );
    assert_eq!(crouched.player().stance, moho_physics::Stance::Crouch);
}

#[test]
fn standing_under_an_overhang_is_refused_and_not_retried() {
    let mut sim = refused_under_the_overhang();

    walk_to(&mut sim, 5.8);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "once clear of the ceiling the player stood up by itself"
    );
    assert!(
        (sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE,
        "the eye is at crouched height, got {}",
        sim.player_eye().y
    );
}

#[test]
fn player_stance_follows_the_body_once_a_rise_is_refused() {
    let under_overhang = refused_under_the_overhang();
    let under_gap_after_crouch = refused_under_the_gap(&crouch_press());
    let under_gap_after_prone = refused_under_the_gap(&prone_press());

    assert_eq!(under_overhang.player_stance(), Posture::Crouched);
    assert_eq!(under_gap_after_crouch.player_stance(), Posture::Prone);
    assert_eq!(under_gap_after_prone.player_stance(), Posture::Prone);
}

#[test]
fn crouch_and_prone_pressed_together_want_prone_on_that_tick() {
    let mut sim = settled_for_prone_on(flat_floor());
    let both = SearchlightCommand {
        crouch: true,
        prone: true,
        ..SearchlightCommand::default()
    };

    sim.tick(&both, DT);

    assert_eq!(sim.player_stance(), Posture::Prone);
}

#[test]
fn crouching_again_once_clear_of_the_overhang_stands_up() {
    let mut sim = refused_under_the_overhang();
    walk_to(&mut sim, 5.8);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), CROUCH_TICKS);

    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    assert!(
        (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
        "the eye is at standing height, got {}",
        sim.player_eye().y
    );
}

#[test]
fn jump_while_crouched_stands_up_without_leaving_the_ground() {
    let mut sim = crouched_on(flat_floor());
    let jump = SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let mut states = Vec::new();

    for _ in 0..3 {
        sim.tick(&jump, DT);
        states.push(sim.player());
    }
    for _ in 3..(CROUCH_TICKS + 12) {
        sim.tick(&idle(), DT);
        states.push(sim.player());
    }

    for (tick, state) in states.iter().enumerate() {
        assert!(
            state.grounded && state.velocity.y.abs() < 0.5,
            "tick {}: the player left the ground, {state:?}",
            tick + 1
        );
    }
    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    assert!(
        (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
        "after the crouch time the eye is at standing height, got {}",
        sim.player_eye().y
    );
}

#[test]
fn sprint_while_crouched_stands_up_then_sprints() {
    let mut sim = crouched_on(long_floor());
    hold(&mut sim, &moving(1.0, 0.0, None, false), 30);
    let crouch_walk = ground_speed(&sim);
    let sprint = moving(1.0, 0.0, None, true);
    let mut rising = Vec::new();
    let mut unsettled_at_tick_1 = false;

    for tick in 1..CROUCH_TICKS {
        sim.tick(&sprint, DT);
        rising.push(ground_speed(&sim));
        if tick == 1 {
            unsettled_at_tick_1 = sim.player().from != moho_physics::Stance::Stand;
        }
    }
    let stamina_while_rising = sim.stamina();
    sim.tick(&sprint, DT);
    let after_leg = sim.player();
    let eye_after_leg = sim.player_eye().y;
    hold(&mut sim, &sprint, 30);

    assert!(
        (crouch_walk - 2.0).abs() < 0.1,
        "a crouched walk is half the 4 m/s walk, got {crouch_walk}"
    );
    assert!(
        rising.iter().all(|&speed| speed < 4.1),
        "the player sprinted while still rising: {rising:?}"
    );
    assert_eq!(
        stamina_while_rising, 5.0,
        "the rise drained stamina as if sprinting"
    );
    assert!(
        unsettled_at_tick_1,
        "the rise had not begun on the first sprint tick"
    );
    assert_eq!(after_leg.stance, moho_physics::Stance::Stand);
    assert_eq!(
        after_leg.from,
        moho_physics::Stance::Stand,
        "the leg is not settled on the 18th tick"
    );
    assert!(
        (eye_after_leg - STANDING_EYE).abs() < EYE_TOLERANCE,
        "the eye is at standing height on the 18th tick, got {eye_after_leg}"
    );
    assert!(
        (ground_speed(&sim) - 7.0).abs() < 0.1,
        "once standing the player sprints at 7 m/s, got {}",
        ground_speed(&sim)
    );
}
