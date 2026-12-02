//! Routing a pawn over the voxel ground: which cells it can stand on and the cheapest way
//! between them.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// The most cells one search expands before it gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: ground below and the capsule's height
/// of air, three cells, from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..3).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding a pawn's feet at `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The cells a pawn walks through from `start` to the nearest cell `is_goal` accepts,
/// excluding `start` and ending at the goal; empty when `start` is itself a goal. `None` when no
/// goal can be reached within `budget` expansions.
///
/// Moves go to the four horizontal neighbours, one block up or down; every cell is
/// [`standable`] and a step up also needs a fourth cell of air above the current feet. `toward`
/// is the block the Manhattan heuristic aims at. A `start` that is not standable tries the
/// cells one above and below it. Equal searches give equal routes.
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
    let heuristic = |cell: BlockPos| {
        let to = (cell - toward).abs();
        to.x + to.z
    };

    // Entries are (f, g, node index): the smallest pops first, so ties break by lower g and
    // then by the order the nodes were found in.
    let mut open = BinaryHeap::new();
    let mut nodes: Vec<(BlockPos, Option<usize>)> = vec![(start, None)];
    let mut best_g = HashMap::from([(start, 0)]);
    open.push(Reverse((heuristic(start), 0, 0usize)));
    let mut expanded = 0;

    while let Some(Reverse((_, g, index))) = open.pop() {
        let (cell, _) = nodes[index];
        if best_g.get(&cell).is_some_and(|&best| best < g) {
            continue;
        }
        if is_goal(cell) {
            let mut cells = Vec::new();
            let mut at = index;
            while let (cell, Some(parent)) = nodes[at] {
                cells.push(cell);
                at = parent;
            }
            cells.reverse();
            return Some(cells);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;

        for step in [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z] {
            let level = cell + step;
            let next = if standable(grid, level) {
                level
            } else if standable(grid, level + BlockPos::Y)
                && !grid.is_solid_at(cell + BlockPos::Y * 3)
            {
                level + BlockPos::Y
            } else if standable(grid, level - BlockPos::Y) {
                level - BlockPos::Y
            } else {
                continue;
            };
            let next_g = g + 1;
            if best_g.get(&next).is_some_and(|&best| best <= next_g) {
                continue;
            }
            best_g.insert(next, next_g);
            nodes.push((next, Some(index)));
            open.push(Reverse((next_g + heuristic(next), next_g, nodes.len() - 1)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Places a plain block at each position.
    fn fill(grid: &mut VoxelGrid, cells: impl IntoIterator<Item = BlockPos>) {
        for cell in cells {
            grid.mutator().place(cell, 1, None);
        }
    }

    /// A box of cells `x0..=x1` by `z0..=z1` at height `y`.
    fn slab(x: (i32, i32), y: i32, z: (i32, i32)) -> Vec<BlockPos> {
        (x.0..=x.1)
            .flat_map(|x| (z.0..=z.1).map(move |z| BlockPos::new(x, y, z)))
            .collect()
    }

    /// Ground one block thick at y = 0 over `x` and `z`; feet stand at y = 1.
    fn ground(x: (i32, i32), z: (i32, i32)) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        fill(&mut grid, slab(x, 0, z));
        grid
    }

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn column(grid: &mut VoxelGrid, x: i32, z: i32, from: i32, to: i32) {
        fill(grid, (from..=to).map(|y| at(x, y, z)));
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = ground((-2, 2), (-2, 2));
        column(&mut grid, 1, 0, 4, 4);
        column(&mut grid, -1, 0, 3, 3);
        column(&mut grid, 0, 1, 1, 1);

        let open = standable(&grid, at(0, 1, 0));
        let ceiling_four_up = standable(&grid, at(1, 1, 0));
        let ceiling_three_up = standable(&grid, at(-1, 1, 0));
        let block_in_the_feet = standable(&grid, at(0, 1, 1));
        let floating = standable(&grid, at(0, 5, 0));
        let in_the_ground = standable(&grid, at(0, 0, 0));
        let over_the_edge = standable(&grid, at(3, 1, 0));

        assert!(open);
        assert!(
            ceiling_four_up,
            "three cells of air from the feet up are enough"
        );
        assert!(!ceiling_three_up, "a block in the third cell of air");
        assert!(!block_in_the_feet);
        assert!(!floating, "no ground below");
        assert!(!in_the_ground);
        assert!(!over_the_edge, "no ground below");
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(0.5, 1.0, 0.5)), at(0, 1, 0));
        assert_eq!(feet_cell(Vec3::new(-0.2, 3.99, 7.0)), at(-1, 3, 7));
        assert_eq!(feet_cell(Vec3::new(2.999, 0.0, -0.001)), at(2, 0, -1));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = ground((-2, 8), (-3, 3));

        let route = route(
            &grid,
            at(0, 1, 0),
            |c| c.x == 4 && c.z == 0,
            at(4, 1, 0),
            4096,
        );

        assert_eq!(
            route,
            Some(vec![at(1, 1, 0), at(2, 1, 0), at(3, 1, 0), at(4, 1, 0)])
        );
    }

    #[test]
    fn a_start_that_is_a_goal_needs_no_steps() {
        let grid = ground((-2, 2), (-2, 2));

        let route = route(&grid, at(0, 1, 0), |c| c == at(0, 1, 0), at(0, 1, 0), 4096);

        assert_eq!(route, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = ground((0, 6), (-5, 5));
        fill(&mut grid, slab((3, 4), 1, (-5, 5)));

        let route = route(
            &grid,
            at(0, 1, 0),
            |c| c.x == 6 && c.z == 0,
            at(6, 1, 0),
            4096,
        );

        assert_eq!(
            route,
            Some(vec![
                at(1, 1, 0),
                at(2, 1, 0),
                at(3, 2, 0),
                at(4, 2, 0),
                at(5, 1, 0),
                at(6, 1, 0),
            ])
        );
    }

    /// Open ground with a two-high wall across x = 4 that can be walked round at z = 6 or -6.
    fn walled_ground() -> VoxelGrid {
        let mut grid = ground((-4, 12), (-8, 8));
        for y in 1..=2 {
            fill(&mut grid, slab((4, 4), y, (-5, 5)));
        }
        grid
    }

    #[test]
    fn a_route_round_a_wall_costs_exactly_the_expansions_of_the_search() {
        let grid = walled_ground();
        let goal = |c: BlockPos| c.x == 8 && c.z == 0;

        let enough = route(&grid, at(0, 1, 0), goal, at(8, 1, 0), 137);
        let one_short = route(&grid, at(0, 1, 0), goal, at(8, 1, 0), 136);

        assert_eq!(enough.map(|cells| cells.len()), Some(20));
        assert_eq!(one_short, None);
    }

    #[test]
    fn a_straight_route_expands_only_the_cells_on_it() {
        let grid = ground((-2, 30), (-30, 30));

        let route = route(
            &grid,
            at(0, 1, 0),
            |c| c.x == 20 && c.z == 0,
            at(20, 1, 0),
            25,
        );

        assert_eq!(route.map(|cells| cells.len()), Some(20));
    }

    #[test]
    fn a_blocked_straight_line_is_walked_round_on_the_positive_x_side() {
        let mut grid = ground((-3, 3), (-2, 6));
        fill(&mut grid, slab((0, 0), 1, (2, 2)));
        fill(&mut grid, slab((0, 0), 2, (2, 2)));

        let route = route(
            &grid,
            at(0, 1, 0),
            |c| c.x == 0 && c.z == 4,
            at(0, 1, 4),
            4096,
        )
        .expect("a way round");

        assert_eq!(route.len(), 6);
        assert!(
            route.iter().all(|cell| cell.x >= 0),
            "two equal ways round: the one found first, through +x: {route:?}"
        );
    }

    #[test]
    fn a_diagonal_route_takes_the_steps_in_the_order_they_were_found() {
        let grid = ground((-2, 6), (-2, 6));

        let route = route(
            &grid,
            at(0, 1, 0),
            |c| c.x == 2 && c.z == 2,
            at(2, 1, 2),
            4096,
        );

        assert_eq!(
            route,
            Some(vec![at(1, 1, 0), at(2, 1, 0), at(2, 1, 1), at(2, 1, 2)])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = ground((0, 6), (-5, 5));
        fill(&mut grid, slab((3, 3), 1, (-5, 5)));
        fill(&mut grid, slab((3, 3), 2, (-5, 5)));

        let route = route(
            &grid,
            at(0, 1, 0),
            |c| c.x == 6 && c.z == 0,
            at(6, 1, 0),
            4096,
        );

        assert_eq!(route, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = ground((0, 6), (0, 0));
        fill(&mut open, slab((3, 5), 1, (0, 0)));
        let mut low_ceiling = ground((0, 6), (0, 0));
        fill(&mut low_ceiling, slab((3, 5), 1, (0, 0)));
        fill(&mut low_ceiling, [at(2, 4, 0)]);
        let goal = |c: BlockPos| c.x == 5;

        let free = route(&open, at(0, 1, 0), goal, at(5, 2, 0), 4096);
        let blocked = route(&low_ceiling, at(0, 1, 0), goal, at(5, 2, 0), 4096);

        assert_eq!(
            free,
            Some(vec![
                at(1, 1, 0),
                at(2, 1, 0),
                at(3, 2, 0),
                at(4, 2, 0),
                at(5, 2, 0)
            ])
        );
        assert_eq!(blocked, None, "a fourth cell of air is needed to step up");
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = ground((-6, 6), (-6, 6));
        for y in 1..=2 {
            fill(
                &mut grid,
                [at(2, y, 0), at(4, y, 0), at(3, y, 1), at(3, y, -1)],
            );
        }
        assert!(
            standable(&grid, at(3, 1, 0)),
            "setup: the room is standable"
        );

        let route = route(&grid, at(0, 1, 0), |c| c == at(3, 1, 0), at(3, 1, 0), 4096);

        assert_eq!(route, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = ground((-2, 30), (-30, 30));
        let goal = |c: BlockPos| c.x == 20 && c.z == 0;

        let within = route(&grid, at(0, 1, 0), goal, at(20, 1, 0), ROUTE_NODE_BUDGET);
        let starved = route(&grid, at(0, 1, 0), goal, at(20, 1, 0), 5);

        assert_eq!(within.map(|r| r.len()), Some(20));
        assert_eq!(starved, None);
    }

    #[test]
    fn a_start_off_the_ground_tries_the_cells_above_and_below() {
        let mut grid = ground((-2, 6), (-2, 2));
        fill(&mut grid, slab((0, 6), 1, (-2, 2)));
        // The pawn's feet sit one cell above the ground the way a pawn on a slope can.
        let above = route(&grid, at(0, 3, 0), |c| c.x == 2, at(2, 2, 0), 4096);
        // And one cell inside it.
        let below = route(&grid, at(0, 1, 0), |c| c.x == 2, at(2, 2, 0), 4096);

        let expected = Some(vec![at(1, 2, 0), at(2, 2, 0)]);
        assert_eq!(above, expected);
        assert_eq!(below, expected);
    }

    /// A terrain of columns `heights[x][z]` high, from the floor up.
    fn terrain(heights: &[[i32; 6]; 6]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (x, row) in heights.iter().enumerate() {
            for (z, &height) in row.iter().enumerate() {
                column(&mut grid, x as i32, z as i32, 0, height - 1);
            }
        }
        grid
    }

    fn heights() -> impl Strategy<Value = [[i32; 6]; 6]> {
        proptest::array::uniform6(proptest::array::uniform6(1..=3i32))
    }

    /// Columns one or two blocks high: every neighbouring pair is a one-block step at most,
    /// so every cell can reach every other.
    fn gentle_heights() -> impl Strategy<Value = [[i32; 6]; 6]> {
        proptest::array::uniform6(proptest::array::uniform6(1..=2i32))
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in gentle_heights(),
            (sx, sz, gx, gz) in (0..6usize, 0..6usize, 0..6usize, 0..6usize),
        ) {
            let grid = terrain(&heights);
            let start = at(sx as i32, heights[sx][sz], sz as i32);
            let goal = move |c: BlockPos| c.x == gx as i32 && c.z == gz as i32;

            let found = route(&grid, start, goal, at(gx as i32, heights[gx][gz], gz as i32), 4096);

            let cells = found.expect("gentle ground is walkable from anywhere to anywhere");
            prop_assert_eq!(cells.len(), sx.abs_diff(gx) + sz.abs_diff(gz), "a shortest route");
            let mut previous = start;
            for cell in &cells {
                prop_assert!(standable(&grid, *cell), "{cell} is not standable");
                let step = *cell - previous;
                prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "one horizontal move: {}", step);
                prop_assert!(step.y.abs() <= 1, "at most one block up or down: {}", step);
                previous = *cell;
            }
            prop_assert!(goal(previous), "the route ends at a goal");
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in heights(),
            (sx, sz, gx, gz) in (0..6usize, 0..6usize, 0..6usize, 0..6usize),
        ) {
            let grid = terrain(&heights);
            let start = at(sx as i32, heights[sx][sz], sz as i32);
            let goal = move |c: BlockPos| c.x == gx as i32 && c.z == gz as i32;
            let toward = at(gx as i32, heights[gx][gz], gz as i32);

            let first = route(&grid, start, goal, toward, 4096);
            let second = route(&grid, start, goal, toward, 4096);

            prop_assert_eq!(first, second);
        }
    }
}
