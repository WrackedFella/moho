//! Columns of a framed screen: which part goes where, the Details card that follows the focus,
//! and the arrows between stacked lists.
//!
//! The card is read from `tooltips()` as the one paint whose panel starts where its header's title
//! starts, so that a tooltip beside a list is told apart from it. An empty card is still a paint,
//! with its panel and no texts.

use moho_input::key::Key;
use proptest::prelude::{any, prop, prop_assert, proptest};

use super::fixtures::{
    SIZE, cell_of, focused_cells, focused_labels, gcell, gear_parts, grid_list, in_slot, list,
    lists_of, marker_box, on_grid, placements, press, presses, row, rows_named, slot_part,
    slots_list, y_of,
};
use super::{
    ActionTarget, Column, ColumnPart, Frame, Header, ItemList, ItemLists, ListId, ListRow, Place,
    Popup, Rect, RowAction,
};
use crate::menu::MenuStack;
use crate::text::{Anchor, ScreenText};
use crate::tooltip::{Compared, TooltipPaint};

const EPSILON: f32 = 0.01;
const CARD_TEXT: f32 = 14.0;
const CARD_LINE: f32 = 20.0;

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn framed(lists: Vec<ItemList<u32>>, columns: Vec<Column>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(Frame {
            columns,
            ..Frame::default()
        }),
        ..lists_of(lists)
    });
    stack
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

fn tipped(label: &str, item: u32, tip: &str) -> ListRow<u32> {
    row(label, None, Some(tip), item)
}

fn lines(paint: &TooltipPaint) -> Vec<&str> {
    paint.texts.iter().map(|text| text.text.as_str()).collect()
}

/// The left edge of the card's header title, which is the card's left edge.
fn card_left(stack: &MenuStack<u32>) -> f32 {
    stack
        .headers(SIZE, &ten)
        .iter()
        .flat_map(|paint| &paint.texts)
        .find(|shown| shown.text.text == "Details")
        .map(|shown| shown.text.offset[0])
        .expect("the card's header is drawn")
}

fn is_card(paint: &TooltipPaint, left: f32) -> bool {
    (paint.panel.min[0] - left).abs() < EPSILON
}

/// The card's paint: its panel, and the texts of the focused row's tooltip on it.
fn card(stack: &MenuStack<u32>) -> TooltipPaint {
    let left = card_left(stack);
    stack
        .tooltips(SIZE, &ten)
        .into_iter()
        .find(|paint| is_card(paint, left))
        .expect("the card has a panel in the tooltips")
}

/// The tooltips drawn beside a list: every paint but the card's.
fn beside(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
    let left = card_left(stack);
    stack
        .tooltips(SIZE, &ten)
        .into_iter()
        .filter(|paint| !is_card(paint, left))
        .collect()
}

fn wells(stack: &MenuStack<u32>, size: [f32; 2]) -> Vec<Rect> {
    stack
        .backing(size)
        .expect("a framed screen paints a frame and wells")
        .iter()
        .skip(1)
        .map(|fill| fill.rect)
        .collect()
}

fn width_of(rect: Rect) -> f32 {
    rect.max[0] - rect.min[0]
}

fn texts_named<'a>(texts: &'a [ScreenText], name: &str) -> Vec<&'a ScreenText> {
    texts.iter().filter(|text| text.text == name).collect()
}

fn left_of_text(texts: &[ScreenText], name: &str) -> f32 {
    let found = texts_named(texts, name);
    assert_eq!(found.len(), 1, "{name:?} is drawn once in {texts:?}");
    found[0].offset[0]
}

