use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};

use super::columns::Part;
use super::grid::{self, Direction};
use super::prompts::card_rect;
use super::slots;
use super::{
    GridCell, GridPos, Marker, MenuEvent, OpenLists, Place, RowRef, SlotId, SlotPlace, inside,
    last_index, max_scroll, row_in_slot, wheel, wrap,
};

impl<A> OpenLists<A> {
    /// The columns of the focused grid and its rows, or `None` if the focused list is not a grid.
    pub(super) fn focused_grid_extent(&self) -> Option<(u32, u32)> {
        let list = self.data.lists.get(self.focus)?;
        let width = list.layout.grid_width()?;
        let columns = self.columns(self.size.get());
        Some((width, self.grid_rows(self.focus, &columns)))
    }

    /// The focused row of the focused list; `None` when that list is empty.
    pub(crate) fn focused_row(&self) -> Option<RowRef<A>>
    where
        A: Clone,
    {
        let list = self.data.lists.get(self.focus)?;
        let row = &list.rows[self.focus_row(self.focus)?];
        Some(RowRef {
            item: row.item.clone(),
            list: list.id,
        })
    }

    /// The focused row of list `index`: on a slots panel the row in the focused slot, if any.
    pub(super) fn focus_row(&self, index: usize) -> Option<usize> {
        if index == self.focus && self.header_has_focus() {
            return None;
        }
        let list = self.data.lists.get(index)?;
        let focus = self.views.get(index)?.focus;
        if list.layout.is_slots() {
            return row_in_slot(list, self.focused_place(index)?.id);
        }
        (focus < list.rows.len()).then_some(focus)
    }

    /// The focused slot of list `index`, if it is a slots panel with one.
    pub(super) fn focused_place(&self, index: usize) -> Option<&SlotPlace> {
        self.data
            .lists
            .get(index)?
            .layout
            .slot_at(self.views.get(index)?.focus)
    }

    /// The id of the focused slot of list `index`, if it is a slots panel with one.
    fn focused_slot(&self, index: usize) -> Option<SlotId> {
        Some(self.focused_place(index)?.id)
    }

    /// Focuses slot `slot` of slots list `list`, empty or not.
    fn set_focus_slot(&mut self, list: usize, slot: usize) {
        self.focus = list;
        let view = &mut self.views[list];
        view.focus = slot;
        view.reveal.set(true);
        self.note_focus();
    }

    /// Focuses row `row` of list `list`; on a slots panel, the slot the row sits in.
    pub(super) fn set_focus(&mut self, list: usize, row: usize) {
        let focus = if self.data.lists[list].layout.is_slots() {
            let id = self.data.lists[list].rows.get(row).and_then(|row| row.slot);
            id.and_then(|id| self.data.lists[list].layout.slot_named(id))
                .map(|(at, _)| at)
        } else {
            Some(row)
        };
        self.focus = list;
        let view = &mut self.views[list];
        if let Some(focus) = focus {
            view.focus = focus;
        }
        view.reveal.set(true);
        self.note_focus();
    }

    /// Focuses the row under `point`; a point over no row keeps the focus. While an item is held
    /// to move, a point over a grid cell also focuses that grid and moves the place marker there.
    pub(crate) fn hover(&mut self, point: [f32; 2], size: [f32; 2]) {
        if self.actions.is_some() {
            if let Some(at) = self.action_at(point, size)
                && let Some(open) = &mut self.actions
            {
                open.focus = at;
            }
            return;
        }
        if self.hover_header(point, size) {
            return;
        }
        if self.on_pin(point) {
            return;
        }
        self.promote_grab(point);
        let Some(hit) = self.hit(point, size) else {
            return;
        };
        if let Some((slot, _)) = hit.slot {
            self.set_focus_slot(hit.list, slot);
        } else if let Some(row) = hit.row {
            self.set_focus(hit.list, row);
        }
        if self.holding_to_move()
            && let Some(at) = hit.at
        {
            if hit.row.is_none() {
                self.set_focus_list(hit.list);
            }
            self.marker = Marker {
                at: self.grab.map_or(at, |grab| at.back_by(grab.offset)),
                aim: at,
            };
            self.views[hit.list].reveal.set(true);
        }
    }

    /// Pointing at the header of a list that can take the focus focuses it; pointing at the
    /// Details card gives the focus back to the rows. Whether `point` did either.
    fn hover_header(&mut self, point: [f32; 2], size: [f32; 2]) -> bool {
        if (self.data.prompts.is_empty() && self.tab_boxes.borrow().is_empty())
            || self.under_floating_pin(point)
        {
            return false;
        }
        self.settle_all(size);
        let columns = self.columns(size);
        if let Some((index, tab)) = self.tab_under(point)
            && !columns.covered[index]
            && self.header_can_focus(index)
        {
            self.enter_header(index);
            self.set_tab_focus(tab);
            return true;
        }
        let over = (0..self.data.lists.len()).find(|&index| {
            !columns.covered[index]
                && inside(columns.areas[index].title, point)
                && self.header_can_focus(index)
        });
        if let Some(index) = over {
            self.enter_header(index);
            return true;
        }
        if self.header_focus && card_rect(&columns).is_some_and(|card| inside(card, point)) {
            self.header_focus = false;
            return true;
        }
        false
    }

    /// Focuses list `index`, keeping its focused row.
    pub(super) fn set_focus_list(&mut self, index: usize) {
        self.focus = index;
        self.reset_tab_focus();
        self.views[index].reveal.set(true);
        self.note_focus();
    }

