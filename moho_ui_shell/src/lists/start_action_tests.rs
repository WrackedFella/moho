//! The game starting a row's action itself: the same result as picking it from the row's action
//! list, and nothing at all when the row cannot be acted on.

use moho_input::bindings::Binding;
use moho_input::key::Key;

use super::fixtures::{
    LOAD, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, UNLOAD, acting, action_picked, bandage,
    carried, dropped, focused_labels, gcell, gear_stack_with, grid_list, hold, in_slot, is_shown,
    list, lists_of, load, magazine, marked, marked_cells, moves, on_grid, over, press, rig, row,
    selected, stack_of, unload,
};
use super::{ItemLists, ListId, ListRow, RowAction, RowRef};
use crate::key_bar::KeyBarEntry;
use crate::menu::{MenuEvent, MenuItem, MenuScreen, MenuStack};

/// What the "Load" bar entry chooses; the game answers it by starting `LOAD` on the selected row.
const BAR_LOAD: u32 = 100;
const BAR_CLOSE: u32 = 101;
const BACK: u32 = 99;
/// The middle of the first of two bar entries on `SIZE`.
const FIRST_ENTRY: [f32; 2] = [544.0, 692.0];

fn at(item: u32, list: u32) -> RowRef<u32> {
    RowRef {
        item,
        list: ListId(list),
    }
}

fn bar_entry(label: &str, key: Key, action: u32) -> KeyBarEntry<u32> {
    KeyBarEntry {
        label: label.to_owned(),
        bindings: vec![Binding::key(key)],
        greyed: false,
        hidden: false,
        action,
    }
}

/// The rig (list 7: Magazine 10 offering Load and Unload, Bandage 11 with none) beside the
/// backpack (list 8: Ammo box 20 with none, Flask 21 offering `flask`), a "Load" bar entry on D
/// and Escape going back.
fn screen_with(flask: Vec<RowAction<u32>>) -> ItemLists<u32> {
    ItemLists {
        back: Some(BACK),
        bar: vec![
            bar_entry("Load", Key::D, BAR_LOAD),
            bar_entry("Close", Key::Tab, BAR_CLOSE),
        ],
        ..lists_of(vec![
            rig(vec![magazine(vec![load(), unload()]), bandage()]),
            list(
                8,
                "Backpack",
                vec![
                    row("Ammo box", None, None, 20),
                    acting(row("Flask", Some(1), Some("Water."), 21), flask),
                ],
            ),
        ])
    }
}

fn screen() -> ItemLists<u32> {
    screen_with(vec![unload()])
}

fn stack_with(data: ItemLists<u32>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack
}

/// Selects the row under `point` as the player does and returns the events that caused.
fn select(stack: &mut MenuStack<u32>, point: [f32; 2]) -> Vec<MenuEvent<u32>> {
    stack.click(point, SIZE, false);
    stack.left_release(point, SIZE);
    stack.take_events()
}

/// What the screen shows and where its focus is: everything a start must leave alone when it
/// starts nothing.
fn look(stack: &MenuStack<u32>) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        stack.texts(SIZE),
        stack.cells(SIZE),
        focused_labels(stack),
        marked(stack),
        stack.top_lists().cloned(),
        stack.popup(),
    )
}

