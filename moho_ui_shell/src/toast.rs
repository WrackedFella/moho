//! Short messages a game sends and the shell shows above every open screen for a few seconds.

pub(crate) mod paint;
#[cfg(test)]
mod tests;

use std::num::NonZeroU8;
use std::time::Duration;

use crate::text::Anchor;

/// The default number of toasts on screen at once.
const DEFAULT_LIMIT: NonZeroU8 = NonZeroU8::new(2).expect("2 is not zero");

/// The messages a game has sent that are not gone yet, newest first.
#[derive(Debug, Default)]
pub struct Toasts {}

impl Toasts {
    pub fn set_settings(&mut self, _settings: ToastSettings) {}

    pub fn send(&mut self, _text: impl Into<String>) {}

    /// While held, no toast shows and none loses time.
    pub fn set_held(&mut self, _held: bool) {}

    /// Removes every toast at once, with no fade.
    pub fn clear(&mut self) {}

    /// Runs the toasts' time on by `dt`. Call once per `Game::frame` with its frame time; a game
    /// that never calls it keeps its toasts forever.
    pub fn advance(&mut self, _dt: Duration) {}

    /// The messages on screen, newest first, fading ones included; none while held.
    pub fn showing(&self) -> impl Iterator<Item = &str> {
        std::iter::empty()
    }
}

/// How long toasts show, how many show at once, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastSettings {
    /// How long a toast shows before it fades out.
    pub show_for: Duration,
    /// The most toasts on screen at once.
    pub limit: NonZeroU8,
    /// The point of the screen the stack is placed from.
    pub anchor: Anchor,
    /// Points from the anchor, x right and y down.
    pub offset: [i16; 2],
}

impl Default for ToastSettings {
    fn default() -> Self {
        Self {
            show_for: Duration::from_secs(3),
            limit: DEFAULT_LIMIT,
            anchor: Anchor::Top,
            offset: [0, 24],
        }
    }
}
