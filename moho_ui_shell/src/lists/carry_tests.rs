//! The game carrying an item for the player, and being told when a carry starts and ends.

use moho_input::bindings::Binding;
use moho_input::key::Key;

use super::fixtures::focused_labels;
use super::fixtures::{
    CELL, LOAD, LOAD_LABEL, SIZE, UNLOAD, acting, action_picked, box_of, carried, cell_of, cleared,
    dropped, focused_cells, gcell, gear_stack_with, grid_list, in_slot, is_shown, list, lists_of,
    load, marked, marked_cells, marker_box, on_grid, over_cell, over_slot, press, pressed_empty,
    row, selected, unload,
};
use super::{ItemLists, ListId, Place, RowRef};
use crate::key_bar::KeyBarEntry;
use crate::menu::{MenuEvent, MenuItem, MenuScreen, MenuStack};

const INV: u32 = 1;
const CRATE: u32 = 2;
const BELT: u32 = 3;

const MAGAZINE: u32 = 10;
const BANDAGE: u32 = 11;
const RIFLE: u32 = 12;
const HIDDEN: u32 = 50;
const AMMO_BOX: u32 = 20;
const POUCH: u32 = 30;

const BACK: u32 = 99;
const BAR_FIRST: u32 = 100;
const BAR_CLOSE: u32 = 101;
/// The middle of the first of two bar entries on `SIZE`.
const FIRST_ENTRY: [f32; 2] = [544.0, 692.0];

/// The left edges of the inventory and the crate: two grids 8 wide and a rows list, at 1280 wide.
const INV_LEFT: f32 = 32.0;
const CRATE_LEFT: f32 = 480.0;

fn at(item: u32, list: u32) -> RowRef<u32> {
    RowRef {
        item,
        list: ListId(list),
    }
}

/// The inventory (a grid 8 wide: Magazine with Load and Unload at cell 4,0, Rifle with Unload over
/// cells 0 to 3, Bandage at 5,0), the crate (a grid 8 wide: Ammo box at 0,0) and the belt (a rows
/// list: Pouch). Escape goes back.
fn screen() -> ItemLists<u32> {
    ItemLists {
        back: Some(BACK),
        ..lists_of(vec![
            grid_list(
                INV,
                "Inventory",
                8,
                vec![
                    acting(
                        on_grid("Magazine", MAGAZINE, gcell(4, 0, 1, 1)),
                        vec![load(), unload()],
                    ),
                    acting(on_grid("Rifle", RIFLE, gcell(0, 0, 4, 1)), vec![unload()]),
                    on_grid("Bandage", BANDAGE, gcell(5, 0, 1, 1)),
                ],
            ),
            grid_list(
                CRATE,
                "Crate",
                8,
                vec![on_grid("Ammo box", AMMO_BOX, gcell(0, 0, 1, 1))],
            ),
            list(BELT, "Belt", vec![row("Pouch", None, None, POUCH)]),
        ])
    }
}

fn stack_with(data: ItemLists<u32>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack
}

fn stack() -> MenuStack<u32> {
    stack_with(screen())
}

/// A point over the middle of inventory cell `column`, `row`.
fn inv(column: u16, row: u16) -> [f32; 2] {
    over_cell(INV_LEFT, CELL, column, row)
}

fn magazine_at() -> [f32; 2] {
    inv(4, 0)
}

fn cell(column: u16, row: u16) -> Option<Place> {
    Some(Place::Cell(super::fixtures::pos(column, row)))
}

fn moved(item: u32, from: u32, to: u32, at: Option<Place>, onto: Option<u32>) -> MenuEvent<u32> {
    MenuEvent::MoveRequested {
        item,
        from: ListId(from),
        to: ListId(to),
        at,
        onto,
    }
}

/// The events since the last call but the selection changes and presses on empty space.
fn told(stack: &mut MenuStack<u32>) -> Vec<MenuEvent<u32>> {
    stack
        .take_events()
        .into_iter()
        .filter(|event| {
            !matches!(
                event,
                MenuEvent::SelectionChanged { .. } | MenuEvent::PressedEmpty { .. }
            )
        })
        .collect()
}

/// The screen with the Magazine carried by the game, and the events of that taken.
fn carrying_magazine() -> MenuStack<u32> {
    let mut stack = stack();
    let picked = stack.pick_up(&at(MAGAZINE, INV));
    stack.take_events();
    assert!(picked, "the game picked the Magazine up");
    stack
}

/// The screen with the Magazine carried, by the game or by Enter, then `keys` pressed; the
/// events so far are taken.
fn carrying_then(by_game: bool, keys: &[Key]) -> MenuStack<u32> {
    let mut stack = stack();
    if by_game {
        let picked = stack.pick_up(&at(MAGAZINE, INV));
        assert!(picked, "the game picked the Magazine up");
    } else {
        press(&mut stack, Key::Enter);
    }
    for key in keys {
        press(&mut stack, *key);
    }
    stack.take_events();
    stack
}

