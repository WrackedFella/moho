//! The gear screen: weapons, equipment, magazine slots and inventory.

use moho_ui_shell::{
    ActionTarget, Frame, InputPassing, ItemList, ItemLists, ListLayout, RowAction,
};
use searchlight_rules::prelude::*;

use super::names::{Names, Shown};
use super::rows::{Entry, list};
use super::{EQUIPMENT, INVENTORY, ItemAction, MAGAZINE_SLOTS, WEAPONS};
use crate::menu::{MenuAction, item_row};

/// The gear screen, left to right: equipment, magazine slots and inventory. Escape is back.
///
/// A row is labelled with its item's display name, from `lookup`; `weapon` is the item of the
/// rifle. A magazine's count is its rounds and a stack of rounds' is its size. The magazine
/// slots list has one row per slot, a free one labelled with its kind, such as
/// "Rifle slot · Empty", and no count.
///
/// The rig and backpack rows of the inventory offer [`ItemAction::Wear`], `lookup` telling a
/// backpack from other items, and the slot list's title names the worn rig and its slot count.
///
/// # Panics
/// If `lookup` has no definition of an item shown.
pub fn gear_lists<'a>(
    loadout: &Loadout,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
) -> ItemLists<MenuAction> {
    gear_lists_loading(loadout, weapon, lookup, None)
}

/// [`gear_lists`] while the sim is loading the magazine at `loading`, if it is: that magazine's
/// row reads its rounds against its capacity and "Loading", and offers no [`ItemAction::Load`].
/// Every other magazine row, in the inventory and in the rig's slots, offers `Load` with
/// [`ActionTarget::AnotherRow`].
pub fn gear_lists_loading<'a>(
    loadout: &Loadout,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    loading: Option<Source>,
) -> ItemLists<MenuAction> {
    gear_lists_in_hand(loadout, weapon, lookup, loading, false)
}

/// [`gear_lists_loading`] while a reload of the held weapon is running, if `reloading`: the
/// Weapons list's row of the weapon in hand then starts with "Reloading".
pub fn gear_lists_in_hand<'a>(
    loadout: &Loadout,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    loading: Option<Source>,
    reloading: bool,
) -> ItemLists<MenuAction> {
    let names = Names::new(weapon, &lookup);
    let weapons = weapons_list(loadout, &names, reloading);
    let rig = loadout.rig();
    let slots_title = format!(
        "Magazine slots: {} ({} slots)",
        names.item(rig.item()),
        rig.slots().len()
    );
    let (mut slots, slot_entries) = list(MAGAZINE_SLOTS, &slots_title, loadout, None, &names);
    let (mut inventory, inventory_entries) = list(INVENTORY, "Inventory", loadout, None, &names);
    for (row, entry) in inventory.rows.iter_mut().zip(&inventory_entries) {
        let Some(Source::Inventory(index)) = entry.source else {
            continue;
        };
        let item = &loadout.inventory()[index];
        if Worn::of(item, &lookup).is_some() {
            row.actions.push(RowAction {
                label: "Equip".to_owned(),
                action: MenuAction::ItemAction(ItemAction::Wear),
                target: ActionTarget::Itself,
            });
        }
    }
    mark_weapons(&mut inventory, &inventory_entries);
    let offers_load = Offers {
        load: true,
        put: false,
    };
    mark_magazines(
        &mut slots,
        &slot_entries,
        loadout,
        loading,
        &names,
        offers_load,
    );
    let offers_both = Offers {
        load: true,
        put: true,
    };
    mark_magazines(
        &mut inventory,
        &inventory_entries,
        loadout,
        loading,
        &names,
        offers_both,
    );
    ItemLists {
        lists: vec![
            weapons,
            list(EQUIPMENT, "Equipment", loadout, None, &names).0,
            slots,
            inventory,
        ],
        back: Some(MenuAction::Back),
        bar: Vec::new(),
        input: InputPassing::TakeAll,
        frame: Some(Frame::default()),
        ..ItemLists::default()
    }
}

