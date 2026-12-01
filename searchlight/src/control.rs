//! What a placed control does when the player uses it, and who may ask.

/// The actions a control can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Starts the next wave once the running one is cleared.
    NextWave,
}

impl ControlAction {
    /// The action a level's `action` property names, or `None` for any other text.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether the action changes the game for everyone, so only the host may ask.
    pub fn is_host_action(self) -> bool {
        match self {
            Self::NextWave => true,
        }
    }

    /// Whether a use from player slot `slot` is acted on.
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

        let from_the_host = action.honored_from(0);
        let from_others = [1, 2, 7, u8::MAX].map(|slot| action.honored_from(slot));

        assert!(action.is_host_action());
        assert!(from_the_host);
        assert_eq!(from_others, [false; 4]);
    }

    #[test]
    fn next_wave_is_the_only_name_that_parses_to_next_wave() {
        let names = [
            "next_wave",
            "",
            "NextWave",
            "next_wave ",
            "Next_Wave",
            "wave",
        ];

        let parsed = names.map(ControlAction::parse);

        assert_eq!(
            parsed,
            [Some(ControlAction::NextWave), None, None, None, None, None]
        );
    }
}