/// The screen with the player dragging the Magazine over the free cell 6,0, the events taken.
fn dragging_magazine() -> MenuStack<u32> {
    let mut stack = stack();
    stack.click(magazine_at(), SIZE, false);
    stack.hover(inv(6, 0), SIZE);
    stack.take_events();
    assert!(stack.lists_holding(), "the drag began");
    stack
}

/// What the screen shows and where its focus is: everything a call must leave alone when it
/// does nothing.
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
fn the_game_picks_up_the_named_item_as_enter_on_it_does() {
    let mut by_game = stack();
    by_game.click(magazine_at(), SIZE, false);
    by_game.left_release(magazine_at(), SIZE);
    by_game.hover(inv(5, 0), SIZE);
    by_game.take_events();
    let mut by_enter = stack();
    by_enter.click(magazine_at(), SIZE, false);
    by_enter.left_release(magazine_at(), SIZE);
    press(&mut by_enter, Key::Enter);
    by_enter.take_events();

    let picked = by_game.pick_up(&at(MAGAZINE, INV));
    let events = by_game.take_events();

    assert!(picked);
    assert_eq!(events, [carried(MAGAZINE, INV)], "the selection stays");
    assert_eq!(marked_cells(&by_game), ["» Magazine"]);
    assert_eq!(
        marker_box(&by_game),
        Some(box_of(INV_LEFT, CELL, &gcell(4, 0, 1, 1))),
        "the place marker is on its own cell"
    );
    assert_eq!(by_game.cells(SIZE), by_enter.cells(SIZE), "as after Enter");
    assert_eq!(by_game.texts(SIZE), by_enter.texts(SIZE));
}

#[test]
fn the_game_places_where_enter_would_and_the_carry_ends_before_the_move() {
    type Case<'a> = (&'a str, &'a [Key], u32, (u16, u16), Option<u32>);
    let cases: [Case; 3] = [
        ("a free cell", &[Key::ArrowDown], INV, (4, 1), None),
        (
            "over the rifle",
            &[Key::ArrowLeft; 4],
            INV,
            (0, 0),
            Some(RIFLE),
        ),
        (
            "in the crate, over the ammo box",
            &[Key::ArrowRight; 4],
            CRATE,
            (0, 0),
            Some(AMMO_BOX),
        ),
    ];

    for (case, keys, to, (column, row), onto) in cases {
        let mut by_game = carrying_then(true, keys);
        let mut by_enter = carrying_then(false, keys);
        let expected = [dropped(), moved(MAGAZINE, INV, to, cell(column, row), onto)];

        let placed = by_game.place();
        let events = by_game.take_events();
        press(&mut by_enter, Key::Enter);
        let enter_events = by_enter.take_events();

        assert!(placed, "{case}");
        assert_eq!(events, expected, "{case}: the end comes before the move");
        assert_eq!(events, enter_events, "{case}: as after Enter");
        assert_eq!(marked_cells(&by_game), Vec::<String>::new(), "{case}");
        assert!(!by_game.lists_holding(), "{case}: nothing is carried");
    }
}

#[test]
fn the_game_puts_an_item_back_and_the_screen_stays_open() {
    let mut stack = carrying_then(true, &[Key::ArrowDown]);

    let put_back = stack.put_back();
    let events = stack.take_events();

    assert!(put_back);
    assert_eq!(events, [dropped()], "no move, and not the back action");
    assert_eq!(marked_cells(&stack), Vec::<String>::new());
    assert!(!stack.lists_holding());
    assert!(stack.is_open());
    assert!(stack.top_lists().is_some(), "the screen is still open");
}

#[test]
fn every_start_of_a_carry_is_told_once() {
    type Start<'a> = (&'a str, &'a dyn Fn(&mut MenuStack<u32>));
    let by_game = |stack: &mut MenuStack<u32>| {
        assert!(stack.pick_up(&at(MAGAZINE, INV)));
    };
    let by_enter = |stack: &mut MenuStack<u32>| press(stack, Key::Enter);
    let by_drag = |stack: &mut MenuStack<u32>| {
        stack.click(magazine_at(), SIZE, false);
        stack.take_events();
        stack.hover(inv(6, 0), SIZE);
        stack.hover(inv(7, 0), SIZE);
    };
    let starts: [Start; 3] = [
        ("a pick-up by the game", &by_game),
        ("Enter", &by_enter),
        ("dragging it with the mouse", &by_drag),
    ];

    for (start, begin) in starts {
        let mut stack = stack();

        begin(&mut stack);
        let events = told(&mut stack);
        let again = stack.take_events();

        assert_eq!(events, [carried(MAGAZINE, INV)], "{start}: told once");
        assert_eq!(again, [], "{start}");
    }
}

