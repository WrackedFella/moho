use super::{KeyBarEntry, OpenLists};

impl<A> OpenLists<A> {
    /// Replaces the screen's key bar.
    pub(crate) fn set_bar(&mut self, bar: Vec<KeyBarEntry<A>>) {
        self.data.bar = bar;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moho_input::bindings::{Binding, Input};
    use moho_input::key::{Key, MouseButton};

    use super::super::fixtures::{
        COLOR, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, carried, focused_labels, is_shown,
        list, lists_of, marked, over, press, pressed_empty, presses, rig_and_backpack, row,
        rows_named,
    };
    use super::super::{ItemList, ItemLists, ListId, Rect, RowRef};
    use crate::menu::{MenuEvent, MenuStack, RowNode, RowRole};
    /// The middle of the second of two bar entries on `SIZE`.
    const CLOSE_ENTRY: [f32; 2] = [736.0, 692.0];
    /// A point in the bottom band left of both bar entries, under no list.
    const BESIDE_ENTRIES: [f32; 2] = [300.0, 692.0];
    /// The middle of the first of two bar entries on `SIZE`: 192 wide from x 448, in the 32-point
    /// strip centred in the bottom band.
    const FIRST_ENTRY: [f32; 2] = [544.0, 692.0];
    /// What the Details entry chooses.
    const DETAILS: u32 = 100;
    /// What the Close entry chooses.
    const CLOSE: u32 = 101;

    fn bar_entry(label: &str, bindings: Vec<Binding>, action: u32) -> KeyBarEntry<u32> {
        KeyBarEntry {
            label: label.to_owned(),
            bindings,
            greyed: false,
            hidden: false,
            action,
        }
    }

    /// Details on D, then Close on Tab.
    fn details_and_close() -> Vec<KeyBarEntry<u32>> {
        vec![
            bar_entry("Details", vec![Binding::key(Key::D)], DETAILS),
            bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
        ]
    }

    fn barred(lists: Vec<ItemList<u32>>, bar: Vec<KeyBarEntry<u32>>) -> ItemLists<u32> {
        ItemLists {
            bar,
            ..lists_of(lists)
        }
    }

    fn barred_stack(lists: Vec<ItemList<u32>>, bar: Vec<KeyBarEntry<u32>>) -> MenuStack<u32> {
        let mut stack = MenuStack::new();
        stack.push_lists(barred(lists, bar));
        stack
    }

    /// The event for choosing bar entry `action` with `focused` as `(item, list)`.
    fn bar_chosen(action: u32, focused: Option<(u32, u32)>) -> MenuEvent<u32> {
        MenuEvent::BarChosen {
            action,
            focused: focused.map(|(item, list)| RowRef {
                item,
                list: ListId(list),
            }),
            selected: None,
        }
    }

    /// The event for choosing bar entry `action` with `focused` and `selected` as `(item, list)`.
    fn bar_chosen_selecting(
        action: u32,
        focused: Option<(u32, u32)>,
        selected: Option<(u32, u32)>,
    ) -> MenuEvent<u32> {
        let row = |(item, list)| RowRef {
            item,
            list: ListId(list),
        };
        MenuEvent::BarChosen {
            action,
            focused: focused.map(row),
            selected: selected.map(row),
        }
    }

    /// The bar choices since the last call; every other event is dropped.
    fn bar_choices(stack: &mut MenuStack<u32>) -> Vec<MenuEvent<u32>> {
        stack
            .take_events()
            .into_iter()
            .filter(|event| matches!(event, MenuEvent::BarChosen { .. }))
            .collect()
    }

    /// Two lists of three rows: list 1 holds items 10, 11, 12 and list 2 holds 20, 21, 22.
    fn two_lists() -> Vec<ItemList<u32>> {
        vec![
            list(1, "A", rows_named("a", 3, 10)),
            list(2, "B", rows_named("b", 3, 20)),
        ]
    }

    #[test]
    fn a_lists_screen_draws_its_bar_entries_in_order_along_the_bottom() {
        let stack = barred_stack(two_lists(), details_and_close());

        let cells = stack.bar_cells(SIZE);

        assert_eq!(cells.len(), 2, "{cells:?}");
        assert_eq!(cells[0].label.as_deref(), Some("Details [D]"));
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
        assert!(
            cells
                .iter()
                .all(|cell| cell.color == COLOR && cell.width == 1.0)
        );
    }

    #[test]
    fn a_press_on_a_bar_entry_greyed_or_not_is_not_empty() {
        let mut greyed_bar = details_and_close();
        greyed_bar[0].greyed = true;
        let mut live = barred_stack(rig_and_backpack(), details_and_close());
        let mut greyed = barred_stack(rig_and_backpack(), greyed_bar);

        live.click(FIRST_ENTRY, SIZE, false);
        let on_live = live.take_events();
        greyed.click(FIRST_ENTRY, SIZE, false);
        let on_greyed = greyed.take_events();
        greyed.click(CLOSE_ENTRY, SIZE, false);
        let on_close = greyed.take_events();
        greyed.click(BESIDE_ENTRIES, SIZE, false);
        let beside = greyed.take_events();

        assert_eq!(on_live, [bar_chosen(DETAILS, Some((10, 7)))]);
        assert_eq!(
            on_greyed,
            [],
            "a greyed entry takes the press, tells nothing"
        );
        assert_eq!(on_close, [bar_chosen(CLOSE, Some((10, 7)))]);
        assert_eq!(
            beside,
            [pressed_empty(None)],
            "a press beside the entries is empty"
        );
    }

    #[test]
    fn a_press_in_the_bottom_band_between_bar_entries_or_on_a_hidden_entry_is_pressed_empty_in_no_list()
     {
        let mut hidden_bar = details_and_close();
        hidden_bar[0].hidden = true;
        let mut stack = barred_stack(rig_and_backpack(), details_and_close());
        let mut hidden = barred_stack(rig_and_backpack(), hidden_bar);

        stack.click(BESIDE_ENTRIES, SIZE, false);
        stack.click([900.0, 692.0], SIZE, false);
        let between = stack.take_events();
        hidden.click([500.0, 692.0], SIZE, false);
        let on_hidden = hidden.take_events();
        hidden.click([640.0, 692.0], SIZE, false);
        let on_lone = hidden.take_events();

        assert_eq!(between, [pressed_empty(None), pressed_empty(None)]);
        assert_eq!(
            on_hidden,
            [pressed_empty(None)],
            "no click on a hidden entry"
        );
        assert_eq!(on_lone, [bar_chosen(CLOSE, Some((10, 7)))]);
    }

    #[test]
    fn a_bar_choice_names_the_focused_row_of_the_focused_list() {
        let mut stack = barred_stack(two_lists(), details_and_close());

        press(&mut stack, Key::ArrowRight);
        presses(&mut stack, Key::ArrowDown, 2);
        press(&mut stack, Key::D);

        assert_eq!(
            bar_choices(&mut stack),
            [bar_chosen_selecting(DETAILS, Some((22, 2)), Some((22, 2)))],
            "the third row of the second list, which the arrows selected"
        );
    }

    #[test]
    fn a_bar_click_names_the_focused_row_too() {
        let mut stack = barred_stack(two_lists(), details_and_close());

        press(&mut stack, Key::ArrowDown);
        stack.click(FIRST_ENTRY, SIZE, false);

        assert_eq!(
            bar_choices(&mut stack),
            [bar_chosen_selecting(DETAILS, Some((11, 1)), Some((11, 1)))]
        );
    }

    #[test]
    fn a_bar_choice_on_an_empty_focused_list_names_no_row() {
        let lists = vec![
            list(1, "A", rows_named("a", 2, 10)),
            list(2, "B", Vec::new()),
        ];
        let mut stack = barred_stack(lists, details_and_close());

        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::D);
        stack.click(FIRST_ENTRY, SIZE, false);

        assert_eq!(
            bar_choices(&mut stack),
            [bar_chosen(DETAILS, None), bar_chosen(DETAILS, None)]
        );
    }

