//! The body the player sees: its aim chain, the pose a frame draws, the rifle and magazine placed
//! on it, and the head bob check.

use std::sync::Arc;

use glam::{Affine3A, Vec3};
use moho_level::Model;
use moho_level::anim::{AimLink, Animator};
use searchlight_rules::{HeldBodyTuning, HeldClip, Lean, LeanTuning};
use thiserror::Error;

/// How near the eye any bone but the head may come, in metres: more than twice the near plane.
pub const CLEARANCE: f32 = 0.12;

/// The three models the player holds the rifle with.
#[derive(Clone, Debug)]
pub struct HeldModels {
    /// The headless body, `body::PLAYER_BODY`.
    pub body: Arc<Model>,
    /// The rifle, `body::RIFLE`.
    pub rifle: Arc<Model>,
    /// The rifle's magazine, `body::MAGAZINE`.
    pub magazine: Arc<Model>,
}

/// A point a model must have and does not.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("no point named {node}")]
pub struct MissingPoint {
    /// The node name looked for.
    pub node: &'static str,
}

/// The clip name of `clip`: the asset contract with the art.
#[must_use]
pub fn clip_name(clip: HeldClip) -> &'static str {
    let _ = clip;
    todo!("clip_name: rifle_idle and rifle_walk")
}

/// The aim chain of `model`: those of `spine_01`, `spine_02` and `spine_03` it has, in that
/// order, sharing the pitch equally.
#[must_use]
pub fn aim_chain(model: &Model) -> Vec<AimLink> {
    let _ = model;
    todo!("aim_chain: the model's spine bones, equal shares")
}

/// Where the player's view is as a frame draws it.
#[derive(Clone, Copy, Debug)]
pub struct Drawn {
    /// The drawn yaw in radians; the body faces +Z at 0.
    pub yaw: f32,
    /// The drawn view pitch in radians, positive up, as the camera has it before any body limit.
    pub pitch: f32,
    /// The drawn eye: interpolated eye plus the lean shift plus the head bob.
    pub eye: Vec3,
    /// The floor point the capsule's bottom stands on.
    pub feet: Vec3,
    /// The drawn lean.
    pub lean: Lean,
}

/// The body as a frame draws it: node transforms in the body's own frame with the lean laid
/// over them, and the root that stands the body in the world.
#[derive(Clone, Debug)]
pub struct FramePose {
    root: Affine3A,
    nodes: Vec<Affine3A>,
}

impl FramePose {
    /// Where the body's origin stands in the world: the drawn yaw, the feet and the pin.
    pub fn root(&self) -> Affine3A {
        self.root
    }

    /// One transform per model node in the body's own frame, after the pitch and the lean.
    pub fn nodes(&self) -> &[Affine3A] {
        &self.nodes
    }

    /// Node `node` in the world.
    pub fn world(&self, node: usize) -> Affine3A {
        self.root * self.nodes[node]
    }

    /// The joint palette of skin `skin` of `model`, in the body's own frame.
    pub fn palette(&self, model: &Model, skin: usize) -> Vec<Affine3A> {
        let _ = (model, skin);
        todo!("palette: node transforms times inverse binds")
    }
}

