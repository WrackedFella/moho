//! The game opening the action list of a row it names: the list a right click on that row opens,
//! and nothing at all when the row cannot be acted on. Space has no fixed meaning on item screens.

use moho_input::bindings::{Binding, Input};
use moho_input::key::Key;

use super::fixtures::{
    LOAD, LOAD_LABEL, SIZE, UNLOAD, acting, action, action_picked, backpack, bandage,
    focused_labels, gcell, gear_stack_with, grid_list, hold, in_slot, is_shown, lists_of, load,
    magazine, marked, marked_cells, moves, on_grid, over, press, rig, row, stack_of, unload,
};
use super::{ActionTarget, InputPassing, ItemLists, ListId, RowRef};
use crate::key_bar::KeyBarEntry;
use crate::menu::{MenuEvent, MenuItem, MenuScreen, MenuStack};

const SORT: u32 = 100;
const CLOSE: u32 = 101;
/// What Bandage offers when it offers anything.
const BANDAGE_UP: u32 = 5;

fn at(item: u32, list: u32) -> RowRef<u32> {
    RowRef {
        item,
        list: ListId(list),
    }
}

fn stack_with(data: ItemLists<u32>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack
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

/// The rig (list 7: Magazine 10 offering Load and Unload, Bandage 11 and Rifle 12 with none)
/// beside the backpack (list 8: Rounds 20 with none, Flask 21 offering Unload).
fn screen() -> ItemLists<u32> {
    lists_of(vec![
        rig(vec![
            magazine(vec![load(), unload()]),
            bandage(),
            row("Rifle", None, None, 12),
        ]),
        backpack(),
    ])
}

/// What the screen shows and where its focus and selection are: everything an open must leave
/// alone when it opens nothing.
fn look(stack: &MenuStack<u32>) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        stack.texts(SIZE),
        stack.cells(SIZE),
        focused_labels(stack),
        marked(stack),
        stack.top_lists().cloned(),
        stack.popup(),
        stack.selection_paint(SIZE),
    )
}

/// Selects the row under `point` as the player does.
fn select(stack: &mut MenuStack<u32>, point: [f32; 2]) {
    stack.click(point, SIZE, false);
    stack.left_release(point, SIZE);
}

#[test]
fn the_game_opens_the_list_of_the_row_it_names_as_a_right_click_does() {
    let pointing_at_bandage = || {
        let mut stack = stack_with(screen());
        select(&mut stack, over(0, 2, 0));
        stack.hover(over(0, 2, 1), SIZE);
        stack.take_events();
        stack
    };
    let mut by_game = pointing_at_bandage();
    let mut by_click = pointing_at_bandage();
    let focus_before = focused_labels(&by_game);
    let selection_before = by_game.selection_paint(SIZE);

    let opened = by_game.open_actions(&at(10, 7));
    by_click.right_click(over(0, 2, 0), SIZE);
    let game_texts = by_game.texts(SIZE);
    let game_focus = focused_labels(&by_game);
    let selection_after = by_game.selection_paint(SIZE);
    let game_events = by_game.take_events();
    press(&mut by_game, Key::ArrowDown);
    press(&mut by_game, Key::Enter);
    let picked = by_game.take_events();

    assert_eq!(focus_before, "Bandage,3", "the pointer rests on Bandage");
    assert!(opened, "the game is told the list is open");
    assert!(is_shown(&game_texts, LOAD_LABEL), "Magazine's list is open");
    assert_eq!(
        game_texts,
        by_click.texts(SIZE),
        "the same screen as after a right click"
    );
    assert_eq!(game_focus, focused_labels(&by_click));
    assert!(game_focus.contains("Magazine"), "the row took the focus");
    assert!(selection_before.is_some());
    assert_eq!(selection_after, selection_before, "the selection stayed");
    assert_eq!(game_events, [], "the open tells the game nothing");
    assert_eq!(by_click.take_events(), []);
    assert_eq!(
        picked,
        [action_picked(UNLOAD, 10, 7, None)],
        "the open list is Magazine's"
    );
}

