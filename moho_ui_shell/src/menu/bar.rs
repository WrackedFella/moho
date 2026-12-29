//! The key bar of a [`MenuStack`]'s top screen: setting it, drawing its entries, and choosing
//! one by key or click.

use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};

use crate::key_bar::{KeyBarEntry, bar_uses, entry_rects, entry_text};
use crate::lists::{CellPaint, Corners, InputPassing};
use crate::paint_role::PaintRole;

use super::{BAR_STROKE, Layer, MenuEvent, MenuStack, Rect};

impl<A> MenuStack<A> {
    /// Replaces the key bar of the top screen, whichever kind it is; does nothing with no screen
    /// open.
    pub fn set_bar(&mut self, bar: Vec<KeyBarEntry<A>>) {
        match self.screens.last_mut() {
            Some(Layer::Menu(open)) => open.screen.bar = bar,
            Some(Layer::Lists(open)) => open.set_bar(bar),
            None => {}
        }
    }

    /// The key bar of the top screen; empty with no screen open.
    pub(super) fn bar(&self) -> &[KeyBarEntry<A>] {
        match self.screens.last() {
            Some(Layer::Menu(open)) => &open.screen.bar,
            Some(Layer::Lists(open)) => &open.data().bar,
            None => &[],
        }
    }

    /// Whether the key bar takes input: not while a capture is in progress or a row's action list
    /// is open, which own every key and click.
    pub(super) fn bar_is_live(&self) -> bool {
        match self.screens.last() {
            Some(Layer::Menu(open)) => !open.capturing,
            Some(Layer::Lists(open)) => !open.actions_open(),
            None => false,
        }
    }

    /// Each shown key bar entry of the top screen with its box on a window `size` points across
    /// and tall, in bar order.
    pub(super) fn bar_boxes(
        &self,
        size: [f32; 2],
    ) -> impl Iterator<Item = (Rect, &KeyBarEntry<A>)> {
        let bar = self.bar();
        entry_rects(shown_entries(bar).count(), size)
            .into_iter()
            .zip(shown_entries(bar))
            .map(|(rect, (_, entry))| (rect, entry))
    }

    /// The boxes of the top screen's key bar entries on a window `size` points across and tall,
    /// in bar order; empty with no bar.
    pub(crate) fn bar_cells(&self, size: [f32; 2]) -> Vec<CellPaint> {
        self.bar_boxes(size)
            .map(|(rect, entry)| {
                let color = self.palette.color(if entry.greyed {
                    PaintRole::KeyBarEntryGreyed
                } else {
                    PaintRole::KeyBarEntry
                });
                CellPaint {
                    rect,
                    clip: rect,
                    color,
                    text_color: color,
                    width: BAR_STROKE,
                    label: Some(entry_text(entry)),
                    corners: Corners::default(),
                    overlay: None,
                }
            })
            .collect()
    }

    /// The index of the key bar entry under `point` on a window `size` points across and tall,
    /// while the bar takes input.
    pub(super) fn bar_entry_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<usize> {
        if !self.bar_is_live() {
            return None;
        }
        let bar = self.bar();
        let under = entry_rects(shown_entries(bar).count(), size)
            .iter()
            .position(|rect| {
                point[0] >= rect.min[0]
                    && point[0] < rect.max[0]
                    && point[1] >= rect.min[1]
                    && point[1] < rect.max[1]
            })?;
        shown_entries(bar).nth(under).map(|(at, _)| at)
    }
}

/// The entries of `bar` it draws, in bar order, with their index in `bar`: the hidden ones take
/// no box.
fn shown_entries<A>(bar: &[KeyBarEntry<A>]) -> impl Iterator<Item = (usize, &KeyBarEntry<A>)> {
    bar.iter().enumerate().filter(|(_, entry)| !entry.hidden)
}

impl<A: Clone> MenuStack<A> {
    /// The event of choosing entry `at` of the top screen's key bar; `None` for a greyed entry.
    pub(super) fn bar_event(&self, at: usize) -> Option<MenuEvent<A>> {
        let entry = self.bar().get(at).filter(|entry| !entry.greyed)?;
        let (focused, selected) = match self.screens.last() {
            Some(Layer::Lists(open)) => (open.focused_row(), open.selected_ref()),
            _ => (None, None),
        };
        Some(MenuEvent::BarChosen {
            action: entry.action.clone(),
            focused,
            selected,
        })
    }

