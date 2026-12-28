//! Builders and readers the inventory tests of more than one module share.

use moho_ui_shell::{ItemLists, ListId};
use searchlight_rules::prelude::*;

use super::{ItemAction, gear_lists, loot_lists, source_of};
use crate::menu::MenuAction;
use crate::test_support::{mag, rifle_from, rig_spec, test_items};

pub(super) type Defs = std::collections::BTreeMap<ItemId, ItemDef>;

pub(super) fn bandage() -> Item {
    Item::Other(Piece::new(ItemId::new("bandage")))
}

pub(super) fn weapon() -> ItemId {
    ItemId::new("test_rifle")
}

/// The gear screen over `loadout`, every id defined and named after itself.
pub(super) fn gear(loadout: &Loadout) -> ItemLists<MenuAction> {
    let defs = test_items();
    gear_lists(loadout, &weapon(), |id| defs.get(id))
}

/// The loot screen over `container`, every id defined and named after itself.
pub(super) fn loot(loadout: &Loadout, container: &Remains) -> ItemLists<MenuAction> {
    let defs = test_items();
    loot_lists(loadout, container, None, &weapon(), |id| defs.get(id))
}

pub(super) fn rig_with(slots: u32, held: usize) -> Rig {
    let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(slots));
    for _ in 0..held {
        rig.stow(mag(30, 30)).expect("the rig has a free slot");
    }
    rig
}

/// A player with `held` magazines in a rig of `slots`, a small backpack and a bandage.
pub(super) fn player(slots: u32, held: usize) -> Loadout {
    let rig = rig_with(slots, held);
    Loadout::new(rifle_from(mag(30, 30)), rig)
        .with_backpack(ItemId::new("backpack_small"))
        .with_inventory(vec![bandage()])
}

pub(super) fn two_magazines() -> Remains {
    Remains {
        carried: vec![Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 30))],
        ..Remains::default()
    }
}

pub(super) fn titles(lists: &ItemLists<MenuAction>) -> Vec<&str> {
    lists
        .lists
        .iter()
        .map(|list| list.header.title.as_str())
        .collect()
}

pub(super) fn labels(lists: &ItemLists<MenuAction>, list: ListId) -> Vec<&str> {
    lists
        .lists
        .iter()
        .find(|candidate| candidate.id == list)
        .unwrap_or_else(|| panic!("no list {list:?} on the screen"))
        .rows
        .iter()
        .map(|row| row.label.as_str())
        .collect()
}

pub(super) fn list_ids(lists: &ItemLists<MenuAction>) -> Vec<ListId> {
    lists.lists.iter().map(|list| list.id).collect()
}

/// A player whose rig has magazines in slots 1 and 3 of 4, and two items in the inventory.
pub(super) fn sparse_player() -> Loadout {
    let rig = Rig::from_slots(
        ItemId::new("test_rig"),
        &rig_spec(4),
        vec![None, Some(mag(30, 30)), None, Some(mag(30, 30))],
    )
    .expect("four slots for a four-slot spec");
    Loadout::new(rifle_from(mag(30, 30)), rig)
        .with_backpack(ItemId::new("backpack_small"))
        .with_inventory(vec![bandage(), Item::Other(Piece::new(ItemId::new("rag")))])
}

/// A body wearing a rig with magazines in slots 0 and 2 of 3, a backpack, and two items.
pub(super) fn full_body() -> Remains {
    Remains {
        rig: Some(
            Rig::from_slots(
                ItemId::new("body_rig"),
                &rig_spec(3),
                vec![Some(mag(30, 30)), None, Some(mag(30, 30))],
            )
            .expect("three slots for a three-slot spec"),
        ),
        backpack: Some(Piece::new(ItemId::new("backpack_small"))),
        carried: vec![bandage(), Item::Other(Piece::new(ItemId::new("rag")))],
    }
}

pub(super) fn sources(
    shown: &ItemLists<MenuAction>,
    list: ListId,
    loadout: &Loadout,
    body: Option<&Remains>,
) -> Vec<Option<Source>> {
    sources_with(&test_items(), shown, list, loadout, body)
}

