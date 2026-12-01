//! What a placed control does when the player uses it, and who may use it.

/// An action a level's control marker can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Calls the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a marker's `action` value names, or `None` when it is not on the list.
    pub fn parse(_name: &str) -> Option<Self> {
        None
    }

    /// Whether the action changes the match for everyone, so only the host may use it.
    pub fn is_host_action(self) -> bool {
        false
    }

    /// Whether a use from player slot `slot` may apply the action.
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

        let from_host = action.honored_from(0);
        let from_others: Vec<bool> = [1, 2, 7, 255]
            .into_iter()
            .map(|slot| action.honored_from(slot))
            .collect();

        assert!(action.is_host_action());
        assert!(from_host);
        assert_eq!(from_others, [false; 4]);
    }

    #[test]
    fn parse_accepts_only_the_listed_action_names() {
        let listed = ControlAction::parse("next_wave");
        let unknown: Vec<Option<ControlAction>> = ["", "nextwave", "next wave", "god_mode", "wave"]
            .into_iter()
            .map(ControlAction::parse)
            .collect();

        assert_eq!(listed, Some(ControlAction::NextWave));
        assert_eq!(unknown, [None; 5]);
    }
}
