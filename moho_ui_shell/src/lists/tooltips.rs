use std::cell::Cell;

use super::{
    Beside, Columns, Compared, ListId, ListRow, OpenLists, Palette, Pin, Pinned, Popup, ROW_HEIGHT,
    Rect, Role, Shown, Side, Tooltip, TooltipPaint, crosses, list_by_id, rect_of, tooltip,
};
use crate::paint_role::PaintRole;

impl<A> OpenLists<A> {
    /// The focused (list, row), or `None` when the focused list has no focused row.
    pub(super) fn focus_key(&self) -> Option<(ListId, usize)> {
        let list = self.data.lists.get(self.focus)?;
        Some((list.id, self.focus_row(self.focus)?))
    }

    /// Shows the tooltips the game hid again once the focus is on another row.
    pub(super) fn note_focus(&mut self) {
        self.header_focus = false;
        if self.tips_hidden.is_some() && self.tips_hidden != self.focus_key() {
            self.tips_hidden = None;
        }
    }

    /// Removes the pin, if any.
    pub(crate) fn unpin(&mut self) {
        self.pinned = None;
    }

    /// Whether the game hid the focused row's tooltips and the focus has not left that row.
    fn tips_are_hidden(&self) -> bool {
        self.tips_hidden.is_some() && self.tips_hidden == self.focus_key()
    }

    /// Hides the focused row's tooltips until the focus moves to another row.
    pub(crate) fn hide_focused_tooltips(&mut self) {
        self.tips_hidden = self.focus_key();
    }

    /// The pin when it is drawn in the Details card: the screen has a card and the pin's row is
    /// one the screen can place and the pin has a line to show.
    pub(super) fn pin_in_card(&self) -> Option<&Pinned> {
        self.card_header()?;
        let pinned = self.pinned.as_ref()?;
        let (_, list) = list_by_id(&self.data.lists, pinned.list)?;
        let row = list.rows.get(pinned.row)?;
        let placed = if list.layout.is_slots() {
            row.slot
                .is_some_and(|id| list.layout.slot_named(id).is_some())
        } else if list.layout.is_grid() {
            row.cell.is_some()
        } else {
            true
        };
        (placed && tooltip::draws(&pinned.shown())).then_some(pinned)
    }

    /// The height the focused row's own card asks for under an expanded pin; `None` when the
    /// focused row is the pinned one or has nothing to show.
    pub(super) fn short_card_height(&self) -> Option<f32> {
        let pinned = self.pinned.as_ref()?;
        let list = self.data.lists.get(self.focus)?;
        let row = self.focus_row(self.focus)?;
        if list.id == pinned.list && row == pinned.row {
            return None;
        }
        let height = tooltip::card_height(&own_shown(list.rows[row].tooltip.as_ref()?));
        (height > 0.0).then_some(height + self.card_prompt_room())
    }

    /// What is drawn beside the lists; paint and `popup` both read it, so they cannot disagree.
    fn beside(&self) -> Beside {
        let size = self.size.get();
        self.settle_all(size);
        if self.actions.is_some() {
            Beside::Actions
        } else if self.pin_in_card().is_some()
            || self.pinned.as_ref().is_some_and(|pinned| {
                self.pinned_item(pinned, size).is_some() && tooltip::draws(&pinned.shown())
            })
        {
            Beside::Pin
        } else if self.tips_are_hidden() {
            Beside::Nothing
        } else {
            Beside::Focused
        }
    }

    /// Which of the game's popups is drawn now.
    pub(crate) fn popup(&self) -> Option<Popup> {
        match self.beside() {
            Beside::Actions | Beside::Nothing => None,
            Beside::Pin => Some(Popup::Pinned),
            Beside::Focused => {
                let size = self.size.get();
                self.settle_all(size);
                let (_, row) = self.focused_item(size)?;
                let compared = row.compared.as_ref()?;
                tooltip::draws(&compared_shown(compared)).then_some(Popup::Compared)
            }
        }
    }

    /// Whether `point` is on the pin's panel as last painted. The pin is a surface: a point on it
    /// reaches nothing beneath.
    pub(super) fn on_pin(&self, point: [f32; 2]) -> bool {
        self.actions.is_none()
            && self
                .pinned
                .as_ref()
                .and_then(|pinned| pinned.rect.get())
                .is_some_and(|rect| super::inside(rect, point))
    }

