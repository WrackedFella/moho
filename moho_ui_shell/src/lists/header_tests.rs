//! The header line over a frame or a list: its title, the names it is within, and a value with
//! a bar and marks at the right. The layout is a pure function of the header, its line and the
//! text measure, so most of it is checked there; how a list's body, the strip and the tooltips
//! take it is checked through the stack.

use proptest::prelude::{prop_assert, proptest};

use super::fixtures::{COLOR, SIZE, find, is_shown, list, lists_of, row, stack_of, y_of};
use super::header::{Header, HeaderBox, HeaderPaint, HeaderText, HeaderValue, height, layout};
use super::{Frame, ItemList, ItemLists};
use crate::menu::{MenuStack, ROW_SIZE, Rect, SETTING_SIZE};
use crate::paint_role::{PaintRole, Palette};
use crate::text::Anchor;
use crate::tooltip::{BarMark, Fraction, Role, Shown, Side, StatBar, Tooltip, TooltipPart, place};

const TRACK: [u8; 4] = [60, 60, 70, 255];
const FILL: [u8; 4] = [220, 220, 220, 255];
const BETTER: [u8; 4] = [110, 200, 110, 255];
const WORSE: [u8; 4] = [220, 90, 80, 255];
const DIM: [u8; 4] = [150, 150, 150, 255];
const EPSILON: f32 = 1e-3;

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

/// 5 points a character, for lines that should leave the bar its full width.
fn five(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 5.0
}

fn fraction(value: f32) -> Fraction {
    Fraction::new(value).expect("a test value in 0 to 1")
}

fn mark(at: f32, role: PaintRole) -> BarMark {
    BarMark {
        at: fraction(at),
        role,
    }
}

fn bar(value: f32, text: &str, marks: Vec<BarMark>) -> HeaderValue {
    HeaderValue::Bar(StatBar {
        value: fraction(value),
        text: Some(text.to_owned()),
        marks,
        ..StatBar::default()
    })
}

fn titled(title: &str, value: Option<HeaderValue>) -> Header {
    Header {
        title: title.to_owned(),
        value,
        ..Header::default()
    }
}

/// A 28-point list line at `left`, `top`, `width` across, in 14-point text.
fn list_line(left: f32, top: f32, width: f32) -> HeaderBox {
    HeaderBox {
        line: Rect {
            min: [left, top],
            max: [left + width, top + 28.0],
        },
        window: SIZE,
        title_size: 14.0,
        value_size: 14.0,
    }
}

fn laid(header: &Header, at: &HeaderBox, measure: &dyn Fn(&str, f32) -> f32) -> HeaderPaint {
    layout(header, at, measure, &Palette::default())
}

/// The one text of `paint` that reads `text`.
fn text_named<'a>(paint: &'a HeaderPaint, text: &str) -> &'a HeaderText {
    let mut found = paint.texts.iter().filter(|shown| shown.text.text == text);
    let first = found
        .next()
        .unwrap_or_else(|| panic!("{text:?} is not shown in {:?}", paint.texts));
    assert!(found.next().is_none(), "{text:?} is shown twice");
    first
}

/// The left and right edges a text of `measure`'s width spans, cut to its widest width.
fn span_of(shown: &HeaderText, measure: &dyn Fn(&str, f32) -> f32) -> (f32, f32) {
    let width = measure(&shown.text.text, shown.text.size).min(shown.widest);
    match shown.text.anchor {
        Anchor::Left => (shown.text.offset[0], shown.text.offset[0] + width),
        Anchor::Right => {
            let right = shown.text.offset[0] + SIZE[0];
            (right - width, right)
        }
        other => panic!("a header text is anchored left or right, not {other:?}"),
    }
}

fn centre_y(shown: &HeaderText) -> f32 {
    SIZE[1] / 2.0 + shown.text.offset[1]
}

fn width(rect: Rect) -> f32 {
    rect.max[0] - rect.min[0]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < EPSILON
}

