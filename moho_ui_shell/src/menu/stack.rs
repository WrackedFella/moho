//! Opening and closing the screens of a [`MenuStack`], and replacing the rows of the top one.

use moho_input::bindings::Modifiers;

use crate::lists::{ItemLists, OpenLists};

use super::{Layer, MenuItem, MenuScreen, MenuStack, Open, nearest_column};

/// Whether two rows are the same row of a game's screen across a `set_items`.
fn same_row<A: PartialEq>(old: &MenuItem<A>, new: &MenuItem<A>) -> bool {
    match (old, new) {
        (MenuItem::Control { action: was, .. }, MenuItem::Control { action: now, .. })
        | (MenuItem::Button { action: was, .. }, MenuItem::Button { action: now, .. }) => {
            was == now
        }
        (
            MenuItem::Details {
                action: was_action,
                slot: was_slot,
                ..
            },
            MenuItem::Details {
                action: now_action,
                slot: now_slot,
                ..
            },
        ) => was_action == now_action && was_slot == now_slot,
        (MenuItem::Setting(was), MenuItem::Setting(now)) => was == now,
        (MenuItem::GameSlider(was), MenuItem::GameSlider(now)) => was.key == now.key,
        (MenuItem::GameChoice(was), MenuItem::GameChoice(now)) => was.key == now.key,
        _ => false,
    }
}

/// Where the focus goes when `items` replace the rows it was on at `focus`: the same index if
/// that row is the same one, else the nearest row that is, else the index clamped to the rows.
fn refound_focus<A: PartialEq>(
    old: Option<&MenuItem<A>>,
    focus: usize,
    items: &[MenuItem<A>],
) -> usize {
    let clamped = focus.min(items.len().saturating_sub(1));
    let Some(old) = old else {
        return clamped;
    };
    if items.get(focus).is_some_and(|item| same_row(old, item)) {
        return focus;
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| same_row(old, item))
        .min_by_key(|(row, _)| row.abs_diff(focus))
        .map_or(clamped, |(row, _)| row)
}

impl<A> MenuStack<A> {
    /// Opens `screen` over the current one, focusing its first item and staging a copy of its
    /// settings values.
    pub fn push(&mut self, screen: MenuScreen<A>) {
        self.opening();
        self.screens.push(Layer::Menu(Open::new(screen)));
    }

    /// Readies the stack for a screen to open over the current one: a modifier released while no
    /// screen was open is forgotten, and no key down is a tap or a hold any more.
    fn opening(&mut self) {
        self.dragging = None;
        self.waiting.clear();
        if self.screens.is_empty() {
            self.forget_held_keys();
        }
    }

    /// Closes the top screen, discarding the values staged on it; the one below keeps the focus
    /// it had. No key down is a tap or a hold any more.
    pub fn pop(&mut self) {
        self.dragging = None;
        self.waiting.clear();
        self.screens.pop();
    }

    /// Closes every screen.
    pub fn clear(&mut self) {
        self.dragging = None;
        self.forget_held_keys();
        self.screens.clear();
    }

    /// Opens `lists` over the current screen, the first list focused on its first row.
    pub fn push_lists(&mut self, lists: ItemLists<A>) {
        self.opening();
        self.screens.push(Layer::Lists(OpenLists::new(lists)));
    }

    /// Replaces the top lists screen's data, keeping each list's focused row (clamped) and scroll
    /// by [`ListId`](crate::lists::ListId), the focused list while its id is present and a held row while its list and
    /// item remain, and the selection while its item stays in its own list; a selection that
    /// clears is reported by `SelectionChanged` with the next `take_events`. A carried item that
    /// is gone is reported first, by `CarryChanged { carried: None }`. Does nothing when the top
    /// screen is not a lists screen.
    pub fn set_lists(&mut self, lists: ItemLists<A>)
    where
        A: PartialEq,
    {
        if let Some(Layer::Lists(open)) = self.screens.last_mut() {
            self.events.extend(open.replace(lists));
        }
    }

