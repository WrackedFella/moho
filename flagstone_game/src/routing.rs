//! Where a pawn can stand and how it walks between standing places over the voxel grid.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Search expansions after which [`route`] gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: a solid block below and three cells of
/// air from the feet up (the capsule is 2.3 m tall).
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..CAPSULE_CELLS).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding `feet`: each coordinate floored.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// Cells of air a standing pawn needs from its feet up.
const CAPSULE_CELLS: i32 = 3;

const HORIZONTAL_STEPS: [BlockPos; 4] =
    [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

/// The cells a pawn standing in `cell` can step to.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    let can_climb = !grid.is_solid_at(cell + BlockPos::Y * CAPSULE_CELLS);
    HORIZONTAL_STEPS.into_iter().flat_map(move |step| {
        let level = cell + step;
        let up = level + BlockPos::Y;
        let down = level - BlockPos::Y;
        let down_clear = !grid.is_solid_at(down + BlockPos::Y * CAPSULE_CELLS);
        [
            standable(grid, level).then_some(level),
            (can_climb && standable(grid, up)).then_some(up),
            (down_clear && standable(grid, down)).then_some(down),
        ]
        .into_iter()
        .flatten()
    })
}

/// A search frontier entry: (f, g, insertion order, cell).
type OpenEntry = (u32, u32, u64, [i32; 3]);

fn horizontal_distance(a: BlockPos, b: BlockPos) -> u32 {
    a.x.abs_diff(b.x) + a.z.abs_diff(b.z)
}

/// A shortest walk over standable cells from `start` to the first cell `is_goal` accepts.
///
/// The route lists the cells to stand in, the start cell first and the goal last; a start that
/// is already a goal routes to just itself. A start that is not standable is replaced by the
/// standable cell one above it, else one below it (a pawn on a slope); with neither there is
/// no route. Steps go to the four horizontal neighbours and up or down one block; stepping up
/// needs a fourth air cell above the current feet, stepping down a fourth air cell above the
/// lower cell. The search is A* with a Manhattan heuristic towards `toward`, ties broken by
/// (f, g, insertion order), and gives up with `None` after `budget` expansions.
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
    // Per cell: the cheapest known cost and the cell it was reached from.
    let mut reached: HashMap<BlockPos, (u32, Option<BlockPos>)> = HashMap::new();
    // Ordered by (f, g, insertion order); the cell rides along.
    let mut open: BinaryHeap<Reverse<OpenEntry>> = BinaryHeap::new();
    let mut inserted = 0_u64;
    reached.insert(start, (0, None));
    open.push(Reverse((
        horizontal_distance(start, toward),
        0,
        inserted,
        start.to_array(),
    )));
    let mut expansions = 0;

    while let Some(Reverse((_, g, _, cell))) = open.pop() {
        let cell = BlockPos::from_array(cell);
        if reached.get(&cell).is_some_and(|&(best, _)| g > best) {
            continue;
        }
        if is_goal(cell) {
            return Some(path_to(&reached, cell));
        }
        if expansions >= budget {
            return None;
        }
        expansions += 1;
        for next in neighbours(grid, cell) {
            let cost = g + 1;
            if reached.get(&next).is_some_and(|&(best, _)| best <= cost) {
                continue;
            }
            reached.insert(next, (cost, Some(cell)));
            inserted += 1;
            open.push(Reverse((
                cost + horizontal_distance(next, toward),
                cost,
                inserted,
                next.to_array(),
            )));
        }
    }
    None
}

