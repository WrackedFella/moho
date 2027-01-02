//! What a pick or drop on the screen means: the command the sim applies, or the status line
//! saying why it cannot be sent.

use moho_ui_shell::ListId;
use searchlight_rules::prelude::*;

use super::names::Names;
use super::rows::entries;
use super::{
    BODY, INVENTORY, MAGAZINE_SLOTS, NO_FREE_SLOT, NOT_A_MAGAZINE_FOR_THIS_WEAPON, PICK_A_MAGAZINE,
    PICK_A_WEAPON, WEAPONS,
};
use crate::input::InventoryCommand;

/// An action a row of the inventory offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemAction {
    /// Wears the rig or backpack the row shows.
    Wear,
    /// Loads the magazine the row shows from an ammo box, picked as a second row.
    Load,
    /// Moves the magazine the row shows to a free slot of its kind.
    PutInSlot,
    /// Wears the weapon the row shows in the first free slot of its kind.
    Equip,
    /// Moves the item the row of a body shows to the inventory.
    Take,
}

/// The load command for the `Load` picked on row `magazine` of its list and then on row `boxed`
/// of its list, or the status line saying why it cannot be sent: the second row is not an ammo
/// box of the inventory, or its round is of another caliber than the magazine's.
///
/// # Errors
///
/// The status text: "Pick a magazine", "Pick an ammo box", "Wrong caliber" or "Magazine full".
///
/// # Panics
/// If `lookup` has no definition of an item on a picked list; `weapon` is the item of the rifle.
pub fn load_command<'a>(
    loadout: &Loadout,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    magazine: (ListId, usize),
    boxed: (ListId, usize),
) -> Result<InventoryCommand, &'static str> {
    let Some(target) = source_of(magazine.0, magazine.1, loadout, None, weapon, &lookup)
        .filter(|source| loadout.magazine(*source).is_some())
    else {
        return Err(PICK_A_MAGAZINE);
    };
    let Some(Source::Inventory(from)) = source_of(boxed.0, boxed.1, loadout, None, weapon, &lookup)
    else {
        return Err("Pick an ammo box");
    };
    loadout
        .check_load(target, from, lookup)
        .map_err(|refused| match refused {
            LoadRefused::NoSuchItem | LoadRefused::NotABox => "Pick an ammo box",
            LoadRefused::NotAMagazine => PICK_A_MAGAZINE,
            LoadRefused::WrongCaliber => "Wrong caliber",
            LoadRefused::Full => "Magazine full",
            _ => "Cannot load",
        })?;
    Ok(InventoryCommand::Load {
        magazine: target,
        from,
    })
}

/// The command for dropping row `from` of its list onto list `to`: a [`InventoryCommand::Move`]
/// onto a list that takes items, a hand reload onto [`WEAPONS`].
///
/// # Errors
///
/// `Some` status line when a drop on the Weapons cannot be sent (see [`hand_reload_command`]);
/// `None` when nothing is dropped: the row holds nothing that moves, or nothing drops on `to`.
pub fn drop_command<'a>(
    loadout: &Loadout,
    body: Option<&Remains>,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    from: (ListId, usize),
    to: ListId,
) -> Result<InventoryCommand, Option<&'static str>> {
    if to == WEAPONS {
        return hand_reload_command(loadout, weapon, lookup, from).map_err(Some);
    }
    let source = source_of(from.0, from.1, loadout, body, weapon, &lookup).ok_or(None)?;
    let place = place_of(to).ok_or(None)?;
    Ok(InventoryCommand::Move {
        from: source,
        to: place,
    })
}

/// The hand-reload command for a magazine dropped on the Weapons list from row `from` of its
/// list, or the status line saying why it cannot be sent.
///
/// # Errors
///
/// [`NOT_A_MAGAZINE_FOR_THIS_WEAPON`] unless the row is a magazine of the inventory that fits
/// the held weapon's well.
pub fn hand_reload_command<'a>(
    loadout: &Loadout,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    from: (ListId, usize),
) -> Result<InventoryCommand, &'static str> {
    match source_of(from.0, from.1, loadout, None, weapon, &lookup) {
        Some(source @ Source::Inventory(index)) if loadout.check_hand_reload(index).is_ok() => {
            Ok(InventoryCommand::HandReload { from: source })
        }
        _ => Err(NOT_A_MAGAZINE_FOR_THIS_WEAPON),
    }
}

