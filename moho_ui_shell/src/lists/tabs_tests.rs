//! A header's row of tabs: how it is laid out and drawn, how a click, a key or the tab focus picks
//! a tab, which header a tab key turns, and that the game alone changes the current tab.
//!
//! The row is read from `headers()` as texts: a tab is the header text with its label, drawn in
//! the role colour of its state, and a tab is clicked at the left of its label.

use moho_input::bindings::{Binding, Input};
use moho_input::key::Key;
use proptest::prelude::{prop, prop_assert, proptest};

use super::fixtures::{FOCUS, SIZE, find, list, lists_of, press, quiet, row, y_of};
use super::header::HeaderText;
use super::{
    Column, ColumnPart, Element, Frame, Header, InputPassing, ItemList, ItemLists, ListId, Pin,
    Prompt, RowRef, Tab, Tabs,
};
use crate::key_bar::KeyBarEntry;
use crate::menu::{MenuEvent, MenuStack};
use crate::paint_role::PaintRole;
use crate::text::{Anchor, ScreenText};

const TAB: [u8; 4] = [150, 150, 150, 255];
const CURRENT: [u8; 4] = [235, 235, 235, 255];
const GREYED: [u8; 4] = [90, 90, 90, 255];
/// The height of the line the tabs take under a header's title, in points.
const TAB_LINE: f32 = 28.0;
/// The space between two labels of the row, in points.
const TAB_GAP: f32 = 18.0;
const EPSILON: f32 = 0.5;
const MORE: u32 = 900;
const SORT: u32 = 901;

/// 10 points a character at any size.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

/// A row of tabs with these labels, none current, Q before and E after.
fn tabs(labels: &[&str]) -> Tabs {
    Tabs {
        tabs: labels.iter().map(|label| Tab::from(*label)).collect(),
        previous: vec![Binding::key(Key::Q)],
        next: vec![Binding::key(Key::E)],
        ..Tabs::default()
    }
}

fn current(tabs: Tabs, at: usize) -> Tabs {
    Tabs {
        current: Some(at),
        ..tabs
    }
}

fn grey(mut tabs: Tabs, at: usize) -> Tabs {
    tabs.tabs[at].greyed = true;
    tabs
}

fn overview_and_parts() -> Tabs {
    current(tabs(&["Overview", "Parts"]), 0)
}

fn header(title: &str, tabs: Option<Tabs>) -> Header {
    Header {
        title: title.to_owned(),
        tabs: tabs.map(Box::new),
        ..Header::default()
    }
}

fn pack(header: Header) -> ItemList<u32> {
    ItemList {
        header,
        ..list(
            1,
            "Pack",
            vec![
                row("Rifle", None, Some("Semi-auto."), 1),
                row("SMG", None, Some("Rapid fire."), 2),
                row("Note", None, None, 3),
            ],
        )
    }
}

/// "Pack" (list 1: Rifle and SMG with tooltips, Note with none) over the Details card, in a frame
/// titled "Frame"; each header carries the tabs it is given. The focus starts on Rifle.
fn screen_data(
    list_tabs: Option<Tabs>,
    card_tabs: Option<Tabs>,
    frame_tabs: Option<Tabs>,
) -> ItemLists<u32> {
    ItemLists {
        frame: Some(Frame {
            header: header("Frame", frame_tabs),
            columns: vec![Column {
                parts: vec![
                    ColumnPart::List(ListId(1)),
                    ColumnPart::Details(header("Details", card_tabs)),
                ],
            }],
            ..Frame::default()
        }),
        ..lists_of(vec![pack(header("Pack", list_tabs))])
    }
}

fn open(data: ItemLists<u32>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack
}

fn on_list() -> Element {
    Element::List(ListId(1))
}

fn chosen(on: Element, tab: usize) -> MenuEvent<u32> {
    MenuEvent::TabChosen { on, tab }
}

/// Every text of every header on the screen.
fn header_texts(stack: &MenuStack<u32>) -> Vec<HeaderText> {
    stack
        .headers(SIZE, &ten)
        .into_iter()
        .flat_map(|paint| paint.texts)
        .collect()
}

fn shown(stack: &MenuStack<u32>, label: &str) -> HeaderText {
    let found: Vec<HeaderText> = header_texts(stack)
        .into_iter()
        .filter(|shown| shown.text.text == label)
        .collect();
    assert_eq!(found.len(), 1, "{label:?} is drawn once: {found:?}");
    found.into_iter().next().expect("one text")
}

fn tab_text(stack: &MenuStack<u32>, label: &str) -> ScreenText {
    shown(stack, label).text
}

fn colour(stack: &MenuStack<u32>, label: &str) -> [u8; 4] {
    tab_text(stack, label).color
}

fn colours(stack: &MenuStack<u32>, labels: &[&str]) -> Vec<[u8; 4]> {
    labels.iter().map(|label| colour(stack, label)).collect()
}

/// Of `labels`, those drawn in the focus colour.
fn focused_tabs(stack: &MenuStack<u32>, labels: &[&str]) -> Vec<String> {
    labels
        .iter()
        .filter(|label| colour(stack, label) == FOCUS)
        .map(|label| (*label).to_owned())
        .collect()
}

