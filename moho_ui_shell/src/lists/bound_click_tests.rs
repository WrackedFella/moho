//! A key bar entry bound to a modifier and the left button: a click on an item with the modifier
//! held selects the item and chooses the entry, and every other click is the screen's own.

use moho_input::bindings::{Binding, Input, Modifiers};
use moho_input::key::{Key, MouseButton};

use super::fixtures::{
    LOAD, SIZE, action_picked, carried, cleared, dropped, gear_stack, list, lists_of, marked, over,
    over_cell, over_slot, press, pressed_empty, rb_stack, row, selected,
};
use super::{
    Column, ColumnPart, Element, Frame, Header, ItemList, ItemLists, ListId, Pin, Prompt, RowRef,
    Tab, Tabs,
};
use crate::key_bar::KeyBarEntry;
use crate::menu::{MenuEvent, MenuItem, MenuScreen, MenuStack};

/// What choosing "Quick move" tells the game.
const QUICK: u32 = 90;
const CLOSE: u32 = 91;
const MORE: u32 = 92;
const OTHER: u32 = 93;

fn shift_click() -> Binding {
    Binding::mouse(MouseButton::Left).with(Modifiers::SHIFT)
}

fn shift_x() -> Binding {
    Binding::key(Key::X).with(Modifiers::SHIFT)
}

/// A hidden entry, as a game keeps one that only keys and clicks reach.
fn hidden(label: &str, action: u32, bindings: Vec<Binding>) -> KeyBarEntry<u32> {
    KeyBarEntry {
        bindings,
        hidden: true,
        ..KeyBarEntry::new(label, action)
    }
}

fn quick_move(bindings: Vec<Binding>) -> KeyBarEntry<u32> {
    hidden("Quick move", QUICK, bindings)
}

fn greyed(mut entry: KeyBarEntry<u32>) -> KeyBarEntry<u32> {
    entry.greyed = true;
    entry
}

/// The bar of a game that binds Shift+X and Shift+click to "Quick move".
fn shift_bar() -> Vec<KeyBarEntry<u32>> {
    vec![quick_move(vec![shift_x(), shift_click()])]
}

/// A bar with the same entry and no click bound, for what a plain click does.
fn key_only_bar() -> Vec<KeyBarEntry<u32>> {
    vec![quick_move(vec![shift_x()])]
}

fn with_bar(mut stack: MenuStack<u32>, bar: Vec<KeyBarEntry<u32>>) -> MenuStack<u32> {
    stack.set_bar(bar);
    stack
}

/// The rig (list 7: Magazine 10 with Load and Unload, Bandage 11) beside the backpack (list 8:
/// Rounds 20, Flask 21) with `bar`, and "Bandage" selected.
fn screen(bar: Vec<KeyBarEntry<u32>>) -> MenuStack<u32> {
    let mut stack = with_bar(rb_stack(), bar);
    let bandage = over(0, 2, 1);
    stack.click(bandage, SIZE, false);
    stack.left_release(bandage, SIZE);
    assert_eq!(
        stack.take_events(),
        [selected(11, 7)],
        "the background selects Bandage"
    );
    stack
}

/// The event of choosing entry `action` with row `item` of list `list` focused and selected.
fn chose(action: u32, item: u32, list: u32) -> MenuEvent<u32> {
    let row = RowRef {
        item,
        list: ListId(list),
    };
    MenuEvent::BarChosen {
        action,
        focused: Some(row.clone()),
        selected: Some(row),
    }
}

fn holding(stack: &mut MenuStack<u32>, keys: &[Key]) {
    for key in keys {
        press(stack, *key);
    }
}

/// The events of a click on Magazine with `keys` held on a screen with `bar`.
fn click_magazine_holding(bar: Vec<KeyBarEntry<u32>>, keys: &[Key]) -> Vec<MenuEvent<u32>> {
    let mut stack = screen(bar);
    holding(&mut stack, keys);
    stack.click(over(0, 2, 0), SIZE, false);
    stack.take_events()
}

fn moved_to_the_backpack() -> MenuEvent<u32> {
    MenuEvent::MoveRequested {
        item: 10,
        from: ListId(7),
        to: ListId(8),
        at: None,
        onto: Some(20),
    }
}

