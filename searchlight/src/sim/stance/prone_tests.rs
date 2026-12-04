use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, flat_floor, long_floor, world_with};

#[test]
fn prone_from_standing_crouches_first_then_lies_down() {
    let mut sim = settled_for_prone_on(flat_floor());
    let mut states = Vec::new();
    let mut eyes = vec![sim.player_eye().y];

    sim.tick(&prone_press(), DT);
    states.push(sim.player());
    eyes.push(sim.player_eye().y);
    for _ in 1..(CROUCH_TICKS + PRONE_TICKS) {
        sim.tick(&idle(), DT);
        states.push(sim.player());
        eyes.push(sim.player_eye().y);
    }

    for (tick, state) in states[..CROUCH_TICKS].iter().enumerate() {
        assert_eq!(
            state.stance,
            moho_physics::Stance::Crouch,
            "tick {}: the player went toward prone, not crouch",
            tick + 1
        );
    }
    assert_eq!(
        states[CROUCH_TICKS - 1].from,
        moho_physics::Stance::Crouch,
        "the crouch is not settled after the crouch time"
    );
    assert!(
        (eyes[CROUCH_TICKS] - CROUCHED_EYE).abs() < EYE_TOLERANCE,
        "the eye is at crouched height after the crouch time, got {}",
        eyes[CROUCH_TICKS]
    );
    assert_eq!(
        states[CROUCH_TICKS].stance,
        moho_physics::Stance::Prone,
        "the prone leg starts on the tick after the crouch settles"
    );
    assert_ne!(
        states[CROUCH_TICKS + PRONE_TICKS - 2].from,
        moho_physics::Stance::Prone,
        "the player was prone a tick before the prone time had passed"
    );
    let lying = &states[CROUCH_TICKS + PRONE_TICKS - 1];
    assert_eq!(lying.stance, moho_physics::Stance::Prone);
    assert_eq!(
        lying.from,
        moho_physics::Stance::Prone,
        "the prone leg is not settled after the prone time more"
    );
    assert!(
        (eyes[CROUCH_TICKS + PRONE_TICKS] - PRONE_EYE).abs() < EYE_TOLERANCE,
        "the eye is at prone height after both times, got {}",
        eyes[CROUCH_TICKS + PRONE_TICKS]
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
}

#[test]
fn player_stance_is_the_target_on_the_tick_of_the_press() {
    let mut sim = settled_for_prone_on(flat_floor());
    let standing = sim.player_stance();

    sim.tick(&prone_press(), DT);

    let after_prone_press = sim.player_stance();
    let body = sim.player().stance;
    assert_eq!(standing, Posture::Standing, "a settled player stands");
    assert_eq!(
        after_prone_press,
        Posture::Prone,
        "the stance shows the target on the tick of the press"
    );
    assert_ne!(
        body,
        moho_physics::Stance::Prone,
        "the body is still on its way down, so the stance is not read off the body"
    );

    hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

    assert_eq!(
        sim.player_stance(),
        Posture::Prone,
        "it stays prone once down"
    );
}

#[test]
fn each_key_from_prone_ends_in_its_stance() {
    let jump = SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    // (the key, what the first ticks hold, how many ticks until the body is settled, the
    // stance it ends in)
    let rows = [
        (
            "crouch",
            crouch_press(),
            PRONE_TICKS,
            moho_physics::Stance::Crouch,
        ),
        (
            "prone",
            prone_press(),
            CROUCH_TICKS + PRONE_TICKS,
            moho_physics::Stance::Stand,
        ),
        (
            "jump",
            jump,
            CROUCH_TICKS + PRONE_TICKS,
            moho_physics::Stance::Stand,
        ),
    ];

    for (key, press, ticks, expected) in rows {
        let mut sim = prone_on(flat_floor());
        let mut grounded = Vec::new();
        let mut states = Vec::new();
        let rest = idle();

        for tick in 0..ticks {
            let held = if tick == 0 || (key == "jump" && tick < 3) {
                &press
            } else {
                &rest
            };
            sim.tick(held, DT);
            let state = sim.player();
            grounded.push(state.grounded && state.velocity.y.abs() < 0.5);
            states.push(state);
        }

        if expected == moho_physics::Stance::Stand {
            assert_eq!(
                states[0].stance,
                moho_physics::Stance::Crouch,
                "{key} from prone goes up through crouch"
            );
            assert_ne!(
                states[ticks - 2].from,
                moho_physics::Stance::Stand,
                "{key} from prone: the body stood a tick before the crouch and prone times"
            );
        }
        let state = sim.player();
        assert_eq!(state.stance, expected, "{key} from prone");
        assert_eq!(
            state.from, expected,
            "{key} from prone: the body is not settled after {ticks} ticks"
        );
        assert!(
            grounded.iter().all(|&on_the_ground| on_the_ground),
            "{key} from prone: the player left the ground, {grounded:?}"
        );
    }
}

#[test]
fn sprint_from_prone_stands_through_crouch_then_sprints() {
    let mut sim = prone_on(long_floor());
    hold(&mut sim, &moving(1.0, 0.0, None, false), 30);
    let crawl = ground_speed(&sim);
    let sprint = moving(1.0, 0.0, None, true);
    let mut rising = Vec::new();
    let mut stance_at_tick_1 = moho_physics::Stance::Prone;

    for tick in 1..(CROUCH_TICKS + PRONE_TICKS) {
        sim.tick(&sprint, DT);
        rising.push(ground_speed(&sim));
        if tick == 1 {
            stance_at_tick_1 = sim.player().stance;
        }
    }
    let stamina_while_rising = sim.stamina();
    sim.tick(&sprint, DT);
    let after_both_legs = sim.player();
    let eye_after_both_legs = sim.player_eye().y;
    hold(&mut sim, &sprint, 30);

    assert!(
        (crawl - 0.8).abs() < 0.1,
        "a crawl is a fifth of the 4 m/s walk, got {crawl}"
    );
    assert!(
        rising.iter().all(|&speed| speed < 4.1),
        "the player sprinted while still rising: {rising:?}"
    );
    assert_eq!(
        stamina_while_rising, 5.0,
        "the rise drained stamina as if sprinting"
    );
    assert_eq!(
        stance_at_tick_1,
        moho_physics::Stance::Crouch,
        "sprint from prone did not start up through crouch"
    );
    assert_eq!(after_both_legs.stance, moho_physics::Stance::Stand);
    assert_eq!(
        after_both_legs.from,
        moho_physics::Stance::Stand,
        "the legs are not settled after the crouch and prone times together"
    );
    assert!(
        (eye_after_both_legs - STANDING_EYE).abs() < EYE_TOLERANCE,
        "the eye is at standing height after both times, got {eye_after_both_legs}"
    );
    assert!(
        (ground_speed(&sim) - 7.0).abs() < 0.1,
        "once standing the player sprints at 7 m/s, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn crawling_covers_less_ground_than_crouch_walking() {
    let mut crouched = crouched_on(long_floor());
    let mut lying = prone_on(long_floor());

    let crouch_walked = covered(&mut crouched, &walking(None), 60);
    let crawled = covered(&mut lying, &walking(None), 60);

    assert!(crawled > 0.3, "the prone player barely moved: {crawled}");
    assert!(
        crawled > crouch_walked * 0.3 && crawled < crouch_walked * 0.5,
        "crawled {crawled} m vs crouch-walked {crouch_walked} m: 0.2 against 0.5 of a walk"
    );
}

#[test]
fn a_prone_player_has_a_stance_scale_of_a_fifth_on_movement_speed() {
    let mut lying = prone_on(flat_floor());
    lying.tick(&walking(None), DT);

    assert_eq!(
        movement_speed(&lying, SourceLabel::Stance),
        [Verb::Scale(0.2)]
    );
    assert!((lying.stat(Stat::MovementSpeed) - 0.2).abs() < 1e-5);
}

#[test]
fn a_prone_player_crawls_under_a_0_6_m_gap() {
    let mut crouched = crouched_on(gap_world());
    let mut lying = prone_on(gap_world());

    hold(&mut crouched, &walking(None), 600);
    crawl_to(&mut lying, 5.6);

    assert!(
        crouched.player().position.z < 2.0,
        "a crouched player walked into the gap, it is at {:?}",
        crouched.player().position
    );
    assert_eq!(lying.player().stance, moho_physics::Stance::Prone);
}

#[test]
fn rising_under_a_low_gap_is_refused() {
    for (key, press) in [("crouch", crouch_press()), ("prone", prone_press())] {
        let mut sim = refused_under_the_gap(&press);

        crawl_to(&mut sim, 6.2);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "{key}: once clear of the gap the player rose by itself"
        );
    }
}

#[test]
fn crouching_again_once_clear_of_the_gap_rises_to_crouch() {
    let mut sim = refused_under_the_gap(&crouch_press());
    crawl_to(&mut sim, 6.2);
    hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), PRONE_TICKS);

    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
    );
    // Measured from the body's own feet (the hull centre less its height), since a long crawl
    // leaves the hull resting a skin above the floor.
    let feet = state.position.y - sim.hull_centre_height(state.stance);
    let eye_over_the_feet = sim.player_eye().y - feet;
    assert!(
        (eye_over_the_feet - CROUCHED_EYE).abs() < EYE_TOLERANCE,
        "the eye is at crouched height over the feet, got {eye_over_the_feet}"
    );
}

