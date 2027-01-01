//! The low-ready key's request and the fire and aim levels the game puts on each command.

use moho_app::GameClock;
use moho_input::bindings::ActionMode;
use moho_input::key::MouseButton;
use searchlight_rules::CarryRequest;

use super::test_fixtures::{TAB, arena_arena, arena_config, hold_aim, tick_with};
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

/// A game with the default controls as the player gets them: Alt toggles the carry.
fn game() -> SearchlightGame {
    let mut game = super::test_fixtures::game();
    let bindings = load_bindings(&BTreeMap::new(), &BTreeMap::new());
    *game.input_mut() = build_action_map(bindings, &Prefs::default());
    game
}

fn b(game: &mut SearchlightGame, down: bool) {
    game.input_mut().key(Key::Alt, down);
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

const ALT: Input = Input::Key(Key::Alt);

/// Sends a key event as the window path does, with a context on `clock`.
fn route(
    game: &mut SearchlightGame,
    clock: &GameClock,
    input: Input,
    pressed: bool,
    repeat: bool,
    is_synthetic: bool,
) {
    let mut ctx = EventContext::new(clock, None, None);
    game.route_key_event(&mut ctx, input, pressed, repeat, is_synthetic);
}

fn alt(game: &mut SearchlightGame, clock: &GameClock, pressed: bool) {
    route(game, clock, ALT, pressed, false, false);
}

fn focus(game: &mut SearchlightGame, clock: &GameClock, focused: bool) {
    let mut ctx = EventContext::new(clock, None, None);
    game.event(&mut ctx, Event::Window(WindowEvent::Focused(focused)));
}

/// Takes the next command and ticks the sim on it; returns its carry request.
fn play_tick(game: &mut SearchlightGame, clock: &mut GameClock) -> Option<CarryRequest> {
    let command = game.command();
    tick_with(game, clock, &command.sim);
    command.low_ready
}

/// A default game (Alt toggles) with the weapon shouldered or, when `lowered`, lowered by a tap
/// of Alt; the key is up.
fn game_with_the_weapon(lowered: bool) -> (SearchlightGame, GameClock) {
    let mut game = game();
    let mut clock = GameClock::default();
    if lowered {
        alt(&mut game, &clock, true);
        play_tick(&mut game, &mut clock);
        alt(&mut game, &clock, false);
        play_tick(&mut game, &mut clock);
    }
    let wanted = if lowered {
        Chosen::LowReady
    } else {
        Chosen::Shouldered
    };
    assert_eq!(game.sim().chosen_carry(), wanted, "the weapon starts so");
    (game, clock)
}

/// What the carry request and the carry are after Alt is pressed and `leave` takes the window
/// away with the key down, for a weapon `lowered` or not: the request sent on the next command,
/// the carry after it, and the request on the command after that.
fn after_leaving_with_alt_down(
    lowered: bool,
    leave: impl FnOnce(&mut SearchlightGame, &GameClock),
) -> (Option<CarryRequest>, Chosen, Option<CarryRequest>) {
    let (mut game, mut clock) = game_with_the_weapon(lowered);
    let start = game.sim().chosen_carry();
    alt(&mut game, &clock, true);
    play_tick(&mut game, &mut clock);
    assert_ne!(game.sim().chosen_carry(), start, "the press acts at once");

    leave(&mut game, &clock);
    let restored = play_tick(&mut game, &mut clock);
    let carry = game.sim().chosen_carry();
    let after = play_tick(&mut game, &mut clock);

    (restored, carry, after)
}

fn put_back(lowered: bool) -> (Option<CarryRequest>, Chosen) {
    let request = if lowered {
        CarryRequest::Lower
    } else {
        CarryRequest::Raise
    };
    let carry = if lowered {
        Chosen::LowReady
    } else {
        Chosen::Shouldered
    };
    (Some(request), carry)
}

#[test]
fn alt_lowers_the_weapon_and_alt_again_raises_it() {
    let mut game = game();
    let mut clock = GameClock::default();

    alt(&mut game, &clock, true);
    let first = play_tick(&mut game, &mut clock);
    let lowered = game.sim().chosen_carry();
    alt(&mut game, &clock, false);
    play_tick(&mut game, &mut clock);
    let still_lowered = game.sim().chosen_carry();
    alt(&mut game, &clock, true);
    let second = play_tick(&mut game, &mut clock);
    let raised = game.sim().chosen_carry();

    assert_eq!([first, second], [Some(CarryRequest::Toggle); 2]);
    assert_eq!(
        [lowered, still_lowered, raised],
        [Chosen::LowReady, Chosen::LowReady, Chosen::Shouldered]
    );
}

#[test]
fn alt_while_aiming_leaves_the_weapon_up_and_the_player_aiming() {
    let mut game = game();
    let mut clock = GameClock::default();
    hold_aim(&mut game);

    alt(&mut game, &clock, true);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command.sim);
    let still_aiming = game.command().aiming;

    assert_eq!(
        command.low_ready,
        Some(CarryRequest::Toggle),
        "Alt is read while aiming"
    );
    assert!(command.aiming);
    assert_eq!(game.sim().chosen_carry(), Chosen::Shouldered);
    assert_eq!(game.sim().carry_pose(), CarryPose::Shouldered);
    assert!(still_aiming);
}

