//! The prompts a Details card or a list's header offers: when each is live, drawn, chosen by key
//! or click, and what the focus does on a header.
//!
//! A header's prompt is read from `headers()`, the card's from the card's `tooltips()` paint,
//! where it takes the foot line.

use moho_input::bindings::{Binding, Input, Modifiers};
use moho_input::key::Key;

use super::fixtures::marker_box;
use super::fixtures::{
    FOCUS, SIZE, acting, cell_of, cleared, focused_cells, gcell, grid_list, list, lists_of,
    on_grid, press, quiet, row, unload, y_of,
};
use super::header::HeaderPaint;
use super::{
    Column, ColumnPart, Element, Frame, Header, HeaderValue, InputPassing, ItemList, ItemLists,
    ListId, ListRow, Pin, Prompt, Rect, RowRef,
};
use crate::key_bar::KeyBarEntry;
use crate::menu::{MenuEvent, MenuStack};
use crate::paint_role::PaintRole;
use crate::text::{Anchor, ScreenText};
use crate::tooltip::{Fraction, StatBar, TooltipPaint};

/// What choosing "More" tells the game.
const MORE: u32 = 900;
/// What the key bar entry on the same key tells the game.
const SORT: u32 = 901;
/// "More" bound to Alt, as the entry text shows it.
const PROMPT: &str = "More [Alt]";
/// The height of the line the card keeps at its foot for its prompts.
const FOOT: f32 = 28.0;

/// 10 points a character at any size.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn entry_colour() -> [u8; 4] {
    PaintRole::KeyBarEntry.default_color()
}

fn greyed_colour() -> [u8; 4] {
    PaintRole::KeyBarEntryGreyed.default_color()
}

fn on_list(id: u32) -> Element {
    Element::List(ListId(id))
}

/// "More" on Alt, on `on`.
fn prompt(on: Element) -> Prompt<u32> {
    Prompt {
        on,
        entry: KeyBarEntry {
            bindings: vec![Binding::key(Key::Alt)],
            ..KeyBarEntry::new("More", MORE)
        },
    }
}

fn hidden(mut prompt: Prompt<u32>) -> Prompt<u32> {
    prompt.entry.hidden = true;
    prompt
}

fn greyed(mut prompt: Prompt<u32>) -> Prompt<u32> {
    prompt.entry.greyed = true;
    prompt
}

fn on_key(on: Element, key: Key) -> Prompt<u32> {
    Prompt {
        on,
        entry: KeyBarEntry {
            bindings: vec![Binding::key(key)],
            ..KeyBarEntry::new("Other", MORE)
        },
    }
}

fn column(parts: Vec<ColumnPart>) -> Column {
    Column { parts }
}

fn part(id: u32) -> ColumnPart {
    ColumnPart::List(ListId(id))
}

fn details() -> ColumnPart {
    ColumnPart::Details(Header::from("Details"))
}

fn framed(
    lists: Vec<ItemList<u32>>,
    columns: Vec<Column>,
    prompts: Vec<Prompt<u32>>,
) -> ItemLists<u32> {
    ItemLists {
        frame: Some(Frame {
            columns,
            ..Frame::default()
        }),
        prompts,
        ..lists_of(lists)
    }
}

fn open(data: ItemLists<u32>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(data);
    stack
}

fn weapon(label: &str, item: u32, tip: Option<&str>) -> ListRow<u32> {
    acting(row(label, None, tip, item), vec![unload()])
}

/// "Pack" (list 1: Rifle 1 and SMG 2 with tooltips, Note 3 with none) over the Details card. The
/// focus starts on Rifle.
fn pack_data(prompts: Vec<Prompt<u32>>) -> ItemLists<u32> {
    framed(
        vec![list(
            1,
            "Pack",
            vec![
                weapon("Rifle", 1, Some("Semi-auto.")),
                weapon("SMG", 2, Some("Rapid fire.")),
                weapon("Note", 3, None),
            ],
        )],
        vec![column(vec![part(1), details()])],
        prompts,
    )
}

fn pack(prompts: Vec<Prompt<u32>>) -> MenuStack<u32> {
    open(pack_data(prompts))
}

/// "Inventory" (list 1, a grid with `header`: Rifle 1 at the top left and Medkit 2 beside it)
/// over the Details card. The focus starts on Rifle.
fn inventory_data(header: Header, prompts: Vec<Prompt<u32>>) -> ItemLists<u32> {
    let grid = ItemList {
        header,
        ..grid_list(
            1,
            "",
            4,
            vec![
                ListRow {
                    tooltip: Some("Semi-auto.".into()),
                    actions: vec![unload()],
                    ..on_grid("Rifle", 1, gcell(0, 0, 1, 1))
                },
                ListRow {
                    tooltip: Some("Heals.".into()),
                    ..on_grid("Medkit", 2, gcell(1, 0, 1, 1))
                },
            ],
        )
    };
    framed(vec![grid], vec![column(vec![part(1), details()])], prompts)
}

fn inventory(prompts: Vec<Prompt<u32>>) -> MenuStack<u32> {
    open(inventory_data(Header::from("Inventory"), prompts))
}

/// "Pack" as a rows list of A, B and C over the Details card; with a header prompt the ring is
/// the header, A, B, C.
fn ring(prompts: Vec<Prompt<u32>>) -> MenuStack<u32> {
    open(framed(
        vec![list(
            1,
            "Pack",
            vec![
                row("A", None, None, 1),
                row("B", None, None, 2),
                row("C", None, None, 3),
            ],
        )],
        vec![column(vec![part(1), details()])],
        prompts,
    ))
}

fn chosen_on(on: Element, focused: Option<(u32, u32)>) -> MenuEvent<u32> {
    MenuEvent::PromptChosen {
        action: MORE,
        on,
        focused: focused.map(|(item, list)| RowRef {
            item,
            list: ListId(list),
        }),
    }
}

fn pin_on(item: u32, list: u32) -> Pin<u32> {
    Pin {
        at: RowRef {
            item,
            list: ListId(list),
        },
        caption: Some("Rifle".to_owned()),
        tooltip: "Long note.".into(),
    }
}

fn tips(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
    stack.tooltips(SIZE, &ten)
}

