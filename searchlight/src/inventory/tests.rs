//! Tests that drive the gear screen, the loot screen and the commands together.

use moho_ui_shell::{ItemLists, ListId};
use searchlight_rules::prelude::*;

use super::test_fixtures::*;
use super::{
    BODY, EQUIPMENT, INVENTORY, ItemAction, MAGAZINE_SLOTS, WEAPONS, gear_lists, load_command,
    loot_lists, place_of, source_of,
};
use crate::input::InventoryCommand;
use crate::menu::MenuAction;
use crate::test_support::{mag, rifle_from, test_items};

#[test]
fn the_loot_screens_inventory_list_is_the_one_the_gear_screen_shows() {
    let loadout = sparse_player();

    let gear = gear(&loadout);
    let loot = loot(&loadout, &full_body());

    assert_eq!(labels(&loot, INVENTORY), labels(&gear, INVENTORY));
    assert_eq!(labels(&loot, INVENTORY), ["bandage", "rag"]);
}

#[test]
fn the_loot_screens_rows_map_to_the_sources_they_show() {
    let loadout = sparse_player();
    let remains = full_body();

    let shown = loot(&loadout, &remains);

    assert_eq!(
        sources(&shown, INVENTORY, &loadout, Some(&remains)),
        [Some(Source::Inventory(0)), Some(Source::Inventory(1))]
    );
    assert_eq!(
        sources(&shown, BODY, &loadout, Some(&remains)),
        [
            Some(Source::BodyBackpack),
            Some(Source::BodyCarried(0)),
            Some(Source::BodyRig),
            Some(Source::BodyCarried(1)),
            Some(Source::BodyMagazineSlot(0)),
            Some(Source::BodyMagazineSlot(2)),
        ]
    );
    assert_eq!(
        [place_of(INVENTORY), place_of(BODY)],
        [Some(Place::Inventory), Some(Place::Body)]
    );
}

#[test]
fn a_magazine_row_counts_its_rounds() {
    let loadout = player(2, 1);
    let remains = Remains {
        carried: vec![Item::Magazine(mag(30, 12))],
        ..Remains::default()
    };

    let loot = loot(&loadout, &remains);
    let gear = gear(&loadout);

    let count_of = |shown: &ItemLists<MenuAction>, list: ListId| {
        shown
            .lists
            .iter()
            .find(|candidate| candidate.id == list)
            .map(|list| list.rows.iter().map(|row| row.count).collect::<Vec<_>>())
    };
    assert_eq!(count_of(&loot, BODY), Some(vec![Some(12)]));
    assert_eq!(count_of(&gear, MAGAZINE_SLOTS), Some(vec![Some(30), None]));
    assert_eq!(
        count_of(&loot, MAGAZINE_SLOTS),
        None,
        "no slots on the loot screen"
    );
}

#[test]
fn every_row_maps_to_the_source_it_shows() {
    let loadout = sparse_player();
    let remains = full_body();

    let shown = gear(&loadout);
    let loot = loot(&loadout, &remains);

    assert_eq!(
        sources(&shown, EQUIPMENT, &loadout, Some(&remains)),
        [None, None],
        "worn equipment does not move"
    );
    assert_eq!(
        sources(&shown, MAGAZINE_SLOTS, &loadout, Some(&remains)),
        [
            Some(Source::MagazineSlot(0)),
            Some(Source::MagazineSlot(1)),
            Some(Source::MagazineSlot(2)),
            Some(Source::MagazineSlot(3)),
        ]
    );
    assert_eq!(
        labels(&shown, MAGAZINE_SLOTS),
        [
            "Test slot · Empty",
            "test_mag",
            "Test slot · Empty",
            "test_mag"
        ]
    );
    assert_eq!(
        sources(&shown, INVENTORY, &loadout, Some(&remains)),
        [Some(Source::Inventory(0)), Some(Source::Inventory(1))]
    );
    assert_eq!(
        labels(&loot, BODY),
        [
            "backpack_small",
            "bandage",
            "body_rig",
            "rag",
            "test_mag",
            "test_mag"
        ]
    );
    assert_eq!(
        sources(&loot, BODY, &loadout, Some(&remains)),
        [
            Some(Source::BodyBackpack),
            Some(Source::BodyCarried(0)),
            Some(Source::BodyRig),
            Some(Source::BodyCarried(1)),
            Some(Source::BodyMagazineSlot(0)),
            Some(Source::BodyMagazineSlot(2)),
        ]
    );
}