#[test]
fn losing_focus_with_the_key_down_puts_the_carry_back() {
    for lowered in [false, true] {
        for synthetic_release_first in [false, true] {
            let leaving = |game: &mut SearchlightGame, clock: &GameClock| {
                if synthetic_release_first {
                    route(game, clock, ALT, false, false, true);
                }
                focus(game, clock, false);
            };

            let (restored, carry, after) = after_leaving_with_alt_down(lowered, leaving);

            let (request, expected) = put_back(lowered);
            let case =
                format!("lowered {lowered}, synthetic release first {synthetic_release_first}");
            assert_eq!(restored, request, "{case}");
            assert_eq!(carry, expected, "{case}");
            assert_eq!(after, None, "sent once: {case}");
        }
    }
}

#[test]
fn losing_focus_with_the_key_down_leaves_a_later_press_working() {
    let (mut game, mut clock) = game_with_the_weapon(false);
    alt(&mut game, &clock, true);
    play_tick(&mut game, &mut clock);
    focus(&mut game, &clock, false);
    play_tick(&mut game, &mut clock);

    focus(&mut game, &clock, true);
    alt(&mut game, &clock, true);
    let pressed_again = play_tick(&mut game, &mut clock);

    assert_eq!(pressed_again, Some(CarryRequest::Toggle));
    assert_eq!(game.sim().chosen_carry(), Chosen::LowReady);
}

#[test]
fn a_window_mode_change_with_the_key_down_puts_the_carry_back() {
    for lowered in [false, true] {
        let leaving = |game: &mut SearchlightGame, _clock: &GameClock| {
            game.window_mode_applied(WindowMode::Borderless);
        };

        let (restored, carry, after) = after_leaving_with_alt_down(lowered, leaving);

        let (request, expected) = put_back(lowered);
        assert_eq!(restored, request, "lowered {lowered}");
        assert_eq!(carry, expected, "lowered {lowered}");
        assert_eq!(after, None, "sent once: lowered {lowered}");
    }
}

#[test]
fn alt_on_an_inventory_screen_does_not_touch_the_weapon() {
    let (mut game, mut clock) = game_with_the_weapon(false);

    route(&mut game, &clock, TAB, true, false, false);
    assert_eq!(game.screen, Screen::Inventory);
    alt(&mut game, &clock, true);
    alt(&mut game, &clock, false);
    route(
        &mut game,
        &clock,
        Input::Key(Key::Escape),
        true,
        false,
        false,
    );
    assert_eq!(game.screen, Screen::Playing);
    let on_closing = play_tick(&mut game, &mut clock);
    let carry = game.sim().chosen_carry();
    alt(&mut game, &clock, true);
    let in_play = play_tick(&mut game, &mut clock);

    assert_eq!(on_closing, None);
    assert_eq!(carry, Chosen::Shouldered);
    assert_eq!(
        (in_play, game.sim().chosen_carry()),
        (Some(CarryRequest::Toggle), Chosen::LowReady),
        "Alt in play still lowers it"
    );
}

#[test]
fn firing_then_losing_focus_with_the_key_down_leaves_the_weapon_up() {
    let (mut game, mut clock) = game_with_the_weapon(false);
    alt(&mut game, &clock, true);
    play_tick(&mut game, &mut clock);
    assert_eq!(game.sim().chosen_carry(), Chosen::LowReady);
    route(
        &mut game,
        &clock,
        Input::Mouse(MouseButton::Left),
        true,
        false,
        false,
    );
    play_tick(&mut game, &mut clock);
    assert_eq!(
        game.sim().chosen_carry(),
        Chosen::Shouldered,
        "the pull raised the weapon"
    );

    focus(&mut game, &clock, false);
    let restored = play_tick(&mut game, &mut clock);

    assert_eq!(restored, Some(CarryRequest::Raise));
    assert_eq!(game.sim().chosen_carry(), Chosen::Shouldered);
}

