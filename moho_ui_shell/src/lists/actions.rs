use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};

use super::{
    ACTION_WIDTH, ActionTarget, Anchor, BAND, Columns, Held, Hit, MenuEvent, OpenActions,
    OpenLists, PaintRole, Palette, Purpose, ROW_HEIGHT, Rect, RowRef, SETTING_SIZE, ScreenText,
    TOOLTIP_GAP, TooltipPaint, find_row, inside, list_by_id, rect_of, row_shown, wrap,
};

/// How far an action list's panel reaches past its actions, in points.
const ACTION_PANEL_GROW: f32 = 8.0;

impl<A> OpenLists<A> {
    /// Whether a row's action list is open.
    pub(crate) fn actions_open(&self) -> bool {
        self.actions.is_some()
    }

    /// Where the open action list is on a window `size` points across: the left edge of its
    /// column, the top of its first action and how many actions it has.
    pub(super) fn action_layout(&self, size: [f32; 2]) -> Option<(f32, f32, usize)> {
        let open = self.actions?;
        let (index, list) = list_by_id(&self.data.lists, open.list)?;
        let row = list.rows.get(open.row)?;
        let count = row.actions.len();
        let columns = self.columns(size);
        if self.data.frame.is_some() {
            return Some(self.framed_action_layout(index, open.row, size, &columns));
        }
        let area = &columns.areas[index];
        let left = area.left();
        let x = if index == 0 {
            left - TOOLTIP_GAP - ACTION_WIDTH
        } else {
            left + area.width() + TOOLTIP_GAP
        };
        let top = match &row.cell {
            _ if list.layout.is_slots() => row
                .slot
                .and_then(|id| list.layout.slot_named(id))
                .map_or(area.top(), |(_, place)| {
                    self.cell_box(index, &place.cell, &columns).min[1]
                }),
            Some(cell) if list.layout.is_grid() => self.cell_box(index, cell, &columns).min[1],
            _ => {
                let scroll = self.views[index].scroll.get();
                area.top() + ROW_HEIGHT * (open.row as f32 - scroll as f32)
            }
        };
        let height = ROW_HEIGHT * count as f32;
        let bottom = size[1] - BAND;
        Some((x, top.min(bottom - height).max(BAND), count))
    }

    /// Where the open action list of row `row` of list `index` is in a frame: right of the item's
    /// own box or, with no room, left of it, and kept inside the window.
    fn framed_action_layout(
        &self,
        index: usize,
        row: usize,
        size: [f32; 2],
        columns: &Columns,
    ) -> (f32, f32, usize) {
        let item = &self.data.lists[index].rows[row];
        let boxed = match columns.card {
            Some(card) if columns.covered[index] => rect_of(
                [card.title.min[0], card.title.min[1]],
                [card.title.max[0], card.title.min[1] + ROW_HEIGHT],
            ),
            _ => self.item_box(index, row, columns),
        };
        let count = item.actions.len();
        let height = ROW_HEIGHT * count as f32;
        let right = boxed.max[0] + TOOLTIP_GAP;
        let x = if right + ACTION_WIDTH <= size[0] {
            right
        } else {
            boxed.min[0] - TOOLTIP_GAP - ACTION_WIDTH
        };
        let x = x.min(size[0] - ACTION_WIDTH).max(0.0);
        let top = boxed.min[1].min(size[1] - height).max(0.0);
        (x, top, count)
    }

    /// The open action list as a popup over the cells, in a frame: its panel and the action
    /// texts, laid out where `action_rects` puts the hit rectangles.
    pub(super) fn action_paint(&self, palette: &Palette, size: [f32; 2]) -> Vec<TooltipPaint> {
        let Some(open) = self.actions else {
            return Vec::new();
        };
        let Some((_, list)) = list_by_id(&self.data.lists, open.list) else {
            return Vec::new();
        };
        let Some(row) = list.rows.get(open.row) else {
            return Vec::new();
        };
        let rects = self.action_rects(size);
        let (Some(first), Some(last)) = (rects.first(), rects.last()) else {
            return Vec::new();
        };
        let panel = rect_of(
            [
                (first.min[0] - ACTION_PANEL_GROW).max(0.0),
                (first.min[1] - ACTION_PANEL_GROW).max(0.0),
            ],
            [
                (last.max[0] + ACTION_PANEL_GROW).min(size[0]),
                (last.max[1] + ACTION_PANEL_GROW).min(size[1]),
            ],
        );
        let texts = row
            .actions
            .iter()
            .zip(&rects)
            .enumerate()
            .map(|(at, (action, rect))| ScreenText {
                text: action.label.clone(),
                anchor: Anchor::Left,
                offset: [
                    rect.min[0] + ACTION_PANEL_GROW,
                    (rect.min[1] + rect.max[1]) / 2.0 - size[1] / 2.0,
                ],
                size: SETTING_SIZE,
                color: palette.color(if at == open.focus {
                    PaintRole::TextFocused
                } else {
                    PaintRole::Text
                }),
                clip: None,
            })
            .collect();
        vec![TooltipPaint {
            role: PaintRole::ActionPanel,
            panel,
            texts,
            bars: Vec::new(),
        }]
    }

    /// The rectangles of the open action list's actions, if one is open.
    pub(super) fn action_rects(&self, size: [f32; 2]) -> Vec<Rect> {
        let Some((x, top, count)) = self.action_layout(size) else {
            return Vec::new();
        };
        (0..count)
            .map(|i| Rect {
                min: [x, top + ROW_HEIGHT * i as f32],
                max: [x + ACTION_WIDTH, top + ROW_HEIGHT * (i + 1) as f32],
            })
            .collect()
    }

    /// The action under `point` in the open action list.
    pub(super) fn action_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<usize> {
        self.settle_all(size);
        self.action_rects(size)
            .iter()
            .position(|rect| inside(*rect, point))
    }

