//! Keys and pointer input on a [`MenuStack`]: what each does to the top screen.

use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};

use crate::key_bar::{Press, chosen_with_modifier, modifiers_after, press_of};
use crate::lists::ListId;
use crate::settings::Control;

use super::{Layer, MenuEvent, MenuItem, MenuStack, max_scroll, viewport, wheel};

impl<A> MenuStack<A> {
    /// Scrolls the top screen by `rows` rows, keeping a fractional remainder. On an item screen
    /// the list under `point`, in logical points on a window `size` points across, turns, else the
    /// focused one; a menu screen ignores the point.
    pub fn scroll(&mut self, rows: f32, point: [f32; 2], size: [f32; 2]) {
        match self.screens.last_mut() {
            Some(Layer::Menu(open)) => {
                let size = open.size.get();
                open.settle(size);
                let last = max_scroll(&open.screen.items, viewport(size));
                let (scroll, remainder) = wheel(open.scroll.get(), open.remainder, rows, last);
                open.scroll.set(scroll);
                open.remainder = remainder;
            }
            Some(Layer::Lists(open)) => open.scroll(rows, point, size),
            None => {}
        }
    }

    /// Moves the dragged slider to `point`, in logical points on a window `size` points across.
    pub fn drag(&mut self, point: [f32; 2], size: [f32; 2]) {
        if let (Some(Layer::Menu(open)), Some(row)) = (self.screens.last_mut(), self.dragging) {
            open.set_slider_from(row, point[0], size);
        }
    }
}

impl<A: Clone> MenuStack<A> {
    /// Focuses the row under `point`, in logical points on a window `size` points across;
    /// a point over no row keeps the focus. On a lists screen a drag that begins is told as a
    /// carry.
    pub fn hover(&mut self, point: [f32; 2], size: [f32; 2]) {
        match self.screens.last_mut() {
            Some(Layer::Menu(open)) => {
                if !open.capturing
                    && let Some((row, rect)) = open.row_at(point, size)
                {
                    let column = open.column_at(row, rect, point[0]).unwrap_or(open.column);
                    open.set_focus(row, column);
                }
            }
            Some(Layer::Lists(_)) => {
                self.through_lists(|open| {
                    open.hover(point, size);
                    ((), Vec::new())
                });
            }
            None => {}
        }
    }

    /// Up and Down move the focus and wrap; Left and Right walk a `Control` or `Details` row's
    /// columns (stopping at the ends) or step a settings row; a non-repeat Enter press acts on
    /// the focused column (toggle details, start a capture, step a picker, report the other
    /// mode) or chooses the focused item (flipping or cycling a settings row);
    /// a non-repeat Escape press chooses the top screen's back action, if any. Releases and
    /// other inputs do nothing; [`MenuStack::left_release`] ends a slider drag.
    pub fn on_key(&mut self, input: Input, pressed: bool, repeat: bool) {
        if self.screens.is_empty() {
            return;
        }
        self.modifiers = modifiers_after(self.modifiers, input, pressed);
        if !pressed {
            self.end_waiting(input);
            return;
        }
        if !repeat {
            // A press of a key whose release was never seen starts over.
            self.waiting.retain(|waiting| !waiting.is_on(input));
        }
        if !repeat && self.bar_is_live() && !self.reserved_by_screen(input) {
            // A live prompt wins a key it shares with a bar entry; with none live the bar runs.
            if let Some(Layer::Lists(open)) = self.screens.last()
                && let Some(event) = open.prompt_event(input, self.modifiers)
            {
                self.events.push(event);
                return;
            }
            if let Some(Layer::Lists(open)) = self.screens.last() {
                let taken = open.tab_event(input, self.modifiers);
                if taken.is_taken() {
                    self.events.extend(taken.event());
                    return;
                }
            }
            let holds = matches!(input, Input::Key(_))
                && matches!(self.screens.last(), Some(Layer::Lists(_)));
            match press_of(self.bar(), input, self.modifiers, holds) {
                Some(Press::Act(at)) => {
                    self.events.extend(self.bar_event(at));
                    return;
                }
                Some(Press::Wait { tap, hold }) => {
                    // `press_of` picks only entries that are on the bar and not greyed.
                    if let Some(hold) = self.bar_event(hold) {
                        let tap = tap.and_then(|at| self.bar_event(at));
                        self.start_waiting(input, tap, hold);
                        return;
                    }
                }
                None => {}
            }
        }
        let open = match self.screens.last_mut() {
            None => return,
            Some(Layer::Menu(open)) => open,
            Some(Layer::Lists(_)) => {
                self.through_lists(|open| ((), open.on_key(input, repeat).into_iter().collect()));
                return;
            }
        };
        if open.capturing {
            if !repeat {
                self.events.extend(open.capture(input));
            }
            return;
        }
        let count = open.screen.items.len();
        match input {
            Input::Key(Key::ArrowDown) if count > 0 => {
                open.set_focus((open.focus + 1) % count, open.column);
            }
            Input::Key(Key::ArrowUp) if count > 0 => {
                open.set_focus((open.focus + count - 1) % count, open.column);
            }
            Input::Key(Key::ArrowLeft) => open.step(-1),
            Input::Key(Key::ArrowRight) => open.step(1),
            Input::Key(Key::Enter) if !repeat => {
                self.events.extend(open.activate());
            }
            Input::Key(Key::Backspace) | Input::Mouse(MouseButton::Right) if !repeat => {
                self.events.extend(open.clear());
            }
            Input::Key(Key::Escape) if !repeat => {
                if let Some(back) = open.screen.back.clone() {
                    self.events.push(MenuEvent::Chosen(back));
                }
            }
            _ => {}
        }
    }

