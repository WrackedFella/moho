//! Routing for the strategy line's pawns: which cells a pawn can stand on and how it walks
//! between them over the voxel ground.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Cells a search expands before it gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and the capsule's
/// height of air (three cells) from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..CAPSULE_CELLS).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding the point `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// Cells of air from the feet up that the 2.3 m capsule needs.
const CAPSULE_CELLS: i32 = 3;

const HORIZONTAL_MOVES: [BlockPos; 4] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// The standable cells one move from `cell`: level, a step up (which needs a fourth cell of
/// air above the feet) or a step down.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    let headroom = !grid.is_solid_at(cell + BlockPos::Y * CAPSULE_CELLS);
    HORIZONTAL_MOVES.into_iter().flat_map(move |step| {
        let beside = cell + step;
        [
            Some(beside),
            headroom.then_some(beside + BlockPos::Y),
            Some(beside - BlockPos::Y),
        ]
        .into_iter()
        .flatten()
        .filter(|next| standable(grid, *next))
    })
}

/// The fewest moves between two cells on open ground. A step up or down changes the height
/// in the same move as a horizontal one, so height only counts when it exceeds the
/// horizontal distance.
fn manhattan(a: BlockPos, b: BlockPos) -> u32 {
    let apart = (a - b).abs();
    (apart.x + apart.z).max(apart.y) as u32
}

