//! What a placed arena control does when the player uses it, and who may use it.

/// An action a placed control can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Calls the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level's `action` property names, or `None` when it names none on the list.
    pub fn parse(_name: &str) -> Option<Self> {
        todo!("parse a control action name")
    }

    /// Whether the action changes the match for everyone, so only the host may call it.
    pub fn is_host_action(self) -> bool {
        todo!("say whether the action is a host action")
    }

    /// Whether a use from player `slot` is honored: a host action only from slot 0.
    pub fn honored_from(self, _slot: u8) -> bool {
        todo!("apply the host rule to the slot")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        let from_host = action.honored_from(0);
        let from_second = action.honored_from(1);
        let from_last = action.honored_from(u8::MAX);

        assert!(action.is_host_action());
        assert!(from_host);
        assert!(!from_second);
        assert!(!from_last);
    }

    #[test]
    fn next_wave_is_the_name_of_the_next_wave_action() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn a_name_not_on_the_list_parses_to_nothing() {
        for name in ["", "open_door", "next wave", "next"] {
            assert_eq!(ControlAction::parse(name), None, "{name:?}");
        }
    }
}
