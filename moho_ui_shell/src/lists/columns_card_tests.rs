//! What the Details card draws for value and bar lines, how it measures them, and what a press
//! on it does.

use std::cell::Cell;

use super::fixtures::{SIZE, focused_labels, list, lists_of, pressed_empty, row};
use super::{Column, ColumnPart, Frame, Header, ItemLists, ListId, ListRow, Rect};
use crate::menu::MenuStack;
use crate::text::ScreenText;
use crate::tooltip::{Fraction, NamedValue, StatBar, Tooltip, TooltipPaint, TooltipPart};

const EPSILON: f32 = 0.01;
const BAR_TRACK: f32 = 120.0;
const GAP: f32 = 8.0;
const PAIR_GAP: f32 = 16.0;

/// 10 points a character at any size.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

/// Half the text size a character: 7 points at the card's 14, 9 at a tooltip's 18.
fn scaled(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size / 2.0
}

fn card_stack(tooltip: Tooltip) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(Frame {
            columns: vec![Column {
                parts: vec![
                    ColumnPart::List(ListId(1)),
                    ColumnPart::Details(Header::from("Details")),
                ],
            }],
            ..Frame::default()
        }),
        ..lists_of(vec![list(
            1,
            "Pack",
            vec![ListRow {
                tooltip: Some(tooltip),
                ..row("Item", None, None, 1)
            }],
        )])
    });
    stack
}

fn card_of(stack: &MenuStack<u32>, measure: &dyn Fn(&str, f32) -> f32) -> TooltipPaint {
    let mut paints = stack.tooltips(SIZE, measure);
    assert_eq!(paints.len(), 1, "only the card: {paints:?}");
    paints.remove(0)
}

fn pairs(items: &[(&str, &str)]) -> TooltipPart {
    TooltipPart::Values(
        items
            .iter()
            .map(|(name, value)| NamedValue {
                name: (*name).to_owned(),
                value: (*value).to_owned(),
            })
            .collect(),
    )
}

fn bar(label: &str, text: Option<&str>) -> TooltipPart {
    TooltipPart::Bar(StatBar {
        label: label.to_owned(),
        value: Fraction::new(0.5).expect("a fraction"),
        text: text.map(str::to_owned),
        ..StatBar::default()
    })
}

fn inside(rect: Rect, body: Rect) -> bool {
    rect.min[0] >= body.min[0] - EPSILON && rect.max[0] <= body.max[0] + EPSILON
}

fn assert_texts_inside(card: &TooltipPaint, measure: &dyn Fn(&str, f32) -> f32) {
    for text in &card.texts {
        let left = text.offset[0];
        let span = Rect {
            min: [left, 0.0],
            max: [left + measure(&text.text, text.size), 0.0],
        };
        assert!(inside(span, card.panel), "{text:?} leaves {:?}", card.panel);
    }
}

fn find<'a>(card: &'a TooltipPaint, text: &str) -> &'a ScreenText {
    card.texts
        .iter()
        .find(|shown| shown.text == text)
        .unwrap_or_else(|| panic!("no {text:?} in {:?}", card.texts))
}

#[test]
fn a_values_line_wider_than_the_card_is_cut_to_stay_inside_it() {
    let tip = Tooltip {
        parts: vec![pairs(&[
            ("Damage", "34"),
            ("Range", "120 m"),
            ("Weight", "4.2 kg"),
        ])],
    };
    let stack = card_stack(tip);

    let card = card_of(&stack, &ten);

    assert_eq!(find(&card, "Damage").offset[0], card.panel.min[0]);
    assert_texts_inside(&card, &ten);
}

#[test]
fn a_values_line_that_loses_pairs_ends_its_last_value_with_an_ellipsis() {
    let tip = Tooltip {
        parts: vec![pairs(&[
            ("Damage", "34"),
            ("Range", "120 m"),
            ("Weight", "4.2 kg"),
        ])],
    };
    let stack = card_stack(tip);

    let card = card_of(&stack, &ten);

    let last = &card.texts.last().expect("the card shows text").text;
    assert!(last.ends_with('…'), "last text {last:?} has no ellipsis");
    assert_texts_inside(&card, &ten);
}

#[test]
fn a_values_line_that_fits_has_no_ellipsis() {
    let tip = Tooltip {
        parts: vec![pairs(&[("Damage", "34"), ("Range", "120 m")])],
    };
    let stack = card_stack(tip);

    let card = card_of(&stack, &ten);

    assert!(
        card.texts.iter().all(|shown| !shown.text.contains('…')),
        "unexpected ellipsis in {:?}",
        card.texts
    );
}

