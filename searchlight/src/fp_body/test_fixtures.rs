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

/// How far from its wrist a hand holds the rifle at its own length, in metres.
pub(super) const HAND_LENGTH: f32 = 0.07;

/// The way a hold point lies from its wrist, in the hand's frame: forward and up. With the clips'
/// hand turns it gives the placeholder the bends a hand at its own length has: about 40 and 50
/// degrees looking level, over 90 looking 45 degrees down.
const HOLD_WAY: Vec3 = Vec3::new(0.0, 0.5, 1.0);

/// The body `name` with its left and right hold points [`HOLD_WAY`] from their wrists, `[left,
/// right]` metres out.
pub(super) fn model_with_holds_at(name: &str, [left, right]: [f32; 2]) -> Model {
    let path = assets_root().join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    for (hold, length) in [("hold_l", left), ("hold_r", right)] {
        let at = gltf.node(hold);
        let moved = HOLD_WAY.normalize() * length;
        gltf.json["nodes"][at]["translation"] =
            serde_json::json!([f64::from(moved.x), f64::from(moved.y), f64::from(moved.z)]);
    }
    model_from(&gltf.pack(), "body.glb")
}

/// The body `name` with both hold points [`HAND_LENGTH`] from their wrists: the placeholder's are
/// not at hand length, so the wrist-bend rule never acts on it.
pub(super) fn body_with_holds_at_hand_length(name: &str) -> Model {
    model_with_holds_at(name, [HAND_LENGTH; 2])
}

/// The body `name` with both hold points [`HAND_LENGTH`] from their wrists as in
/// [`body_with_holds_at_hand_length`], and the hold point of each side set in `on_finger` hung from
/// the first finger bone of its hand instead of the hand, at the same place at rest.
pub(super) fn body_with_holds_on_fingers(name: &str, on_finger: [bool; 2]) -> Model {
    let path = assets_root().join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let wanted = HOLD_WAY.normalize() * HAND_LENGTH;
    for ((hold, hand), on_finger) in [("hold_l", "hand_l"), ("hold_r", "hand_r")]
        .into_iter()
        .zip(on_finger)
    {
        let hold_at = gltf.node(hold);
        let hand_at = gltf.node(hand);
        let mut local = wanted;
        if on_finger {
            let children: Vec<usize> = gltf.json["nodes"][hand_at]["children"]
                .as_array()
                .expect("the hand has children")
                .iter()
                .map(|child| usize::try_from(child.as_u64().expect("a node index")).expect("small"))
                .collect();
            let finger_at = children
                .iter()
                .copied()
                .find(|&child| {
                    gltf.json["nodes"][child]["name"]
                        .as_str()
                        .is_some_and(|name| name.starts_with("digit_"))
                })
                .unwrap_or_else(|| panic!("{hand} has no finger bone"));
            let part = |key: &str, default: &[f64]| -> Vec<f32> {
                gltf.json["nodes"][finger_at][key].as_array().map_or_else(
                    || default.iter().map(|&value| value as f32).collect(),
                    |values| {
                        values
                            .iter()
                            .map(|value| value.as_f64().expect("a number") as f32)
                            .collect()
                    },
                )
            };
            let at = Vec3::from_slice(&part("translation", &[0.0; 3]));
            let turn = Quat::from_slice(&part("rotation", &[0.0, 0.0, 0.0, 1.0]));
            local = turn.inverse() * (wanted - at);
            let kept: Vec<usize> = children.into_iter().filter(|&c| c != hold_at).collect();
            gltf.json["nodes"][hand_at]["children"] = serde_json::json!(kept);
            let mut under: Vec<usize> = gltf.json["nodes"][finger_at]["children"]
                .as_array()
                .map_or_else(Vec::new, |list| {
                    list.iter()
                        .map(|c| usize::try_from(c.as_u64().expect("a node index")).expect("small"))
                        .collect()
                });
            under.push(hold_at);
            gltf.json["nodes"][finger_at]["children"] = serde_json::json!(under);
        }
        gltf.json["nodes"][hold_at]["translation"] =
            serde_json::json!([f64::from(local.x), f64::from(local.y), f64::from(local.z)]);
    }
    model_from(&gltf.pack(), "body.glb")
}

/// The held models with both bodies' hold points at [`HAND_LENGTH`] from the wrists.
pub(super) fn held_models_at_hand_length() -> HeldModels {
    HeldModels {
        body: Arc::new(body_with_holds_at_hand_length(PLAYER_BODY)),
        full_body: Arc::new(body_with_holds_at_hand_length(crate::body::BODY)),
        ..held_models()
    }
}

pub(super) fn held_with_body(body: Model) -> HeldModels {
    HeldModels {
        body: Arc::new(body),
        ..held_models()
    }
}
