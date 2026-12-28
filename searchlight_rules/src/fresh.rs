//! What a new item of an id is: the one answer for a spawner, a take-post or a pick-up.

use std::collections::BTreeMap;

use thiserror::Error;

use crate::firearm::{Firearm, FirearmError};
use crate::inventory::{AmmoBox, Item, Piece};
use crate::item::{ItemDef, ItemId, ItemKind, MagazineSpec, MagazineWell};
use crate::magazine::Magazine;

/// Why a fresh item of an id could not be made.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum FreshItemError {
    /// The id has no definition.
    #[error("item {id} is not defined")]
    UnknownItem {
        /// The id with no definition.
        id: ItemId,
    },
    /// A weapon whose well no magazine item fits.
    #[error("weapon {weapon} takes a {well} well and no magazine item fits it")]
    NoMagazineForWell {
        /// The weapon's item.
        weapon: ItemId,
        /// The well no magazine fits.
        well: MagazineWell,
    },
    /// The weapon's magazine does not seat in it.
    #[error("weapon {weapon}: {source}")]
    Firearm {
        /// The weapon's item.
        weapon: ItemId,
        /// Why the magazine does not seat.
        #[source]
        source: FirearmError,
    },
}

/// The magazine item of the well `well` among `items` (id and definition pairs, in any order)
/// with the lowest id, and its spec: the one a new weapon of that well arrives with.
#[must_use]
pub fn magazine_for_well<'a>(
    items: impl IntoIterator<Item = (&'a str, &'a ItemDef)>,
    well: &MagazineWell,
) -> Option<(ItemId, &'a MagazineSpec)> {
    items
        .into_iter()
        .filter_map(|(id, def)| match &def.kind {
            ItemKind::Magazine(spec) if spec.well == *well => Some((id, spec)),
            _ => None,
        })
        .min_by_key(|(id, _)| *id)
        .map(|(id, spec)| (ItemId::new(id), spec))
}