#[test]
fn the_card_follows_the_focus_to_another_column_and_nothing_shows_beside_the_list() {
    let mut stack = framed(
        vec![
            slots_list(
                1,
                "Gear",
                vec![slot_part(1, (0, 0), (2, 1), "Primary (empty)")],
                vec![],
            ),
            list(
                2,
                "Pack",
                vec![
                    tipped("Rifle", 10, "Semi-auto."),
                    tipped("Bandage", 11, "Stops bleeding."),
                ],
            ),
        ],
        vec![column(vec![part(1), details()]), column(vec![part(2)])],
    );

    press(&mut stack, Key::ArrowRight);
    let on_rifle = card(&stack);
    let rifle_beside = beside(&stack);
    press(&mut stack, Key::ArrowDown);
    let on_bandage = card(&stack);
    let bandage_beside = beside(&stack);

    assert_eq!(lines(&on_rifle), ["Semi-auto."]);
    assert_eq!(lines(&on_bandage), ["Stops bleeding."]);
    assert_eq!(on_bandage.panel, on_rifle.panel, "the card stays in place");
    assert_eq!(rifle_beside, [], "no tooltip beside the list");
    assert_eq!(bandage_beside, [], "no tooltip beside the list");
    assert_eq!(stack.popup(), None);
    let text = &on_bandage.texts[0];
    assert_eq!((text.anchor, text.size), (Anchor::Left, CARD_TEXT));
    assert!(
        text.offset[0] >= on_bandage.panel.min[0] - EPSILON
            && (y_of(text) >= on_bandage.panel.min[1] && y_of(text) <= on_bandage.panel.max[1]),
        "the line is on the card: {text:?} on {:?}",
        on_bandage.panel
    );
}

#[test]
fn the_card_keeps_its_place_with_no_text_on_an_empty_slot() {
    let mut stack = framed(
        vec![slots_list(
            1,
            "Gear",
            gear_parts(),
            vec![ListRow {
                tooltip: Some("Heavy.".into()),
                ..in_slot("Vest", 10, 3)
            }],
        )],
        vec![column(vec![part(1), details()])],
    );

    let on_empty_helmet = card(&stack);
    press(&mut stack, Key::ArrowDown);
    let on_vest = card(&stack);
    press(&mut stack, Key::ArrowUp);
    let on_empty_again = card(&stack);

    assert_eq!(lines(&on_empty_helmet), Vec::<&str>::new());
    assert_eq!(lines(&on_vest), ["Heavy."]);
    assert_eq!(lines(&on_empty_again), Vec::<&str>::new());
    assert_eq!(
        on_empty_helmet.panel, on_vest.panel,
        "the card keeps its place"
    );
    assert_eq!(on_empty_again.panel, on_vest.panel);
    assert!(
        on_vest.panel.max[1] > on_vest.panel.min[1],
        "the card has a height: {:?}",
        on_vest.panel
    );
}

#[test]
fn a_compared_tooltip_goes_beside_the_item_with_a_card_on_the_screen() {
    let bandage = ListRow {
        tooltip: Some("Stops bleeding.".into()),
        compared: Some(Compared {
            caption: "Worn".to_owned(),
            tooltip: "Gauze".into(),
        }),
        ..row("Bandage", None, None, 11)
    };
    let stack = framed(
        vec![list(1, "Pack", vec![bandage])],
        vec![column(vec![part(1), details()])],
    );

    let on_the_card = card(&stack);
    let others = beside(&stack);

    assert_eq!(lines(&on_the_card), ["Stops bleeding."]);
    assert_eq!(others.len(), 1, "only the compared tooltip is beside");
    assert_eq!(lines(&others[0]), ["Worn", "Gauze"]);
    assert_eq!(stack.popup(), Some(Popup::Compared));
    let well = wells(&stack, SIZE)[0];
    let (body_left, body_right) = (well.min[0] + 18.0, well.max[0] - 18.0);
    let panel = others[0].panel;
    assert!(
        panel.max[0] <= body_left - 8.0 + EPSILON || panel.min[0] >= body_right + 8.0 - EPSILON,
        "the compared tooltip is beside the item, not over the card: {panel:?} by {body_left}..{body_right}"
    );
    let texts = stack.texts(SIZE);
    let row_y = y_of(texts.iter().find(|t| t.text == "Bandage").expect("the row"));
    assert!(
        panel.min[1] <= row_y && row_y <= panel.max[1],
        "level with the item: {panel:?} at {row_y}"
    );
}