    /// A right press at `point`: while capturing it is the binding; otherwise it clears the
    /// focused slot only when `point` is over that slot's cell.
    pub fn right_click(&mut self, point: [f32; 2], size: [f32; 2]) {
        let open = match self.screens.last_mut() {
            Some(Layer::Menu(open)) => open,
            Some(Layer::Lists(_)) => {
                self.through_lists(|open| {
                    open.right_click(point, size);
                    ((), Vec::new())
                });
                return;
            }
            None => return,
        };
        if open.capturing {
            self.on_key(Input::Mouse(MouseButton::Right), true, false);
        } else if let Some((row, rect)) = open.row_at(point, size)
            && row == open.focus
            && open.column_at(row, rect, point[0]) == Some(open.column)
        {
            self.events.extend(open.clear());
        }
    }

    /// The list and row index under `point` when the top screen is an item lists screen.
    pub(crate) fn lists_row_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<(ListId, usize)> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.row_at(point, size),
            _ => None,
        }
    }

    /// The left button let go at `point`: ends a slider drag and, on a lists screen, places a
    /// dragged item where it was let go.
    pub fn left_release(&mut self, point: [f32; 2], size: [f32; 2]) {
        self.dragging = None;
        self.through_lists(|open| ((), open.left_release(point, size).into_iter().collect()));
    }

    /// Chooses the row under `point` (see [`MenuStack::hover`]); a point over no row chooses
    /// nothing. A press on a slider row sets it from `point` and starts a drag that
    /// [`MenuStack::drag`] follows until the left button is released.
    ///
    /// On a lists screen a `double` press picks the row's first action; elsewhere `double` is
    /// ignored. A press on an item with a modifier held that a live bar entry binds to a left
    /// click selects the item and chooses that entry instead, leaving no press pending and
    /// ignoring `double`.
    pub fn click(&mut self, point: [f32; 2], size: [f32; 2], double: bool) {
        if let Some(Layer::Lists(open)) = self.screens.last()
            && let Some(event) = open.click_prompt(point, size)
        {
            self.dragging = None;
            self.events.push(event);
            return;
        }
        if let Some(Layer::Lists(open)) = self.screens.last() {
            let taken = open.click_tab(point);
            if taken.is_taken() {
                self.dragging = None;
                self.events.extend(taken.event());
                return;
            }
        }
        if let Some(at) = self.bar_entry_at(point, size) {
            self.dragging = None;
            self.events.extend(self.bar_event(at));
            return;
        }
        if matches!(self.screens.last(), Some(Layer::Lists(_)))
            && self.bar_is_live()
            && let Some(at) =
                chosen_with_modifier(self.bar(), Input::Mouse(MouseButton::Left), self.modifiers)
            && self.through_lists(|open| {
                open.select_under(point, size)
                    .map_or((false, Vec::new()), |events| (true, events))
            }) == Some(true)
        {
            self.dragging = None;
            self.events.extend(self.bar_event(at));
            return;
        }
        let open = match self.screens.last_mut() {
            Some(Layer::Menu(open)) => open,
            Some(Layer::Lists(_)) => {
                self.through_lists(|open| ((), open.click(point, size, double)));
                return;
            }
            None => return,
        };
        if open.capturing {
            self.dragging = None;
            self.events
                .extend(open.capture(Input::Mouse(MouseButton::Left)));
        } else if let Some((row, rect)) = open.row_at(point, size) {
            let on_slider = match open.screen.items[row] {
                MenuItem::Setting(setting) => matches!(setting.control(), Control::Slider { .. }),
                MenuItem::GameSlider(_) => true,
                _ => false,
            };
            if let Some(column) = open.column_at(row, rect, point[0]) {
                open.set_focus(row, column);
                self.events.extend(open.activate());
            } else if on_slider {
                self.dragging = Some(row);
                open.set_slider_from(row, point[0], size);
            } else {
                self.events.extend(open.choose(row));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::fixtures::{Act, SIZE, chosen, main_screen, press, settings_screen, stack_of};

    /// The row centres of the three-item main screen on `SIZE`.
    const ROW_Y: [f32; 3] = [304.0, 360.0, 416.0];

    #[test]
    fn down_and_up_move_the_focus_and_wrap() {
        let mut stack = stack_of(main_screen());

        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);
        let down_once = chosen(&mut stack);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);
        let wrapped_down = chosen(&mut stack);
        press(&mut stack, Key::ArrowUp);
        press(&mut stack, Key::Enter);
        let wrapped_up = chosen(&mut stack);
        stack.on_key(Input::Key(Key::ArrowUp), true, true);
        press(&mut stack, Key::Enter);
        let repeated_up = chosen(&mut stack);

        assert_eq!(down_once, [Act::Settings]);
        assert_eq!(wrapped_down, [Act::Play]);
        assert_eq!(wrapped_up, [Act::Quit]);
        assert_eq!(repeated_up, [Act::Settings], "a repeat still moves");
    }

    #[test]
    fn enter_chooses_the_first_item_before_any_movement() {
        let mut stack = stack_of(main_screen());

        press(&mut stack, Key::Enter);

        assert_eq!(chosen(&mut stack), [Act::Play]);
        assert!(stack.is_open(), "the stack never closes itself");
    }

    #[test]
    fn escape_chooses_the_top_screens_back_action() {
        let mut stack = stack_of(main_screen());
        stack.push(settings_screen());

        press(&mut stack, Key::Escape);

        assert_eq!(chosen(&mut stack), [Act::Back]);
        assert_eq!(stack.top(), Some(&settings_screen()), "no hidden pop");
    }

    #[test]
    fn escape_without_a_back_action_does_nothing() {
        let mut stack = stack_of(main_screen());

        press(&mut stack, Key::Escape);

        assert_eq!(chosen(&mut stack), []);
        assert_eq!(stack.top(), Some(&main_screen()));
    }

    #[test]
    fn a_repeated_enter_or_a_click_outside_every_row_chooses_nothing() {
        let mut stack = stack_of(main_screen());
        stack.push(settings_screen());
        press(&mut stack, Key::ArrowUp);
        stack.pop();
        press(&mut stack, Key::ArrowUp);

        stack.on_key(Input::Key(Key::Enter), true, true);
        stack.on_key(Input::Key(Key::Enter), false, false);
        stack.on_key(Input::Key(Key::Escape), true, true);
        stack.on_key(Input::Key(Key::Escape), false, false);
        stack.on_key(Input::Mouse(MouseButton::Left), true, false);
        for point in [
            [0.0, 0.0],
            [640.0, ROW_Y[2] + 56.0],
            [640.0, ROW_Y[0] - 56.0],
            [640.0 + 120.5, ROW_Y[1]],
            [640.0 - 120.5, ROW_Y[1]],
            [SIZE[0] - 1.0, ROW_Y[1]],
        ] {
            stack.click(point, SIZE, false);
        }

        assert_eq!(chosen(&mut stack), []);
        assert!(stack.is_open());
    }

    #[test]
    fn a_press_on_a_menu_screen_sends_no_pressed_empty() {
        let mut stack = stack_of(main_screen());

        for point in [
            [0.0, 0.0],
            [640.0, ROW_Y[2] + 56.0],
            [640.0 + 120.5, ROW_Y[1]],
            [SIZE[0] - 1.0, SIZE[1] - 1.0],
        ] {
            stack.click(point, SIZE, false);
            stack.click(point, SIZE, true);
        }

        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn a_click_on_a_row_chooses_that_rows_action() {
        let mut stack = stack_of(main_screen());
        press(&mut stack, Key::ArrowDown);

        stack.click([640.0, ROW_Y[2]], SIZE, false);
        stack.click([640.0, ROW_Y[0]], SIZE, false);
        stack.click([640.0 + 119.5, ROW_Y[1]], SIZE, false);
        stack.click([640.0 - 119.5, ROW_Y[1]], SIZE, false);

        assert_eq!(
            chosen(&mut stack),
            [Act::Quit, Act::Play, Act::Settings, Act::Settings]
        );
    }

    #[test]
    fn hovering_a_row_focuses_it_and_a_miss_keeps_the_focus() {
        let mut stack = stack_of(main_screen());

        stack.hover([640.0, ROW_Y[2]], SIZE);
        press(&mut stack, Key::Enter);
        let over_quit = chosen(&mut stack);
        stack.hover([0.0, 0.0], SIZE);
        press(&mut stack, Key::Enter);
        let after_a_miss = chosen(&mut stack);
        stack.hover([640.0, ROW_Y[1]], SIZE);
        press(&mut stack, Key::Enter);
        let over_settings = chosen(&mut stack);

        assert_eq!(over_quit, [Act::Quit]);
        assert_eq!(after_a_miss, [Act::Quit]);
        assert_eq!(over_settings, [Act::Settings]);
    }

    #[test]
    fn a_click_follows_the_centre_of_a_window_of_another_size() {
        let mut stack = stack_of(main_screen());
        let size = [1000.0, 400.0];

        stack.click([500.0, 200.0], size, false);
        stack.click([640.0, 360.0], size, false);

        assert_eq!(chosen(&mut stack), [Act::Settings]);
    }
}