fn only_card(stack: &MenuStack<u32>) -> TooltipPaint {
    let mut paints = tips(stack);
    assert_eq!(paints.len(), 1, "only the card: {paints:?}");
    paints.remove(0)
}

/// Every card paint that carries the prompt, with the prompt's text.
fn card_prompts(stack: &MenuStack<u32>) -> Vec<(TooltipPaint, ScreenText)> {
    tips(stack)
        .into_iter()
        .filter_map(|paint| {
            let shown = paint.texts.iter().find(|text| text.text == PROMPT)?.clone();
            Some((paint, shown))
        })
        .collect()
}

fn card_prompt(stack: &MenuStack<u32>) -> (TooltipPaint, ScreenText) {
    let mut found = card_prompts(stack);
    assert_eq!(found.len(), 1, "the prompt is on one card: {found:?}");
    found.remove(0)
}

fn centre_of_text(text: &ScreenText) -> [f32; 2] {
    [text.offset[0] + 5.0, y_of(text)]
}

fn on_the_foot_line(card: &TooltipPaint, shown: &ScreenText) -> bool {
    let y = y_of(shown);
    y > card.panel.max[1] - FOOT && y < card.panel.max[1]
}

fn header_of(stack: &MenuStack<u32>, title: &str) -> HeaderPaint {
    stack
        .headers(SIZE, &ten)
        .into_iter()
        .find(|paint| paint.texts.iter().any(|shown| shown.text.text == title))
        .unwrap_or_else(|| panic!("no header titled {title:?}"))
}

fn text_in(paint: &HeaderPaint, text: &str) -> Option<ScreenText> {
    paint
        .texts
        .iter()
        .find(|shown| shown.text.text == text)
        .map(|shown| shown.text.clone())
}

fn header_prompt(stack: &MenuStack<u32>, title: &str) -> Option<ScreenText> {
    text_in(&header_of(stack, title), PROMPT)
}

fn header_has_focus(stack: &MenuStack<u32>, title: &str) -> bool {
    text_in(&header_of(stack, title), title).is_some_and(|shown| shown.color == FOCUS)
}

/// What a header lays out, without its colours.
fn layout_of(stack: &MenuStack<u32>) -> Vec<(String, Anchor, [f32; 2], f32)> {
    stack
        .headers(SIZE, &ten)
        .iter()
        .flat_map(|paint| &paint.texts)
        .map(|shown| {
            let text = &shown.text;
            (text.text.clone(), text.anchor, text.offset, text.size)
        })
        .collect()
}

/// The labels drawn in the focus colour that are not a header's title.
fn focused_rows(stack: &MenuStack<u32>) -> Vec<String> {
    let titles: Vec<String> = stack
        .headers(SIZE, &ten)
        .iter()
        .flat_map(|paint| paint.texts.iter().map(|shown| shown.text.text.clone()))
        .collect();
    stack
        .texts(SIZE)
        .into_iter()
        .filter(|text| text.color == FOCUS && !titles.contains(&text.text))
        .map(|text| text.text)
        .collect()
}

/// Where the focus is: the title of the header that has it, else the focused rows.
fn at(stack: &MenuStack<u32>, titles: &[&str]) -> String {
    for title in titles {
        if header_has_focus(stack, title) {
            return format!("{title} header");
        }
    }
    focused_rows(stack).join(",")
}

fn centre(rect: Rect) -> [f32; 2] {
    [
        (rect.min[0] + rect.max[0]) / 2.0,
        (rect.min[1] + rect.max[1]) / 2.0,
    ]
}

fn click(stack: &mut MenuStack<u32>, point: [f32; 2]) {
    stack.click(point, SIZE, false);
    stack.left_release(point, SIZE);
}

fn chose_a_prompt(events: &[MenuEvent<u32>]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, MenuEvent::PromptChosen { .. }))
}

#[test]
fn the_card_shows_its_prompt_with_its_key_at_its_foot() {
    let stack = pack(vec![prompt(Element::Details)]);
    let control = pack(Vec::new());

    let (card, shown) = card_prompt(&stack);
    let without = only_card(&control);

    assert_eq!(focused_rows(&stack), ["Rifle"]);
    assert_eq!(
        (shown.anchor, shown.size, shown.color),
        (Anchor::Left, 14.0, entry_colour()),
        "14-point key bar entry text, left-aligned"
    );
    assert_eq!(shown.offset[0], card.panel.min[0], "at the card's left");
    assert!(
        on_the_foot_line(&card, &shown),
        "on the 28-point line at the foot: {shown:?} in {:?}",
        card.panel
    );
    assert_eq!(card.panel, without.panel, "the card keeps its size");
    let tip = card
        .texts
        .iter()
        .find(|text| text.text == "Semi-auto.")
        .expect("the tooltip still shows");
    assert!(
        y_of(tip) < card.panel.max[1] - FOOT,
        "the text gives up the foot line: {tip:?}"
    );
}

#[test]
fn the_key_and_a_click_both_report_the_card_and_the_focused_row() {
    let expected = vec![chosen_on(Element::Details, Some((1, 1)))];
    let mut by_key = pack(vec![prompt(Element::Details)]);
    let mut by_click = pack(vec![prompt(Element::Details)]);
    let (_, shown) = card_prompt(&by_click);

    press(&mut by_key, Key::Alt);
    let keyed = by_key.take_events();
    click(&mut by_click, centre_of_text(&shown));
    let clicked = by_click.take_events();

    assert_eq!(keyed, expected, "Alt");
    assert_eq!(clicked, expected, "a click on the prompt");
    assert_eq!(focused_rows(&by_key), ["Rifle"]);
    assert_eq!(
        focused_rows(&by_click),
        ["Rifle"],
        "the click moved nothing"
    );
}

