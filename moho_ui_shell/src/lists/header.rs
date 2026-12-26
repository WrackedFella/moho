//! The header line over a frame, a list or a Details card: a title at the left, what it is inside
//! on a dimmer line above, and a value (text or a bar) at the right.

use crate::backdrop::CORNER_SIZE;
use crate::menu::Rect;
use crate::paint_role::{PaintRole, Palette};
use crate::text::{Anchor, ScreenRect, ScreenText};
use crate::tooltip::{BarPaint, BarShape, PART_GAP, StatBar};

/// The height of the line a `within` adds above the title, in points.
const WITHIN_LINE: f32 = 18.0;
/// The widest a value's bar gets, in points.
const MAX_BAR: f32 = 240.0;
/// The narrowest a value's bar gets, in points; the title is cut before it shrinks further.
const MIN_BAR: f32 = 24.0;
/// What a header's `within` names are joined with.
const WITHIN_JOIN: &str = " › ";

/// The line over a frame, a list or a Details card. An empty one takes no space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub title: String,
    /// What the title is inside, outermost first; drawn dimmer on a line above it.
    pub within: Vec<String>,
    /// Shown at the right.
    pub value: Option<HeaderValue>,
}

impl Header {
    /// The names it is within that have text, outermost first.
    fn names(&self) -> impl Iterator<Item = &str> {
        self.within
            .iter()
            .map(String::as_str)
            .filter(|name| !name.is_empty())
    }

    /// Whether the header has a within line: some name it is within has text.
    fn has_within(&self) -> bool {
        self.names().next().is_some()
    }

    /// Whether the header has nothing to show and so takes no space.
    pub(crate) fn is_empty(&self) -> bool {
        self.title.is_empty() && !self.has_within() && self.value.is_none()
    }

    /// Whether the header is its title alone: no name it is within and no value.
    pub(crate) fn is_title_alone(&self) -> bool {
        !self.has_within() && self.value.is_none()
    }
}

impl From<&str> for Header {
    fn from(title: &str) -> Self {
        Self::from(title.to_owned())
    }
}

impl From<String> for Header {
    fn from(title: String) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }
}

/// What a header shows at its right.
///
/// A bar's label is not shown: the header's title is the label.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HeaderValue {
    Text(String),
    Bar(StatBar),
}

/// Where a header is laid out and at what text sizes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HeaderBox {
    /// The title's line. A within line, when the header has one, sits directly above it.
    pub line: Rect,
    /// The window size the texts' offsets are measured against, as in `ScreenText::offset`.
    pub window: [f32; 2],
    /// Font size of the title.
    pub title_size: f32,
    /// Font size of the value's text.
    pub value_size: f32,
}

/// One text of a header and the widest width it may take: the painter cuts it with an ellipsis
/// there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HeaderText {
    pub text: ScreenText,
    pub widest: f32,
    /// Whether the painter cuts the text at `widest`. A value is never cut: it shows whole, and
    /// its `widest` is only its measured width.
    pub cut: bool,
}

/// A header laid out.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HeaderPaint {
    pub texts: Vec<HeaderText>,
    pub bars: Vec<BarPaint>,
}

/// The height a header takes over a title line `line` points tall: nothing when empty, else the
/// line plus the within line when it has one.
pub(crate) fn height(header: &Header, line: f32) -> f32 {
    if header.is_empty() {
        0.0
    } else if header.has_within() {
        line + WITHIN_LINE
    } else {
        line
    }
}

/// `rect` as the clip of a text.
pub(super) fn screen_rect(rect: Rect) -> ScreenRect {
    ScreenRect {
        min: rect.min,
        max: rect.max,
    }
}

/// Lays `header` out in `at`; `measure` is the width the shell draws a text of some size at.
///
/// The value always shows whole, at the right end of the line. A bar takes up to a quarter of the
/// line (at most 240 points) and shrinks to 24 before the title is cut at what is left.
pub(crate) fn layout(
    header: &Header,
    at: &HeaderBox,
    measure: &dyn Fn(&str, f32) -> f32,
    palette: &Palette,
) -> HeaderPaint {
    if header.is_empty() {
        return HeaderPaint::default();
    }
    let line = at.line;
    let width = line.max[0] - line.min[0];
    let middle = (line.min[1] + line.max[1]) / 2.0;
    let text_at = |text: &str, anchor, x: f32, centre: f32, size, role, clip: Rect| ScreenText {
        text: text.to_owned(),
        anchor,
        offset: [x, centre - at.window[1] / 2.0],
        size,
        color: palette.color(role),
        clip: Some(screen_rect(clip)),
    };
    let mut paint = HeaderPaint::default();
    if header.has_within() {
        let above = Rect {
            min: [line.min[0], line.min[1] - WITHIN_LINE],
            max: [line.max[0], line.min[1]],
        };
        paint.texts.push(HeaderText {
            text: text_at(
                &header.names().collect::<Vec<_>>().join(WITHIN_JOIN),
                Anchor::Left,
                line.min[0],
                line.min[1] - WITHIN_LINE / 2.0,
                CORNER_SIZE,
                PaintRole::HeaderWithin,
                above,
            ),
            widest: width,
            cut: true,
        });
    }
    let value_text = |text: &str| {
        let shown = measure(text, at.value_size);
        let value = text_at(
            text,
            Anchor::Right,
            line.max[0] - at.window[0],
            middle,
            at.value_size,
            PaintRole::Text,
            line,
        );
        (value, shown)
    };
    // The right edge of what the title may use, and the bar's place when there is one.
    let mut title_edge = line.max[0];
    let mut value_texts = Vec::new();
    match &header.value {
        None => {}
        Some(HeaderValue::Text(text)) => {
            let (value, shown) = value_text(text);
            title_edge = line.max[0] - shown - PART_GAP;
            value_texts.push(HeaderText {
                text: value,
                widest: shown,
                cut: false,
            });
        }
        Some(HeaderValue::Bar(bar)) => {
            let mut bar_right = line.max[0];
            if let Some(text) = &bar.text {
                let (value, shown) = value_text(text);
                bar_right = (bar_right - shown - PART_GAP).max(line.min[0]);
                value_texts.push(HeaderText {
                    text: value,
                    widest: shown,
                    cut: false,
                });
            }
            let title_width = if header.title.is_empty() {
                0.0
            } else {
                measure(&header.title, at.title_size) + PART_GAP
            };
            let room = bar_right - line.min[0] - title_width;
            // Never wider than what is left of the line, even where that is under the minimum.
            let bar_width = (width / 4.0)
                .min(MAX_BAR)
                .min(room)
                .max(MIN_BAR)
                .min(bar_right - line.min[0]);
            let start = bar_right - bar_width;
            paint
                .bars
                .push(BarShape::new(bar, palette).paint(start, bar_width, middle));
            title_edge = start - PART_GAP;
        }
    }
    if !header.title.is_empty() {
        paint.texts.push(HeaderText {
            text: text_at(
                &header.title,
                Anchor::Left,
                line.min[0],
                middle,
                at.title_size,
                PaintRole::Text,
                line,
            ),
            widest: (title_edge - line.min[0]).max(0.0),
            cut: true,
        });
    }
    paint.texts.extend(value_texts);
    paint
}