    /// Scrolls the list under `point` on a window `size` points across, else the focused list, by
    /// `rows` rows, keeping a fractional remainder.
    pub(crate) fn scroll(&mut self, rows: f32, point: [f32; 2], size: [f32; 2]) {
        if self.actions.is_some() {
            return;
        }
        let index = self.hit(point, size).map_or(self.focus, |hit| hit.list);
        self.settle(index, size);
        let columns = self.columns(size);
        if columns.covered.get(index).copied().unwrap_or(false) {
            return;
        }
        let (Some(list), Some(view), Some(area)) = (
            self.data.lists.get(index),
            self.views.get_mut(index),
            columns.areas.get(index),
        ) else {
            return;
        };
        let last = max_scroll(list, area.height(), columns.pitch);
        let (scroll, remainder) = wheel(view.scroll.get(), view.remainder, rows, last);
        view.scroll.set(scroll);
        view.remainder = remainder;
    }
}

impl<A: Clone> OpenLists<A> {
    /// On a rows list Up and Down move the focus and wrap, and Left and Right switch list and
    /// wrap. On a grid an arrow jumps to the nearest item that way, or with an item held steps the
    /// place marker one cell; Up and Down never wrap or leave the grid, and Left or Right with no
    /// item (or, held, no cell) that way switches list. A non-repeat Enter picks up or places; a
    /// non-repeat Escape lets go of the held row or chooses the back action; a non-repeat right
    /// click lets go.
    pub(crate) fn on_key(&mut self, input: Input, repeat: bool) -> Option<MenuEvent<A>> {
        if self.actions.is_some() {
            return self.on_key_in_actions(input, repeat);
        }
        match input {
            Input::Key(Key::Space) if !repeat && self.held.is_none() => self.open_actions(),
            Input::Key(Key::ArrowDown) => return self.arrow_selecting(Direction::Down),
            Input::Key(Key::ArrowUp) => return self.arrow_selecting(Direction::Up),
            Input::Key(Key::ArrowLeft) => return self.arrow_selecting(Direction::Left),
            Input::Key(Key::ArrowRight) => return self.arrow_selecting(Direction::Right),
            Input::Key(Key::Enter) if !repeat => {
                let entered = self.enter_tab();
                if entered.is_taken() {
                    return entered.event();
                }
                let row = self.focus_row(self.focus);
                let at = if !self.holding_to_move() {
                    None
                } else if self.focused_grid_extent().is_some() {
                    Some(Place::Cell(self.marker.at))
                } else {
                    self.focused_slot(self.focus).map(Place::Slot)
                };
                return self.press_on(self.focus, row, at, Some(self.marker.aim));
            }
            Input::Key(Key::Escape) if !repeat => {
                self.grab = None;
                return if self.held.is_some() {
                    self.release();
                    None
                } else {
                    self.data.back.clone().map(MenuEvent::Chosen)
                };
            }
            Input::Mouse(MouseButton::Right) if !repeat => self.release(),
            _ => {}
        }
        None
    }

    /// An arrow key (see `arrow`), then, with nothing held, the focused row of the focused list is
    /// selected, or the selection clears when there is none.
    fn arrow_selecting(&mut self, direction: Direction) -> Option<MenuEvent<A>> {
        self.arrow(direction);
        if self.held.is_some() {
            return None;
        }
        let list = self.data.lists.get(self.focus)?;
        let row = self
            .focus_row(self.focus)
            .filter(|&row| !list.layout.is_grid() || list.rows[row].cell.is_some());
        self.select(row.map(|row| (self.focus, row)))
    }

    fn step_row(&mut self, forward: bool) {
        let Some(len) = self.data.lists.get(self.focus).map(|list| list.rows.len()) else {
            return;
        };
        if len > 0 {
            let view = &mut self.views[self.focus];
            view.focus = wrap(view.focus, len, forward);
            view.reveal.set(true);
            self.note_focus();
        }
    }

