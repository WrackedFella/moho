//! A strategy-view world for the tests of the pawn's own job: flat ground with the real chunk
//! meshes and colliders, and the pawn standing on it.

use crate::App;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_game::selection::PAWN_HALF_EXTENTS;
use flagstone_voxel::{BlockPos, VoxelChunk, VoxelGrid};
use glam::{IVec3, Vec3};
use moho_app::{HeadlessLoop, LoopConfig};

/// The height of the ground's top face: pawns stand in the cells at this `y`.
pub(crate) const GROUND_TOP: i32 = 4;

/// The cell the pawn starts in.
pub(crate) const START_CELL: BlockPos = BlockPos::new(8, GROUND_TOP, 8);

/// The most ticks a test lets the pawn work for: ten seconds.
pub(crate) const PATIENCE: u32 = 600;

/// A playing strategy-view app over ground of blocks at `y` in `0..GROUND_TOP` for `x, z` in
/// `0..32`, changed by `edit`, with the pawn idle at `START_CELL` facing +Z.
pub(crate) fn strategy_app(edit: impl FnOnce(&mut VoxelGrid)) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(31, GROUND_TOP - 1, 31), 1);
    edit(grid);
    let chunks: Vec<VoxelChunk> = (0..2)
        .flat_map(|x| (0..2).map(move |z| IVec3::new(x, 0, z)))
        .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
        .collect();
    for chunk in chunks {
        crate::app::world_geometry::insert_chunk(&mut app, chunk);
    }
    let feet = Vec3::new(
        START_CELL.x as f32 + 0.5,
        GROUND_TOP as f32,
        START_CELL.z as f32 + 0.5,
    );
    let centre = feet + Vec3::Y * (PAWN_HALF_EXTENTS.y + 0.05);
    app.physics.spawn_player(centre);
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app
}

/// Runs `n` ticks of the game loop.
pub(crate) fn tick(app: &mut App, n: u32) {
    HeadlessLoop::<App>::new(LoopConfig::new(flagstone_game::TICK_HZ)).step(app, n);
}

/// The pawn's body in the physics world.
pub(crate) fn body(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

pub(crate) fn is_solid(app: &App, block: BlockPos) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(block)
}

/// Ticks the game until `block` is no longer solid, up to `PATIENCE`; the ticks it took.
pub(crate) fn ticks_until_gone(app: &mut App, block: BlockPos) -> Option<u32> {
    for ticks in 1..=PATIENCE {
        tick(app, 1);
        if !is_solid(app, block) {
            return Some(ticks);
        }
    }
    None
}

/// An app with one block on the ground at `block`, ore of `resource` or plain, marked for mining.
pub(crate) fn app_with_marked_block(block: BlockPos, resource: Option<u32>) -> App {
    let mut app = strategy_app(|grid| grid.mutator().place(block, 1, resource));
    app.colony.marks.toggle(block.to_array());
    app
}

#[test]
fn the_fixture_ground_holds_the_pawn_in_its_start_cell() {
    let mut app = strategy_app(|_| {});
    app.simulation.set_camera_mode(CameraMode::FirstPerson);

    tick(&mut app, 60);

    let state = body(&app);
    let feet = state.position - Vec3::Y * PAWN_HALF_EXTENTS.y;
    assert!(state.grounded, "{state:?}");
    assert_eq!(feet.floor().as_ivec3(), START_CELL, "feet at {feet}");
}
