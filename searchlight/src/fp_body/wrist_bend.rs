//! How far a wrist bends to fit the rifle: the hand swings about its grip point and the forearm
//! takes most of the bend.
//!
//! The clips hold the hands at the rifle's angle whatever the arm does, so looking down folds a
//! wrist right up. The hand's target is turned about its grip point before the arm reaches it: the
//! wrist keeps a share of the angle between the forearm and the hand, at most a limit, and the
//! forearm, elbow and shoulder follow. The hold nodes draw nothing, so after the arms are solved
//! each one is turned back about its own place, and the rifle and the magazine, which hang from
//! them, stay where the clips put them.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::anim::HandTarget;

use super::elbow_rest::{elbow_rest_of, outward_side};
use super::view_anchor::arms;
use crate::tuning::{ElbowRest, SHIPPED_WRIST_BEND, WristBend};

/// The passes that settle the hand's direction. Each moves it halfway to the direction the forearm
/// before it wants; four leave up to 5 degrees too much.
const PASSES: usize = 8;

/// How far along the way to the wanted direction a pass moves the hand.
const PASS_STEP: f32 = 0.5;

/// An angle, in radians, under which a hand is taken to lie along its forearm already.
const ALREADY_STRAIGHT: f32 = 1e-4;

#[cfg(test)]
thread_local! {
    static SWITCHED_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `draw` with the rule off on this thread, so a test can compare a body drawn with it and
/// without it.
#[cfg(test)]
pub(super) fn without<T>(draw: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SWITCHED_OFF.with(|off| off.set(self.0));
        }
    }
    let _restore = Restore(SWITCHED_OFF.with(|off| off.replace(true)));
    draw()
}

fn switched_on() -> bool {
    #[cfg(test)]
    if SWITCHED_OFF.with(std::cell::Cell::get) {
        return false;
    }
    true
}

/// One arm as the rule sees it, in the frame the elbow rule works in.
#[derive(Clone, Copy, Debug)]
pub(super) struct ArmPoints {
    /// The shoulder joint.
    pub(super) shoulder: Vec3,
    /// The grip point the hand is centred on.
    pub(super) grip: Vec3,
    /// The unit direction from the wrist to the grip point before the rule.
    pub(super) hand: Vec3,
    /// The distance from the wrist to the grip point.
    pub(super) hand_length: f32,
    /// The upper arm's and the forearm's lengths.
    pub(super) bones: (f32, f32),
    /// The direction the elbow closes toward, and whether it carries its side.
    pub(super) rest: ElbowRest,
    /// The side of the body the arm is on along X, +1 or -1, as `outward_side` gives it.
    pub(super) side: f32,
    /// The height the elbow rests on, if it has a surface.
    pub(super) surface: Option<f32>,
}

impl ArmPoints {
    /// Where the elbow is with the wrist at `wrist`: on the circle the elbow rule picks a side of.
    fn elbow(&self, wrist: Vec3) -> Vec3 {
        let (upper, fore) = self.bones;
        let chord = wrist - self.shoulder;
        let Some(along) = chord.try_normalize() else {
            return self.shoulder + self.rest.direction(self.side).normalize_or_zero() * upper;
        };
        let dist = chord.length();
        let reach =
            ((upper * upper - fore * fore + dist * dist) / (2.0 * dist)).clamp(-upper, upper);
        let radius = (upper * upper - reach * reach).max(0.0).sqrt();
        let direction = elbow_rest_of(
            self.rest,
            self.side,
            (self.shoulder, wrist),
            (upper, fore),
            self.surface,
        );
        let side = (direction - along * direction.dot(along)).normalize_or_zero();
        self.shoulder + along * reach + side * radius
    }

    /// The unit direction of the forearm, elbow to wrist, with the hand lying along `hand`.
    pub(super) fn forearm(&self, hand: Vec3) -> Vec3 {
        let wrist = self.grip - hand * self.hand_length;
        (wrist - self.elbow(wrist)).normalize_or_zero()
    }

    /// How much of the rule applies: 0 for a hold point that is not at a hand's own length from the
    /// wrist or a grip at the shoulder, 1 in the open, fading between. [`bend_hands`] also skips a
    /// hold point that hangs from a finger ([`holds_from_the_hand`]).
    pub(super) fn weight(&self, tuning: &WristBend) -> f32 {
        if !tuning.holds_at_hand_length(self.hand_length) {
            return 0.0;
        }
        let distance = self.grip.distance(self.shoulder);
        ((distance - tuning.gone_at) / (tuning.full_from - tuning.gone_at)).clamp(0.0, 1.0)
    }
}

/// Whether the hold point `hold` of `model` is a direct child of the hand bone `hand`. The rule is
/// off for a hold point that hangs from a finger: `lay_fists` rebuilds it from its parent after the
/// turns are undone, so the rifle and the magazine would turn with the hand.
pub(super) fn holds_from_the_hand(model: &Model, hand: usize, hold: usize) -> bool {
    model.nodes()[hold].parent == Some(hand)
}