/// [`sources`] with the item definitions `defs`.
pub(super) fn sources_with(
    defs: &std::collections::BTreeMap<ItemId, ItemDef>,
    shown: &ItemLists<MenuAction>,
    list: ListId,
    loadout: &Loadout,
    body: Option<&Remains>,
) -> Vec<Option<Source>> {
    let rows = shown
        .lists
        .iter()
        .find(|candidate| candidate.id == list)
        .map_or(0, |list| list.rows.len());
    (0..rows)
        .map(|row| source_of(list, row, loadout, body, &weapon(), |id| defs.get(id)))
        .collect()
}

pub(super) fn gear_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
    use crate::test_support::{named, weighing};

    let rig = |slots| ItemDef {
        class: ItemClass::Gear,
        kind: ItemKind::Rig(rig_spec(slots)),
        ..weighing(1.0)
    };
    let pack = ItemDef {
        class: ItemClass::Gear,
        kind: ItemKind::Backpack(BackpackSpec {}),
        ..weighing(1.0)
    };
    let mut defs = test_items();
    defs.extend(
        [
            ("test_rig", rig(3)),
            ("rig_assault", rig(5)),
            ("backpack_small", pack.clone()),
            ("backpack_large", pack),
            ("bandage", weighing(0.05)),
            ("rag", weighing(0.1)),
            ("rig_unknown", weighing(1.0)),
            ("backpack_unknown", weighing(1.0)),
        ]
        .into_iter()
        .map(|(id, def)| (ItemId::new(id), named(id, def))),
    );
    defs
}

pub(super) fn wear_action() -> moho_ui_shell::RowAction<MenuAction> {
    moho_ui_shell::RowAction {
        label: "Equip".to_owned(),
        action: MenuAction::ItemAction(ItemAction::Wear),
        target: moho_ui_shell::ActionTarget::Itself,
    }
}

pub(super) fn actions_of(
    lists: &ItemLists<MenuAction>,
    list: ListId,
) -> Vec<Vec<moho_ui_shell::RowAction<MenuAction>>> {
    lists
        .lists
        .iter()
        .find(|candidate| candidate.id == list)
        .unwrap_or_else(|| panic!("no list {list:?} on the screen"))
        .rows
        .iter()
        .map(|row| row.actions.clone())
        .collect()
}

/// For each row of `list`, whether it offers the Wear action.
pub(super) fn offering_wear(lists: &ItemLists<MenuAction>, list: ListId) -> Vec<bool> {
    actions_of(lists, list)
        .iter()
        .map(|actions| actions.contains(&wear_action()))
        .collect()
}

/// A player whose inventory holds a bandage, a 5-slot rig, a large backpack and a rag.
pub(super) fn player_with_spare_gear() -> Loadout {
    player(3, 1).with_inventory(vec![
        bandage(),
        Item::Rig(Piece::new(ItemId::new("rig_assault"))),
        Item::Other(Piece::new(ItemId::new("backpack_large"))),
        Item::Other(Piece::new(ItemId::new("rag"))),
    ])
}

/// Definitions for every id the display-name tests show, each named unlike its id.
pub(super) fn display_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
    use crate::test_support::{named, weighing};

    [
        ("test_rifle", "Service rifle"),
        ("test_mag", "Rifle magazine"),
        ("test_round", "Ball round"),
        ("test_rig", "Chest rig"),
        ("body_rig", "Assault rig"),
        ("rig_assault", "Assault rig"),
        ("backpack_small", "Small backpack"),
        ("bandage", "Field bandage"),
        ("rag", "Oily rag"),
    ]
    .into_iter()
    .map(|(id, name)| (ItemId::new(id), named(name, weighing(0.0))))
    .collect()
}

pub(super) fn load_action() -> moho_ui_shell::RowAction<MenuAction> {
    moho_ui_shell::RowAction {
        label: "Load".to_owned(),
        action: MenuAction::ItemAction(ItemAction::Load),
        target: moho_ui_shell::ActionTarget::AnotherRow,
    }
}

pub(super) fn put_action() -> moho_ui_shell::RowAction<MenuAction> {
    moho_ui_shell::RowAction {
        label: "Put in a slot".to_owned(),
        action: MenuAction::ItemAction(ItemAction::PutInSlot),
        target: moho_ui_shell::ActionTarget::Itself,
    }
}

pub(super) fn take_action() -> moho_ui_shell::RowAction<MenuAction> {
    moho_ui_shell::RowAction {
        label: "Take".to_owned(),
        action: MenuAction::ItemAction(ItemAction::Take),
        target: moho_ui_shell::ActionTarget::Itself,
    }
}