#[test]
fn a_list_header_puts_its_title_left_and_its_bar_then_text_right() {
    let header = titled("Inventory", Some(bar(0.63, "18.9 / 30.0 kg", Vec::new())));
    let at = list_line(100.0, 50.0, 320.0);

    let paint = laid(&header, &at, &five);

    let title = text_named(&paint, "Inventory");
    assert_eq!(
        (title.text.anchor, title.text.size, title.text.color),
        (Anchor::Left, 14.0, COLOR)
    );
    assert_eq!(title.text.offset[0], 100.0, "the title starts its column");
    assert!(near(centre_y(title), 64.0), "on the line: {title:?}");
    let value = text_named(&paint, "18.9 / 30.0 kg");
    assert_eq!(
        (value.text.anchor, value.text.size, value.text.color),
        (Anchor::Right, 14.0, COLOR)
    );
    assert!(
        near(span_of(value, &five).1, 420.0),
        "the text ends the column: {value:?}"
    );
    assert!(near(centre_y(value), 64.0), "on the line: {value:?}");
    assert_eq!(paint.bars.len(), 1, "one bar");
    let bar = &paint.bars[0];
    let track = bar.track.rect;
    assert!(
        near(width(track), 80.0),
        "a quarter of the line when there is room: {track:?}"
    );
    assert!(
        track.min[0] >= span_of(title, &five).1,
        "the bar is right of the title: {track:?}"
    );
    assert!(
        track.max[0] <= span_of(value, &five).0,
        "the bar is left of the text: {track:?}"
    );
    assert!(near((track.min[1] + track.max[1]) / 2.0, 64.0), "{track:?}");
    assert_eq!((bar.track.color, bar.fill.color), (TRACK, FILL));
    assert!(near(bar.fill.rect.min[0], track.min[0]));
    assert!(
        near(width(bar.fill.rect), 0.63 * width(track)),
        "filled to 63 %: {:?}",
        bar.fill.rect
    );
    assert!(title.widest >= 45.0, "the title shows whole");
    assert!(value.widest >= 70.0, "the text shows whole");
}

#[test]
fn each_mark_sits_at_its_fraction_of_the_frames_bar_in_its_role() {
    let header = Header {
        title: "Base".to_owned(),
        value: Some(bar(
            0.45,
            "45 %",
            vec![
                mark(0.6, PaintRole::StatBetter),
                mark(0.8, PaintRole::StatWorse),
            ],
        )),
        ..Header::default()
    };
    let at = HeaderBox {
        line: Rect {
            min: [60.0, 20.0],
            max: [860.0, 82.0],
        },
        window: SIZE,
        title_size: ROW_SIZE,
        value_size: SETTING_SIZE,
    };

    let paint = laid(&header, &at, &ten);

    assert_eq!(text_named(&paint, "Base").text.size, ROW_SIZE);
    assert_eq!(text_named(&paint, "45 %").text.size, SETTING_SIZE);
    assert_eq!(paint.bars.len(), 1);
    let bar = &paint.bars[0];
    let track = bar.track.rect;
    assert!(near(width(bar.fill.rect), 0.45 * width(track)));
    assert_eq!(bar.marks.len(), 2, "both marks show");
    for (drawn, (point, color)) in bar.marks.iter().zip([(0.6, BETTER), (0.8, WORSE)]) {
        let rect = drawn.rect;
        assert_eq!(drawn.color, color, "the mark at {point} is in its role");
        assert!(near(width(rect), 2.0), "2 points wide: {rect:?}");
        assert!(
            near(
                (rect.min[0] + rect.max[0]) / 2.0,
                track.min[0] + point * width(track)
            ),
            "the mark at {point} is centred there: {rect:?} on {track:?}"
        );
        assert!(
            near(rect.min[1], track.min[1] - 3.0) && near(rect.max[1], track.max[1] + 3.0),
            "3 points past the track each way: {rect:?} on {track:?}"
        );
    }
}

