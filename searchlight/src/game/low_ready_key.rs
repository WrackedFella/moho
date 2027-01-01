//! The low-ready key as pressed, so a press that turns out to be Alt+Tab can be taken back.

use searchlight_rules::{CarryRequest, Chosen};

/// The low-ready key as pressed, so a press that turns out to be Alt+Tab can be taken back.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LowReadyKey {
    down: bool,
    /// The carry before the toggle this press sent, while the key is still down.
    before: Option<CarryRequest>,
    /// The carry to put back on the next command.
    restore: Option<CarryRequest>,
}

impl LowReadyKey {
    /// A real press of an input bound to the key.
    pub(super) fn pressed(&mut self) {
        self.down = true;
    }

    /// A real release of an input bound to the key: the press was meant.
    pub(super) fn released(&mut self) {
        self.down = false;
        self.before = None;
    }

    /// The command sent a `Toggle` on a tick when the sim's chosen carry was `chosen`.
    pub(super) fn sent_toggle(&mut self, chosen: Chosen) {
        if self.down {
            self.before = Some(match chosen {
                Chosen::LowReady => CarryRequest::Lower,
                Chosen::Shouldered => CarryRequest::Raise,
            });
        }
    }

    /// The window lost focus or changed mode: a press still down was the system's, not the
    /// player's, so its carry is put back on the next command.
    pub(super) fn window_left(&mut self) {
        // A second event before the next command must not drop a restore the first one made.
        if let Some(before) = self.before.take() {
            self.restore = Some(before);
        }
        self.down = false;
    }

    /// The console, a screen or entering play took the input: the press is not taken back.
    pub(super) fn cleared(&mut self) {
        self.before = None;
        self.down = false;
    }

    /// The carry to put back, once, in place of the key's own request.
    pub(super) fn take_restore(&mut self) -> Option<CarryRequest> {
        self.restore.take()
    }
}