#[test]
fn the_prone_key_from_prone_under_a_1_2_m_overhang_rises_to_crouch_and_stays() {
    let mut sim = prone_on(overhang_world());
    crawl_to(&mut sim, 3.5);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let mut highest = sim.player_eye().y;

    sim.tick(&prone_press(), DT);
    for _ in 0..(CROUCH_TICKS + PRONE_TICKS + 60) {
        sim.tick(&idle(), DT);
        highest = highest.max(sim.player_eye().y);
    }

    let under = sim.player();
    assert_eq!(
        (under.stance, under.from),
        (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
        "the prone key under the overhang should rise to crouch and no further"
    );
    assert!(
        highest < 1.2,
        "the eye rose to {highest} m, into the overhang"
    );
    walk_to(&mut sim, 5.8);
    hold(&mut sim, &idle(), SETTLE_TICKS + CROUCH_TICKS);
    let clear = sim.player();
    assert_eq!(
        (clear.stance, clear.from),
        (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
        "once clear of the overhang the player stood up by itself"
    );
}

#[test]
fn a_second_prone_press_during_the_crouch_half_ends_standing_never_prone() {
    let mut sim = settled_for_prone_on(flat_floor());
    let mut stances = Vec::new();

    for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
        let command = if tick == 1 || tick == 5 {
            prone_press()
        } else {
            idle()
        };
        sim.tick(&command, DT);
        stances.push(sim.player().stance);
    }

    assert!(
        !stances.contains(&moho_physics::Stance::Prone),
        "the player reached prone: {stances:?}"
    );
    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Stand, moho_physics::Stance::Stand)
    );
}