/// A new item of the id `id`, defined by `items`: an empty magazine, a full ammo box, a rig, an
/// empty weapon (its magazine seated, nothing chambered), or a plain item for a backpack or
/// anything else.
///
/// # Errors
///
/// [`FreshItemError::UnknownItem`] when `items` lacks `id`;
/// [`FreshItemError::NoMagazineForWell`] when a weapon's well has no magazine item;
/// [`FreshItemError::Firearm`] when the chosen magazine does not seat.
pub fn fresh_item(id: &ItemId, items: &BTreeMap<ItemId, ItemDef>) -> Result<Item, FreshItemError> {
    let def = items
        .get(id)
        .ok_or_else(|| FreshItemError::UnknownItem { id: id.clone() })?;
    match &def.kind {
        ItemKind::Magazine(spec) => Ok(Item::Magazine(Magazine::empty(id.clone(), spec))),
        ItemKind::Round(spec) => Ok(Item::AmmoBox(
            AmmoBox::new(id.clone(), spec.box_size, spec)
                .expect("a round section validated at load has a box size of one or more"),
        )),
        ItemKind::Rig(_) => Ok(Item::Rig(Piece::fresh(id.clone(), def))),
        ItemKind::Weapon(weapon) => {
            let (magazine, spec) = magazine_for_well(
                items.iter().map(|(item, def)| (item.as_str(), def)),
                &weapon.well,
            )
            .ok_or_else(|| FreshItemError::NoMagazineForWell {
                weapon: id.clone(),
                well: weapon.well.clone(),
            })?;
            let firearm = Firearm::loaded(weapon.well.clone(), Magazine::empty(magazine, spec))
                .map_err(|source| FreshItemError::Firearm {
                    weapon: id.clone(),
                    source,
                })?;
            Ok(Item::Weapon(
                firearm
                    .with_item(id.clone())
                    .with_wear(def.lifecycle.full()),
            ))
        }
        ItemKind::Backpack(_) | ItemKind::Plain => Ok(Item::Other(Piece::fresh(id.clone(), def))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::{EquipRefused, HandReloadRefused, Source, WearRefused};
    use crate::item::{ItemKind, MagazineSpec};
    use crate::loadout::{Loadout, WeaponSlot, Worn};
    use crate::magazine::Magazine;
    use crate::rig::Rig;
    use crate::test_support::round_spec;
    use crate::{AmmoBox, Firearm};
    use proptest::prelude::*;

    fn def(json: serde_json::Value) -> ItemDef {
        serde_json::from_value(json).expect("a test item definition is valid")
    }

    fn weapon(slot: &str, well: &str) -> ItemDef {
        def(serde_json::json!({
            "name": "Weapon", "class": "weapon", "size": [2, 4], "weight": 2.0,
            "weapon": {
                "well": well, "fire": "semi_auto", "cooldown_ticks": 6, "remove_ticks": 38, "seat_ticks": 62,
                "charge_ticks": 10, "slot": slot, "draw_ticks": 12,
                "check_ticks": 54, "check_look_at": 0.6,
                "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 }
            }
        }))
    }

    fn magazine(well: &str, caliber: &str, capacity: u32) -> ItemDef {
        def(serde_json::json!({
            "name": "Magazine", "class": "gear", "size": [1, 2], "weight": 0.2,
            "magazine": { "well": well, "caliber": caliber, "capacity": capacity, "slot": well }
        }))
    }

    fn round(caliber: &str, box_size: u32) -> ItemDef {
        def(serde_json::json!({
            "name": "Round", "class": "consumable", "size": [1, 1], "weight": 0.01,
            "round": {
                "caliber": caliber, "muzzle_velocity": 900.0, "drag": 1.0, "damage": 30,
                "box_size": box_size
            }
        }))
    }

    fn rig(rifle_slots: u32) -> ItemDef {
        def(serde_json::json!({
            "name": "Rig", "class": "gear", "size": [3, 2], "weight": 1.0,
            "rig": { "magazine_slots": { "rifle": rifle_slots } }
        }))
    }

    fn backpack() -> ItemDef {
        def(serde_json::json!({
            "name": "Backpack", "class": "gear", "size": [4, 4], "weight": 0.9,
            "backpack": {}
        }))
    }

    fn tool() -> ItemDef {
        def(serde_json::json!({
            "name": "Crowbar", "class": "tool", "size": [1, 3], "weight": 2.0,
            "condition": 100
        }))
    }

    fn id(text: &str) -> ItemId {
        ItemId::new(text)
    }

    /// Three weapons, a magazine for each, two rounds, two rigs, a backpack and a tool.
    fn catalogue() -> BTreeMap<ItemId, ItemDef> {
        [
            ("rifle", weapon("long_gun", "rifle")),
            ("pistol", weapon("sidearm", "pistol")),
            ("smg", weapon("long_gun", "smg")),
            ("mag_rifle", magazine("rifle", "5.56x45", 30)),
            ("mag_pistol", magazine("pistol", "9x19", 15)),
            ("mag_smg", magazine("smg", "9x19", 30)),
            ("round_rifle_ball", round("5.56x45", 20)),
            ("round_pistol_ball", round("9x19", 30)),
            ("rig_chest", rig(3)),
            ("rig_assault", rig(5)),
            ("backpack_small", backpack()),
            ("crowbar", tool()),
        ]
        .into_iter()
        .map(|(name, def)| (id(name), def))
        .collect()
    }

    fn weapon_well(def: &ItemDef) -> Option<&MagazineWell> {
        match &def.kind {
            ItemKind::Weapon(weapon) => Some(&weapon.well),
            _ => None,
        }
    }

    fn magazine_spec(def: &ItemDef) -> Option<&MagazineSpec> {
        match &def.kind {
            ItemKind::Magazine(spec) => Some(spec),
            _ => None,
        }
    }

    #[test]
    fn a_weapon_arrives_with_an_empty_magazine_seated_and_nothing_chambered() {
        let items = catalogue();
        let expected = [
            ("rifle", "mag_rifle", 30),
            ("pistol", "mag_pistol", 15),
            ("smg", "mag_smg", 30),
        ];

        for (name, mag, capacity) in expected {
            let item = fresh_item(&id(name), &items).expect("a catalogue weapon is fresh");

            let Item::Weapon(gun) = &item else {
                panic!("{name}: a taken weapon is a weapon, got {item:?}");
            };
            assert_eq!(gun.item(), Some(&id(name)), "{name}");
            assert!(!gun.is_chambered(), "{name} arrived chambered");
            assert_eq!(gun.chamber(), None, "{name}");
            let seated = gun
                .magazine()
                .expect("a fresh weapon has a magazine seated");
            assert_eq!(seated.item(), &id(mag), "{name}");
            assert_eq!(seated.rounds(), 0, "{name}");
            assert_eq!(seated.capacity(), capacity, "{name}");
        }
    }

    #[test]
    fn a_weapon_with_no_magazine_of_its_well_is_refused_naming_both() {
        let mut items = catalogue();
        items.insert(id("blaster"), weapon("long_gun", "plasma"));

        let result = fresh_item(&id("blaster"), &items);

        assert_eq!(
            result,
            Err(FreshItemError::NoMagazineForWell {
                weapon: id("blaster"),
                well: MagazineWell::new("plasma"),
            })
        );
    }

    #[test]
    fn a_weapon_takes_the_lowest_id_magazine_of_its_well() {
        let mut items = catalogue();
        items.insert(id("mag_smg_b"), magazine("smg", "9x19", 40));
        items.insert(id("mag_smg_a"), magazine("smg", "9x19", 20));

        let item = fresh_item(&id("smg"), &items).expect("the smg is fresh");

        let Item::Weapon(gun) = &item else {
            panic!("expected a weapon, got {item:?}");
        };
        assert_eq!(gun.magazine().unwrap().item(), &id("mag_smg"));
        items.remove(&id("mag_smg"));
        let item = fresh_item(&id("smg"), &items).expect("the smg is fresh");
        let Item::Weapon(gun) = &item else {
            panic!("expected a weapon, got {item:?}");
        };
        assert_eq!(gun.magazine().unwrap().item(), &id("mag_smg_a"));
        assert_eq!(gun.magazine().unwrap().capacity(), 20);
    }

    #[test]
    fn the_magazine_for_a_well_is_the_lowest_id_of_that_well_whatever_the_order() {
        let late = magazine("smg", "9x19", 40);
        let early = magazine("smg", "9x19", 20);
        let other = magazine("rifle", "5.56", 30);
        let plain = weapon("long_gun", "smg");
        let items = [
            ("mag_a_rifle", &other),
            ("smg", &plain),
            ("mag_smg_b", &late),
            ("mag_smg_a", &early),
        ];

        let found = magazine_for_well(items, &MagazineWell::new("smg"));
        let none = magazine_for_well(items, &MagazineWell::new("plasma"));

        let (item, spec) = found.expect("an smg magazine is defined");
        assert_eq!(item, id("mag_smg_a"));
        assert_eq!(spec.capacity, 20);
        assert!(none.is_none());
    }

    #[test]
    fn an_id_the_items_lack_is_refused_naming_it() {
        let items = catalogue();

        let result = fresh_item(&id("unobtainium"), &items);

        assert_eq!(
            result,
            Err(FreshItemError::UnknownItem {
                id: id("unobtainium")
            })
        );
    }

    #[test]
    fn a_magazine_arrives_empty() {
        let items = catalogue();
        let spec = magazine_spec(&items[&id("mag_pistol")]).expect("a magazine def");

        let item = fresh_item(&id("mag_pistol"), &items).expect("a magazine is fresh");

        assert_eq!(
            item,
            Item::Magazine(Magazine::empty(id("mag_pistol"), spec))
        );
    }

    #[test]
    fn a_round_arrives_as_a_full_box() {
        let items = catalogue();

        let item = fresh_item(&id("round_pistol_ball"), &items).expect("a round is fresh");

        let expected = AmmoBox::new(id("round_pistol_ball"), 30, &round_spec("9x19", 30))
            .expect("a full box is valid");
        assert_eq!(item, Item::AmmoBox(expected));
    }

    #[test]
    fn a_rig_arrives_as_a_rig_not_a_plain_item() {
        let items = catalogue();

        let item = fresh_item(&id("rig_assault"), &items).expect("a rig is fresh");

        assert_eq!(item, Item::Rig(Piece::new(id("rig_assault"))));
    }

    #[test]
    fn a_backpack_and_a_tool_arrive_as_plain_items() {
        let items = catalogue();

        let pack = fresh_item(&id("backpack_small"), &items).expect("a backpack is fresh");
        let tool = fresh_item(&id("crowbar"), &items).expect("a tool is fresh");

        assert_eq!(pack, Item::Other(Piece::new(id("backpack_small"))));
        assert_eq!(
            tool,
            Item::Other(Piece::worn(
                id("crowbar"),
                crate::item::Wear::Condition(100)
            ))
        );
    }

    #[test]
    fn a_fresh_item_has_its_full_wear() {
        use crate::item::{Lifecycle, Wear};
        use std::num::NonZeroU32;

        let mut items = catalogue();
        let with = |mut def: ItemDef, lifecycle: Lifecycle| {
            def.lifecycle = lifecycle;
            def
        };
        let three = Lifecycle::Uses(NonZeroU32::new(3).unwrap());
        items.insert(
            id("rifle_new"),
            with(weapon("long_gun", "rifle"), Lifecycle::Condition(100)),
        );
        items.insert(id("rig_new"), with(rig(3), Lifecycle::Condition(100)));
        items.insert(
            id("backpack_new"),
            with(backpack(), Lifecycle::Condition(100)),
        );
        items.insert(id("medkit"), with(tool(), three));
        items.insert(id("rag"), with(tool(), Lifecycle::Unchanging));
        let rows = [
            ("rifle_new", Some(Wear::Condition(100))),
            ("rig_new", Some(Wear::Condition(100))),
            ("backpack_new", Some(Wear::Condition(100))),
            ("crowbar", Some(Wear::Condition(100))),
            ("medkit", Some(Wear::Uses(NonZeroU32::new(3).unwrap()))),
            ("rag", None),
            ("rig_chest", None),
            ("mag_rifle", None),
            ("round_rifle_ball", None),
        ];

        for (name, expected) in rows {
            let item = fresh_item(&id(name), &items).expect("a catalogue item is fresh");

            assert_eq!(item.wear(), expected, "{name}");
        }
    }

    /// A loadout holding a rifle of `well` and a chest rig, with `fresh` in its inventory.
    fn loadout_with(
        well: &MagazineWell,
        fresh: Item,
        items: &BTreeMap<ItemId, ItemDef>,
    ) -> Loadout {
        let spec = magazine_spec(&items[&id("mag_rifle")]).expect("a magazine def");
        let held = Magazine::empty(
            id("held_mag"),
            &MagazineSpec {
                well: well.clone(),
                ..spec.clone()
            },
        );
        let rifle = Firearm::loaded(well.clone(), held)
            .expect("the held magazine fits its well")
            .with_item(id("rifle"));
        let ItemKind::Rig(rig) = &items[&id("rig_chest")].kind else {
            panic!("rig_chest is a rig");
        };
        Loadout::new(rifle, Rig::new(id("rig_chest"), rig)).with_inventory(vec![fresh])
    }

    proptest! {
        #[test]
        fn a_fresh_item_survives_the_inventory_rules(
            name in prop::sample::select(catalogue().into_keys().collect::<Vec<_>>())
        ) {
            let items = catalogue();
            let def = &items[&name];
            let fresh = fresh_item(&name, &items).expect("a catalogue item is fresh");
            let well = weapon_well(def)
                .cloned()
                .or_else(|| magazine_spec(def).map(|spec| spec.well.clone()))
                .unwrap_or_else(|| MagazineWell::new("rifle"));
            let mut loadout = loadout_with(&well, fresh, &items);
            let lookup = |id: &ItemId| items.get(id);

            let equipped = loadout.clone().equip(None, Source::Inventory(0), lookup);
            let worn = loadout.clone().wear(lookup, 0);
            let reload = loadout.begin_hand_reload(0);

            match &def.kind {
                ItemKind::Weapon(def) => {
                    let slot = if def.slot == crate::WeaponSlotKind::Sidearm {
                        WeaponSlot::Sidearm
                    } else {
                        WeaponSlot::Secondary
                    };
                    prop_assert_eq!(equipped, Ok(slot));
                    prop_assert_eq!(worn, Err(WearRefused::NotWearable));
                    prop_assert_eq!(reload, Err(HandReloadRefused::NotAMagazine));
                }
                ItemKind::Magazine(_) => {
                    prop_assert_eq!(equipped, Err(EquipRefused::NotAWeapon));
                    prop_assert_eq!(worn, Err(WearRefused::NotWearable));
                    prop_assert_eq!(reload, Ok(()));
                }
                ItemKind::Rig(_) => {
                    prop_assert_eq!(equipped, Err(EquipRefused::NotAWeapon));
                    prop_assert_eq!(worn, Ok(Worn::Rig));
                    prop_assert_eq!(reload, Err(HandReloadRefused::NotAMagazine));
                }
                ItemKind::Backpack(_) => {
                    prop_assert_eq!(equipped, Err(EquipRefused::NotAWeapon));
                    prop_assert_eq!(worn, Ok(Worn::Backpack));
                    prop_assert_eq!(reload, Err(HandReloadRefused::NotAMagazine));
                }
                ItemKind::Round(_) | ItemKind::Plain => {
                    prop_assert_eq!(equipped, Err(EquipRefused::NotAWeapon));
                    prop_assert_eq!(worn, Err(WearRefused::NotWearable));
                    prop_assert_eq!(reload, Err(HandReloadRefused::NotAMagazine));
                }
            }
        }
    }
}
