//! Every item a loadout or a body's remains holds, by id: the one walk over their shape that
//! load and the content setup share.

use crate::firearm::Firearm;
use crate::inventory::{Item, Remains};
use crate::item::ItemId;
use crate::loadout::{Loadout, WeaponSlot};
use crate::magazine::Magazine;
use crate::rig::Rig;

/// An item id and how many of it are carried.
pub type Carried = (ItemId, u32);

fn magazine_items(magazine: &Magazine, out: &mut Vec<Carried>) {
    out.push((magazine.item().clone(), 1));
    out.extend(
        magazine
            .round_items()
            .iter()
            .map(|round| (round.clone(), 1)),
    );
}

/// A weapon's own item, or `weapon` for one that has none.
fn rifle_items(rifle: &Firearm, weapon: &ItemId, out: &mut Vec<Carried>) {
    out.push((rifle.item().unwrap_or(weapon).clone(), 1));
    if let Some(magazine) = rifle.magazine() {
        magazine_items(magazine, out);
    }
    out.extend(rifle.chamber().map(|round| (round.clone(), 1)));
}

fn rig_items(rig: &Rig, out: &mut Vec<Carried>) {
    out.push((rig.item().clone(), 1));
    for magazine in rig.magazines() {
        magazine_items(magazine, out);
    }
}

fn item_items(item: &Item, weapon: &ItemId, out: &mut Vec<Carried>) {
    match item {
        Item::Weapon(rifle) => rifle_items(rifle, weapon, out),
        Item::Magazine(magazine) => magazine_items(magazine, out),
        Item::AmmoBox(held) => out.push((held.round().clone(), held.count())),
        Item::Rig(piece) | Item::Other(piece) => out.push((piece.id.clone(), 1)),
    }
}

/// Everything `loadout` carries, in the order it is worn and held: each worn weapon in slot
/// order (listed under its own item, or `weapon` when it has none, as for any in the
/// inventory) with its magazine, rounds and chambered round, the worn rig with its magazines, the backpack, the inventory, then any
/// magazine in hand during a hand reload.
/// A magazine's rounds are listed one by one; loose rounds come as one entry with their count.
#[must_use]
pub fn loadout_items(loadout: &Loadout, weapon: &ItemId) -> Vec<Carried> {
    let mut out = Vec::new();
    for slot in WeaponSlot::ALL {
        if let Some(worn) = loadout.weapon(slot) {
            rifle_items(worn, weapon, &mut out);
        }
    }
    rig_items(loadout.rig(), &mut out);
    out.extend(loadout.backpack().map(|backpack| (backpack.clone(), 1)));
    for item in loadout.inventory() {
        item_items(item, weapon, &mut out);
    }
    if let Some(staged) = loadout.staged() {
        magazine_items(staged, &mut out);
    }
    out
}

/// Everything `remains` holds: the rig with its magazines, the backpack, then what was carried.
/// `weapon` is the item of any rifle among it.
#[must_use]
pub fn remains_items(remains: &Remains, weapon: &ItemId) -> Vec<Carried> {
    let mut out = Vec::new();
    if let Some(rig) = &remains.rig {
        rig_items(rig, &mut out);
    }
    out.extend(
        remains
            .backpack
            .iter()
            .map(|backpack| (backpack.id.clone(), 1)),
    );
    for item in &remains.carried {
        item_items(item, weapon, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Piece;

    fn id(name: &str) -> ItemId {
        ItemId::new(name)
    }

    #[test]
    fn remains_list_the_backpack_then_what_was_carried_with_loose_round_counts() {
        let remains = Remains {
            rig: None,
            backpack: Some(Piece::new(id("pack"))),
            carried: vec![
                Item::Other(Piece::new(id("rag"))),
                Item::AmmoBox(crate::test_support::ammo_box("round", 7)),
            ],
        };

        let items = remains_items(&remains, &id("rifle"));

        assert_eq!(items, [(id("pack"), 1), (id("rag"), 1), (id("round"), 7)]);
    }

    #[test]
    fn a_magazine_in_hand_during_a_hand_reload_is_still_carried() {
        use crate::test_support::{mag_of, rifle_well, rig_spec};

        let rifle = Firearm::loaded(rifle_well(), mag_of("held", "rifle", 30, 10))
            .expect("the held magazine fits");
        let rig = Rig::new(id("rig"), &rig_spec(&[("rifle", 1)]));
        let mut loadout = Loadout::new(rifle, rig)
            .with_inventory(vec![Item::Magazine(mag_of("fresh", "rifle", 30, 30))]);
        let sorted = |loadout: &Loadout| {
            let mut items = loadout_items(loadout, &id("rifle_item"));
            items.sort();
            items
        };
        let before = sorted(&loadout);

        loadout.begin_hand_reload(0).expect("the magazine fits");
        let mid = sorted(&loadout);
        loadout.finish_hand_reload();
        let after = sorted(&loadout);

        assert_eq!(mid, before, "the staged magazine is still on the player");
        assert_eq!(after, before, "the swap conserves everything carried");
    }

    #[test]
    fn every_weapon_carried_is_listed_under_its_own_item() {
        use crate::test_support::{firearm, mag_of, rig_spec};

        let rig = Rig::new(id("rig"), &rig_spec(&[("rifle", 1)]));
        let loadout = Loadout::new(
            firearm("rifle_item", "rifle", mag_of("rifle_mag", "rifle", 30, 2)),
            rig,
        )
        .with_sidearm(firearm(
            "pistol_item",
            "pistol",
            mag_of("pistol_mag", "pistol", 15, 1),
        ))
        .with_inventory(vec![Item::Weapon(firearm(
            "smg_item",
            "smg",
            mag_of("smg_mag", "smg", 30, 0),
        ))]);
        let body = Remains {
            carried: vec![Item::Weapon(firearm(
                "smg_item",
                "smg",
                mag_of("body_mag", "smg", 30, 0),
            ))],
            ..Remains::default()
        };

        let worn = loadout_items(&loadout, &id("rifle_item"));
        let looted = remains_items(&body, &id("rifle_item"));

        let count = |items: &[Carried], item: &str| {
            items
                .iter()
                .filter(|(listed, _)| *listed == id(item))
                .map(|(_, count)| count)
                .sum::<u32>()
        };
        assert_eq!(count(&worn, "rifle_item"), 1, "{worn:?}");
        assert_eq!(count(&worn, "pistol_item"), 1, "{worn:?}");
        assert_eq!(count(&worn, "smg_item"), 1, "{worn:?}");
        assert_eq!(count(&worn, "pistol_mag"), 1, "the sidearm's magazine too");
        assert_eq!(count(&looted, "smg_item"), 1, "{looted:?}");
        assert_eq!(count(&looted, "rifle_item"), 0, "{looted:?}");
    }

    #[test]
    fn empty_remains_list_nothing() {
        assert_eq!(remains_items(&Remains::default(), &id("rifle")), []);
    }
}