#[test]
fn a_crouch_press_during_the_prone_leg_ends_settled_crouched() {
    let mut sim = settled_for_prone_on(flat_floor());

    for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
        let command = match tick {
            1 => prone_press(),
            25 => crouch_press(),
            _ => idle(),
        };
        sim.tick(&command, DT);
        if tick == 24 {
            assert_eq!(
                sim.player().stance,
                moho_physics::Stance::Prone,
                "the prone leg was not running at tick 24"
            );
        }
    }

    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
    );
}

#[test]
fn a_jump_while_going_prone_never_leaves_the_ground_and_ends_standing() {
    let jump = SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let mut sim = settled_for_prone_on(flat_floor());
    let mut airborne = Vec::new();

    for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
        let command = match tick {
            1 => prone_press(),
            10..=12 => jump,
            _ => idle(),
        };
        sim.tick(&command, DT);
        let state = sim.player();
        if !state.grounded || state.velocity.y.abs() > 0.5 {
            airborne.push(tick);
        }
    }

    assert!(airborne.is_empty(), "left the ground on ticks {airborne:?}");
    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Stand, moho_physics::Stance::Stand)
    );
}

#[test]
fn sprint_held_while_prone_under_the_gap_stays_prone_at_crawl_pace_and_keeps_stamina() {
    let mut sim = prone_on(gap_world());
    crawl_to(&mut sim, 3.5);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let stamina = sim.stamina();
    let sprint = moving(1.0, 0.0, None, true);
    let mut fastest = 0.0_f32;

    for _ in 0..120 {
        sim.tick(&sprint, DT);
        fastest = fastest.max(ground_speed(&sim));
    }

    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Prone, moho_physics::Stance::Prone)
    );
    assert!(
        fastest <= 0.8 + 0.05,
        "the player moved at {fastest} m/s, over the 0.8 m/s crawl"
    );
    assert_eq!(sim.stamina(), stamina, "the refused sprint drained stamina");
}

