//! The layout of an item's overlay inside its cell: the name at the top, the words at the foot and
//! the icon between them.

use super::Overlay;
use crate::menu::Rect;

/// Font size of the name an overlaid cell shows, in points.
pub(crate) const NAME_SIZE: f32 = 12.0;
/// Font size of an overlay's words, in points.
pub(crate) const WORDS_SIZE: f32 = 10.0;
/// The largest side of an overlay's icon, in points.
pub(crate) const ICON_MAX: f32 = 40.0;
/// The room an icon needs to be drawn at all, in points.
pub(crate) const ICON_MIN: f32 = 8.0;

/// One line of text laid out: the text as drawn, after any cut with an ellipsis, and the rect it
/// takes, as wide as `measure` says the text is and as tall as its font size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub text: String,
    pub rect: Rect,
}

/// Where the parts of an overlay sit in a cell.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayLayout {
    /// The item's name, one line at the top, at [`NAME_SIZE`].
    pub name: Line,
    /// The words, centred at the foot on one or two lines, at [`WORDS_SIZE`].
    pub words: Vec<Line>,
    /// The icon's square; `None` when there is no icon to draw or no room for one.
    pub icon: Option<Rect>,
}

/// Lays out `overlay` and the item's `name` in the cell `rect`; `measure` is the width of a line
/// of text at a font size.
pub(crate) fn layout(
    rect: Rect,
    name: &str,
    overlay: &Overlay,
    measure: &dyn Fn(&str, f32) -> f32,
) -> OverlayLayout {
    let _ = (rect, name, overlay, measure);
    let _ = (NAME_SIZE, WORDS_SIZE, ICON_MAX, ICON_MIN);
    OverlayLayout {
        name: Line {
            text: String::new(),
            rect: Rect {
                min: [0.0; 2],
                max: [0.0; 2],
            },
        },
        words: Vec::new(),
        icon: None,
    }
}