#[test]
fn every_end_of_a_carry_is_told_once_and_first() {
    type End = fn(&mut MenuStack<u32>);
    let cases: [(&str, End, Vec<MenuEvent<u32>>); 8] = [
        (
            "the game places it on a free cell",
            |stack| {
                press(stack, Key::ArrowDown);
                stack.place();
            },
            vec![dropped(), moved(MAGAZINE, INV, INV, cell(4, 1), None)],
        ),
        (
            "the game places it where it came from",
            |stack| {
                stack.place();
            },
            vec![dropped()],
        ),
        (
            "the game puts it back",
            |stack| {
                stack.put_back();
            },
            vec![dropped()],
        ),
        (
            "Enter on a free cell",
            |stack| {
                press(stack, Key::ArrowDown);
                press(stack, Key::Enter);
            },
            vec![dropped(), moved(MAGAZINE, INV, INV, cell(4, 1), None)],
        ),
        (
            "Enter where it came from",
            |stack| press(stack, Key::Enter),
            vec![dropped()],
        ),
        ("Escape", |stack| press(stack, Key::Escape), vec![dropped()]),
        (
            "a right click",
            |stack| stack.right_click(inv(6, 0), SIZE),
            vec![dropped()],
        ),
        (
            "a click on a free cell",
            |stack| stack.click(inv(6, 0), SIZE, false),
            vec![dropped(), moved(MAGAZINE, INV, INV, cell(6, 0), None)],
        ),
    ];

    for (end, act, expected) in cases {
        let mut stack = carrying_magazine();

        act(&mut stack);
        let events = stack.take_events();
        let again = stack.take_events();

        assert_eq!(events, expected, "{end}");
        assert_eq!(again, [], "{end}: told once");
        assert_eq!(marked_cells(&stack), Vec::<String>::new(), "{end}");
    }
}

#[test]
fn a_drag_let_go_outside_every_list_ends_the_carry() {
    let releases = [
        ("outside every list", [1.0, 1.0]),
        ("back on the spot it began", magazine_at()),
    ];

    for (case, point) in releases {
        let mut stack = stack();
        stack.click(magazine_at(), SIZE, false);
        stack.take_events();

        stack.hover(inv(6, 0), SIZE);
        let began = told(&mut stack);
        stack.hover(point, SIZE);
        stack.left_release(point, SIZE);
        let ended = stack.take_events();

        assert_eq!(began, [carried(MAGAZINE, INV)], "{case}");
        assert_eq!(ended, [dropped()], "{case}: no move is asked for");
        assert!(!stack.lists_holding(), "{case}");
    }
}

#[test]
fn an_action_started_or_double_clicked_on_another_item_ends_the_carry_first() {
    let mut started = carrying_magazine();
    let mut waits = stack();
    let picked = waits.pick_up(&at(RIFLE, INV));
    waits.take_events();
    assert!(picked, "the game picked the Rifle up");
    let mut double = carrying_magazine();

    let starts = started.start_action(&at(RIFLE, INV), &UNLOAD);
    let start_events = started.take_events();
    let starts_a_wait = waits.start_action(&at(MAGAZINE, INV), &LOAD);
    let wait_events = waits.take_events();
    double.click(inv(0, 0), SIZE, true);
    let double_events = double.take_events();

    assert!(starts);
    assert_eq!(
        start_events,
        [dropped(), action_picked(UNLOAD, RIFLE, INV, None)]
    );
    assert!(starts_a_wait);
    assert_eq!(wait_events, [dropped()], "waiting for an item is no carry");
    assert_eq!(
        double_events,
        [
            dropped(),
            selected(RIFLE, INV),
            action_picked(UNLOAD, RIFLE, INV, None)
        ],
        "before the selection and the action"
    );
}

#[test]
fn a_button_still_down_moves_and_places_nothing_once_the_carry_is_placed_or_put_back() {
    type Call = fn(&mut MenuStack<u32>);
    let calls: [(&str, Call, Vec<MenuEvent<u32>>); 3] = [
        (
            "the game places it",
            |stack| {
                stack.place();
            },
            vec![dropped(), moved(MAGAZINE, INV, INV, cell(6, 0), None)],
        ),
        (
            "the game puts it back",
            |stack| {
                stack.put_back();
            },
            vec![dropped()],
        ),
        (
            "Enter places it",
            |stack| press(stack, Key::Enter),
            vec![dropped(), moved(MAGAZINE, INV, INV, cell(6, 0), None)],
        ),
    ];

    for (call, act, expected) in calls {
        let mut stack = dragging_magazine();

        act(&mut stack);
        let first = stack.take_events();
        stack.hover(inv(7, 0), SIZE);
        stack.left_release(inv(7, 0), SIZE);
        let rest = stack.take_events();

        assert_eq!(first, expected, "{call}");
        assert_eq!(rest, [], "{call}: the pointer and the release do nothing");
        assert!(!stack.lists_holding(), "{call}");
        assert_eq!(marked_cells(&stack), Vec::<String>::new(), "{call}");
    }
}