    /// Whether the top screen takes `input` rather than passing it on to the game: always, unless
    /// it is a lists screen marked [`InputPassing::PassUnused`], which keeps only its own keys,
    /// every mouse button and what its bar's bindings and its prompts' bindings use.
    ///
    /// A prompt's keys are key bar entries' (ADR-0047) and are fixed by the screen's data, not by
    /// the focus: every prompt on the screen counts, live or not, so a key never reaches the game
    /// only because the focus moved.
    pub(crate) fn takes(&self, input: Input) -> bool {
        !self.passes_unused()
            || self.reserved_by_screen(input)
            || matches!(input, Input::Mouse(_))
            || bar_uses(self.bar(), input)
            || self.prompts_use(input)
            || self.tabs_use(input)
    }

    /// Whether some header of the top lists screen has a tab key on `input`.
    fn tabs_use(&self, input: Input) -> bool {
        matches!(self.screens.last(), Some(Layer::Lists(open)) if open.tabs_use(input))
    }

    /// Whether some prompt of the top lists screen uses `input`.
    fn prompts_use(&self, input: Input) -> bool {
        matches!(self.screens.last(), Some(Layer::Lists(open)) if open.prompts_use(input))
    }

    /// Whether the top screen is a lists screen that passes the inputs it does not use to the
    /// game.
    pub(crate) fn passes_unused(&self) -> bool {
        matches!(
            self.screens.last(),
            Some(Layer::Lists(open)) if open.data().input == InputPassing::PassUnused
        )
    }

