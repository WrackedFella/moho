use std::cell::Cell;

use super::{
    Grab, GridPos, Held, ItemList, ItemLists, ListId, Marker, MenuEvent, OpenActions, OpenLists,
    Pinned, Purpose, Selected, View, ids_are_unique, last_index, list_by_id,
};

/// Where row `row` of list `list` in `old` sits in `new`: the first row of the same list holding
/// its item, and that list. `None` when the list, the row or the item is gone from it.
fn follow<'a, A: PartialEq>(
    old: &ItemLists<A>,
    new: &'a ItemLists<A>,
    list: ListId,
    row: usize,
) -> Option<(usize, &'a ItemList<A>)> {
    let (_, before) = list_by_id(&old.lists, list)?;
    let item = &before.rows.get(row)?.item;
    let (_, now) = list_by_id(&new.lists, list)?;
    let at = now.rows.iter().position(|row| row.item == *item)?;
    Some((at, now))
}

impl<A> OpenLists<A> {
    /// Moves the focus of each grid off a row with no cell, which the grid does not show, to the
    /// first row that has one.
    pub(super) fn skip_hidden_rows(&mut self) {
        for (list, view) in self.data.lists.iter().zip(&mut self.views) {
            if list.layout.is_grid()
                && list
                    .rows
                    .get(view.focus)
                    .is_some_and(|row| row.cell.is_none())
                && let Some(shown) = list.rows.iter().position(|row| row.cell.is_some())
            {
                view.focus = shown;
            }
        }
    }

    /// Puts the marker where a held item entering the focused list would sit: on its focused
    /// item's top left, or the first cell.
    pub(super) fn enter_focused_list(&mut self) {
        let Some(list) = self.data.lists.get(self.focus) else {
            return;
        };
        if list.layout.is_grid() {
            self.marker = Marker::on(
                list.rows
                    .get(self.views[self.focus].focus)
                    .and_then(|row| row.cell.as_ref())
                    .map_or(GridPos { column: 0, row: 0 }, |cell| cell.at),
            );
        }
    }

