use std::f32::consts::FRAC_PI_4;

use moho_level::load_model;

use super::*;
use crate::assets_root;

pub(super) const LIMIT: f32 = FRAC_PI_4;
pub(super) const EYE_AHEAD: f32 = 0.10;

pub(super) fn held() -> HeldBodyTuning {
    HeldBodyTuning {
        walk_from: 0.3,
        band_margin: 0.15,
        stretch: 1.6,
        up_limit: LIMIT,
        down_limit: LIMIT,
        eye_ahead: EYE_AHEAD,
        crouch_lift: 0.0,
        prone_lift: 0.02,
    }
}

pub(super) fn lean_tuning() -> LeanTuning {
    LeanTuning {
        shift: 0.35,
        roll: 12.0_f32.to_radians(),
        prone_shift: 0.2,
        prone_roll: 6.0_f32.to_radians(),
        blend_seconds: 0.25,
        speed_factor: 0.5,
    }
}

pub(super) fn load(name: &str) -> Model {
    load_model(&assets_root().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

pub(super) fn node(model: &Model, name: &str) -> usize {
    model
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the model has no node {name}"))
}

pub(super) fn animator(model: &Model) -> Animator {
    let base = ClipPlayer::new(model, "rifle_idle", Playback::Loop).expect("the body idles");
    let mut animator = Animator::new(base);
    animator.set_aim_chain(aim_chain(model));
    animator
}

pub(super) fn lean_toward(side: LeanSide, seconds: f32) -> Lean {
    Lean::default().step(Some(side), LeanReach::FULL, seconds, &lean_tuning())
}

pub(super) fn drawn(pitch: f32, lean: Lean) -> Drawn {
    Drawn {
        yaw: 0.0,
        pitch,
        eye: Vec3::new(0.0, 1.63, 0.0),
        feet: Vec3::ZERO,
        lean,
        hold: VerticalHold::Floor,
    }
}

pub(super) fn posed(model: &Model, animator: &Animator, drawn: &Drawn) -> FramePose {
    frame_pose(model, animator, drawn, &held(), &lean_tuning())
}

pub(super) fn moved(a: Affine3A, b: Affine3A) -> bool {
    !a.abs_diff_eq(b, 1e-3)
}

/// A drawn view that turns, stands off the origin, pitches and leans.
pub(super) fn busy() -> Drawn {
    Drawn {
        yaw: 0.7,
        pitch: 0.3,
        eye: Vec3::new(1.0, 1.63, 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        lean: lean_toward(LeanSide::Right, 10.0),
        hold: VerticalHold::Floor,
    }
}

pub(super) fn rifle() -> Model {
    load(RIFLE)
}

pub(super) fn magazine() -> Model {
    load(MAGAZINE)
}

pub(super) fn held_models() -> HeldModels {
    HeldModels {
        body: Arc::new(load(PLAYER_BODY)),
        full_body: Arc::new(load(crate::body::BODY)),
        rifle: Arc::new(load(RIFLE)),
        magazine: Arc::new(load(MAGAZINE)),
    }
}

pub(super) fn model_from(bytes: &[u8], file: &str) -> Model {
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join(file);
    std::fs::write(&path, bytes).expect("temp model");
    load_model(&path).expect("the edited model loads")
}

pub(super) fn held_with_body(body: Model) -> HeldModels {
    HeldModels {
        body: Arc::new(body),
        ..held_models()
    }
}
