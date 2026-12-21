//! The low-ready key's request and the fire and aim levels the game puts on each command.

use moho_input::bindings::ActionMode;
use moho_input::key::MouseButton;
use searchlight_rules::CarryRequest;

use super::test_fixtures::{arena_arena, arena_config, game};
use super::*;
use crate::input::{build_action_map, load_bindings};

/// A game whose `low_ready` key is in `mode`, with every other setting default.
fn game_with_low_ready(mode: ActionMode) -> SearchlightGame {
    let modes = BTreeMap::from([("low_ready".to_owned(), mode.name().to_owned())]);
    let bindings = load_bindings(&BTreeMap::new(), &modes);
    let mut game = game();
    *game.input_mut() = build_action_map(bindings, &Prefs::default());
    game
}

fn b(game: &mut SearchlightGame, down: bool) {
    game.input_mut().key(Key::B, down);
}

#[test]
fn in_hold_mode_b_lowers_while_held_and_raises_on_release() {
    let mut game = game_with_low_ready(ActionMode::Hold);

    b(&mut game, true);
    let pressed = game.command().low_ready;
    let held = game.command().low_ready;
    b(&mut game, false);
    let released = game.command().low_ready;
    let after = game.command().low_ready;

    assert_eq!(
        [pressed, held, released, after],
        [
            Some(CarryRequest::Lower),
            None,
            Some(CarryRequest::Raise),
            None
        ]
    );
}

#[test]
fn in_toggle_mode_b_after_a_fire_raise_sends_one_toggle() {
    let mut game = game_with_low_ready(ActionMode::Toggle);
    b(&mut game, true);
    let lowering = game.command().low_ready;
    b(&mut game, false);
    let key_up = game.command().low_ready;
    // The sim raises the rifle for a pull; the key's latch is not told.
    game.input_mut().mouse_button(MouseButton::Left, true);
    let fired = game.command();
    game.input_mut().mouse_button(MouseButton::Left, false);
    let _trigger_up = game.command();

    b(&mut game, true);
    let pressed_again = game.command().low_ready;
    let held = game.command().low_ready;
    b(&mut game, false);
    let released_again = game.command().low_ready;

    assert_eq!(lowering, Some(CarryRequest::Toggle));
    assert_eq!(key_up, None, "letting go of the key requests nothing");
    assert_eq!(fired.low_ready, None, "firing is not a carry request");
    assert_eq!(
        [pressed_again, held, released_again],
        [Some(CarryRequest::Toggle), None, None],
        "one press, one toggle"
    );
}

#[test]
fn fire_held_and_aiming_follow_the_levels_every_tick() {
    let mut game = game();

    game.input_mut().mouse_button(MouseButton::Left, true);
    game.input_mut().mouse_button(MouseButton::Right, true);
    let both_down = game.command();
    let both_held = game.command();
    game.input_mut().mouse_button(MouseButton::Left, false);
    let fire_up = game.command();
    let aim_held = game.command();
    game.input_mut().mouse_button(MouseButton::Right, false);
    let aim_up = game.command();
    let idle = game.command();

    let levels = [both_down, both_held, fire_up, aim_held, aim_up, idle]
        .map(|command| (command.fire_held, command.aiming));
    assert_eq!(
        levels,
        [
            (true, true),
            (true, true),
            (false, true),
            (false, true),
            (false, false),
            (false, false)
        ]
    );
}

/// What the sim shows of the player and the weapon, for comparing two runs.
fn shown_after(commands: &[SearchlightCommand]) -> String {
    let mut sim = SearchlightSim::start(arena_arena(), arena_config());
    for command in commands {
        sim.tick(command, 1.0 / 60.0);
    }
    format!(
        "{:?} {:?} {:?} {:?}",
        sim.player(),
        sim.weapon_readout(),
        sim.round_traces(),
        sim.player_kick()
    )
}

#[test]
fn the_new_fields_change_no_sim_state_until_the_sim_reads_them() {
    let plain: Vec<SearchlightCommand> = (0..90)
        .map(|tick| SearchlightCommand {
            fire: tick % 20 == 0,
            fire_held: tick % 20 < 5,
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        })
        .collect();
    let requests = [
        Some(CarryRequest::Toggle),
        Some(CarryRequest::Lower),
        Some(CarryRequest::Raise),
        None,
    ];
    let with_new_fields: Vec<SearchlightCommand> = plain
        .iter()
        .enumerate()
        .map(|(tick, command)| SearchlightCommand {
            low_ready: requests[tick % requests.len()],
            aiming: tick % 3 != 0,
            ..*command
        })
        .collect();

    let without = shown_after(&plain);
    let with = shown_after(&with_new_fields);

    assert_eq!(without, with);
}
