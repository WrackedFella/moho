//! The key bar of the inventory screens: its entries, and the action of a row its first entry runs.

use moho_input::bindings::ActionBindings;
use moho_ui_shell::{ActionTarget, ItemLists, KeyBarEntry, RowAction, RowRef};

use crate::input::SearchlightAction;
use crate::menu::MenuAction;

/// The entries of the inventory screens' key bar: the item entry, labelled as `default_action`
/// and greyed with none, then Close.
pub fn key_bar_entries(
    bindings: &ActionBindings<SearchlightAction>,
    default_action: Option<&RowAction<MenuAction>>,
) -> Vec<KeyBarEntry<MenuAction>> {
    let item = KeyBarEntry {
        bindings: bindings.get(SearchlightAction::Use).to_vec(),
        greyed: default_action.is_none(),
        ..KeyBarEntry::new(
            default_action.map_or("Use", |action| action.label.as_str()),
            MenuAction::UseSelected,
        )
    };
    // Never greyed: a greyed Shift+X would fall through to plain X.
    let quick_move = KeyBarEntry {
        bindings: bindings.get(SearchlightAction::QuickMove).to_vec(),
        hidden: true,
        ..KeyBarEntry::new("Quick move", MenuAction::QuickMove)
    };
    let close = KeyBarEntry {
        bindings: bindings.get(SearchlightAction::Inventory).to_vec(),
        ..KeyBarEntry::new("Close", MenuAction::Back)
    };
    vec![item, quick_move, close]
}

/// The first action of row `row` on `lists` that needs no second row, so the label, the key
/// and the double click agree.
pub fn default_action<'a>(
    lists: &'a ItemLists<MenuAction>,
    row: &RowRef<MenuAction>,
) -> Option<&'a RowAction<MenuAction>> {
    lists
        .lists
        .iter()
        .find(|list| list.id == row.list)?
        .rows
        .iter()
        .find(|shown| shown.item == row.item)?
        .actions
        .iter()
        .find(|action| action.target == ActionTarget::Itself)
}

#[cfg(test)]
mod tests {
    use moho_input::bindings::{Binding, Modifiers};
    use moho_input::key::Key;
    use moho_ui_shell::ActionTarget;

    use super::super::test_fixtures::*;
    use super::super::{INVENTORY, ItemAction, MAGAZINE_SLOTS};
    use super::*;

    fn default_bindings() -> ActionBindings<SearchlightAction> {
        ActionBindings::load(&std::collections::BTreeMap::new()).0
    }

    fn action_labelled(label: &str) -> RowAction<MenuAction> {
        RowAction {
            label: label.to_owned(),
            action: MenuAction::ItemAction(ItemAction::Equip),
            target: ActionTarget::Itself,
        }
    }

    /// The row of `list` on `lists` that offers `wanted`, named as the shell names it.
    fn row_offering(
        lists: &ItemLists<MenuAction>,
        list: moho_ui_shell::ListId,
        wanted: &RowAction<MenuAction>,
    ) -> RowRef<MenuAction> {
        let row = lists
            .lists
            .iter()
            .find(|candidate| candidate.id == list)
            .expect("the list is on the screen")
            .rows
            .iter()
            .find(|row| row.actions.contains(wanted))
            .unwrap_or_else(|| panic!("no row of {list:?} offers {wanted:?}"));
        RowRef {
            item: row.item,
            list,
        }
    }

    #[test]
    fn the_bar_ends_with_close_and_the_inventory_keys() {
        let bindings = default_bindings();

        let entries = key_bar_entries(&bindings, None);

        assert_eq!(
            entries.len(),
            3,
            "the item entry, the hidden Quick move, then Close"
        );
        let close = &entries[2];
        assert_eq!(close.label, "Close");
        assert_eq!(
            close.bindings,
            [Binding::key(Key::Tab), Binding::key(Key::I)]
        );
        assert_eq!(close.action, MenuAction::Back);
        assert!(!close.greyed, "Close is always lit");
        assert!(!close.hidden);
    }

    #[test]
    fn close_follows_a_rebound_inventory_key() {
        let mut bindings = default_bindings();
        bindings.set(SearchlightAction::Inventory, vec![Binding::key(Key::O)]);

        let entries = key_bar_entries(&bindings, None);

        assert_eq!(
            entries.len(),
            3,
            "the item entry, the hidden Quick move, then Close"
        );
        assert_eq!(entries[2].bindings, [Binding::key(Key::O)]);
    }