/// A point just inside the left end of a tab's label.
fn at(text: &ScreenText) -> [f32; 2] {
    [text.offset[0] + 5.0, y_of(text)]
}

fn click(stack: &mut MenuStack<u32>, point: [f32; 2]) {
    stack.click(point, SIZE, false);
    stack.left_release(point, SIZE);
}

/// What pressing `key` on `stack` tells the game, without the selection changes.
fn pressed(stack: &mut MenuStack<u32>, key: Key) -> Vec<MenuEvent<u32>> {
    stack.take_events();
    press(stack, key);
    quiet(stack.take_events())
}

#[test]
fn a_click_the_next_key_and_enter_each_report_the_tab_and_change_nothing() {
    let data = || screen_data(Some(overview_and_parts()), None, None);
    let mut by_click = open(data());
    let mut by_key = open(data());
    let mut by_enter = open(data());

    let parts = at(&tab_text(&by_click, "Parts"));
    click(&mut by_click, parts);
    let clicked = quiet(by_click.take_events());
    press(&mut by_key, Key::E);
    let keyed = quiet(by_key.take_events());
    let parts = at(&tab_text(&by_enter, "Parts"));
    by_enter.hover(parts, SIZE);
    press(&mut by_enter, Key::Enter);
    let entered = quiet(by_enter.take_events());

    let expected = [chosen(on_list(), 1)];
    assert_eq!(clicked, expected, "a click");
    assert_eq!(keyed, expected, "the next-tab key");
    assert_eq!(entered, expected, "Enter on the focused tab");
    for (case, stack) in [("click", &by_click), ("key", &by_key), ("enter", &by_enter)] {
        assert_eq!(colour(stack, "Overview"), CURRENT, "{case}: still current");
        assert_ne!(colour(stack, "Parts"), CURRENT, "{case}: not yet current");
    }
    assert_eq!(colours(&by_click, &["Overview", "Parts"]), [CURRENT, TAB]);
    assert_eq!(colours(&by_key, &["Overview", "Parts"]), [CURRENT, TAB]);
    by_key.set_lists(screen_data(
        Some(current(tabs(&["Overview", "Parts"]), 1)),
        None,
        None,
    ));
    assert_eq!(
        colours(&by_key, &["Overview", "Parts"]),
        [TAB, CURRENT],
        "the game's answer changes the tabs"
    );
}

#[test]
fn a_greyed_tab_reports_nothing_when_clicked() {
    let row_of = grey(current(tabs(&["Overview", "Parts", "Upgrades"]), 0), 2);
    let mut stack = open(screen_data(Some(row_of), None, None));
    let upgrades = tab_text(&stack, "Upgrades");

    click(&mut stack, at(&upgrades));
    let clicked = quiet(stack.take_events());
    stack.hover(at(&upgrades), SIZE);
    press(&mut stack, Key::Enter);
    let entered = quiet(stack.take_events());

    assert_eq!(upgrades.color, GREYED);
    assert_eq!(GREYED, PaintRole::TabGreyed.default_color());
    assert_eq!(clicked, []);
    assert_eq!(entered, [], "nor does the tab take the focus and Enter");
}

#[test]
fn the_tab_keys_pass_greyed_tabs_and_join_the_ends() {
    let labels = ["Overview", "Parts", "Upgrades"];
    let cases = [
        (
            "next from Parts passes greyed Upgrades to Overview",
            1,
            Key::E,
            0,
        ),
        ("next from Overview", 0, Key::E, 1),
        (
            "previous from Overview passes Upgrades to Parts",
            0,
            Key::Q,
            1,
        ),
        ("previous from Parts", 1, Key::Q, 0),
    ];
    for (case, at, key, expected) in cases {
        let row_of = grey(current(tabs(&labels), at), 2);
        let mut stack = open(screen_data(Some(row_of), None, None));

        let events = pressed(&mut stack, key);

        assert_eq!(events, [chosen(on_list(), expected)], "{case}");
    }
    let middle = ["First", "Middle", "Last"];
    for (case, at, key, expected) in [
        ("next passes a greyed middle", 0, Key::E, 2),
        ("previous passes a greyed middle", 2, Key::Q, 0),
        ("next from the last joins the first", 2, Key::E, 0),
        ("previous from the first joins the last", 0, Key::Q, 2),
    ] {
        let row_of = grey(current(tabs(&middle), at), 1);
        let mut stack = open(screen_data(Some(row_of), None, None));

        let events = pressed(&mut stack, key);

        assert_eq!(events, [chosen(on_list(), expected)], "{case}");
    }
}

fn pin_on_rifle() -> Pin<u32> {
    Pin {
        at: RowRef {
            item: 1,
            list: ListId(1),
        },
        caption: Some("Rifle".to_owned()),
        tooltip: "Long note.".into(),
    }
}

