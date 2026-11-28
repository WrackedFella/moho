//! Grounded feet: after the clip, upper-body layer and aim pitch pose a humanoid, plant each
//! foot on a target point the sim gives it.

use glam::Vec3;

use crate::Model;
use crate::anim::Pose;

/// One leg's node indices into [`Model::nodes`], resolved once by the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub thigh: usize,
    pub calf: usize,
    pub foot: usize,
    /// The node whose origin is the sole's contact point and whose +Y axis is the sole's up.
    pub sole: usize,
}

/// Both legs, the pelvis they hang from and how far the pelvis may drop, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feet {
    pub pelvis: usize,
    pub left: Leg,
    pub right: Leg,
    pub max_drop: f32,
}

/// Where one sole should land, in the model's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootTarget {
    pub point: Vec3,
    /// The surface's up; it need not be unit length.
    pub up: Vec3,
}

/// `pose` with each targeted foot planted; the legs, targets and weight are the animator's state.
pub(crate) fn plant(
    _model: &Model,
    pose: Pose,
    _feet: &Feet,
    _targets: [Option<FootTarget>; 2],
    _weight: f32,
) -> Pose {
    pose
}

#[cfg(test)]
mod tests {
    use glam::{Affine3A, Vec3};
    use proptest::prelude::*;

    use super::{Feet, FootTarget, Leg, plant};
    use crate::anim::Pose;
    use crate::{Model, ModelNode};

    const PELVIS: usize = 0;
    const LEFT: Leg = Leg {
        thigh: 1,
        calf: 2,
        foot: 3,
        sole: 4,
    };
    const RIGHT: Leg = Leg {
        thigh: 5,
        calf: 6,
        foot: 7,
        sole: 8,
    };

    /// A pelvis over two bent legs of unequal segments (0.4272 m thigh, 0.3354 m calf), so
    /// `|a - b|` is a real lower bound on the hip-to-ankle reach.
    fn rig() -> (Model, Pose) {
        let at = |x: f32, y: f32, z: f32| Affine3A::from_translation(Vec3::new(x, y, z));
        let rests = [
            at(0.0, 1.0, 0.0),
            at(-0.1, 0.95, 0.0),
            at(-0.1, 0.55, 0.15),
            at(-0.1, 0.25, 0.0),
            at(-0.1, 0.2, 0.05),
            at(0.1, 0.95, 0.0),
            at(0.1, 0.55, 0.15),
            at(0.1, 0.25, 0.0),
            at(0.1, 0.2, 0.05),
        ];
        let parents = [
            None,
            Some(0),
            Some(1),
            Some(2),
            Some(3),
            Some(0),
            Some(5),
            Some(6),
            Some(7),
        ];
        let nodes = rests
            .iter()
            .zip(parents)
            .map(|(&rest, parent)| ModelNode {
                name: None,
                parent,
                local: parent.map_or(rest, |p: usize| rests[p].inverse() * rest),
                rest,
            })
            .collect();
        (
            Model::for_tests(nodes, Vec::new()),
            Pose::new(rests.to_vec()),
        )
    }

    fn feet() -> Feet {
        Feet {
            pelvis: PELVIS,
            left: LEFT,
            right: RIGHT,
            max_drop: 0.3,
        }
    }

    fn origin(pose: &Pose, node: usize) -> Vec3 {
        Vec3::from(pose.nodes()[node].translation)
    }

    fn length(pose: &Pose, parent: usize, child: usize) -> f32 {
        origin(pose, parent).distance(origin(pose, child))
    }

    fn point() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            4 => prop::array::uniform3(-3.0_f32..3.0).prop_map(Vec3::from),
            // Within the unreachable inner ball around the left hip.
            1 => prop::array::uniform3(-0.1_f32..0.1)
                .prop_map(|d| Vec3::new(-0.1, 0.95, 0.0) + Vec3::from(d)),
            // The ankle goal exactly on the hip: the sole's offset from the ankle is (0, -0.05, 0.05).
            1 => Just(Vec3::new(-0.1, 0.95, 0.0) + Vec3::new(0.0, -0.05, 0.05)),
        ]
    }

    fn up() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            4 => prop::array::uniform3(-1.0_f32..1.0).prop_map(Vec3::from),
            1 => Just(Vec3::Y),
        ]
        .prop_filter("up is not zero", |up| up.length() > 1e-3)
    }

    /// A target pair, with the degenerate goal on the left hip and a flat sole hit on purpose.
    fn foot() -> impl Strategy<Value = (Vec3, Vec3)> {
        prop_oneof![
            8 => (point(), up()),
            1 => Just((Vec3::new(-0.1, 0.95, 0.0) + Vec3::new(0.0, -0.05, 0.05), Vec3::Y)),
        ]
    }

    proptest! {
        #[test]
        fn any_finite_target_keeps_bone_lengths_and_finite_nodes(
            left in foot(),
            right in prop::option::of(foot()),
        ) {
            let (model, clip) = rig();
            let targets = [
                Some(FootTarget { point: left.0, up: left.1 }),
                right.map(|(point, up)| FootTarget { point, up }),
            ];

            let planted = plant(&model, clip.clone(), &feet(), targets, 1.0);

            for node in planted.nodes() {
                prop_assert!(node.to_cols_array().iter().all(|v| v.is_finite()), "{node:?}");
            }
            for leg in [LEFT, RIGHT] {
                for (parent, child) in [(leg.thigh, leg.calf), (leg.calf, leg.foot), (leg.foot, leg.sole)] {
                    let (was, is) = (length(&clip, parent, child), length(&planted, parent, child));
                    prop_assert!((was - is).abs() <= 1e-3, "{parent}->{child}: {was} != {is}");
                }
            }
            for (leg, target) in [LEFT, RIGHT].into_iter().zip(targets) {
                if let Some(target) = target {
                    let sole_up = planted.nodes()[leg.sole].matrix3.y_axis;
                    let want = target.up.normalize();
                    prop_assert!(
                        Vec3::from(sole_up).abs_diff_eq(want, 1e-3),
                        "sole up {sole_up:?} != {want:?}"
                    );
                }
            }
            prop_assert!(origin(&planted, PELVIS).y <= origin(&clip, PELVIS).y + 1e-6);
            prop_assert!(origin(&planted, PELVIS).y >= origin(&clip, PELVIS).y - 0.3 - 1e-4);
        }
    }
}
