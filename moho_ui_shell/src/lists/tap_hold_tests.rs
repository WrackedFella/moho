//! A key bar entry bound to holding a key is chosen once the key has been down for the game's hold
//! time, and a press entry on the same key is chosen by a tap, when the key is let go.

use std::time::Duration;

use moho_input::bindings::{Binding, Input, Modifiers};
use moho_input::key::Key;

use super::fixtures::{SIZE, list, lists_of, over, press, rb_stack, row, selected};
use super::{Column, ColumnPart, Element, Frame, Header, ItemLists, ListId, Prompt, RowRef};
use crate::key_bar::{KeyBarEntry, entry_rects};
use crate::menu::{MenuEvent, MenuItem, MenuScreen, MenuStack};

/// "Equip", on F.
const EQUIP: u32 = 80;
/// "Item menu", hidden, on holding F.
const MENU: u32 = 81;
/// "Quick move", hidden, on Shift+F.
const QUICK: u32 = 82;
/// "Shift equip", hidden, on Shift+F, for the bar whose hold needs Shift too.
const SHIFT_EQUIP: u32 = 83;
/// "Reload", on G.
const RELOAD: u32 = 84;
/// "Magazine menu", hidden, on holding G.
const MAG_MENU: u32 = 85;
/// A prompt on F.
const MORE: u32 = 86;

fn f() -> Binding {
    Binding::key(Key::F)
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn hidden(label: &str, action: u32, bindings: Vec<Binding>) -> KeyBarEntry<u32> {
    KeyBarEntry {
        bindings,
        hidden: true,
        ..KeyBarEntry::new(label, action)
    }
}

fn greyed(mut entry: KeyBarEntry<u32>) -> KeyBarEntry<u32> {
    entry.greyed = true;
    entry
}

fn equip() -> KeyBarEntry<u32> {
    KeyBarEntry {
        bindings: vec![f()],
        ..KeyBarEntry::new("Equip", EQUIP)
    }
}

fn item_menu() -> KeyBarEntry<u32> {
    hidden("Item menu", MENU, vec![f().held()])
}

/// "Equip" on F and the hidden "Item menu" on Hold F.
fn bar() -> Vec<KeyBarEntry<u32>> {
    vec![equip(), item_menu()]
}

/// The rig (list 7: Magazine 10, Bandage 11) beside the backpack (list 8) with `bar`, and
/// "Magazine" selected and focused.
fn screen(bar: Vec<KeyBarEntry<u32>>) -> MenuStack<u32> {
    let mut stack = rb_stack();
    stack.set_bar(bar);
    let magazine = over(0, 2, 0);
    stack.click(magazine, SIZE, false);
    stack.left_release(magazine, SIZE);
    assert_eq!(
        stack.take_events(),
        [selected(10, 7)],
        "the background selects Magazine"
    );
    stack
}

/// Choosing entry `action` with "Magazine" focused and selected.
fn chose(action: u32) -> MenuEvent<u32> {
    let row = RowRef {
        item: 10,
        list: ListId(7),
    };
    MenuEvent::BarChosen {
        action,
        focused: Some(row.clone()),
        selected: Some(row),
    }
}

/// The entries `events` chose, in order, whichever rows they name.
fn actions(events: &[MenuEvent<u32>]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|event| match event {
            MenuEvent::BarChosen { action, .. } => Some(*action),
            _ => None,
        })
        .collect()
}

fn release(stack: &mut MenuStack<u32>, key: Key) {
    stack.on_key(Input::Key(key), false, false);
}

/// The system's key repeat for a key that is down.
fn repeat(stack: &mut MenuStack<u32>, key: Key) {
    stack.on_key(Input::Key(key), true, true);
}

/// Presses F, runs the clock on a millisecond at a time and gives how many it took for "Item
/// menu" to be chosen; `None` when it is not within two seconds. Lets F go again.
fn held_for(stack: &mut MenuStack<u32>) -> Option<u64> {
    press(stack, Key::F);
    stack.take_events();
    let at = (1..=2000u64).find(|_| {
        stack.advance(ms(1));
        actions(&stack.take_events()).contains(&MENU)
    });
    release(stack, Key::F);
    stack.take_events();
    at
}