/// "Pack" (Rifle) over the card in one column and "Crate" (Bandage) in the next.
fn card_screen(card_tabs: Tabs) -> MenuStack<u32> {
    open(ItemLists {
        frame: Some(Frame {
            columns: vec![
                Column {
                    parts: vec![
                        ColumnPart::List(ListId(1)),
                        ColumnPart::Details(header("Details", Some(card_tabs))),
                    ],
                },
                Column {
                    parts: vec![ColumnPart::List(ListId(2))],
                },
            ],
            ..Frame::default()
        }),
        ..lists_of(vec![
            list(1, "Pack", vec![row("Rifle", None, Some("Semi-auto."), 1)]),
            list(
                2,
                "Crate",
                vec![row("Bandage", None, Some("Stops bleeding."), 3)],
            ),
        ])
    })
}

#[test]
fn tabs_head_the_expanded_card_and_not_the_short_one() {
    let mut stack = card_screen(overview_and_parts());
    stack.pin_tooltip(pin_on_rifle());
    press(&mut stack, Key::ArrowRight);
    stack.take_events();

    let title = tab_text(&stack, "Details");
    let overview = tab_text(&stack, "Overview");
    let parts = tab_text(&stack, "Parts");
    let mut cards: Vec<_> = stack
        .tooltips(SIZE, &ten)
        .into_iter()
        .filter(|paint| (paint.panel.min[0] - title.offset[0]).abs() < EPSILON)
        .collect();
    cards.sort_by(|a, b| a.panel.min[1].total_cmp(&b.panel.min[1]));

    assert_eq!(cards.len(), 2, "the expanded card and the short one");
    let (expanded, short) = (&cards[0], &cards[1]);
    for tab in [&overview, &parts] {
        assert!(
            (y_of(tab) - (y_of(&title) + TAB_LINE)).abs() < EPSILON,
            "the tabs are the line under the card's title: {tab:?} under {title:?}"
        );
        assert!(
            y_of(tab) < short.panel.min[1],
            "above the short card at the foot: {tab:?} and {:?}",
            short.panel
        );
        assert!(
            short.texts.iter().all(|text| text.text != tab.text),
            "the short card has no tab: {short:?}"
        );
    }
    assert_eq!(
        tab_text(&stack, "Q").offset[0],
        title.offset[0],
        "left of the card"
    );
    let caption = &expanded.texts[0];
    assert_eq!(caption.text, "Rifle");
    assert!(
        y_of(caption) > y_of(&parts),
        "the pin's caption is the first line under the tabs: {caption:?}"
    );
    assert!(
        short
            .texts
            .iter()
            .any(|text| text.text == "Stops bleeding."),
        "it is the focused row's card: {short:?}"
    );
}

#[test]
fn picking_the_current_tab_reports_nothing() {
    let mut by_click = open(screen_data(Some(overview_and_parts()), None, None));
    let mut by_enter = open(screen_data(Some(overview_and_parts()), None, None));
    let overview = tab_text(&by_click, "Overview");

    click(&mut by_click, at(&overview));
    let clicked = quiet(by_click.take_events());
    by_enter.hover(at(&overview), SIZE);
    press(&mut by_enter, Key::Enter);
    let entered = quiet(by_enter.take_events());

    assert_eq!(overview.color, CURRENT);
    assert_eq!(CURRENT, PaintRole::TabCurrent.default_color());
    assert_eq!(clicked, []);
    assert_eq!(entered, []);
}

#[test]
fn the_tab_keys_do_nothing_with_no_other_tab_to_pick() {
    let cases = [
        ("one tab", current(tabs(&["Overview"]), 0)),
        (
            "the only other tab is greyed",
            grey(current(tabs(&["Overview", "Parts"]), 0), 1),
        ),
        ("no tab at all", tabs(&[])),
    ];
    for (case, row_of) in cases {
        let mut stack = open(screen_data(Some(row_of), None, None));

        let next = pressed(&mut stack, Key::E);
        let previous = pressed(&mut stack, Key::Q);

        assert_eq!(next, [], "{case}: next");
        assert_eq!(previous, [], "{case}: previous");
    }
    let mut control = open(screen_data(
        Some(current(tabs(&["Overview", "Parts"]), 0)),
        None,
        None,
    ));
    assert_eq!(
        pressed(&mut control, Key::E),
        [chosen(on_list(), 1)],
        "with another tab to pick the same key chooses it"
    );
}

#[test]
fn a_tab_key_turns_the_focused_lists_row_then_the_cards_then_the_frames() {
    let on_t = |labels: &[&str]| Tabs {
        next: vec![Binding::key(Key::T)],
        ..current(tabs(labels), 0)
    };
    let row_of = || Some(overview_and_parts());
    let cases = [
        (
            "the list's, with the card and frame also using E",
            screen_data(row_of(), row_of(), row_of()),
            Key::E,
            on_list(),
        ),
        (
            "the card's, when the list has none",
            screen_data(None, row_of(), row_of()),
            Key::E,
            Element::Details,
        ),
        (
            "the frame's, when the list and card have none",
            screen_data(None, None, row_of()),
            Key::E,
            Element::Frame,
        ),
        (
            "the card's, when the list's tabs use another key",
            screen_data(Some(on_t(&["Overview", "Parts"])), row_of(), None),
            Key::E,
            Element::Details,
        ),
        (
            "the frame's, when the list's and card's tabs use another key",
            screen_data(
                Some(on_t(&["Overview", "Parts"])),
                Some(on_t(&["Overview", "Parts"])),
                row_of(),
            ),
            Key::E,
            Element::Frame,
        ),
        (
            "the list's own key",
            screen_data(Some(on_t(&["Overview", "Parts"])), row_of(), row_of()),
            Key::T,
            on_list(),
        ),
    ];
    for (case, data, key, on) in cases {
        let mut stack = open(data);

        let events = pressed(&mut stack, key);

        assert_eq!(events, [chosen(on, 1)], "{case}");
    }
    let mut nobody = open(screen_data(None, None, None));
    assert_eq!(pressed(&mut nobody, Key::E), [], "no tabs, no choice");
}