    /// Forgets the held modifiers and the keys waiting to be a tap or a hold: their release went
    /// where the stack cannot see it, so a modifier counts again only once it is pressed again.
    pub(crate) fn forget_held_keys(&mut self) {
        self.modifiers = Modifiers::NONE;
        self.waiting.clear();
    }

    /// Ends a capture in progress without an event.
    pub fn cancel_capture(&mut self) {
        if let Some(Layer::Menu(open)) = self.screens.last_mut() {
            open.capturing = false;
            open.shell_note = None;
        }
    }
}

impl<A: PartialEq> MenuStack<A> {
    /// Replaces the top screen's items, keeping its column and scroll; a capture goes on only
    /// while the same `Control` row has the focus, else it ends without an event. The focus stays
    /// on the same row: the same index if the row there is the same one (see `same_row`),
    /// else the nearest row that is, else the old index clamped to the new rows.
    pub fn set_items(&mut self, items: Vec<MenuItem<A>>) {
        if let Some(Layer::Menu(open)) = self.screens.last_mut() {
            let old = open.screen.items.get(open.focus);
            let focus = refound_focus(old, open.focus, &items);
            let same = old
                .zip(items.get(focus))
                .is_some_and(|(old, new)| same_row(old, new));
            if focus != open.focus {
                open.reveal.set(true);
            }
            open.focus = focus;
            open.column = nearest_column(items.get(focus), open.column);
            open.screen.items = items;
            // A capture belongs to the row it started on and ends when that row is gone.
            if !(same && open.focused_is_control() && open.column.slot().is_some()) {
                open.capturing = false;
            }
            open.shell_note = None;
            open.notes_hidden = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use moho_input::bindings::{Input, Trigger};
    use moho_input::key::Key;
    use proptest::prelude::{prop_assert, proptest};

    use super::*;
    use crate::lists::ListId;
    use crate::menu::fixtures::{
        Act, Bind, SIZE, act, captured, chosen, controls_of, controls_stack, details, key_c,
        lists_of_acts, main_screen, press, row_shown, settings_screen, stack_of,
    };
    use crate::menu::{MenuEvent, Rect, Slot};

    #[test]
    fn pop_returns_to_the_previous_screens_focus() {
        let mut stack = stack_of(main_screen());
        press(&mut stack, Key::ArrowDown);
        stack.push(settings_screen());
        press(&mut stack, Key::ArrowDown);

        stack.pop();
        press(&mut stack, Key::Enter);

        assert_eq!(stack.top(), Some(&main_screen()));
        assert_eq!(chosen(&mut stack), [Act::Settings]);
    }

    #[test]
    fn a_pushed_screen_starts_with_its_first_item_focused() {
        let mut stack = stack_of(main_screen());
        press(&mut stack, Key::ArrowUp);
        stack.push(main_screen());

        press(&mut stack, Key::Enter);

        assert_eq!(chosen(&mut stack), [Act::Play]);
    }

    mod set_items_properties {
        use proptest::prelude::prop_assert_eq;

        use super::*;

        proptest! {
            #[test]
            fn set_items_with_the_focused_row_moved_keeps_the_focus_on_it(
                count in 2_usize..40,
                focus_seed in 0_usize..40,
                removed_seed in 0_usize..40,
                inserted in 0_usize..4,
                at_seed in 0_usize..60,
            ) {
                let focus = focus_seed % count;
                let removed = removed_seed % (focus + 1);
                let mut moved: Vec<MenuItem<Bind>> =
                    controls_of(count).into_iter().skip(removed).collect();
                let at = at_seed % (moved.len() + 1);
                for extra in 0..inserted {
                    moved.insert(
                        at,
                        details(1000 + extra, Slot::Primary, Trigger::Press, Modifiers::NONE),
                    );
                }
                let mut stack = controls_stack(controls_of(count));
                for _ in 0..focus {
                    key_c(&mut stack, Key::ArrowDown);
                }

                stack.set_items(moved);
                let drawn = row_shown(&stack, focus);
                let events = act(&mut stack);

                prop_assert!(drawn, "the focused row is scrolled into view");
                prop_assert_eq!(
                    events,
                    vec![captured(Bind::Row(focus), Slot::Primary, Input::Key(Key::Q))]
                );
            }
        }
    }

    fn move_requests(stack: &mut MenuStack<Act>) -> Vec<MenuEvent<Act>> {
        stack.take_events()
    }

    #[test]
    fn lists_push_over_a_menu_and_pop_back_to_its_focus() {
        let lists = lists_of_acts([2, 1]);
        let mut stack = stack_of(main_screen());
        press(&mut stack, Key::ArrowDown);

        stack.push_lists(lists.clone());
        let (menu_on_top, lists_on_top, open) = (
            stack.top().is_some(),
            stack.top_lists().cloned(),
            stack.is_open(),
        );
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);
        let first_row_was_focused = move_requests(&mut stack);
        stack.push(settings_screen());
        let menu_over_lists = (stack.top_lists().is_some(), stack.top().is_some());
        stack.pop();
        let lists_again = stack.top_lists().cloned();
        stack.pop();
        let menu_again = stack.top().cloned();
        press(&mut stack, Key::Enter);
        let chosen_after = chosen(&mut stack);

        assert!(!menu_on_top, "top() is None while a lists screen is on top");
        assert_eq!(lists_on_top, Some(lists.clone()));
        assert!(open);
        assert_eq!(
            first_row_was_focused,
            [
                MenuEvent::CarryChanged {
                    carried: Some(crate::lists::RowRef {
                        item: Act::Play,
                        list: ListId(10),
                    }),
                },
                MenuEvent::CarryChanged { carried: None },
                MenuEvent::MoveRequested {
                    item: Act::Play,
                    from: ListId(10),
                    to: ListId(20),
                    at: None,
                    onto: Some(Act::Quit),
                }
            ]
        );
        assert_eq!(menu_over_lists, (false, true));
        assert_eq!(lists_again, Some(lists));
        assert_eq!(menu_again, Some(main_screen()));
        assert_eq!(chosen_after, [Act::Settings], "the menu kept its focus");
        assert_eq!(stack.top_lists(), None);
    }

    #[test]
    fn escape_with_nothing_held_chooses_back() {
        let with_back = lists_of_acts([1, 1]);
        let without_back = crate::lists::ItemLists {
            back: None,
            ..lists_of_acts([1, 1])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(with_back.clone());

        press(&mut stack, Key::Escape);
        let escaped = move_requests(&mut stack);
        stack.on_key(Input::Key(Key::Escape), true, true);
        stack.on_key(Input::Key(Key::Escape), false, false);
        let repeat_and_release = move_requests(&mut stack);
        stack.pop();
        stack.push_lists(without_back);
        press(&mut stack, Key::Escape);
        let no_back = move_requests(&mut stack);

        assert_eq!(escaped, [MenuEvent::Chosen(Act::Back)]);
        assert_eq!(repeat_and_release, []);
        assert_eq!(no_back, []);
        assert!(stack.top_lists().is_some(), "no hidden pop");
    }

    #[test]
    fn set_lists_with_unchanged_data_after_a_selection_event_sends_nothing() {
        let selection = |item: Act, list: u32| MenuEvent::SelectionChanged {
            selected: Some(crate::lists::RowRef {
                item,
                list: ListId(list),
            }),
        };
        let mut stack = MenuStack::new();
        stack.push_lists(lists_of_acts([2, 2]));

        press(&mut stack, Key::ArrowDown);
        let selecting = stack.take_events();
        stack.set_lists(lists_of_acts([2, 2]));
        stack.set_lists(lists_of_acts([2, 2]));
        let unchanged = stack.take_events();
        stack.set_lists(lists_of_acts([0, 2]));
        let dropped = stack.take_events();
        stack.set_lists(lists_of_acts([0, 2]));
        stack.set_lists(lists_of_acts([0, 2]));
        let after_the_clear = stack.take_events();

        assert_eq!(selecting, [selection(Act::Play, 10)]);
        assert_eq!(unchanged, [], "the same data changes no selection");
        assert_eq!(
            dropped,
            [MenuEvent::SelectionChanged { selected: None }],
            "the list lost its rows: the game is told once"
        );
        assert_eq!(after_the_clear, [], "answering the clear changes nothing");
    }

    #[test]
    fn set_lists_with_a_menu_on_top_changes_nothing() {
        let mut stack = stack_of(main_screen());

        stack.set_lists(lists_of_acts([1, 1]));

        assert_eq!(stack.top(), Some(&main_screen()));
        assert_eq!(stack.top_lists(), None);
        stack.pop();
        assert!(!stack.is_open());
    }

    #[test]
    fn visible_rows_of_a_lists_screen_cover_every_title_and_visible_rows() {
        let mut stack = MenuStack::new();
        stack.push_lists(lists_of_acts([2, 40]));
        press(&mut stack, Key::ArrowRight);
        stack.scroll(5.0, [0.0, 0.0], SIZE);

        let rects = stack.visible_rows(SIZE);

        let rows = |left: f32, count: usize| -> Vec<Rect> {
            (0..count)
                .map(|i| Rect {
                    min: [left, 56.0 + 32.0 * i as f32],
                    max: [left + 320.0, 88.0 + 32.0 * i as f32],
                })
                .collect()
        };
        let in_band = |left: f32| {
            rects
                .iter()
                .filter(|r| r.min[0] >= left && r.max[0] <= left + 320.0 && r.max[1] <= 56.0)
                .count()
        };
        let below_band: Vec<Rect> = rects.iter().copied().filter(|r| r.max[1] > 56.0).collect();
        assert_eq!(rects.len(), 2 + 2 + 19);
        assert_eq!(in_band(288.0), 1, "the first list's title");
        assert_eq!(in_band(672.0), 1, "the second list's title");
        let mut expected = rows(288.0, 2);
        expected.extend(rows(672.0, 19));
        assert_eq!(below_band, expected);
        assert_eq!(MenuStack::<Act>::new().visible_rows(SIZE), []);
    }

    #[test]
    fn visible_rows_of_a_lists_screen_include_the_open_action_list() {
        use crate::lists::{ActionTarget, ItemList, ItemLists, ListRow, RowAction};
        let action = |label: &str, action| RowAction {
            label: label.to_owned(),
            action,
            target: ActionTarget::Itself,
        };
        let mut stack = MenuStack::new();
        stack.push_lists(ItemLists {
            lists: vec![ItemList {
                id: ListId(10),
                header: "Rig".into(),
                layout: crate::lists::ListLayout::Rows,
                rows: vec![ListRow {
                    label: "Magazine".to_owned(),
                    count: Some(2),
                    tooltip: None,
                    compared: None,
                    item: Act::Play,
                    actions: vec![action("Unload", Act::Quit), action("Load", Act::Settings)],
                    cell: None,
                    slot: None,
                    corners: crate::lists::Corners::default(),
                    overlay: None,
                }],
            }],
            back: Some(Act::Back),
            bar: Vec::new(),
            input: crate::lists::InputPassing::TakeAll,
            frame: None,
            prompts: Vec::new(),
        });
        let closed = stack.visible_rows(SIZE);

        stack.open_focused_actions();
        let open = stack.visible_rows(SIZE);
        press(&mut stack, Key::Escape);
        let closed_again = stack.visible_rows(SIZE);

        let extra: Vec<Rect> = open
            .iter()
            .copied()
            .filter(|rect| !closed.contains(rect))
            .collect();
        let first = Rect {
            min: [264.0, 56.0],
            max: [464.0, 88.0],
        };
        let second = Rect {
            min: [264.0, 88.0],
            max: [464.0, 120.0],
        };
        assert_eq!(closed.len(), 2, "the title and the one row");
        assert!(closed.iter().all(|rect| open.contains(rect)));
        for action_rect in [first, second] {
            assert!(
                extra.iter().any(|rect| rect.min[0] <= action_rect.min[0]
                    && rect.min[1] <= action_rect.min[1]
                    && rect.max[0] >= action_rect.max[0]
                    && rect.max[1] >= action_rect.max[1]),
                "{action_rect:?} is not covered by {extra:?}"
            );
        }
        assert!(
            extra.iter().all(|rect| rect.min[0] >= 264.0
                && rect.min[1] >= 56.0
                && rect.max[0] <= 464.0
                && rect.max[1] <= 120.0),
            "only the action list is added: {extra:?}"
        );
        assert_eq!(closed_again, closed);
    }

    mod pins {
        use super::*;
        use crate::lists::{ItemList, ListLayout, ListRow, Pin};

        fn ten(text: &str, _size: f32) -> f32 {
            text.chars().count() as f32 * 10.0
        }

        /// "Carried" (list 10: Rifle 1, Medkit 2) beside "Crate" (list 20: Stone 5); each row's
        /// tooltip reads "Tip" and its label.
        fn numbered() -> ItemLists<u32> {
            let list = |id: u32, rows: &[(&str, u32)]| ItemList {
                id: ListId(id),
                header: String::new().into(),
                layout: ListLayout::Rows,
                rows: rows
                    .iter()
                    .map(|(label, item)| ListRow {
                        tooltip: Some(format!("Tip {label}").into()),
                        ..ListRow::new(*label, *item)
                    })
                    .collect(),
            };
            ItemLists {
                lists: vec![
                    list(10, &[("Rifle", 1), ("Medkit", 2)]),
                    list(20, &[("Stone", 5)]),
                ],
                ..ItemLists::default()
            }
        }

        fn numbered_stack() -> MenuStack<u32> {
            let mut stack = MenuStack::new();
            stack.push_lists(numbered());
            stack
        }

        fn pinned<A>(item: A, list: u32, caption: &str, text: &str) -> Pin<A> {
            Pin {
                at: crate::lists::RowRef {
                    item,
                    list: ListId(list),
                },
                caption: Some(caption.to_owned()),
                tooltip: text.into(),
            }
        }

        fn lines(stack: &MenuStack<u32>) -> Vec<Vec<String>> {
            stack
                .tooltips(SIZE, &ten)
                .iter()
                .map(|paint| paint.texts.iter().map(|text| text.text.clone()).collect())
                .collect()
        }

        fn lines_of(texts: &[&str]) -> Vec<String> {
            texts.iter().map(|text| (*text).to_owned()).collect()
        }

        fn back_screen() -> MenuScreen<u32> {
            MenuScreen {
                items: vec![MenuItem::Button {
                    label: "Back".to_owned(),
                    action: 0,
                    greyed: false,
                }],
                ..MenuScreen::default()
            }
        }

        #[test]
        fn unpin_tooltip_removes_the_pin() {
            let mut stack = numbered_stack();
            stack.pin_tooltip(pinned(1, 10, "Details", "Note"));
            let pinned_lines = lines(&stack);

            stack.unpin_tooltip();
            let unpinned = (lines(&stack), stack.popup());
            stack.unpin_tooltip();
            let again = (lines(&stack), stack.popup());

            assert_eq!(pinned_lines, [lines_of(&["Details", "Note"])]);
            assert_eq!(unpinned, (vec![lines_of(&["Tip Rifle"])], None));
            assert_eq!(again, unpinned, "unpinning with no pin changes nothing");
        }

        #[test]
        fn pinning_an_item_its_list_does_not_hold_changes_nothing() {
            let mut stack = numbered_stack();
            let before = (lines(&stack), stack.popup());

            stack.pin_tooltip(pinned(99, 10, "Details", "Note"));
            stack.pin_tooltip(pinned(5, 10, "Details", "Note"));
            stack.pin_tooltip(pinned(1, 77, "Details", "Note"));
            let refused = (lines(&stack), stack.popup());
            stack.pin_tooltip(pinned(2, 10, "Kept", "Note"));
            stack.pin_tooltip(pinned(99, 10, "Details", "Other"));
            let kept = (lines(&stack), stack.popup());

            assert_eq!(before, (vec![lines_of(&["Tip Rifle"])], None));
            assert_eq!(refused, before, "Stone is in list 20, not list 10");
            assert_eq!(
                kept,
                (
                    vec![lines_of(&["Kept", "Note"])],
                    Some(crate::lists::Popup::Pinned)
                ),
                "a refused pin leaves the pin there"
            );
        }

        #[test]
        fn a_second_pin_replaces_the_first() {
            let mut stack = numbered_stack();

            stack.pin_tooltip(pinned(1, 10, "First", "One"));
            stack.pin_tooltip(pinned(2, 10, "Second", "Two"));
            let both_pinned = lines(&stack);
            stack.unpin_tooltip();
            let none_left = lines(&stack);

            assert_eq!(both_pinned, [lines_of(&["Second", "Two"])]);
            assert_eq!(none_left, [lines_of(&["Tip Rifle"])], "one unpin clears it");
        }

        #[test]
        fn pin_hide_and_popup_do_nothing_on_a_menu_screen() {
            let mut stack = stack_of(main_screen());

            stack.pin_tooltip(pinned(Act::Play, 10, "Details", "Note"));
            stack.hide_focused_tooltips();
            stack.unpin_tooltip();
            let on_the_menu = (stack.popup(), stack.tooltips(SIZE, &ten).len());
            stack.push_lists(lists_of_acts([2, 1]));
            let on_the_lists = (stack.popup(), stack.tooltips(SIZE, &ten).len());

            assert_eq!(on_the_menu, (None, 0));
            assert_eq!(
                on_the_lists,
                (None, 0),
                "the pin did not wait for a lists screen"
            );
            stack.pop();
            assert_eq!(stack.top(), Some(&main_screen()));
        }

        #[test]
        fn a_pin_hides_under_a_pushed_screen_and_goes_when_its_screen_pops() {
            let mut stack = numbered_stack();
            stack.pin_tooltip(pinned(1, 10, "Details", "Note"));
            let pinned_state = |stack: &MenuStack<u32>| (lines(stack), stack.popup());
            let showing = (
                vec![lines_of(&["Details", "Note"])],
                Some(crate::lists::Popup::Pinned),
            );

            let before = pinned_state(&stack);
            stack.push(back_screen());
            let under_a_menu = pinned_state(&stack);
            stack.pop();
            let menu_gone = pinned_state(&stack);
            stack.push_lists(numbered());
            let under_lists = pinned_state(&stack);
            stack.pop();
            let lists_gone = pinned_state(&stack);
            stack.pop();
            stack.push_lists(numbered());
            let new_screen = pinned_state(&stack);
            stack.pin_tooltip(pinned(1, 10, "Details", "Note"));
            stack.clear();
            stack.push_lists(numbered());
            let after_clear = pinned_state(&stack);

            assert_eq!(before, showing);
            assert_eq!(under_a_menu, (vec![], None));
            assert_eq!(menu_gone, showing, "popping shows it again");
            assert_eq!(
                under_lists,
                (vec![lines_of(&["Tip Rifle"])], None),
                "the screen over it has no pin"
            );
            assert_eq!(lists_gone, showing);
            let fresh = (vec![lines_of(&["Tip Rifle"])], None);
            assert_eq!(new_screen, fresh, "the pin went with its screen");
            assert_eq!(after_clear, fresh, "clear removes it too");
        }
    }
}
