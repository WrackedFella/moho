//! Shared builders for the crate's unit tests.

use crate::inventory::AmmoBox;
use crate::item::{Caliber, ItemDef, ItemId, MagazineSpec, MagazineWell, RoundSpec, SlotKind};
use crate::magazine::Magazine;

/// A round section of `caliber` with a full box of `box_size` rounds, written as data is.
pub(crate) fn round_spec(caliber: &str, box_size: u32) -> RoundSpec {
    serde_json::from_value(serde_json::json!({
        "caliber": caliber, "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30,
        "box_size": box_size
    }))
    .expect("a round section names its box size")
}

/// A consumable item definition holding a round of `caliber` with boxes of `box_size`, weighing
/// `weight` kg.
pub(crate) fn round_def(caliber: &str, box_size: u32, weight: f32) -> ItemDef {
    serde_json::from_value(serde_json::json!({
        "name": "Test round", "class": "consumable", "size": [1, 1], "weight": weight,
        "round": {
            "caliber": caliber, "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30,
            "box_size": box_size
        }
    }))
    .expect("a round item names its box size")
}

/// A box of `count` rounds of the 5.56x45 item `round`, whose full box holds 20.
pub(crate) fn ammo_box(round: &str, count: u32) -> AmmoBox {
    ammo_box_of(round, count, 20)
}

/// A box of `count` rounds of the 5.56x45 item `round`, whose full box holds `box_size`.
pub(crate) fn ammo_box_of(round: &str, count: u32, box_size: u32) -> AmmoBox {
    AmmoBox::new(id(round), count, &round_spec("5.56x45", box_size))
        .expect("the test box is neither empty nor over a full box")
}

pub(crate) fn id(text: &str) -> ItemId {
    ItemId::new(text)
}

pub(crate) fn spec(well: &str, capacity: u32) -> MagazineSpec {
    MagazineSpec {
        well: MagazineWell::new(well),
        caliber: Caliber::new("5.56x45"),
        slot: SlotKind::new("rifle"),
        capacity,
    }
}

/// A magazine item `item` for well `well`, holding `rounds` of `ball`.
pub(crate) fn mag_of(item: &str, well: &str, capacity: u32, rounds: u32) -> Magazine {
    Magazine::filled(id(item), &spec(well, capacity), &id("ball"), rounds)
        .expect("test rounds fit the capacity")
}

/// A magazine `mag` for the `rifle` well.
pub(crate) fn mag(capacity: u32, rounds: u32) -> Magazine {
    mag_of("mag", "rifle", capacity, rounds)
}

pub(crate) fn rifle_well() -> MagazineWell {
    MagazineWell::new("rifle")
}

/// A weapon item definition worn in a `slot` ("long_gun" or "sidearm") slot, taking `well`, written
/// as data is.
pub(crate) fn weapon_def(slot: &str, well: &str) -> ItemDef {
    serde_json::from_value(serde_json::json!({
        "name": "Test weapon", "class": "weapon", "size": [2, 4], "weight": 2.0,
        "weapon": {
            "well": well, "fire": "semi_auto", "cooldown_ticks": 6, "remove_ticks": 40, "seat_ticks": 60,
            "charge_ticks": 10, "slot": slot, "draw_ticks": 12,
            "check_ticks": 54, "check_look_at": 0.6,
            "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 }
        }
    }))
    .expect("a weapon item names its slot and well")
}

/// A weapon of the item `item` for `well`, loaded from `magazine`.
pub(crate) fn firearm(item: &str, well: &str, magazine: Magazine) -> crate::firearm::Firearm {
    crate::firearm::Firearm::loaded(MagazineWell::new(well), magazine)
        .expect("the test magazine fits the test well")
        .with_item(id(item))
}

/// A rig section with `count` magazine slots of each `(kind, count)`, written as data is.
pub(crate) fn rig_spec(slots: &[(&str, u32)]) -> crate::item::RigSpec {
    let table: serde_json::Map<String, serde_json::Value> = slots
        .iter()
        .map(|&(kind, count)| (kind.to_owned(), serde_json::json!(count)))
        .collect();
    serde_json::from_value(serde_json::json!({ "magazine_slots": table }))
        .expect("a rig section lists its slots by kind")
}

/// A 30-round magazine item `item` for `well` that takes a slot of kind `slot`, holding
/// 30 rounds of `ball`, written as data is.
pub(crate) fn mag_in_slot(item: &str, well: &str, slot: &str) -> Magazine {
    let spec: MagazineSpec = serde_json::from_value(serde_json::json!({
        "well": well, "caliber": "5.56x45", "capacity": 30, "slot": slot
    }))
    .expect("a magazine section names the kind of slot it takes");
    Magazine::filled(id(item), &spec, &id("ball"), 30).expect("test rounds fit the capacity")
}