#[test]
fn left_and_right_walk_the_tabs_and_leave_past_the_ends() {
    let labels = ["Overview", "Parts", "Upgrades", "Gear"];
    let row_of = grey(current(tabs(&labels), 0), 2);
    let data = || screen_data(Some(row_of.clone()), None, None);
    let mut stack = open(data());
    let mut walk = vec![focused_tabs(&stack, &labels)];
    let mut log = Vec::new();

    for key in [Key::ArrowUp, Key::ArrowRight, Key::ArrowRight] {
        press(&mut stack, key);
        walk.push(focused_tabs(&stack, &labels));
    }
    press(&mut stack, Key::Enter);
    log.extend(quiet(stack.take_events()));
    for key in [Key::ArrowLeft, Key::ArrowLeft] {
        press(&mut stack, key);
        walk.push(focused_tabs(&stack, &labels));
    }
    stack.hover(at(&tab_text(&stack, "Gear")), SIZE);
    walk.push(focused_tabs(&stack, &labels));
    press(&mut stack, Key::ArrowRight);
    walk.push(focused_tabs(&stack, &labels));
    let mut left = open(data());
    press(&mut left, Key::ArrowUp);
    press(&mut left, Key::ArrowLeft);
    let past_the_start = focused_tabs(&left, &labels);

    let names = |at: &[&str]| at.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        walk,
        [
            names(&[]),
            names(&["Overview"]),
            names(&["Parts"]),
            names(&["Gear"]),
            names(&["Parts"]),
            names(&["Overview"]),
            names(&["Gear"]),
            names(&[]),
        ],
        "the focus starts on the current tab, passes greyed Upgrades, leaves past the end and \
         follows the pointer"
    );
    assert_eq!(past_the_start, names(&[]), "Left past the first tab leaves");
    assert_eq!(log, [chosen(on_list(), 3)], "Enter picks the focused tab");
}

#[test]
fn a_missing_current_marks_no_tab_and_next_picks_the_first() {
    let row_of = || grey(tabs(&["Locked", "Overview", "Parts"]), 0);
    let labels = ["Locked", "Overview", "Parts"];
    let mut by_next = open(screen_data(Some(row_of()), None, None));
    let mut by_previous = open(screen_data(Some(row_of()), None, None));
    let mut by_focus = open(screen_data(Some(row_of()), None, None));

    let drawn = colours(&by_next, &labels);
    let next = pressed(&mut by_next, Key::E);
    let previous = pressed(&mut by_previous, Key::Q);
    press(&mut by_focus, Key::ArrowUp);

    assert_eq!(Tabs::default().current, None, "a default row has none");
    assert_eq!(drawn, [GREYED, TAB, TAB], "no tab is current");
    assert_eq!(next, [chosen(on_list(), 1)], "the first selectable tab");
    assert_eq!(previous, [chosen(on_list(), 2)], "the last selectable tab");
    assert_eq!(
        focused_tabs(&by_focus, &labels),
        ["Overview"],
        "the tab focus starts on the first selectable tab"
    );
}

#[test]
fn a_current_past_the_end_marks_no_tab_and_never_panics() {
    let labels = ["Overview", "Parts", "Upgrades"];
    for past in [3, 4, 100, usize::MAX] {
        let row_of = || current(tabs(&labels), past);
        let mut by_next = open(screen_data(Some(row_of()), None, None));
        let mut by_previous = open(screen_data(Some(row_of()), None, None));
        let mut by_focus = open(screen_data(Some(row_of()), None, None));

        let drawn = colours(&by_next, &labels);
        let next = pressed(&mut by_next, Key::E);
        let previous = pressed(&mut by_previous, Key::Q);
        press(&mut by_focus, Key::ArrowUp);
        let focused = focused_tabs(&by_focus, &labels);
        for size in [SIZE, [100.0, 40.0], [0.0, 0.0]] {
            by_focus.headers(size, &ten);
        }

        assert_eq!(drawn, [TAB; 3], "{past}: no tab is current");
        assert_eq!(next, [chosen(on_list(), 0)], "{past}: the first");
        assert_eq!(previous, [chosen(on_list(), 2)], "{past}: the last");
        assert_eq!(
            focused,
            ["Overview"],
            "{past}: the focus starts on the first"
        );
    }
}

