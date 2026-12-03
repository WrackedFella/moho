//! A rifle: one chambered round plus a magazine.

use crate::item::{ItemId, MagazineWell};
use crate::magazine::Magazine;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Outcome of pulling the trigger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shot {
    /// This round was spent.
    Fired(ItemId),
    /// Nothing was chambered; no round was spent.
    Dry,
}

/// Why a magazine could not be put into a rifle.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum FirearmError {
    /// The magazine is for another well.
    #[error("magazine {magazine} does not fit a {well} well")]
    DoesNotFit {
        /// The magazine's item.
        magazine: ItemId,
        /// The rifle's well.
        well: MagazineWell,
    },
}

/// A rifle with a chamber and a magazine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Firearm {
    item: Option<ItemId>,
    well: MagazineWell,
    chamber: Option<ItemId>,
    magazine: Option<Magazine>,
}

impl Firearm {
    /// A rifle taking `well`, with `magazine` inserted and one round chambered from it,
    /// if it has any.
    ///
    /// # Errors
    ///
    /// [`FirearmError::DoesNotFit`] when the magazine is for another well.
    pub fn loaded(well: MagazineWell, magazine: Magazine) -> Result<Self, FirearmError> {
        if magazine.well() != &well {
            return Err(FirearmError::DoesNotFit {
                magazine: magazine.item().clone(),
                well,
            });
        }
        let mut rifle = Self {
            item: None,
            well,
            chamber: None,
            magazine: Some(magazine),
        };
        rifle.feed();
        Ok(rifle)
    }

    /// This weapon as an instance of the item `item`.
    #[must_use]
    pub fn with_item(mut self, item: ItemId) -> Self {
        self.item = Some(item);
        self
    }

    /// The item this weapon is an instance of, when it was made from one.
    #[must_use]
    pub fn item(&self) -> Option<&ItemId> {
        self.item.as_ref()
    }

    /// Chambers a round from the magazine when the chamber is empty.
    fn feed(&mut self) {
        if self.chamber.is_none() {
            self.chamber = self.magazine.as_mut().and_then(Magazine::pop);
        }
    }

    /// Whether `magazine` is for this rifle's well.
    #[must_use]
    pub fn fits(&self, magazine: &Magazine) -> bool {
        magazine.well() == &self.well
    }

    /// Whether a round is chambered.
    #[must_use]
    pub fn is_chambered(&self) -> bool {
        self.chamber.is_some()
    }

    /// The chambered round, if any.
    #[must_use]
    pub fn chamber(&self) -> Option<&ItemId> {
        self.chamber.as_ref()
    }

    /// The inserted magazine, or `None` when it was taken out.
    #[must_use]
    pub fn magazine(&self) -> Option<&Magazine> {
        self.magazine.as_ref()
    }

    /// Spends the chambered round, then chambers the next from the magazine when there is one.
    pub fn fire(&mut self) -> Shot {
        let Some(round) = self.chamber.take() else {
            return Shot::Dry;
        };
        self.feed();
        Shot::Fired(round)
    }

    /// Swaps in `spare` and returns the ejected magazine.
    ///
    /// The chambered round stays; an empty chamber is fed from the new magazine.
    ///
    /// # Errors
    ///
    /// Gives `spare` back, with the rifle unchanged, when it does not fit the well or when
    /// there is no magazine to eject.
    pub fn reload(&mut self, spare: Magazine) -> Result<Magazine, Magazine> {
        if !self.fits(&spare) {
            return Err(spare);
        }
        let Some(inserted) = self.magazine.as_mut() else {
            return Err(spare);
        };
        let ejected = std::mem::replace(inserted, spare);
        self.feed();
        Ok(ejected)
    }

    /// Takes the magazine out, leaving the chamber as it is.
    pub fn remove_magazine(&mut self) -> Option<Magazine> {
        todo!("take the magazine out of the well")
    }

    /// Puts `magazine` into the empty well; the chamber is not fed until [`Firearm::charge`].
    ///
    /// # Errors
    ///
    /// Gives `magazine` back, with the rifle unchanged, when a magazine is already in or it
    /// does not fit the well.
    pub fn seat(&mut self, magazine: Magazine) -> Result<(), Magazine> {
        let _ = magazine;
        todo!("seat a magazine in the empty well")
    }