/// The pose a frame draws: a clone of the sim's `animator` at `drawn.pitch` through the body's
/// pitch limit, the upper body leaned like the hit volumes, and the whole body moved so its head
/// bone sits under `drawn.eye`. `animator` is not changed.
#[must_use]
pub fn frame_pose(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> FramePose {
    let _ = (model, animator, drawn, held, lean);
    todo!("frame_pose: pitch, lean, pin")
}

/// Where the rifle's model is placed so its `grip_r` sits on the body's `hold_r` in `pose`.
///
/// # Errors
/// [`MissingPoint`] naming the point the body or the rifle lacks.
pub fn rifle_transform(
    body: &Model,
    pose: &FramePose,
    rifle: &Model,
) -> Result<Affine3A, MissingPoint> {
    let _ = (body, pose, rifle);
    todo!("rifle_transform: pose[hold_r] times inverse(grip_r)")
}

/// Where the magazine's model is placed so its `attach` sits on the rifle's `magazine` point,
/// the rifle's model standing at `rifle_root`.
///
/// # Errors
/// [`MissingPoint`] naming the point the rifle or the magazine lacks.
pub fn magazine_transform(
    rifle_root: Affine3A,
    rifle: &Model,
    magazine: &Model,
) -> Result<Affine3A, MissingPoint> {
    let _ = (rifle_root, rifle, magazine);
    todo!("magazine_transform: rifle magazine point times inverse(attach)")
}

/// The scripted run of the head bob check.
#[derive(Clone, Debug)]
pub struct BobRun {
    /// The body's pitch limits and walking threshold.
    pub held: HeldBodyTuning,
    /// How the lean looks.
    pub lean: LeanTuning,
    /// The standing eye's height above the floor, in metres.
    pub eye_height: f32,
}

impl BobRun {
    /// The run with the shipped tuning, head bob at 100 %.
    #[must_use]
    pub fn shipped() -> Self {
        todo!("shipped: the shipped held-body and lean tuning and the shipped eye height")
    }
}

/// What the head bob check found wrong with a body.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum BobFault {
    /// A bone sits nearer the eye than [`CLEARANCE`].
    #[error("tick {tick}: {bone} is {distance:.3} m from the eye, under {CLEARANCE} m")]
    TooClose {
        /// The tick of the run.
        tick: u32,
        /// The bone's node name.
        bone: String,
        /// Its distance from the eye, in metres.
        distance: f32,
    },
    /// A bone is not its rest length from its parent.
    #[error("tick {tick}: {bone} is {posed:.3} m from its parent, not {rest:.3} m")]
    Stretched {
        /// The tick of the run.
        tick: u32,
        /// The bone's node name.
        bone: String,
        /// Its rest length, in metres.
        rest: f32,
        /// Its length in the pose, in metres.
        posed: f32,
    },
    /// The head bone is not under the eye.
    #[error("tick {tick}: {bone} is {gap:.4} m from under the eye")]
    HeadOffEye {
        /// The tick of the run.
        tick: u32,
        /// The bone's node name, `head`.
        bone: String,
        /// The horizontal gap, in metres.
        gap: f32,
    },
}

