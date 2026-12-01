//! Where a pawn can stand and how it walks between cells of the voxel grid.
//!
//! Strategy-line domain code (ADR-0019): what a pawn can stand on is a pawn rule, so the
//! router reads the grid through `is_solid_at` and lives here, not in `flagstone_voxel`.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// The most cells one search expands before it gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground in the cell below and three
/// cells of air from the feet up (the capsule is 2.3 m tall).
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && !grid.is_solid_at(cell)
        && !grid.is_solid_at(cell + BlockPos::Y)
        && !grid.is_solid_at(cell + BlockPos::Y * 2)
}

/// The cell holding a pawn's feet: each axis floored.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The cheapest walk over standable cells from `start` to the first cell `is_goal` accepts,
/// as the cells to stand in, first to last. The first cell is `start`, or the cell one above
/// or below it when `start` itself is not standable (a pawn on a slope); the last is the goal
/// cell.
///
/// Moves are the four horizontal neighbours, up or down one block; a step up needs a fourth
/// cell of air above the current feet. Costs are one per move and `toward` anchors the
/// Manhattan heuristic. Ties break on lower cost so far, then on insertion order, so the same
/// grid always gives the same route. `None` when no goal is reachable within `budget`
/// expansions.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&cell| standable(grid, cell))?;
    let heuristic = |cell: BlockPos| (cell.x - toward.x).abs() + (cell.z - toward.z).abs();

    // Each node is a cell, its cost so far and the node it was reached from; a node's index
    // is its insertion order.
    let mut nodes: Vec<(BlockPos, i32, Option<usize>)> = vec![(start, 0, None)];
    let mut best_cost: HashMap<BlockPos, i32> = HashMap::from([(start, 0)]);
    let mut open = BinaryHeap::from([Reverse((heuristic(start), 0, 0usize))]);
    let mut expanded = 0;

    while let Some(Reverse((_, cost, index))) = open.pop() {
        let (cell, _, _) = nodes[index];
        if best_cost.get(&cell).is_some_and(|&best| cost > best) {
            continue;
        }
        if is_goal(cell) {
            let mut path = vec![cell];
            let mut at = nodes[index].2;
            while let Some(parent) = at {
                path.push(nodes[parent].0);
                at = nodes[parent].2;
            }
            path.reverse();
            return Some(path);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for next in steps(grid, cell) {
            let next_cost = cost + 1;
            if best_cost.get(&next).is_some_and(|&best| best <= next_cost) {
                continue;
            }
            best_cost.insert(next, next_cost);
            nodes.push((next, next_cost, Some(index)));
            open.push(Reverse((
                next_cost + heuristic(next),
                next_cost,
                nodes.len() - 1,
            )));
        }
    }
    None
}

