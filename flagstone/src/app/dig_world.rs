//! Test fixtures for the pawn-job tests: smooth ground meshed into the physics world, the
//! pawn standing on it in the strategy view.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::{IVec3, Vec3};

/// The highest ground block; the ground's surface is at `GROUND_TOP + 1`.
const GROUND_TOP: i32 = 19;

/// The capsule centre's height above the feet.
const CENTRE_HEIGHT: f32 = 1.15;

/// Where the pawn's feet start, on the ground.
pub(crate) const PAWN_FEET: Vec3 = Vec3::new(8.5, GROUND_TOP as f32 + 1.0, 8.5);

/// Smooth ground over blocks x `0..32`, y `0..=19`, z `0..16`, meshed into the physics
/// world, with the pawn standing at [`PAWN_FEET`] in a playing strategy view, and the
/// block to dig, which carries `resource`: 4 m east of the pawn on the flat ground, or
/// 10 m east, out of the mining reach from the start, behind a one-block rise (blocks x `10..=12`, all z) when `rise` is set. Nothing
/// is marked.
pub(crate) fn dig_world(rise: bool, resource: Option<u32>) -> (App, BlockPos) {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let block = BlockPos::new(if rise { 18 } else { 12 }, GROUND_TOP, 8);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(31, GROUND_TOP, 15), 0);
    if rise {
        grid.mutator().fill_region(
            IVec3::new(10, GROUND_TOP + 1, 0),
            IVec3::new(12, GROUND_TOP + 1, 15),
            0,
        );
    }
    grid.mutator().place(block, 0, resource);
    let chunks: Vec<VoxelChunk> = (0..2)
        .flat_map(|x| (0..2).map(move |y| IVec3::new(x, y, 0)))
        .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    let centre = PAWN_FEET + Vec3::Y * CENTRE_HEIGHT;
    app.physics.spawn_player(centre);
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    (app, block)
}

/// The pawn's character after the latest tick.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    let player = app.physics.player.expect("the fixture spawns the pawn");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(player)
        .expect("the pawn's character resolves")
}

/// Whether the block at `block` is still in the grid.
pub(crate) fn is_solid(app: &App, block: BlockPos) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(block)
}

/// Runs whole ticks of the game loop, one at a time, until `done` holds for the app or
/// `max_ticks` have run. Returns how many ticks ran when `done` held, `None` when it never did.
pub(crate) fn run_until(
    app: &mut App,
    max_ticks: u32,
    mut done: impl FnMut(&App) -> bool,
) -> Option<u32> {
    let mut game_loop =
        moho_app::HeadlessLoop::new(moho_app::LoopConfig::new(flagstone_game::TICK_HZ));
    for tick in 1..=max_ticks {
        game_loop.step(app, 1);
        if done(app) {
            return Some(tick);
        }
    }
    None
}

/// Runs `ticks` whole ticks of the game loop.
pub(crate) fn run(app: &mut App, ticks: u32) {
    moho_app::HeadlessLoop::new(moho_app::LoopConfig::new(flagstone_game::TICK_HZ))
        .step(app, ticks);
}
