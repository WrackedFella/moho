//! Where an arm's elbow rests: swung toward a rest direction, stopped by the surface below it.
//!
//! The shoulder and the hand are both fixed, so an elbow can only swing around one circle between
//! them. The rule is worked out fresh every frame from the arm and the surface alone; the only
//! state is the height cap ([`ElbowSurfaces`]), which belongs to presentation.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::anim::{Animator, Arm, Arms, HandTarget};

use super::FramePose;
use super::view_anchor::arms;
use crate::tuning::ElbowRest;

/// The radius of the ball dropped to find the surface under an elbow, in metres.
pub(crate) const ELBOW_BALL_RADIUS: f32 = 0.05;

/// A circle smaller than this, in metres, is an arm with no side: it is straight.
const STRAIGHT: f32 = 1e-3;

/// The share of the rest direction's length its part square to the shoulder-to-hand line must have
/// for the arm to have a side, on a body that does not carry the side.
const SQUARE_SHARE: f32 = 1e-3;

/// Whether `direction` is one the engine takes: finite and not zero.
fn is_direction(direction: Vec3) -> bool {
    direction.is_finite() && direction != Vec3::ZERO
}

/// The direction of the elbow of an arm from `shoulder` to `wrist` with bones of `upper_len` and
/// `fore_len`, square to the shoulder-to-wrist line: the elbow swings toward `rest_dir` and never
/// closes past it, and a surface at `surface_height` (the height the elbow rests on) stops it
/// sooner, by the smaller turn that puts the elbow on it. A surface the arm cannot reach leaves the
/// elbow at its closing limit, and one it cannot get under puts the elbow at the top of its circle.
///
/// The result is always finite and not zero. Where the arm gives no side (it lies along
/// `rest_dir`, the wrist is on the shoulder, or the arm is straight) it is `rest_dir` itself, which
/// is a non-zero constant, and the engine picks the side.
#[cfg(test)]
pub(crate) fn elbow_rest(
    shoulder: Vec3,
    wrist: Vec3,
    upper_len: f32,
    fore_len: f32,
    rest_dir: Vec3,
    surface_height: Option<f32>,
) -> Vec3 {
    let direction = rule(
        (shoulder, wrist),
        (upper_len, fore_len),
        (rest_dir, None),
        surface_height,
    )
    .filter(|direction| is_direction(*direction));
    direction.unwrap_or(rest_dir)
}

/// [`elbow_rest`] for an arm on `side` (+1 or -1 along X, as [`outward_side`] gives it) of a body
/// whose rest direction is `rest`: where `rest` carries the side, the elbow keeps it as the hand
/// moves, and the arm has a side wherever it points but opposite to the reference direction.
pub(crate) fn elbow_rest_of(
    rest: ElbowRest,
    side: f32,
    (shoulder, wrist): (Vec3, Vec3),
    (upper_len, fore_len): (f32, f32),
    surface_height: Option<f32>,
) -> Vec3 {
    let rest_dir = rest.direction(side);
    let direction = rule(
        (shoulder, wrist),
        (upper_len, fore_len),
        (rest_dir, rest.carried_from(side)),
        surface_height,
    )
    .filter(|direction| is_direction(*direction));
    direction.unwrap_or(rest_dir)
}

/// The direction the elbow closes to with nothing in the way, square to the unit `along`, or `None`
/// where the arm gives no side. Carried from `from`, it is the rest direction's part square to
/// `from`, turned with the arm by the turn that takes `from` to `along`.
fn closing_limit(along: Vec3, rest_dir: Vec3, carried_from: Option<Vec3>) -> Option<Vec3> {
    let Some(from) = carried_from else {
        let square = rest_dir - along * rest_dir.dot(along);
        return (square.length() > rest_dir.length() * SQUARE_SHARE).then(|| square.normalize());
    };
    let side = (rest_dir - from * rest_dir.dot(from)).try_normalize()?;
    Some(Quat::from_rotation_arc(from, along) * side)
}