#[test]
fn with_nothing_to_open_the_game_is_told_and_the_screen_does_not_change() {
    type Setup = fn(&mut MenuStack<u32>);
    let cases: [(&str, Setup, RowRef<u32>); 7] = [
        ("an item with no actions", |_| {}, at(11, 7)),
        ("an item that is no longer there", |_| {}, at(99, 7)),
        ("a list that is no longer there", |_| {}, at(10, 99)),
        ("a row named in the wrong list", |_| {}, at(10, 8)),
        (
            "Magazine while Rifle is carried",
            |stack| hold(stack, over(0, 2, 2)),
            at(10, 7),
        ),
        (
            "Magazine while Load waits for a second item",
            |stack| assert!(stack.start_action(&at(10, 7), &LOAD)),
            at(10, 7),
        ),
        (
            "an item with no actions while another row's list is open",
            |stack| stack.right_click(over(1, 2, 1), SIZE),
            at(11, 7),
        ),
    ];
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

    for (case, setup, on) in cases {
        let mut stack = stack_with(screen());
        select(&mut stack, over(0, 2, 1));
        setup(&mut stack);
        stack.take_events();
        let before = look(&stack);

        let opened = stack.open_actions(&on);

        assert!(!opened, "{case}");
        assert_eq!(look(&stack), before, "{case}: the screen is unchanged");
        assert_eq!(stack.take_events(), [], "{case}");
    }
    let on_nothing = none.open_actions(&at(10, 7));
    let on_a_menu = under_a_menu.open_actions(&at(10, 7));
    let menu_events = under_a_menu.take_events();
    under_a_menu.pop();
    let lists_after = (
        is_shown(&under_a_menu.texts(SIZE), LOAD_LABEL),
        under_a_menu.take_events(),
    );
    let mut plain = stack_with(screen());

    assert!(!on_nothing);
    assert!(!none.is_open());
    assert_eq!(none.take_events(), []);
    assert!(!on_a_menu, "the menu is on top");
    assert_eq!(menu_events, []);
    assert_eq!(
        lists_after,
        (false, vec![]),
        "the lists below opened nothing"
    );
    assert!(
        plain.open_actions(&at(10, 7)),
        "the same screen does open a row it offers actions on"
    );
    assert!(is_shown(&plain.texts(SIZE), LOAD_LABEL));
}

#[test]
fn opening_another_rows_list_closes_the_one_that_is_open_and_keeps_the_selection() {
    let bandage_up = action("Use", BANDAGE_UP, ActionTarget::Itself);
    let mut stack = stack_with(lists_of(vec![rig(vec![
        magazine(vec![load(), unload()]),
        acting(bandage(), vec![bandage_up]),
    ])]));
    select(&mut stack, over(0, 1, 1));
    stack.right_click(over(0, 1, 1), SIZE);
    stack.take_events();
    let bandages_list = is_shown(&stack.texts(SIZE), "Use");
    let selection_before = stack.selection_paint(SIZE);

    let opened = stack.open_actions(&at(10, 7));
    let texts = stack.texts(SIZE);
    let selection_after = stack.selection_paint(SIZE);
    let events = stack.take_events();
    press(&mut stack, Key::Escape);
    let after_escape = stack.texts(SIZE);

    assert!(bandages_list, "Bandage's list was open");
    assert!(opened);
    assert!(is_shown(&texts, LOAD_LABEL), "Magazine's list is open");
    assert!(!is_shown(&texts, "Use"), "Bandage's list is closed");
    assert!(selection_before.is_some());
    assert_eq!(selection_after, selection_before, "Bandage stays selected");
    assert_eq!(events, []);
    assert!(
        !is_shown(&after_escape, LOAD_LABEL) && !is_shown(&after_escape, "Use"),
        "one Escape closes the only list there is"
    );
}

#[test]
fn space_neither_opens_nor_closes_an_action_list() {
    let mut closed = stack_with(screen());
    let before = closed.texts(SIZE);
    let mut open = stack_with(screen());
    open.right_click(over(0, 2, 0), SIZE);
    let opened = open.texts(SIZE);
    let mut by_escape = stack_with(screen());
    by_escape.right_click(over(0, 2, 0), SIZE);
    let mut by_click = stack_with(screen());
    by_click.right_click(over(0, 2, 0), SIZE);

    press(&mut closed, Key::Space);
    let after_space = closed.texts(SIZE);
    let closed_events = closed.take_events();
    press(&mut open, Key::Space);
    let still_open = open.texts(SIZE);
    let open_events = open.take_events();
    press(&mut open, Key::ArrowDown);
    press(&mut open, Key::Enter);
    let picked = open.take_events();
    press(&mut by_escape, Key::Escape);
    let after_escape = by_escape.texts(SIZE);
    by_click.right_click(over(0, 2, 0), SIZE);
    let after_right_click = by_click.texts(SIZE);

    assert!(!is_shown(&after_space, LOAD_LABEL), "Space opened a list");
    assert_eq!(after_space, before, "Space changed the screen");
    assert_eq!(closed_events, []);
    assert!(is_shown(&opened, LOAD_LABEL));
    assert_eq!(still_open, opened, "Space closed the list");
    assert_eq!(open_events, []);
    assert_eq!(
        picked,
        [action_picked(UNLOAD, 10, 7, None)],
        "the list Space was pressed on is still the one that picks"
    );
    assert!(!is_shown(&after_escape, LOAD_LABEL), "Escape closes it");
    assert!(
        !is_shown(&after_right_click, LOAD_LABEL),
        "a right click closes it"
    );
}