#[test]
fn a_bound_click_selects_the_item_then_chooses_the_entry_with_it() {
    let mut stack = screen(shift_bar());

    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 0), SIZE, false);
    let by_click = stack.take_events();
    press(&mut stack, Key::X);
    let by_key = stack.take_events();

    assert_eq!(by_click, [selected(10, 7), chose(QUICK, 10, 7)]);
    assert_eq!(
        by_key,
        [chose(QUICK, 10, 7)],
        "Shift+X reports what Shift+click did"
    );
}

#[test]
fn a_bound_click_works_on_a_grid_and_in_a_slot() {
    let mut stack = with_bar(gear_stack(), shift_bar());
    let rifle = over_cell(344.0, 48.0, 0, 0);

    press(&mut stack, Key::Shift);
    stack.click(rifle, SIZE, false);
    let on_the_grid = stack.take_events();
    stack.click(over_slot(1, 1), SIZE, false);
    let in_the_slot = stack.take_events();

    assert_eq!(on_the_grid, [selected(1, 10), chose(QUICK, 1, 10)]);
    assert_eq!(in_the_slot, [selected(10, 40), chose(QUICK, 10, 40)]);
}

#[test]
fn a_bound_click_acts_on_the_press_and_never_drags() {
    let mut stack = screen(shift_bar());

    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 0), SIZE, false);
    let pending = stack.lists_pressing();
    stack.hover(over(1, 2, 1), SIZE);
    let carrying = stack.lists_holding();
    stack.left_release(over(1, 2, 0), SIZE);

    assert!(!pending, "no press is left waiting to become a drag");
    assert!(!carrying, "moving the pointer carries nothing");
    assert_eq!(
        stack.take_events(),
        [selected(10, 7), chose(QUICK, 10, 7)],
        "chosen once, on the press; no carry and no move"
    );
    assert_eq!(marked(&stack), Vec::<String>::new());
}

#[test]
fn a_double_press_with_the_modifier_chooses_the_entry_and_no_row_action() {
    let mut stack = screen(shift_bar());

    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 0), SIZE, true);
    let events = stack.take_events();

    assert_eq!(events, [selected(10, 7), chose(QUICK, 10, 7)]);
    assert_eq!(marked(&stack), Vec::<String>::new(), "no action waits");
}

struct Case {
    name: &'static str,
    bar: Vec<KeyBarEntry<u32>>,
    act: fn(&mut MenuStack<u32>),
    expected: Vec<MenuEvent<u32>>,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "no modifier held",
            bar: shift_bar(),
            act: |stack| stack.click(over(0, 2, 0), SIZE, false),
            expected: vec![selected(10, 7)],
        },
        Case {
            name: "Ctrl held, nothing bound to it",
            bar: shift_bar(),
            act: |stack| {
                holding(stack, &[Key::Ctrl]);
                stack.click(over(0, 2, 0), SIZE, false);
            },
            expected: vec![selected(10, 7)],
        },
        Case {
            name: "the entry is greyed, and the click still drags",
            bar: vec![greyed(quick_move(vec![shift_x(), shift_click()]))],
            act: |stack| {
                holding(stack, &[Key::Shift]);
                stack.click(over(0, 2, 0), SIZE, false);
                stack.hover(over(1, 2, 0), SIZE);
                stack.left_release(over(1, 2, 0), SIZE);
            },
            expected: vec![
                selected(10, 7),
                carried(10, 7),
                dropped(),
                moved_to_the_backpack(),
            ],
        },
        Case {
            name: "an empty cell",
            bar: shift_bar(),
            act: |stack| {
                holding(stack, &[Key::Shift]);
                stack.click(over(0, 2, 5), SIZE, false);
            },
            expected: vec![cleared(), pressed_empty(Some(7))],
        },
        Case {
            name: "another item is carried",
            bar: shift_bar(),
            act: |stack| {
                stack.hover(over(0, 2, 1), SIZE);
                press(stack, Key::Enter);
                holding(stack, &[Key::Shift]);
                stack.click(over(0, 2, 0), SIZE, false);
            },
            expected: vec![carried(11, 7), dropped()],
        },
        Case {
            name: "an action waits for its item",
            bar: shift_bar(),
            act: |stack| {
                stack.click(over(0, 2, 0), SIZE, true);
                holding(stack, &[Key::Shift]);
                stack.click(over(1, 2, 0), SIZE, false);
            },
            expected: vec![selected(10, 7), action_picked(LOAD, 10, 7, Some((20, 8)))],
        },
        Case {
            name: "the click is bound as a hold",
            bar: vec![quick_move(vec![shift_click().held()])],
            act: |stack| {
                holding(stack, &[Key::Shift]);
                stack.click(over(0, 2, 0), SIZE, false);
            },
            expected: vec![selected(10, 7)],
        },
        Case {
            name: "an action list is open",
            bar: shift_bar(),
            act: |stack| {
                stack.hover(over(0, 2, 0), SIZE);
                stack.open_focused_actions();
                holding(stack, &[Key::Shift]);
                stack.click(over(1, 2, 0), SIZE, false);
            },
            expected: vec![],
        },
        Case {
            name: "the modifier was let go before the click",
            bar: shift_bar(),
            act: |stack| {
                holding(stack, &[Key::Shift]);
                stack.on_key(Input::Key(Key::Shift), false, false);
                stack.click(over(0, 2, 0), SIZE, false);
            },
            expected: vec![selected(10, 7)],
        },
    ]
}