#[test]
fn the_names_a_list_is_within_show_in_order_above_its_brighter_title() {
    let at = list_line(100.0, 50.0, 320.0);
    let one = Header {
        title: "Ammo case".to_owned(),
        within: vec!["Inventory".to_owned()],
        tabs: None,
        value: None,
    };
    let two = Header {
        within: vec!["Inventory".to_owned(), "Backpack".to_owned()],
        ..one.clone()
    };

    let under_one = laid(&one, &at, &ten);
    let under_two = laid(&two, &at, &ten);

    let above = text_named(&under_one, "Inventory");
    let title = text_named(&under_one, "Ammo case");
    assert_eq!(above.text.color, DIM, "the names above are dim");
    assert_eq!(title.text.color, COLOR);
    assert!(
        title.text.color[..3]
            .iter()
            .map(|c| u32::from(*c))
            .sum::<u32>()
            > above.text.color[..3]
                .iter()
                .map(|c| u32::from(*c))
                .sum::<u32>(),
        "the last name is brighter"
    );
    assert_eq!(above.text.size, 12.0);
    assert_eq!(
        (above.text.anchor, above.text.offset[0]),
        (Anchor::Left, 100.0)
    );
    assert!(
        near(centre_y(above), 50.0 - 9.0),
        "on an 18-point line directly above the title's: {above:?}"
    );
    assert!(near(centre_y(title), 64.0), "the title keeps its line");
    let joined = text_named(&under_two, "Inventory › Backpack");
    assert!(
        near(centre_y(joined), 50.0 - 9.0),
        "outermost first on the one line: {joined:?}"
    );
    assert_eq!(joined.text.color, DIM);
    assert_eq!(text_named(&under_two, "Ammo case").text.color, COLOR);
}

#[test]
fn a_title_too_long_ends_in_an_ellipsis_and_the_value_shows_whole() {
    let long = "A title far longer than any list column could hold across it";
    let header = Header {
        title: long.to_owned(),
        value: Some(HeaderValue::Text("1.8 / 3.0 kg".to_owned())),
        ..Header::default()
    };
    let at = list_line(100.0, 50.0, 320.0);

    let paint = laid(&header, &at, &ten);

    let title = text_named(&paint, long);
    let value = text_named(&paint, "1.8 / 3.0 kg");
    assert!(
        title.widest > 0.0 && title.widest < ten(long, 14.0),
        "the title is cut to a width it can end in an ellipsis at: {}",
        title.widest
    );
    assert!(
        100.0 + title.widest <= span_of(value, &ten).0,
        "the cut title stops short of the value"
    );
    assert!(value.widest >= 120.0, "the value shows whole");
    assert!(near(span_of(value, &ten).1, 420.0));
    assert_eq!(paint.bars, [], "a text value draws no bar");
}

proptest! {
    #[test]
    fn title_bar_and_value_never_overlap_at_any_width_the_value_fits(
        title_len in 0usize..=60,
        text_len in 1usize..=20,
        line_width in 250.0f32..1200.0,
        value in 0.0f32..=1.0,
    ) {
        let title = "t".repeat(title_len);
        let text = "9".repeat(text_len);
        let header = titled(&title, Some(bar(value, &text, Vec::new())));
        let at = list_line(40.0, 10.0, line_width);

        let paint = laid(&header, &at, &ten);

        prop_assert!(paint.bars.len() == 1, "{:?}", paint.bars);
        let track = paint.bars[0].track.rect;
        let value_text = text_named(&paint, &text);
        let (text_left, text_right) = span_of(value_text, &ten);
        prop_assert!(value_text.widest >= text_len as f32 * 10.0, "the text shows whole");
        prop_assert!((text_right - (40.0 + line_width)).abs() < EPSILON, "{text_right}");
        prop_assert!(track.max[0] <= text_left + EPSILON, "{track:?} over the text at {text_left}");
        prop_assert!(width(track) >= 24.0 - EPSILON, "{track:?}");
        prop_assert!(width(track) <= (line_width / 4.0).max(24.0) + EPSILON, "{track:?}");
        prop_assert!(width(track) <= 240.0 + EPSILON, "{track:?}");
        if title_len > 0 {
            let (title_left, title_right) = span_of(text_named(&paint, &title), &ten);
            prop_assert!((title_left - 40.0).abs() < EPSILON, "{title_left}");
            prop_assert!(title_right <= track.min[0] + EPSILON, "{title_right} over the bar at {track:?}");
        }
    }
}

