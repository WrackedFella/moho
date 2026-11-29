//! The character screen's data: each stat the player has, its value and every contribution to
//! it. The screen only shows what the stat layer resolved; it never recomputes a stat.

use std::iter::once;

use moho_ui_shell::{ItemList, ItemLists, ListId, ListLayout};
use searchlight_rules::{Contribution, SourceLabel, Stat, Verb, explain};

use crate::inventory::{label_of, load_header};
use crate::menu::{MenuAction, item_row};
use crate::sim::{CarrySheet, SearchlightSim};

/// The stats the screen lists, top to bottom, with the title of each list and the noun its
/// contribution rows name it by.
const STATS: [(Stat, &str, &str); 3] = [
    (Stat::CarryCapacity, "Carry capacity", "capacity"),
    (Stat::MovementSpeed, "Movement speed", "speed"),
    (Stat::Stamina, "Stamina", "stamina"),
];

/// The screen: one list per stat, led by its value, then one row per contribution in
/// resolution order. Escape is back.
pub fn character_lists(sim: &SearchlightSim) -> ItemLists<MenuAction> {
    let sheet = sim.carry_sheet();
    let lists = STATS
        .iter()
        .zip(0..)
        .map(|(&(stat, title, noun), id)| {
            let contributions = explain(stat, &sheet.contributions);
            let rows = once(value_line(&sheet, stat))
                .chain(
                    contributions
                        .iter()
                        .map(|contribution| contribution_line(noun, contribution, sim)),
                )
                .enumerate()
                .map(|(row, label)| item_row(row, label, None))
                .collect();
            ItemList {
                id: ListId(id),
                title: title.to_owned(),
                layout: ListLayout::Rows,
                rows,
            }
        })
        .collect();
    ItemLists {
        lists,
        back: Some(MenuAction::Back),
    }
}

/// The first row of a stat's list: what it resolved to.
fn value_line(sheet: &CarrySheet, stat: Stat) -> String {
    let value = sheet.stat(stat);
    match stat {
        Stat::CarryCapacity => format!(
            "Carrying {}",
            load_header(sheet.load_kg, value, sheet.thresholds()).text
        ),
        Stat::MovementSpeed => format!("Now ×{value:.2}"),
        Stat::Stamina => format!("Now {value:.1} s"),
    }
}

/// One contribution to the stat called `noun` as a row, such as "Load: speed ×0.70".
///
/// # Panics
/// If an equipment source has no definition in the sim's carry config.
fn contribution_line(noun: &str, contribution: &Contribution, sim: &SearchlightSim) -> String {
    let source = match &contribution.source {
        SourceLabel::Equipment(item) => label_of(|id| sim.item_def(id), item),
        SourceLabel::Load => "Load".to_owned(),
        SourceLabel::Stance => "Stance".to_owned(),
    };
    let change = match contribution.verb {
        Verb::Add(x) => format!("{x:+.2}"),
        Verb::Scale(x) => format!("×{x:.2}"),
        Verb::Cap(x) => format!("capped at {x:.2}"),
    };
    format!("{source}: {noun} {change}")
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use searchlight_rules::{BackpackSpec, ItemClass, ItemDef, ItemId, ItemKind, ItemStat};

    use super::*;
    use crate::test_support::{
        carrying, flat_floor, mag, named, rifle_from, test_config, weighing,
    };

    fn stamina_rows(kg: f32) -> Vec<String> {
        let config = carrying(test_config(rifle_from(mag(30, 5)), vec![]), kg);
        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        let screen = character_lists(&sim);

        let list = screen
            .lists
            .iter()
            .find(|list| list.title == "Stamina")
            .expect("the screen lists stamina");
        list.rows.iter().map(|row| row.label.clone()).collect()
    }

    #[test]
    fn a_no_sprint_load_is_listed_as_capping_stamina_at_zero() {
        let rows = stamina_rows(25.0);

        assert_eq!(rows, ["Now 0.0 s", "Load: stamina capped at 0.00"]);
    }

    #[test]
    fn a_fine_load_does_not_cap_stamina() {
        let rows = stamina_rows(15.0);

        assert_eq!(rows, ["Now 5.0 s"]);
    }

    #[test]
    fn equipment_contributions_read_display_names() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        let pack = ItemDef {
            class: ItemClass::Gear,
            kind: ItemKind::Backpack(BackpackSpec {}),
            stats: vec![ItemStat {
                stat: Stat::CarryCapacity,
                verb: Verb::Add(10.0),
            }],
            ..weighing(0.0)
        };
        let rig = ItemDef {
            class: ItemClass::Gear,
            kind: ItemKind::Rig(crate::test_support::rig_spec(0)),
            stats: vec![ItemStat {
                stat: Stat::CarryCapacity,
                verb: Verb::Add(2.0),
            }],
            ..weighing(0.0)
        };
        let items = &mut config.carry.items;
        items.insert(ItemId::new("pack_cap"), named("Capacity pack", pack));
        items.insert(ItemId::new("test_rig"), named("Padded rig", rig));
        config.loadout = config.loadout.with_backpack(ItemId::new("pack_cap"));
        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        let shown = character_lists(&sim);

        let capacity: Vec<&str> = shown.lists[0]
            .rows
            .iter()
            .map(|row| row.label.as_str())
            .collect();
        assert!(
            capacity.contains(&"Capacity pack: capacity +10.00"),
            "{capacity:?}"
        );
        assert!(
            capacity.contains(&"Padded rig: capacity +2.00"),
            "{capacity:?}"
        );
        assert!(
            capacity
                .iter()
                .all(|row| !row.starts_with("pack_cap") && !row.starts_with("test_rig")),
            "{capacity:?}"
        );
    }
}
