//! Colony state: the orders the player has given the world, independent of any pawn.

use std::collections::BTreeMap;

use crate::inventory::Inventory;
use crate::pawn::PawnId;

/// The orders a colony holds and the resources it has gathered.
#[derive(Debug, Default)]
pub struct Colony {
    pub marks: MineMarks,
    /// The colony's total of each resource.
    pub stock: Inventory,
}

/// What a mark order does to a block that is, or is not, marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkChange {
    Marked,
    Cancelled,
}

/// An order to dig one block, and the pawn holding it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MineMark {
    pub claimed_by: Option<PawnId>,
}

/// The blocks marked for mining, keyed by block position.
#[derive(Debug, Default)]
pub struct MineMarks {
    marks: BTreeMap<[i32; 3], MineMark>,
}

impl MineMarks {
    /// Marks an unmarked block and cancels a marked one.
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

    /// The pawn holding the mark on `pos`; `None` when the block is unmarked or the mark is free.
    pub fn claimed_by(&self, pos: [i32; 3]) -> Option<PawnId> {
        self.marks.get(&pos)?.claimed_by
    }

    /// The marked blocks in key order.
    pub fn iter(&self) -> impl Iterator<Item = ([i32; 3], &MineMark)> {
        self.marks.iter().map(|(pos, mark)| (*pos, mark))
    }

    /// Drops the mark on a block that no longer exists; does nothing for an unmarked one.
    pub fn block_removed(&mut self, pos: [i32; 3]) {
        self.marks.remove(&pos);
    }

    /// Gives the mark on `pos` to `pawn`. `false`, changing nothing, when the block is not
    /// marked or another pawn holds the mark.
    pub fn claim(&mut self, pos: [i32; 3], pawn: PawnId) -> bool {
        match self.marks.get_mut(&pos) {
            Some(mark) if mark.claimed_by.is_none_or(|holder| holder == pawn) => {
                mark.claimed_by = Some(pawn);
                true
            }
            _ => false,
        }
    }

    /// Frees the mark on `pos` for any pawn; does nothing for an unmarked or free one.
    pub fn release(&mut self, pos: [i32; 3]) {
        if let Some(mark) = self.marks.get_mut(&pos) {
            mark.claimed_by = None;
        }
    }

    /// The marks no pawn holds, in key order.
    pub fn unclaimed(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.iter()
            .filter(|(_, mark)| mark.claimed_by.is_none())
            .map(|(pos, _)| pos)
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

    fn free(marks: &MineMarks) -> Vec<[i32; 3]> {
        marks.unclaimed().collect()
    }

    #[test]
    fn claim_and_release_round_trip() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 2, 3]);
        marks.toggle([4, 5, 6]);

        let claimed = marks.claim([1, 2, 3], PawnId(0));
        let while_claimed = free(&marks);
        marks.release([1, 2, 3]);
        let after_release = free(&marks);

        assert!(claimed);
        assert_eq!(while_claimed, [[4, 5, 6]]);
        assert_eq!(after_release, [[1, 2, 3], [4, 5, 6]]);
        assert!(marks.contains([1, 2, 3]), "a claim never removes the mark");
    }

    #[test]
    fn a_mark_held_by_one_pawn_cannot_be_claimed_by_another() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 2, 3]);
        marks.claim([1, 2, 3], PawnId(0));

        let taken = marks.claim([1, 2, 3], PawnId(1));

        assert!(!taken);
        assert!(free(&marks).is_empty());
    }

    #[test]
    fn claimed_by_names_the_holder_and_a_re_marked_block_has_none() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 2, 3]);
        marks.claim([1, 2, 3], PawnId(4));
        let held = marks.claimed_by([1, 2, 3]);
        marks.toggle([1, 2, 3]);
        let after_cancel = marks.claimed_by([1, 2, 3]);
        marks.toggle([1, 2, 3]);

        assert_eq!(held, Some(PawnId(4)));
        assert_eq!(after_cancel, None);
        assert_eq!(marks.claimed_by([1, 2, 3]), None, "a fresh mark is free");
        assert_eq!(marks.claimed_by([9, 9, 9]), None);
    }

    #[test]
    fn claiming_an_unmarked_block_does_nothing() {
        let mut marks = MineMarks::default();

        let claimed = marks.claim([1, 2, 3], PawnId(0));

        assert!(!claimed);
        assert!(!marks.contains([1, 2, 3]));
        assert!(free(&marks).is_empty());
    }

    #[test]
    fn cancelling_or_removing_a_claimed_mark_drops_the_claim_with_it() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 2, 3]);
        marks.toggle([4, 5, 6]);
        marks.claim([1, 2, 3], PawnId(0));
        marks.claim([4, 5, 6], PawnId(0));

        marks.toggle([1, 2, 3]);
        marks.block_removed([4, 5, 6]);
        marks.toggle([1, 2, 3]);
        marks.toggle([4, 5, 6]);

        assert_eq!(
            free(&marks),
            [[1, 2, 3], [4, 5, 6]],
            "re-marked blocks start free"
        );
    }

    #[test]
    fn unclaimed_marks_are_listed_in_key_order() {
        let mut marks = MineMarks::default();
        for pos in [[5, 0, 0], [-1, 9, 9], [0, 0, 0]] {
            marks.toggle(pos);
        }
        marks.claim([0, 0, 0], PawnId(0));

        assert_eq!(free(&marks), [[-1, 9, 9], [5, 0, 0]]);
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