#[test]
fn two_stacked_lists_show_in_order_and_down_and_up_cross_between_them() {
    let mut stack = framed(
        vec![
            slots_list(40, "Gear", gear_parts(), vec![]),
            grid_list(10, "Pack", 3, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
        ],
        vec![column(vec![part(40), part(10)])],
    );

    let cells = stack.cells(SIZE);
    let medkit = cell_of(&stack, "Medkit").rect;
    let long_gun = cell_of(&stack, "Long gun 1 (empty)").rect;
    presses(&mut stack, Key::ArrowDown, 2);
    let lowest_slot = focused_cells(&stack);
    press(&mut stack, Key::ArrowDown);
    let down_into_the_grid = focused_cells(&stack);
    press(&mut stack, Key::ArrowUp);
    let up_to_the_slots = focused_cells(&stack);

    assert_eq!(wells(&stack, SIZE).len(), 1, "one well for the column");
    let slot_bottom = cells
        .iter()
        .filter(|cell| cell.label.as_deref() != Some("Medkit"))
        .map(|cell| cell.rect.max[1])
        .fold(f32::MIN, f32::max);
    assert!(
        medkit.min[1] >= slot_bottom - EPSILON,
        "the grid is below the slots: {medkit:?} under {slot_bottom}"
    );
    assert!(
        (medkit.min[0] - long_gun.min[0]).abs() < EPSILON,
        "both start at the column's left: {medkit:?} and {long_gun:?}"
    );
    assert_eq!(lowest_slot, ["Backpack (empty)"]);
    assert_eq!(down_into_the_grid, ["Medkit"]);
    assert_eq!(
        up_to_the_slots,
        ["Backpack (empty)"],
        "back to the slot it left"
    );
}

#[test]
fn without_a_card_the_tooltip_sits_beside_its_item() {
    let stack = framed(
        vec![
            list(1, "Pack", vec![tipped("Rifle", 10, "Semi-auto.")]),
            list(2, "Crate", rows_named("Plank ", 1, 20)),
        ],
        vec![column(vec![part(1), part(2)])],
    );

    let texts = stack.texts(SIZE);
    let tips = stack.tooltips(SIZE, &ten);
    let headers = stack.headers(SIZE, &ten);

    let left = left_of_text(&texts, "Rifle");
    assert_eq!(
        left_of_text(&texts, "Plank 00"),
        left,
        "stacked in a column"
    );
    assert!(
        y_of(
            texts
                .iter()
                .find(|t| t.text == "Plank 00")
                .expect("the plank")
        ) > y_of(texts.iter().find(|t| t.text == "Rifle").expect("the rifle")),
        "the second list is below the first"
    );
    assert_eq!(wells(&stack, SIZE).len(), 1);
    assert_eq!(tips.len(), 1, "the row's tooltip, and no card");
    let tip = &tips[0].texts[0];
    assert_eq!(tip.text, "Semi-auto.");
    assert_eq!(
        (tip.anchor, tip.size, tip.offset[0]),
        (Anchor::Right, 18.0, left - 16.0 - SIZE[0]),
        "left of the first column, as before"
    );
    assert!(
        headers
            .iter()
            .flat_map(|paint| &paint.texts)
            .all(|shown| shown.text.text != "Details"),
        "no card header"
    );
}

#[test]
fn unknown_unnamed_and_repeated_lists_each_draw_once_or_not_at_all() {
    let one = ListRow {
        tooltip: Some("Tip one.".into()),
        ..row("one", None, None, 1)
    };
    let stack = framed(
        vec![
            list(1, "First", vec![one]),
            list(2, "Second", vec![row("two", None, None, 2)]),
            list(3, "Third", vec![row("three", None, None, 3)]),
        ],
        vec![
            column(vec![
                part(1),
                part(9),
                ColumnPart::Details(Header::from("Details")),
                ColumnPart::Details(Header::from("Other")),
            ]),
            column(vec![part(99)]),
            column(vec![part(1)]),
        ],
    );

    let texts = stack.texts(SIZE);
    let headers = stack.headers(SIZE, &ten);
    let tips = stack.tooltips(SIZE, &ten);

    for name in ["one", "two", "three", "First", "Second", "Third"] {
        assert_eq!(texts_named(&texts, name).len(), 1, "{name:?} draws once");
    }
    let (one_at, two_at, three_at) = (
        left_of_text(&texts, "one"),
        left_of_text(&texts, "two"),
        left_of_text(&texts, "three"),
    );
    assert!(
        one_at < two_at && two_at < three_at,
        "the unnamed lists follow at the right in list order: {one_at} {two_at} {three_at}"
    );
    assert_eq!(
        wells(&stack, SIZE).len(),
        3,
        "a column left with no part is not drawn"
    );
    let titles: Vec<&str> = headers
        .iter()
        .flat_map(|paint| &paint.texts)
        .map(|shown| shown.text.text.as_str())
        .collect();
    assert!(titles.contains(&"Details"), "the first card is used");
    assert!(!titles.contains(&"Other"), "a second card is not");
    assert_eq!(tips.len(), 1, "one card: {tips:?}");
    assert_eq!(lines(&tips[0]), ["Tip one."]);
}

/// The smallest rectangle holding `a` and `b`.
fn union(a: Rect, b: Rect) -> Rect {
    Rect {
        min: [a.min[0].min(b.min[0]), a.min[1].min(b.min[1])],
        max: [a.max[0].max(b.max[0]), a.max[1].max(b.max[1])],
    }
}

proptest! {
    #[test]
    fn parts_never_overlap_or_leave_their_column(
        grid_rows in prop::collection::vec(0u16..30, 1..=3),
        with_slots in any::<bool>(),
        card_at in 0usize..=4,
        height in 700.0f32..1400.0,
    ) {
        let size = [1280.0, height];
        let mut lists = Vec::new();
        if with_slots {
            lists.push(slots_list(100, "Gear", gear_parts(), vec![]));
        }
        for (at, rows) in grid_rows.iter().enumerate() {
            let cells = (0..*rows)
                .map(|r| on_grid(&format!("g{at}-{r}"), u32::from(r) + 1, gcell(0, r, 1, 1)))
                .collect();
            lists.push(grid_list(at as u32 + 1, "Pack", 3, cells));
        }
        let mut parts: Vec<ColumnPart> = lists.iter().map(|l| ColumnPart::List(l.id)).collect();
        let card_index = card_at.min(parts.len());
        parts.insert(card_index, details());
        let stack = framed(lists, vec![column(parts)]);

        let well_rects = wells(&stack, size);
        let rows = stack.visible_rows(size);
        let left = stack
            .headers(size, &ten)
            .iter()
            .flat_map(|paint| &paint.texts)
            .find(|shown| shown.text.text == "Details")
            .map(|shown| shown.text.offset[0]);
        let panel = stack
            .tooltips(size, &ten)
            .into_iter()
            .find(|paint| left.is_some_and(|left| is_card(paint, left)))
            .map(|paint| paint.panel);

        prop_assert!(well_rects.len() == 1, "one well for the column: {well_rects:?}");
        prop_assert!(panel.is_some(), "the card is drawn");
        let mut shown: Vec<Rect> = rows.chunks(2).map(|pair| union(pair[0], pair[1])).collect();
        shown.insert(card_index, panel.unwrap_or(Rect { min: [0.0; 2], max: [0.0; 2] }));
        let well = well_rects[0];
        for rect in &shown {
            prop_assert!(
                rect.min[0] >= well.min[0] - EPSILON && rect.max[0] <= well.max[0] + EPSILON,
                "{rect:?} is across the well {well:?}"
            );
            prop_assert!(
                rect.min[1] >= well.min[1] - EPSILON && rect.max[1] <= well.max[1] + EPSILON,
                "{rect:?} leaves the well {well:?}"
            );
            prop_assert!(rect.max[1] >= rect.min[1], "{rect:?} has a negative height");
        }
        for (above, below) in shown.iter().zip(shown.iter().skip(1)) {
            prop_assert!(
                above.max[1] <= below.min[1] + EPSILON,
                "{above:?} runs into {below:?}"
            );
        }
    }
}

#[test]
fn a_details_column_is_324_wide_inside_and_the_frame_fits_1280() {
    let stack = framed(
        vec![
            slots_list(
                1,
                "Gear",
                vec![slot_part(1, (0, 0), (6, 2), "Armor (empty)")],
                vec![],
            ),
            grid_list(2, "Pack", 14, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
            grid_list(3, "Crate", 5, vec![on_grid("Round", 2, gcell(0, 0, 1, 1))]),
        ],
        vec![
            column(vec![part(1), details()]),
            column(vec![part(2)]),
            column(vec![part(3)]),
        ],
    );

    let fills = stack.backing(SIZE).expect("a framed screen has a backing");
    let well_rects = wells(&stack, SIZE);
    let medkit = cell_of(&stack, "Medkit").rect;
    let round = cell_of(&stack, "Round").rect;
    let on_the_card = card(&stack);

    assert_eq!(
        (width_of(medkit), width_of(round)),
        (37.0, 37.0),
        "6 + 14 + 5 cells share what the card's width leaves"
    );
    assert_eq!(
        well_rects
            .iter()
            .map(|well| width_of(*well))
            .collect::<Vec<_>>(),
        [324.0 + 36.0, 14.0 * 37.0 + 36.0, 5.0 * 37.0 + 36.0],
        "324 inside the padding for the card's column"
    );
    assert_eq!(width_of(on_the_card.panel), 324.0, "the card fills it");
    let frame = fills[0].rect;
    assert!(
        frame.min[0] >= 16.0 - EPSILON && frame.max[0] <= SIZE[0] - 16.0 + EPSILON,
        "the frame fits the window with its margins: {frame:?}"
    );
}

#[test]
fn left_and_right_step_by_column() {
    let one_row = |id: u32, name: &str| list(id, name, vec![row(name, None, None, id)]);
    let mut stack = framed(
        vec![
            one_row(1, "a1"),
            one_row(2, "a2"),
            one_row(3, "b"),
            one_row(4, "c1"),
            one_row(5, "c2"),
        ],
        vec![
            column(vec![part(1), part(2)]),
            column(vec![part(3)]),
            column(vec![part(4), part(5)]),
        ],
    );
    let mut seen = vec![focused_labels(&stack)];

    for key in [
        Key::ArrowRight,
        Key::ArrowRight,
        Key::ArrowLeft,
        Key::ArrowLeft,
        Key::ArrowDown,
        Key::ArrowDown,
        Key::ArrowRight,
        Key::ArrowRight,
        Key::ArrowDown,
        Key::ArrowLeft,
        Key::ArrowUp,
        Key::ArrowUp,
    ] {
        press(&mut stack, key);
        seen.push(focused_labels(&stack));
    }

    assert_eq!(
        seen,
        [
            "a1", // the start
            "b",  // Right: the next column's first list
            "c1", // Right
            "b",  // Left
            "a1", // Left: the first list of the column, not the second
            "a2", // Down: nothing further in a1, so the list below
            "a2", // Down: the bottom list of the column; a rows list does not wrap
            "b",  // Right from the second list
            "c1", // Right
            "c2", // Down
            "b",  // Left from the second list: the column's first
            "b",  // Up: alone in its column it wraps onto itself
            "b",  // Up
        ]
    );
}

#[test]
fn a_held_items_marker_crosses_between_stacked_lists() {
    let stacked = || {
        let mut stack = framed(
            vec![
                grid_list(1, "Top", 3, vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))]),
                grid_list(
                    2,
                    "Bottom",
                    3,
                    vec![on_grid("Crate item", 2, gcell(0, 0, 1, 1))],
                ),
            ],
            vec![column(vec![part(1), part(2)])],
        );
        press(&mut stack, Key::Enter);
        stack
    };
    let mut down = stacked();
    let mut back = stacked();

    presses(&mut down, Key::ArrowDown, 40);
    let bottom_top = cell_of(&down, "Crate item").rect;
    let marker_down = marker_box(&down).expect("the marker is shown");
    press(&mut down, Key::Enter);
    let placed = placements(&mut down);
    presses(&mut back, Key::ArrowDown, 40);
    presses(&mut back, Key::ArrowUp, 80);
    let rifle = cell_of(&back, "» Rifle").rect;
    let marker_up = marker_box(&back).expect("the marker is shown");

    assert!(
        (marker_down.min[0] - bottom_top.min[0]).abs() < EPSILON
            && marker_down.min[1] >= bottom_top.min[1] - EPSILON,
        "Down past the top grid's last row puts the marker in the bottom grid: {marker_down:?}"
    );
    assert_eq!(placed.len(), 1);
    let (item, from, to, at) = placed[0];
    assert_eq!((item, from, to), (1, ListId(1), ListId(2)));
    assert!(
        matches!(at, Some(Place::Cell(cell)) if cell.column == 0),
        "placed at a cell of the bottom grid: {at:?}"
    );
    assert_eq!(
        marker_up, rifle,
        "Up walks the marker back to the first cell"
    );
}