#[test]
fn the_bar_shrinks_to_24_points_before_the_title_is_cut() {
    let at = list_line(0.0, 0.0, 400.0);
    let with = |title: &str| titled(title, Some(bar(0.5, "18.9 kg", Vec::new())));
    let short = "Inventory";
    let fits = "m".repeat(26);
    let too_long = "m".repeat(40);

    let roomy = laid(&with(short), &at, &ten);
    let squeezed = laid(&with(&fits), &at, &ten);
    let cut = laid(&with(&too_long), &at, &ten);

    assert!(
        near(width(roomy.bars[0].track.rect), 100.0),
        "a quarter of the line: {:?}",
        roomy.bars[0].track.rect
    );
    let squeezed_width = width(squeezed.bars[0].track.rect);
    assert!(
        (24.0..100.0).contains(&squeezed_width),
        "the bar gives way first: {squeezed_width}"
    );
    assert!(
        text_named(&squeezed, &fits).widest >= 260.0,
        "and the title is not cut yet"
    );
    assert!(
        near(width(cut.bars[0].track.rect), 24.0),
        "the bar stops at 24: {:?}",
        cut.bars[0].track.rect
    );
    assert!(
        text_named(&cut, &too_long).widest < 400.0,
        "only then the title is cut"
    );
    assert!(text_named(&cut, "18.9 kg").widest >= 70.0);
}

#[test]
fn marks_at_the_ends_stay_on_the_track() {
    let header = titled(
        "Weight",
        Some(bar(
            0.5,
            "5 kg",
            vec![
                mark(0.0, PaintRole::StatWorse),
                mark(1.0, PaintRole::StatBetter),
            ],
        )),
    );
    let at = list_line(100.0, 50.0, 320.0);

    let paint = laid(&header, &at, &ten);

    assert_eq!(paint.bars.len(), 1);
    let bar = &paint.bars[0];
    let track = bar.track.rect;
    assert_eq!(bar.marks.len(), 2);
    for drawn in &bar.marks {
        let rect = drawn.rect;
        assert!(near(width(rect), 2.0), "{rect:?}");
        assert!(
            rect.min[0] >= track.min[0] - EPSILON && rect.max[0] <= track.max[0] + EPSILON,
            "{rect:?} is inside the ends of {track:?}"
        );
        assert!(near(rect.min[1], track.min[1] - 3.0));
        assert!(near(rect.max[1], track.max[1] + 3.0));
    }
    assert!(
        near(bar.marks[0].rect.min[0], track.min[0]),
        "0 at the start"
    );
    assert!(near(bar.marks[1].rect.max[0], track.max[0]), "1 at the end");
}

#[test]
fn an_empty_header_takes_no_space() {
    let at = list_line(100.0, 50.0, 320.0);
    let within = Header {
        within: vec!["Inventory".to_owned()],
        ..Header::from("Ammo case")
    };

    let empty = laid(&Header::default(), &at, &ten);

    assert_eq!(empty, HeaderPaint::default(), "nothing is drawn");
    assert_eq!(height(&Header::default(), 28.0), 0.0);
    assert_eq!(height(&Header::default(), 62.0), 0.0);
    assert_eq!(
        height(&Header::from("Inventory"), 28.0),
        28.0,
        "a title line"
    );
    assert_eq!(
        height(&Header::from("Base"), 62.0),
        62.0,
        "the frame's line"
    );
    assert_eq!(
        height(&within, 28.0),
        28.0 + 18.0,
        "a within line adds 18 points"
    );
    assert_eq!(
        height(
            &Header {
                value: Some(HeaderValue::Text("5 kg".to_owned())),
                ..Header::default()
            },
            28.0
        ),
        28.0,
        "a value alone is not empty"
    );
}

