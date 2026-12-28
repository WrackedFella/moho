//! The rows of a list: what each shows and what moving it means, and where a grid places it.

use moho_ui_shell::{
    CornerText, Corners, GridCell, GridPos, ItemList, ListId, ListLayout, ListRow,
};
use searchlight_rules::prelude::*;

use super::names::{Names, Shown};
use super::{BODY, EQUIPMENT, GRID_WIDTH, INVENTORY, MAGAZINE_SLOTS};
use crate::menu::{MenuAction, item_row};

/// The colour of the count in a cell's corner.
const COUNT_COLOR: [u8; 4] = [255, 255, 255, 255];

/// One row before it is drawn: what it shows and what moving it means.
pub(super) struct Entry<'a> {
    shown: Shown<'a>,
    count: Option<u32>,
    pub(super) source: Option<Source>,
    /// Where the row sits on a grid; `None` on a row list.
    cell: Option<GridCell>,
    pub(super) magazine: bool,
    /// Whether the row is a weapon, which Equip puts in a slot.
    pub(super) weapon: bool,
}

impl<'a> Entry<'a> {
    fn new(shown: Shown<'a>, count: Option<u32>, source: Option<Source>) -> Self {
        Self {
            shown,
            count,
            source,
            cell: None,
            magazine: false,
            weapon: false,
        }
    }

    fn of_item(item: &'a Item, source: Source) -> Self {
        let shown = |shown, count| Self::new(shown, count, Some(source));
        match item {
            Item::Weapon(gun) => Self {
                weapon: true,
                ..shown(Shown::Weapon(gun.item()), None)
            },
            Item::Magazine(magazine) => Self::of_magazine(magazine, source),
            Item::AmmoBox(held) => shown(Shown::Box(held.round()), Some(held.count())),
            Item::Rig(piece) | Item::Other(piece) => shown(Shown::Item(&piece.id), None),
        }
    }

    fn of_magazine(magazine: &'a Magazine, source: Source) -> Self {
        Self {
            magazine: true,
            ..Self::new(
                Shown::Item(magazine.item()),
                Some(magazine.rounds()),
                Some(source),
            )
        }
    }
}

/// `rows` in the order [`arrange`] reads them on a grid [`GRID_WIDTH`] wide, each with its cell
/// and its count in the cell's bottom-right corner.
///
/// # Panics
/// If `names` has no definition of an item in `rows`.
fn arranged<'a>(rows: Vec<Entry<'a>>, names: &Names<'_, '_>) -> Vec<Entry<'a>> {
    let items: Vec<GridItem> = rows
        .iter()
        .map(|entry| names.grid_item(&entry.shown))
        .collect();
    let mut rows: Vec<Option<Entry<'a>>> = rows.into_iter().map(Some).collect();
    arrange(&items, GRID_WIDTH)
        .into_iter()
        .map(|placed| {
            let mut entry = rows[placed.index]
                .take()
                .expect("arrange places each item once");
            let size = items[placed.index].size;
            entry.cell = Some(GridCell {
                at: GridPos {
                    column: placed.column,
                    row: placed.row,
                },
                width: u16::from(size.width).min(GRID_WIDTH),
                height: u16::from(size.height),
            });
            entry
        })
        .collect()
}

/// The rows of list `list` in order, the grids' arranged; none for an unknown list or the
/// body's without a body.
///
/// # Panics
/// If `names` has no definition of an item on a grid.
pub(super) fn entries<'a>(
    list: ListId,
    loadout: &'a Loadout,
    body: Option<&'a Remains>,
    names: &Names<'_, '_>,
) -> Vec<Entry<'a>> {
    match list {
        EQUIPMENT => std::iter::once(Entry::new(Shown::Item(loadout.rig().item()), None, None))
            .chain(
                loadout
                    .backpack()
                    .map(|backpack| Entry::new(Shown::Item(backpack), None, None)),
            )
            .collect(),
        MAGAZINE_SLOTS => loadout
            .rig()
            .slots()
            .iter()
            .enumerate()
            .map(|(slot, held)| match held {
                Some(magazine) => Entry::of_magazine(magazine, Source::MagazineSlot(slot)),
                None => Entry::new(
                    Shown::FreeSlot(
                        loadout
                            .rig()
                            .slot_kind(slot)
                            .expect("every slot index of a rig has a kind"),
                    ),
                    None,
                    Some(Source::MagazineSlot(slot)),
                ),
            })
            .collect(),
        INVENTORY => arranged(
            loadout
                .inventory()
                .iter()
                .enumerate()
                .map(|(index, item)| Entry::of_item(item, Source::Inventory(index)))
                .collect(),
            names,
        ),
        BODY => arranged(body.map(body_entries).unwrap_or_default(), names),
        _ => Vec::new(),
    }
}