#[test]
fn a_ray_at_each_lying_part_hits_it_at_a_yaw_that_is_no_right_angle() {
    let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
    let sim = turned(prone_on(flat_floor()), 1.0);

    for part in [
        BodyPart::Head,
        BodyPart::Torso,
        BodyPart::LeftLeg,
        BodyPart::RightLeg,
    ] {
        let slot = BodyPart::ALL
            .iter()
            .position(|&p| p == part)
            .expect("BodyPart::ALL lists every part");

        let struck = struck_from_above(&sim, lying[slot].offset);

        assert_eq!(struck, Some(SurfaceTag::Player(part)), "yaw 1.0: {part:?}");
    }
}

#[test]
fn a_standing_player_goes_prone_in_front_of_the_gap_and_crawls_under() {
    let mut sim = settled_for_prone_on(gap_world());

    sim.tick(&prone_press(), DT);
    hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS);
    let lying = sim.player();
    crawl_to(&mut sim, 5.6);

    assert_eq!(
        (lying.stance, lying.from),
        (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
        "the legs were not done in front of the gap"
    );
    assert!(lying.position.z < 1.0, "the player was already at the gap");
    assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
}

#[test]
fn targets_never_get_a_prone_stature_though_the_player_has_one() {
    let config = prone_config();

    let target = standing_or_crouching_only(config.character_body);

    assert!(
        config.character_body.prone.is_some(),
        "the player lies down"
    );
    assert_eq!(target.prone, None);
    assert_eq!(target.standing, config.character_body.standing);
    assert_eq!(target.crouched, config.character_body.crouched);
}

#[test]
fn a_prone_press_just_after_take_off_still_ends_prone_after_landing() {
    let jump = SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let mut sim = settled_for_prone_on(flat_floor());
    let mut airborne_when_the_crouch_settled = false;

    sim.tick(&jump, DT);
    for tick in 2..=200 {
        let command = if tick == 4 { prone_press() } else { idle() };
        sim.tick(&command, DT);
        if tick == 4 + CROUCH_TICKS {
            airborne_when_the_crouch_settled = !sim.player().grounded;
        }
    }

    assert!(
        airborne_when_the_crouch_settled,
        "the crouch half settled on the ground, so this proves nothing"
    );
    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
        "the prone press was lost while the player was in the air"
    );
}

#[test]
fn walking_off_a_ledge_during_the_crouch_half_still_ends_prone_after_landing() {
    // The floor ends at z = 0.5 and drops 3 m.
    let world = world_with(&[
        (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 0.5)),
        (Vec3::new(-30.0, -4.0, 0.5), Vec3::new(30.0, -3.0, 60.0)),
    ]);
    let mut sim = SearchlightSim::new(world, Vec3::new(0.0, 0.0, -3.0), &[], prone_config());
    hold(&mut sim, &idle(), SETTLE_TICKS);
    for _ in 0..300 {
        if sim.player().position.z >= 0.7 {
            break;
        }
        sim.tick(&walking(None), DT);
    }
    assert!(
        sim.player().grounded,
        "the player was off the ledge already"
    );
    let press = SearchlightCommand {
        prone: true,
        ..walking(None)
    };
    let mut airborne_when_the_crouch_settled = false;

    sim.tick(&press, DT);
    for tick in 2..=300 {
        sim.tick(&walking(None), DT);
        if tick == CROUCH_TICKS {
            airborne_when_the_crouch_settled = !sim.player().grounded;
        }
    }
    hold(&mut sim, &idle(), 200);

    assert!(
        airborne_when_the_crouch_settled,
        "the player was on the ground when the crouch half settled"
    );
    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
        "the prone press was lost while the player was in the air"
    );
}

