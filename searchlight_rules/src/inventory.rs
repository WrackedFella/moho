//! What is carried: instances of items, a dead enemy's remains, and the places a move names.

use crate::firearm::Firearm;
use crate::item::{ItemDef, ItemId, RoundSpec, Wear};
use crate::magazine::Magazine;
use crate::rig::Rig;
use thiserror::Error;

/// Rounds of one type in a box, never empty and never more than the type's box size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmmoBox {
    round: ItemId,
    count: u32,
}

/// Why an [`AmmoBox`] could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum AmmoBoxError {
    /// A box holds at least 1 round.
    #[error("a box holds at least 1 round")]
    Empty,
    /// More rounds than a full box of the type.
    #[error("{count} rounds exceed the box size of {box_size}")]
    OverBox {
        /// Rounds asked for.
        count: u32,
        /// Rounds in a full box of the type.
        box_size: u32,
    },
}

impl AmmoBox {
    /// A box of `count` rounds of the item `round`, as defined by `spec`.
    ///
    /// # Errors
    ///
    /// [`AmmoBoxError::Empty`] for 0 rounds, [`AmmoBoxError::OverBox`] above `spec.box_size`.
    pub fn new(round: ItemId, count: u32, spec: &RoundSpec) -> Result<Self, AmmoBoxError> {
        if count == 0 {
            return Err(AmmoBoxError::Empty);
        }
        if count > spec.box_size {
            return Err(AmmoBoxError::OverBox {
                count,
                box_size: spec.box_size,
            });
        }
        Ok(Self { round, count })
    }

    /// The round item every round in the box is of.
    #[must_use]
    pub fn round(&self) -> &ItemId {
        &self.round
    }

    /// Rounds held; at least 1.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Takes the top round out of the box, leaving it with one fewer. Returns the round and
    /// whether any remain; the caller removes a box that does not.
    pub(crate) fn take_one(&mut self) -> (ItemId, bool) {
        self.count -= 1;
        (self.round.clone(), self.count > 0)
    }
}

/// One carried unit of an item by id, with how worn it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The item this unit is of.
    pub id: ItemId,
    /// How worn the unit is; `None` for an item that does not wear.
    pub wear: Option<Wear>,
}

impl Piece {
    /// A new unit of `id`, as defined by `def`, at its full wear.
    #[must_use]
    pub fn fresh(id: ItemId, def: &ItemDef) -> Self {
        Self {
            id,
            wear: def.lifecycle.full(),
        }
    }

    /// A unit of `id` holding no wear.
    #[must_use]
    pub fn new(id: ItemId) -> Self {
        Self { id, wear: None }
    }

    /// A unit of `id` at `wear`.
    #[must_use]
    pub fn worn(id: ItemId, wear: Wear) -> Self {
        Self {
            id,
            wear: Some(wear),
        }
    }
}

impl Item {
    /// How worn this item is: its own wear for a weapon, rig or plain item; `None` for a
    /// magazine or an ammo box, whose contents are their value.
    #[must_use]
    pub fn wear(&self) -> Option<Wear> {
        match self {
            Self::Weapon(gun) => gun.wear(),
            Self::Rig(piece) | Self::Other(piece) => piece.wear,
            Self::Magazine(_) | Self::AmmoBox(_) => None,
        }
    }
}

/// One thing carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A rifle with the magazine in it.
    Weapon(Firearm),
    /// A magazine and the rounds in it.
    Magazine(Magazine),
    /// Rounds of one type in a box.
    AmmoBox(AmmoBox),
    /// A rig unit. Carried, it is a plain item holding no magazines; only a worn rig
    /// has slots.
    Rig(Piece),
    /// Anything else: backpacks, tools, bandages.
    Other(Piece),
}

/// A dead enemy's gear. It has no limit on what it holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remains {
    /// The rig it wore, with its magazines.
    pub rig: Option<Rig>,
    /// The backpack it wore.
    pub backpack: Option<Piece>,
    /// What it carried.
    pub carried: Vec<Item>,
}