fn path_to(reached: &HashMap<BlockPos, (u32, Option<BlockPos>)>, goal: BlockPos) -> Vec<BlockPos> {
    let mut path = vec![goal];
    let mut cell = goal;
    while let Some(&(_, Some(parent))) = reached.get(&cell) {
        path.push(parent);
        cell = parent;
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SIZE: i32 = 8;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Solid ground one block thick under `0..SIZE` in x and z, its top face at y = 1, so the
    /// feet cells are at y = 1.
    fn flat_ground() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..SIZE {
            for z in 0..SIZE {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn solid(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 1, None);
    }

    /// A one-block rise across the whole width: ground two blocks thick at x = 3 and 4.
    fn ground_with_a_rise() -> VoxelGrid {
        let mut grid = flat_ground();
        for x in 3..=4 {
            for z in 0..SIZE {
                solid(&mut grid, x, 1, z);
            }
        }
        grid
    }

    fn reaching(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |c| c == goal
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, reaching(goal), goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = flat_ground();
        solid(&mut grid, 4, 3, 4);
        solid(&mut grid, 5, 4, 5);
        solid(&mut grid, 6, 2, 6);
        solid(&mut grid, 7, 1, 7);
        grid.mutator().remove(cell(3, 0, 3));

        assert!(standable(&grid, cell(1, 1, 1)), "open ground");
        assert!(!standable(&grid, cell(1, 2, 1)), "no ground below");
        assert!(!standable(&grid, cell(1, 0, 1)), "inside the ground");
        assert!(!standable(&grid, cell(3, 1, 3)), "the ground block is gone");
        assert!(
            !standable(&grid, cell(4, 1, 4)),
            "the third air cell is blocked"
        );
        assert!(
            !standable(&grid, cell(6, 1, 6)),
            "the second air cell is blocked"
        );
        assert!(
            !standable(&grid, cell(7, 1, 7)),
            "the feet cell itself is solid"
        );
        assert!(
            standable(&grid, cell(5, 1, 5)),
            "a block above the fourth cell does not matter"
        );
    }

    #[test]
    fn feet_cell_floors_each_coordinate() {
        assert_eq!(feet_cell(Vec3::new(2.7, 1.05, -0.2)), cell(2, 1, -1));
        assert_eq!(feet_cell(Vec3::new(3.0, 1.0, 3.0)), cell(3, 1, 3));
        assert_eq!(feet_cell(Vec3::new(-2.0, -0.01, 0.99)), cell(-2, -1, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 1, 2), cell(5, 1, 2));

        assert_eq!(
            route,
            Some(vec![
                cell(0, 1, 2),
                cell(1, 1, 2),
                cell(2, 1, 2),
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 1, 2),
            ])
        );
    }

    #[test]
    fn a_start_that_is_a_goal_routes_to_itself() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(2, 1, 2), cell(2, 1, 2));

        assert_eq!(route, Some(vec![cell(2, 1, 2)]));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let grid = ground_with_a_rise();

        let route = route_to(&grid, cell(0, 1, 1), cell(7, 1, 1));

        assert_eq!(
            route,
            Some(vec![
                cell(0, 1, 1),
                cell(1, 1, 1),
                cell(2, 1, 1),
                cell(3, 2, 1),
                cell(4, 2, 1),
                cell(5, 1, 1),
                cell(6, 1, 1),
                cell(7, 1, 1),
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = flat_ground();
        for z in 0..SIZE {
            solid(&mut grid, 3, 1, z);
            solid(&mut grid, 3, 2, z);
        }

        let route = route_to(&grid, cell(0, 1, 1), cell(6, 1, 1));

        assert_eq!(route, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let open = ground_with_a_rise();
        let mut low_ceiling = ground_with_a_rise();
        for z in 0..SIZE {
            solid(&mut low_ceiling, 2, 4, z);
        }

        let free = route_to(&open, cell(0, 1, 1), cell(7, 1, 1));
        let blocked = route_to(&low_ceiling, cell(0, 1, 1), cell(7, 1, 1));

        assert!(free.is_some(), "the rise climbs without a ceiling");
        assert_eq!(
            blocked, None,
            "no fourth air cell above the feet below the rise"
        );
    }

    #[test]
    fn descending_needs_headroom() {
        let open = ground_with_a_rise();
        let mut low_ceiling = ground_with_a_rise();
        for z in 0..SIZE {
            solid(&mut low_ceiling, 5, 4, z);
        }

        let free = route_to(&open, cell(0, 1, 1), cell(7, 1, 1));
        let blocked = route_to(&low_ceiling, cell(0, 1, 1), cell(7, 1, 1));

        assert!(free.is_some(), "the rise descends without a ceiling");
        assert_eq!(blocked, None, "no fourth air cell above the lower cell");
    }

    #[test]
    fn the_node_budget_counts_expansions_exactly() {
        let grid = flat_ground();
        let (start, goal) = (cell(0, 1, 3), cell(7, 1, 3));

        let seven = route(&grid, start, reaching(goal), goal, 7);
        let six = route(&grid, start, reaching(goal), goal, 6);

        assert_eq!(seven.map(|r| r.len()), Some(8), "seven expansions reach it");
        assert_eq!(six, None, "six do not");
    }

    #[test]
    fn a_corner_to_corner_search_expands_every_cell_of_the_ground() {
        let grid = flat_ground();
        let (start, goal) = (cell(0, 1, 0), cell(7, 1, 7));

        let all = route(&grid, start, reaching(goal), goal, 63);
        let one_short = route(&grid, start, reaching(goal), goal, 62);

        assert_eq!(all.map(|r| r.len()), Some(15), "63 expansions reach it");
        assert_eq!(
            one_short, None,
            "every cell on a shortest way is searched before the goal"
        );
    }

    #[test]
    fn equal_routes_are_told_apart_by_insertion_order() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 1, 0), cell(2, 1, 2));

        assert_eq!(
            route,
            Some(vec![
                cell(0, 1, 0),
                cell(1, 1, 0),
                cell(2, 1, 0),
                cell(2, 1, 1),
                cell(2, 1, 2),
            ])
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = flat_ground();
        for y in 1..=3 {
            solid(&mut grid, 3, y, 4);
            solid(&mut grid, 5, y, 4);
            solid(&mut grid, 4, y, 3);
            solid(&mut grid, 4, y, 5);
        }

        let route = route_to(&grid, cell(0, 1, 0), cell(4, 1, 4));

        assert_eq!(route, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = flat_ground();
        let goal = cell(7, 1, 7);

        let starved = route(&grid, cell(0, 1, 0), reaching(goal), goal, 5);
        let funded = route(
            &grid,
            cell(0, 1, 0),
            reaching(goal),
            goal,
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(starved, None, "a 14-step walk needs more than 5 expansions");
        assert_eq!(funded.map(|r| r.len()), Some(15));
    }

    #[test]
    fn a_start_inside_the_ground_steps_up_to_the_standable_cell() {
        let grid = ground_with_a_rise();

        let route = route_to(&grid, cell(3, 1, 1), cell(4, 2, 1));

        assert_eq!(route, Some(vec![cell(3, 2, 1), cell(4, 2, 1)]));
    }

    #[test]
    fn a_start_one_cell_above_the_ground_steps_down_to_the_standable_cell() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 2, 1), cell(2, 1, 1));

        assert_eq!(
            route,
            Some(vec![cell(0, 1, 1), cell(1, 1, 1), cell(2, 1, 1)])
        );
    }

    #[test]
    fn a_start_two_cells_above_the_ground_has_no_route() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 3, 1), cell(2, 1, 1));

        assert_eq!(route, None);
    }

    fn heights() -> impl Strategy<Value = Vec<i32>> {
        proptest::collection::vec(0..3_i32, 64)
    }

    /// Ground of the given column heights over an 8 by 8 area: column `(x, z)` has blocks
    /// from y = 0 up to `heights[x * 8 + z]`.
    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..SIZE {
            for z in 0..SIZE {
                for y in 0..=heights[(x * SIZE + z) as usize] {
                    solid(&mut grid, x, y, z);
                }
            }
        }
        grid
    }

    fn feet_on(heights: &[i32], x: i32, z: i32) -> BlockPos {
        cell(x, heights[(x * SIZE + z) as usize] + 1, z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in heights(),
            from in (0..SIZE, 0..SIZE),
            to in (0..SIZE, 0..SIZE),
        ) {
            let grid = terrain(&heights);
            let start = feet_on(&heights, from.0, from.1);
            let goal = feet_on(&heights, to.0, to.1);

            let found = route_to(&grid, start, goal);

            if let Some(route) = found {
                prop_assert_eq!(route.first(), Some(&start));
                prop_assert_eq!(route.last(), Some(&goal));
                for c in &route {
                    prop_assert!(standable(&grid, *c), "{c:?} is not standable");
                }
                for pair in route.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "{:?}", pair);
                    prop_assert!(step.y.abs() <= 1, "{:?}", pair);
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in heights(),
            from in (0..SIZE, 0..SIZE),
            to in (0..SIZE, 0..SIZE),
        ) {
            let start = feet_on(&heights, from.0, from.1);
            let goal = feet_on(&heights, to.0, to.1);

            let first = route_to(&terrain(&heights), start, goal);
            let second = route_to(&terrain(&heights), start, goal);

            prop_assert_eq!(first, second);
        }

        #[test]
        fn gentle_terrain_is_always_walkable(
            along_x in proptest::collection::vec(-1..=1_i32, SIZE as usize),
            along_z in proptest::collection::vec(-1..=1_i32, SIZE as usize),
            from in (0..SIZE, 0..SIZE),
            to in (0..SIZE, 0..SIZE),
        ) {
            // Neighbouring columns differ by at most one block, so every column connects.
            let ridge = |steps: &[i32]| -> Vec<i32> {
                steps.iter().scan(1, |level, step| {
                    *level = (*level + step).clamp(0, 2);
                    Some(*level)
                }).collect()
            };
            let (rx, rz) = (ridge(&along_x), ridge(&along_z));
            let heights: Vec<i32> = (0..SIZE)
                .flat_map(|x| (0..SIZE).map(move |z| (x, z)))
                .map(|(x, z)| (rx[x as usize] + rz[z as usize] - 1).clamp(0, 2))
                .collect();
            let grid = terrain(&heights);

            let found = route_to(
                &grid,
                feet_on(&heights, from.0, from.1),
                feet_on(&heights, to.0, to.1),
            );

            prop_assert!(found.is_some());
        }
    }
}