fn every_kind_of_item() -> Vec<Item> {
    vec![
        Item::Weapon(rifle_from(mag(30, 30))),
        Item::Magazine(mag(30, 12)),
        Item::AmmoBox(
            searchlight_rules::AmmoBox::new(
                ItemId::new("test_round"),
                20,
                &crate::test_support::round_spec("test", 20),
            )
            .expect("a box of 20 fits a box of 20"),
        ),
        Item::Rig(Piece::new(ItemId::new("body_rig"))),
        bandage(),
    ]
}

#[test]
fn rows_read_display_names_not_ids() {
    let defs = display_defs();
    let loadout = player(3, 1).with_inventory(every_kind_of_item());
    let remains = Remains {
        carried: every_kind_of_item(),
        ..full_body()
    };

    let gear = gear_lists(&loadout, &weapon(), |id| defs.get(id));
    let loot = loot_lists(&loadout, &remains, None, &weapon(), |id| defs.get(id));

    assert_eq!(
        labels(&gear, EQUIPMENT),
        ["Chest rig", "Small backpack"],
        "worn rig and backpack"
    );
    assert_eq!(
        labels(&gear, MAGAZINE_SLOTS),
        ["Rifle magazine", "Test slot · Empty", "Test slot · Empty"],
        "a slot's magazine"
    );
    let carried = [
        "Assault rig",
        "Ball round box",
        "Field bandage",
        "Rifle magazine",
        "Service rifle",
    ];
    assert_eq!(labels(&gear, INVENTORY), carried, "every Item variant");
    assert_eq!(
        labels(&loot, INVENTORY),
        carried,
        "the loot screen's inventory"
    );
    assert_eq!(
        labels(&loot, BODY),
        [
            "Assault rig",
            "Assault rig",
            "Ball round box",
            "Field bandage",
            "Rifle magazine",
            "Rifle magazine",
            "Rifle magazine",
            "Service rifle",
            "Small backpack",
        ],
        "the body's rig, slot magazines, backpack and everything it carried, by name"
    );
}

#[test]
fn the_gear_screens_magazine_rows_offer_load_picking_another_row_and_the_loot_screens_do_not() {
    let loadout = player_with_a_box();
    let remains = two_magazines();

    let gear = gear(&loadout);
    let loot = loot(&loadout, &remains);

    assert_eq!(
        actions_of(&gear, INVENTORY),
        [vec![], vec![load_action(), put_action()], vec![]]
    );
    assert_eq!(
        actions_of(&gear, MAGAZINE_SLOTS),
        [vec![load_action()], vec![]]
    );
    assert_eq!(
        actions_of(&loot, INVENTORY),
        [vec![], vec![put_action()], vec![]],
        "no Load on the loot screen; Put in a slot on the magazine only"
    );
    assert_eq!(
        actions_of(&loot, BODY),
        [
            vec![put_action(), take_action()],
            vec![put_action(), take_action()]
        ]
    );
}

#[test]
fn every_magazine_row_of_the_inventory_and_body_lists_offers_put_in_a_slot() {
    let loadout = player_with_a_box();
    let remains = Remains {
        carried: vec![bandage(), Item::Magazine(mag(30, 12))],
        ..Remains::default()
    };

    let gear = gear(&loadout);
    let loot = loot(&loadout, &remains);

    assert_eq!(
        actions_of(&gear, INVENTORY)
            .iter()
            .map(|a| a.contains(&put_action()))
            .collect::<Vec<_>>(),
        [false, true, false],
        "the bandage, the magazine and the box, in the order the grid reads them"
    );
    assert_eq!(
        actions_of(&loot, INVENTORY)
            .iter()
            .map(|a| a.contains(&put_action()))
            .collect::<Vec<_>>(),
        [false, true, false]
    );
    assert_eq!(
        actions_of(&loot, BODY)
            .iter()
            .map(|a| a.contains(&put_action()))
            .collect::<Vec<_>>(),
        [false, true],
        "the body's bandage, then its magazine"
    );
    assert!(
        actions_of(&gear, MAGAZINE_SLOTS)
            .iter()
            .flatten()
            .all(|action| *action != put_action()),
        "a magazine already in a slot offers no Put in a slot"
    );
}

#[test]
fn a_box_row_reads_its_round_and_its_count() {
    let loadout = player_with_a_box();

    let shown = gear(&loadout);

    let row = &shown
        .lists
        .iter()
        .find(|list| list.id == INVENTORY)
        .expect("the gear screen has the inventory")
        .rows[2];
    assert_eq!(row.label, "test_round box");
    assert_eq!(row.count, Some(10));
    let defs = test_items();
    assert_eq!(
        source_of(INVENTORY, 2, &loadout, None, &weapon(), |id| defs.get(id)),
        Some(Source::Inventory(2)),
        "a box moves like any item"
    );
}

