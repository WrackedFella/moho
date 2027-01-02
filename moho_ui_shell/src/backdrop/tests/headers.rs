use super::*;
use crate::lists::{
    Frame, Header, HeaderPaint, HeaderValue, ItemList, ItemLists, ListId, ListLayout,
};
use crate::tooltip::{BarMark, Fraction, StatBar};

const SIZE: [f32; 2] = [1280.0, 720.0];
const LONG: &str = "A title far longer than any list column could hold across its width";

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn framed_with_headers() -> MenuStack<u32> {
    let fraction = |value| Fraction::new(value).expect("a value in 0 to 1");
    let frame = Frame {
        header: Header {
            title: "Base".to_owned(),
            within: Vec::new(),
            tabs: None,
            value: Some(HeaderValue::Bar(StatBar {
                value: fraction(0.45),
                text: Some("45 %".to_owned()),
                marks: vec![BarMark {
                    at: fraction(0.6),
                    role: PaintRole::StatBetter,
                }],
                ..StatBar::default()
            })),
        },
        ..Frame::default()
    };
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: Header {
                title: LONG.to_owned(),
                within: Vec::new(),
                tabs: None,
                value: Some(HeaderValue::Text("1.8 / 3.0 kg".to_owned())),
            },
            layout: ListLayout::Rows,
            rows: Vec::new(),
        }],
        frame: Some(frame),
        ..ItemLists::default()
    });
    stack
}

fn painted(stack: &MenuStack<u32>) -> Vec<egui::Shape> {
    let backing = stack.backing(SIZE);
    let (shapes, _) = shapes_of(screen(SIZE[0], SIZE[1]), |ctx| {
        paint_layers(
            ctx,
            stack.palette(),
            &Layers {
                texts: &stack.body_texts(SIZE),
                rows: &stack.visible_rows(SIZE),
                selection: None,
                backing: backing.as_deref(),
                headers: &stack.headers(SIZE, &ten),
                cells: &stack.cells(SIZE),
                greyed: &[],
                marks: &[],
                tooltips: &[],
                bar: &[],
            },
        );
    });
    shapes
}

#[test]
fn headers_paint_over_the_backing_a_long_title_cut_with_an_ellipsis_and_the_value_whole() {
    let stack = framed_with_headers();

    let shapes = painted(&stack);

    let backing_at = shapes
        .iter()
        .position(|shape| {
            filled(shape).is_some_and(|(_, fill)| fill == default_fill(PaintRole::Frame))
        })
        .expect("the frame is painted");
    let texts: Vec<(usize, &str)> = shapes
        .iter()
        .enumerate()
        .filter_map(|(at, shape)| text_string(shape).map(|text| (at, text)))
        .collect();
    assert!(
        texts.iter().all(|(at, _)| *at > backing_at),
        "every header text is over the backing: {texts:?}"
    );
    let galley_at = |text: &str| {
        let (at, _) = texts
            .iter()
            .find(|(_, shown)| *shown == text)
            .unwrap_or_else(|| panic!("{text:?} is painted: {texts:?}"));
        galley_of(&shapes[*at]).expect("a text shape")
    };
    let title = galley_at(LONG);
    assert!(title.elided, "the title is cut with an ellipsis");
    let shown: String = title
        .rows
        .iter()
        .flat_map(|row| row.glyphs.iter())
        .map(|glyph| glyph.chr)
        .collect();
    assert!(
        shown.ends_with('…') && shown.starts_with("A title"),
        "the title ends in an ellipsis: {shown:?}"
    );
    assert!(!galley_at("1.8 / 3.0 kg").elided, "the value is whole");
    assert!(
        texts.iter().any(|(_, text)| *text == "Base"),
        "the frame's title is painted: {texts:?}"
    );
}

#[test]
fn a_value_is_never_cut_even_where_the_measure_fell_short_of_the_painted_width() {
    let stack = framed_with_headers();
    let short = |_: &str, _: f32| 1.0;
    let backing = stack.backing(SIZE);

    let (shapes, _) = shapes_of(screen(SIZE[0], SIZE[1]), |ctx| {
        paint_layers(
            ctx,
            stack.palette(),
            &Layers {
                texts: &[],
                rows: &[],
                selection: None,
                backing: backing.as_deref(),
                headers: &stack.headers(SIZE, &short),
                cells: &[],
                greyed: &[],
                marks: &[],
                tooltips: &[],
                bar: &[],
            },
        );
    });

    for value in ["1.8 / 3.0 kg", "45 %"] {
        let shape = shapes
            .iter()
            .find(|shape| text_string(shape) == Some(value))
            .unwrap_or_else(|| panic!("{value:?} is painted"));
        assert!(
            !galley_of(shape).expect("a text shape").elided,
            "{value:?} shows whole"
        );
    }
}

#[test]
fn a_header_whose_only_content_is_a_bar_gets_a_panel_around_it() {
    let bar = crate::tooltip::BarPaint {
        track: crate::tooltip::Fill {
            rect: row([300.0, 100.0], [420.0, 108.0]),
            color: PaintRole::StatTrack.default_color(),
        },
        fill: crate::tooltip::Fill {
            rect: row([300.0, 100.0], [360.0, 108.0]),
            color: PaintRole::StatFill.default_color(),
        },
        spans: Vec::new(),
        marks: Vec::new(),
    };
    let header = HeaderPaint {
        texts: Vec::new(),
        bars: vec![bar],
    };

    let (shapes, _) = shapes_of(screen(SIZE[0], SIZE[1]), |ctx| {
        paint_layers(
            ctx,
            &Palette::default(),
            &Layers {
                texts: &[],
                rows: &[],
                selection: None,
                backing: None,
                headers: std::slice::from_ref(&header),
                cells: &[],
                greyed: &[],
                marks: &[],
                tooltips: &[],
                bar: &[],
            },
        );
    });

    let panels = fills_of(&shapes, PaintRole::Panel.default_color());
    assert_eq!(panels.len(), 1, "{shapes:?}");
    let expected = egui_rect(row([284.0, 84.0], [436.0, 124.0]));
    assert_eq!(panels[0].1, expected, "the bar grown by the margin");
}

#[test]
fn a_header_bar_paints_its_track_then_its_fill_then_its_marks_in_their_roles() {
    let stack = framed_with_headers();

    let shapes = painted(&stack);

    let at_of = |color: [u8; 4]| {
        let (at, _) = *fills_of(&shapes, color)
            .first()
            .unwrap_or_else(|| panic!("no fill in {color:?}"));
        at
    };
    let track = at_of(PaintRole::StatTrack.default_color());
    let fill = at_of(PaintRole::StatFill.default_color());
    let mark = at_of(PaintRole::StatBetter.default_color());
    assert!(track < fill && fill < mark, "{track} {fill} {mark}");
    let (_, mark_rect) = fills_of(&shapes, PaintRole::StatBetter.default_color())[0];
    assert!(
        (mark_rect.width() - 2.0).abs() < 1e-3 && (mark_rect.height() - 14.0).abs() < 1e-3,
        "2 wide, 3 past the 8-point track each way: {mark_rect:?}"
    );
}