#[test]
fn a_bar_entry_answered_by_a_start_waits_for_the_second_row() {
    let by_key: &dyn Fn(&mut MenuStack<u32>) = &|stack| press(stack, Key::D);
    let by_click: &dyn Fn(&mut MenuStack<u32>) = &|stack| stack.click(FIRST_ENTRY, SIZE, false);

    for (how, choose) in [("key", by_key), ("click", by_click)] {
        let mut stack = stack_with(screen());
        let on_select = select(&mut stack, over(0, 2, 0));
        choose(&mut stack);
        let chosen = stack.take_events();
        let started = match &chosen[..] {
            [
                MenuEvent::BarChosen {
                    selected: Some(row),
                    ..
                },
            ] => stack.start_action(row, &LOAD),
            other => panic!("{how}: expected one bar choice with a selection, got {other:?}"),
        };
        let asking = (marked(&stack), stack.take_events());
        stack.click(over(1, 2, 0), SIZE, false);
        let placed = (marked(&stack), stack.take_events());

        assert_eq!(on_select, [selected(10, 7)], "{how}");
        assert_eq!(
            chosen,
            [MenuEvent::BarChosen {
                action: BAR_LOAD,
                focused: Some(at(10, 7)),
                selected: Some(at(10, 7)),
            }],
            "{how}"
        );
        assert!(started, "{how}: the start is reported");
        assert_eq!(
            asking,
            (vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()], vec![]),
            "{how}: the screen asks for the second row, and tells the game nothing yet"
        );
        assert_eq!(
            placed,
            (vec![], vec![action_picked(LOAD, 10, 7, Some((20, 8)))]),
            "{how}: choosing Ammo box names it the target"
        );
    }
}

#[test]
fn escape_from_a_started_pick_focuses_its_row_and_keeps_the_screen_open() {
    let mut stack = stack_with(screen());
    press(&mut stack, Key::ArrowRight);
    press(&mut stack, Key::ArrowDown);
    let focus_before = focused_labels(&stack);
    let _ = stack.take_events();

    let started = stack.start_action(&at(10, 7), &LOAD);
    let asking = (marked(&stack), focused_labels(&stack));
    press(&mut stack, Key::Escape);
    let after = (
        marked(&stack),
        focused_labels(&stack),
        stack.take_events(),
        stack.is_open(),
        stack.top_lists().is_some(),
    );

    assert_eq!(focus_before, "Flask,1");
    assert!(started);
    assert_eq!(
        asking,
        (
            vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()],
            "» Load from stack: Magazine,2".to_owned()
        ),
        "the start focused the row it started on"
    );
    assert_eq!(
        after,
        (vec![], "Magazine,2".to_owned(), vec![], true, true),
        "nothing is asked for, the row has the focus, Escape did not go back"
    );
}

#[test]
fn starting_an_itself_action_looks_and_reports_as_picking_it_does() {
    let mut started = stack_with(screen());
    let mut picked = stack_with(screen());
    select(&mut started, over(0, 2, 1));
    select(&mut picked, over(0, 2, 1));

    let result = started.start_action(&at(21, 8), &UNLOAD);
    let events = started.take_events();
    let again = started.take_events();
    picked.right_click(over(1, 2, 1), SIZE);
    press(&mut picked, Key::Enter);
    let picked_events = picked.take_events();
    press(&mut started, Key::D);
    let bar_after_start = started.take_events();

    assert!(result);
    assert_eq!(events, [action_picked(UNLOAD, 21, 8, None)]);
    assert_eq!(events, picked_events, "the same event as picking it");
    assert_eq!(again, [], "the event is sent once");
    assert_eq!(started.texts(SIZE), picked.texts(SIZE), "the same screen");
    assert_eq!(focused_labels(&started), "Flask,1");
    assert_eq!(
        bar_after_start,
        [MenuEvent::BarChosen {
            action: BAR_LOAD,
            focused: Some(at(21, 8)),
            selected: Some(at(11, 7)),
        }],
        "the row took the focus and the selection stayed"
    );
}

#[test]
fn a_start_with_nothing_to_start_says_so_and_changes_nothing() {
    let mut stack = stack_with(screen());
    select(&mut stack, over(0, 2, 1));
    let cases = [
        ("the row does not offer it", at(11, 7), LOAD),
        ("the row offers other actions only", at(10, 7), 99),
        ("the row is gone", at(99, 7), LOAD),
        ("the row is in another list", at(10, 8), LOAD),
        ("the list is gone", at(10, 99), LOAD),
    ];
    let before = look(&stack);

    for (case, row, action) in cases {
        let started = stack.start_action(&row, &action);

        assert!(!started, "{case}");
        assert_eq!(look(&stack), before, "{case}: the screen is unchanged");
        assert_eq!(stack.take_events(), [], "{case}");
    }

    assert!(
        stack.start_action(&at(10, 7), &LOAD),
        "the same screen does start an action it offers"
    );
    assert_eq!(marked(&stack), [PICKING_LOAD_FROM_MAGAZINE]);
}