#[test]
fn wear_and_load_offer_on_the_arranged_rows_of_their_items() {
    use searchlight_rules::ItemClass;
    let mut defs = gear_defs();
    defs.insert(
        ItemId::new("test_round"),
        crate::test_support::named("test_round", crate::test_support::round_def("test", 30)),
    );
    shape(&mut defs, "test_mag", "test_mag", (1, 2), ItemClass::Gear);
    shape(
        &mut defs,
        "backpack_large",
        "backpack_large",
        (2, 2),
        ItemClass::Gear,
    );
    let loadout = player(3, 0).with_inventory(vec![
        Item::Other(Piece::new(ItemId::new("rag"))),
        Item::Magazine(mag(30, 17)),
        crate::test_support::ammo_box("test_round", 10),
        Item::Other(Piece::new(ItemId::new("backpack_large"))),
    ]);

    let shown = gear_with(&loadout, &defs);

    assert_eq!(
        labels(&shown, INVENTORY),
        ["backpack_large", "test_mag", "test_round box", "rag"]
    );
    assert_eq!(
        actions_of(&shown, INVENTORY),
        [
            vec![wear_action()],
            vec![load_action(), put_action()],
            vec![],
            vec![]
        ]
    );
    assert_eq!(
        load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (INVENTORY, 1),
            (INVENTORY, 2)
        ),
        Ok(InventoryCommand::Load {
            magazine: Source::Inventory(1),
            from: 2
        }),
        "the shown row 2 is the box at inventory index 2, row 1 the magazine at index 1"
    );
    assert_eq!(
        load_command(
            &loadout,
            &weapon(),
            |id| defs.get(id),
            (INVENTORY, 3),
            (INVENTORY, 2)
        ),
        Err("Pick a magazine"),
        "the shown row 3 is the rag, not the magazine"
    );

    let reversed = player(3, 0).with_inventory(vec![
        crate::test_support::ammo_box("test_round", 10),
        Item::Other(Piece::new(ItemId::new("rag"))),
        Item::Other(Piece::new(ItemId::new("backpack_large"))),
        Item::Magazine(mag(30, 17)),
    ]);
    assert_eq!(
        load_command(
            &reversed,
            &weapon(),
            |id| defs.get(id),
            (INVENTORY, 1),
            (INVENTORY, 2)
        ),
        Ok(InventoryCommand::Load {
            magazine: Source::Inventory(3),
            from: 0
        }),
        "arranged backpack, magazine, box, rag: row 1 is index 3 and row 2 is index 0"
    );
}

#[test]
fn nothing_moves_out_of_the_weapons_and_a_drop_on_them_is_not_a_place() {
    let loadout = player_with_a_loaded_rifle();
    let defs = test_items();

    assert_eq!(
        source_of(WEAPONS, 0, &loadout, None, &weapon(), |id| defs.get(id)),
        None
    );
    assert_eq!(place_of(WEAPONS), None);
    assert_eq!(
        sources(&gear(&loadout), WEAPONS, &loadout, None),
        [None, None, None],
        "one row per slot, none of which moves"
    );
}

#[test]
fn a_weapon_row_in_the_pack_or_a_body_is_named_by_its_own_item() {
    let defs = weapon_defs();
    let loadout = rifle_and_pistol()
        .with_inventory(vec![bandage(), Item::Weapon(gun("test_smg", "smg", 30))]);
    let remains = Remains {
        carried: vec![Item::Weapon(gun("test_pistol", "pistol", 6)), bandage()],
        ..Remains::default()
    };

    let gear = gear_lists(&loadout, &weapon(), |id| defs.get(id));
    let loot = loot_lists(&loadout, &remains, None, &weapon(), |id| defs.get(id));

    assert_eq!(
        labels(&gear, INVENTORY),
        ["Submachine gun", "Field bandage"]
    );
    assert_eq!(
        labels(&loot, INVENTORY),
        ["Submachine gun", "Field bandage"]
    );
    assert_eq!(labels(&loot, BODY), ["Service pistol", "Field bandage"]);
}

fn equip_action() -> moho_ui_shell::RowAction<MenuAction> {
    moho_ui_shell::RowAction {
        label: "Equip".to_owned(),
        action: MenuAction::ItemAction(ItemAction::Equip),
        target: moho_ui_shell::ActionTarget::Itself,
    }
}

