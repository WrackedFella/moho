//! What a placed control can do, and whose use of it the host honors.

/// An action a level's control marker names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Starts the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a marker's `action` value names, or `None` when it is not on the list.
    pub fn parse(_name: &str) -> Option<Self> {
        None
    }

    /// Whether the action changes the whole game rather than one player.
    pub fn is_host_action(self) -> bool {
        false
    }

    /// Whether a use of this action from player `slot` is honored: host actions only from slot 0.
    pub fn honored_from(self, _slot: u8) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        let from_the_host = action.honored_from(0);
        let from_other_slots: Vec<bool> = [1, 2, 7, u8::MAX]
            .into_iter()
            .map(|slot| action.honored_from(slot))
            .collect();

        assert!(action.is_host_action());
        assert!(from_the_host);
        assert_eq!(from_other_slots, [false; 4]);
    }

    #[test]
    fn parse_names_the_listed_action_exactly() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn parse_refuses_a_name_not_on_the_list() {
        let refused = [
            "",
            "wave",
            "next-wave",
            "Next_Wave",
            " next_wave",
            "next_wave ",
        ];

        for name in refused {
            assert_eq!(ControlAction::parse(name), None, "{name:?}");
        }
    }
}
