use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, flat_floor};

const BURST: usize = 5;

/// The test tuning with the rifle's 6-tick cooldown and shipped legs, and nothing but a
/// burst's own fire spread opening the cone: no kick lifts the view and the muzzle sits on
/// the eye axis, so a round's heading is the shot's scatter.
fn stance_config() -> SimConfig {
    let mut config = prone_config();
    crate::test_support::muzzle_on_the_eye_axis(&mut config);
    config.cooldown_ticks = 6;
    config.accuracy.kick_per_shot = 0.0;
    config
}

fn settled_in(stance: Posture, config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    match stance {
        Posture::Standing => {}
        Posture::Crouched => {
            sim.tick(&crouch_press(), DT);
            hold(&mut sim, &idle(), CROUCH_TICKS + SETTLE_TICKS);
        }
        Posture::Prone => {
            sim.tick(&prone_press(), DT);
            hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        }
    }
    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (engine_stance(stance), engine_stance(stance)),
        "the player never came to rest {stance:?}"
    );
    sim
}

/// One shot: the spread the crosshair showed as it left, and its heading as `(x, y)`
/// tangents off the view direction (+Z).
#[derive(Debug)]
struct StanceShot {
    shown: f32,
    offset: (f32, f32),
}

impl StanceShot {
    fn reach(&self) -> f32 {
        self.offset.0.hypot(self.offset.1)
    }
}

/// Holds the trigger until `count` rounds have left.
fn stance_burst(sim: &mut SearchlightSim, count: usize) -> Vec<StanceShot> {
    let held = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    let mut shots = Vec::new();
    for _ in 0..count * 10 {
        let shown = sim.player_spread();
        sim.tick(&held, DT);
        if sim.drain_feedback().contains(&Feedback::Fired) {
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            shots.push(StanceShot {
                shown,
                offset: (velocity.x / velocity.z, velocity.y / velocity.z),
            });
            if shots.len() == count {
                break;
            }
        }
    }
    assert_eq!(shots.len(), count, "the burst ran out of ticks");
    shots
}

fn group_rms(shots: &[StanceShot]) -> f32 {
    let sum: f32 = shots.iter().map(|shot| shot.reach().powi(2)).sum();
    (sum / shots.len() as f32).sqrt()
}

fn assert_groups_tighter(tighter: &[StanceShot], looser: &[StanceShot]) {
    assert_eq!(tighter.len(), looser.len());
    assert!(
        group_rms(looser) > 0.0,
        "the looser burst did not scatter: {looser:?}"
    );
    assert!(
        group_rms(tighter) < group_rms(looser),
        "rms {} is not under {}",
        group_rms(tighter),
        group_rms(looser)
    );
    assert_eq!(tighter[0].offset, (0.0, 0.0), "the first shot is exact");
    for (index, (tight, loose)) in tighter.iter().zip(looser).enumerate().skip(1) {
        assert!(
            tight.reach() < loose.reach(),
            "shot {index}: {} is not inside {}",
            tight.reach(),
            loose.reach()
        );
    }
}

#[test]
fn the_same_burst_groups_tighter_crouched_than_standing() {
    let config = stance_config();
    let scale = config.accuracy.crouched_cone_scale;
    let mut standing = settled_in(Posture::Standing, config.clone());
    let mut crouched = settled_in(Posture::Crouched, config);

    let upright = stance_burst(&mut standing, BURST);
    let low = stance_burst(&mut crouched, BURST);

    assert_groups_tighter(&low, &upright);
    let ratio = group_rms(&low) / group_rms(&upright);
    assert!(
        (ratio - scale).abs() < 0.05,
        "the group is {ratio} of the standing one, not the {scale} scale"
    );
}
#[test]
fn the_same_burst_groups_tighter_prone_than_crouched() {
    let config = stance_config();
    let scale = config.accuracy.prone_cone_scale / config.accuracy.crouched_cone_scale;
    let mut crouched = settled_in(Posture::Crouched, config.clone());
    let mut prone = settled_in(Posture::Prone, config);

    let low = stance_burst(&mut crouched, BURST);
    let lying = stance_burst(&mut prone, BURST);

    assert_groups_tighter(&lying, &low);
    let ratio = group_rms(&lying) / group_rms(&low);
    assert!(
        (ratio - scale).abs() < 0.05,
        "the group is {ratio} of the crouched one, not the {scale} scale"
    );
}

