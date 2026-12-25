//! The carry as the player's body shows it: the clip the upper body plays at low-ready, in the
//! sim tick, from the carry pose and the timed clips.
//!
//! Ticks count from the first tick after the settle, as index 0. The carry (see
//! `searchlight_rules::RifleCarry`) counts a phase that starts on tick `t` from `t + 1`, so a
//! lowering of two ticks started on tick 0 is down on tick 2, and a raise of three ticks started
//! on tick `t` is up on tick `t + 3`.

use std::collections::BTreeSet;
use std::num::NonZeroU32;

use moho_physics::CharacterCommand;
use proptest::prelude::*;

use super::test_fixtures::load;
use super::*;
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim, SimConfig};
use crate::test_support::{
    DT, long_floor, mag, measured_gaits, model_without_clip, rifle_from, test_config,
};

const LOWER_TICKS: u32 = 2;
const RAISE_TICKS: u32 = 3;
const SETTLE_TICKS: usize = 30;

const LOWER: &str = "rifle_lower";
const LOWREADY: &str = "rifle_lowready";
const RAISE: &str = "rifle_raise";
const CARRY_CLIPS: [&str; 3] = [LOWER, LOWREADY, RAISE];
const RELOAD_CLIPS: [&str; 3] = ["rifle_mag_out", "rifle_mag_in", "rifle_charge"];
const CHECK: &str = "rifle_check";

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn requesting(request: CarryRequest) -> SearchlightCommand {
    SearchlightCommand {
        low_ready: Some(request),
        ..idle()
    }
}

/// The trigger going down this tick.
fn press() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..idle()
    }
}

/// The trigger still down, pressed on an earlier tick.
fn held() -> SearchlightCommand {
    SearchlightCommand {
        fire_held: true,
        ..idle()
    }
}

fn sprint() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        sprint: true,
        ..idle()
    }
}

fn reload() -> SearchlightCommand {
    SearchlightCommand {
        reload: true,
        ..idle()
    }
}

fn check() -> SearchlightCommand {
    SearchlightCommand {
        check: true,
        ..idle()
    }
}

/// A rifle holding `rounds` and `spares`, a lowering of two ticks and a raise of three.
fn config(rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, rounds)), spares);
    config.rifle_carry = CarryTuning {
        lower_ticks: LOWER_TICKS,
        raise_ticks: RAISE_TICKS,
    };
    config
}

fn player_body() -> Arc<Model> {
    Arc::new(load(PLAYER_BODY))
}

/// A sim over a long floor with the player holding the rifle in `model`, landed and at rest.
fn settled(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(model), measured_gaits(model));
    for _ in 0..SETTLE_TICKS {
        sim.tick(&idle(), DT);
    }
    sim.drain_feedback();
    sim
}

/// The action the upper body plays after a tick.
#[derive(Debug, PartialEq)]
struct Shown {
    clip: String,
    playback: Playback,
    time: f32,
    finished: bool,
}

/// What one tick showed.
struct Tick {
    pose: CarryPose,
    shown: Option<Shown>,
    feedback: Vec<Feedback>,
    checking: bool,
}

impl Tick {
    fn clip(&self) -> Option<&str> {
        self.shown.as_ref().map(|shown| shown.clip.as_str())
    }
}

fn shown(sim: &SearchlightSim, model: &Model) -> Option<Shown> {
    let action = sim
        .player_animator()
        .expect("the sim has a player body")
        .action()?;
    Some(Shown {
        clip: model.clips()[action.clip()]
            .name()
            .expect("the clip is named")
            .to_owned(),
        playback: action.playback(),
        time: action.time(),
        finished: action.is_finished(model),
    })
}

fn observe(sim: &mut SearchlightSim, model: &Model, script: &[SearchlightCommand]) -> Vec<Tick> {
    script
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            Tick {
                pose: sim.carry_pose(),
                shown: shown(sim, model),
                feedback: sim.drain_feedback(),
                checking: sim.check_view().is_some(),
            }
        })
        .collect()
}