    /// The tooltips on a window `size` points across: the pin, or the focused row's own and its
    /// compared one beyond it; while an action list is open, none on a strip and the action
    /// panel on a framed screen; none when there is nothing to show. `measure` is the width the shell draws a line of text at.
    pub(crate) fn tooltips(
        &self,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<TooltipPaint> {
        self.settle_all(size);
        let beside = self.beside();
        let columns = self.columns(size);
        let in_card = self.pin_in_card().is_some();
        let drawn = match beside {
            Beside::Actions if self.data.frame.is_some() => self.action_paint(palette, size),
            Beside::Actions | Beside::Nothing => Vec::new(),
            Beside::Pin if in_card => {
                if self.tips_are_hidden() {
                    Vec::new()
                } else {
                    self.focused_paint(&columns, palette, size, measure)
                }
            }
            Beside::Pin => self.pin_paint(&columns, palette, size, measure),
            Beside::Focused => self.focused_paint(&columns, palette, size, measure),
        };
        if let Some(pinned) = &self.pinned {
            let panel = if in_card {
                columns.card.map(|card| {
                    let foot = card.short.map_or(card.body.max[1], |short| short.max[1]);
                    rect_of(card.title.min, [card.body.max[0], foot])
                })
            } else {
                drawn.first().map(|paint| paint.panel)
            };
            pinned.rect.set(panel.filter(|_| beside == Beside::Pin));
        }
        self.card_paint(&columns, palette, size, measure)
            .into_iter()
            .chain(drawn)
            .collect()
    }

    /// The Details card, whatever is drawn beside the lists; empty when the screen has no card.
    /// It shows the focused row's own tooltip, with nothing to show a panel with no texts. With
    /// the pin in the card, it shows the pin and, under it, the focused row's own tooltip on a
    /// short card when there is one.
    fn card_paint(
        &self,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<TooltipPaint> {
        let Some(card) = columns.card else {
            return Vec::new();
        };
        let tooltip = self
            .data
            .lists
            .get(self.focus)
            .zip(self.focus_row(self.focus))
            .and_then(|(list, row)| list.rows[row].tooltip.as_ref());
        let own = tooltip.map(own_shown);
        let Some(pinned) = self.pin_in_card() else {
            return vec![self.card_fill(card.body, own.as_ref(), columns, palette, size, measure)];
        };
        let pin = pinned.shown();
        let mut paints =
            vec![self.card_fill(card.body, Some(&pin), columns, palette, size, measure)];
        if let Some(short) = card.short {
            paints.push(self.card_fill(short, own.as_ref(), columns, palette, size, measure));
        }
        paints
    }

    /// The pin laid out beside its row, in the pinned panel role; empty when its row is gone.
    fn pin_paint(
        &self,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<TooltipPaint> {
        let Some(pinned) = &self.pinned else {
            return Vec::new();
        };
        let Some((index, item)) = self.pinned_item(pinned, size) else {
            return Vec::new();
        };
        let mut paints = tooltip::place(
            item,
            side_of(columns.column_of[index]),
            &[pinned.shown()],
            size,
            measure,
            palette,
        );
        for paint in &mut paints {
            paint.role = PaintRole::PinnedPanel;
        }
        paints
    }

    /// The list index and the item rect of the pinned row, moved vertically into its list's band
    /// when the row is scrolled out of view.
    fn pinned_item(&self, pinned: &Pinned, size: [f32; 2]) -> Option<(usize, Rect)> {
        let (index, list) = list_by_id(&self.data.lists, pinned.list)?;
        let row = list.rows.get(pinned.row)?;
        let columns = self.columns(size);
        let area = &columns.areas[index];
        let (left, width) = (area.left(), area.width());
        let (item, band) = if list.layout.is_slots() {
            let (_, place) = list.layout.slot_named(row.slot?)?;
            (
                self.cell_box(index, &place.cell, &columns),
                self.slots_band(index, &columns),
            )
        } else if list.layout.is_grid() {
            (
                self.cell_box(index, row.cell.as_ref()?, &columns),
                self.grid_band(index, &columns),
            )
        } else {
            let top = area.top()
                + ROW_HEIGHT * (pinned.row as f32 - self.views[index].scroll.get() as f32);
            (
                rect_of([left, top], [left + width, top + ROW_HEIGHT]),
                area.body,
            )
        };
        let height = item.max[1] - item.min[1];
        let top = item.min[1].min(band.max[1] - height).max(band.min[1]);
        Some((
            index,
            rect_of([item.min[0], top], [item.max[0], top + height]),
        ))
    }

    /// The focused row and the rect of its item in view, as the focused row's tooltips go beside
    /// it; `None` when the focused list has no row there or it is scrolled out of view.
    fn focused_item(&self, size: [f32; 2]) -> Option<(Rect, &ListRow<A>)> {
        let index = self.focus;
        let list = self.data.lists.get(index)?;
        let columns = self.columns(size);
        if columns.covered[index] {
            return None;
        }
        let row_at = self.focus_row(index)?;
        let row = &list.rows[row_at];
        let view = &self.views[index];
        let area = &columns.areas[index];
        let at = self.item_box(index, row_at, &columns);
        let (mut left, mut width) = (area.left(), area.width());
        if self.data.frame.is_some() && (list.layout.is_slots() || list.layout.is_grid()) {
            (left, width) = (at.min[0], at.max[0] - at.min[0]);
        }
        let centre = if list.layout.is_slots() {
            self.focused_place(index)?;
            crosses(at, self.slots_band(index, &columns))
                .then(|| at.min[1].max(area.top()) + ROW_HEIGHT / 2.0)
        } else if list.layout.is_grid() {
            row.cell.as_ref().and_then(|_| {
                crosses(at, self.grid_band(index, &columns))
                    .then(|| at.min[1].max(area.top()) + ROW_HEIGHT / 2.0)
            })
        } else {
            self.visible(index, &columns)
                .contains(&view.focus)
                .then(|| {
                    area.top()
                        + ROW_HEIGHT * (view.focus - view.scroll.get()) as f32
                        + ROW_HEIGHT / 2.0
                })
        };
        let centre = centre?;
        let item = rect_of(
            [left, centre - ROW_HEIGHT / 2.0],
            [left + width, centre + ROW_HEIGHT / 2.0],
        );
        Some((item, row))
    }

    /// The focused row's own tooltip and its compared one beyond it.
    fn focused_paint(
        &self,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<TooltipPaint> {
        let Some((item, row)) = self.focused_item(size) else {
            return Vec::new();
        };
        let own = row
            .tooltip
            .as_ref()
            .filter(|_| columns.card.is_none())
            .map(own_shown);
        let compared = row.compared.as_ref().map(compared_shown);
        let tips: Vec<Shown<'_>> = own.into_iter().chain(compared).collect();
        let side = side_of(columns.column_of[self.focus]);
        tooltip::place(item, side, &tips, size, measure, palette)
    }
}

/// A row's own tooltip as laid out nearest its item, or on the card.
pub(super) fn own_shown(tooltip: &Tooltip) -> Shown<'_> {
    Shown {
        role: Role::Inner,
        caption: None,
        tooltip,
    }
}

/// The side of list `index` its tooltips go to first: left of the first list, right of the others.
fn side_of(index: usize) -> Side {
    if index == 0 { Side::Left } else { Side::Right }
}

/// A compared tooltip as laid out beyond the row's own.
fn compared_shown(compared: &Compared) -> Shown<'_> {
    Shown {
        role: Role::Compared,
        caption: Some(&compared.caption),
        tooltip: &compared.tooltip,
    }
}

impl Pinned {
    /// The pin's tooltip as laid out beside its row.
    fn shown(&self) -> Shown<'_> {
        Shown {
            role: Role::Inner,
            caption: self.caption.as_deref(),
            tooltip: &self.tooltip,
        }
    }
}

impl<A: PartialEq> OpenLists<A> {
    /// Pins `pin`, replacing any pin; does nothing when its list holds no row with its item.
    pub(crate) fn pin(&mut self, pin: Pin<A>) {
        let Some((_, list)) = list_by_id(&self.data.lists, pin.at.list) else {
            return;
        };
        let Some(row) = list.rows.iter().position(|row| row.item == pin.at.item) else {
            return;
        };
        self.pinned = Some(Pinned {
            list: pin.at.list,
            row,
            caption: pin.caption,
            tooltip: pin.tooltip,
            rect: Cell::new(None),
        });
    }
}

#[cfg(test)]
mod tests {
    use moho_input::key::Key;

