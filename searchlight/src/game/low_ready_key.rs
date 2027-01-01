//! The low-ready key as pressed, so a press that turns out to be Alt+Tab can be taken back.

use searchlight_rules::CarryRequest;

/// The low-ready key as pressed, so a press that turns out to be Alt+Tab can be taken back.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LowReadyKey {
    pub(super) down: bool,
    /// The carry before the toggle this press sent, while the key is still down.
    pub(super) before: Option<CarryRequest>,
    /// The carry to put back on the next command.
    pub(super) restore: Option<CarryRequest>,
}
