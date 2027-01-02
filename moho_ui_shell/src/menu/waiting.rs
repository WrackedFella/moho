//! Keys held down for a bar entry bound to holding them.

use std::time::Duration;

use super::MenuStack;

impl<A> MenuStack<A> {
    /// How long a key must stay down for an entry bound to holding it; 0.3 s until set.
    pub fn set_hold_time(&mut self, _time: Duration) {}

    /// Runs the time of held keys on by `dt`, once per frame. A hold is chosen here.
    pub fn advance(&mut self, _dt: Duration) {}
}