#[test]
fn weapon_rows_of_the_pack_and_the_body_offer_equip_and_nothing_else_does() {
    let defs = weapon_defs();
    let loadout = rifle_and_pistol()
        .with_backpack(ItemId::new("backpack_small"))
        .with_inventory(vec![
            bandage(),
            Item::Weapon(gun("test_smg", "smg", 30)),
            Item::Magazine(magazine_of("smg", 20)),
        ]);
    let remains = Remains {
        carried: vec![bandage(), Item::Weapon(gun("test_pistol", "pistol", 6))],
        ..Remains::default()
    };

    let gear = gear_lists(&loadout, &weapon(), |id| defs.get(id));
    let loot = loot_lists(&loadout, &remains, None, &weapon(), |id| defs.get(id));

    let offers_equip = |shown: &ItemLists<MenuAction>, list| {
        actions_of(shown, list)
            .iter()
            .map(|actions| actions.contains(&equip_action()))
            .collect::<Vec<_>>()
    };
    assert_eq!(offers_equip(&gear, INVENTORY), [true, false, false]);
    assert_eq!(offers_equip(&loot, INVENTORY), [true, false, false]);
    assert_eq!(offers_equip(&loot, BODY), [true, false]);
    assert_eq!(offers_equip(&gear, WEAPONS), [false, false, false]);
    assert_eq!(offers_equip(&gear, EQUIPMENT), [false, false]);
    assert_eq!(
        actions_of(&gear, INVENTORY)[0],
        [equip_action()],
        "a weapon row offers Equip alone, picked on itself"
    );
}

#[test]
fn every_body_row_offers_take_last() {
    let defs = weapon_defs();
    let loadout = rifle_and_pistol().with_inventory(vec![bandage()]);
    let remains = Remains {
        rig: Some(rig_with(2, 1)),
        backpack: Some(Piece::new(ItemId::new("backpack_small"))),
        carried: vec![
            bandage(),
            Item::Weapon(gun("test_smg", "smg", 30)),
            Item::Magazine(mag(30, 12)),
            crate::test_support::ammo_box("test_round", 5),
        ],
    };

    let shown = loot_lists(&loadout, &remains, None, &weapon(), |id| defs.get(id));

    let take = MenuAction::ItemAction(ItemAction::Take);
    let rows = actions_of(&shown, BODY);
    assert_eq!(
        rows.len(),
        7,
        "the setup: rig, its magazine, backpack, four carried"
    );
    for (row, actions) in rows.iter().enumerate() {
        let at = |wanted: MenuAction| actions.iter().position(|offered| offered.action == wanted);
        let taking = actions
            .iter()
            .filter(|offered| offered.action == take)
            .count();
        assert_eq!(taking, 1, "row {row} offers Take once: {actions:?}");
        let take_at = at(take).expect("counted above");
        for earlier in [ItemAction::Equip, ItemAction::PutInSlot] {
            if let Some(earlier_at) = at(MenuAction::ItemAction(earlier)) {
                assert!(
                    earlier_at < take_at,
                    "row {row}: {earlier:?} comes before Take: {actions:?}"
                );
            }
        }
        let taken = &actions[take_at];
        assert_eq!(taken.label, "Take", "row {row}");
        assert_eq!(
            taken.target,
            moho_ui_shell::ActionTarget::Itself,
            "row {row}"
        );
    }
    assert!(
        rows.iter().any(|actions| actions.len() > 1),
        "the setup: some row offers more than Take"
    );
}

#[test]
fn only_the_bodys_rows_offer_take() {
    let loadout = player_with_a_box();
    let remains = two_magazines();

    let gear = gear(&loadout);
    let loot = loot(&loadout, &remains);

    let take = MenuAction::ItemAction(ItemAction::Take);
    for (shown, list, what) in [
        (&gear, INVENTORY, "the gear screen's inventory"),
        (&gear, MAGAZINE_SLOTS, "the gear screen's slots"),
        (&loot, INVENTORY, "the loot screen's inventory"),
    ] {
        assert!(
            actions_of(shown, list)
                .iter()
                .flatten()
                .all(|offered| offered.action != take),
            "{what} offers Take"
        );
    }
}

#[test]
fn the_rows_that_wear_something_are_labelled_equip() {
    let defs = gear_defs();
    let loadout = player(3, 0).with_inventory(vec![
        Item::Rig(Piece::new(ItemId::new("rig_assault"))),
        Item::Other(Piece::new(ItemId::new("backpack_large"))),
    ]);

    let shown = gear_with(&loadout, &defs);

    let wearing: Vec<_> = actions_of(&shown, INVENTORY)
        .into_iter()
        .flatten()
        .filter(|offered| offered.action == MenuAction::ItemAction(ItemAction::Wear))
        .map(|offered| offered.label)
        .collect();
    assert_eq!(wearing, ["Equip", "Equip"], "a rig and a backpack");
}