#[test]
fn up_from_the_top_row_focuses_the_header_whose_prompt_wins_the_shared_key() {
    let mut stack = inventory(vec![prompt(on_list(1)), prompt(Element::Details)]);
    let on_rows = focused_cells(&stack);

    press(&mut stack, Key::ArrowUp);
    let events = stack.take_events();
    let shown = header_prompt(&stack, "Inventory").expect("the header shows its prompt");
    let on_header = (
        header_has_focus(&stack, "Inventory"),
        focused_cells(&stack),
        card_prompts(&stack).len(),
    );
    press(&mut stack, Key::Alt);
    let header_choice = stack.take_events();
    press(&mut stack, Key::ArrowDown);
    stack.take_events();
    let back_on_rows = (
        header_has_focus(&stack, "Inventory"),
        focused_cells(&stack),
        card_prompts(&stack).len(),
    );
    press(&mut stack, Key::Alt);
    let card_choice = stack.take_events();

    assert_eq!(on_rows, ["Rifle"]);
    assert_eq!(events, []);
    assert_eq!(
        (shown.anchor, shown.size, shown.color),
        (Anchor::Right, 14.0, entry_colour()),
        "14-point text, right-aligned in the header"
    );
    assert_eq!(
        on_header,
        (true, vec![], 0),
        "the header has the focus and the card shows no prompt"
    );
    assert_eq!(
        header_choice,
        [chosen_on(on_list(1), None)],
        "the list wins"
    );
    assert_eq!(back_on_rows, (false, vec!["Rifle".to_owned()], 1));
    assert_eq!(
        card_choice,
        [chosen_on(Element::Details, Some((1, 1)))],
        "with the focus on a row the card's prompt is the one"
    );
}

#[test]
fn a_header_with_nothing_to_choose_takes_no_focus() {
    let cases = [
        ("no prompt", Vec::new()),
        ("a greyed prompt", vec![greyed(prompt(on_list(1)))]),
        ("a prompt on the card only", vec![prompt(Element::Details)]),
    ];

    for (case, prompts) in cases {
        let mut stack = inventory(prompts);

        press(&mut stack, Key::ArrowUp);
        let events = quiet(stack.take_events());

        assert_eq!(focused_cells(&stack), ["Rifle"], "{case}");
        assert!(!header_has_focus(&stack, "Inventory"), "{case}");
        assert_eq!(events, [], "{case}");
    }
    let mut greyed_header = inventory(vec![greyed(prompt(on_list(1)))]);
    let mut control = inventory(vec![prompt(on_list(1))]);
    press(&mut greyed_header, Key::ArrowUp);
    greyed_header.take_events();
    press(&mut greyed_header, Key::Alt);
    press(&mut control, Key::ArrowUp);
    assert_eq!(
        greyed_header.take_events(),
        [],
        "a greyed prompt is not chosen by its key"
    );
    assert!(
        header_has_focus(&control, "Inventory"),
        "the same header with a prompt to choose takes the focus"
    );
}

#[test]
fn a_hidden_prompt_takes_no_room_and_its_key_still_chooses_it() {
    let mut card = pack(vec![hidden(prompt(Element::Details))]);
    let card_control = pack(Vec::new());
    let mut head = open(inventory_data(
        Header {
            title: "Inventory".to_owned(),
            value: Some(HeaderValue::Text("18 kg".to_owned())),
            ..Header::default()
        },
        vec![hidden(prompt(on_list(1)))],
    ));
    let before = (layout_of(&head), header_of(&head, "Inventory").bars);

    let drawn = (tips(&card), card.headers(SIZE, &ten));
    let foot = only_card(&card).panel;
    click(&mut card, [foot.min[0] + 5.0, foot.max[1] - FOOT / 2.0]);
    let clicked = card.take_events();
    press(&mut card, Key::Alt);
    let card_choice = card.take_events();
    press(&mut head, Key::ArrowUp);
    let after = (layout_of(&head), header_of(&head, "Inventory").bars);
    let on_header = (
        header_has_focus(&head, "Inventory"),
        header_prompt(&head, "Inventory"),
    );
    press(&mut head, Key::Alt);
    let header_choice = head.take_events();

    assert_eq!(
        drawn,
        (tips(&card_control), card_control.headers(SIZE, &ten)),
        "the card is as tall and as full as with no prompt"
    );
    assert!(card_prompts(&card).is_empty(), "nothing is drawn");
    assert!(!chose_a_prompt(&clicked), "and nothing is clicked");
    assert_eq!(card_choice, [chosen_on(Element::Details, Some((1, 1)))]);
    assert_eq!(
        on_header,
        (true, None),
        "a hidden prompt still takes the focus"
    );
    assert_eq!(after, before, "the header keeps its value and bar");
    assert_eq!(header_choice, [chosen_on(on_list(1), None)]);
}

#[test]
fn pointing_at_a_header_focuses_it_and_at_the_card_gives_the_focus_back() {
    let mut stack = inventory(vec![prompt(on_list(1)), prompt(Element::Details)]);
    let title = {
        let shown = text_in(&header_of(&stack, "Inventory"), "Inventory").expect("the title");
        centre_of_text(&shown)
    };
    let card_header = {
        let shown = text_in(&header_of(&stack, "Details"), "Details").expect("the card's title");
        centre_of_text(&shown)
    };

    stack.hover(title, SIZE);
    let on_header = (
        header_has_focus(&stack, "Inventory"),
        header_prompt(&stack, "Inventory").is_some(),
        focused_cells(&stack),
    );
    stack.hover(card_header, SIZE);
    let on_card = (
        header_has_focus(&stack, "Inventory"),
        focused_cells(&stack),
        card_prompts(&stack).len(),
    );
    stack.hover(title, SIZE);
    let medkit = centre(cell_of(&stack, "Medkit").rect);
    stack.hover(medkit, SIZE);
    let on_row = (header_has_focus(&stack, "Inventory"), focused_cells(&stack));

    assert_eq!(on_header, (true, true, vec![]));
    assert_eq!(
        on_card,
        (false, vec!["Rifle".to_owned()], 1),
        "the rows have the focus and the card shows its prompt"
    );
    assert_eq!(on_row, (false, vec!["Medkit".to_owned()]));
}

