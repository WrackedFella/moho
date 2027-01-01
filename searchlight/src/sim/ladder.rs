//! The player on a ladder: getting on, climbing and leaving it.

use super::SearchlightSim;

impl SearchlightSim {
    /// The ladder the player could get on with a use press now, the same answer the prompt and
    /// the press read.
    #[must_use]
    pub fn ladder_in_reach(&self) -> Option<u16> {
        None
    }

    /// The ladder the player is on, getting on or climbing, if any.
    #[must_use]
    pub fn on_ladder(&self) -> Option<u16> {
        None
    }
}