#[test]
fn a_tap_chooses_the_press_entry_when_the_key_is_let_go() {
    let mut stack = screen(bar());

    press(&mut stack, Key::F);
    let on_the_press = stack.take_events();
    stack.advance(ms(299));
    let before_the_hold_time = stack.take_events();
    release(&mut stack, Key::F);
    let on_the_release = stack.take_events();
    stack.advance(ms(1000));
    let later = stack.take_events();

    assert_eq!(on_the_press, [], "the key may yet be held");
    assert_eq!(before_the_hold_time, []);
    assert_eq!(on_the_release, [chose(EQUIP)], "Equip, and not Item menu");
    assert_eq!(later, [], "the wait is over");
}

#[test]
fn a_hold_chooses_the_hold_entry_once_at_the_hold_time_with_the_key_still_down() {
    let mut plain = screen(bar());
    let mut repeating = screen(bar());

    press(&mut plain, Key::F);
    let on_the_press = plain.take_events();
    plain.advance(ms(299));
    let just_before = plain.take_events();
    plain.advance(ms(1));
    let at_the_hold_time = plain.take_events();
    plain.advance(ms(1000));
    let after = plain.take_events();
    release(&mut plain, Key::F);
    let on_the_release = plain.take_events();

    press(&mut repeating, Key::F);
    repeating.advance(ms(100));
    repeat(&mut repeating, Key::F);
    repeating.advance(ms(100));
    repeat(&mut repeating, Key::F);
    let with_repeats = repeating.take_events();
    repeating.advance(ms(100));
    repeat(&mut repeating, Key::F);
    let at_the_hold_time_again = repeating.take_events();
    repeating.advance(ms(500));
    repeat(&mut repeating, Key::F);
    release(&mut repeating, Key::F);
    let rest = repeating.take_events();

    assert_eq!(on_the_press, []);
    assert_eq!(just_before, []);
    assert_eq!(at_the_hold_time, [chose(MENU)]);
    assert_eq!(after, [], "chosen once");
    assert_eq!(on_the_release, [], "letting go chooses nothing");
    assert_eq!(with_repeats, [], "a repeat is not a new press");
    assert_eq!(at_the_hold_time_again, [chose(MENU)]);
    assert_eq!(rest, []);
}

#[test]
fn the_hold_time_is_the_one_the_game_sets() {
    let mut by_default = screen(bar());
    let mut longer = screen(bar());
    let mut shorter = screen(bar());
    let mut across_screens = screen(bar());
    let mut across_clear = screen(bar());
    longer.set_hold_time(ms(1000));
    shorter.set_hold_time(ms(100));
    across_screens.set_hold_time(ms(1000));
    across_screens.push(MenuScreen::default());
    across_screens.pop();
    across_clear.set_hold_time(ms(1000));
    across_clear.clear();
    across_clear.push_lists(ItemLists {
        bar: bar(),
        ..rb_stack().top_lists().cloned().expect("a lists screen")
    });

    let default_time = held_for(&mut by_default);
    let longer_time = held_for(&mut longer);
    let shorter_time = held_for(&mut shorter);
    let after_push_and_pop = held_for(&mut across_screens);
    let after_clear = held_for(&mut across_clear);

    assert_eq!(default_time, Some(300), "0.3 s until set");
    assert_eq!(longer_time, Some(1000));
    assert_eq!(shorter_time, Some(100));
    assert_eq!(after_push_and_pop, Some(1000), "kept across push and pop");
    assert_eq!(after_clear, Some(1000), "kept across clear");
}

#[test]
fn with_no_live_hold_the_press_entry_acts_on_the_press() {
    let cases = [
        ("the hold entry is not on the bar", vec![equip()]),
        (
            "the hold entry is greyed",
            vec![equip(), greyed(item_menu())],
        ),
    ];

    for (name, bar) in cases {
        let mut stack = screen(bar);

        press(&mut stack, Key::F);
        let on_the_press = stack.take_events();
        stack.advance(ms(1000));
        repeat(&mut stack, Key::F);
        let kept_down = stack.take_events();
        release(&mut stack, Key::F);
        let on_the_release = stack.take_events();

        assert_eq!(on_the_press, [chose(EQUIP)], "{name}");
        assert_eq!(kept_down, [], "{name}: keeping F down chooses nothing more");
        assert_eq!(on_the_release, [], "{name}");
    }
}