    #[test]
    fn a_bar_choice_changes_nothing_and_new_data_keeps_the_focus() {
        let data = barred(two_lists(), details_and_close());
        let mut stack = MenuStack::new();
        stack.push_lists(data.clone());
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::ArrowDown);
        let before = focused_labels(&stack);

        press(&mut stack, Key::D);
        let chosen = bar_choices(&mut stack);
        let after = (stack.top_lists().cloned(), focused_labels(&stack));
        let renamed = ItemLists {
            lists: vec![
                list(1, "A", rows_named("a", 3, 10)),
                list(2, "B", rows_named("x", 3, 20)),
            ],
            ..data.clone()
        };
        stack.set_lists(renamed);
        let answered = focused_labels(&stack);
        stack.pop();

        assert_eq!(before, "b01");
        assert_eq!(
            chosen,
            [bar_chosen_selecting(DETAILS, Some((21, 2)), Some((21, 2)))]
        );
        assert_eq!(
            after,
            (Some(data), "b01".to_owned()),
            "data and focus unchanged"
        );
        assert_eq!(
            answered, "x01",
            "the focused row is kept across the new data"
        );
        assert!(!stack.is_open(), "the choice pushed no screen");
    }

    #[test]
    fn the_bar_takes_no_key_or_click_while_actions_are_open() {
        let mut stack = barred_stack(rig_and_backpack(), details_and_close());
        press(&mut stack, Key::Space);
        let opened = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        press(&mut stack, Key::D);
        let by_key = bar_choices(&mut stack);
        let still_open = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        stack.click(FIRST_ENTRY, SIZE, false);
        let by_click = bar_choices(&mut stack);
        let closed_by_the_click = !is_shown(&stack.texts(SIZE), LOAD_LABEL);
        press(&mut stack, Key::D);
        let live_again = bar_choices(&mut stack);

        assert!(opened);
        assert_eq!(by_key, [], "the open action list owns every key");
        assert!(still_open, "a bar key does not close the actions");
        assert_eq!(by_click, [], "a click outside the actions only closes them");
        assert!(closed_by_the_click);
        assert_eq!(live_again, [bar_chosen(DETAILS, Some((10, 7)))]);
    }

    #[test]
    fn a_bar_choice_while_holding_keeps_the_hold() {
        let mut stack = barred_stack(
            vec![list(1, "A", rows_named("a", 3, 10))],
            details_and_close(),
        );
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowDown);

        press(&mut stack, Key::D);
        stack.click(FIRST_ENTRY, SIZE, false);

        assert_eq!(
            stack.take_events(),
            [
                carried(10, 1),
                bar_chosen(DETAILS, Some((11, 1))),
                bar_chosen(DETAILS, Some((11, 1)))
            ],
            "the focused row, not the held one"
        );
        assert_eq!(marked(&stack), ["» a00"], "the row is still held");
    }

    #[test]
    fn a_bar_choice_during_a_target_pick_keeps_the_pick() {
        let mut stack = barred_stack(rig_and_backpack(), details_and_close());
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        let picking = is_shown(&stack.texts(SIZE), PICKING_LOAD_FROM_MAGAZINE);

        press(&mut stack, Key::D);

        assert!(picking, "the load action waits for a target");
        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((10, 7)))]);
        assert!(
            is_shown(&stack.texts(SIZE), PICKING_LOAD_FROM_MAGAZINE),
            "the pick goes on"
        );
    }

    #[test]
    fn space_bound_on_the_bar_still_opens_the_rows_actions() {
        let bar = vec![
            bar_entry("Sort", vec![Binding::key(Key::Space)], DETAILS),
            bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
        ];
        let mut stack = barred_stack(rig_and_backpack(), bar);

        press(&mut stack, Key::Space);
        let opened = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        let by_space = bar_choices(&mut stack);
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Tab);

        assert!(opened, "Space opened the row's action list");
        assert_eq!(by_space, [], "Sort is not chosen");
        assert_eq!(
            stack.take_events(),
            [bar_chosen(CLOSE, Some((10, 7)))],
            "the bar works once the actions are closed"
        );
    }

    #[test]
    fn the_screens_own_keys_win_over_the_bar_on_a_lists_screen() {
        let reserved = [
            Input::Key(Key::ArrowUp),
            Input::Key(Key::ArrowDown),
            Input::Key(Key::ArrowLeft),
            Input::Key(Key::ArrowRight),
            Input::Key(Key::Enter),
            Input::Key(Key::Escape),
            Input::Key(Key::Space),
            Input::Mouse(MouseButton::Left),
            Input::Mouse(MouseButton::Right),
        ];
        for input in reserved {
            let bar = vec![
                bar_entry("Sort", vec![Binding::from(input)], DETAILS),
                bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
            ];
            let mut stack = barred_stack(rig_and_backpack(), bar);

            stack.on_key(input, true, false);
            let reserved_press = bar_choices(&mut stack);
            press(&mut stack, Key::Escape);
            press(&mut stack, Key::Tab);
            let control = bar_choices(&mut stack);

            assert_eq!(reserved_press, [], "{input:?} belongs to the screen");
            assert!(
                matches!(control[..], [MenuEvent::BarChosen { action: CLOSE, .. }]),
                "{input:?}: the bar is live again: {control:?}"
            );
        }
    }

    #[test]
    fn backspace_is_not_reserved_on_a_lists_screen_so_a_bar_entry_can_take_it() {
        let bar = vec![bar_entry(
            "Sort",
            vec![Binding::key(Key::Backspace)],
            DETAILS,
        )];
        let mut stack = barred_stack(two_lists(), bar);

        press(&mut stack, Key::Backspace);

        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((10, 1)))]);
    }

    #[test]
    fn a_lists_screen_exposes_its_bar_entries_as_button_nodes() {
        let mut bar = details_and_close();
        bar[0].greyed = true;
        let stack = barred_stack(two_lists(), bar);

        let nodes = stack.row_nodes(SIZE);

        assert_eq!(
            nodes,
            [
                RowNode {
                    rect: Rect {
                        min: [448.0, 676.0],
                        max: [640.0, 708.0],
                    },
                    label: "Details [D]".to_owned(),
                    role: RowRole::Button,
                    enabled: false,
                },
                RowNode {
                    rect: Rect {
                        min: [640.0, 676.0],
                        max: [832.0, 708.0],
                    },
                    label: "Close [Tab]".to_owned(),
                    role: RowRole::Button,
                    enabled: true,
                },
            ]
        );
    }

    #[test]
    fn a_greyed_entry_on_a_lists_screen_ignores_its_key_and_click() {
        let mut bar = details_and_close();
        bar[0].greyed = true;
        let mut stack = barred_stack(two_lists(), bar);

        press(&mut stack, Key::D);
        stack.click(FIRST_ENTRY, SIZE, false);
        let greyed = stack.take_events();
        press(&mut stack, Key::Tab);
        let enabled = stack.take_events();

        assert_eq!(
            greyed,
            [],
            "nothing is chosen and the click is not passed on"
        );
        assert_eq!(enabled, [bar_chosen(CLOSE, Some((10, 1)))]);
    }

    #[test]
    fn a_middle_mouse_binding_chooses_its_entry_once_on_a_lists_screen() {
        let middle = Input::Mouse(MouseButton::Middle);
        let bar = vec![bar_entry(
            "Sort",
            vec![Binding::mouse(MouseButton::Middle)],
            DETAILS,
        )];
        let mut stack = barred_stack(two_lists(), bar);

        stack.on_key(middle, true, false);
        stack.on_key(middle, true, true);
        stack.on_key(middle, false, false);

        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((10, 1)))]);
    }

    /// What the Use entry chooses.
    const USE: u32 = 102;
    /// The middle of a lone bar entry on `SIZE`.
    const LONE_ENTRY: [f32; 2] = [640.0, 692.0];

    /// One list of a medkit (item 10) and a bandage (item 11); list 1.
    fn pack() -> Vec<ItemList<u32>> {
        vec![list(
            1,
            "Pack",
            vec![
                row("Medkit", None, None, 10),
                row("Bandage", None, None, 11),
            ],
        )]
    }

    fn use_on_f() -> KeyBarEntry<u32> {
        bar_entry("Use", vec![Binding::key(Key::F)], USE)
    }

    fn hidden(entry: KeyBarEntry<u32>) -> KeyBarEntry<u32> {
        KeyBarEntry {
            hidden: true,
            ..entry
        }
    }

    #[test]
    fn a_bar_choice_names_the_selected_and_the_focused_row() {
        let mut stack = barred_stack(pack(), vec![use_on_f()]);
        stack.click(over(0, 1, 0), SIZE, false);
        stack.hover(over(0, 1, 1), SIZE);

        press(&mut stack, Key::F);
        let by_key = bar_choices(&mut stack);
        stack.click(LONE_ENTRY, SIZE, false);
        let by_click = bar_choices(&mut stack);

        let expected = [bar_chosen_selecting(USE, Some((11, 1)), Some((10, 1)))];
        assert_eq!(by_key, expected, "Medkit selected, Bandage focused");
        assert_eq!(by_click, expected);
    }

    #[test]
    fn a_bar_choice_with_nothing_selected_names_no_selection_and_the_focused_row() {
        let mut stack = barred_stack(pack(), vec![use_on_f()]);
        stack.hover(over(0, 1, 1), SIZE);

        press(&mut stack, Key::F);

        assert_eq!(
            bar_choices(&mut stack),
            [bar_chosen_selecting(USE, Some((11, 1)), None)]
        );
    }

    #[test]
    fn f_on_a_hidden_use_entry_chooses_it_naming_the_selection() {
        let mut stack = barred_stack(pack(), vec![hidden(use_on_f())]);
        stack.click(over(0, 1, 0), SIZE, false);

        let drawn = stack.bar_cells(SIZE);
        let nodes = stack.row_nodes(SIZE);
        press(&mut stack, Key::F);
        let by_key = bar_choices(&mut stack);
        stack.click(LONE_ENTRY, SIZE, false);
        let by_click = bar_choices(&mut stack);

        assert_eq!(drawn, [], "the bar does not draw Use");
        assert_eq!(nodes, [], "and it has no node for a reader");
        assert_eq!(
            by_key,
            [bar_chosen_selecting(USE, Some((10, 1)), Some((10, 1)))],
            "F still chooses it, naming Medkit as selected"
        );
        assert_eq!(by_click, [], "a hidden entry takes no click");
    }

    #[test]
    fn a_hidden_entry_takes_no_width_so_a_shown_one_sits_where_it_would_alone() {
        let bar = vec![
            hidden(use_on_f()),
            bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
        ];
        let mut stack = barred_stack(pack(), bar);

        let cells = stack.bar_cells(SIZE);
        stack.click(LONE_ENTRY, SIZE, false);

        assert_eq!(cells.len(), 1, "{cells:?}");
        assert_eq!(
            cells[0].rect,
            Rect {
                min: [544.0, 676.0],
                max: [736.0, 708.0],
            }
        );
        assert_eq!(bar_choices(&mut stack), [bar_chosen(CLOSE, Some((10, 1)))]);
    }

    #[test]
    fn a_hidden_and_greyed_entry_does_nothing() {
        let mut greyed = hidden(use_on_f());
        greyed.greyed = true;
        let mut stack = barred_stack(pack(), vec![greyed]);

        press(&mut stack, Key::F);
        stack.click(LONE_ENTRY, SIZE, false);

        assert_eq!(bar_choices(&mut stack), []);
    }
}
