//! The inventory screen's data: the lists the shell draws, built from what the sim holds. The
//! screen only shows and asks; the sim owns the items and applies every move.

use moho_ui_shell::{
    ActionTarget, CornerText, Corners, GridCell, GridPos, ItemList, ItemLists, ListId, ListLayout,
    ListRow, RowAction,
};
use searchlight_rules::prelude::*;

use crate::input::InventoryCommand;
use crate::menu::{MenuAction, item_row};

/// `text` with its first letter in upper case.
fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// The label of a free magazine slot of kind `kind`, such as "Rifle slot · Empty".
fn free_slot_label(kind: &SlotKind) -> String {
    format!("{} slot · Empty", capitalised(kind.as_str()))
}

/// The display name of item `id`, the one name lookup every screen uses.
///
/// # Panics
/// If `lookup` has no definition of `id`: the loader defines every item a screen can show.
pub(crate) fn label_of<'a>(lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>, id: &ItemId) -> String {
    defined(lookup, id).name.clone()
}

/// The definition of item `id`.
///
/// # Panics
/// If `lookup` has no definition of `id`: the loader defines every item a screen can show.
fn defined<'a>(lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>, id: &ItemId) -> &'a ItemDef {
    lookup(id).unwrap_or_else(|| {
        panic!("every item on a screen is defined in the carry config; {id} is not")
    })
}

/// Cells across the inventory and a container on every screen.
pub(crate) const GRID_WIDTH: u16 = 8;

/// The colour of the count in a cell's corner.
const COUNT_COLOR: [u8; 4] = [255, 255, 255, 255];

/// What a row shows, before a name is looked up for it.
enum Shown<'a> {
    Item(&'a ItemId),
    /// An ammo box of the round.
    Box(&'a ItemId),
    /// A weapon, by its own item when it has one.
    Weapon(Option<&'a ItemId>),
    FreeSlot(&'a SlotKind),
}

/// How rows read: the item id of the rifle an [`Item::Weapon`] row stands for, and the
/// definitions the display names come from.
struct Names<'n, 'd> {
    weapon: &'n ItemId,
    lookup: &'n dyn Fn(&ItemId) -> Option<&'d ItemDef>,
}

impl<'n, 'd> Names<'n, 'd> {
    fn new(weapon: &'n ItemId, lookup: &'n impl Fn(&ItemId) -> Option<&'d ItemDef>) -> Self {
        Self { weapon, lookup }
    }

    fn label(&self, shown: &Shown<'_>) -> String {
        match shown {
            Shown::Item(id) => label_of(self.lookup, id),
            Shown::Box(round) => format!("{} box", label_of(self.lookup, round)),
            // A weapon whose own item has no definition reads as the screen's weapon item.
            Shown::Weapon(item) => match item.filter(|item| (self.lookup)(item).is_some()) {
                Some(own) => label_of(self.lookup, own),
                None => label_of(self.lookup, self.weapon),
            },
            Shown::FreeSlot(kind) => free_slot_label(kind),
        }
    }

    fn item(&self, id: &ItemId) -> String {
        self.label(&Shown::Item(id))
    }

    /// What the arrangement reads of `shown`: its definition's size and class, its label as name.
    ///
    /// # Panics
    /// If `shown` is a free slot, which no grid holds, or its item has no definition.
    fn grid_item(&self, shown: &Shown<'_>) -> GridItem {
        let id = match shown {
            Shown::Item(id) | Shown::Box(id) => id,
            // A weapon whose own item has no definition is read as the screen's weapon item.
            Shown::Weapon(item) => item
                .filter(|item| (self.lookup)(item).is_some())
                .unwrap_or(self.weapon),
            Shown::FreeSlot(_) => unreachable!("a free slot is never on a grid"),
        };
        let def = defined(self.lookup, id);
        GridItem {
            size: def.size,
            class: def.class,
            name: self.label(shown),
        }
    }
}

/// The worn rig and backpack; nothing in it moves.
pub const EQUIPMENT: ListId = ListId(0);
/// The magazines in the rig's slots.
pub const MAGAZINE_SLOTS: ListId = ListId(1);
/// Everything carried that is not held, worn or in a slot.
pub const INVENTORY: ListId = ListId(2);
/// The body being looted.
pub const BODY: ListId = ListId(3);
/// The weapons worn in the primary, secondary and sidearm slots, the held one marked; a
/// magazine dropped on any row reloads the held weapon.
pub const WEAPONS: ListId = ListId(4);
/// Alias of [`WEAPONS`] for tests.
#[cfg(test)]
pub const HANDS: ListId = WEAPONS;

/// The status line for a move onto the hands of anything but a magazine that fits the weapon in hand.
pub const NOT_A_MAGAZINE_FOR_THIS_WEAPON: &str = "Not a magazine for this weapon";
/// The status line for a pick on a row that is not a magazine.
pub const PICK_A_MAGAZINE: &str = "Pick a magazine";
/// The status line for a Put in a slot with no free slot of the magazine's kind, and for an
/// Equip with no free slot of the weapon's kind.
pub const NO_FREE_SLOT: &str = "No free slot";
/// The status line for an Equip on a row that is not a weapon.
pub const PICK_A_WEAPON: &str = "Pick a weapon";
/// The status line when a pick on the body list is made after the body moved out of reach.
pub const OUT_OF_REACH: &str = "Body out of reach";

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
/// Weapons list's row of the weapon in hand then ends in "Reloading".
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
                label: "Wear".to_owned(),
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
    }
}

/// The Weapons list: a row per slot, the weapon worn there by its own item and magazine, or the
/// empty slot; the one in hand is marked "In hand", and "Reloading" while `reloading`.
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
                    format!(
                        "{title} · {} · Magazine {}/{}{}{}",
                        names.label(&Shown::Weapon(gun.item())),
                        gun.magazine().rounds(),
                        gun.magazine().capacity(),
                        if held { " · In hand" } else { "" },
                        if held && reloading {
                            " · Reloading"
                        } else {
                            ""
                        }
                    )
                }
            };
            item_row(row, label, None)
        })
        .collect();
    ItemList {
        id: WEAPONS,
        title: "Weapons".to_owned(),
        layout: ListLayout::Rows,
        rows,
    }
}

