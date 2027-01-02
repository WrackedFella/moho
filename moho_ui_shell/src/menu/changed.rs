//! Which rows of a screen are changed and not applied, and which are greyed.

use super::Open;

impl<A> Open<A> {
    /// Whether row `row` shows something other than its applied value would show.
    pub(super) fn is_changed(&self, _row: usize) -> bool {
        false
    }

    /// Whether row `row` takes the focus and does nothing when chosen.
    pub(super) fn is_greyed(&self, _row: usize) -> bool {
        false
    }
}
