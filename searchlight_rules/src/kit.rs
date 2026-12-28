//! Starting kits: a rig, a rifle and magazines named by item id, resolved against item data.

use crate::ballistics::{MIN_SPEED, RoundStats};
use crate::firearm::Firearm;
use crate::inventory::{AmmoBox, AmmoBoxError, Item, Piece, Remains};
use crate::item::{ItemDef, ItemId, ItemKind, SlotKind, Wear};
use crate::loadout::{Loadout, WeaponSlot};
use crate::magazine::Magazine;
use crate::rig::Rig;
use crate::weapon::FirearmDef;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use thiserror::Error;

/// A magazine in a kit: which magazine item, which round it holds, and how many.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitMagazine {
    /// The magazine item.
    pub magazine: ItemId,
    /// The round item stacked in it.
    pub round: ItemId,
    /// Rounds held; a full magazine when absent.
    #[serde(default)]
    pub rounds: Option<u32>,
}

/// An item in a kit's inventory: a magazine takes `round` (and `rounds`, full when absent),
/// a round takes `count`, anything else takes none of the three.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitItem {
    /// The item.
    pub item: ItemId,
    /// For a magazine, the round item stacked in it.
    #[serde(default)]
    pub round: Option<ItemId>,
    /// For a magazine, rounds held; a full magazine when absent.
    #[serde(default)]
    pub rounds: Option<u32>,
    /// For a round, how many.
    #[serde(default)]
    pub count: Option<u32>,
    /// Uses left, for an item that has uses; its full uses when absent.
    #[serde(default)]
    pub uses: Option<u32>,
    /// Condition, for an item that has a condition; its full condition when absent.
    #[serde(default)]
    pub condition: Option<u8>,
}

/// A weapon in a kit's weapon slot, with the magazine loaded in it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitWeapon {
    /// The weapon item.
    pub weapon: ItemId,
    /// The magazine item in the weapon.
    pub magazine: ItemId,
    /// The round item stacked in it.
    pub round: ItemId,
    /// Rounds held; a full magazine when absent.
    #[serde(default)]
    pub rounds: Option<u32>,
}

/// The weapons a kit wears, by slot.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitWeapons {
    /// The primary slot.
    #[serde(default)]
    pub primary: Option<KitWeapon>,
    /// The secondary slot.
    #[serde(default)]
    pub secondary: Option<KitWeapon>,
    /// The sidearm slot.
    #[serde(default)]
    pub sidearm: Option<KitWeapon>,
}

/// A kit as defined in data.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitDef {
    /// The rig item worn.
    pub rig: ItemId,
    /// The weapons worn, by slot.
    pub weapons: KitWeapons,
    /// Magazines on the rig, stowed in order.
    #[serde(default)]
    pub magazines: Vec<KitMagazine>,
    /// The backpack item worn.
    #[serde(default)]
    pub backpack: Option<ItemId>,
    /// What is carried outside the hands, the rig and the backpack, in order.
    #[serde(default)]
    pub carried: Vec<KitItem>,
}

/// A resolved kit: the weapon's numbers and what the player carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
    /// The weapon's definition.
    pub weapon: FirearmDef,
    /// The rifle and rig, ready to play.
    pub loadout: Loadout,
    /// The ballistics and damage of every round the kit names.
    pub rounds: BTreeMap<ItemId, RoundStats>,
}

/// Why a kit could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum KitError {
    /// An id the kit names has no item.
    #[error("unknown item \"{id}\"")]
    UnknownItem {
        /// The id.
        id: ItemId,
    },
    /// The kit wears no primary weapon, so the player would hold nothing.
    #[error("the kit wears no primary weapon")]
    NoPrimaryWeapon,
    /// A weapon is in a slot of another kind than its own.
    #[error("weapon \"{weapon}\" does not fit the {slot} slot")]
    WrongWeaponSlot {
        /// The weapon item.
        weapon: ItemId,
        /// The slot named.
        slot: &'static str,
    },
    /// An item is not the kind its place in the kit needs.
    #[error("item \"{id}\" is not a {expected}")]
    WrongKind {
        /// The id.
        id: ItemId,
        /// The kind needed.
        expected: &'static str,
    },
    /// More magazines of one kind than the rig has slots of that kind.
    #[error("{magazines} {kind} magazines do not fit the {slots} {kind} slots of rig \"{rig}\"")]
    RigOverfilled {
        /// The rig item.
        rig: ItemId,
        /// The kind of slot the magazines take.
        kind: SlotKind,
        /// The rig's slots of that kind; 0 when it has none.
        slots: u32,
        /// Magazines of that kind the kit stows.
        magazines: usize,
    },
    /// The loaded magazine is for another well than the weapon's.
    #[error("magazine \"{magazine}\" does not fit weapon \"{weapon}\"")]
    MagazineDoesNotFit {
        /// The magazine item.
        magazine: ItemId,
        /// The weapon item.
        weapon: ItemId,
    },
    /// The round is of another caliber than the magazine's.
    #[error("round \"{round}\" does not fit magazine \"{magazine}\"")]
    RoundDoesNotFit {
        /// The round item.
        round: ItemId,
        /// The magazine item.
        magazine: ItemId,
    },
    /// More rounds than the magazine holds.
    #[error("{rounds} rounds exceed the capacity {capacity} of magazine \"{magazine}\"")]
    OverCapacity {
        /// The magazine item.
        magazine: ItemId,
        /// Rounds listed.
        rounds: u32,
        /// The magazine's capacity.
        capacity: u32,
    },
    /// The weapon's barrel leaves the round at or below the minimum speed.
    #[error("round \"{round}\" leaves weapon \"{weapon}\" at or below the minimum speed")]
    TooSlowFromWeapon {
        /// The weapon item.
        weapon: ItemId,
        /// The round item.
        round: ItemId,
    },
    /// The weapon's barrel launches the round at a speed too large to be finite.
    #[error("round \"{round}\" leaves weapon \"{weapon}\" at a speed that is not finite")]
    NotFiniteFromWeapon {
        /// The weapon item.
        weapon: ItemId,
        /// The round item.
        round: ItemId,
    },
    /// A carried round entry holds more rounds than a full box of that round.
    #[error("{count} rounds of \"{id}\" exceed the box size of {box_size}")]
    OverBox {
        /// The round item.
        id: ItemId,
        /// Rounds listed.
        count: u32,
        /// Rounds in a full box of the round.
        box_size: u32,
    },
    /// A carried entry names fields its item does not take, or lacks one it needs.
    #[error("the entry for item \"{id}\" has fields that do not fit its item")]
    EntryFields {
        /// The entry's item.
        id: ItemId,
    },
    /// A carried entry lists uses or a condition its item does not have, or both.
    #[error("the entry for item \"{id}\" lists a value its item does not have")]
    WearOnWrongItem {
        /// The entry's item.
        id: ItemId,
    },
    /// A carried entry lists more uses or condition than a new item has.
    #[error("the entry for item \"{id}\" lists more than a new one has")]
    OverFull {
        /// The entry's item.
        id: ItemId,
    },
}

impl KitDef {
    /// Resolves the kit's ids through `lookup` as the gear of a dead enemy: its rig with the
    /// magazines stowed, its backpack, and its carried items with every weapon it wears, each
    /// with its magazine, first, in slot order. Also returns the ballistics and damage of every round the kit names.
    ///
    /// # Errors
    ///
    /// The [`KitError`]s of [`Self::resolve`], and [`KitError::EntryFields`] for a carried
    /// entry whose fields do not fit its item.
    pub fn resolve_remains<'a>(
        &self,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<(Remains, BTreeMap<ItemId, RoundStats>), KitError> {
        let parts = self.resolve_parts(lookup)?;
        let mut carried: Vec<Item> = parts
            .guns
            .into_iter()
            .map(|(_, gun)| Item::Weapon(gun))
            .collect();
        carried.extend(parts.carried);
        let remains = Remains {
            rig: Some(parts.rig),
            backpack: parts.backpack,
            carried,
        };
        Ok((remains, parts.rounds))
    }

    /// Resolves the kit's ids through `lookup`.
    ///
    /// # Errors
    ///
    /// A [`KitError`] naming the offending item: unknown, of the wrong kind, a round of
    /// another caliber, too many rounds, a loaded magazine the weapon cannot take, a round in a
    /// magazine of the weapon's well, or a carried box of a caliber its loaded magazine takes,
    /// that its barrel launches at a speed not finite or not above
    /// [`crate::MIN_SPEED`], or more magazines of a kind than the rig has slots of it. Rig
    /// magazines that do not fit the weapon are allowed. A carried entry that lists uses or a
    /// condition its item does not have, or both, is [`KitError::WearOnWrongItem`]; one that
    /// lists a value above its item's full is [`KitError::OverFull`].
    pub fn resolve<'a>(
        &self,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<Kit, KitError> {
        let parts = self.resolve_parts(lookup)?;
        let mut guns = parts.guns.into_iter();
        let (_, primary) = guns
            .next()
            .expect("a kit always wears a primary weapon, which resolves first");
        let mut loadout = Loadout::new(primary, parts.rig).with_inventory(parts.carried);
        for (slot, gun) in guns {
            loadout = loadout.with_weapon(slot, gun);
        }
        if let Some(backpack) = parts.backpack {
            loadout = loadout.with_backpack_piece(backpack);
        }
        Ok(Kit {
            weapon: parts.weapon,
            loadout,
            rounds: parts.rounds,
        })
    }

