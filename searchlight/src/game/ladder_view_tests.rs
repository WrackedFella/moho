//! What the game draws of a player on a ladder: no body or weapon in first person, the body
//! without the gun in the observer view, no weapon panel rows, no crosshair bars and no aim
//! zoom; the damage edges stay.
//!
//! The ladder stands against a tower whose front face is the plane z = 5; the player starts at
//! its foot, looking at the rungs, and gets on with a use press.

use moho_app::GameClock;
use moho_input::bindings::ActionBindings;

use super::test_fixtures::*;
use super::*;
use crate::ladder::Ladder;
use crate::test_support::{arena_with, mag, rifle_from, test_config, with_ladders};

const AT_BOTTOM: Vec3 = Vec3::new(0.0, 0.0, 3.9);
/// Ticks getting on takes at most, with room to spare.
const GET_ON_TICKS: usize = 180;
const ROW_PREFIXES: [&str; 6] = [
    "Weapon: ",
    "Stage: ",
    "Magazine: ",
    "Rounds: ",
    "Chamber: ",
    "Next: ",
];

fn ladder_arena() -> Arc<crate::arena::Arena> {
    let tower = (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, 4.0, 9.0));
    let ladder = Ladder::new(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 4.0).expect("a level ladder");
    with_ladders(arena_with(&[tower], AT_BOTTOM, &[], &[]), &[ladder])
}

fn mode() -> ArenaMode {
    ArenaMode::without_waves(ladder_arena(), test_config(rifle_from(mag(30, 5)), vec![]))
}

/// A game at the foot of the ladder with no body staged.
fn plain_game() -> SearchlightGame {
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode(), ActionMap::new(bindings, 1.0))
}

/// A game at the foot of the ladder drawing the player's body and rifle.
fn held_ladder_game() -> (SearchlightGame, crate::fp_body::HeldModels) {
    let models = held_models();
    let mode = mode().with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    (game, models)
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

/// Lets the player land and stand still at the foot of the ladder.
fn settle(game: &mut SearchlightGame, clock: &mut GameClock) {
    for _ in 0..90 {
        tick_with(game, clock, &idle());
    }
    assert!(game.sim().player().grounded, "{:?}", game.sim().player());
}

/// Presses use at the foot of the ladder and lets the getting on finish.
fn get_on(game: &mut SearchlightGame, clock: &mut GameClock) {
    let press = SearchlightCommand {
        use_pressed: true,
        ..idle()
    };
    tick_with(game, clock, &press);
    for _ in 0..GET_ON_TICKS {
        tick_with(game, clock, &idle());
    }
    assert_eq!(game.sim().on_ladder(), Some(0), "the player is not on it");
}

/// A settled game, on the ladder when `climbing`, otherwise on the floor beside it.
fn settled_game(held: bool, climbing: bool) -> (SearchlightGame, crate::fp_body::HeldModels) {
    let (mut game, models) = if held {
        held_ladder_game()
    } else {
        (plain_game(), held_models())
    };
    let mut clock = GameClock::default();
    settle(&mut game, &mut clock);
    if climbing {
        get_on(&mut game, &mut clock);
    }
    (game, models)
}

fn at_identity(instance: &InstanceGpu) -> bool {
    instance.model == Mat4::IDENTITY.to_cols_array_2d()
}

/// How many meshes the last frame placed away from the origin: the rifle and its magazine.
fn guns_placed(renderer: &HeldRenderer) -> usize {
    renderer
        .placed
        .iter()
        .filter(|instance| !at_identity(instance))
        .count()
}

fn skinned_meshes_of(model: &moho_level::Model) -> usize {
    model
        .meshes()
        .iter()
        .filter(|mesh| mesh.skin.is_some())
        .count()
}

fn texts_in(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts_in(shape, out)),
        _ => {}
    }
}

/// The weapon panel's rows after a frame at 1920x1080, top to bottom.
fn panel_rows(game: &mut SearchlightGame) -> Vec<String> {
    draw_frame(game, &mut SettingsRenderer::default());
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        )),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| game.stage.shell().paint(ui.ctx()));
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        texts_in(&clipped.shape, &mut texts);
    }
    output.textures_delta.clear();
    texts
        .into_iter()
        .filter(|text| ROW_PREFIXES.iter().any(|prefix| text.starts_with(prefix)))
        .collect()
}

