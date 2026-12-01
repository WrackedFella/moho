//! Colony state: the orders the player has given the world, independent of any pawn.

use std::collections::BTreeSet;

use crate::inventory::Inventory;
use crate::pawn::PawnId;

/// The orders a colony holds and what it has gathered.
#[derive(Debug, Default)]
pub struct Colony {
    pub marks: MineMarks,
    /// The colony's total of each resource, fed by pawn jobs.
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
    /// The pawn walking to dig this block, if one has taken it.
    pub claimed_by: Option<PawnId>,
}

/// The blocks marked for mining, keyed by block position.
///
/// A set while a mark carries no data (`clippy::zero_sized_map_values`); it becomes a map
/// from position to [`MineMark`] when a mark gains a claim.
#[derive(Debug, Default)]
pub struct MineMarks {
    marks: BTreeSet<[i32; 3]>,
}

impl MineMarks {
    /// Marks an unmarked block and cancels a marked one.
    pub fn toggle(&mut self, pos: [i32; 3]) -> MarkChange {
        if self.marks.remove(&pos) {
            MarkChange::Cancelled
        } else {
            self.marks.insert(pos);
            MarkChange::Marked
        }
    }

    pub fn contains(&self, pos: [i32; 3]) -> bool {
        self.marks.contains(&pos)
    }

    /// The marked blocks in key order.
    pub fn iter(&self) -> impl Iterator<Item = ([i32; 3], &MineMark)> {
        self.marks
            .iter()
            .map(|pos| (*pos, &MineMark { claimed_by: None }))
    }

    /// Gives a marked block to `pawn`. Does nothing for an unmarked block or one another pawn
    /// already holds.
    pub fn claim(&mut self, _pos: [i32; 3], _pawn: PawnId) {
        todo!("MineMarks::claim")
    }

    /// Frees the claim on a block, leaving its mark; does nothing for an unmarked block.
    pub fn release(&mut self, _pos: [i32; 3]) {
        todo!("MineMarks::release")
    }

    /// The marked blocks no pawn holds, in key order.
    pub fn unclaimed(&self) -> Vec<[i32; 3]> {
        todo!("MineMarks::unclaimed")
    }

    /// Drops the mark on a block that no longer exists; does nothing for an unmarked one.
    pub fn block_removed(&mut self, pos: [i32; 3]) {
        self.marks.remove(&pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    fn holder(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(at, _)| *at == pos)
            .expect("the block is marked")
            .1
            .claimed_by
    }

    #[test]
    fn stock_grows_by_the_yield() {
        let mut colony = Colony::default();
        let ore = crate::inventory::ResourceYield {
            resource_id: 7,
            amount: 1,
        };

        colony.stock.add(ore.resource_id, ore.amount);
        colony.stock.add(ore.resource_id, ore.amount);
        colony.stock.add(2, 5);

        assert_eq!(colony.stock.count(7), 2);
        assert_eq!(colony.stock.count(2), 5);
        assert_eq!(colony.stock.count(1), 0);
    }

    #[test]
    fn claim_and_release_round_trip() {
        let mut marks = MineMarks::default();
        marks.toggle([3, 4, 5]);
        marks.toggle([9, 9, 9]);
        assert_eq!(marks.unclaimed(), [[3, 4, 5], [9, 9, 9]]);

        marks.claim([3, 4, 5], PawnId(0));

        assert_eq!(holder(&marks, [3, 4, 5]), Some(PawnId(0)));
        assert_eq!(holder(&marks, [9, 9, 9]), None, "only the claimed mark");
        assert_eq!(marks.unclaimed(), [[9, 9, 9]]);
        assert!(marks.contains([3, 4, 5]), "a claimed block is still marked");

        marks.release([3, 4, 5]);

        assert_eq!(holder(&marks, [3, 4, 5]), None);
        assert_eq!(marks.unclaimed(), [[3, 4, 5], [9, 9, 9]]);
        assert!(marks.contains([3, 4, 5]), "releasing keeps the mark");
    }

    #[test]
    fn claiming_or_releasing_an_unmarked_block_marks_nothing() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);

        marks.claim([8, 8, 8], PawnId(0));
        marks.release([7, 7, 7]);

        assert_eq!(marked(&marks), [[1, 1, 1]]);
        assert_eq!(holder(&marks, [1, 1, 1]), None);
    }

    #[test]
    fn a_second_claim_does_not_take_a_held_mark() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);
        marks.claim([1, 1, 1], PawnId(0));

        marks.claim([1, 1, 1], PawnId(1));

        assert_eq!(holder(&marks, [1, 1, 1]), Some(PawnId(0)));
    }

    #[test]
    fn unclaimed_marks_come_in_key_order() {
        let mut marks = MineMarks::default();
        for pos in [[5, 0, 0], [-1, 9, 9], [5, -3, 2], [0, 0, 0]] {
            marks.toggle(pos);
        }
        marks.claim([0, 0, 0], PawnId(0));

        assert_eq!(marks.unclaimed(), [[-1, 9, 9], [5, -3, 2], [5, 0, 0]]);
    }

    #[test]
    fn a_removed_block_drops_its_claim_with_its_mark() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);
        marks.claim([1, 1, 1], PawnId(0));

        marks.block_removed([1, 1, 1]);
        marks.toggle([1, 1, 1]);

        assert_eq!(
            holder(&marks, [1, 1, 1]),
            None,
            "a fresh mark starts unclaimed"
        );
    }

    #[test]
    fn cancelling_a_claimed_mark_removes_it() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 1, 1]);
        marks.claim([1, 1, 1], PawnId(0));

        let change = marks.toggle([1, 1, 1]);

        assert_eq!(change, MarkChange::Cancelled);
        assert!(marks.unclaimed().is_empty());
        assert!(!marks.contains([1, 1, 1]));
    }
}
