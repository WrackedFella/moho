//! Routing over the voxel ground: which cells a pawn can stand on and the cheapest walk
//! between them.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Search expansions after which [`route`] gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: ground in the cell below, and the
/// capsule's height of air (three cells) from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..CAPSULE_CELLS).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding `feet`, each axis floored.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    BlockPos::new(
        feet.x.floor() as i32,
        feet.y.floor() as i32,
        feet.z.floor() as i32,
    )
}

/// Cells of air a standing pawn needs, feet up: the capsule is 2.3 m tall.
const CAPSULE_CELLS: i32 = 3;

const HORIZONTAL: [BlockPos; 4] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// Where one step from `cell` toward horizontal offset `side` lands, if it can be walked.
fn step_to(grid: &VoxelGrid, cell: BlockPos, side: BlockPos) -> Option<BlockPos> {
    let level = cell + side;
    if standable(grid, level) {
        return Some(level);
    }
    let up = level + BlockPos::Y;
    // Climbing needs the fourth cell of air above the current feet.
    if standable(grid, up) && !grid.is_solid_at(cell + BlockPos::Y * CAPSULE_CELLS) {
        return Some(up);
    }
    let down = level - BlockPos::Y;
    standable(grid, down).then_some(down)
}

fn manhattan(a: BlockPos, b: BlockPos) -> i32 {
    let d = (a - b).abs();
    d.x + d.y + d.z
}