/// A floor and a wall 0.6 m to the player's left (+X) at the spawn, running 3 m either way.
fn wall_beside_world() -> PhysicsWorld {
    world_with(&[
        (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
        (Vec3::new(0.6, 0.0, -3.0), Vec3::new(1.0, 2.0, 3.0)),
    ])
}

#[test]
fn a_wall_beside_a_prone_player_stops_the_turn() {
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: 0.02,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let mut lying = prone_on(wall_beside_world());
    let mut standing = settled_for_prone_on(wall_beside_world());
    let mut in_the_open = prone_on(flat_floor());
    let mut furthest = f32::MIN;

    for _ in 0..120 {
        lying.tick(&turn, DT);
        furthest = furthest.max(lying.player().yaw);
    }
    hold(&mut standing, &turn, 120);
    hold(&mut in_the_open, &turn, 120);

    assert!(
        furthest > 0.5 && furthest < 0.6,
        "the lying player's view turned to {furthest} rad: a 1.8 m body 0.35 m from the wall \
             clears it only up to about 0.57 rad"
    );
    assert!(
        (standing.player().yaw - 2.4).abs() < 1e-3,
        "a standing player turns freely, got {}",
        standing.player().yaw
    );
    assert!(
        (in_the_open.player().yaw - 2.4).abs() < 1e-3,
        "a lying player in the open turns freely, got {}",
        in_the_open.player().yaw
    );
}

fn swing(yaw_delta: f32) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

/// The signed turn from yaw `before` to yaw `after`, in `(-PI, PI]`.
fn turned_by(before: f32, after: f32) -> f32 {
    let wrapped = (after - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
    wrapped - std::f32::consts::PI
}

#[test]
fn a_fast_swing_prone_turns_at_most_the_prone_rate() {
    let cap = prone_turn_per_tick();
    // (the swing asked, the turn taken); 3.0 rad stays clear of the wrap at PI.
    let rows = [(1.5, cap), (-3.0, -cap), (cap / 2.0, cap / 2.0)];

    for (asked, expected) in rows {
        let mut lying = prone_on(flat_floor());
        let before = lying.player().yaw;

        lying.tick(&swing(asked), DT);

        let turn = turned_by(before, lying.player().yaw);
        assert!(
            (turn - expected).abs() < 1e-4,
            "a swing of {asked} rad turned the lying view {turn}, expected {expected}"
        );
    }
    let mut standing = settled_for_prone_on(flat_floor());
    let before = standing.player().yaw;
    standing.tick(&swing(1.5), DT);
    let standing_turn = turned_by(before, standing.player().yaw);
    assert!(
        (standing_turn - 1.5).abs() < 1e-3,
        "a standing view turns freely, got {standing_turn}"
    );
}

#[test]
fn the_excess_of_a_prone_swing_is_dropped_not_carried() {
    let mut lying = prone_on(flat_floor());
    lying.tick(&swing(1.5), DT);
    let after_swing = lying.player().yaw;

    hold(&mut lying, &idle(), 30);

    assert_eq!(lying.player().yaw, after_swing);
}

#[test]
fn a_fast_swing_during_the_prone_leg_turns_at_most_the_prone_rate() {
    let mut sim = settled_for_prone_on(flat_floor());
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.tick(&prone_press(), DT);
    let cap = prone_turn_per_tick();

    for _ in 0..10 {
        let state = sim.player();
        assert_ne!(state.from, state.stance, "the prone leg is not running");
        let before = state.yaw;

        sim.tick(&swing(1.5), DT);

        let turn = turned_by(before, sim.player().yaw);
        assert!(
            (turn - cap).abs() < 1e-4,
            "turned {turn} in the prone leg, the cap is {cap}"
        );
    }
}

/// A prone player on the prone tuning who has just pressed crouch, so the prone leg runs
/// up toward crouched.
fn rising_from_prone() -> SearchlightSim {
    let mut sim = prone_on(flat_floor());
    sim.tick(&crouch_press(), DT);
    sim.drain_feedback();
    let state = sim.player();
    assert_ne!(state.from, state.stance, "the rising leg is not running");
    sim
}

#[test]
fn a_fast_swing_rising_from_prone_turns_at_most_the_prone_rate() {
    let mut sim = rising_from_prone();
    let cap = prone_turn_per_tick();

    for _ in 0..10 {
        let before = sim.player().yaw;

        sim.tick(&swing(1.5), DT);

        let turn = turned_by(before, sim.player().yaw);
        assert!(
            (turn - cap).abs() < 1e-4,
            "turned {turn} rising from prone, the cap is {cap}"
        );
    }
}

#[test]
fn firing_rising_from_prone_spends_no_round() {
    let mut sim = rising_from_prone();
    let rounds = sim.rifle().magazine().rounds();
    let mut feedback = Vec::new();

    for _ in 0..30 {
        sim.tick(&fire_command(), DT);
        feedback.extend(sim.drain_feedback());
    }

    let state = sim.player();
    assert_ne!(state.from, state.stance, "the rising leg had ended");
    assert_eq!(sim.rifle().magazine().rounds(), rounds);
    assert!(
        feedback.is_empty(),
        "a refused pull gives no feedback: {feedback:?}"
    );
}

#[test]
fn pressing_prone_crouched_while_swinging_turns_at_most_the_prone_rate() {
    let mut sim = crouched_for_prone_with_a_rifle();
    let before = sim.player().yaw;
    let press_and_swing = SearchlightCommand {
        prone: true,
        ..swing(1.5)
    };

    sim.tick(&press_and_swing, DT);

    let turn = turned_by(before, sim.player().yaw);
    let cap = prone_turn_per_tick();
    assert!(
        (turn - cap).abs() < 1e-4,
        "the tick that starts the prone leg turned {turn}, the cap is {cap}"
    );
}

#[test]
fn pressing_prone_standing_while_swinging_turns_freely_as_only_a_crouch_leg_starts() {
    let mut sim = settled_for_prone_on(flat_floor());
    let before = sim.player().yaw;
    let press_and_swing = SearchlightCommand {
        prone: true,
        ..swing(1.5)
    };

    sim.tick(&press_and_swing, DT);

    let turn = turned_by(before, sim.player().yaw);
    assert!(
        (turn - 1.5).abs() < 1e-3,
        "a standing player starting the crouch leg turns freely, turned {turn}"
    );
}

#[test]
fn firing_held_through_a_whole_stance_change_fires_only_once_settled_at_the_target() {
    // (what, the body at the start, the key that changes it, the stance it ends in)
    let cases = [
        (
            "down to prone",
            settled_for_prone_on(flat_floor()),
            prone_press(),
            moho_physics::Stance::Prone,
        ),
        (
            "up from prone",
            prone_on(flat_floor()),
            prone_press(),
            moho_physics::Stance::Stand,
        ),
    ];

    for (what, mut sim, press, target) in cases {
        sim.drain_feedback();
        let mut settled_at = None;
        let mut first_shot = None;

        for tick in 0..150 {
            let command = SearchlightCommand {
                fire: true,
                ..if tick == 0 { press } else { idle() }
            };
            let rounds = sim.rifle().magazine().rounds();

            sim.tick(&command, DT);

            let state = sim.player();
            if settled_at.is_none() && (state.from, state.stance) == (target, target) {
                settled_at = Some(tick);
            }
            if first_shot.is_none() && sim.rifle().magazine().rounds() < rounds {
                first_shot = Some(tick);
            }
            sim.drain_feedback();
        }

        assert!(settled_at.is_some(), "{what}: the body never settled");
        assert_eq!(
            first_shot, settled_at,
            "{what}: the first shot is on the tick the body settles"
        );
    }
}

#[test]
fn a_crouched_player_in_the_air_wanting_prone_turns_freely_until_the_prone_leg_can_start() {
    // The floor ends at z = 0.5 and drops 3 m.
    let world = world_with(&[
        (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 0.5)),
        (Vec3::new(-30.0, -4.0, 0.5), Vec3::new(30.0, -3.0, 60.0)),
    ]);
    let mut sim = SearchlightSim::new(world, Vec3::new(0.0, 0.0, -3.0), &[], prone_config());
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    for _ in 0..300 {
        if !sim.player().grounded {
            break;
        }
        sim.tick(&walking(None), DT);
    }
    let state = sim.player();
    assert!(!state.grounded, "the player never left the ledge");
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
    );
    let cap = prone_turn_per_tick();
    let mut press = SearchlightCommand {
        prone: true,
        ..swing(1.5)
    };
    let mut airborne_ticks = 0;
    let mut capped_on_the_ground = false;

    for _ in 0..200 {
        let before = sim.player();
        let settled_crouch =
            before.from == before.stance && before.stance == moho_physics::Stance::Crouch;
        if !settled_crouch {
            break;
        }

        sim.tick(&press, DT);
        press.prone = false;

        let turn = turned_by(before.yaw, sim.player().yaw);
        if before.grounded {
            assert!(
                (turn - cap).abs() < 1e-4,
                "the tick the prone leg can start turned {turn}, the cap is {cap}"
            );
            capped_on_the_ground = true;
        } else {
            airborne_ticks += 1;
            assert!(
                (turn - 1.5).abs() < 1e-3,
                "airborne tick {airborne_ticks} turned {turn}: the body is not prone"
            );
        }
    }

    assert!(airborne_ticks > 5, "the fall was too short to pin anything");
    assert!(
        capped_on_the_ground,
        "the player never landed to start the leg"
    );
}

