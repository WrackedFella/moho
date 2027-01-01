//! window

use super::{
    CursorGrabMode, Screen, SearchlightGame, Stage, WINDOW_TITLE, Window, WindowMode, pause_screen,
    start_window_mode,
};

pub(super) fn window_title(status: &str) -> String {
    if status.is_empty() {
        WINDOW_TITLE.to_owned()
    } else {
        format!("{WINDOW_TITLE} | {status}")
    }
}

/// Keeps the pointer inside the window for mouse look; a platform that allows neither
/// grab leaves it free.
fn grab_cursor(window: &Window) {
    window.set_cursor_visible(false);
    let grabbed = window
        .set_cursor_grab(CursorGrabMode::Confined)
        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Locked));
    if let Err(error) = grabbed {
        tracing::warn!(%error, "cursor could not be captured, mouse look may leave the window");
    }
}

impl Stage {
    /// Captures the cursor for mouse look, if there is a window to capture it in.
    pub(super) fn capture_cursor(&mut self) {
        #[cfg(test)]
        {
            self.cursor_captures += 1;
        }
        if let Some(window) = &self.window {
            grab_cursor(window);
        }
        self.cursor_captured = true;
    }

    pub(super) fn release_cursor(&mut self) {
        if let Some(window) = &self.window {
            window.set_cursor_visible(true);
            if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
                tracing::warn!(%error, "cursor could not be released");
            }
        }
        self.cursor_captured = false;
    }

    /// Sets the window title to `vitals` and the latest status line.
    pub(super) fn refresh_title(&mut self, vitals: &str) {
        let Some(window) = &self.window else {
            return;
        };
        let title = if self.status.is_empty() {
            window_title(vitals)
        } else {
            window_title(&format!("{vitals} | {}", self.status))
        };
        if title != self.title {
            window.set_title(&title);
            self.title = title;
        }
    }
}

impl SearchlightGame {
    /// Whether input goes to the console or the menu instead of the game: the loop pauses,
    /// the action map is fed nothing and no look is sampled.
    pub(super) fn input_captured(&self) -> bool {
        self.screen != Screen::Playing || self.stage.shell().captures_input()
    }

    /// Whether the window opens with the cursor captured: only when it opens in play, since the
    /// main menu needs a free pointer.
    pub(super) fn captures_cursor_on_start(&self) -> bool {
        self.screen == Screen::Playing
    }

    pub(super) fn enter_play(&mut self) {
        self.screen = Screen::Playing;
        self.stage.shell().menu_mut().clear();
        // Whatever was pressed or moved over the menu must not act in the arena.
        self.input.release_all();
        self.latch_cleared_by_host = true;
        self.low_ready_key.cleared();
        self.input.discard_edges();
        self.input.reset_look();
        self.stage.capture_cursor();
    }

    pub(super) fn pause(&mut self) {
        self.screen = Screen::Paused;
        self.stage.shell().menu_mut().push(pause_screen());
        self.hand_input_to_screen();
    }

    /// Whether the loop stands still: on the main menu or the pause menu, or with the console
    /// open. The inventory and character screens take input but leave the world running.
    pub(super) fn loop_paused(&self) -> bool {
        !(self.screen == Screen::Playing || self.screen.is_overlay())
            || self.stage.shell().console_mut().is_open()
    }

    /// Saves `mode`, releases held keys and re-grabs the cursor after the window changed mode.
    pub(super) fn window_mode_applied(&mut self, mode: WindowMode) {
        if let Some(settings) = &mut self.debug_settings
            && start_window_mode(settings.window_mode()) != mode
        {
            let saved = match mode {
                WindowMode::Windowed => moho_core::prefs::WindowMode::Windowed,
                WindowMode::Borderless => moho_core::prefs::WindowMode::Borderless,
            };
            if let Err(error) = settings.set_window_mode(saved) {
                tracing::warn!(%error, ?mode, "window mode not saved");
            }
        }
        // The platform drops held keys' releases and the grab across a mode change.
        self.input.release_all();
        self.latch_cleared_by_host = true;
        self.low_ready_key.window_left();
        self.input.reset_look();
        if !self.input_captured() {
            self.stage.capture_cursor();
        }
    }
}

#[cfg(test)]
mod tests {

    use moho_app::GameClock;

    use crate::game::test_fixtures::*;
    use crate::game::*;

    use crate::menu::MenuAction;

    #[test]
    fn escape_in_play_pauses_frees_the_cursor_and_does_not_exit() {
        let mut game = game();
        game.stage.capture_cursor();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        game.event(&mut ctx, motion());

        assert_eq!(routing, Routing::Game);
        assert_eq!(game.screen, Screen::Paused);
        assert!(!game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
        assert_eq!(ctx.requested_paused(), Some(true));
        assert_eq!(focused(&game), Some(MenuAction::Resume));
        assert_eq!(
            labels(&game),
            ["Resume", "Save", "Settings", "Quit", "Level"]
        );
    }

    #[test]
    fn only_a_game_that_opens_in_play_captures_the_cursor_on_start() {
        assert!(game_with_a_moving_enemy().captures_cursor_on_start());
        assert!(!menu_game().captures_cursor_on_start());
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn window_title_is_searchlight() {
        assert_eq!(WINDOW_TITLE, "Searchlight");
    }

    #[test]
    fn window_title_with_empty_status_is_just_the_base_title() {
        assert_eq!(window_title(""), "Searchlight");
        assert_eq!(window_title(""), WINDOW_TITLE);
    }

    #[test]
    fn window_title_with_a_status_appends_it_after_a_separator() {
        let title = window_title("Ammo 12/30");

        assert_eq!(title, "Searchlight | Ammo 12/30");
        assert!(title.starts_with(WINDOW_TITLE));
    }
}