    use super::super::fixtures::{
        CELL, COLOR, FOCUS, GEAR_SLOTS_LEFT, SIZE, TOP, UNEQUIP, acting, action_picked, box_of,
        cell_of, corner_text, find, gcell, gear_stack_with, grid_list, in_slot, is_shown, list,
        marked, marked_cells, marker_box, moves, on_grid, over, over_cell, over_slot, press,
        presses, row, row_y, rows_named, shape, stack_of, tip_texts, unequip, unload, y_of,
    };
    use super::super::{Corners, GridCell, ListRow, PaintRole, SETTING_SIZE, Tooltip};
    use crate::menu::MenuStack;
    use crate::text::{Anchor, ScreenText};
    #[test]
    fn only_the_focused_rows_tooltip_is_drawn_outside_its_list() {
        const TIPS: [&str; 4] = [
            "Clean cloth.\nStops bleeding.",
            "Loose rifle rounds.",
            "Semi-auto.\nNeeds rounds.",
            "Water.",
        ];
        let mut stack = stack_of(vec![
            list(
                0,
                "Carried",
                vec![
                    row("Bandage", Some(3), Some(TIPS[0]), 1),
                    row("Rounds", Some(60), Some(TIPS[1]), 2),
                    row("Note", None, None, 3),
                ],
            ),
            list(
                1,
                "Container",
                vec![
                    row("Rifle", Some(1), Some(TIPS[2]), 4),
                    row("Flask", Some(1), Some(TIPS[3]), 5),
                ],
            ),
        ]);
        let tips = |stack: &MenuStack<u32>| -> Vec<(String, Anchor, [f32; 2])> {
            tip_texts(stack)
                .into_iter()
                .filter(|t| {
                    TIPS.iter()
                        .any(|tip| tip.lines().next() == Some(t.text.as_str()))
                })
                .inspect(|t| {
                    assert!(
                        [
                            PaintRole::Text,
                            PaintRole::TextFocused,
                            PaintRole::TextWarning
                        ]
                        .map(PaintRole::default_color)
                        .contains(&t.color),
                        "{t:?}"
                    );
                })
                .map(|t| (t.text, t.anchor, t.offset))
                .collect()
        };
        let left_of_first = |row: usize, tip: &str| {
            (
                tip.lines().next().unwrap_or_default().to_owned(),
                Anchor::Right,
                [288.0 - 16.0 - 1280.0, row_y(row) - 360.0],
            )
        };
        let right_of_last = |row: usize, tip: &str| {
            (
                tip.lines().next().unwrap_or_default().to_owned(),
                Anchor::Left,
                [992.0 + 16.0, row_y(row) - 360.0],
            )
        };

        let on_bandage = tips(&stack);
        press(&mut stack, Key::ArrowDown);
        let on_rounds = tips(&stack);
        press(&mut stack, Key::ArrowDown);
        let on_note = tips(&stack);
        press(&mut stack, Key::ArrowRight);
        let on_rifle = tips(&stack);
        press(&mut stack, Key::ArrowDown);
        let on_flask = tips(&stack);
        stack.hover(over(0, 2, 1), SIZE);
        let hovering_rounds = tips(&stack);

        assert_eq!(on_bandage, [left_of_first(0, TIPS[0])]);
        assert_eq!(on_rounds, [left_of_first(1, TIPS[1])]);
        assert_eq!(on_note, []);
        assert_eq!(on_rifle, [right_of_last(0, TIPS[2])]);
        assert_eq!(on_flask, [right_of_last(1, TIPS[3])]);
        assert_eq!(hovering_rounds, [left_of_first(1, TIPS[1])]);
    }

