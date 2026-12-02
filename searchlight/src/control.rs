//! What a placed control does when the player uses it, and who may use it.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use searchlight_rules::prelude::*;

/// The action a placed control triggers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlAction {
    /// Starts the next wave once the running one is cleared.
    NextWave,
    /// Puts `count` of `item` in the player's inventory.
    Give { item: ItemId, count: NonZeroU32 },
}

impl ControlAction {
    /// The action a marker's properties name: `action`, with `item` and `count` for a give.
    ///
    /// `None` when no action on the list is named, or a give has no `item` or a `count` that is
    /// 0 or not a number.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Option<Self> {
        let name = properties.get("action")?;
        if name != "give" {
            return Self::parse(name);
        }
        let item = properties
            .get("item")
            .filter(|item| !item.trim().is_empty())?;
        let item = ItemId::new(item);
        let count = match properties.get("count") {
            None => NonZeroU32::MIN,
            Some(text) => text.parse().ok()?,
        };
        Some(Self::Give { item, count })
    }

    /// The action without properties a marker's `action` value names, or `None` when it names
    /// none: `next_wave` only, since a give needs its item.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "next_wave" => Some(Self::NextWave),
            _ => None,
        }
    }

    /// Whether only the host may trigger this action.
    pub fn is_host_action(&self) -> bool {
        match self {
            Self::NextWave => true,
            Self::Give { .. } => false,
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
    fn parse_names_next_wave_and_refuses_anything_else() {
        let named = ControlAction::parse("next_wave");
        let refused = [
            "",
            "bogus",
            "Next_Wave",
            "next wave",
            " next_wave",
            "next_wave ",
        ]
        .map(ControlAction::parse);

        assert_eq!(named, Some(ControlAction::NextWave));
        assert_eq!(refused, [const { None }; 6]);
    }

    fn properties(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|&(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }

    #[test]
    fn from_properties_reads_give_with_item_and_count_default_one() {
        let counted = ControlAction::from_properties(&properties(&[
            ("action", "give"),
            ("item", "mag_rifle"),
            ("count", "3"),
        ]));
        let defaulted = ControlAction::from_properties(&properties(&[
            ("action", "give"),
            ("item", "round_rifle_ap"),
        ]));
        let next_wave = ControlAction::from_properties(&properties(&[("action", "next_wave")]));
        let no_action = ControlAction::from_properties(&properties(&[("item", "mag_rifle")]));
        let unknown = ControlAction::from_properties(&properties(&[("action", "open_door")]));

        assert_eq!(
            counted,
            Some(ControlAction::Give {
                item: ItemId::new("mag_rifle"),
                count: NonZeroU32::new(3).expect("3 is not 0"),
            })
        );
        assert_eq!(
            defaulted,
            Some(ControlAction::Give {
                item: ItemId::new("round_rifle_ap"),
                count: NonZeroU32::MIN,
            })
        );
        assert_eq!(next_wave, Some(ControlAction::NextWave));
        assert_eq!(no_action, None);
        assert_eq!(unknown, None);
    }

    #[test]
    fn from_properties_refuses_a_give_without_an_item_or_with_a_bad_count() {
        let no_item = properties(&[("action", "give")]);
        let zero = properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "0")]);
        let word = properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "two")]);
        let negative = properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "-1")]);
        let empty = properties(&[("action", "give"), ("item", "mag_rifle"), ("count", "")]);

        let refused =
            [no_item, zero, word, negative, empty].map(|p| ControlAction::from_properties(&p));

        assert_eq!(refused, [None, None, None, None, None]);
    }

    #[test]
    fn from_properties_refuses_a_blank_item_and_a_fractional_or_negative_count() {
        let with_item = |item: &str| properties(&[("action", "give"), ("item", item)]);
        let with_count = |count: &str| {
            properties(&[("action", "give"), ("item", "mag_rifle"), ("count", count)])
        };

        let blank_items =
            ["", " ", "\t", "  \n"].map(|item| ControlAction::from_properties(&with_item(item)));
        let bad_counts = ["-1", "1.5", "", " 2", "+0"]
            .map(|count| ControlAction::from_properties(&with_count(count)));
        let two = ControlAction::from_properties(&with_count("2"));

        assert_eq!(blank_items, [const { None }; 4]);
        assert_eq!(bad_counts, [const { None }; 5]);
        assert_eq!(
            two,
            Some(ControlAction::Give {
                item: ItemId::new("mag_rifle"),
                count: NonZeroU32::new(2).expect("2 is not 0"),
            })
        );
    }

    #[test]
    fn a_give_is_honored_from_every_slot() {
        let give = ControlAction::Give {
            item: ItemId::new("mag_rifle"),
            count: NonZeroU32::MIN,
        };

        let honored: Vec<bool> = [0, 1, 2, u8::MAX]
            .into_iter()
            .map(|slot| give.honored_from(slot))
            .collect();

        assert!(!give.is_host_action());
        assert_eq!(honored, [true; 4]);
    }
}