#[test]
fn an_item_picked_up_by_the_game_during_a_drag_stays_carried_when_the_button_is_let_go() {
    let cases = [
        ("the dragged item", MAGAZINE, "» Magazine", vec![]),
        (
            "another item",
            BANDAGE,
            "» Bandage",
            vec![carried(BANDAGE, INV)],
        ),
    ];

    for (case, item, label, expected) in cases {
        let mut stack = dragging_magazine();

        let picked = stack.pick_up(&at(item, INV));
        let at_pick_up = stack.take_events();
        stack.hover(inv(7, 0), SIZE);
        stack.left_release(inv(7, 0), SIZE);
        let rest = stack.take_events();

        assert!(picked, "{case}");
        assert_eq!(at_pick_up, expected, "{case}");
        assert_eq!(rest, [], "{case}: the release changes nothing");
        assert_eq!(marked_cells(&stack), [label], "{case}: still carried");
    }
}

#[test]
fn a_click_or_a_press_on_nothing_is_not_a_carry() {
    let mut clicked = stack();
    let mut nudged = stack();
    let mut on_nothing = stack();
    let mut outside = stack();

    clicked.click(magazine_at(), SIZE, false);
    clicked.left_release(magazine_at(), SIZE);
    nudged.click(magazine_at(), SIZE, false);
    nudged.hover([magazine_at()[0] + 3.0, magazine_at()[1]], SIZE);
    nudged.left_release(magazine_at(), SIZE);
    on_nothing.click(inv(7, 1), SIZE, false);
    on_nothing.left_release(inv(7, 1), SIZE);
    outside.click([1.0, 1.0], SIZE, false);
    outside.left_release([1.0, 1.0], SIZE);

    assert_eq!(clicked.take_events(), [selected(MAGAZINE, INV)]);
    assert_eq!(nudged.take_events(), [selected(MAGAZINE, INV)]);
    assert_eq!(on_nothing.take_events(), [pressed_empty(Some(INV))]);
    assert_eq!(outside.take_events(), [pressed_empty(None)]);
}

#[test]
fn an_action_waiting_for_its_second_item_is_not_a_carry_and_the_game_can_place_or_end_it() {
    let mut by_game = stack();
    let mut by_keys = stack();
    let mut ended = stack();

    let started = by_game.start_action(&at(MAGAZINE, INV), &LOAD);
    let start_events = by_game.take_events();
    by_game.hover(over_cell(CRATE_LEFT, CELL, 0, 0), SIZE);
    let waiting = marked_cells(&by_game);
    let placed = by_game.place();
    let place_events = by_game.take_events();
    by_keys.open_focused_actions();
    press(&mut by_keys, Key::Enter);
    let key_events = by_keys.take_events();
    ended.start_action(&at(MAGAZINE, INV), &LOAD);
    ended.take_events();
    let put_back = ended.put_back();
    let end_events = ended.take_events();

    assert!(started);
    assert_eq!(start_events, [], "waiting is told as no carry");
    assert_eq!(waiting, ["» Load from stack: Magazine"]);
    assert!(placed);
    assert_eq!(
        place_events,
        [action_picked(LOAD, MAGAZINE, INV, Some((AMMO_BOX, CRATE)))],
        "as after Enter on the Ammo box"
    );
    assert_eq!(marked_cells(&by_game), Vec::<String>::new());
    assert_eq!(key_events, [], "an action started by keys is no carry");
    assert!(by_keys.lists_picking());
    assert!(put_back, "the wait had an end");
    assert_eq!(end_events, [], "ending a wait is told as no carry");
    assert_eq!(marked_cells(&ended), Vec::<String>::new());
    assert_eq!(focused_cells(&ended), ["Magazine"], "as after Escape");
    assert!(ended.top_lists().is_some(), "the screen stays open");
}

#[test]
fn with_nothing_to_do_each_call_says_so_and_changes_nothing() {
    let mut data = screen();
    data.lists[0].rows.push(row("Hidden", None, None, HIDDEN));
    let mut stack = stack_with(data);
    let before = look(&stack);

    let gone = stack.pick_up(&at(99, INV));
    let in_another_list = stack.pick_up(&at(MAGAZINE, CRATE));
    let list_gone = stack.pick_up(&at(MAGAZINE, 99));
    let not_shown = stack.pick_up(&at(HIDDEN, INV));
    let places = stack.place();
    let puts_back = stack.put_back();

    assert!(!gone, "an item no longer there");
    assert!(!in_another_list);
    assert!(!list_gone);
    assert!(!not_shown, "a row the screen does not show");
    assert!(!places);
    assert!(!puts_back);
    assert_eq!(look(&stack), before);
    assert_eq!(stack.take_events(), []);
    assert!(
        stack.pick_up(&at(MAGAZINE, INV)),
        "the same screen does carry a row it shows"
    );
}

