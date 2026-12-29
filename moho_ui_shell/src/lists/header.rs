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
    pub value: Option<HeaderValue>,
    /// A row of tabs under the title. Boxed so that `ColumnPart::Details(Header)` stays small.
    pub tabs: Option<Box<super::Tabs>>,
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
        self.title.is_empty() && !self.has_within() && self.value.is_none() && !self.has_tabs()
    }

    /// Whether the header is its title alone: no name it is within, no value and no tabs.
    pub(crate) fn is_title_alone(&self) -> bool {
        !self.has_within() && self.value.is_none() && !self.has_tabs()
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
    pub title_size: f32,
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
/// line plus the within line when it has one and the line of tabs when it has some.
pub(crate) fn height(header: &Header, line: f32) -> f32 {
    if header.is_empty() {
        return 0.0;
    }
    let within = if header.has_within() {
        WITHIN_LINE
    } else {
        0.0
    };
    line + within + super::tabs::row_height(header)
}

/// `rect` as the clip of a text.
pub(super) fn screen_rect(rect: Rect) -> ScreenRect {
    ScreenRect {
        min: rect.min,
        max: rect.max,
    }
}

/// Lays out `header` while it has the focus: its title in the focus colour and `prompts` at the
/// right in place of its value and bar, which come back when the focus leaves. With no prompt to
/// draw (all are hidden) the value and bar stay.
pub(crate) fn layout_focused(
    header: &Header,
    at: &HeaderBox,
    prompts: Vec<HeaderText>,
    measure: &dyn Fn(&str, f32) -> f32,
    palette: &Palette,
) -> HeaderPaint {
    let shown = Header {
        value: if prompts.is_empty() {
            header.value.clone()
        } else {
            None
        },
        ..header.clone()
    };
    let mut paint = layout(&shown, at, measure, palette);
    let edge = prompts.iter().fold(at.line.max[0], |edge, prompt| {
        edge.min(prompt.text.offset[0] + at.window[0] - prompt.widest)
    });
    for title in paint.texts.iter_mut().filter(|shown| {
        shown.text.anchor == Anchor::Left
            && shown.text.size == at.title_size
            && shown.text.text == header.title
    }) {
        title.text.color = palette.color(PaintRole::TextFocused);
        if !prompts.is_empty() {
            title.widest = title
                .widest
                .min((edge - PART_GAP - at.line.min[0]).max(0.0));
        }
    }
    paint.texts.extend(prompts);
    paint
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
    // A value is never cut, so its widest width is its own.
    let value_text = |text: &str| HeaderText {
        text: text_at(
            text,
            Anchor::Right,
            line.max[0] - at.window[0],
            middle,
            at.value_size,
            PaintRole::Text,
            line,
        ),
        widest: measure(text, at.value_size),
        cut: false,
    };
    // The right edge of what the title may use, and the bar's place when there is one.
    let mut title_edge = line.max[0];
    let mut value_texts = Vec::new();
    match &header.value {
        None => {}
        Some(HeaderValue::Text(text)) => {
            let value = value_text(text);
            title_edge = line.max[0] - value.widest - PART_GAP;
            value_texts.push(value);
        }
        Some(HeaderValue::Bar(bar)) => {
            let mut bar_right = line.max[0];
            if let Some(text) = &bar.text {
                let value = value_text(text);
                bar_right = (bar_right - value.widest - PART_GAP).max(line.min[0]);
                value_texts.push(value);
            }
            let title_width = if header.title.is_empty() {
                0.0
            } else {
                measure(&header.title, at.title_size) + PART_GAP
            };
            let available = bar_right - line.min[0];
            let quarter = width / 4.0;
            let capped = quarter.min(MAX_BAR);
            let room = available - title_width;
            let shrunk = capped.min(room);
            let floored = shrunk.max(MIN_BAR);
            // Never wider than what is left of the line, even where that is under the minimum.
            let bar_width = floored.min(available);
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