/// The Weapons list: a row per slot, the weapon worn there by its own item and magazine, or the
/// empty slot. A row reads "tag · weapon · rounds": the tag is the slot's name, "In hand" for the
/// held weapon, or "Reloading" for it while `reloading`; the rounds are "30/30" or "No mag".
fn weapons_list(loadout: &Loadout, names: &Names<'_, '_>, reloading: bool) -> ItemList<MenuAction> {
    let rows = WeaponSlot::ALL
        .into_iter()
        .enumerate()
        .map(|(row, slot)| {
            let title = match slot {
                WeaponSlot::Primary => "Primary",
                WeaponSlot::Secondary => "Secondary",
                WeaponSlot::Sidearm => "Sidearm",
            };
            let label = match loadout.weapon(slot) {
                None => format!("{title} · Empty"),
                Some(gun) => {
                    let held = slot == loadout.held_slot();
                    let rounds = gun.magazine().map_or_else(
                        || "No mag".to_owned(),
                        |magazine| format!("{}/{}", magazine.rounds(), magazine.capacity()),
                    );
                    let tag = match (held, reloading) {
                        (true, true) => "Reloading",
                        (true, false) => "In hand",
                        (false, _) => title,
                    };
                    format!(
                        "{tag} · {} · {rounds}",
                        names.label(&Shown::Weapon(gun.item()))
                    )
                }
            };
            item_row(row, label, None)
        })
        .collect();
    ItemList {
        id: WEAPONS,
        header: "Weapons".into(),
        layout: ListLayout::Rows,
        rows,
    }
}