    #[test]
    fn a_middle_lists_tooltip_grows_right_from_its_own_edge() {
        let stack = {
            let mut stack = stack_of(vec![
                list(1, "A", rows_named("a", 1, 1)),
                list(2, "B", vec![row("b", None, Some("Middle"), 2)]),
                list(3, "C", rows_named("c", 1, 3)),
            ]);
            press(&mut stack, Key::ArrowRight);
            stack
        };

        let texts = tip_texts(&stack);

        let tip = find(&texts, "Middle");
        assert_eq!(tip.anchor, Anchor::Left);
        assert_eq!(tip.offset, [800.0 + 16.0, row_y(0) - 360.0]);
    }

    #[test]
    fn a_focused_empty_list_draws_no_tooltip_and_enter_with_nothing_held_requests_nothing() {
        let mut stack = stack_of(vec![
            list(1, "Empty", Vec::new()),
            list(
                2,
                "Container",
                vec![row("Rifle", Some(1), Some("Semi-auto."), 4)],
            ),
        ]);

        let on_empty = stack.texts(SIZE);
        let tips_on_empty = tip_texts(&stack);
        for key in [Key::Enter, Key::ArrowUp, Key::ArrowDown] {
            press(&mut stack, key);
        }
        stack.click(over(0, 2, 0), SIZE, false);
        stack.right_click(over(0, 2, 0), SIZE);
        stack.scroll(3.0, [0.0, 0.0], SIZE);
        let after_keys = (moves(&mut stack), marked(&stack), tip_texts(&stack));
        press(&mut stack, Key::ArrowRight);
        let on_rifle = tip_texts(&stack);
        press(&mut stack, Key::ArrowLeft);
        let back_on_empty = tip_texts(&stack);
        press(&mut stack, Key::Enter);

        assert!(!is_shown(&tips_on_empty, "Semi-auto."));
        assert!(
            is_shown(&on_empty, "Empty"),
            "an empty list keeps its title"
        );
        assert_eq!(after_keys.0, []);
        assert_eq!(after_keys.1, Vec::<String>::new());
        assert!(!is_shown(&after_keys.2, "Semi-auto."));
        assert!(is_shown(&on_rifle, "Semi-auto."));
        assert!(!is_shown(&back_on_empty, "Semi-auto."));
        assert_eq!(moves(&mut stack), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn actions_draw_left_of_the_first_list_and_right_of_others_and_hide_the_tooltip() {
        let three = || {
            stack_of(
                [("a", 1), ("b", 2), ("c", 3)]
                    .map(|(name, item)| {
                        list(
                            item,
                            name,
                            vec![acting(
                                row(name, None, Some(&format!("tip {name}")), item),
                                vec![unload()],
                            )],
                        )
                    })
                    .to_vec(),
            )
        };
        let places = [
            (Anchor::Right, -1200.0, "tip a"),
            (Anchor::Left, 816.0, "tip b"),
            (Anchor::Left, 1200.0, "tip c"),
        ];

        for (at, (anchor, x, tip)) in places.into_iter().enumerate() {
            let mut stack = three();
            presses(&mut stack, Key::ArrowRight, at);
            let closed = tip_texts(&stack);
            press(&mut stack, Key::Space);
            let open = stack.texts(SIZE);
            let open_tips = tip_texts(&stack);
            press(&mut stack, Key::Escape);
            let again = tip_texts(&stack);

            assert!(is_shown(&closed, tip), "{tip} shows while closed");
            assert_eq!(
                shape(&open, "Unload"),
                (anchor, [x, row_y(0) - 360.0], 18.0, FOCUS),
                "list {at}"
            );
            assert!(!is_shown(&open_tips, tip), "{tip} is hidden while open");
            assert!(is_shown(&again, tip), "{tip} returns when closed");
        }
    }

    #[test]
    fn hovering_a_cell_shows_its_tooltip_beside_its_grid() {
        // Two 8-column grids at 48 points: 832 wide with the gap, so they start at 224 and 672.
        let tipped = |label: &str, item: u32, cell: GridCell, tip: &str| ListRow {
            tooltip: Some(tip.into()),
            ..on_grid(label, item, cell)
        };
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![tipped("Bandage", 1, gcell(2, 1, 1, 1), "Stops bleeding.")],
            ),
            grid_list(
                2,
                "Crate",
                8,
                vec![tipped("Rifle", 2, gcell(0, 0, 2, 1), "Loaded.")],
            ),
        ]);

