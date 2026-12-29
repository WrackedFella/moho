//! Continue, Load and Save open a screen saying they come in a later build, and Back or Escape
//! return to the menu they were chosen on with nothing changed.

use moho_app::{GameClock, HeadlessLoop, LoopConfig};

use super::test_fixtures::{
    game_with_a_moving_enemy, labels, menu_game, motion, press_down_to, press_keys, title,
};
use super::*;

const LATER_BUILD_TITLE: &str = "Comes in a later build";

/// One row of the scenario outline: a menu and the choice on it that is not built yet.
struct Case {
    menu: &'static str,
    button: MenuAction,
    label: &'static str,
}

const CASES: [Case; 3] = [
    Case {
        menu: "main menu",
        button: MenuAction::Continue,
        label: "Continue",
    },
    Case {
        menu: "main menu",
        button: MenuAction::Load,
        label: "Load",
    },
    Case {
        menu: "pause menu",
        button: MenuAction::Save,
        label: "Save",
    },
];

/// A game with the case's menu open: the main menu, or the pause menu over a game in play.
fn game_on_menu_of(case: &Case, ctx: &mut EventContext<'_>) -> SearchlightGame {
    if case.menu == "main menu" {
        return menu_game();
    }
    let mut game = game_with_a_moving_enemy();
    press_keys(&mut game, ctx, &[Key::Escape]);
    assert_eq!(game.screen, Screen::Paused, "Escape did not pause");
    game
}

fn choose(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, case: &Case) {
    press_down_to(game, ctx, case.button);
    press_keys(game, ctx, &[Key::Enter]);
}

#[test]
fn continue_load_and_save_open_the_not_in_this_build_screen() {
    for case in CASES {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut game = game_on_menu_of(&case, &mut ctx);

        choose(&mut game, &mut ctx, &case);

        let shown = (title(&game), labels(&game));
        assert_eq!(
            shown,
            (Some(LATER_BUILD_TITLE.to_owned()), vec!["Back".to_owned()]),
            "{} {}",
            case.menu,
            case.label
        );
        assert!(!ctx.exit_requested(), "{} {}", case.menu, case.label);
    }
}

#[test]
fn back_from_not_in_this_build_returns_to_the_same_menu_with_the_sim_unmoved() {
    for case in CASES {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut game = game_on_menu_of(&case, &mut ctx);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        let before = (
            headless.next_tick(),
            game.sim().player(),
            game.sim().enemy_state(0),
            game.screen,
            title(&game),
            labels(&game),
        );
        choose(&mut game, &mut ctx, &case);
        assert_eq!(
            title(&game).as_deref(),
            Some(LATER_BUILD_TITLE),
            "{} {}",
            case.menu,
            case.label
        );

        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        headless.advance(&mut game, Duration::from_secs(2));

        let after = (
            headless.next_tick(),
            game.sim().player(),
            game.sim().enemy_state(0),
            game.screen,
            title(&game),
            labels(&game),
        );
        assert_eq!(after, before, "{} {}", case.menu, case.label);
        assert!(headless.paused(), "{} {}", case.menu, case.label);
        assert_eq!(game.command(), GameCommand::default());
        assert!(!ctx.exit_requested(), "{} {}", case.menu, case.label);
    }
}

#[test]
fn escape_on_not_in_this_build_returns_to_the_menu() {
    for case in CASES {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut game = game_on_menu_of(&case, &mut ctx);
        let (screen, menu) = (game.screen, labels(&game));
        choose(&mut game, &mut ctx, &case);
        assert_eq!(
            title(&game).as_deref(),
            Some(LATER_BUILD_TITLE),
            "{} {}",
            case.menu,
            case.label
        );

        press_keys(&mut game, &mut ctx, &[Key::Escape]);

        assert_eq!(title(&game), None, "{} {}", case.menu, case.label);
        assert_eq!(labels(&game), menu, "{} {}", case.menu, case.label);
        assert_eq!(game.screen, screen, "{} {}", case.menu, case.label);
    }
}

/// Where row `row` of the `rows`-row screen on top is drawn on the 1280 by 720 test window.
fn row_point(rows: usize, row: usize) -> [f64; 2] {
    [640.0, 360.0 + (row as f64 - (rows - 1) as f64 / 2.0) * 56.0]
}

fn click_at(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
    game.event(
        ctx,
        Event::Window(WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(at[0], at[1]),
        }),
    );
    let left = Input::Mouse(moho_input::key::MouseButton::Left);
    game.route_input(ctx, left, true, false);
    game.route_input(ctx, left, false, false);
}

#[test]
fn clicking_continue_load_and_save_then_back_returns_to_the_same_menu() {
    for case in CASES {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut game = game_on_menu_of(&case, &mut ctx);
        let (screen, menu) = (game.screen, labels(&game));
        let row = menu
            .iter()
            .position(|label| label == case.label)
            .expect("the menu lists the row");

        click_at(&mut game, &mut ctx, row_point(menu.len(), row));
        let shown = (title(&game), labels(&game));
        click_at(&mut game, &mut ctx, row_point(1, 0));

        assert_eq!(
            shown,
            (Some(LATER_BUILD_TITLE.to_owned()), vec!["Back".to_owned()]),
            "{} {}",
            case.menu,
            case.label
        );
        assert_eq!(title(&game), None, "{} {}", case.menu, case.label);
        assert_eq!(labels(&game), menu, "{} {}", case.menu, case.label);
        assert_eq!(game.screen, screen, "{} {}", case.menu, case.label);
        assert!(!ctx.exit_requested(), "{} {}", case.menu, case.label);
    }
}

#[test]
fn choosing_and_leaving_the_stub_twice_leaves_one_menu_on_the_stack() {
    for case in CASES {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut game = game_on_menu_of(&case, &mut ctx);
        let (screen, menu) = (game.screen, labels(&game));

        for round in 1..=2 {
            choose(&mut game, &mut ctx, &case);
            press_keys(&mut game, &mut ctx, &[Key::Enter]);

            assert_eq!(title(&game), None, "{} round {round}", case.label);
            assert_eq!(labels(&game), menu, "{} round {round}", case.label);
            assert_eq!(game.screen, screen, "{} round {round}", case.label);
        }
        press_keys(&mut game, &mut ctx, &[Key::Escape]);

        if screen == Screen::MainMenu {
            assert_eq!(game.screen, Screen::MainMenu, "{}", case.label);
            assert_eq!(labels(&game), menu, "{}", case.label);
        } else {
            assert_eq!(game.screen, Screen::Playing, "{}", case.label);
            assert!(!game.stage.shell().menu_mut().is_open(), "{}", case.label);
        }
    }
}

#[test]
fn escape_twice_from_the_pause_save_stub_resumes_play() {
    let case = &CASES[2];
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut game = game_on_menu_of(case, &mut ctx);
    choose(&mut game, &mut ctx, case);

    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    game.event(&mut ctx, motion());
    let after_first = (game.screen, ctx.requested_paused(), title(&game));
    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    game.event(&mut ctx, motion());

    assert_eq!(after_first, (Screen::Paused, Some(true), None));
    assert_eq!(game.screen, Screen::Playing);
    assert_eq!(ctx.requested_paused(), Some(false));
    assert!(!game.stage.shell().menu_mut().is_open());
}