#[test]
fn with_a_card_expanded_the_prompt_sits_on_the_focused_rows_short_card() {
    let mut stack = pack(vec![prompt(Element::Details)]);
    press(&mut stack, Key::ArrowDown);
    stack.pin_tooltip(pin_on(1, 1));
    stack.take_events();

    let paints = tips(&stack);
    let (short, shown) = card_prompt(&stack);
    let pin = paints
        .iter()
        .find(|paint| paint.texts.iter().any(|text| text.text == "Long note."))
        .expect("the pin's card");
    press(&mut stack, Key::Alt);
    let keyed = stack.take_events();
    click(&mut stack, centre_of_text(&shown));
    let clicked = stack.take_events();

    assert!(
        short.texts.iter().any(|text| text.text == "Rapid fire."),
        "the prompt is on SMG's card: {short:?}"
    );
    assert!(on_the_foot_line(&short, &shown));
    assert!(
        pin.texts.iter().all(|text| text.text != PROMPT),
        "not on the expanded card: {pin:?}"
    );
    let expected = [chosen_on(Element::Details, Some((2, 1)))];
    assert_eq!(keyed, expected, "SMG is the focused row");
    assert_eq!(clicked, expected);
}

#[test]
fn the_expanded_card_has_the_prompt_when_no_short_card_shows() {
    for (downs, item, case) in [
        (0, 1, "on the pinned row"),
        (2, 3, "on a row with no tooltip"),
    ] {
        let mut stack = pack(vec![prompt(Element::Details)]);
        for _ in 0..downs {
            press(&mut stack, Key::ArrowDown);
        }
        stack.pin_tooltip(pin_on(1, 1));
        stack.take_events();

        let paints = tips(&stack);
        let (card, shown) = card_prompt(&stack);
        press(&mut stack, Key::Alt);
        let events = stack.take_events();

        assert_eq!(paints.len(), 1, "{case}: no short card: {paints:?}");
        assert!(
            card.texts.iter().any(|text| text.text == "Long note."),
            "{case}: the expanded card has it: {card:?}"
        );
        assert!(on_the_foot_line(&card, &shown), "{case}");
        assert_eq!(
            events,
            [chosen_on(Element::Details, Some((item, 1)))],
            "{case}"
        );
    }
}

#[test]
fn the_header_is_one_stop_in_a_rows_lists_ring_and_between_stacked_lists() {
    let mut alone = ring(vec![prompt(on_list(1))]);
    let mut stacked = open(framed(
        vec![
            list(
                1,
                "Rifles",
                vec![row("A", None, None, 1), row("B", None, None, 2)],
            ),
            list(
                2,
                "Pistols",
                vec![row("C", None, None, 3), row("D", None, None, 4)],
            ),
        ],
        vec![column(vec![part(1), part(2)])],
        vec![prompt(on_list(2))],
    ));
    let mut in_the_ring = Vec::new();
    let mut in_the_column = Vec::new();

    for key in [Key::ArrowUp, Key::ArrowUp, Key::ArrowDown, Key::ArrowDown] {
        press(&mut alone, key);
        in_the_ring.push(at(&alone, &["Pack"]));
    }
    for key in [
        Key::ArrowDown,
        Key::ArrowDown,
        Key::ArrowDown,
        Key::ArrowUp,
        Key::ArrowUp,
    ] {
        press(&mut stacked, key);
        in_the_column.push(at(&stacked, &["Rifles", "Pistols"]));
    }

    assert_eq!(
        in_the_ring,
        ["Pack header", "C", "Pack header", "A"],
        "Up from A, Up wraps, Down from C, Down"
    );
    assert_eq!(
        in_the_column,
        ["B", "Pistols header", "C", "Pistols header", "B"],
        "one stop between the lists, and none above the list with no prompt"
    );
}

#[test]
fn a_focused_header_reports_no_focused_row_and_clears_the_selection() {
    let mut stack = inventory(vec![prompt(on_list(1))]);
    let rifle = centre(cell_of(&stack, "Rifle").rect);
    click(&mut stack, rifle);
    stack.take_events();
    let selected = stack.selection_paint(SIZE);

    press(&mut stack, Key::ArrowUp);
    let events = stack.take_events();
    let card = tips(&stack);
    press(&mut stack, Key::Enter);
    stack.open_focused_actions();
    let opened = tips(&stack)
        .iter()
        .any(|paint| paint.role == PaintRole::ActionPanel);
    let held = stack.lists_holding();
    let after_keys = stack.take_events();
    press(&mut stack, Key::Alt);
    let choice = stack.take_events();

    assert!(selected.is_some(), "the click selected Rifle");
    assert_eq!(events, [cleared()], "the arrow clears the selection");
    assert_eq!(stack.selection_paint(SIZE), None);
    assert_eq!(focused_cells(&stack), Vec::<String>::new());
    assert!(
        card.iter()
            .flat_map(|paint| &paint.texts)
            .all(|text| text.text != "Semi-auto."),
        "the short card is empty: {card:?}"
    );
    assert!(!held && !opened, "Enter and opening the actions do nothing");
    assert_eq!(after_keys, []);
    assert_eq!(choice, [chosen_on(on_list(1), None)], "no row is focused");
}

#[test]
fn a_held_item_passes_headers_by() {
    let mut rows = ring(vec![prompt(on_list(1))]);
    let mut grid = inventory(vec![prompt(on_list(1))]);
    press(&mut rows, Key::Enter);
    press(&mut grid, Key::Enter);

    press(&mut rows, Key::ArrowUp);
    press(&mut grid, Key::ArrowUp);

    assert!(rows.lists_holding() && grid.lists_holding(), "both hold");
    assert!(!header_has_focus(&rows, "Pack"), "the ring skips it");
    assert_eq!(focused_rows(&rows), ["C"], "Up wrapped to the last row");
    assert!(!header_has_focus(&grid, "Inventory"));
    assert_eq!(
        marker_box(&grid),
        Some(cell_of(&grid, "» Rifle").rect),
        "Up from the top row stays on the grid, the marker on the held item's place"
    );
    press(&mut rows, Key::Escape);
    press(&mut grid, Key::Escape);
    press(&mut rows, Key::ArrowDown);
    press(&mut grid, Key::ArrowUp);
    assert!(
        !rows.lists_holding() && header_has_focus(&rows, "Pack"),
        "once nothing is held the header is a stop again"
    );
    assert!(
        !grid.lists_holding() && header_has_focus(&grid, "Inventory"),
        "and Up reaches it"
    );
}