#[test]
fn a_prompt_beats_a_tab_key_and_a_tab_key_beats_the_bar() {
    let on_e = |label: &str, action: u32| KeyBarEntry {
        bindings: vec![Binding::key(Key::E)],
        ..KeyBarEntry::new(label, action)
    };
    let data = |prompts: Vec<Prompt<u32>>, bar: Vec<KeyBarEntry<u32>>| ItemLists {
        bar,
        prompts,
        ..screen_data(Some(overview_and_parts()), None, None)
    };
    let more = || Prompt {
        on: Element::Details,
        entry: on_e("More", MORE),
    };
    let mut live = open(data(vec![more()], Vec::new()));
    let mut not_live = open(data(vec![more()], Vec::new()));
    let mut with_bar = open(data(Vec::new(), vec![on_e("Sort", SORT)]));
    press(&mut not_live, Key::ArrowDown);
    press(&mut not_live, Key::ArrowDown);

    let by_prompt = pressed(&mut live, Key::E);
    let by_tab = pressed(&mut not_live, Key::E);
    let over_bar = pressed(&mut with_bar, Key::E);

    assert!(
        matches!(
            by_prompt[..],
            [MenuEvent::PromptChosen {
                action: MORE,
                on: Element::Details,
                ..
            }]
        ),
        "the live prompt wins the key: {by_prompt:?}"
    );
    assert_eq!(
        by_tab,
        [chosen(on_list(), 1)],
        "with the card showing nothing its prompt is not live, so the tab key runs"
    );
    assert_eq!(
        over_bar,
        [chosen(on_list(), 1)],
        "the tab wins over the bar"
    );
}

#[test]
fn a_tab_key_never_passes_to_the_game() {
    let second = |mut tabs: Tabs| {
        tabs.next.push(Binding::key(Key::X));
        tabs.previous.push(Binding::key(Key::Z));
        tabs
    };
    let passing = |data: ItemLists<u32>| {
        open(ItemLists {
            input: InputPassing::PassUnused,
            ..data
        })
    };
    let cases = [
        (
            "a list's header",
            passing(screen_data(Some(second(overview_and_parts())), None, None)),
        ),
        (
            "the card's header",
            passing(screen_data(None, Some(second(overview_and_parts())), None)),
        ),
        (
            "the frame's header",
            passing(screen_data(None, None, Some(second(overview_and_parts())))),
        ),
        (
            "a header whose tabs are all greyed",
            passing(screen_data(
                Some(second(grey(grey(overview_and_parts(), 0), 1))),
                None,
                None,
            )),
        ),
        (
            "a header with one tab",
            passing(screen_data(
                Some(second(current(tabs(&["Overview"]), 0))),
                None,
                None,
            )),
        ),
    ];
    for (case, mut stack) in cases {
        let before: Vec<bool> = [Key::Q, Key::E, Key::X, Key::Z, Key::W]
            .map(|key| stack.takes(Input::Key(key)))
            .to_vec();
        press(&mut stack, Key::ArrowUp);
        let after: Vec<bool> = [Key::Q, Key::E, Key::X, Key::Z, Key::W]
            .map(|key| stack.takes(Input::Key(key)))
            .to_vec();

        assert_eq!(
            before,
            [true, true, true, true, false],
            "{case}: every binding of previous and next is the screen's, an unbound key passes"
        );
        assert_eq!(after, before, "{case}: moving the focus changes nothing");
    }
}

/// Every text of the tab row of `labels`, with Q and E when the row has keys.
fn row_texts(stack: &MenuStack<u32>, labels: &[String], keys: bool) -> Vec<HeaderText> {
    let mut found: Vec<HeaderText> = labels.iter().map(|label| shown(stack, label)).collect();
    if keys {
        found.push(shown(stack, "Q"));
        found.push(shown(stack, "E"));
    }
    found.sort_by(|a, b| a.text.offset[0].total_cmp(&b.text.offset[0]));
    found
}

/// The width a text takes when drawn: cut at its widest width, or whole.
fn drawn(text: &HeaderText) -> f32 {
    let whole = ten(&text.text.text, text.text.size);
    if text.cut {
        text.widest.min(whole)
    } else {
        whole
    }
}

