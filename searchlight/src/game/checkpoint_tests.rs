//! The view of a return to a checkpoint: it jumps to the checkpoint and does not slide there.

use std::f32::consts::PI;

use moho_app::GameClock;
use moho_input::bindings::ActionBindings;

use super::*;
use crate::control::ControlAction;
use crate::test_support::{
    arena_with_controls, mag, rifle_from, test_config, wave_tuning, with_actions,
};

/// A command that moves, turns and looks as given, and presses use when `used`.
fn acting(forward: f32, turn: (f32, f32), used: bool) -> SearchlightCommand {
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward,
            yaw_delta: turn.0,
            pitch_delta: turn.1,
            ..moho_physics::CharacterCommand::default()
        },
        use_pressed: used,
        ..SearchlightCommand::default()
    }
}

/// A game on a level without enemies whose player stands at the origin facing +Z, with a save
/// post 1 m ahead and a return post 1 m behind.
fn game_with_checkpoint_posts() -> SearchlightGame {
    let save = (Vec3::new(-1.5, 0.0, 1.0), Vec3::new(1.5, 2.0, 1.4));
    let back = (Vec3::new(-1.5, 0.0, -1.4), Vec3::new(1.5, 2.0, -1.0));
    let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], &[save, back]);
    let arena = with_actions(
        arena,
        &[
            ControlAction::SaveCheckpoint,
            ControlAction::ReturnToCheckpoint,
        ],
    );
    let mode = ArenaMode::for_level(
        arena,
        test_config(rifle_from(mag(30, 5)), vec![]),
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

#[test]
fn a_return_is_drawn_at_the_checkpoint_on_its_first_frame() {
    let mut game = game_with_checkpoint_posts();
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let tick = |game: &mut SearchlightGame, clock: &mut GameClock, command: SearchlightCommand| {
        super::test_fixtures::tick_with(game, clock, &command);
    };
    tick(&mut game, &mut clock, acting(0.0, (0.0, 0.1), false));
    tick(&mut game, &mut clock, acting(0.0, (0.0, 0.0), true));
    let (_, saved) = game.frame_view(1.0);
    tick(&mut game, &mut clock, acting(0.0, (PI, -0.3), false));
    for _ in 0..3 {
        tick(&mut game, &mut clock, acting(1.0, (0.0, 0.0), false));
    }
    let (_, away) = game.frame_view(1.0);
    assert!(
        (away.feet - saved.feet).length() > 0.05,
        "the player walked {} m from the checkpoint",
        (away.feet - saved.feet).length()
    );
    tick(&mut game, &mut clock, acting(0.0, (0.0, 0.0), true));

    tick(&mut game, &mut clock, SearchlightCommand::default());

    let (_, first) = game.frame_view(0.0);
    let (_, last) = game.frame_view(1.0);
    assert!(
        first.feet.abs_diff_eq(saved.feet, 0.01),
        "the first frame draws the feet at {:?}, the checkpoint is at {:?}",
        first.feet,
        saved.feet
    );
    assert!(
        (first.yaw - saved.yaw).abs() < 0.01 && (first.pitch - saved.pitch).abs() < 0.01,
        "the first frame looks yaw {} pitch {}, the checkpoint's is yaw {} pitch {}",
        first.yaw,
        first.pitch,
        saved.yaw,
        saved.pitch
    );
    assert!(
        last.feet.abs_diff_eq(first.feet, 0.01),
        "the last frame of the tick draws the feet at {:?}, the first at {:?}",
        last.feet,
        first.feet
    );
}
