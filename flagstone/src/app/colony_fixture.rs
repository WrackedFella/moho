//! A test world for the colony: smooth ground in the strategy view with the pawn standing on
//! it and one block marked for mining.

use crate::App;
use crate::game_state::GameState;
use flagstone_game::TICK_HZ;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::{IVec3, Vec3};

/// Ground blocks fill x and z in `0..SIZE`, y in `0..=GROUND_TOP`.
const SIZE: i32 = 32;
pub(crate) const GROUND_TOP: i32 = 3;
/// The pawn's capsule is 2.3 m tall; its centre is this far above its feet.
pub(crate) const BODY_HALF_HEIGHT: f32 = 1.15;
/// The pawn starts on the ground, 4 m west of [`NEAR_BLOCK`].
pub(crate) const SPAWN_FEET: Vec3 = Vec3::new(8.5, GROUND_TOP as f32 + 1.0, 16.5);
/// A ground block 4 m from the pawn.
pub(crate) const NEAR_BLOCK: [i32; 3] = [12, GROUND_TOP, 16];
/// A ground block 16 m from the pawn.
pub(crate) const FAR_BLOCK: [i32; 3] = [24, GROUND_TOP, 16];
/// The resource an ore block carries.
pub(crate) const ORE: u32 = 7;

/// The columns of the one-block rise between the pawn and [`FAR_BLOCK`], across all of z.
const RISE_COLUMNS: std::ops::RangeInclusive<i32> = 12..=14;

fn pos(block: [i32; 3]) -> BlockPos {
    BlockPos::from_array(block)
}

/// The strategy view over the ground, playing, with the pawn standing at `SPAWN_FEET` and
/// `block` (of `resource`) marked. With `rise`, a one-block plateau three columns wide spans the
/// ground between the pawn and [`FAR_BLOCK`].
pub(crate) fn colony_app(rise: bool, block: [i32; 3], resource: Option<u32>) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator().fill_region(
        BlockPos::ZERO,
        BlockPos::new(SIZE - 1, GROUND_TOP, SIZE - 1),
        1,
    );
    if rise {
        grid.mutator().fill_region(
            BlockPos::new(*RISE_COLUMNS.start(), GROUND_TOP + 1, 0),
            BlockPos::new(*RISE_COLUMNS.end(), GROUND_TOP + 1, SIZE - 1),
            1,
        );
    }
    grid.mutator().place(pos(block), 1, resource);
    let chunks: Vec<VoxelChunk> = (0..SIZE / 16)
        .flat_map(|x| (0..SIZE / 16).map(move |z| IVec3::new(x, 0, z)))
        .map(|chunk_pos| VoxelChunk::from_grid_lod(grid, chunk_pos, 0))
        .collect();
    for chunk in chunks {
        crate::app::world_geometry::insert_chunk(&mut app, chunk);
    }
    let centre = SPAWN_FEET + Vec3::Y * BODY_HALF_HEIGHT;
    app.physics.spawn_player(centre);
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app.colony.marks.toggle(block);
    app
}

/// Runs `ticks` ticks of the game.
pub(crate) fn run(app: &mut App, ticks: u32) {
    moho_app::HeadlessLoop::<App>::new(moho_app::LoopConfig::new(TICK_HZ)).step(app, ticks);
}

/// The pawn's body as the physics world has it.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

/// Where the pawn's feet are.
pub(crate) fn feet(app: &App) -> Vec3 {
    pawn_state(app).position - Vec3::Y * BODY_HALF_HEIGHT
}

/// Whether the grid still has a block at `block`.
pub(crate) fn is_solid(app: &App, block: [i32; 3]) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(pos(block))
}

/// The middle of `block`.
pub(crate) fn centre_of(block: [i32; 3]) -> Vec3 {
    pos(block).as_vec3() + Vec3::splat(0.5)
}