/// Two framed lists, the first headed `first`, the second with a plain title.
fn framed_pair(first: Header) -> MenuStack<u32> {
    let lists: Vec<ItemList<u32>> = vec![
        ItemList {
            header: first,
            ..list(1, "", vec![row("Round", None, None, 1)])
        },
        list(2, "Crate", vec![row("Plank", None, None, 2)]),
    ];
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(Frame::default()),
        ..lists_of(lists)
    });
    stack
}

#[test]
fn a_within_line_moves_only_its_own_lists_body() {
    let plain = framed_pair(Header::from("Ammo case"));
    let nested = framed_pair(Header {
        within: vec!["Inventory".to_owned()],
        ..Header::from("Ammo case")
    });

    let before = plain.texts(SIZE);
    let after = nested.texts(SIZE);

    assert!(
        (y_of(find(&after, "Round")) - y_of(find(&before, "Round")) - 18.0).abs() < EPSILON,
        "the list with the within line moves down by it: {} to {}",
        y_of(find(&before, "Round")),
        y_of(find(&after, "Round"))
    );
    assert_eq!(
        y_of(find(&after, "Plank")),
        y_of(find(&before, "Plank")),
        "the other list stays"
    );
    assert!(is_shown(&after, "Inventory"), "the within line shows");
}

#[test]
fn a_strip_draws_a_lone_title_as_before_and_a_value_in_the_band() {
    let lone = stack_of(vec![list(
        1,
        "Carried",
        vec![row("Bandage", None, None, 1)],
    )]);
    let more = stack_of(vec![ItemList {
        header: Header {
            title: "Carried".to_owned(),
            within: vec!["Pack".to_owned()],
            tabs: None,
            value: Some(HeaderValue::Text("12 kg".to_owned())),
        },
        ..list(1, "", vec![row("Bandage", None, None, 1)])
    }]);

    let alone = lone.texts(SIZE);
    let fuller = more.texts(SIZE);

    let title = find(&alone, "Carried");
    assert_eq!(
        (title.anchor, title.size, title.color),
        (Anchor::Center, ROW_SIZE, COLOR)
    );
    assert_eq!(
        SIZE[0] / 2.0 + title.offset[0],
        640.0,
        "centred over its column"
    );
    assert!(
        (0.0..56.0).contains(&y_of(title)),
        "in the band: {}",
        y_of(title)
    );
    for sent in ["Carried", "Pack", "12 kg"] {
        assert!(is_shown(&fuller, sent), "{sent:?} is not dropped");
        assert!(
            (0.0..56.0).contains(&y_of(find(&fuller, sent))),
            "{sent:?} is in the band: {}",
            y_of(find(&fuller, sent))
        );
    }
}

#[test]
fn a_framed_list_and_a_strip_draw_their_header_title_and_value_at_14_points() {
    let header = || Header {
        title: "Carried".to_owned(),
        within: Vec::new(),
        tabs: None,
        value: Some(HeaderValue::Text("12 kg".to_owned())),
    };
    let list = || ItemList {
        header: header(),
        ..list(1, "", vec![row("Bandage", None, None, 1)])
    };
    let mut framed = MenuStack::new();
    framed.push_lists(ItemLists {
        frame: Some(Frame::default()),
        ..lists_of(vec![list()])
    });
    let strip = stack_of(vec![list()]);

    for (kind, stack) in [("framed", framed), ("strip", strip)] {
        let texts = stack.texts(SIZE);
        for shown in ["Carried", "12 kg"] {
            assert_eq!(find(&texts, shown).size, 14.0, "{kind} {shown:?}");
        }
    }
}

