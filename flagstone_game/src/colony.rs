//! Colony state: the orders the player has given the world, independent of any pawn.

use std::collections::BTreeMap;

use crate::inventory::Inventory;
use crate::pawn::PawnId;

/// The orders a colony holds and what its pawns have brought in.
#[derive(Debug, Default)]
pub struct Colony {
    pub marks: MineMarks,
    /// The colony's totals: what pawn jobs have mined, per resource.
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
    /// Marks an unmarked block and cancels a marked one, claimed or not.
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

    /// Gives the mark on `pos` to `pawn`. `false`, changing nothing, when `pos` is not
    /// marked or another pawn (or this one) already holds it.
    pub fn claim(&mut self, pos: [i32; 3], pawn: PawnId) -> bool {
        match self.marks.get_mut(&pos) {
            Some(mark) if mark.claimed_by.is_none() => {
                mark.claimed_by = Some(pawn);
                true
            }
            _ => false,
        }
    }

    /// Takes the claim off `pos`, keeping the mark; does nothing for an unmarked block.
    pub fn release(&mut self, pos: [i32; 3]) {
        if let Some(mark) = self.marks.get_mut(&pos) {
            mark.claimed_by = None;
        }
    }

    /// The marked blocks no pawn has claimed, in key order.
    pub fn unclaimed(&self) -> impl Iterator<Item = [i32; 3]> {
        self.marks
            .iter()
            .filter(|(_, mark)| mark.claimed_by.is_none())
            .map(|(pos, _)| *pos)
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

    fn claimed_by(marks: &MineMarks, pos: [i32; 3]) -> Option<PawnId> {
        marks
            .iter()
            .find(|(marked, _)| *marked == pos)
            .and_then(|(_, mark)| mark.claimed_by)
    }

    #[test]
    fn claim_and_release_round_trip() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 0, 0]);
        marks.toggle([2, 0, 0]);
        assert_eq!(
            marks.unclaimed().collect::<Vec<_>>(),
            [[1, 0, 0], [2, 0, 0]]
        );

        let claimed = marks.claim([1, 0, 0], PawnId(3));

        assert!(claimed);
        assert_eq!(claimed_by(&marks, [1, 0, 0]), Some(PawnId(3)));
        assert_eq!(claimed_by(&marks, [2, 0, 0]), None, "other marks stay free");
        assert_eq!(marks.unclaimed().collect::<Vec<_>>(), [[2, 0, 0]]);
        assert!(marks.contains([1, 0, 0]), "a claim keeps the mark");

        marks.release([1, 0, 0]);

        assert_eq!(claimed_by(&marks, [1, 0, 0]), None);
        assert!(marks.contains([1, 0, 0]), "a release keeps the mark");
        assert_eq!(
            marks.unclaimed().collect::<Vec<_>>(),
            [[1, 0, 0], [2, 0, 0]]
        );
    }

    #[test]
    fn a_claimed_mark_cannot_be_claimed_again() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 0, 0]);
        marks.claim([1, 0, 0], PawnId(3));

        let by_another = marks.claim([1, 0, 0], PawnId(4));
        let by_the_same = marks.claim([1, 0, 0], PawnId(3));

        assert!(!by_another);
        assert!(!by_the_same);
        assert_eq!(claimed_by(&marks, [1, 0, 0]), Some(PawnId(3)));
    }

    #[test]
    fn a_mark_cancelled_and_made_again_can_be_claimed_by_another_pawn() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 0, 0]);
        marks.claim([1, 0, 0], PawnId(3));
        marks.toggle([1, 0, 0]);
        marks.toggle([1, 0, 0]);

        let claimed = marks.claim([1, 0, 0], PawnId(4));

        assert!(claimed);
        assert_eq!(claimed_by(&marks, [1, 0, 0]), Some(PawnId(4)));
    }

    #[test]
    fn claiming_an_unmarked_block_marks_nothing() {
        let mut marks = MineMarks::default();

        let claimed = marks.claim([5, 5, 5], PawnId(0));

        assert!(!claimed);
        assert!(!marks.contains([5, 5, 5]));
        assert_eq!(marked(&marks), Vec::<[i32; 3]>::new());
    }

    #[test]
    fn cancelling_a_claimed_mark_removes_it_and_the_claim() {
        let mut marks = MineMarks::default();
        marks.toggle([1, 0, 0]);
        marks.claim([1, 0, 0], PawnId(3));

        let change = marks.toggle([1, 0, 0]);
        marks.toggle([1, 0, 0]);

        assert_eq!(change, MarkChange::Cancelled);
        assert_eq!(
            claimed_by(&marks, [1, 0, 0]),
            None,
            "a fresh mark starts unclaimed"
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
}
