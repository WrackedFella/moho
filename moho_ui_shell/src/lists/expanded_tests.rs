//! A tooltip the game pins on a screen with a Details card: the card takes its column, the lists
//! of that column are covered, and the focused row's own card docks at the column's foot.
//!
//! The cards are read from `tooltips()` as the paints whose panel starts where the card's header
//! starts, top to bottom; whatever else is drawn is beside a list.

use moho_input::key::Key;

use super::fixtures::{
    SIZE, UNLOAD, acting, action_picked, focused_labels, is_shown, list, lists_of, press, quiet,
    row, unload, y_of,
};
use super::{Column, ColumnPart, Frame, Header, ListId, ListRow, Pin, Popup, Rect, RowRef};
use crate::menu::{MenuEvent, MenuStack};
use crate::paint_role::PaintRole;
use crate::text::Anchor;
use crate::tooltip::{Compared, TooltipPaint};

const EPSILON: f32 = 0.5;
const CARD_LINE: f32 = 20.0;

/// 10 points a character at any size.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn lines(paint: &TooltipPaint) -> Vec<&str> {
    paint.texts.iter().map(|text| text.text.as_str()).collect()
}

fn height(rect: Rect) -> f32 {
    rect.max[1] - rect.min[1]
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

fn actions_row(label: &str, item: u32, tip: Option<&str>) -> ListRow<u32> {
    acting(row(label, None, tip, item), vec![unload()])
}

fn bandage(tip: &str) -> ListRow<u32> {
    ListRow {
        compared: Some(Compared {
            caption: "Worn".to_owned(),
            tooltip: "Gauze".into(),
        }),
        ..actions_row("Bandage", 3, Some(tip))
    }
}

/// "Pack" (list 1: Rifle 1 and Medkit 2 with tooltips, Note 5 with none) and "Crate" (list 2:
/// Bandage 3 with `bandage` as its tooltip and a compared one, Stone 4) in two columns, the card
/// under the pack. The focus starts on Rifle.
fn screen_with(bandage_tip: &str, columns: Vec<Column>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(super::ItemLists {
        frame: Some(Frame {
            columns,
            ..Frame::default()
        }),
        ..lists_of(vec![
            list(
                1,
                "Pack",
                vec![
                    actions_row("Rifle", 1, Some("Semi-auto.\nNeeds rounds.")),
                    actions_row("Medkit", 2, Some("Heals.")),
                    actions_row("Note", 5, None),
                ],
            ),
            list(
                2,
                "Crate",
                vec![bandage(bandage_tip), actions_row("Stone", 4, None)],
            ),
        ])
    });
    stack
}

fn screen() -> MenuStack<u32> {
    screen_with(
        "Stops bleeding.",
        vec![column(vec![part(1), details()]), column(vec![part(2)])],
    )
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

/// The pin on Rifle: the caption "Rifle" over the line "Long note.".
fn rifle_note() -> Pin<u32> {
    pin_on(1, 1)
}

const PINNED_LINES: [&str; 2] = ["Rifle", "Long note."];

fn header_y(stack: &MenuStack<u32>, title: &str) -> Option<f32> {
    stack
        .headers(SIZE, &ten)
        .iter()
        .flat_map(|paint| &paint.texts)
        .find(|shown| shown.text.text == title)
        .map(|shown| y_of(&shown.text))
}

fn card_left(stack: &MenuStack<u32>) -> f32 {
    stack
        .headers(SIZE, &ten)
        .iter()
        .flat_map(|paint| &paint.texts)
        .find(|shown| shown.text.text == "Details")
        .map(|shown| shown.text.offset[0])
        .expect("the card's header is drawn")
}

/// The card paints, top to bottom: the expanded card, then the short one when there is one.
fn cards(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
    let left = card_left(stack);
    let mut found: Vec<TooltipPaint> = stack
        .tooltips(SIZE, &ten)
        .into_iter()
        .filter(|paint| (paint.panel.min[0] - left).abs() < EPSILON)
        .collect();
    found.sort_by(|a, b| a.panel.min[1].total_cmp(&b.panel.min[1]));
    found
}

/// The tooltips drawn beside a list: every paint that is not on the card's column.
fn beside(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
    let left = card_left(stack);
    stack
        .tooltips(SIZE, &ten)
        .into_iter()
        .filter(|paint| (paint.panel.min[0] - left).abs() >= EPSILON)
        .collect()
}

fn only_card(stack: &MenuStack<u32>) -> TooltipPaint {
    let mut found = cards(stack);
    assert_eq!(found.len(), 1, "one card: {found:?}");
    found.remove(0)
}

fn shows(stack: &MenuStack<u32>, label: &str) -> bool {
    is_shown(&stack.texts(SIZE), label)
}

fn disjoint_across(a: Rect, b: Rect) -> bool {
    a.max[0] <= b.min[0] + EPSILON || b.max[0] <= a.min[0] + EPSILON
}

#[test]
fn a_pin_takes_the_details_column_and_unpinning_brings_the_slots_back() {
    let mut stack = screen();
    let before = only_card(&stack);
    let column_top = header_y(&stack, "Pack").expect("the pack's title");
    let before_rows = (shows(&stack, "Rifle"), shows(&stack, "Medkit"));

    stack.pin_tooltip(rifle_note());
    let pinned = cards(&stack);
    let pinned_header = header_y(&stack, "Details").expect("the card's header");
    let pinned_pack_title = header_y(&stack, "Pack");
    let pinned_rows = (shows(&stack, "Rifle"), shows(&stack, "Medkit"));
    let pinned_tooltips = stack.tooltips(SIZE, &ten).len();
    let pinned_popup = stack.popup();
    stack.unpin_tooltip();
    let after = cards(&stack);
    let after_rows = (shows(&stack, "Rifle"), shows(&stack, "Medkit"));
    let after_pack_title = header_y(&stack, "Pack");

    assert_eq!(before_rows, (true, true));
    assert_eq!(pinned.len(), 1, "the pin alone: {pinned:?}");
    assert_eq!(
        lines(&pinned[0]),
        PINNED_LINES,
        "the caption heads the card"
    );
    assert_eq!(pinned_tooltips, 1, "nothing is drawn beside a list");
    assert_eq!(pinned_popup, Some(Popup::Pinned));
    let panel = pinned[0].panel;
    assert_eq!(
        (panel.min[0], panel.max[0]),
        (before.panel.min[0], before.panel.max[0]),
        "the card's column"
    );
    assert!(
        panel.min[1] < before.panel.min[1] - EPSILON,
        "the card reaches up over the slots: {panel:?} from {:?}",
        before.panel
    );
    assert!(
        (panel.max[1] - before.panel.max[1]).abs() < EPSILON,
        "and down to the column's foot: {panel:?}"
    );
    assert!(
        (pinned_header - column_top).abs() < EPSILON,
        "the Details header is at the column's top: {pinned_header} for {column_top}"
    );
    let caption = &pinned[0].texts[0];
    assert!(
        y_of(caption) > pinned_header && y_of(caption) < panel.min[1] + CARD_LINE,
        "the caption is the first line under the header: {caption:?}"
    );
    assert_eq!(pinned_pack_title, None, "the covered list draws no title");
    assert_eq!(pinned_rows, (false, false), "nor its rows");
    assert_eq!(after, [before], "unpinned, the card is as it was");
    assert_eq!(after_rows, (true, true), "the slots show above the card");
    assert_eq!(after_pack_title, Some(column_top));
}

#[test]
fn the_pin_stays_and_the_focused_rows_card_docks_at_the_foot() {
    let mut stack = screen();
    let before = only_card(&stack);
    stack.pin_tooltip(rifle_note());
    let whole_column = only_card(&stack);

    press(&mut stack, Key::ArrowRight);
    let docked = cards(&stack);
    let popup = stack.popup();
    let focus = focused_labels(&stack);

    assert_eq!(focus, "Bandage", "the focus moved to the other column");
    assert_eq!(popup, Some(Popup::Pinned));
    assert_eq!(docked.len(), 2, "the pin and the short card: {docked:?}");
    let (pin, short) = (&docked[0], &docked[1]);
    assert_eq!(lines(pin), PINNED_LINES, "the pin stays on its item");
    assert_eq!(lines(short), ["Stops bleeding."]);
    assert_eq!(
        (pin.panel.min[0], pin.panel.max[0]),
        (short.panel.min[0], short.panel.max[0]),
        "both in the card's column"
    );
    assert!(
        (pin.panel.min[1] - whole_column.panel.min[1]).abs() < EPSILON,
        "the pin keeps the column's top: {:?}",
        pin.panel
    );
    assert!(
        pin.panel.max[1] < short.panel.min[1],
        "the pin is above the short card: {:?} {:?}",
        pin.panel,
        short.panel
    );
    assert!(
        (short.panel.max[1] - before.panel.max[1]).abs() < EPSILON,
        "the short card sits at the column's foot: {:?}",
        short.panel
    );
    assert!(
        height(short.panel) >= CARD_LINE - EPSILON && height(short.panel) < height(pin.panel),
        "as tall as its line, not the column: {:?}",
        short.panel
    );
}

#[test]
fn a_compared_tooltip_shows_beside_its_item_with_the_pin_in_the_card() {
    let mut stack = screen();
    stack.pin_tooltip(rifle_note());

    press(&mut stack, Key::ArrowRight);
    let others = beside(&stack);
    let expanded = cards(&stack)[0].panel;
    let bandage_y = y_of(
        stack
            .texts(SIZE)
            .iter()
            .find(|text| text.text == "Bandage")
            .expect("the row"),
    );

    assert_eq!(others.len(), 1, "only the compared tooltip: {others:?}");
    assert_eq!(lines(&others[0]), ["Worn", "Gauze"]);
    let panel = others[0].panel;
    assert!(
        panel.min[1] <= bandage_y && bandage_y <= panel.max[1],
        "level with the item: {panel:?} at {bandage_y}"
    );
    assert!(
        disjoint_across(panel, expanded),
        "beside the item, not over the card: {panel:?} and {expanded:?}"
    );
    assert!(panel.min[0] >= 0.0 && panel.max[0] <= SIZE[0]);
}

#[test]
fn left_and_right_skip_a_covered_column() {
    let mut stack = {
        let mut stack = MenuStack::new();
        stack.push_lists(super::ItemLists {
            frame: Some(Frame {
                columns: vec![
                    column(vec![part(3)]),
                    column(vec![part(1), details()]),
                    column(vec![part(2)]),
                ],
                ..Frame::default()
            }),
            ..lists_of(vec![
                list(3, "Ground", vec![row("Stone", None, None, 6)]),
                list(
                    1,
                    "Slots",
                    vec![actions_row("Rifle", 1, Some("Semi-auto."))],
                ),
                list(2, "Inventory", vec![bandage("Stops bleeding.")]),
            ])
        });
        stack
    };
    let mut seen = vec![focused_labels(&stack)];

    stack.pin_tooltip(rifle_note());
    for key in [
        Key::ArrowRight,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::ArrowRight,
        Key::ArrowLeft,
    ] {
        press(&mut stack, key);
        seen.push(focused_labels(&stack));
    }
    stack.unpin_tooltip();
    press(&mut stack, Key::ArrowRight);
    seen.push(focused_labels(&stack));

    assert_eq!(
        seen,
        [
            "Stone",   // the start
            "Bandage", // Right: past the covered column
            "Stone",   // Left from the inventory: the list the player can see
            "Bandage", // Right
            "Stone",   // Right from the last visible column wraps to the first, not into the slots
            "Bandage", // Left wraps back
            "Stone",   // unpinned, Right from the last column wraps to the first
        ]
    );
    assert!(
        !seen.iter().any(|labels| labels == "Rifle"),
        "the covered column is never focused: {seen:?}"
    );
}

#[test]
fn without_a_card_the_pin_sits_beside_its_row() {
    let mut stack = screen_with(
        "Stops bleeding.",
        vec![column(vec![part(1)]), column(vec![part(2)])],
    );

    stack.pin_tooltip(rifle_note());
    let drawn = stack.tooltips(SIZE, &ten);
    let rifle_y = y_of(
        stack
            .texts(SIZE)
            .iter()
            .find(|text| text.text == "Rifle")
            .expect("the row is still drawn"),
    );

    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert_eq!(lines(&drawn[0]), PINNED_LINES);
    assert_eq!(drawn[0].role, PaintRole::PinnedPanel);
    assert_eq!(drawn[0].texts[0].anchor, Anchor::Right, "left of the list");
    assert!(
        drawn[0].panel.min[1] <= rifle_y && rifle_y <= drawn[0].panel.max[1],
        "level with its row: {:?} at {rifle_y}",
        drawn[0].panel
    );
    assert!(header_y(&stack, "Pack").is_some(), "the list is drawn");
    assert!(shows(&stack, "Medkit"));
    assert_eq!(stack.popup(), Some(Popup::Pinned));
}

#[test]
fn focus_on_the_pinned_item_shows_no_short_card() {
    let mut on_the_pinned_item = screen();
    let before = only_card(&on_the_pinned_item);
    let mut on_a_row_with_no_tooltip = screen();
    press(&mut on_a_row_with_no_tooltip, Key::ArrowDown);
    press(&mut on_a_row_with_no_tooltip, Key::ArrowDown);

    on_the_pinned_item.pin_tooltip(rifle_note());
    on_a_row_with_no_tooltip.pin_tooltip(rifle_note());

    for (case, stack) in [
        ("focus on the pinned Rifle", &on_the_pinned_item),
        (
            "focus on Note, which has no tooltip",
            &on_a_row_with_no_tooltip,
        ),
    ] {
        let shown = cards(stack);
        assert_eq!(shown.len(), 1, "{case}: {shown:?}");
        assert_eq!(lines(&shown[0]), PINNED_LINES, "{case}");
        assert!(
            shown[0].panel.min[1] < before.panel.min[1] - EPSILON
                && (shown[0].panel.max[1] - before.panel.max[1]).abs() < EPSILON,
            "{case}: the pin has the whole column: {:?}",
            shown[0].panel
        );
    }
}

#[test]
fn the_short_card_takes_at_most_half_the_column() {
    let long = vec!["A line of the tooltip."; 40].join("\n");
    let mut stack = screen_with(
        &long,
        vec![column(vec![part(1), details()]), column(vec![part(2)])],
    );
    let before = only_card(&stack);
    let column_top = header_y(&stack, "Pack").expect("the pack's title");
    stack.pin_tooltip(rifle_note());

    press(&mut stack, Key::ArrowRight);
    let docked = cards(&stack);

    assert_eq!(docked.len(), 2, "{docked:?}");
    let (pin, short) = (&docked[0], &docked[1]);
    let column_height = before.panel.max[1] - column_top;
    assert!(
        (height(short.panel) - column_height / 2.0).abs() < 40.0,
        "half the column, {} of {column_height}",
        height(short.panel)
    );
    assert!(
        height(pin.panel) >= column_height / 2.0 - 40.0,
        "the pin keeps the other half: {:?}",
        pin.panel
    );
    assert_eq!(lines(pin), PINNED_LINES);
    let last = short.texts.last().expect("the short card shows text");
    assert!(
        last.text.ends_with('…'),
        "a card that is too long ends in an ellipsis: {:?}",
        last.text
    );
}

#[test]
fn a_covered_focused_row_still_takes_enter_and_opens_its_actions_in_the_window() {
    let mut stack = screen();
    let column_top = header_y(&stack, "Pack").expect("the pack's title");
    stack.pin_tooltip(rifle_note());
    let card = only_card(&stack).panel;
    let covered = !shows(&stack, "Rifle");

    press(&mut stack, Key::ArrowDown);
    press(&mut stack, Key::Space);
    let open = stack.tooltips(SIZE, &ten);
    let panel = open
        .iter()
        .find(|paint| paint.role == PaintRole::ActionPanel)
        .map(|paint| (paint.panel, lines(paint).join(",")))
        .expect("the action list is drawn");
    press(&mut stack, Key::Enter);
    let events = quiet(stack.take_events());

    assert!(covered, "the focused row is under the pin");
    assert_eq!(panel.1, "Unload");
    assert!(
        panel.0.min[0] >= 0.0
            && panel.0.max[0] <= SIZE[0]
            && panel.0.min[1] >= 0.0
            && panel.0.max[1] <= SIZE[1],
        "in the window: {:?}",
        panel.0
    );
    assert!(
        disjoint_across(panel.0, card),
        "beside the column: {:?} and {card:?}",
        panel.0
    );
    assert!(
        panel.0.min[1] <= column_top + 64.0,
        "beside the column's top: {:?} for a column at {column_top}",
        panel.0
    );
    assert_eq!(
        events,
        [action_picked(UNLOAD, 1, 1, None)],
        "Down did nothing, so Rifle's action is the one picked"
    );
}

#[test]
fn a_press_on_the_expanded_card_reaches_no_slot_beneath() {
    let mut stack = screen();
    let medkit = stack
        .texts(SIZE)
        .iter()
        .find(|text| text.text == "Medkit")
        .map(|text| [text.offset[0] + 20.0, y_of(text)])
        .expect("the row");
    stack.pin_tooltip(rifle_note());
    let card = only_card(&stack).panel;
    stack.take_events();

    stack.hover(medkit, SIZE);
    stack.click(medkit, SIZE, false);
    stack.left_release(medkit, SIZE);
    stack.right_click(medkit, SIZE);
    let events = stack.take_events();
    press(&mut stack, Key::Space);
    press(&mut stack, Key::Enter);
    let picked = quiet(stack.take_events());

    assert!(
        card.min[0] < medkit[0]
            && medkit[0] < card.max[0]
            && card.min[1] < medkit[1]
            && medkit[1] < card.max[1],
        "the card is over Medkit: {card:?} over {medkit:?}"
    );
    assert_eq!(events, [], "the card swallows the press");
    assert_eq!(
        picked,
        [action_picked(UNLOAD, 1, 1, None)],
        "the focus stayed on Rifle"
    );
}

#[test]
fn popup_reports_the_pin_before_the_compared_tooltip() {
    let mut stack = screen();
    let compared_alone = {
        let mut other = screen();
        press(&mut other, Key::ArrowRight);
        other.popup()
    };

    stack.pin_tooltip(rifle_note());
    press(&mut stack, Key::ArrowRight);
    let both = (
        stack.popup(),
        beside(&stack)
            .iter()
            .map(|paint| lines(paint).join(","))
            .collect::<Vec<_>>(),
    );
    stack.unpin_tooltip();
    let unpinned = stack.popup();

    assert_eq!(compared_alone, Some(Popup::Compared));
    assert_eq!(
        both,
        (Some(Popup::Pinned), vec!["Worn,Gauze".to_owned()]),
        "the pin and the compared tooltip both show, and the pin is reported"
    );
    assert_eq!(unpinned, Some(Popup::Compared));
}

fn two_columns() -> Vec<Column> {
    vec![column(vec![part(1), details()]), column(vec![part(2)])]
}

/// The pack of 40 rows `r00`.. (items 1..) and the crate, the card under the pack.
fn long_pack() -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(super::ItemLists {
        frame: Some(Frame {
            columns: two_columns(),
            ..Frame::default()
        }),
        ..lists_of(vec![
            list(1, "Pack", super::fixtures::rows_named("r", 40, 1)),
            list(2, "Crate", vec![bandage("Stops bleeding.")]),
        ])
    });
    stack
}

fn row_state(stack: &MenuStack<u32>) -> (Vec<crate::text::ScreenText>, String) {
    (stack.texts(SIZE), focused_labels(stack))
}

#[test]
fn a_column_shorter_than_its_header_and_short_card_paints_no_inverted_rect() {
    let long = vec!["A line of the tooltip."; 40].join("\n");
    for size in [
        [300.0, 120.0],
        [300.0, 60.0],
        [100.0, 40.0],
        [1280.0, 200.0],
    ] {
        let mut stack = screen_with(&long, two_columns());
        stack.pin_tooltip(rifle_note());
        press(&mut stack, Key::ArrowRight);

        let paints = stack.tooltips(size, &ten);
        stack.texts(size);
        let wells: Vec<Rect> = stack
            .backing(size)
            .expect("a framed screen paints wells")
            .iter()
            .skip(1)
            .map(|fill| fill.rect)
            .collect();

        let well = wells[0];
        for paint in &paints {
            let panel = paint.panel;
            assert!(
                panel.min[0] <= panel.max[0] && panel.min[1] <= panel.max[1],
                "{size:?}: inverted {panel:?}"
            );
            if paint.role == PaintRole::Well && height(panel) > 0.0 {
                assert!(
                    panel.min[1] >= well.min[1] - EPSILON && panel.max[1] <= well.max[1] + EPSILON,
                    "{size:?}: {panel:?} leaves the column {well:?}"
                );
            }
        }
    }
}

#[test]
fn a_pin_with_no_line_covers_nothing_and_the_arrows_behave_as_before() {
    let mut control = screen();
    let mut stack = screen();
    let empty = Pin {
        caption: None,
        tooltip: crate::tooltip::Tooltip::default(),
        ..rifle_note()
    };

    stack.pin_tooltip(empty);
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for key in [Key::ArrowRight, Key::ArrowLeft, Key::ArrowDown] {
        press(&mut stack, key);
        press(&mut control, key);
        seen.push(focused_labels(&stack));
        expected.push(focused_labels(&control));
    }

    assert_eq!(seen, expected);
    assert!(shows(&stack, "Rifle") && shows(&stack, "Medkit"));
    assert!(header_y(&stack, "Pack").is_some());
    assert_eq!(cards(&stack), cards(&control));
    assert_eq!(stack.popup(), control.popup());
}

#[test]
fn pinning_and_unpinning_keeps_a_covered_lists_scroll_and_focus() {
    let mut stack = long_pack();
    stack.scroll(5.0, [0.0, 0.0], SIZE);
    for _ in 0..3 {
        press(&mut stack, Key::ArrowDown);
    }
    let before = row_state(&stack);

    stack.pin_tooltip(pin_on(1, 1));
    stack.tooltips(SIZE, &ten);
    stack.scroll(7.0, [0.0, 0.0], SIZE);
    press(&mut stack, Key::ArrowDown);
    press(&mut stack, Key::ArrowUp);
    stack.unpin_tooltip();
    let after = row_state(&stack);

    assert!(!before.1.is_empty(), "a row is focused");
    assert_eq!(after, before);
}

#[test]
fn the_wheel_and_presses_over_the_expanded_card_or_a_covered_lists_old_place_do_nothing() {
    let mut stack = long_pack();
    let before = row_state(&stack);
    let old_row = stack
        .texts(SIZE)
        .iter()
        .find(|text| text.text == "r05")
        .map(|text| [text.offset[0] + 20.0, y_of(text)])
        .expect("a row");
    stack.pin_tooltip(pin_on(1, 1));

    stack.scroll(5.0, old_row, SIZE);
    stack.click(old_row, SIZE, false);
    stack.left_release(old_row, SIZE);
    let unpainted = stack.take_events();
    let card = only_card(&stack).panel;
    let middle = [
        (card.min[0] + card.max[0]) / 2.0,
        (card.min[1] + card.max[1]) / 2.0,
    ];
    stack.scroll(5.0, middle, SIZE);
    stack.scroll(-9.0, old_row, SIZE);
    stack.click(old_row, SIZE, false);
    stack.left_release(old_row, SIZE);
    let painted = stack.take_events();
    stack.unpin_tooltip();

    assert!(
        unpainted
            .iter()
            .all(|event| matches!(event, MenuEvent::PressedEmpty { .. })),
        "before the card is painted nothing beneath is hit: {unpainted:?}"
    );
    assert_eq!(painted, [], "the painted card swallows the press");
    assert_eq!(row_state(&stack), before, "no scroll, no focus change");
}

#[test]
fn a_pin_whose_list_is_not_on_the_screen_leaves_it_as_it_was() {
    let control = screen();
    let mut missing = screen();
    let mut gone = screen();

    missing.pin_tooltip(pin_on(1, 99));
    gone.pin_tooltip(rifle_note());
    gone.set_lists(super::ItemLists {
        frame: Some(Frame {
            columns: two_columns(),
            ..Frame::default()
        }),
        ..lists_of(vec![list(2, "Crate", vec![bandage("Stops bleeding.")])])
    });

    assert_eq!(cards(&missing), cards(&control));
    assert_eq!(missing.popup(), control.popup());
    assert!(shows(&missing, "Rifle") && header_y(&missing, "Pack").is_some());
    let on_bandage = cards(&gone);
    assert_eq!(on_bandage.len(), 1);
    assert_eq!(lines(&on_bandage[0]), ["Stops bleeding."]);
    assert!(shows(&gone, "Bandage"));
    assert_eq!(gone.popup(), Some(Popup::Compared));
}

#[test]
fn a_pin_with_the_focus_on_a_row_with_no_tooltip_has_the_whole_column() {
    let mut stack = screen();
    press(&mut stack, Key::ArrowRight);
    press(&mut stack, Key::ArrowDown);
    let before = only_card(&stack);

    stack.pin_tooltip(rifle_note());
    let pinned = cards(&stack);

    assert_eq!(focused_labels(&stack), "Stone");
    assert_eq!(pinned.len(), 1, "no short card: {pinned:?}");
    assert_eq!(lines(&pinned[0]), PINNED_LINES);
    assert!(pinned[0].panel.min[1] < before.panel.min[1] - EPSILON);
    assert!((pinned[0].panel.max[1] - before.panel.max[1]).abs() < EPSILON);
}

/// "Gear" (list 1, a slots panel with Long gun 1 and Armor full) in the card's column, "Ground"
/// (list 3, one rows item) beside it. The focus starts on Gear's Helmet slot.
fn gear_and_ground() -> MenuStack<u32> {
    use super::fixtures::{gear_parts, in_slot, slots_list, unequip};

    let long_gun = ListRow {
        tooltip: Some("Short barrel.".into()),
        actions: vec![unequip()],
        ..in_slot("Long gun 1", 32, 2)
    };
    let mut stack = MenuStack::new();
    stack.push_lists(super::ItemLists {
        frame: Some(Frame {
            columns: vec![column(vec![part(1), details()]), column(vec![part(3)])],
            ..Frame::default()
        }),
        ..lists_of(vec![
            slots_list(
                1,
                "Gear",
                gear_parts(),
                vec![long_gun, in_slot("Armor", 33, 3)],
            ),
            list(3, "Ground", vec![row("Stone", None, None, 6)]),
        ])
    });
    stack
}

fn long_gun_pin() -> Pin<u32> {
    pin_on(32, 1)
}

#[test]
fn left_and_right_on_a_covered_slots_panel_leave_it_without_moving_its_focus() {
    let mut stack = gear_and_ground();
    press(&mut stack, Key::ArrowDown);
    press(&mut stack, Key::ArrowLeft);
    let focused_slot = super::fixtures::focused_cells(&stack);
    stack.pin_tooltip(long_gun_pin());
    stack.tooltips(SIZE, &ten);

    press(&mut stack, Key::Space);
    press(&mut stack, Key::Enter);
    let picked = quiet(stack.take_events());
    press(&mut stack, Key::ArrowRight);
    let right = focused_labels(&stack);
    press(&mut stack, Key::ArrowLeft);
    let left = focused_labels(&stack);
    stack.unpin_tooltip();
    press(&mut stack, Key::ArrowLeft);
    let back = super::fixtures::focused_cells(&stack);

    assert_eq!(focused_slot, ["Long gun 1"]);
    assert_eq!(
        picked,
        [action_picked(super::fixtures::UNEQUIP, 32, 1, None)],
        "Enter still acts on the covered row"
    );
    assert_eq!(right, "Stone", "Right leaves the covered panel");
    assert_eq!(left, "Stone", "the only visible column");
    assert_eq!(back, ["Long gun 1"], "the covered panel kept its focus");
}

fn inventory_and_ground() -> MenuStack<u32> {
    use super::fixtures::{gcell, grid_list, on_grid};

    let mut stack = MenuStack::new();
    stack.push_lists(super::ItemLists {
        frame: Some(Frame {
            columns: vec![column(vec![part(1), details()]), column(vec![part(3)])],
            ..Frame::default()
        }),
        ..lists_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![
                    ListRow {
                        tooltip: Some("Semi-auto.".into()),
                        ..on_grid("Rifle", 1, gcell(0, 0, 2, 1))
                    },
                    on_grid("Medkit", 2, gcell(3, 0, 1, 1)),
                ],
            ),
            list(3, "Ground", vec![row("Stone", None, None, 6)]),
        ])
    });
    stack
}

