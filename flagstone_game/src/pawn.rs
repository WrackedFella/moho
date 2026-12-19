use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::inventory::{Inventory, ResourceYield};
use crate::jobs::Job;
use crate::pickups::PickupFeed;
use crate::raycast;
use crate::tools::{STARTING_TOOL, ToolId};

/// Which pawn. Sim-issued; the one pawn today is `PawnId(0)`, [`crate::selection::PLAYER_PAWN`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PawnId(pub u32);

/// How far, in metres, a pawn's mining reaches: the player's reach when possessing, and the
/// reach a job digs from.
pub const MINE_REACH: f32 = 8.0;

/// Number of hotbar slots. Shared by `select_slot`'s valid range and, today
/// coincidentally, `flagstone_ui`'s own `HOTBAR_SLOTS` — the two aren't coupled
/// (`flagstone_ui` stays decoupled from `flagstone_game`), they just agree in value.
pub const HOTBAR_SLOT_COUNT: usize = 8;

/// The hotbar slot reserved for the equipped tool. Selecting this slot
/// equips `STARTING_TOOL`; selecting any other slot un-equips it (the pawn
/// is "holding" a resource, not a tool) — see `Pawn::select_slot`.
pub const TOOL_SLOT: usize = 0;

/// A gameplay component owning an inventory and (later) the capability to
/// act on the world — mining, movement intent, etc. A player OR an
/// AI-controlled entity owns a `Pawn`; this is intentionally distinct from
/// `PlayerController`, which is camera/movement-only.
#[derive(Debug)]
pub struct Pawn {
    pub inventory: Inventory,
    /// The currently-equipped tool, if any. Mining requires `Some(_)`.
    /// `Option<ToolId>` rather than a bare `ToolId` so "nothing equipped" is
    /// representable — a future equipment system with multiple slot kinds
    /// (see `_todo/work-items/3_1c-tool-selection-gating.md`) can generalize
    /// this field without changing `Pawn::mine`'s gating logic.
    pub equipped_tool: Option<ToolId>,
    /// Which hotbar slot is currently selected (`0..HOTBAR_SLOT_COUNT`).
    pub selected_slot: usize,
    /// Recent pickups, for the HUD's popups.
    pub pickups: PickupFeed,
    /// What the pawn is doing on its own while nobody possesses it.
    pub job: Job,
    /// The mark the last idle search stopped after, when the cap on route attempts ended it,
    /// so the next tick resumes past the marks already tried.
    pub search_cursor: Option<[i32; 3]>,
}

impl Default for Pawn {
    fn default() -> Self {
        Self {
            inventory: Inventory::default(),
            equipped_tool: Some(STARTING_TOOL),
            selected_slot: TOOL_SLOT,
            pickups: PickupFeed::default(),
            job: Job::Idle,
            search_cursor: None,
        }
    }
}

/// Result of a mine attempt that hit a voxel. `Pawn::mine` only touches the
/// grid and the pawn's own inventory — it deliberately doesn't publish world
/// events, so it stays testable without an `EventBus` and reusable by AI
/// callers. The caller uses `block_pos`/`old_material_id` to publish whatever
/// world-change events its runtime needs (e.g. triggering a chunk remesh).
#[derive(Debug, Clone, Copy)]
pub struct MineOutcome {
    pub block_pos: BlockPos,
    pub old_material_id: u32,
    /// Distance from the ray origin to the hit, in world units. A value at or
    /// near `0.0` means the origin was already inside the mined voxel.
    pub distance: f32,
    pub yield_: Option<ResourceYield>,
}

impl Pawn {
    pub fn deposit(&mut self, yield_: ResourceYield) {
        self.inventory.add(yield_.resource_id, yield_.amount);
        self.pickups.push(yield_);
    }

    /// Select a hotbar slot (`0..HOTBAR_SLOT_COUNT`). Selecting `TOOL_SLOT`
    /// equips `STARTING_TOOL`; selecting any other slot un-equips the tool.
    /// Out-of-range slots are ignored.
    pub fn select_slot(&mut self, slot: usize) {
        if slot >= HOTBAR_SLOT_COUNT {
            return;
        }
        self.selected_slot = slot;
        self.equipped_tool = if slot == TOOL_SLOT {
            Some(STARTING_TOOL)
        } else {
            None
        };
    }

    /// The tool gate, surface raycast and removal of [`Pawn::mine`], with the yield computed
    /// and reported in the outcome but deposited nowhere. `None` when no tool is equipped or
    /// nothing solid is within `reach`; the world is then unchanged.
    pub fn dig(
        &mut self,
        grid: &mut VoxelGrid,
        origin: Vec3,
        dir: Vec3,
        reach: f32,
    ) -> Option<MineOutcome> {
        self.equipped_tool?;

        // Aims at the rendered isosurface, not the raw voxel cubes — see
        // `raycast_surface`'s docs for why the cube-stepping raycast misses
        // most of what the player can actually see.
        let hit = raycast::raycast_surface(grid, origin, dir, reach)?;
        // material_at is guaranteed Some here — raycast only stops on solid voxels.
        let old_material_id = grid.material_at(hit.block_pos)?;
        let resource_id = grid.resource_at(hit.block_pos);
        grid.mutator().remove(hit.block_pos);

        Some(MineOutcome {
            block_pos: hit.block_pos,
            old_material_id,
            distance: hit.distance,
            yield_: resource_id.map(|resource_id| ResourceYield {
                resource_id,
                amount: 1,
            }),
        })
    }