#[test]
fn every_other_click_does_what_a_plain_click_does_there() {
    for case in cases() {
        let mut bound = screen(case.bar);
        (case.act)(&mut bound);
        let mut plain = screen(key_only_bar());
        (case.act)(&mut plain);

        let events = bound.take_events();
        assert_eq!(events, case.expected, "{}", case.name);
        assert_eq!(
            events,
            plain.take_events(),
            "{}: as a plain click",
            case.name
        );
        assert_eq!(
            bound.texts(SIZE),
            plain.texts(SIZE),
            "{}: the screen",
            case.name
        );
    }
}

/// Ten points a character at any size.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

/// A framed screen: "Pack" (list 1: Rifle 1, SMG 2, Note 3) under tabs, over the Details card, a
/// prompt on the card, and a key bar with a shown "Close" after the hidden "Quick move".
fn framed() -> MenuStack<u32> {
    let rows = vec![
        row("Rifle", None, Some("Semi-auto."), 1),
        row("SMG", None, Some("Rapid fire."), 2),
        row("Note", None, None, 3),
    ];
    let header = Header {
        title: "Pack".to_owned(),
        tabs: Some(Box::new(Tabs {
            tabs: vec![Tab::from("Overview"), Tab::from("Parts")],
            current: Some(0),
            previous: vec![Binding::key(Key::Q)],
            next: vec![Binding::key(Key::E)],
        })),
        ..Header::default()
    };
    let data = ItemLists {
        frame: Some(Frame {
            columns: vec![Column {
                parts: vec![
                    ColumnPart::List(ListId(1)),
                    ColumnPart::Details(Header::from("Details")),
                ],
            }],
            ..Frame::default()
        }),
        bar: vec![
            quick_move(vec![shift_x(), shift_click()]),
            KeyBarEntry::new("Close", CLOSE),
        ],
        prompts: vec![Prompt {
            on: Element::Details,
            entry: KeyBarEntry {
                bindings: vec![Binding::key(Key::Alt)],
                ..KeyBarEntry::new("More", MORE)
            },
        }],
        ..lists_of(vec![ItemList {
            header,
            ..list(1, "Pack", rows)
        }])
    };
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack.headers(SIZE, &ten);
    stack.tooltips(SIZE, &ten);
    press(&mut stack, Key::Shift);
    stack
}

/// The same screen with no click bound, for what a plain click does.
fn framed_plain() -> MenuStack<u32> {
    let mut stack = framed();
    stack.set_bar(vec![
        quick_move(vec![shift_x()]),
        KeyBarEntry::new("Close", CLOSE),
    ]);
    stack
}