/// The cells a pawn standing in `cell` can walk to in one move.
fn steps(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> {
    const HORIZONTAL: [BlockPos; 4] = [
        BlockPos::new(1, 0, 0),
        BlockPos::new(-1, 0, 0),
        BlockPos::new(0, 0, 1),
        BlockPos::new(0, 0, -1),
    ];
    let headroom = !grid.is_solid_at(cell + BlockPos::Y * 3);
    HORIZONTAL.into_iter().filter_map(move |offset| {
        let level = cell + offset;
        if standable(grid, level) {
            return Some(level);
        }
        let up = level + BlockPos::Y;
        if headroom && standable(grid, up) {
            return Some(up);
        }
        let down = level - BlockPos::Y;
        (standable(grid, down) && !grid.is_solid_at(level + BlockPos::Y * 2)).then_some(down)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn grid_with(blocks: impl IntoIterator<Item = BlockPos>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for pos in blocks {
            grid.mutator().place(pos, 1, None);
        }
        grid
    }

    /// A one-block floor at `y = 0` over `x` in `0..width` and `z` in `0..depth`: pawns stand
    /// in the cells at `y = 1`.
    fn floor(width: i32, depth: i32) -> Vec<BlockPos> {
        (0..width)
            .flat_map(|x| (0..depth).map(move |z| BlockPos::new(x, 0, z)))
            .collect()
    }

    /// A wall across the floor at `x`: blocks for `y` in `lo..=hi` at every `z` in `0..depth`.
    fn wall(x: i32, lo: i32, hi: i32, depth: i32) -> Vec<BlockPos> {
        (lo..=hi)
            .flat_map(|y| (0..depth).map(move |z| BlockPos::new(x, y, z)))
            .collect()
    }

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn walk_to(grid: &VoxelGrid, from: BlockPos, to: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, from, |at| at == to, to, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let open = grid_with(floor(3, 3));
        let with_block_at = |at: BlockPos| {
            let mut blocks = floor(3, 3);
            blocks.push(at);
            grid_with(blocks)
        };

        assert!(standable(&open, cell(1, 1, 1)), "ground below, open air");
        assert!(!standable(&open, cell(1, 2, 1)), "air below is no ground");
        assert!(!standable(&open, cell(1, 0, 1)), "inside the ground");
        assert!(
            !standable(&with_block_at(cell(1, 1, 1)), cell(1, 1, 1)),
            "the feet cell is solid"
        );
        assert!(
            !standable(&with_block_at(cell(1, 2, 1)), cell(1, 1, 1)),
            "the second cell is solid"
        );
        assert!(
            !standable(&with_block_at(cell(1, 3, 1)), cell(1, 1, 1)),
            "the third cell is solid"
        );
        assert!(
            standable(&with_block_at(cell(1, 4, 1)), cell(1, 1, 1)),
            "a ceiling above three cells of air is fine"
        );
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(1.5, 1.0, 2.5)), cell(1, 1, 2));
        assert_eq!(feet_cell(Vec3::new(-0.2, 3.999, -1.0)), cell(-1, 3, -1));
        assert_eq!(feet_cell(Vec3::ZERO), cell(0, 0, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = grid_with(floor(8, 3));

        let path = walk_to(&grid, cell(0, 1, 1), cell(5, 1, 1));

        let expected: Vec<BlockPos> = (0..=5).map(|x| cell(x, 1, 1)).collect();
        assert_eq!(path, Some(expected));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut blocks = floor(8, 3);
        blocks.extend(wall(3, 1, 1, 3));
        let grid = grid_with(blocks);

        let path = walk_to(&grid, cell(0, 1, 1), cell(6, 1, 1));

        assert_eq!(
            path,
            Some(vec![
                cell(0, 1, 1),
                cell(1, 1, 1),
                cell(2, 1, 1),
                cell(3, 2, 1),
                cell(4, 1, 1),
                cell(5, 1, 1),
                cell(6, 1, 1),
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut blocks = floor(8, 3);
        blocks.extend(wall(3, 1, 2, 3));
        let grid = grid_with(blocks);

        let path = walk_to(&grid, cell(0, 1, 1), cell(6, 1, 1));

        assert_eq!(path, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut rise = floor(8, 3);
        rise.extend(wall(3, 1, 1, 3));
        let open = grid_with(rise.clone());
        // A ceiling over the foot of the rise: the fourth cell above the feet at x = 2.
        let mut ceilinged = rise;
        ceilinged.extend(wall(2, 4, 4, 3));
        let low = grid_with(ceilinged);

        let with_headroom = walk_to(&open, cell(0, 1, 1), cell(6, 1, 1));
        let without = walk_to(&low, cell(0, 1, 1), cell(6, 1, 1));

        assert!(with_headroom.is_some(), "the rise can be climbed");
        assert_eq!(
            without, None,
            "a ceiling one cell short of the step stops it"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut blocks = floor(8, 8);
        for (x, z) in [(4, 3), (4, 5), (3, 4), (5, 4)] {
            blocks.push(cell(x, 1, z));
            blocks.push(cell(x, 2, z));
        }
        let grid = grid_with(blocks);

        let path = walk_to(&grid, cell(0, 1, 0), cell(4, 1, 4));

        assert_eq!(path, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = grid_with(floor(64, 3));
        let goal = cell(60, 1, 1);

        let starved = route(&grid, cell(0, 1, 1), |at| at == goal, goal, 10);
        let funded = route(
            &grid,
            cell(0, 1, 1),
            |at| at == goal,
            goal,
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(starved, None, "ten expansions cannot cross sixty cells");
        assert_eq!(funded.map(|path| path.len()), Some(61));
        assert_eq!(ROUTE_NODE_BUDGET, 4096);
    }

    #[test]
    fn a_start_on_a_slope_tries_the_cells_above_and_below() {
        let grid = grid_with(floor(8, 3));

        let from_below = walk_to(&grid, cell(0, 0, 1), cell(3, 1, 1));
        let from_above = walk_to(&grid, cell(0, 2, 1), cell(3, 1, 1));

        let expected: Vec<BlockPos> = (0..=3).map(|x| cell(x, 1, 1)).collect();
        assert_eq!(from_below, Some(expected.clone()));
        assert_eq!(from_above, Some(expected));
    }

    /// A floor over an 8 by 8 square with columns of up to three extra blocks.
    fn bumpy(bumps: &[(i32, i32, i32)]) -> VoxelGrid {
        let mut blocks = floor(8, 8);
        for &(x, z, height) in bumps {
            blocks.extend((1..=height).map(|y| cell(x, y, z)));
        }
        grid_with(blocks)
    }

    /// The cell a pawn stands in on the column at `(x, z)` of [`bumpy`] with the same bumps.
    fn standing_on(bumps: &[(i32, i32, i32)], x: i32, z: i32) -> BlockPos {
        let top = bumps
            .iter()
            .filter(|&&(bx, bz, _)| bx == x && bz == z)
            .map(|&(_, _, height)| height)
            .max()
            .unwrap_or(0);
        cell(x, top + 1, z)
    }

    fn bumps_strategy() -> impl Strategy<Value = Vec<(i32, i32, i32)>> {
        proptest::collection::vec((0..8i32, 0..8i32, 1..=3i32), 0..24)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            bumps in bumps_strategy(),
            from in (0..8i32, 0..8i32),
            to in (0..8i32, 0..8i32),
        ) {
            let grid = bumpy(&bumps);
            let start = standing_on(&bumps, from.0, from.1);
            let goal = standing_on(&bumps, to.0, to.1);

            let path = walk_to(&grid, start, goal);

            if let Some(path) = path {
                prop_assert_eq!(path.first().copied(), Some(start));
                prop_assert_eq!(path.last().copied(), Some(goal));
                for at in &path {
                    prop_assert!(standable(&grid, *at), "{at} is not standable");
                }
                for pair in path.windows(2) {
                    let (prev, next) = (pair[0], pair[1]);
                    let horizontal = (next.x - prev.x).abs() + (next.z - prev.z).abs();
                    prop_assert_eq!(horizontal, 1, "{} to {} is not one step", prev, next);
                    prop_assert!((next.y - prev.y).abs() <= 1, "{prev} to {next} climbs too much");
                    if next.y > prev.y {
                        prop_assert!(
                            !grid.is_solid_at(prev + BlockPos::Y * 3),
                            "{prev} climbs without headroom"
                        );
                    }
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            bumps in bumps_strategy(),
            from in (0..8i32, 0..8i32),
            to in (0..8i32, 0..8i32),
        ) {
            let forward = bumpy(&bumps);
            let mut reversed_bumps = bumps.clone();
            reversed_bumps.reverse();
            let reversed = bumpy(&reversed_bumps);
            let start = standing_on(&bumps, from.0, from.1);
            let goal = standing_on(&bumps, to.0, to.1);

            let first = walk_to(&forward, start, goal);
            let again = walk_to(&forward, start, goal);
            let other_order = walk_to(&reversed, start, goal);

            prop_assert_eq!(&first, &again);
            prop_assert_eq!(&first, &other_order);
        }
    }
}
