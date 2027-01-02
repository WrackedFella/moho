//! What a placed control does when the player uses it, and who may use it.

/// What using a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Starts the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level marker's `action` value names, or `None` when it names no action.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether the action changes the whole game, so only the host may use it.
    pub fn is_host_action(self) -> bool {
        match self {
            Self::NextWave => true,
        }
    }

    /// Whether a use of this control by player slot `slot` is honored: host actions come
    /// from slot 0 only.
    pub fn honored_from(self, slot: u8) -> bool {
        !self.is_host_action() || slot == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_wave_parses_from_its_marker_name() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn a_name_not_on_the_list_parses_to_nothing() {
        for name in ["", "nextwave", "Next_Wave", "next_wave ", "god_mode"] {
            assert_eq!(ControlAction::parse(name), None, "{name:?}");
        }
    }

    #[test]
    fn next_wave_is_a_host_action() {
        assert!(ControlAction::NextWave.is_host_action());
    }

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        assert!(action.honored_from(0));
        for slot in [1, 2, 7, u8::MAX] {
            assert!(!action.honored_from(slot), "slot {slot}");
        }
    }
}