/// Where a move takes an item from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The player's inventory, by index.
    Inventory(usize),
    /// The player's rig, by slot.
    MagazineSlot(usize),
    /// The body's carried items, by index.
    BodyCarried(usize),
    /// A magazine in the slot of the body's worn rig.
    BodyMagazineSlot(usize),
    /// The body's worn rig, with its magazines.
    BodyRig,
    /// The body's worn backpack.
    BodyBackpack,
}

impl Source {
    /// Whether this source is on the body being looted.
    #[must_use]
    pub fn on_body(self) -> bool {
        matches!(
            self,
            Self::BodyCarried(_) | Self::BodyMagazineSlot(_) | Self::BodyRig | Self::BodyBackpack
        )
    }
}

/// Where a move puts an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The end of the player's inventory.
    Inventory,
    /// The first free slot of the player's rig.
    MagazineSlots,
    /// The end of the body's carried items.
    Body,
}

/// Why a wear was refused. A refused wear changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum WearRefused {
    /// The item is neither a rig nor a backpack, or its definition is missing or not of that kind.
    #[error("that cannot be worn")]
    NotWearable,
    /// The inventory holds nothing at that index.
    #[error("nothing there to wear")]
    NoSuchItem,
}

/// Why an equip was refused. A refused equip changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum EquipRefused {
    /// The item is not a weapon.
    #[error("that is not a weapon")]
    NotAWeapon,
    /// Every slot the weapon fits is taken.
    #[error("no free slot for that weapon")]
    NoFreeSlot,
    /// The source holds nothing.
    #[error("nothing there to equip")]
    NoSuchItem,
    /// The source is on a body and no body was given.
    #[error("there is no body to equip from")]
    NoBody,
}

/// Why a hand reload was refused. A refused hand reload changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum HandReloadRefused {
    /// The inventory holds nothing at that index.
    #[error("nothing there to reload with")]
    NoSuchItem,
    /// The item is not a magazine.
    #[error("that is not a magazine")]
    NotAMagazine,
    /// The magazine is for another well than the rifle's.
    #[error("that magazine does not fit this weapon")]
    DoesNotFit,
    /// A magazine is already in hand.
    #[error("a magazine is already in hand")]
    Busy,
}

/// Why a move was refused. A refused move changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum MoveRefused {
    /// The source holds nothing.
    #[error("nothing there to move")]
    NoSuchItem,
    /// The move names the body but no body was given.
    #[error("there is no body to move from or to")]
    NoBody,
    /// Only magazines go in magazine slots.
    #[error("only a magazine goes in a magazine slot")]
    NotAMagazine,
    /// Every magazine slot is taken.
    #[error("no free magazine slot")]
    NoFreeSlot,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{id, round_spec};
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn a_box_of_zero_or_above_box_size_is_refused(
            box_size in 1u32..=500,
            pick in 0u32..10_000,
            over in 1u32..=500,
        ) {
            let spec = round_spec("5.56x45", box_size);
            let count = 1 + pick % box_size;

            let accepted = AmmoBox::new(id("ball"), count, &spec);
            let empty = AmmoBox::new(id("ball"), 0, &spec);
            let overfull = AmmoBox::new(id("ball"), box_size + over, &spec);

            let held = accepted.expect("1 to box_size rounds make a box");
            prop_assert_eq!(held.round(), &id("ball"));
            prop_assert_eq!(held.count(), count);
            prop_assert_eq!(empty, Err(AmmoBoxError::Empty));
            prop_assert!(
                matches!(overfull, Err(AmmoBoxError::OverBox { .. })),
                "{overfull:?}"
            );
        }
    }

    #[test]
    fn a_box_of_one_round_or_a_full_box_is_accepted_and_one_more_is_refused() {
        let spec = round_spec("5.56x45", 20);

        let one = AmmoBox::new(id("ball"), 1, &spec);
        let full = AmmoBox::new(id("ball"), 20, &spec);
        let over = AmmoBox::new(id("ball"), 21, &spec);

        assert_eq!(one.expect("one round is a box").count(), 1);
        assert_eq!(full.expect("a full box is a box").count(), 20);
        assert!(
            matches!(over, Err(AmmoBoxError::OverBox { .. })),
            "{over:?}"
        );
    }
}
