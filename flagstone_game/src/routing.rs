//! Where a pawn can stand and the way between two such places, read from the voxel grid.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Node expansions a [`route`] search may spend before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Cells of air a standing pawn needs from its feet up: the capsule is 2.3 m tall.
const CLEARANCE: i32 = 3;

/// The four horizontal neighbours, in the order a search tries them.
const HORIZONTAL: [BlockPos; 4] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// Whether a pawn can stand with its feet in `cell`: ground below and three cells of air from
/// the feet up, the height of the character capsule.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y) && air_above(grid, cell, CLEARANCE)
}

/// Whether the `count` cells from `cell` upward hold no block.
fn air_above(grid: &VoxelGrid, cell: BlockPos, count: i32) -> bool {
    (0..count).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding a pawn's feet at `feet`: each axis floored.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The standable cells one step from `cell`: level, up one block (needing a fourth air cell
/// over the current feet) or down one block.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    let can_climb = std::cell::OnceCell::new();
    HORIZONTAL.into_iter().filter_map(move |step| {
        let level = cell + step;
        if standable(grid, level) {
            return Some(level);
        }
        let up = level + BlockPos::Y;
        if standable(grid, up) && *can_climb.get_or_init(|| air_above(grid, cell, CLEARANCE + 1)) {
            return Some(up);
        }
        let down = level - BlockPos::Y;
        // The body passes through the neighbouring column at its current height.
        (standable(grid, down) && air_above(grid, level, CLEARANCE)).then_some(down)
    })
}

/// The Manhattan distance, in `i64` so cells at the ends of the coordinate range cannot overflow it.
fn manhattan(a: BlockPos, b: BlockPos) -> i64 {
    let d = (a.as_i64vec3() - b.as_i64vec3()).abs();
    d.x + d.y + d.z
}

/// A shortest walkable route over standable cells from `start` to the first cell `is_goal`
/// accepts, `start` and the goal cell included; `None` when no goal is reachable within
/// `budget` node expansions. `toward` steers the search.
///
/// A `start` that is not standable is replaced by the standable cell one above it, else the
/// one below it (a pawn on a slope).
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
    // Nodes in insertion order: the cell and the node it was reached from.
    let expected = budget.min(ROUTE_NODE_BUDGET);
    let mut nodes: Vec<(BlockPos, Option<usize>)> = Vec::with_capacity(expected);
    nodes.push((start, None));
    let mut best: HashMap<BlockPos, i32> = HashMap::with_capacity(expected);
    best.insert(start, 0);
    // Ordered by f, then g, then insertion order.
    let mut open = BinaryHeap::from([Reverse((manhattan(start, toward), 0, 0_usize))]);
    let mut expansions = 0;
    while let Some(Reverse((_, g, index))) = open.pop() {
        let cell = nodes[index].0;
        if best.get(&cell).is_some_and(|&known| known < g) {
            continue;
        }
        if is_goal(cell) {
            return Some(path_to(&nodes, index));
        }
        if expansions >= budget {
            return None;
        }
        expansions += 1;
        for next in neighbours(grid, cell) {
            let cost = g + 1;
            if best.get(&next).is_some_and(|&known| known <= cost) {
                continue;
            }
            best.insert(next, cost);
            nodes.push((next, Some(index)));
            open.push(Reverse((
                i64::from(cost) + manhattan(next, toward),
                cost,
                nodes.len() - 1,
            )));
        }
    }
    None
}