    /// Raycast from `origin` along `dir`, break the first solid voxel within
    /// `max_distance`, and deposit its resource (if any) into this pawn's
    /// inventory. Returns `None` if nothing was in range, or if no tool is
    /// currently equipped (a no-op — the world is left unchanged).
    ///
    /// Takes plain `glam` types rather than any player-input or camera type,
    /// so AI-controlled pawns can call this identically with their own aim
    /// (per the cross-cutting Controller/Pawn design goal).
    pub fn mine(
        &mut self,
        grid: &mut VoxelGrid,
        origin: Vec3,
        dir: Vec3,
        max_distance: f32,
    ) -> Option<MineOutcome> {
        let outcome = self.dig(grid, origin, dir, max_distance)?;
        if let Some(yield_) = outcome.yield_ {
            self.deposit(yield_);
        }
        Some(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ore_grid() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 0), 1, Some(7));
        grid
    }

    #[test]
    fn dig_removes_the_block_without_depositing() {
        let mut grid = ore_grid();
        let mut pawn = Pawn::default();

        let outcome = pawn
            .dig(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0)
            .expect("ray should hit the placed block");

        assert_eq!(outcome.block_pos, BlockPos::new(0, 0, 0));
        assert_eq!(outcome.old_material_id, 1);
        let yielded = outcome.yield_.expect("an ore block yields");
        assert_eq!((yielded.resource_id, yielded.amount), (7, 1));
        assert!(grid.material_at(BlockPos::new(0, 0, 0)).is_none());
        assert!(pawn.inventory.is_empty(), "dig deposits nothing");
        assert!(pawn.pickups.entries().is_empty(), "and raises no pickup");
    }

    #[test]
    fn mine_is_dig_plus_deposit() {
        let (mut mined_grid, mut dug_grid) = (ore_grid(), ore_grid());
        let (mut miner, mut digger) = (Pawn::default(), Pawn::default());
        let (origin, dir) = (Vec3::new(0.5, 0.5, -5.0), Vec3::Z);

        let mined = miner
            .mine(&mut mined_grid, origin, dir, 10.0)
            .expect("mine hits the block");
        let dug = digger
            .dig(&mut dug_grid, origin, dir, 10.0)
            .expect("dig hits the block");
        digger.deposit(dug.yield_.expect("an ore block yields"));

        assert_eq!(mined.block_pos, dug.block_pos);
        assert_eq!(mined.old_material_id, dug.old_material_id);
        assert_eq!(mined.distance, dug.distance);
        assert_eq!(
            mined.yield_.map(|y| (y.resource_id, y.amount)),
            dug.yield_.map(|y| (y.resource_id, y.amount))
        );
        assert_eq!(miner.inventory.count(7), digger.inventory.count(7));
        assert_eq!(
            miner.pickups.entries().len(),
            digger.pickups.entries().len()
        );
        assert_eq!(
            mined_grid.material_at(BlockPos::new(0, 0, 0)),
            dug_grid.material_at(BlockPos::new(0, 0, 0))
        );
    }

    #[test]
    fn dig_without_a_tool_is_a_noop() {
        let mut grid = ore_grid();
        let mut pawn = Pawn::default();
        pawn.select_slot(1);

        let without_tool = pawn.dig(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0);

        assert!(without_tool.is_none());
        assert!(
            grid.material_at(BlockPos::new(0, 0, 0)).is_some(),
            "the block stays"
        );
        pawn.select_slot(TOOL_SLOT);
        let with_tool = pawn.dig(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0);
        assert!(
            with_tool.is_some(),
            "the same dig works once the tool is equipped"
        );
    }

    #[test]
    fn dig_reaches_a_block_inside_the_mining_reach_and_not_beyond() {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 10), 1, None);
        let mut pawn = Pawn::default();
        // The surface of the lone block is crossed about half a block before its centre.
        let inside = Vec3::new(0.5, 0.5, 10.0 - MINE_REACH + 1.0);
        let beyond = Vec3::new(0.5, 0.5, 10.0 - MINE_REACH - 1.0);

        let too_far = pawn.dig(&mut grid, beyond, Vec3::Z, MINE_REACH);
        let near_enough = pawn.dig(&mut grid, inside, Vec3::Z, MINE_REACH);

        assert!(too_far.is_none(), "a block past the reach is not dug");
        let outcome = near_enough.expect("a block inside the reach is dug");
        assert!(outcome.distance <= MINE_REACH, "{}", outcome.distance);
        assert!(grid.material_at(BlockPos::new(0, 0, 10)).is_none());
    }

    #[test]
    fn deposit_updates_matching_inventory_counter() {
        let mut pawn = Pawn::default();

        pawn.deposit(ResourceYield {
            resource_id: 3,
            amount: 5,
        });

        assert_eq!(pawn.inventory.count(3), 5);
    }

    #[test]
    fn pawn_spawns_with_starting_tool_equipped() {
        let pawn = Pawn::default();

        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
        assert_eq!(pawn.selected_slot, TOOL_SLOT);
    }

    #[test]
    fn selecting_non_tool_slot_unequips_tool() {
        let mut pawn = Pawn::default();

        pawn.select_slot(3);

        assert_eq!(pawn.equipped_tool, None);
        assert_eq!(pawn.selected_slot, 3);
    }

    #[test]
    fn select_slot_out_of_range_is_ignored() {
        let mut pawn = Pawn::default();
        pawn.select_slot(2);

        pawn.select_slot(HOTBAR_SLOT_COUNT);
        pawn.select_slot(usize::MAX);

        assert_eq!(pawn.selected_slot, 2);
        assert_eq!(pawn.equipped_tool, None);
    }

    #[test]
    fn select_slot_accepts_last_hotbar_slot() {
        let mut pawn = Pawn::default();

        pawn.select_slot(HOTBAR_SLOT_COUNT - 1);

        assert_eq!(pawn.selected_slot, HOTBAR_SLOT_COUNT - 1);
        assert_eq!(pawn.equipped_tool, None);
    }

    #[test]
    fn select_slot_out_of_range_keeps_equipped_tool() {
        let mut pawn = Pawn::default();

        pawn.select_slot(8);

        assert_eq!(pawn.selected_slot, TOOL_SLOT);
        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
    }

    #[test]
    fn reselecting_tool_slot_reequips_tool() {
        let mut pawn = Pawn::default();
        pawn.select_slot(3);

        pawn.select_slot(TOOL_SLOT);

        assert_eq!(pawn.equipped_tool, Some(STARTING_TOOL));
    }

    #[test]
    fn mine_without_equipped_tool_is_noop() {
        let mut grid = VoxelGrid::new(16);
        let pos = BlockPos::new(0, 0, 0);
        grid.mutator().place(pos, 1, Some(7));
        let mut pawn = Pawn::default();
        pawn.select_slot(1);

        let outcome = pawn.mine(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0);

        assert!(outcome.is_none());
        assert!(pawn.inventory.is_empty());
        assert!(grid.material_at(pos).is_some());
    }

    #[test]
    fn mine_ore_block_breaks_it_and_deposits_resource() {
        let mut grid = VoxelGrid::new(16);
        let pos = BlockPos::new(0, 0, 0);
        grid.mutator().place(pos, 1, Some(7));
        let mut pawn = Pawn::default();

        let outcome = pawn
            .mine(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0)
            .expect("ray should hit the placed block");

        assert_eq!(outcome.block_pos, pos);
        assert_eq!(outcome.old_material_id, 1);
        assert_eq!(pawn.inventory.count(7), 1);
        assert!(grid.material_at(pos).is_none());
    }

    #[test]
    fn mine_plain_block_breaks_it_without_yielding_resource() {
        let mut grid = VoxelGrid::new(16);
        let pos = BlockPos::new(0, 0, 0);
        grid.mutator().place(pos, 1, None);
        let mut pawn = Pawn::default();

        let outcome = pawn
            .mine(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0)
            .expect("ray should hit the placed block");

        assert!(outcome.yield_.is_none());
        assert!(pawn.inventory.is_empty());
        assert!(grid.material_at(pos).is_none());
    }

    #[test]
    fn mine_with_nothing_in_range_returns_none() {
        let mut grid = VoxelGrid::new(16);
        let pos = BlockPos::new(0, 0, 12);
        grid.mutator().place(pos, 1, Some(7));
        let mut pawn = Pawn::default();

        let outcome = pawn.mine(&mut grid, Vec3::new(0.5, 0.5, 0.0), Vec3::Z, 10.0);

        assert!(outcome.is_none());
        assert!(grid.material_at(pos).is_some());
        assert!(pawn.inventory.is_empty());
    }

    #[test]
    fn mining_ore_adds_one_pickup() {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 0), 1, Some(7));
        let mut pawn = Pawn::default();

        pawn.mine(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0)
            .expect("ray should hit the placed block");

        let listed: Vec<(u32, u32)> = pawn
            .pickups
            .entries()
            .iter()
            .map(|e| (e.resource_id, e.amount))
            .collect();
        assert_eq!(listed, [(7, 1)]);
    }

    #[test]
    fn mining_a_block_with_no_resource_adds_no_pickup() {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 0), 1, None);
        let mut pawn = Pawn::default();

        pawn.mine(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, 10.0)
            .expect("ray should hit the placed block");

        assert!(pawn.pickups.entries().is_empty());
    }
}