#[test]
fn a_row_the_screen_does_not_show_starts_nothing() {
    let medkit_without_a_cell = acting(row("Medkit", None, None, 2), vec![load()]);
    let mut grid = stack_of(vec![
        grid_list(
            10,
            "Inventory",
            8,
            vec![
                acting(on_grid("Rifle", 1, gcell(0, 0, 4, 1)), vec![load()]),
                medkit_without_a_cell,
            ],
        ),
        grid_list(20, "Crate", 8, vec![]),
    ]);
    let in_a_slot = |label: &str, item: u32, slot: u32| ListRow {
        actions: vec![load()],
        ..in_slot(label, item, slot)
    };
    let mut slots = gear_stack_with(vec![
        in_a_slot("Vest", 10, 3),
        in_a_slot("Gadget", 9, 99),
        acting(row("Loose", None, None, 8), vec![load()]),
    ]);
    let grid_before = look(&grid);
    let slots_before = look(&slots);

    let no_cell = grid.start_action(&at(2, 10), &LOAD);
    let grid_after = look(&grid);
    let grid_events = grid.take_events();
    let unknown_slot = slots.start_action(&at(9, 40), &LOAD);
    let no_slot = slots.start_action(&at(8, 40), &LOAD);
    let slots_after = look(&slots);
    let slot_events = slots.take_events();
    let on_the_grid = grid.start_action(&at(1, 10), &LOAD);
    let on_the_panel = slots.start_action(&at(10, 40), &LOAD);

    assert!(!no_cell, "a grid row with no cell");
    assert_eq!(grid_after, grid_before);
    assert_eq!(grid_events, []);
    assert!(!unknown_slot, "a slot that is not on the panel");
    assert!(!no_slot, "a slots row with no slot");
    assert_eq!(slots_after, slots_before);
    assert_eq!(slot_events, []);
    assert!(on_the_grid, "a grid row with a cell starts");
    assert!(on_the_panel, "a row in a slot on the panel starts");
    assert_eq!(
        (marked_cells(&grid), marked_cells(&slots)),
        (
            vec!["» Load from stack: Rifle".to_owned()],
            vec!["» Load from stack: Vest".to_owned()]
        )
    );
}

#[test]
fn a_start_lets_go_of_a_held_item_and_the_drag_behind_it() {
    let mut held = stack_with(screen());
    hold(&mut held, over(0, 2, 1));
    let holding = marked(&held);
    let mut dragged = stack_with(screen());
    dragged.click(over(0, 2, 1), SIZE, false);
    dragged.hover(over(0, 2, 0), SIZE);
    let dragging = dragged.lists_holding();
    dragged.take_events();

    let by_key = held.start_action(&at(10, 7), &LOAD);
    let by_drag = dragged.start_action(&at(10, 7), &LOAD);
    let key_asking = marked(&held);
    let drag_asking = marked(&dragged);
    dragged.hover(over(1, 2, 0), SIZE);
    dragged.left_release(over(1, 2, 0), SIZE);
    let released = (moves(&mut dragged), marked(&dragged));
    press(&mut held, Key::ArrowRight);
    press(&mut held, Key::Enter);
    let key_events = held.take_events();
    press(&mut dragged, Key::Enter);
    let drag_events = dragged.take_events();

    assert_eq!(holding, ["» Bandage"]);
    assert!(dragging, "the drag began");
    assert!(by_key && by_drag);
    assert_eq!(key_asking, [PICKING_LOAD_FROM_MAGAZINE], "Bandage let go");
    assert_eq!(drag_asking, [PICKING_LOAD_FROM_MAGAZINE], "Bandage let go");
    assert_eq!(
        released,
        (vec![], vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()]),
        "the release ends no move and the pick goes on"
    );
    assert_eq!(
        key_events,
        [
            carried(11, 7),
            dropped(),
            action_picked(LOAD, 10, 7, Some((20, 8)))
        ],
        "the hold's start and end are told, the end before the action"
    );
    assert_eq!(drag_events, [action_picked(LOAD, 10, 7, Some((20, 8)))]);
}