/// The move command for Put in a slot picked on row `from` of its list (the inventory or the
/// body, `body` being the one open), or the status line saying why it cannot be sent.
///
/// # Errors
///
/// [`NO_FREE_SLOT`] when no rig slot of the magazine's kind is free.
pub fn put_in_slot_command<'a>(
    loadout: &Loadout,
    body: Option<&Remains>,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    from: (ListId, usize),
) -> Result<InventoryCommand, &'static str> {
    let Some(source) = source_of(from.0, from.1, loadout, body, weapon, &lookup)
        .filter(|_| matches!(from.0, INVENTORY | BODY))
    else {
        return Err(PICK_A_MAGAZINE);
    };
    // The loadout's own move rule decides, so the screen never restates it.
    match loadout.check_move(body, source, Place::MagazineSlots) {
        Ok(()) => Ok(InventoryCommand::Move {
            from: source,
            to: Place::MagazineSlots,
        }),
        Err(MoveRefused::NoFreeSlot) => Err(NO_FREE_SLOT),
        Err(_) => Err(PICK_A_MAGAZINE),
    }
}

/// The equip command for Equip picked on row `from` of its list (the inventory or the body,
/// `body` being the one open), or the status line saying why it cannot be sent. `lookup` gives
/// the weapon's definition, which says which slot kind it fits.
///
/// # Errors
///
/// [`PICK_A_WEAPON`] for a row that is not a weapon; [`NO_FREE_SLOT`] when no slot of the
/// weapon's kind is free.
pub fn equip_command<'a>(
    loadout: &Loadout,
    body: Option<&Remains>,
    weapon: &ItemId,
    from: (ListId, usize),
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
) -> Result<InventoryCommand, &'static str> {
    let Some(source) = source_of(from.0, from.1, loadout, body, weapon, &lookup)
        .filter(|_| matches!(from.0, INVENTORY | BODY))
    else {
        return Err(PICK_A_WEAPON);
    };
    // The loadout's own equip rule decides, so the screen never restates it.
    match loadout.check_equip(body, source, lookup) {
        Ok(_) => Ok(InventoryCommand::Equip { from: source }),
        Err(EquipRefused::NoFreeSlot) => Err(NO_FREE_SLOT),
        Err(_) => Err(PICK_A_WEAPON),
    }
}

/// The move that sends row `from` of its list to the other container: an inventory item to
/// the open body, anything else to the inventory. `None` when nothing there can move.
pub fn quick_move_command<'a>(
    loadout: &Loadout,
    body: Option<&Remains>,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    from: (ListId, usize),
) -> Option<InventoryCommand> {
    let source = source_of(from.0, from.1, loadout, body, weapon, &lookup)?;
    let to = if matches!(source, Source::Inventory(_)) {
        Place::Body
    } else {
        Place::Inventory
    };
    // An empty rig slot has a source but no item, so the loadout's own rule decides.
    loadout.check_move(body, source, to).ok()?;
    Some(InventoryCommand::Move { from: source, to })
}

/// What row `row` of list `list` is a move of, given what the lists were built from, or `None`
/// for worn equipment, a row past the end, an unknown list, or the body list without a body.
///
/// # Panics
/// If `lookup` has no definition of an item on the list; `weapon` is the item of the rifle.
pub fn source_of<'a>(
    list: ListId,
    row: usize,
    loadout: &Loadout,
    body: Option<&Remains>,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
) -> Option<Source> {
    entries(list, loadout, body, &Names::new(weapon, &lookup))
        .into_iter()
        .nth(row)
        .and_then(|entry| entry.source)
}