#[test]
fn picking_up_a_second_item_names_it_once_and_a_failed_one_keeps_the_first() {
    let mut stack = stack();

    let first = stack.pick_up(&at(RIFLE, INV));
    let first_events = stack.take_events();
    let second = stack.pick_up(&at(MAGAZINE, INV));
    let second_events = stack.take_events();
    let failed = stack.pick_up(&at(99, INV));
    let failed_events = stack.take_events();

    assert!(first);
    assert_eq!(first_events, [carried(RIFLE, INV)]);
    assert!(second);
    assert_eq!(
        second_events,
        [carried(MAGAZINE, INV)],
        "no nothing between the two"
    );
    assert_eq!(marked_cells(&stack), ["» Magazine"]);
    assert_eq!(
        cell_of(&stack, "Rifle").rect,
        box_of(INV_LEFT, CELL, &gcell(0, 0, 4, 1)),
        "the Rifle is where it was"
    );
    assert!(!failed);
    assert_eq!(failed_events, []);
    assert_eq!(marked_cells(&stack), ["» Magazine"], "the first is kept");
}

#[test]
fn a_click_on_the_bar_leaves_the_place_the_arrows_chose() {
    let mut data = screen();
    data.bar = vec![
        bar_entry("Load", Key::D, BAR_FIRST),
        bar_entry("Close", Key::Tab, BAR_CLOSE),
    ];
    let mut stack = stack_with(data);
    assert!(stack.pick_up(&at(MAGAZINE, INV)));
    press(&mut stack, Key::ArrowDown);
    stack.take_events();
    let chosen = marker_box(&stack);

    stack.hover(FIRST_ENTRY, SIZE);
    let after_the_pointer = marker_box(&stack);
    stack.click(FIRST_ENTRY, SIZE, false);
    let after_the_click = marker_box(&stack);
    let bar_events = stack.take_events();
    let placed = stack.place();
    let place_events = stack.take_events();

    assert_eq!(chosen, Some(box_of(INV_LEFT, CELL, &gcell(4, 1, 1, 1))));
    assert_eq!(after_the_pointer, chosen, "the marker stays where it was");
    assert_eq!(after_the_click, chosen);
    assert_eq!(
        bar_events,
        [MenuEvent::BarChosen {
            action: BAR_FIRST,
            focused: Some(at(MAGAZINE, INV)),
            selected: None,
        }],
        "the click carries nothing to an end"
    );
    assert!(placed);
    assert_eq!(
        place_events,
        [dropped(), moved(MAGAZINE, INV, INV, cell(4, 1), None)],
        "the item goes where the marker showed"
    );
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

#[test]
fn placing_a_waiting_action_on_an_empty_slot_says_so_and_keeps_waiting() {
    let vest = super::ListRow {
        actions: vec![load()],
        ..in_slot("Vest", 10, 3)
    };
    let mut stack = gear_stack_with(vec![vest]);
    assert!(stack.start_action(&at(10, 40), &LOAD));
    stack.hover(over_slot(0, 1), SIZE);
    let waiting = marked_cells(&stack);

    let placed = stack.place();
    let events = stack.take_events();
    let still_waiting = marked_cells(&stack);
    let put_back = stack.put_back();
    let after_the_end = marked_cells(&stack);

    assert_eq!(waiting, ["» Load from stack: Vest"]);
    assert!(!placed, "the empty Long gun 1 slot has no item");
    assert_eq!(events, []);
    assert_eq!(still_waiting, waiting, "it goes on waiting, as with Enter");
    assert!(put_back, "the wait can still be ended");
    assert_eq!(after_the_end, Vec::<String>::new());
}

#[test]
fn on_a_menu_screen_or_no_screen_each_call_says_so() {
    let menu = || MenuScreen {
        items: vec![MenuItem::Button {
            label: "Resume".to_owned(),
            action: 5,
            greyed: false,
        }],
        ..MenuScreen::default()
    };
    let mut none: MenuStack<u32> = MenuStack::new();
    let mut under_a_menu = carrying_magazine();
    under_a_menu.push(menu());

    let on_nothing = (
        none.pick_up(&at(MAGAZINE, INV)),
        none.place(),
        none.put_back(),
    );
    let on_a_menu = (
        under_a_menu.pick_up(&at(RIFLE, INV)),
        under_a_menu.place(),
        under_a_menu.put_back(),
    );
    let menu_events = under_a_menu.take_events();
    under_a_menu.pop();
    let after_the_pop = (marked_cells(&under_a_menu), under_a_menu.take_events());
    let put_back = under_a_menu.put_back();

    assert_eq!(on_nothing, (false, false, false));
    assert!(!none.is_open());
    assert_eq!(none.take_events(), []);
    assert_eq!(on_a_menu, (false, false, false), "the menu is on top");
    assert_eq!(menu_events, []);
    assert_eq!(
        after_the_pop,
        (vec!["» Magazine".to_owned()], vec![]),
        "the item stays carried under a screen, and nothing is told"
    );
    assert!(put_back, "with the lists on top the call works");
    assert_eq!(under_a_menu.take_events(), [dropped()]);
}

#[test]
fn picking_up_closes_an_open_action_list_and_replaces_a_waiting_action() {
    let mut open = stack();
    open.open_focused_actions();
    open.take_events();
    let opened = is_shown(&open.texts(SIZE), LOAD_LABEL);
    let mut waiting = stack();
    waiting.start_action(&at(MAGAZINE, INV), &LOAD);
    waiting.take_events();
    let was_waiting = waiting.lists_picking();

    let over_the_list = open.pick_up(&at(RIFLE, INV));
    let list_events = open.take_events();
    let replaced = waiting.pick_up(&at(RIFLE, INV));
    let wait_events = waiting.take_events();

    assert!(opened);
    assert!(over_the_list);
    assert!(
        !is_shown(&open.texts(SIZE), LOAD_LABEL),
        "the action list closed"
    );
    assert_eq!(list_events, [carried(RIFLE, INV)]);
    assert_eq!(marked_cells(&open), ["» Rifle"]);
    assert!(was_waiting);
    assert!(replaced);
    assert_eq!(wait_events, [carried(RIFLE, INV)]);
    assert!(!waiting.lists_picking(), "the wait is replaced");
    assert_eq!(marked_cells(&waiting), ["» Rifle"]);
}

#[test]
fn a_drag_that_begins_and_ends_with_the_release_is_only_a_move() {
    let mut stack = stack();

    stack.click(magazine_at(), SIZE, false);
    stack.left_release(inv(6, 0), SIZE);
    let events = stack.take_events();

    assert_eq!(
        events,
        [
            selected(MAGAZINE, INV),
            moved(MAGAZINE, INV, INV, cell(6, 0), None)
        ],
        "a carry that starts and ends within one call is not told"
    );
}

#[test]
fn new_lists_tell_nothing_while_the_carried_item_stays_and_its_end_before_the_selections() {
    let carrying_selected = || {
        let mut stack = stack();
        stack.click(magazine_at(), SIZE, false);
        stack.left_release(magazine_at(), SIZE);
        assert!(stack.pick_up(&at(MAGAZINE, INV)));
        stack.take_events();
        stack
    };
    let mut reordered = screen();
    reordered.lists[0].rows.reverse();
    let mut without_it = screen();
    without_it.lists[0].rows.remove(0);
    let mut without_the_list = screen();
    without_the_list.lists.remove(0);
    let mut in_the_crate = screen();
    let magazine = in_the_crate.lists[0].rows.remove(0);
    in_the_crate.lists[1].rows.push(magazine);

    let mut stack = carrying_selected();
    stack.set_lists(reordered);
    let reordered_events = stack.take_events();
    let still_carried = marked_cells(&stack);
    let put_back = stack.put_back();
    let put_back_events = stack.take_events();

    assert_eq!(reordered_events, [], "the item stays carried");
    assert_eq!(still_carried, ["» Magazine"]);
    assert!(put_back, "the carry followed the item");
    assert_eq!(put_back_events, [dropped()]);
    for (case, data) in [
        ("the row is gone", without_it),
        ("the list is gone", without_the_list),
        ("the item is in another list", in_the_crate),
    ] {
        let mut stack = carrying_selected();

        stack.set_lists(data.clone());
        let events = stack.take_events();
        stack.set_lists(data);
        let again = stack.take_events();

        assert_eq!(
            events,
            [dropped(), cleared()],
            "{case}: the end comes before the selection's"
        );
        assert_eq!(again, [], "{case}: told once");
        assert_eq!(marked_cells(&stack), Vec::<String>::new(), "{case}");
    }
}

#[test]
fn closing_the_screen_tells_nothing() {
    let mut popped = carrying_magazine();
    let mut cleared_out = carrying_magazine();
    let mut covered = carrying_magazine();

    popped.pop();
    cleared_out.clear();
    covered.push_lists(lists_of(vec![list(
        7,
        "Other",
        vec![row("Note", None, None, 1)],
    )]));
    let covered_events = covered.take_events();
    covered.pop();
    let after_the_pop = (marked_cells(&covered), covered.take_events());

    assert_eq!(popped.take_events(), []);
    assert!(!popped.is_open());
    assert_eq!(cleared_out.take_events(), []);
    assert_eq!(covered_events, [], "opening another screen tells nothing");
    assert_eq!(
        after_the_pop,
        (vec!["» Magazine".to_owned()], vec![]),
        "under another screen the item stays carried"
    );
}

#[test]
fn placing_a_waiting_action_on_its_source_or_a_row_that_does_not_fit_is_what_enter_does() {
    let focus_on: [(&str, [f32; 2]); 2] = [
        ("its own source row", magazine_at()),
        ("a row that does not fit", inv(5, 0)),
    ];

    for (case, point) in focus_on {
        let waiting = || {
            let mut stack = stack();
            assert!(stack.start_action(&at(MAGAZINE, INV), &LOAD));
            stack.hover(point, SIZE);
            stack.take_events();
            stack
        };
        let mut by_game = waiting();
        let mut by_enter = waiting();

        let placed = by_game.place();
        let game_events = by_game.take_events();
        press(&mut by_enter, Key::Enter);
        let enter_events = by_enter.take_events();

        assert_eq!(game_events, enter_events, "{case}: as after Enter");
        assert_eq!(look(&by_game), look(&by_enter), "{case}: the same screen");
        assert_eq!(
            placed,
            !by_enter.lists_picking(),
            "{case}: true exactly when the wait ended"
        );
        assert!(
            !game_events
                .iter()
                .any(|event| matches!(event, MenuEvent::CarryChanged { .. })),
            "{case}: a wait is no carry"
        );
    }
}

#[test]
fn rows_with_equal_items_are_told_by_their_list_and_each_start_and_end_once() {
    let mut data = screen();
    data.lists[0]
        .rows
        .push(on_grid("Spare", MAGAZINE, gcell(6, 0, 1, 1)));
    let mut by_game = stack_with(data.clone());
    let mut by_keys = stack_with(data);

    let picked = by_game.pick_up(&at(MAGAZINE, INV));
    let game_events = by_game.take_events();
    by_keys.hover(inv(6, 0), SIZE);
    press(&mut by_keys, Key::Enter);
    let start = by_keys.take_events();
    let spare_carried = marked_cells(&by_keys);
    press(&mut by_keys, Key::ArrowLeft);
    press(&mut by_keys, Key::ArrowLeft);
    by_keys.take_events();
    let placed = by_keys.place();
    let end = by_keys.take_events();

    assert!(picked);
    assert_eq!(game_events, [carried(MAGAZINE, INV)]);
    assert_eq!(marked_cells(&by_game), ["» Magazine"], "the first match");
    assert_eq!(start, [carried(MAGAZINE, INV)], "one start");
    assert_eq!(
        spare_carried,
        ["» Spare"],
        "the second row is the one carried"
    );
    assert!(placed);
    assert_eq!(
        end,
        [
            dropped(),
            moved(MAGAZINE, INV, INV, cell(4, 0), Some(MAGAZINE))
        ],
        "one end, then the move onto the first row"
    );
}

#[test]
fn picking_up_an_equal_item_of_another_row_names_the_same_row_and_tells_nothing() {
    let mut data = screen();
    data.lists[0]
        .rows
        .push(on_grid("Spare", MAGAZINE, gcell(6, 0, 1, 1)));
    let mut stack = stack_with(data);
    stack.hover(inv(6, 0), SIZE);
    press(&mut stack, Key::Enter);
    let start = stack.take_events();
    let spare = marked_cells(&stack);

    let picked = stack.pick_up(&at(MAGAZINE, INV));
    let events = stack.take_events();
    let after = marked_cells(&stack);

    assert_eq!(start, [carried(MAGAZINE, INV)]);
    assert_eq!(spare, ["» Spare"]);
    assert!(picked);
    assert_eq!(
        events,
        [],
        "the named row is the same: one event per change"
    );
    assert_eq!(
        after,
        ["» Magazine"],
        "the first row is the one carried now"
    );
}

#[test]
fn a_pick_up_that_cannot_happen_while_another_item_is_carried_keeps_it_and_tells_nothing() {
    let mut data = screen();
    data.lists[0].rows.push(row("Hidden", None, None, HIDDEN));
    let mut stack = stack_with(data);
    assert!(stack.pick_up(&at(RIFLE, INV)));
    press(&mut stack, Key::ArrowRight);
    stack.take_events();
    let before = (look(&stack), marker_box(&stack));
    let refused = [
        ("a row its list does not show", at(HIDDEN, INV)),
        ("a list that is not there", at(MAGAZINE, 99)),
        ("a row of another list", at(MAGAZINE, CRATE)),
    ];

    for (case, on) in refused {
        let picked = stack.pick_up(&on);

        assert!(!picked, "{case}");
        assert_eq!(stack.take_events(), [], "{case}");
        assert_eq!((look(&stack), marker_box(&stack)), before, "{case}");
        assert_eq!(marked_cells(&stack), ["» Rifle"], "{case}: still carried");
    }
}

#[test]
fn picking_up_the_row_already_carried_is_true_and_tells_nothing_more() {
    let mut by_enter = stack();
    press(&mut by_enter, Key::Enter);
    press(&mut by_enter, Key::ArrowDown);
    let start = by_enter.take_events();
    let mut by_game = carrying_magazine();

    let again = by_enter.pick_up(&at(MAGAZINE, INV));
    let again_by_game = by_game.pick_up(&at(MAGAZINE, INV));

    assert_eq!(start, [carried(MAGAZINE, INV)]);
    assert!(again && again_by_game, "it is carried");
    assert_eq!(by_enter.take_events(), [], "no second start");
    assert_eq!(by_game.take_events(), []);
    assert_eq!(marked_cells(&by_enter), ["» Magazine"]);
    assert_eq!(marked_cells(&by_game), ["» Magazine"]);
}

#[test]
fn a_second_item_picked_up_in_a_drag_is_told_once_and_the_release_moves_nothing() {
    let mut stack = stack();

    stack.click(magazine_at(), SIZE, false);
    stack.take_events();
    stack.hover(inv(6, 0), SIZE);
    let begun = stack.take_events();
    let picked = stack.pick_up(&at(BANDAGE, INV));
    let second = stack.take_events();
    stack.hover(inv(7, 1), SIZE);
    stack.left_release(inv(7, 1), SIZE);
    let after = stack.take_events();
    let put_back = stack.put_back();
    let end = stack.take_events();

    assert_eq!(begun, [carried(MAGAZINE, INV)]);
    assert!(picked);
    assert_eq!(second, [carried(BANDAGE, INV)], "no nothing between");
    assert_eq!(after, [], "the pointer and the release change nothing");
    assert!(put_back);
    assert_eq!(end, [dropped()], "one end, for the second item");
    assert_eq!(
        cell_of(&stack, "Magazine").rect,
        box_of(INV_LEFT, CELL, &gcell(4, 0, 1, 1)),
        "the first item is where it was"
    );
}

#[test]
fn scrolling_or_a_new_tab_tells_nothing_while_the_carried_item_stays_in_the_data() {
    let with_tab = |current: usize, rows: Vec<super::ListRow<u32>>| {
        let mut data = screen();
        data.lists[0] = super::ItemList {
            header: super::Header {
                title: "Inventory".to_owned(),
                tabs: Some(Box::new(super::Tabs {
                    tabs: vec![super::Tab::from("All"), super::Tab::from("Gear")],
                    current: Some(current),
                    ..super::Tabs::default()
                })),
                ..super::Header::default()
            },
            ..grid_list(INV, "Inventory", 8, rows)
        };
        data
    };
    let magazine = |column| super::ListRow {
        actions: vec![load(), unload()],
        ..on_grid("Magazine", MAGAZINE, gcell(column, 0, 1, 1))
    };
    let rifle = || on_grid("Rifle", RIFLE, gcell(0, 0, 4, 1));
    let mut stack = stack_with(with_tab(0, vec![magazine(4), rifle()]));
    assert!(stack.pick_up(&at(MAGAZINE, INV)));
    stack.take_events();

    stack.scroll(3.0, magazine_at(), SIZE);
    let scrolled = stack.take_events();
    stack.set_lists(with_tab(1, vec![magazine(6), rifle()]));
    let moved_cell = stack.take_events();
    let still = marked_cells(&stack);
    stack.set_lists(with_tab(1, vec![rifle()]));
    let gone = stack.take_events();
    stack.set_lists(with_tab(0, vec![magazine(4), rifle()]));
    let back = stack.take_events();

    assert_eq!(scrolled, []);
    assert_eq!(
        moved_cell,
        [],
        "the tab changed and the item is still there"
    );
    assert_eq!(still, ["» Magazine"]);
    assert_eq!(
        gone,
        [dropped()],
        "the tab no longer holds the item: told once"
    );
    assert_eq!(back, [], "a later list with the item starts no carry");
    assert_eq!(marked_cells(&stack), Vec::<String>::new());
}

#[test]
fn an_item_that_moved_index_in_new_lists_is_placed_from_its_new_place() {
    let mut reordered = screen();
    reordered.lists[0].rows.reverse();
    let mut stack = carrying_then(true, &[Key::ArrowDown]);

    stack.set_lists(reordered);
    let told = stack.take_events();
    let placed = stack.place();
    let events = stack.take_events();

    assert_eq!(told, [], "new lists tell nothing while the item stays");
    assert!(placed);
    assert_eq!(
        events,
        [dropped(), moved(MAGAZINE, INV, INV, cell(4, 1), None)],
        "the Magazine moves, not the row now at its old index"
    );
}
