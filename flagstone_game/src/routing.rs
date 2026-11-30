//! Where a pawn can walk: standable cells over the voxel grid and a deterministic route
//! between them. The rules here are the strategy line's own; they agree with the character
//! controller by construction (one-block steps, a capsule 2.3 m tall), not by import.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Expansions a search may make before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and three cells of
/// air from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && !grid.is_solid_at(cell)
        && !grid.is_solid_at(cell + BlockPos::Y)
        && !grid.is_solid_at(cell + BlockPos::Y * 2)
}

/// The cell holding a pawn's feet at `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

const HORIZONTAL: [BlockPos; 4] = [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

/// The standable cells one move from `cell`: level, one block up (needs a fourth cell of air
/// above the current feet) or one block down.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    HORIZONTAL.into_iter().filter_map(move |dir| {
        let level = cell + dir;
        if standable(grid, level) {
            return Some(level);
        }
        let up = level + BlockPos::Y;
        if standable(grid, up) && !grid.is_solid_at(cell + BlockPos::Y * 3) {
            return Some(up);
        }
        let down = level - BlockPos::Y;
        // The body enters the lower column at the upper feet height, so it needs the same
        // three cells of air there that `standable(down)` does not check.
        (standable(grid, down) && !grid.is_solid_at(down + BlockPos::Y * 3)).then_some(down)
    })
}

fn manhattan(a: BlockPos, b: BlockPos) -> i32 {
    (a - b).abs().element_sum()
}

