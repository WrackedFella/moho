//! Short messages a game sends and the shell shows above every open screen for a few seconds.

pub(crate) mod paint;
#[cfg(test)]
mod tests;

use std::num::NonZeroU8;
use std::time::Duration;

use crate::text::Anchor;

/// The default number of toasts on screen at once.
const DEFAULT_LIMIT: NonZeroU8 = NonZeroU8::new(2).expect("2 is not zero");
/// How long a toast fades out after its time, and how long a repeat pulses.
const FADE: Duration = Duration::from_millis(300);
const PULSE: Duration = Duration::from_millis(300);

/// One message and how far its time has run.
#[derive(Debug)]
struct Toast {
    /// The game's name for this toast, never shown; `None` for a toast matched by its text.
    name: Option<String>,
    text: String,
    /// Unheld time since the message last arrived.
    age: Duration,
    /// Unheld time since the message last repeated; at least `PULSE` once there is no pulse.
    since_repeat: Duration,
    /// The time this message shows for, from the settings when it arrived.
    show_for: Duration,
}

/// A toast as drawn: its text, its opacity and how strongly its strip pulses, both 0 to 1.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shown<'a> {
    pub(crate) text: &'a str,
    pub(crate) opacity: f32,
    pub(crate) pulse: f32,
}

/// The messages a game has sent that are not gone yet, newest first.
#[derive(Debug, Default)]
pub struct Toasts {
    settings: ToastSettings,
    held: bool,
    list: Vec<Toast>,
}

impl Toasts {
    /// A new place applies at once; a new time and limit count from the next message.
    pub fn set_settings(&mut self, settings: ToastSettings) {
        self.settings = settings;
    }

    /// Shows `text` on top. A message equal to one showing replaces it, with its full time and a
    /// pulse; one past the limit drops the bottom toast at once. A blank message is not shown.
    pub fn send(&mut self, text: impl Into<String>) {
        self.put(None, text.into());
    }

    /// Shows `text` on top as the toast called `name`. It replaces the toast of that name if one
    /// is up, whatever either says, with its full time and a pulse; otherwise it is a new toast.
    /// A blank message is not shown and leaves the toast of that name as it was.
    pub fn send_named(&mut self, name: impl Into<String>, text: impl Into<String>) {
        self.put(Some(name.into()), text.into());
    }

    /// Whether the toast called `name` is not gone yet: showing, fading out or held. Toasts run
    /// on frame time, so the simulation must not read this.
    #[must_use]
    pub fn is_up(&self, name: &str) -> bool {
        self.list
            .iter()
            .any(|toast| toast.name.as_deref() == Some(name))
    }

    /// The shared replace step: a toast with an equal name replaces one with that name, an unnamed
    /// one replaces an unnamed toast with equal text, and the two kinds never match.
    fn put(&mut self, name: Option<String>, text: String) {
        if text.trim().is_empty() {
            tracing::warn!("a blank toast message was not shown");
            return;
        }
        let repeated = self.list.iter().position(|toast| match &name {
            Some(_) => toast.name == name,
            None => toast.name.is_none() && toast.text == text,
        });
        if let Some(at) = repeated {
            self.list.remove(at);
        }
        self.list.insert(
            0,
            Toast {
                name,
                text,
                age: Duration::ZERO,
                since_repeat: if repeated.is_some() {
                    Duration::ZERO
                } else {
                    PULSE
                },
                show_for: self.settings.show_for,
            },
        );
        self.list.truncate(usize::from(self.settings.limit.get()));
    }

    /// While held, no toast shows and none loses time.
    pub fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    /// Removes every toast at once, with no fade.
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// Runs the toasts' time on by `dt`. Call once per `Game::frame` with its frame time; a game
    /// that never calls it keeps its toasts forever.
    pub fn advance(&mut self, dt: Duration) {
        if self.held {
            return;
        }
        for toast in &mut self.list {
            toast.age = toast.age.saturating_add(dt);
            toast.since_repeat = toast.since_repeat.saturating_add(dt);
        }
        self.list
            .retain(|toast| toast.age < toast.show_for.saturating_add(FADE));
    }

    /// The messages on screen, newest first, fading ones included; none while held.
    pub fn showing(&self) -> impl Iterator<Item = &str> {
        self.visible().map(|shown| shown.text)
    }

    /// What to draw, newest first; nothing while held.
    pub(crate) fn visible(&self) -> impl Iterator<Item = Shown<'_>> {
        let list: &[Toast] = if self.held { &[] } else { &self.list };
        list.iter().map(|toast| Shown {
            text: &toast.text,
            opacity: match toast.age.checked_sub(toast.show_for) {
                Some(fading) => 1.0 - fading.as_secs_f32() / FADE.as_secs_f32(),
                None => 1.0,
            },
            pulse: match PULSE.checked_sub(toast.since_repeat) {
                Some(left) => left.as_secs_f32() / PULSE.as_secs_f32(),
                None => 0.0,
            },
        })
    }

    pub(crate) fn place(&self) -> (Anchor, [i16; 2]) {
        (self.settings.anchor, self.settings.offset)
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
