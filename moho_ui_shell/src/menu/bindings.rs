//! The key binding rows of a menu screen: the columns of a `Control` or `Details` row, capturing
//! a slot, activating a column and the texts of those rows.

use moho_input::bindings::{ActionMode, Binding, Input, Modifiers, Trigger};
use moho_input::key::Key;

use crate::paint_role::{PaintRole, Palette};
use crate::text::ScreenText;

use super::paint::{centre_y, left_text};
use super::{
    CELL_WIDTH, CHEVRON_WIDTH, CONTROL_WIDTH, Chevron, Column, LABEL_WIDTH, MenuEvent, MenuItem,
    Open, PROTECTED_NOTE, Rect, Slot,
};

impl Column {
    /// The slot a `Control` row's cell in this column holds.
    pub(super) fn slot(self) -> Option<Slot> {
        match self {
            Self::First => Some(Slot::Primary),
            Self::Second => Some(Slot::Secondary),
            Self::Chevron | Self::Mode => None,
        }
    }
}

/// The columns `item` has, left to right; none for a row that is not a `Control` or `Details`.
pub(super) fn columns<A>(item: &MenuItem<A>) -> &'static [Column] {
    use Column::{Chevron, First, Mode, Second};
    match item {
        MenuItem::Control { chevron, mode, .. } => match (chevron.is_some(), mode.is_some()) {
            (true, true) => &[Chevron, First, Second, Mode],
            (true, false) => &[Chevron, First, Second],
            (false, true) => &[First, Second, Mode],
            (false, false) => &[First, Second],
        },
        MenuItem::Details { .. } => &[First, Second],
        _ => &[],
    }
}

/// `wanted` if the row has it, else the nearest column it has; a row with no columns keeps it.
pub(super) fn nearest_column<A>(item: Option<&MenuItem<A>>, wanted: Column) -> Column {
    let has = item.map_or(&[][..], columns);
    if has.is_empty() || has.contains(&wanted) {
        wanted
    } else if wanted == Column::Chevron {
        Column::First
    } else {
        Column::Second
    }
}

/// The next kind a picker steps to.
fn next_kind(kind: Trigger) -> Trigger {
    match kind {
        Trigger::Press => Trigger::Hold,
        Trigger::Hold => Trigger::Double,
        Trigger::Double => Trigger::Press,
    }
}

/// The next modifiers a picker steps to: None, Ctrl, Shift, Alt, then None; a set of two or
/// more steps to None.
fn next_modifiers(modifiers: Modifiers) -> Modifiers {
    if modifiers == Modifiers::NONE {
        Modifiers::CTRL
    } else if modifiers == Modifiers::CTRL {
        Modifiers::SHIFT
    } else if modifiers == Modifiers::SHIFT {
        Modifiers::ALT
    } else {
        Modifiers::NONE
    }
}

fn kind_text(kind: Trigger) -> &'static str {
    match kind {
        Trigger::Press => "Press",
        Trigger::Hold => "Hold",
        Trigger::Double => "Double",
    }
}

fn modifiers_text(modifiers: Modifiers) -> String {
    let names: Vec<&str> = [
        (Modifiers::CTRL, "Ctrl"),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::ALT, "Alt"),
    ]
    .into_iter()
    .filter(|(modifier, _)| modifiers.contains(*modifier))
    .map(|(_, name)| name)
    .collect();
    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join("+")
    }
}

impl<A: Clone> Open<A> {
    /// What a press does while capturing: Escape cancels, a protected input is refused with a
    /// note and capture goes on, anything else is the binding and ends capture.
    pub(super) fn capture(&mut self, input: Input) -> Option<MenuEvent<A>> {
        if input == Input::Key(Key::Escape) {
            self.capturing = false;
            return None;
        }
        if Binding::from(input).is_protected() {
            self.shell_note = Some(PROTECTED_NOTE.to_owned());
            return None;
        }
        self.capturing = false;
        match self.screen.items.get(self.focus)? {
            MenuItem::Control { action, .. } => Some(MenuEvent::Captured {
                action: action.clone(),
                slot: self.column.slot()?,
                input,
            }),
            _ => None,
        }
    }

    /// Clears the focused slot, if the focus is on a slot of a `Control` row.
    pub(super) fn clear(&self) -> Option<MenuEvent<A>> {
        match self.screen.items.get(self.focus)? {
            MenuItem::Control { action, .. } => Some(MenuEvent::Cleared {
                action: action.clone(),
                slot: self.column.slot()?,
            }),
            _ => None,
        }
    }

    /// What Enter or a click does on the focused column: the chevron toggles the details, a slot
    /// of a `Control` row starts capture, a picker steps, the checkbox reports the other mode;
    /// any other row is chosen.
    pub(super) fn activate(&mut self) -> Vec<MenuEvent<A>> {
        match (self.screen.items.get(self.focus), self.column) {
            (Some(MenuItem::Control { action, .. }), Column::Chevron) => {
                vec![MenuEvent::DetailsToggled {
                    action: action.clone(),
                }]
            }
            (Some(MenuItem::Control { action, mode, .. }), Column::Mode) => mode
                .map(|mode| MenuEvent::ModeChosen {
                    action: action.clone(),
                    mode: ActionMode::from_toggle(!mode.is_toggle()),
                })
                .into_iter()
                .collect(),
            (Some(MenuItem::Control { .. }), Column::First | Column::Second) => {
                self.start_capture();
                Vec::new()
            }
            (
                Some(MenuItem::Details {
                    action,
                    slot,
                    trigger,
                    modifiers,
                }),
                column,
            ) => {
                let (trigger, modifiers) = if column == Column::First {
                    (next_kind(*trigger), *modifiers)
                } else {
                    (*trigger, next_modifiers(*modifiers))
                };
                vec![MenuEvent::Picked {
                    action: action.clone(),
                    slot: *slot,
                    trigger,
                    modifiers,
                }]
            }
            _ => self.choose(self.focus),
        }
    }
}

impl<A> Open<A> {
    /// The color of the cell in `column` of row `row`: focused when the focus is on it.
    fn cell_color(&self, palette: &Palette, row: usize, column: Column) -> [u8; 4] {
        if row == self.focus && column == self.column {
            palette.color(PaintRole::TextFocused)
        } else {
            palette.color(PaintRole::Text)
        }
    }

    /// The texts of the `Control` row `row` in `rect`: chevron, label, two slot cells and the
    /// checkbox, each only if the row has it.
    pub(super) fn control_texts(
        &self,
        palette: &Palette,
        row: usize,
        rect: Rect,
        color: [u8; 4],
        size: [f32; 2],
    ) -> Vec<ScreenText> {
        let Some(MenuItem::Control {
            label,
            slots,
            note,
            chevron,
            mode,
            ..
        }) = self.screen.items.get(row)
        else {
            return Vec::new();
        };
        let (y, left) = (centre_y(rect), rect.min[0]);
        let at = |text: &str, x: f32, color| left_text(text, x, y, color, size);
        let collapsed = *chevron == Some(Chevron::Closed);
        let shown_note = if row == self.focus {
            self.shell_note.as_deref()
        } else {
            None
        }
        .or_else(|| note.as_deref().filter(|_| !self.notes_hidden));
        let (label_text, label_color) = match shown_note {
            Some(note) => (note.to_owned(), palette.color(PaintRole::TextWarning)),
            None if slots.iter().all(Option::is_none) => (format!("! {label}"), color),
            None if collapsed && slots.iter().flatten().any(|b| !b.is_plain()) => {
                (format!("{label} +"), color)
            }
            None => (label.clone(), color),
        };
        let mut texts = Vec::with_capacity(5);
        let mut label_x = left;
        if let Some(chevron) = chevron {
            let glyph = match chevron {
                Chevron::Closed => ">",
                Chevron::Open => "v",
            };
            texts.push(at(
                glyph,
                left,
                self.cell_color(palette, row, Column::Chevron),
            ));
            label_x += CHEVRON_WIDTH;
        }
        texts.push(at(&label_text, label_x, label_color));
        for (column, cell_x, binding) in [
            (Column::First, LABEL_WIDTH, slots[0]),
            (Column::Second, LABEL_WIDTH + CELL_WIDTH, slots[1]),
        ] {
            let shown = match binding {
                None => "Unbound".to_owned(),
                Some(binding) if collapsed && !binding.is_plain() => "...".to_owned(),
                Some(binding) => binding.label(),
            };
            texts.push(at(
                &shown,
                left + cell_x,
                self.cell_color(palette, row, column),
            ));
        }
        if let Some(mode) = mode {
            let box_text = if mode.is_toggle() {
                "[x] Toggle"
            } else {
                "[ ] Toggle"
            };
            let color = self.cell_color(palette, row, Column::Mode);
            texts.push(at(box_text, left + CONTROL_WIDTH, color));
        }
        texts
    }

