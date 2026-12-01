//! Tooltips: what the shell shows beside a focused row, cell or slot, and where it puts them.

use crate::lists::TOOLTIP_GAP;
use crate::menu::{Rect, SETTING_SIZE};
use crate::paint_role::{PaintRole, Palette};
use crate::text::{Anchor, ScreenText};

/// What the shell shows beside a focused row, cell or slot: parts top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tooltip {
    pub parts: Vec<TooltipPart>,
}

/// One part of a tooltip, drawn top to bottom.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TooltipPart {
    Text(String),
}

impl From<String> for Tooltip {
    fn from(text: String) -> Self {
        Self {
            parts: vec![TooltipPart::Text(text)],
        }
    }
}

impl From<&str> for Tooltip {
    fn from(text: &str) -> Self {
        Self::from(text.to_owned())
    }
}

/// A second tooltip shown beside the row's own, headed by `caption`.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub caption: String,
    pub tooltip: Tooltip,
}

/// Which tooltip of a pair a [`Shown`] is: the row's own goes next to the item, the compared one
/// beyond it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Inner,
    Compared,
}

/// One tooltip to lay out, with the line that heads it when it has one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shown<'a> {
    pub role: Role,
    pub caption: Option<&'a str>,
    pub tooltip: &'a Tooltip,
}

/// The side of the item the tooltips go to first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// One tooltip's backing panel and the texts drawn on it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TooltipPaint {
    pub panel: Rect,
    pub texts: Vec<ScreenText>,
}