#[test]
fn a_hold_works_and_a_tap_does_nothing_when_the_press_entry_is_greyed_or_gone() {
    let cases = [
        ("Equip is greyed", vec![greyed(equip()), item_menu()]),
        ("Equip is not on the bar", vec![item_menu()]),
    ];

    for (name, bar) in cases {
        let mut tapped = screen(bar.clone());
        let mut held = screen(bar);

        press(&mut tapped, Key::F);
        tapped.advance(ms(100));
        release(&mut tapped, Key::F);
        press(&mut held, Key::F);
        let on_the_press = held.take_events();
        held.advance(ms(300));
        let at_the_hold_time = held.take_events();
        release(&mut held, Key::F);
        let on_the_release = held.take_events();

        assert_eq!(tapped.take_events(), [], "{name}: a tap chooses nothing");
        assert_eq!(on_the_press, [], "{name}");
        assert_eq!(at_the_hold_time, [chose(MENU)], "{name}: the hold works");
        assert_eq!(on_the_release, [], "{name}");
    }
}

#[test]
fn what_a_press_can_do_is_fixed_when_it_starts() {
    let mut acted = screen(vec![equip()]);
    let mut tapped = screen(bar());
    let mut held = screen(bar());

    press(&mut acted, Key::F);
    acted.set_bar(bar());
    acted.advance(ms(1000));
    release(&mut acted, Key::F);
    press(&mut tapped, Key::F);
    tapped.set_bar(Vec::new());
    release(&mut tapped, Key::F);
    press(&mut held, Key::F);
    held.set_bar(vec![greyed(equip()), greyed(item_menu())]);
    held.advance(ms(300));

    assert_eq!(
        acted.take_events(),
        [chose(EQUIP)],
        "the bar gained a hold after the press: nothing more"
    );
    assert_eq!(
        tapped.take_events(),
        [chose(EQUIP)],
        "the bar lost its entries after the press: the tap still counts"
    );
    assert_eq!(
        held.take_events(),
        [chose(MENU)],
        "the entries were greyed after the press: the hold still counts"
    );
}

#[test]
fn a_tap_and_a_hold_name_the_item_selected_at_the_press() {
    let mut tapped = screen(bar());
    let mut held = screen(bar());
    let bandage = over(0, 2, 1);

    press(&mut tapped, Key::F);
    tapped.click(bandage, SIZE, false);
    tapped.left_release(bandage, SIZE);
    let selecting = tapped.take_events();
    release(&mut tapped, Key::F);
    press(&mut held, Key::F);
    held.click(bandage, SIZE, false);
    held.left_release(bandage, SIZE);
    held.take_events();
    held.advance(ms(300));

    assert_eq!(
        selecting,
        [selected(11, 7)],
        "Bandage is selected meanwhile"
    );
    assert_eq!(tapped.take_events(), [chose(EQUIP)], "for Magazine");
    assert_eq!(held.take_events(), [chose(MENU)], "for Magazine");
}

/// What can happen to the screens while a key is down.
struct Interruption {
    name: &'static str,
    act: fn(&mut MenuStack<u32>),
}

fn interruptions() -> Vec<Interruption> {
    vec![
        Interruption {
            name: "a menu screen opens",
            act: |stack| stack.push(MenuScreen::default()),
        },
        Interruption {
            name: "an item screen opens",
            act: |stack| stack.push_lists(ItemLists::default()),
        },
        Interruption {
            name: "the top screen closes",
            act: |stack| stack.pop(),
        },
        Interruption {
            name: "every screen closes",
            act: |stack| stack.clear(),
        },
        Interruption {
            name: "an action list opens",
            act: |stack| stack.open_focused_actions(),
        },
        Interruption {
            name: "an action list opens and closes",
            act: |stack| {
                stack.open_focused_actions();
                press(stack, Key::Escape);
            },
        },
    ]
}

/// The screen of [`screen`] with a copy of itself opened over it.
fn two_deep() -> MenuStack<u32> {
    let mut stack = screen(bar());
    let below = stack.top_lists().cloned().expect("a lists screen");
    stack.push_lists(below);
    stack
}

#[test]
fn a_screen_or_an_action_list_opening_or_closing_ends_the_press() {
    for Interruption { name, act } in interruptions() {
        let mut clock_first = two_deep();
        let mut release_first = two_deep();

        press(&mut clock_first, Key::F);
        act(&mut clock_first);
        clock_first.advance(ms(1000));
        release(&mut clock_first, Key::F);
        press(&mut release_first, Key::F);
        act(&mut release_first);
        release(&mut release_first, Key::F);
        release_first.advance(ms(1000));

        assert_eq!(clock_first.take_events(), [], "{name}: no hold, no tap");
        assert_eq!(release_first.take_events(), [], "{name}: no tap, no hold");
    }
}