#[test]
fn losing_focus_after_the_key_is_let_go_keeps_the_new_carry() {
    let (mut game, mut clock) = game_with_the_weapon(false);
    alt(&mut game, &clock, true);
    play_tick(&mut game, &mut clock);
    alt(&mut game, &clock, false);
    play_tick(&mut game, &mut clock);

    focus(&mut game, &clock, false);
    let next = play_tick(&mut game, &mut clock);

    assert_eq!(next, None);
    assert_eq!(game.sim().chosen_carry(), Chosen::LowReady);
}

#[test]
fn a_synthetic_or_repeated_press_does_not_toggle() {
    for (repeat, is_synthetic) in [(false, true), (true, false), (true, true)] {
        let (mut game, mut clock) = game_with_the_weapon(false);
        alt(&mut game, &clock, true);
        play_tick(&mut game, &mut clock);
        focus(&mut game, &clock, false);
        play_tick(&mut game, &mut clock);
        focus(&mut game, &clock, true);

        route(&mut game, &clock, ALT, true, repeat, is_synthetic);
        let coming_back = play_tick(&mut game, &mut clock);
        let carry = game.sim().chosen_carry();
        route(&mut game, &clock, ALT, false, false, false);
        play_tick(&mut game, &mut clock);
        alt(&mut game, &clock, true);
        let real_press = play_tick(&mut game, &mut clock);

        let case = format!("repeat {repeat}, synthetic {is_synthetic}");
        assert_eq!(coming_back, None, "{case}");
        assert_eq!(carry, Chosen::Shouldered, "{case}");
        assert_eq!(real_press, Some(CarryRequest::Toggle), "{case}");
    }
}

#[test]
fn a_synthetic_press_of_another_key_still_acts() {
    let mut game = game();
    let clock = GameClock::default();

    route(&mut game, &clock, Input::Key(Key::W), true, false, true);
    let command = game.command();

    assert_eq!(command.movement.forward, 1.0);
}

#[test]
fn two_window_events_with_the_key_down_still_put_the_carry_back() {
    for lowered in [false, true] {
        for second_is_a_mode_change in [false, true] {
            let leaving = |game: &mut SearchlightGame, clock: &GameClock| {
                focus(game, clock, false);
                if second_is_a_mode_change {
                    game.window_mode_applied(WindowMode::Borderless);
                } else {
                    focus(game, clock, false);
                }
            };

            let (restored, carry, after) = after_leaving_with_alt_down(lowered, leaving);

            let (request, expected) = put_back(lowered);
            let case = format!("lowered {lowered}, mode change second {second_is_a_mode_change}");
            assert_eq!(restored, request, "{case}");
            assert_eq!(carry, expected, "{case}");
            assert_eq!(after, None, "{case}");
        }
    }
}

#[test]
fn pressing_and_leaving_the_window_within_one_tick_leaves_the_carry_alone() {
    for lowered in [false, true] {
        for by_mode_change in [false, true] {
            let (mut game, mut clock) = game_with_the_weapon(lowered);
            let start = game.sim().chosen_carry();

            alt(&mut game, &clock, true);
            if by_mode_change {
                game.window_mode_applied(WindowMode::Borderless);
            } else {
                focus(&mut game, &clock, false);
            }
            let next = play_tick(&mut game, &mut clock);
            let after = play_tick(&mut game, &mut clock);

            let case = format!("lowered {lowered}, mode change {by_mode_change}");
            assert_eq!(game.sim().chosen_carry(), start, "{case}");
            assert_eq!(
                [next, after].map(|r| r != Some(CarryRequest::Toggle)),
                [true; 2]
            );
        }
    }
}

#[test]
fn opening_a_screen_with_the_key_down_keeps_the_new_carry() {
    let (mut game, mut clock) = game_with_the_weapon(false);
    alt(&mut game, &clock, true);
    play_tick(&mut game, &mut clock);
    assert_eq!(game.sim().chosen_carry(), Chosen::LowReady);

    route(&mut game, &clock, TAB, true, false, false);
    assert_eq!(game.screen, Screen::Inventory);
    focus(&mut game, &clock, false);
    route(
        &mut game,
        &clock,
        Input::Key(Key::Escape),
        true,
        false,
        false,
    );
    let next = play_tick(&mut game, &mut clock);

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(next, None);
    assert_eq!(game.sim().chosen_carry(), Chosen::LowReady);
}