proptest! {
    #[test]
    fn tabs_that_do_not_fit_share_the_width_and_never_overlap(
        lengths in prop::collection::vec(1usize..=16, 1..=6),
        at in prop::option::of(0usize..10),
        keys in prop::bool::ANY,
    ) {
        let labels: Vec<String> = lengths
            .iter()
            .enumerate()
            .map(|(index, length)| format!("T{index}{}", "x".repeat(*length)))
            .collect();
        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut row_of = Tabs { current: at, ..tabs(&names) };
        if !keys {
            row_of.previous.clear();
            row_of.next.clear();
        }
        let stack = open(screen_data(Some(row_of), None, None));
        let line = tab_text(&stack, "Pack").clip.expect("the title is clipped to its line");
        let (left, right) = (line.min[0], line.max[0]);

        let texts = row_texts(&stack, &labels, keys);
        let tab_texts: Vec<&HeaderText> = texts
            .iter()
            .filter(|text| labels.contains(&text.text.text))
            .collect();

        let whole: f32 = tab_texts.iter().map(|text| ten(&text.text.text, 14.0)).sum();
        let ends = if keys { 20.0 } else { 0.0 };
        let gaps = TAB_GAP * (texts.len() as f32 - 1.0);
        let fits = whole + ends + gaps <= right - left;
        let cut: Vec<&&HeaderText> = tab_texts
            .iter()
            .filter(|text| text.widest < ten(&text.text.text, 14.0) - 0.01)
            .collect();
        for text in &texts {
            prop_assert!(text.text.offset[0] >= left - 0.01, "{text:?} starts before {left}");
            prop_assert!(
                text.text.offset[0] + drawn(text) <= right + 0.01,
                "{text:?} ends past {right}"
            );
        }
        for pair in texts.windows(2) {
            let gap = pair[1].text.offset[0] - (pair[0].text.offset[0] + drawn(&pair[0]));
            prop_assert!(
                gap >= TAB_GAP - 0.01,
                "{:?} and {:?} are {gap} apart",
                pair[0].text.text,
                pair[1].text.text
            );
        }
        prop_assert!(
            cut.windows(2).all(|pair| (pair[0].widest - pair[1].widest).abs() < 0.01),
            "the cut labels share one width: {cut:?}"
        );
        prop_assert!(
            cut.is_empty() == fits,
            "labels are cut exactly when they do not fit (fits: {fits}): {tab_texts:?}"
        );
        for text in &cut {
            prop_assert!(text.cut, "a label cut short says so: {text:?}");
        }
    }
}

#[test]
fn a_header_with_tabs_lays_them_out_under_its_title_and_pushes_the_body_down() {
    let row_of = grey(current(tabs(&["Overview", "Parts", "Upgrades"]), 0), 2);
    let with = open(screen_data(Some(row_of), None, None));
    let plain = open(screen_data(None, None, None));

    let title = tab_text(&with, "Pack");
    let overview = shown(&with, "Overview");
    let parts = shown(&with, "Parts");
    let upgrades = shown(&with, "Upgrades");
    let (q, e) = (tab_text(&with, "Q"), tab_text(&with, "E"));
    let body = |stack: &MenuStack<u32>| y_of(find(&stack.texts(SIZE), "Rifle"));

    for text in [&overview, &parts, &upgrades] {
        assert_eq!(text.text.size, 14.0, "{text:?}");
        assert_eq!(text.text.anchor, Anchor::Left, "{text:?}");
        assert!(
            !text.cut || text.widest >= drawn(text),
            "these fit: {text:?}"
        );
        assert!(
            (y_of(&text.text) - (y_of(&title) + TAB_LINE)).abs() < EPSILON,
            "a 28-point line under the title: {text:?}"
        );
    }
    assert_eq!(
        [overview.text.color, parts.text.color, upgrades.text.color],
        [CURRENT, TAB, GREYED]
    );
    assert_eq!(TAB, PaintRole::Tab.default_color());
    let step = |from: &HeaderText| from.text.offset[0] + ten(&from.text.text, 14.0) + TAB_GAP;
    assert!(
        (parts.text.offset[0] - step(&overview)).abs() < EPSILON,
        "18 apart"
    );
    assert!(
        (upgrades.text.offset[0] - step(&parts)).abs() < EPSILON,
        "18 apart"
    );
    assert_eq!(q.offset[0], title.offset[0], "Q at the left end of the row");
    assert!(
        q.offset[0] + 10.0 <= overview.text.offset[0] && e.offset[0] >= step(&upgrades) - TAB_GAP,
        "Q before the tabs and E after them"
    );
    assert!(
        (y_of(&q) - y_of(&e)).abs() < EPSILON && (y_of(&q) - y_of(&overview.text)).abs() < EPSILON
    );
    assert!(
        (body(&with) - (body(&plain) + TAB_LINE)).abs() < EPSILON,
        "the body starts one line lower: {} against {}",
        body(&with),
        body(&plain)
    );
    assert!(
        (y_of(&title) - y_of(&tab_text(&plain, "Pack"))).abs() < EPSILON,
        "the title stays where it was"
    );
}

#[test]
fn tabs_that_do_not_fit_are_cut_to_equal_shares() {
    let labels = [
        "Overview of the pack",
        "Parts and repair",
        "Upgrades available",
    ];
    let stack = open(screen_data(Some(current(tabs(&labels), 0)), None, None));

    let texts: Vec<HeaderText> = labels.iter().map(|label| shown(&stack, label)).collect();

    for text in &texts {
        assert!(text.cut, "{text:?}");
        assert!(
            text.widest > 0.0 && text.widest < ten(&text.text.text, 14.0),
            "{text:?}"
        );
    }
    assert!(
        texts
            .windows(2)
            .all(|pair| (pair[0].widest - pair[1].widest).abs() < 0.01),
        "each gets an equal share: {texts:?}"
    );
}

