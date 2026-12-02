//! Magazine capacity, rounds and the approximate fill level.

use crate::item::{Caliber, ItemId, MagazineSpec, MagazineWell, RoundSpec, SlotKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Why a [`Magazine`] could not be built.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum MagazineError {
    /// More rounds were supplied than the magazine holds.
    #[error("{rounds} rounds exceed the capacity of {capacity}")]
    OverCapacity {
        /// Rounds requested.
        rounds: u32,
        /// Capacity of the magazine.
        capacity: u32,
    },
    /// A round was loaded into a magazine already at capacity.
    #[error("the magazine is full at {capacity} rounds")]
    Full {
        /// Capacity of the magazine.
        capacity: u32,
    },
}

/// Approximate fill of a magazine, ordered from emptiest to fullest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MagazineLevel {
    /// No rounds.
    Empty,
    /// Above zero, up to and including a third of capacity.
    AlmostEmpty,
    /// Above a third, up to and including two thirds of capacity.
    AboutHalf,
    /// Above two thirds of capacity but not full.
    MostlyFull,
    /// Every slot filled.
    Full,
}

/// What a magazine check reports: how full the magazine is, in a band and in pips, with the
/// exact rounds and whether a round is chambered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MagazineReading {
    band: Option<MagazineLevel>,
    pips: u8,
    rounds: Option<u32>,
    chambered: bool,
}

impl MagazineReading {
    /// The reading of `magazine`, or of no magazine at all when it is `None`, with a round
    /// `chambered` or not.
    #[must_use]
    pub fn of(magazine: Option<&Magazine>, chambered: bool) -> Self {
        Self {
            band: magazine.map(Magazine::level),
            pips: magazine.map_or(0, Magazine::pips),
            rounds: magazine.map(Magazine::rounds),
            chambered,
        }
    }

    /// The band the magazine falls in; `None` when there is no magazine.
    #[must_use]
    pub fn band(&self) -> Option<MagazineLevel> {
        self.band
    }

    /// The pips lit, 0 to 6; 0 when there is no magazine.
    #[must_use]
    pub fn pips(&self) -> u8 {
        self.pips
    }

    /// Rounds in the magazine, not counting the chamber; `None` when there is no magazine.
    #[must_use]
    pub fn rounds(&self) -> Option<u32> {
        self.rounds
    }

    /// Whether a round is chambered.
    #[must_use]
    pub fn chambered(&self) -> bool {
        self.chambered
    }
}

/// A magazine item holding an ordered stack of rounds, up to its capacity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawMagazine")]
pub struct Magazine {
    item: ItemId,
    well: MagazineWell,
    caliber: Caliber,
    /// Boxed so a magazine handed back in an `Err` stays under clippy's size limit.
    slot: Box<SlotKind>,
    capacity: u32,
    /// Last loaded is last in the vector and fires first.
    rounds: Vec<ItemId>,
}

/// Unvalidated wire form of a [`Magazine`], checked on deserialize.
#[derive(Deserialize)]
struct RawMagazine {
    item: ItemId,
    well: MagazineWell,
    caliber: Caliber,
    slot: SlotKind,
    capacity: u32,
    rounds: Vec<ItemId>,
}

/// Saturates at `u32::MAX`, which any `u32` capacity then rejects or equals.
fn round_count(rounds: &[ItemId]) -> u32 {
    u32::try_from(rounds.len()).unwrap_or(u32::MAX)
}

fn check_capacity(rounds: u32, capacity: u32) -> Result<(), MagazineError> {
    if rounds > capacity {
        return Err(MagazineError::OverCapacity { rounds, capacity });
    }
    Ok(())
}

impl TryFrom<RawMagazine> for Magazine {
    type Error = MagazineError;

    fn try_from(raw: RawMagazine) -> Result<Self, Self::Error> {
        check_capacity(round_count(&raw.rounds), raw.capacity)?;
        Ok(Self {
            item: raw.item,
            well: raw.well,
            caliber: raw.caliber,
            slot: Box::new(raw.slot),
            capacity: raw.capacity,
            rounds: raw.rounds,
        })
    }
}

impl Magazine {
    /// An empty magazine of the item `item` described by `spec`.
    #[must_use]
    pub fn empty(item: ItemId, spec: &MagazineSpec) -> Self {
        Self {
            item,
            well: spec.well.clone(),
            caliber: spec.caliber.clone(),
            slot: Box::new(spec.slot.clone()),
            capacity: spec.capacity,
            rounds: Vec::new(),
        }
    }

