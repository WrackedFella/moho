//! What a placed control does when the player uses it, and who may use it.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use searchlight_rules::prelude::ItemId;

/// The action a placed control triggers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Starts the next wave once the running one is cleared.
    NextWave,
    /// Puts `count` of the item `item` in the player's inventory.
    Give { item: ItemId, count: NonZeroU32 },
    /// Saves the player's place and look as the level's one checkpoint.
    SaveCheckpoint,
    /// Puts the player back at the checkpoint, or at the level's start when none is saved.
    ReturnToCheckpoint,
}

impl ControlAction {
    /// The action a marker's `properties` name, or `None` when they name none on the list or a
    /// give lacks its `item` or has a `count` that is not a positive whole number.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Option<Self> {
        let name = properties.get("action")?;
        if name != "give" {
            return Self::parse(name);
        }
        let item = properties
            .get("item")
            .filter(|item| !item.is_empty() && item.trim() == item.as_str())?;
        let count = match properties.get("count") {
            Some(text) if text.bytes().all(|byte| byte.is_ascii_digit()) => {
                text.parse::<NonZeroU32>().ok()?
            }
            Some(_) => return None,
            None => NonZeroU32::MIN,
        };
        Some(Self::Give {
            item: ItemId::new(item.as_str()),
            count,
        })
    }

    /// The action with no further properties that an `action` value names, or `None` when it
    /// names none of those (`give` needs its item, so `from_properties` reads it).
    fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            "save_checkpoint" => Some(Self::SaveCheckpoint),
            "return_to_checkpoint" => Some(Self::ReturnToCheckpoint),
            _ => None,
        }
    }

    /// Whether only the host may trigger this action.
    pub fn is_host_action(&self) -> bool {
        match self {
            Self::NextWave => true,
            Self::Give { .. } | Self::SaveCheckpoint | Self::ReturnToCheckpoint => false,
        }
    }

    /// Whether the player in `slot` may trigger this action: a host action only from slot 0.
    pub fn honored_from(&self, slot: u8) -> bool {
        !self.is_host_action() || slot == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_action_is_honored_only_from_slot_zero() {
        let action = ControlAction::NextWave;

        let honored: Vec<bool> = [0, 1, 2, u8::MAX]
            .into_iter()
            .map(|slot| action.honored_from(slot))
            .collect();

        assert!(action.is_host_action());
        assert_eq!(honored, [true, false, false, false]);
    }

    #[test]
    fn parse_names_each_action_and_refuses_anything_else() {
        let named =
            ["next_wave", "save_checkpoint", "return_to_checkpoint"].map(ControlAction::parse);
        let refused = [
            "",
            "bogus",
            "Next_Wave",
            "next wave",
            " next_wave",
            "next_wave ",
            "Save_Checkpoint",
            "save checkpoint",
            " save_checkpoint",
            "save_checkpoint ",
            "Return_To_Checkpoint",
            "return to checkpoint",
            "return_to_checkpoint ",
            "checkpoint",
        ]
        .map(ControlAction::parse);

        assert_eq!(
            named,
            [
                Some(ControlAction::NextWave),
                Some(ControlAction::SaveCheckpoint),
                Some(ControlAction::ReturnToCheckpoint),
            ]
        );
        assert_eq!(refused, [const { None }; 14]);
    }

    #[test]
    fn from_properties_names_the_checkpoint_actions() {
        let save = properties(&[("action", "save_checkpoint")]);
        let back = properties(&[("action", "return_to_checkpoint")]);

        let parsed = [save, back].map(|p| ControlAction::from_properties(&p));

        assert_eq!(
            parsed,
            [
                Some(ControlAction::SaveCheckpoint),
                Some(ControlAction::ReturnToCheckpoint),
            ]
        );
    }

    #[test]
    fn checkpoint_actions_are_not_host_actions() {
        let actions = [
            ControlAction::SaveCheckpoint,
            ControlAction::ReturnToCheckpoint,
        ];

        for action in actions {
            let honored: Vec<bool> = [0, 1, 2, u8::MAX]
                .into_iter()
                .map(|slot| action.honored_from(slot))
                .collect();

            assert!(!action.is_host_action(), "{action:?}");
            assert_eq!(honored, [true; 4], "{action:?}");
        }
    }

    fn properties(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|&(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }

    fn give(item: &str, count: u32) -> ControlAction {
        ControlAction::Give {
            item: ItemId::new(item),
            count: NonZeroU32::new(count).expect("a test count is positive"),
        }
    }

    #[test]
    fn from_properties_reads_give_with_item_and_count_default_one() {
        let bare = properties(&[("action", "give"), ("item", "mag_rifle")]);
        let counted = properties(&[
            ("action", "give"),
            ("item", "round_rifle_ap"),
            ("count", "3"),
        ]);
        let padded = properties(&[
            ("action", "give"),
            ("item", "mag_rifle"),
            ("count", "2"),
            ("name", "ignored extra"),
        ]);

        let parsed = [bare, counted, padded].map(|p| ControlAction::from_properties(&p));

        assert_eq!(
            parsed,
            [
                Some(give("mag_rifle", 1)),
                Some(give("round_rifle_ap", 3)),
                Some(give("mag_rifle", 2)),
            ]
        );
    }

    #[test]
    fn from_properties_still_names_next_wave_and_refuses_unlisted_actions() {
        let next_wave = properties(&[("action", "next_wave")]);
        let unlisted = properties(&[("action", "open_door"), ("item", "mag_rifle")]);
        let capitalised = properties(&[("action", "Give"), ("item", "mag_rifle")]);
        let none = properties(&[("item", "mag_rifle")]);

        let parsed =
            [next_wave, unlisted, capitalised, none].map(|p| ControlAction::from_properties(&p));

        assert_eq!(parsed, [Some(ControlAction::NextWave), None, None, None]);
    }

    #[test]
    fn from_properties_refuses_a_give_without_an_item_or_with_a_bad_count() {
        let cases = [
            properties(&[("action", "give")]),
            properties(&[("action", "give"), ("count", "2")]),
            properties(&[("action", "give"), ("item", "")]),
            properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "0")]),
            properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "-1")]),
            properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "two")]),
            properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "1.5")]),
            properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "")]),
            properties(&[
                ("action", "give"),
                ("item", "mag_rifle"),
                ("count", "4294967296"),
            ]),
        ];

        let parsed: Vec<Option<ControlAction>> =
            cases.iter().map(ControlAction::from_properties).collect();

        assert_eq!(parsed, vec![None; cases.len()]);
    }

    #[test]
    fn from_properties_refuses_an_item_with_surrounding_whitespace() {
        let cases = [
            "   ",
            " mag_rifle",
            "mag_rifle ",
            "\tmag_rifle",
            "mag_rifle\n",
        ];

        let parsed: Vec<Option<ControlAction>> = cases
            .iter()
            .map(|item| {
                ControlAction::from_properties(&properties(&[("action", "give"), ("item", item)]))
            })
            .collect();

        assert_eq!(parsed, vec![None; cases.len()]);
    }

    #[test]
    fn from_properties_refuses_a_count_that_is_not_plain_digits() {
        let cases = ["+2", " 2", "2 ", "0x2", "1_0", "٢"];

        let parsed: Vec<Option<ControlAction>> = cases
            .iter()
            .map(|count| {
                ControlAction::from_properties(&properties(&[
                    ("action", "give"),
                    ("item", "mag_rifle"),
                    ("count", count),
                ]))
            })
            .collect();

        assert_eq!(parsed, vec![None; cases.len()]);
    }

    #[test]
    fn a_give_is_honored_from_every_slot_and_is_not_a_host_action() {
        let action = give("mag_rifle", 1);

        let honored: Vec<bool> = [0, 1, 2, u8::MAX]
            .into_iter()
            .map(|slot| action.honored_from(slot))
            .collect();

        assert!(!action.is_host_action());
        assert_eq!(honored, [true; 4]);
    }
}