        stack.hover(over_cell(224.0, CELL, 2, 1), SIZE);
        let on_the_bandage = tip_texts(&stack);
        stack.hover(over_cell(672.0, CELL, 1, 0), SIZE);
        let on_the_rifle = tip_texts(&stack);

        let tip = find(&on_the_bandage, "Stops bleeding.");
        assert_eq!(
            (tip.anchor, tip.offset[0]),
            (Anchor::Right, 224.0 - 16.0 - SIZE[0])
        );
        let item_top = TOP + CELL;
        assert!(
            (item_top..=item_top + CELL).contains(&y_of(tip)),
            "the tooltip is level with the item: {}",
            y_of(tip)
        );
        assert!(!is_shown(&on_the_bandage, "Loaded."));
        let tip = find(&on_the_rifle, "Loaded.");
        assert_eq!(
            (tip.anchor, tip.offset[0]),
            (Anchor::Left, 672.0 + 384.0 + 16.0)
        );
        assert!(
            (TOP..=TOP + CELL).contains(&y_of(tip)),
            "the tooltip is level with the item: {}",
            y_of(tip)
        );
        assert!(!is_shown(&on_the_rifle, "Stops bleeding."));
    }

    #[test]
    fn a_release_over_a_tooltip_counts_as_outside_and_cancels() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![ListRow {
                    tooltip: Some("Stops bleeding.".into()),
                    ..on_grid("Bandage", 1, gcell(2, 1, 1, 1))
                }],
            ),
            grid_list(2, "Crate", 8, vec![]),
        ]);
        stack.click(over_cell(224.0, CELL, 2, 1), SIZE, false);
        let tooltip_shown = is_shown(&tip_texts(&stack), "Stops bleeding.");

        stack.left_release([150.0, TOP + CELL + 24.0], SIZE);

        assert!(tooltip_shown, "the tooltip is beside the grid");
        assert_eq!(super::super::fixtures::quiet(stack.take_events()), []);
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
        assert_eq!(marker_box(&stack), None);
    }

    #[test]
    fn a_full_slot_shows_label_corners_tooltip_and_opens_actions() {
        let corners = Corners {
            top_left: corner_text("A", [255, 220, 0, 255]),
            bottom_right: corner_text("x2", [255, 255, 255, 255]),
            ..Corners::default()
        };
        let carbine = ListRow {
            tooltip: Some("Short barrel.".into()),
            actions: vec![unequip()],
            corners: corners.clone(),
            ..in_slot("Carbine", 11, 2)
        };
        let mut stack = gear_stack_with(vec![carbine]);

        stack.hover(over_slot(0, 1), SIZE);
        let slot = cell_of(&stack, "Carbine");
        let tipped = tip_texts(&stack);
        press(&mut stack, Key::Space);
        let open = stack.texts(SIZE);
        let open_tips = tip_texts(&stack);
        press(&mut stack, Key::Enter);

        assert_eq!(slot.rect, box_of(GEAR_SLOTS_LEFT, CELL, &gcell(0, 1, 1, 1)));
        assert_eq!((slot.color, slot.text_color), (FOCUS, FOCUS));
        assert_eq!(slot.corners, corners);
        let tip = find(&tipped, "Short barrel.");
        assert_eq!(
            (tip.anchor, tip.offset[0]),
            (Anchor::Left, GEAR_SLOTS_LEFT + 144.0 + 16.0),
            "the tooltip is beside the panel"
        );
        assert!(
            (TOP + CELL..=TOP + 2.0 * CELL).contains(&y_of(tip)),
            "the tooltip is level with the slot: {}",
            y_of(tip)
        );
        assert!(is_shown(&open, "Unequip"), "Space opens the actions");
        assert!(
            !is_shown(&open_tips, "Short barrel."),
            "they take the tooltip's place"
        );
        assert_eq!(stack.take_events(), [action_picked(UNEQUIP, 11, 40, None)]);
    }
    mod tooltips {
        use super::*;
        use crate::tooltip::{Compared, TooltipPaint};

        const TIP_SIZE: f32 = SETTING_SIZE;
        const TEXT: [u8; 4] = PaintRole::TooltipText.default_color();
        const CAPTION: [u8; 4] = PaintRole::TooltipCaption.default_color();

        /// A fixed-advance stand-in for the shell's text measure: 10 points a character.
        fn ten(text: &str, _size: f32) -> f32 {
            text.chars().count() as f32 * 10.0
        }

        fn shown(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
            stack.tooltips(SIZE, &ten)
        }

        fn lines(paint: &TooltipPaint) -> Vec<&str> {
            paint.texts.iter().map(|text| text.text.as_str()).collect()
        }

        fn versus(caption: &str, tip: &str) -> Option<Compared> {
            Some(Compared {
                caption: caption.to_owned(),
                tooltip: tip.into(),
            })
        }

        fn tipped(row: ListRow<u32>, tip: &str, compared: Option<Compared>) -> ListRow<u32> {
            ListRow {
                tooltip: Some(tip.into()),
                compared,
                ..row
            }
        }

        /// A grid at 224 (cells 48 points) with a bandage at column 2 and a plain item at column 4
        /// of row 1, beside an empty crate grid.
        fn bandage_stack(bandage: ListRow<u32>) -> MenuStack<u32> {
            stack_of(vec![
                grid_list(
                    1,
                    "Inventory",
                    8,
                    vec![
                        ListRow {
                            cell: Some(gcell(2, 1, 1, 1)),
                            ..bandage
                        },
                        on_grid("Stone", 2, gcell(4, 1, 1, 1)),
                    ],
                ),
                grid_list(2, "Crate", 8, vec![]),
            ])
        }

        fn on_bandage() -> [f32; 2] {
            over_cell(224.0, CELL, 2, 1)
        }

        fn on_stone() -> [f32; 2] {
            over_cell(224.0, CELL, 4, 1)
        }

        fn bandage(compared: Option<Compared>) -> ListRow<u32> {
            tipped(row("Bandage", None, None, 1), "Stops bleeding.", compared)
        }

        #[test]
        fn hovering_a_cell_with_a_compared_tooltip_shows_both() {
            let short = tipped(
                row("Bandage", None, None, 1),
                "Wrap",
                versus("Worn", "Gauze"),
            );
            let mut stack = bandage_stack(short);

            stack.hover(on_bandage(), SIZE);
            let both = shown(&stack);

            assert_eq!(both.len(), 2, "the cell's tooltip and the compared one");
            assert_eq!(lines(&both[0]), ["Wrap"]);
            assert_eq!(lines(&both[1]), ["Worn", "Gauze"], "headed by the caption");
            let own = &both[0].texts[0];
            assert_eq!(
                (own.anchor, own.offset[0]),
                (Anchor::Right, 224.0 - 16.0 - SIZE[0]),
                "the cell's own tooltip is where it was, left of the first list"
            );
            let item_top = TOP + CELL;
            assert!(
                (item_top..=item_top + CELL).contains(&y_of(own)),
                "level with the cell: {}",
                y_of(own)
            );
            let caption = &both[1].texts[0];
            assert_eq!(caption.color, CAPTION);
            assert_eq!(both[1].texts[1].color, TEXT);
            assert_eq!(caption.anchor, Anchor::Right);
            assert_eq!(y_of(caption), y_of(own), "the first lines are level");
            assert!(
                caption.offset[0] + SIZE[0] <= both[0].panel.min[0],
                "the compared tooltip is beyond the cell's, away from the list: {caption:?} {:?}",
                both[0].panel
            );
            assert!(both[1].panel.max[0] <= both[0].panel.min[0]);
        }

        #[test]
        fn a_pair_too_wide_for_the_left_of_the_first_list_goes_right_of_the_cell() {
            let mut stack = bandage_stack(bandage(versus("Equipped (primary)", "Gauze")));

            stack.hover(on_bandage(), SIZE);
            let both = shown(&stack);

            assert_eq!(both.len(), 2);
            assert_eq!(lines(&both[0]), ["Stops bleeding."]);
            assert_eq!(lines(&both[1]), ["Equipped (primary)", "Gauze"]);
            let own = &both[0].texts[0];
            let grid_right = 224.0 + 8.0 * CELL;
            assert_eq!(
                (own.anchor, own.offset[0]),
                (Anchor::Left, grid_right + 16.0),
                "both go to the other side of the grid, the row's own first"
            );
            let caption = &both[1].texts[0];
            assert_eq!(caption.anchor, Anchor::Left);
            assert!(
                caption.offset[0] >= both[0].panel.max[0],
                "the compared tooltip is beyond the row's own, away from the cell"
            );
            assert!(both[0].panel.max[0] <= both[1].panel.min[0]);
            assert_eq!(y_of(caption), y_of(own), "the first lines are level");
            for paint in &both {
                assert!(paint.panel.min[0] >= 0.0 && paint.panel.max[0] <= SIZE[0]);
            }
        }

        #[test]
        fn a_multi_line_tooltip_draws_every_line_of_the_focused_row_only() {
            let mut stack = stack_of(vec![
                list(
                    0,
                    "Carried",
                    vec![
                        row("Bandage", None, Some("Clean cloth.\nStops bleeding."), 1),
                        row("Rounds", None, Some("Loose rounds."), 2),
                    ],
                ),
                list(1, "Container", rows_named("c", 1, 10)),
            ]);

            let on_bandage = shown(&stack);
            press(&mut stack, Key::ArrowDown);
            let on_rounds = shown(&stack);

            assert_eq!(on_bandage.len(), 1);
            let texts = &on_bandage[0].texts;
            assert_eq!(
                texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
                ["Clean cloth.", "Stops bleeding."]
            );
            assert_eq!(texts[0].offset, [288.0 - 16.0 - SIZE[0], row_y(0) - 360.0]);
            assert_eq!(
                (texts[1].anchor, texts[1].offset[0]),
                (texts[0].anchor, texts[0].offset[0])
            );
            assert_eq!(texts[1].offset[1] - texts[0].offset[1], 24.0);
            assert_eq!(lines(&on_rounds[0]), ["Loose rounds."]);
            assert_eq!(on_rounds.len(), 1);
        }

        #[test]
        fn a_tooltip_with_no_parts_and_no_compared_one_shows_nothing() {
            let empty = ListRow {
                tooltip: Some(Tooltip::default()),
                ..row("Bandage", None, None, 1)
            };
            let mut stack = bandage_stack(empty);

            stack.hover(on_bandage(), SIZE);

            assert_eq!(shown(&stack), [], "no empty panel");
        }

        #[test]
        fn a_slots_row_with_a_tooltip_with_no_parts_shows_nothing() {
            let empty = ListRow {
                tooltip: Some(Tooltip::default()),
                ..in_slot("Carbine", 11, 2)
            };
            let mut stack = gear_stack_with(vec![empty]);

            stack.hover(over_slot(0, 1), SIZE);

            assert_eq!(shown(&stack), []);
        }

        #[test]
        fn a_cell_without_a_compared_tooltip_shows_only_its_own() {
            let mut stack = bandage_stack(bandage(None));

            stack.hover(on_bandage(), SIZE);
            let only = shown(&stack);

            assert_eq!(only.len(), 1);
            assert_eq!(lines(&only[0]), ["Stops bleeding."]);
        }

        #[test]
        fn moving_focus_or_opening_actions_hides_both_tooltips() {
            let with_actions = acting(
                bandage(versus("Equipped (primary)", "Gauze")),
                vec![unload()],
            );
            let mut stack = bandage_stack(with_actions);

            stack.hover(on_bandage(), SIZE);
            let on_it = shown(&stack).len();
            stack.hover([0.0, 0.0], SIZE);
            let pointer_in_empty_space = shown(&stack).len();
            stack.hover(on_stone(), SIZE);
            let on_a_plain_cell = shown(&stack);
            stack.hover(on_bandage(), SIZE);
            press(&mut stack, Key::ArrowRight);
            let moved_by_key = shown(&stack);
            stack.hover(on_bandage(), SIZE);
            let back = shown(&stack).len();
            press(&mut stack, Key::Space);
            let with_actions_open = shown(&stack);

            assert_eq!(on_it, 2);
            assert_eq!(
                pointer_in_empty_space, 2,
                "the focus stays, so the tooltips do"
            );
            assert_eq!(on_a_plain_cell, []);
            assert_eq!(moved_by_key, []);
            assert_eq!(back, 2);
            assert_eq!(with_actions_open, []);
        }

        #[test]
        fn a_one_line_tooltip_draws_its_text_where_it_did() {
            let mut stack = stack_of(vec![
                list(
                    0,
                    "Carried",
                    vec![
                        row("Bandage", Some(3), Some("Clean cloth."), 1),
                        row("Rounds", Some(60), None, 2),
                    ],
                ),
                list(
                    1,
                    "Container",
                    vec![
                        row("Rifle", Some(1), None, 3),
                        row("Flask", Some(1), Some("Water."), 4),
                    ],
                ),
            ]);
            let text = |text: &str, anchor, x, row: usize| ScreenText {
                text: text.to_owned(),
                anchor,
                offset: [x, row_y(row) - 360.0],
                size: TIP_SIZE,
                color: COLOR,
                clip: None,
            };

            let on_bandage = shown(&stack);
            press(&mut stack, Key::ArrowRight);
            press(&mut stack, Key::ArrowDown);
            let on_flask = shown(&stack);

            assert_eq!(on_bandage.len(), 1);
            assert_eq!(
                on_bandage[0].texts,
                [text(
                    "Clean cloth.",
                    Anchor::Right,
                    288.0 - 16.0 - SIZE[0],
                    0
                )]
            );
            assert_eq!(on_flask.len(), 1);
            assert_eq!(
                on_flask[0].texts,
                [text("Water.", Anchor::Left, 992.0 + 16.0, 1)]
            );
        }

        #[test]
        fn a_compared_tooltip_with_bars_sits_beside_the_rows_own() {
            use crate::tooltip::{BarSpan, Fraction, StatBar, TooltipPart};

            let fraction = |value| Fraction::new(value).expect("a value in 0 to 1");
            let damage = |label: &str, value| StatBar {
                label: label.to_owned(),
                value: fraction(value),
                spans: vec![BarSpan {
                    from: fraction(0.2),
                    to: fraction(0.4),
                    role: PaintRole::StatBetter,
                }],
                text: None,
                marks: Vec::new(),
            };
            let own = Tooltip {
                parts: vec![
                    TooltipPart::Text("Wrap".to_owned()),
                    TooltipPart::Bar(damage("Damage", 0.6)),
                ],
            };
            let worn = Compared {
                caption: "Worn".to_owned(),
                tooltip: Tooltip {
                    parts: vec![TooltipPart::Bar(damage("Damage", 0.3))],
                },
            };
            let mut stack = bandage_stack(ListRow {
                tooltip: Some(own),
                compared: Some(worn),
                ..row("Bandage", None, None, 1)
            });

            stack.hover(on_bandage(), SIZE);
            let both = shown(&stack);

            assert_eq!(both.len(), 2, "the cell's tooltip and the compared one");
            assert_eq!(
                (both[0].bars.len(), both[1].bars.len()),
                (1, 1),
                "a bar in each"
            );
            assert_eq!(lines(&both[1]), ["Worn", "Damage"], "headed by the caption");
            assert!(
                both[0].panel.max[0] <= both[1].panel.min[0],
                "the pair is too wide for the left of the grid, so the compared tooltip is beyond the cell's own on the right"
            );
            let track_y = |paint: &TooltipPaint| {
                let track = paint.bars[0].track.rect;
                (track.min[1] + track.max[1]) / 2.0
            };
            assert!(
                (track_y(&both[0]) - track_y(&both[1])).abs() < 1e-3,
                "the second lines are level: {} and {}",
                track_y(&both[0]),
                track_y(&both[1])
            );
            for paint in &both {
                let bar = &paint.bars[0];
                for rect in [bar.track.rect, bar.fill.rect, bar.spans[0].rect] {
                    assert!(
                        paint.panel.min[0] <= rect.min[0]
                            && rect.max[0] <= paint.panel.max[0]
                            && paint.panel.min[1] <= rect.min[1]
                            && rect.max[1] <= paint.panel.max[1],
                        "{rect:?} is on its own panel {:?}",
                        paint.panel
                    );
                }
            }
        }

        #[test]
        fn a_row_with_only_a_compared_tooltip_shows_it_in_the_inner_place() {
            let only_compared = ListRow {
                compared: versus("Equipped", "Gauze"),
                ..row("Bandage", None, None, 1)
            };
            let stack = stack_of(vec![
                list(0, "Carried", vec![only_compared]),
                list(1, "Container", rows_named("c", 1, 10)),
            ]);

            let one = shown(&stack);

            assert_eq!(one.len(), 1, "no gap for the missing tooltip");
            assert_eq!(lines(&one[0]), ["Equipped", "Gauze"]);
            let caption = &one[0].texts[0];
            assert_eq!(
                (caption.anchor, caption.offset),
                (Anchor::Right, [288.0 - 16.0 - SIZE[0], row_y(0) - 360.0]),
                "where a tooltip of the row's own would go"
            );
            assert_eq!(caption.color, CAPTION);
        }

        #[test]
        fn a_focused_slots_row_shows_its_compared_tooltip() {
            let carbine = tipped(
                in_slot("Carbine", 11, 2),
                "Short barrel.",
                versus("Equipped", "Pistol"),
            );
            let mut stack = gear_stack_with(vec![carbine]);

            stack.hover(over_slot(0, 1), SIZE);
            let both = shown(&stack);
            stack.hover(over_slot(1, 0), SIZE);
            let on_an_empty_slot = shown(&stack);

            assert_eq!(both.len(), 2);
            assert_eq!(lines(&both[0]), ["Short barrel."]);
            assert_eq!(lines(&both[1]), ["Equipped", "Pistol"]);
            let own = &both[0].texts[0];
            assert_eq!(
                (own.anchor, own.offset[0]),
                (Anchor::Left, GEAR_SLOTS_LEFT + 144.0 + 16.0),
                "beside the panel"
            );
            assert!(
                both[1].texts[0].offset[0] >= both[0].panel.max[0],
                "the compared tooltip is beyond the slot's own, away from the panel"
            );
            assert_eq!(on_an_empty_slot, [], "an empty slot has no row to show");
        }

        #[test]
        fn a_compared_tooltip_with_no_line_is_not_a_popup() {
            use crate::tooltip::TooltipPart;

            let blank = Compared {
                caption: String::new(),
                tooltip: Tooltip {
                    parts: vec![
                        TooltipPart::Text("\n".to_owned()),
                        TooltipPart::Values(vec![]),
                    ],
                },
            };
            let mut stack = bandage_stack(ListRow {
                tooltip: None,
                compared: Some(blank),
                ..bandage(None)
            });

            stack.hover(on_bandage(), SIZE);
            let drawn = shown(&stack);

            assert_eq!(drawn, [], "no panel is painted");
            assert_eq!(stack.popup(), None, "so no popup is reported");
        }

        #[test]
        fn a_pin_that_paints_nothing_does_not_hide_the_focused_rows_tooltips() {
            use crate::lists::{ListId, Pin, Popup, RowRef};

            let mut stack = bandage_stack(bandage(versus("Worn", "Gauze")));
            stack.pin_tooltip(Pin {
                at: RowRef {
                    item: 1,
                    list: ListId(1),
                },
                caption: Some(String::new()),
                tooltip: "".into(),
            });

            stack.hover(on_bandage(), SIZE);
            let drawn = shown(&stack);

            assert_eq!(drawn.len(), 2, "the row's own tooltip and the compared one");
            assert_eq!(lines(&drawn[0]), ["Stops bleeding."]);
            assert_eq!(lines(&drawn[1]), ["Worn", "Gauze"]);
            assert_eq!(stack.popup(), Some(Popup::Compared));
        }
    }
}
