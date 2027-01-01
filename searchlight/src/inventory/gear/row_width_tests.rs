//! Every Weapons list row fits the shell's list column, for every shipped weapon.

use std::collections::BTreeMap;

use moho_ui_shell::UiShell;
use searchlight_rules::prelude::*;

use super::super::test_fixtures::gun;
use super::{WEAPONS, gear_lists_in_hand};
use crate::console_commands::{self, ConsoleCommand};
use crate::menu::MenuAction;
use crate::test_support::rig_spec;

/// The shell paints a list row's label at its `SETTING_SIZE`.
const ROW_TEXT_SIZE: f32 = 18.0;

/// The shell's list column width in points (`LIST_WIDTH` in `moho_ui_shell`, private there): the
/// same at every resolution, as the whole UI scales with the window.
const LIST_WIDTH: f32 = 320.0;

/// The ids of the shipped weapons.
fn shipped_weapons(items: &moho_core::content::Definitions<ItemDef>) -> Vec<String> {
    let weapons: Vec<_> = items
        .iter()
        .filter(|(_, def)| matches!(def.kind, ItemKind::Weapon(_)))
        .map(|(id, _)| id.to_owned())
        .collect();
    assert!(
        weapons.len() >= 3,
        "the rifle, pistol and submachine gun ship: {weapons:?}"
    );
    weapons
}

#[test]
fn every_shipped_weapon_fits_its_row_in_every_slot() {
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content folder");
    let items = moho_core::content::load_kind::<ItemDef>(&roots, "items")
        .expect("the shipped items.toml loads");
    let mut shell: UiShell<ConsoleCommand, MenuAction> =
        UiShell::new(console_commands::console(&BTreeMap::new()).0);
    let mut too_wide = Vec::new();

    for id in shipped_weapons(&items) {
        for (row, slot) in WeaponSlot::ALL.into_iter().enumerate() {
            for held in [true, false] {
                for reloading in [true, false] {
                    for magazine in [true, false] {
                        let armed = || {
                            let mut armed = gun(&id, "well", 30);
                            if !magazine {
                                armed.remove_magazine();
                            }
                            armed
                        };
                        let rig = Rig::new(ItemId::new("rig_chest"), &rig_spec(2));
                        let mut loadout = Loadout::new(armed(), rig)
                            .with_secondary(armed())
                            .with_sidearm(armed());
                        let other = WeaponSlot::ALL
                            .into_iter()
                            .find(|candidate| *candidate != slot)
                            .expect("three slots");
                        let holding = if held { slot } else { other };
                        if loadout.held_slot() != holding {
                            assert!(loadout.switch_to(holding));
                        }
                        assert_eq!(loadout.held_slot(), holding);

                        let shown = gear_lists_in_hand(
                            &loadout,
                            &ItemId::new("rifle"),
                            |item| items.get(item.as_str()),
                            None,
                            reloading,
                        );
                        let label = &shown
                            .lists
                            .iter()
                            .find(|list| list.id == WEAPONS)
                            .expect("the weapons list is on the screen")
                            .rows[row]
                            .label;
                        let width = shell
                            .text_width(label, ROW_TEXT_SIZE)
                            .expect("a valid size");
                        if width > LIST_WIDTH {
                            too_wide.push(format!("{width:.0} points: {label}"));
                        }
                    }
                }
            }
        }
    }

    assert!(
        too_wide.is_empty(),
        "rows wider than {LIST_WIDTH} points: {too_wide:#?}"
    );
}
