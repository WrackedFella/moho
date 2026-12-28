//! An item's overlay: how it lays out in its cell, and that it never changes what the cell does.

use proptest::prelude::{any, prop_assert, proptest};

use super::fixtures::{
    CELL, cell_of, drag, focused_cells, gcell, grid_list, in_slot, on_grid, over_cell, placements,
    pos, slot_part, slots_list, stack_of,
};
use super::overlay::{ICON_MAX, ICON_MIN, Line, NAME_SIZE, OverlayLayout, WORDS_SIZE, layout};
use super::{CellIcon, ListId, ListRow, Overlay, Place};
use crate::image::ScreenImageId;
use crate::menu::Rect;

const EPSILON: f32 = 1e-3;

/// A line of text is as wide as half its font size a character.
fn measure(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.5
}

fn boxed(width: f32, height: f32) -> Rect {
    Rect {
        min: [100.0, 100.0],
        max: [100.0 + width, 100.0 + height],
    }
}

fn overlay(words: &str, with_icon: bool) -> Overlay {
    Overlay {
        icon: with_icon.then_some(CellIcon {
            image: ScreenImageId(1),
            role: None,
        }),
        text: words.to_owned(),
    }
}

fn width_of(rect: Rect) -> f32 {
    rect.max[0] - rect.min[0]
}

fn height_of(rect: Rect) -> f32 {
    rect.max[1] - rect.min[1]
}

fn centre_of(rect: Rect) -> [f32; 2] {
    [
        f32::midpoint(rect.min[0], rect.max[0]),
        f32::midpoint(rect.min[1], rect.max[1]),
    ]
}

fn within(outer: Rect, inner: Rect) -> bool {
    inner.min[0] >= outer.min[0] - EPSILON
        && inner.min[1] >= outer.min[1] - EPSILON
        && inner.max[0] <= outer.max[0] + EPSILON
        && inner.max[1] <= outer.max[1] + EPSILON
}

/// Whether the two rects share an area; touching edges do not.
fn overlap(a: Rect, b: Rect) -> bool {
    a.min[0] < b.max[0] - EPSILON
        && b.min[0] < a.max[0] - EPSILON
        && a.min[1] < b.max[1] - EPSILON
        && b.min[1] < a.max[1] - EPSILON
}

/// Every rect an overlay draws, in the order name, words, icon.
fn parts(laid: &OverlayLayout) -> Vec<Rect> {
    std::iter::once(laid.name.rect)
        .chain(laid.words.iter().map(|line| line.rect))
        .chain(laid.icon)
        .collect()
}