/// Gives each weapon row of `list`, whose rows `rows` were built from, [`ItemAction::Equip`].
pub(super) fn mark_weapons(list: &mut ItemList<MenuAction>, rows: &[Entry<'_>]) {
    for (shown, entry) in list.rows.iter_mut().zip(rows) {
        if entry.weapon {
            shown.actions.push(RowAction {
                label: "Equip".to_owned(),
                action: MenuAction::ItemAction(ItemAction::Equip),
                target: ActionTarget::Itself,
            });
        }
    }
}

/// Which actions a list's magazine rows offer.
#[derive(Clone, Copy)]
pub(super) struct Offers {
    /// `Load` from an ammo box.
    pub(super) load: bool,
    /// Put in a slot.
    pub(super) put: bool,
}

/// Gives each magazine row of `list`, whose rows `rows` were built from, the actions `offers`
/// names, `Load` first; for the magazine at `loading`, the "Loading" label stands in for `Load`.
pub(super) fn mark_magazines(
    list: &mut ItemList<MenuAction>,
    rows: &[Entry<'_>],
    loadout: &Loadout,
    loading: Option<Source>,
    names: &Names<'_, '_>,
    offers: Offers,
) {
    for (shown, entry) in list.rows.iter_mut().zip(rows) {
        if !entry.magazine {
            continue;
        }
        let source = entry.source;
        if let Some(magazine) = source
            .and_then(|source| loadout.magazine(source))
            .filter(|_| offers.load)
        {
            if source == loading {
                shown.label = format!(
                    "{} {}/{} · Loading",
                    names.item(magazine.item()),
                    magazine.rounds(),
                    magazine.capacity()
                );
            } else {
                shown.actions.push(RowAction {
                    label: "Load".to_owned(),
                    action: MenuAction::ItemAction(ItemAction::Load),
                    target: ActionTarget::AnotherRow,
                });
            }
        }
        if offers.put {
            shown.actions.push(RowAction {
                label: "Put in a slot".to_owned(),
                action: MenuAction::ItemAction(ItemAction::PutInSlot),
                target: ActionTarget::Itself,
            });
        }
    }
}

/// Takes the [`ItemAction::Load`] off every row of `lists`. The shell ends a pick held on a row
/// whose action is gone, which the game wants when the rows shifted under the pick.
pub fn remove_load_actions(lists: &mut ItemLists<MenuAction>) {
    for row in lists.lists.iter_mut().flat_map(|list| &mut list.rows) {
        row.actions
            .retain(|shown| shown.action != MenuAction::ItemAction(ItemAction::Load));
    }
}

#[cfg(test)]
mod row_width_tests;

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::*;
    use super::*;
    use crate::inventory::HANDS;
    use crate::test_support::{mag, rifle_from, rig_spec, test_items};
    use moho_ui_shell::ListId;

    /// [`gear`] while `loading` is being loaded.
    fn gear_loading(loadout: &Loadout, loading: Option<Source>) -> ItemLists<MenuAction> {
        let defs = test_items();
        gear_lists_loading(loadout, &weapon(), |id| defs.get(id), loading)
    }

    /// The Hands list as `(id, title, row labels, row counts)`.
    type HandsList = (ListId, String, Vec<String>, Vec<Option<u32>>);

    fn hands_of(shown: &ItemLists<MenuAction>) -> Option<HandsList> {
        shown
            .lists
            .first()
            .filter(|list| list.id == HANDS)
            .map(|list| {
                (
                    list.id,
                    list.header.title.clone(),
                    list.rows.iter().map(|row| row.label.clone()).collect(),
                    list.rows.iter().map(|row| row.count).collect(),
                )
            })
    }

    fn weapon_labels(shown: &ItemLists<MenuAction>) -> Vec<String> {
        hands_of(shown)
            .map(|weapons| weapons.2)
            .expect("the weapons list is first on the screen")
    }

    #[test]
    fn the_gear_screen_has_hands_first_then_equipment_magazine_slots_and_inventory() {
        let loadout = player(3, 2);

        let shown = gear(&loadout);

        assert_eq!(
            list_ids(&shown),
            [HANDS, EQUIPMENT, MAGAZINE_SLOTS, INVENTORY]
        );
        let shown_titles = titles(&shown);
        assert_eq!(shown_titles[0], "Weapons");
        assert_eq!(shown_titles[1], "Equipment");
        assert!(
            shown_titles[2].starts_with("Magazine slots"),
            "{shown_titles:?}"
        );
        assert_eq!(shown_titles[3], "Inventory");
        assert_eq!(shown.back, Some(MenuAction::Back));
    }

    #[test]
    fn a_magazine_row_reads_fourteen_of_thirty_whatever_the_readout() {
        let rig = rig_with(2, 0);
        let loadout = Loadout::new(rifle_from(mag(30, 15)), rig)
            .with_inventory(vec![Item::Magazine(mag(30, 14))]);

        let shown = gear(&loadout);

        let in_hand = labels(&shown, WEAPONS);
        let in_the_pack: Vec<_> = shown
            .lists
            .iter()
            .find(|list| list.id == INVENTORY)
            .expect("the inventory list is on the screen")
            .rows
            .iter()
            .map(|row| row.count)
            .collect();
        assert!(
            in_hand[0].starts_with("In hand") && in_hand[0].ends_with("14/30"),
            "{in_hand:?}"
        );
        assert_eq!(in_the_pack, [Some(14)]);
    }

    #[test]
    fn without_a_body_the_screen_lists_only_the_players_side() {
        let loadout = player(3, 1);

        let shown = gear(&loadout);

        let shown_titles = titles(&shown);
        assert_eq!(shown_titles[0], "Weapons");
        assert_eq!(shown_titles[1], "Equipment");
        assert!(
            shown_titles[2].starts_with("Magazine slots"),
            "{shown_titles:?}"
        );
        assert_eq!(shown_titles[3], "Inventory");
        assert_eq!(shown_titles.len(), 4);
    }

    #[test]
    fn the_equipment_list_shows_the_worn_rig_and_backpack() {
        let loadout = player(3, 0);

        let shown = gear(&loadout);

        assert_eq!(labels(&shown, EQUIPMENT), ["test_rig", "backpack_small"]);
    }

    #[test]
    fn free_magazine_slots_show_as_empty_rows() {
        let loadout = player(4, 1);

        let shown = gear(&loadout);

        assert_eq!(
            labels(&shown, MAGAZINE_SLOTS),
            [
                "test_mag",
                "Test slot · Empty",
                "Test slot · Empty",
                "Test slot · Empty"
            ]
        );
    }

    #[test]
    fn a_free_slot_row_reads_its_kind() {
        let items = r#"
[rifle]
class = "weapon"
size = [2, 5]
weight = 3.4
name = "Rifle"
condition = 100
weapon = { slot = "long_gun", draw_ticks = 0, well = "rifle", fire = "semi_auto", cooldown_ticks = 6, remove_ticks = 45, seat_ticks = 75, charge_ticks = 30, check_ticks = 54, check_look_at = 0.6, muzzle = { side = 0.10, down = 0.29, forward = 0.87 } }

[mag_rifle]
class = "gear"
size = [1, 2]
weight = 0.25
name = "Rifle magazine"
magazine = { well = "rifle", caliber = "5.56x45", capacity = 30, slot = "rifle" }

[round_ball]
class = "consumable"
size = [1, 1]
weight = 0.01
name = "Ball round"
round = { caliber = "5.56x45", muzzle_velocity = 940.0, drag = 1.0, damage = 30, box_size = 20 }

[rig_mixed]
class = "gear"
size = [3, 2]
weight = 1.0
name = "Mixed rig"
rig = { magazine_slots = { rifle = 1, pistol = 1 } }
"#;
        let kits = "[start]\nrig = \"rig_mixed\"\n\
                    weapons = { primary = { weapon = \"rifle\", magazine = \"mag_rifle\", round = \"round_ball\" } }\n";
        let dir = tempfile::tempdir().expect("a scratch folder");
        std::fs::write(dir.path().join("items.toml"), items).expect("items written");
        std::fs::write(dir.path().join("kits.toml"), kits).expect("kits written");
        let roots =
            moho_core::content::ContentRoots::base(dir.path()).expect("the scratch content");
        let loadout = crate::kit::load(&roots, crate::kit::START_KIT_ID)
            .expect("a kit with a free pistol slot and a free rifle slot loads")
            .loadout;
        let mut defs = test_items();
        defs.insert(
            ItemId::new("rig_mixed"),
            crate::test_support::named("rig_mixed", crate::test_support::weighing(1.0)),
        );

        let shown = gear_lists(&loadout, &weapon(), |id| defs.get(id));

        assert_eq!(
            labels(&shown, MAGAZINE_SLOTS),
            ["Pistol slot · Empty", "Rifle slot · Empty"],
            "slots sort by kind"
        );
    }

    #[test]
    fn gear_screen_rig_and_backpack_rows_offer_wear() {
        let defs = gear_defs();
        let loadout = player_with_spare_gear();

        let shown = gear_lists(&loadout, &weapon(), |id| defs.get(id));

        assert_eq!(offering_wear(&shown, INVENTORY), [true, true, false, false]);
        assert_eq!(
            offering_wear(&shown, EQUIPMENT),
            [false, false],
            "worn gear offers no wear"
        );
        assert_eq!(
            offering_wear(&shown, MAGAZINE_SLOTS),
            [false, false, false],
            "a magazine slot offers no wear"
        );
        assert_eq!(
            list_ids(&shown),
            [HANDS, EQUIPMENT, MAGAZINE_SLOTS, INVENTORY]
        );
    }

    #[test]
    fn a_rig_or_backpack_with_no_definition_offers_no_wear() {
        let defs = gear_defs();
        let loadout = player(3, 0).with_inventory(vec![
            Item::Rig(Piece::new(ItemId::new("rig_unknown"))),
            Item::Other(Piece::new(ItemId::new("backpack_unknown"))),
            Item::Other(Piece::new(ItemId::new("rig_assault"))),
            Item::Other(Piece::new(ItemId::new("backpack_large"))),
        ]);

        let shown = gear_lists(&loadout, &weapon(), |id| defs.get(id));

        assert_eq!(
            actions_of(&shown, INVENTORY),
            [vec![wear_action()], vec![], vec![], vec![]],
            "an unknown rig, an unknown backpack and a rig carried as a plain item offer none"
        );
    }

    #[test]
    fn the_slot_list_title_names_the_worn_rig_and_its_slots() {
        let defs = gear_defs();
        let three = player(3, 2);
        let mut rig = Rig::new(ItemId::new("rig_assault"), &rig_spec(5));
        rig.stow(mag(30, 30)).expect("the rig has a free slot");
        let five = Loadout::new(rifle_from(mag(30, 30)), rig);

        let before = gear_lists(&three, &weapon(), |id| defs.get(id));
        let after = gear_lists(&five, &weapon(), |id| defs.get(id));

        let title = |shown: &ItemLists<MenuAction>| {
            shown
                .lists
                .iter()
                .find(|list| list.id == MAGAZINE_SLOTS)
                .expect("the gear screen has the slot list")
                .header
                .title
                .clone()
        };
        let tokens = |text: &str| -> Vec<String> {
            text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|token| !token.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let (before, after) = (title(&before), title(&after));
        let (before_tokens, after_tokens) = (tokens(&before), tokens(&after));
        assert!(before.starts_with("Magazine slots"), "{before}");
        assert!(before_tokens.contains(&"test_rig".to_owned()), "{before}");
        assert!(before_tokens.contains(&"3".to_owned()), "{before}");
        assert!(
            !before_tokens.contains(&"1".to_owned()),
            "free count: {before}"
        );
        assert!(after.starts_with("Magazine slots"), "{after}");
        assert!(after_tokens.contains(&"rig_assault".to_owned()), "{after}");
        assert!(after_tokens.contains(&"5".to_owned()), "{after}");
        assert!(
            !after_tokens.contains(&"4".to_owned()),
            "free count: {after}"
        );
        assert!(!after.contains("test_rig"), "{after}");
    }

    #[test]
    fn the_slot_title_names_the_worn_rig() {
        let defs = display_defs();
        let three = player(3, 2);
        let five = Loadout::new(
            rifle_from(mag(30, 30)),
            Rig::new(ItemId::new("rig_assault"), &rig_spec(5)),
        );

        let before = gear_lists(&three, &weapon(), |id| defs.get(id));
        let after = gear_lists(&five, &weapon(), |id| defs.get(id));

        assert_eq!(
            titles(&before)[2],
            "Magazine slots: Chest rig (3 slots)",
            "named, not test_rig"
        );
        assert_eq!(
            titles(&after)[2],
            "Magazine slots: Assault rig (5 slots)",
            "named, not rig_assault"
        );
    }

    #[test]
    #[should_panic(expected = "is defined in the carry config")]
    fn an_undefined_weapon_id_is_a_broken_invariant() {
        let defs = display_defs();
        let loadout = player(3, 1).with_inventory(vec![Item::Weapon(rifle_from(mag(30, 30)))]);

        let _ = gear_lists(&loadout, &ItemId::new("no_such_rifle"), |id| defs.get(id));
    }

    #[test]
    fn a_magazine_row_reads_seventeen_of_thirty_and_loading() {
        let loadout = player_with_a_box();

        let in_the_pack = gear_loading(&loadout, Some(Source::Inventory(0)));
        let in_a_slot = gear_loading(&loadout, Some(Source::MagazineSlot(0)));
        let idle = gear_loading(&loadout, None);

        assert_eq!(
            labels(&in_the_pack, INVENTORY),
            ["bandage", "test_mag 17/30 · Loading", "test_round box"]
        );
        assert_eq!(
            labels(&in_the_pack, MAGAZINE_SLOTS),
            ["test_mag", "Test slot · Empty"]
        );
        assert_eq!(
            labels(&in_a_slot, MAGAZINE_SLOTS),
            ["test_mag 17/30 · Loading", "Test slot · Empty"]
        );
        assert_eq!(
            labels(&in_a_slot, INVENTORY),
            ["bandage", "test_mag", "test_round box"]
        );
        assert_eq!(
            labels(&idle, INVENTORY),
            ["bandage", "test_mag", "test_round box"]
        );
    }

    #[test]
    fn a_loading_magazine_offers_no_load_action() {
        let loadout = player_with_a_box();

        let in_the_pack = gear_loading(&loadout, Some(Source::Inventory(0)));
        let in_a_slot = gear_loading(&loadout, Some(Source::MagazineSlot(0)));

        assert_eq!(
            actions_of(&in_the_pack, INVENTORY),
            [vec![], vec![put_action()], vec![]],
            "the loading magazine drops Load, and a bandage and a box never had it"
        );
        assert_eq!(
            actions_of(&in_the_pack, MAGAZINE_SLOTS),
            [vec![load_action()], vec![]],
            "the other magazine, in a slot, still offers Load; a free slot offers nothing"
        );
        assert_eq!(
            actions_of(&in_a_slot, MAGAZINE_SLOTS),
            [vec![], vec![]],
            "a loading rig-slot magazine drops Load too"
        );
        assert_eq!(
            actions_of(&in_a_slot, INVENTORY),
            [vec![], vec![load_action(), put_action()], vec![]]
        );
    }

    #[test]
    fn the_weapons_list_has_a_row_per_slot_and_marks_the_one_in_hand() {
        let defs = weapon_defs();
        let loadout = rifle_and_pistol();
        let unnamed = player_with_a_loaded_rifle();

        let shown = gear_lists(&loadout, &weapon(), |id| defs.get(id));
        let fallback = gear_lists(&unnamed, &weapon(), |id| defs.get(id));

        assert_eq!(
            hands_of(&shown),
            Some((
                WEAPONS,
                "Weapons".to_owned(),
                vec![
                    "In hand · Service rifle · 17/30".to_owned(),
                    "Secondary · Empty".to_owned(),
                    "Sidearm · Service pistol · 5/30".to_owned()
                ],
                vec![None, None, None]
            ))
        );
        assert_eq!(
            weapon_labels(&fallback),
            [
                "In hand · Service rifle · 17/30",
                "Secondary · Empty",
                "Sidearm · Empty"
            ],
            "a weapon with no item of its own reads the screen's weapon item"
        );
    }

    #[test]
    fn a_weapon_with_no_magazine_reads_no_mag() {
        let defs = weapon_defs();
        let mut open = gun("test_rifle", "test", 18);
        open.remove_magazine();
        let loadout = Loadout::new(open, rig_with(2, 0));

        let shown = gear_lists(&loadout, &weapon(), |id| defs.get(id));

        assert_eq!(
            weapon_labels(&shown),
            [
                "In hand · Service rifle · No mag",
                "Secondary · Empty",
                "Sidearm · Empty"
            ]
        );
    }

    #[test]
    fn the_held_weapons_row_reads_reloading_while_it_reloads() {
        let defs = weapon_defs();
        let mut loadout = rifle_and_pistol().with_secondary(gun("test_smg", "smg", 30));
        assert!(loadout.switch_to(WeaponSlot::Sidearm));

        let shown = gear_lists_in_hand(&loadout, &weapon(), |id| defs.get(id), None, true);
        let idle = gear_lists_in_hand(&loadout, &weapon(), |id| defs.get(id), None, false);

        assert_eq!(
            weapon_labels(&shown),
            [
                "Primary · Service rifle · 17/30",
                "Secondary · Submachine gun · 29/30",
                "Reloading · Service pistol · 5/30"
            ]
        );
        assert_eq!(
            weapon_labels(&idle),
            [
                "Primary · Service rifle · 17/30",
                "Secondary · Submachine gun · 29/30",
                "In hand · Service pistol · 5/30"
            ],
            "the held row reads In hand while idle"
        );
    }

    #[test]
    fn a_held_weapon_with_no_magazine_reads_reloading_and_no_mag_while_reloading() {
        let defs = weapon_defs();
        let mut open = gun("test_rifle", "test", 18);
        open.remove_magazine();
        let loadout =
            Loadout::new(open, rig_with(2, 0)).with_sidearm(gun("test_pistol", "pistol", 6));

        let shown = gear_lists_in_hand(&loadout, &weapon(), |id| defs.get(id), None, true);

        assert_eq!(
            weapon_labels(&shown),
            [
                "Reloading · Service rifle · No mag",
                "Secondary · Empty",
                "Sidearm · Service pistol · 5/30"
            ]
        );
    }

    #[test]
    fn reloading_marks_only_the_held_weapon_and_leaves_the_others_on_their_slot_tags() {
        let defs = weapon_defs();
        let loadout = rifle_and_pistol().with_secondary(gun("test_smg", "smg", 30));

        let shown = gear_lists_in_hand(&loadout, &weapon(), |id| defs.get(id), None, true);

        let labels = weapon_labels(&shown);
        assert_eq!(labels[0], "Reloading · Service rifle · 17/30");
        assert_eq!(labels[1], "Secondary · Submachine gun · 29/30");
        assert_eq!(labels[2], "Sidearm · Service pistol · 5/30");
        assert!(
            labels[1..]
                .iter()
                .all(|label| !label.contains("Reloading") && !label.contains("In hand")),
            "{labels:?}"
        );
    }
}