/// The cheapest walk over standable cells from `start` to the first cell `is_goal`
/// accepts, `toward` being the point the search heads for.
///
/// The route lists the cells to walk through, `start` first and the goal last. A start that
/// is not standable is replaced by the standable cell one above or one below it; with
/// neither the answer is `None`. Moves are the four horizontal neighbours, up or down one
/// block (up needs a fourth cell of air above the current feet). The search gives up with
/// `None` after `budget` expansions.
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

    // Ordered by (f, g, insertion order): the same grid always gives the same route.
    let mut open = BinaryHeap::new();
    let mut best_cost: HashMap<BlockPos, i32> = HashMap::from([(start, 0)]);
    let mut came_from: HashMap<BlockPos, BlockPos> = HashMap::new();
    let mut closed: HashSet<BlockPos> = HashSet::new();
    // Cell of each queued entry, by insertion order: `IVec3` has no total order for the heap.
    let mut queued = vec![start];
    open.push(Reverse((manhattan(start, toward), 0, 0usize)));

    let mut expansions = 0;
    while let Some(Reverse((_, cost, entry))) = open.pop() {
        let cell = queued[entry];
        if !closed.insert(cell) {
            continue;
        }
        if is_goal(cell) {
            let mut cells = vec![cell];
            while let Some(&before) = came_from.get(cells.last()?) {
                cells.push(before);
            }
            cells.reverse();
            return Some(cells);
        }
        if expansions == budget {
            return None;
        }
        expansions += 1;
        for side in HORIZONTAL {
            let Some(next) = step_to(grid, cell, side) else {
                continue;
            };
            let next_cost = cost + 1;
            if closed.contains(&next) || best_cost.get(&next).is_some_and(|&c| c <= next_cost) {
                continue;
            }
            best_cost.insert(next, next_cost);
            came_from.insert(next, cell);
            queued.push(next);
            open.push(Reverse((
                next_cost + manhattan(next, toward),
                next_cost,
                queued.len() - 1,
            )));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn place(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(BlockPos::new(x, y, z), 1, None);
    }

    /// Ground one block wide along +X: blocks at y = 0, z = 0, x in `0..length`.
    fn strip(length: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..length {
            place(&mut grid, x, 0, 0);
        }
        grid
    }

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn reaches(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |cell| cell == goal
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = strip(6);
        place(&mut grid, 1, 3, 0);
        place(&mut grid, 2, 4, 0);
        place(&mut grid, 3, 1, 0);
        let table = [
            ("bare ground", at(0, 1, 0), true),
            ("a block in the third air cell", at(1, 1, 0), false),
            (
                "a block in the fourth cell is above the capsule",
                at(2, 1, 0),
                true,
            ),
            ("the feet cell is solid", at(3, 1, 0), false),
            ("on top of a block", at(3, 2, 0), true),
            ("nothing below", at(0, 2, 0), false),
            ("inside the ground", at(0, 0, 0), false),
            ("beside the ground", at(0, 1, 1), false),
        ];

        for (case, cell, expected) in table {
            assert_eq!(standable(&grid, cell), expected, "{case}: {cell}");
        }
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        let table = [
            (Vec3::new(1.7, 2.0, 0.2), at(1, 2, 0)),
            (Vec3::new(-0.5, 3.999, -1.0), at(-1, 3, -1)),
            (Vec3::new(-0.0001, 0.0, 4.9999), at(-1, 0, 4)),
        ];

        for (feet, expected) in table {
            assert_eq!(feet_cell(feet), expected, "{feet}");
        }
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = strip(8);

        let route = route(&grid, at(0, 1, 0), reaches(at(4, 1, 0)), at(4, 1, 0), 4096);

        let expected: Vec<_> = (0..=4).map(|x| at(x, 1, 0)).collect();
        assert_eq!(route, Some(expected));
    }

    #[test]
    fn a_route_to_the_start_is_the_start_alone() {
        let grid = strip(3);

        let route = route(&grid, at(1, 1, 0), reaches(at(1, 1, 0)), at(1, 1, 0), 4096);

        assert_eq!(route, Some(vec![at(1, 1, 0)]));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = strip(9);
        for x in 3..=5 {
            place(&mut grid, x, 1, 0);
        }

        let route = route(&grid, at(0, 1, 0), reaches(at(8, 1, 0)), at(8, 1, 0), 4096);

        let expected = vec![
            at(0, 1, 0),
            at(1, 1, 0),
            at(2, 1, 0),
            at(3, 2, 0),
            at(4, 2, 0),
            at(5, 2, 0),
            at(6, 1, 0),
            at(7, 1, 0),
            at(8, 1, 0),
        ];
        assert_eq!(route, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = strip(8);
        place(&mut grid, 3, 1, 0);
        place(&mut grid, 3, 2, 0);

        let route = route(&grid, at(0, 1, 0), reaches(at(6, 1, 0)), at(6, 1, 0), 4096);

        assert_eq!(route, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = strip(6);
        for x in 3..=4 {
            place(&mut open, x, 1, 0);
        }
        let mut low_ceiling = strip(6);
        for x in 3..=4 {
            place(&mut low_ceiling, x, 1, 0);
        }
        place(&mut low_ceiling, 2, 4, 0);

        let without = route(&open, at(0, 1, 0), reaches(at(4, 2, 0)), at(4, 2, 0), 4096);
        let with = route(
            &low_ceiling,
            at(0, 1, 0),
            reaches(at(4, 2, 0)),
            at(4, 2, 0),
            4096,
        );

        assert!(without.is_some(), "the rise is climbable with headroom");
        assert!(
            standable(&low_ceiling, at(2, 1, 0)),
            "the ceiling is above the capsule"
        );
        assert_eq!(with, None, "a block in the fourth cell stops the climb");
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = strip(9);
        for x in [4, 6] {
            place(&mut grid, x, 1, 0);
            place(&mut grid, x, 2, 0);
        }

        let route = route(&grid, at(0, 1, 0), reaches(at(5, 1, 0)), at(5, 1, 0), 4096);

        assert!(
            standable(&grid, at(5, 1, 0)),
            "the goal itself is standable"
        );
        assert_eq!(route, None);
    }

    #[test]
    fn a_goal_nothing_accepts_has_no_route() {
        let grid = strip(5);

        let route = route(&grid, at(0, 1, 0), |_| false, at(4, 1, 0), 4096);

        assert_eq!(route, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = strip(40);
        let goal = at(30, 1, 0);

        let starved = route(&grid, at(0, 1, 0), reaches(goal), goal, 5);
        let fed = route(&grid, at(0, 1, 0), reaches(goal), goal, ROUTE_NODE_BUDGET);

        assert_eq!(ROUTE_NODE_BUDGET, 4096);
        assert_eq!(starved, None, "30 steps need more than 5 expansions");
        assert_eq!(fed.map(|r| r.len()), Some(31));
    }

    #[test]
    fn a_start_off_the_ground_is_replaced_by_the_standable_cell_beside_it_in_y() {
        let grid = strip(5);
        let goal = at(3, 1, 0);

        let above = route(&grid, at(0, 2, 0), reaches(goal), goal, 4096);
        let inside = route(&grid, at(0, 0, 0), reaches(goal), goal, 4096);
        let hopeless = route(&grid, at(0, 5, 0), reaches(goal), goal, 4096);

        let expected: Vec<_> = (0..=3).map(|x| at(x, 1, 0)).collect();
        assert_eq!(above, Some(expected.clone()), "one above the ground");
        assert_eq!(inside, Some(expected), "one inside the ground");
        assert_eq!(hopeless, None, "no standable cell within one of the start");
    }

    /// Columns of `heights` blocks over a 6 by 6 patch, each from y = 0 up.
    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (index, &height) in heights.iter().enumerate() {
            let (x, z) = (index as i32 % 6, index as i32 / 6);
            for y in 0..height {
                place(&mut grid, x, y, z);
            }
        }
        grid
    }

    fn top_of(heights: &[i32], column: i32) -> BlockPos {
        at(column % 6, heights[column as usize], column / 6)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(1i32..=3, 36),
            from in 0i32..36,
            to in 0i32..36,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (top_of(&heights, from), top_of(&heights, to));

            let found = route(&grid, start, reaches(goal), goal, ROUTE_NODE_BUDGET);

            if from == to {
                prop_assert_eq!(&found, &Some(vec![start]), "already there");
            }
            if let Some(cells) = found {
                prop_assert_eq!(cells.first(), Some(&start));
                prop_assert_eq!(cells.last(), Some(&goal));
                for cell in &cells {
                    prop_assert!(standable(&grid, *cell), "{cell} is not standable");
                }
                for pair in cells.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert!(
                        step.x.abs() + step.z.abs() == 1 && step.y.abs() <= 1,
                        "{} to {} is not one block step",
                        pair[0],
                        pair[1]
                    );
                }
            }
        }

        #[test]
        fn terrain_with_one_block_steps_is_routable_everywhere(
            heights in proptest::collection::vec(1i32..=2, 36),
            from in 0i32..36,
            to in 0i32..36,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (top_of(&heights, from), top_of(&heights, to));

            let found = route(&grid, start, reaches(goal), goal, ROUTE_NODE_BUDGET);

            prop_assert!(found.is_some(), "no route from {start} to {goal}");
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(1i32..=2, 36),
            from in 0i32..36,
            to in 0i32..36,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (top_of(&heights, from), top_of(&heights, to));

            let first = route(&grid, start, reaches(goal), goal, ROUTE_NODE_BUDGET);
            let second = route(&grid, start, reaches(goal), goal, ROUTE_NODE_BUDGET);

            prop_assert_eq!(first, second);
        }
    }
}
