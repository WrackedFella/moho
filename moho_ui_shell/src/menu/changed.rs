//! Which rows of a screen are changed and not applied, and which are greyed.
//!
//! Both answers are read from the applied and the staged values each time they are asked, so
//! nothing needs clearing when a screen is applied, replaced or closed.

use crate::settings::EngineSetting;

use super::{MenuItem, Open};

impl<A> Open<A> {
    /// Whether row `row` shows something other than its applied value would show. A `Control`
    /// row is changed as its game says.
    pub(super) fn is_changed(&self, row: usize) -> bool {
        match self.screen.items.get(row) {
            Some(MenuItem::Setting(setting)) => self.engine_changed(*setting),
            Some(MenuItem::GameSlider(slider)) => {
                self.game_value(slider) != self.applied_value(&slider.key, slider.value)
            }
            Some(MenuItem::GameChoice(choice)) => {
                let applied = choice.position(self.applied_value(&choice.key, choice.value));
                self.choice_value(choice) != applied
            }
            Some(MenuItem::Control { changed, .. }) => *changed,
            _ => false,
        }
    }

    /// Whether row `row` takes the focus and does nothing when chosen. `Apply` is greyed while no
    /// row the engine stages is changed; a `Button` is greyed as its game says.
    pub(super) fn is_greyed(&self, row: usize) -> bool {
        match self.screen.items.get(row) {
            Some(MenuItem::Apply) => !(0..self.screen.items.len()).any(|other| {
                matches!(
                    self.screen.items[other],
                    MenuItem::Setting(_) | MenuItem::GameSlider(_) | MenuItem::GameChoice(_)
                ) && self.is_changed(other)
            }),
            Some(MenuItem::Button { greyed, .. }) => *greyed,
            _ => false,
        }
    }

    /// Whether the staged `setting` shows other than the applied one does.
    fn engine_changed(&self, setting: EngineSetting) -> bool {
        match (&self.staged, &self.screen.settings) {
            (Some(staged), Some(applied)) => {
                staged.value_text(setting) != applied.value_text(setting)
            }
            _ => false,
        }
    }
}