#[test]
fn over_a_whole_screen_only_a_click_on_an_item_chooses_the_bound_entry() {
    let (mut on_items, mut on_bar, mut on_prompt, mut on_tab, mut elsewhere) = (0, 0, 0, 0, 0);

    for column in 0..107 {
        for line in 0..60 {
            let point = [5.0 + 12.0 * column as f32, 5.0 + 12.0 * line as f32];
            let mut bound = framed();
            let mut plain = framed_plain();
            let item = bound.lists_row_at(point, SIZE);

            bound.click(point, SIZE, false);
            plain.click(point, SIZE, false);
            let events = bound.take_events();
            let reference = plain.take_events();

            let own = |event: &MenuEvent<u32>| {
                matches!(
                    event,
                    MenuEvent::BarChosen { .. }
                        | MenuEvent::PromptChosen { .. }
                        | MenuEvent::TabChosen { .. }
                )
            };
            on_bar += usize::from(
                reference
                    .iter()
                    .any(|e| matches!(e, MenuEvent::BarChosen { .. })),
            );
            on_prompt += usize::from(
                reference
                    .iter()
                    .any(|e| matches!(e, MenuEvent::PromptChosen { .. })),
            );
            on_tab += usize::from(
                reference
                    .iter()
                    .any(|e| matches!(e, MenuEvent::TabChosen { .. })),
            );
            let mut expected = reference.clone();
            if let Some((_, row)) = item
                && !reference.iter().any(own)
            {
                on_items += 1;
                expected.push(chose(QUICK, row as u32 + 1, 1));
            } else if !reference.iter().any(own) {
                elsewhere += 1;
            }
            assert_eq!(events, expected, "a click at {point:?}");
        }
    }

    assert!(on_items > 0, "the sweep reached an item");
    assert!(on_bar > 0, "the sweep reached a bar entry");
    assert!(on_prompt > 0, "the sweep reached a prompt");
    assert!(on_tab > 0, "the sweep reached a tab");
    assert!(elsewhere > 0, "the sweep reached empty space");
}

#[test]
fn a_left_click_bound_with_no_modifier_stays_the_screens() {
    let plain_left = || vec![quick_move(vec![Binding::mouse(MouseButton::Left)])];
    let mut alone = screen(plain_left());
    let mut with_shift = screen(plain_left());
    let mut beside_a_chord = screen(vec![
        quick_move(vec![Binding::mouse(MouseButton::Left)]),
        hidden("Other", OTHER, vec![shift_click()]),
    ]);

    alone.click(over(0, 2, 0), SIZE, false);
    press(&mut with_shift, Key::Shift);
    with_shift.click(over(1, 2, 0), SIZE, false);
    beside_a_chord.click(over(0, 2, 0), SIZE, false);

    assert_eq!(alone.take_events(), [selected(10, 7)]);
    assert_eq!(with_shift.take_events(), [selected(20, 8)]);
    assert_eq!(beside_a_chord.take_events(), [selected(10, 7)]);
}

#[test]
fn the_click_follows_the_bindings_the_game_sets() {
    let ctrl_click = Binding::mouse(MouseButton::Left).with(Modifiers::CTRL);
    let mut stack = screen(vec![quick_move(vec![shift_x(), ctrl_click])]);

    press(&mut stack, Key::Ctrl);
    stack.click(over(0, 2, 0), SIZE, false);
    let with_ctrl = stack.take_events();
    stack.on_key(Input::Key(Key::Ctrl), false, false);
    press(&mut stack, Key::Shift);
    stack.click(over(1, 2, 0), SIZE, false);
    let with_shift = stack.take_events();
    stack.set_bar(shift_bar());
    stack.click(over(0, 2, 0), SIZE, false);
    let after_the_change = stack.take_events();

    assert_eq!(with_ctrl, [selected(10, 7), chose(QUICK, 10, 7)]);
    assert_eq!(
        with_shift,
        [selected(20, 8)],
        "Shift is no longer the click"
    );
    assert_eq!(
        after_the_change,
        [selected(10, 7), chose(QUICK, 10, 7)],
        "the game set Shift+click again"
    );
}

