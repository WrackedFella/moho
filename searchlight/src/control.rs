//! The actions a placed control can carry, and who may trigger them.

/// What using a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ControlAction {
    /// Calls the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level names, or `None` for a name not on the list.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether only the host may trigger it.
    pub fn is_host_action(self) -> bool {
        match self {
            Self::NextWave => true,
        }
    }

    /// Whether a use from player `slot` triggers it: a host action only from slot 0.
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
        let from_others: Vec<bool> = [1, 2, 3, u8::MAX]
            .into_iter()
            .map(|slot| action.honored_from(slot))
            .collect();

        assert!(action.is_host_action());
        assert!(from_host);
        assert_eq!(from_others, [false; 4]);
    }

    #[test]
    fn the_action_names_a_level_may_use_parse_and_others_do_not() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
        assert_eq!(ControlAction::parse("Next_Wave"), None);
        assert_eq!(ControlAction::parse("god_mode"), None);
        assert_eq!(ControlAction::parse(""), None);
    }
}
