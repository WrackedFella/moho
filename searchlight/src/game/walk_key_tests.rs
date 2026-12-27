//! The walk key's level on each command: a toggle that survives screens, or a held key.

use moho_app::GameClock;
use moho_input::bindings::ActionMode;

use super::test_fixtures::{BACKTICK, TAB, game, open_the_console};
use super::*;
use crate::input::{build_action_map, load_bindings};

/// A game whose `walk` key is in `mode`, with every other setting default.
fn game_with_walk(mode: ActionMode) -> SearchlightGame {
    let modes = BTreeMap::from([("walk".to_owned(), mode.name().to_owned())]);
    let bindings = load_bindings(&BTreeMap::new(), &modes);
    let mut game = game();
    *game.input_mut() = build_action_map(bindings, &Prefs::default());
    game
}

fn slash(game: &mut SearchlightGame, down: bool) {
    game.input_mut().key(Key::Slash, down);
}

/// A game in toggle mode that has been walking since one tap of the key, with the key up.
fn toggled_on() -> SearchlightGame {
    let mut game = game_with_walk(ActionMode::Toggle);
    slash(&mut game, true);
    assert!(game.command().walk, "the first press turns Walk on");
    slash(&mut game, false);
    assert!(game.command().walk, "letting go leaves it on");
    game
}

#[test]
fn a_second_press_returns_the_jog() {
    let mut game = game_with_walk(ActionMode::Toggle);
    game.input_mut().key(Key::W, true);

    slash(&mut game, true);
    let first_press = game.command();
    slash(&mut game, false);
    let first_up = game.command();
    slash(&mut game, true);
    let second_press = game.command();
    slash(&mut game, false);
    let second_up = game.command();

    let levels = [first_press, first_up, second_press, second_up]
        .map(|command| (command.walk, command.movement.forward));
    assert_eq!(
        levels,
        [(true, 1.0), (true, 1.0), (false, 1.0), (false, 1.0)]
    );
}

#[test]
fn several_taps_in_one_tick_flip_walk_only_when_odd() {
    // (walking before, taps inside one tick)
    let rows = [(false, 2), (true, 2), (false, 3), (true, 3)];

    let after = rows.map(|(before, taps)| {
        let mut game = if before {
            toggled_on()
        } else {
            game_with_walk(ActionMode::Toggle)
        };
        for _ in 0..taps {
            slash(&mut game, true);
            slash(&mut game, false);
        }
        game.command().walk
    });

    assert_eq!(after, [false, true, true, false]);
}

#[test]
fn in_hold_mode_walk_follows_the_key() {
    let mut game = game_with_walk(ActionMode::Hold);
    game.input_mut().key(Key::W, true);

    slash(&mut game, true);
    let pressed = game.command().walk;
    let held = game.command().walk;
    slash(&mut game, false);
    let released = game.command().walk;
    let after = game.command().walk;
    slash(&mut game, true);
    let pressed_again = game.command().walk;

    assert_eq!(
        [pressed, held, released, after, pressed_again],
        [true, true, false, false, true]
    );
}

#[test]
fn in_hold_mode_walk_is_off_while_a_screen_has_the_input() {
    let mut game = game_with_walk(ActionMode::Hold);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    slash(&mut game, true);
    assert!(game.command().walk, "held in play");

    game.route_input(&mut ctx, TAB, true, false);
    let on_the_inventory = game.command().walk;
    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    let after_closing = game.command().walk;

    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(
        [on_the_inventory, after_closing],
        [false, false],
        "the screen took the key; it must be pressed again"
    );
}

#[test]
fn a_toggled_walk_outlasts_the_inventory_the_pause_menu_and_the_console() {
    let mut game = toggled_on();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);
    let under_the_inventory = game.command().walk;
    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    assert_eq!(game.screen, Screen::Playing);
    let after_the_inventory = game.command().walk;

    game.open_character();
    assert_eq!(game.screen, Screen::Character);
    let under_the_character_screen = game.command().walk;
    game.enter_play();
    let after_the_character_screen = game.command().walk;

    game.pause();
    game.command();
    game.enter_play();
    let after_the_pause_menu = game.command().walk;

    open_the_console(&mut game, &clock);
    game.command();
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    assert_eq!(routing, Routing::Closed);
    let after_the_console = game.command().walk;

    assert_eq!(
        [
            under_the_inventory,
            after_the_inventory,
            under_the_character_screen,
            after_the_character_screen,
            after_the_pause_menu,
            after_the_console
        ],
        [true; 6]
    );
    slash(&mut game, true);
    let one_press_later = game.command().walk;
    assert!(!one_press_later, "one press still turns it off");
}

#[test]
fn inventory_opened_and_closed_within_one_tick_keeps_a_toggled_walk() {
    let mut game = toggled_on();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.route_input(&mut ctx, TAB, true, false);
    assert_eq!(game.screen, Screen::Inventory);
    game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
    let next = game.command().walk;

    assert_eq!(game.screen, Screen::Playing);
    assert!(next, "a toggled Walk outlasts the inventory");
}

#[test]
fn character_screen_opened_and_closed_within_one_tick_keeps_a_toggled_walk() {
    let mut game = toggled_on();

    game.open_character();
    assert_eq!(game.screen, Screen::Character);
    game.enter_play();
    let next = game.command().walk;

    assert!(next, "a toggled Walk outlasts the character screen");
}

#[test]
fn console_opened_and_closed_within_one_tick_keeps_a_toggled_walk() {
    let mut game = toggled_on();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    let opened = game.route_input(&mut ctx, BACKTICK, true, false);
    let closed = game.route_input(&mut ctx, BACKTICK, true, false);
    let next = game.command().walk;

    assert_eq!((opened, closed), (Routing::Opened, Routing::Closed));
    assert!(next, "a toggled Walk outlasts the console");
}

#[test]
fn losing_focus_does_not_flip_a_toggled_walk() {
    let mut game = toggled_on();
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
    let next = game.command().walk;
    let after = game.command().walk;
    slash(&mut game, true);
    let pressed = game.command().walk;

    assert_eq!([next, after, pressed], [true, true, false]);
}

#[test]
fn a_window_mode_change_does_not_flip_a_toggled_walk() {
    let mut game = toggled_on();

    game.window_mode_applied(WindowMode::Borderless);
    let next = game.command().walk;
    let after = game.command().walk;
    slash(&mut game, true);
    let pressed = game.command().walk;

    assert_eq!([next, after, pressed], [true, true, false]);
}