    #[test]
    fn quick_move_is_hidden_and_never_greyed() {
        let bindings = default_bindings();
        let shift_x = Binding::key(Key::X).with(Modifiers::SHIFT);

        for default in [None, Some(action_labelled("Take"))] {
            let entries = key_bar_entries(&bindings, default.as_ref());

            assert_eq!(entries.len(), 3, "{default:?}");
            let quick_move = &entries[1];
            assert_eq!(quick_move.label, "Quick move", "{default:?}");
            assert_eq!(quick_move.bindings, [shift_x], "{default:?}");
            assert_eq!(quick_move.action, MenuAction::QuickMove, "{default:?}");
            assert!(quick_move.hidden, "{default:?}: the bar does not draw it");
            assert!(
                !quick_move.greyed,
                "{default:?}: greyed, Shift+X would fall through to plain X"
            );
            assert_eq!(entries[0].action, MenuAction::UseSelected, "{default:?}");
            assert_eq!(entries[2].action, MenuAction::Back, "{default:?}");
        }
    }

    #[test]
    fn the_quick_move_entry_follows_a_rebound_key() {
        let mut bindings = default_bindings();
        let ctrl_m = Binding::key(Key::M).with(Modifiers::CTRL);
        bindings.set(SearchlightAction::QuickMove, vec![ctrl_m]);

        let entries = key_bar_entries(&bindings, None);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1].action, MenuAction::QuickMove);
        assert_eq!(entries[1].bindings, [ctrl_m]);
    }

    #[test]
    fn the_first_entry_reads_the_default_actions_label() {
        let mut bindings = default_bindings();
        for label in ["Equip", "Put in a slot", "Take"] {
            let entries = key_bar_entries(&bindings, Some(&action_labelled(label)));

            assert!(!entries.is_empty(), "{label}: the bar has no entries");
            let first = &entries[0];
            assert_eq!(first.label, label);
            assert_eq!(first.bindings, [Binding::key(Key::F)], "{label}");
            assert_eq!(first.action, MenuAction::UseSelected, "{label}");
            assert!(!first.greyed, "{label}: an action to run is lit");
            assert!(!first.hidden, "{label}");
        }

        bindings.set(SearchlightAction::Use, vec![Binding::key(Key::G)]);
        let rebound = key_bar_entries(&bindings, Some(&action_labelled("Take")));

        assert!(!rebound.is_empty(), "the bar has no entries");
        assert_eq!(rebound[0].bindings, [Binding::key(Key::G)]);
    }

    #[test]
    fn without_a_default_action_the_entry_reads_use_and_is_greyed() {
        let bindings = default_bindings();

        let entries = key_bar_entries(&bindings, None);

        assert_eq!(entries.len(), 3, "the entry stays, so Close does not move");
        let first = &entries[0];
        assert_eq!(first.label, "Use");
        assert_eq!(first.bindings, [Binding::key(Key::F)]);
        assert_eq!(first.action, MenuAction::UseSelected);
        assert!(first.greyed);
        assert!(!first.hidden, "dimmed, not hidden");
        assert!(!entries[1].greyed, "Quick move stays lit");
        assert!(!entries[2].greyed, "Close stays lit");
    }

    #[test]
    fn a_row_whose_only_action_needs_a_second_row_has_no_default_action() {
        let shown = gear(&player_with_a_box());
        let in_a_slot = RowRef {
            item: shown.lists[2].rows[0].item,
            list: MAGAZINE_SLOTS,
        };

        let default = default_action(&shown, &in_a_slot);

        assert_eq!(
            actions_of(&shown, MAGAZINE_SLOTS)[0],
            [load_action()],
            "the setup: the slot magazine's only action is Load"
        );
        assert_eq!(default, None);
    }

    #[test]
    fn the_default_action_is_the_first_one_that_needs_no_second_row() {
        let shown = gear(&player_with_a_box());
        let magazine = row_offering(&shown, INVENTORY, &put_action());

        let default = default_action(&shown, &magazine);

        assert_eq!(
            actions_of(&shown, INVENTORY)
                .iter()
                .find(|actions| actions.contains(&put_action())),
            Some(&vec![load_action(), put_action()]),
            "the setup: Load comes first on the magazine's row"
        );
        assert_eq!(default, Some(&put_action()));
    }

    #[test]
    fn a_row_with_no_actions_or_not_on_the_screen_has_no_default_action() {
        let shown = gear(&player_with_a_box());
        let bandage = RowRef {
            item: shown
                .lists
                .iter()
                .find(|list| list.id == INVENTORY)
                .expect("the inventory is on the screen")
                .rows
                .iter()
                .find(|row| row.actions.is_empty())
                .expect("the bandage row has no actions")
                .item,
            list: INVENTORY,
        };
        let elsewhere = RowRef {
            item: bandage.item,
            list: moho_ui_shell::ListId(9),
        };

        assert_eq!(default_action(&shown, &bandage), None);
        assert_eq!(default_action(&shown, &elsewhere), None);
    }
}
