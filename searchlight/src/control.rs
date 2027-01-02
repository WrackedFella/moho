//! What a placed control does when the player uses it, and who may use it.

/// What using a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Starts the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level marker's `action` value names, or `None` when it names no action.
    pub fn parse(_name: &str) -> Option<Self> {
        todo!("parse a control action name")
    }

    /// Whether the action changes the whole game, so only the host may use it.
    pub fn is_host_action(self) -> bool {
        todo!("say which actions are host actions")
    }

    /// Whether a use of this control by player slot `slot` is honored.
    pub fn honored_from(self, _slot: u8) -> bool {
        todo!("honor host actions from slot 0 only")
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
