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
    Bar(StatBar),
    /// Name and value pairs on one line, left to right.
    Values(Vec<NamedValue>),
}

/// A value from 0 to 1, checked when made.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Fraction(f32);

impl Fraction {
    pub const ZERO: Self = Self(0.0);
    pub const ONE: Self = Self(1.0);

    /// Refuses a value that is not a number in 0 to 1.
    pub fn new(value: f32) -> Result<Self, FractionError> {
        if (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(FractionError { value })
        }
    }

    /// The value clamped to 0 to 1, with not-a-number read as 0, for a game whose ratios can
    /// pass the scale (a better-than-best stat).
    pub fn saturating(value: f32) -> Self {
        if value.is_nan() {
            Self::ZERO
        } else {
            Self(value.clamp(0.0, 1.0))
        }
    }

    pub fn get(self) -> f32 {
        self.0
    }
}

/// A value that is not a number in 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[error("{value} is not a number in 0 to 1")]
#[non_exhaustive]
pub struct FractionError {
    value: f32,
}

impl FractionError {
    /// The refused value.
    pub fn value(&self) -> f32 {
        self.value
    }
}

/// A labelled bar filled to a value, with marked spans and an optional text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatBar {
    pub label: String,
    pub value: Fraction,
    /// Drawn over the fill in order, each between its two ends (either order).
    pub spans: Vec<BarSpan>,
    /// Shown right of the bar ("78 %").
    pub text: Option<String>,
    /// Drawn over the spans in order, each standing past the track above and below.
    pub marks: Vec<BarMark>,
}

/// A point on a bar marked in a role's colour, standing past the track above and below.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarMark {
    pub at: Fraction,
    pub role: PaintRole,
}

/// A stretch of a bar marked in a role's colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarSpan {
    pub from: Fraction,
    pub to: Fraction,
    pub role: PaintRole,
}

/// A name and its value, as shown in a row of values.
#[derive(Clone, Debug, PartialEq)]
pub struct NamedValue {
    pub name: String,
    pub value: String,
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
    /// The role the panel fills with.
    pub role: PaintRole,
    pub panel: Rect,
    pub texts: Vec<ScreenText>,
    pub bars: Vec<BarPaint>,
}

/// A flat rectangle in one colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fill {
    pub rect: Rect,
    pub color: [u8; 4],
}

/// One bar's flat rects, painted in order: its track, the fill over it, then each span.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BarPaint {
    pub track: Fill,
    pub fill: Fill,
    pub spans: Vec<Fill>,
    /// Each mark's rect and colour, painted after the spans.
    pub marks: Vec<Fill>,
}