/// [`elbow_rest`], or `None` where the arm gives no side. `carried_from` is the reference arm
/// direction the side is carried from, if the body carries it.
fn rule(
    (shoulder, wrist): (Vec3, Vec3),
    (upper_len, fore_len): (f32, f32),
    (rest_dir, carried_from): (Vec3, Option<Vec3>),
    surface_height: Option<f32>,
) -> Option<Vec3> {
    let chord = wrist - shoulder;
    let dist = chord.length();
    if !dist.is_finite() || dist <= f32::EPSILON {
        return None;
    }
    let along = chord / dist;
    let limit = closing_limit(along, rest_dir, carried_from)?;
    let reach = (upper_len * upper_len - fore_len * fore_len + dist * dist) / (2.0 * dist);
    let radius = (upper_len * upper_len - reach * reach).max(0.0).sqrt();
    let bent = radius > STRAIGHT;
    if !bent {
        return None;
    }
    let Some(surface) = surface_height else {
        return Some(limit);
    };
    let centre = shoulder.y + along.y * reach;
    if centre + radius * limit.y >= surface {
        return Some(limit);
    }
    let quarter = along.cross(limit);
    let (a, b) = (limit.y, quarter.y);
    let span = a.hypot(b);
    let wanted = (surface - centre) / radius;
    let phase = b.atan2(a);
    let turn = if span <= f32::EPSILON || wanted >= span {
        phase
    } else {
        let spread = (wanted / span).clamp(-1.0, 1.0).acos();
        [phase + spread, phase - spread]
            .into_iter()
            .map(wrap)
            .min_by(|x, y| x.abs().total_cmp(&y.abs()))?
    };
    let (sin, cos) = turn.sin_cos();
    Some(limit * cos + quarter * sin)
}

/// `angle` in radians brought into `[-pi, pi]`.
fn wrap(angle: f32) -> f32 {
    let turns = angle / std::f32::consts::TAU;
    (turns - turns.round()) * std::f32::consts::TAU
}

/// The height an elbow rests at, from a ball that a drop of up to `max_distance` from height
/// `from_y` let fall `reach` metres. `None` when nothing was below (the full distance) and when
/// the ball started against something (0): beside a wall, a 0 read as a height would lift the
/// elbow to the shoulder.
pub(crate) fn surface_from_reach(from_y: f32, reach: f32, max_distance: f32) -> Option<f32> {
    let open = reach >= max_distance - 1e-4;
    (reach > 0.0 && !open).then_some(from_y - reach)
}

/// The surface heights the two elbows rest on, `[left, right]`, held by the stage for the player's
/// body. It is presentation smoothing (ADR-0011 rule 4): nothing in the sim reads it and nothing
/// is written back.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ElbowSurfaces {
    held: [Option<f32>; 2],
}

impl ElbowSurfaces {
    /// Takes this frame's `reads` and gives the heights to rest on. A surface that rises is
    /// followed at once, so an elbow never sinks in; one that falls away, or goes, is followed at
    /// `drop_speed` metres per second over `seconds` at most.
    pub(crate) fn advance(
        &mut self,
        reads: [Option<f32>; 2],
        seconds: f32,
        drop_speed: f32,
    ) -> [Option<f32>; 2] {
        let step = drop_speed * seconds;
        self.held = [0, 1].map(|arm| match (self.held[arm], reads[arm]) {
            (held, None) => held.map(|height| height - step),
            (None, read) => read,
            (Some(held), Some(read)) => Some(read.max(held - step)),
        });
        self.held
    }

    /// Forgets the held heights, as when the body stops being prone.
    pub(crate) fn reset(&mut self) {
        self.held = [None; 2];
    }
}

/// Where each arm's shoulder and elbow are in the world in `pose`, `[left, right]`.
pub(crate) fn arm_places(model: &Model, pose: &FramePose) -> [[Vec3; 2]; 2] {
    let arms = arms(model);
    [arms.left, arms.right]
        .map(|arm| [arm.upper, arm.lower].map(|node| Vec3::from(pose.world(node).translation)))
}

/// The ground under the player's body as a pose is drawn: the heights the elbows rest on, in the
/// world, and where the body's origin is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Ground {
    /// The world height each elbow rests on, `[left, right]`; `None` for no surface.
    pub(crate) heights: [Option<f32>; 2],
    /// The height of the body's origin in the world, when the caller places it (the observer);
    /// `None` when the pose pins the body under the eye.
    pub(crate) root_y: Option<f32>,
}

impl Ground {
    /// No surface under either elbow.
    pub(crate) const NONE: Self = Self {
        heights: [None; 2],
        root_y: None,
    };

    /// The heights in the body's own frame, its origin being at `root_y` unless the ground says.
    pub(super) fn local(&self, root_y: f32) -> [Option<f32>; 2] {
        let root = self.root_y.unwrap_or(root_y);
        self.heights
            .map(|height| height.map(|height| height - root))
    }
}