#[test]
fn new_lists_keep_the_header_focus_while_it_has_a_prompt() {
    let mut stack = inventory(vec![prompt(on_list(1))]);
    press(&mut stack, Key::ArrowUp);
    let answer = || {
        inventory_data(
            Header {
                title: "Inventory".to_owned(),
                value: Some(HeaderValue::Text("19 kg".to_owned())),
                ..Header::default()
            },
            vec![prompt(on_list(1))],
        )
    };

    stack.set_lists(answer());
    let kept = header_has_focus(&stack, "Inventory");
    let rows = focused_cells(&stack);
    press(&mut stack, Key::Alt);
    let choice = stack.take_events();

    assert!(kept, "More's answer leaves the focus on the header");
    assert_eq!(rows, Vec::<String>::new());
    assert_eq!(choice, [chosen_on(on_list(1), None)]);
    let leaving = [
        ("no prompt", Vec::new()),
        ("a greyed prompt", vec![greyed(prompt(on_list(1)))]),
        ("a prompt on another part", vec![prompt(Element::Details)]),
    ];
    for (case, prompts) in leaving {
        let mut stack = inventory(vec![prompt(on_list(1))]);
        press(&mut stack, Key::ArrowUp);

        stack.set_lists(inventory_data(Header::from("Inventory"), prompts));

        assert!(!header_has_focus(&stack, "Inventory"), "{case}");
        assert_eq!(focused_cells(&stack), ["Rifle"], "{case}: back on the rows");
    }
    let mut gone = inventory(vec![prompt(on_list(1))]);
    press(&mut gone, Key::ArrowUp);
    gone.set_lists(framed(
        vec![list(2, "Crate", vec![row("Plank", None, None, 9)])],
        Vec::new(),
        vec![prompt(on_list(1))],
    ));
    assert_eq!(
        focused_rows(&gone),
        ["Plank"],
        "a list that is gone gives the focus back to the rows"
    );
}

#[test]
fn a_bar_entry_on_the_same_key_runs_only_with_no_prompt_live() {
    let sort = || {
        vec![KeyBarEntry {
            bindings: vec![Binding::key(Key::Alt)],
            ..KeyBarEntry::new("Sort", SORT)
        }]
    };
    let mut with_card = pack(vec![prompt(Element::Details)]);
    with_card.set_bar(sort());
    let mut no_card_text = pack(vec![prompt(Element::Details)]);
    no_card_text.set_bar(sort());
    let mut on_header = inventory(vec![prompt(on_list(1))]);
    on_header.set_bar(sort());

    press(&mut with_card, Key::Alt);
    let card_live = with_card.take_events();
    press(&mut no_card_text, Key::ArrowDown);
    press(&mut no_card_text, Key::ArrowDown);
    no_card_text.take_events();
    press(&mut no_card_text, Key::Alt);
    let card_empty = quiet(no_card_text.take_events());
    press(&mut on_header, Key::ArrowUp);
    on_header.take_events();
    press(&mut on_header, Key::Alt);
    let header_live = on_header.take_events();

    assert_eq!(
        card_live,
        [chosen_on(Element::Details, Some((1, 1)))],
        "the live prompt wins the key"
    );
    assert!(
        matches!(card_empty[..], [MenuEvent::BarChosen { action: SORT, .. }]),
        "Note has no card text, so no prompt is live and the bar runs: {card_empty:?}"
    );
    assert_eq!(header_live, [chosen_on(on_list(1), None)]);
}

#[test]
fn no_prompt_is_live_under_an_open_action_list() {
    let mut by_key = pack(vec![prompt(Element::Details)]);
    let mut by_click = pack(vec![prompt(Element::Details)]);
    let (_, shown) = card_prompt(&by_click);

    by_key.open_focused_actions();
    let opened = tips(&by_key)
        .iter()
        .any(|paint| paint.role == PaintRole::ActionPanel);
    let drawn = card_prompts(&by_key).len();
    press(&mut by_key, Key::Alt);
    let keyed = by_key.take_events();
    press(&mut by_key, Key::Escape);
    by_key.take_events();
    press(&mut by_key, Key::Alt);
    let closed_again = by_key.take_events();
    by_click.open_focused_actions();
    click(&mut by_click, centre_of_text(&shown));
    let clicked = by_click.take_events();

    assert!(opened, "the action list is open");
    assert_eq!(drawn, 0, "no prompt is drawn under it");
    assert_eq!(keyed, [], "its key does nothing");
    assert!(!chose_a_prompt(&clicked), "nor does a click: {clicked:?}");
    assert_eq!(
        closed_again,
        [chosen_on(Element::Details, Some((1, 1)))],
        "live again once the list is closed"
    );
}

#[test]
fn a_prompts_key_never_passes_to_the_game() {
    let chord = Prompt {
        on: Element::Details,
        entry: KeyBarEntry {
            bindings: vec![Binding::key(Key::Q).with(Modifiers::CTRL)],
            ..KeyBarEntry::new("Chord", MORE)
        },
    };
    let mut stack = open(ItemLists {
        input: InputPassing::PassUnused,
        ..inventory_data(
            Header::from("Inventory"),
            vec![
                prompt(Element::Details),
                on_key(on_list(1), Key::T),
                hidden(on_key(on_list(1), Key::Y)),
                greyed(on_key(Element::Details, Key::G)),
                chord,
            ],
        )
    });
    let used = [
        ("Alt, the card's prompt", Input::Key(Key::Alt)),
        (
            "T, the list's prompt while a row has the focus",
            Input::Key(Key::T),
        ),
        ("Y, a hidden prompt", Input::Key(Key::Y)),
        ("G, a greyed prompt", Input::Key(Key::G)),
        ("Ctrl, which a chord needs", Input::Key(Key::Ctrl)),
        ("Q, the chord's key", Input::Key(Key::Q)),
    ];

    let on_rows: Vec<bool> = used.iter().map(|(_, input)| stack.takes(*input)).collect();
    press(&mut stack, Key::ArrowUp);
    let on_header: Vec<bool> = used.iter().map(|(_, input)| stack.takes(*input)).collect();

    assert!(header_has_focus(&stack, "Inventory"), "the focus moved");
    assert_eq!(on_rows, [true; 6], "{used:?}");
    assert_eq!(
        on_header, [true; 6],
        "a key never reaches the game only because the focus moved"
    );
    assert!(
        !stack.takes(Input::Key(Key::W)),
        "an unbound key still passes"
    );
}

