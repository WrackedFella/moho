//! One player's carried state: the rifle in hand, the rig that feeds it, the backpack worn and
//! the inventory of everything else.

use crate::firearm::{Firearm, Shot};
use crate::inventory::{
    AmmoBox, EquipRefused, HandReloadRefused, Item, MoveRefused, Piece, Place, Remains, Source,
    WearRefused,
};
use crate::item::{ItemDef, ItemId, ItemKind, RigSpec, SlotKind};
use crate::magazine::Magazine;
use crate::rig::Rig;
use crate::weapon::WeaponSlotKind;
use std::cmp::Ordering;
use thiserror::Error;

/// What a successful wear changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worn {
    /// The rig was swapped.
    Rig,
    /// The backpack was swapped or put on.
    Backpack,
}

impl Worn {
    /// What wearing `item` would swap, or `None` when it is not a rig or backpack by its
    /// definition through `lookup`. [`Loadout::wear`] wears exactly the items this names.
    pub fn of<'a>(item: &Item, lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>) -> Option<Self> {
        Gear::of(item, lookup).map(|gear| match gear {
            Gear::Rig(..) => Self::Rig,
            Gear::Backpack(_) => Self::Backpack,
        })
    }
}

/// What follows the round [`Loadout::load_one`] just loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStep {
    /// The magazine has room and the box has rounds: another can follow.
    Loaded,
    /// The magazine is now full.
    MagazineFull,
    /// The box is now empty and has left the inventory.
    BoxEmptied,
}

/// Why a load step was refused. A refused step changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum LoadRefused {
    /// The magazine's place or the box's index holds nothing.
    #[error("nothing there to load")]
    NoSuchItem,
    /// The place named as the magazine holds something else.
    #[error("that is not a magazine")]
    NotAMagazine,
    /// The index named as the box holds something else.
    #[error("that is not an ammo box")]
    NotABox,
    /// The box's round is of another caliber than the magazine's.
    #[error("the rounds are of another caliber")]
    WrongCaliber,
    /// The magazine is already full.
    #[error("the magazine is full")]
    Full,
}

/// An inventory item that can be worn, with what wearing it needs.
enum Gear<'i, 'd> {
    Rig(&'i Piece, &'d RigSpec),
    Backpack(&'i Piece),
}

impl<'i, 'd> Gear<'i, 'd> {
    fn of(item: &'i Item, lookup: impl Fn(&ItemId) -> Option<&'d ItemDef>) -> Option<Self> {
        match item {
            Item::Rig(piece) => match &lookup(&piece.id)?.kind {
                ItemKind::Rig(spec) => Some(Self::Rig(piece, spec)),
                _ => None,
            },
            Item::Other(piece) => match &lookup(&piece.id)?.kind {
                ItemKind::Backpack(_) => Some(Self::Backpack(piece)),
                _ => None,
            },
            _ => None,
        }
    }
}

/// What a move's source holds.
enum Held {
    /// A magazine, taking a slot of this kind.
    Magazine(SlotKind),
    /// Anything else.
    Other,
}

/// A weapon slot of the loadout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponSlot {
    /// The first long-gun slot.
    Primary,
    /// The second long-gun slot.
    Secondary,
    /// The sidearm slot.
    Sidearm,
}

impl WeaponSlot {
    /// Every slot, in the order a free one is looked for.
    pub const ALL: [Self; 3] = [Self::Primary, Self::Secondary, Self::Sidearm];

    /// The kind of weapon this slot takes.
    #[must_use]
    pub fn kind(self) -> WeaponSlotKind {
        match self {
            Self::Primary | Self::Secondary => WeaponSlotKind::LongGun,
            Self::Sidearm => WeaponSlotKind::Sidearm,
        }
    }
}

/// The weapons worn, one field per slot.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WeaponSlots {
    primary: Option<Firearm>,
    secondary: Option<Firearm>,
    sidearm: Option<Firearm>,
}

impl WeaponSlots {
    fn slot_mut(&mut self, slot: WeaponSlot) -> &mut Option<Firearm> {
        match slot {
            WeaponSlot::Primary => &mut self.primary,
            WeaponSlot::Secondary => &mut self.secondary,
            WeaponSlot::Sidearm => &mut self.sidearm,
        }
    }

    fn get(&self, slot: WeaponSlot) -> Option<&Firearm> {
        match slot {
            WeaponSlot::Primary => self.primary.as_ref(),
            WeaponSlot::Secondary => self.secondary.as_ref(),
            WeaponSlot::Sidearm => self.sidearm.as_ref(),
        }
    }

    fn get_mut(&mut self, slot: WeaponSlot) -> Option<&mut Firearm> {
        self.slot_mut(slot).as_mut()
    }
}

/// The weapons worn and the one in hand, the rig they reload from, the backpack worn and the
/// inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loadout {
    weapons: WeaponSlots,
    /// The slot in hand; it always holds a weapon.
    held: WeaponSlot,
    rig: Rig,
    backpack: Option<Piece>,
    inventory: Vec<Item>,
    /// The magazine in the player's hand during a hand reload.
    staged: Option<Magazine>,
    /// The load running, by the places it holds; kept right whenever an item leaves the player.
    loading: Option<RunningLoad>,
}

/// The places a running load holds: the magazine and the box's inventory index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunningLoad {
    magazine: Source,
    from: usize,
}

impl Loadout {
    /// A loadout holding `rifle` in the primary slot, with `rig`, no backpack and an empty
    /// inventory.
    #[must_use]
    pub fn new(rifle: Firearm, rig: Rig) -> Self {
        Self::holding(WeaponSlot::Primary, rifle, rig)
    }

    /// A loadout holding `weapon` in `slot`, every other slot empty, with `rig`, no backpack and
    /// an empty inventory.
    #[must_use]
    pub fn holding(slot: WeaponSlot, weapon: Firearm, rig: Rig) -> Self {
        let mut weapons = WeaponSlots {
            primary: None,
            secondary: None,
            sidearm: None,
        };
        *weapons.slot_mut(slot) = Some(weapon);
        Self {
            weapons,
            held: slot,
            rig,
            backpack: None,
            inventory: Vec::new(),
            staged: None,
            loading: None,
        }
    }

    /// This loadout wearing `weapon` in `slot`, replacing what was there.
    #[must_use]
    pub fn with_weapon(mut self, slot: WeaponSlot, weapon: Firearm) -> Self {
        *self.weapons.slot_mut(slot) = Some(weapon);
        self
    }

    /// This loadout wearing `weapon` in the secondary slot.
    #[must_use]
    pub fn with_secondary(self, weapon: Firearm) -> Self {
        self.with_weapon(WeaponSlot::Secondary, weapon)
    }

    /// This loadout wearing `weapon` in the sidearm slot.
    #[must_use]
    pub fn with_sidearm(self, weapon: Firearm) -> Self {
        self.with_weapon(WeaponSlot::Sidearm, weapon)
    }

    /// The slot in hand.
    #[must_use]
    pub fn held_slot(&self) -> WeaponSlot {
        self.held
    }

    /// The weapon worn in `slot`, if any.
    #[must_use]
    pub fn weapon(&self, slot: WeaponSlot) -> Option<&Firearm> {
        self.weapons.get(slot)
    }

    /// The weapon in hand.
    #[must_use]
    pub fn held_weapon(&self) -> &Firearm {
        self.weapons
            .get(self.held)
            .expect("the held slot always holds a weapon")
    }

    fn held_weapon_mut(&mut self) -> &mut Firearm {
        self.weapons
            .get_mut(self.held)
            .expect("the held slot always holds a weapon")
    }

    /// Puts the weapon at `from` (the inventory or `body`'s carried items), whose definition
    /// `lookup` gives, in the first free slot of its kind: primary before secondary for a long
    /// gun. Returns the slot it went in.
    ///
    /// # Errors
    ///
    /// The [`EquipRefused`] that [`Self::check_equip`] gives. A refused equip changes nothing.
    ///
    /// # Panics
    ///
    /// If the weapon has no item, or its item has no weapon definition through `lookup`: the
    /// loaders define every weapon they place.
    pub fn equip<'a>(
        &mut self,
        body: Option<&mut Remains>,
        from: Source,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<WeaponSlot, EquipRefused> {
        let slot = self.check_equip(body.as_deref(), from, lookup)?;
        let Some(Item::Weapon(weapon)) = self.take(body, from) else {
            unreachable!("the source was checked to hold a weapon");
        };
        *self.weapons.slot_mut(slot) = Some(weapon);
        Ok(slot)
    }

    /// The slot [`Self::equip`] would put the weapon at `from` in, changing nothing.
    ///
    /// # Errors
    ///
    /// An [`EquipRefused`] when `from` holds nothing, holds something that is not a weapon,
    /// names a body that was not given, or every slot its kind fits is taken.
    ///
    /// # Panics
    ///
    /// If the weapon has no item, or its item has no weapon definition through `lookup`.
    pub fn check_equip<'a>(
        &self,
        body: Option<&Remains>,
        from: Source,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<WeaponSlot, EquipRefused> {
        if from.on_body() && body.is_none() {
            return Err(EquipRefused::NoBody);
        }
        let held = match from {
            Source::Inventory(index) => self.inventory.get(index),
            Source::BodyCarried(index) => body.and_then(|b| b.carried.get(index)),
            _ => return Err(EquipRefused::NotAWeapon),
        }
        .ok_or(EquipRefused::NoSuchItem)?;
        let Item::Weapon(weapon) = held else {
            return Err(EquipRefused::NotAWeapon);
        };
        let item = weapon
            .item()
            .expect("a weapon in an inventory knows its item");
        let ItemKind::Weapon(def) = &lookup(item)
            .unwrap_or_else(|| panic!("every weapon carried is defined; {item} is not"))
            .kind
        else {
            panic!("the item {item} of a weapon is not defined as a weapon");
        };
        WeaponSlot::ALL
            .into_iter()
            .find(|slot| slot.kind() == def.slot && self.weapons.get(*slot).is_none())
            .ok_or(EquipRefused::NoFreeSlot)
    }

    /// Takes `slot` in hand. Returns `false`, changing nothing, for an empty slot or the slot
    /// already in hand.
    pub fn switch_to(&mut self, slot: WeaponSlot) -> bool {
        if slot == self.held || self.weapons.get(slot).is_none() {
            return false;
        }
        self.held = slot;
        true
    }

    /// This loadout wearing the backpack item `backpack`.
    #[must_use]
    pub fn with_backpack(mut self, backpack: ItemId) -> Self {
        self.backpack = Some(Piece::new(backpack));
        self
    }

    /// This loadout wearing the backpack unit `backpack`.
    #[must_use]
    pub fn with_backpack_piece(mut self, backpack: Piece) -> Self {
        self.backpack = Some(backpack);
        self
    }

    /// The backpack unit being worn.
    #[must_use]
    pub fn backpack_piece(&self) -> Option<&Piece> {
        self.backpack.as_ref()
    }

    /// This loadout with `inventory` as its inventory.
    #[must_use]
    pub fn with_inventory(mut self, inventory: Vec<Item>) -> Self {
        self.inventory = inventory;
        self
    }

    /// The backpack item being worn.
    #[must_use]
    pub fn backpack(&self) -> Option<&ItemId> {
        self.backpack.as_ref().map(|piece| &piece.id)
    }

    /// Everything carried that is not held, worn, or in a magazine slot, in order.
    #[must_use]
    pub fn inventory(&self) -> &[Item] {
        &self.inventory
    }

    /// Puts `item` at the end of the inventory. Nothing refuses an item for room.
    pub fn take_in(&mut self, item: Item) {
        self.inventory.push(item);
    }

    /// Moves one item from `from` to `to`, `body` being the dead enemy being looted, if any.
    ///
    /// Nothing refuses a move for weight or room: the inventory and the body take any number
    /// of items.
    ///
    /// # Errors
    ///
    /// A [`MoveRefused`] when the source holds nothing, a body is named but not given, a
    /// non-magazine is bound for the magazine slots, or no slot is free. A refused move
    /// changes nothing.
    pub fn move_item(
        &mut self,
        body: Option<&mut Remains>,
        from: Source,
        to: Place,
    ) -> Result<(), MoveRefused> {
        let mut body = body;
        self.check_move(body.as_deref(), from, to)?;

        let item = self
            .take(body.as_deref_mut(), from)
            .expect("the source was checked to hold an item");
        match (to, item) {
            (Place::Inventory, item) => self.inventory.push(item),
            (Place::Body, item) => body
                .expect("a body place was checked to have a body")
                .carried
                .push(item),
            (Place::MagazineSlots, Item::Magazine(magazine)) => {
                self.rig
                    .stow(magazine)
                    .expect("a free slot was checked for");
            }
            (Place::MagazineSlots, _) => unreachable!("only a magazine was let through"),
        }
        Ok(())
    }

    /// Whether [`Self::move_item`] would move the item at `from` to `to`, changing nothing.
    ///
    /// # Errors
    ///
    /// The [`MoveRefused`] that `move_item` would give.
    pub fn check_move(
        &self,
        body: Option<&Remains>,
        from: Source,
        to: Place,
    ) -> Result<(), MoveRefused> {
        if (to == Place::Body || from.on_body()) && body.is_none() {
            return Err(MoveRefused::NoBody);
        }
        let held = self.held(body, from).ok_or(MoveRefused::NoSuchItem)?;
        if to == Place::MagazineSlots {
            let Held::Magazine(kind) = held else {
                return Err(MoveRefused::NotAMagazine);
            };
            let leaves_a_fitting_slot = matches!(from, Source::MagazineSlot(slot) if self.rig.slot_kind(slot) == Some(&kind));
            if !leaves_a_fitting_slot && !self.rig.has_free_slot_for(&kind) {
                return Err(MoveRefused::NoFreeSlot);
            }
        }
        Ok(())
    }