    /// Chambers a round from the magazine when the chamber is empty; whether the chamber
    /// holds a round afterwards.
    pub fn charge(&mut self) -> bool {
        todo!("chamber a round from the magazine")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{ItemId, MagazineWell};
    use crate::test_support::{id, mag, mag_of, rifle_well, spec};
    use proptest::prelude::*;

    fn loaded(magazine: Magazine) -> Firearm {
        Firearm::loaded(rifle_well(), magazine).expect("the test magazine fits the rifle")
    }

    #[test]
    fn firing_consumes_the_chamber_then_feeds_from_the_magazine() {
        let mut rifle = loaded(mag(30, 3));
        assert!(rifle.is_chambered());
        assert_eq!(rifle.magazine().unwrap().rounds(), 2);

        let first = rifle.fire();

        assert_eq!(first, Shot::Fired(id("ball")));
        assert!(rifle.is_chambered());
        assert_eq!(rifle.magazine().unwrap().rounds(), 1);

        let rest: Vec<Shot> = (0..3).map(|_| rifle.fire()).collect();

        assert_eq!(
            rest,
            [Shot::Fired(id("ball")), Shot::Fired(id("ball")), Shot::Dry]
        );
        assert!(!rifle.is_chambered());
        assert_eq!(rifle.magazine().unwrap().rounds(), 0);
    }

    #[test]
    fn the_chamber_holds_the_round_popped_from_the_magazine() {
        let mut magazine = Magazine::empty(id("mag"), &spec("rifle", 5));
        magazine.load(id("a")).unwrap();
        magazine.load(id("b")).unwrap();
        magazine.load(id("c")).unwrap();

        let mut rifle = loaded(magazine);

        assert_eq!(rifle.chamber(), Some(&id("c")));
        assert!(matches!(rifle.fire(), Shot::Fired(_)));
        assert_eq!(rifle.chamber(), Some(&id("b")));
        assert!(matches!(rifle.fire(), Shot::Fired(_)));
        assert_eq!(rifle.chamber(), Some(&id("a")));
        assert!(matches!(rifle.fire(), Shot::Fired(_)));
        assert_eq!(rifle.chamber(), None);
    }

    #[test]
    fn firing_reports_the_round_that_was_chambered() {
        let mut magazine = Magazine::empty(id("mag"), &spec("rifle", 5));
        magazine.load(id("a")).unwrap();
        magazine.load(id("b")).unwrap();
        magazine.load(id("c")).unwrap();
        let mut rifle = loaded(magazine);

        let shots: Vec<Shot> = (0..4).map(|_| rifle.fire()).collect();

        assert_eq!(
            shots,
            [
                Shot::Fired(id("c")),
                Shot::Fired(id("b")),
                Shot::Fired(id("a")),
                Shot::Dry
            ]
        );
    }

    #[test]
    fn loaded_refuses_a_magazine_that_does_not_fit() {
        let wrong = mag_of("mag_pistol", "pistol", 15, 15);

        let Err(error) = Firearm::loaded(rifle_well(), wrong) else {
            panic!("a pistol magazine was accepted by a rifle well");
        };

        assert!(
            matches!(
                &error,
                FirearmError::DoesNotFit { magazine, well }
                    if *magazine == ItemId::new("mag_pistol") && *well == MagazineWell::new("rifle")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn fits_compares_the_magazine_well() {
        let rifle = loaded(mag(30, 3));

        assert!(rifle.fits(&mag_of("other", "rifle", 20, 0)));
        assert!(!rifle.fits(&mag_of("other", "pistol", 20, 0)));
    }

    /// A whole reload by its stages: remove, seat, charge. A refused `spare` comes back.
    fn restage(rifle: &mut Firearm, spare: Magazine) -> Result<Magazine, Magazine> {
        let ejected = rifle
            .remove_magazine()
            .expect("the test rifle has a magazine");
        rifle.seat(spare)?;
        rifle.charge();
        Ok(ejected)
    }

    #[test]
    fn remove_seat_charge_swaps_the_magazine_and_keeps_the_chambered_round() {
        let mut rifle = loaded(mag(30, 10));

        let ejected = restage(&mut rifle, mag(30, 20));

        assert_eq!(ejected, Ok(mag(30, 9)));
        assert!(rifle.is_chambered());
        assert_eq!(rifle.magazine(), Some(&mag(30, 20)));
    }

    #[test]
    fn seating_a_magazine_that_does_not_fit_leaves_the_well_open_and_the_chamber_alone() {
        let mut rifle = loaded(mag(30, 10));
        let wrong = mag_of("mag_pistol", "pistol", 15, 15);

        let result = restage(&mut rifle, wrong.clone());

        assert_eq!(result, Err(wrong));
        assert_eq!(rifle.magazine(), None);
        assert_eq!(rifle.chamber(), Some(&id("ball")));
    }

    #[test]
    fn remove_seat_charge_with_an_empty_chamber_chambers_from_the_new_magazine() {
        let mut rifle = loaded(mag(30, 0));

        let ejected = restage(&mut rifle, mag(30, 5));

        assert_eq!(ejected, Ok(mag(30, 0)));
        assert!(rifle.is_chambered());
        assert_eq!(rifle.chamber(), Some(&id("ball")));
        assert_eq!(rifle.magazine().unwrap().rounds(), 4);
    }

    #[test]
    fn restaging_keeps_capacity_of_the_inserted_and_ejected_magazines() {
        let mut rifle = loaded(mag(30, 10));

        let ejected = restage(&mut rifle, mag(12, 5)).expect("a fitting spare was supplied");

        assert_eq!(ejected.capacity(), 30);
        assert_eq!(rifle.magazine().unwrap().capacity(), 12);
    }

    #[test]
    fn loaded_with_an_empty_magazine_has_nothing_chambered_and_fires_dry() {
        let mut rifle = loaded(mag(30, 0));

        let shot = rifle.fire();

        assert!(!rifle.is_chambered());
        assert_eq!(rifle.chamber(), None);
        assert_eq!(shot, Shot::Dry);
        assert_eq!(rifle.magazine().unwrap().rounds(), 0);
    }

    #[test]
    fn a_rifle_with_no_magazine_fires_its_chamber_then_is_dry() {
        let mut rifle = loaded(mag(30, 5));
        let removed = rifle.remove_magazine();

        let first = rifle.fire();
        let second = rifle.fire();

        assert_eq!(removed, Some(mag(30, 4)));
        assert_eq!(rifle.magazine(), None);
        assert_eq!(first, Shot::Fired(id("ball")));
        assert_eq!(second, Shot::Dry);
        assert!(!rifle.is_chambered());
    }

    #[test]
    fn removing_the_magazine_keeps_the_chambered_round() {
        let mut rifle = loaded(mag(30, 5));

        let removed = rifle.remove_magazine();

        assert_eq!(removed, Some(mag(30, 4)));
        assert_eq!(rifle.chamber(), Some(&id("ball")));
    }

    #[test]
    fn removing_a_magazine_from_a_rifle_with_none_gives_nothing() {
        let mut rifle = loaded(mag(30, 5));
        rifle.remove_magazine();
        let before = rifle.clone();

        let removed = rifle.remove_magazine();

        assert_eq!(removed, None);
        assert_eq!(rifle, before);
    }

    #[test]
    fn seating_a_magazine_fills_the_well_and_leaves_the_chamber_alone() {
        let mut rifle = loaded(mag(30, 1));
        rifle.fire();
        rifle.remove_magazine();

        let seated = rifle.seat(mag(30, 20));

        assert_eq!(seated, Ok(()));
        assert_eq!(rifle.magazine(), Some(&mag(30, 20)));
        assert!(!rifle.is_chambered(), "only a charge chambers a round");
    }

    #[test]
    fn seating_into_a_loaded_well_or_the_wrong_well_is_refused() {
        let mut full = loaded(mag(30, 10));
        let before = full.clone();
        let mut open = loaded(mag(30, 10));
        open.remove_magazine();
        let open_before = open.clone();
        let wrong = mag_of("mag_pistol", "pistol", 15, 15);

        let into_a_loaded_well = full.seat(mag(30, 20));
        let wrong_well = open.seat(wrong.clone());

        assert_eq!(into_a_loaded_well, Err(mag(30, 20)));
        assert_eq!(full, before);
        assert_eq!(wrong_well, Err(wrong));
        assert_eq!(open, open_before);
    }

    #[test]
    fn charging_chambers_a_round_from_the_magazine_when_the_chamber_is_empty() {
        let mut rifle = loaded(mag(30, 1));
        rifle.fire();
        rifle.remove_magazine();
        rifle.seat(mag(30, 5)).expect("the spare fits an open well");

        let charged = rifle.charge();

        assert!(charged);
        assert!(rifle.is_chambered());
        assert_eq!(rifle.magazine().unwrap().rounds(), 4);
    }

    #[test]
    fn charging_a_loaded_chamber_takes_nothing_from_the_magazine() {
        let mut rifle = loaded(mag(30, 5));
        let before = rifle.clone();

        let charged = rifle.charge();

        assert!(charged);
        assert_eq!(rifle, before);
    }

    #[test]
    fn charging_with_no_magazine_or_an_empty_one_chambers_nothing() {
        let mut open = loaded(mag(30, 1));
        open.fire();
        open.remove_magazine();
        let mut dry = loaded(mag(30, 0));

        let from_nothing = open.charge();
        let from_an_empty_magazine = dry.charge();

        assert!(!from_nothing);
        assert!(!open.is_chambered());
        assert!(!from_an_empty_magazine);
        assert!(!dry.is_chambered());
    }

    proptest! {
        #[test]
        fn rounds_fired_never_exceed_rounds_loaded(
            capacity in 1u32..100,
            first in 0u32..100,
            spare in proptest::option::of(0u32..100),
            before_reload in 0u32..120,
        ) {
            let first = first.min(capacity);
            let mut rifle = loaded(mag(capacity, first));
            let mut loaded_rounds = first;
            let mut fired = 0u32;
            let mut ejected_rounds = 0u32;

            let bound = capacity + 2;
            for _ in 0..before_reload {
                if matches!(rifle.fire(), Shot::Fired(_)) { fired += 1; }
            }
            if let Some(spare) = spare {
                let spare = spare.min(capacity);
                let ejected = restage(&mut rifle, mag(capacity, spare));
                prop_assert!(ejected.is_ok());
                ejected_rounds = ejected.map_or(0, |m| m.rounds());
                loaded_rounds += spare;
            }
            let mut drained = false;
            for _ in 0..bound {
                if matches!(rifle.fire(), Shot::Fired(_)) {
                    fired += 1;
                } else {
                    drained = true;
                    break;
                }
            }

            prop_assert!(drained, "rifle still firing after {} extra shots", bound);
            prop_assert_eq!(rifle.fire(), Shot::Dry);
            prop_assert_eq!(fired + ejected_rounds, loaded_rounds);
        }
    }
}
