//! A strategy-view world for the tests of a pawn digging marked blocks: smooth ground the
//! pawn can walk on, with its meshes in the physics world, and the pawn standing on it.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::{IVec3, Vec3};

/// The highest ground block; the walkable surface is its top face, at `GROUND_TOP + 1`.
pub(crate) const GROUND_TOP: i32 = 7;

/// Where the pawn's feet start, over the ground at its west end.
pub(crate) const PAWN_START_FEET: Vec3 = Vec3::new(4.5, GROUND_TOP as f32 + 1.05, 8.5);

/// Half the capsule's height: the capsule centre is this far above the feet.
pub(crate) const CENTRE_ABOVE_FEET: f32 = 1.15;

/// Ground over x `0..32`, z `0..16` up to [`GROUND_TOP`]; with `rise`, one block higher from
/// x = 14 east. Each `(position, resource)` in `marked` is a block of that resource, or a plain
/// one, with a mining mark on it. The app is playing in the strategy view, the pawn standing
/// at [`PAWN_START_FEET`] facing +Z.
pub(crate) fn dig_world(rise: bool, marked: &[([i32; 3], Option<u32>)]) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(31, GROUND_TOP, 15), 1);
    if rise {
        grid.mutator().fill_region(
            IVec3::new(14, GROUND_TOP + 1, 0),
            IVec3::new(31, GROUND_TOP + 1, 15),
            1,
        );
    }
    for &([x, y, z], resource) in marked {
        grid.mutator().place(BlockPos::new(x, y, z), 1, resource);
    }
    let chunks: Vec<VoxelChunk> = (0..2)
        .map(|x| VoxelChunk::from_grid_lod(grid, IVec3::new(x, 0, 0), 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    for &(pos, _) in marked {
        app.colony.marks.toggle(pos);
    }
    let centre = PAWN_START_FEET + Vec3::Y * CENTRE_ABOVE_FEET;
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app.physics.spawn_player(centre);
    // The physics world sees the new colliders only after a step.
    app.physics.step(1.0 / flagstone_game::TICK_HZ as f32);
    app
}

/// Runs `ticks` whole ticks of the game loop.
pub(crate) fn tick(app: &mut App, ticks: u32) {
    moho_app::HeadlessLoop::<App>::new(moho_app::LoopConfig::new(flagstone_game::TICK_HZ))
        .step(app, ticks);
}

/// The pawn's body in the physics world.
pub(crate) fn pawn_body(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

/// The point under the pawn's capsule centre where its feet are.
pub(crate) fn pawn_feet(app: &App) -> Vec3 {
    pawn_body(app).position - Vec3::Y * CENTRE_ABOVE_FEET
}

pub(crate) fn block_is_solid(app: &App, pos: [i32; 3]) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(BlockPos::new(pos[0], pos[1], pos[2]))
}

/// The mining marks, in key order.
pub(crate) fn marked(app: &App) -> Vec<[i32; 3]> {
    app.colony.marks.iter().map(|(pos, _)| pos).collect()
}

/// Ticks until the block at `pos` is gone, at most `limit`; the tick it went on, if it did.
pub(crate) fn tick_until_dug(app: &mut App, pos: [i32; 3], limit: u32) -> Option<u32> {
    (1..=limit).find(|_| {
        tick(app, 1);
        !block_is_solid(app, pos)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The walking feel the strategy line moves its pawn with.
    const WALKING: moho_physics::MoveSettings = moho_physics::MoveSettings {
        max_speed: 4.0,
        ground_accel: 360.0,
        friction: 60.0,
        stop_speed: 1.0,
        air_accel: 360.0,
        air_speed_cap: 4.0,
        gravity: None,
        jump_speed: 8.0,
        max_velocity: 90.0,
        autohop: true,
        crouch_ticks: 0,
        prone_ticks: 0,
        lean_ticks: 0,
    };

    #[test]
    fn a_body_walking_east_climbs_the_rise_and_stays_on_the_ground() {
        let mut app = dig_world(true, &[]);
        let turn_east = moho_physics::CharacterCommand {
            yaw_delta: std::f32::consts::FRAC_PI_2,
            ..moho_physics::CharacterCommand::default()
        };
        let walk = moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        };
        let dt = 1.0 / flagstone_game::TICK_HZ as f32;
        app.physics.move_character(&turn_east, &WALKING, dt);
        app.physics.step(dt);
        let mut airborne = Vec::new();

        for tick_number in 0..300 {
            let state = app
                .physics
                .move_character(&walk, &WALKING, dt)
                .expect("the pawn is spawned");
            app.physics.step(dt);
            if tick_number > 0 && !state.grounded {
                airborne.push((tick_number, state.position));
            }
        }

        let feet = pawn_feet(&app);
        assert!(
            feet.y > GROUND_TOP as f32 + 1.9,
            "the body stands on the rise, feet at {feet}"
        );
        assert!(feet.x > 20.0, "and kept walking east, feet at {feet}");
        assert!(airborne.is_empty(), "left the ground: {airborne:?}");
    }
}