    /// A magazine holding `count` rounds of type `round`.
    ///
    /// # Errors
    ///
    /// [`MagazineError::OverCapacity`] when `count` exceeds the capacity.
    pub fn filled(
        item: ItemId,
        spec: &MagazineSpec,
        round: &ItemId,
        count: u32,
    ) -> Result<Self, MagazineError> {
        check_capacity(count, spec.capacity)?;
        let mut magazine = Self::empty(item, spec);
        magazine.rounds = vec![round.clone(); count as usize];
        Ok(magazine)
    }

    /// Loads `round` on top of the stack.
    ///
    /// # Errors
    ///
    /// [`MagazineError::Full`] when the magazine is at capacity.
    pub fn load(&mut self, round: ItemId) -> Result<(), MagazineError> {
        if self.is_full() {
            return Err(MagazineError::Full {
                capacity: self.capacity,
            });
        }
        self.rounds.push(round);
        Ok(())
    }

    /// Takes the round loaded last.
    pub fn pop(&mut self) -> Option<ItemId> {
        self.rounds.pop()
    }

    /// The item this magazine is an instance of.
    #[must_use]
    pub fn item(&self) -> &ItemId {
        &self.item
    }

    /// The well it fits.
    #[must_use]
    pub fn well(&self) -> &MagazineWell {
        &self.well
    }

    /// The caliber it takes.
    #[must_use]
    pub fn caliber(&self) -> &Caliber {
        &self.caliber
    }

    /// The kind of rig slot it takes.
    #[must_use]
    pub fn slot(&self) -> &SlotKind {
        &self.slot
    }

    /// Whether a round defined by `spec` is of the caliber this magazine takes.
    #[must_use]
    pub fn accepts(&self, spec: &RoundSpec) -> bool {
        spec.caliber == self.caliber
    }

    /// Maximum rounds the magazine holds.
    #[must_use]
    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// Rounds currently held.
    #[must_use]
    pub fn rounds(&self) -> u32 {
        round_count(&self.rounds)
    }