#[test]
fn a_start_on_a_menu_screen_or_no_screen_says_so() {
    let mut none: MenuStack<u32> = MenuStack::new();
    let mut under_a_menu = stack_with(screen());
    under_a_menu.push(MenuScreen {
        items: vec![MenuItem::Button {
            label: "Resume".to_owned(),
            action: 5,
            greyed: false,
        }],
        ..MenuScreen::default()
    });

    let on_nothing = none.start_action(&at(10, 7), &LOAD);
    let on_a_menu = under_a_menu.start_action(&at(10, 7), &LOAD);
    let menu_events = under_a_menu.take_events();
    under_a_menu.pop();
    let lists_after = (marked(&under_a_menu), under_a_menu.take_events());
    let on_the_lists = under_a_menu.start_action(&at(10, 7), &LOAD);

    assert!(!on_nothing);
    assert!(!none.is_open());
    assert_eq!(none.take_events(), []);
    assert!(!on_a_menu, "the menu is on top");
    assert_eq!(menu_events, []);
    assert_eq!(
        lists_after,
        (vec![], vec![]),
        "the lists below started nothing"
    );
    assert!(on_the_lists, "with the lists on top it starts");
}

#[test]
fn a_start_replaces_an_open_action_list_and_a_waiting_pick() {
    let mut open = stack_with(screen());
    open.open_focused_actions();
    let opened = is_shown(&open.texts(SIZE), LOAD_LABEL);
    let mut waiting = stack_with(screen_with(vec![load(), unload()]));
    waiting.open_focused_actions();
    press(&mut waiting, Key::Enter);
    let was_waiting = marked(&waiting);

    let over_the_list = open.start_action(&at(21, 8), &UNLOAD);
    let list_gone = !is_shown(&open.texts(SIZE), LOAD_LABEL);
    let list_events = open.take_events();
    let replaced = waiting.start_action(&at(21, 8), &LOAD);
    let now_waiting = marked(&waiting);
    let quiet_after = waiting.take_events();
    waiting.click(over(0, 2, 0), SIZE, false);
    let placed = waiting.take_events();

    assert!(opened);
    assert!(over_the_list);
    assert!(list_gone, "the action list closed");
    assert_eq!(list_events, [action_picked(UNLOAD, 21, 8, None)]);
    assert_eq!(focused_labels(&open), "Flask,1");
    assert_eq!(was_waiting, [PICKING_LOAD_FROM_MAGAZINE]);
    assert!(replaced);
    assert_eq!(now_waiting, ["» Load from stack: Flask"]);
    assert_eq!(quiet_after, []);
    assert_eq!(
        placed,
        [action_picked(LOAD, 21, 8, Some((10, 7)))],
        "the pick now waiting is Flask's, not Magazine's"
    );
}