#[test]
fn the_tab_focus_starts_on_the_current_tab_each_time_the_header_is_entered() {
    let labels = ["Overview", "Parts", "Upgrades"];
    let mut stack = open(screen_data(Some(current(tabs(&labels), 0)), None, None));

    press(&mut stack, Key::ArrowUp);
    press(&mut stack, Key::ArrowRight);
    press(&mut stack, Key::ArrowRight);
    let moved = focused_tabs(&stack, &labels);
    press(&mut stack, Key::ArrowDown);
    let on_rows = focused_tabs(&stack, &labels);
    press(&mut stack, Key::ArrowUp);
    let again = focused_tabs(&stack, &labels);

    assert_eq!(moved, ["Upgrades"]);
    assert_eq!(on_rows, Vec::<String>::new());
    assert_eq!(again, ["Overview"], "back on the current tab");
}

#[test]
fn a_click_and_enter_after_the_game_shortened_the_row_report_nothing() {
    let labels = ["Overview", "Parts", "Upgrades"];
    let shorter = [
        ("one tab", Some(current(tabs(&["Overview"]), 0))),
        ("no tabs", None),
        ("an empty row", Some(Tabs::default())),
    ];
    for (case, replacement) in shorter {
        let mut stack = open(screen_data(Some(current(tabs(&labels), 0)), None, None));
        let upgrades = at(&tab_text(&stack, "Upgrades"));
        press(&mut stack, Key::ArrowUp);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::ArrowRight);
        stack.take_events();

        stack.set_lists(screen_data(replacement, None, None));
        click(&mut stack, upgrades);
        let clicked = quiet(stack.take_events());
        press(&mut stack, Key::Enter);
        let entered = quiet(stack.take_events());

        assert_eq!(clicked, [], "{case}: click");
        assert_eq!(entered, [], "{case}: Enter");
    }
}

#[test]
fn a_greyed_current_tab_draws_greyed_and_the_keys_step_from_it() {
    let labels = ["First", "Current", "Last"];
    let row_of = || grey(current(tabs(&labels), 1), 1);
    let mut by_next = open(screen_data(Some(row_of()), None, None));
    let mut by_previous = open(screen_data(Some(row_of()), None, None));

    let drawn = colours(&by_next, &labels);
    let next = pressed(&mut by_next, Key::E);
    let previous = pressed(&mut by_previous, Key::Q);

    assert_eq!(drawn, [TAB, GREYED, TAB]);
    assert_eq!(next, [chosen(on_list(), 2)]);
    assert_eq!(previous, [chosen(on_list(), 0)]);
}

#[test]
fn a_header_with_nothing_to_pick_takes_no_focus_but_its_keys_stay_the_screens() {
    let cases = [
        (
            "all greyed",
            grey(grey(current(tabs(&["Overview", "Parts"]), 0), 0), 1),
        ),
        (
            "only the current one selectable",
            grey(current(tabs(&["Overview", "Parts"]), 0), 1),
        ),
    ];
    for (case, row_of) in cases {
        let mut stack = open(ItemLists {
            input: InputPassing::PassUnused,
            ..screen_data(Some(row_of), None, None)
        });

        press(&mut stack, Key::ArrowUp);
        let focused = focused_tabs(&stack, &["Overview", "Parts"]);
        let next = pressed(&mut stack, Key::E);
        let previous = pressed(&mut stack, Key::Q);

        assert_eq!(focused, Vec::<String>::new(), "{case}: no tab focus");
        assert_eq!(next, [], "{case}: next");
        assert_eq!(previous, [], "{case}: previous");
        assert!(stack.takes(Input::Key(Key::E)), "{case}: E is the screen's");
        assert!(stack.takes(Input::Key(Key::Q)), "{case}: Q is the screen's");
    }
}

type Measure<'a> = &'a dyn Fn(&str, f32) -> f32;

