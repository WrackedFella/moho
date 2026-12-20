use moho_app::GameClock;
use moho_core::content::ContentRoots;
use moho_input::bindings::ActionBindings;

use super::test_fixtures::{HeldRenderer, held_frame, held_models, rows_to_affine, tick_with};
use super::*;
use crate::fp_body::Fist;
use crate::test_support::{arena_with, mag, rifle_from, test_config};
use crate::{TICK_HZ, content_root};

/// An enemy's tick count before the frame: long enough for it to be walking.
const WALKING_TICKS: u32 = TICK_HZ / 2;

/// One finger bone as the mannequin names it: `digit_<finger>_<depth>_<side>`.
fn finger_of(name: Option<&str>) -> Option<(bool, usize)> {
    let parts: Vec<&str> = name?.split('_').collect();
    let [digit, finger, depth, _side] = parts.as_slice() else {
        return None;
    };
    (*digit == "digit").then(|| (*finger == "thumb", depth.parse().expect("a joint depth")))
}

#[test]
fn an_enemy_body_draws_fists_like_the_player_body() {
    let models = held_models();
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let fist = Fist::load(&roots).expect("the shipped fist loads");
    let arena = arena_with(
        &[],
        Vec3::new(0.0, 0.0, -20.0),
        &[Vec3::new(3.0, 0.0, 4.0)],
        &[Vec3::new(13.0, 0.0, 4.0)],
    );
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.sight_range = 0.5;
    let mode = ArenaMode::without_waves(arena, config).with_enemy_body(
        Arc::clone(&models.full_body),
        crate::test_support::measured_gaits(&models.full_body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_fist(fist.clone())
        .with_held_body(models.clone());
    game.mode
        .sim_mut()
        .spawn_enemy(0, Grade::default())
        .expect("the marker is free");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for _ in 0..WALKING_TICKS {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    let mut renderer = HeldRenderer::default();

    held_frame(&mut game, &mut renderer, 1.0);

    let body = &models.full_body;
    let skin = &body.skins()[0];
    let draw = renderer
        .skinned
        .first()
        .expect("the enemy's body was drawn skinned");
    let joint_of = |node: usize| {
        skin.joints
            .iter()
            .position(|&joint| joint == node)
            .unwrap_or_else(|| panic!("node {node} is not a joint"))
    };
    let drawn_node = |node: usize| {
        let joint = joint_of(node);
        rows_to_affine(&draw.palette[joint]) * skin.inverse_binds[joint].inverse()
    };
    let mut fingers = 0;
    let mut expected = vec![None; body.nodes().len()];
    for (index, bone) in body.nodes().iter().enumerate() {
        let Some((thumb, depth)) = finger_of(bone.name.as_deref()) else {
            continue;
        };
        let parent = bone.parent.expect("a finger hangs from the hand");
        let from = expected[parent].unwrap_or_else(|| drawn_node(parent));
        let curls = if thumb { fist.thumb_curl } else { fist.curl };
        let turn = Quat::from_axis_angle(fist.axis, curls[depth - 1].to_radians());
        let want: Affine3A = from * bone.local * Affine3A::from_quat(turn);
        expected[index] = Some(want);
        let drawn = drawn_node(index);
        assert!(
            drawn.abs_diff_eq(want, 1e-3),
            "finger node {index} ({:?}) is drawn {drawn:?}, not in the fist pose {want:?}",
            bone.name
        );
        fingers += 1;
    }
    assert_eq!(fingers, 30, "fifteen finger joints on each hand");
}