/// Gives each weapon row of `list`, whose rows `rows` were built from, [`ItemAction::Equip`].
fn mark_weapons(list: &mut ItemList<MenuAction>, rows: &[Entry<'_>]) {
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
struct Offers {
    /// `Load` from an ammo box.
    load: bool,
    /// Put in a slot.
    put: bool,
}

/// Gives each magazine row of `list`, whose rows `rows` were built from, the actions `offers`
/// names, `Load` first; for the magazine at `loading`, the "Loading" label stands in for `Load`.
fn mark_magazines(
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

/// The loot screen, left to right: one container's flat contents under its header, then the
/// player's flat inventory. This is the shape every container takes; today the only one is a
/// dead enemy's body, whose list shows its rig, the magazines in the rig (not its free slots),
/// its backpack, then its carried items. The header is the body's `grade`, capitalised, or
/// "Body" when it had none. Rows read display names as on [`gear_lists`].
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
    ItemLists {
        lists: vec![body, inventory],
        back: Some(MenuAction::Back),
        bar: Vec::new(),
    }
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

/// The load line above the inventory: carried kilograms against capacity, and where each
/// threshold falls on that scale.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadHeader {
    /// "20.0 of 30.0 kg".
    pub text: String,
    /// The load in kilograms at which the player is slowed, cannot sprint and cannot move.
    pub marks: [f32; 3],
    /// The marks as a line, "slowed 18.0 · no sprint 24.0 · cannot move 30.0".
    pub marks_text: String,
}

/// The header for `load_kg` carried against `capacity_kg`, with the marks of `thresholds`.
pub fn load_header(load_kg: f32, capacity_kg: f32, thresholds: &LoadThresholds) -> LoadHeader {
    let marks = [
        thresholds.slowed * capacity_kg,
        thresholds.no_sprint * capacity_kg,
        thresholds.cannot_move * capacity_kg,
    ];
    let [slowed, no_sprint, cannot_move] = marks;
    LoadHeader {
        text: format!("{load_kg:.1} of {capacity_kg:.1} kg"),
        marks,
        marks_text: format!(
            "slowed {slowed:.1} · no sprint {no_sprint:.1} · cannot move {cannot_move:.1}"
        ),
    }
}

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
}

/// One row before it is drawn: what it shows and what moving it means.
struct Entry<'a> {
    shown: Shown<'a>,
    count: Option<u32>,
    source: Option<Source>,
    /// Where the row sits on a grid; `None` on a row list.
    cell: Option<GridCell>,
    magazine: bool,
    /// Whether the row is a weapon, which Equip puts in a slot.
    weapon: bool,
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
            Item::Rig(id) | Item::Other(id) => shown(Shown::Item(id), None),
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
fn entries<'a>(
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
            Shown::Item(backpack),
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
fn list<'a>(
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
        INVENTORY | BODY => ListLayout::Grid { width: GRID_WIDTH },
        _ => ListLayout::Rows,
    };
    let list = ItemList {
        id,
        title: title.to_owned(),
        layout,
        rows: shown,
    };
    (list, rows)
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::test_support::{mag, rifle_from, rig_spec, test_items};

    fn bandage() -> Item {
        Item::Other(ItemId::new("bandage"))
    }

    fn weapon() -> ItemId {
        ItemId::new("test_rifle")
    }

    /// The gear screen over `loadout`, every id defined and named after itself.
    fn gear(loadout: &Loadout) -> ItemLists<MenuAction> {
        let defs = test_items();
        gear_lists(loadout, &weapon(), |id| defs.get(id))
    }

    /// [`gear`] while `loading` is being loaded.
    fn gear_loading(loadout: &Loadout, loading: Option<Source>) -> ItemLists<MenuAction> {
        let defs = test_items();
        gear_lists_loading(loadout, &weapon(), |id| defs.get(id), loading)
    }

    /// The loot screen over `container`, every id defined and named after itself.
    fn loot(loadout: &Loadout, container: &Remains) -> ItemLists<MenuAction> {
        let defs = test_items();
        loot_lists(loadout, container, None, &weapon(), |id| defs.get(id))
    }

    fn rig_with(slots: u32, held: usize) -> Rig {
        let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(slots));
        for _ in 0..held {
            rig.stow(mag(30, 30)).expect("the rig has a free slot");
        }
        rig
    }

    /// A player with `held` magazines in a rig of `slots`, a small backpack and a bandage.
    fn player(slots: u32, held: usize) -> Loadout {
        let rig = rig_with(slots, held);
        Loadout::new(rifle_from(mag(30, 30)), rig)
            .with_backpack(ItemId::new("backpack_small"))
            .with_inventory(vec![bandage()])
    }

    fn two_magazines() -> Remains {
        Remains {
            carried: vec![Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 30))],
            ..Remains::default()
        }
    }

    fn titles(lists: &ItemLists<MenuAction>) -> Vec<&str> {
        lists.lists.iter().map(|list| list.title.as_str()).collect()
    }

    fn labels(lists: &ItemLists<MenuAction>, list: ListId) -> Vec<&str> {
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

    fn list_ids(lists: &ItemLists<MenuAction>) -> Vec<ListId> {
        lists.lists.iter().map(|list| list.id).collect()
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
            in_hand[0].ends_with("Magazine 14/30 · In hand"),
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

    /// A player whose rig has magazines in slots 1 and 3 of 4, and two items in the inventory.
    fn sparse_player() -> Loadout {
        let rig = Rig::from_slots(
            ItemId::new("test_rig"),
            &rig_spec(4),
            vec![None, Some(mag(30, 30)), None, Some(mag(30, 30))],
        )
        .expect("four slots for a four-slot spec");
        Loadout::new(rifle_from(mag(30, 30)), rig)
            .with_backpack(ItemId::new("backpack_small"))
            .with_inventory(vec![bandage(), Item::Other(ItemId::new("rag"))])
    }

    /// A body wearing a rig with magazines in slots 0 and 2 of 3, a backpack, and two items.
    fn full_body() -> Remains {
        Remains {
            rig: Some(
                Rig::from_slots(
                    ItemId::new("body_rig"),
                    &rig_spec(3),
                    vec![Some(mag(30, 30)), None, Some(mag(30, 30))],
                )
                .expect("three slots for a three-slot spec"),
            ),
            backpack: Some(ItemId::new("backpack_small")),
            carried: vec![bandage(), Item::Other(ItemId::new("rag"))],
        }
    }

    fn sources(
        shown: &ItemLists<MenuAction>,
        list: ListId,
        loadout: &Loadout,
        body: Option<&Remains>,
    ) -> Vec<Option<Source>> {
        sources_with(&test_items(), shown, list, loadout, body)
    }

    /// [`sources`] with the item definitions `defs`.
    fn sources_with(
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

    #[test]
    fn the_body_grid_shows_rig_magazines_backpack_and_carried_by_arranged_order() {
        let loadout = player(3, 0);
        let remains = Remains {
            rig: Some(rig_with(2, 1)),
            backpack: Some(ItemId::new("backpack_small")),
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
    fn a_free_slot_label_capitalises_any_kind_without_panicking() {
        let label = |kind: &str| free_slot_label(&SlotKind::new(kind));

        assert_eq!(label("pistol"), "Pistol slot · Empty");
        assert_eq!(label("écu"), "Écu slot · Empty");
        assert_eq!(label("ß"), "SS slot · Empty");
        assert_eq!(label(""), " slot · Empty");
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
weapon = { slot = "long_gun", draw_ticks = 0, well = "rifle", fire = "semi_auto", cooldown_ticks = 6, reload_ticks = 120, charge_ticks = 30, muzzle = { side = 0.10, down = 0.29, forward = 0.87 } }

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

    const THRESHOLDS: LoadThresholds = LoadThresholds {
        slowed: 0.6,
        no_sprint: 0.8,
        cannot_move: 1.0,
    };

    #[test]
    fn the_header_reads_20_of_30_kg_with_three_marks() {
        let header = load_header(20.0, 30.0, &THRESHOLDS);

        assert_eq!(header.text, "20.0 of 30.0 kg");
        assert_eq!(header.marks, [18.0, 24.0, 30.0]);
    }

    fn gear_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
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

    fn wear_action() -> moho_ui_shell::RowAction<MenuAction> {
        moho_ui_shell::RowAction {
            label: "Wear".to_owned(),
            action: MenuAction::ItemAction(ItemAction::Wear),
            target: moho_ui_shell::ActionTarget::Itself,
        }
    }

    fn actions_of(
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
    fn offering_wear(lists: &ItemLists<MenuAction>, list: ListId) -> Vec<bool> {
        actions_of(lists, list)
            .iter()
            .map(|actions| actions.contains(&wear_action()))
            .collect()
    }

    /// A player whose inventory holds a bandage, a 5-slot rig, a large backpack and a rag.
    fn player_with_spare_gear() -> Loadout {
        player(3, 1).with_inventory(vec![
            bandage(),
            Item::Rig(ItemId::new("rig_assault")),
            Item::Other(ItemId::new("backpack_large")),
            Item::Other(ItemId::new("rag")),
        ])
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
            Item::Rig(ItemId::new("rig_unknown")),
            Item::Other(ItemId::new("backpack_unknown")),
            Item::Other(ItemId::new("rig_assault")),
            Item::Other(ItemId::new("backpack_large")),
        ]);

        let shown = gear_lists(&loadout, &weapon(), |id| defs.get(id));

        assert_eq!(
            actions_of(&shown, INVENTORY),
            [vec![wear_action()], vec![], vec![], vec![]],
            "an unknown rig, an unknown backpack and a rig carried as a plain item offer none"
        );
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

    /// Definitions for every id the display-name tests show, each named unlike its id.
    fn display_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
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
            Item::Rig(ItemId::new("body_rig")),
            bandage(),
        ]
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
    fn an_undefined_id_is_a_broken_invariant() {
        let defs = display_defs();
        let loadout = player(3, 1);
        let remains = Remains {
            carried: vec![Item::Other(ItemId::new("mystery"))],
            ..Remains::default()
        };

        let _ = loot_lists(&loadout, &remains, None, &weapon(), |id| defs.get(id));
    }

    #[test]
    #[should_panic(expected = "is defined in the carry config")]
    fn an_undefined_weapon_id_is_a_broken_invariant() {
        let defs = display_defs();
        let loadout = player(3, 1).with_inventory(vec![Item::Weapon(rifle_from(mag(30, 30)))]);

        let _ = gear_lists(&loadout, &ItemId::new("no_such_rifle"), |id| defs.get(id));
    }

    #[test]
    fn the_marks_move_with_the_capacity_and_the_text_rounds_to_a_tenth() {
        let header = load_header(19.96, 40.0, &THRESHOLDS);

        assert_eq!(header.text, "20.0 of 40.0 kg");
        assert_eq!(header.marks, [24.0, 32.0, 40.0]);
    }

    fn load_action() -> moho_ui_shell::RowAction<MenuAction> {
        moho_ui_shell::RowAction {
            label: "Load".to_owned(),
            action: MenuAction::ItemAction(ItemAction::Load),
            target: moho_ui_shell::ActionTarget::AnotherRow,
        }
    }

    /// A player with a 17-round magazine in the first of two rig slots, and in the inventory a
    /// 17-round magazine, a bandage and a box of 10 `test_round`.
    fn player_with_a_box() -> Loadout {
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
            [vec![put_action()], vec![put_action()]]
        );
    }

    fn put_action() -> moho_ui_shell::RowAction<MenuAction> {
        moho_ui_shell::RowAction {
            label: "Put in a slot".to_owned(),
            action: MenuAction::ItemAction(ItemAction::PutInSlot),
            target: moho_ui_shell::ActionTarget::Itself,
        }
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

    type Defs = std::collections::BTreeMap<ItemId, ItemDef>;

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

    /// `defs` with item `id` shown as `name`, `width` by `height` cells, of `class`.
    fn shape(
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
        ListLayout::Grid { width: 8 }
    }

    fn gear_with(loadout: &Loadout, defs: &Defs) -> ItemLists<MenuAction> {
        gear_lists(loadout, &weapon(), |id| defs.get(id))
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
            backpack: Some(ItemId::new("backpack_small")),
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
            Item::Other(ItemId::new("rag")),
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
            Item::Other(ItemId::new("rag")),
            Item::Magazine(mag(30, 17)),
            crate::test_support::ammo_box("test_round", 10),
            Item::Other(ItemId::new("backpack_large")),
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
            Item::Other(ItemId::new("rag")),
            Item::Other(ItemId::new("backpack_large")),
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
    fn the_rows_come_in_reading_order_not_placement_order() {
        use searchlight_rules::ItemClass;
        let mut defs = test_items();
        shape(&mut defs, "backpack_small", "Big", (5, 2), ItemClass::Gear);
        shape(&mut defs, "backpack_large", "Wide", (4, 1), ItemClass::Gear);
        shape(&mut defs, "bandage", "Small", (1, 1), ItemClass::Tool);
        let loadout = player(3, 0).with_inventory(vec![
            Item::Other(ItemId::new("backpack_large")),
            bandage(),
            Item::Other(ItemId::new("backpack_small")),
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

    /// A player holding a rifle with 17 rounds in its magazine (and one chambered).
    fn player_with_a_loaded_rifle() -> Loadout {
        Loadout::new(rifle_from(mag(30, 18)), rig_with(2, 0))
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
                    list.title.clone(),
                    list.rows.iter().map(|row| row.label.clone()).collect(),
                    list.rows.iter().map(|row| row.count).collect(),
                )
            })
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

    /// A weapon of item `item` for the `well` well, its magazine holding `rounds` of 30.
    fn gun(item: &str, well: &str, rounds: u32) -> Firearm {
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
    fn magazine_of(well: &str, rounds: u32) -> Magazine {
        gun("unused", well, rounds).magazine().clone()
    }

    fn weapon_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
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
                reload_ticks: 8,
                charge_ticks: 0,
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
    fn rifle_and_pistol() -> Loadout {
        Loadout::new(gun("test_rifle", "test", 18), rig_with(2, 0)).with_sidearm(gun(
            "test_pistol",
            "pistol",
            6,
        ))
    }

    fn weapon_labels(shown: &ItemLists<MenuAction>) -> Vec<String> {
        hands_of(shown)
            .map(|weapons| weapons.2)
            .expect("the weapons list is first on the screen")
    }

    #[test]
    fn the_weapons_list_has_a_row_per_slot_each_named_by_its_own_item_the_held_one_marked() {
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
                    "Primary · Service rifle · Magazine 17/30 · In hand".to_owned(),
                    "Secondary · Empty".to_owned(),
                    "Sidearm · Service pistol · Magazine 5/30".to_owned()
                ],
                vec![None, None, None]
            ))
        );
        assert_eq!(
            weapon_labels(&fallback),
            [
                "Primary · Service rifle · Magazine 17/30 · In hand",
                "Secondary · Empty",
                "Sidearm · Empty"
            ],
            "a weapon with no item of its own reads the screen's weapon item"
        );
    }

    #[test]
    fn switching_the_held_weapon_moves_the_in_hand_mark_and_the_reloading_note() {
        let defs = weapon_defs();
        let mut loadout = rifle_and_pistol().with_secondary(gun("test_smg", "smg", 30));
        assert!(loadout.switch_to(WeaponSlot::Sidearm));

        let shown = gear_lists_in_hand(&loadout, &weapon(), |id| defs.get(id), None, true);
        let idle = gear_lists_in_hand(&loadout, &weapon(), |id| defs.get(id), None, false);

        assert_eq!(
            weapon_labels(&shown),
            [
                "Primary · Service rifle · Magazine 17/30",
                "Secondary · Submachine gun · Magazine 29/30",
                "Sidearm · Service pistol · Magazine 5/30 · In hand · Reloading"
            ]
        );
        assert_eq!(
            weapon_labels(&idle)[2],
            "Sidearm · Service pistol · Magazine 5/30 · In hand",
            "no Reloading note while idle"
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