fn body_entries(body: &Remains) -> Vec<Entry<'_>> {
    let mut rows = Vec::new();
    if let Some(rig) = &body.rig {
        rows.push(Entry::new(
            Shown::Item(rig.item()),
            None,
            Some(Source::BodyRig),
        ));
        for (slot, held) in rig.slots().iter().enumerate() {
            if let Some(magazine) = held {
                rows.push(Entry::of_magazine(magazine, Source::BodyMagazineSlot(slot)));
            }
        }
    }
    if let Some(backpack) = &body.backpack {
        rows.push(Entry::new(
            Shown::Item(&backpack.id),
            None,
            Some(Source::BodyBackpack),
        ));
    }
    rows.extend(
        body.carried
            .iter()
            .enumerate()
            .map(|(index, item)| Entry::of_item(item, Source::BodyCarried(index))),
    );
    rows
}

/// List `id` as the shell draws it, with the entries its rows were built from.
pub(super) fn list<'a>(
    id: ListId,
    title: &str,
    loadout: &'a Loadout,
    body: Option<&'a Remains>,
    names: &Names<'_, '_>,
) -> (ItemList<MenuAction>, Vec<Entry<'a>>) {
    let rows = entries(id, loadout, body, names);
    let shown = rows
        .iter()
        .enumerate()
        .map(|(row, entry)| ListRow {
            cell: entry.cell,
            corners: entry.cell.map_or_else(Corners::default, |_| Corners {
                bottom_right: entry.count.map(|count| CornerText {
                    text: count.to_string(),
                    color: COUNT_COLOR,
                }),
                ..Corners::default()
            }),
            ..item_row(row, names.label(&entry.shown), entry.count)
        })
        .collect();
    let layout = match id {
        INVENTORY | BODY => ListLayout::Grid {
            width: GRID_WIDTH,
            empty_rows: 1,
        },
        _ => ListLayout::Rows,
    };
    let list = ItemList {
        id,
        header: title.into(),
        layout,
        rows: shown,
    };
    (list, rows)
}

