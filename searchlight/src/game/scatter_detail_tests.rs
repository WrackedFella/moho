//! The Graphics page's Scatter detail row, from the menu to the pieces the next frame draws.

use glam::Vec3;
use moho_app::GameClock;
use moho_core::content::{ContentRoots, Definitions, load_kind};
use moho_core::prefs::Prefs;
use moho_input::bindings::ActionBindings;
use moho_level::ScatterRule;
use moho_physics::CharacterCommand;
use moho_ui_shell::EngineSetting;

use super::test_fixtures::{
    choose_page, focus_apply, focus_engine_row, press_keys, staged_settings, tick_with,
};
use super::*;
use crate::arena::Arena;
use crate::test_support::{mag, placeholder_assets, rifle_from, test_config};
use crate::{assets_root, content_root};

const FIXTURE: &str = "scatter_field.glb";

fn shipped_rules() -> Definitions<ScatterRule> {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    load_kind::<ScatterRule>(&roots, "scatter").expect("the shipped scatter rules load")
}

fn fixture_arena() -> Arc<Arena> {
    let (level, markers) = crate::arena::load(&assets_root().join(FIXTURE))
        .unwrap_or_else(|error| panic!("{FIXTURE}: {error}"));
    Arc::new(Arena::from_level(&level, &markers).expect("the fixture level builds"))
}

/// A playing game on the fixture level with its scatter drawn and the default prefs saved
/// under `dir`.
fn scattered_game(arena: &Arc<Arena>, dir: &tempfile::TempDir) -> SearchlightGame {
    let mode = ArenaMode::without_waves(
        Arc::clone(arena),
        test_config(rifle_from(mag(30, 30)), vec![]),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_named_arena(
            arena.meshes.clone(),
            &arena.material_names,
            &arena.dummy_spawns,
            &arena.mirrors,
            &arena.water,
        )
        .with_scatter(&shipped_rules(), arena, &placeholder_assets())
        .expect("the fixture's scatter pieces load")
        .with_debug_settings(DebugSettings::new(
            Prefs::default(),
            dir.path().join("searchlight.ini"),
        ))
}

/// Counts the pieces each frame submits for drawing; the rest is ignored.
#[derive(Default)]
struct PieceCounter {
    next_handle: u32,
    next_set: u32,
    pieces_this_frame: u32,
}

impl RendererBackend for PieceCounter {
    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn register_indexed_mesh(
        &mut self,
        _vertices: &[[f32; 3]],
        _normals: &[[f32; 3]],
        _ao: &[f32],
        _geometry_type: &[u32],
        _light_level: &[f32],
        _block_light_rgb: &[[f32; 3]],
        _sky_exposed: &[f32],
        _material: &[u32],
        _indices: &[u32],
    ) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn unregister_mesh(&mut self, _mesh: u32) {}
    fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
        self.pieces_this_frame = 0;
        Ok(())
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
    fn submit_frame(&mut self) {}
    fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
    fn update_lighting(&mut self, _lighting: LightingGpu) {}
    fn add_point_light(&mut self, _p: Vec3, _c: Vec3, _intensity: f32, _range: f32) -> u32 {
        0
    }
    fn remove_light(&mut self, _id: u32) -> bool {
        true
    }
    fn set_light_position(&mut self, _id: u32, _position: Vec3) {}
    fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
    fn set_shadow_quality(&mut self, quality: u8) -> u8 {
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
    fn register_instances(&mut self, _instances: &[InstanceGpu]) -> u32 {
        self.next_set += 1;
        self.next_set
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, _set: u32, range: std::ops::Range<u32>) {
        self.pieces_this_frame += range.end - range.start;
    }
}

/// What the row did: the value it staged and the pieces drawn two frames after Apply.
struct Outcome {
    staged: u32,
    saved: u32,
    pieces: u32,
}

/// Looks down at the grass, pauses, opens Graphics, presses `keys` on the Scatter detail row (none
/// leaves it alone), applies and draws two frames.
fn through_the_graphics_page(arena: &Arc<Arena>, keys: &[Key]) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let mut game = scattered_game(arena, &dir);
    let mut clock = GameClock::default();
    let look_down = SearchlightCommand {
        movement: CharacterCommand {
            pitch_delta: -0.3,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &look_down);
    let mut ctx = EventContext::new(&clock, None, None);
    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    press_keys(&mut game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
    choose_page(&mut game, &mut ctx, "Graphics");
    if !keys.is_empty() {
        focus_engine_row(&game, EngineSetting::ScatterDetail);
        press_keys(&mut game, &mut ctx, keys);
    }
    let staged = staged_settings(&game).scatter_quality;
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    let saved = game
        .debug_settings
        .as_ref()
        .expect("the game holds debug settings")
        .prefs()
        .scatter_quality();
    let mut renderer = PieceCounter::default();
    for _ in 0..2 {
        let backend: &mut dyn RendererBackend = &mut renderer;
        let mut frame = FrameContext::new(test_fixtures::TICK, &clock, Some(backend), None);
        game.frame(&mut frame, test_fixtures::ALPHA);
    }
    Outcome {
        staged,
        saved,
        pieces: renderer.pieces_this_frame,
    }
}

#[test]
fn the_graphics_page_row_sets_scatter_detail() {
    let arena = fixture_arena();

    let untouched = through_the_graphics_page(&arena, &[]);
    assert!(untouched.pieces > 0, "the view at High shows no scatter");
    let low = through_the_graphics_page(&arena, &[Key::ArrowLeft, Key::ArrowLeft]);
    let ultra = through_the_graphics_page(&arena, &[Key::ArrowRight]);

    assert_eq!(
        (untouched.staged, low.staged, ultra.staged),
        (3, 1, 4),
        "the row stages High, Low and Ultra"
    );
    assert_eq!((untouched.saved, low.saved, ultra.saved), (3, 1, 4));
    assert!(low.pieces > 0, "Low draws no scatter at all");
    assert!(
        low.pieces < untouched.pieces,
        "Low draws {} pieces, High {}",
        low.pieces,
        untouched.pieces
    );
    assert!(
        untouched.pieces < ultra.pieces,
        "High draws {} pieces, Ultra {}",
        untouched.pieces,
        ultra.pieces
    );
}
