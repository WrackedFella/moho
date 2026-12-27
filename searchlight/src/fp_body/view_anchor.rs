//! The rifle held in the view: the arms' clip is played at a level view, and the hands then
//! reach for the same points carried with the current view.

use glam::{Affine3A, Vec3};
use moho_level::Model;
use moho_level::anim::{Animator, Arm, Arms, HandTarget};
use moho_level::humanoid::Bone;
use searchlight_rules::prelude::*;

use super::{Drawn, LEFT_HAND, RIFLE_HAND, bone, lay_lean, node_index, pinned_root, view_forward};

/// The nodes of a clone of `animator` as `drawn` draws them, the arms reaching for the hold
/// points where the view carries them.
///
/// The animator is posed at a level view with no lean and the body pinned under the eye, and
/// `hold_r` and `hold_l` are read in the view's frame: where the art put the hands. The body is
/// posed again at the drawn pitch and lean, which gives the root under the camera (the arms do
/// not move the head). Both hold points are then put back into the world through the drawn view
/// (yaw, pitch and the lean's roll), and the arms reach them. The lean is laid after the arms
/// are solved and moves them rigidly, so the targets are taken back through it first. The
/// pelvis and legs are as the pitched pose has them.
///
/// A body without the arm bones or the hold points keeps the arms its clip poses.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01` or `head`.
pub(super) fn anchored_nodes(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> Vec<Affine3A> {
    let head = bone(model, Bone::Head);
    let mut nodes = posed(model, animator, body_pitch(drawn.pitch, held));
    let pelvis_posed = nodes[bone(model, Bone::Pelvis)];
    let slide = lay_lean(model, &mut nodes, head, drawn.lean, lean);
    let Some(rig) = Rig::of(model) else {
        return nodes;
    };
    let root = pinned_root(model, &nodes, drawn, held);

    let level = Drawn {
        pitch: 0.0,
        lean: Lean::default(),
        ..*drawn
    };
    let level_nodes = posed(model, animator, 0.0);
    let level_root = pinned_root(model, &level_nodes, &level, held);
    let level_view = view_frame(&level, 0.0).inverse();
    let in_view = rig
        .grips
        .map(|grip| level_view * level_root * level_nodes[grip]);

    let view = view_frame(drawn, drawn.lean.roll(lean));
    let to_pelvis = pelvis_posed.inverse() * slide.inverse() * root.inverse() * view;
    let [left, right] = in_view.map(|point| {
        Some(HandTarget {
            anchor: rig.pelvis,
            offset: to_pelvis * point,
        })
    });
    let mut reaching = animator.clone();
    reaching.set_aim_pitch(body_pitch(drawn.pitch, held));
    reaching.set_arms(Some(rig.arms));
    reaching.set_hand_targets(left, right);
    reaching.set_hand_weight(1.0);
    let mut reached = reaching.pose(model).nodes().to_vec();
    lay_lean(model, &mut reached, head, drawn.lean, lean);
    reached
}

/// The nodes of a clone of `animator` at aim pitch `pitch`, its hands left to the clip.
fn posed(model: &Model, animator: &Animator, pitch: f32) -> Vec<Affine3A> {
    let mut clone = animator.clone();
    clone.set_aim_pitch(pitch);
    clone.set_hand_targets(None, None);
    clone.pose(model).nodes().to_vec()
}

/// The view of `drawn` in the world: the camera's left, up and forward axes at the eye, with the
/// up tipped about forward by `roll` radians, positive to the right (the lean's roll).
fn view_frame(drawn: &Drawn, roll: f32) -> Affine3A {
    let forward = view_forward(drawn.yaw, drawn.pitch);
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(forward);
    let (sin, cos) = roll.sin_cos();
    let (right, up) = (right * cos - up * sin, up * cos + right * sin);
    Affine3A::from_cols((-right).into(), up.into(), forward.into(), drawn.eye.into())
}

/// The node indices the arms and their targets are made of.
struct Rig {
    arms: Arms,
    pelvis: usize,
    /// The hold points, left then right.
    grips: [usize; 2],
}

impl Rig {
    fn of(model: &Model) -> Option<Self> {
        let find = |bone: Bone| node_index(model, bone.name());
        let left_grip = node_index(model, LEFT_HAND.hold)?;
        let right_grip = node_index(model, RIFLE_HAND.hold)?;
        Some(Self {
            arms: Arms {
                left: Arm {
                    upper: find(Bone::UpperArmL)?,
                    lower: find(Bone::LowerArmL)?,
                    hand: find(Bone::HandL)?,
                    grip: left_grip,
                },
                right: Arm {
                    upper: find(Bone::UpperArmR)?,
                    lower: find(Bone::LowerArmR)?,
                    hand: find(Bone::HandR)?,
                    grip: right_grip,
                },
            },
            pelvis: find(Bone::Pelvis)?,
            grips: [left_grip, right_grip],
        })
    }
}
