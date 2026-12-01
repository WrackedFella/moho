//! Colony state: the orders the player has given the world, independent of any pawn.

use std::collections::BTreeMap;

use crate::inventory::Inventory;
use crate::pawn::PawnId;

/// The orders a colony holds and what it has gathered.
#[derive(Debug, Default)]
pub struct Colony {
    pub marks: MineMarks,
    /// The colony's total of each resource: what pawn jobs have mined.
    pub stock: Inventory,
}

/// What a mark order does to a block that is, or is not, marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkChange {
    Marked,
    Cancelled,
}

/// An order to dig one block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MineMark {
    /// The pawn that has taken the order, if any.
    pub claimed_by: Option<PawnId>,
}

/// The blocks marked for mining, keyed by block position.
#[derive(Debug, Default)]
pub struct MineMarks {
    marks: BTreeMap<[i32; 3], MineMark>,
}

impl MineMarks {
    /// Marks an unmarked block and cancels a marked one, claim and all.
    pub fn toggle(&mut self, pos: [i32; 3]) -> MarkChange {
        if self.marks.remove(&pos).is_some() {
            MarkChange::Cancelled
        } else {
            self.marks.insert(pos, MineMark::default());
            MarkChange::Marked
        }
    }

    pub fn contains(&self, pos: [i32; 3]) -> bool {
        self.marks.contains_key(&pos)
    }

    /// The marked blocks in key order.
    pub fn iter(&self) -> impl Iterator<Item = ([i32; 3], &MineMark)> {
        self.marks.iter().map(|(pos, mark)| (*pos, mark))
    }

    /// Drops the mark on a block that no longer exists; does nothing for an unmarked one.
    pub fn block_removed(&mut self, pos: [i32; 3]) {
        self.marks.remove(&pos);
    }

    /// Gives the mark on `pos` to `pawn`. True when `pawn` holds the claim afterwards; false,
    /// changing nothing, for an unmarked block or one another pawn has claimed.
    pub fn claim(&mut self, _pos: [i32; 3], _pawn: PawnId) -> bool {
        todo!("MineMarks::claim")
    }

    /// Frees the claim on `pos`; the mark stays. Does nothing for an unmarked block.
    pub fn release(&mut self, _pos: [i32; 3]) {
        todo!("MineMarks::release")
    }