fn panel_on(game: &mut SearchlightGame) {
    type_into_console(game, "weaponpanel");
    game.command();
}

/// The number of vertices the crosshair layer draws for an 800 x 600 frame: four for each bar
/// and each lit damage edge.
fn crosshair_vertices(game: &SearchlightGame) -> usize {
    let mut crosshair = game
        .stage
        .crosshair
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    crosshair.ui_frame([800, 600]).expect("a frame").meshes[0]
        .vertices
        .len()
}

#[test]
fn a_ladder_hides_the_weapon_its_panel_rows_and_the_crosshair() {
    let (mut floor, models) = settled_game(true, false);
    let (mut ladder, _) = settled_game(true, true);
    for game in [&mut floor, &mut ladder] {
        panel_on(game);
        game.stage.show_hit_edge(hud::Edge::Front);
    }
    let (mut on_floor, mut on_ladder) = (HeldRenderer::default(), HeldRenderer::default());

    held_frame(&mut floor, &mut on_floor, 1.0);
    held_frame(&mut ladder, &mut on_ladder, 1.0);

    assert_eq!(
        on_floor.skinned.len(),
        skinned_meshes_of(&models.body),
        "on the floor the first-person body is drawn"
    );
    assert!(
        guns_placed(&on_floor) > 0,
        "on the floor the rifle is drawn"
    );
    assert!(
        !panel_rows(&mut floor).is_empty(),
        "on the floor the panel shows rows"
    );
    assert_eq!(
        crosshair_vertices(&floor),
        4 + 16,
        "on the floor the bars and the edge show"
    );
    assert_eq!(
        panel_rows(&mut ladder),
        Vec::<String>::new(),
        "the panel shows rows on the ladder"
    );
    assert_eq!(
        crosshair_vertices(&ladder),
        4,
        "the edge stays and the bars go on the ladder"
    );
    assert_eq!(on_ladder.skinned.len(), 0, "a body is drawn on the ladder");
    assert_eq!(guns_placed(&on_ladder), 0, "a gun is drawn on the ladder");
}

/// Runs the console's observer command: the camera orbits behind the player.
fn run_observer(game: &mut SearchlightGame) {
    type_into_console(game, "observer");
    game.command();
}

#[test]
fn the_observer_view_keeps_the_body_without_the_gun() {
    let (mut floor, models) = settled_game(true, false);
    let (mut ladder, _) = settled_game(true, true);
    run_observer(&mut floor);
    run_observer(&mut ladder);
    let (mut on_floor, mut on_ladder) = (HeldRenderer::default(), HeldRenderer::default());

    held_frame(&mut floor, &mut on_floor, 1.0);
    held_frame(&mut ladder, &mut on_ladder, 1.0);

    let body = skinned_meshes_of(&models.full_body);
    assert!(body > 0, "the full body has skinned meshes");
    assert_eq!(
        on_floor.skinned.len(),
        body,
        "on the floor the body is drawn"
    );
    assert!(
        guns_placed(&on_floor) > 0,
        "on the floor the rifle is drawn"
    );
    assert_eq!(
        on_ladder.skinned.len(),
        body,
        "the body is drawn on the ladder"
    );
    assert_eq!(guns_placed(&on_ladder), 0, "a gun is drawn on the ladder");
}

#[test]
fn aiming_on_a_ladder_does_not_zoom() {
    let (mut floor, _) = settled_game(false, false);
    let (mut ladder, _) = settled_game(false, true);
    for game in [&mut floor, &mut ladder] {
        hold_aim(game);
        game.command();
    }

    assert!(
        floor.aim_look_scale() < 1.0,
        "aiming on the floor never slowed the look"
    );
    assert_eq!(
        ladder.aim_look_scale(),
        1.0,
        "the look slowed on the ladder"
    );
    let on_floor = drawn_play_fov(&mut floor, &mut ProjectionRenderer::default());
    let on_ladder = drawn_play_fov(&mut ladder, &mut ProjectionRenderer::default());

    assert!(
        on_floor < 10.0,
        "aiming on the floor never zoomed: {on_floor}"
    );
    assert!(
        (on_ladder - FOV_DEGREES).abs() < 1e-3,
        "the view zoomed to {on_ladder} degrees on the ladder"
    );
}
