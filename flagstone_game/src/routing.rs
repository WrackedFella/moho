//! Walking routes over the voxel grid: where a pawn can stand and how it gets from one such
//! cell to another.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// The most cells a search expands before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn's feet can be in `cell`: ground below it and the capsule's height of air from
/// the feet up (three cells).
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..3).all(|up| !grid.is_solid_at(cell + BlockPos::new(0, up, 0)))
}

/// The cell holding `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The cheapest walk from `start` to the nearest cell satisfying `is_goal`, both ends included,
/// or `None` when no goal is reachable within `budget` expansions. `toward` steers the search
/// (Manhattan heuristic); a `start` that is not standable tries the cells one above and one
/// below it.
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
    let heuristic = |cell: BlockPos| (cell - toward).abs().element_sum();

    // Ordered by (f, g, insertion order), so equal searches give equal routes.
    let mut open = BinaryHeap::new();
    let mut best_cost: HashMap<[i32; 3], i32> = HashMap::from([(start.to_array(), 0)]);
    let mut came_from: HashMap<[i32; 3], [i32; 3]> = HashMap::new();
    let mut inserted = 0u64;
    open.push(Reverse((heuristic(start), 0, inserted, start.to_array())));
    let mut expansions = 0;

    while let Some(Reverse((_, cost, _, key))) = open.pop() {
        if best_cost.get(&key).is_some_and(|best| *best < cost) {
            continue;
        }
        let cell = BlockPos::from_array(key);
        if is_goal(cell) {
            let mut path = vec![cell];
            let mut at = key;
            while let Some(previous) = came_from.get(&at) {
                path.push(BlockPos::from_array(*previous));
                at = *previous;
            }
            path.reverse();
            return Some(path);
        }
        if expansions >= budget {
            return None;
        }
        expansions += 1;
        for next in neighbours(grid, cell) {
            let next_cost = cost + 1;
            let next_key = next.to_array();
            if best_cost
                .get(&next_key)
                .is_none_or(|best| next_cost < *best)
            {
                best_cost.insert(next_key, next_cost);
                came_from.insert(next_key, key);
                inserted += 1;
                open.push(Reverse((
                    next_cost + heuristic(next),
                    next_cost,
                    inserted,
                    next_key,
                )));
            }
        }
    }
    None
}