fn clips(ticks: &[Tick]) -> Vec<Option<&str>> {
    ticks.iter().map(Tick::clip).collect()
}

fn poses(ticks: &[Tick]) -> Vec<CarryPose> {
    ticks.iter().map(|tick| tick.pose).collect()
}

fn duration(model: &Model, clip: &str) -> f32 {
    let index = model
        .clip(clip)
        .unwrap_or_else(|| panic!("the placeholder body has {clip}"));
    model.clips()[index].duration()
}

fn ticks_of(count: u32) -> Playback {
    Playback::Ticks(NonZeroU32::new(count).expect("a non-zero count"))
}

/// A sim lowered to low-ready and settled there.
fn at_low_ready(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = settled(model, config);
    let lowered = observe(
        &mut sim,
        model,
        &[requesting(CarryRequest::Lower), idle(), idle()],
    );
    assert_eq!(
        poses(&lowered),
        [
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::LowReady
        ]
    );
    sim
}

#[test]
fn b_plays_lower_then_holds_the_lowready_clip() {
    let model = player_body();
    let mut sim = settled(&model, config(30, vec![]));
    let mut script = vec![requesting(CarryRequest::Lower)];
    script.extend([idle(); 5]);

    let ticks = observe(&mut sim, &model, &script);

    assert_eq!(
        poses(&ticks),
        [
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::LowReady,
            CarryPose::LowReady,
            CarryPose::LowReady,
            CarryPose::LowReady,
        ]
    );
    assert_eq!(
        clips(&ticks),
        [
            Some(LOWER),
            Some(LOWER),
            Some(LOWREADY),
            Some(LOWREADY),
            Some(LOWREADY),
            Some(LOWREADY),
        ]
    );
    let lower = duration(&model, LOWER);
    for (tick, fraction) in [(0, 0.0), (1, 0.5)] {
        let shown = ticks[tick].shown.as_ref().expect("the lowering plays");
        assert_eq!(shown.playback, ticks_of(LOWER_TICKS), "tick {tick}");
        assert!(
            (shown.time - lower * fraction).abs() < 1e-5,
            "tick {tick}: the lowering is at {} s, not {} s of {lower} s: it restarted",
            shown.time,
            lower * fraction
        );
    }
    for tick in &ticks[2..] {
        let shown = tick.shown.as_ref().expect("low-ready is held");
        assert_eq!(shown.playback, Playback::Loop);
    }
}

#[test]
fn a_raise_request_at_low_ready_plays_the_raise_clip_over_the_raise_ticks() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(30, vec![]));
    let mut script = vec![requesting(CarryRequest::Raise)];
    script.extend([idle(); 4]);

    let ticks = observe(&mut sim, &model, &script);

    assert_eq!(
        poses(&ticks),
        [
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered,
            CarryPose::Shouldered,
        ]
    );
    assert_eq!(
        clips(&ticks),
        [Some(RAISE), Some(RAISE), Some(RAISE), Some(RAISE), None]
    );
    let raise = duration(&model, RAISE);
    for (tick, fraction) in [(0, 0.0), (1, 1.0 / 3.0), (2, 2.0 / 3.0), (3, 1.0)] {
        let shown = ticks[tick].shown.as_ref().expect("the raise plays");
        assert_eq!(shown.playback, ticks_of(RAISE_TICKS), "tick {tick}");
        assert!(
            (shown.time - raise * fraction).abs() < 1e-5,
            "tick {tick}: the raise is at {} s, not {} s of {raise} s",
            shown.time,
            raise * fraction
        );
    }
}