/// The cells to walk from `start` to the nearest cell satisfying `is_goal`, not counting
/// `start`, each one a standable neighbour of the one before: four horizontal moves, one
/// block up or down. A step up needs a fourth cell of air above the current feet.
///
/// `toward` steers the search (Manhattan distance to it) and must be near the goals. A
/// `start` that is not standable tries the cell above and the cell below it. `None` when no
/// goal is reachable, or the search expands more than `budget` cells.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|cell| standable(grid, *cell))?;

    // Each node is (cell, index of its parent, steps taken); a node's index is its insertion
    // order, the last tie-break after the estimate and the steps taken.
    let mut nodes = vec![(start, None, 0_u32)];
    let mut best = HashMap::from([(start, 0_u32)]);
    let mut open = BinaryHeap::from([Reverse((manhattan(start, toward), 0_u32, 0_usize))]);
    let mut expanded = 0;
    while let Some(Reverse((_, _, index))) = open.pop() {
        let (cell, _, steps) = nodes[index];
        if best.get(&cell).is_some_and(|&known| known < steps) {
            continue;
        }
        if is_goal(cell) {
            let mut cells = Vec::new();
            let mut at = index;
            while let (cell, Some(parent), _) = nodes[at] {
                cells.push(cell);
                at = parent;
            }
            cells.reverse();
            return Some(cells);
        }
        if expanded == budget {
            return None;
        }
        expanded += 1;
        for next in neighbours(grid, cell) {
            let next_steps = steps + 1;
            if best.get(&next).is_some_and(|&known| known <= next_steps) {
                continue;
            }
            best.insert(next, next_steps);
            nodes.push((next, Some(index), next_steps));
            open.push(Reverse((
                next_steps + manhattan(next, toward),
                next_steps,
                nodes.len() - 1,
            )));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::ops::RangeInclusive;

    const GROUND: u32 = 1;

    fn place(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(BlockPos::new(x, y, z), GROUND, None);
    }

    /// One layer of ground at `y = 0`, so the walkable cells are at `y = 1`.
    fn floor(xs: RangeInclusive<i32>, zs: RangeInclusive<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                place(&mut grid, x, 0, z);
            }
        }
        grid
    }

    /// A wall of blocks across every row of `floor(0..=10, 0..=4)` at column `x`, `height`
    /// blocks high starting on the ground.
    fn ridge(grid: &mut VoxelGrid, x: i32, height: i32) {
        for z in 0..=4 {
            for y in 1..=height {
                place(grid, x, y, z);
            }
        }
    }

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn route_between(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(2.9, 1.0, 3.0)), cell(2, 1, 3));
        assert_eq!(feet_cell(Vec3::new(-0.1, 4.99, -3.5)), cell(-1, 4, -4));
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let on_ground = floor(0..=2, 0..=2);
        let mut no_ground = floor(0..=2, 0..=2);
        no_ground.mutator().remove(cell(1, 0, 1));
        let mut low_ceiling = floor(0..=2, 0..=2);
        place(&mut low_ceiling, 1, 2, 1);
        let mut head_height = floor(0..=2, 0..=2);
        place(&mut head_height, 1, 3, 1);
        let mut clear_above = floor(0..=2, 0..=2);
        place(&mut clear_above, 1, 4, 1);
        let mut inside_a_block = floor(0..=2, 0..=2);
        place(&mut inside_a_block, 1, 1, 1);

        assert!(standable(&on_ground, cell(1, 1, 1)), "open ground");
        assert!(!standable(&no_ground, cell(1, 1, 1)), "nothing below");
        assert!(
            !standable(&low_ceiling, cell(1, 1, 1)),
            "a block one cell above the feet leaves one cell of air"
        );
        assert!(
            !standable(&head_height, cell(1, 1, 1)),
            "a block two cells above the feet leaves two cells of air"
        );
        assert!(
            standable(&clear_above, cell(1, 1, 1)),
            "the fourth cell does not matter to standing"
        );
        assert!(
            !standable(&inside_a_block, cell(1, 1, 1)),
            "the feet cell is solid"
        );
        assert!(
            !standable(&on_ground, cell(1, 2, 1)),
            "a cell in the air has no ground below it"
        );
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = floor(0..=10, 0..=4);

        let found = route_between(&grid, cell(1, 1, 2), cell(6, 1, 2));

        assert_eq!(
            found,
            Some(vec![
                cell(2, 1, 2),
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 1, 2),
                cell(6, 1, 2)
            ])
        );
    }

    #[test]
    fn a_route_from_the_goal_is_empty() {
        let grid = floor(0..=10, 0..=4);

        let found = route_between(&grid, cell(3, 1, 2), cell(3, 1, 2));

        assert_eq!(found, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = floor(0..=10, 0..=4);
        ridge(&mut grid, 5, 1);

        let found = route_between(&grid, cell(2, 1, 2), cell(8, 1, 2));

        assert_eq!(
            found,
            Some(vec![
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 2, 2),
                cell(6, 1, 2),
                cell(7, 1, 2),
                cell(8, 1, 2)
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let open = floor(0..=10, 0..=4);
        let mut walled = floor(0..=10, 0..=4);
        ridge(&mut walled, 5, 2);

        let through_open = route_between(&open, cell(2, 1, 2), cell(8, 1, 2));
        let through_wall = route_between(&walled, cell(2, 1, 2), cell(8, 1, 2));

        assert!(through_open.is_some(), "the control crosses the open floor");
        assert_eq!(through_wall, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut clear = floor(0..=10, 0..=4);
        ridge(&mut clear, 5, 1);
        let mut capped = floor(0..=10, 0..=4);
        ridge(&mut capped, 5, 1);
        for z in 0..=4 {
            place(&mut capped, 4, 4, z);
        }

        let with_headroom = route_between(&clear, cell(2, 1, 2), cell(8, 1, 2));
        let without = route_between(&capped, cell(2, 1, 2), cell(8, 1, 2));

        assert!(
            standable(&capped, cell(4, 1, 2)),
            "the cell under the cap is standable, the step up from it is not"
        );
        assert!(with_headroom.is_some(), "the control climbs");
        assert_eq!(without, None);
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let open = floor(0..=12, 0..=12);
        let mut walled_in = floor(0..=12, 0..=12);
        for x in 7..=9 {
            for z in 7..=9 {
                if (x, z) != (8, 8) {
                    place(&mut walled_in, x, 1, z);
                    place(&mut walled_in, x, 2, z);
                }
            }
        }
        let mut low_ring = floor(0..=12, 0..=12);
        for x in 7..=9 {
            for z in 7..=9 {
                if (x, z) != (8, 8) {
                    place(&mut low_ring, x, 1, z);
                }
            }
        }

        let into_open = route_between(&open, cell(2, 1, 2), cell(8, 1, 8));
        let into_low_ring = route_between(&low_ring, cell(2, 1, 2), cell(8, 1, 8));
        let into_walls = route_between(&walled_in, cell(2, 1, 2), cell(8, 1, 8));

        assert!(into_open.is_some(), "open ground is the control");
        assert!(into_low_ring.is_some(), "a one-block ring can be climbed");
        assert_eq!(into_walls, None);
    }

    #[test]
    fn a_goal_across_a_gap_has_no_route() {
        let mut grid = floor(0..=2, 0..=2);
        for x in 6..=8 {
            for z in 0..=2 {
                place(&mut grid, x, 0, z);
            }
        }

        let across = route_between(&grid, cell(1, 1, 1), cell(7, 1, 1));
        let this_side = route_between(&grid, cell(1, 1, 1), cell(2, 1, 2));

        assert!(this_side.is_some(), "the near side is connected");
        assert_eq!(across, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = floor(0..=30, 0..=30);
        let (start, goal) = (cell(1, 1, 1), cell(28, 1, 28));

        let starved = route(&grid, start, |c| c == goal, goal, 10);
        let funded = route(&grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None);
        let funded = funded.expect("the default budget reaches a goal 54 steps away");
        assert_eq!(funded.len(), 54);
        assert_eq!(funded.last(), Some(&goal));
    }

    #[test]
    fn the_nearest_goal_by_route_length_wins() {
        let grid = floor(0..=20, 0..=4);
        let near = cell(6, 1, 2);
        let far = cell(15, 1, 2);

        let found = route(
            &grid,
            cell(2, 1, 2),
            |c| c == near || c == far,
            far,
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(found.and_then(|r| r.last().copied()), Some(near));
    }

    #[test]
    fn a_start_inside_the_ground_or_in_the_air_routes_from_the_standable_cell_beside_it() {
        let grid = floor(0..=10, 0..=4);
        let goal = cell(6, 1, 2);

        let from_inside = route_between(&grid, cell(2, 0, 2), goal);
        let from_above = route_between(&grid, cell(2, 2, 2), goal);

        let expected = vec![cell(3, 1, 2), cell(4, 1, 2), cell(5, 1, 2), goal];
        assert_eq!(from_inside, Some(expected.clone()));
        assert_eq!(from_above, Some(expected));
    }

    #[test]
    fn a_start_two_cells_off_the_ground_has_no_route() {
        let grid = floor(0..=10, 0..=4);

        let floating = route_between(&grid, cell(2, 3, 2), cell(6, 1, 2));
        let adjacent = route_between(&grid, cell(2, 2, 2), cell(6, 1, 2));

        assert!(adjacent.is_some(), "one cell off the ground is forgiven");
        assert_eq!(floating, None);
    }

    /// An 8 x 8 terrain whose column `(x, z)` is `heights[x * 8 + z]` blocks tall, so every
    /// walkable cell is `(x, height, z)`.
    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..8 {
            for z in 0..8 {
                for y in 0..heights[(x * 8 + z) as usize] {
                    place(&mut grid, x, y, z);
                }
            }
        }
        grid
    }

    fn surface(heights: &[i32], index: usize) -> BlockPos {
        cell((index / 8) as i32, heights[index], (index % 8) as i32)
    }

    #[test]
    fn a_goal_across_open_ground_is_found_within_the_cells_between() {
        let grid = floor(0..=40, 0..=40);
        let (start, goal) = (cell(10, 1, 10), cell(20, 1, 20));

        let found = route(&grid, start, |c| c == goal, goal, 120);

        assert_eq!(found.map(|steps| steps.len()), Some(20));
    }

    /// The fewest moves from `start` to `goal`, by breadth-first search.
    fn fewest_moves(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<usize> {
        let mut seen = HashMap::from([(start, 0_usize)]);
        let mut queue = std::collections::VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            let moves = seen[&at];
            if at == goal {
                return Some(moves);
            }
            for next in neighbours(grid, at) {
                if let std::collections::hash_map::Entry::Vacant(slot) = seen.entry(next) {
                    slot.insert(moves + 1);
                    queue.push_back(next);
                }
            }
        }
        None
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4000))]

        #[test]
        fn a_route_is_as_short_as_any_walk_around_the_walls(
            rolls in proptest::collection::vec(0..8u8, 196),
            density in 1..=4u8,
            from in 0..196usize,
            to in 0..196usize,
        ) {
            let mut grid = floor(0..=13, 0..=13);
            for (index, roll) in rolls.iter().enumerate() {
                if *roll < density && index != from && index != to {
                    for y in 1..=4 {
                        place(&mut grid, (index / 14) as i32, y, (index % 14) as i32);
                    }
                }
            }
            let at = |index: usize| cell((index / 14) as i32, 1, (index % 14) as i32);
            let (start, goal) = (at(from), at(to));

            let found = route_between(&grid, start, goal);

            prop_assert_eq!(found.map(|steps| steps.len()), fewest_moves(&grid, start, goal));
        }
    }

    /// The fewest moves from `start` to every cell it can reach, by breadth-first search.
    fn all_moves(grid: &VoxelGrid, start: BlockPos) -> HashMap<BlockPos, usize> {
        let mut seen = HashMap::from([(start, 0_usize)]);
        let mut queue = std::collections::VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            let moves = seen[&at];
            for next in neighbours(grid, at) {
                if let std::collections::hash_map::Entry::Vacant(slot) = seen.entry(next) {
                    slot.insert(moves + 1);
                    queue.push_back(next);
                }
            }
        }
        seen
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        #[test]
        fn a_route_over_stepped_ground_is_as_short_as_any_walk(
            heights in proptest::collection::vec(1..=3i32, 64),
            from in 0..64usize,
            to in 0..64usize,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (surface(&heights, from), surface(&heights, to));

            let found = route_between(&grid, start, goal);

            let fewest = all_moves(&grid, start).get(&goal).copied();
            prop_assert_eq!(found.map(|steps| steps.len()), fewest);
        }

        #[test]
        fn the_nearest_stand_cell_by_route_length_wins_on_stepped_ground(
            heights in proptest::collection::vec(1..=3i32, 64),
            from in 0..64usize,
            at in 0..64usize,
        ) {
            let grid = terrain(&heights);
            let start = surface(&heights, from);
            let block = surface(&heights, at) - BlockPos::Y;
            let digs_from = |cell: BlockPos| {
                let offset = cell - block;
                (offset.x != 0 || offset.z != 0)
                    && offset.x.abs() <= 1
                    && offset.z.abs() <= 1
                    && (-1..=2).contains(&offset.y)
            };

            let found = route(&grid, start, digs_from, block, ROUTE_NODE_BUDGET);

            let nearest = all_moves(&grid, start)
                .into_iter()
                .filter(|(cell, _)| digs_from(*cell))
                .map(|(_, moves)| moves)
                .min();
            prop_assert_eq!(found.map(|steps| steps.len()), nearest);
        }
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(1..=2i32, 64),
            from in 0..64usize,
            to in 0..64usize,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (surface(&heights, from), surface(&heights, to));

            let found = route_between(&grid, start, goal);

            let steps = found.expect("rises of one block never wall a route in");
            prop_assert_eq!(steps.last().copied().unwrap_or(start), goal);
            let mut previous = start;
            for step in steps {
                prop_assert!(standable(&grid, step), "{step:?} is not standable");
                let moved = step - previous;
                prop_assert!(
                    moved.x.abs() + moved.z.abs() == 1,
                    "{previous:?} to {step:?} is not one horizontal move"
                );
                prop_assert!(moved.y.abs() <= 1, "{previous:?} to {step:?}");
                previous = step;
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(1..=2i32, 64),
            from in 0..64usize,
            to in 0..64usize,
        ) {
            let (start, goal) = (surface(&heights, from), surface(&heights, to));

            let first = route_between(&terrain(&heights), start, goal);
            let second = route_between(&terrain(&heights), start, goal);

            prop_assert!(first.is_some(), "rises of one block never wall a route in");
            prop_assert_eq!(first, second);
        }
    }
}
