use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

use crate::inventory::{Inventory, ResourceYield};
use crate::jobs::Job;
use crate::pickups::PickupFeed;
use crate::raycast;
use crate::tools::{STARTING_TOOL, ToolId};

/// Number of hotbar slots. Shared by `select_slot`'s valid range and, today
/// coincidentally, `flagstone_ui`'s own `HOTBAR_SLOTS` — the two aren't coupled
/// (`flagstone_ui` stays decoupled from `flagstone_game`), they just agree in value.
pub const HOTBAR_SLOT_COUNT: usize = 8;

/// The hotbar slot reserved for the equipped tool. Selecting this slot
/// equips `STARTING_TOOL`; selecting any other slot un-equips it (the pawn
/// is "holding" a resource, not a tool) — see `Pawn::select_slot`.
pub const TOOL_SLOT: usize = 0;

/// How far a pawn reaches to mine, in world units: the player's own mining reach, which a
/// pawn running a job uses too.
pub const MINE_REACH: f32 = 8.0;

/// Which pawn. Issued by the simulation; the one pawn today is `PawnId(0)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PawnId(pub u32);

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
    /// What the pawn is doing on its own; `Job::Idle` while a player possesses it.
    pub job: Job,
}

impl Default for Pawn {
    fn default() -> Self {
        Self {
            inventory: Inventory::default(),
            equipped_tool: Some(STARTING_TOOL),
            selected_slot: TOOL_SLOT,
            pickups: PickupFeed::default(),
            job: Job::Idle,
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

    /// The mining action without the deposit: raycast from `origin` along `dir`, break the
    /// first solid voxel within `reach` and return what it yields, leaving the yield for the
    /// caller to put where it belongs. `None` when nothing is in range or no tool is equipped
    /// (the world is left unchanged).
    pub fn dig(
        &mut self,
        _grid: &mut VoxelGrid,
        _origin: Vec3,
        _dir: Vec3,
        _reach: f32,
    ) -> Option<MineOutcome> {
        None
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
        self.equipped_tool?;

        // Aims at the rendered isosurface, not the raw voxel cubes — see
        // `raycast_surface`'s docs for why the cube-stepping raycast misses
        // most of what the player can actually see.
        let hit = raycast::raycast_surface(grid, origin, dir, max_distance)?;
        // material_at is guaranteed Some here — raycast only stops on solid voxels.
        let old_material_id = grid.material_at(hit.block_pos)?;
        let resource_id = grid.resource_at(hit.block_pos);
        grid.mutator().remove(hit.block_pos);

        let yield_ = resource_id.map(|resource_id| {
            let yield_ = ResourceYield {
                resource_id,
                amount: 1,
            };
            self.deposit(yield_);
            yield_
        });

        Some(MineOutcome {
            block_pos: hit.block_pos,
            old_material_id,
            distance: hit.distance,
            yield_,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn grid_with_ore_at_origin() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 0), 1, Some(7));
        grid
    }

    #[test]
    fn dig_removes_the_block_without_depositing() {
        let mut grid = grid_with_ore_at_origin();
        let mut pawn = Pawn::default();

        let outcome = pawn
            .dig(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, MINE_REACH)
            .expect("ray should hit the placed block");

        assert_eq!(outcome.block_pos, BlockPos::new(0, 0, 0));
        assert_eq!(outcome.old_material_id, 1);
        let yielded = outcome.yield_.expect("an ore block yields");
        assert_eq!((yielded.resource_id, yielded.amount), (7, 1));
        assert!(grid.material_at(BlockPos::new(0, 0, 0)).is_none());
        assert!(
            pawn.inventory.is_empty(),
            "the caller decides where it goes"
        );
        assert!(pawn.pickups.entries().is_empty());
    }

    #[test]
    fn dig_of_a_plain_block_yields_nothing() {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 0), 1, None);
        let mut pawn = Pawn::default();

        let outcome = pawn
            .dig(&mut grid, Vec3::new(0.5, 0.5, -5.0), Vec3::Z, MINE_REACH)
            .expect("ray should hit the placed block");

        assert!(outcome.yield_.is_none());
        assert!(grid.material_at(BlockPos::new(0, 0, 0)).is_none());
    }

    #[test]
    fn mine_is_dig_plus_deposit() {
        let (origin, dir) = (Vec3::new(0.5, 0.5, -5.0), Vec3::Z);
        let mut mined_grid = grid_with_ore_at_origin();
        let mut mined = Pawn::default();
        let mut dug_grid = grid_with_ore_at_origin();
        let mut dug = Pawn::default();

        let by_mine = mined
            .mine(&mut mined_grid, origin, dir, MINE_REACH)
            .expect("mine hits the block");
        let by_dig = dug
            .dig(&mut dug_grid, origin, dir, MINE_REACH)
            .expect("dig hits the block");
        dug.deposit(by_dig.yield_.expect("an ore block yields"));

        assert_eq!(by_mine.block_pos, by_dig.block_pos);
        assert_eq!(by_mine.old_material_id, by_dig.old_material_id);
        assert_eq!(by_mine.distance, by_dig.distance);
        assert_eq!(mined.inventory.count(7), dug.inventory.count(7));
        assert_eq!(mined.pickups.entries().len(), dug.pickups.entries().len());
        assert_eq!(
            mined_grid.material_at(by_mine.block_pos),
            dug_grid.material_at(by_dig.block_pos)
        );
    }

    #[test]
    fn dig_without_a_tool_is_a_noop() {
        let mut grid = grid_with_ore_at_origin();
        let (origin, dir) = (Vec3::new(0.5, 0.5, -5.0), Vec3::Z);
        let mut pawn = Pawn::default();
        pawn.select_slot(1);

        let without = pawn.dig(&mut grid, origin, dir, MINE_REACH);
        let untouched = grid.material_at(BlockPos::new(0, 0, 0)).is_some();
        pawn.select_slot(TOOL_SLOT);
        let with = pawn.dig(&mut grid, origin, dir, MINE_REACH);

        assert!(without.is_none());
        assert!(untouched, "no tool, no removal");
        assert!(with.is_some(), "the same ray digs once the tool is out");
    }

    #[test]
    fn dig_reaches_only_as_far_as_the_reach_it_is_given() {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().place(BlockPos::new(0, 0, 12), 1, None);
        let (origin, dir) = (Vec3::new(0.5, 0.5, 0.0), Vec3::Z);
        let mut pawn = Pawn::default();

        let too_far = pawn.dig(&mut grid, origin, dir, MINE_REACH);
        let in_reach = pawn.dig(&mut grid, origin, dir, 12.5);

        assert!(too_far.is_none(), "12 m is beyond {MINE_REACH} m");
        assert!(in_reach.is_some());
    }

    #[test]
    fn the_mining_reach_is_eight_blocks() {
        assert_eq!(MINE_REACH, 8.0);
    }
}