#[test]
fn the_click_with_the_most_modifiers_wins_and_a_greyed_entry_gives_way() {
    let shift_ctrl_click =
        || Binding::mouse(MouseButton::Left).with(Modifiers::SHIFT.and(Modifiers::CTRL));
    let both = || {
        vec![
            hidden("One", OTHER, vec![shift_click()]),
            hidden("Two", CLOSE, vec![shift_ctrl_click()]),
        ]
    };
    let shift_and_ctrl = [Key::Shift, Key::Ctrl];

    let one = click_magazine_holding(both(), &[Key::Shift]);
    let two = click_magazine_holding(both(), &shift_and_ctrl);
    let extra = click_magazine_holding(both(), &[Key::Shift, Key::Alt]);
    let two_greyed = click_magazine_holding(
        vec![
            hidden("One", OTHER, vec![shift_click()]),
            greyed(hidden("Two", CLOSE, vec![shift_ctrl_click()])),
        ],
        &shift_and_ctrl,
    );
    let both_greyed = click_magazine_holding(
        vec![
            greyed(hidden("One", OTHER, vec![shift_click()])),
            greyed(hidden("Two", CLOSE, vec![shift_ctrl_click()])),
        ],
        &shift_and_ctrl,
    );
    let tie = click_magazine_holding(
        vec![
            hidden("First", OTHER, vec![shift_click()]),
            hidden("Second", CLOSE, vec![shift_click()]),
        ],
        &[Key::Shift],
    );
    let tie_first_greyed = click_magazine_holding(
        vec![
            greyed(hidden("First", OTHER, vec![shift_click()])),
            hidden("Second", CLOSE, vec![shift_click()]),
        ],
        &[Key::Shift],
    );
    let plain_first = click_magazine_holding(
        vec![
            hidden("Plain", OTHER, vec![Binding::mouse(MouseButton::Left)]),
            hidden("Chord", CLOSE, vec![shift_click()]),
        ],
        &[Key::Shift],
    );

    assert_eq!(one, [selected(10, 7), chose(OTHER, 10, 7)]);
    assert_eq!(two, [selected(10, 7), chose(CLOSE, 10, 7)]);
    assert_eq!(
        extra,
        [selected(10, 7), chose(OTHER, 10, 7)],
        "Alt is extra"
    );
    assert_eq!(
        two_greyed,
        [selected(10, 7), chose(OTHER, 10, 7)],
        "a greyed entry gives way to one with fewer modifiers"
    );
    assert_eq!(both_greyed, [selected(10, 7)], "else to the plain click");
    assert_eq!(tie, [selected(10, 7), chose(OTHER, 10, 7)], "bar order");
    assert_eq!(tie_first_greyed, [selected(10, 7), chose(CLOSE, 10, 7)]);
    assert_eq!(plain_first, [selected(10, 7), chose(CLOSE, 10, 7)]);
}

#[test]
fn a_bound_click_ends_a_press_whose_release_was_never_seen() {
    let mut stack = screen(shift_bar());

    stack.click(over(1, 2, 0), SIZE, false);
    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 0), SIZE, false);
    stack.hover(over(1, 2, 1), SIZE);
    stack.left_release(over(1, 2, 1), SIZE);

    assert_eq!(
        stack.take_events(),
        [selected(20, 8), selected(10, 7), chose(QUICK, 10, 7)],
        "the older press drags nothing"
    );
    assert_eq!(marked(&stack), Vec::<String>::new());
}

#[test]
fn a_click_on_a_pinned_tooltip_chooses_nothing() {
    let pin = || Pin {
        at: RowRef {
            item: 10,
            list: ListId(7),
        },
        caption: None,
        tooltip: "x".repeat(40).as_str().into(),
    };
    let on_the_backpack = over(1, 2, 0);
    let mut pinned = screen(shift_bar());
    let mut unpinned = screen(shift_bar());
    pinned.pin_tooltip(pin());
    pinned.tooltips(SIZE, &ten);
    press(&mut pinned, Key::Shift);
    press(&mut unpinned, Key::Shift);

    pinned.click(on_the_backpack, SIZE, false);
    unpinned.click(on_the_backpack, SIZE, false);

    assert_eq!(pinned.take_events(), [], "the pin is a surface");
    assert!(!pinned.lists_pressing());
    assert_eq!(
        unpinned.take_events(),
        [selected(20, 8), chose(QUICK, 20, 8)],
        "without the pin the click is bound"
    );
}

