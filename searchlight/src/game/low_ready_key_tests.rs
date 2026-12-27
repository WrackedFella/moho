//! The low-ready key's request and the fire and aim levels the game puts on each command.

use moho_app::GameClock;
use moho_input::bindings::ActionMode;
use moho_input::key::MouseButton;
use searchlight_rules::CarryRequest;

use super::test_fixtures::{TAB, arena_arena, arena_config, game};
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

#[test]
fn two_taps_in_one_tick_leave_the_weapon_as_it_was() {
    let mut game = game_with_low_ready(ActionMode::Toggle);

    b(&mut game, true);
    b(&mut game, false);
    b(&mut game, true);
    b(&mut game, false);
    let request = game.command().low_ready;

    assert_eq!(request, None);
}

#[test]
fn in_hold_mode_a_tap_inside_one_tick_ends_raised() {
    let mut game = game_with_low_ready(ActionMode::Hold);

    b(&mut game, true);
    b(&mut game, false);
    let tapped = game.command().low_ready;
    let after = game.command().low_ready;

    assert_eq!(tapped, Some(CarryRequest::Raise));
    assert_eq!(after, None);
}

#[test]
fn in_hold_mode_a_release_and_re_press_inside_one_tick_ends_lowered() {
    let mut game = game_with_low_ready(ActionMode::Hold);
    b(&mut game, true);
    let _down = game.command();

    b(&mut game, false);
    b(&mut game, true);
    let again = game.command().low_ready;

    assert_eq!(again, Some(CarryRequest::Lower));
}

#[test]
fn in_hold_mode_losing_focus_with_b_held_still_raises_and_keeps_other_edges() {
    let mut game = game_with_low_ready(ActionMode::Hold);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    b(&mut game, true);
    let _down = game.command();
    game.input_mut().mouse_button(MouseButton::Left, true);

    game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
    let next = game.command();
    let after = game.command();

    assert_eq!(next.low_ready, Some(CarryRequest::Raise));
    assert!(next.fire, "the fire press is not discarded");
    assert_eq!(after.low_ready, None);
}

#[test]
fn in_hold_mode_a_window_mode_change_with_b_held_still_raises_and_keeps_other_edges() {
    let mut game = game_with_low_ready(ActionMode::Hold);
    b(&mut game, true);
    let _down = game.command();
    game.input_mut().mouse_button(MouseButton::Left, true);

    game.window_mode_applied(WindowMode::Borderless);
    let next = game.command();

    assert_eq!(next.low_ready, Some(CarryRequest::Raise));
    assert!(next.fire, "the fire press is not discarded");
}

#[test]
fn in_toggle_mode_a_press_after_losing_focus_still_toggles() {
    let mut game = lowered_by_a_toggle_press();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
    let _quiet = game.command();

    b(&mut game, true);
    let pressed = game.command().low_ready;

    assert_eq!(pressed, Some(CarryRequest::Toggle));
}

/// A toggle-mode game whose rifle was lowered by one press of B.
fn lowered_by_a_toggle_press() -> SearchlightGame {
    let mut game = game_with_low_ready(ActionMode::Toggle);
    b(&mut game, true);
    assert_eq!(game.command().low_ready, Some(CarryRequest::Toggle));
    b(&mut game, false);
    assert_eq!(game.command().low_ready, None);
    game
}

#[test]
fn in_toggle_mode_an_inventory_opened_and_closed_within_one_tick_sends_no_request() {
    let mut game = lowered_by_a_toggle_press();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);
    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    let next = game.command().low_ready;

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(next, None);
}

#[test]
fn in_toggle_mode_losing_focus_sends_no_request() {
    let mut game = lowered_by_a_toggle_press();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
    let next = game.command().low_ready;
    let after = game.command().low_ready;

    assert_eq!([next, after], [None, None]);
}

#[test]
fn in_toggle_mode_a_window_mode_change_sends_no_request() {
    let mut game = lowered_by_a_toggle_press();

    game.window_mode_applied(WindowMode::Borderless);
    let next = game.command().low_ready;
    let after = game.command().low_ready;

    assert_eq!([next, after], [None, None]);
}