/// Where `arm`'s wrist ends up when its hand is on `target`, in the frame of `unsolved`, the pose
/// before the arms reach. It is worked out as the engine's arm solve does: the target's place less
/// the grip's offset from the wrist, turned by the turn the hand makes to meet the target. Where
/// the target is in reach this is the solved pose's wrist; where it is not, the engine straightens
/// the arm and the rule finds no circle there, so the place needs no clamp.
pub(super) fn wrist_on_target(unsolved: &[Affine3A], arm: &Arm, target: &HandTarget) -> Vec3 {
    let goal = unsolved[target.anchor] * target.offset;
    let place = |node: usize| Vec3::from(unsolved[node].translation);
    let (_, clip_turn, _) = unsolved[arm.grip].to_scale_rotation_translation();
    let (_, target_turn, _) = goal.to_scale_rotation_translation();
    let turn = target_turn * clip_turn.inverse();
    Vec3::from(goal.translation) - turn * (place(arm.grip) - place(arm.hand))
}

/// The side of the body the left arm's elbow closes toward along X, +1 or -1, as the shoulders
/// lie in the frame `at` reads nodes in.
pub(super) fn outward_side(arms: &Arms, at: &impl Fn(usize) -> Vec3) -> f32 {
    if at(arms.left.upper).x >= at(arms.right.upper).x {
        1.0
    } else {
        -1.0
    }
}

/// Gives `animator`, whose arms and hand targets are set, an elbow direction for each arm.
///
/// `unsolved` is the pose of `animator` before the arms reach their targets: the shoulders and bone
/// lengths are read from it, and the wrists are worked out from the targets
/// ([`wrist_on_target`]), so no pose is solved here. The rule is worked out on the leaned body,
/// the way it is drawn: `laid` is the lean's transform, and `floor`, in the body's frame, is
/// upright. The direction is turned back by the lean's rotation, because the arms are solved before
/// the lean is laid on. The elbows close toward `rest`, the stance's value. An arm with no target
/// gets no direction.
pub(super) fn direct_elbows(
    model: &Model,
    animator: &mut Animator,
    unsolved: &[Affine3A],
    laid: Affine3A,
    floor: [Option<f32>; 2],
    rest: ElbowRest,
) {
    let targets = animator.hand_targets();
    let at = |node: usize| laid.transform_point3(Vec3::from(unsolved[node].translation));
    let arms = arms(model);
    let outward = outward_side(&arms, &at);
    let unlean = laid.to_scale_rotation_translation().1.inverse();
    let direction = |arm: &Arm, target: Option<HandTarget>, side: f32, surface: Option<f32>| {
        target.map(|target| {
            let (shoulder, elbow, hand) = (at(arm.upper), at(arm.lower), at(arm.hand));
            let wrist = laid.transform_point3(wrist_on_target(unsolved, arm, &target));
            #[cfg(test)]
            worked::record(arm.hand, wrist);
            let leaned = elbow_rest_of(
                rest,
                side,
                (shoulder, wrist),
                (shoulder.distance(elbow), elbow.distance(hand)),
                surface,
            );
            unlean * leaned
        })
    };
    let (left, right) = (
        direction(&arms.left, targets[0], outward, floor[0]),
        direction(&arms.right, targets[1], -outward, floor[1]),
    );
    animator.set_elbow_directions(left, right);
}

/// The wrists [`direct_elbows`] worked the rule from, kept so a test can compare them with the
/// wrists a pose is drawn with.
#[cfg(test)]
pub(super) mod worked {
    use std::cell::RefCell;

    use glam::Vec3;

    thread_local! {
        static WRISTS: RefCell<Vec<(usize, Vec3)>> = const { RefCell::new(Vec::new()) };
    }

    pub(in crate::fp_body) fn record(hand: usize, wrist: Vec3) {
        WRISTS.with(|wrists| wrists.borrow_mut().push((hand, wrist)));
    }

    /// The wrist, in the leaned frame, the latest call worked out for the hand node `hand`.
    pub(in crate::fp_body) fn latest(hand: usize) -> Option<Vec3> {
        WRISTS.with(|wrists| {
            wrists
                .borrow()
                .iter()
                .rev()
                .find_map(|(node, wrist)| (*node == hand).then_some(*wrist))
        })
    }
}
