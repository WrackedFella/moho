//! A meshed, colliding strategy world for tests where the pawn works on its own.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::TICK_HZ;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk, VoxelGrid};
use glam::{IVec3, Vec3};
use moho_app::{HeadlessLoop, LoopConfig};

/// Height of the ground's top face: its blocks fill `y = 0..=9`.
pub(crate) const GROUND_TOP: i32 = 10;

/// Where the pawn's capsule centre starts: on the ground, 4 m west of the block at x = 8.
pub(crate) const PAWN_START: Vec3 = Vec3::new(4.5, GROUND_TOP as f32 + 1.2, 8.5);

/// Smooth ground over blocks `x 0..32`, `y 0..10`, `z 0..16`, changed by `edit` before it is
/// meshed, with the pawn on it in the strategy view and nothing marked.
pub(crate) fn dig_world(edit: impl FnOnce(&mut VoxelGrid)) -> App {
    let mut app = App::headless();
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(31, GROUND_TOP - 1, 15), 0);
    edit(grid);
    let chunks: Vec<VoxelChunk> = (0..2)
        .map(|x| VoxelChunk::from_grid_lod(grid, IVec3::new(x, 0, 0), 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    app.simulation.set_position_yaw_pitch(PAWN_START, 0.0, 0.0);
    app.physics.spawn_player(PAWN_START);
    app
}

/// Marks `block` for mining.
pub(crate) fn mark(app: &mut App, block: BlockPos) {
    app.colony.marks.toggle(block.to_array());
}

pub(crate) fn is_marked(app: &App, block: BlockPos) -> bool {
    app.colony.marks.contains(block.to_array())
}

pub(crate) fn is_solid(app: &App, block: BlockPos) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(block)
}

/// The pawn's body as the physics world has it.
pub(crate) fn body(app: &App) -> moho_physics::CharacterState {
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(app.physics.player.expect("the pawn has a body"))
        .expect("the pawn's body resolves")
}

/// A loop that runs the app's ticks one at a time.
pub(crate) fn ticker() -> HeadlessLoop<App> {
    HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ))
}

/// Ticks until `done` holds, after at most `max_ticks`; returns the ticks it took, or `None`.
pub(crate) fn run_until(
    app: &mut App,
    sim: &mut HeadlessLoop<App>,
    max_ticks: u32,
    done: impl Fn(&App) -> bool,
) -> Option<u32> {
    for tick in 1..=max_ticks {
        sim.step(app, 1);
        if done(app) {
            return Some(tick);
        }
    }
    None
}
