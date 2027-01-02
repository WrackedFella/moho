//! Tests that build the shipped arena the way the binary does.

use moho_input::bindings::ActionBindings;

use super::test_fixtures::{SettingsRenderer, draw_frame};
use super::*;
use crate::test_support::{mag, rifle_from, test_config};

#[test]
fn the_shipped_arena_mirrors_then_water_reach_the_renderer() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
    let (level, markers) = crate::arena::load(&path).expect("the shipped arena loads");
    let arena = Arc::new(
        crate::arena::Arena::from_level(&level, &markers, Vec::new())
            .expect("the shipped arena builds"),
    );
    assert!(
        !arena.mirrors.is_empty(),
        "the shipped arena declares a mirror"
    );
    assert!(!arena.water.is_empty(), "the shipped arena declares a pool");
    let mode = ArenaMode::without_waves(
        Arc::clone(&arena),
        test_config(rifle_from(mag(30, 5)), vec![]),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_named_arena(
        arena.meshes.clone(),
        &arena.material_names,
        &arena.dummy_spawns,
        &arena.mirrors,
        &arena.water,
    );
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    let declared: Vec<_> = arena.mirrors.iter().chain(&arena.water).copied().collect();
    assert_eq!(
        renderer.planes.last(),
        Some(&declared),
        "the frame hands the arena's mirrors then its water to the renderer, the i-th under plane id i"
    );
}