/// The row of `list` that sits on the cell or in the slot `at`: a multi-cell row covers all its
/// cells, and where rows overlap the later one wins, as the shell's own hit test does.
#[must_use]
pub fn occupant_at(list: &ItemList<MenuAction>, at: moho_ui_shell::Place) -> Option<usize> {
    use moho_ui_shell::Place as Spot;
    list.rows.iter().rposition(|row| match at {
        Spot::Slot(slot) => row.slot == Some(slot),
        Spot::Cell(pos) => row.cell.is_some_and(|cell| {
            let inside = |start: u16, size: u16, coord: u16| {
                coord >= start && u32::from(coord) < u32::from(start) + u32::from(size.max(1))
            };
            inside(cell.at.column, cell.width, pos.column)
                && inside(cell.at.row, cell.height, pos.row)
        }),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::*;
    use super::*;
    use crate::inventory::{loot_lists, source_of};
    use crate::test_support::{mag, rifle_from, test_items};
    use moho_ui_shell::ItemLists;

    fn list_of(lists: &ItemLists<MenuAction>, list: ListId) -> &ItemList<MenuAction> {
        lists
            .lists
            .iter()
            .find(|candidate| candidate.id == list)
            .unwrap_or_else(|| panic!("no list {list:?} on the screen"))
    }

    /// Each row's cell of `list` as (column, row, width, height); `None` for a row without one.
    fn cells(lists: &ItemLists<MenuAction>, list: ListId) -> Vec<Option<(u16, u16, u16, u16)>> {
        list_of(lists, list)
            .rows
            .iter()
            .map(|row| {
                row.cell
                    .as_ref()
                    .map(|cell| (cell.at.column, cell.at.row, cell.width, cell.height))
            })
            .collect()
    }

    fn corners_of(lists: &ItemLists<MenuAction>, list: ListId) -> Vec<moho_ui_shell::Corners> {
        list_of(lists, list)
            .rows
            .iter()
            .map(|row| {
                assert!(row.cell.is_some(), "row {:?} has no cell", row.label);
                row.corners.clone()
            })
            .collect()
    }

    fn grid_of_eight() -> ListLayout {
        ListLayout::Grid {
            width: 8,
            empty_rows: 1,
        }
    }

    fn loot_with(loadout: &Loadout, body: &Remains, defs: &Defs) -> ItemLists<MenuAction> {
        loot_lists(loadout, body, None, &weapon(), |id| defs.get(id))
    }

    #[test]
    fn empty_grids_are_grids_with_no_cells_on_both_screens() {
        let defs = test_items();
        let loadout = player(3, 0).with_inventory(Vec::new());

        let gear = gear_with(&loadout, &defs);
        let loot = loot_with(&loadout, &Remains::default(), &defs);

        for (shown, list) in [(&gear, INVENTORY), (&loot, INVENTORY), (&loot, BODY)] {
            assert_eq!(list_of(shown, list).layout, grid_of_eight(), "{list:?}");
            assert!(list_of(shown, list).rows.is_empty(), "{list:?}");
        }
    }

    #[test]
    fn a_hundred_inventory_items_each_have_a_cell_in_rows_zero_to_twelve() {
        let defs = test_items();
        let loadout = player(3, 0).with_inventory(vec![bandage(); 100]);

        let shown = gear_with(&loadout, &defs);

        let cells: Vec<(u16, u16, u16, u16)> = cells(&shown, INVENTORY)
            .into_iter()
            .map(|cell| cell.expect("every item has a cell"))
            .collect();
        assert_eq!(cells.len(), 100);
        let mut spots: Vec<(u16, u16)> = cells.iter().map(|c| (c.0, c.1)).collect();
        spots.sort_unstable();
        spots.dedup();
        assert_eq!(spots.len(), 100, "no two cells overlap");
        assert_eq!(cells.iter().map(|c| c.1).max(), Some(12));
    }

    #[test]
    fn a_rifle_four_by_two_is_one_cell_four_by_two_labelled_with_its_name() {
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(
            &mut defs,
            "test_rifle",
            "Service rifle",
            (4, 2),
            ItemClass::Weapon,
        );
        let loadout = player(3, 0).with_inventory(vec![Item::Weapon(rifle_from(mag(30, 30)))]);

        let shown = gear_with(&loadout, &defs);

        let inventory = list_of(&shown, INVENTORY);
        assert_eq!(inventory.layout, grid_of_eight());
        assert_eq!(inventory.rows.len(), 1);
        assert_eq!(inventory.rows[0].label, "Service rifle");
        assert_eq!(
            inventory.rows[0].cell,
            Some(moho_ui_shell::GridCell {
                at: moho_ui_shell::GridPos { column: 0, row: 0 },
                width: 4,
                height: 2,
            })
        );
    }

    #[test]
    fn every_inventory_item_has_a_cell_however_many() {
        let defs = test_items();
        let many = || vec![bandage(); 30];
        let loadout = player(3, 0).with_inventory(many());
        let remains = Remains {
            carried: many(),
            ..Remains::default()
        };
        let in_reading_order: Vec<_> = (0..30_u16).map(|at| Some((at % 8, at / 8, 1, 1))).collect();

        let gear = gear_with(&loadout, &defs);
        let loot = loot_with(&loadout, &remains, &defs);

        assert_eq!(cells(&gear, INVENTORY), in_reading_order);
        assert_eq!(cells(&loot, INVENTORY), in_reading_order);
        assert_eq!(cells(&loot, BODY), in_reading_order);
    }

    #[test]
    fn a_backpack_taken_from_a_body_is_first_in_the_inventory_grid() {
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(
            &mut defs,
            "backpack_small",
            "Backpack",
            (2, 2),
            ItemClass::Gear,
        );
        shape(
            &mut defs,
            "bandage",
            "Bandage",
            (1, 1),
            ItemClass::Consumable,
        );
        let mut loadout = player(3, 0);
        let mut remains = Remains {
            backpack: Some(Piece::new(ItemId::new("backpack_small"))),
            ..Remains::default()
        };
        let before = gear_with(&loadout, &defs);
        let on_the_body = source_of(BODY, 0, &loadout, Some(&remains), &weapon(), |id| {
            defs.get(id)
        });
        assert_eq!(labels(&before, INVENTORY), ["Bandage"]);
        assert_eq!(on_the_body, Some(Source::BodyBackpack));

        loadout
            .move_item(Some(&mut remains), Source::BodyBackpack, Place::Inventory)
            .expect("a backpack moves from a body to the inventory");
        let after = gear_with(&loadout, &defs);

        assert_eq!(labels(&after, INVENTORY), ["Backpack", "Bandage"]);
        assert_eq!(
            cells(&after, INVENTORY),
            [Some((0, 0, 2, 2)), Some((2, 0, 1, 1))]
        );
        assert_eq!(
            source_of(INVENTORY, 0, &loadout, None, &weapon(), |id| defs.get(id)),
            Some(Source::Inventory(1)),
            "the taken backpack is last in the loadout, first on the grid"
        );
    }

    #[test]
    fn the_loot_screens_body_and_inventory_are_grids_of_width_eight() {
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(&mut defs, "test_mag", "Magazine", (1, 2), ItemClass::Gear);
        shape(
            &mut defs,
            "bandage",
            "Bandage",
            (1, 1),
            ItemClass::Consumable,
        );
        let loadout = player(3, 0).with_inventory(vec![bandage(), Item::Magazine(mag(30, 30))]);
        let remains = Remains {
            carried: vec![
                Item::Magazine(mag(30, 30)),
                bandage(),
                Item::Magazine(mag(30, 30)),
            ],
            ..Remains::default()
        };

        let shown = loot_with(&loadout, &remains, &defs);

        assert_eq!(list_ids(&shown), [BODY, INVENTORY]);
        assert_eq!(titles(&shown), ["Body", "Inventory"]);
        assert_eq!(list_of(&shown, BODY).layout, grid_of_eight());
        assert_eq!(list_of(&shown, INVENTORY).layout, grid_of_eight());
        assert_eq!(labels(&shown, BODY), ["Magazine", "Magazine", "Bandage"]);
        assert_eq!(
            cells(&shown, BODY),
            [Some((0, 0, 1, 2)), Some((1, 0, 1, 2)), Some((2, 0, 1, 1))]
        );
        assert_eq!(labels(&shown, INVENTORY), ["Magazine", "Bandage"]);
        assert_eq!(
            cells(&shown, INVENTORY),
            [Some((0, 0, 1, 2)), Some((1, 0, 1, 1))]
        );
    }

    #[test]
    fn each_arranged_row_maps_to_the_source_it_shows() {
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(&mut defs, "test_mag", "Magazine", (1, 2), ItemClass::Gear);
        shape(&mut defs, "body_rig", "Rig", (3, 2), ItemClass::Gear);
        shape(
            &mut defs,
            "backpack_small",
            "Backpack",
            (2, 2),
            ItemClass::Gear,
        );
        shape(
            &mut defs,
            "bandage",
            "Bandage",
            (1, 1),
            ItemClass::Consumable,
        );
        shape(&mut defs, "rag", "Rag", (1, 1), ItemClass::Tool);
        let loadout = player(3, 0).with_inventory(vec![
            bandage(),
            Item::Magazine(mag(30, 30)),
            Item::Other(Piece::new(ItemId::new("rag"))),
        ]);
        let remains = full_body();

        let shown = loot_with(&loadout, &remains, &defs);

        assert_eq!(labels(&shown, INVENTORY), ["Magazine", "Bandage", "Rag"]);
        assert_eq!(
            sources_with(&defs, &shown, INVENTORY, &loadout, Some(&remains)),
            [
                Some(Source::Inventory(1)),
                Some(Source::Inventory(0)),
                Some(Source::Inventory(2)),
            ]
        );
        assert_eq!(
            labels(&shown, BODY),
            ["Rig", "Backpack", "Magazine", "Magazine", "Bandage", "Rag"]
        );
        assert_eq!(
            sources_with(&defs, &shown, BODY, &loadout, Some(&remains)),
            [
                Some(Source::BodyRig),
                Some(Source::BodyBackpack),
                Some(Source::BodyMagazineSlot(0)),
                Some(Source::BodyMagazineSlot(2)),
                Some(Source::BodyCarried(0)),
                Some(Source::BodyCarried(1)),
            ]
        );
        assert_eq!(
            cells(&shown, BODY),
            [
                Some((0, 0, 3, 2)),
                Some((3, 0, 2, 2)),
                Some((5, 0, 1, 2)),
                Some((6, 0, 1, 2)),
                Some((7, 0, 1, 1)),
                Some((7, 1, 1, 1)),
            ]
        );
    }

    #[test]
    fn equipment_and_magazine_slots_stay_row_lists() {
        let loadout = player(3, 1);

        let shown = gear(&loadout);

        assert_eq!(list_of(&shown, EQUIPMENT).layout, ListLayout::Rows);
        assert_eq!(list_of(&shown, MAGAZINE_SLOTS).layout, ListLayout::Rows);
        assert_eq!(list_of(&shown, INVENTORY).layout, grid_of_eight());
        assert_eq!(cells(&shown, EQUIPMENT), [None, None]);
        assert_eq!(cells(&shown, MAGAZINE_SLOTS), [None, None, None]);
    }

    #[test]
    fn the_rows_come_in_reading_order_not_placement_order() {
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(&mut defs, "backpack_small", "Big", (5, 2), ItemClass::Gear);
        shape(&mut defs, "backpack_large", "Wide", (4, 1), ItemClass::Gear);
        shape(&mut defs, "bandage", "Small", (1, 1), ItemClass::Tool);
        let loadout = player(3, 0).with_inventory(vec![
            Item::Other(Piece::new(ItemId::new("backpack_large"))),
            bandage(),
            Item::Other(Piece::new(ItemId::new("backpack_small"))),
        ]);

        let shown = gear_with(&loadout, &defs);

        assert_eq!(labels(&shown, INVENTORY), ["Big", "Small", "Wide"]);
        assert_eq!(
            cells(&shown, INVENTORY),
            [Some((0, 0, 5, 2)), Some((5, 0, 1, 1)), Some((0, 2, 4, 1))],
            "the wide item was placed second but sits below the small one"
        );
        assert_eq!(
            sources_with(&defs, &shown, INVENTORY, &loadout, None),
            [
                Some(Source::Inventory(2)),
                Some(Source::Inventory(1)),
                Some(Source::Inventory(0)),
            ]
        );
    }

    #[test]
    fn a_magazines_rounds_read_in_its_bottom_right_corner() {
        use moho_ui_shell::{CornerText, Corners};
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(&mut defs, "test_mag", "Magazine", (1, 2), ItemClass::Gear);
        let loadout = player(3, 0).with_inventory(vec![
            Item::Magazine(mag(30, 12)),
            crate::test_support::ammo_box("test_round", 10),
            bandage(),
        ]);
        let remains = Remains {
            carried: vec![Item::Magazine(mag(30, 12))],
            ..Remains::default()
        };
        let white = |count: &str| Corners {
            bottom_right: Some(CornerText {
                text: count.to_owned(),
                color: [255, 255, 255, 255],
            }),
            ..Corners::default()
        };

        let gear = gear_with(&loadout, &defs);
        let loot = loot_with(&loadout, &remains, &defs);

        assert_eq!(
            labels(&gear, INVENTORY),
            ["Magazine", "bandage", "test_round box"]
        );
        assert_eq!(
            corners_of(&gear, INVENTORY),
            [white("12"), Corners::default(), white("10")]
        );
        assert_eq!(corners_of(&loot, BODY), [white("12")]);
    }
}