    /// Wears the rig or backpack at `from` in the inventory, looking definitions up through
    /// `lookup`. The worn one of its kind goes to `from`; a replaced rig's magazines leave its
    /// slots, in slot order, for the end of the inventory, and the new rig starts empty. With
    /// no backpack worn, the inventory entry is removed and nothing goes back.
    ///
    /// # Errors
    ///
    /// A [`WearRefused`] when `from` holds nothing or holds something that is not a rig or
    /// backpack. A refused wear changes nothing.
    pub fn wear<'a>(
        &mut self,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
        from: usize,
    ) -> Result<Worn, WearRefused> {
        let item = self.inventory.get(from).ok_or(WearRefused::NoSuchItem)?;
        match Gear::of(item, lookup).ok_or(WearRefused::NotWearable)? {
            Gear::Rig(piece, spec) => {
                let new_rig = Rig::of(piece.clone(), spec);
                let mut old_rig = std::mem::replace(&mut self.rig, new_rig);
                let magazines = old_rig.take_all();
                self.inventory[from] = Item::Rig(old_rig.piece().clone());
                self.inventory
                    .extend(magazines.into_iter().map(Item::Magazine));
                if matches!(self.loading(), Some(Source::MagazineSlot(_))) {
                    self.stop_load();
                }
                Ok(Worn::Rig)
            }
            Gear::Backpack(piece) => {
                let piece = piece.clone();
                match self.backpack.replace(piece) {
                    Some(old) => self.inventory[from] = Item::Other(old),
                    None => {
                        self.remove_from_inventory(from);
                    }
                }
                Ok(Worn::Backpack)
            }
        }
    }

    /// Moves the top round of the box at inventory index `from` onto the magazine at
    /// `magazine` (an inventory or rig-slot source), looking definitions up through `lookup`.
    /// A box this empties is removed from the inventory.
    ///
    /// # Errors
    ///
    /// A [`LoadRefused`] when either place holds nothing or the wrong kind, the round is of
    /// another caliber (or has no round definition through `lookup`), or the magazine is full.
    /// A refused step changes nothing. A box emptied on the step that fills the magazine
    /// reports [`LoadStep::BoxEmptied`].
    pub fn load_one<'a>(
        &mut self,
        magazine: Source,
        from: usize,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<LoadStep, LoadRefused> {
        self.check_load(magazine, from, lookup)?;

        // The round goes onto the magazine before the box gives it up, so no path takes a round
        // out and then fails to place it. `check_load` found both places and room for the round.
        let round = self
            .box_mut(from)
            .expect("check_load found the box")
            .round()
            .clone();
        let target = self
            .magazine_mut(magazine)
            .expect("check_load found the magazine");
        target.load(round).expect("check_load found room");
        let full = target.is_full();
        let (_, more) = self
            .box_mut(from)
            .expect("check_load found the box")
            .take_one();
        if !more {
            self.remove_from_inventory(from);
            return Ok(LoadStep::BoxEmptied);
        }
        Ok(if full {
            LoadStep::MagazineFull
        } else {
            LoadStep::Loaded
        })
    }

    /// Whether [`Self::load_one`] would move a round from the box at inventory index `from` onto
    /// the magazine at `magazine`, changing nothing.
    ///
    /// # Errors
    ///
    /// The [`LoadRefused`] that `load_one` would give, checked in this order: the box's place,
    /// the magazine's place and kind, the box's kind, the caliber, then room.
    pub fn check_load<'a>(
        &self,
        magazine: Source,
        from: usize,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<(), LoadRefused> {
        let held = self.inventory.get(from).ok_or(LoadRefused::NoSuchItem)?;
        let target = self
            .magazine(magazine)
            .ok_or_else(|| self.why_no_magazine(magazine))?;
        let Item::AmmoBox(held) = held else {
            return Err(LoadRefused::NotABox);
        };
        match lookup(held.round()).map(|def| &def.kind) {
            Some(ItemKind::Round(spec)) if target.accepts(spec) => {}
            _ => return Err(LoadRefused::WrongCaliber),
        }
        if target.is_full() {
            return Err(LoadRefused::Full);
        }
        Ok(())
    }

    /// Starts a load of `magazine` from the box at inventory index `from`, replacing any load
    /// before it. The load holds both places until it ends: an item leaving the player ahead of
    /// one moves its index, and one leaving that is the magazine or the box ends the load.
    ///
    /// # Errors
    ///
    /// The [`LoadRefused`] that [`Self::check_load`] gives. A refused begin changes nothing, a
    /// running load included.
    pub fn begin_load<'a>(
        &mut self,
        magazine: Source,
        from: usize,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Result<(), LoadRefused> {
        self.check_load(magazine, from, lookup)?;
        self.loading = Some(RunningLoad { magazine, from });
        Ok(())
    }

    /// Loads one round of the running load through [`Self::load_one`]; `None` when no load runs.
    /// The load ends on a full magazine, an emptied box or a refusal.
    pub fn step_load<'a>(
        &mut self,
        lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>,
    ) -> Option<Result<LoadStep, LoadRefused>> {
        let RunningLoad { magazine, from } = self.loading?;
        let step = self.load_one(magazine, from, lookup);
        if step != Ok(LoadStep::Loaded) {
            self.loading = None;
        }
        Some(step)
    }

    /// The place of the magazine being loaded, if a load runs.
    #[must_use]
    pub fn loading(&self) -> Option<Source> {
        self.loading.map(|load| load.magazine)
    }

    /// Ends the running load, if any.
    pub fn stop_load(&mut self) {
        self.loading = None;
    }

    /// Removes the inventory item at `index`, keeping the running load right: it ends when the
    /// item is its magazine or box, and an index after `index` drops by one.
    fn remove_from_inventory(&mut self, index: usize) -> Item {
        let item = self.inventory.remove(index);
        // `None` is the removed item's own place, which ends the load.
        let shifted = |place: usize| match place.cmp(&index) {
            Ordering::Less => Some(place),
            Ordering::Equal => None,
            Ordering::Greater => Some(place - 1),
        };
        self.loading = self.loading.and_then(|load| {
            Some(RunningLoad {
                from: shifted(load.from)?,
                magazine: match load.magazine {
                    Source::Inventory(held) => Source::Inventory(shifted(held)?),
                    other => other,
                },
            })
        });
        item
    }

    /// Ends the running load when its magazine sat in rig slot `slot`, which just emptied.
    fn slot_emptied(&mut self, slot: usize) {
        if self
            .loading
            .is_some_and(|load| load.magazine == Source::MagazineSlot(slot))
        {
            self.loading = None;
        }
    }

    /// The magazine in the inventory or a rig slot that `source` names; `None` for a place that
    /// holds none, and for any other kind of source.
    #[must_use]
    pub fn magazine(&self, source: Source) -> Option<&Magazine> {
        match source {
            Source::Inventory(index) => match self.inventory.get(index) {
                Some(Item::Magazine(magazine)) => Some(magazine),
                _ => None,
            },
            Source::MagazineSlot(slot) => self.rig.slots().get(slot)?.as_ref(),
            _ => None,
        }
    }

    /// [`Self::magazine`], to change in place.
    fn magazine_mut(&mut self, source: Source) -> Option<&mut Magazine> {
        match source {
            Source::Inventory(index) => match self.inventory.get_mut(index) {
                Some(Item::Magazine(magazine)) => Some(magazine),
                _ => None,
            },
            Source::MagazineSlot(slot) => self.rig.slot_mut(slot),
            _ => None,
        }
    }

    /// The ammo box at inventory index `index`, to change in place.
    fn box_mut(&mut self, index: usize) -> Option<&mut AmmoBox> {
        match self.inventory.get_mut(index) {
            Some(Item::AmmoBox(held)) => Some(held),
            _ => None,
        }
    }

    /// Why [`Self::magazine`] found nothing at `source`: the place is empty, or holds something
    /// else.
    fn why_no_magazine(&self, source: Source) -> LoadRefused {
        match source {
            Source::Inventory(index) if self.inventory.get(index).is_none() => {
                LoadRefused::NoSuchItem
            }
            Source::MagazineSlot(_) => LoadRefused::NoSuchItem,
            _ => LoadRefused::NotAMagazine,
        }
    }

    /// What `from` holds, if anything.
    fn held(&self, body: Option<&Remains>, from: Source) -> Option<Held> {
        let in_slot = |slots: &[Option<Magazine>], index: usize| {
            slots
                .get(index)
                .and_then(Option::as_ref)
                .map(|magazine| Held::Magazine(magazine.slot().clone()))
        };
        let kind_of = |item: &Item| match item {
            Item::Magazine(magazine) => Held::Magazine(magazine.slot().clone()),
            _ => Held::Other,
        };
        match from {
            Source::Inventory(index) => self.inventory.get(index).map(kind_of),
            Source::MagazineSlot(index) => in_slot(self.rig.slots(), index),
            Source::BodyCarried(index) => body?.carried.get(index).map(kind_of),
            Source::BodyMagazineSlot(index) => in_slot(body?.rig.as_ref()?.slots(), index),
            Source::BodyRig => body?.rig.as_ref().map(|_| Held::Other),
            Source::BodyBackpack => body?.backpack.as_ref().map(|_| Held::Other),
        }
    }

    /// Removes and returns what `from` holds. Call it only for a source
    /// [`Self::held`] found an item in: an index past the end of a list panics.
    /// Taking a body's rig yields the rig alone; its magazines join the body's carried items.
    fn take(&mut self, body: Option<&mut Remains>, from: Source) -> Option<Item> {
        match from {
            Source::Inventory(index) => Some(self.remove_from_inventory(index)),
            Source::MagazineSlot(index) => {
                let magazine = self.rig.take_slot(index).map(Item::Magazine);
                self.slot_emptied(index);
                magazine
            }
            Source::BodyCarried(index) => Some(body?.carried.remove(index)),
            Source::BodyMagazineSlot(index) => {
                body?.rig.as_mut()?.take_slot(index).map(Item::Magazine)
            }
            Source::BodyRig => {
                let body = body?;
                let mut rig = body.rig.take()?;
                for slot in 0..rig.slots().len() {
                    if let Some(magazine) = rig.take_slot(slot) {
                        body.carried.push(Item::Magazine(magazine));
                    }
                }
                Some(Item::Rig(rig.piece().clone()))
            }
            Source::BodyBackpack => body?.backpack.take().map(Item::Other),
        }
    }

    /// The weapon in hand, as [`Self::held_weapon`].
    #[must_use]
    pub fn rifle(&self) -> &Firearm {
        self.held_weapon()
    }

    /// The rig being worn.
    #[must_use]
    pub fn rig(&self) -> &Rig {
        &self.rig
    }

    /// Pulls the trigger of the weapon in hand.
    pub fn fire(&mut self) -> Shot {
        self.held_weapon_mut().fire()
    }

    /// Whether the rig holds a magazine that fits the weapon in hand.
    #[must_use]
    pub fn can_reload(&self) -> bool {
        let held = self.held_weapon();
        self.rig.magazines().any(|m| held.fits(m))
    }

    /// Takes the next fitting magazine from the rig and puts the ejected one at the end of the
    /// inventory; the slot it left stays free. Returns `false`, changing nothing, when no
    /// magazine fits.
    pub fn reload(&mut self) -> bool {
        self.reload_into_slot().is_some()
    }

    /// [`Self::reload`], giving the rig slot the new magazine was taken from, or `None`, changing
    /// nothing, when no magazine fits.
    pub fn reload_into_slot(&mut self) -> Option<usize> {
        if !self.can_reload() {
            return None;
        }
        self.stow_magazine();
        let slot = self
            .seat_from_rig()
            .expect("can_reload found a fitting magazine and the well is open");
        self.charge();
        Some(slot)
    }

    /// The remove stage of a reload: takes the magazine out of the weapon in hand and puts it
    /// at the end of the inventory. Returns `false` when the weapon has none.
    pub fn stow_magazine(&mut self) -> bool {
        let Some(ejected) = self.held_weapon_mut().remove_magazine() else {
            return false;
        };
        self.inventory.push(Item::Magazine(ejected));
        true
    }

    /// The seat stage of a reload: takes the next fitting magazine from the rig and seats it in
    /// the weapon in hand. Gives the rig slot it left, or `None`, changing nothing, when no
    /// magazine fits or the well is not open.
    pub fn seat_from_rig(&mut self) -> Option<usize> {
        let rifle = self
            .weapons
            .get_mut(self.held)
            .expect("the held slot always holds a weapon");
        if rifle.magazine().is_some() {
            return None;
        }
        let (slot, spare) = self.rig.take_next(|m| rifle.fits(m))?;
        if rifle.seat(spare).is_err() {
            unreachable!("take_next only yields magazines that fit the rifle");
        }
        self.slot_emptied(slot);
        Some(slot)
    }

    /// The seat stage of a hand reload: seats the staged magazine in the weapon in hand.
    /// Returns `false`, changing nothing, when none is staged or the well is not open.
    pub fn seat_staged(&mut self) -> bool {
        if self.held_weapon().magazine().is_some() {
            return false;
        }
        let Some(staged) = self.staged.take() else {
            return false;
        };
        if let Err(staged) = self.held_weapon_mut().seat(staged) {
            self.staged = Some(staged);
            return false;
        }
        true
    }

    /// The charge stage of a reload: chambers a round in the weapon in hand when its chamber is
    /// empty; whether it holds one afterwards.
    pub fn charge(&mut self) -> bool {
        self.held_weapon_mut().charge()
    }

    /// The magazine in the player's hand during a hand reload, if any.
    #[must_use]
    pub fn staged(&self) -> Option<&Magazine> {
        self.staged.as_ref()
    }

    /// Takes the magazine at inventory index `index` into the player's hand to reload the weapon in
    /// hand with it.
    ///
    /// # Errors
    ///
    /// A [`HandReloadRefused`] when the index holds nothing, holds something that is not a
    /// magazine, holds one that does not fit the held weapon's well, or a magazine is already
    /// staged. A refused begin changes nothing.
    pub fn begin_hand_reload(&mut self, index: usize) -> Result<(), HandReloadRefused> {
        self.check_hand_reload(index)?;
        let Some(Item::Magazine(magazine)) = self.take(None, Source::Inventory(index)) else {
            unreachable!("check_hand_reload found a magazine at the index");
        };
        self.staged = Some(magazine);
        Ok(())
    }

    /// Whether [`Self::begin_hand_reload`] would take the magazine at inventory index `index`,
    /// changing nothing.
    ///
    /// # Errors
    ///
    /// The [`HandReloadRefused`] that `begin_hand_reload` would give, checked in this order: the
    /// index, the item's kind, its fit to the held weapon's well, then a magazine already staged.
    pub fn check_hand_reload(&self, index: usize) -> Result<(), HandReloadRefused> {
        match self.inventory.get(index) {
            None => return Err(HandReloadRefused::NoSuchItem),
            Some(Item::Magazine(magazine)) if !self.held_weapon().fits(magazine) => {
                return Err(HandReloadRefused::DoesNotFit);
            }
            Some(Item::Magazine(_)) => {}
            Some(_) => return Err(HandReloadRefused::NotAMagazine),
        }
        if self.staged.is_some() {
            return Err(HandReloadRefused::Busy);
        }
        Ok(())
    }

    /// Seats the staged magazine in the weapon in hand and puts the ejected one at the end of the
    /// inventory. Returns `false`, changing nothing, when no magazine is staged.
    pub fn finish_hand_reload(&mut self) -> bool {
        if self.staged.is_none() {
            return false;
        }
        self.stow_magazine();
        if !self.seat_staged() {
            unreachable!("begin_hand_reload only stages magazines that fit the rifle");
        }
        self.charge();
        true
    }

    /// Returns the staged magazine, if any, to the end of the inventory.
    pub fn cancel_hand_reload(&mut self) {
        if let Some(staged) = self.staged.take() {
            self.inventory.push(Item::Magazine(staged));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firearm::{Firearm, Shot};
    use crate::item::ItemId;
    use crate::magazine::Magazine;
    use crate::rig::Rig;
    use crate::stats::{Stat, equipment_contributions, resolve};
    use crate::test_support::{id, mag_of, rifle_well};
    use proptest::prelude::*;

    fn rifle_with(magazine: Magazine) -> Firearm {
        Firearm::loaded(rifle_well(), magazine).expect("the test magazine fits the rifle")
    }

    /// A loadout with `magazine` in the rifle and one rig slot per `layout` entry.
    fn loadout(magazine: Magazine, layout: &[Option<Magazine>]) -> Loadout {
        let mut rig = Rig::new(
            id("rig"),
            &crate::test_support::rig_spec(&[("rifle", u32::try_from(layout.len()).unwrap())]),
        );
        for (slot, spare) in layout.iter().enumerate() {
            if let Some(spare) = spare {
                rig.put(slot, spare.clone());
            }
        }
        Loadout::new(rifle_with(magazine), rig)
    }

    fn full(item: &str) -> Magazine {
        mag_of(item, "rifle", 30, 30)
    }

    fn slot_items(loadout: &Loadout) -> Vec<Option<String>> {
        loadout
            .rig()
            .slots()
            .iter()
            .map(|slot| slot.as_ref().map(|m| m.item().as_str().to_owned()))
            .collect()
    }

    fn rifle_item(loadout: &Loadout) -> String {
        loadout
            .rifle()
            .magazine()
            .unwrap()
            .item()
            .as_str()
            .to_owned()
    }

    /// The item names of the inventory's magazines, in order.
    fn inventory_magazines(loadout: &Loadout) -> Vec<String> {
        loadout
            .inventory()
            .iter()
            .filter_map(|item| match item {
                Item::Magazine(m) => Some(m.item().as_str().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reload_takes_the_next_slot_magazine_and_puts_the_ejected_one_in_the_inventory() {
        let mut loadout = loadout(
            mag_of("spent", "rifle", 30, 10),
            &[Some(full("fresh_a")), Some(full("fresh_b"))],
        );

        let reloaded = loadout.reload();

        assert!(reloaded);
        assert_eq!(loadout.rifle().magazine(), Some(&full("fresh_a")));
        assert_eq!(loadout.rig().slots(), [None, Some(full("fresh_b"))]);
        assert_eq!(
            loadout.inventory(),
            [Item::Magazine(mag_of("spent", "rifle", 30, 9))]
        );
    }

    #[test]
    fn after_a_reload_the_emptied_slot_is_free() {
        let mut loadout = loadout(
            mag_of("spent", "rifle", 30, 10),
            &[Some(full("fresh_a")), Some(full("fresh_b"))],
        );
        let free_before = loadout.rig().free_slots();

        loadout.reload();

        assert_eq!(loadout.rig().free_slots(), free_before + 1);
        assert_eq!(loadout.rig().slots()[0], None);
        loadout
            .move_item(None, Source::Inventory(0), Place::MagazineSlots)
            .expect("the freed slot takes a magazine again");
        assert_eq!(
            loadout.rig().slots()[0],
            Some(mag_of("spent", "rifle", 30, 9))
        );
    }

    proptest! {
        #[test]
        fn reload_stows_the_ejected_magazine_at_any_carried_weight(
            kinds in proptest::collection::vec(0u8..5, 0..60),
            rifle_rounds in 0u32..=10,
        ) {
            let carried: Vec<Item> = kinds
                .iter()
                .enumerate()
                .map(|(n, kind)| inventory_item(*kind, n))
                .collect();
            let mut loadout = loadout(
                mag_of("spent", "rifle", 30, rifle_rounds),
                &[Some(full("fresh"))],
            )
            .with_inventory(carried.clone());

            let reloaded = loadout.reload();

            prop_assert!(reloaded);
            prop_assert_eq!(loadout.inventory().len(), carried.len() + 1);
            prop_assert_eq!(&loadout.inventory()[..carried.len()], carried.as_slice());
            prop_assert_eq!(
                loadout.inventory().last(),
                Some(&Item::Magazine(mag_of(
                    "spent",
                    "rifle",
                    30,
                    rifle_rounds.saturating_sub(1)
                )))
            );
        }
    }

    #[test]
    fn reload_puts_the_empty_magazine_in_the_inventory_with_its_rounds_intact() {
        let mut loadout = loadout(mag_of("spent", "rifle", 30, 0), &[Some(full("fresh"))]);

        loadout.reload();

        assert_eq!(loadout.rig().magazines().count(), 0);
        assert_eq!(
            loadout.inventory(),
            [Item::Magazine(mag_of("spent", "rifle", 30, 0))]
        );
        assert_eq!(loadout.rifle().magazine().unwrap().rounds(), 29);
        assert!(loadout.rifle().is_chambered());
    }

    #[test]
    fn reload_with_an_empty_rig_changes_nothing() {
        let layouts: [Vec<Option<Magazine>>; 3] = [
            vec![None, None, None],
            vec![],
            vec![Some(mag_of("pistol_mag", "pistol", 15, 15))],
        ];
        for layout in layouts {
            let mut loadout = loadout(mag_of("spent", "rifle", 30, 10), &layout);
            let before = loadout.clone();

            assert!(!loadout.can_reload(), "{layout:?}");
            let reloaded = loadout.reload();

            assert!(!reloaded, "{layout:?}");
            assert_eq!(loadout, before, "{layout:?}");
        }
    }

    #[test]
    fn can_reload_is_true_when_a_fitting_magazine_is_on_the_rig() {
        let loadout = loadout(mag_of("spent", "rifle", 30, 10), &[None, Some(full("a"))]);

        assert!(loadout.can_reload());
    }

    #[test]
    fn reload_skips_a_magazine_that_does_not_fit() {
        let wrong = mag_of("pistol_mag", "pistol", 15, 15);
        let mut loadout = loadout(
            mag_of("spent", "rifle", 30, 10),
            &[Some(wrong.clone()), Some(full("fresh"))],
        );

        assert!(loadout.can_reload());
        let reloaded = loadout.reload();

        assert!(reloaded);
        assert_eq!(rifle_item(&loadout), "fresh");
        assert_eq!(loadout.rig().slots(), [Some(wrong), None]);
        assert_eq!(
            loadout.inventory(),
            [Item::Magazine(mag_of("spent", "rifle", 30, 9))]
        );
    }

    #[test]
    fn reload_into_slot_names_the_slot_the_new_magazine_was_taken_from() {
        let mut loadout = loadout(
            mag_of("spent", "rifle", 30, 10),
            &[None, None, Some(full("fresh"))],
        );

        let slot = loadout.reload_into_slot();

        assert_eq!(slot, Some(2));
        assert_eq!(loadout.rig().slots()[2], None);
        assert_eq!(
            loadout.inventory(),
            [Item::Magazine(mag_of("spent", "rifle", 30, 9))]
        );
    }

    #[test]
    fn reload_cycles_through_each_slot_and_wraps_back_to_a_refilled_one() {
        let mut loadout = loadout(
            full("r"),
            &[Some(full("a")), Some(full("b")), Some(full("c"))],
        );

        let first = loadout.reload_into_slot();
        loadout
            .move_item(None, Source::Inventory(0), Place::MagazineSlots)
            .expect("the slot the first reload freed takes the ejected magazine");
        let rest: Vec<Option<usize>> = (0..3).map(|_| loadout.reload_into_slot()).collect();

        assert_eq!(first, Some(0));
        assert_eq!(
            rest,
            [Some(1), Some(2), Some(0)],
            "the scan goes on from the slot after the last one taken, then wraps"
        );
        assert_eq!(rifle_item(&loadout), "r");
        assert_eq!(slot_items(&loadout), [None, None, None]);
        assert_eq!(inventory_magazines(&loadout), ["a", "b", "c"]);
    }

    #[test]
    fn reload_into_slot_with_nothing_to_load_is_none_and_changes_nothing() {
        let mut loadout = loadout(mag_of("spent", "rifle", 30, 10), &[None, None]);
        let before = loadout.clone();

        assert_eq!(loadout.reload_into_slot(), None);

        assert_eq!(loadout, before);
    }

    #[test]
    fn reload_passes_over_a_free_slot_to_the_next_magazine() {
        let mut loadout = loadout(full("r"), &[Some(full("a")), None, Some(full("c"))]);

        loadout.reload();
        loadout.reload();

        assert_eq!(rifle_item(&loadout), "c");
        assert_eq!(slot_items(&loadout), [None, None, None]);
        assert_eq!(inventory_magazines(&loadout), ["r", "a"]);
    }

    #[test]
    fn a_lone_magazine_on_the_rig_is_loaded_once_and_the_next_reload_finds_none() {
        let mut loadout = loadout(full("r"), &[Some(full("a")), None, None]);

        let first = loadout.reload();
        let second = loadout.reload();

        assert!(first);
        assert!(!second);
        assert_eq!(rifle_item(&loadout), "a");
        assert_eq!(slot_items(&loadout), [None, None, None]);
        assert_eq!(inventory_magazines(&loadout), ["r"]);
    }

    #[test]
    fn fire_spends_the_chambered_round_and_runs_dry() {
        let mut loadout = loadout(mag_of("m", "rifle", 30, 2), &[]);

        let shots: Vec<Shot> = (0..3).map(|_| loadout.fire()).collect();

        assert_eq!(
            shots,
            [Shot::Fired(id("ball")), Shot::Fired(id("ball")), Shot::Dry]
        );
        assert_eq!(loadout.rifle().magazine().unwrap().rounds(), 0);
    }

    fn total_rounds(loadout: &Loadout) -> u32 {
        loadout.rifle().magazine().unwrap().rounds()
            + u32::from(loadout.rifle().is_chambered())
            + loadout.rig().magazines().map(Magazine::rounds).sum::<u32>()
            + loadout
                .inventory()
                .iter()
                .map(|item| match item {
                    Item::Magazine(m) => m.rounds(),
                    _ => 0,
                })
                .sum::<u32>()
            + loadout.staged().map_or(0, Magazine::rounds)
    }

    fn all_items(loadout: &Loadout) -> Vec<ItemId> {
        let mut items: Vec<ItemId> = loadout
            .rig()
            .magazines()
            .map(|m| m.item().clone())
            .chain(loadout.inventory().iter().filter_map(|item| match item {
                Item::Magazine(m) => Some(m.item().clone()),
                _ => None,
            }))
            .chain(loadout.staged().map(|m| m.item().clone()))
            .chain([loadout.rifle().magazine().unwrap().item().clone()])
            .collect();
        items.sort();
        items
    }

    proptest! {
        #[test]
        fn reload_never_creates_or_loses_rounds_or_magazines(
            rifle_rounds in 0u32..=10,
            layout in proptest::collection::vec(
                proptest::option::of((any::<bool>(), 0u32..=10)),
                0..6,
            ),
            reloads in 0usize..20,
            shots in 0usize..15,
        ) {
            let slots: Vec<Option<Magazine>> = layout
                .iter()
                .enumerate()
                .map(|(i, slot)| slot.map(|(fits, rounds)| {
                    mag_of(&format!("spare_{i}"), if fits { "rifle" } else { "pistol" }, 10, rounds)
                }))
                .collect();
            let mut loadout = loadout(mag_of("held", "rifle", 10, rifle_rounds), &slots);
            for _ in 0..shots {
                loadout.fire();
            }
            let rounds_before = total_rounds(&loadout);
            let items_before = all_items(&loadout);
            let slot_count = loadout.rig().slots().len();

            for _ in 0..reloads {
                let expected = loadout.can_reload();
                prop_assert_eq!(loadout.reload(), expected);
            }

            prop_assert_eq!(total_rounds(&loadout), rounds_before);
            prop_assert_eq!(all_items(&loadout), items_before);
            prop_assert_eq!(loadout.rig().slots().len(), slot_count);
        }
    }

    fn bandage() -> Item {
        Item::Other(Piece::new(id("bandage")))
    }

    fn mag_item(item: &str) -> Item {
        Item::Magazine(full(item))
    }

    /// A rig of `layout.len()` slots with a full magazine named by each `Some` entry.
    fn rig_holding(item: &str, layout: &[Option<&str>]) -> Rig {
        let mut rig = Rig::new(
            id(item),
            &crate::test_support::rig_spec(&[("rifle", u32::try_from(layout.len()).unwrap())]),
        );
        for (slot, magazine) in layout.iter().enumerate() {
            if let Some(magazine) = magazine {
                rig.put(slot, full(magazine));
            }
        }
        rig
    }

    /// [`rig_holding`] for the unit `piece`, so the rig carries its wear.
    fn rig_holding_piece(piece: Piece, layout: &[Option<&str>]) -> Rig {
        let mut rig = Rig::of(
            piece,
            &crate::test_support::rig_spec(&[("rifle", u32::try_from(layout.len()).unwrap())]),
        );
        for (slot, magazine) in layout.iter().enumerate() {
            if let Some(magazine) = magazine {
                rig.put(slot, full(magazine));
            }
        }
        rig
    }

    /// A player with `slots` on the rig and `inventory` in the pack, wearing `backpack`.
    fn player(slots: &[Option<&str>], inventory: Vec<Item>) -> Loadout {
        let layout: Vec<Option<Magazine>> = slots.iter().map(|s| s.map(full)).collect();
        loadout(mag_of("held", "rifle", 30, 10), &layout)
            .with_backpack(id("pack"))
            .with_inventory(inventory)
    }

    fn body(rig: Option<Rig>, carried: Vec<Item>) -> Remains {
        Remains {
            rig,
            backpack: None,
            carried,
        }
    }

    #[test]
    fn taking_a_magazine_from_a_body_puts_it_in_the_inventory_and_off_the_body() {
        let mut loadout = player(&[None], vec![bandage()]);
        let mut remains = body(
            None,
            vec![
                bandage(),
                mag_item("loot"),
                Item::Other(Piece::new(id("rag"))),
            ],
        );

        let moved = loadout.move_item(Some(&mut remains), Source::BodyCarried(1), Place::Inventory);

        assert_eq!(moved, Ok(()));
        assert_eq!(loadout.inventory(), [bandage(), mag_item("loot")]);
        assert_eq!(
            remains.carried,
            [bandage(), Item::Other(Piece::new(id("rag")))]
        );
    }

    fn inventory_item(kind: u8, n: usize) -> Item {
        let item = format!("i{n}");
        let partial = 1 + u32::try_from(n % 29).unwrap();
        match kind {
            0 => Item::Magazine(mag_of(&item, "rifle", 30, partial)),
            1 => Item::Other(Piece::worn(id(&item), worn_by(n))),
            2 => Item::AmmoBox(crate::test_support::ammo_box_of(
                &item,
                5 + u32::try_from(n).unwrap(),
                1000,
            )),
            3 => Item::Weapon(
                rifle_with(mag_of(&format!("{item}_in"), "rifle", 30, partial))
                    .with_wear(Some(worn_by(n))),
            ),
            _ => Item::Rig(Piece::worn(id(&item), worn_by(n))),
        }
    }

    proptest! {
        #[test]
        fn a_take_from_a_body_is_accepted_at_any_carried_weight(
            kinds in proptest::collection::vec(0u8..5, 0..60),
            slots_full in any::<bool>(),
        ) {
            let carried: Vec<Item> = kinds
                .iter()
                .enumerate()
                .map(|(n, kind)| inventory_item(*kind, n))
                .collect();
            let slots: &[Option<&str>] = if slots_full {
                &[Some("a"), Some("b")]
            } else {
                &[None, None]
            };
            let mut loadout = player(slots, carried.clone());
            let heavy = Item::Other(Piece::new(id("two_kg_item")));
            let mut remains = body(None, vec![heavy.clone()]);

            let moved =
                loadout.move_item(Some(&mut remains), Source::BodyCarried(0), Place::Inventory);

            prop_assert_eq!(moved, Ok(()));
            prop_assert_eq!(loadout.inventory().len(), carried.len() + 1);
            prop_assert_eq!(loadout.inventory().last(), Some(&heavy));
            prop_assert_eq!(&loadout.inventory()[..carried.len()], carried.as_slice());
            prop_assert!(remains.carried.is_empty());
        }
    }

    #[test]
    fn a_magazine_moves_from_the_inventory_to_a_free_slot() {
        let mut loadout = player(
            &[Some("a"), None, Some("b")],
            vec![bandage(), mag_item("m")],
        );

        let moved = loadout.move_item(None, Source::Inventory(1), Place::MagazineSlots);

        assert_eq!(moved, Ok(()));
        assert_eq!(
            slot_items(&loadout),
            [
                Some("a".to_owned()),
                Some("m".to_owned()),
                Some("b".to_owned())
            ]
        );
        assert_eq!(loadout.inventory(), [bandage()]);
    }

    #[test]
    fn a_magazine_goes_to_the_first_of_several_free_slots() {
        let mut loadout = player(&[None, None, Some("b")], vec![mag_item("m")]);

        loadout
            .move_item(None, Source::Inventory(0), Place::MagazineSlots)
            .expect("a slot is free");

        assert_eq!(
            slot_items(&loadout),
            [Some("m".to_owned()), None, Some("b".to_owned())]
        );
        assert_eq!(loadout.inventory(), []);
    }

    #[test]
    fn beginning_a_hand_reload_takes_the_magazine_into_hand_and_off_the_inventory() {
        let mut loadout = player(&[None], vec![bandage(), mag_item("m"), mag_item("n")]);

        let begun = loadout.begin_hand_reload(1);

        assert_eq!(begun, Ok(()));
        assert_eq!(loadout.staged(), Some(&full("m")));
        assert_eq!(loadout.inventory(), [bandage(), mag_item("n")]);
        assert_eq!(
            loadout.rifle().magazine(),
            Some(&mag_of("held", "rifle", 30, 9)),
            "the rifle keeps its magazine until the reload finishes"
        );
    }

    #[test]
    fn finishing_a_hand_reload_seats_the_staged_magazine_and_stows_the_ejected_one() {
        let mut loadout = player(&[Some("a")], vec![bandage(), mag_item("m")]);
        loadout.begin_hand_reload(1).expect("the magazine fits");

        let finished = loadout.finish_hand_reload();

        assert!(finished);
        assert_eq!(rifle_item(&loadout), "m");
        assert_eq!(loadout.staged(), None);
        assert_eq!(
            loadout.inventory(),
            [bandage(), Item::Magazine(mag_of("held", "rifle", 30, 9))]
        );
        assert_eq!(
            slot_items(&loadout),
            [Some("a".to_owned())],
            "the rig is untouched"
        );
    }

    #[test]
    fn finishing_a_hand_reload_with_nothing_staged_changes_nothing() {
        let mut loadout = player(&[Some("a")], vec![mag_item("m")]);
        let before = loadout.clone();

        let finished = loadout.finish_hand_reload();

        assert!(!finished);
        assert_eq!(loadout, before);
    }

    #[test]
    fn cancelling_a_hand_reload_returns_the_staged_magazine_to_the_end_of_the_inventory() {
        let mut loadout = player(&[None], vec![mag_item("m"), bandage()]);
        loadout.begin_hand_reload(0).expect("the magazine fits");

        loadout.cancel_hand_reload();

        assert_eq!(loadout.staged(), None);
        assert_eq!(loadout.inventory(), [bandage(), mag_item("m")]);
        assert_eq!(rifle_item(&loadout), "held");
    }

    #[test]
    fn a_hand_reload_of_a_bandage_or_a_wrong_well_magazine_is_refused() {
        let wrong_well = Item::Magazine(mag_of("pistol_mag", "pistol", 15, 15));
        let cases = [
            (bandage(), 0, HandReloadRefused::NotAMagazine),
            (wrong_well, 0, HandReloadRefused::DoesNotFit),
            (mag_item("m"), 1, HandReloadRefused::NoSuchItem),
        ];
        for (item, index, expected) in cases {
            let mut loadout = player(&[Some("a")], vec![item.clone()]);
            let before = loadout.clone();

            let begun = loadout.begin_hand_reload(index);

            assert_eq!(begun, Err(expected), "{item:?} at {index}");
            assert_eq!(loadout, before, "{item:?} at {index}");
        }
    }

    #[test]
    fn a_hand_reload_while_a_magazine_is_staged_is_refused_and_changes_nothing() {
        let mut loadout = player(&[None], vec![mag_item("m"), mag_item("n")]);
        loadout.begin_hand_reload(0).expect("the magazine fits");
        let before = loadout.clone();

        let begun = loadout.begin_hand_reload(0);

        assert_eq!(begun, Err(HandReloadRefused::Busy));
        assert_eq!(loadout, before);
    }

    #[test]
    fn reload_with_empty_slots_and_a_full_magazine_in_the_inventory_does_nothing() {
        let mut loadout = player(&[None, None], vec![mag_item("spare")]);
        let before = loadout.clone();

        assert!(!loadout.can_reload());
        let reloaded = loadout.reload();

        assert!(!reloaded);
        assert_eq!(loadout, before);
    }

    #[test]
    fn a_bandage_to_the_slots_is_refused_and_changes_nothing() {
        let others = [
            bandage(),
            Item::Weapon(rifle_with(full("in_rifle"))),
            Item::AmmoBox(crate::test_support::ammo_box("ball", 20)),
            Item::Rig(Piece::new(id("spare_rig"))),
        ];
        for item in others {
            let mut loadout = player(&[None, Some("a")], vec![item.clone()]);
            let before = loadout.clone();

            let moved = loadout.move_item(None, Source::Inventory(0), Place::MagazineSlots);

            assert_eq!(moved, Err(MoveRefused::NotAMagazine), "{item:?}");
            assert_eq!(loadout, before, "{item:?}");
        }
        let mut loadout = player(&[None], vec![]);
        let mut remains = body(Some(rig_holding("body_rig", &[Some("x")])), vec![]);
        let (before, remains_before) = (loadout.clone(), remains.clone());

        let moved = loadout.move_item(Some(&mut remains), Source::BodyRig, Place::MagazineSlots);

        assert_eq!(moved, Err(MoveRefused::NotAMagazine), "a body's rig");
        assert_eq!(loadout, before);
        assert_eq!(remains, remains_before);
    }

    #[test]
    fn a_magazine_to_full_slots_is_refused_and_changes_nothing() {
        for slots in [&[Some("a"), Some("b")][..], &[]] {
            let mut loadout = player(slots, vec![mag_item("m")]);
            let before = loadout.clone();

            let moved = loadout.move_item(None, Source::Inventory(0), Place::MagazineSlots);

            assert_eq!(moved, Err(MoveRefused::NoFreeSlot), "{slots:?}");
            assert_eq!(loadout, before, "{slots:?}");
        }
    }

    #[test]
    fn a_magazine_from_a_slot_goes_to_the_end_of_the_inventory() {
        let mut loadout = player(&[Some("a"), Some("b")], vec![bandage()]);

        loadout
            .move_item(None, Source::MagazineSlot(0), Place::Inventory)
            .expect("the slot holds a magazine");

        assert_eq!(slot_items(&loadout), [None, Some("b".to_owned())]);
        assert_eq!(loadout.inventory(), [bandage(), mag_item("a")]);
    }

    #[test]
    fn a_source_holding_nothing_is_refused_and_changes_nothing() {
        let sources = [
            Source::Inventory(1),
            Source::MagazineSlot(1),
            Source::MagazineSlot(9),
            Source::BodyCarried(1),
            Source::BodyMagazineSlot(0),
            Source::BodyMagazineSlot(9),
            Source::BodyRig,
            Source::BodyBackpack,
        ];
        for source in sources {
            for place in [Place::Inventory, Place::MagazineSlots, Place::Body] {
                let mut loadout = player(&[Some("a"), None], vec![bandage()]);
                let mut remains = body(None, vec![bandage()]);
                let (loadout_before, remains_before) = (loadout.clone(), remains.clone());

                let moved = loadout.move_item(Some(&mut remains), source, place);

                assert_eq!(
                    moved,
                    Err(MoveRefused::NoSuchItem),
                    "{source:?} to {place:?}"
                );
                assert_eq!(loadout, loadout_before, "{source:?} to {place:?}");
                assert_eq!(remains, remains_before, "{source:?} to {place:?}");
            }
        }
    }

    #[test]
    fn an_empty_slot_of_a_bodys_rig_holds_nothing_to_move() {
        let rig = rig_holding("body_rig", &[Some("x"), None, Some("y")]);
        let mut loadout = player(&[None], vec![bandage()]);
        let mut remains = body(Some(rig), vec![]);
        let (loadout_before, remains_before) = (loadout.clone(), remains.clone());

        let moved = loadout.move_item(
            Some(&mut remains),
            Source::BodyMagazineSlot(1),
            Place::Inventory,
        );

        assert_eq!(moved, Err(MoveRefused::NoSuchItem));
        assert_eq!(loadout, loadout_before);
        assert_eq!(remains, remains_before);
    }

    #[test]
    fn a_body_source_or_place_with_no_body_is_refused_and_changes_nothing() {
        let moves = [
            (Source::BodyCarried(0), Place::Inventory),
            (Source::BodyMagazineSlot(0), Place::MagazineSlots),
            (Source::BodyRig, Place::Inventory),
            (Source::BodyBackpack, Place::Inventory),
            (Source::Inventory(0), Place::Body),
        ];
        for (from, to) in moves {
            let mut loadout = player(&[None], vec![bandage()]);
            let before = loadout.clone();

            let moved = loadout.move_item(None, from, to);

            assert_eq!(moved, Err(MoveRefused::NoBody), "{from:?} to {to:?}");
            assert_eq!(loadout, before, "{from:?} to {to:?}");
        }
    }

    #[test]
    fn an_inventory_item_moves_to_the_end_of_the_body_s_carried_items() {
        let mut loadout = player(&[None], vec![bandage(), mag_item("m")]);
        let mut remains = body(None, vec![Item::Other(Piece::new(id("rag")))]);

        let moved = loadout.move_item(Some(&mut remains), Source::Inventory(0), Place::Body);

        assert_eq!(moved, Ok(()));
        assert_eq!(loadout.inventory(), [mag_item("m")]);
        assert_eq!(
            remains.carried,
            [Item::Other(Piece::new(id("rag"))), bandage()]
        );
    }

    #[test]
    fn a_magazine_in_the_bodys_rig_goes_to_the_inventory_or_a_free_slot() {
        let rig = rig_holding("body_rig", &[Some("x"), None, Some("y")]);
        let mut loadout = player(&[None], vec![]);
        let mut remains = body(Some(rig), vec![]);

        let to_pack = loadout.move_item(
            Some(&mut remains),
            Source::BodyMagazineSlot(2),
            Place::Inventory,
        );
        let to_slot = loadout.move_item(
            Some(&mut remains),
            Source::BodyMagazineSlot(0),
            Place::MagazineSlots,
        );

        assert_eq!((to_pack, to_slot), (Ok(()), Ok(())));
        assert_eq!(loadout.inventory(), [mag_item("y")]);
        assert_eq!(slot_items(&loadout), [Some("x".to_owned())]);
        let left: Vec<&Magazine> = remains.rig.as_ref().unwrap().magazines().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn taking_a_bodys_backpack_puts_its_item_in_the_inventory() {
        let mut loadout = player(&[None], vec![]);
        let mut remains = Remains {
            backpack: Some(Piece::new(id("backpack_small"))),
            ..Remains::default()
        };

        let moved = loadout.move_item(Some(&mut remains), Source::BodyBackpack, Place::Inventory);

        assert_eq!(moved, Ok(()));
        assert_eq!(
            loadout.inventory(),
            [Item::Other(Piece::new(id("backpack_small")))]
        );
        assert_eq!(remains.backpack, None);
        assert_eq!(loadout.backpack(), Some(&id("pack")));
    }

    #[test]
    fn taking_a_bodys_rig_leaves_its_magazines_on_the_body() {
        let rig = rig_holding("body_rig", &[Some("x"), None, Some("y")]);
        let mut loadout = player(&[None], vec![]);
        let mut remains = body(Some(rig), vec![bandage()]);

        let taken = loadout.move_item(Some(&mut remains), Source::BodyRig, Place::Inventory);

        assert_eq!(taken, Ok(()));
        assert_eq!(loadout.inventory(), [Item::Rig(Piece::new(id("body_rig")))]);
        assert_eq!(remains.rig, None);
        assert_eq!(
            remains.carried,
            [bandage(), mag_item("x"), mag_item("y")],
            "the magazines stay on the body, after what it carried"
        );
        let carried = loadout.move_item(Some(&mut remains), Source::Inventory(0), Place::Body);
        assert_eq!(carried, Ok(()));
        assert_eq!(
            remains.carried,
            [
                bandage(),
                mag_item("x"),
                mag_item("y"),
                Item::Rig(Piece::new(id("body_rig")))
            ]
        );
        assert_eq!(loadout.inventory(), []);
    }

    /// Every leaf item the player and the body hold, wherever it sits, as sorted labels.
    fn leaves(loadout: &Loadout, remains: &Remains) -> Vec<String> {
        fn item(out: &mut Vec<String>, item: &Item) {
            match item {
                Item::Weapon(rifle) => out.push(format!(
                    "mag {} {} gun {:?}",
                    rifle.magazine().unwrap().item(),
                    rifle.magazine().unwrap().rounds(),
                    rifle.wear()
                )),
                Item::Magazine(m) => out.push(format!("mag {} {}", m.item(), m.rounds())),
                Item::AmmoBox(held) => out.push(format!("box {} {}", held.round(), held.count())),
                Item::Rig(rig) => out.push(format!("rig {} {:?}", rig.id, rig.wear)),
                Item::Other(held) => out.push(format!("other {} {:?}", held.id, held.wear)),
            }
        }
        fn rig_leaves(out: &mut Vec<String>, rig: &Rig) {
            out.push(format!("rig {} {:?}", rig.item(), rig.piece().wear));
            out.extend(
                rig.magazines()
                    .map(|m| format!("mag {} {}", m.item(), m.rounds())),
            );
        }

        let held = loadout.rifle().magazine().unwrap();
        let mut out = vec![format!("mag {} {}", held.item(), held.rounds())];
        out.extend(
            loadout
                .staged()
                .map(|m| format!("mag {} {}", m.item(), m.rounds())),
        );
        for slot in WeaponSlot::ALL {
            out.extend(
                loadout
                    .weapon(slot)
                    .map(|gun| format!("worn gun {:?} {:?}", gun.item(), gun.wear())),
            );
        }
        rig_leaves(&mut out, loadout.rig());
        out.extend(
            loadout
                .backpack_piece()
                .map(|b| format!("other {} {:?}", b.id, b.wear)),
        );
        loadout.inventory().iter().for_each(|i| item(&mut out, i));
        if let Some(rig) = &remains.rig {
            rig_leaves(&mut out, rig);
        }
        out.extend(
            remains
                .backpack
                .iter()
                .map(|b| format!("other {} {:?}", b.id, b.wear)),
        );
        remains.carried.iter().for_each(|i| item(&mut out, i));
        out.sort();
        out
    }

    fn source_of(kind: u8, index: usize) -> Source {
        match kind {
            0 => Source::Inventory(index),
            1 => Source::MagazineSlot(index),
            2 => Source::BodyCarried(index),
            3 => Source::BodyMagazineSlot(index),
            4 => Source::BodyRig,
            _ => Source::BodyBackpack,
        }
    }

    fn place_of(kind: u8) -> Place {
        match kind {
            0 => Place::Inventory,
            1 => Place::MagazineSlots,
            _ => Place::Body,
        }
    }

    proptest! {
        #[test]
        fn any_move_sequence_keeps_every_item_exactly_once(
            kinds in proptest::collection::vec(0u8..5, 0..5),
            body_kinds in proptest::collection::vec(0u8..5, 0..5),
            slots in proptest::collection::vec(any::<bool>(), 0..4),
            body_slots in proptest::collection::vec(any::<bool>(), 0..4),
            body_has_rig in any::<bool>(),
            body_has_backpack in any::<bool>(),
            with_body in proptest::collection::vec(any::<bool>(), 12),
            moves in proptest::collection::vec((0u8..6, 0usize..6, 0u8..3), 0..12),
            reload_steps in proptest::collection::vec((0u8..4, 0usize..6), 12),
            wear_steps in proptest::collection::vec(0usize..6, 12),
        ) {
            let names: Vec<String> = (0..slots.len()).map(|n| format!("s{n}")).collect();
            let layout: Vec<Option<&str>> = slots
                .iter()
                .zip(&names)
                .map(|(held, name)| held.then_some(name.as_str()))
                .collect();
            let inventory = kinds.iter().enumerate().map(|(n, k)| inventory_item(*k, n)).collect();
            let mut loadout = Loadout::new(
                rifle_with(mag_of("held", "rifle", 30, 10)).with_wear(Some(Wear::Condition(77))),
                rig_holding_piece(Piece::worn(id("rig"), Wear::Condition(44)), &layout),
            )
            .with_backpack_piece(Piece::worn(id("pack"), Wear::Condition(33)))
            .with_inventory(inventory);
            let body_names: Vec<String> = (0..body_slots.len()).map(|n| format!("b{n}")).collect();
            let body_layout: Vec<Option<&str>> = body_slots
                .iter()
                .zip(&body_names)
                .map(|(held, name)| held.then_some(name.as_str()))
                .collect();
            let mut remains = Remains {
                rig: body_has_rig.then(|| {
                    rig_holding_piece(Piece::worn(id("body_rig"), Wear::Condition(11)), &body_layout)
                }),
                backpack: body_has_backpack
                    .then(|| Piece::worn(id("body_pack"), Wear::Condition(22))),
                carried: body_kinds
                    .iter()
                    .enumerate()
                    .map(|(n, k)| inventory_item(*k, 100 + n))
                    .collect(),
            };
            let expected = leaves(&loadout, &remains);
            let mut defs = BTreeMap::from([
                (id("rig"), rig_def(5)),
                (id("body_rig"), rig_def(5)),
                (id("pack"), pack_def(serde_json::json!([]))),
                (id("body_pack"), pack_def(serde_json::json!([]))),
            ]);
            for held in loadout.inventory().iter().chain(&remains.carried) {
                match held {
                    Item::Rig(piece) => {
                        defs.insert(piece.id.clone(), rig_def(5));
                    }
                    Item::Other(piece) => {
                        defs.insert(piece.id.clone(), pack_def(serde_json::json!([])));
                    }
                    _ => {}
                }
            }

            for ((((kind, index, place), has_body), (step, at)), wear_at) in
                moves.into_iter().zip(with_body).zip(reload_steps).zip(wear_steps)
            {
                let (loadout_before, remains_before) = (loadout.clone(), remains.clone());
                let result = loadout.move_item(
                    has_body.then_some(&mut remains),
                    source_of(kind, index),
                    place_of(place),
                );

                if result.is_err() {
                    prop_assert_eq!(&loadout, &loadout_before);
                    prop_assert_eq!(&remains, &remains_before);
                }
                prop_assert_eq!(leaves(&loadout, &remains), expected.clone());

                let before_reload = loadout.clone();
                let changed = match step {
                    0 => loadout.reload(),
                    1 => loadout.begin_hand_reload(at).is_ok(),
                    2 => loadout.finish_hand_reload(),
                    _ => {
                        loadout.cancel_hand_reload();
                        before_reload.staged().is_some()
                    }
                };

                if !changed {
                    prop_assert_eq!(&loadout, &before_reload);
                }
                prop_assert_eq!(leaves(&loadout, &remains), expected.clone());

                let before_wear = loadout.clone();
                let worn = loadout.wear(|item| defs.get(item), wear_at);
                if worn.is_err() {
                    prop_assert_eq!(&loadout, &before_wear);
                }
                prop_assert_eq!(leaves(&loadout, &remains), expected.clone());
            }
        }
    }

    fn def(mut value: serde_json::Value) -> ItemDef {
        value["name"] = serde_json::json!("Thing");
        serde_json::from_value(value).expect("the test definition is valid")
    }

    fn rig_def(slots: u32) -> ItemDef {
        def(serde_json::json!({
            "class": "gear", "size": [3, 3], "weight": 0.0, "rig": {"magazine_slots": {"rifle": slots}}
        }))
    }

    fn pack_def(stats: serde_json::Value) -> ItemDef {
        def(serde_json::json!({
            "class": "gear", "size": [3, 3], "weight": 0.0, "backpack": {}, "stats": stats
        }))
    }

    fn weighing(kg: f32) -> ItemDef {
        def(serde_json::json!({"class": "tool", "size": [1, 1], "weight": kg}))
    }

    /// Definitions for the ids a wear test names; any id not listed has none.
    fn defs(listed: &[(&str, ItemDef)]) -> std::collections::BTreeMap<ItemId, ItemDef> {
        listed
            .iter()
            .map(|(name, def)| (id(name), def.clone()))
            .collect()
    }

    fn wear_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
        defs(&[
            ("rig", rig_def(3)),
            ("rig_five", rig_def(5)),
            ("rig_two", rig_def(2)),
            ("pack", pack_def(serde_json::json!([]))),
            ("bandage", weighing(0.1)),
        ])
    }

    /// A player wearing the 3-slot `rig` and the backpack `pack`, holding `inventory`.
    fn wearer(slots: &[Option<&str>], inventory: Vec<Item>) -> Loadout {
        player(slots, inventory)
    }

    #[test]
    fn wearing_a_five_slot_rig_puts_the_three_slot_in_its_inventory_place() {
        let defs = wear_defs();
        let mut loadout = wearer(
            &[None, None, None],
            vec![bandage(), Item::Rig(Piece::new(id("rig_five"))), bandage()],
        );

        let worn = loadout.wear(|item| defs.get(item), 1);

        assert_eq!(worn, Ok(Worn::Rig));
        assert_eq!(loadout.rig().item(), &id("rig_five"));
        assert_eq!(loadout.rig().slots().len(), 5);
        assert_eq!(
            loadout.inventory(),
            [bandage(), Item::Rig(Piece::new(id("rig"))), bandage()]
        );
    }

    #[test]
    fn a_rig_swap_appends_the_old_rigs_magazines_in_slot_order_and_leaves_the_new_rig_empty() {
        let defs = wear_defs();
        let mut loadout = wearer(
            &[Some("a"), None, Some("b")],
            vec![
                bandage(),
                Item::Rig(Piece::new(id("rig_five"))),
                Item::Other(Piece::new(id("rag"))),
            ],
        );

        let worn = loadout.wear(|item| defs.get(item), 1);

        assert_eq!(worn, Ok(Worn::Rig));
        assert_eq!(
            loadout.inventory(),
            [
                bandage(),
                Item::Rig(Piece::new(id("rig"))),
                Item::Other(Piece::new(id("rag"))),
                mag_item("a"),
                mag_item("b"),
            ]
        );
        assert_eq!(slot_items(&loadout), [None, None, None, None, None]);
        assert_eq!(loadout.rig().free_slots(), 5);
    }

    #[test]
    fn a_rig_swap_over_capacity_still_un_equips_every_magazine() {
        let mut defs = wear_defs();
        defs.insert(id("anvil"), weighing(500.0));
        let lookup = |item: &ItemId| defs.get(item).or_else(|| defs.get(&id("bandage")));
        let mut loadout = wearer(
            &[Some("a"), Some("b"), None],
            vec![
                Item::Other(Piece::new(id("anvil"))),
                Item::Rig(Piece::new(id("rig_two"))),
            ],
        );
        let capacity = resolve(
            Stat::CarryCapacity,
            30.0,
            0.0,
            &equipment_contributions(&loadout, lookup).expect("worn gear is defined"),
        );
        assert!(
            crate::load::load(&loadout, &id("rifle"), lookup).expect("all defined") > capacity,
            "the player starts over capacity"
        );

        let worn = loadout.wear(lookup, 1);

        assert_eq!(worn, Ok(Worn::Rig));
        assert_eq!(
            loadout.inventory(),
            [
                Item::Other(Piece::new(id("anvil"))),
                Item::Rig(Piece::new(id("rig"))),
                mag_item("a"),
                mag_item("b"),
            ]
        );
    }

    #[test]
    fn after_wearing_a_ten_kg_backpack_capacity_resolves_to_35() {
        let defs = defs(&[
            ("rig", rig_def(3)),
            (
                "pack5",
                pack_def(serde_json::json!([{"stat": "carry_capacity", "add": 5.0}])),
            ),
            (
                "pack10",
                pack_def(serde_json::json!([{"stat": "carry_capacity", "add": 10.0}])),
            ),
        ]);
        let mut loadout = wearer(&[None], vec![Item::Other(Piece::new(id("pack10")))]);
        loadout = loadout.with_backpack(id("pack5"));
        let capacity = |loadout: &Loadout| {
            let worn = equipment_contributions(loadout, |item| defs.get(item))
                .expect("worn gear is defined");
            resolve(Stat::CarryCapacity, 25.0, 0.0, &worn)
        };
        assert_eq!(capacity(&loadout), 30.0);

        let worn = loadout.wear(|item| defs.get(item), 0);

        assert_eq!(worn, Ok(Worn::Backpack));
        assert_eq!(capacity(&loadout), 35.0);
    }

    #[test]
    fn wearing_a_twenty_percent_backpack_resolves_30_to_36() {
        let defs = defs(&[
            ("rig", rig_def(3)),
            (
                "frame",
                pack_def(serde_json::json!([{"stat": "carry_capacity", "scale": 1.2}])),
            ),
        ]);
        let mut loadout = Loadout::new(
            rifle_with(mag_of("held", "rifle", 30, 10)),
            Rig::new(id("rig"), &crate::test_support::rig_spec(&[("rifle", 3)])),
        )
        .with_inventory(vec![Item::Other(Piece::new(id("frame")))]);

        let worn = loadout.wear(|item| defs.get(item), 0);

        assert_eq!(worn, Ok(Worn::Backpack));
        let contributions =
            equipment_contributions(&loadout, |item| defs.get(item)).expect("worn gear is defined");
        let capacity = resolve(Stat::CarryCapacity, 30.0, 0.0, &contributions);
        assert!((capacity - 36.0).abs() < 1e-4, "{capacity}");
    }

    #[test]
    fn a_backpack_swap_keeps_the_inventory_and_puts_the_old_pack_in_its_place() {
        let defs = defs(&[
            ("rig", rig_def(3)),
            ("pack", pack_def(serde_json::json!([]))),
            ("pack_big", pack_def(serde_json::json!([]))),
        ]);
        let mut loadout = wearer(
            &[Some("a"), None, Some("b")],
            vec![
                bandage(),
                Item::Other(Piece::new(id("pack_big"))),
                bandage(),
            ],
        );
        let rifle_before = loadout.rifle().clone();
        let rig_before = loadout.rig().clone();

        let worn = loadout.wear(|item| defs.get(item), 1);

        assert_eq!(worn, Ok(Worn::Backpack));
        assert_eq!(loadout.backpack(), Some(&id("pack_big")));
        assert_eq!(
            loadout.inventory(),
            [bandage(), Item::Other(Piece::new(id("pack"))), bandage()]
        );
        assert_eq!(loadout.rig(), &rig_before);
        assert_eq!(loadout.rifle(), &rifle_before);
    }

    #[test]
    fn wearing_a_magazine_is_refused_and_changes_nothing() {
        let defs = wear_defs();
        let items = [
            mag_item("m"),
            bandage(),
            Item::Weapon(rifle_with(full("in_rifle"))),
            Item::AmmoBox(crate::test_support::ammo_box("ball", 20)),
            Item::Other(Piece::new(id("no_such_definition"))),
            Item::Rig(Piece::new(id("no_such_rig_definition"))),
            Item::Rig(Piece::new(id("pack"))),
            Item::Other(Piece::new(id("rig_five"))),
        ];
        for item in items {
            let mut loadout = wearer(&[Some("a")], vec![item.clone()]);
            let before = loadout.clone();

            let worn = loadout.wear(|item| defs.get(item), 0);

            assert_eq!(worn, Err(WearRefused::NotWearable), "{item:?}");
            assert_eq!(loadout, before, "{item:?}");
        }
    }

    #[test]
    fn wearing_from_an_index_holding_nothing_is_refused_and_changes_nothing() {
        let defs = wear_defs();
        for index in [1, 7] {
            let mut loadout = wearer(&[Some("a")], vec![Item::Rig(Piece::new(id("rig_five")))]);
            let before = loadout.clone();

            let worn = loadout.wear(|item| defs.get(item), index);

            assert_eq!(worn, Err(WearRefused::NoSuchItem), "{index}");
            assert_eq!(loadout, before, "{index}");
        }
    }

    #[test]
    fn wearing_a_backpack_with_none_worn_leaves_nothing_behind() {
        let defs = wear_defs();
        let mut loadout = Loadout::new(
            rifle_with(mag_of("held", "rifle", 30, 10)),
            Rig::new(id("rig"), &crate::test_support::rig_spec(&[("rifle", 3)])),
        )
        .with_inventory(vec![bandage(), Item::Other(Piece::new(id("pack")))]);

        let worn = loadout.wear(|item| defs.get(item), 1);

        assert_eq!(worn, Ok(Worn::Backpack));
        assert_eq!(loadout.backpack(), Some(&id("pack")));
        assert_eq!(loadout.inventory(), [bandage()]);
    }

    #[test]
    fn a_rig_swap_leaves_the_rifles_magazine_in_the_rifle() {
        let defs = wear_defs();
        let mut loadout = wearer(
            &[Some("a"), Some("b"), None],
            vec![Item::Rig(Piece::new(id("rig_five")))],
        );
        let rifle_before = loadout.rifle().clone();

        let worn = loadout.wear(|item| defs.get(item), 0);

        assert_eq!(worn, Ok(Worn::Rig));
        assert_eq!(loadout.rifle(), &rifle_before);
    }

    #[test]
    fn worn_of_names_the_kind_of_a_rig_or_backpack_and_nothing_else() {
        let defs = wear_defs();
        let cases = [
            (Item::Rig(Piece::new(id("rig_five"))), Some(Worn::Rig)),
            (Item::Other(Piece::new(id("pack"))), Some(Worn::Backpack)),
            (mag_item("m"), None),
            (bandage(), None),
            (Item::Weapon(rifle_with(full("in_rifle"))), None),
            (Item::Rig(Piece::new(id("no_such_definition"))), None),
            (Item::Other(Piece::new(id("no_such_definition"))), None),
            (Item::Rig(Piece::new(id("pack"))), None),
            (Item::Other(Piece::new(id("rig_five"))), None),
        ];

        for (item, expected) in cases {
            let named = Worn::of(&item, |item| defs.get(item));

            assert_eq!(named, expected, "{item:?}");
        }
    }

    /// Definitions for the ids the conservation property wears: by the number after `i`.
    struct ConservationDefs {
        rigs: Vec<ItemDef>,
        pack: ItemDef,
        plain: ItemDef,
    }

    impl ConservationDefs {
        fn new() -> Self {
            Self {
                rigs: (0..5).map(rig_def).collect(),
                pack: pack_def(serde_json::json!([])),
                plain: weighing(0.0),
            }
        }

        fn lookup(&self, item: &ItemId) -> Option<&ItemDef> {
            match item.as_str() {
                "rig" => Some(&self.rigs[3]),
                "pack" | "body_pack" => Some(&self.pack),
                name => {
                    let n: usize = name.strip_prefix('i')?.parse().ok()?;
                    match n % 3 {
                        0 => Some(&self.plain),
                        1 => Some(&self.rigs[n % 5]),
                        _ => Some(&self.pack),
                    }
                }
            }
        }
    }

    proptest! {
        #[test]
        fn any_wear_and_move_sequence_keeps_every_item_exactly_once(
            kinds in proptest::collection::vec(0u8..5, 0..6),
            body_kinds in proptest::collection::vec(0u8..5, 0..4),
            slots in proptest::collection::vec(any::<bool>(), 0..4),
            ops in proptest::collection::vec((any::<bool>(), 0usize..7, 0u8..6, 0u8..3), 0..14),
        ) {
            let defs = ConservationDefs::new();
            let names: Vec<String> = (0..slots.len()).map(|n| format!("s{n}")).collect();
            let layout: Vec<Option<&str>> = slots
                .iter()
                .zip(&names)
                .map(|(held, name)| held.then_some(name.as_str()))
                .collect();
            let inventory = kinds.iter().enumerate().map(|(n, k)| inventory_item(*k, n)).collect();
            let mut loadout = player(&layout, inventory);
            let mut remains = Remains {
                rig: None,
                backpack: Some(Piece::new(id("body_pack"))),
                carried: body_kinds
                    .iter()
                    .enumerate()
                    .map(|(n, k)| inventory_item(*k, 100 + n))
                    .collect(),
            };
            let expected = leaves(&loadout, &remains);

            for (wear, index, kind, place) in ops {
                let (loadout_before, remains_before) = (loadout.clone(), remains.clone());
                let refused = if wear {
                    loadout.wear(|item| defs.lookup(item), index).is_err()
                } else {
                    loadout
                        .move_item(Some(&mut remains), source_of(kind, index), place_of(place))
                        .is_err()
                };

                if refused {
                    prop_assert_eq!(&loadout, &loadout_before);
                    prop_assert_eq!(&remains, &remains_before);
                }
                prop_assert_eq!(leaves(&loadout, &remains), expected.clone());
            }
        }
    }

    /// A loadout holding a rifle magazine in the rifle, with a rig of `slots` by kind and
    /// `inventory` in the pack.
    fn kinded_player(slots: &[(&str, u32)], inventory: Vec<Item>) -> Loadout {
        use crate::test_support::{mag_in_slot, rig_spec};

        let rig = Rig::new(id("rig"), &rig_spec(slots));
        Loadout::new(rifle_with(mag_in_slot("held", "rifle", "rifle")), rig)
            .with_inventory(inventory)
    }

    #[test]
    fn a_rifle_magazine_with_only_a_pistol_slot_free_is_refused_and_unchanged() {
        let rifle_mag = Item::Magazine(crate::test_support::mag_in_slot("m", "rifle", "rifle"));
        let mut loadout = kinded_player(&[("pistol", 1)], vec![rifle_mag]);
        let before = loadout.clone();

        let moved = loadout.move_item(None, Source::Inventory(0), Place::MagazineSlots);

        assert_eq!(moved, Err(MoveRefused::NoFreeSlot));
        assert_eq!(loadout, before);
    }

    #[test]
    fn a_magazine_goes_to_a_free_slot_of_its_kind_past_a_free_slot_of_another() {
        let pistol_mag = Item::Magazine(crate::test_support::mag_in_slot("p", "pistol", "pistol"));
        let rifle_mag = Item::Magazine(crate::test_support::mag_in_slot("r", "rifle", "rifle"));
        let mut loadout =
            kinded_player(&[("pistol", 1), ("rifle", 1)], vec![rifle_mag, pistol_mag]);

        let rifle_moved = loadout.move_item(None, Source::Inventory(0), Place::MagazineSlots);
        let pistol_moved = loadout.move_item(None, Source::Inventory(0), Place::MagazineSlots);

        assert_eq!(rifle_moved, Ok(()));
        assert_eq!(pistol_moved, Ok(()));
        assert_eq!(
            slot_items(&loadout),
            [Some("p".to_owned()), Some("r".to_owned())],
            "the pistol slot is first, and the rifle magazine did not take it"
        );
        assert_eq!(loadout.inventory(), []);
    }

    #[test]
    fn a_rifle_magazine_from_a_rifle_slot_goes_back_to_it_when_only_a_pistol_slot_is_otherwise_free()
     {
        let mut loadout = kinded_player(&[("pistol", 1), ("rifle", 1)], vec![]);
        loadout
            .rig
            .stow(crate::test_support::mag_in_slot("r", "rifle", "rifle"))
            .expect("the rifle slot is free");
        let before = loadout.clone();

        let moved = loadout.move_item(None, Source::MagazineSlot(1), Place::MagazineSlots);

        assert_eq!(moved, Ok(()));
        assert_eq!(loadout, before);
    }

    #[test]
    fn a_rifle_magazine_in_a_pistol_slot_cannot_move_to_a_pistol_only_free_slot() {
        let mut loadout = kinded_player(&[("pistol", 1), ("rifle", 1)], vec![]);
        let rifle = |name| crate::test_support::mag_in_slot(name, "rifle", "rifle");
        loadout.rig.put(0, rifle("odd"));
        loadout.rig.put(1, rifle("r"));
        let before = loadout.clone();

        let moved = loadout.move_item(None, Source::MagazineSlot(0), Place::MagazineSlots);

        assert_eq!(moved, Err(MoveRefused::NoFreeSlot));
        assert_eq!(loadout, before);
    }

    #[test]
    fn a_body_carried_rifle_magazine_is_refused_when_only_a_pistol_slot_is_free() {
        let rifle_mag = Item::Magazine(crate::test_support::mag_in_slot("m", "rifle", "rifle"));
        let mut loadout = kinded_player(&[("pistol", 1)], vec![]);
        let mut remains = body(None, vec![rifle_mag]);
        let (before, remains_before) = (loadout.clone(), remains.clone());

        let moved = loadout.move_item(
            Some(&mut remains),
            Source::BodyCarried(0),
            Place::MagazineSlots,
        );

        assert_eq!(moved, Err(MoveRefused::NoFreeSlot));
        assert_eq!(loadout, before);
        assert_eq!(remains, remains_before);
    }

    #[test]
    fn a_magazine_moved_between_slots_keeps_to_its_kind() {
        let mut loadout = kinded_player(&[("pistol", 1), ("rifle", 2)], vec![]);
        let rifle = |name| crate::test_support::mag_in_slot(name, "rifle", "rifle");
        loadout.rig.stow(rifle("a")).expect("a rifle slot is free");
        loadout.rig.stow(rifle("b")).expect("a rifle slot is free");
        let before = loadout.clone();

        let moved = loadout.move_item(None, Source::MagazineSlot(1), Place::MagazineSlots);

        assert_eq!(moved, Ok(()));
        assert_eq!(loadout, before, "it goes back to the first free rifle slot");
    }

    #[test]
    fn reload_takes_a_fitting_magazine_from_any_kind_of_slot() {
        use crate::test_support::mag_in_slot;

        let mut loadout = kinded_player(&[("pistol", 1), ("rifle", 1)], vec![]);
        loadout
            .rig
            .stow(mag_in_slot("pistol_slot_fresh", "rifle", "pistol"))
            .expect("the pistol slot is free");

        let can = loadout.can_reload();
        let reloaded = loadout.reload();

        assert!(can);
        assert!(reloaded);
        assert_eq!(rifle_item(&loadout), "pistol_slot_fresh");
        assert_eq!(
            loadout.rig().magazines().count(),
            0,
            "the slot it left stays free"
        );
        assert_eq!(inventory_magazines(&loadout), ["held"]);
    }

    fn ammo_defs() -> std::collections::BTreeMap<ItemId, ItemDef> {
        use crate::test_support::round_def;

        defs(&[
            ("ball", round_def("5.56x45", 20, 0.01)),
            ("ap", round_def("5.56x45", 20, 0.01)),
            ("nine", round_def("9mm", 20, 0.01)),
            ("bandage", weighing(0.1)),
        ])
    }

    fn box_item(round: &str, count: u32) -> Item {
        Item::AmmoBox(crate::test_support::ammo_box(round, count))
    }

    fn partial(item: &str, rounds: u32) -> Item {
        Item::Magazine(mag_of(item, "rifle", 30, rounds))
    }

    #[test]
    fn load_one_into_one_free_place_fills_it_and_leaves_nine() {
        let defs = ammo_defs();
        let mut loadout = player(&[None], vec![partial("m", 29), box_item("ap", 10)]);

        let step = loadout.load_one(Source::Inventory(0), 1, |item| defs.get(item));

        assert_eq!(step, Ok(LoadStep::MagazineFull));
        let Item::Magazine(loaded) = &loadout.inventory()[0] else {
            panic!("the magazine stays in place: {:?}", loadout.inventory());
        };
        assert_eq!(loaded.rounds(), 30);
        assert_eq!(
            loaded.round_items().last(),
            Some(&id("ap")),
            "the box's round went on top"
        );
        assert_eq!(loadout.inventory()[1], box_item("ap", 9));
    }

    #[test]
    fn load_one_from_a_box_of_another_caliber_is_refused_and_changes_nothing() {
        let defs = ammo_defs();
        let mut loadout = player(&[None], vec![partial("m", 10), box_item("nine", 5)]);
        let before = loadout.clone();

        let step = loadout.load_one(Source::Inventory(0), 1, |item| defs.get(item));

        assert_eq!(step, Err(LoadRefused::WrongCaliber));
        assert_eq!(loadout, before);
    }

    #[test]
    fn load_one_into_a_rig_slot_magazine_loads() {
        let defs = ammo_defs();
        let mut loadout = loadout(
            mag_of("held", "rifle", 30, 10),
            &[None, Some(mag_of("slotted", "rifle", 30, 10))],
        )
        .with_inventory(vec![box_item("ball", 10)]);

        let step = loadout.load_one(Source::MagazineSlot(1), 0, |item| defs.get(item));

        assert_eq!(step, Ok(LoadStep::Loaded));
        let slotted = loadout.rig().slots()[1].as_ref().expect("the slot is kept");
        assert_eq!(slotted.rounds(), 11);
        assert_eq!(loadout.inventory(), [box_item("ball", 9)]);
        assert_eq!(
            loadout.rifle().magazine().unwrap().rounds(),
            9,
            "the rifle is not touched"
        );
    }

    #[test]
    fn load_one_from_a_magazine_or_into_a_box_is_refused() {
        let defs = ammo_defs();
        let inventory = || {
            vec![
                partial("m", 10),
                partial("n", 10),
                box_item("ball", 10),
                Item::Other(Piece::new(id("bandage"))),
            ]
        };
        let cases = [
            (
                Source::Inventory(0),
                1,
                LoadRefused::NotABox,
                "from a magazine",
            ),
            (
                Source::Inventory(0),
                3,
                LoadRefused::NotABox,
                "from a bandage",
            ),
            (Source::Inventory(0), 0, LoadRefused::NotABox, "from itself"),
            (
                Source::Inventory(2),
                2,
                LoadRefused::NotAMagazine,
                "into a box",
            ),
            (
                Source::Inventory(3),
                2,
                LoadRefused::NotAMagazine,
                "into a bandage",
            ),
        ];
        for (magazine, from, expected, label) in cases {
            let mut loadout = player(&[Some("a")], inventory());
            let before = loadout.clone();

            let step = loadout.load_one(magazine, from, |item| defs.get(item));

            assert_eq!(step, Err(expected), "{label}");
            assert_eq!(loadout, before, "{label}");
        }
    }

    #[test]
    fn load_one_from_or_into_nothing_is_refused_as_no_such_item() {
        let defs = ammo_defs();
        let cases = [
            (Source::Inventory(9), 2, "a magazine past the inventory"),
            (Source::MagazineSlot(9), 2, "a slot past the rig"),
            (Source::MagazineSlot(1), 2, "a free slot"),
            (Source::Inventory(0), 9, "a box past the inventory"),
        ];
        for (magazine, from, label) in cases {
            let mut loadout = player(
                &[Some("a"), None],
                vec![partial("m", 10), partial("n", 10), box_item("ball", 10)],
            );
            let before = loadout.clone();

            let step = loadout.load_one(magazine, from, |item| defs.get(item));

            assert_eq!(step, Err(LoadRefused::NoSuchItem), "{label}");
            assert_eq!(loadout, before, "{label}");
        }
    }

    #[test]
    fn load_one_into_a_full_magazine_is_refused_and_changes_nothing() {
        let defs = ammo_defs();
        let mut loadout = player(&[None], vec![partial("m", 30), box_item("ball", 10)]);
        let before = loadout.clone();

        let step = loadout.load_one(Source::Inventory(0), 1, |item| defs.get(item));

        assert_eq!(step, Err(LoadRefused::Full));
        assert_eq!(loadout, before);
    }

    #[test]
    fn load_one_of_the_last_round_removes_the_box_from_the_inventory() {
        let defs = ammo_defs();
        let other = Item::Other(Piece::new(id("other")));
        let mut loadout = player(
            &[None],
            vec![
                partial("m", 10),
                box_item("ball", 2),
                bandage(),
                other.clone(),
            ],
        );

        let first = loadout.load_one(Source::Inventory(0), 1, |item| defs.get(item));
        let second = loadout.load_one(Source::Inventory(0), 1, |item| defs.get(item));

        assert_eq!(first, Ok(LoadStep::Loaded));
        assert_eq!(second, Ok(LoadStep::BoxEmptied));
        assert_eq!(
            loadout.inventory(),
            [partial_loaded("m", 10, "ball", 2), bandage(), other],
            "the items after the box keep their order"
        );
    }

    #[test]
    fn load_one_of_the_last_round_into_the_last_free_place_reports_box_emptied_and_removes_the_box()
    {
        let defs = ammo_defs();
        let mut loadout = player(
            &[None],
            vec![partial("m", 29), box_item("ball", 1), bandage()],
        );

        let step = loadout.load_one(Source::Inventory(0), 1, |item| defs.get(item));

        assert_eq!(step, Ok(LoadStep::BoxEmptied));
        assert_eq!(
            loadout.inventory(),
            [partial_loaded("m", 29, "ball", 1), bandage()]
        );
    }

    #[test]
    fn load_one_from_a_box_before_the_magazine_empties_it_and_keeps_the_magazine_indexed() {
        let defs = ammo_defs();
        let other = Item::Other(Piece::new(id("other")));
        let mut loadout = player(
            &[None],
            vec![box_item("ap", 2), other.clone(), partial("m", 1)],
        );

        let first = loadout.load_one(Source::Inventory(2), 0, |item| defs.get(item));
        let second = loadout.load_one(Source::Inventory(2), 0, |item| defs.get(item));

        assert_eq!(first, Ok(LoadStep::Loaded));
        assert_eq!(second, Ok(LoadStep::BoxEmptied));
        assert_eq!(
            loadout.inventory(),
            [other, partial_loaded("m", 1, "ap", 2)],
            "the box left, the rounds went on top in order"
        );
    }

    /// A 30-round magazine item `item` holding `rounds` of `ball`, with `added` rounds of
    /// `round` loaded on top.
    fn partial_loaded(item: &str, rounds: u32, round: &str, added: u32) -> Item {
        let mut magazine = mag_of(item, "rifle", 30, rounds);
        for _ in 0..added {
            magazine.load(id(round)).expect("room for the added rounds");
        }
        Item::Magazine(magazine)
    }

    use crate::test_support::{firearm, mag_in_slot, rig_spec as kinded_rig_spec, weapon_def};
    use std::collections::BTreeMap;

    /// The rifle, SMG and pistol items by id: the rifle and SMG long guns, the pistol a sidearm.
    fn armed_defs() -> BTreeMap<ItemId, ItemDef> {
        BTreeMap::from([
            (id("rifle_item"), weapon_def("long_gun", "rifle")),
            (id("smg_item"), weapon_def("long_gun", "smg")),
            (id("pistol_item"), weapon_def("sidearm", "pistol")),
        ])
    }

    fn long_rifle(tag: &str) -> Firearm {
        firearm(
            "rifle_item",
            "rifle",
            mag_in_slot(&format!("rifle_mag_{tag}"), "rifle", "rifle"),
        )
    }

    fn short_smg(tag: &str) -> Firearm {
        firearm(
            "smg_item",
            "smg",
            mag_in_slot(&format!("smg_mag_{tag}"), "smg", "pistol"),
        )
    }

    fn side_pistol(tag: &str) -> Firearm {
        firearm(
            "pistol_item",
            "pistol",
            mag_in_slot(&format!("pistol_mag_{tag}"), "pistol", "pistol"),
        )
    }

    fn armed_rig(slots: &[(&str, u32)]) -> Rig {
        Rig::new(id("rig"), &kinded_rig_spec(slots))
    }

    fn the_item_of(loadout: &Loadout, slot: WeaponSlot) -> Option<String> {
        loadout
            .weapon(slot)
            .and_then(Firearm::item)
            .map(|item| item.as_str().to_owned())
    }

    #[test]
    fn the_smg_refuses_a_pistol_magazine() {
        let mut with_a_pistol_magazine = Loadout::holding(
            WeaponSlot::Primary,
            short_smg("held"),
            armed_rig(&[("pistol", 1)]),
        )
        .with_inventory(vec![Item::Magazine(mag_in_slot(
            "pistol_spare",
            "pistol",
            "pistol",
        ))]);
        let mut rig_with_its_own = armed_rig(&[("pistol", 1)]);
        rig_with_its_own
            .stow(mag_in_slot("smg_spare", "smg", "pistol"))
            .expect("the SMG magazine takes a pistol slot");
        let mut with_its_own =
            Loadout::holding(WeaponSlot::Primary, short_smg("held"), rig_with_its_own);

        let by_hand = with_a_pistol_magazine.check_hand_reload(0);
        with_a_pistol_magazine
            .move_item(None, Source::Inventory(0), Place::MagazineSlots)
            .expect("a pistol magazine takes a pistol slot");
        let before = with_a_pistol_magazine.clone();
        let refused = with_a_pistol_magazine.reload();
        let accepted = with_its_own.reload();

        assert_eq!(by_hand, Err(HandReloadRefused::DoesNotFit));
        assert!(!with_a_pistol_magazine.can_reload());
        assert!(!refused, "the SMG takes no pistol magazine");
        assert_eq!(with_a_pistol_magazine, before);
        assert!(accepted, "control: its own magazine on the rig reloads it");
        assert_eq!(
            with_its_own.held_weapon().magazine().unwrap().item(),
            &id("smg_spare")
        );
    }

    #[test]
    fn holding_the_smg_with_only_rifle_magazines_starts_no_reload() {
        let mut rig = armed_rig(&[("rifle", 2)]);
        rig.stow(mag_in_slot("rifle_spare", "rifle", "rifle"))
            .expect("a rifle slot is free");
        let mut loadout = Loadout::new(long_rifle("held"), rig).with_secondary(short_smg("held"));
        let rifle_can_reload = loadout.can_reload();
        let drawn = loadout.switch_to(WeaponSlot::Secondary);
        let before = loadout.clone();

        let reloaded = loadout.reload();

        assert!(rifle_can_reload, "the rifle takes the rifle magazine");
        assert!(drawn);
        assert!(!loadout.can_reload());
        assert!(!reloaded);
        assert_eq!(loadout, before);
    }

    #[test]
    fn equip_puts_rifle_in_secondary_smg_in_primary_pistol_in_sidearm() {
        let defs = armed_defs();
        let rows = [
            (
                "a rifle with the primary taken",
                Loadout::new(short_smg("held"), armed_rig(&[])),
                long_rifle("new"),
                WeaponSlot::Secondary,
            ),
            (
                "an SMG with the primary free",
                Loadout::holding(WeaponSlot::Sidearm, side_pistol("held"), armed_rig(&[])),
                short_smg("new"),
                WeaponSlot::Primary,
            ),
            (
                "a pistol",
                Loadout::new(long_rifle("held"), armed_rig(&[])),
                side_pistol("new"),
                WeaponSlot::Sidearm,
            ),
        ];
        for (what, loadout, weapon, slot) in rows {
            let mut loadout = loadout.with_inventory(vec![Item::Weapon(weapon.clone())]);
            let held = loadout.held_slot();

            let equipped = loadout.equip(None, Source::Inventory(0), |item| defs.get(item));

            assert_eq!(equipped, Ok(slot), "{what}");
            assert_eq!(loadout.weapon(slot), Some(&weapon), "{what}");
            assert_eq!(loadout.inventory(), [], "{what}: the weapon left the pack");
            assert_eq!(loadout.held_slot(), held, "{what}: the hand did not change");
        }
    }

    #[test]
    fn an_smg_with_both_primaries_full_is_refused_and_stays() {
        let defs = armed_defs();
        let mut loadout = Loadout::new(long_rifle("held"), armed_rig(&[]))
            .with_secondary(long_rifle("second"))
            .with_inventory(vec![Item::Weapon(short_smg("spare"))]);
        let before = loadout.clone();

        let refused = loadout.equip(None, Source::Inventory(0), |item| defs.get(item));

        assert_eq!(refused, Err(EquipRefused::NoFreeSlot));
        assert_eq!(loadout, before, "the SMG stays in the inventory");
        assert_eq!(loadout.weapon(WeaponSlot::Sidearm), None);
        loadout = loadout.with_inventory(vec![
            Item::Weapon(short_smg("spare")),
            Item::Weapon(side_pistol("spare")),
        ]);
        let pistol = loadout.equip(None, Source::Inventory(1), |item| defs.get(item));
        assert_eq!(
            pistol,
            Ok(WeaponSlot::Sidearm),
            "the sidearm slot was free all along: a long gun just does not fit it"
        );
    }

    #[test]
    fn equipping_a_bodys_smg_fills_a_free_primary() {
        let defs = armed_defs();
        let mut loadout =
            Loadout::holding(WeaponSlot::Sidearm, side_pistol("held"), armed_rig(&[]));
        let mut body = Remains {
            carried: vec![
                Item::Other(Piece::new(id("bandage"))),
                Item::Weapon(short_smg("body")),
            ],
            ..Remains::default()
        };

        let equipped = loadout.equip(Some(&mut body), Source::BodyCarried(1), |item| {
            defs.get(item)
        });

        assert_eq!(equipped, Ok(WeaponSlot::Primary));
        assert_eq!(
            loadout.weapon(WeaponSlot::Primary),
            Some(&short_smg("body"))
        );
        assert_eq!(body.carried, [Item::Other(Piece::new(id("bandage")))]);
        assert_eq!(loadout.held_slot(), WeaponSlot::Sidearm);
    }

    #[test]
    fn equip_refuses_what_is_not_a_weapon_is_missing_or_has_no_body_and_changes_nothing() {
        let defs = armed_defs();
        let base =
            Loadout::new(long_rifle("held"), armed_rig(&[("rifle", 1)])).with_inventory(vec![
                Item::Other(Piece::new(id("bandage"))),
                Item::Magazine(mag_in_slot("spare", "rifle", "rifle")),
            ]);
        let body = Remains {
            carried: vec![Item::Weapon(short_smg("body"))],
            ..Remains::default()
        };
        let cases = [
            (Source::Inventory(0), true, EquipRefused::NotAWeapon),
            (Source::Inventory(1), true, EquipRefused::NotAWeapon),
            (Source::Inventory(9), true, EquipRefused::NoSuchItem),
            (Source::BodyCarried(5), true, EquipRefused::NoSuchItem),
            (Source::BodyCarried(0), false, EquipRefused::NoBody),
            (Source::MagazineSlot(0), true, EquipRefused::NotAWeapon),
        ];

        for (from, with_body, expected) in cases {
            let mut loadout = base.clone();
            let mut remains = body.clone();

            let refused = loadout.equip(with_body.then_some(&mut remains), from, |item| {
                defs.get(item)
            });

            assert_eq!(refused, Err(expected), "{from:?}");
            assert_eq!(loadout, base, "{from:?}");
            assert_eq!(remains, body, "{from:?}");
        }
    }

    #[test]
    fn switching_to_an_empty_or_held_slot_changes_nothing() {
        let mut loadout =
            Loadout::new(long_rifle("held"), armed_rig(&[])).with_sidearm(side_pistol("held"));
        let before = loadout.clone();

        let empty = loadout.switch_to(WeaponSlot::Secondary);
        let held = loadout.switch_to(WeaponSlot::Primary);

        assert!(!empty);
        assert!(!held);
        assert_eq!(loadout, before);
        assert!(loadout.switch_to(WeaponSlot::Sidearm));
        assert_eq!(loadout.held_slot(), WeaponSlot::Sidearm);
        assert_eq!(
            the_item_of(&loadout, loadout.held_slot()).as_deref(),
            Some("pistol_item")
        );
        assert!(
            loadout.switch_to(WeaponSlot::Primary),
            "and back to the rifle"
        );
        assert_eq!(loadout.held_slot(), WeaponSlot::Primary);
    }

    #[test]
    fn fire_and_reload_act_on_the_held_weapon() {
        let mut rig = armed_rig(&[("pistol", 1), ("rifle", 1)]);
        rig.stow(mag_in_slot("pistol_spare", "pistol", "pistol"))
            .expect("a pistol slot is free");
        rig.stow(mag_in_slot("rifle_spare", "rifle", "rifle"))
            .expect("a rifle slot is free");
        let mut loadout = Loadout::new(long_rifle("held"), rig).with_sidearm(side_pistol("held"));
        let rifle_before = loadout.weapon(WeaponSlot::Primary).cloned();
        assert!(loadout.switch_to(WeaponSlot::Sidearm));

        let shot = loadout.fire();
        let reloaded = loadout.reload();

        assert!(matches!(shot, Shot::Fired(_)), "{shot:?}");
        assert!(reloaded, "the pistol magazine in the rig fits the pistol");
        assert_eq!(loadout.weapon(WeaponSlot::Primary).cloned(), rifle_before);
        assert_eq!(
            loadout.held_weapon().magazine().unwrap().item(),
            &id("pistol_spare"),
            "the rig's pistol magazine, not its rifle one, went in"
        );
        assert_eq!(
            loadout
                .rig()
                .magazines()
                .map(Magazine::item)
                .collect::<Vec<_>>(),
            [&id("rifle_spare")]
        );
    }

    /// Every weapon of `loadout` and `remains` as debug text, in sorted order, so a count of each
    /// can be compared.
    fn every_weapon(loadout: &Loadout, remains: &Remains) -> Vec<String> {
        let worn = [
            WeaponSlot::Primary,
            WeaponSlot::Secondary,
            WeaponSlot::Sidearm,
        ]
        .into_iter()
        .filter_map(|slot| loadout.weapon(slot));
        let packed = loadout.inventory().iter().chain(&remains.carried);
        let mut weapons: Vec<String> = worn
            .map(|weapon| format!("{weapon:?}"))
            .chain(packed.filter_map(|item| match item {
                Item::Weapon(weapon) => Some(format!("{weapon:?}")),
                _ => None,
            }))
            .collect();
        weapons.sort();
        weapons
    }

    fn pack_item(kind: u8, n: usize) -> Item {
        let tag = n.to_string();
        match kind {
            0 => Item::Weapon(long_rifle(&tag)),
            1 => Item::Weapon(short_smg(&tag)),
            2 => Item::Weapon(side_pistol(&tag)),
            _ => Item::Other(Piece::new(id("bandage"))),
        }
    }

    fn slot_of(pick: u8) -> WeaponSlot {
        match pick {
            0 => WeaponSlot::Primary,
            1 => WeaponSlot::Secondary,
            _ => WeaponSlot::Sidearm,
        }
    }

    proptest! {
        #[test]
        fn any_equip_and_switch_sequence_keeps_every_weapon_exactly_once(
            kinds in proptest::collection::vec(0u8..4, 0..6),
            body_kinds in proptest::collection::vec(0u8..4, 0..4),
            ops in proptest::collection::vec((any::<bool>(), 0usize..12, 0u8..3), 0..16),
        ) {
            let defs = armed_defs();
            let mut inventory = vec![Item::Weapon(side_pistol("first"))];
            inventory.extend(kinds.iter().enumerate().map(|(n, kind)| pack_item(*kind, n)));
            let mut loadout = Loadout::new(long_rifle("held"), armed_rig(&[])).with_inventory(inventory);
            let mut remains = Remains {
                carried: body_kinds
                    .iter()
                    .enumerate()
                    .map(|(n, kind)| pack_item(*kind, 100 + n))
                    .collect(),
                ..Remains::default()
            };
            let expected = every_weapon(&loadout, &remains);
            let first = loadout.equip(Some(&mut remains), Source::Inventory(0), |item| defs.get(item));
            prop_assert_eq!(first, Ok(WeaponSlot::Sidearm));

            for (equip, index, pick) in ops {
                let (loadout_before, remains_before) = (loadout.clone(), remains.clone());
                let refused = if equip {
                    let from = if index % 2 == 0 {
                        Source::Inventory(index / 2)
                    } else {
                        Source::BodyCarried(index / 2)
                    };
                    loadout.equip(Some(&mut remains), from, |item| defs.get(item)).is_err()
                } else {
                    !loadout.switch_to(slot_of(pick))
                };

                if refused {
                    prop_assert_eq!(&loadout, &loadout_before);
                    prop_assert_eq!(&remains, &remains_before);
                }
                prop_assert_eq!(every_weapon(&loadout, &remains), expected.clone());
                prop_assert!(loadout.weapon(loadout.held_slot()).is_some());
            }
        }
    }

    proptest! {
        #[test]
        fn take_in_appends_to_the_inventory_at_any_carried_weight(
            kinds in proptest::collection::vec(0u8..5, 0..60),
            incoming in 0u8..5,
        ) {
            let carried: Vec<Item> = kinds
                .iter()
                .enumerate()
                .map(|(n, kind)| inventory_item(*kind, n))
                .collect();
            let mut loadout = loadout(full("rifle_mag"), &[Some(full("slotted")), None])
                .with_backpack(id("pack"))
                .with_inventory(carried.clone());
            let before = loadout.clone();
            let item = inventory_item(incoming, 99);

            loadout.take_in(item.clone());

            let mut expected = carried;
            expected.push(item);
            prop_assert_eq!(loadout.inventory(), expected.as_slice());
            prop_assert_eq!(loadout.rifle(), before.rifle());
            prop_assert_eq!(loadout.rig(), before.rig());
            prop_assert_eq!(loadout.rig().free_slots(), 1);
            prop_assert_eq!(loadout.backpack(), before.backpack());
        }
    }

    proptest! {
        #[test]
        fn loading_to_a_stop_moves_exactly_the_rounds_that_fit(
            held in 0u32..30,
            boxed in 1u32..=20,
        ) {
            let free = 30 - held;
            let defs = ammo_defs();
            let mut loadout = player(&[None], vec![partial("m", held), box_item("ball", boxed)]);

            let mut steps = 0;
            let last = loop {
                let step = loadout
                    .load_one(Source::Inventory(0), 1, |item| defs.get(item))
                    .expect("a step with room and rounds is accepted");
                steps += 1;
                if step != LoadStep::Loaded {
                    break step;
                }
            };

            let moved = boxed.min(free);
            prop_assert_eq!(steps, moved);
            let Item::Magazine(magazine) = &loadout.inventory()[0] else {
                panic!("the magazine stays first: {:?}", loadout.inventory());
            };
            prop_assert_eq!(magazine.rounds(), held + moved);
            if boxed <= free {
                prop_assert_eq!(last, LoadStep::BoxEmptied);
                prop_assert_eq!(loadout.inventory().len(), 1);
            } else {
                prop_assert_eq!(last, LoadStep::MagazineFull);
                prop_assert_eq!(&loadout.inventory()[1], &box_item("ball", boxed - free));
            }
        }
    }

    #[test]
    fn seating_from_the_rig_with_a_magazine_still_in_changes_nothing() {
        let mut loadout = loadout(full("a"), &[Some(full("b"))]);
        let before = loadout.clone();

        let slot = loadout.seat_from_rig();

        assert_eq!(slot, None);
        assert_eq!(loadout, before, "the rig keeps its magazine");
    }

    #[test]
    fn seating_the_staged_magazine_into_an_occupied_well_keeps_it_staged() {
        let mut loadout =
            loadout(full("a"), &[]).with_inventory(vec![Item::Magazine(full("staged"))]);
        loadout.begin_hand_reload(0).expect("the magazine fits");

        let seated = loadout.seat_staged();

        assert!(!seated);
        assert_eq!(loadout.staged().map(|m| m.item().as_str()), Some("staged"));
        assert_eq!(rifle_item(&loadout), "a");
    }

    #[test]
    fn seating_with_nothing_staged_is_refused() {
        let mut loadout = loadout(full("a"), &[]);
        loadout.stow_magazine();
        let before = loadout.clone();

        let seated = loadout.seat_staged();

        assert!(!seated);
        assert_eq!(loadout, before);
    }

    fn all_defs() -> BTreeMap<ItemId, ItemDef> {
        let mut all = ammo_defs();
        all.extend(wear_defs());
        all.extend(armed_defs());
        all.insert(id("pack2"), pack_def(serde_json::json!([])));
        all
    }

    fn slotted(rounds: u32) -> Magazine {
        mag_of("slotted", "rifle", 30, rounds)
    }

    /// The rounds of the magazine named `name`, in the inventory or a rig slot.
    fn rounds_of(loadout: &Loadout, name: &str) -> Option<u32> {
        let in_pack = loadout.inventory().iter().filter_map(|item| match item {
            Item::Magazine(m) => Some(m),
            _ => None,
        });
        in_pack
            .chain(loadout.rig().magazines())
            .find(|m| m.item().as_str() == name)
            .map(Magazine::rounds)
    }

    #[test]
    fn a_rig_swap_ends_a_slot_load_and_keeps_an_inventory_load() {
        let defs = all_defs();
        let mut in_slot = loadout(mag_of("held", "rifle", 30, 10), &[Some(slotted(10))])
            .with_inventory(vec![
                Item::Rig(Piece::new(id("rig_five"))),
                box_item("ball", 10),
            ]);
        let mut in_pack = player(
            &[None],
            vec![
                Item::Rig(Piece::new(id("rig_five"))),
                partial("loading", 10),
                box_item("ball", 10),
            ],
        );
        in_slot
            .begin_load(Source::MagazineSlot(0), 1, |item| defs.get(item))
            .expect("a slot magazine loads from the box");
        in_pack
            .begin_load(Source::Inventory(1), 2, |item| defs.get(item))
            .expect("an inventory magazine loads from the box");
        assert_eq!(in_slot.loading(), Some(Source::MagazineSlot(0)));

        let slot_worn = in_slot.wear(|item| defs.get(item), 0);
        let pack_worn = in_pack.wear(|item| defs.get(item), 0);
        let step = in_pack.step_load(|item| defs.get(item));

        assert_eq!(slot_worn, Ok(Worn::Rig));
        assert_eq!(pack_worn, Ok(Worn::Rig));
        assert_eq!(in_slot.loading(), None, "the slot emptied under the load");
        assert_eq!(
            in_slot.inventory(),
            [
                Item::Rig(Piece::new(id("rig"))),
                box_item("ball", 10),
                Item::Magazine(slotted(10))
            ],
            "the magazine kept the rounds it had"
        );
        assert_eq!(step, Some(Ok(LoadStep::Loaded)));
        assert_eq!(in_pack.loading(), Some(Source::Inventory(1)));
        assert_eq!(
            in_pack.inventory(),
            [
                Item::Rig(Piece::new(id("rig"))),
                partial_loaded("loading", 10, "ball", 1),
                box_item("ball", 9)
            ],
            "the same magazine took a round from the same box"
        );
    }

    #[test]
    fn a_load_follows_both_places_when_an_earlier_item_leaves() {
        let defs = all_defs();
        let mut remains = Remains::default();
        let mut in_pack = player(
            &[None],
            vec![
                bandage(),
                partial("loading", 10),
                bandage(),
                box_item("ball", 10),
            ],
        );
        let mut in_slot = loadout(mag_of("held", "rifle", 30, 10), &[Some(slotted(10))])
            .with_inventory(vec![bandage(), bandage(), box_item("ball", 10)]);
        in_pack
            .begin_load(Source::Inventory(1), 3, |item| defs.get(item))
            .expect("loads");
        in_slot
            .begin_load(Source::MagazineSlot(0), 2, |item| defs.get(item))
            .expect("loads");

        in_pack
            .move_item(Some(&mut remains), Source::Inventory(0), Place::Body)
            .expect("a bandage moves");
        let after_first = in_pack.loading();
        in_pack
            .move_item(Some(&mut remains), Source::Inventory(1), Place::Body)
            .expect("a bandage moves");
        let pack_step = in_pack.step_load(|item| defs.get(item));
        in_slot
            .move_item(Some(&mut remains), Source::Inventory(0), Place::Body)
            .expect("a bandage moves");
        let slot_step = in_slot.step_load(|item| defs.get(item));

        assert_eq!(after_first, Some(Source::Inventory(0)));
        assert_eq!(pack_step, Some(Ok(LoadStep::Loaded)));
        assert_eq!(
            in_pack.inventory(),
            [
                partial_loaded("loading", 10, "ball", 1),
                box_item("ball", 9)
            ]
        );
        assert_eq!(slot_step, Some(Ok(LoadStep::Loaded)));
        assert_eq!(in_slot.loading(), Some(Source::MagazineSlot(0)));
        assert_eq!(rounds_of(&in_slot, "slotted"), Some(11));
        assert_eq!(in_slot.inventory(), [bandage(), box_item("ball", 9)]);
    }

    #[test]
    fn moving_the_box_ends_the_load() {
        let defs = all_defs();
        let in_pack = || player(&[None], vec![partial("loading", 10), box_item("ball", 10)]);
        let in_slot = || {
            loadout(mag_of("held", "rifle", 30, 10), &[Some(slotted(10))])
                .with_inventory(vec![box_item("ball", 10)])
        };
        let cases = [
            (
                "the box to the body",
                in_pack(),
                Source::Inventory(0),
                Source::Inventory(1),
                Place::Body,
                "loading",
            ),
            (
                "the box to the end of the inventory",
                in_pack(),
                Source::Inventory(0),
                Source::Inventory(1),
                Place::Inventory,
                "loading",
            ),
            (
                "the box to the body, magazine in a slot",
                in_slot(),
                Source::MagazineSlot(0),
                Source::Inventory(0),
                Place::Body,
                "slotted",
            ),
            (
                "the magazine into a slot",
                in_pack(),
                Source::Inventory(0),
                Source::Inventory(0),
                Place::MagazineSlots,
                "loading",
            ),
            (
                "the magazine out of a slot",
                in_slot(),
                Source::MagazineSlot(0),
                Source::MagazineSlot(0),
                Place::Inventory,
                "slotted",
            ),
        ];

        for (label, mut loadout, magazine, moved, to, name) in cases {
            let box_at = loadout
                .inventory()
                .iter()
                .position(|item| matches!(item, Item::AmmoBox(_)))
                .expect("the box is in the inventory");
            loadout
                .begin_load(magazine, box_at, |item| defs.get(item))
                .expect("loads");
            assert_eq!(loadout.loading(), Some(magazine), "{label}: began");
            let mut remains = Remains::default();

            loadout
                .move_item(Some(&mut remains), moved, to)
                .expect("the move is allowed");
            let step = loadout.step_load(|item| defs.get(item));

            assert_eq!(loadout.loading(), None, "{label}");
            assert_eq!(step, None, "{label}: nothing steps");
            assert_eq!(rounds_of(&loadout, name), Some(10), "{label}: rounds kept");
        }
    }

    #[test]
    fn a_first_backpack_shifts_a_load_after_it_and_a_swapped_one_does_not() {
        let defs = all_defs();
        let bare = || {
            Loadout::new(
                rifle_with(mag_of("held", "rifle", 30, 10)),
                Rig::new(id("rig"), &crate::test_support::rig_spec(&[("rifle", 3)])),
            )
        };
        let mut first = bare().with_inventory(vec![
            Item::Other(Piece::new(id("pack"))),
            partial("loading", 10),
            box_item("ball", 10),
        ]);
        let mut after = bare().with_inventory(vec![
            partial("loading", 10),
            box_item("ball", 10),
            Item::Other(Piece::new(id("pack"))),
        ]);
        let mut swapped = bare().with_backpack(id("pack")).with_inventory(vec![
            Item::Other(Piece::new(id("pack2"))),
            partial("loading", 10),
            box_item("ball", 10),
        ]);
        first
            .begin_load(Source::Inventory(1), 2, |item| defs.get(item))
            .expect("loads");
        after
            .begin_load(Source::Inventory(0), 1, |item| defs.get(item))
            .expect("loads");
        swapped
            .begin_load(Source::Inventory(1), 2, |item| defs.get(item))
            .expect("loads");

        first.wear(|item| defs.get(item), 0).expect("wears");
        after.wear(|item| defs.get(item), 2).expect("wears");
        swapped.wear(|item| defs.get(item), 0).expect("wears");
        let steps = [&mut first, &mut after, &mut swapped]
            .map(|loadout| loadout.step_load(|item| defs.get(item)));

        assert_eq!(first.loading(), Some(Source::Inventory(0)));
        assert_eq!(after.loading(), Some(Source::Inventory(0)));
        assert_eq!(swapped.loading(), Some(Source::Inventory(1)));
        assert_eq!(steps, [Some(Ok(LoadStep::Loaded)); 3]);
        assert_eq!(
            first.inventory(),
            [
                partial_loaded("loading", 10, "ball", 1),
                box_item("ball", 9)
            ]
        );
        assert_eq!(
            after.inventory(),
            [
                partial_loaded("loading", 10, "ball", 1),
                box_item("ball", 9)
            ]
        );
        assert_eq!(
            swapped.inventory(),
            [
                Item::Other(Piece::new(id("pack"))),
                partial_loaded("loading", 10, "ball", 1),
                box_item("ball", 9)
            ]
        );
    }

    /// Every magazine and box but the load's own, by name and by hundreds of rounds, with
    /// the rounds each holds.
    fn the_others(
        loadout: &Loadout,
        remains: &Remains,
        load_magazine: &str,
        load_box: u32,
    ) -> BTreeMap<String, u32> {
        let mut seen = BTreeMap::new();
        let items = loadout.inventory().iter().chain(&remains.carried);
        for item in items {
            match item {
                Item::Magazine(m) => {
                    seen.insert(format!("mag {}", m.item()), m.rounds());
                }
                Item::AmmoBox(b) => {
                    seen.insert(format!("box {}", b.count().div_ceil(100)), b.count());
                }
                _ => {}
            }
        }
        let rigs = std::iter::once(loadout.rig()).chain(remains.rig.as_ref());
        for m in rigs.flat_map(Rig::magazines) {
            seen.insert(format!("mag {}", m.item()), m.rounds());
        }
        seen.remove(&format!("mag {load_magazine}"));
        seen.remove(&format!("box {load_box}"));
        seen
    }

    proptest! {
        #[test]
        fn a_load_never_changes_a_magazine_or_box_it_did_not_begin_with(
            mag_pick in 0usize..3,
            box_pick in 0usize..2,
            has_pack in any::<bool>(),
            ops in proptest::collection::vec((0u8..4, 0usize..10, 0u8..6, 0u8..3), 0..24),
        ) {
            let defs = all_defs();
            let mut loadout = loadout(
                mag_of("held", "rifle", 30, 10),
                &[Some(mag_of("s0", "rifle", 30, 7)), None, None],
            )
            .with_inventory(vec![
                Item::Rig(Piece::new(id("rig_five"))),
                bandage(),
                partial("m0", 10),
                Item::AmmoBox(crate::test_support::ammo_box_of("ball", 100, 1000)),
                partial("m1", 5),
                Item::Other(Piece::new(id("pack2"))),
                Item::AmmoBox(crate::test_support::ammo_box_of("ball", 200, 1000)),
                Item::Weapon(side_pistol("p")),
                bandage(),
            ]);
            if has_pack {
                loadout = loadout.with_backpack(id("pack"));
            }
            let mut remains = Remains {
                carried: vec![bandage(), partial("b0", 3)],
                ..Remains::default()
            };
            let (magazine, name) = [
                (Source::Inventory(2), "m0"),
                (Source::Inventory(4), "m1"),
                (Source::MagazineSlot(0), "s0"),
            ][mag_pick];
            let (box_at, box_key) = [(3, 1), (6, 2)][box_pick];
            loadout
                .begin_load(magazine, box_at, |item| defs.get(item))
                .expect("the load begins");
            prop_assert_eq!(loadout.loading(), Some(magazine));
            let expected = the_others(&loadout, &remains, name, box_key);

            for (op, index, kind, place) in ops {
                let was_loading = loadout.loading().is_some();
                match op {
                    0 => {
                        let _ = loadout.move_item(
                            Some(&mut remains),
                            source_of(kind, index),
                            place_of(place),
                        );
                    }
                    1 => {
                        let _ = loadout.wear(|item| defs.get(item), index);
                    }
                    2 => {
                        let from = if place == 0 {
                            Source::Inventory(index)
                        } else {
                            Source::BodyCarried(index % 3)
                        };
                        let _ = loadout.equip(Some(&mut remains), from, |item| defs.get(item));
                    }
                    _ => {
                        let step = loadout.step_load(|item| defs.get(item));
                        prop_assert_eq!(step.is_some(), was_loading);
                    }
                }

                prop_assert_eq!(the_others(&loadout, &remains, name, box_key), expected.clone());
                if let Some(source) = loadout.loading() {
                    prop_assert_eq!(
                        loadout.magazine(source).map(|m| m.item().as_str()),
                        Some(name),
                        "a running load names the magazine it began with"
                    );
                }
            }
        }
    }

    #[test]
    fn a_load_ends_when_its_magazine_fills() {
        let defs = all_defs();
        let mut loadout = player(&[None], vec![partial("m", 29), box_item("ball", 10)]);
        loadout
            .begin_load(Source::Inventory(0), 1, |item| defs.get(item))
            .expect("loads");
        assert_eq!(loadout.loading(), Some(Source::Inventory(0)));

        let step = loadout.step_load(|item| defs.get(item));
        let after = loadout.step_load(|item| defs.get(item));

        assert_eq!(step, Some(Ok(LoadStep::MagazineFull)));
        assert_eq!(loadout.loading(), None);
        assert_eq!(after, None, "nothing is left to step");
        assert_eq!(
            loadout.inventory(),
            [partial_loaded("m", 29, "ball", 1), box_item("ball", 9)]
        );
    }

    #[test]
    fn an_earlier_inventory_item_leaving_shifts_the_box_and_not_a_slot_magazine() {
        let defs = all_defs();
        let mut loadout = loadout(
            mag_of("held", "rifle", 30, 10),
            &[None, Some(mag_of("slotted", "rifle", 30, 10))],
        )
        .with_inventory(vec![bandage(), bandage(), box_item("ball", 10)]);
        loadout
            .begin_load(Source::MagazineSlot(1), 2, |item| defs.get(item))
            .expect("loads");
        let mut remains = Remains::default();

        loadout
            .move_item(Some(&mut remains), Source::Inventory(0), Place::Body)
            .expect("a bandage moves");
        let kept = loadout.loading();
        let step = loadout.step_load(|item| defs.get(item));

        assert_eq!(kept, Some(Source::MagazineSlot(1)));
        assert_eq!(step, Some(Ok(LoadStep::Loaded)));
        assert_eq!(rounds_of(&loadout, "slotted"), Some(11));
        assert_eq!(loadout.inventory(), [bandage(), box_item("ball", 9)]);
    }

    #[test]
    fn seating_from_a_slot_ends_a_load_of_that_slot_only() {
        let defs = all_defs();
        let build = || {
            let mut loadout = loadout(
                mag_of("held", "rifle", 30, 10),
                &[
                    Some(mag_of("first", "rifle", 30, 10)),
                    Some(mag_of("second", "rifle", 30, 10)),
                ],
            )
            .with_inventory(vec![box_item("ball", 10)]);
            loadout.stow_magazine();
            loadout
        };
        let mut probe = build();
        let seated = probe.seat_from_rig().expect("a magazine seats");
        let other = 1 - seated;

        for (label, load_slot, running) in [
            ("the seated slot", seated, None),
            ("the other", other, Some(Source::MagazineSlot(other))),
        ] {
            let mut loadout = build();
            loadout
                .begin_load(Source::MagazineSlot(load_slot), 0, |item| defs.get(item))
                .expect("loads");

            let slot = loadout.seat_from_rig();

            assert_eq!(slot, Some(seated), "{label}");
            assert_eq!(loadout.loading(), running, "{label}");
        }
    }

    #[test]
    fn a_refused_begin_leaves_the_running_load_as_it_was() {
        let defs = all_defs();
        let mut loadout = player(&[None], vec![partial("m", 10), box_item("ball", 10)]);
        loadout
            .begin_load(Source::Inventory(0), 1, |item| defs.get(item))
            .expect("loads");

        let past_the_end = loadout.begin_load(Source::Inventory(0), 9, |item| defs.get(item));
        let not_a_box = loadout.begin_load(Source::Inventory(0), 0, |item| defs.get(item));
        let step = loadout.step_load(|item| defs.get(item));

        assert_eq!(past_the_end, Err(LoadRefused::NoSuchItem));
        assert_eq!(not_a_box, Err(LoadRefused::NotABox));
        assert_eq!(loadout.loading(), Some(Source::Inventory(0)));
        assert_eq!(step, Some(Ok(LoadStep::Loaded)));
        assert_eq!(
            loadout.inventory(),
            [partial_loaded("m", 10, "ball", 1), box_item("ball", 9)]
        );
    }

    #[test]
    fn a_first_backpack_between_the_magazine_and_the_box_shifts_only_the_box() {
        let defs = all_defs();
        let mut loadout = Loadout::new(
            rifle_with(mag_of("held", "rifle", 30, 10)),
            Rig::new(id("rig"), &crate::test_support::rig_spec(&[("rifle", 3)])),
        )
        .with_inventory(vec![
            partial("m", 10),
            Item::Other(Piece::new(id("pack"))),
            box_item("ball", 10),
        ]);
        loadout
            .begin_load(Source::Inventory(0), 2, |item| defs.get(item))
            .expect("loads");

        let worn = loadout.wear(|item| defs.get(item), 1);
        let kept = loadout.loading();
        let step = loadout.step_load(|item| defs.get(item));

        assert_eq!(worn, Ok(Worn::Backpack));
        assert_eq!(kept, Some(Source::Inventory(0)));
        assert_eq!(step, Some(Ok(LoadStep::Loaded)));
        assert_eq!(
            loadout.inventory(),
            [partial_loaded("m", 10, "ball", 1), box_item("ball", 9)]
        );
    }

    use crate::item::Wear;
    use std::num::NonZeroU32;

    fn uses_wear(count: u32) -> Wear {
        Wear::Uses(NonZeroU32::new(count).expect("a test uses count is not zero"))
    }

    fn medkit(uses: u32) -> Item {
        Item::Other(Piece::worn(id("medkit"), uses_wear(uses)))
    }

    fn wears(items: &[Item]) -> Vec<Option<Wear>> {
        items.iter().map(Item::wear).collect()
    }

    #[test]
    fn a_moved_item_keeps_its_wear() {
        let carried = vec![
            medkit(1),
            Item::Other(Piece::worn(id("crowbar"), Wear::Condition(62))),
            Item::Other(Piece::new(id("rag"))),
            Item::Rig(Piece::worn(id("rig_spare"), Wear::Condition(40))),
            Item::Weapon(long_rifle("loot").with_wear(Some(Wear::Condition(88)))),
        ];
        let expected = [
            Some(uses_wear(1)),
            Some(Wear::Condition(62)),
            None,
            Some(Wear::Condition(40)),
            Some(Wear::Condition(88)),
        ];
        let mut loadout = player(&[None], vec![]);
        let mut remains = body(None, carried.clone());

        for _ in 0..carried.len() {
            let taken =
                loadout.move_item(Some(&mut remains), Source::BodyCarried(0), Place::Inventory);
            assert_eq!(taken, Ok(()));
        }
        let held = wears(loadout.inventory());
        let held_items = loadout.inventory().to_vec();
        for _ in 0..carried.len() {
            let put_back = loadout.move_item(Some(&mut remains), Source::Inventory(0), Place::Body);
            assert_eq!(put_back, Ok(()));
        }

        assert_eq!(held, expected, "in the inventory");
        assert_eq!(held_items, carried);
        assert_eq!(wears(&remains.carried), expected, "back on the body");
        assert_eq!(remains.carried, carried);
    }

    #[test]
    fn swapping_worn_gear_keeps_each_pieces_wear() {
        let defs = defs(&[
            ("rig_five", rig_def(5)),
            ("pack_big", pack_def(serde_json::json!([]))),
        ]);
        let worn_rig = Piece::worn(id("rig"), Wear::Condition(40));
        let carried_rig = Piece::worn(id("rig_five"), Wear::Condition(80));
        let mut with_rigs = Loadout::new(
            rifle_with(mag_of("held", "rifle", 30, 10)),
            Rig::of(
                worn_rig.clone(),
                &crate::test_support::rig_spec(&[("rifle", 3)]),
            ),
        )
        .with_inventory(vec![Item::Rig(carried_rig.clone())]);
        let worn_pack = Piece::worn(id("pack"), Wear::Condition(40));
        let carried_pack = Piece::worn(id("pack_big"), Wear::Condition(80));
        let mut with_packs = player(&[None], vec![Item::Other(carried_pack.clone())])
            .with_backpack_piece(worn_pack.clone());

        let rig = with_rigs.wear(|item| defs.get(item), 0);
        let pack = with_packs.wear(|item| defs.get(item), 0);

        assert_eq!(rig, Ok(Worn::Rig));
        assert_eq!(with_rigs.rig().piece(), &carried_rig);
        assert_eq!(with_rigs.rig().piece().wear, Some(Wear::Condition(80)));
        assert_eq!(with_rigs.inventory(), [Item::Rig(worn_rig)]);
        assert_eq!(with_rigs.inventory()[0].wear(), Some(Wear::Condition(40)));
        assert_eq!(pack, Ok(Worn::Backpack));
        assert_eq!(with_packs.backpack_piece(), Some(&carried_pack));
        assert_eq!(
            with_packs.backpack_piece().and_then(|piece| piece.wear),
            Some(Wear::Condition(80))
        );
        assert_eq!(with_packs.inventory(), [Item::Other(worn_pack)]);
        assert_eq!(with_packs.inventory()[0].wear(), Some(Wear::Condition(40)));
    }

    #[test]
    fn an_equipped_weapon_keeps_its_wear() {
        let defs = armed_defs();
        let mut loadout =
            Loadout::new(long_rifle("held"), armed_rig(&[])).with_inventory(vec![Item::Weapon(
                long_rifle("new").with_wear(Some(Wear::Condition(62))),
            )]);
        let mut remains = Remains {
            carried: vec![Item::Weapon(
                side_pistol("loot").with_wear(Some(Wear::Condition(17))),
            )],
            ..Remains::default()
        };

        let from_pack = loadout.equip(None, Source::Inventory(0), |item| defs.get(item));
        let from_body = loadout.equip(Some(&mut remains), Source::BodyCarried(0), |item| {
            defs.get(item)
        });

        assert_eq!(from_pack, Ok(WeaponSlot::Secondary));
        assert_eq!(
            loadout.weapon(WeaponSlot::Secondary).map(Firearm::wear),
            Some(Some(Wear::Condition(62)))
        );
        assert_eq!(from_body, Ok(WeaponSlot::Sidearm));
        assert_eq!(
            loadout.weapon(WeaponSlot::Sidearm).map(Firearm::wear),
            Some(Some(Wear::Condition(17)))
        );
        assert_eq!(
            loadout.weapon(WeaponSlot::Primary).map(Firearm::wear),
            Some(None),
            "the weapon already worn keeps what it had"
        );
    }

    #[test]
    fn a_bodys_worn_rig_and_backpack_keep_their_wear_when_taken() {
        let defs = defs(&[
            ("rig_five", rig_def(5)),
            ("pack_big", pack_def(serde_json::json!([]))),
        ]);
        let rig_piece = Piece::worn(id("rig_five"), Wear::Condition(40));
        let pack_piece = Piece::worn(id("pack_big"), Wear::Condition(70));
        let mut remains = Remains {
            rig: Some(Rig::of(
                rig_piece.clone(),
                &crate::test_support::rig_spec(&[("rifle", 5)]),
            )),
            backpack: Some(pack_piece.clone()),
            carried: vec![],
        };
        let mut loadout = player(&[None], vec![]);

        let rig = loadout.move_item(Some(&mut remains), Source::BodyRig, Place::Inventory);
        let pack = loadout.move_item(Some(&mut remains), Source::BodyBackpack, Place::Inventory);

        assert_eq!(rig, Ok(()));
        assert_eq!(pack, Ok(()));
        assert_eq!(
            loadout.inventory(),
            [
                Item::Rig(rig_piece.clone()),
                Item::Other(pack_piece.clone())
            ]
        );
        assert_eq!(
            wears(loadout.inventory()),
            [Some(Wear::Condition(40)), Some(Wear::Condition(70))]
        );
        let worn_rig = loadout.wear(|item| defs.get(item), 0);
        let worn_pack = loadout.wear(|item| defs.get(item), 1);
        assert_eq!(worn_rig, Ok(Worn::Rig));
        assert_eq!(worn_pack, Ok(Worn::Backpack));
        assert_eq!(loadout.rig().piece(), &rig_piece);
        assert_eq!(loadout.backpack_piece(), Some(&pack_piece));
    }

    fn worn_by(n: usize) -> Wear {
        if n.is_multiple_of(2) {
            Wear::Condition(u8::try_from(n * 7 % 101).unwrap())
        } else {
            uses_wear(u32::try_from(n).unwrap() + 1)
        }
    }

    #[test]
    fn wearing_gear_with_none_worn_of_its_kind_keeps_its_wear() {
        let defs = defs(&[
            ("rig_five", rig_def(5)),
            ("pack_big", pack_def(serde_json::json!([]))),
        ]);
        let pack = Piece::worn(id("pack_big"), Wear::Condition(40));
        let mut unpacked =
            loadout(full("held"), &[]).with_inventory(vec![Item::Other(pack.clone())]);
        let rig = Piece::worn(id("rig_five"), Wear::Condition(25));
        let mut rigged = loadout(full("held"), &[]).with_inventory(vec![Item::Rig(rig.clone())]);

        let worn_pack = unpacked.wear(|item| defs.get(item), 0);
        let worn_rig = rigged.wear(|item| defs.get(item), 0);

        assert_eq!(worn_pack, Ok(Worn::Backpack));
        assert_eq!(unpacked.backpack_piece(), Some(&pack));
        assert_eq!(unpacked.inventory(), []);
        assert_eq!(worn_rig, Ok(Worn::Rig));
        assert_eq!(rigged.rig().piece(), &rig);
        assert_eq!(rigged.rig().piece().wear, Some(Wear::Condition(25)));
        assert_eq!(
            rigged.inventory(),
            [Item::Rig(Piece::new(id("rig")))],
            "the rig worn before, which had no wear, goes to the inventory"
        );
    }

    #[test]
    fn taking_a_bodys_backpack_while_wearing_none_keeps_its_wear() {
        let mut loadout = loadout(full("held"), &[]);
        let mut remains = Remains {
            backpack: Some(Piece::worn(id("body_pack"), Wear::Condition(70))),
            ..Remains::default()
        };

        let taken = loadout.move_item(Some(&mut remains), Source::BodyBackpack, Place::Inventory);

        assert_eq!(taken, Ok(()));
        assert_eq!(loadout.backpack_piece(), None);
        assert_eq!(loadout.inventory().len(), 1);
        assert_eq!(loadout.inventory()[0].wear(), Some(Wear::Condition(70)));
        assert_eq!(remains.backpack, None);
    }

    #[test]
    fn an_equipped_weapon_keeps_its_wear_through_every_reload() {
        let defs = armed_defs();
        let held_wear = Some(Wear::Condition(17));
        let mut rig = armed_rig(&[("pistol", 1)]);
        rig.stow(mag_in_slot("pistol_on_rig", "pistol", "pistol"))
            .expect("a pistol slot is free");
        let mut loadout = Loadout::new(long_rifle("held"), rig).with_inventory(vec![
            Item::Weapon(side_pistol("worn").with_wear(held_wear)),
            Item::Magazine(mag_in_slot("pistol_by_hand", "pistol", "pistol")),
        ]);

        let slot = loadout.equip(None, Source::Inventory(0), |item| defs.get(item));
        let drawn = loadout.switch_to(WeaponSlot::Sidearm);
        let after_equip = loadout.weapon(WeaponSlot::Sidearm).map(Firearm::wear);
        let by_rig = loadout.reload();
        let after_rig_reload = loadout.weapon(WeaponSlot::Sidearm).map(Firearm::wear);
        let staged = loadout.begin_hand_reload(0);
        let finished = loadout.finish_hand_reload();
        let after_hand_reload = loadout.weapon(WeaponSlot::Sidearm).map(Firearm::wear);

        assert_eq!(slot, Ok(WeaponSlot::Sidearm));
        assert!(drawn);
        assert!(by_rig);
        assert_eq!(staged, Ok(()));
        assert!(finished);
        assert_eq!(after_equip, Some(held_wear));
        assert_eq!(after_rig_reload, Some(held_wear));
        assert_eq!(after_hand_reload, Some(held_wear));
        assert_eq!(loadout.held_weapon().wear(), held_wear);
    }

    mod stage_effects {
        use super::*;
        use crate::reload::{Reload, ReloadPlan, Stage, StageTicks, Step};

        #[derive(Debug, Clone, Copy)]
        enum Op {
            Fire,
            Key,
            Hand(usize),
            Tick,
            Cut,
        }

        fn op() -> impl Strategy<Value = Op> {
            prop_oneof![
                2 => Just(Op::Fire),
                2 => Just(Op::Key),
                2 => (0..4usize).prop_map(Op::Hand),
                6 => Just(Op::Tick),
                1 => Just(Op::Cut),
            ]
        }

        struct Run {
            loadout: Loadout,
            times: StageTicks,
            running: Option<(Reload, bool)>,
            fired: u32,
        }

        impl Run {
            fn apply(&mut self, stage: Stage, hand: bool) -> bool {
                match stage {
                    Stage::Remove => {
                        self.loadout.stow_magazine();
                        true
                    }
                    Stage::Seat if hand => self.loadout.seat_staged(),
                    Stage::Seat => self.loadout.seat_from_rig().is_some(),
                    Stage::Charge => {
                        self.loadout.charge();
                        true
                    }
                }
            }

            fn cut(&mut self) {
                self.running = None;
                self.loadout.cancel_hand_reload();
            }

            fn step(&mut self, op: Op) {
                match op {
                    Op::Fire => {
                        if self.running.is_some() {
                            if !self.loadout.rifle().is_chambered() {
                                return;
                            }
                            self.cut();
                        }
                        if matches!(self.loadout.fire(), Shot::Fired(_)) {
                            self.fired += 1;
                        }
                    }
                    Op::Key if self.running.is_none() => {
                        let plan = ReloadPlan::for_firearm(
                            self.loadout.rifle(),
                            self.loadout.can_reload(),
                        );
                        self.running = plan.map(|plan| (Reload::start(plan, self.times), false));
                    }
                    Op::Hand(index) if self.running.is_none() => {
                        if let Some(plan) = ReloadPlan::for_staged(self.loadout.rifle())
                            && self.loadout.begin_hand_reload(index).is_ok()
                        {
                            self.running = Some((Reload::start(plan, self.times), true));
                        }
                    }
                    Op::Tick => {
                        let Some((mut reload, hand)) = self.running.take() else {
                            return;
                        };
                        match reload.step() {
                            Step::Running => self.running = Some((reload, hand)),
                            Step::StageDone(stage) => {
                                if self.apply(stage, hand) {
                                    self.running = Some((reload, hand));
                                } else {
                                    self.cut();
                                }
                            }
                            Step::Done(stage) => {
                                self.apply(stage, hand);
                                self.cut();
                            }
                        }
                    }
                    Op::Cut => self.cut(),
                    Op::Key | Op::Hand(_) => {}
                }
            }

            /// Every round, spent or held, and every magazine's name.
            fn books(&self) -> (u32, Vec<ItemId>) {
                let rifle = self.loadout.rifle();
                let inventory = self
                    .loadout
                    .inventory()
                    .iter()
                    .filter_map(|item| match item {
                        Item::Magazine(magazine) => Some(magazine),
                        _ => None,
                    });
                let magazines: Vec<&Magazine> = rifle
                    .magazine()
                    .into_iter()
                    .chain(self.loadout.rig().magazines())
                    .chain(inventory)
                    .chain(self.loadout.staged())
                    .collect();
                let rounds = u32::from(rifle.is_chambered())
                    + self.fired
                    + magazines.iter().map(|m| m.rounds()).sum::<u32>();
                let mut names: Vec<ItemId> = magazines.iter().map(|m| m.item().clone()).collect();
                names.sort();
                (rounds, names)
            }
        }

        proptest! {
            #[test]
            fn any_run_of_stages_keeps_every_round_and_magazine_exactly_once(
                held in 0..=30u32,
                spares in proptest::collection::vec(proptest::option::of(0..=30u32), 3),
                boxed in proptest::collection::vec(0..=30u32, 2),
                times in (0..3u32, 0..3u32, 0..3u32),
                ops in proptest::collection::vec(op(), 0..80),
            ) {
                let layout: Vec<Option<Magazine>> = spares
                    .iter()
                    .enumerate()
                    .map(|(i, rounds)| rounds.map(|r| mag_of(&format!("rig{i}"), "rifle", 30, r)))
                    .collect();
                let inventory = std::iter::once(Item::Other(Piece::new(id("bandage"))))
                    .chain(boxed.iter().enumerate().map(|(i, r)| {
                        Item::Magazine(mag_of(&format!("box{i}"), "rifle", 30, *r))
                    }))
                    .collect();
                let mut run = Run {
                    loadout: loadout(mag_of("held", "rifle", 30, held), &layout)
                        .with_inventory(inventory),
                    times: StageTicks { remove: times.0, seat: times.1, charge: times.2 },
                    running: None,
                    fired: 0,
                };
                let start = run.books();

                for op in ops {
                    run.step(op);

                    prop_assert_eq!(run.books(), start.clone(), "after {:?}", op);
                }
            }
        }
    }
}