#[test]
fn a_tooltip_bar_draws_its_marks() {
    let tooltip = Tooltip {
        parts: vec![TooltipPart::Bar(StatBar {
            label: "Load".to_owned(),
            value: fraction(0.4),
            marks: vec![
                mark(0.5, PaintRole::StatBetter),
                mark(1.0, PaintRole::StatWorse),
            ],
            ..StatBar::default()
        })],
    };
    let tip = Shown {
        role: Role::Inner,
        caption: None,
        tooltip: &tooltip,
    };
    let item = Rect {
        min: [480.0, 284.0],
        max: [800.0, 316.0],
    };

    let shown = place(item, Side::Right, &[tip], SIZE, &ten, &Palette::default());

    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].bars.len(), 1);
    let bar = &shown[0].bars[0];
    let track = bar.track.rect;
    assert_eq!(bar.marks.len(), 2, "both marks show");
    assert_eq!(bar.marks[0].color, BETTER);
    assert_eq!(bar.marks[1].color, WORSE);
    assert!(
        near(
            (bar.marks[0].rect.min[0] + bar.marks[0].rect.max[0]) / 2.0,
            track.min[0] + 0.5 * width(track)
        ),
        "the first sits halfway: {:?} on {track:?}",
        bar.marks[0].rect
    );
    assert!(
        bar.marks[1].rect.max[0] <= track.max[0] + EPSILON,
        "the one at 1 stays on the track"
    );
    for drawn in &bar.marks {
        assert!(near(width(drawn.rect), 2.0));
        assert!(near(drawn.rect.min[1], track.min[1] - 3.0));
        assert!(near(drawn.rect.max[1], track.max[1] + 3.0));
    }
}

#[test]
fn titles_and_within_lines_are_cut_but_values_are_never() {
    let header = Header {
        title: "Ammo case".to_owned(),
        within: vec!["Inventory".to_owned()],
        tabs: None,
        value: Some(bar(0.5, "1.8 kg", Vec::new())),
    };
    let text_value = Header {
        value: Some(HeaderValue::Text("1.8 kg".to_owned())),
        ..header.clone()
    };
    let at = list_line(100.0, 50.0, 320.0);

    for shown in [&header, &text_value] {
        let paint = laid(shown, &at, &ten);

        assert!(text_named(&paint, "Ammo case").cut, "the title is cut");
        assert!(text_named(&paint, "Inventory").cut, "so is the within line");
        let value = text_named(&paint, "1.8 kg");
        assert!(!value.cut, "the value shows whole: {value:?}");
        assert!(value.widest >= 60.0);
    }
}

#[test]
fn a_within_of_only_empty_names_is_an_empty_header() {
    let at = list_line(100.0, 50.0, 320.0);
    for within in [vec![String::new()], vec![String::new(), String::new()]] {
        let header = Header {
            within,
            ..Header::default()
        };

        let paint = laid(&header, &at, &ten);

        assert_eq!(height(&header, 28.0), 0.0, "{header:?}");
        assert_eq!(paint, HeaderPaint::default(), "{header:?}");
    }
    let mixed = Header {
        within: vec![String::new(), "Inventory".to_owned()],
        ..Header::from("Ammo case")
    };
    let paint = laid(&mixed, &at, &ten);
    assert_eq!(height(&mixed, 28.0), 46.0, "a named within keeps its line");
    text_named(&paint, "Inventory");
}

#[test]
fn a_bar_on_a_line_too_narrow_for_it_stays_inside_the_line_and_the_value_shows_whole() {
    let span = crate::tooltip::BarSpan {
        from: fraction(0.2),
        to: fraction(0.6),
        role: PaintRole::StatBetter,
    };
    let header = titled(
        "Weight",
        Some(HeaderValue::Bar(StatBar {
            value: fraction(0.5),
            text: Some("n".repeat(9)),
            spans: vec![span],
            marks: vec![
                mark(0.5, PaintRole::StatWorse),
                mark(1.0, PaintRole::StatWorse),
            ],
            ..StatBar::default()
        })),
    );
    let at = list_line(40.0, 10.0, 100.0);

    let paint = laid(&header, &at, &ten);

    assert_eq!(paint.bars.len(), 1);
    let bar = &paint.bars[0];
    let rects = [bar.track.rect, bar.fill.rect]
        .into_iter()
        .chain(bar.spans.iter().map(|fill| fill.rect))
        .chain(bar.marks.iter().map(|fill| fill.rect));
    for rect in rects {
        assert!(
            rect.min[0] >= 40.0 - EPSILON && rect.max[0] <= 140.0 + EPSILON,
            "{rect:?} is inside the line"
        );
    }
    let value = text_named(&paint, &"n".repeat(9));
    let (left, right) = span_of(value, &ten);
    assert!(near(right, 140.0), "the text ends the line");
    assert!(value.widest >= 90.0, "the text shows whole");
    assert!(
        bar.track.rect.max[0] <= left + EPSILON,
        "the bar does not reach the text: {:?} against {left}",
        bar.track.rect
    );
    assert_eq!(
        text_named(&paint, "Weight").widest,
        0.0,
        "no room for the title"
    );
}