    /// Replaces the data. Each list keeps its focused row (clamped) and scroll by id, the focus
    /// stays on its list while the id is present, and the hold stays while its list and a row
    /// with the held item remain. The selection follows its item within its own list; when the
    /// item is gone from it, the selection clears and the events say so; a carried item that is
    /// gone ends the carry, told before the selection's end.
    #[expect(clippy::too_many_lines, reason = "existing debt")]
    pub(crate) fn replace(&mut self, data: ItemLists<A>) -> Vec<MenuEvent<A>>
    where
        A: PartialEq,
    {
        debug_assert!(ids_are_unique(&data), "list ids are unique on a screen");
        let was_carrying = self.carry_key().is_some();
        let old = std::mem::replace(&mut *self.data, data);
        let was_selected = self.selected.take();
        self.selected = was_selected.and_then(|selected| {
            let (row, _) = follow(&old, &self.data, selected.list, selected.row)?;
            Some(Selected { row, ..selected })
        });
        self.pinned = self.pinned.take().and_then(|pinned| {
            let (row, _) = follow(&old, &self.data, pinned.list, pinned.row)?;
            Some(Pinned { row, ..pinned })
        });
        let header_list = self
            .header_focus
            .then(|| old.lists.get(self.focus).map(|list| list.id))
            .flatten();
        let old_views = std::mem::take(&mut self.views);
        self.views = self
            .data
            .lists
            .iter()
            .map(|list| match list_by_id(&old.lists, list.id) {
                Some((at, was)) => {
                    let before = &old_views[at];
                    let places = if list.layout.is_slots() {
                        list.layout.slots().count()
                    } else {
                        list.rows.len()
                    };
                    let clamped = before.focus.min(places.saturating_sub(1));
                    let followed = list.layout.grid_width().and_then(|_| {
                        let item = &was.rows.get(before.focus)?.item;
                        list.rows.iter().position(|row| row.item == *item)
                    });
                    let followed_slot = was
                        .layout
                        .slot_at(before.focus)
                        .and_then(|was| list.layout.slot_named(was.id))
                        .map(|(at, _)| at);
                    let moved = followed.is_some_and(|row| {
                        row != before.focus
                            || was.rows.get(before.focus).map(|was| &was.cell)
                                != Some(&list.rows[row].cell)
                    });
                    View {
                        focus: followed.or(followed_slot).unwrap_or(clamped),
                        scroll: Cell::new(before.scroll.get()),
                        reveal: Cell::new(before.reveal.get() || moved),
                        remainder: before.remainder,
                    }
                }
                None => View::default(),
            })
            .collect();
        let last = self.data.lists.len().saturating_sub(1);
        self.focus = old
            .lists
            .get(self.focus)
            .and_then(|focused| list_by_id(&self.data.lists, focused.id))
            .map_or_else(
                || {
                    let moved = self.focus.min(last);
                    if let Some(view) = self.views.get(moved) {
                        view.reveal.set(true);
                    }
                    moved
                },
                |(at, _)| at,
            );
        let held = self.held.take();
        self.held = held.and_then(|held| {
            let (row, now) = follow(&old, &self.data, held.list, held.row)?;
            let mut purpose = held.purpose;
            if let Purpose::Action { action, label } = &mut purpose {
                let current = now.rows[row].actions.iter().find(|a| a.action == *action)?;
                label.clone_from(&current.label);
            }
            Some(Held {
                row,
                purpose,
                ..held
            })
        });
        self.grab = self.grab.take().and_then(|grab| {
            let Some(held) = self.held.as_ref() else {
                let (row, _) = follow(&old, &self.data, grab.list, grab.row)?;
                return Some(Grab { row, ..grab });
            };
            matches!(held.purpose, Purpose::Move).then_some(Grab {
                row: held.row,
                ..grab
            })
        });
        let open = self.actions.take();
        self.actions = open.and_then(|open| {
            let (_, before) = list_by_id(&old.lists, open.list)?;
            let old_row = before.rows.get(open.row)?;
            let focused = &old_row.actions.get(open.focus)?.action;
            let (_, now) = list_by_id(&self.data.lists, open.list)?;
            let row = now
                .rows
                .iter()
                .position(|row| row.item == old_row.item && !row.actions.is_empty())?;
            let actions = &now.rows[row].actions;
            let focus = actions
                .iter()
                .position(|a| a.action == *focused)
                .unwrap_or_else(|| open.focus.min(actions.len() - 1));
            Some(OpenActions {
                list: open.list,
                row,
                focus,
            })
        });
        self.skip_hidden_rows();
        self.note_focus();
        // The game answers a prompt with new data, so the header keeps the focus while its list
        // is still there with a prompt to choose.
        self.header_focus = header_list.is_some_and(|id| {
            self.data
                .lists
                .get(self.focus)
                .is_some_and(|list| list.id == id)
        }) && self.header_can_focus(self.focus);
        if let Some((width, height)) = self.focused_grid_extent() {
            let keep = |cell: GridPos| GridPos {
                column: cell.column.min(last_index(width)),
                row: cell.row.min(last_index(height)),
            };
            self.marker = Marker {
                at: keep(self.marker.at),
                aim: keep(self.marker.aim),
            };
        }
        // The carried row follows its item as the selection does, so new lists say only that the
        // item is gone, and before the selection's end.
        let mut events = Vec::new();
        if was_carrying && self.carry_key().is_none() {
            events.push(MenuEvent::CarryChanged { carried: None });
        }
        if was_selected.is_some() && self.selected.is_none() {
            events.push(MenuEvent::SelectionChanged { selected: None });
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use moho_input::key::Key;

    use super::super::GridCell;
    use super::super::fixtures::{
        CELL, COLOR, FOCUS, SIZE, TOP, box_of, boxes, cell_of, find, focused, focused_cells,
        focused_labels, gcell, grid_list, in_slot, is_shown, list, lists_of, marked, marked_cells,
        marker_box, moves, on_grid, over, over_cell, placements, press, presses, row, row_y,
        rows_named, slot_part, slots_list, stack_of, with_back, y_of,
    };
    use super::super::fixtures::{cleared, pressed_empty, selected};
    use super::super::{ListId, ListRow, PanelPart};
    use crate::menu::{MenuEvent, MenuStack};
    #[test]
    fn set_lists_keeps_the_hold_only_while_its_list_and_item_remain() {
        let rows_of = |items: &[u32], count: Option<u32>| -> Vec<ListRow<u32>> {
            items
                .iter()
                .map(|&item| row(&format!("k{item}"), count, None, item))
                .collect()
        };
        let a = |items: &[u32], count| list(1, "A", rows_of(items, count));
        let b = || list(2, "B", rows_of(&[20, 21], None));
        let held = || {
            let mut stack = stack_of(vec![a(&[10, 11, 12], None), b()]);
            press(&mut stack, Key::ArrowDown);
            press(&mut stack, Key::Enter);
            stack
        };

        let mut moved_and_reordered = held();
        moved_and_reordered.set_lists(lists_of(vec![
            list(3, "C", rows_of(&[30], None)),
            a(&[11, 10, 12], None),
            b(),
        ]));
        let still_held = marked(&moved_and_reordered);
        press(&mut moved_and_reordered, Key::ArrowRight);
        press(&mut moved_and_reordered, Key::Enter);
        let placed = moves(&mut moved_and_reordered);

        let mut recounted = held();
        recounted.set_lists(lists_of(vec![a(&[10, 11, 12], Some(9)), b()]));
        let held_with_a_new_count = marked(&recounted);

        let mut list_gone = held();
        list_gone.set_lists(lists_of(vec![b()]));
        let after_list_gone = marked(&list_gone);
        press(&mut list_gone, Key::Enter);
        let picks_not_places = (moves(&mut list_gone), marked(&list_gone));

        let mut item_gone = held();
        item_gone.set_lists(lists_of(vec![a(&[10, 12], None), b()]));
        let after_item_gone = marked(&item_gone);
        press(&mut item_gone, Key::ArrowRight);
        press(&mut item_gone, Key::Enter);
        let picks_not_places_either = (moves(&mut item_gone), marked(&item_gone));

        assert_eq!(still_held, ["» k11"]);
        assert_eq!(placed, [(11, ListId(1), ListId(2))]);
        assert_eq!(held_with_a_new_count, ["» k11"]);
        assert_eq!(after_list_gone, Vec::<String>::new());
        assert_eq!(picks_not_places, (vec![], vec!["» k20".to_owned()]));
        assert_eq!(after_item_gone, Vec::<String>::new());
        assert_eq!(picks_not_places_either, (vec![], vec!["» k20".to_owned()]));
    }

    #[test]
    fn set_lists_keeps_focus_and_scroll_by_list_id_when_lists_come_and_go() {
        let long = |id: u32, prefix: &str| list(id, prefix, rows_named(prefix, 40, 1000 * id));
        let rig = || long(1, "r");
        let backpack = || long(2, "b");
        let body = || long(3, "d");
        let ground = || long(4, "g");
        let mut stack = stack_of(vec![rig(), backpack(), body()]);
        presses(&mut stack, Key::ArrowRight, 2);
        presses(&mut stack, Key::ArrowDown, 25);
        let before = stack.texts(SIZE);

        stack.set_lists(lists_of(vec![rig(), body()]));
        let backpack_dropped = stack.texts(SIZE);
        stack.set_lists(lists_of(vec![rig(), ground(), body()]));
        let ground_added = stack.texts(SIZE);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        let new_list = stack.texts(SIZE);
        press(&mut stack, Key::Enter);

        for texts in [&before, &backpack_dropped, &ground_added] {
            assert_eq!(focused(texts), ["d25"]);
            assert_eq!(y_of(find(texts, "d25")), row_y(18));
            assert_eq!(y_of(find(texts, "d07")), row_y(0), "the scroll is kept");
        }
        assert_eq!(focused(&new_list), ["g00"], "a new id starts on row 0");
        assert_eq!(y_of(find(&new_list, "g00")), row_y(0), "and unscrolled");
        assert_eq!(moves(&mut stack), [(3025, ListId(3), ListId(4))]);
    }

    #[test]
    fn set_lists_reordering_the_lists_keeps_the_held_rows_list_by_id() {
        let mut stack = stack_of(vec![
            list(8, "A", rows_named("a", 1, 10)),
            list(3, "B", rows_named("b", 1, 20)),
        ]);
        press(&mut stack, Key::Enter);

        stack.set_lists(lists_of(vec![
            list(3, "B", rows_named("b", 1, 20)),
            list(8, "A", rows_named("a", 1, 10)),
        ]));
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);

        assert_eq!(moves(&mut stack), [(10, ListId(8), ListId(3))]);
    }

    #[test]
    fn set_lists_keeps_a_wheel_scrolled_lists_scroll() {
        let data = || lists_of(vec![list(1, "A", rows_named("R", 40, 100))]);
        let mut stack = MenuStack::new();
        stack.push_lists(data());

        stack.scroll(10.0, [0.0, 0.0], SIZE);
        stack.set_lists(data());
        let kept = stack.texts(SIZE);

        assert!(!is_shown(&kept, "R00"));
        assert_eq!(y_of(find(&kept, "R10")), row_y(0));
        assert_eq!(stack.top_lists(), Some(&data()));
    }

    #[test]
    fn set_lists_clamps_each_kept_lists_focus_and_scroll() {
        let data = |a: usize, b: usize| {
            lists_of(vec![
                list(1, "A", rows_named("a", a, 100)),
                list(2, "B", rows_named("b", b, 200)),
            ])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(data(40, 40));
        presses(&mut stack, Key::ArrowDown, 30);
        press(&mut stack, Key::ArrowRight);
        presses(&mut stack, Key::ArrowDown, 5);

        stack.set_lists(data(25, 3));
        let focused_list = focused_labels(&stack);
        press(&mut stack, Key::ArrowLeft);
        let clamped_to_the_last_row = stack.texts(SIZE);
        stack.set_lists(data(15, 3));
        let scroll_clamped = stack.texts(SIZE);

        assert_eq!(focused_list, "b02");
        assert_eq!(focused(&clamped_to_the_last_row), ["a24"]);
        assert_eq!(y_of(find(&clamped_to_the_last_row, "a24")), 648.0);
        assert_eq!(y_of(find(&clamped_to_the_last_row, "a06")), row_y(0));
        assert_eq!(focused(&scroll_clamped), ["a14"]);
        assert_eq!(y_of(find(&scroll_clamped, "a00")), row_y(0));
        assert_eq!(y_of(find(&scroll_clamped, "a14")), row_y(14));
        assert_eq!(stack.top_lists(), Some(&data(15, 3)));
    }

    #[test]
    fn set_lists_with_the_focused_list_gone_focuses_the_same_position() {
        let list_of = |id: u32| {
            let name = ["", "a", "b", "c", "d"][id as usize];
            list(id, name, rows_named(name, 3, 10 * id))
        };
        let without = |gone: u32| lists_of((1..=4).filter(|&id| id != gone).map(list_of).collect());
        let on = |id: u32, row: usize| {
            let mut stack = stack_of((1..=4).map(list_of).collect());
            presses(&mut stack, Key::ArrowRight, id as usize - 1);
            presses(&mut stack, Key::ArrowDown, row);
            stack
        };

        let mut middle = on(3, 1);
        middle.set_lists(without(3));
        let middle_gone = focused_labels(&middle);

        let mut last = on(4, 2);
        last.set_lists(without(4));
        let last_gone = focused_labels(&last);

        let mut first = on(1, 1);
        first.set_lists(without(1));
        let first_gone = focused_labels(&first);

        let mut before_focus = on(3, 1);
        before_focus.set_lists(without(2));
        let earlier_gone = focused_labels(&before_focus);

        assert_eq!(middle_gone, "d00", "the list now at the same position");
        assert_eq!(last_gone, "c00", "clamped to the last list");
        assert_eq!(first_gone, "b00");
        assert_eq!(
            earlier_gone, "c01",
            "a list before the focus changes nothing"
        );
    }

    #[test]
    fn zero_lists_draw_nothing_and_escape_chooses_back() {
        let mut stack = MenuStack::new();
        stack.push_lists(with_back(Vec::new(), 99));

        let drawn = stack.texts(SIZE);
        for key in [
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::Enter,
        ] {
            press(&mut stack, key);
        }
        stack.click(over(0, 1, 0), SIZE, false);
        stack.right_click(over(0, 1, 0), SIZE);
        stack.hover(over(0, 1, 0), SIZE);
        stack.scroll(3.0, [0.0, 0.0], SIZE);
        let quiet = stack.take_events();
        press(&mut stack, Key::Escape);
        let escaped = stack.take_events();
        stack.set_lists(with_back(vec![list(1, "A", rows_named("a", 2, 10))], 98));
        press(&mut stack, Key::ArrowDown);
        stack.set_lists(with_back(Vec::new(), 97));
        let emptied = stack.texts(SIZE);
        press(&mut stack, Key::Escape);
        let escaped_again = super::super::fixtures::quiet(stack.take_events());
        stack.set_lists(with_back(vec![list(1, "A", rows_named("a", 2, 10))], 98));

        assert_eq!(drawn, []);
        assert_eq!(quiet, [pressed_empty(None)]);
        assert_eq!(escaped, [MenuEvent::Chosen(99)]);
        assert_eq!(emptied, []);
        assert_eq!(escaped_again, [MenuEvent::Chosen(97)]);
        assert_eq!(focused_labels(&stack), "a00");
    }

    #[test]
    fn set_lists_with_two_rows_sharing_an_item_moves_the_hold_to_the_first() {
        let data = || {
            lists_of(vec![
                list(
                    1,
                    "A",
                    vec![row("first", None, None, 7), row("second", None, None, 7)],
                ),
                list(2, "B", rows_named("b", 1, 20)),
            ])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(data());
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);
        let before = marked(&stack);

        stack.set_lists(data());
        let after = marked(&stack);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);

        assert_eq!(before, ["» second"]);
        assert_eq!(after, ["» first"]);
        assert_eq!(moves(&mut stack), [(7, ListId(1), ListId(2))]);
    }

    #[test]
    fn set_lists_dropping_the_held_list_and_an_earlier_one_keeps_focus_on_the_focused_id() {
        let list_of = |id: u32| {
            list(
                id,
                &format!("T{id}"),
                rows_named(&format!("r{id}_"), 3, id * 10),
            )
        };
        let mut stack = stack_of([10, 20, 30, 40].map(list_of).to_vec());
        press(&mut stack, Key::Enter);
        presses(&mut stack, Key::ArrowRight, 2);
        press(&mut stack, Key::ArrowDown);

        stack.set_lists(lists_of([20, 30].map(list_of).to_vec()));
        let released = marked(&stack);
        let on_30 = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);

        assert_eq!(released, Vec::<String>::new());
        assert_eq!(on_30, "r30_01");
        assert_eq!(moves(&mut stack), [(301, ListId(30), ListId(20))]);
    }