#[test]
fn a_focused_headers_prompt_replaces_its_value_until_the_focus_leaves() {
    let header = Header {
        title: "Inventory".to_owned(),
        value: Some(HeaderValue::Bar(StatBar {
            value: Fraction::new(0.6).expect("a fraction"),
            text: Some("18 kg".to_owned()),
            ..StatBar::default()
        })),
        ..Header::default()
    };
    let mut stack = open(inventory_data(header, vec![prompt(on_list(1))]));
    let before = header_of(&stack, "Inventory");

    press(&mut stack, Key::ArrowUp);
    let focused = header_of(&stack, "Inventory");
    press(&mut stack, Key::ArrowDown);
    let after = header_of(&stack, "Inventory");

    assert!(text_in(&before, "18 kg").is_some() && before.bars.len() == 1);
    assert!(
        text_in(&before, PROMPT).is_none(),
        "no prompt while a row has the focus"
    );
    assert!(
        text_in(&focused, PROMPT).is_some(),
        "the prompt takes its place"
    );
    assert!(
        text_in(&focused, "18 kg").is_none() && focused.bars.is_empty(),
        "no value and no bar: {focused:?}"
    );
    assert_eq!(after, before, "the value and bar are back");
}

#[test]
fn a_greyed_prompt_draws_greyed_and_is_neither_chosen_nor_clicked() {
    let mut stack = pack(vec![greyed(prompt(Element::Details))]);
    let (_, shown) = card_prompt(&stack);

    press(&mut stack, Key::Alt);
    let keyed = stack.take_events();
    click(&mut stack, centre_of_text(&shown));
    let clicked = stack.take_events();

    assert_eq!(shown.color, greyed_colour());
    assert_eq!(keyed, []);
    assert!(!chose_a_prompt(&clicked), "{clicked:?}");
}

#[test]
fn a_prompt_on_a_part_not_on_the_screen_is_skipped() {
    let mut no_card = open(framed(
        vec![list(
            1,
            "Pack",
            vec![weapon("Rifle", 1, Some("Semi-auto."))],
        )],
        vec![column(vec![part(1)])],
        vec![prompt(Element::Details), prompt(on_list(1))],
    ));
    let mut no_list = inventory(vec![prompt(on_list(99)), prompt(on_list(1))]);

    press(&mut no_card, Key::Alt);
    let card_events = quiet(no_card.take_events());
    press(&mut no_list, Key::ArrowUp);
    let on_header = (
        header_has_focus(&no_list, "Inventory"),
        header_prompt(&no_list, "Inventory").is_some(),
    );
    press(&mut no_card, Key::ArrowUp);
    press(&mut no_card, Key::Alt);
    let header_choice = quiet(no_card.take_events());

    assert!(card_prompts(&no_card).is_empty(), "nothing is drawn");
    assert_eq!(card_events, [], "no card, no prompt to choose");
    assert_eq!(
        on_header,
        (true, true),
        "the prompt that is there still works"
    );
    assert_eq!(header_choice, [chosen_on(on_list(1), None)]);
}

/// "Pack" (list 1, rows with actions) over the card, with a prompt on its header.
fn actionable_pack() -> MenuStack<u32> {
    open(framed(
        vec![list(
            1,
            "Pack",
            vec![
                weapon("Rifle", 1, Some("Semi-auto.")),
                weapon("SMG", 2, Some("Rapid fire.")),
            ],
        )],
        vec![column(vec![part(1), details()])],
        vec![prompt(on_list(1))],
    ))
}

/// A grid "Inventory" (list 1) in one column and a rows list "Crate" (list 2) in the next.
fn grid_beside_rows(prompts: Vec<Prompt<u32>>) -> MenuStack<u32> {
    open(framed(
        vec![
            grid_list(
                1,
                "Inventory",
                4,
                vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))],
            ),
            list(2, "Crate", vec![row("Plank", None, None, 9)]),
        ],
        vec![column(vec![part(1)]), column(vec![part(2)])],
        prompts,
    ))
}

#[test]
fn enter_and_opening_the_actions_on_a_focused_header_send_nothing_and_keep_the_focus() {
    let mut stack = actionable_pack();
    press(&mut stack, Key::ArrowUp);
    stack.take_events();

    press(&mut stack, Key::Enter);
    stack.open_focused_actions();
    let events = stack.take_events();
    let opened = tips(&stack)
        .iter()
        .any(|paint| paint.role == PaintRole::ActionPanel);

    assert!(header_has_focus(&stack, "Pack"), "the focus stays");
    assert_eq!(events, [], "no choice, no pick, no prompt");
    assert!(!opened && !stack.lists_holding());
}

#[test]
fn left_and_right_from_a_grid_header_go_to_the_rows_of_the_neighbouring_column() {
    let mut right = grid_beside_rows(vec![prompt(on_list(1))]);
    let mut left = grid_beside_rows(vec![prompt(on_list(1))]);
    press(&mut right, Key::ArrowUp);
    press(&mut left, Key::ArrowUp);
    let on_header = header_has_focus(&right, "Inventory");

    press(&mut right, Key::ArrowRight);
    let after_right = (
        header_has_focus(&right, "Inventory"),
        focused_rows(&right),
        focused_cells(&right),
    );
    press(&mut right, Key::ArrowLeft);
    let back = (header_has_focus(&right, "Inventory"), focused_cells(&right));
    press(&mut left, Key::ArrowLeft);
    let after_left = (header_has_focus(&left, "Inventory"), focused_rows(&left));

    assert!(on_header);
    assert_eq!(
        after_right,
        (false, vec!["Plank".to_owned()], vec![]),
        "Right leaves the header for the next column, as from a row"
    );
    assert_eq!(back, (false, vec!["Rifle".to_owned()]), "and Left returns");
    assert_eq!(
        after_left,
        (false, vec!["Plank".to_owned()]),
        "Left wraps to the other column"
    );
}

