//! What a placed control does, and whose use of it counts.

/// What using a control in the arena does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Start the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level marker names, or `None` for a name not on the list.
    pub fn parse(_name: &str) -> Option<Self> {
        None
    }

    /// Whether the action changes the match for everyone, so only the host may use it.
    pub fn is_host_action(self) -> bool {
        false
    }

    /// Whether a use from player `slot` counts: host actions only from slot 0.
    pub fn honored_from(self, _slot: u8) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::parse("next_wave").expect("next_wave is on the list");

        assert!(action.is_host_action());
        assert!(action.honored_from(0));
        assert!(!action.honored_from(1));
        assert!(!action.honored_from(u8::MAX));
    }

    #[test]
    fn an_unknown_or_empty_action_name_parses_to_nothing() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
        assert_eq!(ControlAction::parse("god_mode"), None);
        assert_eq!(ControlAction::parse(""), None);
        assert_eq!(ControlAction::parse("Next_Wave"), None);
    }
}