    #[test]
    fn set_lists_moving_focus_to_a_wheel_scrolled_list_reveals_its_focused_row() {
        let a = || list(1, "A", rows_named("a", 40, 100));
        let b = || list(2, "B", rows_named("b", 40, 200));
        let mut stack = stack_of(vec![a(), b()]);
        press(&mut stack, Key::ArrowRight);
        stack.scroll(10.0, [0.0, 0.0], SIZE);
        press(&mut stack, Key::ArrowLeft);

        stack.set_lists(lists_of(vec![b()]));
        let texts = stack.texts(SIZE);

        assert_eq!(focused(&texts), ["b00"]);
        assert_eq!(y_of(find(&texts, "b00")), row_y(0));
    }

    #[test]
    fn set_lists_with_new_cell_positions_moves_each_item_and_keeps_focus_on_its_item() {
        let rows_at = |medkit: GridCell, rifle: GridCell, medkit_first: bool| {
            let rifle = on_grid("Rifle", 1, rifle);
            let medkit = on_grid("Medkit", 2, medkit);
            let rows = if medkit_first {
                vec![medkit, rifle]
            } else {
                vec![rifle, medkit]
            };
            lists_of(vec![grid_list(1, "Inventory", 8, rows)])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(rows_at(gcell(4, 0, 1, 1), gcell(0, 0, 4, 1), false));
        stack.hover(over_cell(448.0, CELL, 4, 0), SIZE);
        let before = focused_cells(&stack);

        stack.set_lists(rows_at(gcell(0, 2, 1, 1), gcell(4, 1, 4, 1), true));

        assert_eq!(before, ["Medkit"], "the medkit has the focus");
        let medkit = cell_of(&stack, "Medkit");
        let rifle = cell_of(&stack, "Rifle");
        assert_eq!(medkit.rect, box_of(448.0, CELL, &gcell(0, 2, 1, 1)));
        assert_eq!(rifle.rect, box_of(448.0, CELL, &gcell(4, 1, 4, 1)));
        assert_eq!(
            (medkit.color, rifle.color),
            (FOCUS, COLOR),
            "the focus stays on the medkit, which moved in the rows"
        );
    }

    #[test]
    fn switching_a_list_between_rows_and_grid_keeps_focus_on_its_item() {
        let mut stack = stack_of(vec![list(
            1,
            "Pack",
            vec![
                row("r1", None, None, 1),
                row("r2", None, None, 2),
                row("r3", None, None, 3),
            ],
        )]);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::ArrowDown);
        let as_rows = focused_labels(&stack);

        stack.set_lists(lists_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                on_grid("r3", 3, gcell(0, 0, 1, 1)),
                on_grid("r1", 1, gcell(1, 0, 1, 1)),
                on_grid("r2", 2, gcell(2, 0, 1, 1)),
            ],
        )]));

        assert_eq!(as_rows, "r3");
        assert_eq!(
            focused_cells(&stack),
            ["r3"],
            "the focus follows the item, not its index"
        );
    }

    #[test]
    fn set_lists_focus_never_lands_on_a_row_without_a_cell() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                on_grid("A", 1, gcell(0, 0, 1, 1)),
                on_grid("C", 3, gcell(2, 0, 1, 1)),
            ],
        )]);

        stack.set_lists(lists_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                row("Hidden", None, None, 9),
                on_grid("C", 3, gcell(2, 0, 1, 1)),
            ],
        )]));
        let after_removal = focused_cells(&stack);

        assert_eq!(after_removal, ["C"], "the focus skips the hidden row 0");
    }

    #[test]
    fn set_lists_shrinking_a_grid_clamps_the_marker_and_a_vanished_held_item_sends_nothing() {
        let grid = |rows| lists_of(vec![grid_list(1, "Pack", 4, rows)]);
        let tall = || {
            vec![
                on_grid("Medkit", 1, gcell(0, 0, 1, 1)),
                on_grid("Far", 2, gcell(0, 5, 1, 1)),
            ]
        };
        let mut shrunk = MenuStack::new();
        shrunk.push_lists(grid(tall()));
        press(&mut shrunk, Key::Enter);
        presses(&mut shrunk, Key::ArrowDown, 10);
        let on_the_old_bottom = marker_box(&shrunk);
        let mut vanished = MenuStack::new();
        vanished.push_lists(grid(tall()));
        press(&mut vanished, Key::Enter);

        shrunk.set_lists(grid(vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]));
        vanished.set_lists(grid(vec![on_grid("Other", 3, gcell(0, 0, 1, 1))]));
        let after_vanishing = (marker_box(&vanished), marked_cells(&vanished));
        press(&mut vanished, Key::Enter);

        assert_eq!(
            on_the_old_bottom,
            Some(box_of(544.0, CELL, &gcell(0, 6, 1, 1)))
        );
        assert_eq!(
            marker_box(&shrunk),
            Some(box_of(544.0, CELL, &gcell(0, 1, 1, 1))),
            "the new grid has two rows"
        );
        assert_eq!(marked_cells(&shrunk), ["» Medkit"]);
        assert_eq!(after_vanishing, (None, vec![]));
        assert_eq!(
            placements(&mut vanished),
            [],
            "the hold is gone with its item"
        );
    }

    #[test]
    fn set_lists_with_a_slot_removed_draws_the_new_places_and_keeps_focus_by_slot_id() {
        let panel = |parts: Vec<PanelPart>, rows: Vec<ListRow<u32>>| {
            lists_of(vec![slots_list(1, "Gear", parts, rows)])
        };
        // One cell wide: the panel is 48 across, centred: left edge 616.
        let mut stack = MenuStack::new();
        stack.push_lists(panel(
            vec![
                slot_part(1, (0, 0), (1, 1), "A (empty)"),
                slot_part(2, (0, 1), (1, 1), "B (empty)"),
                slot_part(3, (0, 2), (1, 1), "C (empty)"),
            ],
            vec![in_slot("A", 1, 1), in_slot("B", 2, 2), in_slot("C", 3, 3)],
        ));
        stack.hover([616.0 + 24.0, TOP + 1.5 * CELL], SIZE);
        let before = focused_cells(&stack);

        stack.set_lists(panel(
            vec![
                slot_part(2, (0, 0), (1, 1), "B (empty)"),
                slot_part(3, (0, 1), (1, 1), "C (empty)"),
            ],
            vec![in_slot("B", 2, 2), in_slot("C", 3, 3)],
        ));

        assert_eq!(before, ["B"]);
        assert_eq!(
            boxes(&stack, SIZE),
            [
                ("B".to_owned(), box_of(616.0, CELL, &gcell(0, 0, 1, 1))),
                ("C".to_owned(), box_of(616.0, CELL, &gcell(0, 1, 1, 1))),
            ],
            "the new places, and nothing where the removed slot was"
        );
        assert_eq!(
            focused_cells(&stack),
            ["B"],
            "the focus follows the slot's id, not its index"
        );
    }

    /// Two lists, `a` (list 1) with `first` and `b` (list 2) with `second`, as items.
    fn two_lists_of(first: &[u32], second: &[u32]) -> super::super::ItemLists<u32> {
        let rows = |items: &[u32]| -> Vec<ListRow<u32>> {
            items
                .iter()
                .map(|item| row(&format!("i{item}"), None, None, *item))
                .collect()
        };
        lists_of(vec![list(1, "A", rows(first)), list(2, "B", rows(second))])
    }

    fn two_lists_stack(first: &[u32], second: &[u32]) -> MenuStack<u32> {
        let mut stack = MenuStack::new();
        stack.push_lists(two_lists_of(first, second));
        stack
    }

    #[test]
    fn set_lists_without_the_selected_item_clears_it_and_tells_the_game() {
        let mut stack = two_lists_stack(&[10, 11, 12], &[20]);
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let before = (stack.take_events(), stack.selection_paint(SIZE).is_some());

        stack.set_lists(two_lists_of(&[10, 12], &[20]));

        assert_eq!(before, (vec![selected(11, 1)], true));
        assert_eq!(
            stack.take_events(),
            [cleared()],
            "the game is told the selection cleared"
        );
        assert_eq!(
            stack.selection_paint(SIZE),
            None,
            "no row draws as selected"
        );
    }

    #[test]
    fn set_lists_with_the_selected_item_at_another_index_keeps_it_silently() {
        let mut stack = two_lists_stack(&[10, 11, 12], &[20]);
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        stack.take_events();

        stack.set_lists(two_lists_of(&[11, 10, 12], &[20]));

        assert_eq!(stack.take_events(), [], "the game is told nothing");
        assert_eq!(
            stack.selection_paint(SIZE).map(|fill| fill.rect),
            Some(super::super::rect_of([288.0, 56.0], [608.0, 88.0])),
            "the fill follows the item to the first row"
        );
    }

    #[test]
    fn set_lists_with_the_selected_item_only_in_another_list_clears_it_and_tells_the_game() {
        let mut stack = two_lists_stack(&[10, 11, 12], &[20]);
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        stack.take_events();

        stack.set_lists(two_lists_of(&[10, 12], &[20, 11]));

        assert_eq!(stack.take_events(), [cleared()]);
        assert_eq!(
            stack.selection_paint(SIZE),
            None,
            "the selection does not follow its item to another list"
        );
    }
}
