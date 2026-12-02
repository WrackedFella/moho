//! A strategy-view world for the tests of the colony's pawn: a flat floor of blocks with the
//! pawn standing on it, the physics and meshes real, the app ticked headlessly.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::TICK_HZ;
use flagstone_game::controller::CameraMode;
use flagstone_game::raycast::raycast_surface;
use flagstone_game::selection::PAWN_HALF_EXTENTS;
use flagstone_voxel::{VoxelChunk, VoxelGrid};
use glam::{IVec3, Vec3};
use moho_app::{HeadlessLoop, LoopConfig};

/// The `y` of the floor's top row of blocks; the pawn's feet stand in the cells above it.
pub(crate) const FLOOR_TOP: i32 = 3;
/// The block column the pawn starts in, and the row of columns it walks along.
pub(crate) const START_X: i32 = 2;
pub(crate) const ROW_Z: i32 = 8;
/// A resource id for ore blocks.
pub(crate) const ORE: u32 = 1;
/// Ticks, fifteen seconds' worth, that a pawn is given to walk and dig.
pub(crate) const DIG_TICKS: u32 = 900;

/// A playing strategy view over blocks `x` in `0..32`, `y` in `0..=FLOOR_TOP`, `z` in `0..16`,
/// changed by `edit` before the world is meshed, with the pawn standing on the floor in column
/// `START_X`, row `ROW_Z`.
pub(crate) fn colony_world(edit: impl FnOnce(&mut VoxelGrid)) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(31, FLOOR_TOP, 15), 0);
    edit(grid);
    let chunks: Vec<VoxelChunk> = (0..2)
        .map(|x| VoxelChunk::from_grid_lod(grid, IVec3::new(x, 0, 0), 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    let surface = raycast_surface(
        grid_of(&app),
        Vec3::new(START_X as f32 + 0.5, 30.0, ROW_Z as f32 + 0.5),
        Vec3::NEG_Y,
        100.0,
    )
    .expect("the floor is under the pawn")
    .position;
    let centre = surface + Vec3::Y * PAWN_HALF_EXTENTS.y;
    app.physics.spawn_player(centre);
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app
}

pub(crate) fn grid_of(app: &App) -> &VoxelGrid {
    app.light_system
        .as_ref()
        .expect("App starts with a light system")
        .grid()
}

/// The pawn's character as the physics holds it.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(app.physics.player.expect("the pawn was spawned"))
        .expect("the pawn exists")
}

/// Ticks `app` until `done` holds, at most `limit` times; the number of ticks it took, or
/// `None` if it never held.
pub(crate) fn run_until(app: &mut App, limit: u32, done: impl Fn(&App) -> bool) -> Option<u32> {
    let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
    for tick in 1..=limit {
        sim.step(app, 1);
        if done(app) {
            return Some(tick);
        }
    }
    None
}

pub(crate) fn run_ticks(app: &mut App, ticks: u32) {
    HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ)).step(app, ticks);
}