    /// Opens the actions of the focused row, if it has any.
    pub(crate) fn open_actions(&mut self) {
        let Some(list) = self.data.lists.get(self.focus) else {
            return;
        };
        let Some(row) = self.focus_row(self.focus) else {
            return;
        };
        if list.rows.get(row).is_some_and(|row| {
            !row.actions.is_empty() && (row.cell.is_some() || !list.layout.is_grid())
        }) {
            self.actions = Some(OpenActions {
                list: list.id,
                row,
                focus: 0,
            });
        }
    }

    /// A right press at `point`: closes the actions, lets go of a held row, or focuses the row
    /// under `point` and opens its actions.
    pub(crate) fn right_click(&mut self, point: [f32; 2], size: [f32; 2]) {
        if self.on_pin(point) {
            return;
        }
        self.grab = None;
        if self.actions.take().is_some() {
            return;
        }
        if self.held.is_some() {
            self.release();
            return;
        }
        if let Some(Hit {
            list,
            row: Some(row),
            ..
        }) = self.hit(point, size)
        {
            self.set_focus(list, row);
            self.open_actions();
        }
    }
}

impl<A: Clone> OpenLists<A> {
    /// The keys while the action list is open: Up and Down move among the actions and wrap, a
    /// non-repeat Enter picks the focused one, and a non-repeat Escape or right click closes the
    /// list. Nothing else does anything.
    pub(super) fn on_key_in_actions(&mut self, input: Input, repeat: bool) -> Option<MenuEvent<A>> {
        let count = self.action_count();
        match input {
            Input::Key(Key::ArrowDown | Key::ArrowUp) if count > 0 => {
                if let Some(open) = &mut self.actions {
                    open.focus = wrap(open.focus, count, input == Input::Key(Key::ArrowDown));
                }
            }
            Input::Key(Key::Enter) if !repeat => return self.pick_action(),
            Input::Key(Key::Escape) | Input::Mouse(MouseButton::Right) if !repeat => {
                self.actions = None;
            }
            _ => {}
        }
        None
    }

    /// How many actions the open action list has.
    fn action_count(&self) -> usize {
        self.actions
            .and_then(|open| {
                let (_, list) = list_by_id(&self.data.lists, open.list)?;
                Some(list.rows.get(open.row)?.actions.len())
            })
            .unwrap_or(0)
    }

    /// Picks the focused action and closes the list: an `Itself` action is sent at once, an
    /// `AnotherRow` action holds the row to ask for a second one.
    pub(super) fn pick_action(&mut self) -> Option<MenuEvent<A>> {
        let open = self.actions.take()?;
        let (_, list) = list_by_id(&self.data.lists, open.list)?;
        let row = list.rows.get(open.row)?;
        let picked = row.actions.get(open.focus)?;
        match picked.target {
            ActionTarget::Itself => Some(MenuEvent::ActionPicked {
                action: picked.action.clone(),
                item: row.item.clone(),
                list: open.list,
                target: None,
            }),
            ActionTarget::AnotherRow | ActionTarget::FittingRow(_) => {
                self.held = Some(Held {
                    list: open.list,
                    row: open.row,
                    purpose: Purpose::Action {
                        action: picked.action.clone(),
                        label: picked.label.clone(),
                    },
                });
                None
            }
        }
    }
}

impl<A: Clone + PartialEq> OpenLists<A> {
    /// The list and row index of the row `on`, when the screen has it and its list shows it.
    pub(super) fn shown_row(&self, on: &RowRef<A>) -> Option<(usize, usize)> {
        let (list, row) = find_row(&self.data.lists, on)?;
        let shown = &self.data.lists[list];
        row_shown(shown, &shown.rows[row]).then_some((list, row))
    }

    /// Opens the action list of the row `on` as a right click on it does: the row takes the focus,
    /// an open list is replaced, a press still down is forgotten and the selection stays. `false`,
    /// with the screen unchanged, when the row is not there, is not shown, offers no actions, or
    /// something is held.
    pub(crate) fn open_actions_on(&mut self, on: &RowRef<A>) -> bool {
        let Some((list, row)) = self.shown_row(on) else {
            return false;
        };
        if self.held.is_some() || self.data.lists[list].rows[row].actions.is_empty() {
            return false;
        }
        self.grab = None;
        self.set_focus(list, row);
        self.open_actions();
        self.actions.is_some()
    }