#[test]
fn the_press_after_an_interruption_starts_fresh() {
    let mut tapped = two_deep();
    let mut held = two_deep();

    press(&mut tapped, Key::F);
    tapped.pop();
    press(&mut tapped, Key::F);
    release(&mut tapped, Key::F);
    press(&mut held, Key::F);
    held.pop();
    press(&mut held, Key::F);
    held.advance(ms(300));

    assert_eq!(tapped.take_events(), [chose(EQUIP)], "one tap");
    assert_eq!(held.take_events(), [chose(MENU)], "one hold");
}

#[test]
fn a_chord_on_the_key_acts_on_the_press_and_kept_down_opens_nothing() {
    let with_chord = || {
        let mut entries = bar();
        entries.push(hidden(
            "Quick move",
            QUICK,
            vec![f().with(Modifiers::SHIFT)],
        ));
        screen(entries)
    };
    let mut shift_kept = with_chord();
    let mut shift_let_go = with_chord();

    press(&mut shift_kept, Key::Shift);
    press(&mut shift_kept, Key::F);
    let kept_on_the_press = shift_kept.take_events();
    shift_kept.advance(ms(1000));
    release(&mut shift_kept, Key::F);
    release(&mut shift_kept, Key::Shift);
    press(&mut shift_let_go, Key::Shift);
    press(&mut shift_let_go, Key::F);
    let let_go_on_the_press = shift_let_go.take_events();
    release(&mut shift_let_go, Key::Shift);
    shift_let_go.advance(ms(1000));
    release(&mut shift_let_go, Key::F);

    assert_eq!(kept_on_the_press, [chose(QUICK)], "Equip is not chosen");
    assert_eq!(shift_kept.take_events(), [], "Shift still down");
    assert_eq!(let_go_on_the_press, [chose(QUICK)]);
    assert_eq!(shift_let_go.take_events(), [], "Shift let go before F");
}

#[test]
fn a_click_on_the_entry_does_not_wait() {
    let mut stack = screen(bar());
    let [rect] = entry_rects(1, SIZE)[..] else {
        panic!("one entry is shown")
    };
    let middle = [
        (rect.min[0] + rect.max[0]) / 2.0,
        (rect.min[1] + rect.max[1]) / 2.0,
    ];

    stack.click(middle, SIZE, false);
    let on_the_press = stack.take_events();
    stack.left_release(middle, SIZE);
    stack.advance(ms(1000));
    let after = stack.take_events();

    assert_eq!(on_the_press, [chose(EQUIP)]);
    assert_eq!(after, [], "no hold follows a click");
}

#[test]
fn with_its_chord_greyed_or_unbound_a_key_with_a_modifier_held_waits_like_the_plain_key() {
    let quick = || hidden("Quick move", QUICK, vec![f().with(Modifiers::SHIFT)]);
    let cases = [
        (
            "the chord is greyed",
            vec![equip(), item_menu(), greyed(quick())],
        ),
        ("no entry has the chord", bar()),
    ];

    for (name, bar) in cases {
        let mut tapped = screen(bar.clone());
        let mut held = screen(bar);

        press(&mut tapped, Key::Shift);
        press(&mut tapped, Key::F);
        let on_the_press = tapped.take_events();
        release(&mut tapped, Key::F);
        let on_the_release = tapped.take_events();
        press(&mut held, Key::Shift);
        press(&mut held, Key::F);
        held.advance(ms(300));
        let at_the_hold_time = held.take_events();

        assert_eq!(on_the_press, [], "{name}: waits");
        assert_eq!(on_the_release, [chose(EQUIP)], "{name}: a tap");
        assert_eq!(at_the_hold_time, [chose(MENU)], "{name}: a hold");
    }
}