impl BarPaint {
    /// Every rect in paint order: track, fill, spans, then marks.
    pub(crate) fn fills(&self) -> impl Iterator<Item = &Fill> {
        [&self.track, &self.fill]
            .into_iter()
            .chain(&self.spans)
            .chain(&self.marks)
    }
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

/// Whether `tip` paints a panel: it has at least one line. Lines do not depend on the measure or
/// the palette, so this holds for any of them.
pub(crate) fn draws(tip: &Shown<'_>) -> bool {
    unmeasured(tip).is_some()
}

/// The height `tip` asks for on the Details card: its lines, [`CARD_LINE`] points each; 0 when it
/// has none. Lines do not depend on the measure or the palette.
pub(crate) fn card_height(tip: &Shown<'_>) -> f32 {
    unmeasured(tip).map_or(0.0, |block| block.lines.len() as f32 * CARD_LINE)
}

/// `tip` as a block laid out with no measure and the default palette, for what only its lines
/// decide.
fn unmeasured(tip: &Shown<'_>) -> Option<Block> {
    Block::new(tip, &|_, _| 0.0, &Palette::default())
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

/// Width of a stat bar's track in a tooltip, in points.
const TRACK_WIDTH: f32 = 120.0;
/// Height of a stat bar's track, in points.
const TRACK_HEIGHT: f32 = 8.0;
/// Width of a bar's mark, in points.
const MARK_WIDTH: f32 = 2.0;
/// How far a bar's mark stands past the track above and below, in points.
const MARK_REACH: f32 = 3.0;
/// Space between a bar's label column, its track and its text, and between a name and its value,
/// in points.
pub(crate) const PART_GAP: f32 = 8.0;
/// Space between two name and value pairs of a values line, in points.
const PAIR_GAP: f32 = 16.0;

/// A text of a line with its width.
struct Measured {
    text: String,
    width: f32,
}

/// A stat bar's track, fill, spans and marks with their colours resolved: what a tooltip and a
/// header share.
pub(crate) struct BarShape {
    value: f32,
    track: [u8; 4],
    fill: [u8; 4],
    /// Each span's two ends in order, low first, and its colour.
    spans: Vec<(f32, f32, [u8; 4])>,
    /// Each mark's place and colour.
    marks: Vec<(f32, [u8; 4])>,
}

impl BarShape {
    pub(crate) fn new(bar: &StatBar, palette: &Palette) -> Self {
        Self {
            value: bar.value.get(),
            track: palette.color(PaintRole::StatTrack),
            fill: palette.color(PaintRole::StatFill),
            spans: bar
                .spans
                .iter()
                .map(|span| {
                    let (from, to) = (span.from.get(), span.to.get());
                    (from.min(to), from.max(to), palette.color(span.role))
                })
                .collect(),
            marks: bar
                .marks
                .iter()
                .map(|mark| (mark.at.get(), palette.color(mark.role)))
                .collect(),
        }
    }

    /// The bar's rects with its track `width` points wide from `start`, centred on `centre`. A mark
    /// is kept inside the track's ends.
    pub(crate) fn paint(&self, start: f32, width: f32, centre: f32) -> BarPaint {
        let rect = |from: f32, to: f32| Rect {
            min: [start + from * width, centre - TRACK_HEIGHT / 2.0],
            max: [start + to * width, centre + TRACK_HEIGHT / 2.0],
        };
        let reach = TRACK_HEIGHT / 2.0 + MARK_REACH;
        BarPaint {
            track: Fill {
                rect: rect(0.0, 1.0),
                color: self.track,
            },
            fill: Fill {
                rect: rect(0.0, self.value),
                color: self.fill,
            },
            spans: self
                .spans
                .iter()
                .map(|&(from, to, color)| Fill {
                    rect: rect(from, to),
                    color,
                })
                .collect(),
            marks: self
                .marks
                .iter()
                .map(|&(at, color)| {
                    let mark = MARK_WIDTH.min(width);
                    let left = (start + at * width - mark / 2.0)
                        .min(start + width - mark)
                        .max(start);
                    Fill {
                        rect: Rect {
                            min: [left, centre - reach],
                            max: [left + mark, centre + reach],
                        },
                        color,
                    }
                })
                .collect(),
        }
    }
}

/// A stat bar's line, its colours resolved.
struct BarLine {
    label: Measured,
    shape: BarShape,
    text: Option<Measured>,
}

/// One line of a tooltip.
enum Line {
    Text(Measured, [u8; 4]),
    Bar(BarLine),
    Values(Vec<(Measured, Measured)>),
}

/// One tooltip's lines, the colours of its bar labels, bar texts, values and value names, the
/// width of the widest line and the width of the bar labels' column.
struct Block {
    lines: Vec<Line>,
    body: [u8; 4],
    name: [u8; 4],
    label_column: f32,
    width: f32,
}

fn measured(text: &str, measure: &dyn Fn(&str, f32) -> f32) -> Measured {
    Measured {
        text: text.to_owned(),
        width: measure(text, SETTING_SIZE),
    }
}

impl Line {
    /// The lines `part` makes: a text splits at its line breaks.
    fn of(part: &TooltipPart, measure: &dyn Fn(&str, f32) -> f32, palette: &Palette) -> Vec<Self> {
        match part {
            TooltipPart::Text(text) => {
                let body = palette.color(PaintRole::TooltipText);
                // Line breaks at the end of a part end its last line; they add no blank one.
                let shown = text.trim_end_matches('\n');
                if shown.is_empty() {
                    return Vec::new();
                }
                shown
                    .split('\n')
                    .map(|line| Self::Text(measured(line, measure), body))
                    .collect()
            }
            TooltipPart::Bar(bar) => vec![Self::Bar(BarLine {
                label: measured(&bar.label, measure),
                shape: BarShape::new(bar, palette),
                text: bar.text.as_deref().map(|text| measured(text, measure)),
            })],
            TooltipPart::Values(pairs) if pairs.is_empty() => Vec::new(),
            TooltipPart::Values(pairs) => vec![Self::Values(
                pairs
                    .iter()
                    .map(|pair| {
                        (
                            measured(&pair.name, measure),
                            measured(&pair.value, measure),
                        )
                    })
                    .collect(),
            )],
        }
    }

    /// The width of this line, its bar labels in a column `label_column` wide.
    fn width(&self, label_column: f32) -> f32 {
        match self {
            Self::Text(text, _) => text.width,
            Self::Bar(bar) => {
                let text = bar.text.as_ref().map_or(0.0, |text| PART_GAP + text.width);
                label_column + PART_GAP + TRACK_WIDTH + text
            }
            Self::Values(pairs) => {
                let shown: f32 = pairs
                    .iter()
                    .map(|(name, value)| name.width + PART_GAP + value.width)
                    .sum();
                shown + PAIR_GAP * pairs.len().saturating_sub(1) as f32
            }
        }
    }
}

impl Block {
    /// The lines of `tip`: its caption, then each text part split at line breaks; `None` when it
    /// has no line.
    fn new(tip: &Shown<'_>, measure: &dyn Fn(&str, f32) -> f32, palette: &Palette) -> Option<Self> {
        let caption = tip
            .caption
            .filter(|caption| !caption.is_empty())
            .map(|caption| {
                Line::Text(
                    measured(caption, measure),
                    palette.color(PaintRole::TooltipCaption),
                )
            });
        let lines: Vec<Line> = caption
            .into_iter()
            .chain(
                tip.tooltip
                    .parts
                    .iter()
                    .flat_map(|part| Line::of(part, measure, palette)),
            )
            .collect();
        let label_column = lines
            .iter()
            .filter_map(|line| match line {
                Line::Bar(bar) => Some(bar.label.width),
                Line::Text(..) | Line::Values(_) => None,
            })
            .fold(0.0, f32::max);
        let width = lines
            .iter()
            .map(|line| line.width(label_column))
            .fold(0.0, f32::max);
        (!lines.is_empty()).then_some(Self {
            lines,
            body: palette.color(PaintRole::TooltipText),
            name: palette.color(PaintRole::TooltipValueName),
            label_column,
            width,
        })
    }

    fn panel_width(&self) -> f32 {
        self.width + 2.0 * PANEL_GROW
    }

    /// This tooltip on the horizontal `span` of its panel, its first line level with `centre`
    /// and the panel moved up to stay inside a window `size` points across.
    fn paint(mut self, side: Side, span: (f32, f32), centre: f32, size: [f32; 2]) -> TooltipPaint {
        let height = self.lines.len() as f32 * LINE_PITCH + 2.0 * PANEL_GROW;
        let top = (centre - LINE_PITCH / 2.0 - PANEL_GROW)
            .min(size[1] - height)
            .max(0.0);
        let first = top + PANEL_GROW + LINE_PITCH / 2.0;
        let (anchor, x) = match side {
            Side::Right => (Anchor::Left, span.0 + PANEL_GROW),
            Side::Left => (Anchor::Right, span.1 - PANEL_GROW - size[0]),
        };
        let left = span.0 + PANEL_GROW;
        let face = Face {
            size: SETTING_SIZE,
            window_height: size[1],
        };
        let mut texts = Vec::new();
        let mut bars = Vec::new();
        for (at, line) in std::mem::take(&mut self.lines).into_iter().enumerate() {
            // Bars and values line up from the content's left edge on either side; a plain text
            // keeps the side's anchor so it ends at the panel's inner edge.
            let spot = Spot {
                centre: first + LINE_PITCH * at as f32,
                anchor,
                x,
                left,
            };
            self.push_line(line, &spot, &face, &mut texts, &mut bars);
        }
        TooltipPaint {
            role: PaintRole::TooltipPanel,
            panel: Rect {
                min: [span.0, top],
                max: [span.1, top + height],
            },
            texts,
            bars,
        }
    }
}

/// Where one line of a block goes: its vertical centre, the anchor and x of a plain text, and the
/// left edge bars and values start from.
struct Spot {
    centre: f32,
    anchor: Anchor,
    x: f32,
    left: f32,
}

/// The type a block is drawn in: its text size and the height of the window the offsets are from.
struct Face {
    size: f32,
    window_height: f32,
}

impl Block {
    /// Adds the texts and bars of `line` at `spot`.
    fn push_line(
        &self,
        line: Line,
        spot: &Spot,
        face: &Face,
        texts: &mut Vec<ScreenText>,
        bars: &mut Vec<BarPaint>,
    ) {
        let text_at = |text: String, anchor: Anchor, x: f32, color: [u8; 4]| ScreenText {
            text,
            anchor,
            offset: [x, spot.centre - face.window_height / 2.0],
            size: face.size,
            color,
            clip: None,
        };
        let left_text =
            |text: String, x: f32, color: [u8; 4]| text_at(text, Anchor::Left, x, color);
        match line {
            Line::Text(text, color) => texts.push(text_at(text.text, spot.anchor, spot.x, color)),
            Line::Bar(bar) => {
                if !bar.label.text.is_empty() {
                    texts.push(left_text(bar.label.text, spot.left, self.body));
                }
                let start = spot.left + self.label_column + PART_GAP;
                bars.push(bar.shape.paint(start, TRACK_WIDTH, spot.centre));
                if let Some(text) = bar.text {
                    let at = start + TRACK_WIDTH + PART_GAP;
                    texts.push(left_text(text.text, at, self.body));
                }
            }
            Line::Values(pairs) => {
                let mut at = spot.left;
                for (name, value) in pairs {
                    texts.push(left_text(name.text, at, self.name));
                    at += name.width + PART_GAP;
                    texts.push(left_text(value.text, at, self.body));
                    at += value.width + PAIR_GAP;
                }
            }
        }
    }
}

/// Size of the text on a card, in points.
const CARD_TEXT: f32 = 14.0;
/// Distance between two lines' centres on a card, in points.
const CARD_LINE: f32 = 20.0;

/// `text` measured at the card's text size.
fn at_card(text: &str, measure: &dyn Fn(&str, f32) -> f32) -> Measured {
    Measured {
        text: text.to_owned(),
        width: measure(text, CARD_TEXT),
    }
}

/// `text` cut with a closing "…" to fit `width` points at font `size`; whole when it fits. The
/// longest prefix that fits is found by bisection, which assumes a longer text is never narrower.
pub(crate) fn cut_to(
    text: &str,
    width: f32,
    size: f32,
    measure: &dyn Fn(&str, f32) -> f32,
) -> String {
    if measure(text, size) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| chars[..keep].iter().chain(&['…']).collect::<String>();
    let fits = |keep: usize| measure(&cut(keep), size) <= width;
    if !fits(0) {
        return "…".to_owned();
    }
    // `fits(low)` holds and `fits(high)` does not; `high` is the whole text, which was too wide.
    let (mut low, mut high) = (0, chars.len());
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    cut(low)
}

/// `text` as a card line cut to `width`.
fn cut_measured(text: &str, width: f32, measure: &dyn Fn(&str, f32) -> f32) -> Measured {
    at_card(&cut_to(text, width, CARD_TEXT, measure), measure)
}

/// The pairs of a values line on a card `width` points across, measured at the card's text size:
/// trailing pairs are dropped until the line fits, the last value kept then ends in "…", and a
/// first pair still too wide has its name and value cut.
fn card_values(
    pairs: &[(Measured, Measured)],
    width: f32,
    measure: &dyn Fn(&str, f32) -> f32,
) -> Vec<(Measured, Measured)> {
    let mut shown: Vec<(Measured, Measured)> = pairs
        .iter()
        .map(|(name, value)| (at_card(&name.text, measure), at_card(&value.text, measure)))
        .collect();
    let across = |shown: &[(Measured, Measured)]| {
        let pairs: f32 = shown
            .iter()
            .map(|(name, value)| name.width + PART_GAP + value.width)
            .sum();
        pairs + PAIR_GAP * shown.len().saturating_sub(1) as f32
    };
    let total = shown.len();
    let mark = at_card("…", measure).width;
    let marked = |shown: &[(Measured, Measured)]| {
        across(shown) + if shown.len() < total { mark } else { 0.0 }
    };
    while shown.len() > 1 && marked(&shown) > width {
        shown.pop();
    }
    if shown.len() < total
        && let Some((_, value)) = shown.last_mut()
    {
        *value = at_card(&format!("{}…", value.text), measure);
    }
    if across(&shown) > width
        && let Some((name, value)) = shown.first_mut()
    {
        let name_room = width - PART_GAP - at_card("…", measure).width;
        if name.width > name_room {
            *name = cut_measured(&name.text, name_room, measure);
        }
        *value = cut_measured(&value.text, width - name.width - PART_GAP, measure);
    }
    shown
}

/// `line` as it is drawn on a card `width` points across, measured at the card's text size: a
/// text is cut, a bar's label is cut to leave room for its track, and a values line loses pairs.
fn card_line(line: Line, width: f32, measure: &dyn Fn(&str, f32) -> f32) -> Line {
    match line {
        Line::Text(text, color) => Line::Text(cut_measured(&text.text, width, measure), color),
        Line::Bar(bar) => Line::Bar(BarLine {
            label: cut_measured(&bar.label.text, width - PART_GAP - TRACK_WIDTH, measure),
            text: bar.text.map(|text| at_card(&text.text, measure)),
            shape: bar.shape,
        }),
        Line::Values(pairs) => Line::Values(card_values(&pairs, width, measure)),
    }
}

/// Lays `tip`'s lines out on the card `rect` in a window `size` points across, top to bottom, left
/// aligned in 14-point text on 20-point lines, in the same line layout as [`place`]. A text line
/// too wide for the card is cut with "…"; when the lines do not all fit the last one shown is
/// "…". The panel is `rect` whatever is shown, so a card with nothing to show keeps its place.
pub(crate) fn fill(
    rect: Rect,
    tip: Option<&Shown<'_>>,
    size: [f32; 2],
    measure: &dyn Fn(&str, f32) -> f32,
    palette: &Palette,
) -> TooltipPaint {
    let mut texts = Vec::new();
    let mut bars = Vec::new();
    if let Some(mut block) = tip.and_then(|tip| Block::new(tip, measure, palette)) {
        let width = rect.max[0] - rect.min[0];
        let room = ((rect.max[1] - rect.min[1]) / CARD_LINE).floor().max(0.0) as usize;
        let mut lines = std::mem::take(&mut block.lines);
        if lines.len() > room {
            lines.truncate(room.saturating_sub(1));
            if room > 0 {
                lines.push(Line::Text(measured("…", measure), block.body));
            }
        }
        let face = Face {
            size: CARD_TEXT,
            window_height: size[1],
        };
        let mut lines: Vec<Line> = lines
            .into_iter()
            .map(|line| card_line(line, width, measure))
            .collect();
        block.label_column = lines
            .iter()
            .filter_map(|line| match line {
                Line::Bar(bar) => Some(bar.label.width),
                Line::Text(..) | Line::Values(_) => None,
            })
            .fold(0.0, f32::max);
        let text_room = width - block.label_column - PART_GAP - TRACK_WIDTH - PART_GAP;
        for line in &mut lines {
            if let Line::Bar(bar) = line {
                bar.text = bar.text.take().and_then(|text| {
                    let cut = cut_measured(&text.text, text_room, measure);
                    (cut.width <= text_room).then_some(cut)
                });
            }
        }
        for (at, line) in lines.into_iter().enumerate() {
            let spot = Spot {
                centre: rect.min[1] + CARD_LINE / 2.0 + CARD_LINE * at as f32,
                anchor: Anchor::Left,
                x: rect.min[0],
                left: rect.min[0],
            };
            block.push_line(line, &spot, &face, &mut texts, &mut bars);
        }
    }
    TooltipPaint {
        role: PaintRole::Well,
        panel: rect,
        texts,
        bars,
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
    use crate::paint_role::GameRole;
    use crate::paint_role::PaintRole;
    use crate::text::Anchor;
    use proptest::prop_oneof;

    const SIZE: [f32; 2] = [1280.0, 720.0];
    const PITCH: f32 = 24.0;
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
            (space - TOOLTIP_GAP).abs() < 1e-3,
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
            (space - TOOLTIP_GAP).abs() < 1e-3,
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

    const TRACK_WIDTH: f32 = 120.0;
    const TRACK_HEIGHT: f32 = 8.0;
    const TRACK: [u8; 4] = [60, 60, 70, 255];
    const FILL: [u8; 4] = [220, 220, 220, 255];
    const BETTER: [u8; 4] = [110, 200, 110, 255];
    const WORSE: [u8; 4] = [220, 90, 80, 255];
    const VALUE_NAME: [u8; 4] = [150, 150, 150, 255];
    const TEXT: [u8; 4] = [220, 220, 220, 255];

    fn fraction(value: f32) -> Fraction {
        Fraction::new(value).expect("a test value in 0 to 1")
    }

    fn stat(label: &str, value: f32) -> StatBar {
        StatBar {
            label: label.to_owned(),
            value: fraction(value),
            spans: Vec::new(),
            text: None,
            marks: Vec::new(),
        }
    }

    fn span(from: f32, to: f32, role: PaintRole) -> BarSpan {
        BarSpan {
            from: fraction(from),
            to: fraction(to),
            role,
        }
    }

    fn named(name: &str, value: &str) -> NamedValue {
        NamedValue {
            name: name.to_owned(),
            value: value.to_owned(),
        }
    }

    fn text_part(text: &str) -> TooltipPart {
        TooltipPart::Text(text.to_owned())
    }

    fn bar_tooltip(bar: StatBar) -> Tooltip {
        Tooltip {
            parts: vec![TooltipPart::Bar(bar)],
        }
    }

    /// The one text of `paint` that reads `text`.
    fn text_named<'a>(paint: &'a TooltipPaint, text: &str) -> &'a ScreenText {
        let mut found = paint.texts.iter().filter(|shown| shown.text == text);
        let first = found
            .next()
            .unwrap_or_else(|| panic!("{text:?} is not shown in {:?}", paint.texts));
        assert!(found.next().is_none(), "{text:?} is shown twice");
        first
    }

    fn width(rect: Rect) -> f32 {
        rect.max[0] - rect.min[0]
    }

    fn height(rect: Rect) -> f32 {
        rect.max[1] - rect.min[1]
    }

    fn middle(rect: Rect) -> f32 {
        (rect.min[1] + rect.max[1]) / 2.0
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn assert_all_inside_panel(paint: &TooltipPaint, what: &str) {
        for text in &paint.texts {
            assert!(
                contains(paint.panel, text_rect(text)),
                "{what}: {text:?} leaves {:?}",
                paint.panel
            );
        }
        for bar in &paint.bars {
            let fills = [bar.track, bar.fill].into_iter().chain(bar.spans.clone());
            for fill in fills {
                assert!(
                    contains(paint.panel, fill.rect),
                    "{what}: {:?} leaves {:?}",
                    fill.rect,
                    paint.panel
                );
            }
        }
    }

    /// The paint of a lone tooltip of one bar, beside an item centred at 300.
    fn lone_bar(bar: StatBar, palette: &Palette) -> TooltipPaint {
        let tip = bar_tooltip(bar);
        let mut shown = place(
            item_at(480.0, 300.0),
            Side::Right,
            &[inner(&tip)],
            SIZE,
            &stub,
            palette,
        );
        assert_eq!(shown.len(), 1, "a bar alone is a tooltip with one line");
        shown.remove(0)
    }

    #[test]
    fn four_parts_lay_out_top_to_bottom_inside_one_panel() {
        let tip = Tooltip {
            parts: vec![
                text_part("AK-74"),
                TooltipPart::Bar(stat("Damage", 0.6)),
                TooltipPart::Values(vec![
                    named("Caliber", "5.45"),
                    named("Mode", "Auto"),
                    named("Mag", "30"),
                ]),
                TooltipPart::Bar(StatBar {
                    text: Some("78 %".to_owned()),
                    ..stat("Condition", 0.78)
                }),
            ],
        };

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1, "one backing panel");
        let paint = &shown[0];
        assert_eq!(paint.bars.len(), 2, "a track for each bar part");
        let at = |text: &str| centre_y(text_named(paint, text));
        assert_eq!(at("AK-74"), 300.0);
        assert_eq!(at("Damage"), 300.0 + PITCH);
        for text in ["Caliber", "5.45", "Mode", "Auto", "Mag", "30"] {
            assert_eq!(at(text), 300.0 + 2.0 * PITCH, "{text}");
        }
        assert_eq!(at("Condition"), 300.0 + 3.0 * PITCH);
        assert_eq!(at("78 %"), 300.0 + 3.0 * PITCH);
        assert!(near(middle(paint.bars[0].track.rect), 300.0 + PITCH));
        assert!(near(middle(paint.bars[1].track.rect), 300.0 + 3.0 * PITCH));
        let left = text_named(paint, "AK-74").offset[0];
        for text in ["Damage", "Caliber", "Condition"] {
            assert_eq!(
                text_named(paint, text).offset[0],
                left,
                "{text} starts the line"
            );
        }
        let order: Vec<f32> = ["Caliber", "5.45", "Mode", "Auto", "Mag", "30"]
            .map(|text| text_named(paint, text).offset[0])
            .to_vec();
        assert!(
            order.windows(2).all(|pair| pair[0] < pair[1]),
            "the pairs read left to right: {order:?}"
        );
        for name in ["Caliber", "Mode", "Mag"] {
            assert_eq!(text_named(paint, name).color, VALUE_NAME, "{name}");
        }
        for value in ["5.45", "Auto", "30", "AK-74"] {
            assert_eq!(text_named(paint, value).color, TEXT, "{value}");
        }
        assert!(
            text_named(paint, "78 %").offset[0] >= paint.bars[1].track.rect.max[0],
            "the bar's text is right of its track"
        );
        let panel_height = height(paint.panel);
        assert!(
            (4.0 * SETTING_SIZE + 2.0 * GROW..=4.0 * PITCH + 2.0 * GROW).contains(&panel_height),
            "four lines and a margin: {panel_height}"
        );
        assert_all_inside_panel(paint, "four parts");
    }

    #[test]
    fn a_bar_at_a_quarter_fills_its_first_quarter() {
        let paint = lone_bar(stat("Damage", 0.25), &Palette::default());

        assert_eq!(paint.bars.len(), 1);
        let bar = &paint.bars[0];
        let track = bar.track.rect;
        assert!(near(width(track), TRACK_WIDTH), "{track:?}");
        assert!(near(height(track), TRACK_HEIGHT), "{track:?}");
        assert!(
            near(middle(track), 300.0),
            "the track is centred on its line: {track:?}"
        );
        assert_eq!(bar.track.color, TRACK);
        let fill = bar.fill.rect;
        assert!(
            near(fill.min[0], track.min[0]),
            "the fill starts at the track's start"
        );
        assert!(near(width(fill), 30.0), "a quarter of the track: {fill:?}");
        assert!(near(fill.min[1], track.min[1]) && near(fill.max[1], track.max[1]));
        assert_eq!(bar.fill.color, FILL);
        assert_eq!(bar.spans, []);
    }

    proptest! {
        #[test]
        fn a_bars_fill_is_its_value_times_the_track_width(value in 0.0f32..=1.0) {
            let paint = lone_bar(stat("Damage", value), &Palette::default());

            prop_assert_eq!(paint.bars.len(), 1);
            let bar = &paint.bars[0];
            prop_assert!(
                (width(bar.fill.rect) - value * TRACK_WIDTH).abs() < 1e-2,
                "{value}: {:?}",
                bar.fill.rect
            );
            prop_assert!((bar.fill.rect.min[0] - bar.track.rect.min[0]).abs() < 1e-3);
            prop_assert!((width(bar.track.rect) - TRACK_WIDTH).abs() < 1e-3);
        }
    }

    #[test]
    fn a_span_draws_between_its_ends_in_its_roles_colour() {
        let cases = [
            (0.6, 0.7, PaintRole::StatBetter, BETTER),
            (0.5, 0.6, PaintRole::StatWorse, WORSE),
        ];

        for (from, to, role, color) in cases {
            let bar = StatBar {
                spans: vec![span(from, to, role)],
                ..stat("Damage", 0.6)
            };

            let paint = lone_bar(bar, &Palette::default());

            assert_eq!(paint.bars.len(), 1, "{role:?}");
            let bar = &paint.bars[0];
            assert_eq!(bar.spans.len(), 1, "{role:?}");
            let drawn = bar.spans[0];
            let track = bar.track.rect;
            assert_eq!(drawn.color, color, "{role:?}");
            assert!(
                near(drawn.rect.min[0], track.min[0] + from * TRACK_WIDTH),
                "{role:?}: {:?}",
                drawn.rect
            );
            assert!(
                near(drawn.rect.max[0], track.min[0] + to * TRACK_WIDTH),
                "{role:?}: {:?}",
                drawn.rect
            );
            assert!(near(drawn.rect.min[1], track.min[1]) && near(drawn.rect.max[1], track.max[1]));
        }
    }

    #[test]
    fn spans_draw_in_the_order_given() {
        let bar = StatBar {
            spans: vec![
                span(0.1, 0.4, PaintRole::StatWorse),
                span(0.3, 0.5, PaintRole::StatBetter),
            ],
            ..stat("Damage", 0.2)
        };

        let paint = lone_bar(bar, &Palette::default());

        assert_eq!(paint.bars.len(), 1);
        let colours: Vec<_> = paint.bars[0].spans.iter().map(|fill| fill.color).collect();
        assert_eq!(colours, [WORSE, BETTER]);
    }

    #[test]
    fn setting_stat_better_recolours_the_span() {
        let bar = StatBar {
            spans: vec![
                span(0.6, 0.7, PaintRole::StatBetter),
                span(0.5, 0.6, PaintRole::StatWorse),
            ],
            ..stat("Damage", 0.6)
        };
        let mut palette = Palette::default();
        palette.set(PaintRole::StatBetter, [0, 0, 255, 255]);

        let paint = lone_bar(bar, &palette);

        assert_eq!(paint.bars.len(), 1);
        let colours: Vec<_> = paint.bars[0].spans.iter().map(|fill| fill.color).collect();
        assert_eq!(
            colours,
            [[0, 0, 255, 255], WORSE],
            "only the better span changes"
        );
    }

    #[test]
    fn a_span_given_high_to_low_draws_the_same() {
        let with = |from: f32, to: f32| StatBar {
            spans: vec![span(from, to, PaintRole::StatBetter)],
            ..stat("Damage", 0.6)
        };

        let forward = lone_bar(with(0.6, 0.7), &Palette::default());
        let reversed = lone_bar(with(0.7, 0.6), &Palette::default());

        assert_eq!(forward.bars.len(), 1);
        assert_eq!(forward.bars[0].spans.len(), 1);
        assert!(
            width(forward.bars[0].spans[0].rect) > 1.0,
            "the span has width"
        );
        assert_eq!(reversed, forward);
    }

    #[test]
    fn an_unset_game_role_draws_in_text_and_a_set_one_in_its_colour() {
        let orange = PaintRole::Game(GameRole(7));
        let bar = || StatBar {
            spans: vec![span(0.2, 0.4, orange)],
            ..stat("Components", 0.5)
        };
        let mut palette = Palette::default();

        let unset = lone_bar(bar(), &palette);
        palette.set(orange, [255, 140, 0, 255]);
        let set = lone_bar(bar(), &palette);

        assert_eq!(unset.bars.len(), 1);
        assert_eq!(unset.bars[0].spans.len(), 1);
        assert_eq!(unset.bars[0].spans[0].color, TEXT, "Text's colour");
        assert_eq!(set.bars[0].spans[0].color, [255, 140, 0, 255]);
    }

    #[test]
    fn tracks_of_one_tooltip_start_at_one_x() {
        let tip = Tooltip {
            parts: vec![
                TooltipPart::Bar(stat("HP", 0.5)),
                TooltipPart::Bar(stat("Condition", 0.78)),
                TooltipPart::Bar(StatBar {
                    text: Some("5".to_owned()),
                    ..stat("Dmg", 0.1)
                }),
            ],
        };

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1);
        let paint = &shown[0];
        assert_eq!(paint.bars.len(), 3);
        let starts: Vec<f32> = paint.bars.iter().map(|bar| bar.track.rect.min[0]).collect();
        assert!(
            starts.iter().all(|x| near(*x, starts[0])),
            "one start for every track: {starts:?}"
        );
        let label_x = text_named(paint, "Condition").offset[0];
        for label in ["HP", "Condition", "Dmg"] {
            assert_eq!(text_named(paint, label).offset[0], label_x, "{label}");
        }
        assert!(
            starts[0] >= label_x + stub("Condition", SETTING_SIZE),
            "the column is as wide as the widest label: {starts:?} from {label_x}"
        );
        for bar in &paint.bars {
            assert!(near(width(bar.track.rect), TRACK_WIDTH));
        }
        assert!(text_named(paint, "5").offset[0] >= starts[0] + TRACK_WIDTH);
    }

