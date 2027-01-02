//! Quick move: the command that sends a row to the other container.

use moho_ui_shell::ListId;
use searchlight_rules::prelude::*;

use super::test_fixtures::*;
use super::{BODY, EQUIPMENT, INVENTORY, MAGAZINE_SLOTS, WEAPONS, quick_move_command, source_of};
use crate::input::InventoryCommand;
use crate::test_support::{mag, test_items};

/// The row of `list` that is the move of `source`, wherever the grid arranged it.
fn row_showing(loadout: &Loadout, body: Option<&Remains>, list: ListId, source: Source) -> usize {
    let defs = test_items();
    (0..32)
        .find(|&row| {
            source_of(list, row, loadout, body, &weapon(), |id| defs.get(id)) == Some(source)
        })
        .unwrap_or_else(|| panic!("{source:?} is not on list {list:?}"))
}

fn quick_move(
    loadout: &Loadout,
    body: Option<&Remains>,
    from: (ListId, usize),
) -> Option<InventoryCommand> {
    let defs = test_items();
    quick_move_command(loadout, body, &weapon(), |id| defs.get(id), from)
}

/// A body carrying a bandage and a magazine.
fn body_with_a_bandage() -> Remains {
    Remains {
        carried: vec![bandage(), Item::Magazine(mag(30, 12))],
        ..Remains::default()
    }
}

#[test]
fn an_item_goes_to_the_other_container() {
    let loadout = player(2, 0);
    let remains = body_with_a_bandage();
    let from_the_body = row_showing(&loadout, Some(&remains), BODY, Source::BodyCarried(0));
    let from_the_inventory = row_showing(&loadout, Some(&remains), INVENTORY, Source::Inventory(0));

    let to_the_inventory = quick_move(&loadout, Some(&remains), (BODY, from_the_body));
    let to_the_body = quick_move(&loadout, Some(&remains), (INVENTORY, from_the_inventory));

    assert_eq!(
        to_the_inventory,
        Some(InventoryCommand::Move {
            from: Source::BodyCarried(0),
            to: Place::Inventory,
        })
    );
    assert_eq!(
        to_the_body,
        Some(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::Body,
        })
    );
}

#[test]
fn each_body_row_names_its_own_item() {
    let loadout = player(2, 0);
    let remains = body_with_a_bandage();
    let magazine_row = row_showing(&loadout, Some(&remains), BODY, Source::BodyCarried(1));

    let command = quick_move(&loadout, Some(&remains), (BODY, magazine_row));

    assert_eq!(
        command,
        Some(InventoryCommand::Move {
            from: Source::BodyCarried(1),
            to: Place::Inventory,
        })
    );
}

#[test]
fn a_slotted_magazine_goes_to_the_inventory_with_or_without_a_body() {
    let loadout = player_with_a_box();
    let remains = body_with_a_bandage();

    let with_a_body = quick_move(&loadout, Some(&remains), (MAGAZINE_SLOTS, 0));
    let alone = quick_move(&loadout, None, (MAGAZINE_SLOTS, 0));

    let expected = Some(InventoryCommand::Move {
        from: Source::MagazineSlot(0),
        to: Place::Inventory,
    });
    assert_eq!(with_a_body, expected);
    assert_eq!(alone, expected);
}

#[test]
fn a_row_with_nothing_to_move_gives_no_command() {
    let loadout = player_with_a_box();
    let remains = body_with_a_bandage();
    let control = quick_move(&loadout, Some(&remains), (MAGAZINE_SLOTS, 0));
    let refused = [
        ((MAGAZINE_SLOTS, 1), "an empty rig slot"),
        ((EQUIPMENT, 0), "the worn rig"),
        ((EQUIPMENT, 1), "the worn backpack"),
        ((WEAPONS, 0), "a weapon slot"),
        ((INVENTORY, 40), "a row past the end of the inventory"),
        ((BODY, 40), "a row past the end of the body"),
        ((ListId(9), 0), "a list nothing is on"),
    ];

    assert!(control.is_some(), "the setup: a slotted magazine moves");
    for (from, what) in refused {
        let command = quick_move(&loadout, Some(&remains), from);

        assert_eq!(command, None, "{what}");
    }
}

#[test]
fn with_no_body_open_an_inventory_item_stays_and_a_body_row_is_nothing() {
    let loadout = player(2, 0);
    let remains = body_with_a_bandage();
    let row = row_showing(&loadout, Some(&remains), INVENTORY, Source::Inventory(0));

    let with_a_body = quick_move(&loadout, Some(&remains), (INVENTORY, row));
    let without_one = quick_move(&loadout, None, (INVENTORY, row));
    let body_row_without_one = quick_move(&loadout, None, (BODY, 0));

    assert!(with_a_body.is_some(), "the setup: a body takes it");
    assert_eq!(without_one, None);
    assert_eq!(body_row_without_one, None);
}