/// A player with a 17-round magazine in the first of two rig slots, and in the inventory a
/// 17-round magazine, a bandage and a box of 10 `test_round`.
pub(super) fn player_with_a_box() -> Loadout {
    let rig = Rig::from_slots(
        ItemId::new("test_rig"),
        &rig_spec(2),
        vec![Some(mag(30, 17)), None],
    )
    .expect("two slots for a two-slot spec");
    Loadout::new(rifle_from(mag(30, 30)), rig).with_inventory(vec![
        Item::Magazine(mag(30, 17)),
        bandage(),
        crate::test_support::ammo_box("test_round", 10),
    ])
}

/// `defs` with item `id` shown as `name`, `width` by `height` cells, of `class`.
pub(super) fn shape(
    defs: &mut Defs,
    id: &str,
    name: &str,
    (width, height): (u8, u8),
    class: searchlight_rules::ItemClass,
) {
    let def = defs
        .get_mut(&ItemId::new(id))
        .unwrap_or_else(|| panic!("no definition of {id} to shape"));
    def.name = name.to_owned();
    def.size = searchlight_rules::Size { width, height };
    def.class = class;
}

pub(super) fn gear_with(loadout: &Loadout, defs: &Defs) -> ItemLists<MenuAction> {
    gear_lists(loadout, &weapon(), |id| defs.get(id))
}

/// A player holding a rifle with 17 rounds in its magazine (and one chambered).
pub(super) fn player_with_a_loaded_rifle() -> Loadout {
    Loadout::new(rifle_from(mag(30, 18)), rig_with(2, 0))
}

/// A weapon of item `item` for the `well` well, its magazine holding `rounds` of 30.
pub(super) fn gun(item: &str, well: &str, rounds: u32) -> Firearm {
    let spec = MagazineSpec {
        well: MagazineWell::new(well),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 30,
    };
    let magazine = Magazine::filled(
        ItemId::new(format!("{well}_mag")),
        &spec,
        &ItemId::new("test_round"),
        rounds,
    )
    .expect("the rounds fit the magazine");
    Firearm::loaded(MagazineWell::new(well), magazine)
        .expect("the magazine is of the weapon's well")
        .with_item(ItemId::new(item))
}

/// A magazine of the `well` well holding `rounds` of 30.
pub(super) fn magazine_of(well: &str, rounds: u32) -> Magazine {
    gun("unused", well, rounds)
        .magazine()
        .expect("a test gun holds its magazine")
        .clone()
}

pub(super) fn weapon_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
    use crate::test_support::{named, weighing};

    let firearm = |name: &str, slot, well: &str| ItemDef {
        class: ItemClass::Weapon,
        kind: ItemKind::Weapon(FirearmDef {
            slot,
            draw_ticks: 5,
            one_handed: false,
            well: MagazineWell::new(well),
            fire: FireBehaviour::SemiAuto,
            cooldown_ticks: 2,
            remove_ticks: 3,
            seat_ticks: 5,
            charge_ticks: 0,
            check_ticks: crate::test_support::TEST_CHECK_TICKS,
            check_look_at: crate::test_support::test_look_at(),
            muzzle_velocity_factor: VelocityFactor::default(),
            muzzle: MuzzleOffset::new(0.0, 0.0, 0.5).expect("a muzzle in range"),
        }),
        ..named(name, weighing(0.0))
    };
    let mut defs = display_defs();
    defs.extend(
        [
            ("pistol_mag", "Pistol magazine"),
            ("smg_mag", "SMG magazine"),
        ]
        .into_iter()
        .map(|(id, name)| (ItemId::new(id), named(name, weighing(0.0)))),
    );
    defs.extend([
        (
            ItemId::new("test_rifle"),
            firearm("Service rifle", WeaponSlotKind::LongGun, "test"),
        ),
        (
            ItemId::new("test_pistol"),
            firearm("Service pistol", WeaponSlotKind::Sidearm, "pistol"),
        ),
        (
            ItemId::new("test_smg"),
            firearm("Submachine gun", WeaponSlotKind::LongGun, "smg"),
        ),
    ]);
    defs
}

/// The rifle in primary and the pistol (6 rounds) in the sidearm slot, the rifle in hand.
pub(super) fn rifle_and_pistol() -> Loadout {
    Loadout::new(gun("test_rifle", "test", 18), rig_with(2, 0)).with_sidearm(gun(
        "test_pistol",
        "pistol",
        6,
    ))
}