/// What one tick of a swing-and-fire did to a body, with the leg as the tick found it and
/// left it.
#[derive(Debug)]
struct LegTick {
    settled_before: bool,
    settled_after: bool,
    turn: f32,
    fired: bool,
}

/// Ticks `sim` `count` times, `first` on the first and a plain swing-and-fire after, and
/// records each.
fn swing_and_fire(
    sim: &mut SearchlightSim,
    first: SearchlightCommand,
    count: usize,
) -> Vec<LegTick> {
    let held = SearchlightCommand {
        fire: true,
        ..swing(1.5)
    };
    (0..count)
        .map(|tick| {
            let command = if tick == 0 {
                SearchlightCommand {
                    fire: true,
                    movement: CharacterCommand {
                        yaw_delta: 1.5,
                        ..first.movement
                    },
                    ..first
                }
            } else {
                held
            };
            let before = sim.player();
            let rounds = sim.rifle().magazine().rounds();

            sim.tick(&command, DT);

            let after = sim.player();
            sim.drain_feedback();
            LegTick {
                settled_before: before.from == before.stance,
                settled_after: after.from == after.stance,
                turn: turned_by(before.yaw, after.yaw),
                fired: sim.rifle().magazine().rounds() < rounds,
            }
        })
        .collect()
}