    /// The texts of the `Details` row `row` in `rect`: the slot's name, indented, then the kind
    /// and modifier pickers.
    pub(super) fn details_texts(
        &self,
        palette: &Palette,
        row: usize,
        rect: Rect,
        color: [u8; 4],
        size: [f32; 2],
    ) -> Vec<ScreenText> {
        let Some(MenuItem::Details {
            slot,
            trigger,
            modifiers,
            ..
        }) = self.screen.items.get(row)
        else {
            return Vec::new();
        };
        let (y, left) = (centre_y(rect), rect.min[0]);
        let name = match slot {
            Slot::Primary => "Primary",
            Slot::Secondary => "Secondary",
        };
        vec![
            left_text(name, left + CHEVRON_WIDTH, y, color, size),
            left_text(
                &format!("Kind: {}", kind_text(*trigger)),
                left + LABEL_WIDTH,
                y,
                self.cell_color(palette, row, Column::First),
                size,
            ),
            left_text(
                &format!("Mod: {}", modifiers_text(*modifiers)),
                left + LABEL_WIDTH + CELL_WIDTH,
                y,
                self.cell_color(palette, row, Column::Second),
                size,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use moho_input::key::MouseButton;
    use proptest::prelude::{any, prop, prop_assert, proptest};

    use super::*;
    use crate::menu::fixtures::{
        Bind, COLOR, FOCUS, NOTE, R, SIZE, act, bind_button, captured, control, controls_of,
        controls_screen, controls_stack, details, key_c, main_screen, noted, rect_centre,
        row_shown, shows,
    };
    use crate::menu::{MenuScreen, MenuStack, layout};

    /// Where a press lands in a 640-wide control row: over the primary cell and over the
    /// secondary cell, whatever the width of the label column between a quarter and a half of
    /// the row.
    const PRIMARY_X: f32 = 360.0;
    const SECONDARY_X: f32 = 560.0;
    /// Rows 32 points tall fill the window less a 56-point band above and below; 19 fit.
    const VIEW_BAND: f32 = 56.0;

    fn shown_labels(stack: &MenuStack<Bind>) -> Vec<String> {
        stack
            .texts(SIZE)
            .into_iter()
            .map(|t| t.text)
            .filter(|text| text.contains("Action "))
            .collect()
    }

    /// The texts of the top screen's row `row`, found by sharing the row's centre line.
    fn row_texts(stack: &MenuStack<Bind>, row: usize) -> Vec<ScreenText> {
        let rect = layout(stack.top().expect("a screen is open"), SIZE)[row];
        let line = rect_centre(&rect)[1];
        stack
            .texts(SIZE)
            .into_iter()
            .filter(|t| (SIZE[1] / 2.0 + t.offset[1] - line).abs() < 0.01)
            .collect()
    }

    fn row_strings(stack: &MenuStack<Bind>, row: usize) -> Vec<String> {
        row_texts(stack, row).into_iter().map(|t| t.text).collect()
    }

    fn is_warning(text: &ScreenText) -> bool {
        text.color != COLOR && text.color != FOCUS
    }

    fn cell_point(stack: &MenuStack<Bind>, row: usize, x_offset: f32) -> [f32; 2] {
        let rect = layout(stack.top().expect("a screen is open"), SIZE)[row];
        [rect.min[0] + x_offset, rect_centre(&rect)[1]]
    }

    #[test]
    fn a_control_row_shows_each_slots_label_unbound_and_a_mark_when_both_are_empty() {
        let stack = controls_stack(vec![
            control(0, [R, Some(Binding::mouse(MouseButton::Right))]),
            control(1, [Some(Binding::key(Key::R).held()), None]),
            control(2, [None, None]),
        ]);

        let both = row_strings(&stack, 0);
        let hold = row_strings(&stack, 1);
        let neither = row_strings(&stack, 2);

        assert!(both.iter().any(|t| t == "R"), "{both:?}");
        assert!(both.iter().any(|t| t == "Mouse Right"), "{both:?}");
        assert!(both.iter().any(|t| t.contains("Action 00")), "{both:?}");
        assert!(hold.iter().any(|t| t == "Hold R"), "{hold:?}");
        assert_eq!(hold.iter().filter(|t| *t == "Unbound").count(), 1);
        assert_eq!(neither.iter().filter(|t| *t == "Unbound").count(), 2);
        assert!(
            neither.iter().any(|t| t.contains("Action 02")),
            "{neither:?}"
        );
        assert_eq!(neither.iter().filter(|t| t.contains('!')).count(), 1);
        assert!(!both.iter().any(|t| t.contains('!')), "{both:?}");
        assert!(!hold.iter().any(|t| t.contains('!')), "{hold:?}");
    }

    #[test]
    fn enter_or_a_click_on_a_slot_starts_capture_of_that_slot() {
        let rows = || vec![control(0, [R, R]), control(1, [R, R]), control(2, [R, R])];
        let mut idle = controls_stack(rows());
        let mut by_enter = controls_stack(rows());
        let mut by_enter_secondary = controls_stack(rows());
        let mut by_click_secondary = controls_stack(rows());
        let mut by_click_primary = controls_stack(rows());

        key_c(&mut idle, Key::Q);
        key_c(&mut by_enter, Key::Enter);
        key_c(&mut by_enter, Key::Q);
        key_c(&mut by_enter_secondary, Key::ArrowRight);
        key_c(&mut by_enter_secondary, Key::Enter);
        key_c(&mut by_enter_secondary, Key::Q);
        let secondary = cell_point(&by_click_secondary, 1, SECONDARY_X);
        by_click_secondary.click(secondary, SIZE, false);
        key_c(&mut by_click_secondary, Key::W);
        let primary = cell_point(&by_click_primary, 2, PRIMARY_X);
        by_click_primary.click(primary, SIZE, false);
        key_c(&mut by_click_primary, Key::W);

        assert_eq!(
            idle.take_events(),
            [],
            "a key is no capture before one starts"
        );
        assert_eq!(
            by_enter.take_events(),
            [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q))]
        );
        assert_eq!(
            by_enter_secondary.take_events(),
            [captured(Bind::Row(0), Slot::Secondary, Input::Key(Key::Q))]
        );
        assert_eq!(
            by_click_secondary.take_events(),
            [captured(Bind::Row(1), Slot::Secondary, Input::Key(Key::W))]
        );
        assert_eq!(
            by_click_primary.take_events(),
            [captured(Bind::Row(2), Slot::Primary, Input::Key(Key::W))]
        );
    }

    #[test]
    fn a_captured_key_or_button_becomes_an_event_for_the_captured_slot_and_ends_capture() {
        let mut stack = controls_stack(vec![control(0, [R, R]), control(1, [R, R])]);

        key_c(&mut stack, Key::Enter);
        key_c(&mut stack, Key::Q);
        key_c(&mut stack, Key::W);
        let after_key = stack.take_events();
        key_c(&mut stack, Key::ArrowRight);
        key_c(&mut stack, Key::Enter);
        stack.on_key(Input::Mouse(MouseButton::Right), true, false);
        key_c(&mut stack, Key::Space);
        let after_button = stack.take_events();

        assert_eq!(
            after_key,
            [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q))],
            "the next press is the capture and the one after is not"
        );
        assert_eq!(
            after_button,
            [captured(
                Bind::Row(0),
                Slot::Secondary,
                Input::Mouse(MouseButton::Right)
            )]
        );
    }

    #[test]
    fn a_left_click_while_capturing_is_captured_not_a_click() {
        let mut over_control = controls_stack(vec![control(0, [R, R]), control(1, [R, R])]);
        let mut over_button =
            controls_stack(vec![control(0, [R, R]), bind_button("Reset", Bind::Reset)]);

        key_c(&mut over_control, Key::Enter);
        let point = cell_point(&over_control, 1, SECONDARY_X);
        over_control.click(point, SIZE, false);
        key_c(&mut over_control, Key::Q);
        key_c(&mut over_button, Key::Enter);
        let point = cell_point(&over_button, 1, 120.0);
        over_button.click(point, SIZE, false);

        assert_eq!(
            over_control.take_events(),
            [captured(
                Bind::Row(0),
                Slot::Primary,
                Input::Mouse(MouseButton::Left)
            )],
            "the click ended capture and did not start one on row 1"
        );
        assert_eq!(
            over_button.take_events(),
            [captured(
                Bind::Row(0),
                Slot::Primary,
                Input::Mouse(MouseButton::Left)
            )],
            "the click did not choose the button under it"
        );
    }

    #[test]
    fn set_items_shows_the_answer_and_keeps_focus_slot_and_scroll() {
        let mut stack = controls_stack(controls_of(30));
        for _ in 0..22 {
            key_c(&mut stack, Key::ArrowDown);
        }
        key_c(&mut stack, Key::ArrowRight);
        let before = shown_labels(&stack);
        let mut answer = controls_of(30);
        answer[22] = control(22, [R, Some(Binding::key(Key::R).with(Modifiers::CTRL))]);

        stack.set_items(answer);
        let after = shown_labels(&stack);
        let shows_answer = shows(&stack, SIZE, "Ctrl+R");
        key_c(&mut stack, Key::Enter);
        key_c(&mut stack, Key::Q);

        assert!(before.iter().any(|t| t.contains("Action 22")), "{before:?}");
        assert_eq!(after, before, "the same rows stay in view");
        assert!(shows_answer, "the new label is drawn at once");
        assert_eq!(
            stack.take_events(),
            [captured(Bind::Row(22), Slot::Secondary, Input::Key(Key::Q))],
            "focus and slot survived the update"
        );
    }

    #[test]
    fn a_game_note_shows_in_place_of_the_label_until_the_next_answer() {
        let plain = || vec![control(0, [R, None]), control(1, [R, None])];
        let mut stack = controls_stack(plain());

        stack.set_items(vec![noted(0, NOTE), control(1, [R, None])]);
        let texts = row_texts(&stack, 0);
        let note_shown = texts.iter().find(|t| t.text == NOTE);
        let label_hidden = !shows(&stack, SIZE, "Action 00");
        stack.set_items(plain());
        let answered = (shows(&stack, SIZE, "Action 00"), shows(&stack, SIZE, NOTE));
        stack.set_items(vec![noted(0, NOTE), control(1, [R, None])]);
        key_c(&mut stack, Key::ArrowDown);
        let moved_off = (shows(&stack, SIZE, "Action 00"), shows(&stack, SIZE, NOTE));
        key_c(&mut stack, Key::ArrowUp);
        let moved_back = (shows(&stack, SIZE, "Action 00"), shows(&stack, SIZE, NOTE));

        assert!(
            note_shown.is_some_and(is_warning),
            "the note is in a warning colour: {texts:?}"
        );
        assert!(label_hidden, "the note takes the label's place");
        assert_eq!(answered, (true, false));
        assert_eq!(moved_off, (true, false), "moving the focus clears the note");
        assert_eq!(moved_back, (true, false));
    }

    #[test]
    fn escape_while_capturing_cancels_with_no_event() {
        let original = controls_screen(vec![control(0, [R, R])]);
        let mut stack = MenuStack::new();
        stack.push(original.clone());

        key_c(&mut stack, Key::Enter);
        key_c(&mut stack, Key::Escape);
        key_c(&mut stack, Key::Q);

        assert_eq!(stack.take_events(), [], "no event, and capture is over");
        assert_eq!(stack.top(), Some(&original));
    }

    #[test]
    fn escape_outside_capture_still_chooses_back() {
        let mut idle = controls_stack(controls_of(2));
        let mut after_cancel = controls_stack(controls_of(2));

        key_c(&mut idle, Key::Escape);
        key_c(&mut after_cancel, Key::Enter);
        key_c(&mut after_cancel, Key::Escape);
        key_c(&mut after_cancel, Key::Escape);

        assert_eq!(idle.take_events(), [MenuEvent::Chosen(Bind::Back)]);
        assert_eq!(
            after_cancel.take_events(),
            [MenuEvent::Chosen(Bind::Back)],
            "the first Escape cancelled, the second chose Back"
        );
    }

    #[test]
    fn enter_and_unmodified_arrows_are_refused_at_capture_with_a_note() {
        for refused in [
            Key::Enter,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ] {
            let mut stack = controls_stack(controls_of(2));

            key_c(&mut stack, Key::Enter);
            key_c(&mut stack, refused);
            let refusal = stack.take_events();
            let note = row_texts(&stack, 0).into_iter().find(is_warning);
            let label_hidden = !shows(&stack, SIZE, "Action 00");
            key_c(&mut stack, Key::Q);

            assert_eq!(refusal, [], "{refused:?} is refused, not captured");
            assert!(note.is_some_and(|n| !n.text.is_empty()), "{refused:?}");
            assert!(label_hidden, "{refused:?}: the note replaces the label");
            assert_eq!(
                stack.take_events(),
                [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q))],
                "{refused:?}: capture continued on the same slot"
            );
        }
    }

    #[test]
    fn backspace_or_a_right_click_clears_the_focused_slot() {
        let rows = || {
            vec![
                control(0, [R, R]),
                control(1, [R, R]),
                bind_button("Back", Bind::Back),
            ]
        };
        let right = Input::Mouse(MouseButton::Right);
        let mut by_key = controls_stack(rows());
        let mut by_button = controls_stack(rows());
        let mut capturing_key = controls_stack(rows());
        let mut capturing_button = controls_stack(rows());
        let mut on_button_row = controls_stack(rows());

        key_c(&mut by_key, Key::ArrowRight);
        key_c(&mut by_key, Key::Backspace);
        key_c(&mut by_button, Key::ArrowDown);
        by_button.on_key(right, true, false);
        key_c(&mut capturing_key, Key::Enter);
        key_c(&mut capturing_key, Key::Backspace);
        key_c(&mut capturing_button, Key::Enter);
        capturing_button.on_key(right, true, false);
        key_c(&mut on_button_row, Key::ArrowUp);
        key_c(&mut on_button_row, Key::Backspace);
        on_button_row.on_key(right, true, false);

        assert_eq!(
            by_key.take_events(),
            [MenuEvent::Cleared {
                action: Bind::Row(0),
                slot: Slot::Secondary
            }]
        );
        assert_eq!(
            by_button.take_events(),
            [MenuEvent::Cleared {
                action: Bind::Row(1),
                slot: Slot::Primary
            }]
        );
        assert_eq!(
            capturing_key.take_events(),
            [captured(
                Bind::Row(0),
                Slot::Primary,
                Input::Key(Key::Backspace)
            )],
            "while capturing, Backspace is bindable"
        );
        assert_eq!(
            capturing_button.take_events(),
            [captured(Bind::Row(0), Slot::Primary, right)]
        );
        assert_eq!(
            on_button_row.take_events(),
            [],
            "a button has no slot to clear"
        );
    }

    #[test]
    fn a_back_and_an_apply_are_plain_events_and_the_stack_stages_no_bindings() {
        let original = controls_screen(vec![
            control(0, [R, None]),
            bind_button("Reset", Bind::Reset),
            bind_button("Apply", Bind::Apply),
            bind_button("Back", Bind::Back),
        ]);
        let mut stack = MenuStack::new();
        stack.push(original.clone());

        key_c(&mut stack, Key::Enter);
        key_c(&mut stack, Key::Q);
        let unchanged_by_capture = stack.top() == Some(&original);
        for _ in 0..3 {
            key_c(&mut stack, Key::ArrowDown);
            key_c(&mut stack, Key::Enter);
        }

        assert!(unchanged_by_capture, "the game owns the staged bindings");
        assert_eq!(
            stack.take_events(),
            [
                captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q)),
                MenuEvent::Chosen(Bind::Reset),
                MenuEvent::Chosen(Bind::Apply),
                MenuEvent::Chosen(Bind::Back),
            ]
        );
        assert_eq!(stack.top(), Some(&original), "no hidden pop or staging");
    }

    #[test]
    fn moving_the_focus_scrolls_the_row_into_view() {
        let mut stack = controls_stack(controls_of(30));
        let at_top = shown_labels(&stack);

        for _ in 0..19 {
            key_c(&mut stack, Key::ArrowDown);
        }
        let down = (row_shown(&stack, 19), row_shown(&stack, 0));
        let down_count = shown_labels(&stack).len();
        for _ in 0..19 {
            key_c(&mut stack, Key::ArrowUp);
        }

        assert_eq!(at_top.len(), 19, "608 points hold 19 rows of 32");
        assert!(at_top.iter().any(|t| t.contains("Action 18")));
        assert!(!at_top.iter().any(|t| t.contains("Action 19")));
        assert_eq!(down, (true, false));
        assert_eq!(down_count, 19, "only whole rows are drawn");
        assert!(row_shown(&stack, 0));
        assert!(!row_shown(&stack, 19));
    }

    #[test]
    fn up_from_the_first_row_wraps_to_the_last_and_scrolls_to_the_end() {
        let mut items = controls_of(27);
        items.push(bind_button("Reset", Bind::Reset));
        items.push(bind_button("Apply", Bind::Apply));
        items.push(bind_button("Back", Bind::Back));
        let mut stack = controls_stack(items);

        key_c(&mut stack, Key::ArrowUp);
        let shown = (
            shows(&stack, SIZE, "Back"),
            shows(&stack, SIZE, "Apply"),
            shows(&stack, SIZE, "Reset"),
            row_shown(&stack, 26),
            row_shown(&stack, 0),
        );
        key_c(&mut stack, Key::Enter);

        assert_eq!(shown, (true, true, true, true, false));
        assert_eq!(stack.take_events(), [MenuEvent::Chosen(Bind::Back)]);
    }

    proptest! {
        #[test]
        fn the_focused_row_is_always_inside_the_viewport(
            count in 1_usize..60,
            height in 300.0_f32..1400.0,
            moves in prop::collection::vec(any::<bool>(), 0..80),
        ) {
            let size = [1280.0, height];
            let mut stack = controls_stack(controls_of(count));

            for down in moves {
                key_c(&mut stack, if down { Key::ArrowDown } else { Key::ArrowUp });

                let focused: Vec<f32> = stack
                    .texts(size)
                    .iter()
                    .filter(|t| t.color == FOCUS)
                    .map(|t| size[1] / 2.0 + t.offset[1])
                    .collect();
                prop_assert!(!focused.is_empty(), "no focused row is drawn");
                for y in focused {
                    prop_assert!(
                        y >= VIEW_BAND - 0.01 && y <= height - VIEW_BAND + 0.01,
                        "focused row at {} outside {}..{}", y, VIEW_BAND, height - VIEW_BAND
                    );
                }
            }
        }
    }

    #[test]
    fn set_items_to_fewer_rows_clamps_focus_and_scroll() {
        let mut stack = controls_stack(controls_of(30));
        for _ in 0..25 {
            key_c(&mut stack, Key::ArrowDown);
        }

        stack.set_items(controls_of(5));
        let drawn = shown_labels(&stack).len();
        let focused = row_texts(&stack, 4).iter().any(|t| t.color == FOCUS);
        key_c(&mut stack, Key::Enter);
        key_c(&mut stack, Key::Q);

        assert_eq!(drawn, 5, "the scroll fell back to show every row");
        assert!(focused, "the focus clamped to the last row");
        assert_eq!(
            stack.take_events(),
            [captured(Bind::Row(4), Slot::Primary, Input::Key(Key::Q))]
        );
    }

    #[test]
    fn a_screen_that_fits_keeps_todays_layout() {
        let controls = controls_screen(controls_of(3));

        let buttons = layout(&main_screen(), SIZE);
        let rows = layout(&controls, SIZE);

        for rect in &buttons {
            assert_eq!(rect.max[0] - rect.min[0], 240.0);
            assert_eq!(rect.max[1] - rect.min[1], 56.0);
        }
        let button_centres: Vec<[f32; 2]> = buttons.iter().map(rect_centre).collect();
        assert_eq!(
            button_centres,
            [[640.0, 304.0], [640.0, 360.0], [640.0, 416.0]]
        );
        for rect in &rows {
            assert_eq!(
                rect.max[0] - rect.min[0],
                640.0,
                "a control row is 640 wide"
            );
            assert_eq!(rect.max[1] - rect.min[1], 32.0, "and 32 tall");
        }
        let row_centres: Vec<[f32; 2]> = rows.iter().map(rect_centre).collect();
        assert_eq!(
            row_centres,
            [[640.0, 328.0], [640.0, 360.0], [640.0, 392.0]]
        );
        let stack = controls_stack(controls_of(3));
        assert!(
            !row_texts(&stack, 0).is_empty(),
            "the rows are drawn on their rects"
        );
    }

    #[test]
    fn hover_repeats_and_releases_do_not_disturb_capture() {
        let mut stack = controls_stack(controls_of(3));

        key_c(&mut stack, Key::Enter);
        let over_last = cell_point(&stack, 2, SECONDARY_X);
        stack.hover(over_last, SIZE);
        stack.on_key(Input::Key(Key::Q), true, true);
        stack.on_key(Input::Key(Key::Q), false, false);
        stack.on_key(Input::Key(Key::ArrowDown), true, true);
        stack.on_key(Input::Mouse(MouseButton::Left), false, false);
        let quiet = stack.take_events();
        key_c(&mut stack, Key::W);

        assert_eq!(quiet, []);
        assert_eq!(
            stack.take_events(),
            [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::W))],
            "focus and slot stayed where capture began"
        );
    }

    #[test]
    fn a_modifier_key_alone_is_captured() {
        for modifier in [Key::Ctrl, Key::Shift, Key::Alt] {
            let mut stack = controls_stack(controls_of(2));

            key_c(&mut stack, Key::Enter);
            key_c(&mut stack, modifier);

            assert_eq!(
                stack.take_events(),
                [captured(Bind::Row(0), Slot::Primary, Input::Key(modifier))],
                "{modifier:?}"
            );
        }
    }

    #[test]
    fn starting_capture_hides_the_games_note_and_shows_the_label() {
        let mut stack = controls_stack(vec![noted(0, NOTE), control(1, [R, None])]);
        let before = (shows(&stack, SIZE, NOTE), shows(&stack, SIZE, "Action 00"));

        key_c(&mut stack, Key::Enter);

        assert_eq!(before, (true, false), "the note shows until capture starts");
        assert!(!shows(&stack, SIZE, NOTE), "capture hides the note");
        assert!(shows(&stack, SIZE, "Action 00"), "the label is back");
    }

    #[test]
    fn the_shell_note_beats_the_games_note_when_both_are_present() {
        let mut stack = controls_stack(vec![control(0, [R, None]), control(1, [R, None])]);
        key_c(&mut stack, Key::Enter);
        stack.set_items(vec![noted(0, NOTE), control(1, [R, None])]);
        let game_note_alone = shows(&stack, SIZE, NOTE);

        key_c(&mut stack, Key::Enter);

        assert!(game_note_alone, "the answer's note shows during capture");
        assert!(shows(&stack, SIZE, PROTECTED_NOTE));
        assert!(!shows(&stack, SIZE, NOTE), "the shell's note wins");
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn a_click_on_a_control_rows_label_chooses_nothing_and_starts_no_capture() {
        for offset in [1.0, 120.0, 239.5] {
            let mut stack = controls_stack(vec![control(0, [R, R]), control(1, [R, R])]);
            let point = cell_point(&stack, 1, offset);

            stack.click(point, SIZE, false);
            let capturing = stack.is_capturing();
            key_c(&mut stack, Key::Q);

            assert!(!capturing, "offset {offset}");
            assert_eq!(stack.take_events(), [], "offset {offset}");
        }
    }

    #[test]
    fn a_click_picks_the_cell_it_lands_on_whichever_slot_had_the_focus() {
        let mut primary_after_secondary = controls_stack(vec![control(0, [R, R])]);
        let mut secondary_after_primary = controls_stack(vec![control(0, [R, R])]);
        let mut at_cell_edge = controls_stack(vec![control(0, [R, R])]);
        let mut below_cell_edge = controls_stack(vec![control(0, [R, R])]);

        key_c(&mut primary_after_secondary, Key::ArrowRight);
        let point = cell_point(&primary_after_secondary, 0, PRIMARY_X);
        primary_after_secondary.click(point, SIZE, false);
        key_c(&mut primary_after_secondary, Key::Q);
        let point = cell_point(&secondary_after_primary, 0, SECONDARY_X);
        secondary_after_primary.click(point, SIZE, false);
        key_c(&mut secondary_after_primary, Key::Q);
        let point = cell_point(&at_cell_edge, 0, 440.0);
        at_cell_edge.click(point, SIZE, false);
        key_c(&mut at_cell_edge, Key::Q);
        let point = cell_point(&below_cell_edge, 0, 439.5);
        below_cell_edge.click(point, SIZE, false);
        key_c(&mut below_cell_edge, Key::Q);

        let q = Input::Key(Key::Q);
        assert_eq!(
            primary_after_secondary.take_events(),
            [captured(Bind::Row(0), Slot::Primary, q)]
        );
        assert_eq!(
            secondary_after_primary.take_events(),
            [captured(Bind::Row(0), Slot::Secondary, q)]
        );
        assert_eq!(
            at_cell_edge.take_events(),
            [captured(Bind::Row(0), Slot::Secondary, q)]
        );
        assert_eq!(
            below_cell_edge.take_events(),
            [captured(Bind::Row(0), Slot::Primary, q)]
        );
    }

    #[test]
    fn visible_rows_are_empty_with_no_screen_and_only_the_slice_in_view_when_scrolled() {
        let mut stack = MenuStack::<Bind>::new();
        let closed = stack.visible_rows(SIZE);
        stack.push(controls_screen(controls_of(30)));
        stack.scroll(3.0, [0.0, 0.0], SIZE);
        assert!(!row_shown(&stack, 0), "the page must be scrolled");

        let rows = stack.visible_rows(SIZE);

        assert_eq!(closed, []);
        let texts = stack.texts(SIZE);
        let drawn = texts.len() / 3;
        assert!(drawn > 0 && drawn < 30, "{drawn} rows in view");
        assert_eq!(rows.len(), drawn, "one rect per row in view");
        for (index, rect) in rows.iter().enumerate() {
            let label_y = SIZE[1] / 2.0 + texts[index * 3].offset[1];
            assert_eq!(centre_y(*rect), label_y, "row {index} is the one in view");
        }
    }

    #[test]
    fn the_title_stays_on_screen_above_a_scrolled_control_page() {
        let screen = MenuScreen {
            title: Some("Controls".to_owned()),
            ..controls_screen(controls_of(30))
        };
        let mut stack = MenuStack::new();
        stack.push(screen);

        for scrolled in [false, true] {
            if scrolled {
                stack.scroll(3.0, [0.0, 0.0], SIZE);
                assert!(!row_shown(&stack, 0), "the page must be scrolled");
            }
            let texts = stack.texts(SIZE);

            let title = texts
                .iter()
                .find(|t| t.text == "Controls")
                .expect("the title is drawn");
            let top = SIZE[1] / 2.0 + title.offset[1] - title.size / 2.0;
            assert!(top >= 0.0, "scrolled {scrolled}: title top at {top}");
        }
    }

    fn row_with(
        index: usize,
        slots: [Option<Binding>; 2],
        chevron: Option<Chevron>,
        mode: Option<ActionMode>,
    ) -> MenuItem<Bind> {
        MenuItem::Control {
            label: format!("Action {index:02}"),
            action: Bind::Row(index),
            slots,
            note: None,
            chevron,
            mode,
            changed: false,
        }
    }

    fn labelled(label: &str, action: Bind) -> MenuItem<Bind> {
        MenuItem::Control {
            label: label.to_owned(),
            action,
            slots: [R, None],
            note: None,
            chevron: None,
            mode: None,
            changed: false,
        }
    }

    fn picked(index: usize, slot: Slot, trigger: Trigger, modifiers: Modifiers) -> MenuEvent<Bind> {
        MenuEvent::Picked {
            action: Bind::Row(index),
            slot,
            trigger,
            modifiers,
        }
    }

    fn toggled(index: usize) -> MenuEvent<Bind> {
        MenuEvent::DetailsToggled {
            action: Bind::Row(index),
        }
    }

    fn mode_chosen(index: usize, mode: ActionMode) -> MenuEvent<Bind> {
        MenuEvent::ModeChosen {
            action: Bind::Row(index),
            mode,
        }
    }

    /// A click at `point`; a capture it starts is answered with Q. Returns the events.
    fn click_and_settle(stack: &mut MenuStack<Bind>, point: [f32; 2]) -> Vec<MenuEvent<Bind>> {
        stack.click(point, SIZE, false);
        if stack.is_capturing() {
            key_c(stack, Key::Q);
        }
        stack.take_events()
    }

    fn press_all(stack: &mut MenuStack<Bind>, keys: &[Key]) {
        for &key in keys {
            key_c(stack, key);
        }
    }

    fn row_left(stack: &MenuStack<Bind>, row: usize) -> f32 {
        cell_point(stack, row, 0.0)[0]
    }

    /// The first row whose texts include the focus colour.
    fn focused_row(stack: &MenuStack<Bind>) -> Option<usize> {
        let rows = stack.top().expect("a screen is open").items.len();
        (0..rows).find(|&row| row_texts(stack, row).iter().any(|t| t.color == FOCUS))
    }

    /// The chevron cell's width, pinned independently of the production constant.
    const CHEVRON_WIDTH: f32 = 24.0;
    /// Where the checkbox column starts in a row, and a point inside it.
    const MODE_START: f32 = 640.0;
    const MODE_X: f32 = 700.0;

    #[test]
    fn enter_or_a_click_on_the_chevron_reports_details_toggled_and_moves_nothing() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Closed), None),
                row_with(1, [R, R], Some(Chevron::Closed), None),
            ]
        };
        let original = controls_screen(rows());
        let mut by_enter = controls_stack(rows());
        let mut by_click = controls_stack(rows());

        key_c(&mut by_enter, Key::ArrowLeft);
        key_c(&mut by_enter, Key::Enter);
        let after_enter = by_enter.take_events();
        let enter_capturing = by_enter.is_capturing();
        key_c(&mut by_enter, Key::Enter);
        let enter_again = by_enter.take_events();
        let point = cell_point(&by_click, 1, 10.0);
        by_click.click(point, SIZE, false);
        let after_click = by_click.take_events();
        let click_capturing = by_click.is_capturing();
        key_c(&mut by_click, Key::Q);

        assert_eq!(after_enter, [toggled(0)]);
        assert!(!enter_capturing, "the chevron starts no capture");
        assert_eq!(enter_again, [toggled(0)], "the focus stayed on the chevron");
        assert_eq!(by_enter.top(), Some(&original), "the shell moves no rows");
        assert_eq!(after_click, [toggled(1)]);
        assert!(!click_capturing);
        assert_eq!(by_click.take_events(), [], "no capture followed the click");
        assert_eq!(by_click.top(), Some(&original));
    }

    #[test]
    fn set_items_keeps_the_focus_on_the_same_row_when_rows_above_it_open_or_close() {
        let closed = || -> Vec<MenuItem<Bind>> {
            (0..30)
                .map(|index| row_with(index, [R, R], Some(Chevron::Closed), None))
                .collect()
        };
        let opened = || -> Vec<MenuItem<Bind>> {
            let mut items = closed();
            items.splice(
                3..3,
                [
                    details(2, Slot::Primary, Trigger::Press, Modifiers::NONE),
                    details(2, Slot::Secondary, Trigger::Press, Modifiers::NONE),
                ],
            );
            items
        };
        let mut stack = controls_stack(closed());
        press_all(&mut stack, &[Key::ArrowDown; 22]);
        key_c(&mut stack, Key::ArrowRight);

        stack.set_items(opened());
        let shown_open = row_shown(&stack, 22);
        let after_open = act(&mut stack);
        stack.set_items(closed());
        let shown_closed = row_shown(&stack, 22);
        let after_close = act(&mut stack);

        let captured_22 = [captured(Bind::Row(22), Slot::Secondary, Input::Key(Key::Q))];
        assert!(shown_open, "the row is scrolled back into view");
        assert_eq!(after_open, captured_22, "two rows opened above the focus");
        assert!(shown_closed);
        assert_eq!(after_close, captured_22, "and closed again");
    }

    #[test]
    fn set_items_keeps_the_focus_on_a_details_row_or_a_button_by_identity() {
        let items = || {
            vec![
                row_with(3, [R, R], Some(Chevron::Open), None),
                details(3, Slot::Primary, Trigger::Press, Modifiers::NONE),
                details(3, Slot::Secondary, Trigger::Press, Modifiers::NONE),
                bind_button("Reset", Bind::Reset),
            ]
        };
        let mut above = vec![control(8, [R, R]), control(9, [R, R])];
        above.extend(items());
        let mut on_details = controls_stack(items());
        let mut on_button = controls_stack(items());
        press_all(&mut on_details, &[Key::ArrowDown, Key::ArrowDown]);
        press_all(&mut on_button, &[Key::ArrowDown; 3]);

        on_details.set_items(above.clone());
        on_button.set_items(above);

        assert_eq!(
            act(&mut on_details),
            [picked(3, Slot::Secondary, Trigger::Hold, Modifiers::NONE)]
        );
        assert_eq!(act(&mut on_button), [MenuEvent::Chosen(Bind::Reset)]);
    }

    #[test]
    fn enter_on_the_kind_cell_steps_press_to_hold_and_back_and_reports_the_slot() {
        let rows = |trigger: Trigger| {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), None),
                details(0, Slot::Primary, trigger, Modifiers::NONE),
                details(0, Slot::Secondary, Trigger::Hold, Modifiers::CTRL),
                bind_button("Reset", Bind::Reset),
            ]
        };
        for (from, to) in [
            (Trigger::Press, Trigger::Hold),
            (Trigger::Hold, Trigger::Double),
            (Trigger::Double, Trigger::Press),
        ] {
            let mut by_enter = controls_stack(rows(from));
            let mut by_click = controls_stack(rows(from));

            key_c(&mut by_enter, Key::ArrowDown);
            let first = act(&mut by_enter);
            let again = act(&mut by_enter);
            let point = cell_point(&by_click, 1, PRIMARY_X);
            let clicked = click_and_settle(&mut by_click, point);

            let step = [picked(0, Slot::Primary, to, Modifiers::NONE)];
            assert_eq!(first, step, "{from:?} steps to {to:?}");
            assert_eq!(again, step, "the game owns the result: nothing moved on");
            assert_eq!(clicked, step, "a click steps it too");
        }
        let mut second = controls_stack(rows(Trigger::Press));

        press_all(&mut second, &[Key::ArrowDown, Key::ArrowDown]);
        let events = act(&mut second);

        assert_eq!(
            events,
            [picked(0, Slot::Secondary, Trigger::Double, Modifiers::CTRL)],
            "the slot's own modifiers are reported with its new kind"
        );
    }

    #[test]
    fn the_modifier_cell_steps_none_ctrl_shift_alt_none() {
        let rows = |modifiers: Modifiers| {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), None),
                details(0, Slot::Secondary, Trigger::Hold, modifiers),
            ]
        };
        for (from, to) in [
            (Modifiers::NONE, Modifiers::CTRL),
            (Modifiers::CTRL, Modifiers::SHIFT),
            (Modifiers::SHIFT, Modifiers::ALT),
            (Modifiers::ALT, Modifiers::NONE),
        ] {
            let mut by_enter = controls_stack(rows(from));
            let mut by_click = controls_stack(rows(from));

            press_all(&mut by_enter, &[Key::ArrowDown, Key::ArrowRight]);
            let entered = act(&mut by_enter);
            let point = cell_point(&by_click, 1, SECONDARY_X);
            let clicked = click_and_settle(&mut by_click, point);

            let step = [picked(0, Slot::Secondary, Trigger::Hold, to)];
            assert_eq!(entered, step, "{from:?} steps to {to:?}");
            assert_eq!(clicked, step, "{from:?} by click");
        }
    }

    #[test]
    fn a_multi_modifier_set_steps_to_none() {
        let sets = [
            Modifiers::CTRL.and(Modifiers::SHIFT),
            Modifiers::CTRL.and(Modifiers::ALT),
            Modifiers::SHIFT.and(Modifiers::ALT),
            Modifiers::CTRL.and(Modifiers::SHIFT).and(Modifiers::ALT),
        ];
        for set in sets {
            let mut stack = controls_stack(vec![
                row_with(0, [R, R], Some(Chevron::Open), None),
                details(0, Slot::Primary, Trigger::Press, set),
            ]);

            press_all(&mut stack, &[Key::ArrowDown, Key::ArrowRight]);
            let events = act(&mut stack);

            assert_eq!(
                events,
                [picked(0, Slot::Primary, Trigger::Press, Modifiers::NONE)],
                "{set:?}"
            );
        }
    }

    #[test]
    fn capturing_on_an_expanded_row_still_reports_the_input_only() {
        let original = controls_screen(vec![
            row_with(0, [R, R], Some(Chevron::Open), Some(ActionMode::Hold)),
            details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
            details(0, Slot::Secondary, Trigger::Hold, Modifiers::CTRL),
        ]);
        let mut stack = MenuStack::new();
        stack.push(original.clone());

        let primary = act(&mut stack);
        key_c(&mut stack, Key::ArrowRight);
        key_c(&mut stack, Key::Enter);
        key_c(&mut stack, Key::Ctrl);
        let secondary = stack.take_events();

        assert_eq!(
            primary,
            [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q))]
        );
        assert_eq!(
            secondary,
            [captured(
                Bind::Row(0),
                Slot::Secondary,
                Input::Key(Key::Ctrl)
            )],
            "no kind or modifier rides along with the input"
        );
        assert_eq!(stack.top(), Some(&original));
    }

    #[test]
    fn a_button_among_detail_rows_is_chosen_as_any_button() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), None),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
                details(0, Slot::Secondary, Trigger::Press, Modifiers::NONE),
                bind_button("Reset", Bind::Reset),
            ]
        };
        let mut by_key = controls_stack(rows());
        let mut by_click = controls_stack(rows());

        press_all(&mut by_key, &[Key::ArrowDown; 3]);
        key_c(&mut by_key, Key::Enter);
        let point = cell_point(&by_click, 3, 120.0);
        by_click.click(point, SIZE, false);

        assert_eq!(by_key.take_events(), [MenuEvent::Chosen(Bind::Reset)]);
        assert_eq!(by_click.take_events(), [MenuEvent::Chosen(Bind::Reset)]);
    }

    #[test]
    fn a_closed_chevron_hides_hold_and_chord_slots_and_marks_the_label() {
        let closed = Some(Chevron::Closed);
        let ctrl_r = Binding::key(Key::R).with(Modifiers::CTRL);
        let stack = controls_stack(vec![
            row_with(0, [R, Some(Binding::key(Key::R).held())], closed, None),
            row_with(1, [Some(ctrl_r), R], closed, None),
            row_with(2, [R, None], closed, None),
            row_with(3, [None, None], closed, None),
            row_with(
                4,
                [None, Some(Binding::key(Key::R).doubled())],
                closed,
                None,
            ),
        ]);

        let held = row_strings(&stack, 0);
        let chord = row_strings(&stack, 1);
        let plain = row_strings(&stack, 2);
        let unbound = row_strings(&stack, 3);
        let double = row_strings(&stack, 4);

        assert!(held.contains(&"Action 00 +".to_owned()), "{held:?}");
        assert!(held.contains(&"R".to_owned()), "{held:?}");
        assert!(held.contains(&"...".to_owned()), "{held:?}");
        assert!(!held.iter().any(|t| t.contains("Hold")), "{held:?}");
        assert!(chord.contains(&"Action 01 +".to_owned()), "{chord:?}");
        assert!(chord.contains(&"...".to_owned()), "{chord:?}");
        assert!(!chord.iter().any(|t| t.contains("Ctrl")), "{chord:?}");
        assert!(plain.contains(&"Action 02".to_owned()), "{plain:?}");
        assert!(!plain.iter().any(|t| t.contains('+') || t == "..."));
        assert!(unbound.contains(&"! Action 03".to_owned()), "{unbound:?}");
        assert!(double.contains(&"Action 04 +".to_owned()), "{double:?}");
        assert!(double.contains(&"Unbound".to_owned()), "{double:?}");
        assert!(!double.iter().any(|t| t.contains('!')), "{double:?}");
        let glyph = row_texts(&stack, 0)
            .into_iter()
            .find(|t| t.text == ">")
            .expect("a closed chevron is drawn as >");
        let label = row_texts(&stack, 0)
            .into_iter()
            .find(|t| t.text == "Action 00 +")
            .expect("the label is drawn");
        let left = row_left(&stack, 0);
        assert!(
            glyph.offset[0] >= left && glyph.offset[0] < left + CHEVRON_WIDTH,
            "the chevron sits in the first 24 points"
        );
        assert_eq!(label.offset[0], left + CHEVRON_WIDTH, "the label shifts");
    }

    #[test]
    fn an_open_or_absent_chevron_shows_every_binding() {
        let hold = Some(Binding::key(Key::R).held());
        let chord = Some(Binding::key(Key::R).with(Modifiers::CTRL));
        let stack = controls_stack(vec![
            row_with(0, [hold, chord], Some(Chevron::Open), None),
            row_with(1, [hold, chord], None, None),
        ]);

        let open = row_strings(&stack, 0);
        let absent = row_strings(&stack, 1);

        for (name, strings) in [("open", &open), ("absent", &absent)] {
            assert!(
                strings.contains(&"Hold R".to_owned()),
                "{name}: {strings:?}"
            );
            assert!(
                strings.contains(&"Ctrl+R".to_owned()),
                "{name}: {strings:?}"
            );
            assert!(!strings.iter().any(|t| t == "..."), "{name}: {strings:?}");
            assert!(
                !strings
                    .iter()
                    .any(|t| t.contains('+') && t.contains("Action"))
            );
        }
        assert!(open.contains(&"v".to_owned()), "an open chevron is v");
        assert!(open.contains(&"Action 00".to_owned()), "{open:?}");
        assert!(absent.contains(&"Action 01".to_owned()), "{absent:?}");
        assert!(
            !absent.iter().any(|t| t == "v" || t == ">"),
            "no chevron is drawn: {absent:?}"
        );
        let open_label = row_texts(&stack, 0)
            .into_iter()
            .find(|t| t.text == "Action 00")
            .expect("the label is drawn");
        let absent_label = row_texts(&stack, 1)
            .into_iter()
            .find(|t| t.text == "Action 01")
            .expect("the label is drawn");
        assert_eq!(open_label.offset[0], row_left(&stack, 0) + CHEVRON_WIDTH);
        assert_eq!(absent_label.offset[0], row_left(&stack, 1));
    }

    #[test]
    fn the_mode_column_shows_the_checkbox_and_reports_the_other_mode() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Closed), Some(ActionMode::Hold)),
                row_with(1, [R, R], None, Some(ActionMode::Toggle)),
            ]
        };
        let mut by_key = controls_stack(rows());
        let mut by_click = controls_stack(rows());

        let off = row_texts(&by_key, 0)
            .into_iter()
            .find(|t| t.text == "[ ] Toggle")
            .expect("a held action shows an empty box");
        let on = row_strings(&by_key, 1);
        press_all(&mut by_key, &[Key::ArrowRight, Key::ArrowRight]);
        let focused = row_texts(&by_key, 0)
            .into_iter()
            .find(|t| t.text == "[ ] Toggle")
            .expect("the box is still drawn");
        let secondary_focused = row_texts(&by_key, 0)
            .iter()
            .any(|t| t.text == "R" && t.color == FOCUS);
        let first = act(&mut by_key);
        press_all(&mut by_key, &[Key::ArrowDown]);
        let second = act(&mut by_key);
        let point = cell_point(&by_click, 1, MODE_X);
        let clicked = click_and_settle(&mut by_click, point);

        assert_eq!(off.offset[0], row_left(&by_key, 0) + MODE_START);
        assert!(on.contains(&"[x] Toggle".to_owned()), "{on:?}");
        assert_eq!(focused.color, FOCUS, "the mode column has the focus");
        assert!(!secondary_focused, "and the slot cell does not");
        assert_eq!(first, [mode_chosen(0, ActionMode::Toggle)]);
        assert_eq!(second, [mode_chosen(1, ActionMode::Hold)]);
        assert_eq!(clicked, [mode_chosen(1, ActionMode::Hold)]);
    }

    #[test]
    fn a_row_without_mode_has_no_checkbox_column() {
        let rows = || {
            vec![
                row_with(0, [R, R], None, Some(ActionMode::Hold)),
                row_with(1, [R, R], None, None),
            ]
        };
        let mut by_keys = controls_stack(rows());
        let mut by_click = controls_stack(rows());
        let plain = controls_stack(vec![row_with(0, [R, R], None, None)]);

        key_c(&mut by_keys, Key::ArrowDown);
        let drawn = row_strings(&by_keys, 1);
        press_all(&mut by_keys, &[Key::ArrowRight, Key::ArrowRight]);
        let by_keys_events = act(&mut by_keys);
        let point = cell_point(&by_click, 1, MODE_X);
        by_click.click(point, SIZE, false);
        let click_capturing = by_click.is_capturing();
        let by_click_events = by_click.take_events();
        let plain_point = cell_point(&plain, 0, MODE_X);
        let widths: Vec<f32> = layout(by_click.top().expect("a screen is open"), SIZE)
            .iter()
            .map(|r| r.max[0] - r.min[0])
            .collect();
        let mut with_mode = controls_stack(rows());
        press_all(&mut with_mode, &[Key::ArrowRight, Key::ArrowRight]);
        let mode_events = act(&mut with_mode);

        assert_eq!(widths, [768.0, 768.0], "the click below lands inside row 1");
        assert_eq!(
            mode_events,
            [mode_chosen(0, ActionMode::Toggle)],
            "the row with a mode has the column"
        );
        assert!(!drawn.iter().any(|t| t.contains("Toggle")), "{drawn:?}");
        assert_eq!(
            by_keys_events,
            [captured(Bind::Row(1), Slot::Secondary, Input::Key(Key::Q))],
            "Right stops at the secondary slot"
        );
        assert!(!click_capturing, "the empty column starts no capture");
        assert_eq!(by_click_events, []);
        let mut plain = plain;
        plain.click(plain_point, SIZE, false);
        assert!(!plain.is_capturing());
        assert_eq!(plain.take_events(), [], "outside the row of a plain screen");
    }

    #[test]
    fn left_and_right_walk_chevron_slots_and_mode_and_skip_missing_columns() {
        let both = row_with(0, [R, R], Some(Chevron::Closed), Some(ActionMode::Hold));
        let chevron_only = row_with(0, [R, R], Some(Chevron::Closed), None);
        let mode_only = row_with(0, [R, R], None, Some(ActionMode::Hold));
        let neither = row_with(0, [R, R], None, None);
        let to_toggle = mode_chosen(0, ActionMode::Toggle);
        let primary = captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q));
        let secondary = captured(Bind::Row(0), Slot::Secondary, Input::Key(Key::Q));
        let (left, right) = (Key::ArrowLeft, Key::ArrowRight);
        let cases = vec![
            ("both: Left", &both, vec![left], toggled(0)),
            ("both: Left Left", &both, vec![left, left], toggled(0)),
            (
                "both: Left Right",
                &both,
                vec![left, right],
                primary.clone(),
            ),
            ("both: Right", &both, vec![right], secondary.clone()),
            (
                "both: Right Right",
                &both,
                vec![right, right],
                to_toggle.clone(),
            ),
            (
                "both: Right x3",
                &both,
                vec![right, right, right],
                to_toggle.clone(),
            ),
            (
                "both: Right Right Left",
                &both,
                vec![right, right, left],
                secondary.clone(),
            ),
            (
                "chevron only: Right Right",
                &chevron_only,
                vec![right, right],
                secondary.clone(),
            ),
            ("chevron only: Left", &chevron_only, vec![left], toggled(0)),
            ("mode only: Left", &mode_only, vec![left], primary.clone()),
            (
                "mode only: Right Right",
                &mode_only,
                vec![right, right],
                to_toggle.clone(),
            ),
            (
                "mode only: Right x3",
                &mode_only,
                vec![right, right, right],
                to_toggle.clone(),
            ),
            ("neither: Left", &neither, vec![left], primary.clone()),
            ("neither: Right", &neither, vec![right], secondary.clone()),
            (
                "neither: Right Right",
                &neither,
                vec![right, right],
                secondary.clone(),
            ),
            (
                "neither: Right Left",
                &neither,
                vec![right, left],
                primary.clone(),
            ),
        ];

        for (name, row, keys, expected) in cases {
            let mut stack = controls_stack(vec![row.clone()]);

            press_all(&mut stack, &keys);
            let events = act(&mut stack);

            assert_eq!(events, [expected], "{name}");
        }
    }

    #[test]
    fn left_and_right_on_a_details_row_walk_kind_and_modifier_only() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), Some(ActionMode::Hold)),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
            ]
        };
        let kind = picked(0, Slot::Primary, Trigger::Hold, Modifiers::NONE);
        let modifier = picked(0, Slot::Primary, Trigger::Press, Modifiers::CTRL);
        let (left, right) = (Key::ArrowLeft, Key::ArrowRight);
        let down = Key::ArrowDown;
        let cases = [
            ("Down", vec![down], kind.clone()),
            ("Down Left", vec![down, left], kind.clone()),
            ("Down Right", vec![down, right], modifier.clone()),
            ("Down Right Right", vec![down, right, right], modifier),
            ("Down Right Left", vec![down, right, left], kind),
        ];

        for (name, keys, expected) in cases {
            let mut stack = controls_stack(rows());

            press_all(&mut stack, &keys);
            let events = act(&mut stack);

            assert_eq!(events, [expected], "{name}");
        }
    }

    #[test]
    fn up_and_down_keep_the_column_clamped_to_the_new_row() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Closed), Some(ActionMode::Hold)),
                row_with(1, [R, R], Some(Chevron::Closed), None),
                row_with(2, [R, R], None, None),
                row_with(3, [R, R], None, Some(ActionMode::Hold)),
                details(4, Slot::Primary, Trigger::Press, Modifiers::NONE),
            ]
        };
        let kind = picked(4, Slot::Primary, Trigger::Hold, Modifiers::NONE);
        let modifier = picked(4, Slot::Primary, Trigger::Press, Modifiers::CTRL);
        let (left, right, down, up) = (
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowUp,
        );
        let cases = [
            (
                "Chevron kept on a row with one",
                vec![left, down],
                toggled(1),
            ),
            (
                "Chevron clamps to First",
                vec![left, down, down],
                captured(Bind::Row(2), Slot::Primary, Input::Key(Key::Q)),
            ),
            (
                "Mode clamps to Second",
                vec![right, right, down],
                captured(Bind::Row(1), Slot::Secondary, Input::Key(Key::Q)),
            ),
            (
                "Second kept down the page",
                vec![right, right, down, down, down],
                captured(Bind::Row(3), Slot::Secondary, Input::Key(Key::Q)),
            ),
            (
                "First kept across a row with a mode",
                vec![down, down, down],
                captured(Bind::Row(3), Slot::Primary, Input::Key(Key::Q)),
            ),
            ("Up wraps and Chevron clamps to First", vec![left, up], kind),
            (
                "Up wraps and Mode clamps to Second",
                vec![right, right, up],
                modifier,
            ),
        ];

        for (name, keys, expected) in cases {
            let mut stack = controls_stack(rows());

            press_all(&mut stack, &keys);
            let events = act(&mut stack);

            assert_eq!(events, [expected], "{name}");
        }
        let mut modes = controls_stack(vec![
            row_with(0, [R, R], Some(Chevron::Closed), Some(ActionMode::Hold)),
            row_with(1, [R, R], None, Some(ActionMode::Toggle)),
        ]);
        press_all(&mut modes, &[right, right, down]);
        assert_eq!(
            act(&mut modes),
            [mode_chosen(1, ActionMode::Hold)],
            "Mode kept on a row that has it"
        );
    }

    #[test]
    fn backspace_on_the_chevron_mode_or_a_picker_clears_nothing() {
        let right = Input::Mouse(MouseButton::Right);
        let fresh = || {
            controls_stack(vec![
                row_with(0, [R, R], Some(Chevron::Open), Some(ActionMode::Hold)),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
                details(0, Slot::Secondary, Trigger::Press, Modifiers::NONE),
            ])
        };
        let columns: [(&str, Vec<Key>, usize, f32); 4] = [
            ("chevron", vec![Key::ArrowLeft], 0, 10.0),
            ("mode", vec![Key::ArrowRight, Key::ArrowRight], 0, MODE_X),
            ("kind", vec![Key::ArrowDown], 1, PRIMARY_X),
            (
                "modifier",
                vec![Key::ArrowDown, Key::ArrowRight],
                1,
                SECONDARY_X,
            ),
        ];

        for (name, keys, row, x) in columns {
            let mut by_key = fresh();
            let mut by_button = fresh();
            let mut by_click = fresh();
            press_all(&mut by_key, &keys);
            press_all(&mut by_button, &keys);
            press_all(&mut by_click, &keys);

            key_c(&mut by_key, Key::Backspace);
            by_button.on_key(right, true, false);
            let point = cell_point(&by_click, row, x);
            by_click.hover(point, SIZE);
            by_click.right_click(point, SIZE);

            assert_eq!(by_key.take_events(), [], "{name}: Backspace");
            assert_eq!(by_button.take_events(), [], "{name}: right button");
            assert_eq!(by_click.take_events(), [], "{name}: right click");
        }
        let mut first = fresh();
        let mut second = fresh();
        key_c(&mut first, Key::Backspace);
        press_all(&mut second, &[Key::ArrowRight, Key::Backspace]);
        assert_eq!(
            first.take_events(),
            [MenuEvent::Cleared {
                action: Bind::Row(0),
                slot: Slot::Primary
            }],
            "a slot column still clears"
        );
        assert_eq!(
            second.take_events(),
            [MenuEvent::Cleared {
                action: Bind::Row(0),
                slot: Slot::Secondary
            }]
        );
    }

    #[test]
    fn hover_and_click_pick_the_column_under_the_point() {
        let fresh = || {
            controls_stack(vec![
                row_with(0, [R, R], Some(Chevron::Closed), Some(ActionMode::Hold)),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
            ])
        };
        let hovered = |x: f32| {
            let mut stack = fresh();
            let point = cell_point(&stack, 0, x);
            stack.hover(point, SIZE);
            act(&mut stack)
        };
        let clicked = |row: usize, x: f32| {
            let mut stack = fresh();
            let point = cell_point(&stack, row, x);
            click_and_settle(&mut stack, point)
        };

        assert_eq!(hovered(10.0), [toggled(0)]);
        assert_eq!(
            hovered(PRIMARY_X),
            [captured(Bind::Row(0), Slot::Primary, Input::Key(Key::Q))]
        );
        assert_eq!(
            hovered(SECONDARY_X),
            [captured(Bind::Row(0), Slot::Secondary, Input::Key(Key::Q))]
        );
        assert_eq!(hovered(MODE_X), [mode_chosen(0, ActionMode::Toggle)]);
        assert_eq!(clicked(0, 10.0), [toggled(0)]);
        assert_eq!(
            clicked(0, 639.5),
            [captured(Bind::Row(0), Slot::Secondary, Input::Key(Key::Q))],
            "the secondary cell ends at 640"
        );
        assert_eq!(
            clicked(0, 640.0),
            [mode_chosen(0, ActionMode::Toggle)],
            "and the checkbox column starts there"
        );
        assert_eq!(
            clicked(1, PRIMARY_X),
            [picked(0, Slot::Primary, Trigger::Hold, Modifiers::NONE)]
        );
        assert_eq!(
            clicked(1, SECONDARY_X),
            [picked(0, Slot::Primary, Trigger::Press, Modifiers::CTRL)]
        );
    }

    #[test]
    fn a_screen_with_a_checkbox_widens_every_control_and_details_row() {
        let items = |mode: Option<ActionMode>| {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), mode),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
                control(2, [R, R]),
                bind_button("Reset", Bind::Reset),
            ]
        };
        let narrow = layout(&controls_screen(items(None)), SIZE);
        let wide = layout(&controls_screen(items(Some(ActionMode::Hold))), SIZE);

        let widths =
            |rects: &[Rect]| -> Vec<f32> { rects.iter().map(|r| r.max[0] - r.min[0]).collect() };
        assert_eq!(widths(&narrow), [640.0, 640.0, 640.0, 240.0]);
        assert_eq!(widths(&wide), [768.0, 768.0, 768.0, 240.0]);
        for rects in [&narrow, &wide] {
            for rect in rects {
                assert_eq!(rect_centre(rect)[0], 640.0, "rows stay centred");
            }
            assert_eq!(rects[0].max[1] - rects[0].min[1], 32.0);
            assert_eq!(rects[1].max[1] - rects[1].min[1], 32.0, "same height");
        }
    }

    #[test]
    fn a_details_row_reads_its_slot_kind_and_modifiers() {
        let rows = vec![
            row_with(0, [R, R], Some(Chevron::Open), None),
            details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
            details(0, Slot::Secondary, Trigger::Hold, Modifiers::CTRL),
            details(0, Slot::Primary, Trigger::Double, Modifiers::SHIFT),
            details(0, Slot::Secondary, Trigger::Press, Modifiers::ALT),
            details(
                0,
                Slot::Primary,
                Trigger::Press,
                Modifiers::CTRL.and(Modifiers::SHIFT),
            ),
        ];
        let stack = controls_stack(rows);

        let expected = [
            (1, "Primary", "Kind: Press", "Mod: None"),
            (2, "Secondary", "Kind: Hold", "Mod: Ctrl"),
            (3, "Primary", "Kind: Double", "Mod: Shift"),
            (4, "Secondary", "Kind: Press", "Mod: Alt"),
            (5, "Primary", "Kind: Press", "Mod: Ctrl+Shift"),
        ];
        for (row, slot, kind, modifier) in expected {
            let strings = row_strings(&stack, row);
            assert!(strings.iter().any(|t| t.trim() == slot), "{strings:?}");
            assert!(strings.contains(&kind.to_owned()), "{strings:?}");
            assert!(strings.contains(&modifier.to_owned()), "{strings:?}");
            let label = row_texts(&stack, row)
                .into_iter()
                .find(|t| t.text.trim() == slot)
                .expect("the slot label is drawn");
            assert!(
                label.offset[0] > row_left(&stack, row),
                "the slot label is indented"
            );
        }
    }

    #[test]
    fn set_items_that_removes_the_capturing_row_ends_capture_without_an_event() {
        let answers: [(&str, Vec<MenuItem<Bind>>); 2] = [
            (
                "details",
                vec![details(5, Slot::Primary, Trigger::Press, Modifiers::NONE)],
            ),
            ("button", vec![bind_button("Reset", Bind::Reset)]),
        ];
        for (name, answer) in answers {
            let mut escaped = controls_stack(vec![control(0, [R, R])]);
            let mut entered = controls_stack(vec![control(0, [R, R])]);
            for stack in [&mut escaped, &mut entered] {
                key_c(stack, Key::ArrowRight);
                key_c(stack, Key::Enter);
                stack.set_items(answer.clone());
            }
            let still_capturing = escaped.is_capturing();

            key_c(&mut escaped, Key::Escape);
            key_c(&mut entered, Key::Enter);

            assert!(!still_capturing, "{name}: capture ended with the row");
            assert_eq!(
                escaped.take_events(),
                [MenuEvent::Chosen(Bind::Back)],
                "{name}: Escape is a normal key"
            );
            let expected = if name == "details" {
                vec![picked(5, Slot::Primary, Trigger::Press, Modifiers::CTRL)]
            } else {
                vec![MenuEvent::Chosen(Bind::Reset)]
            };
            assert_eq!(
                entered.take_events(),
                expected,
                "{name}: Enter acts as usual"
            );
        }
    }

    #[test]
    fn set_items_that_keeps_the_capturing_row_keeps_capture_and_its_slot_column() {
        let mut stack = controls_stack(vec![control(0, [R, R]), control(1, [R, R])]);
        key_c(&mut stack, Key::ArrowRight);
        key_c(&mut stack, Key::Enter);

        stack.set_items(vec![
            bind_button("Reset", Bind::Reset),
            control(0, [R, R]),
            control(1, [R, R]),
        ]);
        let capturing = stack.is_capturing();
        key_c(&mut stack, Key::Q);

        assert!(capturing);
        assert_eq!(
            stack.take_events(),
            [captured(Bind::Row(0), Slot::Secondary, Input::Key(Key::Q))]
        );
    }

    #[test]
    fn a_repeated_enter_on_a_picker_chevron_or_checkbox_emits_nothing() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), Some(ActionMode::Hold)),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
            ]
        };
        let (left, right, down) = (Key::ArrowLeft, Key::ArrowRight, Key::ArrowDown);
        let columns = [
            ("chevron", vec![left]),
            ("mode", vec![right, right]),
            ("kind", vec![down]),
            ("modifier", vec![down, right]),
        ];
        for (name, keys) in columns {
            let mut stack = controls_stack(rows());
            press_all(&mut stack, &keys);

            stack.on_key(Input::Key(Key::Enter), true, true);
            let repeated = stack.take_events();
            let capturing = stack.is_capturing();
            key_c(&mut stack, Key::Enter);
            let first = stack.take_events();

            assert_eq!(repeated, [], "{name}: a repeat does nothing");
            assert!(!capturing, "{name}");
            assert_eq!(first.len(), 1, "{name}: the real press still acts");
        }
    }

    #[test]
    fn set_items_with_no_rows_and_then_rows_again_keeps_the_stack_working() {
        let mut stack = controls_stack(vec![
            row_with(0, [R, R], Some(Chevron::Open), Some(ActionMode::Hold)),
            details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
        ]);
        press_all(&mut stack, &[Key::ArrowDown, Key::ArrowRight]);

        stack.set_items(Vec::new());
        let point = [640.0, 360.0];
        press_all(
            &mut stack,
            &[
                Key::Enter,
                Key::ArrowLeft,
                Key::ArrowRight,
                Key::ArrowUp,
                Key::ArrowDown,
                Key::Backspace,
            ],
        );
        stack.click(point, SIZE, false);
        stack.hover(point, SIZE);
        stack.right_click(point, SIZE);
        let capturing = stack.is_capturing();
        let drawn = stack.texts(SIZE);
        let on_empty = stack.take_events();
        stack.set_items(vec![control(0, [R, R]), control(1, [R, R])]);
        let events = act(&mut stack);

        assert_eq!(on_empty, [], "an empty screen reports nothing");
        assert!(!capturing);
        assert_eq!(drawn, []);
        assert_eq!(
            events,
            [captured(Bind::Row(0), Slot::Secondary, Input::Key(Key::Q))],
            "focus 0, and the column fits the row now there"
        );
    }

    #[test]
    fn a_click_on_a_label_area_emits_nothing_steps_nothing_and_starts_no_capture() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), None),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
                details(0, Slot::Secondary, Trigger::Press, Modifiers::NONE),
            ]
        };
        let original = controls_screen(rows());
        for (row, offset) in [
            (0, 24.5),
            (0, 100.0),
            (0, 239.5),
            (1, 1.0),
            (1, 100.0),
            (1, 239.5),
            (2, 100.0),
        ] {
            let mut stack = controls_stack(rows());
            let point = cell_point(&stack, row, offset);

            stack.click(point, SIZE, false);
            let capturing = stack.is_capturing();
            key_c(&mut stack, Key::Q);

            assert!(!capturing, "row {row} at {offset}");
            assert_eq!(stack.take_events(), [], "row {row} at {offset}");
            assert_eq!(stack.top(), Some(&original), "row {row} at {offset}");
        }
    }

    #[test]
    fn hovering_a_details_label_keeps_the_column_and_the_chevron_cell_picks_the_chevron() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Open), None),
                details(0, Slot::Primary, Trigger::Press, Modifiers::NONE),
            ]
        };
        let kind = picked(0, Slot::Primary, Trigger::Hold, Modifiers::NONE);
        let modifier = picked(0, Slot::Primary, Trigger::Press, Modifiers::CTRL);
        let mut second = controls_stack(rows());
        let mut from_chevron = controls_stack(rows());
        let mut to_chevron = controls_stack(rows());
        press_all(&mut second, &[Key::ArrowDown, Key::ArrowRight]);
        key_c(&mut from_chevron, Key::ArrowLeft);
        press_all(&mut to_chevron, &[Key::ArrowDown, Key::ArrowRight]);

        let label = cell_point(&second, 1, 100.0);
        second.hover(label, SIZE);
        from_chevron.hover(label, SIZE);
        let chevron = cell_point(&to_chevron, 0, 10.0);
        to_chevron.hover(chevron, SIZE);

        assert_eq!(act(&mut second), [modifier], "Second is kept");
        assert_eq!(act(&mut from_chevron), [kind], "Chevron clamps to First");
        assert_eq!(act(&mut to_chevron), [toggled(0)]);
    }

    #[test]
    fn a_click_in_the_checkbox_column_reports_the_mode_only_on_a_row_that_has_one() {
        let rows = || {
            vec![
                row_with(0, [R, R], Some(Chevron::Closed), Some(ActionMode::Toggle)),
                row_with(1, [R, R], Some(Chevron::Closed), None),
            ]
        };
        for offset in [640.0, 700.0, 767.0] {
            let mut with_mode = controls_stack(rows());
            let mut without = controls_stack(rows());
            let on_mode = cell_point(&with_mode, 0, offset);
            let on_empty = cell_point(&without, 1, offset);

            let reported = click_and_settle(&mut with_mode, on_mode);
            without.click(on_empty, SIZE, false);
            let capturing = without.is_capturing();

            assert_eq!(
                reported,
                [mode_chosen(0, ActionMode::Hold)],
                "offset {offset}"
            );
            assert!(!capturing, "offset {offset}");
            assert_eq!(without.take_events(), [], "offset {offset}");
        }
    }

    #[test]
    fn set_items_prefers_the_same_index_when_actions_repeat() {
        let (a, b) = (Bind::Row(0), Bind::Row(1));
        let repeated = |labels: &[&str]| -> Vec<MenuItem<Bind>> {
            labels
                .iter()
                .enumerate()
                .map(|(at, label)| labelled(label, if at % 2 == 0 { a } else { b }))
                .collect()
        };
        let mut same = controls_stack(repeated(&["L0", "L1", "L2", "L3", "L4"]));
        press_all(&mut same, &[Key::ArrowDown, Key::ArrowDown]);
        let mut nearest = controls_stack(repeated(&["L0", "L1", "L2", "L3", "L4"]));
        press_all(&mut nearest, &[Key::ArrowDown, Key::ArrowDown]);

        same.set_items(repeated(&["M0", "M1", "M2", "M3", "M4"]));
        nearest.set_items(vec![
            labelled("N0", a),
            labelled("N1", a),
            labelled("N2", b),
            labelled("N3", b),
            labelled("N4", b),
            labelled("N5", b),
            labelled("N6", a),
        ]);

        assert_eq!(focused_row(&same), Some(2), "index 2 is still action A");
        assert_eq!(
            focused_row(&nearest),
            Some(1),
            "index 2 is B now; the nearest A is at 1, not the first or the last"
        );
    }
}