/// The standable cells one step from `cell`: level, one block up (with a fourth cell of air
/// above the current feet) or one block down, in each of the four horizontal directions.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> {
    const HORIZONTAL: [BlockPos; 4] = [
        BlockPos::new(1, 0, 0),
        BlockPos::new(-1, 0, 0),
        BlockPos::new(0, 0, 1),
        BlockPos::new(0, 0, -1),
    ];
    let headroom = !grid.is_solid_at(cell + BlockPos::new(0, 3, 0));
    HORIZONTAL.into_iter().filter_map(move |step| {
        let level = cell + step;
        if standable(grid, level) {
            return Some(level);
        }
        let up = level + BlockPos::Y;
        if headroom && standable(grid, up) {
            return Some(up);
        }
        let down = level - BlockPos::Y;
        standable(grid, down).then_some(down)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const GROUND_TOP: i32 = 0;
    const FEET: i32 = GROUND_TOP + 1;
    const SIZE: i32 = 16;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// One layer of ground over x and z in `0..SIZE`, its top block at `GROUND_TOP`.
    fn flat() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(cell(0, 0, 0), cell(SIZE - 1, GROUND_TOP, SIZE - 1), 1);
        grid
    }

    fn fill(grid: &mut VoxelGrid, min: BlockPos, max: BlockPos) {
        grid.mutator().fill_region(min, max, 1);
    }

    fn goal_column(x: i32, z: i32) -> impl Fn(BlockPos) -> bool {
        move |c| c.x == x && c.z == z
    }

    fn found(grid: &VoxelGrid, start: BlockPos, x: i32, z: i32) -> Option<Vec<BlockPos>> {
        route(
            grid,
            start,
            goal_column(x, z),
            cell(x, FEET, z),
            ROUTE_NODE_BUDGET,
        )
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let at = cell(5, FEET, 5);
        let standable_with_a_block_at = |dy: i32| {
            let mut grid = flat();
            grid.mutator().place(at + BlockPos::new(0, dy, 0), 1, None);
            standable(&grid, at)
        };
        let mut hovering = flat();
        hovering.mutator().remove(cell(5, GROUND_TOP, 5));

        assert!(standable(&flat(), at), "ground below, air above");
        assert!(!standable(&flat(), at + BlockPos::Y), "no ground below");
        assert!(
            !standable(&flat(), cell(5, GROUND_TOP, 5)),
            "inside the ground"
        );
        assert!(!standable(&hovering, at), "the ground block is missing");
        assert!(!standable_with_a_block_at(0), "a block in the feet cell");
        assert!(!standable_with_a_block_at(1), "a block at the knees");
        assert!(
            !standable_with_a_block_at(2),
            "a block over the head: the capsule is 2.3 m"
        );
        assert!(
            standable_with_a_block_at(3),
            "the fourth cell up does not matter to standing"
        );
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(2.9, 1.0, 3.1)), cell(2, 1, 3));
        assert_eq!(feet_cell(Vec3::new(-0.1, 0.99, -1.0)), cell(-1, 0, -1));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = flat();

        let path = found(&grid, cell(2, FEET, 2), 8, 2).expect("open ground");

        let expected: Vec<_> = (2..=8).map(|x| cell(x, FEET, 2)).collect();
        assert_eq!(path, expected);
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let grid = plateau();

        let path = found(&grid, cell(2, FEET, 2), 12, 2).expect("a rise is walkable");

        assert_eq!(path.first(), Some(&cell(2, FEET, 2)));
        assert_eq!(path.last(), Some(&cell(12, FEET, 2)));
        let on_the_rise: Vec<i32> = path
            .iter()
            .filter(|c| c.y == FEET + 1)
            .map(|c| c.x)
            .collect();
        assert_eq!(
            on_the_rise,
            [6, 7, 8],
            "up onto the plateau and off its far side"
        );
        assert_eq!(path.len(), 11, "no detour: ten steps");
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = flat();
        fill(&mut grid, cell(6, 1, 0), cell(6, 2, SIZE - 1));

        let path = found(&grid, cell(2, FEET, 2), 10, 2);

        assert_eq!(path, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let open = plateau();
        let mut low_ceiling = plateau();
        fill(&mut low_ceiling, cell(5, 4, 0), cell(5, 4, SIZE - 1));

        let without = found(&open, cell(2, FEET, 2), 7, 2);
        let with = found(&low_ceiling, cell(2, FEET, 2), 7, 2);

        assert!(without.is_some(), "the rise is climbable with free air");
        assert_eq!(
            with, None,
            "a ceiling over the foot of the rise leaves no room to step up"
        );
    }

    /// The flat ground with a one-block plateau three columns wide across all of z.
    fn plateau() -> VoxelGrid {
        let mut grid = flat();
        fill(&mut grid, cell(6, 1, 0), cell(8, 1, SIZE - 1));
        grid
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = flat();
        for wall in [cell(7, 1, 2), cell(9, 1, 2), cell(8, 1, 1), cell(8, 1, 3)] {
            fill(&mut grid, wall, wall + BlockPos::Y);
        }

        let path = found(&grid, cell(2, FEET, 2), 8, 2);

        assert!(
            standable(&grid, cell(8, FEET, 2)),
            "the goal itself is fine"
        );
        assert_eq!(path, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = flat();
        let far = cell(SIZE - 1, FEET, SIZE - 1);
        let search = |budget| route(&grid, cell(0, FEET, 0), |c| c == far, far, budget);

        let starved = search(3);
        let fed = search(ROUTE_NODE_BUDGET);

        assert_eq!(starved, None);
        assert_eq!(fed.map(|p| p.len()), Some(2 * (SIZE as usize - 1) + 1));
    }

    #[test]
    fn a_start_one_cell_off_the_ground_is_corrected() {
        let grid = flat();

        let from_above = found(&grid, cell(2, FEET + 1, 2), 4, 2).expect("a pawn a hair high");
        let from_below = found(&grid, cell(2, FEET - 1, 2), 4, 2).expect("a pawn a hair low");

        assert_eq!(
            from_above,
            [cell(2, FEET, 2), cell(3, FEET, 2), cell(4, FEET, 2)]
        );
        assert_eq!(from_below, from_above);
    }

    /// A terrain of columns one to three blocks high, over x and z in `0..W`.
    const W: i32 = 10;

    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (i, &h) in heights.iter().enumerate() {
            let (x, z) = (i as i32 % W, i as i32 / W);
            fill(&mut grid, cell(x, 0, z), cell(x, h - 1, z));
        }
        grid
    }

    fn feet_above(heights: &[i32], x: i32, z: i32) -> BlockPos {
        cell(x, heights[(z * W + x) as usize], z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(1..=3i32, (W * W) as usize),
            (sx, sz, gx, gz) in (0..W, 0..W, 0..W, 0..W),
        ) {
            let grid = terrain(&heights);
            let start = feet_above(&heights, sx, sz);

            let path = found(&grid, start, gx, gz);

            if let Some(path) = path {
                prop_assert_eq!(path.first(), Some(&start));
                prop_assert_eq!((path.last().unwrap().x, path.last().unwrap().z), (gx, gz));
                for c in &path {
                    prop_assert!(standable(&grid, *c), "{:?} is not standable", c);
                }
                for pair in path.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "one horizontal step: {:?}", step);
                    prop_assert!(step.y.abs() <= 1, "at most one block up or down: {:?}", step);
                    if step.y == 1 {
                        prop_assert!(
                            !grid.is_solid_at(pair[0] + BlockPos::new(0, 3, 0)),
                            "climbing from {:?} needs a fourth air cell", pair[0]
                        );
                    }
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(1..=3i32, (W * W) as usize),
            (sx, sz, gx, gz) in (0..W, 0..W, 0..W, 0..W),
        ) {
            let grid = terrain(&heights);
            let start = feet_above(&heights, sx, sz);

            let first = found(&grid, start, gx, gz);
            let second = found(&grid, start, gx, gz);

            prop_assert_eq!(first, second);
        }
    }

    /// The fewest steps from `start` to a cell in column (`x`, `z`), by breadth-first search
    /// over the walking rules: one horizontal step, up one block with a fourth cell of air
    /// over the current feet, or down one block.
    fn fewest_steps(grid: &VoxelGrid, start: BlockPos, x: i32, z: i32) -> Option<usize> {
        let mut seen = std::collections::HashSet::from([start]);
        let mut frontier = vec![start];
        let mut steps = 0;
        while !frontier.is_empty() {
            if frontier.iter().any(|c| c.x == x && c.z == z) {
                return Some(steps);
            }
            let mut next = Vec::new();
            for c in frontier {
                for d in [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z] {
                    let headroom = !grid.is_solid_at(c + BlockPos::new(0, 3, 0));
                    let level = c + d;
                    let up = level + BlockPos::Y;
                    let down = level - BlockPos::Y;
                    for n in [level, up, down] {
                        let climbing = n.y > c.y;
                        if standable(grid, n) && (!climbing || headroom) && seen.insert(n) {
                            next.push(n);
                        }
                    }
                }
            }
            frontier = next;
            steps += 1;
        }
        None
    }

    proptest! {
        #[test]
        fn a_route_is_as_short_as_any_walk_to_the_goal(
            heights in proptest::collection::vec(1..=3i32, (W * W) as usize),
            (sx, sz, gx, gz) in (0..W, 0..W, 0..W, 0..W),
        ) {
            let grid = terrain(&heights);
            let start = feet_above(&heights, sx, sz);

            let path = found(&grid, start, gx, gz);

            prop_assert_eq!(
                path.map(|p| p.len() - 1),
                fewest_steps(&grid, start, gx, gz)
            );
        }
    }

    #[test]
    fn among_equal_routes_the_cells_found_first_are_walked_first() {
        let grid = flat();

        let path = found(&grid, cell(2, FEET, 2), 4, 4).expect("open ground");

        let expected = [(2, 2), (3, 2), (4, 2), (4, 3), (4, 4)].map(|(x, z)| cell(x, FEET, z));
        assert_eq!(path, expected);
    }

    #[test]
    fn a_route_can_go_toward_negative_x_and_negative_z() {
        let grid = flat();

        let west = found(&grid, cell(2, FEET, 2), 0, 2);
        let north = found(&grid, cell(2, FEET, 2), 2, 0);

        assert_eq!(
            west,
            Some(vec![cell(2, FEET, 2), cell(1, FEET, 2), cell(0, FEET, 2)])
        );
        assert_eq!(
            north,
            Some(vec![cell(2, FEET, 2), cell(2, FEET, 1), cell(2, FEET, 0)])
        );
    }

    #[test]
    fn a_search_toward_its_goal_expands_only_the_cells_on_the_way() {
        let grid = flat();
        let goal = cell(8, FEET, 2);
        let search = |budget| route(&grid, cell(2, FEET, 2), |c| c == goal, goal, budget);

        let exact = search(6);
        let short = search(5);

        assert_eq!(
            exact.map(|p| p.len()),
            Some(7),
            "six cells expanded, then the goal"
        );
        assert_eq!(short, None);
    }

    #[test]
    fn a_gentle_terrain_always_has_a_route() {
        let heights: Vec<i32> = (0..W * W).map(|i| 1 + (i % W + i / W) % 2).collect();
        let grid = terrain(&heights);

        let path = found(&grid, feet_above(&heights, 0, 0), W - 1, W - 1);

        assert!(
            path.is_some(),
            "steps of one block are walkable in every direction"
        );
    }
}