fn path_to(nodes: &[(BlockPos, Option<usize>)], goal: usize) -> Vec<BlockPos> {
    let mut path = Vec::new();
    let mut at = Some(goal);
    while let Some(index) = at {
        path.push(nodes[index].0);
        at = nodes[index].1;
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const FLOOR_MATERIAL: u32 = 1;

    /// A grid whose only blocks are a floor at `y = 0` over `x` in `0..width` and `z` in
    /// `0..depth`, so feet stand at `y = 1` and nothing outside the floor is standable.
    fn floor(width: i32, depth: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().fill_region(
            BlockPos::new(0, 0, 0),
            BlockPos::new(width - 1, 0, depth - 1),
            FLOOR_MATERIAL,
        );
        grid
    }

    fn fill(grid: &mut VoxelGrid, min: [i32; 3], max: [i32; 3]) {
        grid.mutator()
            .fill_region(BlockPos::from(min), BlockPos::from(max), FLOOR_MATERIAL);
    }

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = floor(6, 6);
        grid.mutator().place(cell(4, 4, 4), FLOOR_MATERIAL, None);
        grid.mutator().place(cell(2, 3, 2), FLOOR_MATERIAL, None);

        assert!(standable(&grid, cell(1, 1, 1)), "open ground");
        assert!(!standable(&grid, cell(1, 0, 1)), "inside the floor");
        assert!(!standable(&grid, cell(1, 2, 1)), "nothing under the feet");
        assert!(
            standable(&grid, cell(4, 1, 4)),
            "a block four above the ground leaves the three cells of air"
        );
        assert!(
            !standable(&grid, cell(2, 1, 2)),
            "a block three above the ground cuts the capsule's height"
        );
        assert!(!standable(&grid, cell(9, 1, 9)), "off the floor");
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(2.5, 1.0, 3.9)), cell(2, 1, 3));
        assert_eq!(feet_cell(Vec3::new(-0.5, 4.2, -3.1)), cell(-1, 4, -4));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = floor(8, 3);

        let found = route_to(&grid, cell(0, 1, 1), cell(5, 1, 1)).expect("open ground");

        let expected: Vec<BlockPos> = (0..=5).map(|x| cell(x, 1, 1)).collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = floor(10, 3);
        fill(&mut grid, [3, 1, 0], [4, 1, 2]);

        let found = route_to(&grid, cell(0, 1, 1), cell(7, 1, 1)).expect("a rise of one");

        assert_eq!(found.first(), Some(&cell(0, 1, 1)));
        assert_eq!(found.last(), Some(&cell(7, 1, 1)));
        assert!(
            found.contains(&cell(3, 2, 1)),
            "up onto the rise: {found:?}"
        );
        assert!(found.contains(&cell(4, 2, 1)), "along its top: {found:?}");
        assert!(found.iter().all(|&c| standable(&grid, c)), "{found:?}");
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = floor(8, 3);
        fill(&mut grid, [3, 1, 0], [3, 2, 2]);

        let found = route_to(&grid, cell(0, 1, 1), cell(6, 1, 1));

        assert_eq!(found, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = floor(8, 3);
        fill(&mut open, [3, 1, 0], [3, 1, 2]);
        let mut low_ceiling = floor(8, 3);
        fill(&mut low_ceiling, [3, 1, 0], [3, 1, 2]);
        fill(&mut low_ceiling, [2, 4, 0], [2, 4, 2]);
        let start = cell(0, 1, 1);
        let goal = cell(5, 1, 1);

        let with_headroom = route_to(&open, start, goal);
        let without = route_to(&low_ceiling, start, goal);

        assert!(
            standable(&low_ceiling, cell(2, 1, 1)),
            "the cell under the ceiling can be stood in"
        );
        assert!(with_headroom.is_some(), "the rise can be climbed");
        assert_eq!(without, None, "a fourth air cell is needed to step up");
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = floor(8, 8);
        fill(&mut grid, [4, 1, 3], [4, 3, 5]);
        fill(&mut grid, [6, 1, 3], [6, 3, 5]);
        fill(&mut grid, [5, 1, 3], [5, 3, 3]);
        fill(&mut grid, [5, 1, 5], [5, 3, 5]);

        let found = route_to(&grid, cell(0, 1, 0), cell(5, 1, 4));

        assert!(
            standable(&grid, cell(5, 1, 4)),
            "the pit floor is standable"
        );
        assert_eq!(found, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = floor(14, 3);
        let start = cell(0, 1, 1);
        let goal = cell(12, 1, 1);

        let starved = route(&grid, start, |c| c == goal, goal, 3);
        let funded = route(&grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET);

        assert_eq!(ROUTE_NODE_BUDGET, 4096);
        assert_eq!(starved, None);
        assert!(funded.is_some());
    }

    #[test]
    fn a_start_inside_the_ground_steps_up_to_the_surface() {
        let grid = floor(6, 3);

        let found = route_to(&grid, cell(0, 0, 1), cell(3, 1, 1)).expect("a pawn on a slope");

        assert_eq!(found.first(), Some(&cell(0, 1, 1)));
        assert_eq!(found.last(), Some(&cell(3, 1, 1)));
    }

    #[test]
    fn a_start_hanging_over_the_ground_steps_down_to_it() {
        let grid = floor(6, 3);

        let found = route_to(&grid, cell(0, 2, 1), cell(3, 1, 1)).expect("a pawn on a slope");

        assert_eq!(found.first(), Some(&cell(0, 1, 1)));
    }

    #[test]
    fn a_start_far_from_any_ground_has_no_route() {
        let grid = floor(6, 3);

        let found = route_to(&grid, cell(0, 5, 1), cell(3, 1, 1));

        assert_eq!(found, None);
    }

    #[test]
    fn a_goal_at_the_edge_of_the_coordinate_range_ends_in_none_without_overflow() {
        let grid = floor(8, 3);
        let far = cell(i32::MAX, 1, i32::MIN);

        let found = route(&grid, cell(0, 1, 1), |c| c == far, far, ROUTE_NODE_BUDGET);

        assert_eq!(found, None);
    }

    #[test]
    fn the_budget_counts_expansions_and_reaching_the_goal_costs_none() {
        let grid = floor(8, 1);
        let start = cell(0, 1, 0);
        let goal = cell(5, 1, 0);

        let exact = route(&grid, start, |c| c == goal, goal, 5);
        let one_short = route(&grid, start, |c| c == goal, goal, 4);

        assert_eq!(exact.map(|r| r.len()), Some(6));
        assert_eq!(one_short, None);
    }

    #[test]
    fn a_straight_run_in_a_wide_field_expands_only_the_cells_on_the_line() {
        let grid = floor(40, 40);
        let start = cell(5, 1, 20);
        let goal = cell(17, 1, 20);

        let found = route(&grid, start, |c| c == goal, goal, 12);
        let one_short = route(&grid, start, |c| c == goal, goal, 11);

        assert_eq!(found.map(|r| r.len()), Some(13));
        assert_eq!(one_short, None);
    }

    #[test]
    fn a_goal_off_the_axes_is_found_within_the_cells_between_start_and_goal() {
        let grid = floor(40, 40);
        let start = cell(5, 1, 5);
        let goal = cell(8, 1, 30);

        let found = route(&grid, start, |c| c == goal, goal, 130);

        assert_eq!(found.map(|r| r.len()), Some(3 + 25 + 1));
    }

    #[test]
    fn the_route_around_a_wall_is_the_shortest_one() {
        let mut grid = floor(12, 12);
        fill(&mut grid, [5, 1, 0], [5, 3, 7]);

        let found = route_to(&grid, cell(0, 1, 0), cell(10, 1, 0)).expect("round the wall");

        assert_eq!(found.len(), 1 + 10 + 2 * 8);
        assert!(found.contains(&cell(5, 1, 8)), "through the gap: {found:?}");
    }

    /// The fewest node expansions in which a search from `start` reaches `goal`.
    fn cheapest_budget(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> usize {
        (0..=ROUTE_NODE_BUDGET)
            .find(|&budget| route(grid, start, |c| c == goal, goal, budget).is_some())
            .expect("the goal is reachable")
    }

    fn stairs() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..40 {
            fill(&mut grid, [x, 0, 0], [x, x / 4, 39]);
        }
        grid
    }

    #[test]
    fn the_search_around_a_wall_needs_exactly_the_expansions_an_a_star_makes() {
        let mut wall = floor(12, 12);
        fill(&mut wall, [5, 1, 0], [5, 3, 7]);

        assert_eq!(cheapest_budget(&wall, cell(0, 1, 0), cell(10, 1, 0)), 90);
    }

    #[test]
    fn the_search_up_a_staircase_counts_height_in_its_heuristic() {
        assert_eq!(
            cheapest_budget(&stairs(), cell(4, 2, 10), cell(20, 6, 25)),
            43
        );
    }

    const SIDE: i32 = 5;

    /// A grid of columns `SIDE` wide, each solid up to its height from `heights`, and the
    /// feet cell standing on column `(x, z)`.
    fn heightfield(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..SIDE {
            for z in 0..SIDE {
                let height = heights[(x * SIDE + z) as usize];
                fill(&mut grid, [x, 0, z], [x, height - 1, z]);
            }
        }
        grid
    }

    fn feet_on(heights: &[i32], x: i32, z: i32) -> BlockPos {
        cell(x, heights[(x * SIDE + z) as usize], z)
    }

    fn terrain() -> impl Strategy<Value = Vec<i32>> {
        proptest::collection::vec(1..=3_i32, (SIDE * SIDE) as usize)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in terrain(),
            (sx, sz, gx, gz) in (0..SIDE, 0..SIDE, 0..SIDE, 0..SIDE),
        ) {
            let grid = heightfield(&heights);
            let start = feet_on(&heights, sx, sz);
            let goal = feet_on(&heights, gx, gz);

            let found = route_to(&grid, start, goal);

            if let Some(cells) = found {
                prop_assert_eq!(cells.first(), Some(&start));
                prop_assert_eq!(cells.last(), Some(&goal));
                for &c in &cells {
                    prop_assert!(standable(&grid, c), "{c} is not standable");
                }
                for pair in cells.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert_eq!(
                        step.x.abs() + step.z.abs(),
                        1,
                        "one horizontal step: {:?}",
                        step
                    );
                    prop_assert!(
                        step.y.abs() <= 1,
                        "at most one block up or down: {:?}",
                        step
                    );
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in terrain(),
            (sx, sz, gx, gz) in (0..SIDE, 0..SIDE, 0..SIDE, 0..SIDE),
        ) {
            let grid = heightfield(&heights);
            let start = feet_on(&heights, sx, sz);
            let goal = feet_on(&heights, gx, gz);

            let first = route_to(&grid, start, goal);
            let second = route_to(&grid, start, goal);

            prop_assert_eq!(first, second);
        }
    }
}