/// Where dropping an item on list `list` puts it, or `None` for a list nothing drops on.
pub fn place_of(list: ListId) -> Option<Place> {
    match list {
        INVENTORY => Some(Place::Inventory),
        MAGAZINE_SLOTS => Some(Place::MagazineSlots),
        BODY => Some(Place::Body),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::*;
    use super::*;
    use crate::inventory::EQUIPMENT;
    use crate::test_support::{mag, rifle_from, rig_spec, test_items};

    #[test]
    fn a_row_past_the_end_of_a_list_has_no_source() {
        let loadout = sparse_player();
        let remains = full_body();
        let defs = test_items();
        let source =
            |list, row, body| source_of(list, row, &loadout, body, &weapon(), |id| defs.get(id));

        let past = [
            source(MAGAZINE_SLOTS, 4, Some(&remains)),
            source(INVENTORY, 2, Some(&remains)),
            source(BODY, 6, Some(&remains)),
            source(BODY, 0, None),
            source(ListId(9), 0, Some(&remains)),
        ];

        assert_eq!(past, [None; 5]);
    }

    #[test]
    fn a_body_with_no_rig_or_backpack_maps_its_rows_to_carried_items() {
        let loadout = sparse_player();
        let remains = two_magazines();
        let defs = test_items();
        let source = |row| {
            source_of(BODY, row, &loadout, Some(&remains), &weapon(), |id| {
                defs.get(id)
            })
        };

        let mapped = [source(0), source(1)];

        assert_eq!(
            mapped,
            [Some(Source::BodyCarried(0)), Some(Source::BodyCarried(1))]
        );
    }

    #[test]
    fn each_list_names_the_place_a_drop_on_it_means() {
        assert_eq!(place_of(INVENTORY), Some(Place::Inventory));
        assert_eq!(place_of(MAGAZINE_SLOTS), Some(Place::MagazineSlots));
        assert_eq!(place_of(BODY), Some(Place::Body));
        assert_eq!(place_of(EQUIPMENT), None);
        assert_eq!(place_of(ListId(9)), None);
    }

    fn round_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
        use crate::test_support::{named, round_def};

        let mut defs = test_items();
        defs.extend(
            [
                ("test_round", round_def("test", 30)),
                ("test_round_other", round_def("other", 30)),
            ]
            .into_iter()
            .map(|(id, def)| {
                let def = ItemDef {
                    class: searchlight_rules::ItemClass::Tool,
                    ..def
                };
                (ItemId::new(id), named(id, def))
            }),
        );
        defs
    }

    /// A rig of three slots with `slotted` in slot 1, and the inventory
    /// [bandage, 17-round magazine, `boxed`].
    fn player_loading_from(slotted: Magazine, boxed: Item) -> Loadout {
        let rig = Rig::from_slots(
            ItemId::new("test_rig"),
            &rig_spec(3),
            vec![None, Some(slotted), None],
        )
        .expect("three slots for a three-slot spec");
        Loadout::new(rifle_from(mag(30, 30)), rig).with_inventory(vec![
            bandage(),
            Item::Magazine(mag(30, 17)),
            boxed,
        ])
    }

    #[test]
    fn loading_a_rig_slot_magazine_from_an_inventory_box_names_the_slot_and_the_index() {
        let defs = round_defs();
        let loadout =
            player_loading_from(mag(30, 17), crate::test_support::ammo_box("test_round", 10));

        let command = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 1),
            (INVENTORY, 2),
        );

        assert_eq!(
            command,
            Ok(InventoryCommand::Load {
                magazine: Source::MagazineSlot(1),
                from: 2
            })
        );
    }

    #[test]
    fn loading_from_a_box_of_another_caliber_says_wrong_caliber() {
        let defs = round_defs();
        let loadout = player_loading_from(
            mag(30, 17),
            crate::test_support::ammo_box("test_round_other", 10),
        );

        let command = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 1),
            (INVENTORY, 2),
        );

        assert_eq!(command, Err("Wrong caliber"));
    }

    #[test]
    fn picking_a_row_that_is_not_an_ammo_box_says_pick_an_ammo_box() {
        let defs = round_defs();
        let loadout =
            player_loading_from(mag(30, 17), crate::test_support::ammo_box("test_round", 10));

        let bandage_row = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 1),
            (INVENTORY, 0),
        );
        let magazine_row = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 1),
            (INVENTORY, 1),
        );
        let slot_row = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 1),
            (MAGAZINE_SLOTS, 1),
        );

        assert_eq!(bandage_row, Err("Pick an ammo box"));
        assert_eq!(magazine_row, Err("Pick an ammo box"));
        assert_eq!(slot_row, Err("Pick an ammo box"));
    }

    #[test]
    fn loading_a_free_slot_row_says_pick_a_magazine() {
        let defs = round_defs();
        let loadout =
            player_loading_from(mag(30, 17), crate::test_support::ammo_box("test_round", 10));

        let command = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 0),
            (INVENTORY, 2),
        );

        assert_eq!(command, Err("Pick a magazine"));
    }

    #[test]
    fn loading_a_full_magazine_says_magazine_full_and_sends_nothing() {
        let defs = round_defs();
        let loadout =
            player_loading_from(mag(30, 30), crate::test_support::ammo_box("test_round", 10));

        let command = load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (MAGAZINE_SLOTS, 1),
            (INVENTORY, 2),
        );

        assert_eq!(command, Err("Magazine full"));
    }

    /// The row of `list` that shows `source`, where the grid arranged it.
    fn row_of(
        defs: &Defs,
        loadout: &Loadout,
        body: Option<&Remains>,
        list: ListId,
        source: Source,
    ) -> usize {
        let lookup = |id: &ItemId| defs.get(id);
        entries(list, loadout, body, &Names::new(&weapon(), &lookup))
            .iter()
            .position(|entry| entry.source == Some(source))
            .unwrap_or_else(|| panic!("{source:?} is not on list {list:?}"))
    }

    #[test]
    fn equip_queues_the_weapon_of_a_pack_or_body_row() {
        let loadout = rifle_and_pistol()
            .with_inventory(vec![bandage(), Item::Weapon(gun("test_smg", "smg", 30))]);
        let remains = Remains {
            carried: vec![bandage(), Item::Weapon(gun("test_smg", "smg", 30))],
            ..Remains::default()
        };

        let defs = weapon_defs();
        let pack_row = row_of(&defs, &loadout, None, INVENTORY, Source::Inventory(1));
        let body_row = row_of(
            &defs,
            &loadout,
            Some(&remains),
            BODY,
            Source::BodyCarried(1),
        );

        let from_the_pack = equip_command(&loadout, None, &weapon(), (INVENTORY, pack_row), |id| {
            defs.get(id)
        });
        let from_the_body = equip_command(
            &loadout,
            Some(&remains),
            &weapon(),
            (BODY, body_row),
            |id| defs.get(id),
        );

        assert_eq!(
            from_the_pack,
            Ok(InventoryCommand::Equip {
                from: Source::Inventory(1)
            })
        );
        assert_eq!(
            from_the_body,
            Ok(InventoryCommand::Equip {
                from: Source::BodyCarried(1)
            })
        );
    }

    #[test]
    fn equip_on_anything_but_a_weapon_row_says_pick_a_weapon() {
        let loadout = rifle_and_pistol()
            .with_inventory(vec![bandage(), Item::Weapon(gun("test_smg", "smg", 30))]);
        let remains = Remains {
            carried: vec![bandage()],
            ..Remains::default()
        };
        let defs = weapon_defs();
        let smg_row = row_of(&defs, &loadout, None, INVENTORY, Source::Inventory(1));
        let bandage_row = row_of(&defs, &loadout, None, INVENTORY, Source::Inventory(0));
        let refused = [
            (None, (INVENTORY, bandage_row), "a bandage"),
            (None, (INVENTORY, 9), "a row past the end"),
            (None, (EQUIPMENT, 0), "worn equipment"),
            (None, (WEAPONS, 0), "an already worn weapon"),
            (None, (BODY, 0), "a body row with no body open"),
            (Some(&remains), (BODY, 0), "a body's bandage"),
        ];

        let accepted = equip_command(&loadout, None, &weapon(), (INVENTORY, smg_row), |id| {
            defs.get(id)
        });

        assert!(
            accepted.is_ok(),
            "the pack's SMG is the control: {accepted:?}"
        );
        for (body, from, what) in refused {
            let command = equip_command(&loadout, body, &weapon(), from, |id| defs.get(id));

            assert_eq!(command, Err("Pick a weapon"), "{what}");
        }
    }

    #[test]
    fn equip_with_no_free_slot_of_the_weapons_kind_says_no_free_slot() {
        let full = Loadout::new(gun("test_rifle", "test", 18), rig_with(2, 0))
            .with_secondary(gun("test_smg", "smg", 30))
            .with_inventory(vec![
                Item::Weapon(gun("test_smg", "smg", 30)),
                Item::Weapon(gun("test_pistol", "pistol", 6)),
            ]);

        let defs = weapon_defs();

        let row = |index| row_of(&defs, &full, None, INVENTORY, Source::Inventory(index));

        let long_gun = equip_command(&full, None, &weapon(), (INVENTORY, row(0)), |id| {
            defs.get(id)
        });
        let sidearm = equip_command(&full, None, &weapon(), (INVENTORY, row(1)), |id| {
            defs.get(id)
        });

        assert_eq!(
            long_gun,
            Err("No free slot"),
            "primary and secondary are full; the free sidearm slot is not for a long gun"
        );
        assert_eq!(
            sidearm,
            Ok(InventoryCommand::Equip {
                from: Source::Inventory(1)
            }),
            "the pistol fits the free sidearm slot"
        );
    }

    #[test]
    fn a_magazine_dropped_on_the_weapons_list_reloads_the_held_weapon_whichever_it_is() {
        let held_smg = Loadout::holding(
            WeaponSlot::Primary,
            gun("test_smg", "smg", 30),
            rig_with(2, 0),
        )
        .with_sidearm(gun("test_pistol", "pistol", 6))
        .with_inventory(vec![
            bandage(),
            Item::Magazine(magazine_of("smg", 17)),
            Item::Magazine(magazine_of("pistol", 9)),
        ]);
        let mut held_pistol = held_smg.clone();
        assert!(held_pistol.switch_to(WeaponSlot::Sidearm));
        let defs = weapon_defs();
        let drop = |loadout: &Loadout, from| {
            drop_command(loadout, None, &weapon(), |id| defs.get(id), from, WEAPONS)
        };

        let row = |index| {
            (
                INVENTORY,
                row_of(&defs, &held_smg, None, INVENTORY, Source::Inventory(index)),
            )
        };
        let smg_with_its_magazine = drop(&held_smg, row(1));
        let smg_with_the_pistols = drop(&held_smg, row(2));
        let pistol_with_its_magazine = drop(&held_pistol, row(2));
        let pistol_with_the_smgs = drop(&held_pistol, row(1));

        assert_eq!(
            smg_with_its_magazine,
            Ok(InventoryCommand::HandReload {
                from: Source::Inventory(1)
            })
        );
        assert_eq!(
            pistol_with_its_magazine,
            Ok(InventoryCommand::HandReload {
                from: Source::Inventory(2)
            })
        );
        assert_eq!(
            smg_with_the_pistols,
            Err(Some(NOT_A_MAGAZINE_FOR_THIS_WEAPON))
        );
        assert_eq!(
            pistol_with_the_smgs,
            Err(Some(NOT_A_MAGAZINE_FOR_THIS_WEAPON))
        );
    }

    fn pack_with_magazines() -> Loadout {
        player_with_a_loaded_rifle().with_inventory(vec![
            bandage(),
            Item::Magazine(mag(30, 17)),
            Item::Magazine(crate::test_support::foreign_mag(30, 30)),
        ])
    }

    #[test]
    fn a_move_to_hands_queues_a_hand_reload() {
        let loadout = pack_with_magazines();
        let defs = test_items();

        let row = row_of(&defs, &loadout, None, INVENTORY, Source::Inventory(1));

        let command = hand_reload_command(&loadout, &weapon(), |id| defs.get(id), (INVENTORY, row));

        assert_eq!(
            command,
            Ok(InventoryCommand::HandReload {
                from: Source::Inventory(1)
            })
        );
    }

    #[test]
    fn a_move_to_hands_of_anything_but_a_fitting_inventory_magazine_shows_a_status() {
        let loadout = pack_with_magazines();
        let slotted = Loadout::new(rifle_from(mag(30, 18)), rig_with(2, 1));
        let defs = test_items();
        let row = |index| row_of(&defs, &loadout, None, INVENTORY, Source::Inventory(index));
        let refused = [
            (&loadout, (INVENTORY, row(0)), "a bandage"),
            (&loadout, (INVENTORY, row(2)), "a magazine of another well"),
            (&loadout, (INVENTORY, 9), "a row past the end"),
            (&slotted, (MAGAZINE_SLOTS, 0), "a magazine in a slot"),
            (&loadout, (EQUIPMENT, 0), "worn equipment"),
            (&loadout, (BODY, 0), "a body row"),
        ];

        for (loadout, from, what) in refused {
            let command = hand_reload_command(loadout, &weapon(), |id| defs.get(id), from);

            assert_eq!(command, Err("Not a magazine for this weapon"), "{what}");
        }
    }

    #[test]
    fn put_in_a_slot_queues_a_move_to_the_slots() {
        let loadout = player_with_a_loaded_rifle()
            .with_inventory(vec![bandage(), Item::Magazine(mag(30, 17))]);
        let remains = Remains {
            carried: vec![Item::Magazine(mag(30, 12))],
            ..Remains::default()
        };

        let defs = test_items();
        let put =
            |body, from| put_in_slot_command(&loadout, body, &weapon(), |id| defs.get(id), from);

        let pack_row = row_of(&defs, &loadout, None, INVENTORY, Source::Inventory(1));
        let from_the_pack = put(None, (INVENTORY, pack_row));
        let from_the_body = put(Some(&remains), (BODY, 0));

        assert_eq!(
            from_the_pack,
            Ok(InventoryCommand::Move {
                from: Source::Inventory(1),
                to: Place::MagazineSlots
            })
        );
        assert_eq!(
            from_the_body,
            Ok(InventoryCommand::Move {
                from: Source::BodyCarried(0),
                to: Place::MagazineSlots
            })
        );
    }

    #[test]
    fn put_in_a_slot_with_no_free_slot_of_its_kind_says_no_free_slot() {
        use searchlight_rules::{RigSpec, SlotKind};

        let pistol_only = RigSpec {
            magazine_slots: std::collections::BTreeMap::from([(SlotKind::new("pistol"), 1)]),
        };
        let rigs = [
            (rig_with(2, 2), "a full rig"),
            (
                Rig::new(ItemId::new("test_rig"), &pistol_only),
                "only a slot of another kind free",
            ),
        ];

        for (rig, what) in rigs {
            let loadout = Loadout::new(rifle_from(mag(30, 18)), rig)
                .with_inventory(vec![Item::Magazine(mag(30, 17))]);

            let defs = test_items();

            let command =
                put_in_slot_command(&loadout, None, &weapon(), |id| defs.get(id), (INVENTORY, 0));

            assert_eq!(command, Err("No free slot"), "{what}");
        }
    }

    #[test]
    fn put_in_a_slot_on_a_row_that_is_not_a_magazine_is_refused() {
        let loadout = player_with_a_loaded_rifle().with_inventory(vec![bandage()]);

        let defs = test_items();

        let command =
            put_in_slot_command(&loadout, None, &weapon(), |id| defs.get(id), (INVENTORY, 0));

        assert!(command.is_err(), "{command:?}");
    }
}