    /// The pieces both [`Self::resolve`] and [`Self::resolve_remains`] build from.
    #[expect(clippy::too_many_lines, reason = "existing debt")]
    fn resolve_parts<'a>(
        &self,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<Parts, KitError> {
        let find = |id: &ItemId| lookup(id).ok_or_else(|| KitError::UnknownItem { id: id.clone() });
        let wrong = |id: &ItemId, expected| KitError::WrongKind {
            id: id.clone(),
            expected,
        };

        let rig_def = find(&self.rig)?;
        let ItemKind::Rig(rig_spec) = &rig_def.kind else {
            return Err(wrong(&self.rig, "rig"));
        };
        let Some(primary) = &self.weapons.primary else {
            return Err(KitError::NoPrimaryWeapon);
        };
        let mut worn = Vec::new();
        for slot in WeaponSlot::ALL {
            let entry = match slot {
                WeaponSlot::Primary => Some(primary),
                WeaponSlot::Secondary => self.weapons.secondary.as_ref(),
                WeaponSlot::Sidearm => self.weapons.sidearm.as_ref(),
            };
            let Some(entry) = entry else { continue };
            let ItemKind::Weapon(weapon) = &find(&entry.weapon)?.kind else {
                return Err(wrong(&entry.weapon, "weapon"));
            };
            if weapon.slot != slot.kind() {
                return Err(KitError::WrongWeaponSlot {
                    weapon: entry.weapon.clone(),
                    slot: match slot {
                        WeaponSlot::Primary => "primary",
                        WeaponSlot::Secondary => "secondary",
                        WeaponSlot::Sidearm => "sidearm",
                    },
                });
            }
            worn.push((slot, entry, weapon));
        }

        let mut backpack = None;
        if let Some(id) = &self.backpack {
            let def = find(id)?;
            if !matches!(def.kind, ItemKind::Backpack(_)) {
                return Err(wrong(id, "backpack"));
            }
            backpack = Some(Piece::fresh(id.clone(), def));
        }

        let mut rounds = BTreeMap::new();
        // A round is launched by every worn weapon that takes its magazine's well.
        let build = |rounds: &mut BTreeMap<ItemId, RoundStats>,
                     magazine: &ItemId,
                     round: &ItemId,
                     held: Option<u32>|
         -> Result<Magazine, KitError> {
            let ItemKind::Magazine(spec) = &find(magazine)?.kind else {
                return Err(wrong(magazine, "magazine"));
            };
            let ItemKind::Round(spec_round) = &find(round)?.kind else {
                return Err(wrong(round, "round"));
            };
            if !Magazine::empty(magazine.clone(), spec).accepts(spec_round) {
                return Err(KitError::RoundDoesNotFit {
                    round: round.clone(),
                    magazine: magazine.clone(),
                });
            }
            let stats = spec_round.stats();
            for (_, entry, weapon) in &worn {
                if spec.well == weapon.well {
                    check_launch(&entry.weapon, weapon, round, &stats)?;
                }
            }
            let count = held.unwrap_or(spec.capacity);
            let filled = Magazine::filled(magazine.clone(), spec, round, count).map_err(|_| {
                KitError::OverCapacity {
                    magazine: magazine.clone(),
                    rounds: count,
                    capacity: spec.capacity,
                }
            })?;
            rounds.insert(round.clone(), stats);
            Ok(filled)
        };

        let mut guns = Vec::new();
        for (slot, entry, weapon) in &worn {
            let in_hand = build(&mut rounds, &entry.magazine, &entry.round, entry.rounds)?;
            let gun = Firearm::loaded(weapon.well.clone(), in_hand)
                .map_err(|_| KitError::MagazineDoesNotFit {
                    magazine: entry.magazine.clone(),
                    weapon: entry.weapon.clone(),
                })?
                .with_item(entry.weapon.clone())
                .with_wear(find(&entry.weapon)?.lifecycle.full());
            guns.push((*slot, gun));
        }
        let weapon = worn[0].2;
        let mut rig = Rig::of(Piece::fresh(self.rig.clone(), rig_def), rig_spec);
        for entry in &self.magazines {
            let spare = build(&mut rounds, &entry.magazine, &entry.round, entry.rounds)?;
            rig.stow(spare).map_err(|refused| {
                let kind = refused.slot().clone();
                let magazines = self
                    .magazines
                    .iter()
                    .filter_map(
                        |listed| match lookup(&listed.magazine).map(|def| &def.kind) {
                            Some(ItemKind::Magazine(spec)) => Some(&spec.slot),
                            _ => None,
                        },
                    )
                    .filter(|listed_kind| **listed_kind == kind)
                    .count();
                KitError::RigOverfilled {
                    rig: self.rig.clone(),
                    slots: rig_spec.magazine_slots.get(&kind).copied().unwrap_or(0),
                    kind,
                    magazines,
                }
            })?;
        }

        let mut carried = Vec::with_capacity(self.carried.len());
        for entry in &self.carried {
            let fields = || KitError::EntryFields {
                id: entry.item.clone(),
            };
            let def = find(&entry.item)?;
            let item = match &def.kind {
                ItemKind::Magazine(_) => {
                    let (Some(round), None) = (&entry.round, entry.count) else {
                        return Err(fields());
                    };
                    let magazine = build(&mut rounds, &entry.item, round, entry.rounds)?;
                    refuse_wear(entry)?;
                    Item::Magazine(magazine)
                }
                ItemKind::Round(spec_round) => {
                    let (None, None, Some(count)) = (&entry.round, entry.rounds, entry.count)
                    else {
                        return Err(fields());
                    };
                    let stats = spec_round.stats();
                    for ((_, worn_entry, def), (_, gun)) in worn.iter().zip(&guns) {
                        if gun
                            .magazine()
                            .is_some_and(|magazine| magazine.accepts(spec_round))
                        {
                            check_launch(&worn_entry.weapon, def, &entry.item, &stats)?;
                        }
                    }
                    rounds.insert(entry.item.clone(), stats);
                    let held =
                        AmmoBox::new(entry.item.clone(), count, spec_round).map_err(|refused| {
                            match refused {
                                AmmoBoxError::OverBox { count, box_size } => KitError::OverBox {
                                    id: entry.item.clone(),
                                    count,
                                    box_size,
                                },
                                AmmoBoxError::Empty => fields(),
                            }
                        })?;
                    refuse_wear(entry)?;
                    Item::AmmoBox(held)
                }
                kind => {
                    if entry.round.is_some() || entry.rounds.is_some() || entry.count.is_some() {
                        return Err(fields());
                    }
                    let piece = Piece {
                        id: entry.item.clone(),
                        wear: entry_wear(entry, def)?,
                    };
                    if matches!(kind, ItemKind::Rig(_)) {
                        Item::Rig(piece)
                    } else {
                        Item::Other(piece)
                    }
                }
            };
            carried.push(item);
        }
        Ok(Parts {
            weapon: weapon.clone(),
            guns,
            rig,
            backpack,
            carried,
            rounds,
        })
    }
}

/// The wear of the carried unit `entry` lists, as a unit of the item `def`: the listed uses or
/// condition, or the item's full wear when the entry lists none.
fn entry_wear(entry: &KitItem, def: &ItemDef) -> Result<Option<Wear>, KitError> {
    let full = def.lifecycle.full();
    let listed = match (entry.uses, entry.condition, full) {
        (None, None, _) => return Ok(full),
        (Some(uses), None, Some(Wear::Uses(_))) => {
            Wear::Uses(NonZeroU32::new(uses).ok_or_else(|| KitError::EntryFields {
                id: entry.item.clone(),
            })?)
        }
        (None, Some(condition), Some(Wear::Condition(_))) => Wear::Condition(condition),
        _ => {
            return Err(KitError::WearOnWrongItem {
                id: entry.item.clone(),
            });
        }
    };
    if full.is_some_and(|full| listed.within(full)) {
        Ok(Some(listed))
    } else {
        Err(KitError::OverFull {
            id: entry.item.clone(),
        })
    }
}

/// Refuses an entry that lists uses or a condition for an item whose contents are its value.
fn refuse_wear(entry: &KitItem) -> Result<(), KitError> {
    if entry.uses.is_some() || entry.condition.is_some() {
        return Err(KitError::WearOnWrongItem {
            id: entry.item.clone(),
        });
    }
    Ok(())
}

/// Refuses a round that `weapon`'s barrel launches at a speed that is not finite or is not above
/// [`MIN_SPEED`], naming the weapon item `weapon_id` and the round item `round_id`.
///
/// # Errors
///
/// [`KitError::NotFiniteFromWeapon`] when the scaled muzzle velocity overflows, else
/// [`KitError::TooSlowFromWeapon`] when it is at or below [`MIN_SPEED`].
pub fn check_launch(
    weapon_id: &ItemId,
    weapon: &FirearmDef,
    round_id: &ItemId,
    stats: &RoundStats,
) -> Result<(), KitError> {
    let launch = stats
        .ballistics
        .through_barrel(weapon.muzzle_velocity_factor)
        .muzzle_velocity;
    if !launch.is_finite() {
        return Err(KitError::NotFiniteFromWeapon {
            weapon: weapon_id.clone(),
            round: round_id.clone(),
        });
    }
    if launch <= MIN_SPEED {
        return Err(KitError::TooSlowFromWeapon {
            weapon: weapon_id.clone(),
            round: round_id.clone(),
        });
    }
    Ok(())
}

/// What a kit resolves to before it is a player's loadout or an enemy's remains.
struct Parts {
    weapon: FirearmDef,
    /// The weapons the kit wears by slot, the primary first.
    guns: Vec<(WeaponSlot, Firearm)>,
    rig: Rig,
    backpack: Option<Piece>,
    carried: Vec<Item>,
    rounds: BTreeMap<ItemId, RoundStats>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ballistics::Ballistics;
    use crate::inventory::Item;
    use crate::item::{ItemDef, ItemId, MagazineWell};
    use crate::loadout::WeaponSlot;
    use crate::test_support::id;
    use crate::weapon::{FireBehaviour, FirearmDef, VelocityFactor, WeaponSlotKind};
    use serde_json::{Value, json};
    use std::collections::{BTreeMap, HashMap};

    fn items() -> HashMap<ItemId, ItemDef> {
        let defs = json!({
            "rifle": {
                "class": "weapon", "size": [2, 5], "condition": 100,
                "weapon": {
                    "well": "rifle", "fire": "semi_auto", "cooldown_ticks": 6,
                    "slot": "long_gun", "draw_ticks": 0,
                    "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 },
                    "remove_ticks": 45, "seat_ticks": 75, "charge_ticks": 30,
                    "check_ticks": 54, "check_look_at": 0.6
                }
            },
            "mag_rifle": {
                "class": "gear", "size": [1, 2],
                "magazine": {"well": "rifle", "caliber": "5.56x45", "capacity": 30, "slot": "rifle"}
            },
            "mag_pistol": {
                "class": "gear", "size": [1, 1],
                "magazine": {"well": "pistol", "caliber": "9mm", "capacity": 15, "slot": "rifle"}
            },
            "round_ball": {
                "class": "consumable", "size": [1, 1],
                "round": {
                    "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30,
                    "box_size": 20
                }
            },
            "round_heavy": {
                "class": "consumable", "size": [1, 1],
                "round": {
                    "caliber": "5.56x45", "muzzle_velocity": 800.0, "drag": 2.5, "damage": 55,
                    "box_size": 20
                }
            },
            "round_9mm": {
                "class": "consumable", "size": [1, 1],
                "round": {
                    "caliber": "9mm", "muzzle_velocity": 400.0, "drag": 3.0, "damage": 20,
                    "box_size": 20
                }
            },
            "rig_chest": {"class": "gear", "size": [3, 2], "rig": {"magazine_slots": {"rifle": 3}}},
            "crowbar": {"class": "tool", "size": [1, 3], "condition": 100}
        });
        let Value::Object(defs) = defs else {
            unreachable!("the literal above is an object");
        };
        defs.into_iter()
            .map(|(name, mut def)| {
                def["weight"] = json!(1.0);
                def["name"] = json!(name.as_str());
                let def = serde_json::from_value(def)
                    .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
                (ItemId::new(name), def)
            })
            .collect()
    }

    fn kit_def(value: Value) -> KitDef {
        serde_json::from_value(value).expect("the fixture kit deserializes")
    }