#[test]
fn a_crouched_burst_shows_a_smaller_crosshair_gap() {
    let config = stance_config();
    let scale = config.accuracy.crouched_cone_scale;
    let mut standing = settled_in(Posture::Standing, config.clone());
    let mut crouched = settled_in(Posture::Crouched, config);

    let upright = stance_burst(&mut standing, BURST);
    let low = stance_burst(&mut crouched, BURST);

    let upright_gap = standing.player_spread();
    let low_gap = crouched.player_spread();
    assert!(upright_gap > 0.0, "the burst opened no gap");
    assert!(
        low_gap < upright_gap,
        "crouched gap {low_gap} is not under standing {upright_gap}"
    );
    assert!(
        (low_gap - upright_gap * scale).abs() < 1e-6,
        "crouched gap {low_gap} is not {scale} of {upright_gap}"
    );
    for (index, (tight, loose)) in low.iter().zip(&upright).enumerate().skip(1) {
        assert!(
            tight.shown < loose.shown,
            "shot {index}: showed {} not under {}",
            tight.shown,
            loose.shown
        );
    }
}

#[test]
fn a_settled_shot_is_exact_in_every_stance() {
    for stance in [Posture::Standing, Posture::Crouched, Posture::Prone] {
        let mut sim = settled_in(stance, stance_config());

        let rested = sim.player_spread();
        let shot = stance_burst(&mut sim, 1);

        assert_eq!(rested, 0.0, "{stance:?}: a gap at rest");
        assert_eq!(shot[0].shown, 0.0, "{stance:?}: a gap as the shot left");
        assert_eq!(shot[0].offset, (0.0, 0.0), "{stance:?}: the shot strayed");
    }
}

#[test]
fn the_cone_tightens_only_once_the_stance_has_settled() {
    let mut config = stance_config();
    // Nothing falls over the leg, so the cone only changes with the stance.
    config.accuracy.settle_seconds = 1000.0;
    let tuning = config.accuracy;
    // (the row, the stance it starts in, the press, the scale from each tick on: the first
    // entry is the scale at rest, each later one starts on the tick a leg settles)
    let rows = [
        (
            "crouching down",
            Posture::Standing,
            crouch_press(),
            vec![
                (1, tuning.standing_cone_scale),
                (CROUCH_TICKS, tuning.crouched_cone_scale),
            ],
        ),
        (
            "standing up",
            Posture::Crouched,
            crouch_press(),
            vec![
                (1, tuning.crouched_cone_scale),
                (CROUCH_TICKS, tuning.standing_cone_scale),
            ],
        ),
        (
            "crouched to prone",
            Posture::Crouched,
            prone_press(),
            vec![
                (1, tuning.crouched_cone_scale),
                (PRONE_TICKS, tuning.prone_cone_scale),
            ],
        ),
        (
            "standing to prone",
            Posture::Standing,
            prone_press(),
            vec![
                (1, tuning.standing_cone_scale),
                (CROUCH_TICKS, tuning.crouched_cone_scale),
                (CROUCH_TICKS + PRONE_TICKS, tuning.prone_cone_scale),
            ],
        ),
    ];
    let fire = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };

    for (row, start, press, scales) in rows {
        let scale_at = |tick: usize| {
            scales
                .iter()
                .rev()
                .find(|(from_tick, _)| *from_tick <= tick)
                .map(|(_, scale)| *scale)
                .expect("the first entry starts at tick 1")
        };
        let at_rest = scales[0].1;
        let last_settle = scales[scales.len() - 1].0;
        // The hands are busy through a leg, so the one shot comes after the last settles.
        let shot_ticks = [last_settle + 7];
        let mut moving = settled_in(start, config.clone());
        let mut staying = settled_in(start, config.clone());
        stance_burst(&mut moving, 3);
        stance_burst(&mut staying, 3);
        hold(&mut moving, &idle(), 10);
        hold(&mut staying, &idle(), 10);
        assert!(
            staying.player_spread() > 0.0,
            "{row}: the burst opened no cone"
        );

        moving.tick(&press, DT);
        staying.tick(&idle(), DT);
        for tick in 1..=last_settle + 8 {
            if tick > 1 {
                let command = if shot_ticks.contains(&tick) {
                    &fire
                } else {
                    &idle()
                };
                moving.tick(command, DT);
                staying.tick(command, DT);
            }

            let scale = scale_at(tick);
            let cone = staying.player_spread() / at_rest;
            assert!(
                (moving.player_spread() - cone * scale).abs() < 1e-6,
                "{row}, tick {tick}: the gap is {}, expected {}",
                moving.player_spread(),
                cone * scale
            );
            if shot_ticks.contains(&tick) {
                let (moved, stayed) = (
                    newest_round_reach(&mut moving),
                    newest_round_reach(&mut staying),
                );
                assert!(
                    stayed > 0.0,
                    "{row}, tick {tick}: the control shot was exact"
                );
                assert!(
                    (moved / stayed - scale / at_rest).abs() < 0.02,
                    "{row}, tick {tick}: the shot strayed {moved} against {stayed}, \
                         not {} of it",
                    scale / at_rest
                );
            }
        }
    }
}

