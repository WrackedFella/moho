//! The header line over a frame, a list or a Details card: a title at the left, what it is inside
//! on a dimmer line above, and a value (text or a bar) at the right.

use crate::menu::Rect;
use crate::paint_role::Palette;
use crate::text::ScreenText;
use crate::tooltip::{BarPaint, StatBar};

/// The line over a frame, a list or a Details card. An empty one takes no space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub title: String,
    /// What the title is inside, outermost first; drawn dimmer on a line above it.
    pub within: Vec<String>,
    /// Shown at the right.
    pub value: Option<HeaderValue>,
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
}

/// A header laid out.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HeaderPaint {
    pub texts: Vec<HeaderText>,
    pub bars: Vec<BarPaint>,
}

/// The height a header takes over a title line `line` points tall: nothing when empty, the line,
/// and an 18-point line more when it has a within line.
pub(crate) fn height(_header: &Header, _line: f32) -> f32 {
    todo!("header height")
}

/// Lays `header` out in `at`; `measure` is the width the shell draws a text of some size at.
pub(crate) fn layout(
    _header: &Header,
    _at: &HeaderBox,
    _measure: &dyn Fn(&str, f32) -> f32,
    _palette: &Palette,
) -> HeaderPaint {
    todo!("header layout")
}