#[test]
fn new_lists_with_the_prompt_greyed_or_gone_return_the_focus_to_a_row() {
    let bar = || {
        vec![KeyBarEntry {
            bindings: vec![Binding::key(Key::B)],
            ..KeyBarEntry::new("Sort", SORT)
        }]
    };
    let cases = [
        ("greyed", vec![greyed(prompt(on_list(1)))]),
        ("gone", Vec::new()),
    ];

    for (case, prompts) in cases {
        let mut stack = inventory(vec![prompt(on_list(1))]);
        press(&mut stack, Key::ArrowUp);
        stack.take_events();

        stack.set_lists(ItemLists {
            bar: bar(),
            ..inventory_data(Header::from("Inventory"), prompts)
        });
        press(&mut stack, Key::B);
        let events = stack.take_events();

        assert_eq!(focused_cells(&stack), ["Rifle"], "{case}");
        assert!(!header_has_focus(&stack, "Inventory"), "{case}");
        assert!(
            matches!(
                &events[..],
                [MenuEvent::BarChosen {
                    focused: Some(RowRef { item: 1, .. }),
                    ..
                }]
            ),
            "{case}: a focused row again: {events:?}"
        );
    }
}

#[test]
fn a_prompt_that_is_not_live_loses_its_key_to_the_bar_but_still_counts_as_used() {
    let screen = || ItemLists {
        input: InputPassing::PassUnused,
        bar: vec![KeyBarEntry {
            bindings: vec![Binding::key(Key::T)],
            ..KeyBarEntry::new("Sort", SORT)
        }],
        ..framed(
            vec![
                list(1, "One", vec![row("A", None, None, 1)]),
                list(2, "Two", vec![row("B", None, None, 2)]),
            ],
            vec![column(vec![part(1)]), column(vec![part(2)])],
            vec![on_key(on_list(1), Key::Q), on_key(on_list(2), Key::T)],
        )
    };
    let mut stack = open(screen());
    press(&mut stack, Key::ArrowUp);
    stack.take_events();

    press(&mut stack, Key::T);
    let events = quiet(stack.take_events());
    let used = stack.takes(Input::Key(Key::T));
    let other = stack.takes(Input::Key(Key::W));

    assert!(header_has_focus(&stack, "One"), "list one's header is live");
    assert!(
        matches!(events[..], [MenuEvent::BarChosen { action: SORT, .. }]),
        "list two's prompt is not live, so the bar runs: {events:?}"
    );
    assert!(used, "its key is still the screen's");
    assert!(!other);
}

#[test]
fn a_card_shorter_than_the_foot_line_keeps_its_prompt_inside_its_panel() {
    for size in [
        [300.0, 120.0],
        [300.0, 60.0],
        [100.0, 40.0],
        [1280.0, 200.0],
        [0.0, 0.0],
    ] {
        let stack = pack(vec![prompt(Element::Details)]);

        let paints = stack.tooltips(size, &ten);
        stack.texts(size);
        stack.headers(size, &ten);

        for paint in &paints {
            let panel = paint.panel;
            assert!(
                panel.min[0] <= panel.max[0] && panel.min[1] <= panel.max[1],
                "{size:?}: inverted {panel:?}"
            );
            for text in paint.texts.iter().filter(|text| text.text == PROMPT) {
                let clip = text.clip.expect("a prompt is clipped to its box");
                assert!(
                    clip.min[0] <= clip.max[0] && clip.min[1] <= clip.max[1],
                    "{size:?}: negative box {clip:?}"
                );
                assert!(
                    clip.min[0] >= panel.min[0]
                        && clip.max[0] <= panel.max[0]
                        && clip.min[1] >= panel.min[1]
                        && clip.max[1] <= panel.max[1],
                    "{size:?}: {clip:?} leaves {panel:?}"
                );
            }
        }
    }
}

#[test]
fn two_prompts_on_a_narrow_header_do_not_overlap_and_each_chooses_its_own_action() {
    const LESS: u32 = 902;
    let less = Prompt {
        on: on_list(1),
        entry: KeyBarEntry {
            bindings: vec![Binding::key(Key::G)],
            ..KeyBarEntry::new("Less", LESS)
        },
    };
    let mut stack = open(framed(
        vec![grid_list(
            1,
            "Inventory",
            1,
            vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))],
        )],
        Vec::new(),
        vec![prompt(on_list(1)), less],
    ));
    press(&mut stack, Key::ArrowUp);
    stack.take_events();
    let paint = header_of(&stack, "Inventory");
    let line = text_in(&paint, "Inventory")
        .and_then(|title| title.clip)
        .expect("the title is clipped to the header line");
    let more = text_in(&paint, PROMPT)
        .and_then(|text| text.clip)
        .expect("More shows");
    let fewer = text_in(&paint, "Less [G]")
        .and_then(|text| text.clip)
        .expect("Less shows");

    let inside_line = |box_: crate::text::ScreenRect| {
        box_.min[0] >= line.min[0] - 0.01 && box_.max[0] <= line.max[0] + 0.01
    };
    let middle = |box_: crate::text::ScreenRect| {
        [
            (box_.min[0] + box_.max[0]) / 2.0,
            (box_.min[1] + box_.max[1]) / 2.0,
        ]
    };
    click(&mut stack, middle(more));
    let first = stack.take_events();
    click(&mut stack, middle(fewer));
    let second = stack.take_events();

    assert!(
        inside_line(more) && inside_line(fewer),
        "{more:?} {fewer:?} in {line:?}"
    );
    assert!(
        more.max[0] <= fewer.min[0] + 0.01 || fewer.max[0] <= more.min[0] + 0.01,
        "{more:?} overlaps {fewer:?}"
    );
    assert_eq!(first, [chosen_on(on_list(1), None)]);
    assert_eq!(
        second,
        [MenuEvent::PromptChosen {
            action: LESS,
            on: on_list(1),
            focused: None
        }]
    );
}

#[test]
fn pointing_at_a_header_with_a_greyed_prompt_or_nothing_to_draw_does_not_focus_it() {
    let mut greyed_header = inventory(vec![greyed(prompt(on_list(1)))]);
    let title = {
        let shown =
            text_in(&header_of(&greyed_header, "Inventory"), "Inventory").expect("the title");
        centre_of_text(&shown)
    };
    let mut empty = open(inventory_data(Header::default(), vec![prompt(on_list(1))]));
    let rifle = cell_of(&empty, "Rifle").rect;

    greyed_header.hover(title, SIZE);
    for above in [2.0, 6.0, 12.0, 20.0] {
        empty.hover([rifle.min[0] + 5.0, rifle.min[1] - above], SIZE);
    }
    press(&mut empty, Key::ArrowUp);

    assert!(!header_has_focus(&greyed_header, "Inventory"));
    assert_eq!(focused_cells(&greyed_header), ["Rifle"]);
    assert_eq!(focused_cells(&empty), ["Rifle"], "no header took the focus");
    assert!(!empty.lists_holding());
}

