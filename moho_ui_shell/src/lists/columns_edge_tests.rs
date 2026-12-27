//! Edge cases of columns: no lists, exact fits of the card, repeated and empty columns, a window
//! far too small, the rule above the card and a screen whose columns change under the focus.

use moho_input::key::Key;

use super::fixtures::{
    SIZE, focused_labels, gcell, gear_parts, grid_list, list, lists_of, on_grid, press,
    pressed_empty, row, slots_list,
};
use super::{Column, ColumnPart, Frame, Header, ItemList, ItemLists, ListId, Rect};
use crate::menu::MenuStack;
use crate::paint_role::PaintRole;
use crate::tooltip::TooltipPaint;

const EPSILON: f32 = 0.01;
const ARROWS: [Key; 4] = [
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::ArrowUp,
    Key::ArrowDown,
];

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

/// 9 points a character: 36 characters are exactly the card's 324 points.
fn nine(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 9.0
}

fn data(lists: Vec<ItemList<u32>>, columns: Vec<Column>) -> ItemLists<u32> {
    ItemLists {
        frame: Some(Frame {
            columns,
            ..Frame::default()
        }),
        ..lists_of(lists)
    }
}

fn framed(lists: Vec<ItemList<u32>>, columns: Vec<Column>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(data(lists, columns));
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

fn named(id: u32, label: &str) -> ItemList<u32> {
    list(id, label, vec![row(label, None, None, id)])
}

fn wells(stack: &MenuStack<u32>, size: [f32; 2]) -> Vec<Rect> {
    stack
        .backing(size)
        .expect("a framed screen has a backing")
        .iter()
        .skip(1)
        .map(|fill| fill.rect)
        .collect()
}

fn card_with(stack: &MenuStack<u32>, measure: &dyn Fn(&str, f32) -> f32) -> TooltipPaint {
    let mut paints = stack.tooltips(SIZE, measure);
    assert_eq!(paints.len(), 1, "only the card: {paints:?}");
    paints.remove(0)
}

fn texts_of(paint: &TooltipPaint) -> Vec<&str> {
    paint.texts.iter().map(|text| text.text.as_str()).collect()
}

/// A screen with one list whose one row says `tip`, and a card.
fn saying(tip: &str) -> MenuStack<u32> {
    framed(
        vec![list(1, "Pack", vec![row("Item", None, Some(tip), 1)])],
        vec![column(vec![part(1), details()])],
    )
}

fn finite(rect: Rect) -> bool {
    rect.min.iter().chain(&rect.max).all(|v| v.is_finite())
}

#[test]
fn a_screen_with_a_card_and_no_lists_draws_the_empty_card_and_survives_input() {
    let mut stack = framed(vec![], vec![column(vec![details()])]);
    stack.take_events();

    for key in ARROWS
        .into_iter()
        .chain([Key::Enter, Key::Space, Key::Escape])
    {
        press(&mut stack, key);
    }
    stack.hover([640.0, 360.0], SIZE);
    stack.scroll(3.0, [640.0, 360.0], SIZE);
    stack.right_click([640.0, 360.0], SIZE);
    stack.take_events();
    stack.click([640.0, 360.0], SIZE, false);
    let events = stack.take_events();
    let card = card_with(&stack, &ten);
    let _ = (
        stack.texts(SIZE),
        stack.cells(SIZE),
        stack.visible_rows(SIZE),
    );

    assert_eq!(texts_of(&card), Vec::<&str>::new());
    assert!(
        card.panel.max[1] > card.panel.min[1],
        "the card has a height"
    );
    assert_eq!(wells(&stack, SIZE).len(), 1);
    assert_eq!(
        events,
        [pressed_empty(None)],
        "the card is outside every list"
    );
    assert_eq!(stack.popup(), None);
}

#[test]
fn lines_that_exactly_fit_the_card_all_show_and_one_more_ends_in_an_ellipsis() {
    let probe = card_with(&saying("x"), &ten).panel;
    let room = ((probe.max[1] - probe.min[1]) / 20.0).floor() as usize;
    let lines = |count: usize| -> Vec<String> { (0..count).map(|at| format!("l{at}")).collect() };
    let shown = |count: usize| {
        let stack = saying(&lines(count).join("\n"));
        card_with(&stack, &ten)
            .texts
            .into_iter()
            .map(|text| text.text)
            .collect::<Vec<_>>()
    };

    let fits = shown(room);
    let over = shown(room + 1);

    assert!(room > 2, "the card holds some lines: {room}");
    assert_eq!(fits, lines(room), "every line, and no ellipsis");
    assert_eq!(over.len(), room);
    assert_eq!(over.last().map(String::as_str), Some("…"));
    assert_eq!(over[..room - 1], lines(room)[..room - 1]);
}

#[test]
fn a_line_as_wide_as_the_card_is_whole_and_one_character_wider_is_cut_to_fit() {
    let exact = "x".repeat(36);
    let wider = "x".repeat(37);

    let whole = card_with(&saying(&exact), &nine);
    let cut = card_with(&saying(&wider), &nine);

    let width = whole.panel.max[0] - whole.panel.min[0];
    assert_eq!(width, 324.0);
    assert_eq!(texts_of(&whole), [exact.as_str()]);
    assert_eq!(cut.texts.len(), 1);
    let shown = &cut.texts[0].text;
    assert!(
        shown.ends_with('…') && shown.starts_with("xxx"),
        "{shown:?}"
    );
    assert!(nine(shown, 14.0) <= width, "{shown:?} fits");
}

#[test]
fn a_list_named_in_two_columns_draws_in_the_first_and_the_emptied_column_is_skipped() {
    let mut stack = framed(
        vec![named(1, "one"), named(2, "two"), named(3, "three")],
        vec![
            column(vec![part(1)]),
            column(vec![part(1)]),
            column(vec![part(2)]),
        ],
    );
    let mut seen = vec![focused_labels(&stack)];

    for _ in 0..4 {
        press(&mut stack, Key::ArrowRight);
        seen.push(focused_labels(&stack));
    }

    assert_eq!(
        wells(&stack, SIZE).len(),
        3,
        "one, two and the unnamed three"
    );
    assert_eq!(seen, ["one", "two", "three", "one", "two"]);
}

#[test]
fn an_empty_column_between_two_is_not_drawn_and_left_and_right_step_over_it() {
    let mut stack = framed(
        vec![named(1, "one"), named(2, "two")],
        vec![column(vec![part(1)]), column(vec![]), column(vec![part(2)])],
    );

    press(&mut stack, Key::ArrowRight);
    let right = focused_labels(&stack);
    press(&mut stack, Key::ArrowLeft);
    let left = focused_labels(&stack);

    assert_eq!(wells(&stack, SIZE).len(), 2);
    assert_eq!((right.as_str(), left.as_str()), ("two", "one"));
}

#[test]
fn a_window_far_too_small_still_lays_out_finite_parts_that_do_not_overlap() {
    let small = [200.0, 100.0];
    let mut stack = framed(
        vec![
            slots_list(1, "Gear", gear_parts(), vec![]),
            grid_list(2, "Pack", 3, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
        ],
        vec![column(vec![part(1), part(2), details()])],
    );
    for key in ARROWS {
        press(&mut stack, key);
    }

    let rows = stack.visible_rows(small);
    let fills = stack.backing_and_look(small).expect("a framed screen");
    let card = stack.tooltips(small, &ten);
    let texts = stack.texts(small);
    let cells = stack.cells(small);

    assert_eq!(card.len(), 1);
    let mut parts: Vec<Rect> = rows
        .chunks(2)
        .map(|pair| Rect {
            min: [
                pair[0].min[0].min(pair[1].min[0]),
                pair[0].min[1].min(pair[1].min[1]),
            ],
            max: [
                pair[0].max[0].max(pair[1].max[0]),
                pair[0].max[1].max(pair[1].max[1]),
            ],
        })
        .collect();
    parts.push(card[0].panel);
    let every_rect = parts
        .iter()
        .copied()
        .chain(rows.iter().copied())
        .chain(fills.iter().map(|fill| fill.rect))
        .chain(cells.iter().map(|cell| cell.rect));
    for rect in every_rect {
        assert!(finite(rect), "{rect:?} is not finite");
        assert!(
            rect.max[0] >= rect.min[0] && rect.max[1] >= rect.min[1],
            "{rect:?} has a negative size"
        );
    }
    assert!(texts.iter().all(|t| t.offset.iter().all(|v| v.is_finite())));
    for (above, below) in parts.iter().zip(parts.iter().skip(1)) {
        assert!(
            above.max[1] <= below.min[1] + EPSILON,
            "{above:?} runs into {below:?}"
        );
    }
}

/// The 1-point rules among what a framed screen paints over its wells.
fn rules(stack: &MenuStack<u32>) -> Vec<Rect> {
    let line = PaintRole::GridLine.default_color();
    stack
        .grid_look(SIZE)
        .expect("a framed screen")
        .into_iter()
        .filter(|fill| fill.color == line)
        .map(|fill| fill.rect)
        .collect()
}

#[test]
fn a_card_with_nothing_above_has_no_rule_and_one_with_a_part_above_has_exactly_one() {
    let first = framed(
        vec![named(1, "one")],
        vec![column(vec![details(), part(1)])],
    );
    let second = framed(
        vec![named(1, "one")],
        vec![column(vec![part(1), details()])],
    );

    let none = rules(&first);
    let one = rules(&second);
    let card = card_with(&second, &ten).panel;

    assert_eq!(none, []);
    assert_eq!(one.len(), 1, "{one:?}");
    let rule = one[0];
    assert!(
        (rule.max[1] - rule.min[1] - 1.0).abs() < EPSILON,
        "1 point tall: {rule:?}"
    );
    assert!(
        (rule.min[0] - card.min[0]).abs() < EPSILON && (rule.max[0] - card.max[0]).abs() < EPSILON,
        "across the card: {rule:?} over {card:?}"
    );
    assert!(rule.max[1] <= card.min[1] + EPSILON, "above the card");
}

#[test]
fn columns_shrinking_under_the_focus_leave_it_on_a_list_that_is_there() {
    let three = || vec![named(1, "one"), named(2, "two"), named(3, "three")];
    let apart = || {
        vec![
            column(vec![part(1)]),
            column(vec![part(2)]),
            column(vec![part(3)]),
        ]
    };
    let mut gone = framed(three(), apart());
    let mut together = framed(three(), apart());
    presses_right(&mut gone, 2);
    presses_right(&mut together, 2);

    gone.set_lists(data(
        vec![named(1, "one"), named(2, "two")],
        vec![column(vec![part(1)]), column(vec![part(2)])],
    ));
    together.set_lists(data(three(), vec![column(vec![part(1), part(2), part(3)])]));

    for stack in [&mut gone, &mut together] {
        let at = focused_labels(stack);
        assert!(
            ["one", "two", "three"].contains(&at.as_str()),
            "the focus is on a list: {at:?}"
        );
        for key in ARROWS {
            press(stack, key);
            assert_eq!(
                focused_labels(stack).split(',').count(),
                1,
                "exactly one focused row after {key:?}"
            );
        }
    }
}

fn presses_right(stack: &mut MenuStack<u32>, times: usize) {
    for _ in 0..times {
        press(stack, Key::ArrowRight);
    }
}