    /// Whether the top screen reads `input` itself, whether or not it does anything with it just
    /// now, so a bar entry bound to it never runs.
    pub(super) fn reserved_by_screen(&self, input: Input) -> bool {
        let common = matches!(
            input,
            Input::Key(
                Key::ArrowUp
                    | Key::ArrowDown
                    | Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::Enter
                    | Key::Escape
            ) | Input::Mouse(MouseButton::Left | MouseButton::Right)
        );
        match self.screens.last() {
            Some(Layer::Menu(_)) => common || input == Input::Key(Key::Backspace),
            Some(Layer::Lists(_)) => common || input == Input::Key(Key::Space),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use moho_input::bindings::{Binding, Modifiers};

    use super::*;
    use crate::menu::fixtures::{
        Act, Bind, COLOR_OF_ENTRY, SIZE, captured, chosen, controls_of, controls_screen, key_c,
        main_screen, press, stack_of,
    };
    use crate::menu::{BAND, MenuScreen, RowNode, RowRole, Slot};

    /// Where the middle of the first of two bar entries is on `SIZE`: 192 wide, from x 448, in the
    /// 32-point strip centred in the bottom band.
    const SORT_POINT: [f32; 2] = [544.0, 692.0];
    /// The middle of the second of two bar entries on `SIZE`.
    const CLOSE_POINT: [f32; 2] = [736.0, 692.0];
    /// The middle of a lone bar entry on `SIZE`.
    const LONE_POINT: [f32; 2] = [640.0, 692.0];
    const DIM_GREY: [u8; 4] = [150, 150, 150, 255];

    fn bar_entry<A>(label: &str, bindings: Vec<Binding>, action: A) -> KeyBarEntry<A> {
        KeyBarEntry {
            label: label.to_owned(),
            bindings,
            greyed: false,
            hidden: false,
            action,
        }
    }

    /// Sort on T, then Close on Tab.
    fn sort_and_close() -> Vec<KeyBarEntry<Act>> {
        vec![
            bar_entry("Sort", vec![Binding::key(Key::T)], Act::Play),
            bar_entry("Close", vec![Binding::key(Key::Tab)], Act::Back),
        ]
    }

    fn bar_screen(bar: Vec<KeyBarEntry<Act>>) -> MenuScreen<Act> {
        MenuScreen {
            bar,
            ..main_screen()
        }
    }

    fn bar_chosen(action: Act) -> MenuEvent<Act> {
        MenuEvent::BarChosen {
            action,
            focused: None,
            selected: None,
        }
    }

    /// The bar choices since the last call; every other event is dropped.
    fn bar_choices(stack: &mut MenuStack<Act>) -> Vec<MenuEvent<Act>> {
        stack
            .take_events()
            .into_iter()
            .filter(|event| matches!(event, MenuEvent::BarChosen { .. }))
            .collect()
    }

    fn bar_labels(stack: &MenuStack<Act>) -> Vec<Option<String>> {
        stack
            .bar_cells(SIZE)
            .into_iter()
            .map(|cell| cell.label)
            .collect()
    }

    #[test]
    fn a_menu_screen_draws_its_bar_entries_in_order_along_the_bottom() {
        let stack = stack_of(bar_screen(sort_and_close()));

        let cells = stack.bar_cells(SIZE);

        assert_eq!(cells.len(), 2, "{cells:?}");
        assert_eq!(cells[0].label.as_deref(), Some("Sort [T]"));
        assert_eq!(cells[1].label.as_deref(), Some("Close [Tab]"));
        assert_eq!(
            cells[0].rect,
            Rect {
                min: [448.0, 676.0],
                max: [640.0, 708.0],
            }
        );
        assert_eq!(
            cells[1].rect,
            Rect {
                min: [640.0, 676.0],
                max: [832.0, 708.0],
            }
        );
        for cell in &cells {
            assert!(
                cell.rect.min[1] >= SIZE[1] - BAND && cell.rect.max[1] <= SIZE[1],
                "{:?} is inside the bottom band",
                cell.rect
            );
            assert_eq!(cell.color, COLOR_OF_ENTRY, "an enabled entry's colour");
            assert_eq!(cell.width, 1.0);
            assert!(
                cell.clip.min[0] <= cell.rect.min[0]
                    && cell.clip.min[1] <= cell.rect.min[1]
                    && cell.clip.max[0] >= cell.rect.max[0]
                    && cell.clip.max[1] >= cell.rect.max[1],
                "the clip {:?} holds the box {:?}",
                cell.clip,
                cell.rect
            );
        }
    }

    #[test]
    fn a_screen_with_no_bar_draws_no_bar_cells_and_takes_no_bar_input() {
        let mut stack = stack_of(main_screen());

        press(&mut stack, Key::T);
        stack.click(SORT_POINT, SIZE, false);

        assert_eq!(stack.bar_cells(SIZE), []);
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn pressing_a_bar_key_chooses_its_entry_once() {
        let mut stack = stack_of(bar_screen(sort_and_close()));

        stack.on_key(Input::Key(Key::T), true, false);
        stack.on_key(Input::Key(Key::T), true, true);
        stack.on_key(Input::Key(Key::T), false, false);
        let sort = stack.take_events();
        press(&mut stack, Key::Tab);
        let close = stack.take_events();

        assert_eq!(sort, [bar_chosen(Act::Play)]);
        assert_eq!(close, [bar_chosen(Act::Back)]);
    }

    #[test]
    fn clicking_a_bar_entry_chooses_it_once() {
        let mut stack = stack_of(bar_screen(sort_and_close()));

        stack.click(SORT_POINT, SIZE, false);
        let sort = stack.take_events();
        stack.click(CLOSE_POINT, SIZE, false);
        let close = stack.take_events();

        assert_eq!(sort, [bar_chosen(Act::Play)]);
        assert_eq!(close, [bar_chosen(Act::Back)]);
        assert!(stack.is_open(), "a bar action never closes the screen");
        assert_eq!(stack.top(), Some(&bar_screen(sort_and_close())));
    }

    #[test]
    fn a_greyed_entry_ignores_its_key_and_click_and_draws_greyed() {
        let mut bar = sort_and_close();
        bar[0].greyed = true;
        let mut stack = stack_of(bar_screen(bar));

        press(&mut stack, Key::T);
        stack.click(SORT_POINT, SIZE, false);
        let greyed = stack.take_events();
        stack.click(CLOSE_POINT, SIZE, false);
        let enabled = stack.take_events();
        let cells = stack.bar_cells(SIZE);

        assert_eq!(
            greyed,
            [],
            "a greyed entry is not chosen and is not passed on"
        );
        assert_eq!(enabled, [bar_chosen(Act::Back)]);
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].color, DIM_GREY, "greyed");
        assert_eq!(cells[1].color, COLOR_OF_ENTRY, "enabled");
    }

    #[test]
    fn a_hold_binding_shows_hold_and_runs_only_by_click() {
        let held = bar_entry("Sort", vec![Binding::key(Key::T).held()], Act::Play);
        let mut stack = stack_of(bar_screen(vec![held]));

        stack.on_key(Input::Key(Key::T), true, false);
        stack.on_key(Input::Key(Key::T), true, true);
        stack.on_key(Input::Key(Key::T), false, false);
        let by_key = stack.take_events();
        stack.click(LONE_POINT, SIZE, false);
        let by_click = stack.take_events();

        assert_eq!(bar_labels(&stack), [Some("Sort [Hold T]".to_owned())]);
        assert_eq!(by_key, []);
        assert_eq!(by_click, [bar_chosen(Act::Play)]);
    }

    #[test]
    fn clicking_an_unbound_entry_chooses_it() {
        let unbound = bar_entry("Sort", vec![], Act::Play);
        let mut stack = stack_of(bar_screen(vec![unbound]));

        stack.click(LONE_POINT, SIZE, false);

        assert_eq!(bar_labels(&stack), [Some("Sort".to_owned())]);
        assert_eq!(stack.take_events(), [bar_chosen(Act::Play)]);
    }

    #[test]
    fn set_bar_with_a_new_binding_relabels_and_rematches() {
        let on_t = bar_entry("Sort", vec![Binding::key(Key::T)], Act::Play);
        let on_y = bar_entry("Sort", vec![Binding::key(Key::Y)], Act::Play);
        let mut stack = stack_of(bar_screen(vec![on_t]));

        stack.set_bar(vec![on_y]);
        let labels = bar_labels(&stack);
        press(&mut stack, Key::T);
        let old_key = stack.take_events();
        press(&mut stack, Key::Y);
        let new_key = stack.take_events();

        assert_eq!(labels, [Some("Sort [Y]".to_owned())]);
        assert_eq!(old_key, []);
        assert_eq!(new_key, [bar_chosen(Act::Play)]);
    }

    #[test]
    fn set_bar_replaces_the_whole_bar_and_keeps_the_screens_focus_and_items() {
        let mut stack = stack_of(bar_screen(sort_and_close()));
        press(&mut stack, Key::ArrowDown);

        stack.set_bar(vec![bar_entry("Only", vec![], Act::Quit)]);
        let after = bar_labels(&stack);
        press(&mut stack, Key::Enter);
        let focused_row = chosen(&mut stack);
        stack.set_bar(Vec::new());

        assert_eq!(after, [Some("Only".to_owned())]);
        assert_eq!(
            focused_row,
            [Act::Settings],
            "the focus stayed on the second row"
        );
        assert_eq!(stack.bar_cells(SIZE), [], "an empty bar draws nothing");
    }

    #[test]
    fn the_bar_takes_no_key_while_capturing() {
        let reset = bar_entry("Reset", vec![Binding::key(Key::T)], Bind::Reset);
        let screen = || MenuScreen {
            bar: vec![reset.clone()],
            ..controls_screen(controls_of(2))
        };
        let mut by_key = MenuStack::new();
        by_key.push(screen());
        let mut by_click = MenuStack::new();
        by_click.push(screen());

        key_c(&mut by_key, Key::Enter);
        key_c(&mut by_key, Key::T);
        let during = by_key.take_events();
        key_c(&mut by_key, Key::T);
        let after = by_key.take_events();
        key_c(&mut by_click, Key::Enter);
        by_click.click(LONE_POINT, SIZE, false);
        let clicked = by_click.take_events();

        assert_eq!(
            during,
            [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::T))],
            "the key is the binding, not the bar's"
        );
        assert_eq!(
            after,
            [MenuEvent::BarChosen {
                action: Bind::Reset,
                focused: None,
                selected: None,
            }],
            "the bar is live again once the capture ended"
        );
        assert_eq!(
            clicked,
            [captured(
                Bind::Row(0),
                Slot::Primary,
                Input::Mouse(MouseButton::Left)
            )],
            "the click is the binding, not the bar's"
        );
    }

    #[test]
    fn a_modifier_released_while_closed_does_not_stick() {
        let chord = || {
            bar_screen(vec![bar_entry(
                "Sort",
                vec![Binding::key(Key::T).with(Modifiers::CTRL)],
                Act::Play,
            )])
        };
        let mut cleared = stack_of(chord());
        let mut popped = stack_of(chord());

        press(&mut cleared, Key::Ctrl);
        cleared.clear();
        cleared.push(chord());
        press(&mut cleared, Key::T);
        let cleared_stuck = cleared.take_events();
        press(&mut cleared, Key::Ctrl);
        press(&mut cleared, Key::T);
        let cleared_again = cleared.take_events();
        press(&mut popped, Key::Ctrl);
        popped.pop();
        popped.push(chord());
        press(&mut popped, Key::T);
        let popped_stuck = popped.take_events();
        press(&mut popped, Key::Ctrl);
        press(&mut popped, Key::T);
        let popped_again = popped.take_events();

        assert_eq!(cleared_stuck, [], "clear forgets a held Ctrl");
        assert_eq!(cleared_again, [bar_chosen(Act::Play)]);
        assert_eq!(
            popped_stuck,
            [],
            "opening on an empty stack forgets a held Ctrl"
        );
        assert_eq!(popped_again, [bar_chosen(Act::Play)]);
    }

    #[test]
    fn a_chord_runs_with_its_modifier_held_and_not_after_its_release() {
        let chord = bar_entry(
            "Sort",
            vec![Binding::key(Key::T).with(Modifiers::CTRL)],
            Act::Play,
        );
        let mut stack = stack_of(bar_screen(vec![chord]));

        press(&mut stack, Key::T);
        let alone = stack.take_events();
        press(&mut stack, Key::Ctrl);
        press(&mut stack, Key::T);
        let held = stack.take_events();
        stack.on_key(Input::Key(Key::Ctrl), false, false);
        press(&mut stack, Key::T);
        let released = stack.take_events();

        assert_eq!(alone, []);
        assert_eq!(held, [bar_chosen(Act::Play)]);
        assert_eq!(released, []);
    }

    #[test]
    fn the_screens_own_keys_win_over_the_bar_on_a_menu_screen() {
        let reserved = [
            Input::Key(Key::ArrowUp),
            Input::Key(Key::ArrowDown),
            Input::Key(Key::ArrowLeft),
            Input::Key(Key::ArrowRight),
            Input::Key(Key::Enter),
            Input::Key(Key::Escape),
            Input::Key(Key::Backspace),
            Input::Mouse(MouseButton::Left),
            Input::Mouse(MouseButton::Right),
        ];
        for input in reserved {
            let bar = vec![
                bar_entry("Sort", vec![Binding::from(input)], Act::Play),
                bar_entry("Close", vec![Binding::key(Key::T)], Act::Back),
            ];
            let mut stack = stack_of(bar_screen(bar));

            stack.on_key(input, true, false);
            let reserved_press = bar_choices(&mut stack);
            press(&mut stack, Key::T);
            let control = bar_choices(&mut stack);

            assert_eq!(reserved_press, [], "{input:?} belongs to the screen");
            assert_eq!(control, [bar_chosen(Act::Back)], "the bar is live");
        }
    }

    #[test]
    fn space_is_not_reserved_on_a_menu_screen_so_a_bar_entry_can_take_it() {
        let on_space = bar_entry("Sort", vec![Binding::key(Key::Space)], Act::Play);
        let mut stack = stack_of(bar_screen(vec![on_space]));

        press(&mut stack, Key::Space);

        assert_eq!(stack.take_events(), [bar_chosen(Act::Play)]);
    }

    #[test]
    fn a_bar_choice_on_a_menu_screen_names_no_row() {
        let mut stack = stack_of(bar_screen(sort_and_close()));
        press(&mut stack, Key::ArrowDown);

        press(&mut stack, Key::T);

        assert_eq!(
            stack.take_events(),
            [MenuEvent::BarChosen {
                action: Act::Play,
                focused: None,
                selected: None,
            }]
        );
    }

    #[test]
    fn a_bar_on_a_menu_screen_does_not_move_its_rows_or_change_its_hit_tests() {
        let with_bar = stack_of(bar_screen(sort_and_close()));
        let without = stack_of(main_screen());

        assert_eq!(with_bar.bar_cells(SIZE).len(), 2, "the bar is there");
        assert_eq!(with_bar.visible_rows(SIZE), without.visible_rows(SIZE));
        assert_eq!(
            with_bar
                .texts(SIZE)
                .into_iter()
                .map(|text| (text.text, text.offset))
                .collect::<Vec<_>>(),
            without
                .texts(SIZE)
                .into_iter()
                .map(|text| (text.text, text.offset))
                .collect::<Vec<_>>(),
            "the bar adds no screen text of its own"
        );
    }

    #[test]
    fn row_nodes_append_one_button_per_bar_entry_labelled_with_its_key() {
        let mut bar = sort_and_close();
        bar[1].greyed = true;
        let stack = stack_of(bar_screen(bar));

        let nodes = stack.row_nodes(SIZE);

        let bar_nodes = &nodes[nodes.len().saturating_sub(2)..];
        assert_eq!(nodes.len(), 5, "three rows, two entries: {nodes:?}");
        assert_eq!(
            bar_nodes,
            [
                RowNode {
                    rect: Rect {
                        min: [448.0, 676.0],
                        max: [640.0, 708.0],
                    },
                    label: "Sort [T]".to_owned(),
                    role: RowRole::Button,
                    enabled: true,
                },
                RowNode {
                    rect: Rect {
                        min: [640.0, 676.0],
                        max: [832.0, 708.0],
                    },
                    label: "Close [Tab]".to_owned(),
                    role: RowRole::Button,
                    enabled: false,
                },
            ]
        );
    }

    #[test]
    fn a_held_modifier_survives_push_and_pop_of_screens_with_bars() {
        let chord = |action| {
            bar_screen(vec![bar_entry(
                "Sort",
                vec![Binding::key(Key::T).with(Modifiers::CTRL)],
                action,
            )])
        };
        let mut stack = stack_of(chord(Act::Play));

        press(&mut stack, Key::Ctrl);
        stack.push(chord(Act::Quit));
        press(&mut stack, Key::T);
        let second = stack.take_events();
        stack.pop();
        press(&mut stack, Key::T);
        let first = stack.take_events();

        assert_eq!(second, [bar_chosen(Act::Quit)]);
        assert_eq!(first, [bar_chosen(Act::Play)]);
    }

    #[test]
    fn a_middle_mouse_binding_chooses_its_entry_once_on_a_menu_screen() {
        let middle = Input::Mouse(MouseButton::Middle);
        let entry = bar_entry("Sort", vec![Binding::mouse(MouseButton::Middle)], Act::Play);
        let mut stack = stack_of(bar_screen(vec![entry]));

        stack.on_key(middle, true, false);
        stack.on_key(middle, true, true);
        stack.on_key(middle, false, false);

        assert_eq!(stack.take_events(), [bar_chosen(Act::Play)]);
    }

    /// A lists screen marked `PassUnused` holding `bar`.
    fn passing_stack(bar: Vec<KeyBarEntry<Act>>) -> MenuStack<Act> {
        let mut stack = MenuStack::new();
        stack.push_lists(crate::lists::ItemLists {
            bar,
            input: crate::lists::InputPassing::PassUnused,
            ..crate::menu::fixtures::lists_of_acts([1, 1])
        });
        stack
    }

    #[test]
    fn a_hidden_or_greyed_bar_entrys_key_is_the_screens() {
        let mut greyed = bar_entry("Loot all", vec![Binding::key(Key::R)], Act::Play);
        greyed.greyed = true;
        let stack = passing_stack(vec![greyed]);

        assert!(
            stack.takes(Input::Key(Key::R)),
            "greyed R is still the bar's"
        );
        assert!(!stack.takes(Input::Key(Key::W)), "W is the game's");
    }

    #[test]
    fn a_modifier_is_the_screens_only_when_a_bar_chord_needs_it() {
        let ctrl_t = bar_entry(
            "Sort",
            vec![Binding::key(Key::T).with(Modifiers::CTRL)],
            Act::Play,
        );
        let shift_alt_y = bar_entry(
            "Close",
            vec![Binding::key(Key::Y).with(Modifiers::SHIFT.and(Modifiers::ALT))],
            Act::Back,
        );
        let ctrl_only = passing_stack(vec![ctrl_t.clone()]);
        let both = passing_stack(vec![ctrl_t, shift_alt_y]);
        let no_chord = passing_stack(vec![bar_entry(
            "Sort",
            vec![Binding::key(Key::T)],
            Act::Play,
        )]);
        let ctrl = Input::Key(Key::Ctrl);
        let shift = Input::Key(Key::Shift);
        let alt = Input::Key(Key::Alt);

        assert!(ctrl_only.takes(ctrl), "Ctrl+T needs Ctrl");
        assert!(!ctrl_only.takes(shift), "sprint's Shift reaches the game");
        assert!(!ctrl_only.takes(alt));
        assert!(both.takes(ctrl));
        assert!(both.takes(shift), "Shift+Alt+Y needs Shift");
        assert!(both.takes(alt), "Shift+Alt+Y needs Alt");
        assert!(!no_chord.takes(ctrl), "no chord, no modifier");
        assert!(!no_chord.takes(shift));
        assert!(!no_chord.takes(alt));
    }

    #[test]
    fn a_bar_bindings_input_is_the_screens_whatever_its_trigger() {
        let stack = passing_stack(vec![
            bar_entry("Hold", vec![Binding::key(Key::Q).held()], Act::Play),
            bar_entry("Double", vec![Binding::key(Key::E).doubled()], Act::Back),
            bar_entry(
                "Two",
                vec![Binding::key(Key::F), Binding::key(Key::G)],
                Act::Quit,
            ),
        ]);

        assert!(stack.takes(Input::Key(Key::Q)), "a hold binding's key");
        assert!(stack.takes(Input::Key(Key::E)), "a double binding's key");
        assert!(stack.takes(Input::Key(Key::F)), "first of two bindings");
        assert!(stack.takes(Input::Key(Key::G)), "second of two bindings");
        assert!(!stack.takes(Input::Key(Key::W)), "an unbound key passes");
    }

    #[test]
    fn set_lists_can_mark_and_unmark_the_screen() {
        let marked = |input| crate::lists::ItemLists {
            input,
            ..crate::menu::fixtures::lists_of_acts([1, 1])
        };
        let w = Input::Key(Key::W);
        let mut stack = MenuStack::new();

        stack.push_lists(marked(crate::lists::InputPassing::TakeAll));
        let unmarked = stack.takes(w);
        stack.set_lists(marked(crate::lists::InputPassing::PassUnused));
        let marked_now = stack.takes(w);
        stack.set_lists(marked(crate::lists::InputPassing::TakeAll));
        let unmarked_again = stack.takes(w);

        assert!(unmarked, "a default screen takes W");
        assert!(!marked_now, "a marked screen passes W");
        assert!(unmarked_again, "set_lists unmarks it");
    }

    #[test]
    fn the_bar_survives_windows_too_small_for_it() {
        let mut stack = stack_of(bar_screen(sort_and_close()));
        for size in [[20.0, 720.0], [1280.0, 30.0], [0.0, 0.0]] {
            let cells = stack.bar_cells(size);
            let nodes = stack.row_nodes(size);
            stack.click([5.0, 5.0], size, false);
            stack.click([size[0] / 2.0, size[1] - 10.0], size, false);

            assert_eq!(cells.len(), 2, "{size:?}");
            assert_eq!(&nodes[nodes.len() - 2..].len(), &2, "{size:?}");
            assert_eq!(nodes[nodes.len() - 1].label, "Close [Tab]", "{size:?}");
        }
    }

    #[test]
    fn a_bar_choice_on_a_menu_screen_names_no_selection() {
        let mut stack = stack_of(bar_screen(sort_and_close()));

        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::T);
        stack.click(SORT_POINT, SIZE, false);

        assert_eq!(
            bar_choices(&mut stack),
            [bar_chosen(Act::Play), bar_chosen(Act::Play)],
            "no focused row and no selected row"
        );
    }

    #[test]
    fn a_hidden_entry_on_a_menu_screen_is_not_drawn_clicked_or_given_width_but_its_key_chooses_it()
    {
        let mut sort = bar_entry("Sort", vec![Binding::key(Key::T)], Act::Play);
        sort.hidden = true;
        let close = bar_entry("Close", vec![Binding::key(Key::Tab)], Act::Back);
        let mut stack = stack_of(bar_screen(vec![sort, close]));

        let cells = stack.bar_cells(SIZE);
        let nodes = stack.row_nodes(SIZE);
        stack.click(LONE_POINT, SIZE, false);
        let by_click = bar_choices(&mut stack);
        press(&mut stack, Key::T);
        let by_key = bar_choices(&mut stack);

        assert_eq!(cells.len(), 1, "{cells:?}");
        assert_eq!(
            cells[0].rect,
            Rect {
                min: [544.0, 676.0],
                max: [736.0, 708.0],
            },
            "Close sits where a lone entry does"
        );
        assert_eq!(
            nodes
                .iter()
                .filter(|node| node.label.starts_with("Sort"))
                .count(),
            0,
            "no node for the hidden entry"
        );
        assert_eq!(by_click, [bar_chosen(Act::Back)]);
        assert_eq!(by_key, [bar_chosen(Act::Play)]);
    }
}