/// How far the round that left this tick leaves the view direction, as a tangent.
fn newest_round_reach(sim: &mut SearchlightSim) -> f32 {
    assert!(
        sim.drain_feedback().contains(&Feedback::Fired),
        "no round left this tick"
    );
    let velocity = sim
        .rounds_in_flight()
        .last()
        .expect("a round fired this tick is in the air")
        .flight
        .velocity;
    (velocity.x / velocity.z).hypot(velocity.y / velocity.z)
}

/// A sim and an identical control that never moves, both from a rest in `start` with a burst
/// fired and the cooldown run out, on a tuning where nothing settles over a test's length.
fn moving_and_staying(start: Posture) -> (SearchlightSim, SearchlightSim) {
    let mut config = stance_config();
    config.accuracy.settle_seconds = 1000.0;
    let mut moving = settled_in(start, config.clone());
    let mut staying = settled_in(start, config);
    for sim in [&mut moving, &mut staying] {
        stance_burst(sim, 3);
        hold(sim, &idle(), 10);
    }
    assert!(staying.player_spread() > 0.0, "the burst opened no cone");
    (moving, staying)
}

#[test]
fn reversing_a_leg_mid_way_keeps_the_last_settled_cone_until_the_new_leg_settles() {
    let (mut moving, mut staying) = moving_and_staying(Posture::Standing);
    let tuning = stance_config().accuracy;
    let fire = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    // Crouch down at tick 1, turn back up at tick 10, crouch again at tick 14: the legs
    // settle crouched at tick 26.
    let presses = [1, 10, 14];
    // The hands are busy through a leg, so the one shot comes after the legs settle.
    let shots = [30];
    let settled_tick = 26;

    for tick in 1..=31 {
        let command = if presses.contains(&tick) {
            crouch_press()
        } else if shots.contains(&tick) {
            fire
        } else {
            idle()
        };
        moving.tick(&command, DT);
        staying.tick(&if shots.contains(&tick) { fire } else { idle() }, DT);

        let scale = if tick < settled_tick {
            tuning.standing_cone_scale
        } else {
            tuning.crouched_cone_scale
        };
        let cone = staying.player_spread() / tuning.standing_cone_scale;
        assert!(
            (moving.player_spread() - cone * scale).abs() < 1e-6,
            "tick {tick}: the gap is {}, expected {}",
            moving.player_spread(),
            cone * scale
        );
        if shots.contains(&tick) {
            let (moved, stayed) = (
                newest_round_reach(&mut moving),
                newest_round_reach(&mut staying),
            );
            assert!(stayed > 0.0, "tick {tick}: the control shot was exact");
            assert!(
                (moved / stayed - scale).abs() < 0.02,
                "tick {tick}: the shot strayed {moved} against {stayed}, not {scale} of it"
            );
        }
    }
    let state = moving.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
        "the legs had not settled crouched"
    );
}