#[test]
fn a_bar_without_text_keeps_24_points_and_cuts_a_title_wider_than_the_line() {
    let header = titled("T", Some(bar(0.5, "", Vec::new())));
    let header = Header {
        value: header.value.map(|value| match value {
            HeaderValue::Bar(bar) => HeaderValue::Bar(StatBar { text: None, ..bar }),
            other => other,
        }),
        ..header
    };
    let at = list_line(100.0, 50.0, 400.0);
    let huge = |_: &str, _: f32| f32::MAX / 2.0;

    let paint = laid(&header, &at, &huge);

    assert_eq!(paint.bars.len(), 1);
    let track = paint.bars[0].track.rect;
    assert!(width(track) >= 24.0 - EPSILON, "{track:?}");
    assert!(
        near(track.max[0], 500.0),
        "the bar ends the line: {track:?}"
    );
    let title = text_named(&paint, "T");
    assert!(title.widest >= 0.0);
    assert!(
        near(title.widest, track.min[0] - 8.0 - 100.0),
        "the title gets what is left: {} with the bar at {track:?}",
        title.widest
    );
}

#[test]
fn a_frame_header_takes_62_points_in_place_of_the_frames_top_padding() {
    let with = |header: Header| {
        let mut stack = MenuStack::new();
        stack.push_lists(ItemLists {
            frame: Some(Frame {
                header,
                ..Frame::default()
            }),
            ..lists_of(vec![list(1, "Crate", vec![row("Plank", None, None, 1)])])
        });
        stack
    };
    let bare = with(Header::default());
    let headed = with(Header::from("Base"));

    let bare_fills = bare.backing(SIZE).expect("a framed screen has a backing");
    let fills = headed.backing(SIZE).expect("a framed screen has a backing");
    let headers = headed.headers(SIZE, &ten);

    let (frame, bare_well, well) = (fills[0].rect, bare_fills[1].rect, fills[1].rect);
    assert!(near(bare_well.min[1], frame.min[1] + 24.0), "the padding");
    assert!(
        near(well.min[1], frame.min[1] + 62.0),
        "the header takes its place: {well:?} in {frame:?}"
    );
    assert!(near(well.max[1], bare_well.max[1]), "the bottom stays");
    assert_eq!(headers.len(), 2, "the frame's header, then the list's");
    let base = text_named(&headers[0], "Base");
    assert_eq!((base.text.anchor, base.text.size), (Anchor::Left, ROW_SIZE));
    assert!(near(base.text.offset[0], frame.min[0] + 24.0));
    assert!(
        near(centre_y(base), frame.min[1] + 31.0),
        "centred on its 62-point line: {base:?}"
    );
}

#[test]
fn a_strips_lone_title_is_never_cut_even_wider_than_its_column() {
    let long = "A title far wider than the column it is centred over";
    let stack = stack_of(vec![list(1, long, vec![row("Bandage", None, None, 1)])]);

    let headers = stack.headers(SIZE, &ten);

    assert_eq!(headers.len(), 1);
    let title = text_named(&headers[0], long);
    assert!(!title.cut, "the lone title draws as it always did");
    assert_eq!(title.text.anchor, Anchor::Center);
}