#[test]
fn a_row_wider_than_its_line_stays_finite_and_its_texts_never_overlap() {
    let measures: [(&str, Measure<'_>); 3] = [
        ("400 a text", &|_, _| 400.0),
        ("0 a text", &|_, _| 0.0),
        ("1e6 a text", &|_, _| 1.0e6),
    ];
    let names = ["Q", "Overview", "Parts", "Upgrades", "E"];
    for (case, measure) in measures {
        let stack = open(screen_data(
            Some(current(tabs(&["Overview", "Parts", "Upgrades"]), 1)),
            None,
            None,
        ));
        let mut texts: Vec<HeaderText> = stack
            .headers(SIZE, measure)
            .into_iter()
            .flat_map(|paint| paint.texts)
            .filter(|text| names.contains(&text.text.text.as_str()))
            .collect();
        texts.sort_by(|a, b| a.text.offset[0].total_cmp(&b.text.offset[0]));

        assert_eq!(texts.len(), 5, "{case}: every label is drawn");
        for text in &texts {
            let clip = text.text.clip.expect("clipped to its box");
            let numbers = [
                text.text.offset[0],
                text.text.offset[1],
                text.widest,
                clip.min[0],
                clip.min[1],
                clip.max[0],
                clip.max[1],
            ];
            assert!(numbers.iter().all(|n| n.is_finite()), "{case}: {text:?}");
            assert!(text.widest >= 0.0, "{case}: {text:?}");
            assert!(clip.max[0] >= clip.min[0], "{case}: {text:?}");
        }
        for pair in texts.windows(2) {
            let clip = pair[0].text.clip.expect("clipped to its box");
            assert!(
                clip.max[0] <= pair[1].text.offset[0] + 0.01,
                "{case}: {:?} overlaps {:?}",
                pair[0].text.text,
                pair[1].text.text
            );
        }
    }
    let stack = open(screen_data(Some(overview_and_parts()), None, None));
    for size in [[0.0, 0.0], [10.0, 10.0]] {
        stack.headers(size, &ten);
    }
}

#[test]
fn a_chord_binding_picks_only_with_its_modifier_held_and_the_modifier_is_the_screens() {
    let chord = |key, modifiers| Binding::key(key).with(modifiers);
    let row_of = Tabs {
        previous: vec![chord(Key::Q, moho_input::bindings::Modifiers::SHIFT)],
        next: vec![chord(Key::E, moho_input::bindings::Modifiers::CTRL)],
        ..overview_and_parts()
    };
    let mut stack = open(ItemLists {
        input: InputPassing::PassUnused,
        ..screen_data(Some(row_of), None, None)
    });

    let alone = pressed(&mut stack, Key::E);
    press(&mut stack, Key::Ctrl);
    let held = pressed(&mut stack, Key::E);
    let other_modifier = pressed(&mut stack, Key::Q);

    assert_eq!(alone, [], "the plain key does not pick");
    assert_eq!(held, [chosen(on_list(), 1)], "the chord picks");
    assert_eq!(other_modifier, [], "Q needs Shift, not Ctrl");
    assert!(stack.takes(Input::Key(Key::Ctrl)), "Ctrl is the screen's");
    assert!(stack.takes(Input::Key(Key::Shift)), "Shift is the screen's");
    assert!(stack.takes(Input::Key(Key::E)));
    assert!(!stack.takes(Input::Key(Key::Alt)), "Alt is the game's");
}

#[test]
fn a_tab_key_turns_the_card_not_the_covered_focused_lists_row() {
    let mut stack = open(screen_data(
        Some(overview_and_parts()),
        Some(overview_and_parts()),
        None,
    ));
    stack.pin_tooltip(pin_on_rifle());
    stack.take_events();

    let events = pressed(&mut stack, Key::E);

    assert_eq!(events, [chosen(Element::Details, 1)]);
}

#[test]
fn clicking_a_tab_of_the_card_or_the_frame_picks_it_and_the_current_one_reports_nothing() {
    let card = || current(tabs(&["CardA", "CardB"]), 0);
    let frame = || current(tabs(&["FrameA", "FrameB"]), 0);
    let cases = [
        ("card, other", "CardB", Some(chosen(Element::Details, 1))),
        ("card, current", "CardA", None),
        ("frame, other", "FrameB", Some(chosen(Element::Frame, 1))),
        ("frame, current", "FrameA", None),
    ];
    for (case, label, expected) in cases {
        let mut stack = open(screen_data(None, Some(card()), Some(frame())));
        let point = at(&tab_text(&stack, label));

        click(&mut stack, point);
        let events = quiet(stack.take_events());

        assert_eq!(events, expected.into_iter().collect::<Vec<_>>(), "{case}");
    }
}

#[test]
fn an_open_action_list_takes_the_tab_keys_and_clicks_away() {
    let data = || {
        let mut data = screen_data(Some(overview_and_parts()), None, None);
        data.lists[0].rows[0] = super::fixtures::acting(
            row("Rifle", None, Some("Semi-auto."), 1),
            vec![super::fixtures::unload()],
        );
        data
    };
    let mut by_key = open(data());
    let mut by_click = open(data());
    let parts = at(&tab_text(&by_click, "Parts"));
    press(&mut by_key, Key::Space);
    press(&mut by_click, Key::Space);
    by_key.take_events();
    by_click.take_events();

    let keyed = pressed(&mut by_key, Key::E);
    click(&mut by_click, parts);
    let clicked = quiet(by_click.take_events());

    assert_eq!(keyed, [], "the key");
    assert_eq!(clicked, [], "the click");
}

#[test]
fn the_short_card_at_the_foot_has_no_tab_texts_among_the_headers() {
    let mut stack = card_screen(overview_and_parts());
    stack.pin_tooltip(pin_on_rifle());
    press(&mut stack, Key::ArrowRight);
    stack.take_events();

    let title = tab_text(&stack, "Details");
    let mut cards: Vec<_> = stack
        .tooltips(SIZE, &ten)
        .into_iter()
        .filter(|paint| (paint.panel.min[0] - title.offset[0]).abs() < EPSILON)
        .collect();
    cards.sort_by(|a, b| a.panel.min[1].total_cmp(&b.panel.min[1]));
    let short = cards.last().expect("the short card").panel;
    let drawn = header_texts(&stack);

    assert_eq!(cards.len(), 2, "the expanded card and the short one");
    for label in ["Overview", "Parts", "Q", "E"] {
        let found: Vec<_> = drawn
            .iter()
            .filter(|text| text.text.text == label)
            .collect();
        assert_eq!(found.len(), 1, "{label} is drawn once");
        let y = y_of(&found[0].text);
        assert!(
            y < short.min[1] || y > short.max[1],
            "{label} at {y} lies in the short card {short:?}"
        );
    }
}