#[test]
fn the_tick_a_prone_leg_ends_turns_capped_and_fires_only_once_settled() {
    let cap = prone_turn_per_tick();
    let cases = [
        ("rising from prone", crouch_press(), true),
        ("lying down from crouched", prone_press(), false),
    ];

    for (what, press, rising) in cases {
        let mut sim = if rising {
            prone_on(flat_floor())
        } else {
            crouched_for_prone_with_a_rifle()
        };
        sim.drain_feedback();

        let ticks = swing_and_fire(&mut sim, press, 90);

        let first_settled = ticks
            .iter()
            .position(|tick| tick.settled_after)
            .expect("the leg ends");
        let first_fired = ticks.iter().position(|tick| tick.fired);
        assert_eq!(
            first_fired,
            Some(first_settled),
            "{what}: the first shot is on the tick the leg ends: {ticks:?}"
        );
        for (i, tick) in ticks.iter().enumerate() {
            assert!(
                !tick.fired || tick.settled_after,
                "{what}: tick {i} fired mid-leg: {tick:?}"
            );
            let capped = !rising || !tick.settled_before || i == 0;
            let expected = if capped { cap } else { 1.5 };
            assert!(
                (tick.turn - expected).abs() < 1e-3,
                "{what}: tick {i} turned {} not {expected}: {tick:?}",
                tick.turn
            );
        }
    }
}