#[test]
fn a_bar_entry_on_space_is_chosen() {
    let mut stack = stack_with(ItemLists {
        bar: vec![
            bar_entry("Sort", Key::Space, SORT),
            bar_entry("Close", Key::Tab, CLOSE),
        ],
        ..screen()
    });

    press(&mut stack, Key::Space);
    let by_space = stack.take_events();
    let texts = stack.texts(SIZE);
    press(&mut stack, Key::Tab);
    let after = stack.take_events();

    assert_eq!(
        by_space,
        [MenuEvent::BarChosen {
            action: SORT,
            focused: Some(at(10, 7)),
            selected: None,
        }],
        "Sort is chosen"
    );
    assert!(!is_shown(&texts, LOAD_LABEL), "no list opened");
    assert_eq!(
        after,
        [MenuEvent::BarChosen {
            action: CLOSE,
            focused: Some(at(10, 7)),
            selected: None,
        }],
        "the bar is live, so no action list is open"
    );
}

#[test]
fn a_screen_that_passes_unused_inputs_passes_space_unless_it_binds_it() {
    let space = Input::Key(Key::Space);
    let passing = |bar| {
        stack_with(ItemLists {
            input: InputPassing::PassUnused,
            bar,
            ..screen()
        })
    };
    let unbound = passing(vec![bar_entry("Close", Key::Tab, CLOSE)]);
    let bound = passing(vec![bar_entry("Sort", Key::Space, SORT)]);
    let taking_all = stack_with(screen());

    assert!(
        !unbound.takes(space),
        "nothing on the screen uses Space, so the game gets it"
    );
    assert!(
        unbound.takes(Input::Key(Key::Enter)),
        "Enter is the screen's"
    );
    assert!(unbound.takes(Input::Key(Key::Tab)), "Tab is bound");
    assert!(!unbound.takes(Input::Key(Key::W)), "an unused key goes on");
    assert!(bound.takes(space), "the screen binds Space");
    assert!(taking_all.takes(space), "a screen that takes all takes it");
}