    /// Starts `action` on the row `on` as a pick from that row's action list would: lets go of
    /// what is held or dragged, focuses the row, opens its action list on the action and picks
    /// it. `None` when nothing started: the row or the action is not there, or the screen does
    /// not show the row. Otherwise the events the pick gives.
    pub(crate) fn start_action(&mut self, on: &RowRef<A>, action: &A) -> Option<Vec<MenuEvent<A>>> {
        let (list, row) = self.shown_row(on)?;
        let focus = self.data.lists[list].rows[row]
            .actions
            .iter()
            .position(|a| a.action == *action)?;
        self.grab = None;
        self.held = None;
        self.set_focus(list, row);
        self.actions = Some(OpenActions {
            list: on.list,
            row,
            focus,
        });
        Some(self.pick_action().into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{any, prop, prop_assert, prop_assert_eq, prop_assume, proptest};
    use proptest::strategy::Strategy;

    use super::super::fixtures::{
        COLOR, FOCUS, LOAD, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, UNEQUIP, UNLOAD, acting,
        action, action_picked, backpack, bandage, carried, dropped, find, focused, focused_labels,
        gear_stack, gear_stack_with, in_slot, is_shown, list, lists_of, load, magazine, marked,
        marked_cells, over, over_slot, press, pressed_empty, presses, quiet, rb_stack, rig,
        rig_and_backpack, row, row_y, selected, shape, stack_of, tip_texts, unequip, unload,
        with_back, y_of,
    };
    use super::super::{ItemLists, ListRow};
    use crate::menu::MenuStack;
    use crate::text::Anchor;

    fn rig_with(rows: Vec<ListRow<u32>>) -> ItemLists<u32> {
        lists_of(vec![rig(rows), backpack()])
    }
    /// The left of the first list's action list is 16 points off the list: 288 - 16 - 1280.
    const LEFT_OF_FIRST: f32 = -1008.0;
    /// The second of two lists starts at 672 and is 320 wide: 672 + 320 + 16.
    const RIGHT_OF_SECOND: f32 = 1008.0;

    #[test]
    fn opening_or_a_right_click_shows_the_rows_actions_in_the_tooltips_place() {
        let mut by_game = rb_stack();
        let closed = by_game.texts(SIZE);
        let closed_tips = tip_texts(&by_game);
        by_game.open_focused_actions();
        let by_game_texts = by_game.texts(SIZE);
        let mut by_click = rb_stack();
        by_click.right_click(over(0, 2, 0), SIZE);
        let by_click_texts = by_click.texts(SIZE);
        let mut on_the_flask = rb_stack();
        on_the_flask.right_click(over(1, 2, 1), SIZE);
        let flask = on_the_flask.texts(SIZE);

        assert!(!is_shown(&closed, LOAD_LABEL));
        assert!(
            is_shown(&closed_tips, "Holds 30."),
            "the tooltip shows while closed"
        );
        for texts in [&by_game_texts, &by_click_texts] {
            assert_eq!(
                shape(texts, LOAD_LABEL),
                (
                    Anchor::Right,
                    [LEFT_OF_FIRST, row_y(0) - 360.0],
                    18.0,
                    FOCUS
                )
            );
            assert_eq!(
                shape(texts, "Unload"),
                (
                    Anchor::Right,
                    [LEFT_OF_FIRST, row_y(1) - 360.0],
                    18.0,
                    COLOR
                )
            );
        }
        assert_eq!(
            shape(&flask, "Unload"),
            (
                Anchor::Left,
                [RIGHT_OF_SECOND, row_y(1) - 360.0],
                18.0,
                FOCUS
            )
        );
        assert!(
            focused(&flask).contains(&"Flask"),
            "the right click focused the row"
        );
        assert_eq!(by_game.take_events(), []);
        assert_eq!(by_click.take_events(), []);
    }

    #[test]
    fn a_row_with_no_actions_or_an_empty_list_opens_nothing() {
        let mut stack = stack_of(vec![
            rig(vec![magazine(vec![load(), unload()]), bandage()]),
            list(9, "Ground", Vec::new()),
        ]);
        press(&mut stack, Key::ArrowDown);
        let on_bandage = stack.texts(SIZE);

        stack.open_focused_actions();
        let after_the_call = stack.texts(SIZE);
        stack.right_click(over(0, 2, 1), SIZE);
        let after_right_click = stack.texts(SIZE);
        stack.right_click([5.0, 5.0], SIZE);
        stack.right_click(over(0, 2, 7), SIZE);
        let after_no_row = stack.texts(SIZE);
        press(&mut stack, Key::ArrowRight);
        let on_empty = stack.texts(SIZE);
        stack.open_focused_actions();
        stack.right_click(over(1, 2, 0), SIZE);
        let after_empty = stack.texts(SIZE);
        let silent = quiet(stack.take_events());
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::ArrowUp);
        stack.open_focused_actions();
        let on_magazine = stack.texts(SIZE);

        assert_eq!(after_the_call, on_bandage);
        assert_eq!(after_right_click, on_bandage);
        assert_eq!(after_no_row, on_bandage);
        assert_eq!(after_empty, on_empty);
        assert_eq!(silent, []);
        assert!(
            is_shown(&on_magazine, LOAD_LABEL),
            "the magazine row does open its actions"
        );
    }

    #[test]
    fn picking_an_itself_action_by_key_or_click_sends_action_row_and_list_and_changes_no_rows() {
        let data = lists_of(rig_and_backpack());
        let mut by_key = MenuStack::new();
        by_key.push_lists(data.clone());
        by_key.open_focused_actions();
        press(&mut by_key, Key::ArrowDown);
        let on_unload = find(&by_key.texts(SIZE), "Unload").color;
        by_key.on_key(Input::Key(Key::Enter), true, true);
        let after_repeat = (
            by_key.take_events(),
            is_shown(&by_key.texts(SIZE), "Unload"),
        );
        press(&mut by_key, Key::Enter);
        let by_key_texts = by_key.texts(SIZE);
        let by_key_events = by_key.take_events();
        let mut by_click = MenuStack::new();
        by_click.push_lists(data.clone());
        by_click.right_click(over(0, 2, 0), SIZE);
        by_click.click([172.0, row_y(1)], SIZE, false);
        let by_click_texts = by_click.texts(SIZE);
        let by_click_events = by_click.take_events();
        let mut on_the_flask = MenuStack::new();
        on_the_flask.push_lists(data.clone());
        on_the_flask.right_click(over(1, 2, 1), SIZE);
        on_the_flask.click([1108.0, row_y(1)], SIZE, false);
        let flask_events = on_the_flask.take_events();

        assert_eq!(on_unload, FOCUS);
        assert_eq!(after_repeat, (vec![], true), "a repeat picks nothing");
        assert_eq!(by_key_events, [action_picked(UNLOAD, 10, 7, None)]);
        assert_eq!(by_click_events, [action_picked(UNLOAD, 10, 7, None)]);
        assert_eq!(flask_events, [action_picked(UNLOAD, 21, 8, None)]);
        for texts in [&by_key_texts, &by_click_texts] {
            assert!(!is_shown(texts, "Unload"), "picking closes the list");
            assert!(!is_shown(texts, LOAD_LABEL));
        }
        assert_eq!(marked(&by_key), Vec::<String>::new());
        assert_eq!(by_key.top_lists(), Some(&data), "the shell moves no row");
        assert_eq!(by_click.top_lists(), Some(&data));
    }

    #[test]
    fn an_another_row_action_then_a_row_in_another_list_sends_both_rows_and_lists() {
        let data = lists_of(rig_and_backpack());
        let mut by_key = MenuStack::new();
        by_key.push_lists(data.clone());
        by_key.open_focused_actions();
        press(&mut by_key, Key::Enter);
        let started = (
            by_key.take_events(),
            marked(&by_key),
            is_shown(&by_key.texts(SIZE), "Unload"),
        );
        by_key.on_key(Input::Key(Key::Enter), true, true);
        let after_repeat = (by_key.take_events(), marked(&by_key));
        press(&mut by_key, Key::ArrowRight);
        press(&mut by_key, Key::Enter);
        let by_key_done = (by_key.take_events(), marked(&by_key));
        let mut by_click = MenuStack::new();
        by_click.push_lists(data.clone());
        by_click.right_click(over(0, 2, 0), SIZE);
        by_click.click([172.0, row_y(0)], SIZE, false);
        let click_started = (by_click.take_events(), marked(&by_click));
        by_click.click(over(1, 2, 0), SIZE, false);
        let by_click_done = (by_click.take_events(), marked(&by_click));

        let picking = vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()];
        assert_eq!(started, (vec![], picking.clone(), false));
        assert_eq!(after_repeat, (vec![], picking.clone()));
        assert_eq!(click_started, (vec![], picking));
        let expected = vec![action_picked(LOAD, 10, 7, Some((20, 8)))];
        assert_eq!(by_key_done, (expected.clone(), vec![]));
        assert_eq!(by_click_done, (expected, vec![]));
        assert_eq!(by_key.top_lists(), Some(&data), "the shell moves no row");
    }