/// "Pack" (A and B) on a screen with no frame, so its title-only header is centred.
fn unframed_pack(prompts: Vec<Prompt<u32>>) -> MenuStack<u32> {
    open(ItemLists {
        prompts,
        ..lists_of(vec![list(
            1,
            "Pack",
            vec![row("A", None, None, 1), row("B", None, None, 2)],
        )])
    })
}

#[test]
fn an_unframed_title_only_header_with_a_hidden_prompt_keeps_its_place_when_focused() {
    let mut stack = unframed_pack(vec![hidden(prompt(on_list(1)))]);
    let before = layout_of(&stack);
    let unfocused_colour = text_in(&header_of(&stack, "Pack"), "Pack").map(|text| text.color);

    press(&mut stack, Key::ArrowUp);
    stack.take_events();
    let after = layout_of(&stack);
    let focused_colour = text_in(&header_of(&stack, "Pack"), "Pack").map(|text| text.color);
    press(&mut stack, Key::Alt);
    let keyed = stack.take_events();

    assert_eq!(after, before, "nothing moves or resizes");
    assert_eq!(before.len(), 1, "only the title: {before:?}");
    assert_eq!(before[0].1, Anchor::Center, "still centred");
    assert_eq!(unfocused_colour, Some(PaintRole::Text.default_color()));
    assert_eq!(focused_colour, Some(FOCUS), "the focus shows in the title");
    assert_eq!(keyed, [chosen_on(on_list(1), None)]);
}

#[test]
fn an_unframed_header_with_a_shown_prompt_takes_the_focus_chooses_by_key_and_by_click() {
    let mut stack = unframed_pack(vec![prompt(on_list(1))]);

    press(&mut stack, Key::ArrowUp);
    stack.take_events();
    let shown = header_of(&stack, "Pack");
    let clip = text_in(&shown, PROMPT)
        .and_then(|text| text.clip)
        .expect("the prompt shows");
    click(
        &mut stack,
        [
            (clip.min[0] + clip.max[0]) / 2.0,
            (clip.min[1] + clip.max[1]) / 2.0,
        ],
    );
    let clicked = stack.take_events();
    press(&mut stack, Key::Alt);
    let keyed = stack.take_events();

    assert!(header_has_focus(&stack, "Pack"));
    assert_eq!(clicked, [chosen_on(on_list(1), None)]);
    assert_eq!(keyed, [chosen_on(on_list(1), None)]);
}

/// Three columns of a frame with no card: list 2, list 1 (twelve rows with tooltips) and lists 4
/// and 3 stacked. List 3's header is "Third" and carries two prompts that fill its line, so the
/// first sits at its left end, where a pin from list 1 opens.
fn pinned_beside_a_header() -> MenuStack<u32> {
    let rows = (1..=12)
        .map(|item| row(&format!("R{item}"), None, Some("Tip."), item))
        .collect();
    open(framed(
        vec![
            list(1, "First", rows),
            list(2, "Second", vec![row("S", None, None, 21)]),
            list(3, "Third", vec![row("T", None, None, 31)]),
            list(4, "Fourth", vec![row("F", None, None, 41)]),
        ],
        vec![
            column(vec![part(2)]),
            column(vec![part(1)]),
            column(vec![part(4), part(3)]),
        ],
        vec![prompt(on_list(3)), on_key(on_list(3), Key::G)],
    ))
}

/// A point just inside the left end of the focused header "Third"'s first prompt.
fn third_prompt_point(stack: &MenuStack<u32>) -> [f32; 2] {
    let clip = header_prompt(stack, "Third")
        .and_then(|text| text.clip)
        .expect("the focused header shows its prompt");
    [clip.min[0] + 10.0, (clip.min[1] + clip.max[1]) / 2.0]
}

/// A stack with the header "Third" focused and a pin from list 1 whose panel lies over that
/// header's prompt, with the middle of the prompt.
fn pin_over_the_third_prompt() -> (MenuStack<u32>, [f32; 2]) {
    let point = {
        let mut stack = pinned_beside_a_header();
        let shown = text_in(&header_of(&stack, "Third"), "Third").expect("the title");
        stack.hover(centre_of_text(&shown), SIZE);
        third_prompt_point(&stack)
    };
    let mut seen = Vec::new();
    for item in 1..=12 {
        let mut stack = pinned_beside_a_header();
        stack.hover(point, SIZE);
        stack.pin_tooltip(pin_on(item, 1));
        stack.take_events();
        let panel = tips(&stack)
            .into_iter()
            .find(|paint| paint.texts.iter().any(|text| text.text == "Long note."))
            .map(|paint| paint.panel);
        if panel.is_some_and(|panel| super::inside(panel, point)) {
            assert!(header_has_focus(&stack, "Third"), "the pin keeps the focus");
            return (stack, point);
        }
        seen.push(panel);
    }
    panic!("no pin from list 1 lies over {point:?}: {seen:?}");
}

#[test]
fn pointing_at_a_floating_pin_over_a_header_does_not_focus_that_header() {
    let (mut pinned, point) = pin_over_the_third_prompt();
    let mut control = pinned_beside_a_header();
    press(&mut pinned, Key::ArrowDown);
    pinned.take_events();
    let off_header = !header_has_focus(&pinned, "Third");

    control.hover(point, SIZE);
    pinned.hover(point, SIZE);

    assert!(off_header, "the focus left the header");
    assert!(
        header_has_focus(&control, "Third"),
        "without the pin the point focuses the header"
    );
    assert!(
        !header_has_focus(&pinned, "Third"),
        "the pin reaches nothing beneath"
    );
}

#[test]
fn clicking_a_floating_pin_over_a_header_prompt_chooses_nothing() {
    let (mut stack, point) = pin_over_the_third_prompt();

    click(&mut stack, point);
    let events = stack.take_events();

    assert!(!chose_a_prompt(&events), "{events:?}");
}
