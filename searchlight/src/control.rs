//! What a placed control does when the player uses it.

/// An action a level's control marker can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ControlAction {
    /// Calls the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a marker's `action` value names, `None` for any other text.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether the action changes the whole game rather than the player who used it.
    pub fn is_host_action(self) -> bool {
        match self {
            Self::NextWave => true,
        }
    }

    /// Whether a use from player `slot` takes effect: host actions only from slot 0.
    pub fn honored_from(self, slot: u8) -> bool {
        !self.is_host_action() || slot == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        let from_host = action.honored_from(0);
        let from_others = [1, 2, 7, u8::MAX].map(|slot| action.honored_from(slot));

        assert!(action.is_host_action());
        assert!(from_host);
        assert_eq!(from_others, [false; 4]);
    }

    #[test]
    fn the_next_wave_action_is_named_next_wave() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn an_unknown_empty_or_misspelled_action_names_nothing() {
        for name in [
            "",
            "nextwave",
            "next wave",
            "Next_Wave",
            "next_wave ",
            "god_mode",
        ] {
            assert_eq!(ControlAction::parse(name), None, "{name:?}");
        }
    }
}
