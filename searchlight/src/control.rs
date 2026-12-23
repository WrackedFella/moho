//! What a placed control does when the player uses it, and who may use it.

/// An action a control in the arena performs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ControlAction {
    /// Calls the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level marker names, or `None` when the name is not on the list.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether only the host may trigger this action.
    pub fn is_host_action(self) -> bool {
        match self {
            Self::NextWave => true,
        }
    }

    /// Whether a use from player `slot` triggers this action: host actions only from slot 0.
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
        let from_others = [1u8, 2, 3, u8::MAX].map(|slot| action.honored_from(slot));

        assert!(action.is_host_action());
        assert!(from_host);
        assert_eq!(from_others, [false; 4]);
    }

    #[test]
    fn next_wave_parses_by_its_marker_name() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn an_unknown_or_empty_action_name_does_not_parse() {
        for name in ["", "nextwave", "NEXT_WAVE", "next_wave ", "god_mode"] {
            assert_eq!(ControlAction::parse(name), None, "name {name:?}");
        }
    }
}