#[test]
fn the_raise_clip_is_on_its_last_frame_on_the_tick_the_first_round_leaves() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(30, vec![]));
    let mut script = vec![press()];
    script.extend([held(); 4]);

    let ticks = observe(&mut sim, &model, &script);

    let fired: Vec<usize> = ticks
        .iter()
        .enumerate()
        .filter(|(_, tick)| tick.feedback.contains(&Feedback::Fired))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(fired, [RAISE_TICKS as usize]);
    assert_eq!(
        poses(&ticks),
        [
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered,
            CarryPose::Shouldered,
        ]
    );
    assert_eq!(
        clips(&ticks),
        [Some(RAISE), Some(RAISE), Some(RAISE), Some(RAISE), None]
    );
    let last = ticks[RAISE_TICKS as usize]
        .shown
        .as_ref()
        .expect("the raise is still shown on the tick the round leaves");
    assert_eq!(last.playback, ticks_of(RAISE_TICKS));
    assert_eq!(last.time, duration(&model, RAISE));
    assert!(last.finished);
    let before = ticks[RAISE_TICKS as usize - 1]
        .shown
        .as_ref()
        .expect("the raise plays");
    assert!(before.time < last.time, "{} {}", before.time, last.time);
}

#[test]
fn a_reload_at_low_ready_ends_back_on_the_lowready_clip() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(5, vec![mag(30, 30)]));
    let mut script = vec![reload()];
    script.extend([idle(); 16]);

    let ticks = observe(&mut sim, &model, &script);

    let done = ticks
        .iter()
        .position(|tick| tick.feedback.contains(&Feedback::ReloadDone))
        .expect("the reload finishes");
    assert!(done > 0, "the reload takes ticks");
    assert!(
        poses(&ticks)
            .iter()
            .all(|pose| *pose == CarryPose::LowReady)
    );
    for (index, tick) in ticks[..done].iter().enumerate() {
        assert!(
            tick.clip().is_some_and(|clip| RELOAD_CLIPS.contains(&clip)),
            "tick {index}: a timed clip beats the carry pose, but {:?} plays",
            tick.clip()
        );
    }
    for (index, tick) in ticks.iter().enumerate().skip(done + 1) {
        let shown = tick
            .shown
            .as_ref()
            .unwrap_or_else(|| panic!("tick {index}: the rifle is not lowered again"));
        assert_eq!(shown.clip, LOWREADY, "tick {index}");
        assert_eq!(shown.playback, Playback::Loop, "tick {index}");
    }
}

#[test]
fn a_magazine_check_at_low_ready_ends_back_on_the_lowready_clip() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(30, vec![]));
    let mut script = vec![check()];
    script.extend([idle(); 12]);

    let ticks = observe(&mut sim, &model, &script);

    let ended = ticks
        .iter()
        .position(|tick| !tick.checking)
        .expect("the check ends");
    assert!(ended > 0, "the check takes ticks");
    for (index, tick) in ticks[..ended].iter().enumerate() {
        assert_eq!(tick.clip(), Some(CHECK), "tick {index}");
    }
    for (index, tick) in ticks.iter().enumerate().skip(ended + 1) {
        assert_eq!(tick.clip(), Some(LOWREADY), "tick {index}");
    }
}

#[test]
fn a_reload_while_shouldered_plays_no_carry_clip() {
    let model = player_body();
    let mut sim = settled(&model, config(5, vec![mag(30, 30)]));
    let mut script = vec![reload()];
    script.extend([idle(); 16]);

    let ticks = observe(&mut sim, &model, &script);

    assert!(
        ticks
            .iter()
            .any(|tick| tick.feedback.contains(&Feedback::ReloadDone)),
        "the reload finishes"
    );
    for (index, tick) in ticks.iter().enumerate() {
        assert_eq!(tick.pose, CarryPose::Shouldered, "tick {index}");
        assert!(
            tick.clip().is_none_or(|clip| RELOAD_CLIPS.contains(&clip)),
            "tick {index}: {:?}",
            tick.clip()
        );
    }
    assert_eq!(ticks.last().expect("ticks").clip(), None);
}