    /// Whether the magazine holds as many rounds as it can.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.rounds() >= self.capacity
    }

    /// The round item of each round held, last loaded last.
    #[must_use]
    pub fn round_items(&self) -> &[ItemId] {
        &self.rounds
    }

    /// Approximate fill, for HUD display without exact counts.
    #[must_use]
    pub fn level(&self) -> MagazineLevel {
        let rounds = self.rounds();
        // Widened so the comparisons against thirds of capacity cannot overflow. A reading
        // exactly on a third goes to the lower band, so a check never overstates.
        let scaled = u64::from(rounds) * 3;
        let capacity = u64::from(self.capacity);
        if rounds == 0 {
            MagazineLevel::Empty
        } else if rounds == self.capacity {
            MagazineLevel::Full
        } else if scaled <= capacity {
            MagazineLevel::AlmostEmpty
        } else if scaled <= capacity * 2 {
            MagazineLevel::AboutHalf
        } else {
            MagazineLevel::MostlyFull
        }
    }

    /// Pips lit for the fill, 0 to 6: one per sixth of capacity rounded up, so any round lights
    /// one. The sixth lights only when the magazine is full and 0 only when it is empty.
    #[must_use]
    pub fn pips(&self) -> u8 {
        let rounds = self.rounds();
        if rounds == 0 {
            return 0;
        }
        if rounds >= self.capacity {
            return 6;
        }
        let capacity = u64::from(self.capacity);
        let sixths = (u64::from(rounds) * 6).div_ceil(capacity);
        u8::try_from(sixths.min(5)).expect("a count capped at 5 fits a u8")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Caliber, ItemId, MagazineWell};
    use crate::test_support::{id, mag, mag_of, spec};
    use proptest::prelude::*;

    fn level_of(capacity: u32, rounds: u32) -> MagazineLevel {
        mag(capacity, rounds).level()
    }

    #[test]
    fn band_edges_at_0_1_10_11_20_21_29_30_of_30_and_small_capacities() {
        use MagazineLevel::{AboutHalf, AlmostEmpty, Empty, Full, MostlyFull};
        let table = [
            (30, 0, Empty),
            (30, 1, AlmostEmpty),
            (30, 10, AlmostEmpty),
            (30, 11, AboutHalf),
            (30, 20, AboutHalf),
            (30, 21, MostlyFull),
            (30, 29, MostlyFull),
            (30, 30, Full),
            (1, 0, Empty),
            (1, 1, Full),
            (2, 0, Empty),
            (2, 1, AboutHalf),
            (2, 2, Full),
            (3, 1, AlmostEmpty),
            (3, 2, AboutHalf),
            (3, 3, Full),
            (8, 1, AlmostEmpty),
            (8, 2, AlmostEmpty),
            (8, 3, AboutHalf),
            (8, 5, AboutHalf),
            (8, 6, MostlyFull),
            (8, 7, MostlyFull),
            (8, 8, Full),
            (100, 33, AlmostEmpty),
            (100, 34, AboutHalf),
            (100, 66, AboutHalf),
            (100, 67, MostlyFull),
            (100, 99, MostlyFull),
        ];

        for (capacity, rounds, expected) in table {
            assert_eq!(
                level_of(capacity, rounds),
                expected,
                "capacity {capacity}, rounds {rounds}"
            );
        }
    }

    #[test]
    fn pips_fill_one_per_sixth_rounded_up() {
        let table = [
            (30, 0, 0),
            (30, 1, 1),
            (30, 5, 1),
            (30, 6, 2),
            (30, 10, 2),
            (30, 11, 3),
            (30, 14, 3),
            (30, 15, 3),
            (30, 16, 4),
            (30, 20, 4),
            (30, 21, 5),
            (30, 25, 5),
            (30, 26, 5),
            (30, 29, 5),
            (30, 30, 6),
            (1, 0, 0),
            (1, 1, 6),
            (2, 1, 3),
            (8, 1, 1),
            (8, 4, 3),
            (8, 7, 5),
            (8, 8, 6),
            (0, 0, 0),
        ];

        for (capacity, rounds, expected) in table {
            assert_eq!(
                mag(capacity, rounds).pips(),
                expected,
                "capacity {capacity}, rounds {rounds}"
            );
        }
    }

    #[test]
    fn a_reading_carries_the_band_pips_rounds_and_chamber_of_its_magazine() {
        let magazine = mag(30, 14);

        let chambered = MagazineReading::of(Some(&magazine), true);
        let unchambered = MagazineReading::of(Some(&magazine), false);

        assert_eq!(chambered.band(), Some(MagazineLevel::AboutHalf));
        assert_eq!(chambered.pips(), 3);
        assert_eq!(chambered.rounds(), Some(14));
        assert!(chambered.chambered());
        assert!(!unchambered.chambered());
        assert_eq!(
            (unchambered.band(), unchambered.pips(), unchambered.rounds()),
            (chambered.band(), chambered.pips(), chambered.rounds())
        );
    }

    #[test]
    fn a_reading_of_no_magazine_has_no_band_no_pips_and_no_rounds() {
        let reading = MagazineReading::of(None, true);

        assert_eq!(reading.band(), None);
        assert_eq!(reading.pips(), 0);
        assert_eq!(reading.rounds(), None);
        assert!(reading.chambered());
    }

    #[test]
    fn filled_rejects_rounds_over_capacity() {
        let over = Magazine::filled(id("mag"), &spec("rifle", 30), &id("ball"), 31);

        assert_eq!(
            over,
            Err(MagazineError::OverCapacity {
                rounds: 31,
                capacity: 30
            })
        );
    }

    #[test]
    fn filled_accepts_a_full_magazine() {
        let full = Magazine::filled(id("mag"), &spec("rifle", 30), &id("ball"), 30)
            .expect("a full magazine fits its capacity");

        assert_eq!(full.capacity(), 30);
        assert_eq!(full.rounds(), 30);
    }

    #[test]
    fn empty_holds_no_rounds_and_keeps_the_spec() {
        let spec = spec("rifle", 30);

        let magazine = Magazine::empty(id("mag_rifle"), &spec);

        assert_eq!(magazine.rounds(), 0);
        assert_eq!(magazine.capacity(), 30);
        assert_eq!(magazine.level(), MagazineLevel::Empty);
        assert_eq!(magazine.item(), &ItemId::new("mag_rifle"));
        assert_eq!(magazine.well(), &MagazineWell::new("rifle"));
        assert_eq!(magazine.caliber(), &Caliber::new("5.56x45"));
    }

    #[test]
    fn filled_keeps_identity_and_counts_the_rounds() {
        let magazine = mag_of("mag_a", "rifle", 30, 7);

        assert_eq!(magazine.item(), &ItemId::new("mag_a"));
        assert_eq!(magazine.capacity(), 30);
        assert_eq!(magazine.rounds(), 7);
    }

    #[test]
    fn zero_capacity_magazine_is_empty_without_dividing_by_zero() {
        let magazine = mag(0, 0);

        assert_eq!(magazine.level(), MagazineLevel::Empty);
        assert_eq!(magazine.capacity(), 0);
    }

    #[test]
    fn load_refuses_a_round_when_the_magazine_is_full() {
        for (capacity, rounds) in [(2, 2), (0, 0)] {
            let mut magazine = mag(capacity, rounds);

            let result = magazine.load(id("ball"));

            assert_eq!(result, Err(MagazineError::Full { capacity }));
            assert_eq!(magazine.rounds(), rounds, "capacity {capacity}");
        }
    }

    #[test]
    fn load_adds_one_round_up_to_capacity() {
        let mut magazine = mag(2, 0);

        assert_eq!(magazine.load(id("ball")), Ok(()));
        assert_eq!(magazine.rounds(), 1);
        assert_eq!(magazine.load(id("ball")), Ok(()));
        assert_eq!(magazine.rounds(), 2);
        assert_eq!(magazine.level(), MagazineLevel::Full);
    }

    #[test]
    fn a_magazine_accepts_a_round_of_its_caliber_and_no_other() {
        let magazine = mag(30, 0);

        assert!(magazine.accepts(&crate::test_support::round_spec("5.56x45", 20)));
        assert!(!magazine.accepts(&crate::test_support::round_spec("9mm", 20)));
    }

    #[test]
    fn pop_on_an_empty_magazine_returns_nothing() {
        let mut magazine = mag(30, 0);

        let round = magazine.pop();

        assert_eq!(round, None);
        assert_eq!(magazine.rounds(), 0);
    }

    #[test]
    fn rounds_fire_last_loaded_first() {
        let mut magazine = Magazine::empty(id("mag"), &spec("rifle", 3));
        for round in ["a", "b", "c"] {
            magazine.load(id(round)).expect("room for three rounds");
        }

        let popped: Vec<Option<ItemId>> = (0..4).map(|_| magazine.pop()).collect();

        assert_eq!(popped, [Some(id("c")), Some(id("b")), Some(id("a")), None]);
        assert_eq!(magazine.rounds(), 0);
    }

    #[test]
    fn filled_stacks_the_given_round_type() {
        let mut magazine = mag_of("mag", "rifle", 5, 2);

        assert_eq!(magazine.pop(), Some(id("ball")));
        assert_eq!(magazine.pop(), Some(id("ball")));
        assert_eq!(magazine.pop(), None);
    }

    #[test]
    fn deserialize_rejects_rounds_over_capacity() {
        let json = r#"{"item":"mag","well":"rifle","caliber":"5.56x45","slot":"rifle","capacity":2,"rounds":["a","b","c"]}"#;

        let result = serde_json::from_str::<Magazine>(json);

        assert!(
            result.is_err(),
            "over-capacity data deserialized: {result:?}"
        );
    }

    #[test]
    fn serialized_magazine_round_trips_equal_with_round_order() {
        let mut original = Magazine::empty(id("mag"), &spec("rifle", 30));
        for round in ["a", "b", "c"] {
            original.load(id(round)).expect("room");
        }

        let json = serde_json::to_string(&original).expect("magazine serializes");
        let mut restored: Magazine = serde_json::from_str(&json).expect("valid data deserializes");

        assert_eq!(restored, original);
        assert_eq!(restored.pop(), Some(id("c")));
    }

    proptest! {
        #[test]
        fn level_never_drops_as_rounds_rise(capacity in 1u32..500, a in 0u32..500, b in 0u32..500) {
            let (lo, hi) = (a.min(b).min(capacity), a.max(b).min(capacity));

            let low_level = level_of(capacity, lo);
            let high_level = level_of(capacity, hi);

            prop_assert!(low_level <= high_level);
            prop_assert_eq!(low_level == MagazineLevel::Empty, lo == 0);
            prop_assert_eq!(high_level == MagazineLevel::Full, hi == capacity);
        }

        #[test]
        fn pips_are_zero_only_when_empty_and_six_only_when_full(
            capacity in 1u32..500,
            rounds in 0u32..500,
            fewer in 0u32..500,
        ) {
            let rounds = rounds.min(capacity);
            let fewer = fewer.min(rounds);

            let pips = mag(capacity, rounds).pips();
            let fewer_pips = mag(capacity, fewer).pips();

            prop_assert_eq!(pips == 0, rounds == 0);
            prop_assert_eq!(pips == 6, rounds == capacity);
            prop_assert!(pips <= 6);
            prop_assert!(fewer_pips <= pips);
        }

        #[test]
        fn rounds_always_pop_in_reverse_of_load_order(
            names in proptest::collection::vec(0u8..6, 0..40),
        ) {
            let mut magazine = Magazine::empty(id("mag"), &spec("rifle", 40));
            for name in &names {
                magazine.load(id(&format!("r{name}"))).expect("at most 40 rounds");
            }

            let mut popped = Vec::new();
            while let Some(round) = magazine.pop() {
                popped.push(round);
            }

            let expected: Vec<ItemId> = names.iter().rev().map(|n| id(&format!("r{n}"))).collect();
            prop_assert_eq!(popped, expected);
            prop_assert_eq!(magazine.rounds(), 0);
        }
    }
}