    fn start(magazines: Value) -> KitDef {
        kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": magazines
        }))
    }

    fn two_full() -> Value {
        json!([
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"}
        ])
    }

    fn resolve(def: &KitDef) -> Result<Kit, KitError> {
        let items = items();
        def.resolve(|item| items.get(item))
    }

    fn error_of(def: &KitDef) -> KitError {
        match resolve(def) {
            Ok(_) => panic!("the kit should have been refused"),
            Err(error) => error,
        }
    }

    #[test]
    fn a_kit_resolves_to_a_chambered_rifle_and_a_rig_with_one_free_slot() {
        let kit = resolve(&start(two_full())).expect("the starting kit resolves");

        let loadout = &kit.loadout;
        assert!(loadout.rifle().is_chambered());
        assert_eq!(loadout.rifle().chamber(), Some(&id("round_ball")));
        assert_eq!(loadout.rifle().magazine().unwrap().capacity(), 30);
        assert_eq!(loadout.rifle().magazine().unwrap().rounds(), 29);
        assert_eq!(loadout.rig().item(), &id("rig_chest"));
        assert_eq!(loadout.rig().slots().len(), 3);
        assert_eq!(loadout.rig().free_slots(), 1);
        assert_eq!(loadout.rig().magazines().count(), 2);
        assert!(loadout.rig().magazines().all(|m| m.rounds() == 30));
    }

    #[test]
    fn a_resolved_kit_carries_the_weapon_definition() {
        let kit = resolve(&start(two_full())).expect("the starting kit resolves");

        assert_eq!(
            kit.weapon,
            FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("rifle"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                remove_ticks: 45,
                seat_ticks: 75,
                charge_ticks: 30,
                check_ticks: 54,
                check_look_at: crate::weapon::CheckLookAt::try_from(0.6).unwrap(),
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: crate::muzzle::MuzzleOffset::new(0.10, 0.29, 0.87).unwrap(),
            }
        );
    }

    /// The fixture items with a rifle of barrel `factor` and a round `fast` leaving at
    /// `velocity` in the rifle's caliber.
    fn barrel_items(factor: f32, velocity: f32) -> HashMap<ItemId, ItemDef> {
        let mut items = items();
        for (name, def) in [
            (
                "rifle",
                json!({
                    "class": "weapon", "size": [2, 5], "condition": 100, "weight": 1.0,
                    "weapon": {
                        "well": "rifle", "fire": "semi_auto", "cooldown_ticks": 6,
                        "slot": "long_gun", "draw_ticks": 0,
                        "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 },
                        "remove_ticks": 45, "seat_ticks": 75, "charge_ticks": 30,
                        "check_ticks": 54, "check_look_at": 0.6,
                        "muzzle_velocity_factor": factor
                    }
                }),
            ),
            (
                "round_fast",
                json!({
                    "class": "consumable", "size": [1, 1], "weight": 1.0,
                    "round": {
                        "caliber": "5.56x45", "muzzle_velocity": velocity,
                        "drag": 1.0, "damage": 30, "box_size": 20
                    }
                }),
            ),
        ] {
            let mut def = def;
            def["name"] = json!(name);
            let def = serde_json::from_value(def)
                .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
            items.insert(ItemId::new(name), def);
        }
        items
    }

    fn barrel_kit(loaded_round: &str, stowed: Value) -> KitDef {
        kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": loaded_round}},
            "magazines": stowed
        }))
    }

    fn resolve_with(items: &HashMap<ItemId, ItemDef>, def: &KitDef) -> Result<Kit, KitError> {
        def.resolve(|item| items.get(item))
    }

    #[test]
    fn a_loaded_round_the_barrel_slows_to_the_minimum_speed_is_refused_naming_both() {
        let items = barrel_items(0.5, 200.0);
        let def = barrel_kit("round_fast", json!([]));

        let error = resolve_with(&items, &def).expect_err("200 x 0.5 is exactly the minimum speed");

        assert!(
            matches!(
                &error,
                KitError::TooSlowFromWeapon { weapon, round }
                    if *weapon == id("rifle") && *round == id("round_fast")
            ),
            "{error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains("rifle") && text.contains("round_fast"),
            "{text}"
        );
    }

    #[test]
    fn a_loaded_round_the_barrel_leaves_just_above_the_minimum_speed_is_accepted() {
        let items = barrel_items(0.5, 202.0);
        let def = barrel_kit("round_fast", json!([]));

        let kit = resolve_with(&items, &def).expect("202 x 0.5 is above the minimum speed");

        assert!(kit.rounds.contains_key(&id("round_fast")));
    }

    #[test]
    fn a_loaded_round_the_barrel_launches_at_an_infinite_speed_is_refused_naming_both() {
        let items = barrel_items(1.0e37, 940.0);
        let def = barrel_kit("round_fast", json!([]));

        let error = resolve_with(&items, &def).expect_err("940 x 1e37 overflows f32");

        assert!(
            matches!(
                &error,
                KitError::NotFiniteFromWeapon { weapon, round }
                    if *weapon == id("rifle") && *round == id("round_fast")
            ),
            "{error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains("rifle") && text.contains("round_fast"),
            "{text}"
        );
    }

    #[test]
    fn a_large_but_finite_launch_speed_is_accepted() {
        let items = barrel_items(10.0, 940.0);
        let def = barrel_kit("round_fast", json!([]));

        let kit = resolve_with(&items, &def).expect("940 x 10 is a finite speed");

        assert!(kit.rounds.contains_key(&id("round_fast")));
    }

    #[test]
    fn a_stowed_round_the_barrel_slows_too_far_is_refused_naming_both() {
        let items = barrel_items(0.5, 150.0);
        let def = kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": [{"magazine": "mag_rifle", "round": "round_fast"}]
        }));

        let error = resolve_with(&items, &def).expect_err("150 x 0.5 is 75 on the rig");

        assert!(
            matches!(
                &error,
                KitError::TooSlowFromWeapon { weapon, round }
                    if *weapon == id("rifle") && *round == id("round_fast")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_slow_round_in_a_magazine_the_weapon_does_not_take_is_not_refused() {
        let mut items = barrel_items(0.5, 940.0);
        items.insert(
            id("round_slow_9mm"),
            serde_json::from_value(json!({
                "name": "Slow 9mm round",
                "class": "consumable", "size": [1, 1], "weight": 1.0,
                "round": {
                    "caliber": "9mm", "muzzle_velocity": 150.0, "drag": 1.0, "damage": 20,
                    "box_size": 20
                }
            }))
            .expect("the fixture round loads"),
        );
        let def = kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": [{"magazine": "mag_pistol", "round": "round_slow_9mm"}]
        }));

        let kit =
            resolve_with(&items, &def).expect("a pistol magazine is not fired by this barrel");

        assert!(kit.rounds.contains_key(&id("round_slow_9mm")));
    }

    fn boxed_round_kit(loaded_round: &str, boxed_round: &str) -> KitDef {
        kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": loaded_round}},
            "magazines": [],
            "carried": [{"item": boxed_round, "count": 5}]
        }))
    }

    #[test]
    fn a_boxed_round_the_worn_weapon_launches_too_slowly_is_refused() {
        let items = barrel_items(0.5, 200.0);
        let def = boxed_round_kit("round_ball", "round_fast");

        let error = resolve_with(&items, &def).expect_err("200 x 0.5 is exactly the minimum speed");

        assert!(
            matches!(
                &error,
                KitError::TooSlowFromWeapon { weapon, round }
                    if *weapon == id("rifle") && *round == id("round_fast")
            ),
            "{error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains("rifle") && text.contains("round_fast"),
            "{text}"
        );
    }

    #[test]
    fn a_boxed_round_the_worn_weapon_launches_non_finite_is_refused() {
        let mut items = barrel_items(3.0e36, 940.0);
        items.insert(
            id("round_tiny"),
            serde_json::from_value(json!({
                "name": "Tiny round",
                "class": "consumable", "size": [1, 1], "weight": 1.0,
                "round": {
                    "caliber": "5.56x45", "muzzle_velocity": 101.0, "drag": 1.0, "damage": 10,
                    "box_size": 20
                }
            }))
            .expect("the fixture round loads"),
        );
        let def = boxed_round_kit("round_tiny", "round_fast");

        let error = resolve_with(&items, &def).expect_err("940 x 3e36 overflows f32");

        assert!(
            matches!(
                &error,
                KitError::NotFiniteFromWeapon { weapon, round }
                    if *weapon == id("rifle") && *round == id("round_fast")
            ),
            "{error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains("rifle") && text.contains("round_fast"),
            "{text}"
        );
    }

    #[test]
    fn a_boxed_round_the_worn_weapon_launches_just_above_the_minimum_speed_is_accepted() {
        let items = barrel_items(0.5, 202.0);
        let def = boxed_round_kit("round_ball", "round_fast");

        let kit = resolve_with(&items, &def).expect("202 x 0.5 is above the minimum speed");

        assert!(kit.rounds.contains_key(&id("round_fast")));
    }

    #[test]
    fn a_box_of_a_caliber_no_worn_weapon_takes_is_not_checked() {
        let mut items = barrel_items(0.5, 940.0);
        items.insert(
            id("round_slow_9mm"),
            serde_json::from_value(json!({
                "name": "Slow 9mm round",
                "class": "consumable", "size": [1, 1], "weight": 1.0,
                "round": {
                    "caliber": "9mm", "muzzle_velocity": 150.0, "drag": 1.0, "damage": 20,
                    "box_size": 20
                }
            }))
            .expect("the fixture round loads"),
        );
        let def = boxed_round_kit("round_ball", "round_slow_9mm");

        let kit = resolve_with(&items, &def).expect("no worn weapon fires 9 mm");

        assert!(kit.rounds.contains_key(&id("round_slow_9mm")));
    }

    #[test]
    fn a_resolved_kit_carries_the_stats_of_every_round_it_names() {
        let def = kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": [
                {"magazine": "mag_rifle", "round": "round_heavy"},
                {"magazine": "mag_rifle", "round": "round_ball"}
            ]
        }));

        let kit = resolve(&def).expect("the kit resolves");

        let expected = BTreeMap::from([
            (
                id("round_ball"),
                RoundStats {
                    ballistics: Ballistics {
                        muzzle_velocity: 940.0,
                        drag: 1.0,
                    },
                    damage: 30,
                },
            ),
            (
                id("round_heavy"),
                RoundStats {
                    ballistics: Ballistics {
                        muzzle_velocity: 800.0,
                        drag: 2.5,
                    },
                    damage: 55,
                },
            ),
        ]);
        assert_eq!(kit.rounds, expected);
    }

    #[test]
    fn a_kit_names_only_the_rounds_it_carries() {
        let kit = resolve(&start(json!([]))).expect("the kit resolves");

        assert_eq!(kit.rounds.keys().collect::<Vec<_>>(), [&id("round_ball")]);
    }

    #[test]
    fn rig_magazines_are_stowed_in_listed_order_from_the_first_slot() {
        let def = start(json!([
            {"magazine": "mag_rifle", "round": "round_ball", "rounds": 5},
            {"magazine": "mag_rifle", "round": "round_ball", "rounds": 6}
        ]));

        let kit = resolve(&def).expect("the kit resolves");

        let rounds: Vec<Option<u32>> = kit
            .loadout
            .rig()
            .slots()
            .iter()
            .map(|slot| slot.as_ref().map(Magazine::rounds))
            .collect();
        assert_eq!(rounds, [Some(5), Some(6), None]);
    }

    #[test]
    fn a_short_fill_holds_only_the_listed_rounds() {
        let def = kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {
                "weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball", "rounds": 10
            }}
        }));

        let kit = resolve(&def).expect("a kit with no spare magazines resolves");

        assert_eq!(kit.loadout.rifle().magazine().unwrap().rounds(), 9);
        assert!(kit.loadout.rifle().is_chambered());
        assert_eq!(kit.loadout.rig().free_slots(), 3);
    }

    #[test]
    fn a_kit_with_more_magazines_than_rig_slots_is_refused() {
        let four = json!([
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"}
        ]);

        let error = error_of(&start(four));

        assert!(
            matches!(
                &error,
                KitError::RigOverfilled { rig, kind, slots: 3, magazines: 4 }
                    if *rig == id("rig_chest") && kind.as_str() == "rifle"
            ),
            "{error:?}"
        );
        assert!(error.to_string().contains("rig_chest"), "{error}");
    }

    #[test]
    fn a_kit_with_exactly_as_many_magazines_as_slots_is_accepted() {
        let three = json!([
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"}
        ]);

        let kit = resolve(&start(three)).expect("three magazines fit three slots");

        assert_eq!(kit.loadout.rig().free_slots(), 0);
    }

    #[test]
    fn an_unknown_item_id_is_refused_naming_it() {
        let cases = [
            json!({"rig": "nope", "weapons": {"primary":
                   {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}}}),
            json!({"rig": "rig_chest", "weapons": {"primary":
                   {"weapon": "nope", "magazine": "mag_rifle", "round": "round_ball"}}}),
            json!({"rig": "rig_chest", "weapons": {"primary":
                   {"weapon": "rifle", "magazine": "nope", "round": "round_ball"}}}),
            json!({"rig": "rig_chest", "weapons": {"primary":
                   {"weapon": "rifle", "magazine": "mag_rifle", "round": "nope"}}}),
            json!({"rig": "rig_chest", "weapons": {"primary":
                   {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
                   "magazines": [{"magazine": "nope", "round": "round_ball"}]}),
        ];
        for case in cases {
            let error = error_of(&kit_def(case.clone()));

            assert!(
                matches!(&error, KitError::UnknownItem { id: unknown } if *unknown == id("nope")),
                "{case}: {error:?}"
            );
            assert!(error.to_string().contains("nope"), "{error}");
        }
    }

    #[test]
    fn an_item_of_the_wrong_kind_is_refused_naming_it() {
        let cases = [
            (
                "crowbar",
                "rig",
                json!({"rig": "crowbar", "weapons": {"primary":
                {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}}}),
            ),
            (
                "mag_rifle",
                "weapon",
                json!({"rig": "rig_chest", "weapons": {"primary":
                {"weapon": "mag_rifle", "magazine": "mag_rifle", "round": "round_ball"}}}),
            ),
            (
                "round_ball",
                "magazine",
                json!({"rig": "rig_chest", "weapons": {"primary":
                {"weapon": "rifle", "magazine": "round_ball", "round": "round_ball"}}}),
            ),
            (
                "rig_chest",
                "round",
                json!({"rig": "rig_chest", "weapons": {"primary":
                {"weapon": "rifle", "magazine": "mag_rifle", "round": "rig_chest"}}}),
            ),
            (
                "crowbar",
                "magazine",
                json!({"rig": "rig_chest", "weapons": {"primary":
                {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
                "magazines": [{"magazine": "crowbar", "round": "round_ball"}]}),
            ),
        ];
        for (offender, expected, case) in cases {
            let error = error_of(&kit_def(case));

            assert!(
                matches!(
                    &error,
                    KitError::WrongKind { id: wrong, expected: kind }
                        if *wrong == id(offender) && *kind == expected
                ),
                "{offender} as {expected}: {error:?}"
            );
            assert!(error.to_string().contains(offender), "{error}");
        }
    }

    #[test]
    fn a_round_of_another_caliber_is_refused() {
        let def = kit_def(json!({"rig": "rig_chest", "weapons": {"primary":
            {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_9mm"}}}));

        let error = error_of(&def);

        assert!(
            matches!(
                &error,
                KitError::RoundDoesNotFit { round, magazine }
                    if *round == id("round_9mm") && *magazine == id("mag_rifle")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_stowed_magazine_with_a_round_of_another_caliber_is_refused() {
        let def = start(json!([{"magazine": "mag_rifle", "round": "round_9mm"}]));

        let error = error_of(&def);

        assert!(
            matches!(
                &error,
                KitError::RoundDoesNotFit { round, magazine }
                    if *round == id("round_9mm") && *magazine == id("mag_rifle")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn more_rounds_than_the_magazine_holds_is_refused() {
        let loaded = kit_def(json!({"rig": "rig_chest", "weapons": {"primary":
            {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball", "rounds": 31}}}));
        let stowed = start(json!([
            {"magazine": "mag_rifle", "round": "round_ball", "rounds": 31}
        ]));

        for (label, def) in [("loaded", loaded), ("stowed", stowed)] {
            let error = error_of(&def);

            assert!(
                matches!(
                    &error,
                    KitError::OverCapacity { magazine, rounds: 31, capacity: 30 }
                        if *magazine == id("mag_rifle")
                ),
                "{label}: {error:?}"
            );
        }
    }

    #[test]
    fn the_loaded_magazine_must_fit_the_weapon() {
        let def = kit_def(json!({"rig": "rig_chest", "weapons": {"primary":
            {"weapon": "rifle", "magazine": "mag_pistol", "round": "round_9mm"}}}));

        let error = error_of(&def);

        assert!(
            matches!(
                &error,
                KitError::MagazineDoesNotFit { magazine, weapon }
                    if *magazine == id("mag_pistol") && *weapon == id("rifle")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_rig_magazine_that_does_not_fit_the_weapon_is_allowed() {
        let def = start(json!([
            {"magazine": "mag_pistol", "round": "round_9mm"},
            {"magazine": "mag_rifle", "round": "round_ball"}
        ]));

        let kit = resolve(&def).expect("rig magazines need not fit the weapon");

        assert_eq!(kit.loadout.rig().magazines().count(), 2);
        assert!(kit.loadout.can_reload());
    }

    #[test]
    fn a_kit_with_an_unknown_field_is_refused() {
        let result = serde_json::from_value::<KitDef>(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magzines": []
        }));

        let text = result.expect_err("a misspelt field is refused").to_string();
        assert!(text.contains("magzines"), "{text}");
    }

    /// [`items`] plus a sidearm pistol for the pistol well, a long-gun SMG for an SMG well, and
    /// the SMG's magazine, which takes a pistol slot.
    fn armed_items() -> HashMap<ItemId, ItemDef> {
        let mut items = items();
        let muzzle = json!({ "side": 0.10, "down": 0.2, "forward": 0.5 });
        for (name, def) in [
            (
                "pistol",
                json!({
                    "class": "weapon", "size": [1, 2], "condition": 100, "weight": 1.0,
                    "weapon": {
                        "well": "pistol", "fire": "semi_auto", "cooldown_ticks": 4,
                        "remove_ticks": 24, "seat_ticks": 36, "charge_ticks": 15, "slot": "sidearm",
                        "check_ticks": 54, "check_look_at": 0.6,
                        "draw_ticks": 20, "muzzle": muzzle
                    }
                }),
            ),
            (
                "smg",
                json!({
                    "class": "weapon", "size": [2, 3], "condition": 100, "weight": 3.0,
                    "weapon": {
                        "well": "smg", "fire": "semi_auto", "cooldown_ticks": 3,
                        "remove_ticks": 36, "seat_ticks": 54, "charge_ticks": 20, "slot": "long_gun",
                        "check_ticks": 54, "check_look_at": 0.6,
                        "draw_ticks": 30, "muzzle": muzzle
                    }
                }),
            ),
            (
                "mag_smg",
                json!({
                    "class": "gear", "size": [1, 2], "weight": 0.5,
                    "magazine": {"well": "smg", "caliber": "9mm", "capacity": 30, "slot": "pistol"}
                }),
            ),
        ] {
            let mut def = def;
            def["name"] = json!(name);
            let def = serde_json::from_value(def)
                .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
            items.insert(ItemId::new(name), def);
        }
        items
    }

    fn armed_kit(weapons: Value) -> KitDef {
        kit_def(json!({"rig": "rig_chest", "weapons": weapons}))
    }

    fn rifle_entry() -> Value {
        json!({"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"})
    }

    fn pistol_entry() -> Value {
        json!({"weapon": "pistol", "magazine": "mag_pistol", "round": "round_9mm", "rounds": 5})
    }

    fn resolve_armed(def: &KitDef) -> Result<Kit, KitError> {
        let items = armed_items();
        def.resolve(|item| items.get(item))
    }

    #[test]
    fn a_sidearm_entry_is_worn_loaded_in_the_sidearm_slot_while_the_primary_stays_in_hand() {
        let def = armed_kit(json!({"primary": rifle_entry(), "sidearm": pistol_entry()}));

        let kit = resolve_armed(&def).expect("a rifle and a pistol resolve");

        let loadout = &kit.loadout;
        assert_eq!(loadout.held_slot(), WeaponSlot::Primary);
        let sidearm = loadout
            .weapon(WeaponSlot::Sidearm)
            .expect("the pistol is in the sidearm slot");
        assert_eq!(sidearm.item(), Some(&id("pistol")));
        assert_eq!(sidearm.magazine().unwrap().item(), &id("mag_pistol"));
        assert_eq!(
            sidearm.magazine().unwrap().rounds(),
            4,
            "five rounds, one chambered"
        );
        assert!(sidearm.is_chambered());
        assert_eq!(
            loadout.weapon(WeaponSlot::Primary).and_then(Firearm::item),
            Some(&id("rifle"))
        );
        assert_eq!(loadout.weapon(WeaponSlot::Secondary), None);
        assert!(kit.rounds.contains_key(&id("round_9mm")));
    }

    #[test]
    fn a_secondary_entry_is_worn_in_the_secondary_slot() {
        let smg = json!({"weapon": "smg", "magazine": "mag_smg", "round": "round_9mm"});
        let def = armed_kit(json!({"primary": rifle_entry(), "secondary": smg}));

        let kit = resolve_armed(&def).expect("a rifle and an SMG resolve");

        let secondary = kit
            .loadout
            .weapon(WeaponSlot::Secondary)
            .expect("the SMG is in the secondary slot");
        assert_eq!(secondary.item(), Some(&id("smg")));
        assert_eq!(secondary.magazine().unwrap().capacity(), 30);
        assert_eq!(kit.loadout.weapon(WeaponSlot::Sidearm), None);
    }

    #[test]
    fn a_kit_without_a_primary_weapon_is_refused() {
        let items = armed_items();
        for weapons in [json!({"sidearm": pistol_entry()}), json!({})] {
            let def = armed_kit(weapons.clone());

            let as_a_loadout = def.resolve(|item| items.get(item));
            let as_remains = def.resolve_remains(|item| items.get(item));

            assert_eq!(
                as_a_loadout.expect_err("the player would hold nothing"),
                KitError::NoPrimaryWeapon,
                "{weapons}"
            );
            assert_eq!(
                as_remains.expect_err("an enemy needs a primary too"),
                KitError::NoPrimaryWeapon,
                "{weapons}"
            );
        }
    }

    #[test]
    fn a_weapon_in_the_wrong_kind_of_slot_is_refused_naming_it() {
        let smg = json!({"weapon": "smg", "magazine": "mag_smg", "round": "round_9mm"});
        let cases = [
            (
                "sidearm",
                json!({"primary": rifle_entry(), "sidearm": smg}),
                "smg",
            ),
            (
                "sidearm",
                json!({"primary": rifle_entry(), "sidearm": rifle_entry()}),
                "rifle",
            ),
            ("primary", json!({"primary": pistol_entry()}), "pistol"),
            (
                "secondary",
                json!({"primary": rifle_entry(), "secondary": pistol_entry()}),
                "pistol",
            ),
        ];
        for (slot, weapons, weapon) in cases {
            let error = resolve_armed(&armed_kit(weapons.clone()))
                .expect_err("a weapon of another kind does not fit the slot");

            assert_eq!(
                error,
                KitError::WrongWeaponSlot {
                    weapon: id(weapon),
                    slot
                },
                "{weapons}"
            );
            assert!(error.to_string().contains(weapon), "{error}");
        }
    }

    #[test]
    fn a_sidearm_magazine_must_fit_the_sidearm() {
        let wrong = json!({"weapon": "pistol", "magazine": "mag_smg", "round": "round_9mm"});
        let def = armed_kit(json!({"primary": rifle_entry(), "sidearm": wrong}));

        let error = resolve_armed(&def).expect_err("an SMG magazine does not fit the pistol");

        assert_eq!(
            error,
            KitError::MagazineDoesNotFit {
                magazine: id("mag_smg"),
                weapon: id("pistol")
            }
        );
    }

    #[test]
    fn a_dead_enemys_remains_carry_every_weapon_its_kit_wears_in_slot_order() {
        let smg = json!({"weapon": "smg", "magazine": "mag_smg", "round": "round_9mm"});
        let def = armed_kit(json!({
            "primary": rifle_entry(), "secondary": smg, "sidearm": pistol_entry()
        }));
        let items = armed_items();

        let (remains, rounds) = def
            .resolve_remains(|item| items.get(item))
            .expect("the kit resolves as remains");

        let carried: Vec<(Option<&ItemId>, &ItemId, u32, Option<&ItemId>)> = remains
            .carried
            .iter()
            .filter_map(|item| match item {
                Item::Weapon(weapon) => Some((
                    weapon.item(),
                    weapon.magazine().unwrap().item(),
                    weapon.magazine().unwrap().rounds(),
                    weapon.chamber(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            remains.carried.len(),
            3,
            "the three weapons and nothing else"
        );
        assert_eq!(
            carried,
            [
                (
                    Some(&id("rifle")),
                    &id("mag_rifle"),
                    29,
                    Some(&id("round_ball"))
                ),
                (Some(&id("smg")), &id("mag_smg"), 29, Some(&id("round_9mm"))),
                (
                    Some(&id("pistol")),
                    &id("mag_pistol"),
                    4,
                    Some(&id("round_9mm"))
                ),
            ],
            "each weapon keeps its own magazine and chambered round"
        );
        assert!(rounds.contains_key(&id("round_9mm")));
    }

    /// [`armed_items`] plus `pistol_slow` and `smg_slow`, the same weapons with a 0.1 barrel
    /// that leaves a 400 m/s round at 40, under the minimum speed.
    fn slow_barrel_items() -> HashMap<ItemId, ItemDef> {
        let mut items = armed_items();
        for (name, well, slot) in [
            ("pistol_slow", "pistol", "sidearm"),
            ("smg_slow", "smg", "long_gun"),
        ] {
            let def = serde_json::from_value(json!({
                "name": name, "class": "weapon", "size": [1, 2], "condition": 100,
                "weight": 1.0,
                "weapon": {
                    "well": well, "fire": "semi_auto", "cooldown_ticks": 4,
                    "remove_ticks": 24, "seat_ticks": 36, "charge_ticks": 15, "slot": slot,
                    "check_ticks": 54, "check_look_at": 0.6,
                    "draw_ticks": 0,
                    "muzzle": { "side": 0.10, "down": 0.2, "forward": 0.5 },
                    "muzzle_velocity_factor": 0.1
                }
            }))
            .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
            items.insert(id(name), def);
        }
        items
    }

    #[test]
    fn a_secondary_or_sidearm_entry_naming_a_bad_item_is_refused_naming_it() {
        let items = slow_barrel_items();
        let ball = id("round_ball");
        let nine = id("round_9mm");
        let entry = |weapon: &str, magazine: &str, round: &str, rounds: Value| json!({"weapon": weapon, "magazine": magazine, "round": round, "rounds": rounds});
        let slots = [
            ("secondary", "smg", "smg_slow", "mag_smg", 30),
            ("sidearm", "pistol", "pistol_slow", "mag_pistol", 15),
        ];
        for (slot, weapon, slow, magazine, capacity) in slots {
            let cases = [
                (
                    entry("ghost", magazine, "round_9mm", json!(null)),
                    KitError::UnknownItem { id: id("ghost") },
                ),
                (
                    entry(weapon, "mag_ghost", "round_9mm", json!(null)),
                    KitError::UnknownItem {
                        id: id("mag_ghost"),
                    },
                ),
                (
                    entry(weapon, magazine, "round_ghost", json!(null)),
                    KitError::UnknownItem {
                        id: id("round_ghost"),
                    },
                ),
                (
                    entry(weapon, magazine, "round_ball", json!(null)),
                    KitError::RoundDoesNotFit {
                        round: ball.clone(),
                        magazine: id(magazine),
                    },
                ),
                (
                    entry(weapon, magazine, "round_9mm", json!(capacity + 1)),
                    KitError::OverCapacity {
                        magazine: id(magazine),
                        rounds: capacity + 1,
                        capacity,
                    },
                ),
                (
                    entry(slow, magazine, "round_9mm", json!(null)),
                    KitError::TooSlowFromWeapon {
                        weapon: id(slow),
                        round: nine.clone(),
                    },
                ),
            ];
            for (worn, expected) in cases {
                let def = armed_kit(json!({"primary": rifle_entry(), slot: worn}));

                let error = def
                    .resolve(|item| items.get(item))
                    .expect_err("a bad entry in the slot is refused");

                assert_eq!(error, expected, "{slot}: {worn:?}");
            }
        }
    }

    #[test]
    fn a_rounds_launch_is_checked_against_the_weapon_that_fires_it_not_the_primary() {
        let mut items = slow_barrel_items();
        let slow_rifle = barrel_items(0.5, 940.0)
            .remove(&id("rifle"))
            .expect("the barrel fixture defines the rifle");
        items.insert(id("rifle"), slow_rifle);
        items.insert(
            id("round_slow_9mm"),
            serde_json::from_value(json!({
                "name": "Slow 9mm round",
                "class": "consumable", "size": [1, 1], "weight": 1.0,
                "round": {
                    "caliber": "9mm", "muzzle_velocity": 150.0, "drag": 1.0, "damage": 20,
                    "box_size": 20
                }
            }))
            .expect("the fixture round loads"),
        );
        let stowed = |round: &str| json!([{"magazine": "mag_pistol", "round": round}]);
        let with_pistol = |weapon: &str, round: &str| {
            kit_def(json!({
                "rig": "rig_chest",
                "weapons": {
                    "primary": rifle_entry(),
                    "sidearm": {"weapon": weapon, "magazine": "mag_pistol", "round": "round_9mm"}
                },
                "magazines": stowed(round)
            }))
        };

        let fine = with_pistol("pistol", "round_slow_9mm").resolve(|item| items.get(item));
        let slowed = with_pistol("pistol_slow", "round_9mm").resolve(|item| items.get(item));

        assert!(
            fine.is_ok(),
            "150 leaves the pistol's 1.0 barrel at 150; the primary's 0.5 barrel is not the one that fires it: {fine:?}"
        );
        assert_eq!(
            slowed.expect_err("a stowed round the worn pistol's barrel slows too far"),
            KitError::TooSlowFromWeapon {
                weapon: id("pistol_slow"),
                round: id("round_9mm")
            }
        );
    }

    fn boxed_sidearm_items() -> HashMap<ItemId, ItemDef> {
        let mut items = slow_barrel_items();
        let slow_rifle = barrel_items(0.5, 940.0)
            .remove(&id("rifle"))
            .expect("the barrel fixture defines the rifle");
        items.insert(id("rifle"), slow_rifle);
        items.insert(
            id("pistol_half"),
            serde_json::from_value(json!({
                "name": "pistol_half", "class": "weapon", "size": [1, 2], "condition": 100,
                "weight": 1.0,
                "weapon": {
                    "well": "pistol", "fire": "semi_auto", "cooldown_ticks": 4,
                    "remove_ticks": 24, "seat_ticks": 36, "charge_ticks": 15, "slot": "sidearm",
                    "check_ticks": 54, "check_look_at": 0.6,
                    "draw_ticks": 0,
                    "muzzle": { "side": 0.10, "down": 0.2, "forward": 0.5 },
                    "muzzle_velocity_factor": 0.5
                }
            }))
            .expect("the fixture pistol loads"),
        );
        items.insert(
            id("round_slow_9mm"),
            serde_json::from_value(json!({
                "name": "Slow 9mm round",
                "class": "consumable", "size": [1, 1], "weight": 1.0,
                "round": {
                    "caliber": "9mm", "muzzle_velocity": 150.0, "drag": 1.0, "damage": 20,
                    "box_size": 20
                }
            }))
            .expect("the fixture round loads"),
        );
        items
    }

    fn boxed_sidearm_kit(sidearm: &str, boxed_round: &str) -> KitDef {
        kit_def(json!({
            "rig": "rig_chest",
            "weapons": {
                "primary": rifle_entry(),
                "sidearm": {"weapon": sidearm, "magazine": "mag_pistol", "round": "round_9mm"}
            },
            "magazines": [],
            "carried": [{"item": boxed_round, "count": 5}]
        }))
    }

    #[test]
    fn a_boxed_round_is_refused_by_the_slow_sidearm_that_fires_it_for_player_and_enemy() {
        let items = boxed_sidearm_items();
        let def = boxed_sidearm_kit("pistol_half", "round_slow_9mm");
        let expected = KitError::TooSlowFromWeapon {
            weapon: id("pistol_half"),
            round: id("round_slow_9mm"),
        };

        let player = def.resolve(|item| items.get(item));
        let enemy = def.resolve_remains(|item| items.get(item));

        assert_eq!(
            player.expect_err("the worn pistol's 0.5 barrel slows a boxed 150 m/s round to 75"),
            expected
        );
        assert_eq!(
            enemy.expect_err("the enemy path refuses it the same way"),
            expected
        );
    }

    #[test]
    fn a_boxed_round_the_sidearm_launches_fast_enough_loads_despite_a_slow_primary_barrel() {
        let items = boxed_sidearm_items();
        let def = boxed_sidearm_kit("pistol", "round_slow_9mm");

        let player = def.resolve(|item| items.get(item));
        let enemy = def.resolve_remains(|item| items.get(item));

        assert!(
            player.is_ok(),
            "150 leaves the pistol's 1.0 barrel at 150; the rifle's 0.5 barrel does not fire it: {player:?}"
        );
        assert!(enemy.is_ok(), "{:?}", enemy.err());
    }

    fn loot_items() -> HashMap<ItemId, ItemDef> {
        let mut items = items();
        for (name, def) in [
            (
                "backpack_small",
                json!({"class": "gear", "size": [3, 3], "weight": 1.5, "backpack": {}}),
            ),
            (
                "bandage",
                json!({"class": "consumable", "size": [1, 1], "weight": 0.1, "uses": 1}),
            ),
        ] {
            let mut def = def;
            def["name"] = json!(name);
            let def = serde_json::from_value(def)
                .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
            items.insert(ItemId::new(name), def);
        }
        items
    }

    fn with_loot(backpack: Value, carried: Value) -> KitDef {
        kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": [{"magazine": "mag_rifle", "round": "round_ball", "rounds": 12}],
            "backpack": backpack,
            "carried": carried
        }))
    }

    fn resolve_loot(def: &KitDef) -> Result<Kit, KitError> {
        let items = loot_items();
        def.resolve(|item| items.get(item))
    }

    fn remains_of(def: &KitDef) -> Result<(Remains, BTreeMap<ItemId, RoundStats>), KitError> {
        let items = loot_items();
        def.resolve_remains(|item| items.get(item))
    }

    #[test]
    fn a_kit_resolves_its_backpack_and_carried_items_into_the_inventory() {
        let def = with_loot(
            json!("backpack_small"),
            json!([
                {"item": "bandage"},
                {"item": "mag_rifle", "round": "round_ball", "rounds": 10},
                {"item": "round_ball", "count": 20},
                {"item": "mag_rifle", "round": "round_heavy"}
            ]),
        );

        let kit = resolve_loot(&def).expect("the kit resolves");

        assert_eq!(kit.loadout.backpack(), Some(&id("backpack_small")));
        let inventory = kit.loadout.inventory();
        assert_eq!(inventory.len(), 4, "{inventory:?}");
        assert_eq!(
            inventory[0],
            Item::Other(Piece::worn(id("bandage"), Wear::Uses(NonZeroU32::MIN)))
        );
        let held = |round: &str, rounds: u32| {
            Item::Magazine(
                Magazine::filled(
                    id("mag_rifle"),
                    &crate::test_support::spec("rifle", 30),
                    &id(round),
                    rounds,
                )
                .expect("the rounds fit"),
            )
        };
        assert_eq!(inventory[1], held("round_ball", 10));
        assert_eq!(
            inventory[2],
            Item::AmmoBox(crate::test_support::ammo_box("round_ball", 20))
        );
        assert_eq!(
            inventory[3],
            held("round_heavy", 30),
            "a magazine with no rounds listed is full"
        );
    }

    #[test]
    fn a_kit_naming_a_non_backpack_as_backpack_is_refused() {
        for offender in ["crowbar", "rig_chest", "bandage"] {
            let def = with_loot(json!(offender), json!([]));

            let resolved = resolve_loot(&def).expect_err("not a backpack");
            let remains = remains_of(&def).expect_err("not a backpack");

            for error in [resolved, remains] {
                assert!(
                    matches!(
                        &error,
                        KitError::WrongKind { id: wrong, expected: "backpack" }
                            if *wrong == id(offender)
                    ),
                    "{offender}: {error:?}"
                );
            }
        }
    }

    #[test]
    fn a_kit_naming_an_unknown_backpack_or_carried_item_is_refused() {
        let cases = [
            with_loot(json!("nope"), json!([])),
            with_loot(json!("backpack_small"), json!([{"item": "nope"}])),
        ];
        for def in cases {
            let error = resolve_loot(&def).expect_err("an unknown item");

            assert!(
                matches!(&error, KitError::UnknownItem { id: unknown } if *unknown == id("nope")),
                "{error:?}"
            );
        }
    }

    #[test]
    fn a_carried_entry_whose_fields_do_not_fit_its_item_is_refused() {
        let cases = [
            (
                "a magazine with a count",
                json!({"item": "mag_rifle", "round": "round_ball", "count": 3}),
            ),
            ("a magazine with no round", json!({"item": "mag_rifle"})),
            (
                "a round with a round",
                json!({"item": "round_ball", "round": "round_ball", "count": 3}),
            ),
            (
                "a round with rounds",
                json!({"item": "round_ball", "rounds": 3, "count": 3}),
            ),
            ("a round with no count", json!({"item": "round_ball"})),
            (
                "a tool with a count",
                json!({"item": "crowbar", "count": 1}),
            ),
            (
                "a tool with a round",
                json!({"item": "crowbar", "round": "round_ball"}),
            ),
            (
                "a tool with rounds",
                json!({"item": "crowbar", "rounds": 1}),
            ),
            (
                "a bandage with a count",
                json!({"item": "bandage", "count": 2}),
            ),
        ];
        for (label, entry) in cases {
            let offender = entry["item"].as_str().expect("an item id").to_owned();
            let def = with_loot(json!("backpack_small"), json!([entry]));

            let resolved = resolve_loot(&def).expect_err(label);
            let remains = remains_of(&def).expect_err(label);

            for error in [resolved, remains] {
                assert!(
                    matches!(&error, KitError::EntryFields { id: named } if *named == id(&offender)),
                    "{label}: {error:?}"
                );
                assert!(error.to_string().contains(&offender), "{label}: {error}");
            }
        }
    }

    #[test]
    fn a_carried_entry_with_a_wrong_kind_round_or_too_many_rounds_is_refused() {
        let wrong_round = with_loot(
            json!("backpack_small"),
            json!([{"item": "mag_rifle", "round": "crowbar"}]),
        );
        let too_many = with_loot(
            json!("backpack_small"),
            json!([{"item": "mag_rifle", "round": "round_ball", "rounds": 31}]),
        );

        let kind = resolve_loot(&wrong_round).expect_err("a crowbar is not a round");
        let capacity = resolve_loot(&too_many).expect_err("31 rounds do not fit 30");

        assert!(
            matches!(&kind, KitError::WrongKind { id: wrong, expected: "round" } if *wrong == id("crowbar")),
            "{kind:?}"
        );
        assert!(
            matches!(
                &capacity,
                KitError::OverCapacity {
                    rounds: 31,
                    capacity: 30,
                    ..
                }
            ),
            "{capacity:?}"
        );
    }

    #[test]
    fn a_kit_resolves_into_remains_with_its_rig_backpack_and_rifle_first() {
        let def = with_loot(json!("backpack_small"), json!([{"item": "bandage"}]));

        let (remains, rounds) = remains_of(&def).expect("the enemy kit resolves");

        let rig = remains.rig.as_ref().expect("the enemy wears a rig");
        assert_eq!(rig.item(), &id("rig_chest"));
        assert_eq!(rig.slots().len(), 3);
        let on_rig: Vec<u32> = rig.magazines().map(Magazine::rounds).collect();
        assert_eq!(on_rig, [12]);
        assert_eq!(remains.backpack, Some(Piece::new(id("backpack_small"))));
        assert_eq!(remains.carried.len(), 2, "{:?}", remains.carried);
        let Item::Weapon(rifle) = &remains.carried[0] else {
            panic!("the rifle comes first, got {:?}", remains.carried[0]);
        };
        assert_eq!(rifle.magazine().unwrap().rounds(), 29);
        assert!(rifle.is_chambered());
        assert_eq!(
            remains.carried[1],
            Item::Other(Piece::worn(id("bandage"), Wear::Uses(NonZeroU32::MIN)))
        );
        assert_eq!(
            rounds.keys().collect::<Vec<_>>(),
            [&id("round_ball")],
            "the kit names one round"
        );
    }

    #[test]
    fn remains_carry_the_ballistics_of_every_round_in_the_kit() {
        let def = kit_def(json!({
            "rig": "rig_chest",
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": [{"magazine": "mag_rifle", "round": "round_heavy", "rounds": 12}],
            "carried": [{"item": "round_9mm", "count": 5}]
        }));

        let (_, rounds) = remains_of(&def).expect("the enemy kit resolves");

        assert_eq!(
            rounds.get(&id("round_heavy")),
            Some(&RoundStats {
                ballistics: Ballistics {
                    muzzle_velocity: 800.0,
                    drag: 2.5
                },
                damage: 55
            })
        );
        assert_eq!(
            rounds.get(&id("round_9mm")),
            Some(&RoundStats {
                ballistics: Ballistics {
                    muzzle_velocity: 400.0,
                    drag: 3.0
                },
                damage: 20
            }),
            "a round only carried loose"
        );
        assert_eq!(rounds.len(), 3);
    }

    /// The fixture items with a rig of one rifle slot and two pistol slots, and magazines
    /// that name the kind of slot they take.
    fn kinded_items() -> HashMap<ItemId, ItemDef> {
        let mut items = items();
        for (name, def) in [
            (
                "rig_chest",
                json!({"class": "gear", "size": [3, 2], "weight": 1.0,
                    "rig": {"magazine_slots": {"rifle": 1, "pistol": 2}}}),
            ),
            (
                "mag_rifle",
                json!({"class": "gear", "size": [1, 2], "weight": 1.0,
                    "magazine": {"well": "rifle", "caliber": "5.56x45", "capacity": 30,
                        "slot": "rifle"}}),
            ),
            (
                "mag_pistol",
                json!({"class": "gear", "size": [1, 1], "weight": 1.0,
                    "magazine": {"well": "pistol", "caliber": "9mm", "capacity": 15,
                        "slot": "pistol"}}),
            ),
        ] {
            let mut def = def;
            def["name"] = json!(name);
            let def = serde_json::from_value(def)
                .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
            items.insert(ItemId::new(name), def);
        }
        items
    }

    fn resolve_kinded(def: &KitDef) -> Result<Kit, KitError> {
        let items = kinded_items();
        def.resolve(|item| items.get(item))
    }

    #[test]
    fn a_kit_stowing_more_magazines_than_their_kinds_slots_is_refused() {
        let def = start(json!([
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"}
        ]));

        let error = resolve_kinded(&def).expect_err("one rifle slot cannot hold two magazines");

        assert!(
            matches!(&error, KitError::RigOverfilled { rig, .. } if *rig == id("rig_chest")),
            "{error:?}"
        );
        assert!(error.to_string().contains("rig_chest"), "{error}");
    }

    #[test]
    fn an_overfilled_kind_reports_that_kinds_slots_and_magazines() {
        let def = start(json!([
            {"magazine": "mag_pistol", "round": "round_9mm"},
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_rifle", "round": "round_ball"}
        ]));

        let error = resolve_kinded(&def).expect_err("one rifle slot cannot hold two magazines");

        assert!(
            matches!(
                &error,
                KitError::RigOverfilled { rig, kind, slots: 1, magazines: 2 }
                    if *rig == id("rig_chest") && kind.as_str() == "rifle"
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "2 rifle magazines do not fit the 1 rifle slots of rig \"rig_chest\""
        );
    }

    #[test]
    fn a_magazine_kind_the_rig_lacks_reports_zero_slots() {
        let mut items = kinded_items();
        let rifle_only = json!({"name": "Rig", "class": "gear", "size": [3, 2], "weight": 1.0,
            "rig": {"magazine_slots": {"rifle": 1}}});
        items.insert(
            id("rig_chest"),
            serde_json::from_value(rifle_only).expect("the fixture rig loads"),
        );
        let def = start(json!([{"magazine": "mag_pistol", "round": "round_9mm"}]));

        let error = def
            .resolve(|item| items.get(item))
            .expect_err("the rig has no pistol slot");

        assert!(
            matches!(
                &error,
                KitError::RigOverfilled { rig, kind, slots: 0, magazines: 1 }
                    if *rig == id("rig_chest") && kind.as_str() == "pistol"
            ),
            "{error:?}"
        );
    }

    #[test]
    fn interleaved_kinds_each_take_the_first_free_slot_of_their_kind() {
        let def = start(json!([
            {"magazine": "mag_pistol", "round": "round_9mm", "rounds": 5},
            {"magazine": "mag_rifle", "round": "round_ball", "rounds": 7},
            {"magazine": "mag_pistol", "round": "round_9mm", "rounds": 6}
        ]));

        let kit = resolve_kinded(&def).expect("each kind fits its slots");

        let rounds: Vec<Option<u32>> = kit
            .loadout
            .rig()
            .slots()
            .iter()
            .map(|slot| slot.as_ref().map(Magazine::rounds))
            .collect();
        assert_eq!(rounds, [Some(5), Some(6), Some(7)]);
    }

    #[test]
    fn a_kit_stowing_each_kind_within_its_slots_is_accepted_in_slot_order() {
        let def = start(json!([
            {"magazine": "mag_rifle", "round": "round_ball"},
            {"magazine": "mag_pistol", "round": "round_9mm"},
            {"magazine": "mag_pistol", "round": "round_9mm", "rounds": 5}
        ]));

        let kit = resolve_kinded(&def).expect("each kind fits its slots");

        let held: Vec<Option<&str>> = kit
            .loadout
            .rig()
            .slots()
            .iter()
            .map(|slot| slot.as_ref().map(|m| m.item().as_str()))
            .collect();
        assert_eq!(
            held,
            [Some("mag_pistol"), Some("mag_pistol"), Some("mag_rifle")],
            "pistol slots sort before the rifle slot"
        );
        assert_eq!(kit.loadout.rig().free_slots(), 0);
    }

    /// The loot fixtures with the ball round given boxes of 20.
    fn boxed_items() -> HashMap<ItemId, ItemDef> {
        let mut items = loot_items();
        let ball = json!({
            "name": "Ball round", "class": "consumable", "size": [1, 1], "weight": 1.0,
            "round": {
                "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30,
                "box_size": 20
            }
        });
        items.insert(
            id("round_ball"),
            serde_json::from_value(ball).expect("the fixture round loads"),
        );
        items
    }

    fn carrying_rounds(count: u32) -> KitDef {
        with_loot(
            json!("backpack_small"),
            json!([{"item": "round_ball", "count": count}]),
        )
    }

    #[test]
    fn a_carried_round_entry_resolves_to_one_box_holding_that_many_rounds() {
        let items = boxed_items();
        let def = carrying_rounds(15);

        let kit = def
            .resolve(|item| items.get(item))
            .expect("a box of 15 fits 20");

        let [Item::AmmoBox(held)] = kit.loadout.inventory() else {
            panic!("expected one box, got {:?}", kit.loadout.inventory());
        };
        assert_eq!(held.round(), &id("round_ball"));
        assert_eq!(held.count(), 15);
        let (remains, _) = def
            .resolve_remains(|item| items.get(item))
            .expect("an enemy kit with a box of 15 resolves");
        let [Item::Weapon(_), Item::AmmoBox(enemy_box)] = remains.carried.as_slice() else {
            panic!("expected the rifle then one box, got {:?}", remains.carried);
        };
        assert_eq!(enemy_box.round(), &id("round_ball"));
        assert_eq!(enemy_box.count(), 15);
    }

    #[test]
    fn a_carried_round_count_of_zero_is_refused_and_never_makes_an_empty_box() {
        let items = boxed_items();
        let def = carrying_rounds(0);

        let resolved = def.resolve(|item| items.get(item));
        let remains = def.resolve_remains(|item| items.get(item));

        assert!(resolved.is_err(), "{resolved:?}");
        assert!(remains.is_err(), "{remains:?}");
    }

    #[test]
    fn a_carried_round_count_above_box_size_is_refused() {
        let items = boxed_items();

        let full = carrying_rounds(20).resolve(|item| items.get(item));
        let over = carrying_rounds(21).resolve(|item| items.get(item));
        let over_remains = carrying_rounds(21).resolve_remains(|item| items.get(item));

        assert!(full.is_ok(), "{full:?}");
        for error in [
            over.expect_err("21 rounds do not fit a box of 20"),
            over_remains.expect_err("21 rounds do not fit a box of 20"),
        ] {
            assert!(matches!(error, KitError::OverBox { .. }), "{error:?}");
            assert!(error.to_string().contains("round_ball"), "{error}");
        }
    }

    /// [`slow_barrel_items`] plus `smg_half`, a long gun whose 0.5 barrel halves a launch, and a
    /// 9mm `round_box_9mm` at `box_velocity` m/s in boxes of 20.
    fn three_gun_items(box_velocity: f32) -> HashMap<ItemId, ItemDef> {
        let mut items = slow_barrel_items();
        items.insert(
            id("smg_half"),
            serde_json::from_value(json!({
                "name": "smg_half", "class": "weapon", "size": [1, 2], "condition": 100,
                "weight": 1.0,
                "weapon": {
                    "well": "smg", "fire": "semi_auto", "cooldown_ticks": 4,
                    "remove_ticks": 24, "seat_ticks": 36, "charge_ticks": 15, "slot": "long_gun",
                    "check_ticks": 54, "check_look_at": 0.6,
                    "draw_ticks": 0,
                    "muzzle": { "side": 0.10, "down": 0.2, "forward": 0.5 },
                    "muzzle_velocity_factor": 0.5
                }
            }))
            .expect("the fixture weapon loads"),
        );
        items.insert(
            id("round_box_9mm"),
            serde_json::from_value(json!({
                "name": "Box 9mm round",
                "class": "consumable", "size": [1, 1], "weight": 1.0,
                "round": {
                    "caliber": "9mm", "muzzle_velocity": box_velocity, "drag": 1.0, "damage": 20,
                    "box_size": 20
                }
            }))
            .expect("the fixture round loads"),
        );
        items
    }

    /// Three 9mm weapons worn: a fast primary, `secondary` and a fast sidearm, carrying `count`
    /// rounds of `round_box_9mm`.
    fn three_gun_kit(secondary: &str, count: u32) -> KitDef {
        kit_def(json!({
            "rig": "rig_chest",
            "weapons": {
                "primary": {"weapon": "smg", "magazine": "mag_smg", "round": "round_9mm"},
                "secondary": {"weapon": secondary, "magazine": "mag_smg", "round": "round_9mm"},
                "sidearm": {"weapon": "pistol", "magazine": "mag_pistol", "round": "round_9mm"}
            },
            "magazines": [],
            "carried": [{"item": "round_box_9mm", "count": count}]
        }))
    }

    #[test]
    fn a_boxed_round_names_the_secondary_whose_barrel_is_slow_among_three_worn_weapons() {
        let items = three_gun_items(150.0);
        let def = three_gun_kit("smg_half", 5);
        let expected = KitError::TooSlowFromWeapon {
            weapon: id("smg_half"),
            round: id("round_box_9mm"),
        };

        let player = def.resolve(|item| items.get(item));
        let enemy = def.resolve_remains(|item| items.get(item));

        assert_eq!(
            player.expect_err("the secondary's 0.5 barrel slows 150 to 75"),
            expected
        );
        assert_eq!(
            enemy.expect_err("the enemy path names the same weapon"),
            expected
        );
    }

    #[test]
    fn a_boxed_round_all_three_worn_weapons_launch_fast_enough_loads_and_is_listed() {
        let items = three_gun_items(300.0);
        let def = three_gun_kit("smg_half", 5);

        let player = def.resolve(|item| items.get(item));
        let enemy = def.resolve_remains(|item| items.get(item));

        let kit = player.expect("300 leaves the 0.5 barrel at 150, above the minimum");
        assert!(kit.rounds.contains_key(&id("round_box_9mm")));
        let (_, rounds) = enemy.expect("the enemy path loads too");
        assert!(rounds.contains_key(&id("round_box_9mm")));
    }

    #[test]
    fn an_overfull_box_of_a_round_a_worn_weapon_launches_too_slowly_reports_the_launch_first() {
        let items = three_gun_items(150.0);
        let def = three_gun_kit("smg_half", 21);

        let error = def
            .resolve(|item| items.get(item))
            .expect_err("both the launch and the box size are wrong");

        assert!(
            matches!(error, KitError::TooSlowFromWeapon { .. }),
            "{error:?}"
        );
    }

    fn wear_items() -> HashMap<ItemId, ItemDef> {
        let mut items = loot_items();
        for (name, def) in [
            (
                "medkit",
                json!({"class": "tool", "size": [1, 2], "weight": 0.5, "uses": 3}),
            ),
            (
                "rig_plate",
                json!({
                    "class": "gear", "size": [3, 2], "weight": 1.0, "condition": 100,
                    "rig": {"magazine_slots": {"rifle": 2}}
                }),
            ),
            (
                "pack_rugged",
                json!({
                    "class": "gear", "size": [3, 3], "weight": 1.5, "condition": 100,
                    "backpack": {}
                }),
            ),
            (
                "rag",
                json!({"class": "tool", "size": [1, 1], "weight": 0.1}),
            ),
        ] {
            let mut def = def;
            def["name"] = json!(name);
            let def = serde_json::from_value(def)
                .unwrap_or_else(|e| panic!("fixture item {name} should load: {e}"));
            items.insert(ItemId::new(name), def);
        }
        items
    }

    fn wear_kit(rig: &str, backpack: Value, carried: Value) -> KitDef {
        kit_def(json!({
            "rig": rig,
            "weapons": {"primary": {"weapon": "rifle", "magazine": "mag_rifle", "round": "round_ball"}},
            "magazines": [],
            "backpack": backpack,
            "carried": carried
        }))
    }

    fn wear_resolve(def: &KitDef) -> Result<Kit, KitError> {
        let items = wear_items();
        def.resolve(|item| items.get(item))
    }

    fn wear_remains(def: &KitDef) -> Result<(Remains, BTreeMap<ItemId, RoundStats>), KitError> {
        let items = wear_items();
        def.resolve_remains(|item| items.get(item))
    }

    fn uses_of(count: u32) -> Option<crate::item::Wear> {
        Some(crate::item::Wear::Uses(
            std::num::NonZeroU32::new(count).expect("a test uses count is not zero"),
        ))
    }

    fn condition_of(value: u8) -> Option<crate::item::Wear> {
        Some(crate::item::Wear::Condition(value))
    }

    #[test]
    fn a_listed_value_sets_the_unit_and_none_means_full() {
        let def = wear_kit(
            "rig_plate",
            json!("pack_rugged"),
            json!([
                {"item": "medkit", "uses": 1},
                {"item": "rig_plate", "condition": 40},
                {"item": "medkit"},
                {"item": "crowbar"},
                {"item": "pack_rugged", "condition": 70},
                {"item": "bandage"},
                {"item": "rag"}
            ]),
        );
        let expected = [
            uses_of(1),
            condition_of(40),
            uses_of(3),
            condition_of(100),
            condition_of(70),
            uses_of(1),
            None,
        ];

        let kit = wear_resolve(&def).expect("the kit resolves");
        let (remains, _) = wear_remains(&def).expect("the enemy kit resolves");

        let inventory = kit.loadout.inventory();
        assert_eq!(
            inventory.iter().map(Item::wear).collect::<Vec<_>>(),
            expected
        );
        assert!(matches!(inventory[1], Item::Rig(_)), "{:?}", inventory[1]);
        assert!(matches!(inventory[0], Item::Other(_)), "{:?}", inventory[0]);
        assert_eq!(kit.loadout.rig().piece().wear, condition_of(100));
        assert_eq!(kit.loadout.rifle().wear(), condition_of(100));
        assert_eq!(
            kit.loadout.backpack_piece().map(|piece| piece.wear),
            Some(condition_of(100))
        );
        let [Item::Weapon(rifle), loot @ ..] = remains.carried.as_slice() else {
            panic!("the rifle comes first, got {:?}", remains.carried);
        };
        assert_eq!(rifle.wear(), condition_of(100));
        assert_eq!(loot.iter().map(Item::wear).collect::<Vec<_>>(), expected);
        assert_eq!(
            remains.rig.as_ref().map(|rig| rig.piece().wear),
            Some(condition_of(100))
        );
        assert_eq!(
            remains.backpack.as_ref().map(|piece| piece.wear),
            Some(condition_of(100))
        );
    }

    #[test]
    fn a_value_the_item_cannot_have_is_refused() {
        let cases = [
            (
                "a bandage with a condition",
                json!({"item": "bandage", "condition": 50}),
            ),
            ("a crowbar with uses", json!({"item": "crowbar", "uses": 2})),
            (
                "a medkit with both",
                json!({"item": "medkit", "uses": 1, "condition": 50}),
            ),
            (
                "a crowbar with both",
                json!({"item": "crowbar", "uses": 1, "condition": 50}),
            ),
            ("a rag with uses", json!({"item": "rag", "uses": 1})),
            (
                "a rag with a condition",
                json!({"item": "rag", "condition": 0}),
            ),
            (
                "a rig with no lifecycle given a condition",
                json!({"item": "rig_chest", "condition": 10}),
            ),
            (
                "a magazine with a condition",
                json!({"item": "mag_rifle", "round": "round_ball", "condition": 50}),
            ),
            (
                "an ammo box with uses",
                json!({"item": "round_ball", "count": 5, "uses": 1}),
            ),
        ];
        for (label, entry) in cases {
            let offender = entry["item"].as_str().expect("an item id").to_owned();
            let def = wear_kit("rig_plate", json!(null), json!([entry]));

            let resolved = wear_resolve(&def).expect_err(label);
            let remains = wear_remains(&def).expect_err(label);

            for error in [resolved, remains] {
                assert!(
                    matches!(&error, KitError::WearOnWrongItem { id: named } if *named == id(&offender)),
                    "{label}: {error:?}"
                );
                assert!(error.to_string().contains(&offender), "{label}: {error}");
            }
        }
    }

    #[test]
    fn a_value_above_full_is_refused() {
        let cases = [
            (
                "a medkit with a use more than new",
                json!({"item": "medkit", "uses": 4}),
            ),
            (
                "a crowbar one above full",
                json!({"item": "crowbar", "condition": 101}),
            ),
            (
                "a crowbar at the largest condition",
                json!({"item": "crowbar", "condition": 255}),
            ),
            (
                "a rig one above full",
                json!({"item": "rig_plate", "condition": 101}),
            ),
        ];
        for (label, entry) in cases {
            let offender = entry["item"].as_str().expect("an item id").to_owned();
            let def = wear_kit("rig_plate", json!(null), json!([entry]));

            let resolved = wear_resolve(&def).expect_err(label);
            let remains = wear_remains(&def).expect_err(label);

            for error in [resolved, remains] {
                assert!(
                    matches!(&error, KitError::OverFull { id: named } if *named == id(&offender)),
                    "{label}: {error:?}"
                );
                assert!(error.to_string().contains(&offender), "{label}: {error}");
            }
        }
    }

    #[test]
    fn a_full_value_is_allowed() {
        let at_full = wear_kit(
            "rig_plate",
            json!(null),
            json!([
                {"item": "medkit", "uses": 3},
                {"item": "crowbar", "condition": 100}
            ]),
        );

        let kit = wear_resolve(&at_full).expect("a full value is allowed");

        assert_eq!(
            kit.loadout
                .inventory()
                .iter()
                .map(Item::wear)
                .collect::<Vec<_>>(),
            [uses_of(3), condition_of(100)]
        );
    }

    #[test]
    fn a_worn_out_condition_is_allowed() {
        let worn_out = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "crowbar", "condition": 0}]),
        );

        let kit = wear_resolve(&worn_out).expect("a worn-out condition is allowed");

        assert_eq!(kit.loadout.inventory()[0].wear(), condition_of(0));
    }

    #[test]
    fn zero_uses_is_refused_as_entry_fields_like_an_empty_box() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "medkit", "uses": 0}]),
        );

        let resolved = wear_resolve(&def).expect_err("no uses left is not a unit");
        let remains = wear_remains(&def).expect_err("no uses left is not a unit");

        for error in [resolved, remains] {
            assert_eq!(error, KitError::EntryFields { id: id("medkit") });
        }
    }

    #[test]
    fn a_wear_error_comes_after_the_entrys_existing_checks() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "bandage", "count": 2, "condition": 5}]),
        );

        let error = wear_resolve(&def).expect_err("the count does not fit a bandage");

        assert_eq!(error, KitError::EntryFields { id: id("bandage") });
    }

    #[test]
    fn a_wear_error_on_a_magazine_comes_after_its_field_check() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "mag_rifle", "condition": 5}]),
        );

        let error = wear_resolve(&def).expect_err("a magazine entry takes no condition");

        assert_eq!(
            error,
            KitError::EntryFields {
                id: id("mag_rifle")
            }
        );
    }

    #[test]
    fn a_wear_error_on_a_magazine_comes_after_its_capacity_check() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "mag_rifle", "round": "round_ball", "rounds": 99, "condition": 5}]),
        );

        let error = wear_resolve(&def).expect_err("99 rounds do not fit 30");

        assert_eq!(
            error,
            KitError::OverCapacity {
                magazine: id("mag_rifle"),
                rounds: 99,
                capacity: 30,
            }
        );
    }

    #[test]
    fn a_wear_error_on_an_ammo_box_comes_after_its_box_size_check() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "round_ball", "count": 99, "uses": 1}]),
        );

        let error = wear_resolve(&def).expect_err("99 rounds overfill the box");

        assert_eq!(
            error,
            KitError::OverBox {
                id: id("round_ball"),
                count: 99,
                box_size: 20,
            }
        );
    }

    #[test]
    fn a_wear_error_is_reported_at_its_entrys_turn_before_a_later_entrys_error() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([
                {"item": "bandage", "condition": 5},
                {"item": "nope"}
            ]),
        );

        let resolved = wear_resolve(&def).expect_err("the bandage has no condition");
        let remains = wear_remains(&def).expect_err("the bandage has no condition");

        for error in [resolved, remains] {
            assert_eq!(error, KitError::WearOnWrongItem { id: id("bandage") });
        }
    }

    #[test]
    fn a_carried_rig_can_be_worn() {
        use crate::loadout::Worn;

        let items = wear_items();
        let def = wear_kit(
            "rig_plate",
            json!("pack_rugged"),
            json!([
                {"item": "rig_plate", "condition": 40},
                {"item": "pack_rugged", "condition": 70}
            ]),
        );
        let mut loadout = wear_resolve(&def).expect("the kit resolves").loadout;

        let rig = loadout.wear(|item| items.get(item), 0);
        let pack = loadout.wear(|item| items.get(item), 1);

        assert_eq!(rig, Ok(Worn::Rig));
        assert_eq!(loadout.rig().piece().wear, condition_of(40));
        assert_eq!(loadout.rig().item(), &id("rig_plate"));
        assert_eq!(loadout.inventory()[0].wear(), condition_of(100));
        assert!(matches!(loadout.inventory()[0], Item::Rig(_)));
        assert_eq!(pack, Ok(Worn::Backpack));
        assert_eq!(
            loadout.backpack_piece().map(|piece| piece.wear),
            Some(condition_of(70))
        );
        assert_eq!(loadout.inventory()[1].wear(), condition_of(100));
    }

    #[test]
    fn a_value_of_the_other_kind_or_both_kinds_is_refused_naming_the_item() {
        let cases = [
            (
                "a bandage with both",
                json!({"item": "bandage", "uses": 1, "condition": 50}),
            ),
            (
                "a crowbar with both",
                json!({"item": "crowbar", "uses": 1, "condition": 50}),
            ),
            (
                "a crowbar with uses 1",
                json!({"item": "crowbar", "uses": 1}),
            ),
            (
                "a bandage with condition 10",
                json!({"item": "bandage", "condition": 10}),
            ),
            (
                "a rag with condition 10",
                json!({"item": "rag", "condition": 10}),
            ),
            ("a rag with uses 1", json!({"item": "rag", "uses": 1})),
        ];
        for (label, entry) in cases {
            let offender = entry["item"].as_str().expect("an item id").to_owned();
            let def = wear_kit("rig_plate", json!(null), json!([entry]));

            let error = wear_resolve(&def).expect_err(label);

            assert_eq!(
                error,
                KitError::WearOnWrongItem { id: id(&offender) },
                "{label}"
            );
        }
    }

    #[test]
    fn the_largest_uses_value_is_over_full_and_does_not_overflow() {
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "bandage", "uses": u32::MAX}]),
        );

        let resolved = wear_resolve(&def).expect_err("more uses than a new bandage");
        let remains = wear_remains(&def).expect_err("more uses than a new bandage");

        assert_eq!(resolved, KitError::OverFull { id: id("bandage") });
        assert_eq!(remains, KitError::OverFull { id: id("bandage") });
    }

    #[test]
    fn a_definitions_own_condition_is_its_full_value() {
        let mut items = wear_items();
        let gloves: ItemDef = serde_json::from_value(json!({
            "name": "gloves", "class": "tool", "size": [1, 1], "weight": 0.1, "condition": 60
        }))
        .expect("the fixture item loads");
        items.insert(id("gloves"), gloves);
        let resolve_listing = |entry: Value| {
            let def = wear_kit("rig_plate", json!(null), json!([entry]));
            def.resolve(|item| items.get(item))
                .map(|kit| kit.loadout.inventory()[0].wear())
        };

        let at_full = resolve_listing(json!({"item": "gloves", "condition": 60}));
        let above = resolve_listing(json!({"item": "gloves", "condition": 61}));
        let omitted = resolve_listing(json!({"item": "gloves"}));

        assert_eq!(at_full, Ok(condition_of(60)));
        assert_eq!(above, Err(KitError::OverFull { id: id("gloves") }));
        assert_eq!(omitted, Ok(condition_of(60)));
    }

    #[test]
    fn a_worn_out_carried_rig_is_a_rig_that_wears_out() {
        use crate::loadout::Worn;

        let items = wear_items();
        let def = wear_kit(
            "rig_plate",
            json!(null),
            json!([{"item": "rig_plate", "condition": 0}]),
        );
        let mut loadout = wear_resolve(&def).expect("the kit resolves").loadout;

        let before = loadout.inventory()[0].clone();
        let worn = loadout.wear(|item| items.get(item), 0);

        assert!(matches!(before, Item::Rig(_)), "{before:?}");
        assert_eq!(before.wear(), condition_of(0));
        assert_eq!(worn, Ok(Worn::Rig));
        assert_eq!(loadout.rig().piece().wear, condition_of(0));
    }
}