    #[test]
    fn a_values_line_puts_each_pair_16_points_after_the_last() {
        let tip = Tooltip {
            parts: vec![TooltipPart::Values(vec![
                named("Caliber", "5.45"),
                named("Mode", "Auto"),
            ])],
        };

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1);
        let paint = &shown[0];
        let right = |text: &str| text_rect(text_named(paint, text)).max[0];
        let left = |text: &str| text_rect(text_named(paint, text)).min[0];
        assert!(left("5.45") >= right("Caliber"), "a value follows its name");
        assert!(
            near(left("Mode") - right("5.45"), 16.0),
            "the next pair starts 16 points on: {} to {}",
            right("5.45"),
            left("Mode")
        );
        assert!(left("Auto") >= right("Mode"));
        assert_eq!(paint.bars, []);
        assert_all_inside_panel(paint, "values");
    }

    #[test]
    fn an_eight_part_tooltip_at_the_window_edge_stays_inside() {
        let tip = Tooltip {
            parts: vec![
                text_part("Rifle"),
                TooltipPart::Bar(StatBar {
                    spans: vec![span(0.6, 0.7, PaintRole::StatBetter)],
                    text: Some("60".to_owned()),
                    ..stat("Damage", 0.6)
                }),
                TooltipPart::Values(vec![named("Caliber", "5.45"), named("Mode", "Auto")]),
                TooltipPart::Bar(stat("Range", 0.4)),
                text_part("Reliable."),
                TooltipPart::Values(vec![named("Weight", "3.6 kg")]),
                TooltipPart::Bar(StatBar {
                    text: Some("78 %".to_owned()),
                    ..stat("Condition", 0.78)
                }),
                text_part("Stock is worn."),
            ],
        };
        let xs = [0.0, 480.0, 960.0];
        let ys = [16.0, 360.0, 704.0];

        for x in xs {
            for y in ys {
                for side in [Side::Right, Side::Left] {
                    let shown = placed(item_at(x, y), side, &[inner(&tip)]);

                    let what = format!("item at {x},{y}, {side:?}");
                    assert_eq!(shown.len(), 1, "{what}");
                    let paint = &shown[0];
                    assert_eq!(paint.bars.len(), 3, "{what}");
                    assert!(contains(window(), paint.panel), "{what}: {:?}", paint.panel);
                    assert_eq!(paint.texts.len(), 14, "{what}: every name, value and label");
                    assert_all_inside_panel(paint, &what);
                }
            }
        }
    }

    #[test]
    fn a_fraction_refused_for_a_bad_value_reads_as_that_value_in_its_message() {
        let error = Fraction::new(1.5).expect_err("1.5 is past the scale");

        assert_eq!(error.value(), 1.5);
        assert_eq!(error.to_string(), "1.5 is not a number in 0 to 1");
    }

    #[test]
    fn fraction_refuses_values_outside_0_to_1_and_nan() {
        let refused = [
            -1.0,
            -0.0001,
            1.000_000_1,
            2.0,
            f32::MAX,
            f32::MIN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];

        for value in refused {
            let error = Fraction::new(value).expect_err(&format!("{value} is outside 0 to 1"));

            assert_eq!(error.value(), value, "the error names the value");
        }
        let nan = Fraction::new(f32::NAN).expect_err("not a number");
        assert!(nan.value().is_nan(), "the error names the value");
        let kept = [0.0, 0.25, 1.0].map(|value| Fraction::new(value).map(Fraction::get));
        assert_eq!(kept, [Ok(0.0), Ok(0.25), Ok(1.0)], "the ends are in range");
    }

    proptest! {
        #[test]
        fn fraction_refuses_any_value_outside_0_to_1(
            value in prop_oneof![f32::MIN..0.0f32, 1.000_001f32..f32::MAX]
        ) {
            let refused = Fraction::new(value);

            prop_assert_eq!(refused.map_err(|error| error.value()), Err(value));
        }
    }

    #[test]
    fn saturating_clamps_and_reads_nan_as_zero() {
        let cases = [
            (-3.0, 0.0),
            (-0.5, 0.0),
            (0.0, 0.0),
            (0.3, 0.3),
            (1.0, 1.0),
            (1.7, 1.0),
            (f32::INFINITY, 1.0),
            (f32::NEG_INFINITY, 0.0),
            (f32::NAN, 0.0),
        ];

        for (value, expected) in cases {
            assert_eq!(Fraction::saturating(value).get(), expected, "{value}");
        }
        assert_eq!(Fraction::saturating(9.0), Fraction::ONE);
        assert_eq!(Fraction::saturating(-9.0), Fraction::ZERO);
    }

    #[test]
    fn infinities_and_negative_zero_are_read_as_their_ends_or_refused() {
        assert_eq!(Fraction::saturating(f32::INFINITY).get(), 1.0);
        assert_eq!(Fraction::saturating(f32::NEG_INFINITY).get(), 0.0);
        assert!(Fraction::new(f32::INFINITY).is_err());
        assert!(Fraction::new(f32::NEG_INFINITY).is_err());
        let zero = Fraction::new(-0.0).expect("negative zero is zero");
        let bar = StatBar {
            value: zero,
            ..stat("Damage", 0.0)
        };

        let paint = lone_bar(bar, &Palette::default());

        assert_eq!(paint.bars.len(), 1);
        let fill = paint.bars[0].fill.rect;
        assert!(
            fill.min.iter().chain(&fill.max).all(|v| v.is_finite()),
            "{fill:?}"
        );
        assert!(
            width(fill) >= 0.0 && width(fill) < 1e-6,
            "an empty fill, not a negative one: {fill:?}"
        );
    }

    #[test]
    fn fill_and_spans_stay_inside_the_track_at_every_end() {
        let spans = [
            (0.0, 1.0, PaintRole::StatBetter),
            (0.0, 0.0, PaintRole::StatWorse),
            (1.0, 1.0, PaintRole::StatBetter),
            (1.0, 0.0, PaintRole::StatWorse),
        ];

        for value in [0.0, 0.5, 1.0] {
            let bar = StatBar {
                spans: spans
                    .iter()
                    .map(|&(from, to, role)| span(from, to, role))
                    .collect(),
                ..stat("Damage", value)
            };

            let paint = lone_bar(bar, &Palette::default());

            assert_eq!(paint.bars.len(), 1, "{value}");
            let bar = &paint.bars[0];
            let track = bar.track.rect;
            assert!(
                contains(track, bar.fill.rect),
                "{value}: {:?}",
                bar.fill.rect
            );
            assert!(
                near(width(bar.fill.rect), value * width(track)),
                "{value}: {:?}",
                bar.fill.rect
            );
            assert_eq!(bar.spans.len(), 4, "{value}");
            for drawn in &bar.spans {
                assert!(contains(track, drawn.rect), "{value}: {:?}", drawn.rect);
            }
            assert!(
                near(width(bar.spans[0].rect), width(track)),
                "the whole track"
            );
            assert!(near(width(bar.spans[1].rect), 0.0));
            assert!(
                near(width(bar.spans[3].rect), width(track)),
                "reversed, the whole track"
            );
        }
    }

    #[test]
    fn the_panel_holds_the_widest_line_whether_a_text_or_a_bar() {
        let wide_text = "w".repeat(40);
        let with_text = Tooltip {
            parts: vec![text_part(&wide_text), TooltipPart::Bar(stat("HP", 0.5))],
        };
        let with_bar = Tooltip {
            parts: vec![
                text_part("Hi"),
                TooltipPart::Bar(StatBar {
                    text: Some("78 %".to_owned()),
                    ..stat("Condition", 0.78)
                }),
            ],
        };

        let text_wins = placed(item_at(480.0, 300.0), Side::Right, &[inner(&with_text)]);
        let bar_wins = placed(item_at(480.0, 300.0), Side::Right, &[inner(&with_bar)]);

        assert_eq!((text_wins.len(), bar_wins.len()), (1, 1));
        let paint = &text_wins[0];
        assert!(
            near(width(paint.panel), 400.0 + 2.0 * GROW),
            "{:?}",
            paint.panel
        );
        assert!(near(width(paint.bars[0].track.rect), TRACK_WIDTH));
        let paint = &bar_wins[0];
        let label = text_rect(text_named(paint, "Condition"));
        let end = text_rect(text_named(paint, "78 %"));
        assert!(
            near(paint.panel.min[0], label.min[0] - GROW),
            "{:?}",
            paint.panel
        );
        assert!(
            near(paint.panel.max[0], end.max[0] + GROW),
            "{:?}",
            paint.panel
        );
        assert!(near(width(paint.bars[0].track.rect), TRACK_WIDTH));
        assert!(width(paint.panel) > width(paint.bars[0].track.rect) + 90.0 + 40.0);
    }

    #[test]
    fn forty_bars_keep_the_top_in_the_window_and_each_track_on_its_own_line() {
        let labels: Vec<String> = (0..40).map(|at| format!("B{at}")).collect();
        let tip = Tooltip {
            parts: labels
                .iter()
                .map(|label| TooltipPart::Bar(stat(label, 0.5)))
                .collect(),
        };

        let shown = placed(item_at(480.0, 700.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1);
        let paint = &shown[0];
        assert_eq!(paint.bars.len(), 40);
        assert_eq!(
            paint.panel.min[1], 0.0,
            "too tall: it rests on the window's top"
        );
        for (at, label) in labels.iter().enumerate() {
            let line = centre_y(text_named(paint, label));
            assert!(
                near(middle(paint.bars[at].track.rect), line),
                "{label}: {} against {line}",
                middle(paint.bars[at].track.rect)
            );
            assert!(
                line >= 0.0 && paint.bars[at].track.rect.min[1] >= 0.0,
                "{label}"
            );
        }
    }

    #[test]
    fn a_bar_after_a_multi_line_text_is_one_pitch_below_its_last_line() {
        let tip = Tooltip {
            parts: vec![text_part("a\nb"), TooltipPart::Bar(stat("Damage", 0.5))],
        };

        let shown = placed(item_at(480.0, 300.0), Side::Right, &[inner(&tip)]);

        assert_eq!(shown.len(), 1);
        let paint = &shown[0];
        assert_eq!(paint.bars.len(), 1);
        assert_eq!(centre_y(text_named(paint, "a")), 300.0);
        assert_eq!(centre_y(text_named(paint, "b")), 300.0 + PITCH);
        assert!(near(middle(paint.bars[0].track.rect), 300.0 + 2.0 * PITCH));
        assert_eq!(centre_y(text_named(paint, "Damage")), 300.0 + 2.0 * PITCH);
    }

    #[test]
    fn each_tooltip_of_a_pair_aligns_its_own_tracks() {
        let own = Tooltip {
            parts: vec![
                TooltipPart::Bar(stat("HP", 0.5)),
                TooltipPart::Bar(stat("Dmg", 0.2)),
            ],
        };
        let other = Tooltip {
            parts: vec![
                TooltipPart::Bar(stat("Condition", 0.5)),
                TooltipPart::Bar(stat("Wt", 0.2)),
            ],
        };
        let tips = [inner(&own), compared("Cap", &other)];

        let shown = placed(item_at(480.0, 300.0), Side::Right, &tips);

        assert_eq!(shown.len(), 2);
        let columns: Vec<f32> = [(&shown[0], "Dmg"), (&shown[1], "Condition")]
            .iter()
            .map(|(paint, widest)| {
                assert_eq!(paint.bars.len(), 2);
                let label_x = text_named(paint, widest).offset[0];
                let starts: Vec<f32> = paint.bars.iter().map(|b| b.track.rect.min[0]).collect();
                assert!(
                    near(starts[0], starts[1]),
                    "one start in a tooltip: {starts:?}"
                );
                let column = stub(widest, SETTING_SIZE);
                assert!(starts[0] >= label_x + column, "{starts:?} from {label_x}");
                starts[0] - label_x
            })
            .collect();
        assert!(
            columns[0] < columns[1],
            "the shorter labels make a narrower column: {columns:?}"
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
