//! A row of tabs under a header's title.

use moho_input::bindings::Binding;

/// A row of tabs under a header's title. The game shows what the current one stands for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tabs {
    pub tabs: Vec<Tab>,
    /// The index of the current tab. `None` is the one way to say no tab is current; a `Some` past
    /// the end draws no tab as current and never panics, because the game can shorten its row
    /// between frames.
    pub current: Option<usize>,
    /// Pick the tab before or after the current one; the ends join and greyed tabs are passed over.
    pub previous: Vec<Binding>,
    pub next: Vec<Binding>,
}

/// One tab of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub label: String,
    pub greyed: bool,
}

impl From<&str> for Tab {
    fn from(label: &str) -> Self {
        Self::from(label.to_owned())
    }
}

impl From<String> for Tab {
    fn from(label: String) -> Self {
        Self {
            label,
            greyed: false,
        }
    }
}