#[test]
fn a_hold_with_a_modifier_waits_only_while_it_is_held_and_its_tap_needs_it_too() {
    let shift_hold = || hidden("Item menu", MENU, vec![f().held().with(Modifiers::SHIFT)]);
    let shift_equip = || hidden("Shift equip", SHIFT_EQUIP, vec![f().with(Modifiers::SHIFT)]);
    let plain_tap = || screen(vec![equip(), shift_hold()]);
    let shifted_tap = || screen(vec![shift_equip(), shift_hold()]);

    let mut no_shift = plain_tap();
    press(&mut no_shift, Key::F);
    let no_shift_on_the_press = no_shift.take_events();
    no_shift.advance(ms(1000));
    let no_shift_later = no_shift.take_events();

    let mut plain_tapped = plain_tap();
    press(&mut plain_tapped, Key::Shift);
    press(&mut plain_tapped, Key::F);
    let plain_on_the_press = plain_tapped.take_events();
    release(&mut plain_tapped, Key::F);
    let plain_on_the_release = plain_tapped.take_events();
    let mut plain_held = plain_tap();
    press(&mut plain_held, Key::Shift);
    press(&mut plain_held, Key::F);
    plain_held.advance(ms(300));

    let mut shifted_tapped = shifted_tap();
    press(&mut shifted_tapped, Key::Shift);
    press(&mut shifted_tapped, Key::F);
    let shifted_on_the_press = shifted_tapped.take_events();
    release(&mut shifted_tapped, Key::F);
    let mut shifted_held = shifted_tap();
    press(&mut shifted_held, Key::Shift);
    press(&mut shifted_held, Key::F);
    shifted_held.advance(ms(300));
    let mut shifted_without = shifted_tap();
    press(&mut shifted_without, Key::F);
    shifted_without.advance(ms(1000));
    release(&mut shifted_without, Key::F);

    assert_eq!(
        no_shift_on_the_press,
        [chose(EQUIP)],
        "no Shift: the hold is not live"
    );
    assert_eq!(no_shift_later, []);
    assert_eq!(plain_on_the_press, [], "Shift held: the key waits");
    assert_eq!(
        plain_on_the_release,
        [],
        "Equip needs fewer modifiers than the hold: it is not the tap"
    );
    assert_eq!(plain_held.take_events(), [chose(MENU)]);
    assert_eq!(shifted_on_the_press, []);
    assert_eq!(shifted_tapped.take_events(), [chose(SHIFT_EQUIP)]);
    assert_eq!(shifted_held.take_events(), [chose(MENU)]);
    assert_eq!(
        shifted_without.take_events(),
        [],
        "neither needs no Shift, and nothing is bound to F alone"
    );
}

#[test]
fn two_keys_down_at_once_each_keep_their_own_tap_and_hold() {
    let two_keys = || {
        let mut entries = bar();
        entries.push(KeyBarEntry {
            bindings: vec![Binding::key(Key::G)],
            ..KeyBarEntry::new("Reload", RELOAD)
        });
        entries.push(hidden(
            "Magazine menu",
            MAG_MENU,
            vec![Binding::key(Key::G).held()],
        ));
        screen(entries)
    };
    let mut staggered = two_keys();
    let mut one_tapped = two_keys();

    press(&mut staggered, Key::F);
    staggered.advance(ms(100));
    press(&mut staggered, Key::G);
    staggered.advance(ms(200));
    let f_held = staggered.take_events();
    staggered.advance(ms(99));
    let g_not_yet = staggered.take_events();
    staggered.advance(ms(1));
    let g_held = staggered.take_events();
    press(&mut one_tapped, Key::F);
    press(&mut one_tapped, Key::G);
    release(&mut one_tapped, Key::F);
    let f_tapped = one_tapped.take_events();
    one_tapped.advance(ms(300));
    let g_held_alone = one_tapped.take_events();

    assert_eq!(f_held, [chose(MENU)], "F runs from its own press");
    assert_eq!(g_not_yet, []);
    assert_eq!(
        g_held,
        [chose(MAG_MENU)],
        "G runs 0.3 s after its own press"
    );
    assert_eq!(f_tapped, [chose(EQUIP)], "G down does not swallow F's tap");
    assert_eq!(g_held_alone, [chose(MAG_MENU)]);
}

#[test]
fn a_press_whose_release_was_never_seen_starts_over() {
    let mut held = screen(bar());
    let mut tapped = screen(bar());

    press(&mut held, Key::F);
    held.advance(ms(200));
    press(&mut held, Key::F);
    held.advance(ms(299));
    let before = held.take_events();
    held.advance(ms(1));
    let at_the_new_hold_time = held.take_events();
    press(&mut tapped, Key::F);
    press(&mut tapped, Key::F);
    release(&mut tapped, Key::F);

    assert_eq!(before, [], "0.3 s from the second press, not the first");
    assert_eq!(at_the_new_hold_time, [chose(MENU)]);
    assert_eq!(tapped.take_events(), [chose(EQUIP)], "one tap, not two");
}