#[test]
fn a_row_a_grid_does_not_show_opens_nothing() {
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
    let in_a_slot = |label: &str, item: u32, slot: u32| super::ListRow {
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

    let no_cell = grid.open_actions(&at(2, 10));
    let grid_after = look(&grid);
    let grid_events = grid.take_events();
    let unknown_slot = slots.open_actions(&at(9, 40));
    let no_slot = slots.open_actions(&at(8, 40));
    let slots_after = look(&slots);
    let slot_events = slots.take_events();
    let on_the_grid = grid.open_actions(&at(1, 10));
    let on_the_panel = slots.open_actions(&at(10, 40));

    assert!(!no_cell, "a grid row with no cell");
    assert_eq!(grid_after, grid_before);
    assert_eq!(grid_events, []);
    assert!(!unknown_slot, "a slot that is not on the panel");
    assert!(!no_slot, "a slots row with no slot");
    assert_eq!(slots_after, slots_before);
    assert_eq!(slot_events, []);
    assert!(on_the_grid, "a grid row with a cell opens");
    assert!(on_the_panel, "a row in a slot on the panel opens");
    assert_eq!(
        (marked_cells(&grid), marked_cells(&slots)),
        (Vec::<String>::new(), Vec::<String>::new())
    );
}

#[test]
fn a_button_still_down_on_an_item_drags_nothing_once_its_list_is_open() {
    let mut refused = stack_with(screen());
    refused.click(over(0, 2, 1), SIZE, false);
    let pressing = refused.lists_pressing();
    let mut stack = stack_with(screen());
    stack.click(over(0, 2, 1), SIZE, false);
    let pressing_before_open = stack.lists_pressing();

    let refusal = refused.open_actions(&at(11, 7));
    let opened = stack.open_actions(&at(10, 7));
    let forgotten = !stack.lists_pressing();
    press(&mut stack, Key::Escape);
    stack.hover(over(1, 2, 0), SIZE);
    let dragging = stack.lists_holding();
    let holding = marked(&stack);
    stack.left_release(over(1, 2, 0), SIZE);
    let after_release = (marked(&stack), moves(&mut stack));

    assert!(pressing && pressing_before_open, "the press is pending");
    assert!(!refusal);
    assert!(
        refused.lists_pressing(),
        "an open that opens nothing keeps the press pending"
    );
    assert!(opened);
    assert!(forgotten, "the press is forgotten once the list is open");
    assert!(!dragging, "moving the pointer drags nothing");
    assert_eq!(holding, Vec::<String>::new());
    assert_eq!(after_release, (vec![], vec![]), "the release moves nothing");
}

mod challenge {
    use std::time::Duration;

    use moho_input::bindings::Binding;
    use moho_input::key::Key;

    use super::super::fixtures::{
        LOAD, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, UNLOAD, acting, action_picked, gcell,
        grid_list, is_shown, list, lists_of, load, magazine, marked, on_grid, press, rb_stack, rig,
        row, stack_of, unload,
    };
    use super::{at, look, stack_with};
    use crate::key_bar::KeyBarEntry;

    #[test]
    fn a_refused_open_leaves_another_rows_open_list_and_its_focused_action_alone() {
        let medkit_without_a_cell = acting(row("Medkit", None, None, 2), vec![load()]);
        let mut stack = stack_of(vec![grid_list(
            10,
            "Inventory",
            8,
            vec![
                acting(
                    on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                    vec![load(), unload()],
                ),
                medkit_without_a_cell,
            ],
        )]);
        assert!(stack.open_actions(&at(1, 10)));
        press(&mut stack, Key::ArrowDown);
        stack.take_events();
        let before = look(&stack);

        let refused = stack.open_actions(&at(2, 10));
        let after = look(&stack);
        let events = stack.take_events();
        press(&mut stack, Key::Enter);
        let picked = stack.take_events();

        assert!(!refused, "the screen does not show Medkit");
        assert_eq!(after, before, "the open list, focus and selection stay");
        assert_eq!(events, []);
        assert_eq!(
            picked,
            [action_picked(UNLOAD, 1, 10, None)],
            "Rifle's list is still open on its second action"
        );
    }

    #[test]
    fn an_equal_item_in_two_lists_opens_the_row_of_the_list_named() {
        let mut stack = stack_of(vec![
            rig(vec![magazine(vec![load()])]),
            list(8, "Pack", vec![magazine(vec![unload()])]),
        ]);

        let opened = stack.open_actions(&at(10, 8));
        let texts = stack.texts(SIZE);
        press(&mut stack, Key::Enter);
        let picked = stack.take_events();

        assert!(opened);
        assert!(is_shown(&texts, "Unload"), "the second list's action");
        assert!(!is_shown(&texts, LOAD_LABEL), "not the first list's");
        assert_eq!(picked, [action_picked(UNLOAD, 10, 8, None)]);
    }

    #[test]
    fn a_key_waiting_for_tap_or_hold_gives_neither_once_the_list_is_open() {
        const TAP: u32 = 80;
        const HOLD: u32 = 81;
        let f = Binding::key(Key::F);
        let mut stack = rb_stack();
        stack.set_bar(vec![
            KeyBarEntry {
                bindings: vec![f],
                ..KeyBarEntry::new("Equip", TAP)
            },
            KeyBarEntry {
                bindings: vec![f.held()],
                hidden: true,
                ..KeyBarEntry::new("Menu", HOLD)
            },
        ]);
        press(&mut stack, Key::F);
        stack.take_events();

        let opened = stack.open_actions(&at(10, 7));
        stack.advance(Duration::from_millis(1000));
        stack.on_key(moho_input::bindings::Input::Key(Key::F), false, false);
        stack.advance(Duration::from_millis(1000));

        assert!(opened);
        assert_eq!(stack.take_events(), [], "neither a tap nor a hold");
        assert!(is_shown(&stack.texts(SIZE), LOAD_LABEL), "the list is open");
    }

    #[test]
    fn opening_the_same_row_twice_leaves_one_list_on_its_first_action() {
        let mut stack = rb_stack();
        assert!(stack.open_actions(&at(10, 7)));
        press(&mut stack, Key::ArrowDown);

        let again = stack.open_actions(&at(10, 7));
        let texts = stack.texts(SIZE);
        press(&mut stack, Key::Enter);

        assert!(again);
        assert_eq!(
            texts.iter().filter(|t| t.text == "Unload").count(),
            1,
            "one list"
        );
        assert_eq!(
            marked(&stack),
            [PICKING_LOAD_FROM_MAGAZINE],
            "the focus is back on the first action, Load"
        );
    }

    #[test]
    fn a_waiting_action_refuses_an_open_and_escape_still_ends_the_wait() {
        let mut stack = stack_with(lists_of(vec![rig(vec![magazine(vec![load(), unload()])])]));
        assert!(stack.start_action(&at(10, 7), &LOAD));
        stack.take_events();

        let opened = stack.open_actions(&at(10, 7));
        let waiting = marked(&stack);
        press(&mut stack, Key::Escape);

        assert!(!opened);
        assert_eq!(waiting, [PICKING_LOAD_FROM_MAGAZINE]);
        assert_eq!(
            marked(&stack),
            Vec::<String>::new(),
            "Escape ended the wait"
        );
        assert!(!is_shown(&stack.texts(SIZE), LOAD_LABEL), "no list opened");
    }
}