#[test]
fn a_body_without_carry_clips_stays_shouldered_and_still_pays_the_raise() {
    let bare = Arc::new(model_without_clip(PLAYER_BODY, &CARRY_CLIPS));
    let mut carrying = settled(&bare, config(30, vec![]));
    let mut control = settled(&bare, config(30, vec![]));
    let mut script = vec![requesting(CarryRequest::Lower), idle(), idle(), press()];
    script.extend([held(); 5]);

    let ticks = observe(&mut carrying, &bare, &script);
    let untouched = observe(&mut control, &bare, &vec![idle(); script.len()]);

    assert_eq!(
        poses(&ticks)[..3],
        [
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::LowReady
        ]
    );
    let fired: Vec<usize> = ticks
        .iter()
        .enumerate()
        .filter(|(_, tick)| tick.feedback.contains(&Feedback::Fired))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(fired, [3 + RAISE_TICKS as usize]);
    assert!(
        ticks.iter().all(|tick| tick.shown.is_none()),
        "{:?}",
        clips(&ticks)
    );
    assert!(untouched.iter().all(|tick| tick.shown.is_none()));
}

#[test]
fn a_body_without_carry_clips_draws_the_same_pose_as_one_that_never_lowers() {
    let bare = Arc::new(model_without_clip(PLAYER_BODY, &CARRY_CLIPS));
    let mut carrying = settled(&bare, config(30, vec![]));
    let mut control = settled(&bare, config(30, vec![]));
    let mut script = vec![requesting(CarryRequest::Lower), idle(), idle()];
    script.extend([idle(); 4]);

    for (index, command) in script.iter().enumerate() {
        carrying.tick(command, DT);
        control.tick(&idle(), DT);

        assert_eq!(
            carrying.player_pose(),
            control.player_pose(),
            "tick {index}"
        );
    }
}

#[test]
fn two_sims_with_the_same_carry_inputs_match_animators_every_tick() {
    let model = player_body();
    let spares = || vec![mag(30, 30)];
    let mut first = settled(&model, config(5, spares()));
    let mut second = settled(&model, config(5, spares()));
    let mut script = vec![requesting(CarryRequest::Lower), idle(), idle(), press()];
    script.extend([held(); 5]);
    script.extend([sprint(); 4]);
    script.extend([idle(); 5]);
    script.push(requesting(CarryRequest::Lower));
    script.extend([idle(); 4]);
    script.push(reload());
    script.extend([idle(); 14]);
    script.push(requesting(CarryRequest::Raise));
    script.extend([idle(); 5]);
    let mut played = BTreeSet::new();

    for (index, command) in script.iter().enumerate() {
        first.tick(command, DT);
        second.tick(command, DT);

        assert_eq!(
            first.player_animator(),
            second.player_animator(),
            "tick {index}"
        );
        if let Some(shown) = shown(&first, &model) {
            played.insert(shown.clip);
        }
    }

    for clip in CARRY_CLIPS {
        assert!(
            played.contains(clip),
            "the run never played {clip}: {played:?}"
        );
    }
}

fn any_clip() -> impl Strategy<Value = Option<UpperClip>> {
    proptest::option::of(prop_oneof![
        Just(UpperClip::Lower),
        Just(UpperClip::LowReady),
        Just(UpperClip::Raise),
    ])
}

proptest! {
    #[test]
    fn a_timed_clip_beats_sprint_beats_low_ready_beats_none(
        timed in any::<bool>(),
        sprint in any_clip(),
        carry in any_clip(),
    ) {
        let expected = if timed { None } else { sprint.or(carry) };

        prop_assert_eq!(upper_clip(timed, sprint, carry), expected);
    }
}