/// `from` turned toward `to` by `fraction` of the angle between them.
fn toward(from: Vec3, to: Vec3, fraction: f32) -> Vec3 {
    Quat::IDENTITY.slerp(Quat::from_rotation_arc(from, to), fraction) * from
}

/// The turn, about the grip point, that puts the hand of `arm` where the rule wants it: the hand
/// lies at the angle to the forearm that is `tuning.share` of the natural one, at most the limit,
/// scaled by the arm's weight. The identity where the rule does not act.
pub(super) fn wrist_bend(arm: &ArmPoints, tuning: &WristBend) -> Quat {
    let weight = arm.weight(tuning);
    if weight <= 0.0 {
        return Quat::IDENTITY;
    }
    let natural = arm.hand;
    let natural_forearm = arm.forearm(natural);
    let keep = (natural_forearm.angle_between(natural) * tuning.share)
        .min(tuning.limit_degrees.to_radians());
    let mut hand = natural;
    for pass in 0..PASSES {
        let forearm = if pass == 0 {
            natural_forearm
        } else {
            arm.forearm(hand)
        };
        let angle = forearm.angle_between(hand);
        if !angle.is_finite() || angle < ALREADY_STRAIGHT {
            break;
        }
        let wanted = toward(forearm, hand, keep / angle);
        hand = toward(hand, wanted, PASS_STEP);
    }
    Quat::IDENTITY.slerp(Quat::from_rotation_arc(natural, hand), weight)
}

/// `targets`, the hand targets of `[left, right]` in the frame of `unsolved`, the pose before the
/// arms reach, turned about their grip points by [`wrist_bend`], and the turn each got, in that frame.
/// `laid` is the lean's transform, `floor` the surface each elbow rests on in the body's frame and
/// `rest` the direction the elbows close toward, as [`super::elbow_rest::direct_elbows`] has them.
pub(super) fn bend_hands(
    model: &Model,
    unsolved: &[Affine3A],
    laid: Affine3A,
    targets: [HandTarget; 2],
    (floor, rest): ([Option<f32>; 2], ElbowRest),
) -> ([HandTarget; 2], [Quat; 2]) {
    let mut bent = targets;
    let mut turns = [Quat::IDENTITY; 2];
    if !switched_on() {
        return (bent, turns);
    }
    let arms = arms(model);
    let place = |node: usize| Vec3::from(unsolved[node].translation);
    let at = |node: usize| laid.transform_point3(place(node));
    let outward = outward_side(&arms, &at);
    let lean = laid.to_scale_rotation_translation().1;
    for (index, (arm, side)) in [(arms.left, outward), (arms.right, -outward)]
        .into_iter()
        .enumerate()
    {
        if !holds_from_the_hand(model, arm.hand, arm.grip) {
            continue;
        }
        let target = targets[index];
        let goal = unsolved[target.anchor] * target.offset;
        let (_, goal_turn, _) = goal.to_scale_rotation_translation();
        let (_, clip_turn, _) = unsolved[arm.grip].to_scale_rotation_translation();
        let hold = place(arm.grip) - place(arm.hand);
        let Some(hand) = (goal_turn * clip_turn.inverse() * hold).try_normalize() else {
            continue;
        };
        let grip = Vec3::from(goal.translation);
        let points = ArmPoints {
            shoulder: at(arm.upper),
            grip: laid.transform_point3(grip),
            hand: lean * hand,
            hand_length: hold.length(),
            bones: (
                at(arm.upper).distance(at(arm.lower)),
                at(arm.lower).distance(at(arm.hand)),
            ),
            rest,
            side,
            surface: floor[index],
        };
        let turn = lean.inverse() * wrist_bend(&points, &SHIPPED_WRIST_BEND) * lean;
        if turn.angle_between(Quat::IDENTITY) <= f32::EPSILON {
            continue;
        }
        let about_the_grip = Affine3A::from_translation(grip)
            * Affine3A::from_quat(turn)
            * Affine3A::from_translation(-grip);
        bent[index].offset = unsolved[target.anchor].inverse() * about_the_grip * goal;
        turns[index] = turn;
    }
    (bent, turns)
}

/// Turns each hold node of `nodes`, the arms solved, back by the `turns` [`bend_hands`] gave it,
/// about its own place, so the rifle and the magazine placed by the hold nodes stay where they were.
pub(super) fn undo_turns(model: &Model, nodes: &mut [Affine3A], turns: [Quat; 2]) {
    let arms = arms(model);
    for (arm, turn) in [arms.left, arms.right].into_iter().zip(turns) {
        if turn == Quat::IDENTITY {
            continue;
        }
        let place = Vec3::from(nodes[arm.grip].translation);
        nodes[arm.grip] = Affine3A::from_translation(place)
            * Affine3A::from_quat(turn.inverse())
            * Affine3A::from_translation(-place)
            * nodes[arm.grip];
    }
}