#[test]
fn reversing_a_prone_leg_mid_way_keeps_the_turn_capped_and_the_hands_busy() {
    let cap = prone_turn_per_tick();
    let mut sim = rising_from_prone();
    let mut ticks = swing_and_fire(&mut sim, SearchlightCommand::default(), 10);

    ticks.extend(swing_and_fire(&mut sim, prone_press(), 90));

    let first_settled = ticks
        .iter()
        .skip(10)
        .position(|tick| tick.settled_after)
        .map(|i| i + 10)
        .expect("the reversed leg ends");
    for (i, tick) in ticks.iter().enumerate() {
        assert!(
            (tick.turn - cap).abs() < 1e-3,
            "tick {i} turned {} not the cap {cap}: {tick:?}",
            tick.turn
        );
        assert!(
            !tick.fired || i >= first_settled,
            "tick {i} fired before the reversed leg ended at {first_settled}: {tick:?}"
        );
    }
    assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
}

#[test]
fn a_fast_swing_prone_does_not_cap_the_pitch() {
    let mut lying = prone_on(flat_floor());
    let before = lying.player().pitch;
    let command = SearchlightCommand {
        movement: CharacterCommand {
            pitch_delta: 0.3,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };

    lying.tick(&command, DT);

    let looked = (lying.player().pitch - before).abs();
    assert!(
        (looked - 0.3).abs() < 1e-4,
        "the pitch moved {looked} of the 0.3 asked"
    );
}

/// A crouched player on the prone tuning with a loaded rifle, at rest.
fn crouched_for_prone_with_a_rifle() -> SearchlightSim {
    let mut sim = settled_for_prone_on(flat_floor());
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "pressing crouch never crouched the player"
    );
    sim.drain_feedback();
    sim
}

fn fire_command() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    }
}

#[test]
fn firing_during_the_prone_leg_spends_no_round() {
    let mut sim = crouched_for_prone_with_a_rifle();
    let rounds = sim.rifle().magazine().rounds();
    let press_and_fire = SearchlightCommand {
        prone: true,
        fire: true,
        ..SearchlightCommand::default()
    };
    let mut feedback = Vec::new();

    sim.tick(&press_and_fire, DT);
    feedback.extend(sim.drain_feedback());
    for _ in 0..30 {
        sim.tick(&fire_command(), DT);
        feedback.extend(sim.drain_feedback());
    }

    let state = sim.player();
    assert_ne!(state.from, state.stance, "the prone leg had ended");
    assert_eq!(state.stance, moho_physics::Stance::Prone);
    assert_eq!(sim.rifle().magazine().rounds(), rounds);
    assert!(
        feedback.is_empty(),
        "a refused pull gives no feedback: {feedback:?}"
    );
}

#[test]
fn firing_during_the_crouch_leg_spends_no_round() {
    let mut sim = settled_for_prone_on(flat_floor());
    sim.drain_feedback();
    let rounds = sim.rifle().magazine().rounds();
    let crouch_and_fire = SearchlightCommand {
        crouch: true,
        fire: true,
        ..SearchlightCommand::default()
    };
    let mut feedback = Vec::new();

    sim.tick(&crouch_and_fire, DT);
    feedback.extend(sim.drain_feedback());
    for _ in 0..5 {
        sim.tick(&fire_command(), DT);
        feedback.extend(sim.drain_feedback());
    }

    let state = sim.player();
    assert_ne!(state.from, state.stance, "the crouch leg had ended");
    assert_eq!(sim.rifle().magazine().rounds(), rounds);
    assert!(
        feedback.is_empty(),
        "a refused pull gives no feedback: {feedback:?}"
    );
}

#[test]
fn firing_once_prone_fires() {
    let mut sim = crouched_for_prone_with_a_rifle();
    sim.tick(&prone_press(), DT);
    hold(&mut sim, &idle(), PRONE_TICKS + SETTLE_TICKS);
    sim.drain_feedback();
    let rounds = sim.rifle().magazine().rounds();

    sim.tick(&fire_command(), DT);

    assert_eq!(sim.drain_feedback(), [Feedback::Fired]);
    assert_eq!(sim.rifle().magazine().rounds(), rounds - 1);
}