/// Lays out the focused row's tooltips beside `item` (the row's or box's rect), away from it on
/// `side`, inside a window `size` points across; `measure` is the width the shell draws a line
/// at, and `palette` gives the colours.
///
/// The row's own tooltip sits [`TOOLTIP_GAP`] from the item and the compared one that far beyond
/// it. When the pair would leave the window on `side` it goes to the other side of the item; when
/// neither side fits it is shifted inward. Each panel is then moved up to stay inside the window.
pub(crate) fn place(
    item: Rect,
    side: Side,
    tips: &[Shown<'_>],
    size: [f32; 2],
    measure: &dyn Fn(&str, f32) -> f32,
    palette: &Palette,
) -> Vec<TooltipPaint> {
    let blocks: Vec<Block> = [Role::Inner, Role::Compared]
        .into_iter()
        .flat_map(|role| tips.iter().filter(move |tip| tip.role == role))
        .filter_map(|tip| Block::new(tip, measure, palette))
        .collect();
    if blocks.is_empty() {
        return Vec::new();
    }
    let inside = |spans: &[(f32, f32)]| {
        spans
            .iter()
            .all(|(min, max)| *min >= 0.0 && *max <= size[0])
    };
    let other = side.opposite();
    let (side, spans) = [side, other]
        .into_iter()
        .map(|side| (side, spans_beside(item, side, &blocks)))
        .find(|(_, spans)| inside(spans))
        .unwrap_or_else(|| {
            let spans = spans_beside(item, side, &blocks);
            let low = spans.iter().map(|span| span.0).fold(f32::MAX, f32::min);
            let high = spans.iter().map(|span| span.1).fold(f32::MIN, f32::max);
            let shift = if low < 0.0 {
                -low
            } else {
                (size[0] - high).min(0.0)
            };
            let shifted = spans
                .into_iter()
                .map(|(min, max)| (min + shift, max + shift))
                .collect();
            (side, shifted)
        });
    let centre = (item.min[1] + item.max[1]) / 2.0;
    blocks
        .into_iter()
        .zip(spans)
        .map(|(block, span)| block.paint(side, span, centre, size))
        .collect()
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Distance between two lines' centres, in points.
const LINE_PITCH: f32 = 24.0;
/// How far a panel reaches past its lines on every side, in points.
const PANEL_GROW: f32 = 8.0;

/// One tooltip's lines, each with its colour, and the width of the widest.
struct Block {
    lines: Vec<(String, [u8; 4])>,
    width: f32,
}

impl Block {
    /// The lines of `tip`: its caption, then each text part split at line breaks; `None` when it
    /// has no line.
    fn new(tip: &Shown<'_>, measure: &dyn Fn(&str, f32) -> f32, palette: &Palette) -> Option<Self> {
        let caption = tip
            .caption
            .filter(|caption| !caption.is_empty())
            .map(|caption| (caption.to_owned(), palette.color(PaintRole::TooltipCaption)));
        let body = palette.color(PaintRole::TooltipText);
        let lines: Vec<(String, [u8; 4])> = caption
            .into_iter()
            .chain(
                tip.tooltip
                    .parts
                    .iter()
                    .flat_map(|TooltipPart::Text(text)| {
                        // Line breaks at the end of a part end its last line; they add no blank one.
                        let shown = text.trim_end_matches('\n');
                        (!shown.is_empty())
                            .then(|| shown.split('\n').map(move |line| (line.to_owned(), body)))
                            .into_iter()
                            .flatten()
                    }),
            )
            .collect();
        let width = lines
            .iter()
            .map(|(line, _)| measure(line, SETTING_SIZE))
            .fold(0.0, f32::max);
        (!lines.is_empty()).then_some(Self { lines, width })
    }

    /// The panel width, text included.
    fn panel_width(&self) -> f32 {
        self.width + 2.0 * PANEL_GROW
    }

    /// This tooltip on the horizontal `span` of its panel, its first line level with `centre`
    /// and the panel moved up to stay inside a window `size` points across.
    fn paint(self, side: Side, span: (f32, f32), centre: f32, size: [f32; 2]) -> TooltipPaint {
        let height = self.lines.len() as f32 * LINE_PITCH + 2.0 * PANEL_GROW;
        let top = (centre - LINE_PITCH / 2.0 - PANEL_GROW)
            .min(size[1] - height)
            .max(0.0);
        let first = top + PANEL_GROW + LINE_PITCH / 2.0;
        let (anchor, x) = match side {
            Side::Right => (Anchor::Left, span.0 + PANEL_GROW),
            Side::Left => (Anchor::Right, span.1 - PANEL_GROW - size[0]),
        };
        let texts = self
            .lines
            .into_iter()
            .enumerate()
            .map(|(at, (text, color))| ScreenText {
                text,
                anchor,
                offset: [x, first + LINE_PITCH * at as f32 - size[1] / 2.0],
                size: SETTING_SIZE,
                color,
                clip: None,
            })
            .collect();
        TooltipPaint {
            panel: Rect {
                min: [span.0, top],
                max: [span.1, top + height],
            },
            texts,
        }
    }
}

/// The horizontal extent of each block's panel when they sit beside `item` on `side`, the first
/// nearest, each the gap beyond the last.
fn spans_beside(item: Rect, side: Side, blocks: &[Block]) -> Vec<(f32, f32)> {
    let mut edge = match side {
        Side::Right => item.max[0] + TOOLTIP_GAP - PANEL_GROW,
        Side::Left => item.min[0] - TOOLTIP_GAP + PANEL_GROW,
    };
    blocks
        .iter()
        .map(|block| {
            let width = block.panel_width();
            let span = match side {
                Side::Right => (edge, edge + width),
                Side::Left => (edge - width, edge),
            };
            edge = match side {
                Side::Right => span.1 + TOOLTIP_GAP,
                Side::Left => span.0 - TOOLTIP_GAP,
            };
            span
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{prop, prop_assert, prop_assert_eq, proptest};

    use super::*;
    use crate::lists::TOOLTIP_GAP;
    use crate::menu::SETTING_SIZE;
    use crate::paint_role::PaintRole;
    use crate::text::Anchor;

    const SIZE: [f32; 2] = [1280.0, 720.0];
    /// The pitch of a tooltip's lines.
    const PITCH: f32 = 24.0;
    /// What a panel grows past its lines on every side.
    const GROW: f32 = 8.0;

    /// A fixed-advance stand-in for the shell's text measure: 10 points a character.
    fn stub(text: &str, _size: f32) -> f32 {
        text.chars().count() as f32 * 10.0
    }

    fn plain(lines: &[&str]) -> Tooltip {
        Tooltip {
            parts: lines
                .iter()
                .map(|line| TooltipPart::Text((*line).to_owned()))
                .collect(),
        }
    }

    fn inner(tooltip: &Tooltip) -> Shown<'_> {
        Shown {
            role: Role::Inner,
            caption: None,
            tooltip,
        }
    }

    fn compared<'a>(caption: &'a str, tooltip: &'a Tooltip) -> Shown<'a> {
        Shown {
            role: Role::Compared,
            caption: Some(caption),
            tooltip,
        }
    }

    /// A 320 wide, 32 tall item at `x` whose centre is at `y`.
    fn item_at(x: f32, y: f32) -> Rect {
        Rect {
            min: [x, y - 16.0],
            max: [x + 320.0, y + 16.0],
        }
    }

    fn placed(item: Rect, side: Side, tips: &[Shown<'_>]) -> Vec<TooltipPaint> {
        place(item, side, tips, SIZE, &stub, &Palette::default())
    }

    /// Where a text is drawn, as a rectangle: 18 points tall around its centre.
    fn text_rect(text: &ScreenText) -> Rect {
        let width = stub(&text.text, text.size);
        let y = SIZE[1] / 2.0 + text.offset[1];
        let (left, right) = match text.anchor {
            Anchor::Left => (text.offset[0], text.offset[0] + width),
            Anchor::Right => (text.offset[0] + SIZE[0] - width, text.offset[0] + SIZE[0]),
            other => panic!("a tooltip text is anchored left or right, not {other:?}"),
        };
        Rect {
            min: [left, y - SETTING_SIZE / 2.0],
            max: [right, y + SETTING_SIZE / 2.0],
        }
    }

    fn centre_y(text: &ScreenText) -> f32 {
        SIZE[1] / 2.0 + text.offset[1]
    }

    fn contains(outer: Rect, inner: Rect) -> bool {
        outer.min[0] <= inner.min[0]
            && outer.min[1] <= inner.min[1]
            && outer.max[0] >= inner.max[0]
            && outer.max[1] >= inner.max[1]
    }

    fn window() -> Rect {
        Rect {
            min: [0.0, 0.0],
            max: SIZE,
        }
    }

    fn apart(a: Rect, b: Rect) -> bool {
        a.max[0] <= b.min[0] || b.max[0] <= a.min[0] || a.max[1] <= b.min[1] || b.max[1] <= a.min[1]
    }

    #[test]
    fn a_string_is_a_one_line_tooltip() {
        let from_str = Tooltip::from("Stops bleeding.");
        let from_string = Tooltip::from(String::from("Stops bleeding."));

        let expected = Tooltip {
            parts: vec![TooltipPart::Text("Stops bleeding.".to_owned())],
        };
        assert_eq!(from_str, expected);
        assert_eq!(from_string, expected);
    }

    #[test]
    fn the_compared_tooltip_sits_beyond_the_rows_own_away_from_the_item() {
        let own = plain(&["Rifle"]);
        let other = plain(&["Carbine"]);
        let item = item_at(480.0, 300.0);
        let tips = [inner(&own), compared("Equipped (primary)", &other)];

        let right = placed(item, Side::Right, &tips);
        let left = placed(item, Side::Left, &tips);

        assert_eq!(right.len(), 2, "one panel for each tooltip");
        let [own_at, other_at] = [&right[0], &right[1]];
        assert_eq!(own_at.texts.len(), 1);
        let line = &own_at.texts[0];
        assert_eq!(line.text, "Rifle");
        assert_eq!(
            (line.anchor, line.offset, line.size, line.color),
            (
                Anchor::Left,
                [item.max[0] + TOOLTIP_GAP, 300.0 - SIZE[1] / 2.0],
                SETTING_SIZE,
                PaintRole::TooltipText.default_color()
            ),
            "the row's own tooltip sits the gap from the item, level with its centre"
        );
        assert_eq!(
            own_at.panel.min[0],
            line.offset[0] - GROW,
            "the panel grows 8 points past the text"
        );
        assert_eq!(own_at.panel.max[0], line.offset[0] + 50.0 + GROW);
        assert_eq!(other_at.texts.len(), 2, "the caption, then the line");
        let [caption, body] = [&other_at.texts[0], &other_at.texts[1]];
        assert_eq!(caption.text, "Equipped (primary)");
        assert_eq!(caption.color, PaintRole::TooltipCaption.default_color());
        assert_eq!(body.text, "Carbine");
        assert_eq!(body.color, PaintRole::TooltipText.default_color());
        assert_eq!(centre_y(caption), 300.0, "the caption is the first line");
        assert_eq!(centre_y(body) - centre_y(caption), PITCH);
        assert_eq!(
            (caption.anchor, body.anchor),
            (Anchor::Left, Anchor::Left),
            "the compared tooltip grows right as the row's own does"
        );
        let space = other_at.panel.min[0] - own_at.panel.max[0];
        assert!(
            (0.0..=TOOLTIP_GAP + 2.0 * GROW).contains(&space),
            "the compared panel is beyond the first, a gap further out: {space}"
        );
        assert_eq!(other_at.panel.min[0], caption.offset[0] - GROW);
        assert_eq!(other_at.panel.max[0], caption.offset[0] + 180.0 + GROW);

        assert_eq!(left.len(), 2);
        let [own_at, other_at] = [&left[0], &left[1]];
        let line = &own_at.texts[0];
        assert_eq!(
            (line.anchor, line.offset),
            (
                Anchor::Right,
                [item.min[0] - TOOLTIP_GAP - SIZE[0], 300.0 - SIZE[1] / 2.0]
            ),
            "left of the item the text ends the gap from it"
        );
        assert_eq!(other_at.texts.len(), 2);
        assert_eq!(other_at.texts[0].text, "Equipped (primary)");
        assert_eq!(
            other_at.texts[0].color,
            PaintRole::TooltipCaption.default_color()
        );
        assert_eq!(other_at.texts[0].anchor, Anchor::Right);
        let space = own_at.panel.min[0] - other_at.panel.max[0];
        assert!(
            (0.0..=TOOLTIP_GAP + 2.0 * GROW).contains(&space),
            "the compared panel is further left, a gap out: {space}"
        );
    }

    #[test]
    fn a_caption_heads_a_single_tooltip_too() {
        let own = plain(&["Rifle"]);
        let tips = [Shown {
            role: Role::Inner,
            caption: Some("Equipped"),
            tooltip: &own,
        }];

        let shown = placed(item_at(480.0, 300.0), Side::Right, &tips);

        assert_eq!(shown.len(), 1);
        let texts: Vec<_> = shown[0]
            .texts
            .iter()
            .map(|text| (text.text.as_str(), text.color))
            .collect();
        assert_eq!(
            texts,
            [
                ("Equipped", PaintRole::TooltipCaption.default_color()),
                ("Rifle", PaintRole::TooltipText.default_color()),
            ]
        );
    }

    #[test]
    fn a_tooltip_draws_in_the_colours_the_palette_gives_its_roles() {
        let own = plain(&["Rifle"]);
        let other = plain(&["Carbine"]);
        let mut palette = Palette::default();
        palette.set(PaintRole::TooltipText, [1, 2, 3, 255]);
        palette.set(PaintRole::TooltipCaption, [4, 5, 6, 255]);
        let tips = [inner(&own), compared("Equipped", &other)];

        let shown = place(
            item_at(480.0, 300.0),
            Side::Right,
            &tips,
            SIZE,
            &stub,
            &palette,
        );

        let colours: Vec<_> = shown
            .iter()
            .flat_map(|paint| paint.texts.iter().map(|text| text.color))
            .collect();
        assert_eq!(
            colours,
            [[1, 2, 3, 255], [4, 5, 6, 255], [1, 2, 3, 255]],
            "the row's line, then the caption and the line of the compared tooltip"
        );
    }

    #[test]
    fn a_panel_is_as_wide_as_its_longest_line_and_as_tall_as_its_lines() {
        let tip = plain(&["Short", "A much longer line", "Mid"]);

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1);
        let paint = &shown[0];
        assert_eq!(paint.texts.len(), 3);
        let ys: Vec<f32> = paint.texts.iter().map(centre_y).collect();
        assert_eq!(ys, [300.0, 300.0 + PITCH, 300.0 + 2.0 * PITCH]);
        let left = paint.texts[0].offset[0];
        assert!(
            paint.texts.iter().all(|t| t.offset[0] == left),
            "the lines start together"
        );
        assert_eq!(paint.panel.min[0], left - GROW);
        assert_eq!(paint.panel.max[0], left + 180.0 + GROW);
        let height = paint.panel.max[1] - paint.panel.min[1];
        assert!(
            (3.0 * SETTING_SIZE + 2.0 * GROW..=3.0 * PITCH + 2.0 * GROW).contains(&height),
            "three lines and a margin: {height}"
        );
        for text in &paint.texts {
            assert!(contains(paint.panel, text_rect(text)), "{text:?}");
        }
    }

    #[test]
    fn a_text_part_with_a_line_break_is_two_lines() {
        let tip = plain(&["Clean cloth.\nStops bleeding."]);

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        let lines: Vec<_> = shown[0]
            .texts
            .iter()
            .map(|text| (text.text.as_str(), centre_y(text)))
            .collect();
        assert_eq!(
            lines,
            [("Clean cloth.", 300.0), ("Stops bleeding.", 300.0 + PITCH)]
        );
    }

    #[test]
    fn a_pair_that_would_leave_the_window_goes_to_the_other_side_of_the_item() {
        let own = plain(&["Twenty characters!!!"]);
        let other = plain(&["A line of thirty characters..."]);
        let item = item_at(900.0, 300.0);
        let tips = [inner(&own), compared("Cap", &other)];

        let shown = placed(item, Side::Right, &tips);

        assert_eq!(shown.len(), 2);
        let line = &shown[0].texts[0];
        assert_eq!(
            (line.anchor, line.offset[0]),
            (Anchor::Right, item.min[0] - TOOLTIP_GAP - SIZE[0]),
            "the room to the right is too small, so both go left"
        );
        assert!(shown[1].panel.max[0] <= shown[0].panel.min[0]);
        for paint in &shown {
            assert!(contains(window(), paint.panel), "{:?}", paint.panel);
        }
    }

    #[test]
    fn a_tooltip_near_the_bottom_moves_up_inside_the_window() {
        let lines: Vec<String> = (0..12).map(|at| format!("Line {at}")).collect();
        let tip = plain(&lines.iter().map(String::as_str).collect::<Vec<_>>());

        let shown = placed(item_at(480.0, 700.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1);
        let paint = &shown[0];
        assert!(
            (paint.panel.max[1] - SIZE[1]).abs() < 0.01,
            "the panel's bottom rests on the window's: {:?}",
            paint.panel
        );
        assert!(paint.panel.min[1] >= 0.0, "{:?}", paint.panel);
        assert_eq!(paint.texts.len(), 12);
        assert!(centre_y(&paint.texts[0]) < 700.0, "moved up with its panel");
        for text in &paint.texts {
            assert!(contains(paint.panel, text_rect(text)), "{text:?}");
        }
        let ys: Vec<f32> = paint.texts.iter().map(centre_y).collect();
        assert!(ys.windows(2).all(|pair| pair[1] - pair[0] == PITCH));
    }

    #[test]
    fn a_tooltip_with_room_below_stays_level_with_the_item() {
        let tip = plain(&["One", "Two"]);

        let shown = placed(item_at(480.0, 300.0), Side::Left, &[inner(&tip)]);

        assert_eq!(centre_y(&shown[0].texts[0]), 300.0);
    }

    #[test]
    fn no_tooltips_place_nothing() {
        assert_eq!(placed(item_at(480.0, 300.0), Side::Right, &[]), []);
    }

    #[test]
    fn an_empty_own_tooltip_leaves_the_compared_one_in_the_inner_place() {
        let own = Tooltip::default();
        let other = Tooltip::default();
        let item = item_at(480.0, 300.0);
        let tips = [inner(&own), compared("Worn", &other)];

        let shown = placed(item, Side::Right, &tips);

        assert_eq!(shown.len(), 1, "one panel, for the caption");
        assert_eq!(shown[0].texts.len(), 1);
        let caption = &shown[0].texts[0];
        assert_eq!(caption.text, "Worn");
        assert_eq!(
            (caption.anchor, caption.offset[0]),
            (Anchor::Left, item.max[0] + TOOLTIP_GAP),
            "nearest the item, as the row's own tooltip would be"
        );
    }

    #[test]
    fn tooltips_with_no_line_at_all_place_nothing() {
        let own = Tooltip::default();
        let other = Tooltip::default();
        let tips = [
            inner(&own),
            Shown {
                role: Role::Compared,
                caption: None,
                tooltip: &other,
            },
        ];

        assert_eq!(placed(item_at(480.0, 300.0), Side::Right, &tips), []);
    }

    #[test]
    fn a_pair_that_fits_on_neither_side_is_shifted_inside_and_keeps_its_order() {
        let wide = "w".repeat(40);
        let own = plain(&[&wide]);
        let other = plain(&[&wide]);
        let tips = [inner(&own), compared("Cap", &other)];

        for side in [Side::Right, Side::Left] {
            let shown = placed(item_at(480.0, 300.0), side, &tips);

            assert_eq!(shown.len(), 2, "{side:?}");
            for paint in &shown {
                assert!(
                    contains(window(), paint.panel),
                    "{side:?}: {:?}",
                    paint.panel
                );
                for text in &paint.texts {
                    assert!(contains(paint.panel, text_rect(text)), "{side:?}: {text:?}");
                }
            }
            assert!(apart(shown[0].panel, shown[1].panel), "{side:?}");
            let compared_is_beyond = match side {
                Side::Right => shown[1].panel.min[0] >= shown[0].panel.max[0],
                Side::Left => shown[1].panel.max[0] <= shown[0].panel.min[0],
            };
            assert!(
                compared_is_beyond,
                "{side:?}: the order along the side holds"
            );
        }
    }

    #[test]
    fn a_trailing_line_break_or_an_empty_part_adds_no_line() {
        let tip = plain(&["Clean cloth.\n", "", "Stops bleeding.\n\n", "A\n\nB"]);

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        let lines: Vec<_> = shown[0]
            .texts
            .iter()
            .map(|text| text.text.as_str())
            .collect();
        assert_eq!(
            lines,
            ["Clean cloth.", "Stops bleeding.", "A", "", "B"],
            "only trailing breaks go; a blank line inside a part stays"
        );
        let height = shown[0].panel.max[1] - shown[0].panel.min[1];
        assert!(
            height <= 5.0 * PITCH + 2.0 * GROW,
            "the panel holds the five lines shown: {height}"
        );
    }

    #[test]
    fn an_empty_caption_places_nothing_alone_and_draws_no_blank_line_over_a_body() {
        let empty = Tooltip::default();
        let body = plain(&["Gauze", "Wrap"]);
        let item = item_at(480.0, 300.0);

        let alone = placed(item, Side::Right, &[compared("", &empty)]);
        let over_body = placed(item, Side::Right, &[compared("", &body)]);

        assert_eq!(alone, []);
        assert_eq!(over_body.len(), 1);
        let lines: Vec<_> = over_body[0]
            .texts
            .iter()
            .map(|text| (text.text.as_str(), centre_y(text)))
            .collect();
        assert_eq!(lines, [("Gauze", 300.0), ("Wrap", 300.0 + PITCH)]);
        let height = over_body[0].panel.max[1] - over_body[0].panel.min[1];
        assert!(height <= 2.0 * PITCH + 2.0 * GROW, "{height}");
    }

    #[test]
    fn a_tooltip_of_only_empty_parts_places_nothing() {
        let tip = plain(&["", "\n"]);

        assert_eq!(
            placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]),
            []
        );
    }

    proptest! {
        #[test]
        fn a_pair_beside_the_leftmost_or_rightmost_list_stays_inside_and_apart(
            x in 0.0f32..=960.0,
            y in 30.0f32..=700.0,
            right in prop::bool::ANY,
            first in 1usize..=40,
            second in 1usize..=40,
            caption in 1usize..=40,
        ) {
            let own = plain(&["a".repeat(first).as_str()]);
            let other = plain(&["b".repeat(second).as_str()]);
            let caption = "c".repeat(caption);
            let side = if right { Side::Right } else { Side::Left };
            let tips = [inner(&own), compared(&caption, &other)];

            let shown = placed(item_at(x, y), side, &tips);

            prop_assert_eq!(shown.len(), 2);
            prop_assert!(contains(window(), shown[0].panel), "{:?}", shown[0].panel);
            prop_assert!(contains(window(), shown[1].panel), "{:?}", shown[1].panel);
            prop_assert!(
                apart(shown[0].panel, shown[1].panel),
                "{:?} and {:?} overlap",
                shown[0].panel,
                shown[1].panel
            );
            for paint in &shown {
                for text in &paint.texts {
                    prop_assert!(
                        contains(paint.panel, text_rect(text)),
                        "{text:?} leaves {:?}",
                        paint.panel
                    );
                }
            }
        }
    }
}