#[test]
fn a_bound_click_on_a_menu_screen_chooses_what_a_plain_one_does() {
    let button = |label: &str, action| MenuItem::Button {
        label: label.to_owned(),
        action,
        greyed: false,
    };
    let mut stack = MenuStack::new();
    stack.push(MenuScreen {
        items: vec![button("Play", 1), button("Settings", 2), button("Quit", 3)],
        bar: shift_bar(),
        ..MenuScreen::default()
    });

    press(&mut stack, Key::Shift);
    stack.click([640.0, 360.0], SIZE, false);

    assert_eq!(stack.take_events(), [MenuEvent::Chosen(2)]);
}

#[test]
fn a_modifier_held_before_the_screen_opened_is_not_held_for_a_click() {
    let mut stack = MenuStack::new();
    press(&mut stack, Key::Shift);
    stack.push_lists(rb_stack().top_lists().cloned().expect("a lists screen"));
    stack.set_bar(shift_bar());

    stack.click(over(0, 2, 0), SIZE, false);
    let before = stack.take_events();
    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 1), SIZE, false);
    let after = stack.take_events();

    assert_eq!(
        before,
        [selected(10, 7)],
        "Shift was not pressed on this screen"
    );
    assert_eq!(after, [selected(11, 7), chose(QUICK, 11, 7)]);
}

#[test]
fn a_bound_click_on_the_already_selected_item_tells_only_the_choice() {
    let mut stack = screen(shift_bar());

    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 1), SIZE, false);

    assert_eq!(stack.take_events(), [chose(QUICK, 11, 7)]);
}

#[test]
fn an_extra_held_modifier_lets_the_click_and_the_key_choose_alike() {
    let mut by_click = screen(shift_bar());
    let mut by_key = screen(shift_bar());
    let mut ctrl_only_click = screen(shift_bar());
    let mut ctrl_only_key = screen(shift_bar());

    holding(&mut by_click, &[Key::Ctrl, Key::Shift]);
    by_click.click(over(0, 2, 0), SIZE, false);
    holding(&mut by_key, &[Key::Ctrl, Key::Shift]);
    by_key.hover(over(0, 2, 0), SIZE);
    press(&mut by_key, Key::X);
    holding(&mut ctrl_only_click, &[Key::Ctrl]);
    ctrl_only_click.click(over(0, 2, 0), SIZE, false);
    holding(&mut ctrl_only_key, &[Key::Ctrl]);
    press(&mut ctrl_only_key, Key::X);

    let chosen_by_click = by_click.take_events().contains(&chose(QUICK, 10, 7));
    let chosen_by_key = by_key
        .take_events()
        .iter()
        .any(|event| matches!(event, MenuEvent::BarChosen { action, .. } if *action == QUICK));
    assert!(chosen_by_click, "Ctrl+Shift+click picks the Shift entry");
    assert!(chosen_by_key, "Ctrl+Shift+X picks the same entry");
    assert!(
        !ctrl_only_click
            .take_events()
            .iter()
            .any(|event| matches!(event, MenuEvent::BarChosen { .. })),
        "Ctrl alone is no click binding"
    );
    assert!(
        !ctrl_only_key
            .take_events()
            .iter()
            .any(|event| matches!(event, MenuEvent::BarChosen { .. })),
        "nor a key binding"
    );
}

#[test]
fn a_bound_click_moves_the_keyboard_focus_and_the_selection_to_the_item() {
    let mut stack = screen(shift_bar());
    press(&mut stack, Key::ArrowRight);
    let before = super::fixtures::focused_labels(&stack);
    stack.take_events();

    press(&mut stack, Key::Shift);
    stack.click(over(0, 2, 0), SIZE, false);

    assert_eq!(
        before, "Rounds,60",
        "the keyboard focus sits in the backpack"
    );
    assert_eq!(stack.take_events(), [selected(10, 7), chose(QUICK, 10, 7)]);
    assert_eq!(super::fixtures::focused_labels(&stack), "Magazine,2");
}