#[test]
fn left_and_right_on_a_covered_grid_leave_it_whether_or_not_an_item_is_held() {
    let mut idle = inventory_and_ground();
    let mut held = inventory_and_ground();
    press(&mut held, Key::Enter);
    let holding = held.lists_holding();
    idle.pin_tooltip(pin_on(1, 1));
    held.pin_tooltip(pin_on(1, 1));
    idle.tooltips(SIZE, &ten);
    held.tooltips(SIZE, &ten);

    press(&mut idle, Key::ArrowRight);
    press(&mut held, Key::ArrowRight);
    let after = (focused_labels(&idle), focused_labels(&held));
    idle.unpin_tooltip();
    press(&mut idle, Key::ArrowLeft);
    let back = super::fixtures::focused_cells(&idle);

    assert!(holding, "the item is held");
    assert_eq!(after, ("Stone".to_owned(), "Stone".to_owned()));
    assert_eq!(back, ["Rifle"], "the covered grid kept its focus");
}

#[test]
fn a_press_on_the_header_the_rule_gap_or_the_short_card_is_swallowed_by_the_card() {
    let mut stack = screen();
    stack.pin_tooltip(rifle_note());
    press(&mut stack, Key::ArrowRight);
    let docked = cards(&stack);
    let header = [
        card_left(&stack) + 20.0,
        header_y(&stack, "Details").expect("the header"),
    ];
    let gap = [
        card_left(&stack) + 20.0,
        (docked[0].panel.max[1] + docked[1].panel.min[1]) / 2.0,
    ];
    let short = [
        card_left(&stack) + 20.0,
        (docked[1].panel.min[1] + docked[1].panel.max[1]) / 2.0,
    ];

    stack.take_events();
    let mut seen = Vec::new();
    for point in [header, gap, short] {
        stack.hover(point, SIZE);
        stack.click(point, SIZE, false);
        stack.left_release(point, SIZE);
        stack.right_click(point, SIZE);
        seen.push(stack.take_events());
    }

    assert_eq!(docked.len(), 2);
    assert_eq!(seen, [vec![], vec![], vec![]]);
    assert_eq!(focused_labels(&stack), "Bandage", "the focus stayed");
    assert_eq!(stack.popup(), Some(Popup::Pinned), "nothing folded");
}

#[test]
fn with_every_list_covered_left_and_right_keep_the_focus_and_enter_still_acts() {
    let mut stack = screen_with(
        "Stops bleeding.",
        vec![column(vec![part(1), part(2), details()])],
    );
    stack.pin_tooltip(rifle_note());
    stack.tooltips(SIZE, &ten);

    for key in [Key::ArrowRight, Key::ArrowLeft, Key::ArrowRight] {
        press(&mut stack, key);
    }
    press(&mut stack, Key::Space);
    press(&mut stack, Key::Enter);
    let picked = quiet(stack.take_events());

    assert!(!shows(&stack, "Rifle") && !shows(&stack, "Bandage"));
    assert_eq!(picked, [action_picked(UNLOAD, 1, 1, None)]);
}