/// The cells to walk through, in order and excluding the start, from `start` to the
/// cheapest cell satisfying `is_goal`; empty when `start` is itself a goal. A start that is
/// not standable tries the cell above, then the one below. Equal costs are settled by
/// nearness to `toward`, then by discovery order, so the same grid always gives the same
/// route. `None` when no goal is reachable within `budget` expansions.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    use std::cmp::Reverse;
    use std::collections::{BinaryHeap, HashMap};

    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&cell| standable(grid, cell))?;
    let mut open = BinaryHeap::new();
    // Each reached cell with its cost so far and the cell it was reached from.
    let mut reached: HashMap<BlockPos, (i32, BlockPos)> = HashMap::new();
    let mut seq = 0_u32;
    reached.insert(start, (0, start));
    open.push(Reverse((
        0,
        manhattan(start, toward),
        seq,
        start.to_array(),
    )));
    let mut expanded = 0;
    while let Some(Reverse((g, _, _, at))) = open.pop() {
        let at = BlockPos::from_array(at);
        if reached.get(&at).is_some_and(|&(best, _)| best < g) {
            continue;
        }
        if is_goal(at) {
            let mut path = Vec::new();
            let mut cursor = at;
            while cursor != start {
                path.push(cursor);
                cursor = reached[&cursor].1;
            }
            path.reverse();
            return Some(path);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for next in neighbours(grid, at) {
            let next_cost = g + 1;
            if reached.get(&next).is_none_or(|&(best, _)| next_cost < best) {
                reached.insert(next, (next_cost, at));
                seq += 1;
                open.push(Reverse((
                    next_cost,
                    manhattan(next, toward),
                    seq,
                    next.to_array(),
                )));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Y of the topmost ground block; pawns stand with their feet one cell above.
    const GROUND: i32 = 4;
    const FEET: i32 = GROUND + 1;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn grid_of(blocks: impl IntoIterator<Item = BlockPos>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for pos in blocks {
            grid.mutator().place(pos, 1, None);
        }
        grid
    }

    /// A ground plane of `width` x `depth` blocks.
    fn plane(width: i32, depth: i32) -> Vec<BlockPos> {
        (0..width)
            .flat_map(|x| (0..depth).map(move |z| cell(x, GROUND, z)))
            .collect()
    }

    /// A full-depth column of blocks at `x` from the ground up through `top`.
    fn wall(x: i32, depth: i32, top: i32) -> Vec<BlockPos> {
        (0..depth)
            .flat_map(|z| (GROUND + 1..=top).map(move |y| cell(x, y, z)))
            .collect()
    }

    fn goal_at(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |c| c == goal
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, goal_at(goal), goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let ground = plane(10, 10);
        let with = |extra: BlockPos| {
            let blocks = ground.iter().copied().chain([extra]);
            grid_of(blocks)
        };
        let spot = cell(5, FEET, 5);

        assert!(standable(&grid_of(ground.clone()), spot), "bare ground");
        assert!(
            !standable(&grid_of(ground.clone()), cell(5, FEET + 1, 5)),
            "a cell with air below has no ground"
        );
        assert!(!standable(&grid_of([]), spot), "nothing under the feet");
        assert!(
            !standable(&with(cell(5, FEET, 5)), spot),
            "feet inside a block"
        );
        assert!(
            !standable(&with(cell(5, FEET + 1, 5)), spot),
            "block at the knees"
        );
        assert!(
            !standable(&with(cell(5, FEET + 2, 5)), spot),
            "block where the head is"
        );
        assert!(
            standable(&with(cell(5, FEET + 3, 5)), spot),
            "three cells of air are enough"
        );
        assert!(
            standable(&with(cell(6, FEET, 5)), spot),
            "a block beside the pawn does not matter"
        );
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(2.5, 5.0, 3.9)), cell(2, 5, 3));
        assert_eq!(feet_cell(Vec3::new(-0.1, 5.99, -2.5)), cell(-1, 5, -3));
        assert_eq!(feet_cell(Vec3::new(7.0, 0.0, 0.0)), cell(7, 0, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = grid_of(plane(12, 8));

        let found = route_to(&grid, cell(2, FEET, 3), cell(7, FEET, 3));

        let expected: Vec<_> = (3..=7).map(|x| cell(x, FEET, 3)).collect();
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn equal_cost_goals_go_to_the_one_nearer_the_toward_cell() {
        let grid = grid_of(plane(14, 14));
        let start = cell(5, FEET, 5);
        let goals = [
            cell(3, FEET, 5),
            cell(7, FEET, 5),
            cell(5, FEET, 3),
            cell(5, FEET, 7),
        ];
        let reach = |toward: BlockPos| {
            route(
                &grid,
                start,
                |c| goals.contains(&c),
                toward,
                ROUTE_NODE_BUDGET,
            )
            .and_then(|path| path.last().copied())
        };

        assert_eq!(reach(cell(12, FEET, 5)), Some(cell(7, FEET, 5)));
        assert_eq!(reach(cell(0, FEET, 5)), Some(cell(3, FEET, 5)));
        assert_eq!(reach(cell(5, FEET, 12)), Some(cell(5, FEET, 7)));
        assert_eq!(reach(cell(5, FEET, 0)), Some(cell(5, FEET, 3)));
    }

    #[test]
    fn nearness_to_the_toward_cell_counts_height_too() {
        let blocks = plane(10, 10).into_iter().chain([cell(5, FEET, 4)]);
        let grid = grid_of(blocks);
        let start = cell(4, FEET, 4);
        let goals = [cell(3, FEET, 4), cell(5, FEET + 1, 4)];

        let found = route(
            &grid,
            start,
            |c| goals.contains(&c),
            cell(5, FEET + 4, 4),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(
            found.and_then(|p| p.last().copied()),
            Some(cell(5, FEET + 1, 4))
        );
    }

    #[test]
    fn equally_short_routes_are_settled_by_discovery_order() {
        let grid = grid_of(plane(10, 10));

        let found = route_to(&grid, cell(2, FEET, 2), cell(4, FEET, 4));

        let expected = vec![
            cell(3, FEET, 2),
            cell(4, FEET, 2),
            cell(4, FEET, 3),
            cell(4, FEET, 4),
        ];
        assert_eq!(found, Some(expected), "east moves are discovered first");
    }

    #[test]
    fn descending_needs_headroom_in_the_lower_column() {
        let step: Vec<_> = (0..=4)
            .flat_map(|x| (0..8).map(move |z| cell(x, GROUND + 1, z)))
            .collect();
        let open = grid_of(plane(12, 8).into_iter().chain(step.clone()));
        let ceiling = (0..8).map(|z| cell(5, FEET + 3, z));
        let low = grid_of(plane(12, 8).into_iter().chain(step).chain(ceiling));
        let (start, goal) = (cell(4, FEET + 1, 3), cell(7, FEET, 3));

        let free = route_to(&open, start, goal);
        let under_ceiling = route_to(&low, start, goal);

        assert_eq!(
            free,
            Some(vec![cell(5, FEET, 3), cell(6, FEET, 3), cell(7, FEET, 3)]),
            "without the ceiling the step down is walkable"
        );
        assert_eq!(
            under_ceiling, None,
            "the body still stands at the upper height while it enters the lower column"
        );
    }

    #[test]
    fn a_route_from_a_goal_cell_is_empty() {
        let grid = grid_of(plane(6, 6));

        let found = route_to(&grid, cell(2, FEET, 2), cell(2, FEET, 2));

        assert_eq!(found, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let blocks = plane(12, 8).into_iter().chain(wall(5, 8, GROUND + 1));
        let grid = grid_of(blocks);

        let found = route_to(&grid, cell(2, FEET, 3), cell(8, FEET, 3));

        let expected = vec![
            cell(3, FEET, 3),
            cell(4, FEET, 3),
            cell(5, FEET + 1, 3),
            cell(6, FEET, 3),
            cell(7, FEET, 3),
            cell(8, FEET, 3),
        ];
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let blocks = plane(12, 8).into_iter().chain(wall(5, 8, GROUND + 2));
        let grid = grid_of(blocks);

        let found = route_to(&grid, cell(2, FEET, 3), cell(8, FEET, 3));

        assert_eq!(found, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let rise = plane(12, 8).into_iter().chain(wall(5, 8, GROUND + 1));
        let open = grid_of(rise.clone());
        let ceiling = (0..8).map(|z| cell(4, FEET + 3, z));
        let low = grid_of(rise.chain(ceiling));

        let free = route_to(&open, cell(2, FEET, 3), cell(8, FEET, 3));
        let under_ceiling = route_to(&low, cell(2, FEET, 3), cell(8, FEET, 3));

        assert!(free.is_some(), "without the ceiling the rise is climbable");
        assert_eq!(
            under_ceiling, None,
            "a block over the step cell stops the climb"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let ring: Vec<_> = (4..=6)
            .flat_map(|x| (4..=6).map(move |z| (x, z)))
            .filter(|&(x, z)| (x, z) != (5, 5))
            .flat_map(|(x, z)| [cell(x, FEET, z), cell(x, FEET + 1, z)])
            .collect();
        let grid = grid_of(plane(11, 11).into_iter().chain(ring));

        let found = route_to(&grid, cell(1, FEET, 1), cell(5, FEET, 5));

        assert_eq!(found, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = grid_of(plane(40, 6));
        let (start, goal) = (cell(2, FEET, 3), cell(30, FEET, 3));

        let starved = route(&grid, start, goal_at(goal), goal, 5);
        let funded = route(&grid, start, goal_at(goal), goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "five expansions do not cross 28 cells");
        let funded = funded.expect("the full budget finds the way");
        assert_eq!(funded.len(), 28);
        assert_eq!(funded.last(), Some(&goal));
    }

    /// Ground whose x `0..6` is raised two blocks, so its edge drops two blocks.
    fn plateau() -> Vec<BlockPos> {
        let raised = (0..6).flat_map(|x| {
            (0..8).flat_map(move |z| [cell(x, GROUND + 1, z), cell(x, GROUND + 2, z)])
        });
        plane(12, 8).into_iter().chain(raised).collect()
    }

    #[test]
    fn a_two_block_drop_blocks_the_route() {
        let grid = grid_of(plateau());
        let on_the_plateau = cell(3, FEET + 2, 3);
        let below = cell(8, FEET, 3);

        let down = route_to(&grid, on_the_plateau, below);
        let along = route_to(&grid, on_the_plateau, cell(5, FEET + 2, 3));

        assert!(along.is_some(), "setup: the plateau itself is walkable");
        assert_eq!(down, None, "a step down is one block at most");
    }

    #[test]
    fn a_start_on_a_slope_tries_the_cells_above_and_below() {
        let grid = grid_of(plane(10, 6));

        let from_air = route_to(&grid, cell(2, FEET + 1, 3), cell(6, FEET, 3));
        let from_ground = route_to(&grid, cell(2, FEET - 1, 3), cell(6, FEET, 3));

        assert!(from_air.is_some(), "one cell above a standable cell");
        assert!(from_ground.is_some(), "one cell below a standable cell");
    }

    #[test]
    fn a_start_two_cells_off_the_ground_has_no_route() {
        let grid = grid_of(plane(10, 6));

        let found = route_to(&grid, cell(2, FEET + 2, 3), cell(6, FEET, 3));

        assert_eq!(found, None);
    }

    /// An 8x8 stretch of ground whose column heights are `heights` (each `GROUND` or one
    /// more), so any column is a one-block step from its neighbours.
    fn rolling(heights: &[bool]) -> Vec<BlockPos> {
        let mut blocks = Vec::new();
        for (i, &raised) in heights.iter().enumerate() {
            let (x, z) = ((i % 8) as i32, (i / 8) as i32);
            blocks.push(cell(x, GROUND, z));
            if raised {
                blocks.push(cell(x, GROUND + 1, z));
            }
        }
        blocks
    }

    fn feet_of(heights: &[bool], x: i32, z: i32) -> BlockPos {
        let raised = heights[(z * 8 + x) as usize];
        cell(x, FEET + i32::from(raised), z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(any::<bool>(), 64),
            (sx, sz, gx, gz) in (0..8_i32, 0..8_i32, 0..8_i32, 0..8_i32),
        ) {
            let grid = grid_of(rolling(&heights));
            let start = feet_of(&heights, sx, sz);
            let goal = feet_of(&heights, gx, gz);

            let found = route_to(&grid, start, goal);

            let path = found.ok_or_else(|| TestCaseError::fail("one-block steps are always routable"))?;
            prop_assert_eq!(path.last().copied().unwrap_or(start), goal);
            let mut previous = start;
            for step in path {
                prop_assert!(standable(&grid, step), "{step} is not standable");
                let flat = (step.x - previous.x).abs() + (step.z - previous.z).abs();
                prop_assert_eq!(flat, 1, "{} to {} is not one horizontal move", previous, step);
                prop_assert!((step.y - previous.y).abs() <= 1, "{previous} to {step} jumps");
                previous = step;
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(any::<bool>(), 64),
            (sx, sz, gx, gz) in (0..8_i32, 0..8_i32, 0..8_i32, 0..8_i32),
        ) {
            let mut blocks = rolling(&heights);
            let forward = grid_of(blocks.clone());
            blocks.reverse();
            let backward = grid_of(blocks);
            let start = feet_of(&heights, sx, sz);
            let goal = feet_of(&heights, gx, gz);

            let first = route_to(&forward, start, goal);
            let again = route_to(&forward, start, goal);
            let reordered = route_to(&backward, start, goal);

            prop_assert!(first.is_some(), "one-block steps are always routable");
            prop_assert_eq!(&first, &again);
            prop_assert_eq!(&first, &reordered);
        }
    }
}
