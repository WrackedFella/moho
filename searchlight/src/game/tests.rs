//! Tests that drive several systems through `tick`, `event` and `frame`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use glam::Vec3;
use moho_app::{GameClock, HeadlessLoop, LoopConfig, WindowMode};
use moho_core::prefs::Prefs;
use moho_input::bindings::ActionBindings;
use moho_physics::{Hull, HullShape, Stature};
use winit::event::{DeviceEvent, WindowEvent};

use super::hud_draw::{
    AMMO_OFFSET, AMMO_SIZE, LOAD_ICON_OFFSET, PROMPT_COLOR, PROMPT_OFFSET_Y, PROMPT_SIZE,
    STANCE_MARKER_OFFSET, STRIP_COLOR, STRIP_OFFSET_Y, STRIP_SIZE, stance_marker,
};
use super::test_fixtures::*;
use super::tracers::TRACER_LENGTH;
use super::*;
use crate::controls::label;
use crate::input::InventoryCommand;
use crate::menu::MenuAction;
use crate::sim::Feedback;
use crate::test_support::{
    WaveScore, arena_with, arena_with_controls, mag, press, rifle_from, test_config, wave_tuning,
};
use moho_input::Action;
use moho_input::bindings::Binding;
use moho_input::bindings::{Modifiers, Trigger};
use moho_input::key::MouseButton;
use moho_ui_shell::Chevron;
use moho_ui_shell::ListId;
use moho_ui_shell::MenuItem;

#[test]
fn a_headless_tick_turns_a_trigger_press_into_a_shot() {
    let mut game = game();
    press(game.input_mut(), SearchlightAction::Fire);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));

    headless.step(&mut game, 1);

    assert_eq!(game.sim().pending_feedback(), [Feedback::Fired]);
    assert_eq!(game.sim().rifle().magazine().unwrap().rounds(), 3);
}

/// A game whose player walked toward an enemy and was shot dead there, with a status shown.
fn game_with_a_player_dead_away_from_the_spawn() -> (SearchlightGame, GameClock) {
    let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let walk = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..600 {
        tick_with(&mut game, &mut clock, &walk);
        if game.sim().player_body().is_dead() {
            break;
        }
    }
    assert!(game.sim().player_body().is_dead(), "the player never died");
    assert!(
        game.sim().player().position.z > 0.5,
        "the player never left the spawn"
    );
    game.stage.react(&Feedback::Dry, None);
    assert!(!game.stage.status.is_empty());
    (game, clock)
}

fn restart_command() -> SearchlightCommand {
    SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    }
}

#[test]
fn the_view_does_not_blend_from_the_death_position_on_the_restart_tick() {
    let (mut game, mut clock) = game_with_a_player_dead_away_from_the_spawn();
    let spawn = SearchlightSim::start(arena_arena(), arena_config()).player();

    tick_with(&mut game, &mut clock, &restart_command());

    assert_eq!(game.sim().player(), spawn);
    assert_eq!(game.previous, spawn);
}

#[test]
fn a_dead_player_restarts_with_f8_and_enter_does_nothing() {
    let (mut game, mut clock) = game_with_a_player_dead_away_from_the_spawn();
    let spawn = SearchlightSim::start(arena_arena(), arena_config()).player();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
    game.route_input(&mut ctx, Input::Key(Key::Enter), false, false);
    let enter = game.command();
    tick_with(&mut game, &mut clock, &enter);
    let dead_after_enter = game.sim().player_body().is_dead();

    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::F8), true, false);
    game.route_input(&mut ctx, Input::Key(Key::F8), false, false);
    let f8 = game.command();
    tick_with(&mut game, &mut clock, &f8);

    assert!(!enter.restart);
    assert!(dead_after_enter, "Enter restarted the game");
    assert!(f8.restart);
    assert!(!game.sim().player_body().is_dead());
    assert_eq!(game.sim().player(), spawn);
}

#[test]
fn restarting_clears_the_status_line() {
    let (mut game, mut clock) = game_with_a_player_dead_away_from_the_spawn();

    tick_with(&mut game, &mut clock, &restart_command());

    assert_eq!(game.stage.status, "");
}

#[test]
fn holding_q_puts_lean_left_on_the_command() {
    let mut game = game();
    press(game.input_mut(), SearchlightAction::LeanLeft);

    let first = game.command();
    let held = game.command();
    press(game.input_mut(), SearchlightAction::LeanRight);
    let switched = game.command();
    let both_held = game.command();
    game.input_mut().key(Key::E, false);
    let back = game.command();
    game.input_mut().key(Key::Q, false);
    let released = game.command();

    assert_eq!(
        [
            first.lean,
            held.lean,
            switched.lean,
            both_held.lean,
            back.lean,
            released.lean
        ],
        [
            Some(LeanSide::Left),
            Some(LeanSide::Left),
            Some(LeanSide::Right),
            Some(LeanSide::Right),
            Some(LeanSide::Left),
            None
        ]
    );
}

#[test]
fn a_captured_input_command_leans_nowhere() {
    let mut game = game();
    let clock = GameClock::default();
    press(game.input_mut(), SearchlightAction::LeanLeft);
    assert_eq!(game.command().lean, Some(LeanSide::Left));
    open_the_console(&mut game, &clock);

    let command = game.command();

    assert_eq!(command.lean, None);
}

#[test]
fn the_drawn_eye_blends_the_lean_between_ticks() {
    let mut game = game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let lean_left = SearchlightCommand {
        lean: Some(LeanSide::Left),
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &lean_left);
    tick_with(&mut game, &mut clock, &lean_left);
    let mut renderer = SettingsRenderer::default();

    let view = draw_frame(&mut game, &mut renderer);

    let tick = 1.0 / 60.0 / 0.25;
    let blended = tick + ALPHA * (2.0 * tick - tick);
    let standing = {
        let player = game.sim().player();
        player.eye_position()
    };
    let eye = view.inverse().w_axis.truncate();
    assert!(
        (eye.x - standing.x - 0.35 * blended).abs() < 1e-3,
        "the eye should sit {} m left, at {eye:?}",
        0.35 * blended
    );
    assert!((eye.y - standing.y).abs() < 1e-3 && (eye.z - standing.z).abs() < 1e-3);
    let up = view.transpose().col(1).truncate();
    let roll = blended * 12.0_f32.to_radians();
    assert!(
        (up.x - roll.sin()).abs() < 1e-3,
        "the view should roll {roll} rad left, up is {up:?}"
    );
}

#[test]
fn the_drawn_view_of_a_prone_lean_shifts_0_2_m_and_rolls_6_degrees() {
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let lie_down = SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &lie_down);
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    let lean_right = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &lean_right);
    }
    assert_eq!(game.sim().player().stance, moho_physics::Stance::Prone);
    assert!(game.sim().player_lean().amount() > 0.99);
    let mut renderer = SettingsRenderer::default();

    let view = draw_frame(&mut game, &mut renderer);

    let at_rest = {
        let player = game.sim().player();
        player.eye_position()
    };
    let eye = view.inverse().w_axis.truncate();
    assert!(
        (eye.x - at_rest.x + 0.2).abs() < 1e-3,
        "the eye should sit 0.2 m right, at {eye:?} from {at_rest:?}"
    );
    assert!((eye.y - at_rest.y).abs() < 1e-3 && (eye.z - at_rest.z).abs() < 1e-3);
    let up = view.transpose().col(1).truncate();
    assert!(
        (up.x + 6.0_f32.to_radians().sin()).abs() < 1e-3,
        "the view should roll 6 degrees right, up is {up:?}"
    );
}

#[test]
fn a_restart_after_dying_while_leaned_draws_the_first_frame_upright() {
    let mut game = game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let lean_right = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &lean_right);
    }
    assert!(game.sim().player_lean().amount() > 0.99);
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &lean_right);
    assert!(game.sim().player_body().is_dead());

    tick_with(&mut game, &mut clock, &restart_command());

    assert!(!game.sim().player_body().is_dead());
    let standing = {
        let player = game.sim().player();
        player.eye_position()
    };
    for alpha in [0.0, 0.5] {
        let mut renderer = SettingsRenderer::default();
        let ctx_clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &ctx_clock, Some(&mut renderer), None);
        game.frame(&mut ctx, alpha);
        let view = *renderer.views.last().expect("a frame began");

        let eye = view.inverse().w_axis.truncate();
        let up = view.transpose().col(1).truncate();
        assert!(
            eye.distance(standing) < 1e-3,
            "alpha {alpha}: the eye is {eye:?}, standing is {standing:?}"
        );
        assert!(
            up.distance(Vec3::Y) < 1e-3,
            "alpha {alpha}: the view is rolled, up is {up:?}"
        );
    }
}

/// Frames enough to outlast a tracer's fade at `TICK` a frame.
const FADE_FRAMES: usize = 20;

/// Draws `count` frames with no tick between; returns the most effects live in any of them.
fn tracer_frames(game: &mut SearchlightGame, renderer: &mut TracerRenderer, count: usize) -> usize {
    let mut most = 0;
    for _ in 0..count {
        tracer_frame(game, renderer, 0.5);
        most = most.max(live_tracers(game, renderer));
    }
    most
}

/// The live effects that are not marks, which are those the last frame did not draw as one.
fn live_tracers(game: &mut SearchlightGame, renderer: &TracerRenderer) -> usize {
    let marks = renderer.tracers.iter().filter(|i| is_mark(i)).count();
    live_effects(game).saturating_sub(marks)
}

/// Where the configured muzzle sits from the eye of a player looking level along +Z, where
/// right is -X.
fn level_muzzle_offset() -> Vec3 {
    let muzzle = tracer_config().muzzle;
    Vec3::new(-muzzle.side(), -muzzle.down(), muzzle.forward())
}

#[test]
fn a_round_in_flight_has_one_tracer_at_its_interpolated_position() {
    let mut game = tracer_game(&[], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    tick_with(&mut game, &mut clock, &pull_command());

    tracer_frame(&mut game, &mut renderer, 0.5);

    let muzzle = game.sim().player_eye() + level_muzzle_offset();
    let [at_muzzle] = renderer.tracers.as_slice() else {
        panic!("{} tracers after the shot", renderer.tracers.len());
    };
    assert!(
        tracer_back_end(at_muzzle).distance(muzzle) < 1e-3,
        "the streak's back end is at {}, not the muzzle {muzzle}",
        tracer_back_end(at_muzzle)
    );
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let &[trace] = game.sim().round_traces() else {
        panic!("expected one trace: {:?}", game.sim().round_traces());
    };
    assert!(
        trace.from.distance(trace.to) > 5.0,
        "the round did not move: {trace:?}"
    );
    for alpha in [0.0, 0.25, 0.5, 1.0] {
        tracer_frame(&mut game, &mut renderer, alpha);

        let [tracer] = renderer.tracers.as_slice() else {
            panic!("alpha {alpha}: {} tracers", renderer.tracers.len());
        };
        let at = trace.from.lerp(trace.to, alpha);
        let expected = if (at - muzzle).dot(trace.heading.normalize()) < TRACER_LENGTH {
            muzzle + trace.heading.normalize() * TRACER_LENGTH
        } else {
            at
        };
        assert!(
            tracer_head(tracer).distance(expected) < 1e-3,
            "alpha {alpha}: head {}, expected {expected}",
            tracer_head(tracer)
        );
        let along = column(tracer, 0);
        assert!((along.length() - 3.0).abs() < 1e-3, "length {along}");
        assert!(along.normalize().distance(trace.heading.normalize()) < 1e-3);
        assert!((column(tracer, 1).length() - 0.03).abs() < 1e-4);
        assert_eq!(live_effects(&mut game), 1, "alpha {alpha}");
    }
}

#[test]
fn a_tracer_ends_when_its_round_hits() {
    let wall = (Vec3::new(-5.0, 0.0, 6.0), Vec3::new(5.0, 4.0, 6.2));
    for frame_between in [false, true] {
        let mut game = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        if frame_between {
            tracer_frame(&mut game, &mut renderer, 0.5);
            assert_eq!(
                tracers_in(&renderer).len(),
                1,
                "no tracer flew before the hit"
            );
        }

        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        tracer_frame(&mut game, &mut renderer, 0.5);

        let &[trace] = game.sim().round_traces() else {
            panic!("expected one trace: {:?}", game.sim().round_traces());
        };
        assert!(trace.ended, "the round did not hit the wall");
        let tracers = tracers_in(&renderer);
        let [tracer] = tracers.as_slice() else {
            panic!(
                "between {frame_between}: {} tracers on the hit",
                tracers.len()
            );
        };
        assert!(
            tracer_head(tracer).distance(trace.to) < 1e-3,
            "between {frame_between}: the tracer ended at {}, not on the wall at {}",
            tracer_head(tracer),
            trace.to
        );
        let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);
        assert!(most <= 1, "between {frame_between}: {most} tracers lived");
        assert!(tracers_in(&renderer).is_empty(), "between {frame_between}");
        assert_eq!(
            live_tracers(&mut game, &renderer),
            0,
            "between {frame_between}"
        );
    }
}

#[test]
fn a_tracer_ends_when_it_is_spent_or_leaves() {
    let spent_at_once = searchlight_rules::Ballistics {
        muzzle_velocity: 150.0,
        drag: 30.0,
    };
    for (label, ballistics) in [
        ("leaves the level", crate::test_support::TEST_BALLISTICS),
        ("slows too far", spent_at_once),
    ] {
        let mut config = tracer_config();
        config.rounds = BTreeMap::from([(
            searchlight_rules::ItemId::new("test_round"),
            searchlight_rules::RoundStats {
                ballistics,
                damage: 30,
            },
        )]);
        let mut game = tracer_game(&[], config);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        let look_up = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: 0.3,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look_up);
        tick_with(&mut game, &mut clock, &pull_command());
        tracer_frame(&mut game, &mut renderer, 0.5);
        let mut flew = !renderer.tracers.is_empty();

        for _ in 0..40 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
            tracer_frame(&mut game, &mut renderer, 0.5);
            flew |= !renderer.tracers.is_empty();
            if game.sim().round_traces().is_empty() {
                break;
            }
        }

        assert!(flew, "{label}: no tracer was drawn in flight");
        assert!(
            game.sim().round_traces().is_empty(),
            "{label}: the round never ended"
        );
        let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);
        assert!(most <= 1, "{label}: {most} tracers lived");
        assert!(renderer.tracers.is_empty(), "{label}");
        assert_eq!(live_effects(&mut game), 0, "{label}");
    }
}

#[test]
fn restart_ends_every_tracer() {
    let mut game = tracer_game(&[], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    for tick in 0..6 {
        let command = if tick % 4 == 0 {
            pull_command()
        } else {
            SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &command);
        tracer_frame(&mut game, &mut renderer, 0.5);
    }
    assert_eq!(renderer.tracers.len(), 2, "two rounds are in flight");
    game.mode.sim_mut().kill_player();

    tick_with(&mut game, &mut clock, &restart_command());
    let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);

    assert!(game.sim().round_traces().is_empty());
    assert!(most <= 2, "{most} tracers lived");
    assert!(renderer.tracers.is_empty());
    assert_eq!(live_effects(&mut game), 0);
}

#[test]
fn a_dead_players_tracer_holds_still_where_it_was_last_placed() {
    let mut game = tracer_game(&[], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    tick_with(&mut game, &mut clock, &pull_command());
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    tracer_frame(&mut game, &mut renderer, 0.5);
    let placed = tracer_head(&renderer.tracers[0]);
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());

    for alpha in [0.0, 1.0, 0.25, 0.75] {
        tracer_frame(&mut game, &mut renderer, alpha);

        for tracer in &renderer.tracers {
            assert!(
                tracer_head(tracer).distance(placed) < 1e-3,
                "alpha {alpha}: the head moved to {}",
                tracer_head(tracer)
            );
        }
    }
    assert!(game.sim().round_traces().is_empty());
}

#[test]
fn a_tracer_ends_at_the_strike_when_later_ticks_pass_before_the_next_frame() {
    let wall = (Vec3::new(-5.0, 0.0, 6.0), Vec3::new(5.0, 4.0, 6.2));
    for frame_before_hit in [false, true] {
        let mut game = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        if frame_before_hit {
            tracer_frame(&mut game, &mut renderer, 0.5);
        }
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let &[trace] = game.sim().round_traces() else {
            panic!("expected one trace: {:?}", game.sim().round_traces());
        };
        assert!(trace.ended, "the round did not hit the wall");
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());

        tracer_frame(&mut game, &mut renderer, 0.5);

        let tracers = tracers_in(&renderer);
        let [tracer] = tracers.as_slice() else {
            panic!("before {frame_before_hit}: {} tracers", tracers.len());
        };
        assert!(
            tracer_head(tracer).distance(trace.to) < 1e-3,
            "before {frame_before_hit}: ended at {}, not at the strike {}",
            tracer_head(tracer),
            trace.to
        );
    }
}

#[test]
fn a_round_fired_after_a_restart_gets_a_fresh_tracer_not_its_predecessors() {
    let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
    let mut game = tracer_game(&[wall], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    tick_with(&mut game, &mut clock, &pull_command());
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    tracer_frames(&mut game, &mut renderer, 4);
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &restart_command());

    tick_with(&mut game, &mut clock, &pull_command());
    tracer_frame(&mut game, &mut renderer, 0.5);

    let muzzle = game.sim().player_eye() + level_muzzle_offset();
    let fresh: Vec<&InstanceGpu> = renderer
        .tracers
        .iter()
        .filter(|tracer| tracer_back_end(tracer).distance(muzzle) < 1e-3)
        .collect();
    let [tracer] = fresh.as_slice() else {
        panic!("{} tracers at the muzzle", fresh.len());
    };
    assert!(
        (column(tracer, 1).length() - 0.03).abs() < 1e-4,
        "the new round's tracer is fading"
    );
}

#[test]
fn without_a_held_body_the_streak_starts_at_the_launch_point() {
    let mut game = tracer_game(&[], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    tick_with(&mut game, &mut clock, &pull_command());
    let launch = game.sim().player_eye() + level_muzzle_offset();

    tracer_frame(&mut game, &mut renderer, 0.5);

    let [fresh] = renderer.tracers.as_slice() else {
        panic!("{} tracers after the shot", renderer.tracers.len());
    };
    let heading = column(fresh, 0).normalize();
    assert!(
        tracer_back_end(fresh).distance(launch) < 1e-3,
        "fresh: the back end is at {}, not the launch point {launch}",
        tracer_back_end(fresh)
    );
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    for alpha in [0.0, 0.1, 1.0] {
        tracer_frame(&mut game, &mut renderer, alpha);

        let [tracer] = renderer.tracers.as_slice() else {
            panic!("alpha {alpha}: {} tracers", renderer.tracers.len());
        };
        let behind = (tracer_back_end(tracer) - launch).dot(heading);
        assert!(
            behind >= -1e-3,
            "alpha {alpha}: the streak reaches {} m behind the launch point",
            -behind
        );
    }
}

#[test]
fn a_point_blank_shot_draws_no_tracer_and_still_marks_the_wall() {
    let wall = (Vec3::new(-5.0, 0.0, 2.0), Vec3::new(5.0, 4.0, 2.2));
    let mut game = tracer_game(&[wall], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    tick_with(&mut game, &mut clock, &pull_command());
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let &[trace] = game.sim().round_traces() else {
        panic!("expected one trace: {:?}", game.sim().round_traces());
    };
    assert!(trace.ended, "the round did not hit the wall");
    assert!(
        trace
            .to
            .distance(game.sim().player_eye() + level_muzzle_offset())
            < TRACER_LENGTH,
        "the wall is not within a streak of the muzzle"
    );

    let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);

    assert!(tracers_in(&renderer).is_empty(), "a streak was drawn");
    assert_eq!(most, 0, "{most} streaks lived");
    let marks = drawn_marks(&renderer);
    let [mark] = marks.as_slice() else {
        panic!("{} marks on the wall", marks.len());
    };
    assert!(
        column(mark, 3).distance(trace.to) < 0.05,
        "the mark is at {}, not the strike {}",
        column(mark, 3),
        trace.to
    );
}

#[test]
fn a_pinned_round_that_then_stops_within_a_streak_of_the_muzzle_leaves_no_live_streak() {
    let wall = (Vec3::new(-5.0, 0.0, 2.0), Vec3::new(5.0, 4.0, 2.2));
    let mut game = tracer_game(&[wall], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    tick_with(&mut game, &mut clock, &pull_command());
    let launch = game.sim().player_eye() + level_muzzle_offset();
    tracer_frame(&mut game, &mut renderer, 0.5);
    assert_eq!(
        tracers_in(&renderer).len(),
        1,
        "the round in flight draws its pinned streak"
    );
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let &[trace] = game.sim().round_traces() else {
        panic!("expected one trace: {:?}", game.sim().round_traces());
    };
    assert!(trace.ended, "the round did not hit the wall");
    assert!(trace.to.distance(launch) < TRACER_LENGTH);

    let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);

    assert!(most <= 1, "{most} streaks lived");
    assert!(tracers_in(&renderer).is_empty(), "a streak is still drawn");
    assert_eq!(live_tracers(&mut game, &renderer), 0);
    let marks = drawn_marks(&renderer);
    let [mark] = marks.as_slice() else {
        panic!("{} marks on the wall", marks.len());
    };
    assert!(column(mark, 3).distance(trace.to) < 0.05);
}

#[test]
fn each_round_keeps_the_gap_it_had_on_its_own_first_drawn_frame_while_strafing() {
    let wall = (Vec3::new(-8.0, 0.0, 100.0), Vec3::new(8.0, 4.0, 100.2));
    let (mut game, models) = observer_game(&[wall]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    let strafe = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            right: -1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &strafe);
    }
    let launch_one = fire_after(&mut game, &mut clock, &mut renderer, &strafe, 0);
    let muzzle_one = drawn_muzzle_of(&models, &renderer);
    let [(&id_one, &join_one)] = game.stage.joins.iter().collect::<Vec<_>>()[..] else {
        panic!("{} joins after the first round", game.stage.joins.len());
    };
    assert!(join_one.launch.distance(launch_one) < 1e-4);
    assert!(join_one.gap.distance(muzzle_one - launch_one) < 1e-3);

    for _ in 0..3 {
        tick_with(&mut game, &mut clock, &strafe);
    }
    let fire = SearchlightCommand {
        fire: true,
        ..strafe
    };
    tick_with(&mut game, &mut clock, &fire);
    let launch_two = game
        .sim()
        .round_traces()
        .iter()
        .find(|trace| trace.id != id_one)
        .expect("the second round has a trace")
        .from;
    held_frame(&mut game, &mut renderer, 0.5);
    let muzzle_two = drawn_muzzle_of(&models, &renderer);

    assert_eq!(game.stage.joins.len(), 2, "one join a round");
    assert_eq!(
        game.stage.joins[&id_one], join_one,
        "the first round's join moved when the second was drawn"
    );
    let (&id_two, &join_two) = game
        .stage
        .joins
        .iter()
        .find(|(id, _)| **id != id_one)
        .expect("a second join");
    assert!(join_two.launch.distance(launch_two) < 1e-4);
    assert!(
        join_two.gap.distance(muzzle_two - launch_two) < 1e-3,
        "the second gap {} is not its own muzzle less its launch {}",
        join_two.gap,
        muzzle_two - launch_two
    );
    for _ in 0..3 {
        tick_with(&mut game, &mut clock, &strafe);
        held_frame(&mut game, &mut renderer, 0.5);
    }
    assert_eq!(game.stage.joins[&id_one], join_one);
    assert_eq!(game.stage.joins[&id_two], join_two);
}

#[test]
fn under_simple_no_tracer_starts() {
    let wall = (Vec3::new(-5.0, 0.0, 30.0), Vec3::new(5.0, 4.0, 30.2));
    let mut control = tracer_game(&[wall], tracer_config());
    let mut simple = tracer_game(&[wall], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();
    let simple_pull = SearchlightCommand {
        simple: true,
        ..pull_command()
    };

    tick_with(&mut control, &mut clock, &pull_command());
    tracer_frame(&mut control, &mut renderer, 0.5);
    let control_tracers = renderer.tracers.len();
    let mut drawn = 0;
    let mut most = 0;
    tick_with(&mut simple, &mut clock, &simple_pull);
    for _ in 0..4 {
        tracer_frame(&mut simple, &mut renderer, 0.5);
        drawn += tracers_in(&renderer).len();
        most = most.max(live_tracers(&mut simple, &renderer));
        tick_with(&mut simple, &mut clock, &SearchlightCommand::default());
    }

    assert_eq!(control_tracers, 1, "a round in flight has no tracer");
    assert_eq!(drawn, 0);
    assert_eq!(most, 0);
    assert!(simple.sim().round_traces().is_empty());
}

#[test]
fn a_round_striking_a_wall_leaves_a_mark_at_the_strike_lying_flat() {
    let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
    let mut game = tracer_game(&[wall], tracer_config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = TracerRenderer::default();

    tick_with(&mut game, &mut clock, &pull_command());
    for _ in 0..10 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    tracer_frame(&mut game, &mut renderer, 0.5);

    let marks = drawn_marks(&renderer);
    let [mark] = marks.as_slice() else {
        panic!("{} marks on the wall", marks.len());
    };
    assert!(column(mark, 2).distance(Vec3::NEG_Z) < 1e-3);
    assert!(
        (column(mark, 3).z - 3.0).abs() < 0.05,
        "{}",
        column(mark, 3)
    );
}

#[test]
fn an_open_console_freezes_the_simulation() {
    let mut game = game_with_a_moving_enemy();
    let clock = GameClock::default();
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 1);
    open_the_console(&mut game, &clock);
    headless.advance(&mut game, Duration::ZERO);
    let (enemy, player, health, next_tick) = (
        game.sim().enemy_state(0),
        game.sim().player(),
        game.sim().player_body().health(),
        headless.next_tick(),
    );

    for _ in 0..120 {
        headless.advance(&mut game, Duration::from_secs(1) / 60);
    }

    assert!(headless.paused());
    assert_eq!(headless.next_tick(), next_tick);
    assert_eq!(game.sim().enemy_state(0), enemy);
    assert_eq!(game.sim().player(), player);
    assert_eq!(game.sim().player_body().health(), health);
}

#[test]
fn opening_the_console_asks_the_loop_to_pause() {
    let mut game = game();
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);
    let mut ctx = EventContext::new(&clock, None, None);

    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) }),
    );

    assert_eq!(ctx.requested_paused(), Some(true));
}

#[test]
fn closing_the_console_asks_the_loop_to_resume() {
    let mut game = game();
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);
    let mut ctx = EventContext::new(&clock, None, None);
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    assert_eq!(routing, Routing::Closed);

    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) }),
    );

    assert_eq!(ctx.requested_paused(), Some(false));
}

#[test]
fn closing_the_console_resumes_the_simulation() {
    let mut game = game_with_a_moving_enemy();
    let clock = GameClock::default();
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    open_the_console(&mut game, &clock);
    headless.step(&mut game, 1);
    let mut ctx = EventContext::new(&clock, None, None);
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    assert_eq!(routing, Routing::Closed);
    let frozen = game.sim().enemy_state(0);

    headless.step(&mut game, 30);

    assert_ne!(game.sim().enemy_state(0), frozen);
}

#[test]
fn quit_typed_in_the_console_exits_on_the_next_frame() {
    let mut game = game();
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);
    game.stage
        .shell
        .lock()
        .unwrap()
        .console_mut()
        .submit("quit");
    let mut ctx = FrameContext::new(TICK, &clock, None, None);

    game.frame(&mut ctx, 0.0);

    assert!(ctx.exit_requested());
}

#[test]
fn the_shipped_arena_mirror_reaches_the_renderer() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
    let (level, markers) = crate::arena::load(&path).expect("the shipped arena loads");
    let arena = Arc::new(
        crate::arena::Arena::from_level(&level, &markers, Vec::new())
            .expect("the shipped arena builds"),
    );
    assert!(
        !arena.mirrors.is_empty(),
        "the shipped arena declares a mirror"
    );
    let mode = ArenaMode::without_waves(
        Arc::clone(&arena),
        test_config(rifle_from(mag(30, 5)), vec![]),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_named_arena(
        arena.meshes.clone(),
        &arena.material_names,
        &arena.dummy_spawns,
        &arena.mirrors,
        &[],
    );
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    assert_eq!(
        renderer.planes.last(),
        Some(&arena.mirrors),
        "the frame hands the arena's mirrors to the renderer, the i-th under plane id i"
    );
}

#[test]
fn several_arena_mirrors_reach_the_renderer_in_arena_order() {
    let mirror_at = |x: f32| {
        ReflectivePlane::new(
            moho_render_api::ReflectiveKind::Mirror,
            Vec3::new(x, 2.0, 11.74),
            Vec3::NEG_Z,
            Vec3::Y,
            [2.5, 1.5],
        )
        .expect("a valid mirror")
    };
    let mirrors = [mirror_at(3.5), mirror_at(-3.5), mirror_at(0.0)];
    let mut game = game().with_named_arena(Vec::new(), &[], &[], &mirrors, &[]);
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    assert_eq!(
        renderer.planes.last(),
        Some(&mirrors.to_vec()),
        "every mirror declared, the i-th under id i, so in arena order"
    );
}

#[test]
fn an_arena_without_mirrors_declares_no_planes() {
    let mut game = game().with_named_arena(Vec::new(), &[], &[], &[], &[]);
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    assert_eq!(
        renderer.planes.last(),
        Some(&Vec::new()),
        "a frame was drawn and it carried no planes"
    );
}

fn pool_at(x: f32) -> ReflectivePlane {
    ReflectivePlane::new(
        moho_render_api::ReflectiveKind::Water(moho_render_api::WaterLook::default()),
        Vec3::new(x, 0.9, -15.0),
        Vec3::Y,
        Vec3::NEG_Z,
        [3.0, 2.0],
    )
    .expect("a valid pool")
}

#[test]
fn the_arena_water_is_declared_to_the_scene() {
    let mirror = ReflectivePlane::new(
        moho_render_api::ReflectiveKind::Mirror,
        Vec3::new(3.5, 2.0, 11.74),
        Vec3::NEG_Z,
        Vec3::Y,
        [2.5, 1.5],
    )
    .expect("a valid mirror");
    let water = [pool_at(-11.0), pool_at(11.0)];
    let mut game = game().with_named_arena(Vec::new(), &[], &[], &[mirror], &water);
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    assert_eq!(
        renderer.planes.last(),
        Some(&vec![mirror, water[0], water[1]]),
        "the mirror under id 0, then the water under the ids after it, in arena order"
    );
}

#[test]
fn an_arena_without_water_declares_only_its_mirrors() {
    let mut game = game().with_named_arena(Vec::new(), &[], &[], &[], &[]);
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    assert_eq!(renderer.planes.last(), Some(&Vec::new()));
}

#[test]
fn the_builder_order_cannot_overwrite_water_with_a_mirror() {
    let mirror = ReflectivePlane::new(
        moho_render_api::ReflectiveKind::Mirror,
        Vec3::new(3.5, 2.0, 11.74),
        Vec3::NEG_Z,
        Vec3::Y,
        [2.5, 1.5],
    )
    .expect("a valid mirror");
    let pool = pool_at(-11.0);
    let mut game = game().with_named_arena(Vec::new(), &[], &[], &[mirror], &[pool]);
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    assert_eq!(renderer.planes.last(), Some(&vec![mirror, pool]));
}

#[test]
fn the_frame_advances_the_ripple_clock() {
    let mut game = game().with_named_arena(Vec::new(), &[], &[], &[], &[pool_at(-11.0)]);
    let mut renderer = SettingsRenderer::default();

    for _ in 0..3 {
        draw_frame(&mut game, &mut renderer);
    }

    let [first, .., after] = renderer.ripple_clocks[..] else {
        panic!(
            "three frames set the clock, got {:?}",
            renderer.ripple_clocks
        );
    };
    assert!(
        (first - TICK.as_secs_f32()).abs() < 1e-5,
        "the first frame's clock is one {TICK:?} in, got {first}"
    );
    assert!(
        (after - 3.0 * TICK.as_secs_f32()).abs() < 1e-5,
        "three {TICK:?} frames advance the ripple clock by 48 ms, got {after}"
    );
}

#[test]
fn a_renderer_command_applies_on_the_next_frame() {
    let mut game = game();
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);
    {
        let mut shell = game.stage.shell.lock().unwrap();
        shell.console_mut().submit("r_shadow_quality 0");
        shell.console_mut().submit("r_ssao_quality 4");
        shell.console_mut().submit("r_debug_view 3");
    }
    let mut renderer = SettingsRenderer::default();
    let before = (
        renderer.shadow.clone(),
        renderer.ssao.clone(),
        renderer.debug_view.clone(),
    );
    {
        let backend: &mut dyn RendererBackend = &mut renderer;
        let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);

        game.frame(&mut ctx, 0.0);
    }

    assert_eq!(before, (vec![], vec![], vec![]));
    assert_eq!(renderer.shadow, vec![0]);
    assert_eq!(renderer.ssao, vec![4]);
    assert_eq!(renderer.debug_view, vec![Some(3)]);
}

#[test]
fn escape_with_the_console_open_closes_only_the_console() {
    let mut game = game();
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);
    let mut ctx = EventContext::new(&clock, None, None);

    let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);

    assert_eq!(routing, Routing::Closed);
    assert!(!ctx.exit_requested());
    assert!(!game.stage.shell.lock().unwrap().captures_input());
    assert_eq!(game.screen, Screen::Playing);
}

#[test]
fn an_escape_repeat_in_play_does_not_pause() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, true);

    assert_eq!(routing, Routing::Game);
    assert_eq!(game.screen, Screen::Playing);
    assert!(!ctx.exit_requested());
}

#[test]
fn an_open_console_stops_movement_and_look() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);

    open_the_console(&mut game, &clock);
    let held = game.command();
    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion {
            delta: (40.0, 30.0),
        }),
    );
    let turned = game.command();

    assert_eq!(held.movement.forward, 0.0);
    assert_eq!(turned.movement.yaw_delta, 0.0);
    assert_eq!(turned.movement.pitch_delta, 0.0);
}

#[test]
fn losing_window_focus_releases_a_held_movement_key() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);

    game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
    let command = game.command();

    assert_eq!(command.movement.forward, 0.0);
}

#[test]
fn a_held_movement_key_moves_forward_until_focus_is_lost() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);

    let command = game.command();

    assert_eq!(command.movement.forward, 1.0);
}

#[test]
fn a_headless_frame_drains_the_feedback_without_audio_or_window() {
    let mut game = game();
    press(game.input_mut(), SearchlightAction::Fire);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 1);

    headless.advance(&mut game, Duration::ZERO);

    assert!(game.sim().pending_feedback().is_empty());
}

#[test]
fn window_mode_changed_releases_held_keys_and_recaptures_the_cursor_in_play() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    mouse(&mut game, 40.0, 30.0);
    draw_frame(&mut game, &mut SettingsRenderer::default());
    assert_ne!(game.input.pending_look(), (0.0, 0.0));

    game.window_mode_changed(&mut ctx, WindowMode::Borderless);
    let command = game.command();

    assert_eq!(command.movement.forward, 0.0);
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
    assert_eq!(game.stage.cursor_captures, 1);
}

#[test]
fn window_mode_changed_leaves_the_cursor_free_in_the_pause_menu() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    mouse(&mut game, 40.0, 30.0);
    draw_frame(&mut game, &mut SettingsRenderer::default());
    open_the_console(&mut game, &clock);
    let mut ctx = EventContext::new(&clock, None, None);

    game.window_mode_changed(&mut ctx, WindowMode::Windowed);

    assert_eq!(game.input.pending_look(), (0.0, 0.0));
    assert_eq!(game.stage.cursor_captures, 0);
}

/// Enters `fullscreen` in the open console and runs one frame with the window in `mode`.
fn fullscreen_frame(game: &mut SearchlightGame, mode: WindowMode) -> Option<WindowMode> {
    type_into_console(game, "fullscreen");
    game.command();
    let clock = GameClock::default();
    let mut ctx = FrameContext::new(TICK, &clock, None, None).with_window_mode(mode);
    game.frame(&mut ctx, 0.5);
    ctx.requested_window_mode()
}

#[test]
fn the_fullscreen_console_command_flips_the_mode_and_prints_it() {
    for (before, after, text) in [
        (
            WindowMode::Windowed,
            WindowMode::Borderless,
            "Window mode: fullscreen",
        ),
        (
            WindowMode::Borderless,
            WindowMode::Windowed,
            "Window mode: windowed",
        ),
    ] {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);

        let requested = fullscreen_frame(&mut game, before);

        assert_eq!(requested, Some(after), "{before:?}");
        assert_eq!(
            console_lines(&game).last().map(String::as_str),
            Some(text),
            "{before:?}"
        );
    }
}

#[test]
fn the_fullscreen_command_flips_once_per_entry() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);
    fullscreen_frame(&mut game, WindowMode::Windowed);
    let mut ctx = FrameContext::new(TICK, &clock, None, None);

    game.frame(&mut ctx, 0.5);

    assert_eq!(ctx.requested_window_mode(), None);
}

#[test]
fn the_fullscreen_command_saves_the_mode_and_releases_held_keys() {
    use moho_core::prefs::WindowMode as Saved;
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = turning_game(false).with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    open_the_console(&mut game, &clock);

    fullscreen_frame(&mut game, WindowMode::Windowed);

    assert_eq!(saved_window_mode(&path), Some(Saved::Borderless));
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
}

/// A game with a visible-size sensitivity, the window focused and the given smoothing.
fn turning_game(smoothing: bool) -> SearchlightGame {
    let mut game = game();
    game.input_mut()
        .set_look(moho_input::action_map::LookSettings {
            look_per_count: 0.002,
            smoothing,
            invert_y: false,
            acceleration: 0.0,
        });
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
    game
}

/// The next-wave post, a metre in front of the player at the origin.
const POST: (Vec3, Vec3) = (Vec3::new(-0.3, 0.0, 1.0), Vec3::new(0.3, 2.0, 1.4));

/// Whether one more frame of `game` paints anything beyond the load icon and stance marker a
/// living player in play always has.
fn prompt_shows(game: &mut SearchlightGame) -> bool {
    let live = game.screen == Screen::Playing && !game.sim().player_body().is_dead();
    let icon = game.load_icon();
    let paint = painted(game);
    if live {
        let marker = stance_marker(game.sim().player_stance());
        game.stage
            .shell()
            .set_texts(vec![load_text(icon), marker])
            .expect("a valid load icon");
        let load_only = game.stage.shell().ui_frame([800, 600]);
        paint != load_only.map(|frame| frame.meshes)
    } else {
        paint.is_some_and(|meshes| !meshes.is_empty())
    }
}

fn turn_around() -> SearchlightCommand {
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            yaw_delta: std::f32::consts::PI,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

#[test]
fn the_prompt_shows_while_the_button_is_in_reach() {
    let mut in_reach = game_with_controls(&[POST]);
    let mut none_placed = game_with_controls(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    tick_with(&mut in_reach, &mut clock, &SearchlightCommand::default());

    let with_button = prompt_shows(&mut in_reach);
    let without = prompt_shows(&mut none_placed);

    assert!(with_button, "no prompt painted with the button in reach");
    assert!(!without, "a prompt painted with no button placed");
}

#[test]
fn no_prompt_when_looking_away() {
    let mut game = game_with_controls(&[POST]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let facing_it = prompt_shows(&mut game);

    tick_with(&mut game, &mut clock, &turn_around());
    let facing_away = prompt_shows(&mut game);

    assert!(facing_it, "no prompt to take away");
    assert!(!facing_away);
}

#[test]
fn no_prompt_while_dead_or_paused() {
    let mut dead = game_with_controls(&[POST]);
    let mut paused = game_with_controls(&[POST]);
    let mut turned_away_paused = game_with_controls(&[POST]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for game in [&mut dead, &mut paused, &mut turned_away_paused] {
        tick_with(game, &mut clock, &SearchlightCommand::default());
    }
    let showing = (
        prompt_shows(&mut dead),
        prompt_shows(&mut paused),
        prompt_shows(&mut turned_away_paused),
    );

    dead.mode.sim_mut().kill_player();
    tick_with(&mut dead, &mut clock, &SearchlightCommand::default());
    tick_with(&mut turned_away_paused, &mut clock, &turn_around());
    let away_shows = prompt_shows(&mut turned_away_paused);
    paused.pause();
    turned_away_paused.pause();
    let pause_menu = painted(&mut turned_away_paused);

    assert_eq!(showing, (true, true, true), "no prompt to take away");
    assert!(!away_shows, "the twin still sees the prompt");
    assert!(!prompt_shows(&mut dead), "a dead player sees the prompt");
    assert!(pause_menu.as_ref().is_some_and(|meshes| !meshes.is_empty()));
    assert_eq!(
        painted(&mut paused),
        pause_menu,
        "the pause screen paints a prompt over the menu"
    );
}

/// A game with a post in reach whose `Use` action has exactly `bindings`.
fn game_with_use_bound_to(bindings: Vec<moho_input::bindings::Binding>) -> SearchlightGame {
    let mode = ArenaMode::new(
        arena_with_controls(&[], Vec3::ZERO, &[], &[], &[POST]),
        test_config(rifle_from(mag(30, 5)), vec![]),
        wave_tuning(1),
    );
    let (mut loaded, _) = ActionBindings::load(&BTreeMap::new());
    loaded.set(SearchlightAction::Use, bindings);
    SearchlightGame::new(mode, ActionMap::new(loaded, 1.0))
}

/// What a fresh shell paints for the use prompt reading `text`, drawn on a twin game's
/// shell so the glyph atlas history matches a game that painted nothing before.
fn painted_prompt_reading(text: &str) -> Option<Vec<UiMesh>> {
    painted_texts(vec![
        ScreenText {
            text: text.to_owned(),
            anchor: Anchor::Center,
            offset: [0.0, PROMPT_OFFSET_Y],
            size: PROMPT_SIZE,
            color: PROMPT_COLOR,
            clip: None,
        },
        load_text(hud::LoadIcon::White),
    ])
}

#[test]
fn the_prompt_names_the_first_use_binding_or_unbound() {
    use moho_input::bindings::Binding;
    use moho_input::key::Key;
    let mut rebound = game_with_use_bound_to(vec![Binding::key(Key::G), Binding::key(Key::H)]);
    let mut unbound = game_with_use_bound_to(vec![]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for game in [&mut rebound, &mut unbound] {
        tick_with(game, &mut clock, &SearchlightCommand::default());
    }

    let rebound_paint = painted(&mut rebound);
    let unbound_paint = painted(&mut unbound);

    let expected_rebound = painted_prompt_reading("[G] Next wave");
    let expected_unbound = painted_prompt_reading("[unbound] Next wave");
    assert!(expected_rebound.is_some_and(|meshes| !meshes.is_empty()));
    assert_eq!(rebound_paint, painted_prompt_reading("[G] Next wave"));
    assert_eq!(unbound_paint, expected_unbound);
    assert_ne!(rebound_paint, unbound_paint);
}

/// The ammunition screen text bottom right in `colour`.
fn ammo_screen_text(text: &str, colour: [u8; 4]) -> ScreenText {
    ScreenText {
        text: text.to_owned(),
        anchor: Anchor::BottomRight,
        offset: AMMO_OFFSET,
        size: AMMO_SIZE,
        color: colour,
        clip: None,
    }
}

const WHITE: [u8; 4] = [255, 255, 255, 230];

const YELLOW: [u8; 4] = [255, 214, 51, 230];

const RED: [u8; 4] = [230, 51, 51, 230];

#[test]
fn a_words_check_is_painted_bottom_right_in_its_band_colour() {
    let mut game = game_reading(hud::AmmoReadout::CheckWords, true);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let before = painted(&mut game);
    check_the_magazine(&mut game, &mut clock);

    let paint = painted(&mut game);

    let expected = painted_texts(vec![
        load_text(hud::LoadIcon::White),
        ammo_screen_text("About half + 1", YELLOW),
    ]);
    assert!(expected.as_ref().is_some_and(|meshes| !meshes.is_empty()));
    assert_eq!(paint, expected);
    assert_ne!(paint, before, "the check painted nothing");
    assert_ne!(
        paint,
        painted_texts(vec![
            load_text(hud::LoadIcon::White),
            ammo_screen_text("About half + 1", WHITE),
        ]),
        "the reading is not yellow"
    );
}

#[test]
fn a_pips_check_is_painted_in_red_when_almost_empty() {
    let mut game = game_reading_with(5, hud::AmmoReadout::CheckPips, true);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    check_the_magazine(&mut game, &mut clock);

    let paint = painted(&mut game);

    assert_eq!(
        paint,
        painted_texts(vec![
            load_text(hud::LoadIcon::White),
            ammo_screen_text("•○○○○○ +", RED),
        ])
    );
}

#[test]
fn the_counter_is_painted_bottom_right_in_white_whatever_the_band() {
    let mut game = game_reading_with(5, hud::AmmoReadout::Counter, true);

    let paint = painted(&mut game);

    assert_eq!(
        paint,
        painted_texts(vec![
            load_text(hud::LoadIcon::White),
            ammo_screen_text("4 + 1", WHITE),
        ])
    );
}

/// What a fresh shell paints for the rig strip reading `text`, on a twin game's shell.
fn painted_strip_reading(text: &str) -> Option<Vec<UiMesh>> {
    painted_texts(vec![
        load_text(hud::LoadIcon::White),
        ScreenText {
            text: text.to_owned(),
            anchor: Anchor::Bottom,
            offset: [0.0, STRIP_OFFSET_Y],
            size: STRIP_SIZE,
            color: STRIP_COLOR,
            clip: None,
        },
    ])
}

#[test]
fn the_strip_is_painted_after_a_reload_while_playing() {
    let mut game = game_with_a_full_rig();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let before = prompt_shows(&mut game);
    finish_a_reload(&mut game, &mut clock);

    let paint = painted(&mut game);

    let expected = painted_strip_reading("[empty] [mag] [mag]");
    assert!(!before, "something painted before any reload");
    assert!(expected.as_ref().is_some_and(|meshes| !meshes.is_empty()));
    assert_eq!(paint, expected);
    assert_ne!(paint, painted_strip_reading("[mag] [mag] [mag]"));
}

#[test]
fn the_strip_is_not_painted_for_a_dead_player() {
    let mut reloaded = game_with_a_full_rig();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    finish_a_reload(&mut reloaded, &mut clock);
    let alive = prompt_shows(&mut reloaded);

    reloaded.mode.sim_mut().kill_player();
    idle_ticks(&mut reloaded, &mut clock, 1);

    assert!(alive, "no strip to take away");
    assert!(reloaded.sim().player_body().is_dead());
    assert!(!prompt_shows(&mut reloaded), "painted after a reload");
}

/// The view a frame must draw: the sim's player turned by the look shown but not yet ticked.
fn expected_view(game: &SearchlightGame) -> Mat4 {
    let (look_x, look_y) = game.input.pending_look();
    first_person_view(
        &game.previous,
        &game.sim().player(),
        ALPHA,
        (-look_x, -look_y),
    )
    .view_matrix()
}

#[test]
fn the_drawn_eye_is_the_configured_height_above_the_players_feet() {
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.character_body = CharacterBody {
        standing: Stature {
            hull: Hull {
                shape: HullShape::Capsule,
                radius: 0.405,
                length: 1.83,
            },
            eye_height: 1.5,
        },
        crouched: None,
        prone: None,
        lean: moho_physics::Lean::default(),
    };
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    for _ in 0..90 {
        tick_once(&mut game);
    }
    let mut renderer = SettingsRenderer::default();

    let view = draw_frame(&mut game, &mut renderer);

    let eye = view.inverse().w_axis.truncate();
    assert!(game.sim().player().grounded, "{:?}", game.sim().player());
    assert!(
        (eye.y - 1.5).abs() < 0.03,
        "the floor is at y = 0, the drawn eye is at {eye:?}"
    );
    assert!(eye.x.abs() < 1e-3 && eye.z.abs() < 1e-3, "{eye:?}");
}

fn forward_of(view: Mat4) -> Vec3 {
    -view.transpose().col(2).truncate()
}

fn tick_once(game: &mut SearchlightGame) {
    let command = game.command();
    let mut clock = GameClock::default();
    tick_with(game, &mut clock, &command);
}

#[test]
fn mouse_motion_turns_the_next_frame_before_any_tick() {
    let mut game = turning_game(false);
    let mut renderer = SettingsRenderer::default();
    let before = draw_frame(&mut game, &mut renderer);
    let player = game.sim().player();

    mouse(&mut game, 400.0, 200.0);
    let after = draw_frame(&mut game, &mut renderer);

    let (was, now) = (forward_of(before), forward_of(after));
    assert!(now.distance(was) > 1e-3, "the frame did not turn");
    assert!(
        now.x.atan2(now.z) < was.x.atan2(was.z),
        "right is negative yaw"
    );
    assert!(now.y < was.y, "down looks down");
    assert_eq!(game.sim().player(), player, "no tick ran");
    assert_eq!(after, expected_view(&game));
}

#[test]
fn tick_lands_on_the_last_frames_view() {
    const MOTION: [(f64, f64); 3] = [(120.0, 40.0), (-30.0, 80.0), (200.0, -150.0)];

    for smoothing in [false, true] {
        let mut game = turning_game(smoothing);
        let mut renderer = SettingsRenderer::default();
        let level = draw_frame(&mut game, &mut renderer);
        let start = game.sim().player();

        for (dx, dy) in MOTION {
            mouse(&mut game, dx, dy);
            draw_frame(&mut game, &mut renderer);
        }
        let last_frame = *renderer.views.last().expect("a frame began");
        assert_ne!(
            last_frame, level,
            "smoothing {smoothing}: the frames turned"
        );
        let (look_x, look_y) = game.input.pending_look();
        tick_once(&mut game);

        let landed = game.sim().player();
        assert_eq!(landed.yaw, start.yaw + (-look_x), "smoothing {smoothing}");
        assert_eq!(
            landed.pitch,
            (start.pitch + (-look_y)).clamp(-moho_physics::PITCH_LIMIT, moho_physics::PITCH_LIMIT),
            "smoothing {smoothing}"
        );
        assert_eq!(
            game.input.pending_look(),
            (0.0, 0.0),
            "smoothing {smoothing}"
        );
    }
}

#[test]
fn drawn_view_is_the_simulation_turned_by_the_pending_look() {
    for smoothing in [false, true] {
        let mut game = turning_game(smoothing);
        let mut renderer = SettingsRenderer::default();
        let mut previous = draw_frame(&mut game, &mut renderer);

        for (dx, dy) in [(120.0, 40.0), (-30.0, 80.0), (200.0, -150.0)] {
            mouse(&mut game, dx, dy);
            let view = draw_frame(&mut game, &mut renderer);

            assert_ne!(view, previous, "smoothing {smoothing}: the frame turned");
            assert_eq!(view, expected_view(&game), "smoothing {smoothing}");
            previous = view;
        }
    }
}

/// [`turning_game`] on the shipped crouch and prone legs, with the player lain down and at
/// rest, or standing at rest when `lie_down` is false.
fn settled_turning_game(lie_down: bool) -> SearchlightGame {
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config);
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    game.input_mut()
        .set_look(moho_input::action_map::LookSettings {
            look_per_count: 0.002,
            smoothing: false,
            invert_y: false,
            acceleration: 0.0,
        });
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let press = SearchlightCommand {
        prone: lie_down,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &press);
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    let state = game.sim().player();
    assert_eq!(state.stance == moho_physics::Stance::Prone, lie_down);
    assert_eq!(state.from, state.stance, "the legs have not settled");
    game
}

/// The signed turn from yaw `before` to yaw `after`, in `(-PI, PI]`.
fn yaw_turned(before: f32, after: f32) -> f32 {
    let wrapped = (after - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
    wrapped - std::f32::consts::PI
}

#[test]
fn the_drawn_prone_view_never_turns_past_the_capped_tick() {
    let cap = crate::tuning::SHIPPED_STANCE.prone_turn_rate / crate::TICK_HZ as f32;
    let mut lying = settled_turning_game(true);
    let mut standing = settled_turning_game(false);
    let mut renderer = SettingsRenderer::default();
    let mut standing_renderer = SettingsRenderer::default();
    let start = lying.sim().player().yaw;
    let standing_start = standing.sim().player().yaw;

    for _ in 0..2 {
        mouse(&mut lying, 750.0, 0.0);
        mouse(&mut standing, 750.0, 0.0);
    }
    let drawn = forward_of(draw_frame(&mut lying, &mut renderer));
    let standing_drawn = forward_of(draw_frame(&mut standing, &mut standing_renderer));
    tick_once(&mut lying);

    let drawn_turn = yaw_turned(start, drawn.x.atan2(drawn.z));
    let standing_turn = yaw_turned(standing_start, standing_drawn.x.atan2(standing_drawn.z));
    let landed_turn = yaw_turned(start, lying.sim().player().yaw);
    assert!(
        drawn_turn.abs() <= cap + 1e-4,
        "the drawn view turned {drawn_turn} rad, the tick takes {cap}"
    );
    assert!(
        (drawn_turn.abs() - cap).abs() < 1e-4,
        "the drawn view turned {drawn_turn} rad, not the capped {cap}"
    );
    assert!(
        (drawn_turn - landed_turn).abs() < 1e-4,
        "drawn {drawn_turn} rad, the tick landed {landed_turn}"
    );
    assert!(
        standing_turn.abs() > 2.9,
        "a standing view turns freely, drew {standing_turn}"
    );
}

#[test]
fn the_drawn_view_before_a_routed_prone_press_turns_no_more_than_the_tick_will() {
    let cap = crate::tuning::SHIPPED_STANCE.prone_turn_rate / crate::TICK_HZ as f32;
    let mut game = settled_turning_game(false);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &crouch);
    for _ in 0..60 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    let state = game.sim().player();
    assert_eq!(state.stance, moho_physics::Stance::Crouch);
    assert_eq!(state.from, state.stance, "the crouch has not settled");
    let start = state.yaw;
    let mut renderer = SettingsRenderer::default();

    game.input_mut().key(Key::Z, true);
    game.input_mut().key(Key::Z, false);
    mouse(&mut game, 750.0, 0.0);
    let drawn = forward_of(draw_frame(&mut game, &mut renderer));
    tick_once(&mut game);

    let drawn_turn = yaw_turned(start, drawn.x.atan2(drawn.z));
    let landed_turn = yaw_turned(start, game.sim().player().yaw);
    assert!(
        landed_turn.abs() <= cap + 1e-4,
        "the tick landed {landed_turn}, the cap is {cap}"
    );
    assert!(
        (drawn_turn - landed_turn).abs() < 1e-4,
        "drawn {drawn_turn} rad, the tick landed {landed_turn}"
    );
}

#[test]
fn a_shot_raises_the_drawn_view() {
    /// The frame `alpha` that pins a blend from a non-zero previous kick.
    const EARLY: f32 = 0.25;
    let mut game = turning_game(false);
    let mut renderer = SettingsRenderer::default();
    let mut clock = GameClock::default();
    let fire = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    for _ in 0..5 {
        tick_once(&mut game);
    }
    let level = forward_of(draw_frame(&mut game, &mut renderer));

    tick_with(&mut game, &mut clock, &fire);
    let kicked = forward_of(draw_frame(&mut game, &mut renderer));

    let kick = game.sim().player_kick();
    assert!(kick > 0.0, "the shot kicked the view");
    assert!(
        kicked.y > level.y,
        "the view did not rise: {level:?} then {kicked:?}"
    );
    // The previous tick was unkicked, so the frame blends from nothing to this tick's kick.
    let drawn = kicked.y.asin() - level.y.asin();
    assert!(
        (drawn - ALPHA * kick).abs() < 1e-5,
        "the view rose {drawn}, the blended kick is {}",
        ALPHA * kick
    );
    assert!(
        kicked.x.abs() < 1e-5,
        "the kick is vertical only: {kicked:?}"
    );
    assert_eq!(
        game.sim().player().pitch,
        0.0,
        "the kick is not the player's aim"
    );
    let before_idle = game.sim().player_kick();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let after_idle = game.sim().player_kick();
    assert!(
        before_idle > 0.0 && after_idle < before_idle,
        "the kick falls between ticks: {before_idle} then {after_idle}"
    );
    let frame_clock = GameClock::default();
    let mut ctx = FrameContext::new(TICK, &frame_clock, Some(&mut renderer), None);
    game.frame(&mut ctx, EARLY);
    let early = forward_of(*renderer.views.last().expect("a frame began"));
    let blended = before_idle + EARLY * (after_idle - before_idle);
    assert!(
        (early.y.asin() - level.y.asin() - blended).abs() < 1e-5,
        "the view rose {}, the kick blended a quarter of the way is {blended}",
        early.y.asin() - level.y.asin()
    );
    for _ in 0..30 {
        tick_once(&mut game);
    }
    let settled = forward_of(draw_frame(&mut game, &mut renderer));
    assert!(
        settled.distance(level) < 1e-5,
        "the view did not settle back: {level:?} then {settled:?}"
    );
}

#[test]
fn a_restart_after_a_shot_draws_the_first_frame_with_no_kick() {
    let mut game = turning_game(false);
    let mut renderer = SettingsRenderer::default();
    let mut clock = GameClock::default();
    let fire = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    for _ in 0..5 {
        tick_once(&mut game);
    }
    let level = forward_of(draw_frame(&mut game, &mut renderer));
    tick_with(&mut game, &mut clock, &fire);
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    assert!(game.sim().player_kick() > 0.0, "the kick was running");

    tick_with(
        &mut game,
        &mut clock,
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
    );

    assert!(!game.sim().player_body().is_dead(), "the restart took");
    assert_eq!(game.sim().player_kick(), 0.0);
    let first = forward_of(draw_frame(&mut game, &mut renderer));
    assert!(
        first.distance(level) < 1e-5,
        "the first frame after the restart is kicked: {level:?} then {first:?}"
    );
}

#[test]
fn pitch_held_at_the_limit_in_the_view_and_after_the_tick() {
    let mut game = turning_game(false);
    let mut renderer = SettingsRenderer::default();
    let limit = moho_physics::PITCH_LIMIT;

    for up in [100_000.0, 5_000.0] {
        mouse(&mut game, 0.0, -up);
        let view = draw_frame(&mut game, &mut renderer);
        tick_once(&mut game);

        assert!(
            (forward_of(view).y - limit.sin()).abs() < 1e-5,
            "view at {}",
            forward_of(view).y
        );
        assert_eq!(game.sim().player().pitch, limit);
    }
}

#[test]
fn unfocused_mouse_motion_does_not_turn() {
    let mut game = turning_game(false);
    let mut renderer = SettingsRenderer::default();
    let level = draw_frame(&mut game, &mut renderer);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));

    mouse(&mut game, 400.0, 200.0);
    let unfocused = draw_frame(&mut game, &mut renderer);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
    let refocused = draw_frame(&mut game, &mut renderer);
    let command = game.command();

    assert!(forward_of(unfocused).distance(forward_of(level)) < 1e-6);
    assert!(forward_of(refocused).distance(forward_of(level)) < 1e-6);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
}

#[test]
fn a_press_made_as_the_console_opens_does_not_act_on_close() {
    for press_binding in [
        Input::Mouse(moho_input::key::MouseButton::Left),
        Input::Key(Key::Q),
        // Reload taps on R's release, so the release after close must not tap either.
        Input::Key(Key::R),
    ] {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut renderer = SettingsRenderer::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let routing = game.route_input(&mut ctx, press_binding, true, false);
        assert_eq!(routing, Routing::Game);

        open_the_console(&mut game, &clock);
        for _ in 0..3 {
            // A paused loop asks for the command on every frame.
            game.command();
            draw_frame(&mut game, &mut renderer);
        }
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        assert_eq!(routing, Routing::Closed);
        let command = game.command();

        assert!(!command.fire, "{press_binding:?}: fire");
        assert!(!command.reload, "{press_binding:?}: reload");
        assert!(!command.check, "{press_binding:?}: check");

        game.route_input(&mut ctx, press_binding, false, false);
        let command = game.command();

        assert!(!command.reload, "{press_binding:?}: reload on release");
        assert!(!command.check, "{press_binding:?}: check on release");
    }
}

#[test]
fn motion_just_before_the_console_opens_waits_for_it_to_close() {
    for stop in ["console", "focus lost"] {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut renderer = SettingsRenderer::default();
        let level = draw_frame(&mut game, &mut renderer);
        mouse(&mut game, 300.0, 150.0);

        if stop == "console" {
            open_the_console(&mut game, &clock);
        } else {
            let mut ctx = EventContext::new(&clock, None, None);
            game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
        }
        for _ in 0..3 {
            let view = draw_frame(&mut game, &mut renderer);

            assert_eq!(view, level, "{stop}: the view turned while stopped");
        }
        let mut ctx = EventContext::new(&clock, None, None);
        match stop {
            "console" => {
                let routing = game.route_input(&mut ctx, BACKTICK, true, false);
                assert_eq!(routing, Routing::Closed);
            }
            _ => game.event(&mut ctx, Event::Window(WindowEvent::Focused(true))),
        }
        let resumed = draw_frame(&mut game, &mut renderer);

        assert_ne!(
            resumed, level,
            "{stop}: the waiting motion shows once play resumes"
        );
    }
}

#[test]
fn open_console_freezes_the_view() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    let mut renderer = SettingsRenderer::default();
    let level = draw_frame(&mut game, &mut renderer);
    mouse(&mut game, 300.0, 150.0);
    let shown = draw_frame(&mut game, &mut renderer);
    assert_ne!(shown, level, "the look showed before the console opened");
    let (look_x, look_y) = game.input.pending_look();
    let start = game.sim().player();

    open_the_console(&mut game, &clock);
    let mut open_views = Vec::new();
    for _ in 0..3 {
        // A paused loop asks for the command on every frame.
        game.command();
        mouse(&mut game, 500.0, 500.0);
        open_views.push(draw_frame(&mut game, &mut renderer));
    }
    let mut ctx = EventContext::new(&clock, None, None);
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    assert_eq!(routing, Routing::Closed);
    let resumed = draw_frame(&mut game, &mut renderer);
    tick_once(&mut game);

    assert_eq!(resumed, shown, "the first frame after closing the console");
    for view in open_views {
        assert_eq!(view, shown, "the open console changed the view");
    }
    let landed = game.sim().player();
    assert_eq!(landed.yaw, start.yaw + (-look_x));
    assert_eq!(
        landed.pitch,
        (start.pitch + (-look_y)).clamp(-moho_physics::PITCH_LIMIT, moho_physics::PITCH_LIMIT)
    );
}

fn console_lines(game: &SearchlightGame) -> Vec<String> {
    game.stage
        .shell()
        .console_mut()
        .output()
        .lines()
        .iter()
        .cloned()
        .collect()
}

fn saved_god_mode(path: &std::path::Path) -> Option<String> {
    let (saved, _) = Prefs::load_from(path);
    saved.debug_value("god_mode").map(str::to_owned)
}

#[test]
fn tgm_flips_god_mode_each_time() {
    let mut game = game();

    let start = game.command().god_mode;
    let first = tgm_tick(&mut game, "tgm");
    let second = tgm_tick(&mut game, "tgm");
    let third = tgm_tick(&mut game, "tgm");

    assert_eq!([start, first, second, third], [false, true, false, true]);
    assert!(game.god_mode);
}

#[test]
fn bare_tgm_prints_the_value_it_set() {
    let mut game = game();

    type_into_console(&game, "tgm");
    game.command();
    type_into_console(&game, "tgm");
    game.command();

    let lines = console_lines(&game);
    let tail = &lines[lines.len() - 4..];
    assert_eq!(tail, ["> tgm", "God mode: on", "> tgm", "God mode: off"]);
}

#[test]
fn tgm_1_twice_leaves_god_mode_on() {
    let mut game = game();

    let first = tgm_tick(&mut game, "tgm 1");
    let second = tgm_tick(&mut game, "tgm 1");

    assert!(first && second);
    assert!(game.god_mode);
}

#[test]
fn tgm_0_turns_god_mode_off() {
    let mut game = game();
    let on = tgm_tick(&mut game, "tgm 1");

    let off = tgm_tick(&mut game, "tgm 0");

    assert!(on);
    assert!(!off);
    assert!(!game.god_mode);
}

#[test]
fn queued_commands_apply_in_order_within_one_command_call() {
    let mut game = game();
    type_into_console(&game, "tgm 1");
    type_into_console(&game, "tgm");
    type_into_console(&game, "tgm");

    let command = game.command();

    assert!(command.god_mode);
    assert!(game.god_mode);
}

#[test]
fn a_refused_tgm_leaves_god_mode_on() {
    let mut game = game();
    tgm_tick(&mut game, "tgm 1");

    let after_two = tgm_tick(&mut game, "tgm 2");
    let after_on = tgm_tick(&mut game, "tgm on");
    let after_two_args = tgm_tick(&mut game, "tgm 1 0");

    assert!(after_two && after_on && after_two_args);
    assert!(game.god_mode);
}

#[test]
fn the_command_carries_god_mode_every_tick() {
    let mut game = game();
    tgm_tick(&mut game, "tgm 1");

    let later: Vec<bool> = (0..3).map(|_| game.command().god_mode).collect();
    tgm_tick(&mut game, "tgm 0");
    let after_off: Vec<bool> = (0..3).map(|_| game.command().god_mode).collect();

    assert_eq!(later, [true, true, true]);
    assert_eq!(after_off, [false, false, false]);
}

fn grade_tick(game: &mut SearchlightGame, line: &str) -> Option<Grade> {
    type_into_console(game, line);
    game.command().forced_grade
}

#[test]
fn a_grade_forced_in_the_console_rides_on_every_command() {
    let mut game = game();
    let before = game.command().forced_grade;

    let forced = grade_tick(&mut game, "grade rookie");
    let later: Vec<Option<Grade>> = (0..3).map(|_| game.command().forced_grade).collect();
    let cleared = grade_tick(&mut game, "grade off");
    let after_off: Vec<Option<Grade>> = (0..3).map(|_| game.command().forced_grade).collect();

    assert_eq!(before, None);
    assert_eq!(forced, Some(Grade::Rookie));
    assert_eq!(later, [Some(Grade::Rookie); 3]);
    assert_eq!(cleared, None);
    assert_eq!(after_off, [None; 3]);
}

#[test]
fn an_unknown_grade_leaves_the_force_unchanged() {
    let mut game = game();
    grade_tick(&mut game, "grade professional");

    let after_legend = grade_tick(&mut game, "grade legend");
    let after_bare = grade_tick(&mut game, "grade");

    assert_eq!(after_legend, Some(Grade::Professional));
    assert_eq!(after_bare, Some(Grade::Professional));
    let lines = console_lines(&game);
    let reply = lines.last().expect("the console replied");
    for grade in Grade::LADDER {
        assert!(reply.contains(grade.name()), "{reply:?}");
    }
}

#[test]
fn god_mode_survives_a_restart() {
    let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    game.mode.sim_mut().kill_player();
    assert!(game.sim().player_body().is_dead());
    tgm_tick(&mut game, "tgm 1");

    let restart = SearchlightCommand {
        restart: true,
        ..game.command().sim
    };
    tick_with(&mut game, &mut clock, &restart);
    let mut hits = 0;
    for _ in 0..300 {
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);
        hits += game
            .mode
            .drain_feedback()
            .iter()
            .filter(|fb| matches!(fb, Feedback::PlayerHit { .. }))
            .count();
    }

    assert!(hits > 0, "no enemy ever hit the player");
    assert!(!game.sim().player_body().is_dead());
    assert_eq!(
        game.sim().player_body().health(),
        game.sim().player_max_health()
    );
}

fn saved_window_mode(path: &std::path::Path) -> Option<moho_core::prefs::WindowMode> {
    // Loading a missing file writes defaults, so look before loading.
    if !path.exists() {
        return None;
    }
    let (saved, _) = Prefs::load_from(path);
    Some(saved.window_mode())
}

#[test]
fn a_saved_borderless_or_fullscreen_mode_starts_borderless_and_windowed_starts_windowed() {
    use moho_core::prefs::WindowMode as Saved;

    let table = [
        (Saved::Windowed, WindowMode::Windowed),
        (Saved::Fullscreen, WindowMode::Borderless),
        (Saved::Borderless, WindowMode::Borderless),
    ];

    for (saved, expected) in table {
        assert_eq!(start_window_mode(saved), expected, "{saved:?}");
    }
}

#[test]
fn a_flip_saves_the_new_mode() {
    use moho_core::prefs::WindowMode as Saved;

    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.window_mode_changed(&mut ctx, WindowMode::Borderless);
    let borderless = saved_window_mode(&path);
    game.window_mode_changed(&mut ctx, WindowMode::Windowed);
    let windowed = saved_window_mode(&path);

    assert_eq!(borderless, Some(Saved::Borderless));
    assert_eq!(windowed, Some(Saved::Windowed));
}

#[test]
fn a_requested_mode_is_not_saved_twice_or_looped() {
    use moho_core::prefs::WindowMode as Saved;

    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.window_mode_changed(&mut ctx, WindowMode::Borderless);
    assert_eq!(saved_window_mode(&path), Some(Saved::Borderless));
    std::fs::remove_file(&path).unwrap();

    game.window_mode_changed(&mut ctx, WindowMode::Borderless);

    assert_eq!(saved_window_mode(&path), None, "saved a mode already saved");
    assert_eq!(ctx.requested_window_mode(), None, "asked for a mode again");
}

#[test]
fn a_saved_god_mode_starts_the_game_in_god_mode() {
    let dir = tempfile::tempdir().unwrap();
    let (mut settings, path) = settings_in(&dir);
    settings.set_god_mode(true).unwrap();
    let mut game = game().with_debug_settings(settings);

    let command = game.command();

    assert!(command.god_mode);
    assert!(game.god_mode);
    assert_eq!(saved_god_mode(&path).as_deref(), Some("1"));
}

#[test]
fn a_saved_simple_starts_the_game_in_simple() {
    let dir = tempfile::tempdir().unwrap();
    let (mut settings, _path) = settings_in(&dir);
    settings.set_simple(true).unwrap();
    let mut game = game().with_debug_settings(settings);

    let command = game.command();

    assert!(command.simple);
}

#[test]
fn a_gravity_scale_set_in_one_session_is_not_restored_by_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut first = game().with_debug_settings(settings);
    type_into_console(&first, "round_gravity 30");
    type_into_console(&first, "simple 1");
    let set = first.command();
    let (saved, _) = Prefs::load_from(&path);
    let mut second = game().with_debug_settings(DebugSettings::new(saved, path));

    let restarted = second.command();

    assert_eq!(set.round_gravity, GravityScale::new(30.0).unwrap());
    assert!(restarted.simple, "the saved file was not read");
    assert_eq!(restarted.round_gravity, GravityScale::new(1.0).unwrap());
}

#[test]
fn the_simple_command_saves_the_setting_and_bare_simple_prints_the_new_state() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);
    let saved = |path: &std::path::Path| {
        let (saved, _) = Prefs::load_from(path);
        saved.debug_value("simple").map(str::to_owned)
    };

    type_into_console(&game, "simple");
    let toggled_on = game.command().simple;
    let on = saved(&path);
    type_into_console(&game, "simple 0");
    let set_off = game.command().simple;
    let off = saved(&path);

    assert!(toggled_on);
    assert_eq!(on.as_deref(), Some("1"));
    assert!(!set_off);
    assert_eq!(off.as_deref(), Some("0"));
    let lines = console_lines(&game);
    assert!(lines.contains(&"Simple: on".to_owned()), "{lines:?}");
}

#[test]
fn the_gravity_scale_starts_at_1_and_both_levels_survive_a_restart() {
    let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let at_launch = game.command();
    type_into_console(&game, "round_gravity 30");
    type_into_console(&game, "simple 1");
    let set = game.command();
    game.mode.sim_mut().kill_player();
    assert!(game.sim().player_body().is_dead());

    let restart = SearchlightCommand {
        restart: true,
        ..game.command().sim
    };
    tick_with(&mut game, &mut clock, &restart);
    let after = game.command();

    assert!(!at_launch.simple);
    assert_eq!(at_launch.round_gravity, GravityScale::new(1.0).unwrap());
    assert!(set.simple);
    assert_eq!(set.round_gravity, GravityScale::new(30.0).unwrap());
    assert!(!game.sim().player_body().is_dead());
    assert!(after.simple);
    assert_eq!(after.round_gravity, GravityScale::new(30.0).unwrap());
}

#[test]
fn tgm_saves_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);

    tgm_tick(&mut game, "tgm 1");
    let on = saved_god_mode(&path);
    tgm_tick(&mut game, "tgm");
    let off = saved_god_mode(&path);

    assert_eq!(on.as_deref(), Some("1"));
    assert_eq!(off.as_deref(), Some("0"));
}

#[test]
fn a_tgm_that_changes_nothing_does_not_save() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);

    tgm_tick(&mut game, "tgm 0");
    tgm_tick(&mut game, "tgm 2");

    assert!(!path.exists());
}

const FRAME: Duration = Duration::from_micros(16_667);

/// A menu game whose look is set up so mouse motion would turn the view.
fn turning_menu_game() -> SearchlightGame {
    let mut game = menu_game();
    game.input_mut()
        .set_look(moho_input::action_map::LookSettings {
            look_per_count: 0.002,
            smoothing: false,
            invert_y: false,
            acceleration: 0.0,
        });
    game
}

/// Where row `row` of the top menu screen is drawn, in physical pixels; the test window is
/// 1280 by 720 at scale 1.
fn row_point(game: &SearchlightGame, row: usize) -> [f64; 2] {
    let rows = labels(game).len();
    assert!(row < rows, "no menu row {row} among {rows}");
    [640.0, 360.0 + (row as f64 - (rows - 1) as f64 / 2.0) * 56.0]
}

/// The position of the row labelled `wanted` on the top menu screen.
fn row_of(game: &SearchlightGame, wanted: &str) -> usize {
    labels(game)
        .iter()
        .position(|label| label == wanted)
        .unwrap_or_else(|| panic!("the screen lists no {wanted} row"))
}

fn move_cursor(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
    game.event(
        ctx,
        Event::Window(WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(at[0], at[1]),
        }),
    );
}

fn click_at(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
    let left = Input::Mouse(MouseButton::Left);
    move_cursor(game, ctx, at);
    game.route_input(ctx, left, true, false);
    game.route_input(ctx, left, false, false);
}

/// Runs `frames` frames of the headless loop and returns the enemy's pose afterwards.
fn run_frames(
    game: &mut SearchlightGame,
    headless: &mut HeadlessLoop<SearchlightGame>,
    frames: u32,
) -> Option<CharacterState> {
    for _ in 0..frames {
        headless.advance(game, FRAME);
    }
    game.sim().enemy_state(0)
}

#[test]
fn a_game_with_a_main_menu_asks_the_loop_to_pause_and_runs_no_ticks() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    let (enemy, player, next_tick) = (
        game.sim().enemy_state(0),
        game.sim().player(),
        headless.next_tick(),
    );

    game.event(&mut ctx, motion());
    let after = run_frames(&mut game, &mut headless, 120);

    assert_eq!(game.screen, Screen::MainMenu);
    assert_eq!(ctx.requested_paused(), Some(true));
    assert!(headless.paused());
    assert_eq!(headless.next_tick(), next_tick);
    assert_eq!(after, enemy);
    assert_eq!(game.sim().player(), player);
    assert!(!game.stage.cursor_captured);
}

#[test]
fn a_game_built_with_new_still_starts_in_play() {
    let mut game = game_with_a_moving_enemy();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    let enemy = game.sim().enemy_state(0);

    game.event(&mut ctx, motion());
    let after = run_frames(&mut game, &mut headless, 30);

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(ctx.requested_paused(), Some(false));
    assert!(!headless.paused());
    assert_ne!(after, enemy);
}

#[test]
fn play_starts_the_arena_and_captures_the_cursor() {
    let mut game = launched_on_the_default_level(menu_game());
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    let enemy = game.sim().enemy_state(0);

    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    pick_the_default_level(&mut game, &mut ctx);
    game.event(&mut ctx, motion());
    let after = run_frames(&mut game, &mut headless, 30);

    assert_eq!(game.screen, Screen::Playing);
    assert!(game.stage.cursor_captured);
    assert_eq!(ctx.requested_paused(), Some(false));
    assert!(!headless.paused());
    assert_ne!(after, enemy, "the arena runs once Play is chosen");
    assert!(!ctx.exit_requested());
}

#[test]
fn play_from_the_menu_is_a_fresh_first_wave() {
    let mut game = launched_on_the_default_level(menu_game());
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    let standing = game.sim().enemy_state(0);
    let on_the_menu = run_frames(&mut game, &mut headless, 60);

    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    pick_the_default_level(&mut game, &mut ctx);
    game.event(&mut ctx, motion());

    assert_eq!(on_the_menu, standing, "no tick ran before Play");
    assert_eq!(game.screen, Screen::Playing);
    assert!(game.stage.cursor_captured);
    assert_eq!(
        game.sim().enemy_state(0),
        standing,
        "Play ticks nothing itself"
    );
    assert_eq!((game.mode.wave(), game.mode.score()), (1, 0));
    assert!(!game.sim().player_body().is_dead());
    assert_eq!(
        game.sim().player_body().health(),
        game.sim().player_max_health()
    );
    assert_eq!(game.sim().enemies_alive(), 1);
}

#[test]
fn quit_on_the_main_menu_requests_exit() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    press_down_to(&mut game, &mut ctx, MenuAction::Quit);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    assert_eq!(focused(&game), Some(MenuAction::Quit));
    assert!(ctx.exit_requested());
    assert_eq!(game.screen, Screen::MainMenu);
}

#[test]
fn the_arrow_keys_and_enter_choose_play() {
    let mut full_turn = vec![Key::ArrowDown; labels(&menu_game()).len()];
    full_turn.push(Key::Enter);
    let sequences: [Vec<Key>; 3] = [
        vec![Key::Enter],
        vec![Key::ArrowDown, Key::ArrowUp, Key::Enter],
        full_turn,
    ];

    for keys in sequences {
        let mut game = launched_on_the_default_level(menu_game());
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        press_keys(&mut game, &mut ctx, &keys);
        pick_the_default_level(&mut game, &mut ctx);

        assert_eq!(game.screen, Screen::Playing, "{keys:?}");
        assert!(game.stage.cursor_captured, "{keys:?}");
        assert!(!ctx.exit_requested(), "{keys:?}");
    }
}

#[test]
fn a_click_on_play_starts_the_arena() {
    let mut game = launched_on_the_default_level(menu_game());
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    press_keys(&mut game, &mut ctx, &[Key::ArrowUp]);
    assert_eq!(focused(&game), Some(MenuAction::Quit));

    click_at(&mut game, &mut ctx, [0.0, 0.0]);
    let after_a_miss = (game.screen, ctx.exit_requested());
    let play = row_point(&game, 0);
    click_at(&mut game, &mut ctx, play);
    pick_the_default_level(&mut game, &mut ctx);
    let command = game.command();

    assert_eq!(after_a_miss, (Screen::MainMenu, false));
    assert_eq!(game.screen, Screen::Playing);
    assert!(game.stage.cursor_captured);
    assert!(!ctx.exit_requested());
    assert!(!command.fire, "the click that chose Play did not fire");
}

#[test]
fn a_click_acts_on_the_item_the_cursor_last_moved_over() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let quit = row_point(&game, row_of(&game, "Quit"));

    click_at(&mut game, &mut ctx, quit);

    assert!(ctx.exit_requested());
    assert_eq!(game.screen, Screen::MainMenu);
}

#[test]
fn movement_look_and_fire_do_not_reach_the_sim_at_the_main_menu() {
    let mut game = turning_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));

    move_cursor(&mut game, &mut ctx, [0.0, 0.0]);
    for input in [
        Input::Key(Key::W),
        Input::Key(Key::Space),
        Input::Key(Key::R),
        Input::Mouse(MouseButton::Left),
    ] {
        game.route_input(&mut ctx, input, true, false);
    }
    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion {
            delta: (40.0, 30.0),
        }),
    );
    let command = game.command();

    assert_eq!(game.screen, Screen::MainMenu);
    assert_eq!(command.movement.forward, 0.0);
    assert!(!command.movement.jump);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
    assert!(!command.fire);
    assert!(!command.reload);
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
    assert!(!ctx.exit_requested());
}

#[test]
fn the_action_map_sees_no_input_while_the_main_menu_shows() {
    use moho_input::Action;
    use winit::event::DeviceId;

    let mut game = turning_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));

    for input in [
        Input::Key(Key::W),
        Input::Key(Key::Space),
        Input::Key(Key::R),
        Input::Mouse(MouseButton::Left),
    ] {
        game.route_input(&mut ctx, input, true, false);
    }
    game.event(
        &mut ctx,
        Event::Window(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(12.0, 34.0),
        }),
    );
    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion {
            delta: (40.0, 30.0),
        }),
    );
    game.input.sample_frame(Duration::from_millis(16));
    let frame = game.input.end_tick();

    assert_eq!(game.screen, Screen::MainMenu);
    for &action in SearchlightAction::ALL {
        assert!(!frame.held(action), "{action:?} held");
        assert!(!frame.pressed(action), "{action:?} pressed");
        assert!(!frame.released(action), "{action:?} released");
    }
    assert_eq!(frame.look(), (0.0, 0.0));
    assert_eq!(frame.pointer(), None);
    assert_eq!(frame.press_pointer(), None);
}

#[test]
fn escape_at_the_main_menu_does_nothing() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    game.route_input(&mut ctx, Input::Key(Key::Escape), false, false);

    assert_eq!(routing, Routing::Menu);
    assert!(!ctx.exit_requested());
    assert_eq!(game.screen, Screen::MainMenu);
    assert_eq!(focused(&game), Some(MenuAction::Play));
    assert!(!game.stage.cursor_captured);
}

#[test]
fn settings_on_the_main_menu_changes_nothing() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let (player, enemy, wave, score) = (
        game.sim().player(),
        game.sim().enemy_state(0),
        game.mode.wave(),
        game.mode.score(),
    );

    press_down_to(&mut game, &mut ctx, MenuAction::Settings);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let settings_title = title(&game);
    // Back is the last of the categories' seven rows, which all fit at 720 points.
    press_keys(&mut game, &mut ctx, &[Key::ArrowUp]);
    let back = [640.0, 528.0];
    click_at(&mut game, &mut ctx, back);
    game.event(&mut ctx, motion());

    assert_eq!(settings_title.as_deref(), Some("Settings"));
    assert_eq!(title(&game), None, "Back shows the main menu again");
    assert_eq!(focused(&game), Some(MenuAction::Settings));
    assert_eq!(game.screen, Screen::MainMenu);
    assert!(!ctx.exit_requested());
    assert!(!game.stage.cursor_captured);
    assert_eq!(ctx.requested_paused(), Some(true));
    assert_eq!(game.sim().player(), player);
    assert_eq!(game.sim().enemy_state(0), enemy);
    assert_eq!((game.mode.wave(), game.mode.score()), (wave, score));
}

#[test]
fn a_repeated_enter_on_the_main_menu_chooses_nothing() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    press_keys(&mut game, &mut ctx, &[Key::ArrowUp]);
    assert_eq!(focused(&game), Some(MenuAction::Quit));

    game.route_input(&mut ctx, Input::Key(Key::Enter), true, true);

    assert!(!ctx.exit_requested());
    assert_eq!(game.screen, Screen::MainMenu);
}

#[test]
fn a_repeated_left_button_press_over_an_item_chooses_nothing() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let quit = row_point(&game, row_of(&game, "Quit"));
    move_cursor(&mut game, &mut ctx, quit);

    game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), true, true);

    assert!(!ctx.exit_requested());
    assert_eq!(game.screen, Screen::MainMenu);
    assert!(!game.stage.cursor_captured);
}

#[test]
fn a_repeated_arrow_key_still_moves_the_selection() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, Input::Key(Key::ArrowDown), true, true);

    assert_eq!(focused(&game), Some(MenuAction::Continue));
}

#[test]
fn moving_the_cursor_during_play_opens_and_selects_no_menu_item() {
    let mut game = game_with_a_moving_enemy();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    move_cursor(&mut game, &mut ctx, [640.0, 360.0 + 56.0]);

    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.stage.shell().menu_mut().is_open());
}

#[test]
fn moving_the_cursor_over_a_menu_item_selects_it() {
    let mut game = menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let quit = row_point(&game, row_of(&game, "Quit"));

    move_cursor(&mut game, &mut ctx, quit);

    assert_eq!(focused(&game), Some(MenuAction::Quit));
}

#[test]
fn a_key_held_into_play_does_not_stick_after_play() {
    let mut game = launched_on_the_default_level(turning_menu_game());
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
    game.input.key(Key::W, true);
    game.input.mouse_button(MouseButton::Left, true);
    game.input.mouse_motion(400.0, 300.0);

    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    pick_the_default_level(&mut game, &mut ctx);
    let command = game.command();
    game.route_input(&mut ctx, Input::Key(Key::W), false, false);
    let after_release = game.command();

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(command.movement.forward, 0.0);
    assert!(!command.fire);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
    assert_eq!(after_release.movement.forward, 0.0);
}

fn playing_game() -> SearchlightGame {
    let mut game = game_with_a_moving_enemy();
    game.input_mut()
        .set_look(moho_input::action_map::LookSettings {
            look_per_count: 0.002,
            smoothing: false,
            invert_y: false,
            acceleration: 0.0,
        });
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
    game.stage.capture_cursor();
    game
}

fn pause(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    press_keys(game, ctx, &[Key::Escape]);
    assert_eq!(game.screen, Screen::Paused, "Escape did not pause");
}

/// Everything a pause must leave as it found it.
fn world_of(game: &SearchlightGame) -> (CharacterState, Option<CharacterState>, u32, u32, u32) {
    (
        game.sim().player(),
        game.sim().enemy_state(0),
        game.mode.wave(),
        game.mode.score(),
        game.sim().rifle().magazine().unwrap().rounds(),
    )
}

#[test]
fn resuming_by_the_menu_item_or_escape_restores_play_and_recaptures_the_cursor() {
    let ways: [&[Key]; 2] = [&[Key::Enter], &[Key::Escape]];

    for way in ways {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert!(!game.stage.cursor_captured, "{way:?}");

        press_keys(&mut game, &mut ctx, way);
        game.event(&mut ctx, motion());

        assert_eq!(game.screen, Screen::Playing, "{way:?}");
        assert!(game.stage.cursor_captured, "{way:?}");
        assert_eq!(ctx.requested_paused(), Some(false), "{way:?}");
        assert!(!ctx.exit_requested(), "{way:?}");
    }
}

#[test]
fn the_world_is_unchanged_across_a_pause_and_resume() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 10);
    let before = world_of(&game);
    let health = game.sim().player_body().health();

    pause(&mut game, &mut ctx);
    headless.advance(&mut game, Duration::ZERO);
    game.event(&mut ctx, motion());
    run_frames(&mut game, &mut headless, 10);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(world_of(&game), before);
    assert_eq!(game.sim().player_body().health(), health);
}

#[test]
fn thirty_seconds_while_paused_run_no_tick() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 1);
    pause(&mut game, &mut ctx);
    headless.advance(&mut game, Duration::ZERO);
    let (world, next_tick) = (world_of(&game), headless.next_tick());

    for _ in 0..1800 {
        headless.advance(&mut game, Duration::from_secs(1) / 60);
    }

    assert!(headless.paused());
    assert_eq!(headless.next_tick(), next_tick);
    assert_eq!(world_of(&game), world);
}

#[test]
fn movement_look_and_fire_while_paused_change_nothing() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    pause(&mut game, &mut ctx);

    move_cursor(&mut game, &mut ctx, [0.0, 0.0]);
    for input in [
        Input::Key(Key::W),
        Input::Key(Key::Space),
        Input::Key(Key::R),
        Input::Mouse(MouseButton::Left),
    ] {
        game.route_input(&mut ctx, input, true, false);
    }
    mouse(&mut game, 40.0, 30.0);
    let frame = game.input_mut().end_tick();
    let command = game.command();

    assert_eq!(game.screen, Screen::Paused);
    for action in [
        SearchlightAction::MoveForward,
        SearchlightAction::Jump,
        SearchlightAction::Reload,
        SearchlightAction::Fire,
    ] {
        assert!(!frame.held(action), "{action:?} held while paused");
        assert!(!frame.pressed(action), "{action:?} pressed while paused");
    }
    assert_eq!(command.movement.forward, 0.0);
    assert!(!command.movement.jump);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
    assert!(!command.fire);
    assert!(!command.reload);
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
    assert!(!ctx.exit_requested());
}

#[test]
fn a_key_held_at_the_pause_does_not_move_the_player_after_resume() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), true, false);
    assert_eq!(game.command().movement.forward, 1.0);

    pause(&mut game, &mut ctx);
    game.route_input(&mut ctx, Input::Key(Key::W), false, false);
    game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), false, false);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let resumed = game.command();
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    let pressed_again = game.command();

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(resumed.movement.forward, 0.0);
    assert!(!resumed.fire);
    assert_eq!(pressed_again.movement.forward, 1.0);
}

#[test]
fn a_key_still_held_at_the_resume_does_not_stick() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);

    pause(&mut game, &mut ctx);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let resumed = game.command();
    game.route_input(&mut ctx, Input::Key(Key::W), false, false);
    let after_release = game.command();

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(resumed.movement.forward, 0.0);
    assert_eq!(after_release.movement.forward, 0.0);
}

#[test]
fn mouse_motion_while_paused_does_not_turn_the_resumed_view() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    pause(&mut game, &mut ctx);

    mouse(&mut game, 400.0, 300.0);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let command = game.command();

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
}

#[test]
fn quit_on_the_pause_menu_requests_exit() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    pause(&mut game, &mut ctx);
    assert!(!ctx.exit_requested());

    press_down_to(&mut game, &mut ctx, MenuAction::Quit);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    assert_eq!(focused(&game), Some(MenuAction::Quit));
    assert!(ctx.exit_requested());
    assert_eq!(game.screen, Screen::Paused);
}

#[test]
fn settings_on_the_pause_menu_changes_nothing_and_stays_paused() {
    let mut game = playing_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    pause(&mut game, &mut ctx);
    let world = world_of(&game);

    press_down_to(&mut game, &mut ctx, MenuAction::Settings);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    game.event(&mut ctx, motion());

    assert_eq!(title(&game).as_deref(), Some("Settings"));
    assert_eq!(game.screen, Screen::Paused);
    assert!(!ctx.exit_requested());
    assert!(!game.stage.cursor_captured);
    assert_eq!(ctx.requested_paused(), Some(true));
    assert_eq!(world_of(&game), world);
}

#[test]
fn escape_while_dead_pauses_and_restart_works_only_after_resume() {
    let (mut game, clock) = game_with_a_player_dead_away_from_the_spawn();
    let mut ctx = EventContext::new(&clock, None, None);

    pause(&mut game, &mut ctx);
    let enter = Input::Key(Key::Enter);
    game.route_input(&mut ctx, enter, true, false);
    game.route_input(&mut ctx, enter, false, false);
    let after_resume = game.command();
    game.route_input(&mut ctx, Input::Key(Key::F8), true, false);
    let restart = game.command();

    assert_eq!(game.screen, Screen::Playing);
    assert!(
        !after_resume.restart,
        "the Enter that resumed also restarted"
    );
    assert!(restart.restart, "F8 restarts once playing again");
    assert!(!ctx.exit_requested());
}

/// A game on the flat arena at `percent` head bob, standing at the origin facing +Z.
fn bobbing_game(percent: i32) -> SearchlightGame {
    let mut game = game();
    game.head_bob = head_bob_level(percent);
    game
}

/// Lets the player fall onto the floor and stand still.
fn settle(game: &mut SearchlightGame, clock: &mut GameClock) {
    for _ in 0..90 {
        tick_with(game, clock, &SearchlightCommand::default());
    }
    assert!(game.sim().player().grounded, "{:?}", game.sim().player());
}

fn eye_of(view: Mat4) -> Vec3 {
    view.inverse().w_axis.truncate()
}

/// Draws a frame at `ALPHA` and returns how far its eye is from the unbobbed eye: the sim's
/// player blended between the last two ticks, with no lean on these games.
fn bob_of(game: &mut SearchlightGame, renderer: &mut SettingsRenderer) -> f32 {
    let drawn = eye_of(draw_frame(game, renderer));
    let unbobbed = eye_of(expected_view(game));
    drawn.distance(unbobbed)
}

fn horizontal_speed(player: &CharacterState) -> f32 {
    Vec3::new(player.velocity.x, 0.0, player.velocity.z).length()
}

#[test]
fn walking_at_full_head_bob_moves_the_drawn_eye_over_a_step_cycle() {
    let mut game = bobbing_game(100);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);

    let mut most = 0.0_f32;
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &walk_command());
        most = most.max(bob_of(&mut game, &mut renderer));
    }

    let player = game.sim().player();
    assert!(
        player.grounded && horizontal_speed(&player) > 3.0,
        "the player is walking: {player:?}"
    );
    assert!(most > 0.01, "the eye never left the unbobbed eye: {most} m");
    assert!(most < 0.1, "the bob is {most} m, far from a footstep");
}

#[test]
fn a_dead_player_draws_the_unbobbed_eye_even_after_walking_when_killed() {
    let mut game = bobbing_game(100);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);
    for _ in 0..40 {
        tick_with(&mut game, &mut clock, &walk_command());
    }
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &walk_command());
    assert!(game.sim().player_body().is_dead());

    let mut most = 0.0_f32;
    for _ in 0..60 {
        tick_with(&mut game, &mut clock, &walk_command());
        most = most.max(bob_of(&mut game, &mut renderer));
    }

    assert!(most < 1e-4, "the dead view bobbed {most} m");
}

#[test]
fn a_jumping_player_draws_the_unbobbed_eye_while_airborne() {
    let mut game = bobbing_game(100);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);
    for _ in 0..40 {
        tick_with(&mut game, &mut clock, &walk_command());
    }
    let jump = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            jump: true,
            ..walk_command().movement
        },
        ..SearchlightCommand::default()
    };

    let (mut judged, mut most, mut slowest) = (0, 0.0_f32, f32::MAX);
    let mut airborne_before = false;
    for tick in 0..120 {
        let command = if tick == 0 { jump } else { walk_command() };
        tick_with(&mut game, &mut clock, &command);
        let player = game.sim().player();
        let airborne = !player.grounded;
        let bob = bob_of(&mut game, &mut renderer);
        // The first airborne frame still blends from the last footstep, and the landing
        // frame blends toward the next; only frames between two airborne ticks are pure.
        if airborne && airborne_before {
            judged += 1;
            most = most.max(bob);
            slowest = slowest.min(horizontal_speed(&player));
        }
        airborne_before = airborne;
    }

    assert!(judged > 20, "the jump only had {judged} airborne frames");
    assert!(
        slowest > 3.0,
        "the jumper slowed to {slowest} m/s in the air"
    );
    assert!(most < 1e-4, "the airborne eye bobbed {most} m");
}

fn focus_head_bob_slider(game: &SearchlightGame) {
    focus_row(
        game,
        "Head bob",
        |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == HeadBobLevel::KEY),
    );
}

/// The value the Head bob slider on the top screen starts from, `None` without that row.
fn head_bob_on_the_settings_screen(game: &SearchlightGame) -> Option<i32> {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen.items.iter().find_map(|item| match item {
        MenuItem::GameSlider(slider) if slider.key == HeadBobLevel::KEY => Some(slider.value),
        _ => None,
    })
}

/// A game started fresh on its main menu from the prefs file at `path`.
fn relaunched(path: &Path) -> SearchlightGame {
    let (prefs, warnings) = Prefs::load_from(path);
    assert_eq!(warnings, vec![]);
    quiet_menu_game().with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
}

#[test]
fn head_bob_slider_at_zero_applied_keeps_the_walking_view_still() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Game");
    focus_head_bob_slider(&game);
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 10]);
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    game.enter_play();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);

    let mut most = 0.0_f32;
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &walk_command());
        most = most.max(bob_of(&mut game, &mut renderer));
    }

    assert_eq!(game.head_bob, head_bob_level(0));
    assert!(horizontal_speed(&game.sim().player()) > 3.0, "walking");
    assert!(most < 1e-4, "the view bobbed {most} m at 0 %");
}

#[test]
fn a_load_time_set_on_the_page_reaches_the_next_command() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Game");
    focus_row(
        &game,
        "Load time per round",
        |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == crate::load_time::LoadTime::KEY),
    );

    // The slider starts at 750 ms and steps by 50, so 15 steps right reach 1500 ms.
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight; 15]);
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    game.enter_play();
    let command = game.command();

    // 1500 ms at 60 ticks a second.
    assert_eq!(command.load_ticks, Some(90));
}

#[test]
fn a_saved_load_time_is_on_the_first_command_without_opening_the_settings_page() {
    let dir = tempfile::tempdir().unwrap();
    let (mut settings, path) = settings_in(&dir);
    settings
        .set_load_time(crate::load_time::LoadTime::clamped(500))
        .unwrap();
    let mut game = relaunched(&path);
    game.enter_play();

    let command = game.command();

    // 500 ms at 60 ticks a second.
    assert_eq!(command.load_ticks, Some(30));
}

/// A game with a dummy 20 m down the +Z range, at `percent` head bob.
fn range_game(percent: i32) -> SearchlightGame {
    let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
    arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 20.0)];
    let mode = ArenaMode::without_waves(
        Arc::new(arena),
        test_config(rifle_from(mag(30, 30)), vec![]),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    game.head_bob = head_bob_level(percent);
    game
}

/// Every hit of a walk toward the dummy that fires every sixth tick, with the tick it
/// landed on, and the most the drawn eye left the unbobbed eye.
fn walk_and_fire(percent: i32) -> (Vec<(usize, Feedback)>, f32) {
    let mut game = range_game(percent);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);
    game.mode.drain_feedback();

    let mut hits = Vec::new();
    let mut most = 0.0_f32;
    for tick in 0..90 {
        let command = SearchlightCommand {
            fire: tick % 6 == 0,
            simple: true,
            ..walk_command()
        };
        tick_with(&mut game, &mut clock, &command);
        hits.extend(
            game.mode
                .drain_feedback()
                .into_iter()
                .filter(|feedback| matches!(feedback, Feedback::Hit { .. }))
                .map(|feedback| (tick, feedback)),
        );
        most = most.max(bob_of(&mut game, &mut renderer));
    }
    (hits, most)
}

#[test]
fn shots_and_hits_match_at_zero_and_full_head_bob() {
    let (still_hits, still_bob) = walk_and_fire(0);
    let (bobbing_hits, bobbing_bob) = walk_and_fire(100);

    assert!(!bobbing_hits.is_empty(), "no shot ever hit the dummy");
    assert_eq!(still_hits, bobbing_hits);
    assert!(still_bob < 1e-4, "the view bobbed {still_bob} m at 0 %");
    assert!(bobbing_bob > 0.01, "the view never bobbed at 100 %");
}

#[test]
fn bob_moves_only_the_drawn_eye_never_the_view_direction() {
    let mut game = turning_game(false);
    game.head_bob = head_bob_level(100);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);

    let (mut turned, mut off_course, mut bobbed) = (0.0_f32, 0.0_f32, 0.0_f32);
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &walk_command());
        mouse(&mut game, 5.0, 2.0);
        let drawn = draw_frame(&mut game, &mut renderer);
        let unbobbed = expected_view(&game);
        turned = turned.max(forward_of(drawn).distance(Vec3::Z));
        off_course = off_course.max(forward_of(drawn).distance(forward_of(unbobbed)));
        bobbed = bobbed.max(eye_of(drawn).distance(eye_of(unbobbed)));
    }

    assert!(turned > 0.01, "the view never turned");
    assert!(bobbed > 0.01, "the eye never bobbed");
    assert!(off_course < 1e-4, "the bob turned the view by {off_course}");
}

#[test]
fn head_bob_set_from_the_console_loads_after_a_relaunch_and_shows_in_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    type_into_console(&game, "head_bob 25");
    game.command();

    let mut relaunched = relaunched(&path);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut relaunched, &mut ctx);
    choose_page(&mut relaunched, &mut ctx, "Game");

    assert_eq!(relaunched.head_bob, head_bob_level(25));
    assert_eq!(head_bob_on_the_settings_screen(&relaunched), Some(25));
}

#[test]
fn head_bob_applied_from_settings_loads_after_a_relaunch_and_shows_in_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Game");
    focus_head_bob_slider(&game);
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 5]);
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    let mut relaunched = relaunched(&path);
    open_settings(&mut relaunched, &mut ctx);
    choose_page(&mut relaunched, &mut ctx, "Game");

    assert_eq!(game.head_bob, head_bob_level(25));
    assert_eq!(relaunched.head_bob, head_bob_level(25));
    assert_eq!(head_bob_on_the_settings_screen(&relaunched), Some(25));
}

#[test]
fn back_after_moving_the_head_bob_slider_keeps_the_saved_value_and_reopens_at_it() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Game");
    focus_head_bob_slider(&game);
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 10]);

    focus_back(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    focus_back(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let after_back = (title(&game), game.head_bob);
    let saved_by_back = path.exists();
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    choose_page(&mut game, &mut ctx, "Game");
    let reopened = head_bob_on_the_settings_screen(&game);

    assert_eq!(after_back, (None, head_bob_level(50)));
    assert!(!saved_by_back, "Back saved the discarded change");
    assert_eq!(reopened, Some(50));
}

#[test]
fn a_head_bob_set_from_the_console_shows_on_the_slider() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    type_into_console(&game, "head_bob 30");
    game.command();
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Game");

    assert_eq!(game.head_bob, head_bob_level(30));
    assert_eq!(head_bob_on_the_settings_screen(&game), Some(30));
}

#[test]
fn a_refused_head_bob_keeps_the_previous_value() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);
    type_into_console(&game, "head_bob 25");
    game.command();

    for line in ["head_bob 150", "head_bob 23", "head_bob x", "head_bob 5 10"] {
        type_into_console(&game, line);
        game.command();

        let lines = console_lines(&game);
        assert_eq!(
            lines.last().map(String::as_str),
            Some("Usage: head_bob [percent] (0 to 100, steps of 5)"),
            "{line}"
        );
        assert_eq!(game.head_bob, head_bob_level(25), "{line}");
    }

    let (saved, _) = Prefs::load_from(&path);
    assert_eq!(saved.game_value("head_bob"), Some("25"));
}

#[test]
fn bare_head_bob_prints_the_current_percent() {
    let mut game = game();

    type_into_console(&game, "head_bob");
    game.command();
    type_into_console(&game, "head_bob 25");
    game.command();
    type_into_console(&game, "head_bob");
    game.command();

    let lines = console_lines(&game);
    assert_eq!(
        lines[lines.len() - 6..],
        [
            "> head_bob",
            "Head bob: 50 %",
            "> head_bob 25",
            "Head bob: 25 %",
            "> head_bob",
            "Head bob: 25 %"
        ]
    );
}

#[test]
fn game_settings_applied_without_head_bob_leaves_it_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    type_into_console(&game, "head_bob 25");
    game.command();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.stage
        .shell()
        .menu_mut()
        .push(moho_ui_shell::MenuScreen {
            title: Some("Other".to_owned()),
            items: vec![
                MenuItem::GameSlider(moho_ui_shell::GameSlider {
                    key: "sway".to_owned(),
                    label: "Sway".to_owned(),
                    min: 0,
                    max: 100,
                    step: 5,
                    unit: "%".to_owned(),
                    value: 20,
                }),
                MenuItem::Apply,
            ],
            back: None,
            settings: None,
            bar: Vec::new(),
        });

    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    assert_eq!(game.head_bob, head_bob_level(25));
    let (saved, _) = Prefs::load_from(&path);
    assert_eq!(saved.game_value("head_bob"), Some("25"));
}

fn focus_game_slider(game: &SearchlightGame, key: &str) {
    focus_row(
        game,
        key,
        |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == key),
    );
}

#[test]
fn settings_opens_on_the_six_categories_in_order() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    open_settings(&mut game, &mut ctx);

    assert_eq!(
        labels(&game),
        [
            "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
        ]
    );
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("Settings is open");
    assert_eq!(screen.items.len(), 7, "no setting row is shown yet");
    assert_eq!(screen.settings, None);
}

#[test]
fn back_from_a_page_without_apply_leaves_the_saved_value() {
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = settings_in(&dir);
    let mut prefs = Prefs::default();
    *prefs.music_volume_mut() = 4.0;
    let mut game = game_with_prefs(prefs, &path);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Audio");
    focus_engine_row(&game, moho_ui_shell::EngineSetting::MusicVolume);
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::ArrowRight]);

    focus_back(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let after_back = title(&game);
    choose_page(&mut game, &mut ctx, "Audio");

    assert_eq!(after_back.as_deref(), Some("Settings"));
    assert_eq!(staged_settings(&game).music_volume, 4.0);
    let saved = game.debug_settings.as_ref().unwrap().prefs();
    assert_eq!(saved.music_volume(), 4.0);
    assert!(!path.exists(), "nothing was applied, so nothing was saved");
}

#[test]
fn escape_on_a_page_returns_to_the_categories() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Audio");

    press_keys(&mut game, &mut ctx, &[Key::Escape]);

    assert_eq!(title(&game).as_deref(), Some("Settings"));
    assert_eq!(
        labels(&game),
        [
            "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
        ]
    );
}

#[test]
fn applied_field_of_view_sets_the_projection_and_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = settings_in(&dir);
    let mut game = game_with_prefs(Prefs::default(), &path);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let before = drawn_fov_degrees(&mut game);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Display");
    focus_game_slider(&game, "fov");

    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 15]);
    let unapplied = drawn_fov_degrees(&mut game);
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    assert!(
        (before - 75.0).abs() < 1e-3,
        "starts at 75 degrees: {before}"
    );
    assert!((unapplied - 75.0).abs() < 1e-3, "unapplied: {unapplied}");
    let applied = drawn_fov_degrees(&mut game);
    assert!((applied - 60.0).abs() < 1e-3, "applied: {applied}");
    let (reloaded, _) = Prefs::load_from(&path);
    assert_eq!(reloaded.game_value("fov"), Some("60"));
    let mut relaunched = relaunched(&path);
    let after_relaunch = drawn_fov_degrees(&mut relaunched);
    assert!(
        (after_relaunch - 60.0).abs() < 1e-3,
        "after a relaunch: {after_relaunch}"
    );
}

#[test]
fn applying_display_keeps_the_crosshair_opacity_and_head_bob() {
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = settings_in(&dir);
    let mut prefs = Prefs::default();
    prefs.set_game_value("crosshair_opacity", "40").unwrap();
    prefs.set_game_value("head_bob", "25").unwrap();
    let mut game = game_with_prefs(prefs, &path);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Display");
    focus_game_slider(&game, "fov");
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 5]);

    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    let (reloaded, _) = Prefs::load_from(&path);
    assert_eq!(reloaded.game_value("fov"), Some("70"));
    assert_eq!(reloaded.game_value("crosshair_opacity"), Some("40"));
    assert_eq!(reloaded.game_value("head_bob"), Some("25"));
    assert_eq!(game.head_bob, head_bob_level(25));
}

#[test]
fn applying_game_saves_the_crosshair_opacity_and_keeps_the_field_of_view() {
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = settings_in(&dir);
    let mut prefs = Prefs::default();
    prefs.set_game_value("fov", "60").unwrap();
    prefs.set_game_value("head_bob", "25").unwrap();
    let mut game = game_with_prefs(prefs, &path);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Game");
    focus_game_slider(&game, "crosshair_opacity");
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 3]);

    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    let (reloaded, _) = Prefs::load_from(&path);
    assert_eq!(reloaded.game_value("crosshair_opacity"), Some("70"));
    assert_eq!(reloaded.game_value("fov"), Some("60"));
    assert_eq!(reloaded.game_value("head_bob"), Some("25"));
    assert_eq!(game.head_bob, head_bob_level(25));
    let drawn = drawn_fov_degrees(&mut game);
    assert!((drawn - 60.0).abs() < 1e-3, "the view stays at 60: {drawn}");
}

#[test]
fn applying_the_game_page_after_display_keeps_the_applied_field_of_view() {
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = settings_in(&dir);
    let mut prefs = Prefs::default();
    prefs.set_game_value("crosshair_opacity", "40").unwrap();
    prefs.set_game_value("head_bob", "25").unwrap();
    let mut game = game_with_prefs(prefs, &path);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_settings(&mut game, &mut ctx);
    choose_page(&mut game, &mut ctx, "Display");
    focus_game_slider(&game, "fov");
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 5]);
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let after_display = Prefs::load_from(&path).0;

    focus_back(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    choose_page(&mut game, &mut ctx, "Game");
    focus_game_slider(&game, "crosshair_opacity");
    press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 2]);
    focus_game_slider(&game, "head_bob");
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight; 2]);
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let after_game = Prefs::load_from(&path).0;

    let stored = |prefs: &Prefs| {
        ["fov", "crosshair_opacity", "head_bob"].map(|key| prefs.game_value(key).map(str::to_owned))
    };
    assert_eq!(
        stored(&after_display),
        [Some("70"), Some("40"), Some("25")].map(|value| value.map(str::to_owned)),
        "a Display apply writes the other rows as they were"
    );
    assert_eq!(
        stored(&after_game),
        [Some("70"), Some("20"), Some("35")].map(|value| value.map(str::to_owned))
    );
    let drawn = drawn_fov_degrees(&mut game);
    assert!((drawn - 70.0).abs() < 1e-3, "live view: {drawn}");
    assert_eq!(game.head_bob, head_bob_level(35));
}

#[test]
fn respawn_resets_the_bob() {
    let mut game = bobbing_game(100);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = SettingsRenderer::default();
    settle(&mut game, &mut clock);
    let mut most = 0.0_f32;
    for _ in 0..60 {
        tick_with(&mut game, &mut clock, &walk_command());
        most = most.max(bob_of(&mut game, &mut renderer));
    }
    assert!(most > 0.01, "the walk never bobbed before the death");
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &walk_command());
    assert!(game.sim().player_body().is_dead());

    tick_with(&mut game, &mut clock, &restart_command());

    assert!(!game.sim().player_body().is_dead());
    let standing = game.sim().player().eye_position();
    for alpha in [0.0, 0.5] {
        let mut renderer = SettingsRenderer::default();
        let ctx_clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &ctx_clock, Some(&mut renderer), None);
        game.frame(&mut ctx, alpha);
        let eye = eye_of(*renderer.views.last().expect("a frame began"));

        assert!(
            eye.distance(standing) < 1e-3,
            "alpha {alpha}: the eye is {eye:?}, standing is {standing:?}"
        );
    }
}

type ControlRow = ([Option<Binding>; 2], Option<String>);

/// The slots and refusal note the top screen shows on `action`'s row.
fn control_row(game: &SearchlightGame, action: SearchlightAction) -> ControlRow {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen
        .items
        .iter()
        .find_map(|item| match item {
            MenuItem::Control {
                label: shown,
                slots,
                note,
                ..
            } if shown == label(action) => Some((*slots, note.clone())),
            _ => None,
        })
        .expect("the screen lists the action")
}

fn fires(commands: [SearchlightCommand; 2]) -> bool {
    commands.iter().any(|command| command.fire)
}

const KEY_Q: Input = Input::Key(Key::Q);

const MIDDLE_BUTTON: Input = Input::Mouse(MouseButton::Middle);

const LEFT_BUTTON: Input = Input::Mouse(MouseButton::Left);

#[test]
fn an_applied_rebinding_does_the_action_and_the_old_input_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
    capture_input(&mut game, &mut ctx, SearchlightAction::Fire, MIDDLE_BUTTON);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();

    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
    let fire_on_middle = fires(tap(&mut game, &mut ctx, MIDDLE_BUTTON));
    let fire_on_left = fires(tap(&mut game, &mut ctx, LEFT_BUTTON));

    assert!(reload_on_t, "T reloads");
    assert!(!reload_on_r, "R no longer reloads");
    assert!(fire_on_middle, "the middle button fires");
    assert!(!fire_on_left, "the left button no longer fires");
    let (prefs, warnings) = Prefs::load_from(&path);
    let (_toggle_keys, without_fullscreen) = moho_app::split_fullscreen_binding(prefs.bindings());
    let (_console, section) = crate::split_console_binding(&without_fullscreen);
    let (saved, game_warnings) = ActionBindings::<SearchlightAction>::load(&section);
    assert_eq!((warnings, game_warnings), (vec![], vec![]));
    assert_eq!(
        saved.get(SearchlightAction::Reload),
        [Binding::key(Key::T)],
        "Apply saved the rebinding"
    );
    assert_eq!(
        saved.get(SearchlightAction::Fire),
        [Binding::mouse(MouseButton::Middle)]
    );
}

#[test]
fn an_applied_secondary_does_the_action_beside_the_primary() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Enter]);
    game.route_input(&mut ctx, KEY_T, true, false);
    game.route_input(&mut ctx, KEY_T, false, false);
    let staged = control_row(&game, SearchlightAction::Reload);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();

    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));

    assert_eq!(
        staged.0,
        [Some(Binding::key(Key::R)), Some(Binding::key(Key::T))]
    );
    assert!(reload_on_r, "the primary still reloads");
    assert!(reload_on_t, "the secondary reloads");
    let (prefs, _warnings) = Prefs::load_from(&path);
    let (_toggle_keys, without_fullscreen) = moho_app::split_fullscreen_binding(prefs.bindings());
    let (_console, section) = crate::split_console_binding(&without_fullscreen);
    let (saved, _game_warnings) = ActionBindings::<SearchlightAction>::load(&section);
    assert_eq!(
        saved.get(SearchlightAction::Reload),
        [Binding::key(Key::R), Binding::key(Key::T)],
        "Apply saved both"
    );
}

#[test]
fn back_from_controls_keeps_the_old_binding_live_and_shown() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
    let staged = control_row(&game, SearchlightAction::Reload);

    press_item(&mut game, &mut ctx, "Back", is_button("Back"));
    press_item(&mut game, &mut ctx, "Back", is_button("Back"));
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    open_controls_from_settings(&mut game, &mut ctx);
    let reopened = control_row(&game, SearchlightAction::Reload);
    game.enter_play();
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));

    assert_eq!(staged.0, [Some(Binding::key(Key::T)), None]);
    assert_eq!(reopened, ([Some(Binding::key(Key::R)), None], None));
    assert!(reload_on_r, "R still reloads");
    assert!(!reload_on_t, "T never became a binding");
    assert!(!path.exists(), "Back saved the discarded capture");
}

/// Backs out of Controls and Settings to the main menu, then reopens Controls from a fresh
/// draft of what is live.
fn reopen_controls(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    press_item(game, ctx, "Back", is_button("Back"));
    press_item(game, ctx, "Back", is_button("Back"));
    press_keys(game, ctx, &[Key::Enter]);
    open_controls_from_settings(game, ctx);
}

/// The bindings the saved prefs at `path` hold, with defaults for what they leave out.
fn saved_bindings(path: &std::path::Path) -> ActionBindings<SearchlightAction> {
    let (prefs, _warnings) = Prefs::load_from(path);
    let (_toggle_keys, without_fullscreen) = moho_app::split_fullscreen_binding(prefs.bindings());
    let (_console, section) = crate::split_console_binding(&without_fullscreen);
    ActionBindings::<SearchlightAction>::load(&section).0
}

fn default_slots(action: SearchlightAction) -> [Option<Binding>; 2] {
    let held = action.default_bindings();
    [held.first().copied(), held.get(1).copied()]
}

#[test]
fn a_cleared_secondary_stops_working_and_the_primary_still_does() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Enter]);
    game.route_input(&mut ctx, KEY_T, true, false);
    game.route_input(&mut ctx, KEY_T, false, false);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    reopen_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);

    press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Backspace]);
    let cleared = control_row(&game, SearchlightAction::Reload);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

    assert_eq!(cleared, ([Some(Binding::key(Key::R)), None], None));
    assert!(!reload_on_t, "the cleared secondary does nothing");
    assert!(reload_on_r, "the primary still reloads");
    assert_eq!(
        saved_bindings(&path).get(SearchlightAction::Reload),
        [Binding::key(Key::R)],
        "Apply saved the cleared slot"
    );
}

#[test]
fn an_applied_reset_puts_every_action_on_its_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
    capture_input(&mut game, &mut ctx, SearchlightAction::Fire, MIDDLE_BUTTON);
    focus_control(&game, SearchlightAction::Jump);
    press_keys(&mut game, &mut ctx, &[Key::Backspace]);
    press_item(&mut game, &mut ctx, "Apply", is_apply);

    press_item(&mut game, &mut ctx, "Reset", is_button("Reset"));
    let shown: Vec<_> = SearchlightAction::ALL
        .iter()
        .map(|&action| control_row(&game, action).0)
        .collect();
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
    let fire_on_left = fires(tap(&mut game, &mut ctx, LEFT_BUTTON));
    let fire_on_middle = fires(tap(&mut game, &mut ctx, MIDDLE_BUTTON));

    let expected: Vec<_> = SearchlightAction::ALL
        .iter()
        .map(|&action| default_slots(action))
        .collect();
    assert_eq!(shown, expected, "Controls shows every default");
    assert!(reload_on_r, "Reload is back on R");
    assert!(!reload_on_t, "T no longer reloads");
    assert!(fire_on_left, "Fire is back on the left button");
    assert!(!fire_on_middle, "the middle button no longer fires");
    let saved = saved_bindings(&path);
    for &action in SearchlightAction::ALL {
        assert_eq!(
            saved.get(action),
            action.default_bindings(),
            "{action:?} saved on its defaults"
        );
    }
}

#[test]
fn reset_then_back_keeps_the_applied_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
    press_item(&mut game, &mut ctx, "Apply", is_apply);

    press_item(&mut game, &mut ctx, "Reset", is_button("Reset"));
    let after_reset = control_row(&game, SearchlightAction::Reload);
    reopen_controls(&mut game, &mut ctx);
    let reopened = control_row(&game, SearchlightAction::Reload);
    game.enter_play();
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

    assert_eq!(after_reset, ([Some(Binding::key(Key::R)), None], None));
    assert_eq!(reopened, ([Some(Binding::key(Key::T)), None], None));
    assert!(reload_on_t, "Reload keeps the player's T");
    assert!(!reload_on_r, "the unapplied reset did not put R back");
    assert_eq!(
        saved_bindings(&path).get(SearchlightAction::Reload),
        [Binding::key(Key::T)],
        "Back saved nothing"
    );
}

type DetailRow = (SearchlightAction, Slot, Trigger, Modifiers);

fn top_items(game: &SearchlightGame) -> Vec<MenuItem<MenuAction>> {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen.items.clone()
}

/// The chevron every Controls row on the top screen shows, in row order.
fn chevrons(game: &SearchlightGame) -> Vec<(SearchlightAction, Chevron)> {
    top_items(game)
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Control {
                action: MenuAction::Rebind(action),
                chevron: Some(chevron),
                ..
            } => Some((action, chevron)),
            _ => None,
        })
        .collect()
}

/// The details rows of the top screen, in row order.
fn detail_rows(game: &SearchlightGame) -> Vec<DetailRow> {
    top_items(game)
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Details {
                action: MenuAction::Rebind(action),
                slot,
                trigger,
                modifiers,
            } => Some((action, slot, trigger, modifiers)),
            _ => None,
        })
        .collect()
}

/// The actions whose reset button the top screen shows.
fn action_resets(game: &SearchlightGame) -> Vec<SearchlightAction> {
    top_items(game)
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Button {
                action: MenuAction::ResetAction(action),
                ..
            } => Some(action),
            _ => None,
        })
        .collect()
}

fn open_chevrons(game: &SearchlightGame) -> Vec<SearchlightAction> {
    chevrons(game)
        .into_iter()
        .filter(|(_, chevron)| *chevron == Chevron::Open)
        .map(|(action, _)| action)
        .collect()
}

/// Presses the chevron of `action`'s row.
fn toggle_details(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    action: SearchlightAction,
) {
    focus_control(game, action);
    press_keys(game, ctx, &[Key::ArrowLeft, Key::Enter]);
}

fn is_details(wanted: SearchlightAction, at: Slot) -> impl Fn(&MenuItem<MenuAction>) -> bool {
    move |item| {
        matches!(
            item,
            MenuItem::Details { action: MenuAction::Rebind(action), slot, .. }
                if *action == wanted && *slot == at
        )
    }
}

/// Steps the kind picker of `action`'s `slot` once.
fn step_kind(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    action: SearchlightAction,
    slot: Slot,
) {
    press_item(game, ctx, "kind picker", is_details(action, slot));
}

/// Steps the modifier picker of `action`'s `slot` once.
fn step_modifier(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    action: SearchlightAction,
    slot: Slot,
) {
    focus_row(game, "modifier picker", is_details(action, slot));
    press_keys(game, ctx, &[Key::ArrowRight, Key::Enter]);
}

/// Captures `input` into `action`'s secondary slot.
fn capture_secondary(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    action: SearchlightAction,
    input: Input,
) {
    focus_control(game, action);
    press_keys(game, ctx, &[Key::ArrowRight, Key::Enter]);
    game.route_input(ctx, input, true, false);
    game.route_input(ctx, input, false, false);
}

/// Whether holding `input` for `ticks` ticks checks the magazine.
fn checks_when_held(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    input: Input,
    ticks: usize,
) -> bool {
    game.route_input(ctx, input, true, false);
    let checked = (0..ticks).any(|_| game.command().check);
    game.route_input(ctx, input, false, false);
    checked
}

const KEY_Y: Input = Input::Key(Key::Y);

const KEY_CTRL: Input = Input::Key(Key::Ctrl);

#[test]
fn expanding_one_action_shows_its_pickers_and_reset_only() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    let before = (chevrons(&game), detail_rows(&game), action_resets(&game));

    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);

    let all_closed: Vec<_> = SearchlightAction::ALL
        .iter()
        .map(|&action| (action, Chevron::Closed))
        .collect();
    assert_eq!(
        before,
        (all_closed, vec![], vec![]),
        "nothing starts expanded"
    );
    assert_eq!(open_chevrons(&game), [SearchlightAction::CheckMagazine]);
    assert_eq!(
        detail_rows(&game),
        [
            (
                SearchlightAction::CheckMagazine,
                Slot::Primary,
                Trigger::Hold,
                Modifiers::NONE
            ),
            (
                SearchlightAction::CheckMagazine,
                Slot::Secondary,
                Trigger::Press,
                Modifiers::NONE
            ),
        ]
    );
    assert_eq!(action_resets(&game), [SearchlightAction::CheckMagazine]);
}

#[test]
fn toggling_the_open_action_closes_it() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
    let opened = open_chevrons(&game);

    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);

    assert_eq!(opened, [SearchlightAction::CheckMagazine]);
    assert_eq!(open_chevrons(&game), []);
    assert_eq!(detail_rows(&game), []);
    assert_eq!(action_resets(&game), []);
    assert_eq!(chevrons(&game).len(), SearchlightAction::ALL.len());
}

#[test]
fn opening_another_action_closes_the_first() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);

    toggle_details(&mut game, &mut ctx, SearchlightAction::Fire);

    assert_eq!(open_chevrons(&game), [SearchlightAction::Fire]);
    assert_eq!(
        detail_rows(&game),
        [
            (
                SearchlightAction::Fire,
                Slot::Primary,
                Trigger::Press,
                Modifiers::NONE
            ),
            (
                SearchlightAction::Fire,
                Slot::Secondary,
                Trigger::Press,
                Modifiers::NONE
            ),
        ]
    );
    assert_eq!(action_resets(&game), [SearchlightAction::Fire]);
}

#[test]
fn an_applied_hold_slot_fires_after_the_hold_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
    step_kind(
        &mut game,
        &mut ctx,
        SearchlightAction::CheckMagazine,
        Slot::Secondary,
    );
    capture_secondary(&mut game, &mut ctx, SearchlightAction::CheckMagazine, KEY_Y);
    let staged = control_row(&game, SearchlightAction::CheckMagazine);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();

    let tapped = tap(&mut game, &mut ctx, KEY_Y).iter().any(|c| c.check);
    let early = checks_when_held(&mut game, &mut ctx, KEY_Y, 10);
    let held = checks_when_held(&mut game, &mut ctx, KEY_Y, 30);

    assert_eq!(
        staged.0,
        [
            Some(Binding::key(Key::R).held()),
            Some(Binding::key(Key::Y).held())
        ],
        "the slot shows Hold Y"
    );
    assert!(!tapped, "a tap of Y does not check");
    assert!(!early, "ten ticks is short of the hold time");
    assert!(held, "holding Y past the hold time checks the magazine");
    assert_eq!(
        saved_bindings(&path).get(SearchlightAction::CheckMagazine),
        [Binding::key(Key::R).held(), Binding::key(Key::Y).held()],
        "Apply saved the hold"
    );
}

#[test]
fn an_applied_chord_slot_fires_with_its_modifier() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
    step_modifier(
        &mut game,
        &mut ctx,
        SearchlightAction::CheckMagazine,
        Slot::Secondary,
    );
    capture_secondary(&mut game, &mut ctx, SearchlightAction::CheckMagazine, KEY_Y);
    let staged = control_row(&game, SearchlightAction::CheckMagazine);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();

    let bare = tap(&mut game, &mut ctx, KEY_Y).iter().any(|c| c.check);
    game.route_input(&mut ctx, KEY_CTRL, true, false);
    let chord = tap(&mut game, &mut ctx, KEY_Y).iter().any(|c| c.check);
    game.route_input(&mut ctx, KEY_CTRL, false, false);

    assert_eq!(
        staged.0,
        [
            Some(Binding::key(Key::R).held()),
            Some(Binding::key(Key::Y).with(Modifiers::CTRL))
        ],
        "the slot shows Ctrl+Y"
    );
    assert!(!bare, "Y alone does not check");
    assert!(chord, "Ctrl held with a press of Y checks the magazine");
    assert_eq!(
        saved_bindings(&path).get(SearchlightAction::CheckMagazine),
        [
            Binding::key(Key::R).held(),
            Binding::key(Key::Y).with(Modifiers::CTRL)
        ],
        "Apply saved the chord"
    );
}

#[test]
fn a_picker_step_into_a_held_binding_opens_the_conflict_dialog() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
    step_kind(
        &mut game,
        &mut ctx,
        SearchlightAction::CheckMagazine,
        Slot::Primary,
    );
    let after_first = title(&game);

    step_kind(
        &mut game,
        &mut ctx,
        SearchlightAction::CheckMagazine,
        Slot::Primary,
    );
    let dialog = title(&game);
    press_item(&mut game, &mut ctx, "Replace", is_button("Replace"));

    assert_eq!(
        after_first.as_deref(),
        Some("Controls"),
        "Hold to Double is free"
    );
    assert_eq!(dialog.as_deref(), Some("R is used by Reload"));
    assert_eq!(
        control_row(&game, SearchlightAction::CheckMagazine).0,
        [Some(Binding::key(Key::R)), None]
    );
    assert_eq!(
        control_row(&game, SearchlightAction::Reload).0,
        [None, None]
    );
}

#[test]
fn an_applied_action_reset_puts_one_action_on_its_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
    capture_input(&mut game, &mut ctx, SearchlightAction::Fire, MIDDLE_BUTTON);
    toggle_details(&mut game, &mut ctx, SearchlightAction::Reload);

    press_item(&mut game, &mut ctx, "action reset", |item| {
        matches!(
            item,
            MenuItem::Button {
                action: MenuAction::ResetAction(SearchlightAction::Reload),
                ..
            }
        )
    });
    let reload = control_row(&game, SearchlightAction::Reload).0;
    let fire = control_row(&game, SearchlightAction::Fire).0;
    press_item(&mut game, &mut ctx, "Apply", is_apply);

    assert_eq!(reload, default_slots(SearchlightAction::Reload));
    assert_eq!(fire, [Some(Binding::mouse(MouseButton::Middle)), None]);
    let saved = saved_bindings(&path);
    assert_eq!(
        saved.get(SearchlightAction::Reload),
        SearchlightAction::Reload.default_bindings()
    );
    assert_eq!(
        saved.get(SearchlightAction::Fire),
        [Binding::mouse(MouseButton::Middle)],
        "Fire keeps the player's choice"
    );
}

#[test]
fn a_modifier_key_captured_into_its_own_chord_is_noted_once() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
    step_modifier(
        &mut game,
        &mut ctx,
        SearchlightAction::Jump,
        Slot::Secondary,
    );

    capture_secondary(&mut game, &mut ctx, SearchlightAction::Jump, KEY_CTRL);
    let refused = control_row(&game, SearchlightAction::Jump);
    toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
    let later = control_row(&game, SearchlightAction::Jump);

    assert_eq!(
        refused,
        (
            [Some(Binding::key(Key::Space)), None],
            Some("That input can't be bound".to_owned())
        )
    );
    assert_eq!(later.1, None, "the note is gone after the next refresh");
}

#[test]
fn a_conflict_dialog_names_the_full_binding_for_a_chord_and_a_hold() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
    step_modifier(
        &mut game,
        &mut ctx,
        SearchlightAction::CheckMagazine,
        Slot::Secondary,
    );
    capture_secondary(&mut game, &mut ctx, SearchlightAction::CheckMagazine, KEY_Y);
    toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
    step_modifier(
        &mut game,
        &mut ctx,
        SearchlightAction::Jump,
        Slot::Secondary,
    );

    capture_secondary(&mut game, &mut ctx, SearchlightAction::Jump, KEY_Y);
    let chord = title(&game);
    press_item(&mut game, &mut ctx, "Cancel", is_button("Cancel"));
    toggle_details(&mut game, &mut ctx, SearchlightAction::Reload);
    step_kind(
        &mut game,
        &mut ctx,
        SearchlightAction::Reload,
        Slot::Primary,
    );
    let hold = title(&game);

    assert_eq!(
        chord.as_deref(),
        Some("Ctrl+Y is used by Check magazine"),
        "a capture into a chord slot"
    );
    assert_eq!(
        hold.as_deref(),
        Some("Hold R is used by Check magazine"),
        "a pick into a hold"
    );
}

#[test]
fn backing_out_of_controls_discards_the_open_action_and_a_staged_pick() {
    let mut game = quiet_menu_game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let live = game.input.bindings().clone();
    open_controls(&mut game, &mut ctx);
    toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
    step_kind(&mut game, &mut ctx, SearchlightAction::Jump, Slot::Primary);
    let staged = detail_rows(&game);

    reopen_controls(&mut game, &mut ctx);

    assert_eq!(
        staged,
        [
            (
                SearchlightAction::Jump,
                Slot::Primary,
                Trigger::Hold,
                Modifiers::NONE
            ),
            (
                SearchlightAction::Jump,
                Slot::Secondary,
                Trigger::Press,
                Modifiers::NONE
            ),
        ]
    );
    assert_eq!(open_chevrons(&game), []);
    assert_eq!(detail_rows(&game), []);
    assert_eq!(
        control_row(&game, SearchlightAction::Jump).0,
        default_slots(SearchlightAction::Jump)
    );
    assert_eq!(game.input.bindings(), &live);
}

/// The hold/toggle choice the top screen shows on `action`'s row.
fn shown_mode(
    game: &SearchlightGame,
    action: SearchlightAction,
) -> Option<moho_input::bindings::ActionMode> {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen
        .items
        .iter()
        .find_map(|item| match item {
            MenuItem::Control {
                label: shown, mode, ..
            } if shown == label(action) => Some(*mode),
            _ => None,
        })
        .expect("the screen lists the action")
}

/// Ticks `action`'s hold/toggle checkbox on the Controls page: the focus moves from the
/// primary slot across the secondary to the checkbox, and Enter reports the other mode.
fn tick_mode_checkbox(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    action: SearchlightAction,
) {
    focus_control(game, action);
    press_keys(game, ctx, &[Key::ArrowRight, Key::ArrowRight, Key::Enter]);
}

/// The commands of four ticks after two taps of `input` in play: the press and release of
/// the first tap, then those of the second.
fn two_taps(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    input: Input,
) -> [SearchlightCommand; 4] {
    let [first_down, first_up] = tap(game, ctx, input);
    let [second_down, second_up] = tap(game, ctx, input);
    [first_down, first_up, second_down, second_up]
}

#[test]
fn a_toggled_lean_holds_after_one_press_and_ends_after_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    tick_mode_checkbox(&mut game, &mut ctx, SearchlightAction::LeanLeft);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();

    let [first_down, first_up, second_down, second_up] = two_taps(&mut game, &mut ctx, KEY_Q);
    let idle = game.command();

    assert_eq!(
        first_down.lean,
        Some(LeanSide::Left),
        "the first press leans"
    );
    assert_eq!(
        first_up.lean,
        Some(LeanSide::Left),
        "the release keeps the lean"
    );
    assert_eq!(
        second_down.lean, None,
        "the press that releases the latch does not lean for a tick"
    );
    assert_eq!(second_up.lean, None, "the second release leans no more");
    assert_eq!(idle.lean, None);
}

#[test]
fn a_chosen_mode_waits_for_apply_and_back_drops_it() {
    use moho_input::bindings::ActionMode;
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    let before = shown_mode(&game, SearchlightAction::LeanLeft);
    assert_eq!(before, Some(ActionMode::Hold), "Hold is the default");

    tick_mode_checkbox(&mut game, &mut ctx, SearchlightAction::LeanLeft);
    let staged = shown_mode(&game, SearchlightAction::LeanLeft);
    let live_while_staged = game.input.bindings().mode(SearchlightAction::LeanLeft);
    let reload_row = shown_mode(&game, SearchlightAction::Reload);
    assert_eq!(
        staged,
        Some(ActionMode::Toggle),
        "the page shows the choice"
    );
    reopen_controls(&mut game, &mut ctx);
    let after_back = shown_mode(&game, SearchlightAction::LeanLeft);
    let live_after_back = game.input.bindings().mode(SearchlightAction::LeanLeft);
    let saved_after_back = path.exists();
    tick_mode_checkbox(&mut game, &mut ctx, SearchlightAction::LeanLeft);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    let live_after_apply = game.input.bindings().mode(SearchlightAction::LeanLeft);

    assert_eq!(
        live_while_staged,
        ActionMode::Hold,
        "nothing is live before Apply"
    );
    assert_eq!(reload_row, None, "Reload offers no checkbox");
    assert_eq!(
        after_back,
        Some(ActionMode::Hold),
        "Back dropped the choice"
    );
    assert_eq!(live_after_back, ActionMode::Hold);
    assert!(!saved_after_back, "Back saved nothing");
    assert_eq!(live_after_apply, ActionMode::Toggle, "Apply made it live");
    let (prefs, _warnings) = Prefs::load_from(&path);
    let mut saved = saved_bindings(&path);
    let mode_warnings = saved.load_modes(prefs.action_modes());
    assert_eq!(mode_warnings, vec![]);
    assert_eq!(
        saved.mode(SearchlightAction::LeanLeft),
        ActionMode::Toggle,
        "Apply saved the mode"
    );
    assert_eq!(saved.mode(SearchlightAction::LeanRight), ActionMode::Hold);
}

#[test]
fn clear_then_back_keeps_the_applied_secondary() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Enter]);
    game.route_input(&mut ctx, KEY_T, true, false);
    game.route_input(&mut ctx, KEY_T, false, false);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    reopen_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Backspace]);
    let staged = control_row(&game, SearchlightAction::Reload);

    reopen_controls(&mut game, &mut ctx);
    let reopened = control_row(&game, SearchlightAction::Reload);
    game.enter_play();
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

    assert_eq!(staged.0, [Some(Binding::key(Key::R)), None]);
    assert_eq!(
        reopened.0,
        [Some(Binding::key(Key::R)), Some(Binding::key(Key::T))]
    );
    assert!(reload_on_t, "the applied secondary still reloads");
    assert!(reload_on_r);
    assert_eq!(
        saved_bindings(&path).get(SearchlightAction::Reload),
        [Binding::key(Key::R), Binding::key(Key::T)]
    );
}

#[test]
fn a_cleared_primary_is_reusable_and_applies() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::Backspace]);
    let cleared = control_row(&game, SearchlightAction::Reload);

    capture_input(
        &mut game,
        &mut ctx,
        SearchlightAction::Reload,
        Input::Key(Key::G),
    );
    let recaptured = control_row(&game, SearchlightAction::Reload);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();
    let reload_on_g = reloads(tap(&mut game, &mut ctx, Input::Key(Key::G)));
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

    assert_eq!(cleared.0, [None, None]);
    assert_eq!(recaptured.0, [Some(Binding::key(Key::G)), None]);
    assert!(reload_on_g, "G reloads");
    assert!(!reload_on_r, "R does nothing");
}

#[test]
fn a_cleared_slot_then_reset_then_apply_is_on_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::Backspace]);

    press_item(&mut game, &mut ctx, "Reset", is_button("Reset"));
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

    assert!(reload_on_r, "the cleared primary is back");
    let saved = saved_bindings(&path);
    for &action in SearchlightAction::ALL {
        assert_eq!(saved.get(action), action.default_bindings(), "{action:?}");
    }
}

#[test]
fn escape_and_the_console_key_never_reach_capture() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let unchanged: ControlRow = ([Some(Binding::key(Key::R)), None], None);
    open_controls(&mut game, &mut ctx);

    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::Enter, Key::Escape, Key::T]);
    let after_escape = control_row(&game, SearchlightAction::Reload);
    let still_on_controls = lists_controls(&game);
    focus_control(&game, SearchlightAction::Reload);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    let opening = game.route_input(&mut ctx, BACKTICK, true, false);
    let closing = game.route_input(&mut ctx, BACKTICK, true, false);
    press_keys(&mut game, &mut ctx, &[Key::T]);
    let after_console = control_row(&game, SearchlightAction::Reload);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));

    assert_eq!(after_escape, unchanged, "Escape cancelled the capture");
    assert!(still_on_controls, "Escape did not leave the page");
    assert_eq!((opening, closing), (Routing::Opened, Routing::Closed));
    assert_eq!(after_console, unchanged, "the console key was not captured");
    assert!(reload_on_r, "Reload keeps R");
    assert!(!reload_on_t);
}

/// The title and button labels of the screen on top.
fn top_dialog(game: &SearchlightGame) -> (Option<String>, Vec<String>) {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    let buttons = screen
        .items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Button { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    (screen.title.clone(), buttons)
}

#[test]
fn capturing_an_input_in_use_pushes_a_dialog_naming_its_action() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);

    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_Q);

    let (title, buttons) = top_dialog(&game);
    assert_eq!(title.as_deref(), Some("Q is used by Lean left"));
    assert_eq!(buttons, ["Replace", "Cancel"]);
    assert!(!lists_controls(&game), "the dialog is on top of Controls");
}

#[test]
fn an_applied_replace_moves_the_input_in_play() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_Q);
    press_item(&mut game, &mut ctx, "Replace", is_button("Replace"));
    let reload_row = control_row(&game, SearchlightAction::Reload).0;
    let lean_row = control_row(&game, SearchlightAction::LeanLeft).0;
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    game.enter_play();

    let on_q = tap(&mut game, &mut ctx, KEY_Q);

    assert_eq!(reload_row, [Some(Binding::key(Key::Q)), None]);
    assert_eq!(lean_row, [None, None], "Lean left shows Unbound");
    assert!(reloads(on_q), "Q reloads");
    assert!(
        on_q.iter().all(|command| command.lean.is_none()),
        "Q no longer leans"
    );
}

#[test]
fn escape_on_the_dialog_cancels_and_returns_to_the_same_row() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, _) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_Q);

    press_keys(&mut game, &mut ctx, &[Key::Escape]);

    assert!(lists_controls(&game), "Escape popped the dialog");
    assert_eq!(
        control_row(&game, SearchlightAction::Reload),
        ([Some(Binding::key(Key::R)), None], None)
    );
    assert_eq!(
        control_row(&game, SearchlightAction::LeanLeft),
        ([Some(Binding::key(Key::Q)), None], None)
    );
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    game.route_input(&mut ctx, KEY_T, true, false);
    game.route_input(&mut ctx, KEY_T, false, false);
    assert_eq!(
        control_row(&game, SearchlightAction::Reload).0,
        [Some(Binding::key(Key::T)), None],
        "focus stayed on the Reload row"
    );
}

#[test]
fn a_capture_after_apply_is_discarded_by_back_and_the_applied_binding_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = quiet_menu_game().with_debug_settings(settings);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    open_controls(&mut game, &mut ctx);
    capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
    press_item(&mut game, &mut ctx, "Apply", is_apply);
    capture_input(
        &mut game,
        &mut ctx,
        SearchlightAction::Reload,
        Input::Key(Key::V),
    );
    let staged = control_row(&game, SearchlightAction::Reload).0;

    press_item(&mut game, &mut ctx, "Back", is_button("Back"));
    press_item(&mut game, &mut ctx, "Back", is_button("Back"));
    press_keys(&mut game, &mut ctx, &[Key::Enter]);
    open_controls_from_settings(&mut game, &mut ctx);
    let reopened = control_row(&game, SearchlightAction::Reload).0;
    game.enter_play();
    let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
    let reload_on_z = reloads(tap(&mut game, &mut ctx, Input::Key(Key::V)));
    let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

    assert_eq!(staged, [Some(Binding::key(Key::V)), None]);
    assert_eq!(reopened, [Some(Binding::key(Key::T)), None]);
    assert!(reload_on_t, "the applied T still reloads");
    assert!(!reload_on_z && !reload_on_r);
    let (prefs, _) = Prefs::load_from(&path);
    assert_eq!(
        prefs.bindings().get("reload").map(String::as_str),
        Some("T"),
        "the saved file keeps the applied binding"
    );
}

#[test]
fn the_inventory_key_opens_and_closes_the_inventory() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, TAB, true, false);
    game.event(&mut ctx, motion());
    let open = (game.screen, ctx.requested_paused());
    game.route_input(&mut ctx, TAB, true, false);
    game.event(&mut ctx, motion());
    let closed = (game.screen, ctx.requested_paused());
    let closing = game.command();
    let after = game.command();

    assert_eq!(open, (Screen::Inventory, Some(false)));
    assert_eq!(closed, (Screen::Playing, Some(false)));
    assert_eq!(closing.inventory, Some(InventoryCommand::Close));
    assert_eq!(after.inventory, None, "the close is sent once");

    game.route_input(&mut ctx, TAB, true, false);
    game.event(&mut ctx, motion());

    assert_eq!(
        game.screen,
        Screen::Inventory,
        "the next press opens it again"
    );
}

#[test]
fn the_second_inventory_binding_opens_it_too() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, Input::Key(Key::I), true, false);

    assert_eq!(game.screen, Screen::Inventory);
}

#[test]
fn a_held_inventory_key_repeating_does_not_open_it() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, TAB, true, true);

    assert_eq!(game.screen, Screen::Playing);
}

#[test]
fn escape_closes_the_inventory_and_sends_close() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);

    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    let closing = game.command();
    let after = game.command();

    assert_eq!(game.screen, Screen::Playing);
    assert!(!ctx.exit_requested());
    assert_eq!(closing.inventory, Some(InventoryCommand::Close));
    assert_eq!(after.inventory, None, "the close is sent once");
}

#[test]
fn an_open_inventory_sends_no_movement_fire_or_look_but_keeps_the_host_levels() {
    let mut game = game();
    game.god_mode = true;
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);

    press(game.input_mut(), SearchlightAction::Fire);
    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion {
            delta: (40.0, 30.0),
        }),
    );
    let command = game.command();

    assert_eq!(command.movement.forward, 0.0);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
    assert!(!command.fire);
    assert!(command.god_mode);
}

#[test]
fn an_enemy_hit_lands_while_the_inventory_is_open() {
    let mut config = arena_config();
    config.enemy.damage = 10;
    let mode = ArenaMode::new(arena_arena(), config, wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let clock = GameClock::default();
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);
    let full = game.sim().player_body().health();

    headless.advance(&mut game, Duration::ZERO);
    for _ in 0..600 {
        headless.advance(&mut game, Duration::from_secs(1) / 60);
        if game.sim().player_body().health() < full {
            break;
        }
    }

    assert!(!headless.paused());
    assert_eq!(game.screen, Screen::Inventory);
    assert!(
        game.sim().player_body().health() < full,
        "the enemy's shots never landed"
    );
}

/// The vertical field of view in degrees that shows objects `factor` times larger than a
/// view `base_degrees` tall, written out here independently of `aim`.
fn aimed_degrees(base_degrees: f32, factor: f32) -> f32 {
    2.0 * ((base_degrees.to_radians() / 2.0).tan() / factor)
        .atan()
        .to_degrees()
}

fn zoom_factor(factor: f32) -> crate::aim::Magnification {
    crate::aim::Magnification::new(factor).expect("a factor from 1 to 12")
}

fn release_aim(game: &mut SearchlightGame) {
    match SearchlightAction::Aim.default_bindings()[0].input {
        Input::Key(key) => game.input_mut().key(key, false),
        Input::Mouse(button) => game.input_mut().mouse_button(button, false),
        Input::Pad(_) => panic!("Aim defaults to a pad input"),
    }
}

#[test]
fn holding_aim_draws_at_the_zoomed_field_of_view() {
    let mut game = turning_game(false);
    let mut renderer = ProjectionRenderer::default();
    let before = drawn_play_fov(&mut game, &mut renderer);

    hold_aim(&mut game);
    game.command();
    let aimed = drawn_play_fov(&mut game, &mut renderer);

    assert!((before - 75.0).abs() < 1e-3, "before: {before}");
    assert!(
        (aimed - aimed_degrees(75.0, 10.0)).abs() < 1e-3,
        "aimed: {aimed}"
    );
    assert!((aimed - 8.78).abs() < 0.01, "aimed: {aimed}");
}

#[test]
fn releasing_aim_restores_the_base_field_of_view_within_a_tick() {
    let mut game = turning_game(false);
    let mut renderer = ProjectionRenderer::default();
    hold_aim(&mut game);
    game.command();
    let aimed = drawn_play_fov(&mut game, &mut renderer);

    release_aim(&mut game);
    game.command();
    let released = drawn_play_fov(&mut game, &mut renderer);

    assert!(aimed < 10.0, "the view was never zoomed: {aimed}");
    assert!((released - 75.0).abs() < 1e-3, "released: {released}");
}

#[test]
fn aiming_turns_the_command_by_look_over_the_factor() {
    let command_after_motion = |aiming: bool| {
        let mut game = turning_game(false);
        if aiming {
            hold_aim(&mut game);
            game.command();
        }
        let mut renderer = SettingsRenderer::default();
        mouse(&mut game, 120.0, 40.0);
        draw_frame(&mut game, &mut renderer);
        game.command().movement
    };

    let plain = command_after_motion(false);
    let aimed = command_after_motion(true);

    assert!(plain.yaw_delta.abs() > 0.1, "{plain:?}");
    assert!(plain.pitch_delta.abs() > 0.01, "{plain:?}");
    assert!(
        (aimed.yaw_delta - plain.yaw_delta / 10.0).abs() < 1e-6,
        "{aimed:?} vs {plain:?}"
    );
    assert!(
        (aimed.pitch_delta - plain.pitch_delta / 10.0).abs() < 1e-6,
        "{aimed:?} vs {plain:?}"
    );
}

#[test]
fn death_closes_the_inventory() {
    let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let clock = GameClock::default();
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);

    headless.advance(&mut game, Duration::ZERO);
    for _ in 0..600 {
        headless.advance(&mut game, Duration::from_secs(1) / 60);
        if game.sim().player_body().is_dead() {
            break;
        }
    }
    headless.advance(&mut game, Duration::from_secs(1) / 60);

    assert!(game.sim().player_body().is_dead(), "the player never died");
    assert_eq!(game.screen, Screen::Playing);
}

#[test]
fn the_prompt_reads_search_with_the_use_key_over_a_body_in_view() {
    let (mut game, _clock) = game_beside_a_body();
    assert_eq!(game.sim().body_in_view(), Some(0));

    let paint = painted(&mut game);

    let expected = painted_prompt_reading("[F] Search");
    assert!(expected.as_ref().is_some_and(|meshes| !meshes.is_empty()));
    assert_eq!(paint, expected);
}

#[test]
fn no_search_prompt_shows_once_the_inventory_is_open() {
    let opened_over_the_body = {
        let (mut game, _clock) = game_beside_a_body();
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(game.sim().body_in_view(), Some(0));
        painted(&mut game)
    };
    let opened_looking_away = {
        let (mut game, mut clock) = game_beside_a_body();
        tick_with(&mut game, &mut clock, &turn_around());
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(game.sim().body_in_view(), None);
        painted(&mut game)
    };

    assert!(
        opened_looking_away
            .as_ref()
            .is_some_and(|meshes| !meshes.is_empty())
    );
    assert_eq!(opened_over_the_body, opened_looking_away);
}

#[test]
fn the_inventory_key_does_nothing_while_dead() {
    let (mut game, mut clock) = game_beside_a_body();
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    assert!(game.sim().player_body().is_dead());
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);

    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, Input::Key(Key::I), true, false);

    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.stage.shell().menu_mut().is_open());
    assert_eq!(game.command().inventory, None);
}

#[test]
fn using_a_body_opens_the_inventory_with_its_list() {
    let (mut game, mut clock) = game_beside_a_body();
    assert_eq!(game.screen, Screen::Playing);

    use_the_body(&mut game, &mut clock);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(
        list_ids_on_top(&game),
        Some(vec![crate::inventory::BODY, crate::inventory::INVENTORY]),
        "the loot screen is the body beside the inventory"
    );
    let mut shell = game.stage.shell();
    let lists = shell
        .menu_mut()
        .top_lists()
        .expect("the inventory shows its lists");
    let body = lists
        .lists
        .iter()
        .find(|list| list.id == crate::inventory::BODY)
        .expect("the body's list is on the screen");
    assert_eq!(body.rows.len(), 1);
}

/// The keys that carry an item held in column `column` of the list at position `from_at` to
/// the list at `to_at`. A held item steps one cell per key on a grid and leaves it past its
/// last or first column; a rows list is left by one key. Lists entered on the way hold the
/// item at their first column.
fn keys_while_holding(
    game: &SearchlightGame,
    from_at: usize,
    to_at: usize,
    column: usize,
) -> Vec<Key> {
    let mut shell = game.stage.shell();
    let lists = &shell
        .menu_mut()
        .top_lists()
        .expect("the inventory is open")
        .lists;
    let rightwards = to_at >= from_at;
    let left: Vec<usize> = if rightwards {
        (from_at..to_at).collect()
    } else {
        (to_at + 1..=from_at).rev().collect()
    };
    left.into_iter()
        .enumerate()
        .flat_map(|(hop, at)| {
            let held_at = if hop == 0 { column } else { 0 };
            let (key, presses) = match (rightwards, &lists[at].layout) {
                (true, moho_ui_shell::ListLayout::Grid { width, .. }) => {
                    (Key::ArrowRight, usize::from(*width) - held_at)
                }
                (true, _) => (Key::ArrowRight, 1),
                (false, _) => (Key::ArrowLeft, held_at + 1),
            };
            std::iter::repeat_n(key, presses)
        })
        .collect()
}

/// Picks the first row of list `from` and drops it on list `to` with the keys, starting from
/// the list at position `focus`. Returns the position of `to`, where the focus ends.
fn move_first_row(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    focus: usize,
    from: ListId,
    to: ListId,
) -> usize {
    move_row(game, ctx, focus, from, to, 0)
}

/// [`move_first_row`] for the row of the first grid row's cell in column `column`: the focus
/// steps right to it along the row of cells before it is picked.
fn move_row(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    focus: usize,
    from: ListId,
    to: ListId,
    column: usize,
) -> usize {
    let (from_at, to_at) = (position_of(game, from), position_of(game, to));
    let steps = |at: usize, goal: usize| {
        let key = if goal >= at {
            Key::ArrowRight
        } else {
            Key::ArrowLeft
        };
        std::iter::repeat_n(key, at.abs_diff(goal))
    };
    let keys: Vec<Key> = steps(focus, from_at)
        .chain(std::iter::repeat_n(Key::ArrowRight, column))
        .chain([Key::Enter])
        .chain(keys_while_holding(game, from_at, to_at, column))
        .chain([Key::Enter])
        .collect();
    for key in keys {
        game.route_input(ctx, Input::Key(key), true, false);
        game.route_input(ctx, Input::Key(key), false, false);
    }
    to_at
}

fn open_body_screen() -> SearchlightGame {
    let (mut game, mut clock) = game_beside_a_body();
    use_the_body(&mut game, &mut clock);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    assert_eq!(game.screen, Screen::Inventory);
    game
}

#[test]
fn a_press_with_the_gear_screen_open_turns_it_into_the_loot_screen() {
    use crate::inventory::{BODY, INVENTORY};

    let (mut game, mut clock) = game_beside_a_body();
    let clock_for_ctx = GameClock::default();
    let mut ctx = EventContext::new(&clock_for_ctx, None, None);
    let using = SearchlightCommand {
        use_pressed: true,
        ..SearchlightCommand::default()
    };
    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    assert_eq!(game.screen, Screen::Inventory);
    let before = lists_on_top(&game);

    tick_with(&mut game, &mut clock, &using);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    let after = lists_on_top(&game);
    let after_ids = list_ids_on_top(&game);
    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);

    assert_eq!(before, Some(4), "the gear screen while no body is open");
    assert_eq!(after, Some(2), "the one screen became the loot screen");
    assert_eq!(after_ids, Some(vec![BODY, INVENTORY]));
    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.stage.shell().menu_mut().is_open(), "no screen left");
}

/// How many lists the screen on top shows, or `None` when it is not a lists screen.
fn lists_on_top(game: &SearchlightGame) -> Option<usize> {
    let mut shell = game.stage.shell();
    shell.menu_mut().top_lists().map(|lists| lists.lists.len())
}

/// The ids of the lists the screen on top shows, left to right.
fn list_ids_on_top(game: &SearchlightGame) -> Option<Vec<ListId>> {
    let mut shell = game.stage.shell();
    shell
        .menu_mut()
        .top_lists()
        .map(|lists| lists.lists.iter().map(|list| list.id).collect())
}

#[test]
fn the_inventory_key_opens_the_gear_screen_even_beside_a_body() {
    use crate::inventory::{EQUIPMENT, HANDS, INVENTORY, MAGAZINE_SLOTS};

    let (mut game, _clock) = game_beside_a_body();
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);

    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(
        list_ids_on_top(&game),
        Some(vec![HANDS, EQUIPMENT, MAGAZINE_SLOTS, INVENTORY])
    );
}

/// The titles of the lists on the top screen and the row labels of each.
fn character_screen(game: &mut SearchlightGame) -> Vec<(String, Vec<String>)> {
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::K), true, false);
    game.route_input(&mut ctx, Input::Key(Key::K), false, false);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(game, Duration::ZERO);
    let mut shell = game.stage.shell();
    shell
        .menu_mut()
        .top_lists()
        .map(|screen| {
            screen
                .lists
                .iter()
                .map(|list| {
                    let rows = list.rows.iter().map(|row| row.label.clone()).collect();
                    (list.header.title.clone(), rows)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn character_screen_lists_load_under_movement_speed() {
    let mut game = game_carrying(20.0);

    let screen = character_screen(&mut game);

    let titles: Vec<&str> = screen.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles, ["Carry capacity", "Movement speed", "Stamina"]);
    let speed = &screen[1].1;
    assert!(
        speed.contains(&"Load: speed ×0.70".to_owned()),
        "movement speed lists {speed:?}"
    );
}

#[test]
fn the_hud_load_icon_follows_the_sims_load_state() {
    let expected = [
        (15.0, hud::LoadIcon::White),
        (20.0, hud::LoadIcon::Yellow),
        (25.0, hud::LoadIcon::Yellow),
        (30.0, hud::LoadIcon::Red),
    ];

    for (kg, icon) in expected {
        let game = game_carrying(kg);

        assert_eq!(game.load_icon(), icon, "{kg} of 30 kg");
    }
}

#[test]
fn the_hud_paints_the_load_icon_in_the_colour_of_the_load_state() {
    let expected = [
        (15.0, hud::LoadIcon::White),
        (20.0, hud::LoadIcon::Yellow),
        (30.0, hud::LoadIcon::Red),
    ];
    let mut paints = Vec::new();

    for (kg, icon) in expected {
        let mut game = game_carrying(kg);

        let paint = painted(&mut game);

        assert!(paint.is_some(), "{kg} kg: nothing painted");
        assert_eq!(paint, painted_texts(vec![load_text(icon)]), "{kg} kg");
        paints.push(paint);
    }
    assert_ne!(paints[0], paints[1], "white and yellow paint alike");
    assert_ne!(paints[1], paints[2], "yellow and red paint alike");
    assert_ne!(paints[0], paints[2], "white and red paint alike");
}

#[test]
fn the_hud_paints_the_load_icon_white_for_a_player_carrying_nothing() {
    let mut game = game_carrying(0.0);

    let paint = painted(&mut game);

    assert_eq!(game.sim().load_kg(), 0.0);
    assert_eq!(paint, painted_texts(vec![load_text(hud::LoadIcon::White)]));
}

fn stance_markers_painted(texts: &[PaintedText]) -> Vec<&str> {
    [Stance::Standing, Stance::Crouched, Stance::Prone]
        .map(hud::stance_text)
        .into_iter()
        .filter(|word| is_painted(texts, word))
        .collect()
}

#[test]
fn the_hud_paints_no_stance_marker_for_a_dead_player() {
    let (mut dead, _) = game_with_a_player_dead_away_from_the_spawn();
    let mut living = game_carrying(0.0);

    let dead_texts = texts_painted_at(&mut dead, [800.0, 600.0]);
    let living_texts = texts_painted_at(&mut living, [800.0, 600.0]);

    assert_eq!(dead.screen, Screen::Playing);
    assert_eq!(stance_markers_painted(&living_texts), ["STAND"]);
    assert_eq!(stance_markers_painted(&dead_texts), Vec::<&str>::new());
}

#[test]
fn the_hud_paints_no_stance_marker_on_the_gear_or_pause_screens() {
    let mut gear = game_carrying(0.0);
    open_gear_screen(&mut gear);
    let mut paused = game_carrying(0.0);
    paused.pause();

    let gear_texts = texts_painted_at(&mut gear, [800.0, 600.0]);
    let paused_texts = texts_painted_at(&mut paused, [800.0, 600.0]);

    assert_eq!(paused.screen, Screen::Paused);
    assert_eq!(stance_markers_painted(&gear_texts), Vec::<&str>::new());
    assert_eq!(stance_markers_painted(&paused_texts), Vec::<&str>::new());
}

#[test]
fn the_stance_marker_sits_level_with_the_load_icon_and_past_its_text() {
    let [load_x, load_y] = LOAD_ICON_OFFSET;
    let [stance_x, stance_y] = STANCE_MARKER_OFFSET;

    let load_width = "LOAD".len() as f32 * STRIP_SIZE;

    assert_eq!(stance_y, load_y, "level with the load icon");
    assert!(
        stance_x >= load_x + load_width,
        "the marker starts past the load text"
    );
}

#[test]
fn a_searched_body_opens_with_its_list_left_of_the_inventory() {
    use crate::inventory::{BODY, INVENTORY};

    let (mut game, _clock) = game_looting(weighed_loot_config(4.2, 0.0));
    let title_of = |list: ListId| {
        let mut shell = game.stage.shell();
        let lists = shell
            .menu_mut()
            .top_lists()
            .expect("the loot screen is open");
        lists
            .lists
            .iter()
            .find(|candidate| candidate.id == list)
            .expect("the list is on the screen")
            .header
            .title
            .clone()
    };
    let (body_title, inventory_title) = (title_of(BODY), title_of(INVENTORY));

    let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

    let body = text_named(&texts, &body_title).rect.center().x;
    let inventory = text_named(&texts, &inventory_title).rect.center().x;
    assert!(body < 640.0, "the body's title is left of centre at {body}");
    assert!(
        inventory > 640.0,
        "the inventory's title is right of centre at {inventory}"
    );
}

#[test]
fn a_searched_novice_opens_a_loot_screen_headed_novice() {
    let tuning = wave_tuning(1).with_mix(searchlight_rules::GradeMix::only(Grade::Novice));
    let (game, _clock) = game_looting_waves(weighed_loot_config(4.2, 0.0), tuning);

    assert_eq!(titles_on_top(&game), ["Novice", "Inventory"]);
}

#[test]
fn taking_a_one_kilo_item_moves_both_weight_lines() {
    use crate::inventory::{BODY, INVENTORY};

    let (mut game, mut clock) = game_looting(weighed_loot_config(1.0, 10.0));
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let before = texts_painted_at(&mut game, [1280.0, 720.0]);

    move_first_row(&mut game, &mut ctx, 0, BODY, INVENTORY);
    tick_and_frame(&mut game, &mut clock);
    let after = texts_painted_at(&mut game, [1280.0, 720.0]);

    assert!(is_painted(&before, "1.0 kg"), "the body weighs 1.0 kg");
    assert!(
        is_painted(&before, "10.0 of 30.0 kg"),
        "the player carries 10.0"
    );
    assert!(is_painted(&after, "0.0 kg"), "the body lost the kilo");
    assert!(
        is_painted(&after, "11.0 of 30.0 kg"),
        "the player gained it"
    );
    assert!(!is_painted(&after, "1.0 kg"));
    assert!(!is_painted(&after, "10.0 of 30.0 kg"));
}

#[test]
fn taking_every_item_leaves_the_body_at_zero_and_raises_the_load_by_the_remains_weight() {
    use crate::inventory::{BODY, INVENTORY};
    use crate::test_support::{named, weighing};

    let mut config = weighed_loot_config(1.5, 10.0);
    config.enemy_remains = Remains {
        carried: vec![
            Item::Other(Piece::new(ItemId::new("loot"))),
            Item::Other(Piece::new(ItemId::new("more_loot"))),
        ],
        ..Remains::default()
    };
    config
        .carry
        .items
        .insert(ItemId::new("more_loot"), named("more loot", weighing(2.7)));
    let (mut game, mut clock) = game_looting(config);
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let before = texts_painted_at(&mut game, [1280.0, 720.0]);

    let mut focus = 0;
    for _ in 0..2 {
        focus = move_first_row(&mut game, &mut ctx, focus, BODY, INVENTORY);
        tick_and_frame(&mut game, &mut clock);
    }
    let after = texts_painted_at(&mut game, [1280.0, 720.0]);

    assert!(is_painted(&before, "4.2 kg"), "the body weighs 4.2 kg");
    assert!(is_painted(&before, "10.0 of 30.0 kg"));
    assert!(is_painted(&after, "0.0 kg"), "the body is empty");
    assert!(
        is_painted(&after, "14.2 of 30.0 kg"),
        "the load rose by the full 4.2 kg"
    );
}

#[test]
fn a_player_over_capacity_sees_the_real_load_on_both_screens() {
    let (mut loot, _clock) = game_looting(weighed_loot_config(1.0, 33.0));
    let mut gear = game_carrying(33.0);
    open_gear_screen(&mut gear);

    let on_loot = texts_painted_at(&mut loot, [1280.0, 720.0]);
    let on_gear = texts_painted_at(&mut gear, [1280.0, 720.0]);

    assert!(is_painted(&on_loot, "33.0 of 30.0 kg"));
    assert!(is_painted(&on_gear, "33.0 of 30.0 kg"));
}

/// Asserts that the lists screen on top is framed and that its list headers sit whole on a
/// 1920x1080 window, centred across it: the left edge of the leftmost title and the right edge
/// of the rightmost weight mirror each other about the window's middle.
fn assert_framed_whole_and_centred_at_1080p(game: &mut SearchlightGame, screen: &str) {
    const SIZE: [f32; 2] = [1920.0, 1080.0];
    const CELL: f32 = 60.0;
    let titles = titles_on_top(game);
    let framed = game
        .stage
        .shell()
        .menu_mut()
        .top_lists()
        .expect("a lists screen is open")
        .frame
        .is_some();

    let texts = texts_painted_at(game, SIZE);

    assert!(framed, "the {screen} screen has a frame");
    for text in &texts {
        assert!(
            text.rect.min.x >= 0.0
                && text.rect.min.y >= 0.0
                && text.rect.max.x <= SIZE[0]
                && text.rect.max.y <= SIZE[1],
            "{screen}: {:?} at {:?} is not whole on the screen",
            text.text,
            text.rect
        );
    }
    let left = titles
        .iter()
        .map(|title| text_named(&texts, title).rect.min.x)
        .fold(f32::MAX, f32::min);
    let right = texts
        .iter()
        .filter(|text| text.text.ends_with("kg"))
        .map(|text| text.rect.max.x)
        .fold(f32::MIN, f32::max);
    assert!(
        right > left,
        "{screen}: the weights sit right of the titles"
    );
    let middle = f32::midpoint(left, right);
    assert!(
        (middle - SIZE[0] / 2.0).abs() <= CELL,
        "{screen}: the lists' headers span {left}..{right}, centred at {middle}"
    );
}

#[test]
fn the_gear_screens_lists_are_whole_and_centred_at_1080p() {
    let mut gear = game_carrying(20.0);
    open_gear_screen(&mut gear);

    assert_framed_whole_and_centred_at_1080p(&mut gear, "gear");
}

#[test]
fn the_loot_screens_lists_are_whole_and_centred_at_1080p() {
    let (mut loot, _clock) = game_looting(weighed_loot_config(4.2, 20.0));

    assert_framed_whole_and_centred_at_1080p(&mut loot, "loot");
}

#[test]
fn no_loot_or_gear_screen_text_overlaps_at_720p_and_1080p() {
    for size in [[1280.0, 720.0], [1920.0, 1080.0]] {
        let (mut loot, _clock) = game_looting(weighed_loot_config(4.2, 20.0));
        let mut gear = game_carrying(20.0);
        open_gear_screen(&mut gear);

        for (screen, game) in [("loot", &mut loot), ("gear", &mut gear)] {
            let texts = texts_painted_at(game, size);

            for (at, first) in texts.iter().enumerate() {
                for second in &texts[at + 1..] {
                    assert!(
                        !first.rect.intersects(second.rect),
                        "{screen} screen at {size:?}: {:?} {:?} overlaps {:?} {:?}",
                        first.text,
                        first.rect,
                        second.text,
                        second.rect
                    );
                }
            }
        }
    }
}

#[test]
fn character_screen_lists_no_load_under_movement_speed_for_a_fine_player() {
    let mut game = game_carrying(15.0);

    let screen = character_screen(&mut game);

    let speed: Vec<&String> = screen
        .iter()
        .filter(|(title, _)| title == "Movement speed")
        .flat_map(|(_, rows)| rows)
        .collect();
    assert!(!screen.is_empty(), "the character screen did not open");
    assert!(
        speed.iter().all(|row| !row.starts_with("Load")),
        "{speed:?}"
    );
}

fn key_press(game: &mut SearchlightGame, key: Key) -> Routing {
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let routing = game.route_input(&mut ctx, Input::Key(key), true, false);
    game.route_input(&mut ctx, Input::Key(key), false, false);
    routing
}

fn advance_a_frame(game: &mut SearchlightGame) {
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(game, Duration::ZERO);
}

/// The row labels of the list titled `title` on the top screen.
fn rows_of(game: &SearchlightGame, title: &str) -> Vec<String> {
    let mut shell = game.stage.shell();
    shell
        .menu_mut()
        .top_lists()
        .and_then(|screen| screen.lists.iter().find(|list| list.header.title == title))
        .map(|list| list.rows.iter().map(|row| row.label.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn typing_k_into_the_console_does_not_open_the_character_screen() {
    let mut game = game();
    let clock = GameClock::default();
    open_the_console(&mut game, &clock);

    let routing = key_press(&mut game, Key::K);
    advance_a_frame(&mut game);

    assert_eq!(routing, Routing::Console);
    assert_eq!(game.screen, Screen::Playing);
    assert!(game.stage.shell().menu_mut().top_lists().is_none());
}

#[test]
fn the_character_key_does_nothing_while_paused() {
    let mut game = game();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    pause(&mut game, &mut ctx);

    key_press(&mut game, Key::K);
    advance_a_frame(&mut game);

    assert_eq!(game.screen, Screen::Paused);
    assert!(game.stage.shell().menu_mut().top_lists().is_none());
}

#[test]
fn the_character_key_does_nothing_while_dead() {
    let (mut game, mut clock) = game_beside_a_body();
    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    assert!(game.sim().player_body().is_dead());

    key_press(&mut game, Key::K);
    advance_a_frame(&mut game);

    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.stage.shell().menu_mut().is_open());
}

#[test]
fn dying_with_the_character_screen_open_closes_it() {
    let (mut game, mut clock) = game_beside_a_body();
    key_press(&mut game, Key::K);
    advance_a_frame(&mut game);
    assert_eq!(game.screen, Screen::Character);

    game.mode.sim_mut().kill_player();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    advance_a_frame(&mut game);

    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.stage.shell().menu_mut().is_open());
}

#[test]
fn an_open_character_screen_sends_no_movement_fire_or_look_but_keeps_the_host_levels() {
    let mut game = game();
    game.god_mode = true;
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    game.route_input(&mut ctx, Input::Key(Key::K), true, false);
    assert_eq!(game.screen, Screen::Character);

    press(game.input_mut(), SearchlightAction::Fire);
    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion {
            delta: (40.0, 30.0),
        }),
    );
    let command = game.command();

    assert_eq!(command.movement.forward, 0.0);
    assert_eq!(command.movement.yaw_delta, 0.0);
    assert_eq!(command.movement.pitch_delta, 0.0);
    assert!(!command.fire);
    assert!(command.god_mode);
}

/// Like [`game_beside_a_body`], with the player carrying `kg` of ballast.
fn game_beside_a_body_carrying(kg: f32) -> (SearchlightGame, GameClock) {
    let mut config =
        crate::test_support::carrying(test_config(rifle_from(mag(30, 30)), vec![]), kg);
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    config.enemy_remains = Remains::default();
    let body_at = Vec3::new(0.0, 0.0, 1.5);
    let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
    let mode = ArenaMode::new(arena, config, wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    game.mode.sim_mut().kill_enemy(0);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
    let look = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            pitch_delta: -pitch,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &look);
    game.mode.drain_feedback();
    (game, clock)
}

#[test]
fn the_character_screen_drops_the_load_row_when_the_sim_lightens_the_player() {
    let (mut game, mut clock) = game_beside_a_body_carrying(20.0);
    key_press(&mut game, Key::K);
    advance_a_frame(&mut game);
    let before = rows_of(&game, "Movement speed");
    let using = SearchlightCommand {
        use_pressed: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &using);
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    assert_eq!(game.sim().looting(), Some(0), "the body never opened");
    assert_eq!(game.screen, Screen::Character);
    let unchanged = rows_of(&game, "Movement speed");

    let unload = SearchlightCommand {
        inventory: Some(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::Body,
        }),
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &unload);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    advance_a_frame(&mut game);
    let after = rows_of(&game, "Movement speed");

    assert!(
        before.contains(&"Load: speed ×0.70".to_owned()),
        "{before:?}"
    );
    assert_eq!(unchanged, before);
    assert!(
        after.iter().all(|row| !row.starts_with("Load")),
        "{after:?}"
    );
}

/// The inventory screen open on a body that carried a magazine and then a rag, and the
/// clock its ticks are run on.
fn body_screen_carrying_a_magazine_then_a_rag() -> (SearchlightGame, GameClock) {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    config.enemy_remains = Remains {
        carried: vec![
            Item::Magazine(mag(30, 30)),
            Item::Other(searchlight_rules::Piece::new(
                searchlight_rules::ItemId::new("rag"),
            )),
        ],
        ..Remains::default()
    };
    let body_at = Vec3::new(0.0, 0.0, 1.5);
    let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
    let mode = ArenaMode::new(arena, config, wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    game.mode.sim_mut().kill_enemy(0);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
    let look = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            pitch_delta: -pitch,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &look);
    use_the_body(&mut game, &mut clock);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    assert_eq!(game.screen, Screen::Inventory);
    (game, clock)
}

/// Takes the queued command, runs one tick on it, and lets a frame rebuild the lists.
fn tick_and_frame(game: &mut SearchlightGame, clock: &mut GameClock) {
    let command = game.command();
    tick_with(game, clock, &command);
    HeadlessLoop::new(LoopConfig::new(60)).advance(game, Duration::ZERO);
}

/// The labels of every row of list `list` on the screen on top.
fn row_labels(game: &SearchlightGame, list: ListId) -> Vec<String> {
    let mut shell = game.stage.shell();
    let lists = shell.menu_mut().top_lists().expect("the inventory is open");
    lists
        .lists
        .iter()
        .find(|candidate| candidate.id == list)
        .expect("the list is on the screen")
        .rows
        .iter()
        .map(|row| row.label.clone())
        .collect()
}

#[test]
fn look_sampled_on_the_press_tick_is_unscaled_and_on_the_release_tick_scaled() {
    let mut renderer = SettingsRenderer::default();
    let mut plain = turning_game(false);
    mouse(&mut plain, 120.0, 40.0);
    draw_frame(&mut plain, &mut renderer);
    let plain = plain.command().movement;
    let mut game = turning_game(false);
    hold_aim(&mut game);
    mouse(&mut game, 120.0, 40.0);
    draw_frame(&mut game, &mut renderer);

    let on_press = game.command().movement;
    mouse(&mut game, 120.0, 40.0);
    draw_frame(&mut game, &mut renderer);
    release_aim(&mut game);
    let on_release = game.command().movement;

    assert!(plain.yaw_delta.abs() > 0.1, "{plain:?}");
    assert_eq!(on_press, plain, "sampled before aim was read");
    assert!(
        (on_release.yaw_delta - plain.yaw_delta / 10.0).abs() < 1e-6,
        "{on_release:?} vs {plain:?}"
    );
    assert!(
        (on_release.pitch_delta - plain.pitch_delta / 10.0).abs() < 1e-6,
        "{on_release:?} vs {plain:?}"
    );
}

#[test]
fn tick_lands_on_the_drawn_view_while_aiming() {
    const MOTION: [(f64, f64); 3] = [(120.0, 40.0), (-30.0, 80.0), (200.0, -150.0)];
    let mut game = turning_game(false);
    hold_aim(&mut game);
    game.command();
    let mut renderer = SettingsRenderer::default();
    draw_frame(&mut game, &mut renderer);
    let start = game.sim().player();

    for (dx, dy) in MOTION {
        mouse(&mut game, dx, dy);
        draw_frame(&mut game, &mut renderer);
    }
    let drawn = *renderer.views.last().expect("a frame began");
    let (look_x, look_y) = game.input.pending_look();
    let (turn_x, turn_y) = (-look_x / 10.0, -look_y / 10.0);
    let scaled = first_person_view(
        &game.previous,
        &game.sim().player(),
        ALPHA,
        (turn_x, turn_y),
    )
    .view_matrix();
    let unscaled = expected_view(&game);
    tick_once(&mut game);

    assert!(look_x.abs() > 0.1, "the frames sampled no look");
    assert!(
        forward_of(drawn).distance(forward_of(scaled)) < 1e-5,
        "the frame did not draw the scaled look"
    );
    assert!(
        forward_of(drawn).distance(forward_of(unscaled)) > 1e-3,
        "the frame drew the unscaled look"
    );
    let landed = game.sim().player();
    assert!(
        (landed.yaw - (start.yaw + turn_x)).abs() < 1e-6,
        "{landed:?}"
    );
    assert!(
        (landed.pitch - (start.pitch + turn_y)).abs() < 1e-6,
        "{landed:?}"
    );
    assert_eq!(game.input.pending_look(), (0.0, 0.0));
}

/// The commands of a session on the range with a shot at the dummy, the hits it caused as
/// `(tick, point)`, and the field of view the last frame drew with. Aim is held from the first
/// tick when `aiming`.
fn range_session(aiming: bool) -> (Vec<SearchlightCommand>, Vec<(usize, Vec3)>, f32) {
    let mut game = range_game(0);
    game.simple = true;
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    game.mode.drain_feedback();
    let (mut commands, mut hits) = (Vec::new(), Vec::new());

    for tick in 0..20 {
        if aiming && tick == 0 {
            hold_aim(&mut game);
        }
        if tick == 3 {
            press(game.input_mut(), SearchlightAction::Fire);
        }
        if tick == 4 {
            match SearchlightAction::Fire.default_bindings()[0].input {
                Input::Mouse(button) => game.input_mut().mouse_button(button, false),
                other => panic!("Fire defaults to {other:?}"),
            }
        }
        let command = game.command().sim;
        commands.push(command);
        tick_with(&mut game, &mut clock, &command);
        hits.extend(
            game.mode
                .drain_feedback()
                .into_iter()
                .filter_map(|feedback| match feedback {
                    Feedback::Hit { point, .. } => Some((tick, point)),
                    _ => None,
                }),
        );
    }
    let fov = drawn_play_fov(&mut game, &mut ProjectionRenderer::default());
    (commands, hits, fov)
}

#[test]
fn commands_recorded_while_aiming_replay_to_the_same_hits_without_aim() {
    let (recorded, aimed_hits, aimed_fov) = range_session(true);
    let mut replay = range_game(0);
    replay.simple = true;
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut replay, &mut clock);
    replay.mode.drain_feedback();
    let mut replayed_hits = Vec::new();

    for (tick, command) in recorded.iter().enumerate() {
        tick_with(&mut replay, &mut clock, command);
        replayed_hits.extend(
            replay
                .mode
                .drain_feedback()
                .into_iter()
                .filter_map(|feedback| match feedback {
                    Feedback::Hit { point, .. } => Some((tick, point)),
                    _ => None,
                }),
        );
    }
    let replay_fov = drawn_play_fov(&mut replay, &mut ProjectionRenderer::default());
    let (unaimed_commands, unaimed_hits, _) = range_session(false);

    assert!(!aimed_hits.is_empty(), "no shot hit the dummy");
    assert!(
        (aimed_fov - aimed_degrees(75.0, 10.0)).abs() < 1e-3,
        "the recorded game never aimed: {aimed_fov}"
    );
    assert!((replay_fov - 75.0).abs() < 1e-3, "{replay_fov}");
    assert_eq!(replayed_hits, aimed_hits);
    // `aiming` is the one field that reports the aim level; every other field, the look
    // included, must not depend on it.
    let without_aiming = |commands: &[SearchlightCommand]| -> Vec<SearchlightCommand> {
        commands
            .iter()
            .map(|command| SearchlightCommand {
                aiming: false,
                ..*command
            })
            .collect()
    };
    assert_eq!(
        without_aiming(&recorded),
        without_aiming(&unaimed_commands),
        "aim changed a command"
    );
    assert!(
        recorded.iter().any(|command| command.aiming),
        "the recorded commands never reported aiming"
    );
    assert!(unaimed_commands.iter().all(|command| !command.aiming));
    assert_eq!(aimed_hits, unaimed_hits);
}

#[test]
fn zoom_command_sets_the_aimed_field_of_view_and_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, path) = settings_in(&dir);
    let mut game = game().with_debug_settings(settings);
    let mut renderer = ProjectionRenderer::default();

    type_into_console(&game, "zoom 5");
    game.command();
    let reply = console_lines(&game).last().cloned();
    hold_aim(&mut game);
    game.command();
    let aimed = drawn_play_fov(&mut game, &mut renderer);
    let (reloaded, warnings) = Prefs::load_from(&path);
    let mut relaunched = game_with_debug(reloaded, &path);
    hold_aim(&mut relaunched);
    relaunched.command();
    let after_relaunch = drawn_play_fov(&mut relaunched, &mut renderer);

    assert_eq!(reply.as_deref(), Some("Zoom: 5x"));
    assert!(
        (aimed - aimed_degrees(75.0, 5.0)).abs() < 1e-3,
        "aimed: {aimed}"
    );
    assert_eq!(warnings, vec![]);
    assert_eq!(
        DebugSettings::new(Prefs::load_from(&path).0, path.clone()).zoom(),
        zoom_factor(5.0)
    );
    assert!(
        (after_relaunch - aimed_degrees(75.0, 5.0)).abs() < 1e-3,
        "after a relaunch: {after_relaunch}"
    );
}

/// A game on the flat arena started from `prefs` saved at `path`.
fn game_with_debug(prefs: Prefs, path: &Path) -> SearchlightGame {
    game().with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
}

#[test]
fn a_refused_zoom_keeps_the_previous_magnification() {
    let mut game = game();
    let mut renderer = ProjectionRenderer::default();
    type_into_console(&game, "zoom 5");
    game.command();

    for line in ["zoom 13", "zoom 0", "zoom x", "zoom"] {
        type_into_console(&game, line);
        game.command();
    }
    hold_aim(&mut game);
    game.command();
    let aimed = drawn_play_fov(&mut game, &mut renderer);

    assert!(
        (aimed - aimed_degrees(75.0, 5.0)).abs() < 1e-3,
        "aimed: {aimed}"
    );
}

#[test]
fn opening_the_console_drops_aim() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    let mut renderer = ProjectionRenderer::default();
    hold_aim(&mut game);
    game.command();
    let aimed = drawn_play_fov(&mut game, &mut renderer);

    open_the_console(&mut game, &clock);
    game.command();
    let behind_the_console = drawn_play_fov(&mut game, &mut renderer);
    let mut ctx = EventContext::new(&clock, None, None);
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    let resumed = drawn_play_fov(&mut game, &mut renderer);

    assert!(aimed < 10.0, "the view was never zoomed: {aimed}");
    assert!(
        (behind_the_console - 75.0).abs() < 1e-3,
        "behind the console: {behind_the_console}"
    );
    assert_eq!(routing, Routing::Closed);
    assert!((resumed - 75.0).abs() < 1e-3, "resumed: {resumed}");
}

#[test]
fn opening_the_console_while_aiming_keeps_the_drawn_look_and_the_tick_lands_on_it() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    let mut renderer = SettingsRenderer::default();
    hold_aim(&mut game);
    game.command();
    let start = game.sim().player();
    mouse(&mut game, 120.0, 40.0);
    let before = draw_frame(&mut game, &mut renderer);
    let (look_x, look_y) = game.input.pending_look();

    open_the_console(&mut game, &clock);
    game.command();
    let behind_the_console = draw_frame(&mut game, &mut renderer);
    let mut ctx = EventContext::new(&clock, None, None);
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    let resumed = draw_frame(&mut game, &mut renderer);
    tick_once(&mut game);

    assert!(look_x.abs() > 0.1, "the frames sampled no look");
    assert_eq!(routing, Routing::Closed);
    assert!(
        forward_of(before).distance(forward_of(behind_the_console)) < 1e-5,
        "the view jumped behind the console"
    );
    assert!(
        forward_of(before).distance(forward_of(resumed)) < 1e-5,
        "the view jumped on resume"
    );
    let landed = game.sim().player();
    assert!(
        (landed.yaw - (start.yaw - look_x / 10.0)).abs() < 1e-6,
        "{landed:?}"
    );
    assert!(
        (landed.pitch - (start.pitch - look_y / 10.0)).abs() < 1e-6,
        "{landed:?}"
    );
}

#[test]
fn zooming_from_the_console_does_not_rescale_the_look_already_drawn() {
    let mut game = turning_game(false);
    let clock = GameClock::default();
    let mut renderer = SettingsRenderer::default();
    hold_aim(&mut game);
    game.command();
    let start = game.sim().player();
    mouse(&mut game, 120.0, 40.0);
    let before = draw_frame(&mut game, &mut renderer);
    let (look_x, look_y) = game.input.pending_look();

    open_the_console(&mut game, &clock);
    game.command();
    type_into_console(&game, "zoom 2");
    game.command();
    let behind_the_console = draw_frame(&mut game, &mut renderer);
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, BACKTICK, true, false);
    tick_once(&mut game);

    assert!(look_x.abs() > 0.1, "the frames sampled no look");
    assert!(
        forward_of(before).distance(forward_of(behind_the_console)) < 1e-5,
        "the view jumped when the zoom changed"
    );
    let landed = game.sim().player();
    assert!(
        (landed.yaw - (start.yaw - look_x / 10.0)).abs() < 1e-6,
        "{landed:?}"
    );
    assert!(
        (landed.pitch - (start.pitch - look_y / 10.0)).abs() < 1e-6,
        "{landed:?}"
    );
}

/// Runs a frame with no renderer; the scene's markers are placed all the same.
fn frame_headless(game: &mut SearchlightGame) {
    let clock = GameClock::default();
    let mut ctx = FrameContext::new(TICK, &clock, None, None);
    game.frame(&mut ctx, ALPHA);
}

/// The outlines the scene would draw, as the renderer inflates them; hit volumes are
/// outlines, never fills.
fn outlines_drawn(game: &mut SearchlightGame) -> Vec<moho_render_api::MarkerGpu> {
    let draws = game.stage.scene.markers_mut().draws(Vec3::ZERO);
    assert!(draws.fills.is_empty(), "hit volumes drew fills");
    draws.outlines
}

fn run_hitvolumes(game: &mut SearchlightGame) {
    type_into_console(game, "hitvolumes");
    game.command();
}

/// The world-axis bounds of `volume` on a body at `position` turned `yaw`, from its eight
/// oriented corners.
fn corner_bounds(position: Vec3, yaw: f32, volume: &HitVolume) -> (Vec3, Vec3) {
    let facing = Quat::from_rotation_y(yaw);
    (0..8_u32)
        .map(|bits| {
            let sign = |bit: u32| if bits & bit == 0 { -1.0 } else { 1.0 };
            let corner = volume.half_extents * Vec3::new(sign(1), sign(2), sign(4));
            position + facing * (volume.offset + volume.rotation * corner)
        })
        .fold((Vec3::MAX, Vec3::MIN), |(min, max), corner| {
            (min.min(corner), max.max(corner))
        })
}

fn is_outline_of(outline: &moho_render_api::MarkerGpu, bounds: (Vec3, Vec3)) -> bool {
    let grow = Vec3::splat(moho_renderer::MARKER_INFLATE);
    Vec3::from_slice(&outline.min[..3]).abs_diff_eq(bounds.0 - grow, 1e-3)
        && Vec3::from_slice(&outline.max[..3]).abs_diff_eq(bounds.1 + grow, 1e-3)
}

fn outlined(outlines: &[moho_render_api::MarkerGpu], bounds: (Vec3, Vec3)) -> bool {
    outlines
        .iter()
        .any(|outline| is_outline_of(outline, bounds))
}

const DUMMY_SPAWN: Vec3 = Vec3::new(-8.0, 0.0, 4.0);

/// A level with one dummy and three enemies, none of them the player.
fn game_with_a_dummy_and_three_enemies() -> SearchlightGame {
    let mut arena = (*arena_with(
        &[],
        Vec3::new(0.0, 0.0, -20.0),
        &[
            Vec3::new(-3.0, 0.0, 4.0),
            Vec3::new(3.0, 0.0, 4.0),
            Vec3::new(9.0, 0.0, 4.0),
        ],
        &[Vec3::new(13.0, 0.0, 4.0)],
    ))
    .clone();
    arena.dummy_spawns = vec![DUMMY_SPAWN];
    let mut mode = ArenaMode::without_waves(
        Arc::new(arena),
        test_config(rifle_from(mag(30, 30)), vec![]),
    );
    for marker in 0..3 {
        mode.sim_mut()
            .spawn_enemy(marker, Grade::default())
            .expect("the marker is free");
    }
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_arena(Vec::new(), &[DUMMY_SPAWN])
}

#[test]
fn hit_volume_outlines_are_off_at_launch() {
    let mut game = game_with_a_dummy_and_three_enemies();

    frame_headless(&mut game);

    assert!(outlines_drawn(&mut game).is_empty());
}

#[test]
fn the_hitvolumes_command_shows_then_hides_outlines_for_every_character() {
    let mut game = game_with_a_dummy_and_three_enemies();
    frame_headless(&mut game);
    let before = outlines_drawn(&mut game).len();

    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let shown = outlines_drawn(&mut game).len();
    let after_on = console_lines(&game);
    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let hidden = outlines_drawn(&mut game).len();
    let after_off = console_lines(&game);

    assert_eq!(before, 0);
    assert_eq!(shown, 6 * 5, "the player, a dummy and three enemies");
    assert_eq!(hidden, 0);
    assert_eq!(after_on.last().map(String::as_str), Some("Hit volumes: on"));
    assert_eq!(
        after_off.last().map(String::as_str),
        Some("Hit volumes: off")
    );
}

#[test]
fn outlines_cover_the_player_and_every_living_enemy() {
    let mut game = game_with_a_dummy_and_three_enemies();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let all_alive = outlines_drawn(&mut game).len();

    game.mode.sim_mut().kill_enemy(1);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    frame_headless(&mut game);
    let outlines = outlines_drawn(&mut game);

    let sim = game.sim();
    let body = sim.character_body();
    assert_eq!(all_alive, 6 * 5);
    assert!(sim.enemy_state(1).is_none(), "the enemy died");
    assert_eq!(outlines.len(), 6 * 4, "the dead enemy still has outlines");
    let player = sim.player();
    for volume in sim.player_hit_volumes() {
        let bounds = corner_bounds(player.position, player.yaw, volume);
        assert!(outlined(&outlines, bounds), "player {volume:?}");
    }
    for index in [0, 2] {
        let enemy = sim.enemy_state(index).expect("the enemy lives");
        for volume in dummy_hit_volumes_of(body, 0) {
            let bounds = corner_bounds(enemy.position, enemy.yaw, &volume);
            assert!(outlined(&outlines, bounds), "enemy {index} {volume:?}");
        }
    }
    let (target, centre) = dummy_at(body, 0, DUMMY_SPAWN);
    for volume in dummy_hit_volumes_of(body, target) {
        let bounds = corner_bounds(centre, 0.0, &volume);
        assert!(outlined(&outlines, bounds), "dummy {volume:?}");
    }
}

#[test]
fn outline_markers_follow_the_leaned_volumes() {
    let mut game = game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let upright = outlines_drawn(&mut game);
    let lean_right = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &lean_right);
    }

    frame_headless(&mut game);
    let leaned = outlines_drawn(&mut game);

    let sim = game.sim();
    let player = sim.player();
    let right = lean_offset(player.yaw, 1.0).normalize();
    let upright_volumes = dummy_hit_volumes_of(sim.character_body(), 0);
    assert_eq!(upright.len(), 6);
    assert_eq!(leaned.len(), 6);
    for (slot, volume) in sim.player_hit_volumes().iter().enumerate() {
        let at_rest = corner_bounds(player.position, player.yaw, &upright_volumes[slot]);
        let now = corner_bounds(player.position, player.yaw, volume);
        assert!(outlined(&upright, at_rest), "slot {slot} upright");
        assert!(outlined(&leaned, now), "slot {slot} leaned");
        let slide = ((now.0 + now.1) - (at_rest.0 + at_rest.1)) / 2.0;
        if slot < 4 {
            assert!(slide.dot(right) > 0.05, "slot {slot} slid {slide:?}");
            assert!(!outlined(&leaned, at_rest), "slot {slot} stayed upright");
        } else {
            assert!(outlined(&leaned, at_rest), "the legs stay");
        }
    }
}

#[test]
fn a_picked_row_survives_a_tick_before_it_is_dropped() {
    use crate::inventory::{BODY, INVENTORY};

    let mut game = open_body_screen();
    let mut clock = GameClock::default();
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let (body_at, inventory_at) = (position_of(&game, BODY), position_of(&game, INVENTORY));

    tap_keys(&mut game, &mut ctx, &vec![Key::ArrowRight; body_at]);
    tap_keys(&mut game, &mut ctx, &[Key::Enter]);
    for _ in 0..3 {
        tick_and_frame(&mut game, &mut clock);
    }
    let towards_inventory = keys_while_holding(&game, body_at, inventory_at, 0);
    tap_keys(&mut game, &mut ctx, &towards_inventory);
    tap_keys(&mut game, &mut ctx, &[Key::Enter]);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Move {
            from: Source::BodyCarried(0),
            to: Place::Inventory,
        })
    );
    assert!(matches!(
        game.sim().loadout().inventory(),
        [Item::Magazine(_)]
    ));
}

#[test]
fn after_a_move_the_rows_shift_and_the_next_move_takes_the_next_item() {
    use crate::inventory::{BODY, INVENTORY};

    let (mut game, mut clock) = body_screen_carrying_a_magazine_then_a_rag();
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let before = (row_labels(&game, BODY), row_labels(&game, INVENTORY));

    let focus = move_row(&mut game, &mut ctx, 0, BODY, INVENTORY, 1);
    tick_and_frame(&mut game, &mut clock);
    let between = (row_labels(&game, BODY), row_labels(&game, INVENTORY));
    move_first_row(&mut game, &mut ctx, focus, BODY, INVENTORY);
    tick_and_frame(&mut game, &mut clock);

    assert_eq!((before.0.len(), before.1.len()), (2, 0));
    assert_eq!((between.0.len(), between.1.len()), (1, 1));
    assert_eq!(between.0, ["rag"], "the rag is now the first row");
    assert!(matches!(
        game.sim().loadout().inventory(),
        [Item::Magazine(_), Item::Other(rag)] if rag.id.as_str() == "rag"
    ));
    assert!(row_labels(&game, BODY).is_empty());
}

#[test]
fn a_body_left_behind_keeps_its_list_but_refuses_moves() {
    use crate::inventory::{BODY, INVENTORY};

    let (mut game, mut clock) = body_screen_carrying_a_magazine_then_a_rag();
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let backing_away = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: -1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..90 {
        tick_with(&mut game, &mut clock, &backing_away);
    }
    tick_and_frame(&mut game, &mut clock);
    let before = (row_labels(&game, BODY), row_labels(&game, INVENTORY));
    let loadout = game.sim().loadout().clone();

    move_first_row(&mut game, &mut ctx, 0, BODY, INVENTORY);
    tick_and_frame(&mut game, &mut clock);

    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(before.0.len(), 2, "the body's list is still shown");
    assert_eq!(
        (row_labels(&game, BODY), row_labels(&game, INVENTORY)),
        before
    );
    assert_eq!(game.sim().loadout(), &loadout);
}

#[test]
fn picking_wear_on_a_gear_screen_rig_row_queues_a_wear() {
    use crate::inventory::INVENTORY;

    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.carry.items.insert(
        ItemId::new("rig_five"),
        ItemDef {
            class: ItemClass::Gear,
            kind: ItemKind::Rig(crate::test_support::rig_spec(5)),
            ..crate::test_support::weighing(0.0)
        },
    );
    config.loadout = config.loadout.with_inventory(vec![
        Item::Other(Piece::new(ItemId::new("bandage"))),
        Item::Rig(Piece::new(ItemId::new("rig_five"))),
    ]);
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 1.5)],
        &[Vec3::new(0.0, 0.0, 10.0)],
    );
    let mode = ArenaMode::new(arena, config, wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    assert_eq!(game.screen, Screen::Inventory);
    let inventory_at = position_of(&game, INVENTORY);

    tap_keys(
        &mut game,
        &mut ctx,
        &[vec![Key::ArrowRight; inventory_at], vec![Key::ArrowDown]].concat(),
    );
    open_the_selected_list_and_press(&mut game, &[Key::Enter]);
    let command = game.command();

    assert_eq!(command.inventory, Some(InventoryCommand::Wear { from: 1 }));
}

/// Picks `Load` on the focused magazine row with the keys.
fn pick_load_on_the_focused_row(game: &mut SearchlightGame) {
    open_the_selected_list_and_press(game, &[Key::Enter]);
}

fn gear_keys(game: &mut SearchlightGame, keys: &[Key]) {
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    tap_keys(game, &mut ctx, keys);
}

#[test]
fn picking_load_then_a_box_row_queues_a_load() {
    let (mut game, _clock) = gear_screen_carrying(vec![
        Item::Magazine(mag(30, 0)),
        crate::test_support::ammo_box("test_round", 5),
    ]);

    gear_keys(&mut game, &[Key::ArrowRight]);
    pick_load_on_the_focused_row(&mut game);
    gear_keys(&mut game, &[Key::ArrowLeft, Key::Enter]);
    let command = game.command();

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Load {
            magazine: Source::Inventory(0),
            from: 1,
        })
    );
    assert_eq!(game.stage.status, "");
}

#[test]
fn picking_load_then_a_box_of_another_caliber_says_so_and_queues_nothing() {
    let (mut game, _clock) = gear_screen_carrying(vec![
        Item::Magazine(mag(30, 0)),
        crate::test_support::ammo_box("test_round_other", 5),
    ]);

    gear_keys(&mut game, &[Key::ArrowRight]);
    pick_load_on_the_focused_row(&mut game);
    gear_keys(&mut game, &[Key::ArrowLeft, Key::Enter]);
    let command = game.command();

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "Wrong caliber");
}

/// A game on the gear screen over `config`, with the focus on the inventory list's first row.
fn gear_screen_over(config: crate::sim::SimConfig) -> (SearchlightGame, GameClock) {
    use crate::inventory::INVENTORY;

    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    assert_eq!(game.screen, Screen::Inventory);
    let inventory_at = position_of(&game, INVENTORY);
    tap_keys(&mut game, &mut ctx, &vec![Key::ArrowRight; inventory_at]);
    (game, clock)
}

#[test]
fn dropping_a_magazine_on_the_hands_queues_a_hand_reload() {
    use crate::inventory::{HANDS, INVENTORY};

    let (mut game, _clock) =
        gear_screen_over(config_with_free_slots(0, vec![Item::Magazine(mag(30, 17))]));
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let focus = position_of(&game, INVENTORY);
    assert_eq!(
        list_ids_on_top(&game).and_then(|ids| ids.first().copied()),
        Some(HANDS),
        "the Hands list is first on the gear screen"
    );

    move_first_row(&mut game, &mut ctx, focus, INVENTORY, HANDS);
    let command = game.command();

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::HandReload {
            from: Source::Inventory(0)
        })
    );
    assert_eq!(game.stage.status, "");
}

#[test]
fn dropping_a_bandage_on_the_hands_says_so_and_queues_nothing() {
    use crate::inventory::{HANDS, INVENTORY};

    let bandage = Item::Other(searchlight_rules::Piece::new(
        searchlight_rules::ItemId::new("bandage"),
    ));
    let (mut game, _clock) = gear_screen_over(config_with_free_slots(0, vec![bandage]));
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let focus = position_of(&game, INVENTORY);
    assert_eq!(
        list_ids_on_top(&game).and_then(|ids| ids.first().copied()),
        Some(HANDS),
        "the Hands list is first on the gear screen"
    );

    move_first_row(&mut game, &mut ctx, focus, INVENTORY, HANDS);
    let command = game.command();

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "Not a magazine for this weapon");
}

#[test]
fn picking_put_in_a_slot_queues_a_move_to_the_slots() {
    let (mut game, _clock) =
        gear_screen_over(config_with_free_slots(1, vec![Item::Magazine(mag(30, 17))]));

    open_the_selected_list_and_press(&mut game, &[Key::ArrowDown, Key::Enter]);
    let command = game.command();

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::MagazineSlots,
        })
    );
    assert_eq!(game.stage.status, "");
}

#[test]
fn picking_put_in_a_slot_with_no_free_slot_says_so_and_queues_nothing() {
    let (mut game, _clock) =
        gear_screen_over(config_with_free_slots(0, vec![Item::Magazine(mag(30, 17))]));

    open_the_selected_list_and_press(&mut game, &[Key::ArrowDown, Key::Enter]);
    let command = game.command();

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "No free slot");
}

#[test]
fn picking_equip_on_a_pack_weapon_queues_an_equip() {
    let mut config = knowing_the_submachine_gun(config_with_free_slots(0, vec![]));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
    let (mut game, _clock) = gear_screen_over(config);

    open_the_selected_list_and_press(&mut game, &[Key::Enter]);
    let command = game.command();

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Equip {
            from: Source::Inventory(0),
        })
    );
    assert_eq!(game.stage.status, "");
}

#[test]
fn picking_equip_with_no_free_slot_says_so_and_queues_nothing() {
    let mut config = knowing_the_submachine_gun(config_with_free_slots(0, vec![]));
    config.loadout = config
        .loadout
        .with_secondary(a_submachine_gun())
        .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
    let (mut game, _clock) = gear_screen_over(config);

    open_the_selected_list_and_press(&mut game, &[Key::Enter]);
    let command = game.command();

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "No free slot");
}

#[test]
fn picking_equip_on_a_bodys_weapon_or_a_pack_weapon_on_the_loot_screen_queues_an_equip() {
    let mut config = knowing_the_submachine_gun(weighed_loot_config(1.0, 0.0));
    config.enemy_remains = Remains {
        carried: vec![Item::Weapon(a_submachine_gun())],
        ..Remains::default()
    };
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
    let (mut from_the_body, _clock) = game_looting(config.clone());
    let (mut from_the_pack, _clock) = game_looting(config);

    open_the_selected_list_and_press(&mut from_the_body, &[Key::Enter]);
    gear_keys(&mut from_the_pack, &[Key::ArrowRight]);
    open_the_selected_list_and_press(&mut from_the_pack, &[Key::Enter]);

    assert_eq!(
        from_the_body.command().inventory,
        Some(InventoryCommand::Equip {
            from: Source::BodyCarried(0),
        }),
        "the body's weapon"
    );
    assert_eq!(
        from_the_pack.command().inventory,
        Some(InventoryCommand::Equip {
            from: Source::Inventory(0),
        }),
        "the pack's weapon, on the loot screen's own inventory list"
    );
}

/// A gear-screen game with a free slot and the inventory [box of one round, empty magazine,
/// magazine of 5], the empty one loaded from the box up to the tick that empties the box. No
/// frame follows that tick, so the screen still shows the three old rows while the inventory
/// has two.
fn game_whose_rows_went_stale_when_a_box_emptied() -> (SearchlightGame, GameClock) {
    use crate::test_support::{LOAD_TICKS, ammo_box, with_round_defs};

    let inventory = vec![
        ammo_box("test_round", 1),
        Item::Magazine(mag(30, 0)),
        Item::Magazine(mag(30, 5)),
    ];
    let (mut game, mut clock) =
        gear_screen_over(with_round_defs(config_with_free_slots(1, inventory)));
    gear_keys(&mut game, &[Key::ArrowRight]);
    open_the_selected_list_and_press(&mut game, &[Key::Enter]);
    gear_keys(&mut game, &[Key::ArrowLeft, Key::Enter]);
    for _ in 0..LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    assert_eq!(game.sim().loadout().inventory().len(), 2, "the box emptied");
    (game, clock)
}

#[test]
fn a_hand_reload_picked_on_a_row_that_went_stale_stages_nothing() {
    use crate::inventory::{HANDS, INVENTORY};

    let (mut game, mut clock) = game_whose_rows_went_stale_when_a_box_emptied();
    let steps = position_of(&game, INVENTORY) - position_of(&game, HANDS);

    gear_keys(
        &mut game,
        &[
            vec![Key::Enter],
            vec![Key::ArrowLeft; steps],
            vec![Key::Enter],
        ]
        .concat(),
    );
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(
        command.inventory, None,
        "the old row 0 is not what is there"
    );
    assert_eq!(game.sim().loadout().staged(), None);
}

#[test]
fn a_put_in_a_slot_picked_on_a_row_that_went_stale_moves_nothing() {
    let (mut game, mut clock) = game_whose_rows_went_stale_when_a_box_emptied();
    let before = game.sim().loadout().clone();

    gear_keys(&mut game, &[Key::ArrowRight]);
    open_the_selected_list_and_press(&mut game, &[Key::Enter]);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(
        command.inventory, None,
        "the old row 1 is not what is there"
    );
    assert_eq!(game.sim().loadout(), &before);
}

/// A gear-screen game with a free slot and the inventory [box of one round, empty magazine,
/// magazine of 5]. The magazine of 5 is hand-reloaded, then the empty one is loaded from the
/// box, timed so that on one tick, with no frame after it, the reload finishes (the ejected
/// magazine joins the end of the inventory) and the box empties (it leaves). The inventory
/// is two items long before and after, but the rows after the box have shifted. The focus is
/// on the box's row, the screen still shows [box, empty magazine loading].
fn game_whose_rows_shifted_at_the_same_length() -> (SearchlightGame, GameClock) {
    use crate::inventory::{HANDS, INVENTORY};
    use crate::test_support::{ammo_box, with_round_defs};

    let inventory = vec![
        ammo_box("test_round", 1),
        Item::Magazine(mag(30, 0)),
        Item::Magazine(mag(30, 5)),
    ];
    let (mut game, mut clock) =
        gear_screen_over(with_round_defs(config_with_free_slots(1, inventory)));
    let inventory_at = position_of(&game, INVENTORY);
    let hands_at = position_of(&game, HANDS);
    let hands_to_inventory = inventory_at - hands_at;
    let to_hands = keys_while_holding(&game, inventory_at, hands_at, 2);
    gear_keys(
        &mut game,
        &[
            vec![Key::ArrowRight, Key::ArrowRight, Key::Enter],
            to_hands,
            vec![Key::Enter],
        ]
        .concat(),
    );
    tick_and_frame(&mut game, &mut clock);
    assert!(
        game.sim().loadout().staged().is_some(),
        "the hand reload began"
    );
    for _ in 0..6 {
        tick_and_frame(&mut game, &mut clock);
    }
    gear_keys(&mut game, &vec![Key::ArrowRight; hands_to_inventory]);
    open_the_selected_list_and_press(&mut game, &[Key::Enter, Key::ArrowLeft, Key::Enter]);
    tick_and_frame(&mut game, &mut clock);
    assert!(game.sim().loading().is_some(), "the load began");
    tick_and_frame(&mut game, &mut clock);
    tick_and_frame(&mut game, &mut clock);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let inventory = game.sim().loadout().inventory().to_vec();
    assert_eq!(
        inventory,
        [Item::Magazine(mag(30, 1)), Item::Magazine(mag(30, 29))],
        "the box emptied and the ejected magazine arrived on the same tick"
    );
    (game, clock)
}

#[test]
fn a_put_in_a_slot_picked_after_a_same_length_shift_moves_nothing() {
    let (mut game, mut clock) = game_whose_rows_shifted_at_the_same_length();
    let before = game.sim().loadout().clone();

    gear_keys(&mut game, &[Key::ArrowRight]);
    open_the_selected_list_and_press(&mut game, &[Key::Enter]);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(
        command.inventory, None,
        "the shown row 1 is not the magazine that is there now"
    );
    assert_eq!(game.sim().loadout(), &before);
}

#[test]
fn a_hand_reload_picked_after_a_same_length_shift_stages_nothing() {
    use crate::inventory::{HANDS, INVENTORY};

    let (mut game, mut clock) = game_whose_rows_shifted_at_the_same_length();
    let steps = position_of(&game, INVENTORY) - position_of(&game, HANDS);

    gear_keys(
        &mut game,
        &[
            vec![Key::ArrowRight, Key::Enter],
            vec![Key::ArrowLeft; steps],
            vec![Key::Enter],
        ]
        .concat(),
    );
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(command.inventory, None);
    assert_eq!(game.sim().loadout().staged(), None);
}

#[test]
fn the_hands_row_reads_reloading_while_the_sims_reload_runs() {
    use crate::inventory::HANDS;

    let config = test_config(rifle_from(mag(30, 30)), vec![mag(30, 30)]);
    let (mut game, mut clock) = gear_screen_over(config);
    assert_eq!(
        list_ids_on_top(&game).and_then(|ids| ids.first().copied()),
        Some(HANDS),
        "the Hands list is first on the gear screen"
    );
    let before = row_labels(&game, HANDS);

    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &reload);
    tick_and_frame(&mut game, &mut clock);
    let during = row_labels(&game, HANDS);
    for _ in 0..10 {
        tick_and_frame(&mut game, &mut clock);
    }
    let after = row_labels(&game, HANDS);

    assert_eq!(before.len(), 3, "a row per weapon slot");
    assert!(!before[0].starts_with("Reloading"), "{before:?}");
    assert_eq!(during.len(), 3);
    assert!(during[0].starts_with("Reloading · "), "{during:?}");
    assert!(
        during[1..].iter().all(|row| !row.contains("Reloading")),
        "only the held weapon's row: {during:?}"
    );
    assert!(!after[0].starts_with("Reloading"), "{after:?}");
}

#[test]
fn a_held_load_ends_when_a_box_emptying_shifts_the_rows_under_it() {
    use crate::test_support::{LOAD_TICKS, ammo_box};

    let (mut game, mut clock) = gear_screen_carrying(vec![
        Item::Magazine(mag(30, 0)),
        ammo_box("test_round", 1),
        Item::Magazine(mag(30, 0)),
        Item::Magazine(mag(30, 0)),
        ammo_box("test_round", 5),
    ]);
    gear_keys(&mut game, &[Key::ArrowRight; 2]);
    pick_load_on_the_focused_row(&mut game);
    gear_keys(&mut game, &[Key::ArrowLeft, Key::ArrowLeft, Key::Enter]);
    tick_and_frame(&mut game, &mut clock);
    gear_keys(&mut game, &[Key::ArrowRight; 3]);
    pick_load_on_the_focused_row(&mut game);
    for _ in 0..=LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }
    assert_eq!(game.sim().loadout().inventory().len(), 4, "the box emptied");

    gear_keys(&mut game, &[Key::ArrowRight, Key::Enter]);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    for _ in 0..=2 * LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }

    assert_eq!(command.inventory, None, "the hold on the old row 2 is over");
    let rounds: Vec<u32> = game
        .sim()
        .loadout()
        .inventory()
        .iter()
        .filter_map(|item| match item {
            Item::Magazine(magazine) => Some(magazine.rounds()),
            _ => None,
        })
        .collect();
    assert_eq!(rounds, [1, 0, 0], "no other magazine was loaded");
}

#[test]
fn a_held_load_ends_when_the_box_empties_on_a_tick_with_no_frame_after_it() {
    use crate::test_support::{LOAD_TICKS, ammo_box};

    let (mut game, mut clock) = gear_screen_carrying(vec![
        Item::Magazine(mag(30, 0)),
        ammo_box("test_round", 1),
        Item::Magazine(mag(30, 0)),
        Item::Magazine(mag(30, 5)),
        ammo_box("test_round", 5),
    ]);
    gear_keys(&mut game, &[Key::ArrowRight; 2]);
    pick_load_on_the_focused_row(&mut game);
    gear_keys(&mut game, &[Key::ArrowLeft, Key::ArrowLeft, Key::Enter]);
    tick_and_frame(&mut game, &mut clock);
    gear_keys(&mut game, &[Key::ArrowRight; 3]);
    pick_load_on_the_focused_row(&mut game);
    for _ in 0..LOAD_TICKS - 1 {
        tick_and_frame(&mut game, &mut clock);
    }
    // The emptying tick, with input answered before the next frame refreshes the rows.
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    assert_eq!(game.sim().loadout().inventory().len(), 4, "the box emptied");

    gear_keys(&mut game, &[Key::ArrowRight, Key::Enter]);
    let command = game.command();

    assert!(
        matches!(
            command.inventory,
            None | Some(InventoryCommand::Load {
                magazine: Source::Inventory(1),
                from: 3
            })
        ),
        "the pick on the moved magazine never loads another: got {:?}",
        command.inventory
    );
}

#[test]
fn a_second_move_before_the_command_is_taken_is_dropped() {
    use crate::inventory::{BODY, INVENTORY};

    let (mut game, _clock) = body_screen_carrying_a_magazine_then_a_rag();
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    let (body_at, inventory_at) = (position_of(&game, BODY), position_of(&game, INVENTORY));

    let focus = move_row(&mut game, &mut ctx, 0, BODY, INVENTORY, 1);
    assert_eq!(focus, inventory_at);
    // The second pick is the body's other row, so a kept-last queue would show it.
    let to_body = if body_at > inventory_at {
        Key::ArrowRight
    } else {
        Key::ArrowLeft
    };
    let back = keys_while_holding(&game, body_at, inventory_at, 0);
    tap_keys(&mut game, &mut ctx, &[to_body, Key::ArrowLeft, Key::Enter]);
    tap_keys(&mut game, &mut ctx, &back);
    tap_keys(&mut game, &mut ctx, &[Key::Enter]);
    let first = game.command();
    let second = game.command();

    assert_eq!(
        first.inventory,
        Some(InventoryCommand::Move {
            from: Source::BodyCarried(0),
            to: Place::Inventory,
        }),
        "the first pick stays queued"
    );
    assert_eq!(second.inventory, None, "the second pick was dropped");
}

#[test]
fn outlines_of_a_quarter_turned_enemy_use_its_turned_bounds() {
    let mut game = game_with_a_dummy_and_three_enemies();
    run_hitvolumes(&mut game);

    frame_headless(&mut game);
    let outlines = outlines_drawn(&mut game);

    let sim = game.sim();
    let enemy = sim.enemy_state(1).expect("the enemy lives");
    assert!(
        (enemy.yaw - std::f32::consts::FRAC_PI_2).abs() < 0.05,
        "the enemy faces its waypoint at +X: {}",
        enemy.yaw
    );
    let torso = dummy_hit_volumes_of(sim.character_body(), 0)[1];
    let turned = corner_bounds(enemy.position, enemy.yaw, &torso);
    let unturned = corner_bounds(enemy.position, 0.0, &torso);
    assert!(outlined(&outlines, turned), "the turned torso");
    assert!(!outlined(&outlines, unturned), "the yaw-0 torso");
    assert!(
        (turned.1.x - turned.0.x - (unturned.1.z - unturned.0.z)).abs() < 1e-3,
        "half extents on X and Z swap"
    );
}

#[test]
fn hitvolumes_off_and_on_again_while_paused_removes_and_restores_outlines() {
    let mut game = game_with_a_dummy_and_three_enemies();
    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let playing = outlines_drawn(&mut game).len();
    game.pause();
    assert_eq!(game.screen, Screen::Paused);

    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let off = outlines_drawn(&mut game).len();
    run_hitvolumes(&mut game);
    frame_headless(&mut game);
    let on = outlines_drawn(&mut game).len();

    assert_eq!(playing, 6 * 5);
    assert_eq!(off, 0);
    assert_eq!(on, 6 * 5);
}

/// Where the body's `hold_r` point stands in the world: its hand moved by the point's offset.
fn hold_in_world(models: &crate::fp_body::HeldModels, renderer: &HeldRenderer) -> Affine3A {
    let body = &models.body;
    let hand = body.node("hand_r").expect("hand_r").rest;
    let hold = body.node("hold_r").expect("hold_r").rest;
    bone_in_world(models, renderer, "hand_r") * (hand.inverse() * hold)
}

fn at_identity(instance: &InstanceGpu) -> bool {
    instance.model == Mat4::IDENTITY.to_cols_array_2d()
}

fn placement(instance: &InstanceGpu) -> Affine3A {
    Affine3A::from_mat4(Mat4::from_cols_array_2d(&instance.model))
}

#[test]
fn playing_places_the_player_body_skinned_and_the_rifle_each_frame() {
    let (mut game, models) = held_game();
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let walk = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            yaw_delta: 0.4,
            pitch_delta: 0.2,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..20 {
        tick_with(&mut game, &mut clock, &walk);
    }
    let skinned_meshes = models
        .body
        .meshes()
        .iter()
        .filter(|mesh| mesh.skin.is_some())
        .count();

    for frame in 0..2 {
        held_frame(&mut game, &mut renderer, 1.0);

        assert_eq!(
            renderer.skinned.len(),
            skinned_meshes,
            "frame {frame}: one skinned draw per skinned mesh of the body"
        );
        let joints = models.body.skins()[0].joints.len();
        for draw in &renderer.skinned {
            assert_eq!(draw.palette.len(), joints, "frame {frame}");
            assert!(
                draw.palette
                    .iter()
                    .flatten()
                    .flatten()
                    .all(|v| v.is_finite()),
                "frame {frame}: a palette entry is not finite"
            );
        }
        let (view, _, eye) = renderer.camera.expect("a frame began");
        let forward = view.inverse().transform_vector3(Vec3::NEG_Z);
        let level = Vec3::new(forward.x, 0.0, forward.z);
        let spot = eye - level * crate::tuning::SHIPPED_HELD_BODY.eye_ahead;
        let head = bone_in_world(&models, &renderer, "head").translation;
        assert!(
            (head.x - spot.x).abs() < 1e-3 && (head.z - spot.z).abs() < 1e-3,
            "frame {frame}: the head is at {head:?}, not just behind the camera at {eye:?}"
        );
        let hold = hold_in_world(&models, &renderer);
        let grip = models.rifle.node("grip_r").expect("grip_r").rest;
        let held_rifle = renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .map(placement)
            .find(|placed| (*placed * grip).abs_diff_eq(hold, 1e-3));
        let rifle_at = held_rifle.unwrap_or_else(|| {
            panic!("frame {frame}: no placed mesh has its grip_r on the hand's hold_r {hold:?}")
        });
        let socket = rifle_at * models.rifle.node("magazine").expect("magazine point").rest;
        let attach = models.magazine.node("attach").expect("attach").rest;
        assert!(
            renderer
                .placed
                .iter()
                .filter(|instance| !at_identity(instance))
                .map(placement)
                .any(|placed| (placed * attach).abs_diff_eq(socket, 1e-3)),
            "frame {frame}: no placed mesh has its attach on the rifle's magazine point"
        );
    }
}

/// Where the held rifle's muzzle stands in the world: the placed mesh whose `grip_r` is on the
/// hand's `hold_r`, moved by the muzzle point's offset.
fn muzzle_in_world(models: &crate::fp_body::HeldModels, renderer: &HeldRenderer) -> Vec3 {
    let hold = hold_in_world(models, renderer);
    let grip = models.rifle.node("grip_r").expect("grip_r").rest;
    let muzzle = models.rifle.node("muzzle").expect("muzzle").rest;
    let rifle_at = renderer
        .placed
        .iter()
        .filter(|instance| !at_identity(instance))
        .map(placement)
        .find(|placed| (*placed * grip).abs_diff_eq(hold, 1e-3))
        .expect("a placed mesh has its grip_r on the hand's hold_r");
    (rifle_at * muzzle).translation.into()
}

/// [`held_game`] with `boxes` standing in the arena, the player at the origin facing +Z.
fn observer_game(boxes: &[(Vec3, Vec3)]) -> (SearchlightGame, crate::fp_body::HeldModels) {
    let models = held_models();
    let mode = ArenaMode::without_waves(
        arena_with(boxes, Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![]),
    )
    .with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    (game, models)
}

fn run_observer(game: &mut SearchlightGame) {
    type_into_console(game, "observer");
    game.command();
}

/// The direction the frame's camera looks along.
fn camera_forward(renderer: &HeldRenderer) -> Vec3 {
    let (view, _, _) = renderer.camera.expect("a frame began");
    view.inverse().transform_vector3(Vec3::NEG_Z)
}

/// The camera's eye in the last frame.
fn camera_eye(renderer: &HeldRenderer) -> Vec3 {
    renderer.camera.expect("a frame began").2
}

/// Where a body stands that is turned by the frame's drawn yaw and on the player's feet,
/// with no pin under the camera.
fn unpinned_root(game: &SearchlightGame, renderer: &HeldRenderer) -> Affine3A {
    let forward = camera_forward(renderer);
    let feet = feet_of(game.sim().character_body(), &game.sim().player());
    Affine3A::from_rotation_translation(Quat::from_rotation_y(forward.x.atan2(forward.z)), feet)
}

fn skinned_meshes_of(model: &moho_level::Model) -> usize {
    model
        .meshes()
        .iter()
        .filter(|mesh| mesh.skin.is_some())
        .count()
}

/// Where `model`'s joint `name` stands in the world in `draw`.
fn joint_in_world(model: &moho_level::Model, draw: &HeldSkinned, name: &str) -> Affine3A {
    let node = model
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the body has no node {name}"));
    let skin = &model.skins()[0];
    let joint = skin
        .joints
        .iter()
        .position(|&joint| joint == node)
        .unwrap_or_else(|| panic!("{name} is not a joint"));
    placement(&draw.instance)
        * rows_to_affine(&draw.palette[joint])
        * skin.inverse_binds[joint].inverse()
}

/// Whether every draw in `a` is the draw at the same place in `b`: its root and each joint.
fn same_draws(a: &[HeldSkinned], b: &[HeldSkinned]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            placement(&a.instance).abs_diff_eq(placement(&b.instance), 1e-4)
                && a.palette.len() == b.palette.len()
                && a.palette
                    .iter()
                    .zip(&b.palette)
                    .all(|(a, b)| rows_to_affine(a).abs_diff_eq(rows_to_affine(b), 1e-4))
        })
}

/// Whether `draw`'s joint palette is `animator`'s pose of `model`, joint for joint.
fn palette_is_pose_of(
    model: &moho_level::Model,
    draw: &HeldSkinned,
    animator: &moho_level::anim::Animator,
) -> bool {
    let pose = animator.pose(model);
    let skin = &model.skins()[0];
    draw.palette.len() == skin.joints.len()
        && skin
            .joints
            .iter()
            .zip(&skin.inverse_binds)
            .zip(&draw.palette)
            .all(|((&node, inverse_bind), rows)| {
                rows_to_affine(rows).abs_diff_eq(pose.nodes()[node] * *inverse_bind, 1e-3)
            })
}

#[test]
fn the_observer_command_draws_the_full_body_and_not_the_first_person_body_from_behind() {
    let (mut game, models) = observer_game(&[]);
    let (mut control, _) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    settle(&mut control, &mut control_clock);
    let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
    held_frame(&mut control, &mut first_person, 1.0);
    let pivot = camera_eye(&first_person);

    run_observer(&mut game);
    held_frame(&mut game, &mut renderer, 1.0);

    let forward = camera_forward(&renderer);
    assert!(
        forward.abs_diff_eq(camera_forward(&first_person), 1e-4),
        "the camera looks where the player looks: {forward:?}"
    );
    let eye = camera_eye(&renderer);
    assert!(
        eye.abs_diff_eq(pivot - forward * 3.0, 1e-3),
        "the eye stands 3 m behind {pivot:?} on open ground: {eye:?}"
    );
    let meshes = skinned_meshes_of(&models.full_body);
    assert!(meshes > 0);
    assert_eq!(
        renderer.skinned.len(),
        meshes,
        "one skinned draw per mesh of the full body and none of the first-person body"
    );
    let root = unpinned_root(&game, &renderer);
    let joints = models.full_body.skins()[0].joints.len();
    for draw in &renderer.skinned {
        assert!(
            placement(&draw.instance).abs_diff_eq(root, 1e-3),
            "the body stands at the drawn yaw and the feet, not pinned under the camera"
        );
        assert_eq!(draw.palette.len(), joints, "the full body's skin");
    }
    assert!(
        first_person
            .skinned
            .iter()
            .all(|draw| !placement(&draw.instance).abs_diff_eq(root, 1e-3)),
        "the first-person body is pinned under the camera"
    );
    let hand = joint_in_world(&models.full_body, &renderer.skinned[0], "hand_r");
    let hold = hand
        * (models
            .full_body
            .node("hand_r")
            .expect("hand_r")
            .rest
            .inverse()
            * models.full_body.node("hold_r").expect("hold_r").rest);
    let grip = models.rifle.node("grip_r").expect("grip_r").rest;
    assert!(
        renderer
            .placed
            .iter()
            .any(|instance| (placement(instance) * grip).abs_diff_eq(hold, 1e-3)),
        "no rifle has its grip_r on the full body's hold_r"
    );
}

#[test]
fn the_observer_camera_backed_against_a_wall_stays_clear_of_it() {
    let wall = [(Vec3::new(-5.0, 0.0, -1.5), Vec3::new(5.0, 4.0, -1.0))];
    let (mut game, models) = observer_game(&wall);
    let (mut control, _) = observer_game(&wall);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    settle(&mut control, &mut control_clock);
    let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
    held_frame(&mut control, &mut first_person, 1.0);
    let pivot = camera_eye(&first_person);

    run_observer(&mut game);
    held_frame(&mut game, &mut renderer, 1.0);

    let eye = camera_eye(&renderer);
    assert!(
        eye.z >= -1.0 + 0.2 - 1e-3,
        "the eye is at least the probe's radius off the wall: {eye:?}"
    );
    assert!(eye.z < pivot.z, "the eye stays behind the pivot: {eye:?}");
    assert!(
        (eye.distance(pivot) - 0.8).abs() < 0.02,
        "the wall pulls the eye in to its 0.8 m of free reach: {eye:?} from {pivot:?}"
    );
    assert_eq!(
        renderer.skinned.len(),
        skinned_meshes_of(&models.full_body),
        "the full body, as the wall is not nearer than the minimum"
    );
}

#[test]
fn an_observer_held_at_its_minimum_draws_that_frame_in_first_person() {
    let wall = [(Vec3::new(-5.0, 0.0, -1.0), Vec3::new(5.0, 4.0, -0.45))];
    let (mut game, models) = observer_game(&wall);
    let (mut control, _) = observer_game(&wall);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    settle(&mut control, &mut control_clock);
    let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
    held_frame(&mut control, &mut first_person, 1.0);

    run_observer(&mut game);
    held_frame(&mut game, &mut renderer, 1.0);

    let (view, _, _) = renderer.camera.expect("a frame began");
    let (first_view, _, _) = first_person.camera.expect("a frame began");
    assert!(
        camera_eye(&renderer).abs_diff_eq(camera_eye(&first_person), 1e-4),
        "the camera is at the eye, not in the wall: {:?}",
        camera_eye(&renderer)
    );
    assert!(view.abs_diff_eq(first_view, 1e-4), "the first-person view");
    assert_eq!(
        renderer.skinned.len(),
        skinned_meshes_of(&models.body),
        "the first-person body's meshes"
    );
    assert!(
        same_draws(&renderer.skinned, &first_person.skinned),
        "the frame draws the first-person body"
    );
    let pivot = camera_eye(&first_person);
    let about_face = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            yaw_delta: std::f32::consts::PI,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &about_face);
    held_frame(&mut game, &mut renderer, 1.0);
    assert!(
        (camera_eye(&renderer).distance(pivot) - 3.0).abs() < 0.05,
        "with the wall in front and open ground behind, the observer view was on: {:?}",
        camera_eye(&renderer)
    );
}

/// The commands of the observer session: walk, fire twice, then reload.
fn observer_script(tick: usize) -> SearchlightCommand {
    let firing = tick == 10 || tick == 20;
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: if tick < 30 { 1.0 } else { 0.0 },
            ..moho_physics::CharacterCommand::default()
        },
        fire: firing,
        fire_held: firing,
        reload: tick == 35,
        ..SearchlightCommand::default()
    }
}

/// A game on the range with a dummy 20 m ahead, in the simple hitscan mode.
fn observer_range_game(models: &crate::fp_body::HeldModels) -> SearchlightGame {
    let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
    arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 20.0)];
    let mode = ArenaMode::without_waves(
        Arc::new(arena),
        test_config(rifle_from(mag(30, 30)), vec![]),
    )
    .with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    game.simple = true;
    game
}

#[test]
fn shots_and_sim_state_match_with_the_observer_view_on_and_off() {
    let models = held_models();
    let mut watched = observer_range_game(&models);
    let mut plain = observer_range_game(&models);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut plain_clock = GameClock::new(0.0, 1.0, 1.0);
    let (mut renderer, mut plain_renderer) = (HeldRenderer::default(), HeldRenderer::default());
    run_observer(&mut watched);
    let (mut feedback, mut plain_feedback) = (Vec::new(), Vec::new());

    for tick in 0..60 {
        let command = observer_script(tick);
        tick_with(&mut watched, &mut clock, &command);
        tick_with(&mut plain, &mut plain_clock, &command);
        feedback.extend(watched.mode.drain_feedback());
        plain_feedback.extend(plain.mode.drain_feedback());
        held_frame(&mut watched, &mut renderer, 1.0);
        held_frame(&mut plain, &mut plain_renderer, 1.0);
    }

    assert!(
        plain_feedback
            .iter()
            .any(|feedback| matches!(feedback, Feedback::Hit { .. })),
        "the script never hit the dummy: {plain_feedback:?}"
    );
    assert_eq!(feedback, plain_feedback, "the strikes");
    assert_eq!(watched.sim().player(), plain.sim().player());
    assert_eq!(
        watched.sim().player_kick().to_bits(),
        plain.sim().player_kick().to_bits()
    );
    assert_eq!(watched.sim().player_lean(), plain.sim().player_lean());
    assert!(
        (camera_eye(&renderer).distance(camera_eye(&plain_renderer)) - 3.0).abs() < 0.05,
        "the view really was the observer's: {:?}",
        camera_eye(&renderer)
    );
}

/// Whether every joint of `draw` that is not under `spine_01` is where `animator` poses it: the
/// pelvis and legs, which the rifle's hang never moves.
fn legs_are_pose_of(
    model: &moho_level::Model,
    draw: &HeldSkinned,
    animator: &moho_level::anim::Animator,
) -> bool {
    let pose = animator.pose(model);
    let skin = &model.skins()[0];
    let spine = model
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some("spine_01"))
        .expect("the body has spine_01");
    skin.joints
        .iter()
        .zip(&skin.inverse_binds)
        .zip(&draw.palette)
        .filter(|((node, _), _)| !crate::body::is_under(model, **node, spine))
        .all(|((node, inverse_bind), rows)| {
            rows_to_affine(rows).abs_diff_eq(pose.nodes()[*node] * *inverse_bind, 1e-3)
        })
}

#[test]
fn the_observer_body_plays_the_player_animators_clip() {
    let (mut game, models) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let walk = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..25 {
        tick_with(&mut game, &mut clock, &walk);
    }
    run_observer(&mut game);
    let mut renderer = HeldRenderer::default();

    held_frame(&mut game, &mut renderer, 1.0);

    let animator = game.sim().player_animator().expect("the player animates");
    let idle = crate::fp_body::idle_animator(&models.full_body);
    assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.full_body));
    let root = unpinned_root(&game, &renderer);
    for draw in &renderer.skinned {
        assert!(
            placement(&draw.instance).abs_diff_eq(root, 1e-3),
            "the observer's full body stands at the drawn yaw and the feet"
        );
        assert!(
            legs_are_pose_of(&models.full_body, draw, animator),
            "the pelvis and legs are not the player animator's pose"
        );
        assert!(
            !palette_is_pose_of(&models.full_body, draw, &idle),
            "the player is walking, so the body is not in its idle pose"
        );
    }
}

#[test]
fn a_leaning_observer_view_stands_at_the_orbit_eye_with_the_first_person_roll() {
    let (mut game, _) = observer_game(&[]);
    let (mut control, _) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    settle(&mut control, &mut control_clock);
    let lean = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &lean);
        tick_with(&mut control, &mut control_clock, &lean);
    }
    assert!(game.sim().player_lean().amount() > 0.99);
    let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
    held_frame(&mut control, &mut first_person, 1.0);
    let pivot = camera_eye(&first_person);
    let (first_view, _, _) = first_person.camera.expect("a frame began");

    run_observer(&mut game);
    held_frame(&mut game, &mut renderer, 1.0);

    let (view, _, eye) = renderer.camera.expect("a frame began");
    let placed_at = view.inverse().w_axis.truncate();
    assert!(placed_at.abs_diff_eq(eye, 1e-4), "{placed_at:?} vs {eye:?}");
    assert!((eye.distance(pivot) - 3.0).abs() < 1e-3, "{eye:?}");
    assert!(camera_forward(&renderer).abs_diff_eq(camera_forward(&first_person), 1e-4));
    let up = |view: Mat4| view.inverse().transform_vector3(Vec3::Y);
    assert!(
        (up(first_view).x).abs() > 0.05,
        "the lean rolls the first-person view"
    );
    assert!(up(view).abs_diff_eq(up(first_view), 1e-4), "the same roll");
}

#[test]
fn the_observer_command_prints_its_state_each_time() {
    let (mut game, _) = observer_game(&[]);

    run_observer(&mut game);
    let after_on = console_lines(&game);
    run_observer(&mut game);
    let after_off = console_lines(&game);

    assert_eq!(after_on.last().map(String::as_str), Some("Observer: on"));
    assert_eq!(after_off.last().map(String::as_str), Some("Observer: off"));
}

/// [`held_game`] on the shipped crouch and prone legs.
fn held_game_on_shipped_legs() -> (SearchlightGame, crate::fp_body::HeldModels) {
    let models = held_models();
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config)
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    (game, models)
}

/// Where the held body's `hold_r` is relative to the drawn eye in the frame at `alpha`, and
/// the vertical hold that frame was posed with.
fn grip_from_the_eye(
    game: &SearchlightGame,
    models: &crate::fp_body::HeldModels,
    alpha: f32,
) -> (Vec3, VerticalHold) {
    bone_from_the_eye(game, models, alpha, "hold_r")
}

/// [`grip_from_the_eye`] for the body bone `name`.
fn bone_from_the_eye(
    game: &SearchlightGame,
    models: &crate::fp_body::HeldModels,
    alpha: f32,
    name: &str,
) -> (Vec3, VerticalHold) {
    let (_, drawn) = game.frame_view(alpha);
    let sim = game.sim();
    let animator = sim.player_animator().expect("the player animates");
    let pose = crate::fp_body::frame_pose(
        &models.body,
        animator,
        &drawn,
        sim.held_body_tuning(),
        &sim.lean_view_tuning(),
    );
    let hold_r = models
        .body
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the body has {name}"));
    let at = Vec3::from(pose.world(hold_r).translation);
    (at - drawn.eye, drawn.hold)
}

#[test]
fn the_rifle_stays_under_the_eye_on_every_tick_of_a_crouch_a_prone_leg_and_a_rise() {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let (standing, standing_hold) = grip_from_the_eye(&game, &models, 1.0);
    assert_eq!(standing_hold, VerticalHold::Floor);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let prone = SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    };
    let idle = SearchlightCommand::default();
    let legs = [
        (&crouch, 30, VerticalHold::Eye { lift: 0.0 }),
        (&prone, 70, VerticalHold::Eye { lift: 0.02 }),
        (&prone, 90, VerticalHold::Floor),
    ];
    let mut stances = BTreeSet::new();
    let mut was_settled_standing = true;

    for (press, ticks, settled) in legs {
        for tick in 0..ticks {
            tick_with(&mut game, &mut clock, if tick == 0 { press } else { &idle });
            let state = game.sim().player();
            let settled_standing = state.from == moho_physics::Stance::Stand
                && state.stance == moho_physics::Stance::Stand;
            // The tick the pin flips to Floor: the drawn eye at alpha 0 still lags by a tick's
            // rise, the settle pop the spec accepts, so this tick alone gets a looser bound.
            let settle_tick = settled_standing && !was_settled_standing;
            was_settled_standing = settled_standing;
            let bound = if settle_tick { 0.05 } else { 0.03 };
            stances.insert(format!("{:?} to {:?}", state.from, state.stance));

            if tick == ticks - 1 {
                assert_eq!(
                    grip_from_the_eye(&game, &models, 0.5).1,
                    settled,
                    "the leg ends settled"
                );
            }

            for alpha in [0.0, 0.5] {
                let (grip, hold) = grip_from_the_eye(&game, &models, alpha);

                let lift = match hold {
                    VerticalHold::Floor => {
                        assert!(
                            settled_standing,
                            "tick {tick}: {state:?} is pinned to the floor"
                        );
                        0.0
                    }
                    VerticalHold::Eye { lift } => lift,
                };
                assert!(
                    settled_standing || matches!(hold, VerticalHold::Eye { .. }),
                    "tick {tick}: {state:?} is not pinned to the eye"
                );
                assert!(
                    grip.y < 0.0,
                    "tick {tick}, alpha {alpha}: the grip is at {grip:?}"
                );
                let expected = standing + Vec3::Y * lift;
                assert!(
                    grip.distance(expected) < bound,
                    "tick {tick}, alpha {alpha}, {state:?}: the grip is {grip:?} from the eye, standing plus lift and head gap is {expected:?}"
                );
            }
        }
    }

    let state = game.sim().player();
    assert_eq!(state.stance, moho_physics::Stance::Stand, "the rise ended");
    assert!(
        stances.contains("Crouch to Prone"),
        "the run went from crouched to prone: {stances:?}"
    );
}

#[test]
fn the_observer_body_is_drawn_by_the_shoulder_rule_at_the_players_pitch_and_lean() {
    let (mut game, models) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let look_down_leaning = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            pitch_delta: -0.5,
            ..moho_physics::CharacterCommand::default()
        },
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &look_down_leaning);
    }
    let hold = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &hold);
    }
    assert!(game.sim().player_lean().amount() > 0.99);
    run_observer(&mut game);
    let mut renderer = HeldRenderer::default();

    held_frame(&mut game, &mut renderer, 1.0);

    let forward = camera_forward(&renderer);
    let sim = game.sim();
    let drawn = Drawn {
        yaw: forward.x.atan2(forward.z),
        pitch: forward.y.clamp(-1.0, 1.0).asin(),
        eye: sim.player_eye(),
        feet: Vec3::ZERO,
        lean: sim.player_lean(),
        hold: VerticalHold::Floor,
    };
    assert!(drawn.pitch < -0.3, "the player looks down: {}", drawn.pitch);
    let animator = sim.player_animator().expect("the player animates");
    let pose = sim.held_pose();
    let nodes = crate::fp_body::drawn_nodes_anchored(
        &models.full_body,
        animator,
        &drawn,
        (sim.held_body_tuning(), &sim.lean_view_tuning()),
        None,
        crate::fp_body::Hang {
            pose: &pose,
            anchor: crate::fp_body::Anchor::Shoulder,
            raised: sim.held_raised(),
            work: None,
        },
    );
    let skin = &models.full_body.skins()[0];
    assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.full_body));
    for draw in &renderer.skinned {
        assert_eq!(draw.palette.len(), skin.joints.len());
        for ((&node, inverse_bind), rows) in skin
            .joints
            .iter()
            .zip(&skin.inverse_binds)
            .zip(&draw.palette)
        {
            assert!(
                rows_to_affine(rows).abs_diff_eq(nodes[node] * *inverse_bind, 1e-3),
                "joint node {node} is not the pitched and leaned pose"
            );
        }
        assert!(
            !palette_is_pose_of(&models.full_body, draw, animator),
            "the palette is the animator's raw pose"
        );
    }
}

/// Whether each skinned draw of the frame is the observer's full body (at the unpinned
/// root) and not the first-person body, as `(full body draws, other draws)`.
fn body_sets(game: &SearchlightGame, renderer: &HeldRenderer) -> (usize, usize) {
    let root = unpinned_root(game, renderer);
    let full = renderer
        .skinned
        .iter()
        .filter(|draw| {
            // A low observer body is lowered until its sole is on the floor, so only the yaw and
            // the horizontal place of the feet say which body it is.
            let placed = placement(&draw.instance);
            placed.matrix3.abs_diff_eq(root.matrix3, 1e-3)
                && (placed.translation.x - root.translation.x).abs() < 1e-3
                && (placed.translation.z - root.translation.z).abs() < 1e-3
        })
        .count();
    (full, renderer.skinned.len() - full)
}

#[test]
fn toggling_the_observer_across_frames_places_exactly_one_body_set_per_frame() {
    let (mut game, models) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let meshes = skinned_meshes_of(&models.full_body);
    let mut renderer = HeldRenderer::default();

    for (frame, observing) in [false, true, true, false, true, false]
        .into_iter()
        .enumerate()
    {
        if frame > 0 && observing != (body_sets(&game, &renderer).0 > 0) {
            run_observer(&mut game);
        }
        held_frame(&mut game, &mut renderer, 1.0);

        let (full, other) = body_sets(&game, &renderer);
        let expected = if observing { (meshes, 0) } else { (0, meshes) };
        assert_eq!((full, other), expected, "frame {frame}");
    }
}

#[test]
fn an_observer_view_of_a_dead_or_crouched_player_draws_one_body_and_does_not_panic() {
    let (mut crouched, models) = observer_game(&[]);
    let (mut dead, _) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut crouched, &mut clock);
    settle(&mut dead, &mut clock);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut crouched, &mut clock, &crouch);
    for _ in 0..90 {
        tick_with(&mut crouched, &mut clock, &SearchlightCommand::default());
    }
    assert!(!crouched.sim().is_standing());
    dead.mode.sim_mut().kill_player();
    assert!(dead.sim().player_body().is_dead());
    let meshes = skinned_meshes_of(&models.full_body);

    for (name, game) in [("crouched", &mut crouched), ("dead", &mut dead)] {
        let mut renderer = HeldRenderer::default();
        held_frame(game, &mut renderer, 1.0);
        let first_person = renderer.skinned.len();
        run_observer(game);
        held_frame(game, &mut renderer, 1.0);

        let (full, other) = body_sets(game, &renderer);
        assert_eq!(
            (full, other),
            (meshes, 0),
            "{name}: the observer draws the full body only (first person drew {first_person})"
        );
        run_observer(game);
        held_frame(game, &mut renderer, 1.0);
        assert_eq!(
            body_sets(game, &renderer).0,
            0,
            "{name}: back in first person"
        );
    }
}

#[test]
fn running_observer_again_restores_the_first_person_camera_and_body() {
    let (mut game, models) = observer_game(&[]);
    let (mut control, _) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    settle(&mut control, &mut control_clock);
    let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
    held_frame(&mut control, &mut first_person, 1.0);
    run_observer(&mut game);
    held_frame(&mut game, &mut renderer, 1.0);
    assert!(
        (camera_eye(&renderer).distance(camera_eye(&first_person)) - 3.0).abs() < 1e-3,
        "the observer view was on: {:?}",
        camera_eye(&renderer)
    );

    run_observer(&mut game);
    held_frame(&mut game, &mut renderer, 1.0);

    assert!(
        camera_eye(&renderer).abs_diff_eq(camera_eye(&first_person), 1e-4),
        "the camera is back at the eye: {:?}",
        camera_eye(&renderer)
    );
    assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.body));
    assert!(
        same_draws(&renderer.skinned, &first_person.skinned),
        "the first-person body is drawn again"
    );
}

/// [`held_game`] with the shipped crouch and prone legs.
fn held_prone_game() -> SearchlightGame {
    let models = held_models();
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config)
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models)
}

#[test]
fn a_prone_full_lean_rolls_the_drawn_rifle_by_the_prone_roll() {
    // The body's idle animation moves the rifle with time, so the leaned rifle is compared
    // with a control that takes the same ticks and never leans.
    let mut leaning = held_prone_game();
    let mut control = held_prone_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    let lie_down = SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    };
    let lean_right = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    tick_with(&mut leaning, &mut clock, &lie_down);
    tick_with(&mut control, &mut control_clock, &lie_down);
    for _ in 0..120 {
        tick_with(&mut leaning, &mut clock, &SearchlightCommand::default());
        tick_with(
            &mut control,
            &mut control_clock,
            &SearchlightCommand::default(),
        );
    }
    for _ in 0..30 {
        tick_with(&mut leaning, &mut clock, &lean_right);
        tick_with(
            &mut control,
            &mut control_clock,
            &SearchlightCommand::default(),
        );
    }
    assert_eq!(leaning.sim().player().stance, moho_physics::Stance::Prone);
    assert!(leaning.sim().player_lean().amount() > 0.99);
    let mut renderer = HeldRenderer::default();
    let mut control_renderer = HeldRenderer::default();

    held_frame(&mut leaning, &mut renderer, 1.0);
    held_frame(&mut control, &mut control_renderer, 1.0);

    let placements = |renderer: &HeldRenderer| -> Vec<Affine3A> {
        renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .map(placement)
            .collect()
    };
    let (leaned, level) = (placements(&renderer), placements(&control_renderer));
    assert!(
        leaned.len() >= 2 && leaned.len() == level.len(),
        "the rifle and magazine are placed in both: {} and {}",
        leaned.len(),
        level.len()
    );
    for (index, (leaned, level)) in leaned.iter().zip(&level).enumerate() {
        let (_, leaned_turn, _) = leaned.to_scale_rotation_translation();
        let (_, level_turn, _) = level.to_scale_rotation_translation();
        let rolled = leaned_turn.angle_between(level_turn);
        assert!(
            (rolled - 6.0_f32.to_radians()).abs() < 0.3_f32.to_radians(),
            "placed mesh {index} rolled {} degrees with the lean, the view rolls 6",
            rolled.to_degrees()
        );
    }
}

#[test]
fn a_shot_raises_the_drawn_rifle_and_it_settles_back() {
    // The body's idle animation moves the rifle with time, so the shot rifle is compared with
    // a control that takes the same ticks and never fires.
    let (mut game, models) = held_game();
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let (mut control, control_models) = held_game();
    let mut control_renderer = HeldRenderer::default();
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    let idle = SearchlightCommand::default();
    let fire = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    for _ in 0..5 {
        tick_with(&mut game, &mut clock, &idle);
        tick_with(&mut control, &mut control_clock, &idle);
    }

    tick_with(&mut game, &mut clock, &fire);
    tick_with(&mut control, &mut control_clock, &idle);
    held_frame(&mut game, &mut renderer, 1.0);
    held_frame(&mut control, &mut control_renderer, 1.0);
    let kicked = muzzle_in_world(&models, &renderer);
    let level = muzzle_in_world(&control_models, &control_renderer);

    assert!(game.sim().player_kick() > 0.0, "the shot kicked the view");
    assert!(
        kicked.y > level.y + 1e-3,
        "the rifle did not rise with the view: {level:?} without a shot, {kicked:?} after one"
    );
    let settle = (test_config(rifle_from(mag(30, 5)), vec![])
        .accuracy
        .settle_seconds
        * 60.0)
        .ceil() as usize
        + 2;
    for _ in 0..settle {
        tick_with(&mut game, &mut clock, &idle);
        tick_with(&mut control, &mut control_clock, &idle);
    }
    held_frame(&mut game, &mut renderer, 1.0);
    held_frame(&mut control, &mut control_renderer, 1.0);
    let settled = muzzle_in_world(&models, &renderer);
    let unshot = muzzle_in_world(&control_models, &control_renderer);
    assert!(
        settled.distance(unshot) < 1e-4,
        "the rifle did not settle back: {unshot:?} without a shot, {settled:?} after one"
    );
}

/// The streaks among the last frame's unshadowed instances, the marks left out.
fn held_streaks(renderer: &HeldRenderer) -> Vec<InstanceGpu> {
    renderer
        .tracers
        .iter()
        .filter(|instance| !is_mark(instance))
        .copied()
        .collect()
}

/// Where the drawn rifle's muzzle is: the placed mesh with the magazine in its socket, moved
/// by the muzzle point's offset. Works with the body undrawn, as when crouched.
fn drawn_muzzle_of(models: &crate::fp_body::HeldModels, renderer: &HeldRenderer) -> Vec3 {
    let socket = models.rifle.node("magazine").expect("magazine point").rest;
    let attach = models.magazine.node("attach").expect("attach").rest;
    let muzzle = models.rifle.node("muzzle").expect("muzzle").rest;
    let placed: Vec<Affine3A> = renderer
        .placed
        .iter()
        .filter(|instance| !at_identity(instance))
        .map(placement)
        .collect();
    let rifle = placed
        .iter()
        .find(|rifle| {
            placed
                .iter()
                .any(|magazine| (*magazine * attach).abs_diff_eq(**rifle * socket, 1e-3))
        })
        .expect("a placed mesh holds the magazine in its socket");
    (*rifle * muzzle).translation.into()
}

fn only_streak(renderer: &HeldRenderer) -> InstanceGpu {
    let streaks = held_streaks(renderer);
    let [streak] = streaks.as_slice() else {
        panic!("{} streaks drawn", streaks.len());
    };
    *streak
}

/// Settles `game`, runs `ticks` ticks of `before`, then one tick of `before` with the trigger
/// pulled, and draws a frame at alpha 0.5. Returns the sim's launch point of the round.
fn fire_after(
    game: &mut SearchlightGame,
    clock: &mut GameClock,
    renderer: &mut HeldRenderer,
    before: &SearchlightCommand,
    ticks: usize,
) -> Vec3 {
    for _ in 0..ticks {
        tick_with(game, clock, before);
    }
    let firing = SearchlightCommand {
        fire: true,
        ..*before
    };
    tick_with(game, clock, &firing);
    let &[trace] = game.sim().round_traces() else {
        panic!("expected one trace: {:?}", game.sim().round_traces());
    };
    held_frame(game, renderer, 0.5);
    trace.from
}

#[test]
fn a_fresh_rounds_streak_starts_at_the_drawn_muzzle() {
    let (mut game, models) = held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);

    fire_after(
        &mut game,
        &mut clock,
        &mut renderer,
        &SearchlightCommand::default(),
        0,
    );

    let streak = only_streak(&renderer);
    let muzzle = drawn_muzzle_of(&models, &renderer);
    let heading = column(&streak, 0).normalize();
    assert!(
        tracer_back_end(&streak).distance(muzzle) < 1e-2,
        "the back end is at {}, the drawn muzzle at {muzzle}",
        tracer_back_end(&streak)
    );
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    for alpha in [0.0, 0.1, 0.5, 1.0] {
        held_frame(&mut game, &mut renderer, alpha);

        let streak = only_streak(&renderer);
        let muzzle = drawn_muzzle_of(&models, &renderer);
        let behind = (tracer_back_end(&streak) - muzzle).dot(heading);
        assert!(
            behind >= -1e-2,
            "alpha {alpha}: the streak reaches {} m behind the drawn muzzle",
            -behind
        );
    }
}

#[test]
fn strafing_the_tracer_leaves_from_the_drawn_barrel_end() {
    let (mut game, models) = held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    let strafe = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            right: -1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };

    let launch = fire_after(&mut game, &mut clock, &mut renderer, &strafe, 30);

    let streak = only_streak(&renderer);
    let muzzle = muzzle_in_world(&models, &renderer);
    assert!(
        drawn_muzzle_of(&models, &renderer).distance(muzzle) < 1e-3,
        "the test's own muzzle finder disagrees with the held body's hand"
    );
    assert!(
        launch.distance(muzzle) > 1e-2,
        "the sim fires from {launch}, which is already the drawn muzzle {muzzle}"
    );
    assert!(
        tracer_back_end(&streak).distance(muzzle) < 1e-2,
        "the back end is at {}, the drawn barrel end at {muzzle}",
        tracer_back_end(&streak)
    );
}

#[test]
fn in_observer_view_a_fresh_rounds_back_end_is_at_the_launch_point() {
    let (mut game, _) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    run_observer(&mut game);
    let strafe = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            right: -1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };

    let launch = fire_after(&mut game, &mut clock, &mut renderer, &strafe, 30);

    let eye = game.sim().player_eye();
    assert!(
        camera_eye(&renderer).distance(eye) > 1.0,
        "the view is not orbiting the player"
    );
    let streak = only_streak(&renderer);
    assert!(
        tracer_back_end(&streak).distance(launch) < 1e-3,
        "the back end is at {}, not the launch point {launch}",
        tracer_back_end(&streak)
    );
}

#[test]
fn crouched_and_leaning_the_tracer_leaves_from_the_drawn_barrel_end() {
    let (mut game, models) = crouching_held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &crouch);
    for _ in 0..40 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    let lean = SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };

    fire_after(&mut game, &mut clock, &mut renderer, &lean, 30);

    assert!(!game.sim().is_standing(), "the player is crouched");
    assert!(game.sim().player_lean().amount() > 0.99, "the player leans");
    let streak = only_streak(&renderer);
    let muzzle = drawn_muzzle_of(&models, &renderer);
    assert!(
        tracer_back_end(&streak).distance(muzzle) < 1e-2,
        "the back end is at {}, the drawn barrel end at {muzzle}",
        tracer_back_end(&streak)
    );
}

/// The ticks the run of [`the_frame_rate_does_not_change_where_rounds_strike`] plays.
const FRAME_RATE_RUN_TICKS: usize = 60;

/// Plays [`FRAME_RATE_RUN_TICKS`] ticks of a strafing player firing at a wall, drawing frames at
/// `fps` a second between them, and returns where each round struck, by tick and round id.
fn strikes_at(fps: usize) -> Vec<(usize, u32, Vec3)> {
    let wall = (Vec3::new(-8.0, 0.0, 20.0), Vec3::new(8.0, 4.0, 20.2));
    let (mut game, _) = observer_game(&[wall]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    let strafe_and_fire = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            right: -1.0,
            ..moho_physics::CharacterCommand::default()
        },
        fire: true,
        ..SearchlightCommand::default()
    };
    let mut strikes = Vec::new();
    for tick in 0..FRAME_RATE_RUN_TICKS {
        tick_with(&mut game, &mut clock, &strafe_and_fire);
        for trace in game.sim().round_traces().iter().filter(|trace| trace.ended) {
            strikes.push((tick, trace.id, trace.to));
        }
        let frames = (tick + 1) * fps / 60 - tick * fps / 60;
        for _ in 0..frames {
            held_frame(&mut game, &mut renderer, 0.5);
        }
    }
    strikes
}

#[test]
fn the_frame_rate_does_not_change_where_rounds_strike() {
    let slow = strikes_at(30);
    let fast = strikes_at(144);

    assert!(
        slow.len() >= 2,
        "the run struck the wall {} times",
        slow.len()
    );
    assert_eq!(slow, fast);
}

#[test]
fn a_pending_look_down_lowers_the_drawn_rifle_hand_before_any_tick() {
    let (mut game, models) = held_game();
    game.input_mut()
        .set_look(moho_input::action_map::LookSettings {
            look_per_count: 0.002,
            smoothing: false,
            invert_y: false,
            acceleration: 0.0,
        });
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
    let mut renderer = HeldRenderer::default();
    held_frame(&mut game, &mut renderer, 0.5);
    let level = hold_in_world(&models, &renderer).translation.y;
    let player = game.sim().player();

    mouse(&mut game, 0.0, 200.0);
    held_frame(&mut game, &mut renderer, 0.5);

    let lowered = hold_in_world(&models, &renderer).translation.y;
    assert!(
        lowered < level - 0.02,
        "the hand is at {lowered} after looking down, {level} before"
    );
    assert_eq!(game.sim().player(), player, "no tick ran");
}

/// [`held_game`] with the shipped 18-tick crouch leg.
fn crouching_held_game() -> (SearchlightGame, crate::fp_body::HeldModels) {
    let models = held_models();
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config)
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    (game, models)
}

#[test]
fn the_first_person_body_is_drawn_while_the_player_crouches_and_rises() {
    let (mut game, models) = crouching_held_game();
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let idle = SearchlightCommand::default();
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let skinned_meshes = models
        .body
        .meshes()
        .iter()
        .filter(|mesh| mesh.skin.is_some())
        .count();
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &idle);
    }
    held_frame(&mut game, &mut renderer, 1.0);
    let drawn_standing = renderer.skinned.len();
    // (the command, ticks of it) for a crouch, a rest, a stand and a rest.
    let script = [(&crouch, 1), (&idle, 40), (&crouch, 1), (&idle, 40)];
    let mut seen = Vec::new();

    for (command, ticks) in script {
        for _ in 0..ticks {
            tick_with(&mut game, &mut clock, command);
            held_frame(&mut game, &mut renderer, 1.0);
            let state = game.sim().player();
            let standing = state.stance == moho_physics::Stance::Stand
                && state.from == moho_physics::Stance::Stand;
            seen.push((standing, renderer.skinned.len(), state.stance));
        }
    }

    assert_eq!(
        drawn_standing, skinned_meshes,
        "the standing player's body is drawn"
    );
    assert!(skinned_meshes > 0, "the body has skinned meshes");
    for (tick, (standing, drawn, stance)) in seen.iter().enumerate() {
        assert_eq!(
            *drawn, skinned_meshes,
            "tick {tick}: {drawn} skinned draws with the player {stance:?}, standing {standing}"
        );
    }
    assert!(
        seen.iter().any(|(standing, _, _)| !standing),
        "the player never left standing"
    );
    assert!(
        !seen[0].0 && seen.last().is_some_and(|(standing, _, _)| *standing),
        "the first tick of the crouch is not standing and the script ends standing"
    );
}

#[test]
fn a_crouched_player_still_sees_the_rifle_and_magazine_near_the_eye() {
    let (mut game, models) = crouching_held_game();
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let held_meshes = models.rifle.meshes().len() + models.magazine.meshes().len();
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    tick_with(&mut game, &mut clock, &crouch);
    for _ in 0..40 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }

    held_frame(&mut game, &mut renderer, 1.0);

    assert!(!game.sim().is_standing(), "the player is crouched");
    assert_eq!(
        renderer.skinned.len(),
        skinned_meshes_of(&models.body),
        "the crouched body is drawn"
    );
    let (_, _, eye) = renderer.camera.expect("a frame began");
    let held: Vec<Vec3> = renderer
        .placed
        .iter()
        .filter(|instance| !at_identity(instance))
        .map(|instance| Vec3::from(placement(instance).translation))
        .collect();
    assert_eq!(
        held.len(),
        held_meshes,
        "one placement per rifle and magazine mesh"
    );
    assert!(
        held.iter().all(|at| at.distance(eye) < 1.0),
        "the rifle and magazine are not by the crouched eye {eye:?}: {held:?}"
    );
}

#[test]
fn an_interrupted_reload_draws_no_magazine_in_the_rifle_or_the_hand() {
    use searchlight_rules::Stage;

    let models = held_models();
    let mode = ArenaMode::without_waves(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![mag(30, 30)]),
    )
    .with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let idle = SearchlightCommand::default();
    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    let sprint = SearchlightCommand {
        sprint: true,
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let drawn = |renderer: &HeldRenderer| {
        renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .count()
    };
    for _ in 0..5 {
        tick_with(&mut game, &mut clock, &idle);
    }
    held_frame(&mut game, &mut renderer, 1.0);
    let loaded = drawn(&renderer);

    tick_with(&mut game, &mut clock, &reload);
    let mut ticks = 0;
    while game.sim().reload_view().map(|view| view.stage) != Some(Stage::Seat) {
        tick_with(&mut game, &mut clock, &idle);
        ticks += 1;
        assert!(ticks < 600, "the reload never reached the seat stage");
    }
    held_frame(&mut game, &mut renderer, 1.0);
    let seating = drawn(&renderer);
    assert!(
        game.sim().rifle().magazine().is_none(),
        "the old magazine is out of the rifle"
    );
    tick_with(&mut game, &mut clock, &sprint);
    held_frame(&mut game, &mut renderer, 1.0);
    let interrupted = drawn(&renderer);

    let magazine_meshes = models.magazine.meshes().len();
    assert!(magazine_meshes > 0, "the magazine has meshes");
    assert!(!game.sim().is_reloading(), "the sprint stopped the reload");
    assert_eq!(game.sim().rifle().magazine(), None, "the well is empty");
    assert_eq!(
        seating, loaded,
        "the new magazine is drawn in the hand while it seats"
    );
    assert_eq!(
        interrupted,
        loaded - magazine_meshes,
        "no magazine is drawn once the reload is cut: {loaded} meshes with one, {interrupted} after"
    );
}

#[test]
fn an_interrupted_reload_draws_no_magazine_in_the_observer_view() {
    use searchlight_rules::Stage;

    let models = held_models();
    let mode = ArenaMode::without_waves(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![mag(30, 30)]),
    )
    .with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let idle = SearchlightCommand::default();
    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    let sprint = SearchlightCommand {
        sprint: true,
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let drawn = |renderer: &HeldRenderer| {
        renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .count()
    };
    run_observer(&mut game);
    for _ in 0..5 {
        tick_with(&mut game, &mut clock, &idle);
    }
    held_frame(&mut game, &mut renderer, 1.0);
    let loaded = drawn(&renderer);

    tick_with(&mut game, &mut clock, &reload);
    let mut ticks = 0;
    while game.sim().reload_view().map(|view| view.stage) != Some(Stage::Seat) {
        tick_with(&mut game, &mut clock, &idle);
        ticks += 1;
        assert!(ticks < 600, "the reload never reached the seat stage");
    }
    tick_with(&mut game, &mut clock, &sprint);
    held_frame(&mut game, &mut renderer, 1.0);
    let interrupted = drawn(&renderer);

    let magazine_meshes = models.magazine.meshes().len();
    assert!(magazine_meshes > 0, "the magazine has meshes");
    assert!(
        loaded >= magazine_meshes,
        "the observer view draws the rifle and magazine: {loaded} placed"
    );
    assert!(!game.sim().is_reloading(), "the sprint stopped the reload");
    assert_eq!(game.sim().rifle().magazine(), None, "the well is empty");
    assert_eq!(
        interrupted,
        loaded - magazine_meshes,
        "no magazine is drawn in the observer view once the reload is cut: {loaded} meshes with one, {interrupted} after"
    );
}

#[test]
fn restarting_while_crouched_draws_the_first_person_body_again() {
    let (mut game, models) = crouching_held_game();
    let mut renderer = HeldRenderer::default();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let skinned_meshes = models
        .body
        .meshes()
        .iter()
        .filter(|mesh| mesh.skin.is_some())
        .count();
    for _ in 0..30 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    tick_with(&mut game, &mut clock, &crouch);
    for _ in 0..40 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    held_frame(&mut game, &mut renderer, 1.0);
    let drawn_crouched = renderer.skinned.len();
    game.mode.sim_mut().kill_player();

    tick_with(&mut game, &mut clock, &restart_command());
    held_frame(&mut game, &mut renderer, 1.0);

    assert_eq!(drawn_crouched, skinned_meshes, "the crouched body is drawn");
    assert!(
        game.sim().is_standing(),
        "the restarted player should stand"
    );
    assert_eq!(
        renderer.skinned.len(),
        skinned_meshes,
        "the restarted standing player's body is drawn"
    );
}

/// How far the drawn feet may be from the floor at y = 0, in metres: the engine's measured rest
/// gap is within 0.26 to 0.38 mm of the skin.
const FEET_TOLERANCE: f32 = 5e-4;

/// Ticks `game` pressing `press` on the first tick and nothing after, `ticks` in all.
fn press_and_wait(
    game: &mut SearchlightGame,
    clock: &mut GameClock,
    press: &SearchlightCommand,
    ticks: usize,
) {
    for tick in 0..ticks {
        let command = if tick == 0 {
            *press
        } else {
            SearchlightCommand::default()
        };
        tick_with(game, clock, &command);
    }
}

#[test]
fn the_drawn_feet_are_on_the_floor_in_every_stance() {
    let (mut game, _) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let prone = SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    };
    let mut drawn = vec![(moho_physics::Stance::Stand, game.frame_view(1.0).1.feet)];

    press_and_wait(&mut game, &mut clock, &crouch, 60);
    drawn.push((game.sim().player().stance, game.frame_view(1.0).1.feet));
    press_and_wait(&mut game, &mut clock, &prone, 120);
    drawn.push((game.sim().player().stance, game.frame_view(1.0).1.feet));

    let stances = [
        moho_physics::Stance::Stand,
        moho_physics::Stance::Crouch,
        moho_physics::Stance::Prone,
    ];
    for ((stance, feet), wanted) in drawn.into_iter().zip(stances) {
        assert_eq!(stance, wanted, "the player never came to rest");
        assert!(
            feet.y.abs() < FEET_TOLERANCE,
            "{stance:?}: the drawn feet are {} m off the floor",
            feet.y
        );
    }
}

#[test]
fn the_drawn_feet_stay_on_the_floor_between_ticks_through_a_stance_change() {
    let (mut game, _) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let prone = SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    };

    for (leg, press, ticks) in [("crouch", &crouch, 30), ("prone", &prone, 70)] {
        for tick in 0..ticks {
            let command = if tick == 0 {
                *press
            } else {
                SearchlightCommand::default()
            };
            tick_with(&mut game, &mut clock, &command);

            for alpha in [0.0, 0.5, 1.0] {
                let feet = game.frame_view(alpha).1.feet;
                assert!(
                    feet.y.abs() < FEET_TOLERANCE,
                    "{leg} leg, tick {tick}, alpha {alpha}: the drawn feet are {} m off the floor",
                    feet.y
                );
            }
        }
    }

    assert_eq!(game.sim().player().stance, moho_physics::Stance::Prone);
}

/// A game settled on the floor, its rifle lowered to low-ready when `lowered`, drawn in a frame at
/// the end of the last tick, with the observer body when `observing`.
fn low_ready_frame(lowered: bool, observing: bool) -> (HeldRenderer, crate::fp_body::HeldModels) {
    let (mut game, models) = observer_game(&[]);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    if lowered {
        let lower = SearchlightCommand {
            low_ready: Some(searchlight_rules::prelude::CarryRequest::Lower),
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &lower);
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        assert_ne!(
            game.sim().held_pose(),
            crate::held_pose::HeldPose::SHOULDERED,
            "the sim lowered the rifle"
        );
    }
    if observing {
        run_observer(&mut game);
    }
    let mut renderer = HeldRenderer::default();
    held_frame(&mut game, &mut renderer, 1.0);
    (renderer, models)
}

#[test]
fn the_first_person_body_draws_both_hands_where_the_sim_holds_the_lowered_rifle() {
    let (lowered, models) = low_ready_frame(true, false);
    let (shouldered, _) = low_ready_frame(false, false);

    for hand in ["hand_l", "hand_r"] {
        let down = joint_in_world(&models.body, &lowered.skinned[0], hand);
        let up = joint_in_world(&models.body, &shouldered.skinned[0], hand);

        let moved = Vec3::from(down.translation).distance(Vec3::from(up.translation));
        assert!(
            moved > 0.03,
            "the first-person {hand} is only {moved} m from where the shouldered rifle has it"
        );
    }
}

#[test]
fn the_observer_body_draws_both_hands_where_the_sim_holds_the_lowered_rifle() {
    let (lowered, models) = low_ready_frame(true, true);
    let (shouldered, _) = low_ready_frame(false, true);

    for hand in ["hand_l", "hand_r"] {
        let down = joint_in_world(&models.full_body, &lowered.skinned[0], hand);
        let up = joint_in_world(&models.full_body, &shouldered.skinned[0], hand);

        let moved = Vec3::from(down.translation).distance(Vec3::from(up.translation));
        assert!(
            moved > 0.03,
            "the observer {hand} is only {moved} m from where the shouldered rifle has it"
        );
    }
}

/// The key bar of the lists screen on top after a frame, each entry as the bar draws it with
/// whether it is greyed.
fn key_bar(game: &mut SearchlightGame) -> Vec<(String, bool)> {
    draw_frame(game, &mut SettingsRenderer::default());
    let mut shell = game.stage.shell();
    let lists = shell
        .menu_mut()
        .top_lists()
        .expect("a lists screen is open");
    lists
        .bar
        .iter()
        .map(|entry| {
            let keys: Vec<String> = entry.bindings.iter().copied().map(Binding::label).collect();
            (
                format!("{} [{}]", entry.label, keys.join(" / ")),
                entry.greyed,
            )
        })
        .collect()
}

/// The first entry of the key bar after a frame.
fn first_entry(game: &mut SearchlightGame) -> Option<(String, bool)> {
    key_bar(game).into_iter().next()
}

/// An entry reading `text` that can be run.
fn lit(text: &str) -> Option<(String, bool)> {
    Some((text.to_owned(), false))
}

/// An entry reading `text` that is dimmed.
fn dimmed(text: &str) -> Option<(String, bool)> {
    Some((text.to_owned(), true))
}

/// Where the key bar entry reading `text` is painted on a 1280 by 720 window.
fn bar_entry_rect(game: &mut SearchlightGame, text: &str) -> egui::Rect {
    text_named(&texts_painted_at(game, [1280.0, 720.0]), text).rect
}

/// Clicks the middle of the key bar entry reading `text` on a 1280 by 720 window.
fn click_bar_entry(game: &mut SearchlightGame, text: &str) {
    let centre = bar_entry_rect(game, text).center();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    click_at(game, &mut ctx, [f64::from(centre.x), f64::from(centre.y)]);
}

/// Presses and lets go of the Use key on the open screen.
fn press_use(game: &mut SearchlightGame) {
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(Key::F), true, false);
    game.route_input(&mut ctx, Input::Key(Key::F), false, false);
}

/// A gear-screen config with a rig slot free, a spare backpack first in the inventory, then
/// `more`.
fn config_with_a_spare_backpack(more: Vec<Item>) -> crate::sim::SimConfig {
    let mut config = config_with_free_slots(1, vec![]);
    config.carry.items.insert(
        ItemId::new("backpack_large"),
        ItemDef {
            class: ItemClass::Gear,
            kind: ItemKind::Backpack(searchlight_rules::BackpackSpec {}),
            ..crate::test_support::weighing(0.0)
        },
    );
    let mut inventory = vec![Item::Other(Piece::new(ItemId::new("backpack_large")))];
    inventory.extend(more);
    config.loadout = config.loadout.with_inventory(inventory);
    config
}

/// The gear screen over `config`, the inventory's first row selected.
fn gear_selecting_the_first_item(config: crate::sim::SimConfig) -> SearchlightGame {
    gear_screen_over(config).0
}

/// The loot screen over a body carrying `carried` and a player with `config`'s loadout, the
/// body's first row selected.
fn loot_selecting_the_first_item(
    mut config: crate::sim::SimConfig,
    carried: Vec<Item>,
) -> (SearchlightGame, GameClock) {
    config.enemy_remains = Remains {
        carried,
        ..Remains::default()
    };
    let (mut game, clock) = game_looting(config);
    gear_keys(&mut game, &[Key::ArrowDown]);
    (game, clock)
}

#[test]
fn both_inventory_screens_show_the_bar() {
    let mut gear = game();
    open_gear_screen(&mut gear);
    let (mut loot, _clock) = game_looting(weighed_loot_config(1.0, 0.0));

    for (screen, game) in [("gear", &mut gear), ("loot", &mut loot)] {
        let bar = key_bar(game);
        let painted = texts_painted_at(game, [1280.0, 720.0]);

        assert_eq!(
            bar.last(),
            Some(&("Close [Tab / I]".to_owned(), false)),
            "{screen}: the bar ends with Close and the inventory keys: {bar:?}"
        );
        assert!(
            is_painted(&painted, "Close [Tab / I]"),
            "{screen}: Close is painted"
        );
    }
}

#[test]
fn close_by_key_and_by_click_send_the_same_close() {
    let mut by_key = game();
    open_gear_screen(&mut by_key);
    let mut by_click = game();
    open_gear_screen(&mut by_click);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    by_key.route_input(&mut ctx, TAB, true, false);
    click_bar_entry(&mut by_click, "Close [Tab / I]");

    for (how, game) in [("key", &mut by_key), ("click", &mut by_click)] {
        assert_eq!(game.screen, Screen::Playing, "{how}");
        assert_eq!(
            game.command().inventory,
            Some(InventoryCommand::Close),
            "{how}"
        );
        assert_eq!(
            game.command().inventory,
            None,
            "{how}: the close is sent once"
        );
    }
}

#[test]
fn the_first_entry_reads_equip_put_in_a_slot_or_take_by_the_selected_item() {
    let mut smg_in_the_pack = knowing_the_submachine_gun(config_with_free_slots(0, vec![]));
    smg_in_the_pack.loadout = smg_in_the_pack
        .loadout
        .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
    let mut games = [
        (
            "a spare backpack",
            gear_selecting_the_first_item(config_with_a_spare_backpack(vec![])),
            "Equip [F]",
        ),
        (
            "a spare submachine gun",
            gear_selecting_the_first_item(smg_in_the_pack),
            "Equip [F]",
        ),
        (
            "a magazine in the inventory",
            gear_selecting_the_first_item(config_with_free_slots(
                1,
                vec![Item::Magazine(mag(30, 17))],
            )),
            "Put in a slot [F]",
        ),
        (
            "a submachine gun on the body",
            loot_selecting_the_first_item(
                knowing_the_submachine_gun(weighed_loot_config(1.0, 0.0)),
                vec![Item::Weapon(a_submachine_gun())],
            )
            .0,
            "Equip [F]",
        ),
        (
            "an ammo box on the body",
            loot_selecting_the_first_item(
                crate::test_support::with_round_defs(weighed_loot_config(1.0, 0.0)),
                vec![crate::test_support::ammo_box("test_round", 5)],
            )
            .0,
            "Take [F]",
        ),
    ];

    for (what, game, wanted) in &mut games {
        assert_eq!(first_entry(game), lit(wanted), "{what}");
    }
}

#[test]
fn selecting_another_item_changes_the_first_entry() {
    let mut game =
        gear_selecting_the_first_item(config_with_a_spare_backpack(vec![Item::Magazine(mag(
            30, 17,
        ))]));
    let before = first_entry(&mut game);

    gear_keys(&mut game, &[Key::ArrowRight]);
    let after = first_entry(&mut game);

    assert_eq!(before, lit("Equip [F]"), "the backpack is selected");
    assert_eq!(after, lit("Put in a slot [F]"), "the magazine is selected");
}

#[test]
fn close_does_not_move_as_the_selection_changes() {
    let mut game = gear_selecting_the_first_item(config_with_a_spare_backpack(vec![
        crate::test_support::ammo_box("test_round", 5),
    ]));
    let on_the_backpack = bar_entry_rect(&mut game, "Close [Tab / I]");

    gear_keys(&mut game, &[Key::ArrowRight]);
    let on_the_box = bar_entry_rect(&mut game, "Close [Tab / I]");

    assert_eq!(
        first_entry(&mut game),
        dimmed("Use [F]"),
        "the box is selected"
    );
    assert_eq!(on_the_box, on_the_backpack);
}

#[test]
fn the_use_key_without_a_default_action_does_nothing() {
    let nothing_selected = {
        let mut game = game();
        open_gear_screen(&mut game);
        game
    };
    let ammo_box_selected = gear_selecting_the_first_item(with_a_box(config_with_free_slots(
        1,
        vec![crate::test_support::ammo_box("test_round", 5)],
    )));
    let mut games = [
        ("nothing selected", nothing_selected),
        ("an ammo box selected", ammo_box_selected),
    ];

    for (what, game) in &mut games {
        let bar = key_bar(game);
        assert_eq!(bar.first(), dimmed("Use [F]").as_ref(), "{what}");
        assert_eq!(
            bar.last(),
            Some(&("Close [Tab / I]".to_owned(), false)),
            "{what}: Close stays lit"
        );

        press_use(game);
        click_bar_entry(game, "Use [F]");
        let command = game.command();

        assert_eq!(command.inventory, None, "{what}");
        assert_eq!(game.stage.status, "", "{what}");
        assert_eq!(
            game.screen,
            Screen::Inventory,
            "{what}: the screen stays open"
        );
    }
}

/// `config` knowing the rounds of an ammo box.
fn with_a_box(config: crate::sim::SimConfig) -> crate::sim::SimConfig {
    crate::test_support::with_round_defs(config)
}

#[test]
fn a_click_on_the_first_entry_wears_the_selected_backpack() {
    let (mut game, mut clock) = gear_screen_over(config_with_a_spare_backpack(vec![]));

    click_bar_entry(&mut game, "Equip [F]");
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(command.inventory, Some(InventoryCommand::Wear { from: 0 }));
    assert_eq!(
        game.sim().loadout().backpack(),
        Some(&ItemId::new("backpack_large")),
        "the player is wearing the backpack"
    );
}

#[test]
fn the_use_key_wears_the_selected_backpack() {
    let (mut game, mut clock) = gear_screen_over(config_with_a_spare_backpack(vec![]));
    draw_frame(&mut game, &mut SettingsRenderer::default());

    press_use(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(command.inventory, Some(InventoryCommand::Wear { from: 0 }));
    assert_eq!(
        game.sim().loadout().backpack(),
        Some(&ItemId::new("backpack_large")),
        "the player is wearing the backpack"
    );
}

#[test]
fn the_use_key_puts_a_selected_magazine_in_a_slot() {
    let (mut game, mut clock) =
        gear_screen_over(config_with_free_slots(1, vec![Item::Magazine(mag(30, 17))]));
    draw_frame(&mut game, &mut SettingsRenderer::default());

    press_use(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::MagazineSlots,
        }),
        "Load, which needs a second item, is skipped"
    );
    assert_eq!(
        game.sim().loadout().rig().slots().iter().flatten().count(),
        1
    );
    assert_eq!(game.stage.status, "");
}

#[test]
fn the_use_key_says_why_an_action_that_will_be_refused_cannot_run() {
    let (mut game, _clock) =
        gear_screen_over(config_with_free_slots(0, vec![Item::Magazine(mag(30, 17))]));

    let entry = first_entry(&mut game);
    press_use(&mut game);
    let command = game.command();

    assert_eq!(entry, lit("Put in a slot [F]"), "the entry stays lit");
    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "No free slot");
}

#[test]
fn the_use_key_takes_a_selected_box_from_the_body() {
    let (mut game, mut clock) = loot_selecting_the_first_item(
        crate::test_support::with_round_defs(weighed_loot_config(1.0, 0.0)),
        vec![crate::test_support::ammo_box("test_round", 5)],
    );
    draw_frame(&mut game, &mut SettingsRenderer::default());

    press_use(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Move {
            from: Source::BodyCarried(0),
            to: Place::Inventory,
        })
    );
    assert!(
        game.sim()
            .loadout()
            .inventory()
            .contains(&crate::test_support::ammo_box("test_round", 5)),
        "the ammo box is in the inventory"
    );
}

#[test]
fn hovering_another_item_keeps_the_first_entry() {
    let mut game =
        gear_selecting_the_first_item(config_with_a_spare_backpack(vec![Item::Magazine(mag(
            30, 17,
        ))]));
    let before = first_entry(&mut game);
    let magazine = text_named(&texts_painted_at(&mut game, [1280.0, 720.0]), "test_mag")
        .rect
        .center();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    move_cursor(
        &mut game,
        &mut ctx,
        [f64::from(magazine.x), f64::from(magazine.y)],
    );
    let after = first_entry(&mut game);

    assert_eq!(before, lit("Equip [F]"));
    assert_eq!(after, lit("Equip [F]"), "the pointer only moved the focus");
}

#[test]
fn a_rebound_inventory_key_reads_on_the_bar() {
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![]),
        wave_tuning(1),
    );
    let (mut bindings, _) = ActionBindings::load(&BTreeMap::new());
    bindings.set(SearchlightAction::Inventory, vec![Binding::key(Key::O)]);
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, Input::Key(Key::O), true, false);
    game.route_input(&mut ctx, Input::Key(Key::O), false, false);

    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(
        key_bar(&mut game).last(),
        Some(&("Close [O]".to_owned(), false))
    );
}

#[test]
fn reopening_the_screen_starts_with_the_entry_dimmed() {
    let (mut game, _clock) = gear_screen_over(config_with_a_spare_backpack(vec![]));
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let selected = first_entry(&mut game);

    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    game.route_input(&mut ctx, Input::Key(Key::Escape), false, false);
    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    let reopened = first_entry(&mut game);

    assert_eq!(
        selected,
        lit("Equip [F]"),
        "the setup: the backpack was selected"
    );
    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(reopened, dimmed("Use [F]"));
}

#[test]
fn the_use_key_pressed_twice_before_a_tick_queues_one_wear() {
    let (mut game, mut clock) = gear_screen_over(config_with_a_spare_backpack(vec![]));
    draw_frame(&mut game, &mut SettingsRenderer::default());

    press_use(&mut game);
    press_use(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    let next = game.command();

    assert_eq!(command.inventory, Some(InventoryCommand::Wear { from: 0 }));
    assert_eq!(next.inventory, None, "one wear was queued, not two");
    assert_eq!(
        game.sim().loadout().backpack(),
        Some(&ItemId::new("backpack_large"))
    );
    assert!(game.sim().loadout().inventory().is_empty());
}

#[test]
fn the_use_key_on_a_row_the_body_no_longer_has_queues_nothing() {
    let (mut game, mut clock) = loot_selecting_the_first_item(
        crate::test_support::with_round_defs(weighed_loot_config(1.0, 0.0)),
        vec![crate::test_support::ammo_box("test_round", 5)],
    );
    draw_frame(&mut game, &mut SettingsRenderer::default());
    press_use(&mut game);
    let taking = game.command();
    tick_with(&mut game, &mut clock, &taking);
    let left = game
        .sim()
        .looted_remains()
        .map(|remains| remains.carried.len());

    press_use(&mut game);
    let command = game.command();

    assert_eq!(
        taking.inventory,
        Some(InventoryCommand::Move {
            from: Source::BodyCarried(0),
            to: Place::Inventory,
        })
    );
    assert_eq!(left, Some(0), "the setup: the body has nothing left");
    assert_eq!(command.inventory, None);
    assert_eq!(game.screen, Screen::Inventory);
}

#[test]
fn the_use_key_on_a_loot_screen_inventory_magazine_puts_it_in_a_slot_not_take() {
    let mut config = config_with_free_slots(1, vec![Item::Magazine(mag(30, 17))]);
    config.carry.items.insert(
        ItemId::new("loot"),
        crate::test_support::named("loot", crate::test_support::weighing(1.0)),
    );
    let (mut game, _clock) =
        loot_selecting_the_first_item(config, vec![Item::Other(Piece::new(ItemId::new("loot")))]);
    gear_keys(&mut game, &[Key::ArrowRight]);
    let entry = first_entry(&mut game);

    press_use(&mut game);
    let command = game.command();

    assert_eq!(entry, lit("Put in a slot [F]"));
    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::MagazineSlots,
        })
    );
}

#[test]
fn a_body_row_selected_before_the_screen_closed_does_not_survive_into_the_gear_screen() {
    let (mut game, mut clock) = loot_selecting_the_first_item(
        crate::test_support::with_round_defs(weighed_loot_config(1.0, 0.0)),
        vec![crate::test_support::ammo_box("test_round", 5)],
    );
    let clock_for_events = GameClock::default();
    let mut ctx = EventContext::new(&clock_for_events, None, None);
    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    let closing = game.command();
    tick_with(&mut game, &mut clock, &closing);
    assert_eq!(game.sim().looting(), None, "the setup: the screen closed");

    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    press_use(&mut game);
    let before_a_frame = game.command();
    let entry = first_entry(&mut game);
    press_use(&mut game);
    let after_a_frame = game.command();

    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(entry, dimmed("Use [F]"));
    assert_eq!(before_a_frame.inventory, None);
    assert_eq!(after_a_frame.inventory, None);
}

/// The commands of a crouch and 40 ticks of holding it, then a rise and 40 ticks of rest.
fn crouch_hold_rise_and_rest() -> Vec<SearchlightCommand> {
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let rest = || std::iter::repeat_n(SearchlightCommand::default(), 40);
    std::iter::once(crouch)
        .chain(rest())
        .chain(std::iter::once(crouch))
        .chain(rest())
        .collect()
}

/// The rifle's and magazine's meshes as the last frame placed them, in the camera's frame.
fn held_in_the_view(renderer: &HeldRenderer) -> Vec<Vec3> {
    let (view, _, _) = renderer.camera.expect("a frame began");
    renderer
        .placed
        .iter()
        .filter(|instance| !at_identity(instance))
        .map(|instance| view.transform_point3(Vec3::from(placement(instance).translation)))
        .collect()
}

#[test]
fn the_body_and_rifle_are_drawn_on_every_tick_of_crouching_holding_and_rising() {
    let (mut game, models) = crouching_held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    let body_draws = skinned_meshes_of(&models.body);
    let held_meshes = models.rifle.meshes().len() + models.magazine.meshes().len();
    assert!(body_draws > 0, "the body has skinned meshes");
    let mut ticks_not_standing = 0;

    for (tick, command) in crouch_hold_rise_and_rest().iter().enumerate() {
        tick_with(&mut game, &mut clock, command);
        ticks_not_standing += usize::from(!game.sim().is_standing());

        for alpha in [0.0, 1.0] {
            held_frame(&mut game, &mut renderer, alpha);

            assert_eq!(
                renderer.skinned.len(),
                body_draws,
                "tick {tick}, alpha {alpha}: one skinned draw per mesh of the body"
            );
            assert_eq!(
                held_in_the_view(&renderer).len(),
                held_meshes,
                "tick {tick}, alpha {alpha}: one placement per rifle and magazine mesh"
            );
        }
    }

    assert!(
        ticks_not_standing > 40,
        "the run was not standing for {ticks_not_standing} ticks"
    );
}

#[test]
fn a_crouched_player_sees_their_body_with_the_head_at_the_eye_and_the_lower_foot_down() {
    let (mut game, models) = crouching_held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    for command in &crouch_hold_rise_and_rest()[..41] {
        tick_with(&mut game, &mut clock, command);
    }
    assert!(!game.sim().is_standing(), "the player is crouched");

    held_frame(&mut game, &mut renderer, 1.0);

    assert_eq!(
        renderer.skinned.len(),
        skinned_meshes_of(&models.body),
        "the crouched body is drawn"
    );
    let (_, _, eye) = renderer.camera.expect("a frame began");
    let head = bone_in_world(&models, &renderer, "head").translation.y;
    let under_the_eye = crate::tuning::SHIPPED_LOW_STANCE.head_under_eye;
    assert!(
        (head - (eye.y - under_the_eye)).abs() < 0.01,
        "the head is at {head} m, {under_the_eye} m under the eye at {} m",
        eye.y
    );
    let lower_foot = ["foot_l", "foot_r"]
        .map(|name| bone_in_world(&models, &renderer, name).translation.y)
        .into_iter()
        .fold(f32::INFINITY, f32::min);
    // The mannequin's flat ankle is 0.08 m up; a body hung from the eye as a standing one would
    // put its feet 0.4 m under the floor.
    assert!(
        (-0.02..0.12).contains(&lower_foot),
        "the lower foot is at {lower_foot} m on a floor at 0"
    );
}

#[test]
fn the_rifle_moves_less_than_a_centimetre_a_tick_in_the_view_through_a_stance_change() {
    let (mut game, _) = crouching_held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    held_frame(&mut game, &mut renderer, 1.0);
    let standing = held_in_the_view(&renderer);
    let mut previous = standing.clone();
    let mut crouched = Vec::new();
    // The rifle sways with the clip's time, so what a crouch moves is read against a player who
    // stood the same ticks.
    let (mut control, _) = crouching_held_game();
    let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
    let mut control_renderer = HeldRenderer::default();
    settle(&mut control, &mut control_clock);
    let (mut standing_at_the_crouch, mut standing_at_the_end) = (Vec::new(), Vec::new());

    for (tick, command) in crouch_hold_rise_and_rest().iter().enumerate() {
        tick_with(
            &mut control,
            &mut control_clock,
            &SearchlightCommand::default(),
        );
        held_frame(&mut control, &mut control_renderer, 1.0);
        standing_at_the_end = held_in_the_view(&control_renderer);
        if tick == 40 {
            standing_at_the_crouch.clone_from(&standing_at_the_end);
        }
        tick_with(&mut game, &mut clock, command);
        held_frame(&mut game, &mut renderer, 1.0);

        let now = held_in_the_view(&renderer);
        assert_eq!(now.len(), previous.len(), "tick {tick}: the rifle is drawn");
        for (before, after) in previous.iter().zip(&now) {
            assert!(
                before.distance(*after) < 0.01,
                "tick {tick}: the rifle jumped from {before:?} to {after:?} in the view"
            );
        }
        if tick == 40 {
            crouched = now.clone();
        }
        previous = now;
    }

    // In the camera's frame the view looks down -Z, so back is +Z.
    let back = crate::tuning::SHIPPED_LOW_STANCE.rifle_back;
    assert_eq!(
        crouched.len(),
        standing.len(),
        "the rifle is drawn crouched"
    );
    for (before, after) in standing_at_the_crouch.iter().zip(&crouched) {
        assert!(
            (*after - *before).distance(Vec3::new(0.0, 0.0, back)) < 0.01,
            "crouched the rifle sits at {after:?} in the view, standing at {before:?}: {back} m back"
        );
    }
    for (before, after) in standing_at_the_end.iter().zip(&previous) {
        assert!(
            before.distance(*after) < 0.01,
            "standing again the rifle is at {after:?} in the view, it was at {before:?}"
        );
    }
}

#[test]
fn the_observer_shows_the_crouched_body_with_its_head_at_the_height_of_the_view() {
    let (mut game, models) = crouching_held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    for command in &crouch_hold_rise_and_rest()[..41] {
        tick_with(&mut game, &mut clock, command);
    }
    assert!(!game.sim().is_standing(), "the player is crouched");
    run_observer(&mut game);

    held_frame(&mut game, &mut renderer, 1.0);

    let (full, other) = body_sets(&game, &renderer);
    assert_eq!(
        (full, other),
        (skinned_meshes_of(&models.full_body), 0),
        "the observer draws the full body only"
    );
    let draw = &renderer.skinned[0];
    let head = joint_in_world(&models.full_body, draw, "head")
        .translation
        .y;
    let eye = game.sim().player_eye().y;
    assert!(
        (head - eye).abs() < 0.05,
        "the head is at {head} m, the view at {eye} m"
    );
    let lower_foot = ["foot_l", "foot_r"]
        .map(|name| joint_in_world(&models.full_body, draw, name).translation.y)
        .into_iter()
        .fold(f32::INFINITY, f32::min);
    assert!(
        (-0.02..0.12).contains(&lower_foot),
        "the lower foot is at {lower_foot} m on a floor at 0"
    );
}

#[test]
fn the_observers_crouched_body_stays_on_the_floor_on_every_tick_of_a_stance_change() {
    let (mut game, models) = crouching_held_game();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    run_observer(&mut game);
    let mut heights = Vec::new();
    let mut eyes = Vec::new();

    for command in &crouch_hold_rise_and_rest() {
        tick_with(&mut game, &mut clock, command);
        if game.sim().drawn_posture() != searchlight_rules::Stance::Crouched {
            continue;
        }
        held_frame(&mut game, &mut renderer, 1.0);
        let foot = joint_in_world(&models.full_body, &renderer.skinned[0], "foot_l");
        heights.push(foot.translation.y);
        eyes.push(game.sim().player_eye().y);
    }

    let spread = |values: &[f32]| {
        let highest = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        highest - values.iter().copied().fold(f32::INFINITY, f32::min)
    };
    assert!(
        spread(&eyes) > 0.3,
        "the eye moved through the stance change: {eyes:?}"
    );
    assert!(
        spread(&heights) < 1e-3,
        "the foot rose or sank with the eye: {heights:?}"
    );
}

fn crouch_command() -> SearchlightCommand {
    SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    }
}

#[test]
fn the_observers_prone_body_stays_at_the_drawn_feet_on_every_tick_of_a_stance_change() {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    run_observer(&mut game);
    let full_body_draws = skinned_meshes_of(&models.full_body);
    let script = std::iter::once(crouch_command())
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 40))
        .chain(std::iter::once(prone_command()))
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 100))
        .chain(std::iter::once(crouch_command()))
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 60))
        .chain(std::iter::once(crouch_command()))
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 60));
    let mut prone_ticks = 0;

    for (tick, command) in script.enumerate() {
        tick_with(&mut game, &mut clock, &command);
        if game.sim().drawn_posture() != searchlight_rules::Stance::Prone {
            continue;
        }
        prone_ticks += 1;

        held_frame(&mut game, &mut renderer, 1.0);

        assert_eq!(
            renderer.skinned.len(),
            full_body_draws,
            "tick {tick}: the observer draws the full body"
        );
        let draw = &renderer.skinned[0];
        let root = placement(&draw.instance);
        let feet = feet_of(game.sim().character_body(), &game.sim().player());
        assert!(
            Vec3::from(root.translation).distance(feet) < 1e-3,
            "tick {tick}: the body stands at {:?}, the drawn feet are at {feet:?}",
            root.translation
        );
        let head = joint_in_world(&models.full_body, draw, "head")
            .translation
            .y;
        assert!(
            head - feet.y < 0.6,
            "tick {tick}: the head is {} m above the feet, the body stands",
            head - feet.y
        );
    }

    assert!(
        prone_ticks > 100,
        "the body was drawn prone for {prone_ticks} ticks"
    );
}

fn prone_command() -> SearchlightCommand {
    SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    }
}

#[test]
fn a_prone_observer_body_is_drawn_exactly_as_the_view_anchor_poses_it() {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = HeldRenderer::default();
    settle(&mut game, &mut clock);
    run_observer(&mut game);
    let script = std::iter::once(crouch_command())
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 40))
        .chain(std::iter::once(prone_command()))
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 100));
    for command in script {
        tick_with(&mut game, &mut clock, &command);
    }
    assert_eq!(game.sim().drawn_posture(), searchlight_rules::Stance::Prone);

    held_frame(&mut game, &mut renderer, 1.0);

    let (_, drawn) = game.frame_view(1.0);
    let sim = game.sim();
    let low = crate::fp_body::LowBody {
        animator: sim
            .player_low_animator()
            .expect("a prone body has its pose"),
        place: sim.low_place().expect("a prone body has its place"),
    };
    let pose = sim.held_pose();
    // The observer rests a prone body's elbows on the floor its ball finds: a flat floor here.
    let floor = crate::fp_body::Ground {
        heights: [Some(ELBOW_REST_HEIGHT); 2],
        root_y: Some(drawn.feet.y),
    };
    let nodes = crate::fp_body::drawn_nodes_low_anchored_on(
        &models.full_body,
        sim.player_animator().expect("the player animates"),
        &low,
        &drawn,
        (sim.held_body_tuning(), &sim.lean_view_tuning()),
        (
            None,
            crate::fp_body::Hang {
                pose: &pose,
                anchor: crate::fp_body::Anchor::View,
                raised: sim.held_raised(),
                work: None,
            },
            &floor,
        ),
    );
    let skin = &models.full_body.skins()[0];
    assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.full_body));
    for draw in &renderer.skinned {
        for ((&node, inverse_bind), rows) in skin
            .joints
            .iter()
            .zip(&skin.inverse_binds)
            .zip(&draw.palette)
        {
            assert!(
                rows_to_affine(rows).abs_diff_eq(nodes[node] * *inverse_bind, 1e-4),
                "joint node {node} is not where the first-person hold puts it"
            );
        }
    }
}

/// Ticks `game` once with `command`, then draws the frames at alpha 0 and 1, checking after each
/// that the body is drawn and that the rifle moved less than a centimetre in the view since
/// `previous`. Returns the rifle as the last frame placed it.
fn tick_and_check_the_held_frame(
    game: &mut SearchlightGame,
    clock: &mut GameClock,
    renderer: &mut HeldRenderer,
    command: &SearchlightCommand,
    previous: Vec<Vec3>,
    body_draws: usize,
    label: &str,
) -> Vec<Vec3> {
    let mut previous = previous;
    tick_with(game, clock, command);
    for alpha in [0.0, 1.0] {
        held_frame(game, renderer, alpha);

        assert_eq!(
            renderer.skinned.len(),
            body_draws,
            "{label}, alpha {alpha}: the body is drawn in every posture"
        );
        let now = held_in_the_view(renderer);
        assert_eq!(now.len(), previous.len(), "{label}: the rifle is drawn");
        // The tick the pin flips to the floor, the drawn eye at alpha 0 still lags by a tick's
        // rise: the settle pop of a stance change that ends standing.
        let state = game.sim().player();
        let settled_standing = state.from == moho_physics::Stance::Stand
            && state.stance == moho_physics::Stance::Stand;
        if settled_standing && alpha == 0.0 {
            continue;
        }
        for (before, after) in previous.iter().zip(&now) {
            assert!(
                before.distance(*after) < 0.01,
                "{label}, alpha {alpha}: the rifle jumped from {before:?} to {after:?} in the view"
            );
        }
        previous = now;
    }
    previous
}

#[test]
fn a_crouched_player_going_prone_draws_the_body_on_every_tick() {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    press_and_wait(&mut game, &mut clock, &crouch_command(), 40);
    assert_eq!(game.sim().player().stance, moho_physics::Stance::Crouch);
    let mut renderer = HeldRenderer::default();
    held_frame(&mut game, &mut renderer, 1.0);
    let mut previous = held_in_the_view(&renderer);
    let body_draws = skinned_meshes_of(&models.body);

    for tick in 0..90 {
        let command = if tick == 0 {
            prone_command()
        } else {
            SearchlightCommand::default()
        };
        previous = tick_and_check_the_held_frame(
            &mut game,
            &mut clock,
            &mut renderer,
            &command,
            previous,
            body_draws,
            &format!("tick {tick}"),
        );
    }

    assert_eq!(game.sim().player().stance, moho_physics::Stance::Prone);
}

#[test]
fn rising_from_prone_through_crouched_draws_the_body_on_every_tick() {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    press_and_wait(&mut game, &mut clock, &crouch_command(), 40);
    press_and_wait(&mut game, &mut clock, &prone_command(), 90);
    assert_eq!(game.sim().player().stance, moho_physics::Stance::Prone);
    let body_draws = skinned_meshes_of(&models.body);
    let mut renderer = HeldRenderer::default();
    let mut crouched_since = None;
    let mut postures = BTreeSet::new();

    let rise = std::iter::once(crouch_command())
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 59))
        .chain(std::iter::once(crouch_command()))
        .chain(std::iter::repeat_n(SearchlightCommand::default(), 59));
    for (tick, command) in rise.enumerate() {
        tick_with(&mut game, &mut clock, &command);
        let posture = game.sim().drawn_posture();
        postures.insert(format!("{posture:?}"));
        if posture == searchlight_rules::Stance::Crouched && crouched_since.is_none() {
            crouched_since = Some(tick);
        }

        for alpha in [0.0, 1.0] {
            held_frame(&mut game, &mut renderer, alpha);

            assert_eq!(
                renderer.skinned.len(),
                body_draws,
                "tick {tick}, alpha {alpha}, {posture:?}: the body is drawn on every tick"
            );
        }
    }

    assert!(
        crouched_since.is_some(),
        "the rise passed through a drawn crouch: {postures:?}"
    );
    assert_eq!(game.sim().player().stance, moho_physics::Stance::Stand);
    assert_eq!(
        game.sim().drawn_posture(),
        searchlight_rules::Stance::Standing
    );
}

#[test]
fn tapping_crouch_quickly_draws_the_body_every_tick_and_never_jumps_the_rifle() {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let mut renderer = HeldRenderer::default();
    held_frame(&mut game, &mut renderer, 1.0);
    let mut previous = held_in_the_view(&renderer);
    let body_draws = skinned_meshes_of(&models.body);
    let mut not_standing = 0;

    // Crouch for 3 ticks, stand for 3 ticks, ten times.
    for tick in 0..60 {
        let command = if tick % 3 == 0 {
            crouch_command()
        } else {
            SearchlightCommand::default()
        };
        previous = tick_and_check_the_held_frame(
            &mut game,
            &mut clock,
            &mut renderer,
            &command,
            previous,
            body_draws,
            &format!("tick {tick}"),
        );
        not_standing += usize::from(!game.sim().is_standing());
    }

    assert!(not_standing > 20, "the taps changed the stance");
}

#[test]
fn a_crouched_observer_looking_straight_up_or_down_and_leaning_keeps_a_finite_body_at_the_views_height()
 {
    let mut gaps = Vec::new();
    for pitch_delta in [-3.0_f32, 3.0] {
        for lean in [None, Some(LeanSide::Left), Some(LeanSide::Right)] {
            let (mut game, models) = crouching_held_game();
            let mut clock = GameClock::new(0.0, 1.0, 1.0);
            settle(&mut game, &mut clock);
            press_and_wait(&mut game, &mut clock, &crouch_command(), 40);
            let look = SearchlightCommand {
                movement: moho_physics::CharacterCommand {
                    pitch_delta,
                    ..moho_physics::CharacterCommand::default()
                },
                lean,
                ..SearchlightCommand::default()
            };
            for _ in 0..40 {
                tick_with(&mut game, &mut clock, &look);
            }
            assert!(!game.sim().is_standing(), "the player is crouched");
            run_observer(&mut game);
            let mut renderer = HeldRenderer::default();

            held_frame(&mut game, &mut renderer, 1.0);

            let label = format!("pitch step {pitch_delta}, lean {lean:?}");
            assert_eq!(
                renderer.skinned.len(),
                skinned_meshes_of(&models.full_body),
                "{label}: the full body is drawn"
            );
            for draw in &renderer.skinned {
                assert!(
                    draw.palette
                        .iter()
                        .flatten()
                        .flatten()
                        .all(|v| v.is_finite()),
                    "{label}: a joint transform is not finite"
                );
            }
            let head = joint_in_world(&models.full_body, &renderer.skinned[0], "head")
                .translation
                .y;
            let eye = game.sim().player_eye().y;
            gaps.push((label, head - eye));
        }
    }

    assert!(
        gaps.iter().all(|(_, gap)| gap.abs() < 0.05),
        "the head is not within 5 cm of the view's height: {gaps:?}"
    );
}

#[test]
fn the_observer_view_changes_no_round() {
    let models = held_models();
    let mut watched = observer_range_game(&models);
    let mut plain = observer_range_game(&models);
    watched.simple = false;
    plain.simple = false;
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut plain_clock = GameClock::new(0.0, 1.0, 1.0);
    let (mut renderer, mut plain_renderer) = (HeldRenderer::default(), HeldRenderer::default());
    run_observer(&mut watched);
    let mut fired = 0;

    for tick in 0..60 {
        let command = observer_script(tick);
        tick_with(&mut watched, &mut clock, &command);
        tick_with(&mut plain, &mut plain_clock, &command);
        held_frame(&mut watched, &mut renderer, 1.0);
        held_frame(&mut plain, &mut plain_renderer, 1.0);

        assert_eq!(
            watched.sim().round_traces(),
            plain.sim().round_traces(),
            "tick {tick}: the rounds' paths"
        );
        assert_eq!(
            watched.sim().rounds_in_flight(),
            plain.sim().rounds_in_flight(),
            "tick {tick}: the rounds in the air"
        );
        fired += plain.sim().round_traces().len();
    }

    assert!(fired > 0, "the script fired no round");
    assert!(
        (camera_eye(&renderer).distance(camera_eye(&plain_renderer)) - 3.0).abs() < 0.05,
        "the view really was the observer's: {:?}",
        camera_eye(&renderer)
    );
}

/// The ball an elbow rests on is 5 cm across from its centre, so an elbow on the floor, whose top
/// is at 0 m, stands this high.
const ELBOW_REST_HEIGHT: f32 = 0.05;

/// How far, in metres, a point of the idling body moves in six ticks and is still standing still.
const IDLE_DRIFT: f32 = 0.002;

/// The shoulder, elbow and hand of the observer's body's arm on `side` (`"l"` or `"r"`), in the
/// world.
fn observed_arm(
    models: &crate::fp_body::HeldModels,
    renderer: &HeldRenderer,
    side: &str,
) -> [Vec3; 3] {
    ["upperarm", "lowerarm", "hand"].map(|bone| {
        Vec3::from(
            joint_in_world(
                &models.full_body,
                &renderer.skinned[0],
                &format!("{bone}_{side}"),
            )
            .translation,
        )
    })
}

/// How far, in metres, an arm's elbow hangs under the line from its shoulder to its hand.
fn hang_under_the_line([shoulder, elbow, hand]: [Vec3; 3]) -> f32 {
    let along = (hand - shoulder).normalize();
    let offset = (elbow - shoulder) - along * (elbow - shoulder).dot(along);
    -offset.y
}

/// A player of the shipped crouch and prone legs who has lain down on the floor and come to rest,
/// holding `lean` for 30 ticks, then watched in the observer view.
fn prone_observer(
    lean: Option<LeanSide>,
) -> (SearchlightGame, crate::fp_body::HeldModels, GameClock) {
    let (mut game, models) = held_game_on_shipped_legs();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    let lie_down = SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &lie_down);
    for _ in 0..150 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    assert_eq!(game.sim().player().stance, moho_physics::Stance::Prone);
    let leaning = SearchlightCommand {
        lean,
        ..SearchlightCommand::default()
    };
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &leaning);
    }
    if lean.is_some() {
        assert!(
            game.sim().player_lean().amount().abs() > 0.99,
            "the lean is {:?}",
            game.sim().player_lean()
        );
    }
    run_observer(&mut game);
    (game, models, clock)
}

#[test]
fn a_leaning_prone_elbow_rests_on_the_floor_and_does_not_sink_in() {
    for lean in [LeanSide::Left, LeanSide::Right] {
        let (mut game, models, _) = prone_observer(Some(lean));
        let mut renderer = HeldRenderer::default();

        held_frame(&mut game, &mut renderer, 1.0);

        let heights = ["l", "r"].map(|side| observed_arm(&models, &renderer, side)[1].y);
        assert!(
            heights
                .iter()
                .all(|height| *height >= ELBOW_REST_HEIGHT - 0.005),
            "leaning {lean:?}: an elbow is at {heights:?} m, sunk into the floor"
        );
        let lowest = heights[0].min(heights[1]);
        assert!(
            lowest <= ELBOW_REST_HEIGHT + 0.03,
            "leaning {lean:?}: the elbows are at {heights:?} m, neither rests on the floor"
        );
    }
}

#[test]
fn the_elbows_stop_on_the_frame_the_view_does() {
    let (mut game, models, mut clock) = prone_observer(None);
    let mut renderer = HeldRenderer::default();
    let look = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            yaw_delta: 0.02,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let arms = |game: &mut SearchlightGame, renderer: &mut HeldRenderer| {
        held_frame(game, renderer, 1.0);
        ["l", "r"].map(|side| observed_arm(&models, renderer, side))
    };
    let mut before: Option<[[Vec3; 3]; 2]> = None;

    for tick in 0..40 {
        tick_with(&mut game, &mut clock, &look);
        let now = arms(&mut game, &mut renderer);
        if let Some(before) = before {
            for (side, (now, before)) in ["left", "right"].iter().zip(now.iter().zip(before)) {
                assert!(
                    now[1].distance(before[1]) < 0.03,
                    "tick {tick}: the {side} elbow jumped from {:?} to {:?}",
                    before[1],
                    now[1]
                );
            }
        }
        before = Some(now);
    }

    let stopped = before.expect("the view turned");
    assert!(
        stopped.iter().all(|arm| hang_under_the_line(*arm) > 0.02),
        "the elbows hang under the line from shoulder to hand: {stopped:?}"
    );
    for tick in 0..6 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());

        let now = arms(&mut game, &mut renderer);

        for (side, (now, stopped)) in ["left", "right"].iter().zip(now.iter().zip(stopped)) {
            for (name, (now, stopped)) in ["shoulder", "elbow", "hand"]
                .iter()
                .zip(now.iter().zip(stopped))
            {
                assert!(
                    now.abs_diff_eq(stopped, IDLE_DRIFT),
                    "tick {tick} after the view stopped: the {side} {name} moved from {stopped:?} \
                     to {now:?}"
                );
            }
        }
    }
}

/// An arena whose floor is `boxes` alone, the player at the origin facing +Z.
fn arena_of_boxes(boxes: &[(Vec3, Vec3)]) -> Arc<crate::arena::Arena> {
    let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
    arena.meshes = boxes
        .iter()
        .map(|&(min, max)| crate::test_support::box_mesh(min, max))
        .collect();
    arena.material_names = vec![None; arena.meshes.len()];
    Arc::new(arena)
}

/// What lies in the strip of floor `x` wide and `z` long that a crawl crosses.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gap {
    /// Nothing: the ball falls the whole way.
    Hole,
    /// A floor whose top is at this height, in metres: below 0 a step down, above it a ledge.
    Floor(f32),
}

/// A 60 m floor with the strip of `x` and `z` (each `(from, to)`) made a `gap`.
fn floor_with_a_gap(
    gap: Gap,
    (x0, x1): (f32, f32),
    (z0, z1): (f32, f32),
) -> Arc<crate::arena::Arena> {
    let (low, high) = (-30.0, 30.0);
    let slab = |min: Vec3, max: Vec3| (Vec3::new(min.x, -1.0, min.z), Vec3::new(max.x, 0.0, max.z));
    let mut boxes = vec![
        slab(Vec3::new(low, 0.0, low), Vec3::new(x0, 0.0, high)),
        slab(Vec3::new(x1, 0.0, low), Vec3::new(high, 0.0, high)),
        slab(Vec3::new(x0, 0.0, low), Vec3::new(x1, 0.0, z0)),
        slab(Vec3::new(x0, 0.0, z1), Vec3::new(x1, 0.0, high)),
    ];
    if let Gap::Floor(top) = gap {
        boxes.push((Vec3::new(x0, top - 1.0, z0), Vec3::new(x1, top, z1)));
    }
    arena_of_boxes(&boxes)
}

/// The drawn arms after a frame: `[left, right]`, each `[shoulder, elbow, hand]` in the world.
type Arms = [[Vec3; 3]; 2];

const LEFT: usize = 0;
const RIGHT: usize = 1;
const ELBOW: usize = 1;
const HAND: usize = 2;

/// A player of the shipped crouch and prone legs in `arena` playing `script`, drawn from the first
/// person or, with `observer`, the observer's view. The arms' places after each tick's frame.
fn session(
    arena: Arc<crate::arena::Arena>,
    observer: bool,
    script: &[SearchlightCommand],
) -> Vec<Arms> {
    let models = held_models();
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mode = ArenaMode::without_waves(arena, config).with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    settle(&mut game, &mut clock);
    if observer {
        run_observer(&mut game);
    }
    let mut renderer = HeldRenderer::default();
    let model = if observer {
        &models.full_body
    } else {
        &models.body
    };
    let arm = |renderer: &HeldRenderer, bone: &str, side: &str| {
        Vec3::from(
            joint_in_world(model, &renderer.skinned[0], &format!("{bone}_{side}")).translation,
        )
    };
    script
        .iter()
        .map(|command| {
            tick_with(&mut game, &mut clock, command);
            held_frame(&mut game, &mut renderer, 1.0);
            ["l", "r"]
                .map(|side| ["upperarm", "lowerarm", "hand"].map(|bone| arm(&renderer, bone, side)))
        })
        .collect()
}

/// The ticks a session lies down and rests for before it moves.
const PRONE_SETTLE_TICKS: usize = 150;

/// `forward` of the way ahead (0 standing still), holding `lean`.
fn moving(lean: Option<LeanSide>, forward: f32) -> SearchlightCommand {
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward,
            ..moho_physics::CharacterCommand::default()
        },
        lean,
        ..SearchlightCommand::default()
    }
}

/// A script that lies down and rests holding `lean`, then crawls forward for `ticks`.
fn crawl_script(lean: Option<LeanSide>, ticks: usize) -> Vec<SearchlightCommand> {
    std::iter::once(prone_command())
        .chain(std::iter::repeat_n(
            moving(lean, 0.0),
            PRONE_SETTLE_TICKS - 1,
        ))
        .chain(std::iter::repeat_n(moving(lean, 1.0), ticks))
        .collect()
}

/// The ticks a gap test crawls for after it has lain down.
const CRAWL_TICKS: usize = 130;

/// A crawl, leaning right, over `gap` under the right elbow, and the same crawl over plain floor,
/// with the range of `z` the gap spans. The gap is wide enough for the elbow's ball to drop through
/// and runs from where the right elbow is 30 ticks into the crawl to where it is 90 ticks in.
fn crawl_over(gap: Gap, observer: bool) -> (Vec<Arms>, Vec<Arms>, (f32, f32)) {
    let script = crawl_script(Some(LeanSide::Right), CRAWL_TICKS);
    let plain_floor = floor_with_a_gap(Gap::Floor(0.0), (-0.1, 0.1), (5.0, 6.0));
    let plain = session(plain_floor, observer, &script);
    let at = |ticks: usize| plain[PRONE_SETTLE_TICKS + ticks][RIGHT][ELBOW];
    let (from, to) = (at(30), at(90));
    // The ball is dropped over the elbow's closing-limit place, which is up to 10 cm inside where
    // a floor-bound elbow is drawn, so the strip reaches that far in.
    let strip = (from.x - 0.07, from.x + 0.19);
    let gapped = session(
        floor_with_a_gap(gap, strip, (from.z, to.z)),
        observer,
        &script,
    );
    (gapped, plain, (from.z, to.z))
}

/// The most the right elbow may fall in a frame: the cap's speed over the frame, and 2 mm.
fn frame_fall_limit() -> f32 {
    crate::tuning::SHIPPED_ELBOW_DROP_SPEED * TICK.as_secs_f32() + 0.002
}

#[track_caller]
fn assert_the_right_elbow_falls_no_faster_than_the_cap(frames: &[Arms], what: &str) {
    let allowed = frame_fall_limit();
    for (tick, pair) in frames.windows(2).enumerate() {
        let fall = pair[0][RIGHT][ELBOW].y - pair[1][RIGHT][ELBOW].y;
        assert!(
            fall <= allowed,
            "{what}: tick {tick}: the right elbow fell {fall} m in a frame, over {allowed} m"
        );
    }
}

/// How far, in degrees, the right arm's elbow is from the direction it closes to with nothing in
/// the way: the rest direction's part square to the line from shoulder to hand.
fn degrees_from_the_closing_limit([shoulder, elbow, hand]: [Vec3; 3]) -> f32 {
    let along = (hand - shoulder).normalize();
    let square = |v: Vec3| v - along * v.dot(along);
    let right = -1.0;
    square(elbow - shoulder)
        .angle_between(square(crate::tuning::SHIPPED_ELBOW_REST.direction(right)))
        .to_degrees()
}

fn check_the_right_elbow_over_a_hole_or_a_step(observer: bool) {
    for gap in [Gap::Hole, Gap::Floor(-0.3)] {
        let what = format!("{gap:?}, observer {observer}");
        let (frames, plain, (z0, z1)) = crawl_over(gap, observer);
        let crawl = PRONE_SETTLE_TICKS..frames.len();
        assert_the_right_elbow_falls_no_faster_than_the_cap(&frames[PRONE_SETTLE_TICKS..], &what);
        for tick in crawl.clone() {
            assert!(
                frames[tick][LEFT][ELBOW].abs_diff_eq(plain[tick][LEFT][ELBOW], 1e-3),
                "{what}: tick {tick}: the left elbow on the floor moved from {:?} to {:?}",
                plain[tick][LEFT][ELBOW],
                frames[tick][LEFT][ELBOW]
            );
            for side in [LEFT, RIGHT] {
                let off = frames[tick][side][HAND].distance(plain[tick][side][HAND]);
                assert!(
                    off <= crate::fp_body::GRIP_TOLERANCE,
                    "{what}: tick {tick}: hand {side} is {off} m off where it is over a floor"
                );
            }
        }

        let over: Vec<usize> = crawl
            .clone()
            .filter(|&tick| (z0 + 0.07..=z1 - 0.07).contains(&plain[tick][RIGHT][ELBOW].z))
            .collect();
        assert!(
            over.len() > 30,
            "{what}: the elbow was over the gap for only {} frames",
            over.len()
        );
        let lowest = over
            .iter()
            .map(|&tick| frames[tick][RIGHT][ELBOW].y)
            .fold(f32::MAX, f32::min);
        assert!(
            lowest < ELBOW_REST_HEIGHT - 1e-3,
            "{what}: over the gap the elbow is still at {lowest} m, on the floor"
        );
        let last = *over.last().expect("the elbow was over the gap");
        let degrees = degrees_from_the_closing_limit(frames[last][RIGHT]);
        assert!(
            degrees <= 3.0,
            "{what}: over the gap the elbow is {degrees} degrees from its closing limit"
        );

        let back = crawl
            .clone()
            .find(|&tick| plain[tick][RIGHT][ELBOW].z >= z1 + 0.07)
            .expect("the crawl left the gap behind");
        for tick in back + 1..frames.len() {
            let (now, floor) = (frames[tick][RIGHT][ELBOW].y, plain[tick][RIGHT][ELBOW].y);
            assert!(
                now >= floor - 1e-3 && now <= floor + 1e-3,
                "{what}: tick {tick}: back over the floor the elbow is at {now} m, the floor's \
                 is {floor} m"
            );
        }
    }
}

#[test]
fn a_prone_elbow_over_a_hole_or_a_step_falls_no_faster_than_the_cap_and_is_back_on_the_floor_at_once()
 {
    check_the_right_elbow_over_a_hole_or_a_step(false);
}

#[test]
fn the_observers_prone_elbow_over_a_hole_or_a_step_falls_no_faster_than_the_cap_and_is_back_on_the_floor_at_once()
 {
    check_the_right_elbow_over_a_hole_or_a_step(true);
}

fn check_the_right_elbow_on_a_ledge(observer: bool) {
    let ledge = 0.08;
    let what = format!("a ledge, observer {observer}");
    let (frames, plain, (z0, z1)) = crawl_over(Gap::Floor(ledge), observer);
    let crawl = PRONE_SETTLE_TICKS..frames.len();
    assert_the_right_elbow_falls_no_faster_than_the_cap(&frames[PRONE_SETTLE_TICKS..], &what);

    let on = crawl
        .clone()
        .find(|&tick| plain[tick][RIGHT][ELBOW].z >= z0 + 0.07)
        .expect("the elbow reached the ledge");
    let past = crawl
        .clone()
        .find(|&tick| plain[tick][RIGHT][ELBOW].z >= z1 - 0.07)
        .expect("the elbow reached the ledge's end");
    for tick in on + 1..past {
        let (now, floor) = (frames[tick][RIGHT][ELBOW].y, plain[tick][RIGHT][ELBOW].y);
        assert!(
            (now - (floor + ledge)).abs() <= 2e-3,
            "{what}: tick {tick}: on the ledge the elbow is at {now} m, expected {} m",
            floor + ledge
        );
    }

    let leaving = crawl
        .clone()
        .find(|&tick| plain[tick][RIGHT][ELBOW].z >= z1 - 0.05)
        .expect("the elbow left the ledge");
    let coming_down = (leaving..frames.len())
        .filter(|&tick| frames[tick][RIGHT][ELBOW].y > plain[tick][RIGHT][ELBOW].y + 2e-3)
        .count();
    assert!(
        coming_down >= 8,
        "{what}: the elbow took {coming_down} frames to come down {ledge} m: too fast for the cap"
    );
    let end = frames.len() - 1;
    assert!(
        (frames[end][RIGHT][ELBOW].y - plain[end][RIGHT][ELBOW].y).abs() <= 1e-3,
        "{what}: the elbow did not come down to the floor"
    );
}

#[test]
fn a_prone_elbow_rises_onto_a_ledge_at_once_and_comes_down_off_it_no_faster_than_the_cap() {
    check_the_right_elbow_on_a_ledge(false);
}

#[test]
fn the_observers_prone_elbow_rises_onto_a_ledge_at_once_and_comes_down_no_faster_than_the_cap() {
    check_the_right_elbow_on_a_ledge(true);
}

/// A player who crawls onto a ledge under the right elbow, crouches, backs away from it and lies
/// down again, and the same player over plain floor. The frames of each, and the tick the second
/// lying down starts at.
fn lie_down_again_off_a_ledge(observer: bool) -> (Vec<Arms>, Vec<Arms>, usize) {
    let lean = Some(LeanSide::Right);
    let plain_floor = floor_with_a_gap(Gap::Floor(0.0), (-0.1, 0.1), (5.0, 6.0));
    let crawled = session(plain_floor.clone(), observer, &crawl_script(lean, 60));
    let at = |ticks: usize| crawled[PRONE_SETTLE_TICKS + ticks][RIGHT][ELBOW];
    let (from, to) = (at(25), at(55));
    let ledge = floor_with_a_gap(
        Gap::Floor(0.08),
        (from.x - 0.07, from.x + 0.19),
        (from.z, to.z),
    );
    let crouch = SearchlightCommand {
        crouch: true,
        ..moving(lean, 0.0)
    };
    let prone = SearchlightCommand {
        prone: true,
        ..moving(lean, 0.0)
    };
    let mut script = crawl_script(lean, 45);
    script.push(crouch);
    script.extend(std::iter::repeat_n(moving(lean, 0.0), 60));
    script.extend(std::iter::repeat_n(moving(lean, -1.0), 120));
    let again = script.len();
    script.push(prone);
    script.extend(std::iter::repeat_n(moving(lean, 0.0), 80));
    (
        session(ledge, observer, &script),
        session(plain_floor, observer, &script),
        again,
    )
}

fn check_lying_down_again_reads_the_floor_whole(observer: bool) {
    let (frames, plain, again) = lie_down_again_off_a_ledge(observer);

    let on_the_ledge = PRONE_SETTLE_TICKS + 44;
    assert!(
        frames[on_the_ledge][RIGHT][ELBOW].y > plain[on_the_ledge][RIGHT][ELBOW].y + 0.05,
        "observer {observer}: the right elbow was not on the ledge before the player stood up"
    );
    for tick in again..frames.len() {
        for side in [LEFT, RIGHT] {
            for (bone, (now, floor)) in frames[tick][side].iter().zip(plain[tick][side]).enumerate()
            {
                assert!(
                    now.abs_diff_eq(floor, 3e-3),
                    "observer {observer}: tick {} after lying down again: arm {side} bone {bone} \
                     is at {now:?}, over plain floor it is at {floor:?}",
                    tick - again
                );
            }
        }
    }
}

#[test]
fn lying_down_again_after_a_ledge_reads_the_floor_whole_with_no_lag_from_the_old_height() {
    check_lying_down_again_reads_the_floor_whole(false);
}

#[test]
fn the_observers_body_lying_down_again_after_a_ledge_reads_the_floor_whole() {
    check_lying_down_again_reads_the_floor_whole(true);
}

/// The commands of a prone range session: lie down, turn the view, fire twice, then reload.
fn prone_range_script(tick: usize) -> SearchlightCommand {
    let firing = tick == 130 || tick == 150;
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            yaw_delta: if tick < 100 { 0.004 } else { 0.0 },
            ..moho_physics::CharacterCommand::default()
        },
        prone: tick == 0,
        fire: firing,
        fire_held: firing,
        reload: tick == 170,
        ..SearchlightCommand::default()
    }
}

/// [`observer_range_game`] on the shipped crouch and prone legs, firing real rounds.
fn prone_range_game(models: &crate::fp_body::HeldModels) -> SearchlightGame {
    let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
    arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 20.0)];
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mode = ArenaMode::without_waves(Arc::new(arena), config).with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    game.simple = false;
    game
}

#[test]
fn elbow_directions_change_no_round() {
    let models = held_models();
    let mut watched = prone_range_game(&models);
    let mut plain = prone_range_game(&models);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut plain_clock = GameClock::new(0.0, 1.0, 1.0);
    let (mut renderer, mut plain_renderer) = (HeldRenderer::default(), HeldRenderer::default());
    run_observer(&mut watched);
    let mut fired = 0;

    for tick in 0..200 {
        let command = prone_range_script(tick);
        tick_with(&mut watched, &mut clock, &command);
        tick_with(&mut plain, &mut plain_clock, &command);
        held_frame(&mut watched, &mut renderer, 1.0);
        held_frame(&mut plain, &mut plain_renderer, 1.0);

        assert_eq!(
            watched.sim().round_traces(),
            plain.sim().round_traces(),
            "tick {tick}: the rounds' paths"
        );
        assert_eq!(
            watched.sim().rounds_in_flight(),
            plain.sim().rounds_in_flight(),
            "tick {tick}: the rounds in the air"
        );
        assert_eq!(
            watched.sim().player(),
            plain.sim().player(),
            "tick {tick}: the player"
        );
        assert_eq!(
            watched
                .sim()
                .player_animator()
                .expect("the player animates")
                .elbow_directions(),
            [None, None],
            "tick {tick}: the sim's own animator was given an elbow direction"
        );
        fired += plain.sim().round_traces().len();
    }

    assert_eq!(
        plain.sim().player().stance,
        moho_physics::Stance::Prone,
        "the player lay down"
    );
    assert!(fired > 0, "the script fired no round");
    assert!(
        (camera_eye(&renderer).distance(camera_eye(&plain_renderer)) - 3.0).abs() < 0.05,
        "the view really was the observer's: {:?}",
        camera_eye(&renderer)
    );
}
