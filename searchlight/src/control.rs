//! What a placed control does when used, and who may use it.

/// An action a placed control can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ControlAction {
    /// Calls the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action named `name` in a level marker, if it is on the list.
    pub fn parse(_name: &str) -> Option<Self> {
        None
    }

    /// Whether only the host may use this action.
    pub fn is_host_action(self) -> bool {
        false
    }

    /// Whether a use by player `slot` is honored: host actions only from slot 0.
    pub fn honored_from(self, _slot: u8) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        assert!(action.is_host_action());
        assert!(action.honored_from(0));
        assert!(!action.honored_from(1));
        assert!(!action.honored_from(u8::MAX));
    }

    #[test]
    fn next_wave_parses_from_its_marker_name() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn names_off_the_list_do_not_parse() {
        for name in ["", "nextwave", "Next_Wave", "next_wave ", "god_mode"] {
            assert_eq!(ControlAction::parse(name), None, "name {name:?}");
        }
    }
}
