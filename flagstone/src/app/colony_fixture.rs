//! Test world for the colony's pawn jobs: smooth ground with real meshes and physics, the
//! pawn standing on it in the strategy view.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::Vec3;
use moho_app::{HeadlessLoop, LoopConfig};

/// The ground's blocks run `0..EXTENT` in x and z, from y `0` through [`TOP_BLOCK`].
pub(crate) const EXTENT: i32 = 24;
/// Y of the ground's top blocks; the ground surface is its upper face.
pub(crate) const TOP_BLOCK: i32 = 3;
/// Where the pawn stands, as block x and z, before it is sent anywhere.
pub(crate) const PAWN_COLUMN: [i32; 2] = [6, 8];
/// Ticks the pawn gets to settle onto the ground in first person.
const SETTLE_TICKS: u32 = 90;

pub(crate) fn headless_loop() -> HeadlessLoop<App> {
    HeadlessLoop::new(LoopConfig::new(flagstone_game::TICK_HZ))
}

/// Ticks `app` `n` times through the game's own tick.
pub(crate) fn run_ticks(app: &mut App, n: u32) {
    headless_loop().step(app, n);
}

/// A playing strategy-view app over flat ground (with a three-wide, one-block ridge across it
/// at x `10..=12` when `ridge`), its chunks meshed and the pawn settled on the ground.
pub(crate) fn colony_app(ridge: bool) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    for x in 0..EXTENT {
        for z in 0..EXTENT {
            for y in 0..=TOP_BLOCK {
                grid.mutator().place(BlockPos::new(x, y, z), 1, None);
            }
            if ridge && (10..=12).contains(&x) {
                grid.mutator()
                    .place(BlockPos::new(x, TOP_BLOCK + 1, z), 1, None);
            }
        }
    }
    remesh_all(&mut app);
    let feet = Vec3::new(
        PAWN_COLUMN[0] as f32 + 0.5,
        TOP_BLOCK as f32 + 1.0,
        PAWN_COLUMN[1] as f32 + 0.5,
    );
    let centre = feet + Vec3::Y * flagstone_game::selection::PAWN_HALF_EXTENTS.y;
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app.physics.spawn_player(centre + Vec3::Y * 0.05);
    app.simulation.set_camera_mode(CameraMode::FirstPerson);
    run_ticks(&mut app, SETTLE_TICKS);
    app.simulation.set_camera_mode(CameraMode::Isometric);
    app
}

fn remesh_all(app: &mut App) {
    let grid = app.light_system.as_ref().expect("light system").grid();
    let chunks: Vec<VoxelChunk> = grid
        .chunk_positions()
        .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
        .collect();
    for chunk in chunks {
        insert_chunk(app, chunk);
    }
}

/// Puts a block on the ground at `pos` (carrying `resource`) and marks it for mining.
pub(crate) fn mark_block(app: &mut App, pos: [i32; 3], resource: Option<u32>) {
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .place(BlockPos::new(pos[0], pos[1], pos[2]), 1, resource);
    remesh_all(app);
    app.colony.marks.toggle(pos);
}

pub(crate) fn is_solid(app: &App, pos: [i32; 3]) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(BlockPos::new(pos[0], pos[1], pos[2]))
}

/// The pawn's physics character as the world holds it.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

/// Ticks until the block at `pos` is gone, at most `max_ticks`; the tick count it took, or
/// `None` when it was still there. Calls `each` with the app after every tick.
pub(crate) fn run_until_removed(
    app: &mut App,
    pos: [i32; 3],
    max_ticks: u32,
    mut each: impl FnMut(&App),
) -> Option<u32> {
    let mut sim = headless_loop();
    for tick in 1..=max_ticks {
        sim.step(app, 1);
        each(app);
        if !is_solid(app, pos) {
            return Some(tick);
        }
    }
    None
}