#[test]
fn a_lower_priority_pose_resumes_when_the_higher_one_ends() {
    let sprint = Some(UpperClip::LowReady);
    let carry = Some(UpperClip::Raise);

    assert_eq!(upper_clip(true, sprint, carry), None);
    assert_eq!(upper_clip(false, sprint, carry), sprint);
    assert_eq!(upper_clip(false, None, carry), carry);
    assert_eq!(upper_clip(false, None, None), None);
}

#[test]
fn every_state_of_upper_clip_follows_the_ranks_timed_sprint_carry_none() {
    let clips = [
        None,
        Some(UpperClip::Lower),
        Some(UpperClip::LowReady),
        Some(UpperClip::Raise),
    ];
    for timed in [false, true] {
        for sprint in clips {
            for carry in clips {
                // Each input that is on, with its rank and the clip it would give; a timed clip
                // gives no carry clip, it keeps the upper body.
                let on = [
                    (timed, 3, None),
                    (sprint.is_some(), 2, sprint),
                    (carry.is_some(), 1, carry),
                ];
                let expected = on
                    .into_iter()
                    .filter(|(is_on, ..)| *is_on)
                    .max_by_key(|(_, rank, _)| *rank)
                    .and_then(|(_, _, clip)| clip);

                assert_eq!(
                    upper_clip(timed, sprint, carry),
                    expected,
                    "timed {timed}, sprint {sprint:?}, carry {carry:?}"
                );
            }
        }
    }
}

#[test]
fn a_sprint_from_low_ready_drops_the_looping_lowready_clip() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(30, vec![]));

    let ticks = observe(&mut sim, &model, &[idle(), sprint(), sprint()]);

    assert_eq!(ticks[0].clip(), Some(LOWREADY));
    for (index, tick) in ticks.iter().enumerate().skip(1) {
        assert_eq!(tick.pose, CarryPose::SprintLow, "tick {index}");
        assert_eq!(tick.clip(), None, "tick {index}");
    }
}

#[test]
fn firing_with_no_raise_ticks_drops_the_looping_lowready_clip_on_that_tick() {
    let model = player_body();
    let mut sim = at_low_ready(&model, tuned(LOWER_TICKS, 0, 30, vec![]));

    let ticks = observe(&mut sim, &model, &[idle(), press()]);

    assert_eq!(ticks[0].clip(), Some(LOWREADY));
    assert_eq!(ticks[1].pose, CarryPose::Shouldered);
    assert_eq!(ticks[1].clip(), None);
}

#[test]
fn a_raise_with_no_raise_ticks_mid_lowering_drops_the_unfinished_lower_clip() {
    let model = player_body();
    let mut sim = settled(&model, tuned(LOWER_TICKS, 0, 30, vec![]));

    let ticks = observe(
        &mut sim,
        &model,
        &[
            requesting(CarryRequest::Lower),
            requesting(CarryRequest::Raise),
        ],
    );

    assert_eq!(ticks[0].pose, CarryPose::Lowering);
    assert_eq!(ticks[0].clip(), Some(LOWER));
    assert!(!ticks[0].shown.as_ref().expect("lowering").finished);
    assert_eq!(ticks[1].pose, CarryPose::Shouldered);
    assert_eq!(ticks[1].clip(), None);
}

/// `config` with the carry tuned to `lower` and `raise` ticks.
fn tuned(lower: u32, raise: u32, rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = config(rounds, spares);
    config.rifle_carry = CarryTuning {
        lower_ticks: lower,
        raise_ticks: raise,
    };
    config
}

fn fired_on(ticks: &[Tick]) -> Vec<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|(_, tick)| tick.feedback.contains(&Feedback::Fired))
        .map(|(index, _)| index)
        .collect()
}