    /// The marked blocks nobody has claimed, in key order.
    pub fn unclaimed(&self) -> impl Iterator<Item = [i32; 3]> {
        // Stub: lists every mark, claimed or not.
        self.marks.keys().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::ResourceYield;
    use proptest::prelude::*;

    fn marked(marks: &MineMarks) -> Vec<[i32; 3]> {
        marks.iter().map(|(pos, _)| pos).collect()
    }

    #[test]
    fn toggling_an_unmarked_block_marks_it() {
        let mut marks = MineMarks::default();

        let change = marks.toggle([3, 4, 5]);

        assert_eq!(change, MarkChange::Marked);
        assert!(marks.contains([3, 4, 5]));
        assert_eq!(marked(&marks), [[3, 4, 5]]);
        assert!(!marks.contains([3, 4, 6]), "only the toggled block");
    }

    #[test]
    fn toggling_a_marked_block_cancels_it() {
        let mut marks = MineMarks::default();
        marks.toggle([3, 4, 5]);
        marks.toggle([9, 9, 9]);

        let change = marks.toggle([3, 4, 5]);

        assert_eq!(change, MarkChange::Cancelled);
        assert!(!marks.contains([3, 4, 5]));
        assert_eq!(marked(&marks), [[9, 9, 9]], "other marks stay");
    }

    #[test]
    fn block_removed_drops_its_mark_and_leaves_others() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 2, 3]);
        marks.toggle([1, 2, 4]);
        marks.toggle([-7, 0, 3]);

        marks.block_removed([1, 2, 3]);

        assert!(!marks.contains([1, 2, 3]));
        assert_eq!(marked(&marks), [[-7, 0, 3], [1, 2, 4]]);
    }

    #[test]
    fn block_removed_on_an_unmarked_block_changes_nothing() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 2, 3]);

        marks.block_removed([8, 8, 8]);

        assert_eq!(marked(&marks), [[1, 2, 3]]);
    }

    #[test]
    fn marks_iterate_in_key_order() {
        let mut marks = MineMarks::default();
        for pos in [[5, 0, 0], [-1, 9, 9], [5, -3, 2], [0, 0, 0], [5, 0, -1]] {
            marks.toggle(pos);
        }

        let order = marked(&marks);

        assert_eq!(
            order,
            [[-1, 9, 9], [0, 0, 0], [5, -3, 2], [5, 0, -1], [5, 0, 0]]
        );
    }

    fn claimed_by(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(at, _)| *at == pos)
            .and_then(|(_, mark)| mark.claimed_by)
    }

    #[test]
    fn claim_and_release_round_trip() {
        let mut marks = MineMarks::default();
        marks.toggle([3, 4, 5]);
        marks.toggle([1, 1, 1]);

        let taken = marks.claim([3, 4, 5], PawnId(0));
        let while_claimed: Vec<_> = marks.unclaimed().collect();
        let stolen = marks.claim([3, 4, 5], PawnId(1));
        let holder_after_steal = claimed_by(&marks, [3, 4, 5]);
        marks.release([3, 4, 5]);

        assert!(taken, "an unclaimed mark can be claimed");
        assert_eq!(
            while_claimed,
            [[1, 1, 1]],
            "a claimed mark is not unclaimed"
        );
        assert!(!stolen, "a claimed mark cannot be claimed by another pawn");
        assert_eq!(holder_after_steal, Some(PawnId(0)));
        assert_eq!(claimed_by(&marks, [3, 4, 5]), None, "release frees it");
        assert!(marks.contains([3, 4, 5]), "the mark itself stays");
        assert_eq!(
            marks.unclaimed().collect::<Vec<_>>(),
            [[1, 1, 1], [3, 4, 5]],
            "unclaimed again, in key order"
        );
    }

    #[test]
    fn claiming_an_unmarked_block_claims_nothing() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);

        let taken = marks.claim([9, 9, 9], PawnId(0));

        assert!(!taken);
        assert!(!marks.contains([9, 9, 9]), "no mark appears");
        assert_eq!(marked(&marks), [[1, 1, 1]]);
    }

    #[test]
    fn releasing_an_unmarked_or_unclaimed_block_changes_nothing() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);
        marks.toggle([2, 2, 2]);
        marks.claim([2, 2, 2], PawnId(0));

        marks.release([9, 9, 9]);
        marks.release([1, 1, 1]);

        assert_eq!(marked(&marks), [[1, 1, 1], [2, 2, 2]]);
        assert_eq!(claimed_by(&marks, [2, 2, 2]), Some(PawnId(0)));
        assert_eq!(claimed_by(&marks, [1, 1, 1]), None);
    }

    #[test]
    fn a_pawn_can_claim_its_own_mark_again() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);
        marks.claim([1, 1, 1], PawnId(0));

        let again = marks.claim([1, 1, 1], PawnId(0));

        assert!(again);
        assert_eq!(claimed_by(&marks, [1, 1, 1]), Some(PawnId(0)));
    }

    #[test]
    fn cancelling_or_removing_a_claimed_mark_takes_the_claim_with_it() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);
        marks.toggle([2, 2, 2]);
        marks.claim([1, 1, 1], PawnId(0));
        marks.claim([2, 2, 2], PawnId(0));

        marks.toggle([1, 1, 1]);
        marks.block_removed([2, 2, 2]);
        marks.toggle([1, 1, 1]);
        marks.toggle([2, 2, 2]);

        assert_eq!(claimed_by(&marks, [1, 1, 1]), None, "re-marked fresh");
        assert_eq!(claimed_by(&marks, [2, 2, 2]), None, "re-marked fresh");
        assert_eq!(marks.unclaimed().count(), 2);
    }

    #[test]
    fn stock_grows_by_the_yield() {
        let mut colony = Colony::default();
        let ore = ResourceYield {
            resource_id: 7,
            amount: 1,
        };

        let before = colony.stock.count(7);
        colony.stock.add(ore.resource_id, ore.amount);
        colony.stock.add(ore.resource_id, ore.amount);
        colony.stock.add(3, 4);

        assert_eq!(before, 0, "a new colony has gathered nothing");
        assert_eq!(colony.stock.count(7), 2);
        assert_eq!(colony.stock.count(3), 4, "resources count apart");
        assert!(colony.marks.iter().next().is_none(), "stock is not marks");
    }

    proptest! {
        #[test]
        fn toggling_twice_leaves_the_marks_unchanged(
            existing in proptest::collection::btree_set(any::<[i32; 3]>(), 0..8),
            fresh in any::<[i32; 3]>(),
            pick in any::<proptest::sample::Index>(),
            from_existing in any::<bool>(),
        ) {
            let pos = if from_existing && !existing.is_empty() {
                *existing.iter().nth(pick.index(existing.len())).expect("index is in range")
            } else {
                fresh
            };
            let mut marks = MineMarks::default();
            for &p in &existing {
                marks.toggle(p);
            }
            let before = marked(&marks);

            marks.toggle(pos);
            marks.toggle(pos);

            prop_assert_eq!(marked(&marks), before);
        }
    }
}
