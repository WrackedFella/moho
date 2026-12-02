//! Where a pawn can stand and how it walks between standing places over the voxel grid.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Node expansions a search may spend before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and three cells of air
/// from the feet up, the height of the character capsule.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y) && air_above(grid, cell, 3)
}

/// Whether the `height` cells from `cell` up are all air.
fn air_above(grid: &VoxelGrid, cell: BlockPos, height: i32) -> bool {
    (0..height).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

const HORIZONTAL: [BlockPos; 4] = [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

/// The standable cell a pawn at `cell` can step to over the neighbour column `side`: level, one
/// block up (with a fourth cell of air over the current feet) or one block down (with the
/// capsule's height clear at the current level).
fn step_over(grid: &VoxelGrid, cell: BlockPos, side: BlockPos) -> Option<BlockPos> {
    let level = cell + side;
    if standable(grid, level) {
        return Some(level);
    }
    let up = level + BlockPos::Y;
    if standable(grid, up) && !grid.is_solid_at(cell + BlockPos::Y * 3) {
        return Some(up);
    }
    let down = level - BlockPos::Y;
    if standable(grid, down) && !grid.is_solid_at(level + BlockPos::Y * 2) {
        return Some(down);
    }
    None
}

fn manhattan(a: BlockPos, b: BlockPos) -> u32 {
    (a - b).abs().element_sum().unsigned_abs()
}

/// A walk over standable cells from `start` to the first goal cell the search reaches, both ends
/// included, or `None` when none is found within `budget` node expansions.
///
/// Steps are one of the four horizontal neighbours, level, one block up or one block down.
/// `toward` is the cell the search heads for: the heuristic measures the distance to it, so the
/// walk is a shortest one only to goal cells at `toward`; with other goal cells it is the first
/// one A* reaches, which need not be the nearest. `toward` does not have to satisfy `is_goal`. A `start` that is not standable tries the cells one above and one below it.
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
    // Ordered by (f, g, insertion order): the same grid always expands in the same order.
    let mut open = BinaryHeap::new();
    // The cheapest cost found to each cell, and the cell it was reached from.
    let mut reached: HashMap<BlockPos, (u32, Option<BlockPos>)> =
        HashMap::from([(start, (0, None))]);
    let mut inserted = 0u64;
    open.push(Reverse((
        manhattan(start, toward),
        0u32,
        inserted,
        start.to_array(),
    )));
    let mut expanded = 0;
    while let Some(Reverse((_, cost, _, cell))) = open.pop() {
        let cell = BlockPos::from_array(cell);
        if reached.get(&cell).is_some_and(|&(best, _)| cost > best) {
            continue;
        }
        if is_goal(cell) {
            let mut walk = vec![cell];
            let mut at = cell;
            while let Some(&(_, Some(previous))) = reached.get(&at) {
                walk.push(previous);
                at = previous;
            }
            walk.reverse();
            return Some(walk);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for side in HORIZONTAL {
            let Some(next) = step_over(grid, cell, side) else {
                continue;
            };
            let next_cost = cost + 1;
            if reached
                .get(&next)
                .is_some_and(|&(best, _)| best <= next_cost)
            {
                continue;
            }
            reached.insert(next, (next_cost, Some(cell)));
            inserted += 1;
            open.push(Reverse((
                next_cost + manhattan(next, toward),
                next_cost,
                inserted,
                next.to_array(),
            )));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SIZE: i32 = 16;

    /// A floor of blocks at `y = 0` over `x, z` in `0..SIZE`; the cells above it, at `y = 1`, are
    /// where a pawn stands.
    fn flat_ground() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().fill_region(
            BlockPos::new(0, 0, 0),
            BlockPos::new(SIZE - 1, 0, SIZE - 1),
            1,
        );
        grid
    }

    fn fill(grid: &mut VoxelGrid, min: [i32; 3], max: [i32; 3]) {
        grid.mutator()
            .fill_region(BlockPos::from_array(min), BlockPos::from_array(max), 1);
    }

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = flat_ground();
        let open = cell(5, 1, 5);

        assert!(standable(&grid, open), "ground below, air above");
        assert!(!standable(&grid, cell(5, 0, 5)), "inside the ground");
        assert!(!standable(&grid, cell(5, 2, 5)), "no ground below the feet");
        assert!(
            !standable(&grid, cell(5, 1, -3)),
            "off the edge of the ground"
        );

        grid.mutator().place(cell(5, 4, 5), 1, None);
        assert!(
            standable(&grid, open),
            "a ceiling above three cells of air is fine"
        );

        grid.mutator().place(cell(5, 3, 5), 1, None);
        assert!(
            !standable(&grid, open),
            "a ceiling two cells above the head is too low"
        );
    }

    #[test]
    fn standable_is_blocked_by_a_block_at_any_height_of_the_capsule() {
        for y in 1..=3 {
            let mut grid = flat_ground();
            grid.mutator().place(cell(5, y, 5), 1, None);

            assert!(
                !standable(&grid, cell(5, 1, 5)),
                "a block at y = {y} is inside the capsule"
            );
        }
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(2.9, 1.0, 7.1)), cell(2, 1, 7));
        assert_eq!(feet_cell(Vec3::new(-0.1, 4.99, -3.5)), cell(-1, 4, -4));
        assert_eq!(feet_cell(Vec3::new(3.0, 2.0, 3.0)), cell(3, 2, 3));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = flat_ground();

        let walked = route_to(&grid, cell(2, 1, 2), cell(7, 1, 2));

        let expected: Vec<BlockPos> = (2..=7).map(|x| cell(x, 1, 2)).collect();
        assert_eq!(walked, Some(expected));
    }

    #[test]
    fn a_route_from_the_goal_is_just_that_cell() {
        let grid = flat_ground();

        let walked = route_to(&grid, cell(4, 1, 4), cell(4, 1, 4));

        assert_eq!(walked, Some(vec![cell(4, 1, 4)]));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = flat_ground();
        fill(&mut grid, [4, 1, 0], [6, 1, SIZE - 1]);

        let walked = route_to(&grid, cell(2, 1, 2), cell(8, 1, 2));

        let expected = vec![
            cell(2, 1, 2),
            cell(3, 1, 2),
            cell(4, 2, 2),
            cell(5, 2, 2),
            cell(6, 2, 2),
            cell(7, 1, 2),
            cell(8, 1, 2),
        ];
        assert_eq!(walked, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = flat_ground();
        fill(&mut grid, [5, 1, 0], [5, 2, SIZE - 1]);

        let walked = route_to(&grid, cell(2, 1, 2), cell(8, 1, 2));

        assert_eq!(walked, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut grid = flat_ground();
        fill(&mut grid, [4, 1, 0], [5, 1, SIZE - 1]);
        assert!(
            route_to(&grid, cell(2, 1, 2), cell(7, 1, 2)).is_some(),
            "the rise can be climbed with room above"
        );

        fill(&mut grid, [3, 4, 0], [3, 4, SIZE - 1]);

        assert!(
            standable(&grid, cell(3, 1, 2)),
            "the foot of the rise is still open"
        );
        assert!(standable(&grid, cell(4, 2, 2)), "so is its top");
        assert_eq!(
            route_to(&grid, cell(2, 1, 2), cell(7, 1, 2)),
            None,
            "the step up needs a fourth cell of air over the current feet"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = flat_ground();
        let goal = cell(8, 1, 8);
        fill(&mut grid, [7, 1, 7], [9, 2, 9]);
        grid.mutator().remove(goal);
        grid.mutator().remove(cell(8, 2, 8));
        assert!(
            standable(&grid, goal),
            "the goal itself is a place to stand"
        );

        let walked = route_to(&grid, cell(2, 1, 2), goal);

        assert_eq!(walked, None);
    }

    #[test]
    fn a_step_down_needs_the_capsules_height_clear_at_the_current_level() {
        let mut grid = flat_ground();
        fill(&mut grid, [0, 1, 0], [3, 1, SIZE - 1]);
        let (start, goal) = (cell(0, 2, 2), cell(6, 1, 2));
        let down = route_to(&grid, start, goal).expect("the way down is open");
        assert!(
            down.contains(&cell(4, 1, 2)),
            "down off the plateau: {down:?}"
        );

        fill(&mut grid, [4, 4, 0], [4, 4, SIZE - 1]);

        assert!(standable(&grid, cell(3, 2, 2)), "the plateau edge is open");
        assert!(standable(&grid, cell(4, 1, 2)), "so is the way below");
        assert_eq!(
            route_to(&grid, start, goal),
            None,
            "the step down would put the head into the block over the lower column"
        );
    }

    #[test]
    fn a_straight_search_spends_one_expansion_per_cell_walked() {
        let grid = flat_ground();
        let (start, goal) = (cell(0, 1, 8), cell(15, 1, 8));

        let walked = route(&grid, start, |c| c == goal, goal, 15 + 2);

        let expected: Vec<BlockPos> = (0..=15).map(|x| cell(x, 1, 8)).collect();
        assert_eq!(walked, Some(expected));
    }

    /// The fewest steps from `start` to `goal` by breadth-first search over the same step rule.
    fn fewest_cells(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<usize> {
        let mut seen = std::collections::HashMap::from([(start, 1usize)]);
        let mut queue = std::collections::VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            if at == goal {
                return seen.get(&at).copied();
            }
            for side in HORIZONTAL {
                if let Some(next) = step_over(grid, at, side)
                    && !seen.contains_key(&next)
                {
                    seen.insert(next, seen[&at] + 1);
                    queue.push_back(next);
                }
            }
        }
        None
    }

    #[test]
    fn a_route_around_a_pocket_facing_the_start_is_the_shortest() {
        let mut grid = flat_ground();
        fill(&mut grid, [8, 1, 4], [8, 2, 12]);
        fill(&mut grid, [4, 1, 4], [8, 2, 4]);
        fill(&mut grid, [4, 1, 12], [8, 2, 12]);
        let (start, goal) = (cell(2, 1, 8), cell(12, 1, 8));
        let shortest = fewest_cells(&grid, start, goal).expect("a way round exists");
        assert!(shortest > 11, "the pocket is in the way: {shortest}");

        let walked = route_to(&grid, start, goal).expect("a way round exists");

        assert_eq!(walked.len(), shortest);
    }

    #[test]
    fn equal_length_routes_go_by_the_order_the_steps_were_found() {
        let grid = flat_ground();

        let walked = route_to(&grid, cell(5, 1, 5), cell(7, 1, 7)).expect("open ground");

        assert_eq!(walked.len(), 5);
        assert_eq!(walked[1], cell(6, 1, 5), "east is tried before north");
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = flat_ground();
        let (start, goal) = (cell(0, 1, 0), cell(15, 1, 15));

        let starved = route(&grid, start, |c| c == goal, goal, 5);
        let funded = route(&grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "30 steps cannot be found in 5 expansions");
        assert_eq!(
            funded.map(|r| r.len()),
            Some(31),
            "the budget is the only obstacle"
        );
    }

    #[test]
    fn a_start_off_the_ground_by_one_cell_still_routes() {
        let grid = flat_ground();
        let goal = cell(6, 1, 2);

        let above = route_to(&grid, cell(2, 2, 2), goal).expect("one above the ground");
        let below = route_to(&grid, cell(2, 0, 2), goal).expect("one below the ground");

        assert_eq!(above.last(), Some(&goal));
        assert_eq!(below.last(), Some(&goal));
        assert!(
            above.iter().chain(&below).all(|c| standable(&grid, *c)),
            "the route is over places to stand"
        );
    }

    #[test]
    fn a_start_far_from_any_ground_has_no_route() {
        let grid = flat_ground();

        let walked = route_to(&grid, cell(2, 6, 2), cell(6, 1, 2));

        assert_eq!(walked, None);
    }

    /// Ground whose column height is `heights[x][z]` blocks, so the standing cell of a column is
    /// at `y = height`.
    fn terrain(heights: &[[i32; 8]; 8]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (x, column) in heights.iter().enumerate() {
            for (z, height) in column.iter().enumerate() {
                grid.mutator().fill_region(
                    BlockPos::new(x as i32, 0, z as i32),
                    BlockPos::new(x as i32, *height - 1, z as i32),
                    1,
                );
            }
        }
        grid
    }

    fn heights() -> impl Strategy<Value = [[i32; 8]; 8]> {
        proptest::array::uniform8(proptest::array::uniform8(1..=3i32))
    }

    fn stand_on(heights: &[[i32; 8]; 8], (x, z): (usize, usize)) -> BlockPos {
        cell(x as i32, heights[x][z], z as i32)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in heights(),
            from in (0..8usize, 0..8usize),
            to in (0..8usize, 0..8usize),
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (stand_on(&heights, from), stand_on(&heights, to));

            let walked = route_to(&grid, start, goal);

            if let Some(walked) = walked {
                prop_assert_eq!(walked.first(), Some(&start));
                prop_assert_eq!(walked.last(), Some(&goal));
                for pair in walked.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "one horizontal neighbour");
                    prop_assert!(step.y.abs() <= 1, "at most one block up or down");
                }
                for c in &walked {
                    prop_assert!(standable(&grid, *c), "{c} is not standable");
                }
            }
        }

        #[test]
        fn a_route_over_flat_terrain_takes_the_manhattan_number_of_steps(
            level in 1..=3i32,
            from in (0..8usize, 0..8usize),
            to in (0..8usize, 0..8usize),
        ) {
            let heights = [[level; 8]; 8];
            let grid = terrain(&heights);

            let walked = route_to(&grid, stand_on(&heights, from), stand_on(&heights, to));

            let steps = from.0.abs_diff(to.0) + from.1.abs_diff(to.1);
            prop_assert_eq!(walked.map(|w| w.len()), Some(steps + 1));
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in heights(),
            from in (0..8usize, 0..8usize),
            to in (0..8usize, 0..8usize),
        ) {
            let (start, goal) = (stand_on(&heights, from), stand_on(&heights, to));

            let first = route_to(&terrain(&heights), start, goal);
            let second = route_to(&terrain(&heights), start, goal);

            prop_assert_eq!(first, second);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        #[test]
        fn a_route_over_ground_with_pillars_is_as_short_as_any_walk(
            pillars in proptest::collection::vec(0..3u8, 144),
            from in 0..144usize,
            to in 0..144usize,
        ) {
            let at = |index: usize| cell((index / 12) as i32, 1, (index % 12) as i32);
            prop_assume!(pillars[from] != 0 && pillars[to] != 0);
            let mut grid = VoxelGrid::new(16);
            grid.mutator().fill_region(cell(0, 0, 0), cell(11, 0, 11), 1);
            for (index, pillar) in pillars.iter().enumerate() {
                if *pillar == 0 {
                    let base = at(index);
                    grid.mutator().fill_region(base, base + BlockPos::Y, 1);
                }
            }

            let walked = route_to(&grid, at(from), at(to));

            prop_assert_eq!(walked.map(|w| w.len()), fewest_cells(&grid, at(from), at(to)));
        }
    }
}