/// "Pack" (list 1: Rifle 1 with a tooltip, Note 3 with none) over the Details card, a prompt on
/// the card bound to F, and the bar of [`bar`].
fn prompted() -> MenuStack<u32> {
    let rows = vec![
        row("Rifle", None, Some("Semi-auto."), 1),
        row("Note", None, None, 3),
    ];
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
        bar: bar(),
        prompts: vec![Prompt {
            on: Element::Details,
            entry: KeyBarEntry {
                bindings: vec![f()],
                ..KeyBarEntry::new("More", MORE)
            },
        }],
        ..lists_of(vec![list(1, "Pack", rows)])
    };
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack
}

#[test]
fn a_live_prompt_on_the_key_wins_it_and_the_hold_never_starts() {
    let mut live = prompted();
    let mut not_live = prompted();
    press(&mut not_live, Key::ArrowDown);
    not_live.take_events();

    press(&mut live, Key::F);
    let on_the_press = live.take_events();
    live.advance(ms(1000));
    release(&mut live, Key::F);
    let after = live.take_events();
    press(&mut not_live, Key::F);
    let not_live_on_the_press = not_live.take_events();
    not_live.advance(ms(300));
    let not_live_held = not_live.take_events();

    assert_eq!(
        on_the_press,
        [MenuEvent::PromptChosen {
            action: MORE,
            on: Element::Details,
            focused: Some(RowRef {
                item: 1,
                list: ListId(1)
            }),
        }]
    );
    assert_eq!(after, [], "no hold follows a prompt");
    assert_eq!(
        not_live_on_the_press,
        [],
        "the prompt has no card text: wait"
    );
    assert_eq!(actions(&not_live_held), [MENU]);
}

#[test]
fn with_an_action_list_open_neither_entry_runs() {
    let mut opened_first = screen(bar());
    let mut closed_after = screen(bar());

    opened_first.open_focused_actions();
    opened_first.take_events();
    press(&mut opened_first, Key::F);
    opened_first.advance(ms(1000));
    release(&mut opened_first, Key::F);
    closed_after.open_focused_actions();
    closed_after.take_events();
    press(&mut closed_after, Key::F);
    press(&mut closed_after, Key::Escape);
    closed_after.take_events();
    closed_after.advance(ms(1000));
    release(&mut closed_after, Key::F);

    assert_eq!(opened_first.take_events(), []);
    assert_eq!(
        closed_after.take_events(),
        [],
        "closing the list does not start the wait late"
    );
}

#[test]
fn on_a_menu_screen_a_press_entry_acts_on_the_press_and_a_hold_does_nothing() {
    let menu = |bar: Vec<KeyBarEntry<u32>>| {
        let mut stack = MenuStack::new();
        stack.push(MenuScreen {
            items: vec![MenuItem::Button {
                label: "Play".to_owned(),
                action: 1,
                greyed: false,
            }],
            bar,
            ..MenuScreen::default()
        });
        stack
    };
    let mut both = menu(bar());
    let mut hold_only = menu(vec![item_menu()]);

    press(&mut both, Key::F);
    let on_the_press = both.take_events();
    both.advance(ms(1000));
    release(&mut both, Key::F);
    let after = both.take_events();
    press(&mut hold_only, Key::F);
    hold_only.advance(ms(1000));
    release(&mut hold_only, Key::F);

    assert_eq!(
        on_the_press,
        [MenuEvent::BarChosen {
            action: EQUIP,
            focused: None,
            selected: None,
        }]
    );
    assert_eq!(after, [], "the hold does nothing");
    assert_eq!(hold_only.take_events(), []);
}

/// The screen of [`screen`] with entries on F and on G, each a press and a hold.
fn f_and_g() -> MenuStack<u32> {
    let mut entries = bar();
    entries.push(KeyBarEntry {
        bindings: vec![Binding::key(Key::G)],
        ..KeyBarEntry::new("Reload", RELOAD)
    });
    entries.push(hidden(
        "Magazine menu",
        MAG_MENU,
        vec![Binding::key(Key::G).held()],
    ));
    screen(entries)
}