    #[test]
    fn escape_or_right_click_during_a_target_pick_sends_nothing_and_focuses_the_source_row() {
        let cancelled_by = |cancel: &dyn Fn(&mut MenuStack<u32>)| {
            let mut stack = MenuStack::new();
            stack.push_lists(with_back(rig_and_backpack(), 99));
            stack.open_focused_actions();
            press(&mut stack, Key::Enter);
            press(&mut stack, Key::ArrowRight);
            press(&mut stack, Key::ArrowDown);
            let picking = marked(&stack);
            cancel(&mut stack);
            (
                picking,
                marked(&stack),
                stack.take_events(),
                focused_labels(&stack),
            )
        };

        let by_escape = cancelled_by(&|stack| press(stack, Key::Escape));
        let by_right_click = cancelled_by(&|stack| stack.right_click(over(1, 2, 1), SIZE));

        let expected = (
            vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()],
            Vec::<String>::new(),
            vec![],
            "Magazine,2".to_owned(),
        );
        assert_eq!(by_escape, expected);
        assert_eq!(by_right_click, expected);
    }

    /// A row's label, count and tooltip as the property test varies them.
    type Spec = (String, Option<u32>, Option<String>);

    fn specs() -> impl Strategy<Value = Vec<Spec>> {
        prop::collection::vec(
            (
                "[a-z0-9 ]{0,10}",
                prop::option::of(any::<u32>()),
                prop::option::of("[a-z0-9 ]{0,10}"),
            ),
            160,
        )
    }

    /// Lists `0..` of `sizes` rows, every row offering "Act1" (itself) and "Act2" (another row),
    /// whose label, count and tooltip are read from `specs` by position. Items are
    /// `list * 100 + row`.
    fn acting_lists(sizes: &[usize], specs: &[Spec]) -> ItemLists<u32> {
        lists_of(
            sizes
                .iter()
                .enumerate()
                .map(|(at, &rows)| {
                    list(
                        at as u32,
                        &format!("T{at}"),
                        (0..rows)
                            .map(|index| {
                                let (label, count, tip) = &specs[at * 40 + index];
                                let tip = tip.as_ref().map(|tip| format!("t{tip}"));
                                acting(
                                    row(
                                        &format!("r{label}"),
                                        *count,
                                        tip.as_deref(),
                                        (at * 100 + index) as u32,
                                    ),
                                    vec![
                                        action("Act1", 1, ActionTarget::Itself),
                                        action("Act2", 2, ActionTarget::AnotherRow),
                                    ],
                                )
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    proptest! {
        #[test]
        fn set_lists_with_changed_counts_keeps_an_open_action_list_or_target_pick_and_its_focus(
            sizes in prop::collection::vec(0usize..=40, 1..=4),
            before in specs(),
            after in specs(),
            source in (0usize..4, 0usize..40),
            picking in any::<bool>(),
            moved in (0usize..4, 0usize..45),
        ) {
            let lists = sizes.len();
            let source_list = source.0 % lists;
            prop_assume!(sizes[source_list] > 0);
            let source_row = source.1 % sizes[source_list];
            let source_item = (source_list * 100 + source_row) as u32;
            let mut stack = MenuStack::new();
            stack.push_lists(acting_lists(&sizes, &before));
            presses(&mut stack, Key::ArrowRight, source_list);
            presses(&mut stack, Key::ArrowDown, source_row);
            stack.open_focused_actions();
            press(&mut stack, Key::ArrowDown);
            let mut pick_focus = None;
            if picking {
                press(&mut stack, Key::Enter);
                let to = (source_list + moved.0) % lists;
                presses(&mut stack, Key::ArrowRight, moved.0);
                presses(&mut stack, Key::ArrowDown, moved.1);
                let rows = sizes[to];
                let was = if to == source_list { source_row } else { 0 };
                pick_focus = (rows > 0).then(|| (to, (was + moved.1) % rows));
            }
            let settled = stack.texts(SIZE);
            if !picking {
                prop_assert!(is_shown(&settled, "Act2"), "the action list is open");
                prop_assert_eq!(find(&settled, "Act2").color, FOCUS);
            }
            prop_assert_eq!(quiet(stack.take_events()), vec![]);

            stack.set_lists(acting_lists(&sizes, &after));

            prop_assert_eq!(stack.take_events(), vec![]);
            if picking {
                press(&mut stack, Key::Enter);
                let events = stack.take_events();
                match pick_focus {
                    Some((list_at, row_at)) if (list_at, row_at) != (source_list, source_row) => {
                        prop_assert_eq!(
                            events,
                            vec![action_picked(
                                2,
                                source_item,
                                source_list as u32,
                                Some(((list_at * 100 + row_at) as u32, list_at as u32)),
                            )]
                        );
                    }
                    Some(_) => prop_assert_eq!(events, vec![]),
                    None => {
                        prop_assert_eq!(events, vec![]);
                        press(&mut stack, Key::Escape);
                        let label = format!("r{}", after[source_list * 40 + source_row].0);
                        prop_assert!(
                            focused(&stack.texts(SIZE)).contains(&label.as_str()),
                            "Escape focuses the source row, so the pick was still on"
                        );
                    }
                }
            } else {
                let texts = stack.texts(SIZE);
                prop_assert!(is_shown(&texts, "Act1") && is_shown(&texts, "Act2"));
                prop_assert_eq!(find(&texts, "Act2").color, FOCUS);
                press(&mut stack, Key::Enter);
                prop_assert_eq!(stack.take_events(), vec![]);
                let label = format!("r{}", after[source_list * 40 + source_row].0);
                prop_assert_eq!(marked(&stack), vec![format!("» Act2: {label}")]);
            }
        }
    }

    #[test]
    fn set_lists_without_the_source_row_or_its_action_ends_the_pick_and_sends_nothing() {
        let picking = || {
            let mut stack = rb_stack();
            stack.open_focused_actions();
            press(&mut stack, Key::Enter);
            stack
        };
        let cases = [
            ("the list is gone", lists_of(vec![backpack()]), (20, 8)),
            ("the row is gone", rig_with(vec![bandage()]), (11, 7)),
            (
                "the action is gone",
                rig_with(vec![magazine(vec![unload()]), bandage()]),
                (10, 7),
            ),
            (
                "the row has no actions",
                rig_with(vec![magazine(vec![]), bandage()]),
                (10, 7),
            ),
        ];

        let mut kept = picking();
        kept.set_lists(rig_with(vec![magazine(vec![load(), unload()]), bandage()]));
        let kept_marks = marked(&kept);
        for (case, data, (item, list)) in cases {
            let mut stack = picking();
            let before = marked(&stack);
            stack.set_lists(data);
            let after = (marked(&stack), stack.take_events());
            press(&mut stack, Key::Enter);
            press(&mut stack, Key::Enter);
            let later = stack.take_events();

            assert_eq!(before, [PICKING_LOAD_FROM_MAGAZINE], "{case}");
            assert_eq!(after, (vec![], vec![]), "{case}");
            assert_eq!(
                later,
                [carried(item, list), dropped()],
                "{case}: no later key sends the action; the first Enter carries the focused row \
                 and the second puts it down where it was"
            );
        }
        assert_eq!(kept_marks, [PICKING_LOAD_FROM_MAGAZINE]);
    }

    #[test]
    fn while_actions_are_open_up_down_wrap_and_left_right_wheel_and_escape_back_do_nothing() {
        let mut stack = MenuStack::new();
        stack.push_lists(with_back(rig_and_backpack(), 99));
        let on_action = |stack: &MenuStack<u32>| -> String {
            let texts = stack.texts(SIZE);
            [LOAD_LABEL, "Unload"]
                .into_iter()
                .filter(|label| find(&texts, label).color == FOCUS)
                .collect::<Vec<_>>()
                .join(",")
        };
        stack.open_focused_actions();
        let mut seen = vec![on_action(&stack)];

        for key in [Key::ArrowUp, Key::ArrowDown, Key::ArrowDown, Key::ArrowDown] {
            press(&mut stack, key);
            seen.push(on_action(&stack));
        }
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::ArrowRight);
        stack.scroll(5.0, [0.0, 0.0], SIZE);
        let after_inert_keys = (
            on_action(&stack),
            focused(&stack.texts(SIZE)).contains(&"Magazine"),
        );
        let silent = stack.take_events();
        press(&mut stack, Key::Escape);
        let after_escape = (
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            stack.take_events(),
        );
        let mut long = MenuStack::new();
        long.push_lists(lists_of(vec![list(
            1,
            "A",
            (0..40)
                .map(|i| acting(row(&format!("r{i:02}"), None, None, i), vec![unload()]))
                .collect(),
        )]));
        long.open_focused_actions();
        long.scroll(5.0, [0.0, 0.0], SIZE);
        let after_wheel = long.texts(SIZE);

        assert_eq!(
            seen,
            [LOAD_LABEL, "Unload", LOAD_LABEL, "Unload", LOAD_LABEL]
        );
        assert_eq!(after_inert_keys, (LOAD_LABEL.to_owned(), true));
        assert_eq!(silent, []);
        assert_eq!(
            after_escape,
            (false, vec![]),
            "Escape closes and is not back"
        );
        assert_eq!(
            y_of(find(&after_wheel, "r00")),
            row_y(0),
            "the rows did not scroll"
        );
        assert!(is_shown(&after_wheel, "Unload"));
    }

    #[test]
    fn escape_right_click_or_a_click_outside_closes_the_actions_and_sends_nothing() {
        let closed_by = |close: &dyn Fn(&mut MenuStack<u32>)| {
            let mut stack = MenuStack::new();
            stack.push_lists(with_back(rig_and_backpack(), 99));
            stack.open_focused_actions();
            let was_open = is_shown(&stack.texts(SIZE), LOAD_LABEL);
            close(&mut stack);
            let texts = stack.texts(SIZE);
            (
                was_open,
                is_shown(&texts, LOAD_LABEL) || is_shown(&texts, "Unload"),
                stack.take_events(),
                marked(&stack),
                focused_labels(&stack),
            )
        };
        let expected = (
            true,
            false,
            vec![],
            Vec::<String>::new(),
            "Magazine,2".to_owned(),
        );

        let by_escape = closed_by(&|stack| press(stack, Key::Escape));
        let by_right_click = closed_by(&|stack| stack.right_click(over(0, 2, 0), SIZE));
        let by_right_click_elsewhere = closed_by(&|stack| stack.right_click(over(1, 2, 1), SIZE));
        let by_click_on_a_row = closed_by(&|stack| stack.click(over(1, 2, 0), SIZE, false));
        let by_click_on_nothing = closed_by(&|stack| stack.click([5.0, 5.0], SIZE, false));

        assert_eq!(by_escape, expected);
        assert_eq!(by_right_click, expected);
        assert_eq!(by_right_click_elsewhere, expected);
        assert_eq!(by_click_on_a_row, expected);
        assert_eq!(by_click_on_nothing, expected);
    }

    #[test]
    fn set_lists_keeps_the_focused_action_by_value_and_closes_when_the_row_loses_its_actions() {
        let colour_of = |stack: &MenuStack<u32>, label: &str| find(&stack.texts(SIZE), label).color;
        let mut stack = rb_stack();
        stack.open_focused_actions();
        press(&mut stack, Key::ArrowDown);

        stack.set_lists(rig_with(vec![magazine(vec![unload(), load()]), bandage()]));
        let reordered = (
            colour_of(&stack, "Unload"),
            colour_of(&stack, LOAD_LABEL),
            find(&stack.texts(SIZE), "Unload").offset[1],
        );
        stack.set_lists(rig_with(vec![magazine(vec![load()]), bandage()]));
        let clamped = (
            colour_of(&stack, LOAD_LABEL),
            is_shown(&stack.texts(SIZE), "Unload"),
        );
        stack.set_lists(rig_with(vec![magazine(vec![]), bandage()]));
        let lost_actions = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        stack.set_lists(rig_with(vec![magazine(vec![load(), unload()]), bandage()]));
        let not_reopened = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        let mut closed_by_the_data = Vec::new();
        for data in [lists_of(vec![backpack()]), rig_with(vec![bandage()])] {
            let mut other = rb_stack();
            other.open_focused_actions();
            other.set_lists(data);
            closed_by_the_data.push((
                is_shown(&other.texts(SIZE), LOAD_LABEL),
                other.take_events(),
            ));
        }

        assert_eq!(reordered, (FOCUS, COLOR, row_y(0) - 360.0));
        assert_eq!(clamped, (FOCUS, false));
        assert!(!lost_actions);
        assert!(!not_reopened);
        assert_eq!(closed_by_the_data, [(false, vec![]), (false, vec![])]);
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn a_target_in_the_source_rows_own_list_is_valid() {
        let data = lists_of(rig_and_backpack());
        let mut by_key = MenuStack::new();
        by_key.push_lists(data.clone());
        by_key.open_focused_actions();
        press(&mut by_key, Key::Enter);
        press(&mut by_key, Key::ArrowDown);
        press(&mut by_key, Key::Enter);
        let mut by_click = MenuStack::new();
        by_click.push_lists(data);
        by_click.right_click(over(0, 2, 0), SIZE);
        by_click.click([172.0, row_y(0)], SIZE, false);
        by_click.click(over(0, 2, 1), SIZE, false);

        let expected = vec![action_picked(LOAD, 10, 7, Some((11, 7)))];
        assert_eq!(by_key.take_events(), expected);
        assert_eq!(by_click.take_events(), expected);
        assert_eq!(marked(&by_key), Vec::<String>::new());
    }

    #[test]
    fn picking_the_source_row_itself_releases_and_sends_nothing() {
        let released_by = |release: &dyn Fn(&mut MenuStack<u32>)| {
            let mut stack = rb_stack();
            stack.open_focused_actions();
            press(&mut stack, Key::Enter);
            let was = marked(&stack);
            release(&mut stack);
            (
                was,
                marked(&stack),
                stack.take_events(),
                is_shown(&stack.texts(SIZE), LOAD_LABEL),
            )
        };
        let expected = (
            vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()],
            Vec::<String>::new(),
            vec![],
            false,
        );

        let by_enter = released_by(&|stack| press(stack, Key::Enter));
        let by_click = released_by(&|stack| stack.click(over(0, 2, 0), SIZE, false));

        assert_eq!(by_enter, expected);
        assert_eq!(by_click, expected);
    }

    #[test]
    fn enter_on_an_empty_list_or_a_click_on_no_row_keeps_picking() {
        let mut stack = stack_of(vec![
            rig(vec![magazine(vec![load()]), bandage()]),
            list(9, "Ground", Vec::new()),
        ]);
        stack.open_focused_actions();
        press(&mut stack, Key::Enter);
        let started = marked(&stack);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);
        let on_empty_list = (marked(&stack), stack.take_events());
        stack.click(over(1, 2, 0), SIZE, false);
        stack.click([5.0, 5.0], SIZE, false);
        stack.click(over(0, 2, 7), SIZE, false);
        let on_no_row = (marked(&stack), stack.take_events());
        stack.click(over(0, 2, 1), SIZE, false);
        let placed = (marked(&stack), stack.take_events());

        let picking = vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()];
        assert_eq!(started, picking);
        assert_eq!(on_empty_list, (picking.clone(), vec![]));
        assert_eq!(
            on_no_row,
            (
                picking,
                vec![
                    pressed_empty(Some(9)),
                    pressed_empty(None),
                    pressed_empty(Some(7))
                ]
            )
        );
        assert_eq!(
            placed,
            (vec![], vec![action_picked(LOAD, 10, 7, Some((11, 7)))])
        );
    }

    #[test]
    fn with_a_move_hold_opening_the_actions_does_nothing_and_a_right_click_releases() {
        let mut stack = rb_stack();
        press(&mut stack, Key::Enter);
        let held = marked(&stack);

        stack.open_focused_actions();
        let after_the_call = (
            marked(&stack),
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            stack.take_events(),
        );
        stack.right_click(over(0, 2, 0), SIZE);
        let after_right_click = (
            marked(&stack),
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            stack.take_events(),
        );
        stack.open_focused_actions();
        let reopened = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        assert_eq!(held, ["» Magazine"]);
        assert_eq!(
            after_the_call,
            (vec!["» Magazine".to_owned()], false, vec![carried(10, 7)]),
            "the carry started with Enter is told with the next events"
        );
        assert_eq!(after_right_click, (vec![], false, vec![dropped()]));
        assert!(reopened, "with nothing held, opening the actions works");
    }

    #[test]
    fn the_held_row_shows_the_action_label_only_during_a_target_pick() {
        let mut stack = rb_stack();

        press(&mut stack, Key::Enter);
        let moving = marked(&stack);
        press(&mut stack, Key::Enter);
        stack.open_focused_actions();
        press(&mut stack, Key::Enter);
        let picking = marked(&stack);
        let texts = stack.texts(SIZE);

        assert_eq!(moving, ["» Magazine"]);
        assert_eq!(picking, [PICKING_LOAD_FROM_MAGAZINE]);
        let held = find(&texts, PICKING_LOAD_FROM_MAGAZINE);
        assert_eq!(held.anchor, Anchor::Left, "still a left-aligned label");
        assert_eq!(
            held.color, FOCUS,
            "the focused held row keeps the focus colour"
        );
        assert!(is_shown(&texts, "2"), "the count is still drawn");
    }

    #[test]
    fn an_action_list_near_the_bottom_moves_up_inside_the_band() {
        let mut stack = stack_of(vec![list(
            1,
            "A",
            (0..20)
                .map(|i| {
                    acting(
                        row(&format!("r{i:02}"), None, None, i),
                        vec![load(), unload()],
                    )
                })
                .collect(),
        )]);
        // A single list starts at 480: 480 - 16 - 1280.
        let left = -816.0;
        presses(&mut stack, Key::ArrowDown, 16);
        stack.open_focused_actions();
        let fits = stack.texts(SIZE);
        press(&mut stack, Key::Escape);
        presses(&mut stack, Key::ArrowDown, 2);
        stack.open_focused_actions();
        let too_low = stack.texts(SIZE);

        assert_eq!(
            shape(&fits, LOAD_LABEL),
            (Anchor::Right, [left, 584.0 - 360.0], 18.0, FOCUS)
        );
        assert_eq!(y_of(find(&fits, "Unload")), 616.0);
        assert_eq!(
            shape(&too_low, LOAD_LABEL),
            (Anchor::Right, [left, 616.0 - 360.0], 18.0, FOCUS)
        );
        assert_eq!(
            y_of(find(&too_low, "Unload")),
            648.0,
            "the last action ends at the band's bottom, 664"
        );
        assert_eq!(y_of(find(&too_low, "r18")), row_y(18), "the rows stay put");
    }

    #[test]
    fn hover_focuses_an_action_and_elsewhere_changes_nothing_while_open() {
        let mut stack = rb_stack();
        stack.open_focused_actions();
        let colours = |stack: &MenuStack<u32>| {
            let texts = stack.texts(SIZE);
            (
                find(&texts, LOAD_LABEL).color,
                find(&texts, "Unload").color,
                focused(&texts).contains(&"Magazine"),
            )
        };

        stack.hover([172.0, row_y(1)], SIZE);
        let on_unload = colours(&stack);
        stack.hover(over(1, 2, 1), SIZE);
        stack.hover([5.0, 5.0], SIZE);
        stack.hover(over(0, 2, 7), SIZE);
        let elsewhere = colours(&stack);
        stack.hover([172.0, row_y(0)], SIZE);
        let on_load = colours(&stack);
        stack.hover([172.0, row_y(1)], SIZE);
        press(&mut stack, Key::Enter);

        assert_eq!(on_unload, (COLOR, FOCUS, true));
        assert_eq!(elsewhere, (COLOR, FOCUS, true));
        assert_eq!(on_load, (FOCUS, COLOR, true));
        assert_eq!(stack.take_events(), [action_picked(UNLOAD, 10, 7, None)]);
    }

    #[test]
    fn actions_of_a_row_moved_above_the_scroll_stay_inside_the_band() {
        let rows = |order: Vec<u32>| -> Vec<ListRow<u32>> {
            order
                .into_iter()
                .map(|i| {
                    acting(
                        row(&format!("r{i:02}"), None, None, i),
                        vec![load(), unload()],
                    )
                })
                .collect()
        };
        let mut stack = stack_of(vec![list(1, "A", rows((0..40).collect()))]);
        presses(&mut stack, Key::ArrowDown, 39);
        stack.open_focused_actions();
        stack.texts(SIZE);
        let moved: Vec<u32> = std::iter::once(39).chain(0..39).collect();

        stack.set_lists(lists_of(vec![list(1, "A", rows(moved))]));
        let open = stack.visible_rows(SIZE);
        press(&mut stack, Key::Escape);
        let closed = stack.visible_rows(SIZE);

        let added: Vec<Rect> = open
            .into_iter()
            .filter(|rect| !closed.contains(rect))
            .collect();
        assert_eq!(added.len(), 2, "the action list is still open");
        for rect in added {
            assert!(rect.min[1] >= 56.0, "{rect:?} is above the top band");
            assert!(rect.max[1] <= SIZE[1] - 56.0, "{rect:?} is below the band");
        }
    }

    #[test]
    fn renaming_the_pending_action_changes_the_held_rows_mark() {
        let mut stack = rb_stack();
        stack.open_focused_actions();
        press(&mut stack, Key::Enter);
        let renamed = action("Load rounds", LOAD, ActionTarget::AnotherRow);

        stack.set_lists(rig_with(vec![magazine(vec![renamed, unload()]), bandage()]));

        assert_eq!(marked(&stack), ["» Load rounds: Magazine"]);
    }

    fn new_row() -> ListRow<u32> {
        row("New", None, None, 12)
    }

    #[test]
    fn a_row_inserted_before_the_magazine_keeps_its_actions_open_on_the_magazine() {
        let mut stack = rb_stack();
        stack.open_focused_actions();

        stack.set_lists(rig_with(vec![
            new_row(),
            magazine(vec![load(), unload()]),
            bandage(),
        ]));
        let texts = stack.texts(SIZE);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);

        assert_eq!(
            shape(&texts, LOAD_LABEL),
            (
                Anchor::Right,
                [LEFT_OF_FIRST, row_y(1) - 360.0],
                18.0,
                FOCUS
            ),
            "the actions follow the magazine to its new row"
        );
        assert_eq!(stack.take_events(), [action_picked(UNLOAD, 10, 7, None)]);
    }

    #[test]
    fn a_row_inserted_before_the_source_row_keeps_the_target_pick_on_the_magazine() {
        let inserted = || rig_with(vec![new_row(), magazine(vec![load(), unload()]), bandage()]);
        let mut cancelled = rb_stack();
        cancelled.open_focused_actions();
        press(&mut cancelled, Key::Enter);
        cancelled.set_lists(inserted());
        let still_picking = marked(&cancelled);
        press(&mut cancelled, Key::Escape);
        let after_escape = (focused_labels(&cancelled), cancelled.take_events());
        let mut placed = rb_stack();
        placed.open_focused_actions();
        press(&mut placed, Key::Enter);
        placed.set_lists(inserted());
        press(&mut placed, Key::ArrowRight);
        press(&mut placed, Key::Enter);

        assert_eq!(still_picking, [PICKING_LOAD_FROM_MAGAZINE]);
        assert_eq!(after_escape, ("Magazine,2".to_owned(), vec![]));
        assert_eq!(
            placed.take_events(),
            [action_picked(LOAD, 10, 7, Some((20, 8)))]
        );
    }

    #[test]
    fn a_right_click_over_another_list_during_a_target_pick_focuses_the_source_row() {
        let mut stack = rb_stack();
        stack.open_focused_actions();
        press(&mut stack, Key::Enter);
        let picking = marked(&stack);

        stack.right_click(over(1, 2, 1), SIZE);

        assert_eq!(picking, [PICKING_LOAD_FROM_MAGAZINE]);
        assert_eq!(stack.take_events(), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
        assert_eq!(focused_labels(&stack), "Magazine,2");
        assert!(!is_shown(&stack.texts(SIZE), LOAD_LABEL), "nothing opened");
    }

    #[test]
    fn repeats_do_not_open_pick_or_place() {
        let repeat = |stack: &mut MenuStack<u32>, key| stack.on_key(Input::Key(key), true, true);
        let mut stack = rb_stack();

        stack.open_focused_actions();
        repeat(&mut stack, Key::Enter);
        let open_after_repeat = (
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            marked(&stack),
            stack.take_events(),
        );
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);
        repeat(&mut stack, Key::Enter);
        let picking_after_repeat = (marked(&stack), stack.take_events());
        press(&mut stack, Key::Enter);

        assert_eq!(open_after_repeat, (true, vec![], vec![]));
        assert_eq!(
            picking_after_repeat,
            (vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()], vec![])
        );
        assert_eq!(
            stack.take_events(),
            [action_picked(LOAD, 10, 7, Some((20, 8)))],
            "a real Enter still places"
        );
    }

    #[test]
    fn a_right_click_on_a_row_without_actions_focuses_it_and_on_empty_space_changes_nothing() {
        let mut stack = rb_stack();

        stack.right_click(over(0, 2, 1), SIZE);
        let on_bandage = (focused_labels(&stack), stack.texts(SIZE));
        stack.right_click(over(1, 2, 7), SIZE);
        let on_space = (focused_labels(&stack), stack.texts(SIZE));
        stack.right_click(over(0, 2, 0), SIZE);
        let on_magazine = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        assert_eq!(on_bandage.0, "Bandage,3");
        assert!(!is_shown(&on_bandage.1, LOAD_LABEL));
        assert!(!is_shown(&on_bandage.1, "Unload"));
        assert_eq!(on_space, on_bandage);
        assert!(on_magazine, "a row with actions still opens them");
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn actions_on_a_row_in_a_scrolled_list_lie_inside_the_band() {
        let mut stack = stack_of(vec![list(
            1,
            "A",
            (0..40)
                .map(|i| {
                    acting(
                        row(&format!("r{i:02}"), None, None, i),
                        vec![load(), unload()],
                    )
                })
                .collect(),
        )]);
        stack.scroll(30.0, [0.0, 0.0], SIZE);
        let closed = stack.visible_rows(SIZE);

        let mut extras = Vec::new();
        for visible_row in [0, 9, 18] {
            stack.hover(over(0, 1, visible_row), SIZE);
            stack.open_focused_actions();
            let open = stack.visible_rows(SIZE);
            press(&mut stack, Key::Escape);
            let added: Vec<Rect> = open
                .into_iter()
                .filter(|rect| !closed.contains(rect))
                .collect();
            extras.push((visible_row, added));
        }

        for (visible_row, added) in extras {
            assert_eq!(added.len(), 2, "row {visible_row}");
            for rect in added {
                assert!(rect.min[1] >= 56.0, "row {visible_row}: {rect:?}");
                assert!(rect.max[1] <= SIZE[1] - 56.0, "row {visible_row}: {rect:?}");
            }
        }
    }

    #[test]
    fn a_double_click_on_a_full_slot_picks_its_first_action() {
        let carbine = ListRow {
            actions: vec![unequip(), unload()],
            ..in_slot("Carbine", 11, 2)
        };
        let mut stack = gear_stack_with(vec![carbine]);
        let mut on_an_empty_slot = gear_stack();

        stack.click(over_slot(0, 1), SIZE, true);
        on_an_empty_slot.click(over_slot(1, 0), SIZE, true);

        assert_eq!(
            stack.take_events(),
            [selected(11, 40), action_picked(UNEQUIP, 11, 40, None)],
            "the item is selected once, then its first action is picked"
        );
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
        assert_eq!(on_an_empty_slot.take_events(), [pressed_empty(Some(40))]);
        assert_eq!(marked_cells(&on_an_empty_slot), Vec::<String>::new());
    }

    #[test]
    fn opening_and_a_right_click_on_an_empty_slot_open_no_actions() {
        let mut by_game = gear_stack();
        let mut by_click = gear_stack();
        let closed = by_game.visible_rows(SIZE);
        by_game.hover(over_slot(1, 0), SIZE);

        by_game.open_focused_actions();
        by_click.right_click(over_slot(1, 0), SIZE);

        for (how, stack) in [("opening", &mut by_game), ("right click", &mut by_click)] {
            assert_eq!(stack.visible_rows(SIZE), closed, "{how}: no action list");
            assert_eq!(stack.take_events(), [], "{how}");
        }
    }
}