/// A row with a tooltip of `text`.
fn saying(label: &str, item: u32, text: &str) -> ListRow<u32> {
    ListRow {
        tooltip: Some(text.into()),
        ..row(label, None, None, item)
    }
}

#[test]
fn a_card_too_long_ends_in_an_ellipsis_line() {
    let many_lines: Vec<String> = (0..60).map(|at| format!("line {at:02}")).collect();
    let wide = "x".repeat(80);
    let mut stack = framed(
        vec![list(
            1,
            "Pack",
            vec![
                saying("Tall", 1, &many_lines.join("\n")),
                saying("Wide", 2, &wide),
            ],
        )],
        vec![column(vec![part(1), details()])],
    );

    let tall = card(&stack);
    press(&mut stack, Key::ArrowDown);
    let wide_card = card(&stack);

    let shown = lines(&tall);
    assert!(
        shown.len() >= 2 && shown.len() < many_lines.len(),
        "{shown:?}"
    );
    assert_eq!(
        shown.last(),
        Some(&"…"),
        "the last line shown is an ellipsis"
    );
    for (at, line) in shown[..shown.len() - 1].iter().enumerate() {
        assert_eq!(*line, many_lines[at], "the lines run on from the top");
    }
    for pair in tall.texts.windows(2) {
        assert!(
            (pair[1].offset[1] - pair[0].offset[1] - CARD_LINE).abs() < EPSILON,
            "20-point lines: {pair:?}"
        );
    }
    for text in &tall.texts {
        assert_eq!((text.anchor, text.size), (Anchor::Left, CARD_TEXT));
        assert!(
            y_of(text) >= tall.panel.min[1] && y_of(text) <= tall.panel.max[1],
            "{text:?} is on the card {:?}",
            tall.panel
        );
    }
    assert_eq!(wide_card.texts.len(), 1);
    let cut = &wide_card.texts[0].text;
    assert!(cut.ends_with('…') && cut.starts_with("xxx"), "{cut:?}");
    assert!(
        ten(cut, CARD_TEXT) <= width_of(wide_card.panel) + EPSILON,
        "the cut line fits the card: {cut:?}"
    );
}