#[test]
fn a_zero_tick_lowering_goes_straight_to_the_lowready_clip() {
    let model = player_body();
    let mut sim = settled(&model, tuned(0, RAISE_TICKS, 30, vec![]));
    let mut script = vec![requesting(CarryRequest::Lower)];
    script.extend([idle(); 4]);

    let ticks = observe(&mut sim, &model, &script);

    assert!(
        poses(&ticks)
            .iter()
            .all(|pose| *pose == CarryPose::LowReady)
    );
    assert!(ticks.iter().all(|tick| tick.clip() != Some(LOWER)));
    for (index, tick) in ticks.iter().enumerate().skip(1) {
        let shown = tick.shown.as_ref().expect("low-ready is held");
        assert_eq!(shown.clip, LOWREADY, "tick {index}");
        assert_eq!(shown.playback, Playback::Loop, "tick {index}");
    }
}

#[test]
fn a_zero_tick_raise_plays_no_raise_clip_and_the_first_round_leaves_at_once() {
    let model = player_body();
    let mut sim = at_low_ready(&model, tuned(LOWER_TICKS, 0, 30, vec![]));
    let mut script = vec![press()];
    script.extend([held(); 4]);

    let ticks = observe(&mut sim, &model, &script);

    assert_eq!(fired_on(&ticks), [0]);
    assert!(
        poses(&ticks)
            .iter()
            .all(|pose| *pose == CarryPose::Shouldered)
    );
    assert_eq!(clips(&ticks), [None; 5]);
}

#[test]
fn a_lowering_asked_for_mid_raise_restarts_the_lower_clip_and_ends_on_lowready() {
    let model = player_body();
    let script = [
        requesting(CarryRequest::Raise),
        idle(),
        requesting(CarryRequest::Lower),
        idle(),
        idle(),
        idle(),
        idle(),
    ];
    let mut first = at_low_ready(&model, config(30, vec![]));
    let mut second = at_low_ready(&model, config(30, vec![]));

    let ticks = observe(&mut first, &model, &script);
    let again = observe(&mut second, &model, &script);

    assert_eq!(
        poses(&ticks),
        [
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::LowReady,
            CarryPose::LowReady,
            CarryPose::LowReady,
        ]
    );
    assert_eq!(
        clips(&ticks),
        [
            Some(RAISE),
            Some(RAISE),
            Some(LOWER),
            Some(LOWER),
            Some(LOWREADY),
            Some(LOWREADY),
            Some(LOWREADY),
        ]
    );
    let started = ticks[2].shown.as_ref().expect("the lowering plays");
    assert_eq!(started.playback, ticks_of(LOWER_TICKS));
    assert_eq!(started.time, 0.0);
    let held_down = ticks[4].shown.as_ref().expect("low-ready is held");
    assert_eq!(held_down.playback, Playback::Loop);
    assert_eq!(first.player_animator(), second.player_animator());
    for (index, (a, b)) in ticks.iter().zip(&again).enumerate() {
        assert_eq!(a.shown, b.shown, "tick {index}");
    }
}

#[test]
fn a_reload_asked_for_on_the_tick_the_lowering_begins_plays_and_the_carry_resumes() {
    let model = player_body();
    let mut sim = settled(&model, config(5, vec![mag(30, 30)]));
    let both = SearchlightCommand {
        low_ready: Some(CarryRequest::Lower),
        reload: true,
        ..idle()
    };
    let mut script = vec![both];
    script.extend([idle(); 16]);

    let ticks = observe(&mut sim, &model, &script);

    let done = ticks
        .iter()
        .position(|tick| tick.feedback.contains(&Feedback::ReloadDone))
        .expect("the reload finishes");
    for (index, tick) in ticks[..done].iter().enumerate() {
        assert!(
            tick.clip().is_some_and(|clip| RELOAD_CLIPS.contains(&clip)),
            "tick {index}: {:?}",
            tick.clip()
        );
    }
    for (index, tick) in ticks.iter().enumerate().skip(done + 1) {
        assert_eq!(tick.pose, CarryPose::LowReady, "tick {index}");
        assert_eq!(tick.clip(), Some(LOWREADY), "tick {index}");
    }
}