#[test]
fn a_bar_with_a_long_label_is_cut_to_stay_inside_the_card() {
    let tip = Tooltip {
        parts: vec![bar(
            "A very long label indeed for this one bar",
            Some("78 %"),
        )],
    };
    let stack = card_stack(tip);

    let card = card_of(&stack, &ten);

    assert_texts_inside(&card, &ten);
    assert_eq!(card.bars.len(), 1);
    let bar = &card.bars[0];
    for fill in bar.fills() {
        assert!(
            inside(fill.rect, card.panel),
            "{:?} leaves the card",
            fill.rect
        );
    }
    let label = &card.texts[0].text;
    assert!(
        label.starts_with("A very") && label.ends_with('…'),
        "{label:?}"
    );
}

#[test]
fn values_and_bars_are_laid_out_from_widths_measured_at_the_cards_size() {
    let tip = Tooltip {
        parts: vec![pairs(&[("A", "1"), ("B", "2")]), bar("Dmg", None)],
    };
    let stack = card_stack(tip);

    let card = card_of(&stack, &scaled);

    let left = card.panel.min[0];
    // At 14 points a character is 7 wide: a name, its gap, a value and the pair gap.
    assert_eq!(find(&card, "1").offset[0], left + 7.0 + GAP);
    assert_eq!(
        find(&card, "B").offset[0],
        left + 7.0 + GAP + 7.0 + PAIR_GAP
    );
    assert_eq!(
        find(&card, "2").offset[0],
        left + 7.0 + GAP + 7.0 + PAIR_GAP + 7.0 + GAP
    );
    let track = card.bars[0].track.rect;
    assert_eq!(track.min[0], left + 21.0 + GAP, "after a 3-character label");
    assert_eq!(track.max[0] - track.min[0], BAR_TRACK);
}

#[test]
fn cutting_a_very_long_line_measures_it_a_few_times_not_once_per_character() {
    let long = "x".repeat(2000);
    let stack = card_stack(Tooltip::from(long.as_str()));
    let calls = Cell::new(0usize);
    let counting = |text: &str, size: f32| {
        calls.set(calls.get() + 1);
        ten(text, size)
    };

    let card = card_of(&stack, &counting);

    let shown = &card.texts[0].text;
    assert!(
        shown.ends_with('…') && shown.chars().count() == 32,
        "{shown:?}"
    );
    assert!(calls.get() < 100, "{} measures", calls.get());
}

#[test]
fn a_press_on_the_card_with_lists_above_and_beside_is_outside_every_list() {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(Frame {
            columns: vec![
                Column {
                    parts: vec![
                        ColumnPart::List(ListId(1)),
                        ColumnPart::Details(Header::from("Details")),
                    ],
                },
                Column {
                    parts: vec![ColumnPart::List(ListId(2))],
                },
            ],
            ..Frame::default()
        }),
        ..lists_of(vec![
            list(
                1,
                "Pack",
                vec![ListRow {
                    tooltip: Some("Stops bleeding.".into()),
                    ..row("Bandage", None, None, 1)
                }],
            ),
            list(2, "Crate", vec![row("Plank", None, None, 2)]),
        ])
    });
    let row_at = stack
        .texts(SIZE)
        .iter()
        .find(|text| text.text == "Bandage")
        .map(|text| [text.offset[0] + 20.0, SIZE[1] / 2.0 + text.offset[1]])
        .expect("the row");
    stack.click(row_at, SIZE, false);
    stack.left_release(row_at, SIZE);
    stack.take_events();
    let selected = stack.selection_paint(SIZE);
    let panel = card_of(&stack, &ten).panel;
    let middle = [
        (panel.min[0] + panel.max[0]) / 2.0,
        (panel.min[1] + panel.max[1]) / 2.0,
    ];

    stack.hover(middle, SIZE);
    stack.click(middle, SIZE, false);
    stack.left_release(middle, SIZE);
    let events = stack.take_events();

    assert!(selected.is_some(), "the row was selected first");
    assert_eq!(events, [pressed_empty(None)]);
    assert_eq!(focused_labels(&stack), "Bandage", "the focus stays");
    assert_eq!(
        stack.selection_paint(SIZE),
        selected,
        "so does the selection"
    );
}
