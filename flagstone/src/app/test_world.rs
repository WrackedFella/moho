//! A strategy-view world for tests that watch the colony's pawn work: smooth ground with a
//! pawn standing on it, the real grid, meshes and physics.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk, VoxelGrid};
use glam::{IVec3, Vec3};
use moho_app::{HeadlessLoop, LoopConfig};

/// Ground blocks span x and z `0..SIDE` and y `0..=3`, so the walking surface is y = 4.
const SIDE: i32 = 32;

/// The height of the capsule centre over the feet.
pub(crate) const EYE_HEIGHT: f32 = 1.15;

/// Where the pawn's feet rest at the start: cell (6, 4, 8), just above the surface.
pub(crate) fn pawn_feet() -> Vec3 {
    Vec3::new(6.5, 4.05, 8.5)
}

/// A playing strategy view over flat smooth ground with the pawn at `pawn_feet`. `shape`
/// edits the ground's blocks before they are meshed.
pub(crate) fn strategy_world(shape: impl FnOnce(&mut VoxelGrid)) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(SIDE - 1, 3, SIDE - 1), 0);
    shape(grid);
    let chunks: Vec<VoxelChunk> = (0..SIDE / 16)
        .flat_map(|x| (0..SIDE / 16).map(move |z| IVec3::new(x, 0, z)))
        .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    let centre = pawn_feet() + Vec3::Y * EYE_HEIGHT;
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app.physics.spawn_player(centre);
    app
}

/// Marks `pos` for mining.
pub(crate) fn mark(app: &mut App, pos: BlockPos) {
    app.colony.marks.toggle(pos.to_array());
}

pub(crate) fn is_solid(app: &App, pos: BlockPos) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(pos)
}

/// The pawn's body as physics has it.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(app.physics.player.expect("the pawn was spawned"))
        .expect("the pawn exists")
}

/// Runs `n` ticks of the game.
pub(crate) fn run(app: &mut App, n: u32) {
    HeadlessLoop::<App>::new(LoopConfig::new(flagstone_game::TICK_HZ)).step(app, n);
}

/// Runs ticks one at a time until `done` holds after one, or `max_ticks` have run; the number
/// of ticks run when `done` held.
pub(crate) fn run_until(app: &mut App, max_ticks: u32, done: impl Fn(&App) -> bool) -> Option<u32> {
    let mut game = HeadlessLoop::<App>::new(LoopConfig::new(flagstone_game::TICK_HZ));
    (1..=max_ticks).find(|_| {
        game.step(app, 1);
        done(app)
    })
}