fn joined(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_name_is_one_twelve_point_line_at_the_top_and_the_words_ten_point_lines_at_the_foot() {
    let cell = boxed(120.0, 120.0);

    let laid = layout(cell, "Bandage", &overlay("Stops a bleed", true), &measure);

    assert_eq!(laid.name.text, "Bandage");
    assert_eq!(height_of(laid.name.rect), NAME_SIZE);
    assert_eq!(NAME_SIZE, 12.0);
    assert_eq!(width_of(laid.name.rect), measure("Bandage", NAME_SIZE));
    assert!(
        laid.name.rect.min[1] - cell.min[1] < 8.0,
        "the name hugs the top: {:?}",
        laid.name.rect
    );
    assert_eq!(laid.words.len(), 1, "{:?}", laid.words);
    assert_eq!(laid.words[0].text, "Stops a bleed");
    assert_eq!(WORDS_SIZE, 10.0);
    assert_eq!(height_of(laid.words[0].rect), WORDS_SIZE);
    assert!(
        cell.max[1] - laid.words[0].rect.max[1] < 8.0,
        "the words sit at the foot: {:?}",
        laid.words[0].rect
    );
    assert!(
        (centre_of(laid.words[0].rect)[0] - centre_of(cell)[0]).abs() < 0.5,
        "the words are centred: {:?}",
        laid.words[0].rect
    );
}

#[test]
fn the_icon_is_a_square_of_at_most_forty_points_centred_between_the_name_and_the_words() {
    let cell = boxed(200.0, 200.0);

    let laid = layout(cell, "Bandage", &overlay("Stops", true), &measure);

    let icon = laid.icon.expect("there is room for an icon");
    assert_eq!(ICON_MAX, 40.0);
    assert_eq!(width_of(icon), 40.0);
    assert_eq!(height_of(icon), 40.0);
    assert!(
        (centre_of(icon)[0] - centre_of(cell)[0]).abs() < 0.5,
        "centred across: {icon:?}"
    );
    let above = laid.name.rect.max[1];
    let below = laid.words[0].rect.min[1];
    assert!(icon.min[1] >= above && icon.max[1] <= below, "{icon:?}");
    assert!(
        (centre_of(icon)[1] - f32::midpoint(above, below)).abs() < 0.5,
        "centred in what is left: {icon:?} between {above} and {below}"
    );
}

#[test]
fn a_tight_cell_shrinks_the_icon_to_the_room_left() {
    let cell = boxed(60.0, 50.0);

    let laid = layout(cell, "Bandage", &overlay("Stops", true), &measure);

    let icon = laid
        .icon
        .expect("28 points are left, more than the 8 needed");
    assert_eq!(width_of(icon), height_of(icon), "{icon:?}");
    assert!(width_of(icon) >= ICON_MIN, "{icon:?}");
    assert!(
        height_of(icon) <= 50.0 - NAME_SIZE - WORDS_SIZE,
        "{icon:?} must fit between the name and the words"
    );
    assert!(icon.min[1] >= laid.name.rect.max[1] - EPSILON, "{icon:?}");
    assert!(
        icon.max[1] <= laid.words[0].rect.min[1] + EPSILON,
        "{icon:?}"
    );
}

#[test]
fn a_cell_too_small_for_the_icon_shows_the_name_and_words() {
    let small = boxed(56.0, 28.0);
    let roomy = boxed(56.0, 80.0);

    let laid = layout(small, "Bandage", &overlay("Stops", true), &measure);
    let control = layout(roomy, "Bandage", &overlay("Stops", true), &measure);

    assert_eq!(laid.icon, None, "under 8 points are left: {laid:?}");
    assert_eq!(laid.name.text, "Bandage");
    assert_eq!(joined(&laid.words), "Stops");
    for rect in parts(&laid) {
        assert!(within(small, rect), "{rect:?} leaves {small:?}");
    }
    assert!(
        control.icon.is_some(),
        "the same overlay has room in a taller cell"
    );
}

#[test]
fn an_overlay_with_no_icon_centres_its_words_in_the_room_under_the_name() {
    let cell = boxed(96.0, 96.0);

    let laid = layout(cell, "Bandage", &overlay("Stops", false), &measure);

    assert_eq!(laid.icon, None);
    assert_eq!(laid.words.len(), 1, "{:?}", laid.words);
    let room_top = laid.name.rect.max[1];
    let middle = f32::midpoint(room_top, cell.max[1]);
    let at = centre_of(laid.words[0].rect);
    assert!(
        (at[1] - middle).abs() <= 4.0,
        "the words are centred under the name: centre {} of room {room_top}..{}",
        at[1],
        cell.max[1]
    );
    assert!((at[0] - centre_of(cell)[0]).abs() < 0.5, "{at:?}");
}

#[test]
fn words_that_do_not_fit_one_line_break_at_a_space_onto_a_second() {
    let cell = boxed(100.0, 100.0);

    let laid = layout(
        cell,
        "Bandage",
        &overlay("Stops a bleed and closes", false),
        &measure,
    );

    assert_eq!(laid.words.len(), 2, "{:?}", laid.words);
    assert_eq!(laid.words[0].text, "Stops a bleed and");
    assert_eq!(laid.words[1].text, "closes");
    assert!(
        laid.words[0].rect.max[1] <= laid.words[1].rect.min[1] + EPSILON,
        "the second line is below the first: {:?}",
        laid.words
    );
}

#[test]
fn words_past_two_lines_are_cut_with_an_ellipsis() {
    let cell = boxed(100.0, 100.0);
    let words = "Stops a bleed and closes wounds fast and keeps going";

    let laid = layout(cell, "Bandage", &overlay(words, false), &measure);

    assert_eq!(laid.words.len(), 2, "{:?}", laid.words);
    assert_eq!(laid.words[0].text, "Stops a bleed and");
    assert!(
        laid.words[1].text.starts_with("closes"),
        "{:?}",
        laid.words[1]
    );
    assert!(laid.words[1].text.ends_with('…'), "{:?}", laid.words[1]);
    assert!(
        words["Stops a bleed and ".len()..]
            .starts_with(laid.words[1].text.trim_end_matches('…').trim_end()),
        "what shows is the start of the words: {:?}",
        laid.words[1]
    );
    for line in &laid.words {
        assert!(
            width_of(line.rect) <= width_of(cell),
            "{line:?} is wider than the cell"
        );
        assert!(within(cell, line.rect), "{line:?}");
    }
}

#[test]
fn a_name_wider_than_the_cell_is_cut_with_an_ellipsis() {
    let cell = boxed(60.0, 80.0);

    let laid = layout(
        cell,
        "Improvised bandage",
        &overlay("Stops", false),
        &measure,
    );

    assert!(laid.name.text.ends_with('…'), "{:?}", laid.name);
    assert!(
        "Improvised bandage".starts_with(laid.name.text.trim_end_matches('…')),
        "{:?}",
        laid.name
    );
    assert!(
        width_of(laid.name.rect) <= width_of(cell),
        "{:?}",
        laid.name
    );
    assert_eq!(
        width_of(laid.name.rect),
        measure(&laid.name.text, NAME_SIZE),
        "the rect is as wide as the text it holds"
    );
}

#[test]
fn an_overlay_with_no_words_still_shows_the_name_and_the_icon() {
    let cell = boxed(96.0, 96.0);

    let laid = layout(cell, "Bandage", &overlay("", true), &measure);

    assert_eq!(laid.name.text, "Bandage");
    assert!(laid.icon.is_some(), "{laid:?}");
    assert_eq!(joined(&laid.words), "");
}

proptest! {
    #[test]
    fn name_icon_and_words_never_overlap_or_leave_the_box(
        width in 36.0f32..300.0,
        height in 44.0f32..300.0,
        name in "[a-zA-Z ]{0,40}",
        words in "[a-zA-Z ]{0,80}",
        with_icon in any::<bool>(),
        advance in 0.3f32..0.7,
    ) {
        let cell = boxed(width, height);
        let measure = |text: &str, size: f32| text.chars().count() as f32 * size * advance;

        let laid = layout(cell, &name, &overlay(&words, with_icon), &measure);

        let rects = parts(&laid);
        for rect in &rects {
            prop_assert!(within(cell, *rect), "{rect:?} leaves {cell:?}: {laid:?}");
        }
        for (at, a) in rects.iter().enumerate() {
            for b in &rects[at + 1..] {
                prop_assert!(!overlap(*a, *b), "{a:?} overlaps {b:?}: {laid:?}");
            }
        }
        prop_assert!(laid.words.len() <= 2, "{laid:?}");
        let name_line = std::iter::once((&laid.name, NAME_SIZE));
        let word_lines = laid.words.iter().map(|line| (line, WORDS_SIZE));
        for (line, size) in name_line.chain(word_lines) {
            prop_assert!(
                (width_of(line.rect) - measure(&line.text, size)).abs() < 0.01,
                "{line:?} is not as wide as its text"
            );
        }
        if let Some(icon) = laid.icon {
            prop_assert!(with_icon, "an icon with none given: {laid:?}");
            prop_assert!((width_of(icon) - height_of(icon)).abs() < EPSILON, "{icon:?}");
            prop_assert!(width_of(icon) >= ICON_MIN - EPSILON, "{icon:?}");
            prop_assert!(width_of(icon) <= ICON_MAX + EPSILON, "{icon:?}");
        }
    }
}

/// An overlay on the first of two grids, and the same stack with none.
fn grids(overlay: Option<Overlay>) -> crate::menu::MenuStack<u32> {
    stack_of(vec![
        grid_list(
            10,
            "Inventory",
            8,
            vec![ListRow {
                overlay,
                ..on_grid("Bandage", 3, gcell(0, 0, 1, 1))
            }],
        ),
        grid_list(20, "Crate", 8, vec![on_grid("Rifle", 1, gcell(0, 0, 2, 1))]),
    ])
}

#[test]
fn an_overlaid_item_drags_and_focuses_like_any_other() {
    let on = overlay("Stops a bleed", true);
    let mut with = grids(Some(on.clone()));
    let mut without = grids(None);
    let from = over_cell(224.0, CELL, 0, 0);
    let to = over_cell(672.0, CELL, 3, 0);

    let focused_with = focused_cells(&with);
    let focused_without = focused_cells(&without);
    let carried = cell_of(&with, "Bandage").overlay;
    drag(&mut with, from, to);
    drag(&mut without, from, to);
    let moved_with = placements(&mut with);
    let moved_without = placements(&mut without);

    assert_eq!(focused_with, focused_without);
    assert_eq!(focused_with, ["Bandage"]);
    assert_eq!(
        moved_with,
        [(3, ListId(10), ListId(20), Some(Place::Cell(pos(3, 0))))]
    );
    assert_eq!(moved_with, moved_without);
    assert_eq!(carried, Some(on), "the cell's paint carries the overlay");
    assert_eq!(cell_of(&without, "Bandage").overlay, None);
}

#[test]
fn a_slots_item_shows_its_overlay() {
    let on = overlay("Stops a bleed", true);
    let stack = stack_of(vec![slots_list(
        1,
        "Gear",
        vec![
            slot_part(1, (0, 0), (1, 1), "Helmet (empty)"),
            slot_part(2, (1, 0), (1, 1), "Armor (empty)"),
            slot_part(3, (2, 0), (1, 1), "Pouch (empty)"),
        ],
        vec![
            ListRow {
                overlay: Some(on.clone()),
                ..in_slot("Helm", 1, 1)
            },
            in_slot("Vest", 2, 2),
        ],
    )]);

    assert_eq!(cell_of(&stack, "Helm").overlay, Some(on));
    assert_eq!(cell_of(&stack, "Vest").overlay, None);
    assert_eq!(cell_of(&stack, "Pouch (empty)").overlay, None);
}

#[test]
fn two_lines_of_words_that_do_not_fit_the_height_fall_back_to_one_cut_line() {
    let words = overlay("Stops a bleed and closes", true);

    for height in [28.0, 34.0, 37.0] {
        let cell = boxed(96.0, height);

        let laid = layout(cell, "Bandage", &words, &measure);

        assert_eq!(laid.name.text, "Bandage", "{height}");
        assert_eq!(laid.words.len(), 1, "{height}: {:?}", laid.words);
        assert!(laid.words[0].text.ends_with('…'), "{height}: {laid:?}");
        assert!(
            laid.words[0].text.starts_with("Stops"),
            "{height}: {laid:?}"
        );
        assert_eq!(laid.icon, None, "{height}: the icon goes first");
        for rect in parts(&laid) {
            assert!(within(cell, rect), "{height}: {rect:?}");
        }
    }
    let too_short = layout(boxed(96.0, 27.0), "Bandage", &words, &measure);
    assert_eq!(too_short.name.text, "", "not even one words line fits");
    assert_eq!(too_short.words, []);
}

fn finite(rect: Rect) -> bool {
    rect.min
        .iter()
        .chain(&rect.max)
        .all(|side| side.is_finite())
}

#[test]
fn a_box_too_small_for_any_text_lays_out_nothing_outside_it() {
    let boxes = [
        boxed(0.0, 0.0),
        boxed(1.0, 1.0),
        boxed(5.0, 5.0),
        boxed(200.0, 0.0),
        boxed(0.0, 200.0),
        boxed(200.0, 10.0),
        boxed(4.0, 200.0),
        Rect {
            min: [100.0, 100.0],
            max: [90.0, 80.0],
        },
    ];

    for cell in boxes {
        let laid = layout(cell, "Bandage", &overlay("Stops a bleed", true), &measure);

        assert_eq!(laid.icon, None, "{cell:?}");
        for rect in parts(&laid) {
            assert!(finite(rect), "{cell:?}: {rect:?}");
            assert!(
                width_of(rect) <= 0.0 && height_of(rect) <= 0.0 || within(cell, rect),
                "{cell:?}: {rect:?} is outside the box"
            );
        }
        assert!(laid.words.is_empty(), "{cell:?}: {:?}", laid.words);
        assert_eq!(laid.name.text, "", "{cell:?}");
    }
}

#[test]
fn an_overlay_with_nothing_to_show_lays_out_no_words() {
    let cell = boxed(96.0, 96.0);

    let laid = layout(cell, "", &overlay("", false), &measure);

    assert_eq!(laid.words, []);
    assert_eq!(laid.icon, None);
    assert_eq!(laid.name.text, "");
    for rect in parts(&laid) {
        assert!(finite(rect) && within(cell, rect), "{rect:?}");
    }
}

#[test]
fn a_word_longer_than_the_cell_is_cut_and_the_icon_goes_first() {
    let cell = boxed(60.0, 30.0);

    let laid = layout(
        cell,
        "Bandage",
        &overlay("Extraordinarilylongword", true),
        &measure,
    );

    assert_eq!(laid.icon, None, "{laid:?}");
    assert_eq!(laid.words.len(), 1, "{laid:?}");
    assert!(laid.words[0].text.ends_with('…'), "{:?}", laid.words[0]);
    assert!(within(cell, laid.words[0].rect), "{:?}", laid.words[0]);
}

#[test]
fn spaces_around_and_between_words_never_make_an_empty_or_padded_line() {
    let cell = boxed(100.0, 100.0);
    let cases = [
        "  a  b  ",
        "   ",
        "  Stops   a   bleed   and   closes   wounds   fast   and   keeps   going  ",
        "Stops a bleed and  ",
    ];

    for words in cases {
        let laid = layout(cell, "Bandage", &overlay(words, false), &measure);

        for line in &laid.words {
            assert!(!line.text.is_empty(), "{words:?}: {:?}", laid.words);
            assert!(
                !line.text.starts_with(' ') && !line.text.ends_with(' '),
                "{words:?}: {line:?}"
            );
            assert!(!line.text.contains("  "), "{words:?}: {line:?}");
        }
    }
    let laid = layout(cell, "Bandage", &overlay("  a  b  ", false), &measure);
    assert_eq!(joined(&laid.words), "a b");
    assert_eq!(
        layout(cell, "Bandage", &overlay("   ", false), &measure).words,
        []
    );
}