#[test]
fn hiding_tooltips_hides_the_compared_one_and_keeps_the_card() {
    let bandage = ListRow {
        tooltip: Some("Stops bleeding.".into()),
        compared: Some(Compared {
            caption: "Worn".to_owned(),
            tooltip: "Gauze".into(),
        }),
        ..row("Bandage", None, None, 11)
    };
    let mut stack = framed(
        vec![list(
            1,
            "Pack",
            vec![bandage, saying("Flask", 12, "Water.")],
        )],
        vec![column(vec![part(1), details()])],
    );

    let before = (lines(&card(&stack)).join("|"), beside(&stack).len());
    let popup_before = stack.popup();
    stack.hide_focused_tooltips();
    let after = (lines(&card(&stack)).join("|"), beside(&stack).len());
    let popup_after = stack.popup();
    press(&mut stack, Key::ArrowDown);
    press(&mut stack, Key::ArrowUp);
    let back = (lines(&card(&stack)).join("|"), beside(&stack).len());

    assert_eq!(before, ("Stops bleeding.".to_owned(), 1));
    assert_eq!(popup_before, Some(Popup::Compared));
    assert_eq!(after, ("Stops bleeding.".to_owned(), 0), "the card stays");
    assert_eq!(popup_after, None);
    assert_eq!(back, before, "the compared tooltip returns with the focus");
}

#[test]
fn the_card_stays_while_the_action_list_is_open() {
    let magazine = ListRow {
        tooltip: Some("Holds 30.".into()),
        actions: vec![RowAction {
            label: "Unload".to_owned(),
            action: 2,
            target: ActionTarget::Itself,
        }],
        ..row("Magazine", Some(2), None, 10)
    };
    let mut stack = framed(
        vec![list(1, "Pack", vec![magazine])],
        vec![column(vec![part(1), details()])],
    );

    let closed = card(&stack);
    press(&mut stack, Key::Space);
    let open_card = card(&stack);
    let open_others = beside(&stack);
    let open_popup = stack.popup();
    press(&mut stack, Key::Escape);
    press(&mut stack, Key::Enter);
    let held = card(&stack);

    assert_eq!(lines(&closed), ["Holds 30."]);
    assert_eq!(
        open_card, closed,
        "the card is the same while actions are open"
    );
    assert!(
        open_others
            .iter()
            .any(|paint| lines(paint).contains(&"Unload")),
        "the action list is drawn too: {open_others:?}"
    );
    assert_eq!(open_popup, None);
    assert_eq!(held, closed, "and while an item is held");
}