#[test]
fn a_hold_time_of_zero_chooses_the_hold_on_the_first_advance() {
    let mut instant = screen(bar());
    let mut by_default = screen(bar());
    instant.set_hold_time(Duration::ZERO);

    press(&mut instant, Key::F);
    let on_the_press = instant.take_events();
    instant.advance(Duration::ZERO);
    let after_no_time = instant.take_events();
    press(&mut by_default, Key::F);
    by_default.advance(Duration::ZERO);

    assert_eq!(on_the_press, [], "still no choice on the press");
    assert_eq!(after_no_time, [chose(MENU)]);
    assert_eq!(by_default.take_events(), [], "0.3 s has not passed");
}

#[test]
fn a_hold_time_set_while_the_key_is_down_applies_to_that_wait() {
    let mut shortened = screen(bar());
    let mut lengthened = screen(bar());

    press(&mut shortened, Key::F);
    shortened.set_hold_time(ms(100));
    shortened.advance(ms(100));
    press(&mut lengthened, Key::F);
    lengthened.set_hold_time(ms(1000));
    lengthened.advance(ms(300));
    let too_early = lengthened.take_events();
    lengthened.advance(ms(700));

    assert_eq!(shortened.take_events(), [chose(MENU)]);
    assert_eq!(too_early, [], "the old 0.3 s no longer counts");
    assert_eq!(lengthened.take_events(), [chose(MENU)]);
}

#[test]
fn two_holds_reached_in_one_advance_are_chosen_oldest_first_and_once() {
    let mut stack = f_and_g();

    press(&mut stack, Key::F);
    press(&mut stack, Key::G);
    stack.advance(ms(5000));
    let both = stack.take_events();
    stack.advance(ms(5000));
    release(&mut stack, Key::F);
    release(&mut stack, Key::G);

    assert_eq!(both, [chose(MENU), chose(MAG_MENU)]);
    assert_eq!(stack.take_events(), [], "each once, and no tap after");
}

#[test]
fn an_advance_far_past_the_hold_time_chooses_the_hold_once_and_the_release_nothing() {
    let mut stack = screen(bar());

    press(&mut stack, Key::F);
    stack.advance(Duration::from_secs(10));
    let held = stack.take_events();
    release(&mut stack, Key::F);

    assert_eq!(held, [chose(MENU)]);
    assert_eq!(stack.take_events(), []);
}

#[test]
fn the_release_of_another_key_leaves_a_waiting_key_alone() {
    let mut never_pressed = f_and_g();
    let mut already_let_go = f_and_g();

    press(&mut never_pressed, Key::F);
    release(&mut never_pressed, Key::G);
    let after_g = never_pressed.take_events();
    release(&mut never_pressed, Key::F);
    press(&mut already_let_go, Key::G);
    release(&mut already_let_go, Key::G);
    already_let_go.take_events();
    press(&mut already_let_go, Key::F);
    release(&mut already_let_go, Key::G);
    release(&mut already_let_go, Key::F);

    assert_eq!(after_g, []);
    assert_eq!(never_pressed.take_events(), [chose(EQUIP)], "F's own tap");
    assert_eq!(already_let_go.take_events(), [chose(EQUIP)]);
}

#[test]
fn a_repeat_after_an_interruption_starts_no_wait() {
    let mut stack = screen(bar());

    press(&mut stack, Key::F);
    stack.push(MenuScreen::default());
    stack.pop();
    repeat(&mut stack, Key::F);
    let on_the_repeat = stack.take_events();
    stack.advance(ms(1000));
    release(&mut stack, Key::F);

    assert_eq!(on_the_repeat, []);
    assert_eq!(stack.take_events(), [], "no hold and no tap");
}

#[test]
fn a_hold_bound_to_a_mouse_button_does_nothing_and_the_press_entry_acts_on_the_press() {
    let middle = Input::Mouse(moho_input::key::MouseButton::Middle);
    let on_middle = Binding::mouse(moho_input::key::MouseButton::Middle);
    let mut stack = screen(vec![
        KeyBarEntry {
            bindings: vec![on_middle],
            ..KeyBarEntry::new("Equip", EQUIP)
        },
        hidden("Item menu", MENU, vec![on_middle.held()]),
    ]);

    stack.on_key(middle, true, false);
    let on_the_press = stack.take_events();
    stack.advance(ms(1000));
    stack.on_key(middle, false, false);

    assert_eq!(on_the_press, [chose(EQUIP)]);
    assert_eq!(
        stack.take_events(),
        [],
        "no hold, and the release is nothing"
    );
}