    /// The lists of each drawn column, top to bottom, left to right; a column with only the card
    /// holds none.
    fn column_lists(&self) -> Vec<Vec<usize>> {
        self.arranged()
            .into_iter()
            .map(|parts| {
                parts
                    .into_iter()
                    .filter_map(|part| match part {
                        Part::List(at) => Some(at),
                        Part::Card(_) => None,
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|lists| !lists.is_empty())
            .collect()
    }

    /// Focuses the first list of the next column that is not covered, wrapping at either end;
    /// the focus stays when there is none.
    fn step_list(&mut self, forward: bool) {
        let columns = self.column_lists();
        let Some(at) = columns.iter().position(|lists| lists.contains(&self.focus)) else {
            return;
        };
        let covered = self.covered_lists();
        let mut next = at;
        let mut found = false;
        for _ in 0..columns.len() {
            next = wrap(next, columns.len(), forward);
            if !covered[columns[next][0]] {
                found = true;
                break;
            }
        }
        if !found || (next == at && columns[at].len() > 1) {
            return;
        }
        self.focus_list(columns[next][0]);
    }

    /// Focuses list `index`; an item held to move takes the place marker onto it.
    fn focus_list(&mut self, index: usize) {
        self.set_focus_list(index);
        if self.holding_to_move() {
            self.enter_focused_list();
        }
    }

    /// The lists of the focused list's column, top to bottom.
    fn focus_column(&self) -> Vec<usize> {
        self.column_lists()
            .into_iter()
            .find(|lists| lists.contains(&self.focus))
            .unwrap_or_default()
    }

    /// The list above or below the focused one in `column`.
    fn beside_in(&self, column: &[usize], down: bool) -> Option<usize> {
        let at = column.iter().position(|list| *list == self.focus)?;
        if down {
            column.get(at + 1).copied()
        } else {
            column.get(at.checked_sub(1)?).copied()
        }
    }

    /// Focuses the list below (or above) the focused one in its column; false when there is none.
    fn cross_list(&mut self, down: bool) -> bool {
        let Some(next) = self.beside_in(&self.focus_column(), down) else {
            return false;
        };
        self.focus_list(next);
        true
    }

    /// Up or Down on a rows list that shares its column: past its last or first row the focus
    /// crosses to the list below or above, and does not wrap. False when the focus is not at that
    /// edge or the list is alone in its column, where the arrow steps a row as ever.
    fn cross_from_rows(&mut self, down: bool) -> bool {
        let len = self
            .data
            .lists
            .get(self.focus)
            .map_or(0, |list| list.rows.len());
        let focus = self.views.get(self.focus).map_or(0, |view| view.focus);
        let at_edge = if down { focus + 1 >= len } else { focus == 0 };
        let column = self.focus_column();
        if !at_edge || column.len() < 2 {
            return false;
        }
        if let Some(next) = self.beside_in(&column, down) {
            self.focus_list(next);
        }
        true
    }

    /// An arrow key. On a rows list Up and Down step the row and Left and Right the list. On a
    /// grid they jump to the nearest item, or with an item held to move step the place marker.
    fn arrow(&mut self, direction: Direction) {
        if self.header_has_focus() {
            self.arrow_from_header(direction);
            return;
        }
        if self
            .covered_lists()
            .get(self.focus)
            .copied()
            .unwrap_or(false)
        {
            if matches!(direction, Direction::Left | Direction::Right) {
                self.step_list(direction == Direction::Right);
            }
            return;
        }
        if self
            .data
            .lists
            .get(self.focus)
            .is_some_and(|list| list.layout.is_slots())
        {
            if !self.step_slot(direction) && !self.header_stop(direction, false) {
                self.leave_list(direction);
            }
            return;
        }
        let Some(extent) = self.focused_grid_extent() else {
            match direction {
                Direction::Up | Direction::Down => {
                    let down = direction == Direction::Down;
                    let to_header = self.at_rows_edge(down) && self.header_stop(direction, true);
                    if !to_header && !self.cross_from_rows(down) {
                        self.step_row(down);
                    }
                }
                Direction::Left | Direction::Right => self.step_list(direction == Direction::Right),
            }
            return;
        };
        if self.holding_to_move() {
            self.step_marker(direction, extent);
        } else if !self.step_item(direction) && !self.header_stop(direction, false) {
            self.leave_list(direction);
        }
    }

    /// Whether the focus is on the first row (`down` false) or the last row of the focused rows
    /// list, or the list has none.
    fn at_rows_edge(&self, down: bool) -> bool {
        let len = self
            .data
            .lists
            .get(self.focus)
            .map_or(0, |list| list.rows.len());
        let focus = self.views.get(self.focus).map_or(0, |view| view.focus);
        if down { focus + 1 >= len } else { focus == 0 }
    }

    /// Up or Down with nothing further that way in the focused list: moves the focus to a header
    /// that can take it, and says whether it did. Up reaches the list's own header; Down the
    /// header of the list below it in its column, or on a `ring` list (a rows list, whose focus
    /// wraps) alone in its column the list's own.
    fn header_stop(&mut self, direction: Direction, ring: bool) -> bool {
        match direction {
            Direction::Up if self.header_can_focus(self.focus) => {
                self.enter_header(self.focus);
                true
            }
            Direction::Down => {
                let column = self.focus_column();
                let next = match self.beside_in(&column, true) {
                    Some(below) => Some(below),
                    None => (ring && column.len() < 2).then_some(self.focus),
                };
                match next {
                    Some(next) if self.header_can_focus(next) => {
                        self.enter_header(next);
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// An arrow while a list's header has the focus. Left and Right go by column as from the rows;
    /// Down goes back to the rows (the first of a rows list); Up goes to the list above in its
    /// column, or on a rows list alone in its column wraps to its last row.
    fn arrow_from_header(&mut self, direction: Direction) {
        match direction {
            Direction::Left | Direction::Right => {
                let forward = direction == Direction::Right;
                if self.has_tab_focus() {
                    if !self.step_tab_focus(forward) {
                        let was = self.focus;
                        self.step_list(forward);
                        if self.focus == was {
                            self.leave_header();
                        }
                    }
                } else {
                    self.step_list(forward);
                }
            }
            Direction::Down => {
                if self.data.lists[self.focus].layout.is_rows() {
                    self.views[self.focus].focus = 0;
                }
                self.leave_header();
            }
            Direction::Up => {
                let column = self.focus_column();
                if let Some(above) = self.beside_in(&column, false) {
                    self.focus_list(above);
                } else if column.len() < 2 && self.data.lists[self.focus].layout.is_rows() {
                    let last = self.data.lists[self.focus].rows.len().saturating_sub(1);
                    self.views[self.focus].focus = last;
                    self.leave_header();
                }
            }
        }
    }

    /// Gives the focus back to the rows of the focused list, bringing its focused row into view.
    fn leave_header(&mut self) {
        self.header_focus = false;
        self.views[self.focus].reveal.set(true);
        self.note_focus();
    }

    /// An arrow with nothing further that way in the focused grid or panel: Left and Right go to
    /// the next column, Up and Down to the list above or below in the column, if any.
    fn leave_list(&mut self, direction: Direction) {
        match direction {
            Direction::Left | Direction::Right => self.step_list(direction == Direction::Right),
            Direction::Up | Direction::Down => {
                self.cross_list(direction == Direction::Down);
            }
        }
    }

    /// Moves the focus of the focused grid to the nearest item in `direction`; false when there
    /// is none.
    fn step_item(&mut self, direction: Direction) -> bool {
        let list = &self.data.lists[self.focus];
        let view = &mut self.views[self.focus];
        let Some(from) = list.rows.get(view.focus).and_then(|row| row.cell.as_ref()) else {
            return false;
        };
        let others: Vec<(usize, &GridCell)> = list
            .rows
            .iter()
            .enumerate()
            .filter(|(row, _)| *row != view.focus)
            .filter_map(|(row, item)| Some((row, item.cell.as_ref()?)))
            .collect();
        let Some(found) = grid::nearest(from, others.iter().map(|(_, cell)| *cell), direction)
        else {
            return false;
        };
        view.focus = others[found].0;
        view.reveal.set(true);
        self.note_focus();
        true
    }

    /// Moves the focus of the focused slots panel to the nearest slot in `direction`; false when
    /// there is none.
    fn step_slot(&mut self, direction: Direction) -> bool {
        let list = &self.data.lists[self.focus];
        let view = &mut self.views[self.focus];
        let cells = list.layout.slots().map(|place| &place.cell);
        let Some(found) = slots::nearest(cells, view.focus, direction) else {
            return false;
        };
        view.focus = found;
        view.reveal.set(true);
        self.note_focus();
        true
    }

    /// Steps the place marker one cell within the focused grid, `extent` columns and rows in all;
    /// leaving by a side goes to the neighbouring list.
    fn step_marker(&mut self, direction: Direction, (width, height): (u32, u32)) {
        let GridPos { column, row } = self.marker.at;
        let stepped = match direction {
            Direction::Left if column == 0 => return self.step_list(false),
            Direction::Right if u32::from(column) + 1 >= width => return self.step_list(true),
            Direction::Left => GridPos {
                column: column - 1,
                row,
            },
            Direction::Right => GridPos {
                column: column + 1,
                row,
            },
            Direction::Up if row == 0 && self.cross_list(false) => return,
            Direction::Down if u32::from(row) + 1 >= height && self.cross_list(true) => return,
            Direction::Up => GridPos {
                column,
                row: row.saturating_sub(1),
            },
            Direction::Down => GridPos {
                column,
                row: row.saturating_add(1).min(last_index(height)),
            },
        };
        self.marker = Marker::on(stepped);
        self.views[self.focus].reveal.set(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{prop, prop_assert, proptest};
    use proptest::test_runner::TestCaseError;

    use super::super::fixtures::{
        CELL, COLOR, FOCUS, SIZE, TOP, box_of, boxes, cell_labels, cell_of, corner_text, find,
        focused, focused_cells, focused_labels, gcell, gear_parts, gear_stack_with, grid_list,
        in_slot, is_shown, list, lists_of, marked, moves, on_grid, over, over_cell, over_slot,
        press, presses, rb_stack, rect, row, row_y, rows_named, slot_part, slots_list, stack_of,
        with_corners, y_of,
    };
    use super::super::fixtures::{cleared, selected};
    use super::super::{Corners, ItemLists, ListId};
    use crate::menu::MenuStack;
    use crate::text::Anchor;

    /// One 40-row grid, 1 column wide (48 points a cell), with an item `r00` to `r39` on each row.
    fn forty_rows() -> MenuStack<u32> {
        stack_of(vec![grid_list(
            1,
            "Pack",
            1,
            (0..40u16)
                .map(|i| on_grid(&format!("r{i:02}"), u32::from(i) + 1, gcell(0, i, 1, 1)))
                .collect(),
        )])
    }

    /// The gear screen with every slot full, each item named after its slot.
    fn full_gear_stack() -> MenuStack<u32> {
        gear_stack_with(vec![
            in_slot("Helmet", 31, 1),
            in_slot("Long gun 1", 32, 2),
            in_slot("Armor", 33, 3),
            in_slot("Long gun 2", 34, 4),
            in_slot("Backpack", 35, 5),
        ])
    }

    #[test]
    fn a_row_draws_its_label_left_and_its_count_right() {
        let stack = stack_of(vec![
            list(
                0,
                "Carried",
                vec![
                    row("Bandage", Some(3), None, 1),
                    row("Rounds", Some(60), None, 2),
                    row("Note", None, None, 3),
                ],
            ),
            list(1, "Container", vec![row("Rifle", Some(1), None, 4)]),
        ]);

        let texts = stack.texts(SIZE);

        let at = |anchor, x: f32, row: usize, color| (anchor, [x, row_y(row) - 360.0], 18.0, color);
        let shape = |text: &str| {
            let t = find(&texts, text);
            (t.anchor, t.offset, t.size, t.color)
        };
        assert_eq!(shape("Bandage"), at(Anchor::Left, 288.0, 0, FOCUS));
        assert_eq!(shape("3"), at(Anchor::Right, 608.0 - 1280.0, 0, FOCUS));
        assert_eq!(shape("Rounds"), at(Anchor::Left, 288.0, 1, COLOR));
        assert_eq!(shape("60"), at(Anchor::Right, 608.0 - 1280.0, 1, COLOR));
        assert_eq!(shape("Note"), at(Anchor::Left, 288.0, 2, COLOR));
        let on_note_row = texts.iter().filter(|t| y_of(t) == row_y(2)).count();
        assert_eq!(on_note_row, 1, "a row without a count draws only its label");
        assert_eq!(shape("Rifle"), at(Anchor::Left, 672.0, 0, COLOR));
        assert_eq!(shape("1"), at(Anchor::Right, 992.0 - 1280.0, 0, COLOR));
    }

    #[test]
    fn down_to_the_last_row_scrolls_it_into_view() {
        let mut stack = stack_of(vec![list(0, "Carried", rows_named("Row ", 40, 0))]);

        presses(&mut stack, Key::ArrowDown, 18);
        let at_the_bottom_edge = stack.texts(SIZE);
        press(&mut stack, Key::ArrowDown);
        let one_past = stack.texts(SIZE);
        presses(&mut stack, Key::ArrowDown, 20);
        let last = stack.texts(SIZE);

        assert_eq!(y_of(find(&at_the_bottom_edge, "Row 00")), row_y(0));
        assert_eq!(y_of(find(&at_the_bottom_edge, "Row 18")), row_y(18));
        assert!(!is_shown(&one_past, "Row 00"));
        assert_eq!(y_of(find(&one_past, "Row 19")), row_y(18));
        assert_eq!(y_of(find(&last, "Row 39")), 648.0);
        assert_eq!(find(&last, "Row 39").color, FOCUS);
        assert!(!is_shown(&last, "Row 00"));
        assert!(!is_shown(&last, "Row 20"));
    }

    /// What the property test expects the shell to show: each list's id, row count and focused
    /// row, and the focused list.
    #[derive(Clone, Debug)]
    struct Model {
        lists: Vec<(u32, usize, usize)>,
        at: usize,
        next_id: u32,
    }

    impl Model {
        fn new(counts: &[usize]) -> Self {
            Self {
                lists: counts
                    .iter()
                    .enumerate()
                    .map(|(i, &rows)| (i as u32, rows, 0))
                    .collect(),
                at: 0,
                next_id: counts.len() as u32,
            }
        }

        fn data(&self) -> ItemLists<u32> {
            lists_of(
                self.lists
                    .iter()
                    .map(|&(id, rows, _)| {
                        list(
                            id,
                            &format!("T{id}"),
                            rows_named(&format!("L{id} R"), rows, 1000 * id),
                        )
                    })
                    .collect(),
            )
        }

        fn step_row(&mut self, forward: bool) {
            if let Some((_, rows, at)) = self.lists.get_mut(self.at)
                && *rows > 0
            {
                *at = if forward {
                    (*at + 1) % *rows
                } else {
                    (*at + *rows - 1) % *rows
                };
            }
        }

        fn step_list(&mut self, forward: bool) {
            let len = self.lists.len();
            if len > 0 {
                self.at = if forward {
                    (self.at + 1) % len
                } else {
                    (self.at + len - 1) % len
                };
            }
        }

        fn remove(&mut self, arg: usize) {
            if self.lists.is_empty() {
                return;
            }
            let gone = arg % self.lists.len();
            self.lists.remove(gone);
            if gone < self.at {
                self.at -= 1;
            }
            self.at = self.at.min(self.lists.len().saturating_sub(1));
        }

        fn add(&mut self, rows: usize) {
            if self.lists.len() < 6 {
                self.lists.push((self.next_id, rows, 0));
                self.next_id += 1;
            }
        }

        fn check(&self, stack: &MenuStack<u32>, size: [f32; 2]) -> Result<(), TestCaseError> {
            let Some(&(id, rows, at)) = self.lists.get(self.at) else {
                return Ok(());
            };
            if rows == 0 {
                return Ok(());
            }
            let label = format!("L{id} R{at:02}");
            let texts = stack.texts(size);
            let shown = texts.iter().find(|t| t.text == label);
            prop_assert!(shown.is_some(), "{label} is not drawn");
            let y = size[1] / 2.0 + shown.map_or(0.0, |t| t.offset[1]);
            prop_assert!(
                (56.0 + 16.0..=size[1] - 56.0 - 16.0).contains(&y),
                "{label} is centred at {y} in a window {} tall",
                size[1]
            );
            Ok(())
        }
    }

    proptest! {
        #[test]
        fn the_focused_row_is_always_visible(
            counts in prop::collection::vec(0usize..=100, 1..=4),
            steps in prop::collection::vec((0u8..6, 0usize..=100), 0..80),
            height in 480.0f32..=1440.0,
        ) {
            let size = [1280.0, height];
            let mut model = Model::new(&counts);
            let mut stack = MenuStack::new();
            stack.push_lists(model.data());
            model.check(&stack, size)?;

            for (op, arg) in steps {
                match op {
                    0 => {
                        model.step_row(false);
                        press(&mut stack, Key::ArrowUp);
                    }
                    1 => {
                        model.step_row(true);
                        press(&mut stack, Key::ArrowDown);
                    }
                    2 => {
                        model.step_list(false);
                        press(&mut stack, Key::ArrowLeft);
                    }
                    3 => {
                        model.step_list(true);
                        press(&mut stack, Key::ArrowRight);
                    }
                    4 => {
                        model.remove(arg);
                        stack.set_lists(model.data());
                    }
                    _ => {
                        model.add(arg);
                        stack.set_lists(model.data());
                    }
                }
                model.check(&stack, size)?;
            }
        }
    }

    #[test]
    fn up_and_down_wrap_within_the_focused_list() {
        let mut stack = stack_of(vec![list(0, "Carried", rows_named("a", 3, 10))]);

        press(&mut stack, Key::ArrowUp);
        let up_from_the_first = focused_labels(&stack);
        press(&mut stack, Key::ArrowDown);
        let down_from_the_last = focused_labels(&stack);
        stack.on_key(Input::Key(Key::ArrowDown), true, true);
        let a_repeat_still_moves = focused_labels(&stack);

        assert_eq!(up_from_the_first, "a02");
        assert_eq!(down_from_the_last, "a00");
        assert_eq!(a_repeat_still_moves, "a01");
    }

    #[test]
    fn left_and_right_switch_list_and_each_keeps_its_focus() {
        let mut stack = stack_of(vec![
            list(1, "A", rows_named("a", 3, 10)),
            list(2, "B", rows_named("b", 2, 20)),
            list(3, "C", rows_named("c", 1, 30)),
        ]);
        let mut shown = vec![focused_labels(&stack)];

        for key in [
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowRight,
            Key::ArrowLeft,
            Key::ArrowLeft,
        ] {
            press(&mut stack, key);
            shown.push(focused_labels(&stack));
        }
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);

        assert_eq!(
            shown,
            ["a00", "a01", "b00", "b01", "c00", "a01", "c00", "b01"]
        );
        assert_eq!(moves(&mut stack), [(21, ListId(2), ListId(1))]);
    }

    #[test]
    fn hover_focuses_the_row_and_list_under_the_cursor_and_a_miss_keeps_it() {
        let mut stack = stack_of(vec![
            list(1, "A", rows_named("a", 3, 10)),
            list(2, "B", rows_named("b", 3, 20)),
        ]);

        stack.hover(over(1, 2, 2), SIZE);
        let on_b2 = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        let held_b2 = marked(&stack);
        stack.hover([640.0, row_y(0)], SIZE);
        stack.hover([0.0, 0.0], SIZE);
        stack.hover([448.0, 20.0], SIZE);
        let after_misses = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        let own_list_releases = (moves(&mut stack), marked(&stack));
        stack.hover(over(0, 2, 1), SIZE);
        let on_a1 = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        stack.hover(over(1, 2, 0), SIZE);
        let on_b0 = focused_labels(&stack);
        press(&mut stack, Key::Enter);

        assert_eq!(on_b2, "b02");
        assert_eq!(held_b2, ["» b02"]);
        assert_eq!(after_misses, "» b02", "a miss keeps the focus where it was");
        assert_eq!(own_list_releases, (vec![], vec![]));
        assert_eq!(on_a1, "a01");
        assert_eq!(on_b0, "b00");
        assert_eq!(moves(&mut stack), [(11, ListId(1), ListId(2))]);
    }

    #[test]
    fn left_or_right_past_a_grids_edge_goes_to_the_neighbouring_list() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Pack",
                4,
                vec![
                    on_grid("Lone", 1, gcell(0, 0, 1, 1)),
                    on_grid("Solo", 2, gcell(1, 0, 1, 1)),
                ],
            ),
            list(2, "Slots", vec![row("Row", None, None, 3)]),
        ]);

        press(&mut stack, Key::ArrowRight);
        let within = (focused_cells(&stack), focused(&stack.texts(SIZE)).len());
        press(&mut stack, Key::ArrowRight);
        let past_the_edge = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowRight);
        let wrapped = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowLeft);
        let back = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowLeft);
        let left_again = (focused_cells(&stack), focused_labels(&stack));

        assert_eq!(within, (vec!["Solo".to_owned()], 0));
        assert_eq!(past_the_edge, (vec![], "Row".to_owned()));
        assert_eq!(wrapped, (vec!["Solo".to_owned()], String::new()));
        assert_eq!(
            back,
            (vec!["Lone".to_owned()], String::new()),
            "Left within the grid goes to the item on its left"
        );
        assert_eq!(
            left_again,
            (vec![], "Row".to_owned()),
            "Left past the grid's edge wraps to the neighbouring list"
        );
    }

    #[test]
    fn up_or_down_with_nothing_beyond_keeps_focus() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Pack",
                4,
                vec![
                    on_grid("Top", 1, gcell(0, 0, 1, 1)),
                    on_grid("Bottom", 2, gcell(0, 1, 1, 1)),
                ],
            ),
            list(2, "Slots", vec![row("Row", None, None, 3)]),
        ]);

        press(&mut stack, Key::ArrowUp);
        let up_from_top = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowDown);
        let down = focused_cells(&stack);
        press(&mut stack, Key::ArrowDown);
        let down_from_bottom = (focused_cells(&stack), focused_labels(&stack));

        assert_eq!(up_from_top, (vec!["Top".to_owned()], String::new()));
        assert_eq!(down, ["Bottom"]);
        assert_eq!(down_from_bottom, (vec!["Bottom".to_owned()], String::new()));
    }

    #[test]
    fn a_changed_corner_text_redraws_and_keeps_focus_on_its_cell() {
        let orange = [255, 140, 0, 255];
        let magazine = |text: &str| Corners {
            bottom_left: corner_text(text, orange),
            ..Corners::default()
        };
        let pack = |text: &str| {
            lists_of(vec![grid_list(
                1,
                "Pack",
                8,
                vec![
                    on_grid("Rifle", 1, gcell(0, 0, 2, 1)),
                    with_corners(on_grid("Mag", 2, gcell(2, 0, 1, 1)), magazine(text)),
                ],
            )])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(pack("17/30"));
        stack.hover(over_cell(448.0, CELL, 2, 0), SIZE);
        let before = cell_of(&stack, "Mag").corners;

        stack.set_lists(pack("16/30"));
        let after = cell_of(&stack, "Mag").corners;

        assert_eq!(before, magazine("17/30"));
        assert_eq!(after, magazine("16/30"), "the new text is drawn");
        assert_eq!(
            focused_cells(&stack),
            ["Mag"],
            "the focus stays on the cell"
        );
    }

    #[test]
    fn a_focused_cell_keeps_its_corner_colours() {
        let yellow = [255, 220, 0, 255];
        let white = [255, 255, 255, 255];
        let corners = Corners {
            top_right: corner_text("85%", yellow),
            bottom_right: corner_text("3", white),
            ..Corners::default()
        };
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![
                with_corners(on_grid("A", 1, gcell(0, 0, 1, 1)), corners.clone()),
                with_corners(on_grid("B", 2, gcell(2, 0, 1, 1)), corners.clone()),
            ],
        )]);

        let on_a = (cell_of(&stack, "A"), cell_of(&stack, "B"));
        stack.hover(over_cell(448.0, CELL, 2, 0), SIZE);
        let on_b = (cell_of(&stack, "A"), cell_of(&stack, "B"));

        assert_eq!(on_a.0.color, FOCUS);
        assert_eq!(on_b.1.color, FOCUS);
        for cell in [&on_a.0, &on_a.1, &on_b.0, &on_b.1] {
            assert_eq!(cell.corners, corners, "focus never changes a corner colour");
        }
    }

    #[test]
    fn a_grid_row_without_a_cell_is_not_shown_and_focus_skips_it() {
        let hidden = row("Hidden", None, None, 9);
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![
                on_grid("A", 1, gcell(0, 0, 1, 1)),
                hidden,
                on_grid("B", 2, gcell(2, 0, 1, 1)),
            ],
        )]);

        let shown = cell_labels(&stack);
        press(&mut stack, Key::ArrowRight);
        let right = focused_cells(&stack);
        press(&mut stack, Key::ArrowLeft);
        let left = focused_cells(&stack);

        assert_eq!(shown, ["A", "B"]);
        assert!(!is_shown(&stack.texts(SIZE), "Hidden"));
        assert_eq!(right, ["B"]);
        assert_eq!(left, ["A"]);
    }

    #[test]
    fn a_forty_row_grid_scrolls_to_keep_the_focused_item_in_view() {
        let mut stack = forty_rows();
        let at_start = stack.cells(SIZE);

        presses(&mut stack, Key::ArrowDown, 30);
        let cells = stack.cells(SIZE);

        // 12 whole rows fit in the 608 points between the bands; row 30 ends the view.
        assert_eq!(
            at_start[0].rect,
            box_of(616.0, CELL, &gcell(0, 0, 1, 1)),
            "one column at 48 points, centred: left edge 616"
        );
        let focused = cells
            .iter()
            .find(|cell| cell.label.as_deref() == Some("r30"))
            .expect("the focused item is drawn");
        assert_eq!(focused.color, FOCUS);
        assert_eq!(
            focused.rect.min[1],
            TOP + 11.0 * CELL,
            "its row is the last whole one"
        );
        assert_eq!(focused.clip, rect([616.0, TOP], [664.0, 664.0]));
        assert!(
            cells
                .iter()
                .all(|cell| cell.rect.max[1] > TOP && cell.rect.min[1] < 664.0),
            "only items in view are drawn: {cells:?}"
        );
        assert!(cells.len() <= 13, "{} boxes", cells.len());
    }

    #[test]
    fn the_wheel_scrolls_a_grid_by_grid_rows() {
        let mut stack = forty_rows();
        let _ = stack.cells(SIZE);

        stack.scroll(3.0, [0.0, 0.0], SIZE);
        let after_three = cell_of(&stack, "r03").rect;
        let row_two_is_out = !cell_labels(&stack).contains(&"r02".to_owned());
        let fourth = cell_of(&stack, "r04").rect;
        stack.scroll(0.5, [0.0, 0.0], SIZE);
        let after_half = cell_of(&stack, "r04").rect;
        stack.scroll(0.5, [0.0, 0.0], SIZE);
        let after_a_whole = cell_of(&stack, "r04").rect;
        stack.scroll(1000.0, [0.0, 0.0], SIZE);
        let at_the_end = cell_of(&stack, "r39").rect;

        assert_eq!(after_three.min[1], TOP, "row 3 is the first in view");
        assert!(row_two_is_out);
        assert_eq!(after_half, fourth, "half a row stays pending");
        assert_eq!(after_a_whole.min[1], TOP, "two halves are a row");
        assert_eq!(
            at_the_end.min[1],
            TOP + 10.0 * CELL,
            "the last row and the spare row end the view: 41 rows, 12 in view"
        );
    }

    #[test]
    fn a_grid_a_slots_panel_and_a_rows_list_lay_out_left_to_right() {
        let stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))],
            ),
            slots_list(
                2,
                "Gear",
                vec![slot_part(1, (0, 0), (3, 1), "Backpack (empty)")],
                vec![],
            ),
            list(3, "Slots", vec![row("Mag", None, None, 4)]),
        ]);

        // 11 grid and panel columns share the 832 points the rows list and gaps leave: 48 each.
        // The lists start at 152, 600 and 808.
        let drawn = boxes(&stack, SIZE);
        let texts = stack.texts(SIZE);

        assert_eq!(
            drawn,
            [
                ("Rifle".to_owned(), box_of(152.0, 48.0, &gcell(0, 0, 1, 1))),
                (
                    "Backpack (empty)".to_owned(),
                    box_of(600.0, 48.0, &gcell(0, 0, 3, 1))
                ),
            ]
        );
        assert_eq!(find(&texts, "Gear").anchor, Anchor::Center);
        assert_eq!(
            find(&texts, "Gear").offset[0],
            600.0 + 72.0 - SIZE[0] / 2.0,
            "the title is centred over the panel"
        );
        assert_eq!(find(&texts, "Mag").anchor, Anchor::Left);
        assert_eq!(find(&texts, "Mag").offset[0], 808.0);
    }

    #[test]
    fn arrows_from_the_cross_centre_focus_the_nearest_slot_that_way() {
        let cases = [
            (Key::ArrowLeft, "Long gun 1"),
            (Key::ArrowRight, "Long gun 2"),
            (Key::ArrowUp, "Helmet"),
            (Key::ArrowDown, "Backpack"),
        ];

        for (key, slot) in cases {
            let mut stack = full_gear_stack();
            stack.hover(over_slot(1, 1), SIZE);
            let before = focused_cells(&stack);

            press(&mut stack, key);

            assert_eq!(before, ["Armor"], "{key:?}");
            assert_eq!(focused_cells(&stack), [slot], "{key:?}");
        }
    }

    #[test]
    fn up_from_the_top_slot_and_down_from_the_bottom_slot_keep_focus() {
        let mut at_the_top = full_gear_stack();
        let mut at_the_bottom = full_gear_stack();
        at_the_top.hover(over_slot(1, 0), SIZE);
        at_the_bottom.hover(over_slot(1, 2), SIZE);

        press(&mut at_the_top, Key::ArrowUp);
        press(&mut at_the_bottom, Key::ArrowDown);

        assert_eq!(focused_cells(&at_the_top), ["Helmet"]);
        assert_eq!(focused_cells(&at_the_bottom), ["Backpack"]);
    }

    #[test]
    fn left_from_the_leftmost_slot_focuses_the_grid_on_the_left() {
        let mut stack = full_gear_stack();
        stack.hover(over_slot(0, 1), SIZE);
        let before = focused_cells(&stack);

        press(&mut stack, Key::ArrowLeft);

        assert_eq!(before, ["Long gun 1"]);
        assert_eq!(focused_cells(&stack), ["Rifle"]);
    }

    #[test]
    fn right_from_the_rightmost_slot_focuses_a_rows_list_on_the_right_and_stays_with_none() {
        let full = || {
            vec![
                in_slot("Helmet", 31, 1),
                in_slot("Long gun 1", 32, 2),
                in_slot("Armor", 33, 3),
                in_slot("Long gun 2", 34, 4),
                in_slot("Backpack", 35, 5),
            ]
        };
        let mut beside_rows = stack_of(vec![
            slots_list(40, "Gear", gear_parts(), full()),
            list(50, "Rows", rows_named("r", 2, 60)),
        ]);
        let mut alone = stack_of(vec![slots_list(40, "Gear", gear_parts(), full())]);
        // The panel and a rows list start at 376; alone the panel starts at 568.
        beside_rows.hover([376.0 + 2.5 * CELL, TOP + 1.5 * CELL], SIZE);
        alone.hover(over_cell(568.0, CELL, 2, 1), SIZE);

        press(&mut beside_rows, Key::ArrowRight);
        press(&mut alone, Key::ArrowRight);
        let beside = (focused_cells(&beside_rows), focused_labels(&beside_rows));
        let stayed = focused_cells(&alone);
        alone.hover(over_cell(568.0, CELL, 1, 0), SIZE);
        press(&mut alone, Key::ArrowUp);
        let top = focused_cells(&alone);
        alone.hover(over_cell(568.0, CELL, 1, 2), SIZE);
        press(&mut alone, Key::ArrowDown);
        let bottom = focused_cells(&alone);

        assert_eq!(beside, (vec![], "r00".to_owned()));
        assert_eq!(stayed, ["Long gun 2"]);
        assert_eq!(
            (top, bottom),
            (vec!["Helmet".to_owned()], vec!["Backpack".to_owned()])
        );
    }

    #[test]
    fn down_selects_the_row_it_focuses() {
        let mut stack = rb_stack();

        press(&mut stack, Key::ArrowDown);
        let down = stack.take_events();
        press(&mut stack, Key::ArrowDown);
        let wrapped = stack.take_events();
        press(&mut stack, Key::ArrowRight);
        let across = stack.take_events();

        assert_eq!(down, [selected(11, 7)], "the second row of the first list");
        assert_eq!(wrapped, [selected(10, 7)]);
        assert_eq!(across, [selected(20, 8)], "the next list's focused row");
        assert_eq!(
            stack.selection_paint(SIZE).map(|fill| fill.rect),
            Some(rect([672.0, 56.0], [992.0, 88.0]))
        );
    }

    #[test]
    fn an_arrow_onto_an_empty_list_or_slot_clears_the_selection() {
        let mut lists = stack_of(vec![
            list(1, "A", rows_named("a", 2, 10)),
            list(2, "B", Vec::new()),
        ]);
        let mut slots = stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                slot_part(1, (0, 0), (1, 1), "Helmet (empty)"),
                slot_part(2, (1, 0), (1, 1), "Armor (empty)"),
            ],
            vec![in_slot("Vest", 10, 2)],
        )]);

        press(&mut lists, Key::ArrowDown);
        let selecting = lists.take_events();
        press(&mut lists, Key::ArrowRight);
        let onto_the_empty_list = lists.take_events();
        press(&mut lists, Key::ArrowLeft);
        let back = lists.take_events();
        press(&mut slots, Key::ArrowRight);
        let onto_the_vest = slots.take_events();
        press(&mut slots, Key::ArrowLeft);
        let onto_the_empty_slot = slots.take_events();

        assert_eq!(selecting, [selected(11, 1)]);
        assert_eq!(onto_the_empty_list, [cleared()]);
        assert_eq!(
            back,
            [selected(11, 1)],
            "its focused row is still the second"
        );
        assert_eq!(onto_the_vest, [selected(10, 1)]);
        assert_eq!(onto_the_empty_slot, [cleared()]);
        assert_eq!(slots.selection_paint(SIZE), None);
    }

    #[test]
    fn hover_over_other_rows_moves_focus_and_keeps_the_selection_silently() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);
        stack.take_events();

        stack.hover(over(1, 2, 1), SIZE);
        let on_the_flask = focused_labels(&stack);
        stack.hover(over(0, 2, 0), SIZE);
        let on_the_magazine = focused_labels(&stack);
        stack.hover(over(1, 2, 7), SIZE);

        assert_eq!(on_the_flask, "Flask,1");
        assert_eq!(on_the_magazine, "Magazine,2");
        assert_eq!(stack.take_events(), [], "the game is told nothing");
        assert_eq!(stack.selection_paint(SIZE), fill, "the fill stays");
        assert!(fill.is_some());
    }

    #[test]
    fn arrows_while_holding_keep_the_selection() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);
        stack.take_events();

        press(&mut stack, Key::Enter);
        for key in [
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowLeft,
        ] {
            press(&mut stack, key);
        }

        assert_eq!(stack.take_events(), [], "the arrows stepped the hold");
        assert_eq!(stack.selection_paint(SIZE), fill);
        assert!(fill.is_some());
    }

    #[test]
    fn space_enter_escape_the_wheel_and_a_right_press_keep_the_selection() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);
        stack.take_events();

        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::Escape);
        stack.scroll(1.0, [0.0, 0.0], SIZE);
        stack.right_click(over(0, 2, 0), SIZE);
        press(&mut stack, Key::Escape);

        assert_eq!(stack.take_events(), []);
        assert_eq!(stack.selection_paint(SIZE), fill);
        assert!(fill.is_some());
    }
}
