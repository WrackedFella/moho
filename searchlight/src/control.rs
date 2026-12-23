//! What a placed control does when the player uses it, and who may use it.

/// The slot of the host player, the only one a host action is honored from.
pub const HOST_SLOT: u8 = 0;

/// An action a level's control marker may name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Start the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action named `name` in a level, or `None` when the list has no such action.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether only the host may use this action.
    pub fn is_host_action(self) -> bool {
        match self {
            Self::NextWave => true,
        }
    }

    /// Whether a use from player `slot` takes effect.
    pub fn honored_from(self, slot: u8) -> bool {
        !self.is_host_action() || slot == HOST_SLOT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_wave_parses_from_its_level_name() {
        assert_eq!(
            ControlAction::parse("next_wave"),
            Some(ControlAction::NextWave)
        );
    }

    #[test]
    fn an_unknown_or_empty_or_miscased_name_does_not_parse() {
        for name in ["", "nextwave", "Next_Wave", "next_wave ", "god_mode"] {
            assert_eq!(ControlAction::parse(name), None, "name {name:?}");
        }
    }

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        assert!(action.is_host_action());
        assert!(action.honored_from(0));
        for slot in [1, 2, 7, u8::MAX] {
            assert!(!action.honored_from(slot), "slot {slot}");
        }
    }
}