/// Replays `run` on `model` (walk, lean left and right, pitch at 0, the up limit and the down
/// limit, head bob at 100 %) and checks every tick's frame pose against the drawn eye: no bone
/// stretches, no bone but `head` is within [`CLEARANCE`] of the eye, and the head bone is within
/// 1 mm of the eye horizontally.
///
/// # Errors
/// The first [`BobFault`], naming the tick and the bone.
pub fn bob_check(model: &Model, run: &BobRun) -> Result<(), BobFault> {
    let _ = (model, run);
    todo!("bob_check: replay the run and check every tick")
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_4;

    use glam::{Quat, Vec3};
    use moho_level::anim::{ClipPlayer, Playback};
    use moho_level::load_model;
    use searchlight_rules::{LeanReach, LeanSide};

    use super::*;
    use crate::assets_root;
    use crate::body::{MAGAZINE, PLAYER_BODY, RIFLE};
    use crate::test_support::edit_glb_json;

    const LIMIT: f32 = FRAC_PI_4;

    fn held() -> HeldBodyTuning {
        HeldBodyTuning {
            walk_from: 0.3,
            up_limit: LIMIT,
            down_limit: LIMIT,
        }
    }

    fn lean_tuning() -> LeanTuning {
        LeanTuning {
            shift: 0.35,
            roll: 12.0_f32.to_radians(),
            blend_seconds: 0.25,
            speed_factor: 0.5,
        }
    }

    fn load(name: &str) -> Model {
        load_model(&assets_root().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    fn node(model: &Model, name: &str) -> usize {
        model
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the model has no node {name}"))
    }

    fn animator(model: &Model) -> Animator {
        let base = ClipPlayer::new(model, "rifle_idle", Playback::Loop).expect("the body idles");
        let mut animator = Animator::new(base);
        animator.set_aim_chain(aim_chain(model));
        animator
    }

    fn lean_toward(side: LeanSide, seconds: f32) -> Lean {
        Lean::default().step(Some(side), LeanReach::FULL, seconds, &lean_tuning())
    }

    fn drawn(pitch: f32, lean: Lean) -> Drawn {
        Drawn {
            yaw: 0.0,
            pitch,
            eye: Vec3::new(0.0, 1.63, 0.0),
            feet: Vec3::ZERO,
            lean,
        }
    }

    fn posed(model: &Model, animator: &Animator, drawn: &Drawn) -> FramePose {
        frame_pose(model, animator, drawn, &held(), &lean_tuning())
    }

    fn moved(a: Affine3A, b: Affine3A) -> bool {
        !a.abs_diff_eq(b, 1e-3)
    }

    /// The placeholder body with the spine bones in `extra` chained under `spine_01`, each under
    /// the one before.
    fn body_with_spines(extra: &[&str]) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let nodes = json["nodes"].as_array_mut().expect("nodes");
            let mut parent = nodes
                .iter()
                .position(|node| node["name"] == "spine_01")
                .expect("the body has spine_01");
            for name in extra {
                let child = nodes.len();
                nodes.push(serde_json::json!({ "name": name, "translation": [0.0, 0.1, 0.0] }));
                let parent_node = nodes[parent].as_object_mut().expect("node object");
                parent_node
                    .entry("children")
                    .or_insert_with(|| serde_json::json!([]))
                    .as_array_mut()
                    .expect("children")
                    .push(serde_json::json!(child));
                parent = child;
            }
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("body.glb");
        std::fs::write(&path, edited).expect("temp body");
        load_model(&path).expect("the edited body loads")
    }

    fn chain_names(model: &Model) -> Vec<(String, f32)> {
        aim_chain(model)
            .iter()
            .map(|link| {
                let name = model.nodes()[link.node].name.clone().expect("a named bone");
                (name, link.share)
            })
            .collect()
    }

    #[test]
    fn clip_names_are_the_art_contract() {
        assert_eq!(clip_name(HeldClip::Idle), "rifle_idle");
        assert_eq!(clip_name(HeldClip::Walk), "rifle_walk");
    }

    #[test]
    fn aim_chain_uses_each_spine_bone_the_model_has_equally() {
        let one = load(PLAYER_BODY);
        let three = body_with_spines(&["spine_02", "spine_03"]);
        let skipping = body_with_spines(&["spine_03"]);

        let on_one = chain_names(&one);
        let on_three = chain_names(&three);
        let on_two = chain_names(&skipping);

        assert_eq!(on_one, [("spine_01".to_owned(), 1.0)]);
        let names: Vec<&str> = on_three.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["spine_01", "spine_02", "spine_03"]);
        for (name, share) in &on_three {
            assert!((share - 1.0 / 3.0).abs() < 1e-6, "{name}: {share}");
        }
        let names: Vec<&str> = on_two.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["spine_01", "spine_03"]);
        for (name, share) in &on_two {
            assert!((share - 0.5).abs() < 1e-6, "{name}: {share}");
        }
    }

    const LEG_BONES: [&str; 7] = [
        "pelvis", "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r",
    ];

    #[test]
    fn pitch_turns_spine_and_arms_and_leaves_leg_bones_unchanged() {
        let model = load(PLAYER_BODY);
        let animator = animator(&model);
        let level = posed(&model, &animator, &drawn(0.0, Lean::default()));

        let up = posed(&model, &animator, &drawn(0.5, Lean::default()));
        let down = posed(&model, &animator, &drawn(-0.5, Lean::default()));

        for (look, pose) in [("up", &up), ("down", &down)] {
            for bone in LEG_BONES {
                let at = node(&model, bone);
                assert!(
                    pose.nodes()[at].abs_diff_eq(level.nodes()[at], 1e-6),
                    "looking {look} moved {bone}"
                );
            }
            for bone in [
                "spine_01",
                "upperarm_l",
                "hand_l",
                "upperarm_r",
                "lowerarm_r",
                "hand_r",
                "head",
            ] {
                let at = node(&model, bone);
                assert!(
                    moved(pose.nodes()[at], level.nodes()[at]),
                    "looking {look} left {bone} where it was"
                );
            }
        }
        let hand = node(&model, "hand_r");
        let height = |pose: &FramePose| pose.nodes()[hand].translation.y;
        assert!(height(&up) > height(&level) + 0.02, "the rifle hand rises");
        assert!(
            height(&down) < height(&level) - 0.02,
            "the rifle hand drops"
        );
    }

    #[test]
    fn frame_pose_uses_drawn_pitch_and_leaves_sim_animator() {
        let model = load(PLAYER_BODY);
        let mut animator = animator(&model);
        animator.set_aim_pitch(0.1);
        let reference = |pitch: f32| {
            let mut clone = animator.clone();
            clone.set_aim_pitch(pitch);
            clone.pose(&model)
        };

        let inside = posed(&model, &animator, &drawn(0.4, Lean::default()));
        let over = posed(&model, &animator, &drawn(1.2, Lean::default()));
        let under = posed(&model, &animator, &drawn(-1.2, Lean::default()));

        for (what, pose, expected) in [
            ("inside the limit", &inside, reference(0.4)),
            ("above the up limit", &over, reference(LIMIT)),
            ("below the down limit", &under, reference(-LIMIT)),
        ] {
            assert_eq!(pose.nodes().len(), expected.nodes().len(), "{what}");
            for (i, (got, want)) in pose.nodes().iter().zip(expected.nodes()).enumerate() {
                assert!(got.abs_diff_eq(*want, 1e-5), "{what}: node {i}");
            }
        }
    }

    #[test]
    fn leaned_upper_body_head_lands_at_lean_shift_legs_stay() {
        let model = load(PLAYER_BODY);
        let animator = animator(&model);
        let upright = posed(&model, &animator, &drawn(0.0, Lean::default()));
        let head = node(&model, "head");
        let roll = 12.0_f32.to_radians();
        let cases = [
            ("right", lean_toward(LeanSide::Right, 10.0), 1.0),
            ("left", lean_toward(LeanSide::Left, 10.0), -1.0),
            ("half right", lean_toward(LeanSide::Right, 0.125), 0.5),
        ];

        for (name, lean, fraction) in cases {
            let leaned = posed(&model, &animator, &drawn(0.0, lean));

            let was = upright.nodes()[head];
            let now = leaned.nodes()[head];
            assert!(
                (now.translation.x - was.translation.x + 0.35 * fraction).abs() < 2e-3,
                "{name}: the head is at x {}, was {}",
                now.translation.x,
                was.translation.x
            );
            assert!(
                (now.translation.z - was.translation.z).abs() < 1e-4,
                "{name}: the slide is sideways only"
            );
            let turned = Quat::from_mat3a(&now.matrix3);
            let expected = Quat::from_rotation_z(roll * fraction) * Quat::from_mat3a(&was.matrix3);
            assert!(turned.angle_between(expected) < 1e-3, "{name}: the roll");
            // The head starts 0.65 m above the pelvis (1.60 m over 0.95 m), the hip pivot, and
            // the roll tips it that far along a circle: it drops 0.65 * (1 - cos roll).
            let drop = 0.65 * (1.0 - (roll * fraction).abs().cos());
            assert!(
                (now.translation.y - (was.translation.y - drop)).abs() < 1e-3,
                "{name}: the head is at y {}, should drop {drop} from {}",
                now.translation.y,
                was.translation.y
            );
            let rigid = ["spine_01", "neck_01", "head", "hand_r", "hand_l"];
            for (i, a) in rigid.iter().enumerate() {
                for b in &rigid[i + 1..] {
                    let (a, b) = (node(&model, a), node(&model, b));
                    let apart = |pose: &FramePose| {
                        pose.nodes()[a]
                            .translation
                            .distance(pose.nodes()[b].translation)
                    };
                    assert!(
                        (apart(&leaned) - apart(&upright)).abs() < 1e-4,
                        "{name}: the upper body is not rigid between nodes {a} and {b}"
                    );
                }
            }
            for bone in LEG_BONES {
                let at = node(&model, bone);
                assert!(
                    leaned.nodes()[at].abs_diff_eq(upright.nodes()[at], 1e-6),
                    "{name}: {bone} moved"
                );
            }
            for bone in ["spine_01", "hand_r"] {
                let at = node(&model, bone);
                assert!(
                    moved(leaned.nodes()[at], upright.nodes()[at]),
                    "{name}: {bone} stayed upright"
                );
            }
        }
    }

    /// A drawn view that turns, stands off the origin, pitches and leans.
    fn busy() -> Drawn {
        Drawn {
            yaw: 0.7,
            pitch: 0.3,
            eye: Vec3::new(1.0, 1.63, 2.0),
            feet: Vec3::new(1.0, 0.0, 2.0),
            lean: lean_toward(LeanSide::Right, 10.0),
        }
    }

    #[test]
    fn the_body_stands_on_the_feet_turned_by_the_yaw_with_its_head_under_the_eye() {
        let model = load(PLAYER_BODY);
        let animator = animator(&model);
        let floor = 0.3;
        let drawn = Drawn {
            feet: Vec3::new(1.0, floor, 2.0),
            eye: Vec3::new(1.4, floor + 1.63, 2.5),
            ..busy()
        };

        let pose = posed(&model, &animator, &drawn);

        let head = pose.world(node(&model, "head")).translation;
        assert!((head.x - drawn.eye.x).abs() < 1e-3, "{head:?}");
        assert!((head.z - drawn.eye.z).abs() < 1e-3, "{head:?}");
        let rest_y = |name: &str| model.node(name).expect("a bone").rest.translation.y;
        for bone in ["foot_l", "foot_r"] {
            let at = pose.world(node(&model, bone)).translation;
            assert!(
                (at.y - (floor + rest_y(bone))).abs() < 1e-3,
                "{bone} is at {at:?}, the floor is at {floor}"
            );
        }
        let pelvis = pose.world(node(&model, "pelvis")).translation;
        assert!(
            (pelvis.y - (floor + rest_y("pelvis"))).abs() < 1e-3,
            "{pelvis:?}"
        );
        let forward = pose.root().matrix3 * Vec3::Z;
        assert!(
            forward.distance(Vec3::new(0.7_f32.sin(), 0.0, 0.7_f32.cos())) < 1e-4,
            "{forward:?}"
        );
    }

    fn rifle() -> Model {
        load(RIFLE)
    }

    fn magazine() -> Model {
        load(MAGAZINE)
    }

    #[test]
    fn rifle_grip_r_sits_on_hold_r() {
        let body = load(PLAYER_BODY);
        let rifle = rifle();
        let animator = animator(&body);

        let pose = posed(&body, &animator, &busy());
        let other = posed(&body, &animator, &drawn(-0.4, Lean::default()));
        let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");

        let grip = placed * rifle.node("grip_r").expect("grip_r").rest;
        let hold = pose.world(node(&body, "hold_r"));
        assert!(grip.abs_diff_eq(hold, 1e-4), "{grip:?} vs {hold:?}");
        let hand = pose.world(node(&body, "hand_r"));
        assert!(
            hold.translation.distance(hand.translation) < 0.2,
            "hold_r is at the hand"
        );
        let elsewhere = rifle_transform(&body, &other, &rifle).expect("the rifle has grip_r");
        assert!(moved(placed, elsewhere), "the rifle follows the hand");
    }

    #[test]
    fn a_rifle_without_a_grip_point_is_refused_naming_it() {
        let body = load(PLAYER_BODY);
        let not_a_rifle = magazine();
        let animator = animator(&body);
        let pose = posed(&body, &animator, &busy());

        let refused = rifle_transform(&body, &pose, &not_a_rifle);

        assert_eq!(refused, Err(MissingPoint { node: "grip_r" }));
    }

    #[test]
    fn magazine_attach_sits_on_the_rifle_magazine_point() {
        let rifle = rifle();
        let magazine = magazine();
        let root = Affine3A::from_rotation_translation(
            Quat::from_rotation_y(0.7) * Quat::from_rotation_x(0.2),
            Vec3::new(1.0, 1.2, 2.0),
        );

        let placed = magazine_transform(root, &rifle, &magazine).expect("both points exist");

        let attach = placed * magazine.node("attach").expect("attach").rest;
        let socket = root * rifle.node("magazine").expect("magazine point").rest;
        assert!(attach.abs_diff_eq(socket, 1e-4), "{attach:?} vs {socket:?}");
    }

    #[test]
    fn a_magazine_without_an_attach_point_is_refused_naming_it() {
        let rifle = rifle();

        let refused = magazine_transform(Affine3A::IDENTITY, &rifle, &rifle);

        assert_eq!(refused, Err(MissingPoint { node: "attach" }));
    }

    #[test]
    fn bob_check_passes_on_the_placeholder_body() {
        let model = load(PLAYER_BODY);

        let result = bob_check(&model, &BobRun::shipped());

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn bob_check_reports_a_bone_inside_clearance() {
        let model = load(PLAYER_BODY);
        let neck_height = model.node("neck_01").expect("neck_01").rest.translation.y;
        let run = BobRun {
            eye_height: neck_height,
            ..BobRun::shipped()
        };

        let result = bob_check(&model, &run);

        let Err(BobFault::TooClose {
            tick,
            bone,
            distance,
        }) = result
        else {
            panic!("expected a bone too close to the eye, got {result:?}");
        };
        assert_eq!(
            tick, 0,
            "an eye at the neck is too close from the first tick"
        );
        assert_ne!(bone, "head", "the head is allowed under the eye");
        assert!(distance < CLEARANCE, "{distance}");
        assert!(
            result_message(&model, &run).contains(&bone),
            "the message names the bone"
        );
    }

    /// The placeholder body with a bone `name` added under `pelvis` at `offset` from it, which
    /// the lean and the pitch do not turn (they turn the bones above `spine_01`).
    fn body_with_probe(name: &str, offset: [f32; 3]) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let nodes = json["nodes"].as_array_mut().expect("nodes");
            let pelvis = nodes
                .iter()
                .position(|node| node["name"] == "pelvis")
                .expect("the body has a pelvis");
            let probe = nodes.len();
            nodes.push(serde_json::json!({ "name": name, "translation": offset }));
            nodes[pelvis]
                .as_object_mut()
                .expect("node object")
                .entry("children")
                .or_insert_with(|| serde_json::json!([]))
                .as_array_mut()
                .expect("children")
                .push(serde_json::json!(probe));
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("body.glb");
        std::fs::write(&path, edited).expect("temp body");
        load_model(&path).expect("the edited body loads")
    }

    /// Checks that `probe`, 0.30 m from the head at head height standing, is clear of the eye at
    /// tick 0 and then reported too close at a later tick.
    fn assert_probe_caught_later(probe: &str, offset: [f32; 3]) {
        // The head bone is 0.65 m above the pelvis and the eye 0.03 m above the head bone, so the
        // probe is sqrt(0.30^2 + 0.03^2) = 0.3015 m from the eye standing: clear of the 0.12 m.
        let model = body_with_probe(probe, offset);

        let result = bob_check(&model, &BobRun::shipped());

        let Err(BobFault::TooClose {
            tick,
            bone,
            distance,
        }) = result
        else {
            panic!("expected {probe} to come too close, got {result:?}");
        };
        assert_eq!(bone, probe);
        assert!(tick > 0, "{probe} was too close standing");
        assert!(distance < CLEARANCE, "{distance}");
    }

    #[test]
    fn bob_check_reports_a_bone_that_only_the_lean_brings_close() {
        // 0.30 m to the body's right (-X) of the head. A full right lean moves the eye 0.35 m
        // right while this bone, below the spine, stays: 0.05 m across and 0.03 m up.
        assert_probe_caught_later("probe_right", [-0.30, 0.65, 0.0]);
    }

    #[test]
    fn bob_check_reports_a_bone_the_look_down_brings_close() {
        // 0.30 m ahead of the head. Looking down 45 degrees bends the spine and carries the head
        // 0.5 * sin 45 = 0.35 m forward; the pin slides the body back by that, so this bone ends
        // 0.05 m behind the eye and 0.03 m below it.
        assert_probe_caught_later("probe_forward", [0.0, 0.65, 0.30]);
    }

    fn result_message(model: &Model, run: &BobRun) -> String {
        bob_check(model, run)
            .expect_err("the check fails")
            .to_string()
    }
}