#[test]
fn turning_back_from_a_prone_leg_keeps_the_crouched_cone_throughout() {
    let (mut moving, mut staying) = moving_and_staying(Posture::Crouched);
    let tuning = stance_config().accuracy;
    let fire = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    // Lie down at tick 1, turn back to crouched at tick 20, back and settled by tick 41.
    // The hands are busy through a leg, so the one shot comes after the body settles.
    let shots = [50];
    let mut turned = false;

    for tick in 1..=60 {
        let command = match tick {
            1 => prone_press(),
            20 => crouch_press(),
            _ if shots.contains(&tick) => fire,
            _ => idle(),
        };
        moving.tick(&command, DT);
        staying.tick(&if shots.contains(&tick) { fire } else { idle() }, DT);

        turned |= moving.player().from == moho_physics::Stance::Prone;
        if tick >= 20 {
            assert_ne!(
                moving.player().stance,
                moho_physics::Stance::Prone,
                "tick {tick}: the leg back to crouched never began"
            );
        }
        let cone = staying.player_spread() / tuning.crouched_cone_scale;
        assert!(
            (moving.player_spread() - cone * tuning.crouched_cone_scale).abs() < 1e-6,
            "tick {tick}: the gap is {}, expected {}",
            moving.player_spread(),
            staying.player_spread()
        );
        if shots.contains(&tick) {
            let (moved, stayed) = (
                newest_round_reach(&mut moving),
                newest_round_reach(&mut staying),
            );
            assert!(stayed > 0.0, "tick {tick}: the control shot was exact");
            assert!(
                (moved / stayed - 1.0).abs() < 0.02,
                "tick {tick}: the shot strayed {moved} against {stayed}"
            );
        }
    }
    assert!(turned, "the prone leg never ran before it was turned back");
}

#[test]
fn a_prone_press_held_back_in_the_air_keeps_the_crouched_cone_until_the_prone_leg_ends() {
    let config = stance_config();
    let tuning = config.accuracy;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::new(0.0, 10.0, 0.0), &[], config);
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), CROUCH_TICKS + 2);
    assert!(
        !sim.player().grounded,
        "the player landed before the test began"
    );
    let mut held_back = 0;
    let mut lay_down = false;

    sim.tick(&prone_press(), DT);
    for tick in 1..=300 {
        let state = sim.player();
        let lying = state.stance == moho_physics::Stance::Prone
            && state.from == moho_physics::Stance::Prone;
        lay_down |= lying;
        if !state.grounded && state.stance == moho_physics::Stance::Crouch {
            held_back += 1;
        }
        let scale = if lying {
            tuning.prone_cone_scale
        } else {
            tuning.crouched_cone_scale
        };
        let cone = sim.accuracy.spread(Posture::Standing, &tuning);
        assert!(
            (sim.player_spread() - cone * scale).abs() < 1e-6,
            "tick {tick}: the gap is {}, expected {} of {cone} ({state:?})",
            sim.player_spread(),
            scale
        );
        sim.tick(&idle(), DT);
    }

    assert!(
        held_back > 5,
        "the press was held back for {held_back} ticks"
    );
    assert!(lay_down, "the player never lay down");
}

#[test]
fn a_prone_cone_is_the_capped_cone_scaled_not_the_cap() {
    let mut config = stance_config();
    config.accuracy.settle_seconds = 1000.0;
    config.accuracy.per_shot = 0.03;
    config.accuracy.fire_cap = 0.05;
    config.accuracy.total_cap = 0.04;
    let tuning = config.accuracy;
    let mut standing = settled_in(Posture::Standing, config.clone());
    let mut prone = settled_in(Posture::Prone, config);

    let upright = stance_burst(&mut standing, BURST);
    let lying = stance_burst(&mut prone, BURST);

    assert!(
        (standing.player_spread() - tuning.total_cap).abs() < 1e-5,
        "the standing cone {} is not at the cap",
        standing.player_spread()
    );
    let capped = tuning.total_cap * tuning.prone_cone_scale;
    assert!(
        (prone.player_spread() - capped).abs() < 1e-5,
        "the prone cone {} is not the cap times the scale, {capped}",
        prone.player_spread()
    );
    for (index, shot) in lying.iter().enumerate() {
        assert!(
            shot.shown <= capped + 1e-5,
            "shot {index} showed {} past {capped}",
            shot.shown
        );
        assert!(
            shot.reach() <= capped.tan() * 1.001,
            "shot {index} left the cone: {}",
            shot.reach()
        );
    }
    assert!(
        upright
            .iter()
            .any(|shot| shot.reach() > capped.tan() * 1.001)
    );
}
