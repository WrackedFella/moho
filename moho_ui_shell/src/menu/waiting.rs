//! Keys held down for a bar entry bound to holding them: a press that could be either a tap or a
//! hold waits, holding the two events it can end in, until the release or the hold time.

use std::time::Duration;

use moho_input::bindings::Input;

use super::{MenuEvent, MenuStack};

/// How long a key must stay down for an entry bound to holding it, until the game sets one.
pub(super) const DEFAULT_HOLD_TIME: Duration = Duration::from_millis(300);

/// A key that is down and could still be a tap or a hold. Both events are made at the press, so
/// a later selection, bar or list change cannot alter them.
#[derive(Debug)]
pub(super) struct Waiting<A> {
    key: Input,
    /// Sent when the key is let go first; `None` when no press entry is its tap.
    tap: Option<MenuEvent<A>>,
    /// Sent when the key has been down for the hold time.
    hold: MenuEvent<A>,
    elapsed: Duration,
}

impl<A> Waiting<A> {
    pub(super) fn is_on(&self, key: Input) -> bool {
        self.key == key
    }

    pub(super) fn new(key: Input, tap: Option<MenuEvent<A>>, hold: MenuEvent<A>) -> Self {
        Self {
            key,
            tap,
            hold,
            elapsed: Duration::ZERO,
        }
    }
}

impl<A> MenuStack<A> {
    /// Sets how long a key must stay down for an entry bound to holding it; 0.3 s until set. It
    /// survives push, pop and clear.
    pub fn set_hold_time(&mut self, time: Duration) {
        self.hold_time = time;
    }

    /// Runs the time of held keys on by `dt`, once per frame, and chooses each hold whose time is
    /// reached. The frame in which a key went down counts in full, so a hold can come up to one
    /// frame early. A game that never calls this gets taps and no holds, and takes the events
    /// after this call too, since a hold arrives with no input.
    pub fn advance(&mut self, dt: Duration) {
        let hold_time = self.hold_time;
        for waiting in &mut self.waiting {
            waiting.elapsed += dt;
        }
        let (reached, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|waiting| waiting.elapsed >= hold_time);
        self.waiting = waiting;
        self.events
            .extend(reached.into_iter().map(|waiting| waiting.hold));
    }

    /// Starts waiting on `key`, forgetting an earlier wait on it whose release was never seen.
    pub(super) fn start_waiting(
        &mut self,
        key: Input,
        tap: Option<MenuEvent<A>>,
        hold: MenuEvent<A>,
    ) {
        self.waiting.retain(|waiting| !waiting.is_on(key));
        self.waiting.push(Waiting::new(key, tap, hold));
    }

    /// Ends the wait on `key`, if any, with its tap.
    pub(super) fn end_waiting(&mut self, key: Input) {
        if let Some(at) = self.waiting.iter().position(|waiting| waiting.is_on(key)) {
            self.events.extend(self.waiting.remove(at).tap);
        }
    }
}
