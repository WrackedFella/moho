//! The loot screen: a container's contents beside the player's inventory.

use moho_ui_shell::{ActionTarget, Frame, InputPassing, ItemLists, RowAction};
use searchlight_rules::prelude::*;

use super::gear::{Offers, mark_magazines, mark_weapons};
use super::names::{Names, capitalised};
use super::rows::list;
use super::{BODY, INVENTORY, ItemAction};
use crate::menu::MenuAction;

/// The loot screen, left to right: one container's flat contents under its header, then the
/// player's flat inventory. This is the shape every container takes; today the only one is a
/// dead enemy's body, whose list shows its rig, the magazines in the rig (not its free slots),
/// its backpack, then its carried items. The header is the body's `grade`, capitalised, or
/// "Body" when it had none. Rows read display names as on [`gear_lists`](super::gear_lists).
///
/// # Panics
/// If `lookup` has no definition of an item shown.
pub fn loot_lists<'a>(
    loadout: &Loadout,
    container: &Remains,
    grade: Option<Grade>,
    weapon: &ItemId,
    lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
) -> ItemLists<MenuAction> {
    let names = Names::new(weapon, &lookup);
    let header = grade.map_or_else(|| "Body".to_owned(), |grade| capitalised(grade.name()));
    let (mut body, body_entries) = list(BODY, &header, loadout, Some(container), &names);
    let (mut inventory, inventory_entries) =
        list(INVENTORY, "Inventory", loadout, Some(container), &names);
    let offers_put = Offers {
        load: false,
        put: true,
    };
    for (shown, entries) in [
        (&mut body, &body_entries),
        (&mut inventory, &inventory_entries),
    ] {
        mark_weapons(shown, entries);
        mark_magazines(shown, entries, loadout, None, &names, offers_put);
    }
    for row in &mut body.rows {
        row.actions.push(RowAction {
            label: "Take".to_owned(),
            action: MenuAction::ItemAction(ItemAction::Take),
            target: ActionTarget::Itself,
        });
    }
    ItemLists {
        lists: vec![body, inventory],
        back: Some(MenuAction::Back),
        bar: Vec::new(),
        input: InputPassing::TakeAll,
        frame: Some(Frame::default()),
        ..ItemLists::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::*;
    use super::*;

    #[test]
    fn the_body_grid_shows_rig_magazines_backpack_and_carried_by_arranged_order() {
        let loadout = player(3, 0);
        let remains = Remains {
            rig: Some(rig_with(2, 1)),
            backpack: Some(Piece::new(ItemId::new("backpack_small"))),
            carried: vec![bandage()],
        };

        let shown = loot(&loadout, &remains);

        assert_eq!(
            labels(&shown, BODY),
            ["backpack_small", "bandage", "test_mag", "test_rig"]
        );
    }

    #[test]
    fn a_body_that_carried_nothing_is_an_empty_list_not_a_missing_one() {
        let loadout = player(3, 0);
        let remains = Remains::default();

        let shown = loot(&loadout, &remains);

        assert_eq!(titles(&shown), ["Body", "Inventory"]);
        assert!(labels(&shown, BODY).is_empty());
    }

    #[test]
    fn loot_screen_rows_offer_no_wear() {
        let loadout = player_with_spare_gear();
        let remains = full_body();

        let shown = loot(&loadout, &remains);

        for list in [INVENTORY, BODY] {
            let offers = offering_wear(&shown, list);
            assert!(
                offers.iter().all(|offered| !offered),
                "{list:?}: {offers:?}"
            );
        }
    }

    #[test]
    fn the_loot_screen_lists_the_body_then_the_inventory() {
        let defs = display_defs();
        let loadout = player(3, 1);

        let shown = loot_lists(&loadout, &full_body(), None, &weapon(), |id| defs.get(id));

        assert_eq!(list_ids(&shown), [BODY, INVENTORY]);
        assert_eq!(shown.back, Some(MenuAction::Back));
    }

    #[test]
    fn a_novice_body_is_headed_novice() {
        let defs = display_defs();
        let loadout = player(3, 1);
        let grades = [
            (Grade::Rookie, "Rookie"),
            (Grade::Novice, "Novice"),
            (Grade::Experienced, "Experienced"),
            (Grade::Veteran, "Veteran"),
            (Grade::Professional, "Professional"),
        ];

        for (grade, header) in grades {
            let shown = loot_lists(&loadout, &full_body(), Some(grade), &weapon(), |id| {
                defs.get(id)
            });

            assert_eq!(titles(&shown), [header, "Inventory"], "{grade:?}");
        }
    }

    #[test]
    fn a_body_without_a_grade_is_headed_body() {
        let defs = display_defs();
        let loadout = player(3, 1);

        let shown = loot_lists(&loadout, &full_body(), None, &weapon(), |id| defs.get(id));

        assert_eq!(titles(&shown), ["Body", "Inventory"]);
    }

    #[test]
    #[should_panic(expected = "is defined in the carry config")]
    fn an_undefined_id_is_a_broken_invariant() {
        let defs = display_defs();
        let loadout = player(3, 1);
        let remains = Remains {
            carried: vec![Item::Other(Piece::new(ItemId::new("mystery")))],
            ..Remains::default()
        };

        let _ = loot_lists(&loadout, &remains, None, &weapon(), |id| defs.get(id));
    }
}