#[test]
fn a_start_that_fails_leaves_a_held_item_a_waiting_pick_and_an_open_action_list_alone() {
    use super::fixtures::{gear_parts, slots_list};

    type Setup = fn(&mut MenuStack<u32>);
    let on_rows: [(&str, Setup); 3] = [
        ("a row held by key", |stack| hold(stack, over(0, 2, 1))),
        ("a pick waiting", |stack| {
            stack.open_focused_actions();
            press(stack, Key::Enter);
        }),
        ("an action list open", |stack| stack.open_focused_actions()),
    ];
    let on_shown: [(&str, Setup); 3] = [
        ("a row held by key", |stack| press(stack, Key::Enter)),
        ("a pick waiting", |stack| {
            stack.open_focused_actions();
            press(stack, Key::Enter);
        }),
        ("an action list open", |stack| stack.open_focused_actions()),
    ];
    let unshown = || {
        stack_of(vec![
            grid_list(
                10,
                "Inventory",
                8,
                vec![acting(on_grid("Rifle", 1, gcell(0, 0, 4, 1)), vec![load()])],
            ),
            slots_list(
                40,
                "Gear",
                gear_parts(),
                vec![acting(row("Loose", None, None, 8), vec![load()])],
            ),
        ])
    };
    let failing = [
        ("the row does not offer it", at(11, 7), LOAD),
        ("the row offers other actions only", at(10, 7), 99),
        ("the row is gone", at(99, 7), LOAD),
        ("the row is in another list", at(10, 8), LOAD),
    ];

    for (state, setup) in on_rows {
        let mut stack = stack_with(screen());
        setup(&mut stack);
        let set_up = stack.take_events();
        let expected = if state == "a row held by key" {
            vec![carried(11, 7)]
        } else {
            vec![]
        };
        assert_eq!(set_up, expected, "{state}: only a carry is told");
        for (case, on, action) in &failing {
            let before = look(&stack);

            let started = stack.start_action(on, action);

            assert!(!started, "{state}, {case}");
            assert_eq!(look(&stack), before, "{state}, {case}");
            assert_eq!(stack.take_events(), [], "{state}, {case}");
        }
    }
    for (state, setup) in on_shown {
        let mut stack = unshown();
        setup(&mut stack);
        let set_up = stack.take_events();
        let expected = if state == "a row held by key" {
            vec![carried(1, 10)]
        } else {
            vec![]
        };
        assert_eq!(set_up, expected, "{state}: only a carry is told");
        let before = look(&stack);

        let started = stack.start_action(&at(8, 40), &LOAD);

        assert!(!started, "{state}, a row the screen does not show");
        assert_eq!(look(&stack), before, "{state}, not shown");
        assert_eq!(stack.take_events(), [], "{state}");
    }
}

#[test]
fn a_failing_start_keeps_a_pending_press_and_a_successful_one_ends_it() {
    use super::fixtures::{CELL, gear_parts, over_cell, slots_list};

    let unshown = || {
        stack_of(vec![
            grid_list(
                10,
                "Inventory",
                8,
                vec![acting(on_grid("Rifle", 1, gcell(0, 0, 4, 1)), vec![load()])],
            ),
            slots_list(
                40,
                "Gear",
                gear_parts(),
                vec![acting(row("Loose", None, None, 8), vec![load()])],
            ),
        ])
    };
    let failing = [
        ("the row does not offer it", at(11, 7), LOAD),
        ("the row offers other actions only", at(10, 7), 99),
        ("the row is gone", at(99, 7), LOAD),
        ("the row is in another list", at(10, 8), LOAD),
    ];

    for (case, on, action) in &failing {
        let mut stack = stack_with(screen());
        stack.click(over(0, 2, 1), SIZE, false);
        let pressing = stack.lists_pressing();

        let started = stack.start_action(on, action);

        assert!(pressing, "{case}: the press is pending");
        assert!(!started, "{case}");
        assert!(stack.lists_pressing(), "{case}: the press is still pending");
    }
    let mut stack = unshown();
    stack.click(over_cell(344.0, CELL, 0, 0), SIZE, false);
    let pressing = stack.lists_pressing();
    let started = stack.start_action(&at(8, 40), &LOAD);
    assert!(pressing, "a row the screen does not show: pending");
    assert!(!started);
    assert!(
        stack.lists_pressing(),
        "a row the screen does not show: still pending"
    );

    let mut stack = stack_with(screen());
    stack.click(over(0, 2, 1), SIZE, false);
    let pressing = stack.lists_pressing();
    let started = stack.start_action(&at(10, 7), &UNLOAD);
    assert!(pressing && started);
    assert!(!stack.lists_pressing(), "a start ends the press");
}
