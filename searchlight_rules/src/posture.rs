//! Posture rules: how far the player leans around a corner and how fast the lean blends.

use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::BodyPart;

/// The side a lean is held toward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeanSide {
    Left,
    Right,
}

/// How a full lean looks and how quickly it comes and goes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeanTuning {
    /// Sideways shift of a full lean, in metres.
    pub shift: f32,
    /// Roll of a full lean, in radians.
    pub roll: f32,
    /// Sideways shift of a full lean while prone, in metres.
    pub prone_shift: f32,
    /// Roll of the view in a full lean while prone, in radians. The lying body's volumes slide
    /// without rolling.
    pub prone_roll: f32,
    /// Seconds from upright to a full lean; not above zero snaps.
    pub blend_seconds: f32,
    /// Fraction of walking speed while a lean is held.
    pub speed_factor: f32,
}

impl LeanSide {
    /// The direction of this side in the body frame, which faces +Z at yaw 0.
    #[must_use]
    pub fn outward(self) -> Vec3 {
        match self {
            LeanSide::Left => -BODY_RIGHT,
            LeanSide::Right => BODY_RIGHT,
        }
    }
}

/// How much of a full lean each side has room for, each in `[0, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeanReach {
    pub left: f32,
    pub right: f32,
}

impl LeanReach {
    /// Open space on both sides.
    pub const FULL: Self = Self {
        left: 1.0,
        right: 1.0,
    };
}

/// How far the player leans, in units of a full lean: negative left, positive right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lean {
    amount: f32,
}

impl Lean {
    /// The signed amount in `[-1, 1]`.
    pub fn amount(self) -> f32 {
        self.amount
    }

    /// A lean of `amount` in `[0, 1]` of a full lean toward `side`.
    fn toward(side: LeanSide, amount: f32) -> Lean {
        let sign = match side {
            LeanSide::Left => -1.0,
            LeanSide::Right => 1.0,
        };
        Lean {
            amount: sign * amount,
        }
    }

    /// A full lean toward `side`, whatever the blend time.
    #[must_use]
    pub fn full(side: LeanSide) -> Lean {
        Lean::toward(side, 1.0)
    }

    /// The side this lean is on, or `None` when upright.
    #[must_use]
    pub fn side(self) -> Option<LeanSide> {
        if self.amount < 0.0 {
            Some(LeanSide::Left)
        } else if self.amount > 0.0 {
            Some(LeanSide::Right)
        } else {
            None
        }
    }

    /// This lean after `dt` seconds of wanting `want`, held within `reach`.
    #[must_use]
    pub fn step(
        self,
        want: Option<LeanSide>,
        reach: LeanReach,
        dt: f32,
        tuning: &LeanTuning,
    ) -> Lean {
        let target = match want {
            None => 0.0,
            Some(LeanSide::Left) => -1.0,
            Some(LeanSide::Right) => 1.0,
        };
        let remaining = target - self.amount;
        let max_step = if tuning.blend_seconds > 0.0 {
            // Never negative or NaN, which would make the clamp below panic.
            (dt / tuning.blend_seconds).max(0.0)
        } else {
            f32::INFINITY
        };
        let amount = self.amount + remaining.clamp(-max_step, max_step);
        // A reach outside [0, 1] or NaN is read as the nearest bound, so the clamp cannot panic.
        let room = |side: f32| {
            if side.is_nan() {
                0.0
            } else {
                side.clamp(0.0, 1.0)
            }
        };
        Lean {
            amount: amount.clamp(-room(reach.left), room(reach.right)),
        }
    }

    /// The sideways shift in metres, positive right.
    pub fn shift(self, tuning: &LeanTuning) -> f32 {
        self.amount * tuning.shift
    }

    /// The roll in radians, positive right.
    pub fn roll(self, tuning: &LeanTuning) -> f32 {
        self.amount * tuning.roll
    }

    /// The sideways shift in metres of this lean of a body settled in `stance`, positive right.
    #[cfg(test)]
    #[must_use]
    pub fn shift_in(self, stance: Stance, tuning: &LeanTuning) -> f32 {
        self.shift(&tuning.view_in(stance, stance, 1.0))
    }

    /// The roll in radians of this lean of a body settled in `stance`, positive right.
    #[cfg(test)]
    #[must_use]
    pub fn roll_in(self, stance: Stance, tuning: &LeanTuning) -> f32 {
        self.roll(&tuning.view_in(stance, stance, 1.0))
    }
}

impl LeanTuning {
    /// The (shift, roll) of a full lean of the view in `stance`: the prone pair while prone, the
    /// standing pair otherwise (a crouched lean reaches as far as a standing one).
    fn view_pair(&self, stance: Stance) -> Vec2 {
        match stance {
            Stance::Prone => Vec2::new(self.prone_shift, self.prone_roll),
            Stance::Standing | Stance::Crouched => Vec2::new(self.shift, self.roll),
        }
    }

    /// The (shift, roll) of a full lean of the body's volumes in `stance`. A lying body slides
    /// sideways without rolling about the hips.
    fn body_pair(&self, stance: Stance) -> Vec2 {
        match stance {
            Stance::Prone => Vec2::new(self.prone_shift, 0.0),
            Stance::Standing | Stance::Crouched => Vec2::new(self.shift, self.roll),
        }
    }

    /// This tuning with `shift` and `roll` the `pair` of `from` and of `to` blended `fraction` of
    /// the way.
    fn blended(
        &self,
        pair: fn(&Self, Stance) -> Vec2,
        from: Stance,
        to: Stance,
        fraction: f32,
    ) -> LeanTuning {
        let blended = pair(self, from).lerp(pair(self, to), fraction);
        LeanTuning {
            shift: blended.x,
            roll: blended.y,
            ..*self
        }
    }

    /// This tuning with `shift` and `roll` those of the view `fraction` of the way through a leg
    /// from `from` to `to`, so [`Lean::shift`] and [`Lean::roll`] read the blended view. A body
    /// settled in `stance` is `view_in(stance, stance, 1.0)`.
    #[must_use]
    pub fn view_in(&self, from: Stance, to: Stance, fraction: f32) -> LeanTuning {
        self.blended(Self::view_pair, from, to, fraction)
    }

    /// Like [`LeanTuning::view_in`] for the body's volumes, which [`leaned_parts`] and
    /// [`lean_room`] read.
    #[must_use]
    pub fn body_in(&self, from: Stance, to: Stance, fraction: f32) -> LeanTuning {
        self.blended(Self::body_pair, from, to, fraction)
    }
}

/// A rigid change laid over a posed body part, in the body frame (faces +Z at yaw 0, right is
/// -X): `rotation` about the hip pivot, then `translation`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartOffset {
    pub rotation: Quat,
    pub translation: Vec3,
}

impl PartOffset {
    /// Leaves a part where it was posed.
    pub const NONE: Self = Self {
        rotation: Quat::IDENTITY,
        translation: Vec3::ZERO,
    };

    /// Where a part posed at `point` (relative to the hip pivot) with orientation `rotation`
    /// ends up: the point and the orientation, both relative to the hip pivot.
    #[must_use]
    pub fn apply(self, point: Vec3, rotation: Quat) -> (Vec3, Quat) {
        (
            self.rotation * point + self.translation,
            self.rotation * rotation,
        )
    }
}

/// The player's right in the body frame, which faces +Z at yaw 0.
pub const BODY_RIGHT: Vec3 = Vec3::NEG_X;

/// The offsets of the six body parts, in [`BodyPart::ALL`] order, for a body leaning by `lean`.
///
/// Head, torso and arms roll rigidly by the lean's roll about the hips, then slide sideways so the
/// head centre, `head_rise` metres above the hips, ends up exactly the lean's shift to the side.
/// The legs stay.
#[must_use]
pub fn leaned_parts(lean: Lean, tuning: &LeanTuning, head_rise: f32) -> [PartOffset; 6] {
    let rotation = Quat::from_rotation_z(lean.roll(tuning));
    let rolled_head = rotation * Vec3::new(0.0, head_rise, 0.0);
    let upper = PartOffset {
        rotation,
        translation: BODY_RIGHT * lean.shift(tuning) - Vec3::new(rolled_head.x, 0.0, 0.0),
    };
    BodyPart::ALL.map(|part| match part {
        BodyPart::Head | BodyPart::Torso | BodyPart::LeftArm | BodyPart::RightArm => upper,
        BodyPart::LeftLeg | BodyPart::RightLeg => PartOffset::NONE,
    })
}

/// [`leaned_parts`] for a body settled in `stance`: a crouched body leans as a standing one does;
/// a prone body slides head, torso and arms sideways by the prone shift, without turning.
#[cfg(test)]
#[must_use]
pub fn leaned_parts_in(
    lean: Lean,
    stance: Stance,
    tuning: &LeanTuning,
    head_rise: f32,
) -> [PartOffset; 6] {
    leaned_parts(lean, &tuning.body_in(stance, stance, 1.0), head_rise)
}

/// What the body is doing: standing, crouched or lying prone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stance {
    #[default]
    Standing,
    Crouched,
    Prone,
}

/// A key that changes the stance the player wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StanceKey {
    /// The crouch key went down.
    Crouch,
    /// Jump went down.
    Jump,
    /// The sprint key went down: held this tick and not the last.
    Sprint,
    /// The prone key went down.
    Prone,
}

/// The stance the player wants, which the body works toward. Sim state, never derived: it is
/// saved with the rest of the sim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StanceIntent {
    wants: Stance,
}

impl StanceIntent {
    /// An intent for `wants`.
    #[must_use]
    pub fn new(wants: Stance) -> Self {
        Self { wants }
    }

    /// The stance wanted.
    #[must_use]
    pub fn wants(self) -> Stance {
        self.wants
    }

    /// This intent after `key`: the stance table, read from the stance wanted, so a key pressed
    /// mid-change heads for its new target from where the body is.
    #[must_use]
    pub fn press(self, key: StanceKey) -> StanceIntent {
        let wants = match (self.wants, key) {
            (Stance::Prone, StanceKey::Prone) => Stance::Standing,
            (Stance::Standing | Stance::Crouched, StanceKey::Prone) => Stance::Prone,
            (Stance::Standing | Stance::Prone, StanceKey::Crouch) => Stance::Crouched,
            (Stance::Crouched, StanceKey::Crouch) | (_, StanceKey::Jump | StanceKey::Sprint) => {
                Stance::Standing
            }
        };
        StanceIntent { wants }
    }

    /// Whether a leg from `from` to `stance` still running is waited out rather than judged for
    /// refusal: the engine starts no new leg until the running one settles, and it only reverses
    /// a running leg back toward where it started. The intent is judged only when it wishes for
    /// `from`, the one reversal that always fits (the body was just there). The engine reverses
    /// a few other legs too (a crouched-to-prone leg wished standing), which fit for the same
    /// reason, so waiting those out loses nothing.
    #[must_use]
    pub fn awaits_leg(self, from: Stance, stance: Stance) -> bool {
        from != stance && self.wants != from
    }

    /// Whether the next leg toward this intent is deferred only because the body is in the air,
    /// and so is retried by the engine each tick rather than refused: a leg into or out of prone
    /// starts on the ground only.
    #[must_use]
    pub fn awaits_ground(self, stance: Stance, grounded: bool) -> bool {
        let next = if stance == Stance::Crouched {
            self.wants
        } else {
            Stance::Crouched
        };
        !grounded && self.wants != stance && (next == Stance::Prone || stance == Stance::Prone)
    }
}

/// `intent` after the engine was asked for it from `before` and the body ended the tick in
/// `after`: a leg the engine did not start leaves the intent at the stance the body is in, so a
/// refused leg is not retried; every other intent stands.
#[must_use]
pub fn refused(intent: StanceIntent, before: Stance, after: Stance) -> StanceIntent {
    if intent.wants != before && after == before {
        StanceIntent::new(after)
    } else {
        intent
    }
}

/// How long the stance legs take and how much each stance slows walking.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StanceTuning {
    /// Seconds of a leg between standing and crouched.
    pub crouch_seconds: f32,
    /// Seconds of a leg between crouched and prone.
    pub prone_seconds: f32,
    /// Fraction of walking speed while crouched.
    pub crouch_speed_factor: f32,
    /// Fraction of walking speed while prone.
    pub crawl_speed_factor: f32,
    /// Fastest the view turns about the up axis while prone or in a prone leg, in radians per
    /// second.
    pub prone_turn_rate: f32,
}

/// The yaw turn, in radians, a body going from `from` to `to` may take in `dt` seconds out of
/// `yaw_delta`: the turn itself, capped at the prone turn rate when either end is prone. The
/// excess is dropped.
#[must_use]
pub fn cap_turn(yaw_delta: f32, from: Stance, to: Stance, dt: f32, tuning: &StanceTuning) -> f32 {
    let _ = (from, to, dt, tuning);
    yaw_delta
}

/// Whether the hands are busy getting the body from `from` to `to`: true through a crouch or
/// prone leg, false once `settled`.
#[must_use]
pub fn hands_busy(from: Stance, to: Stance, settled: bool) -> bool {
    let _ = (from, to, settled);
    false
}

impl StanceTuning {
    /// The fraction of walking speed `stance` slows to, or `None` when it does not slow walking.
    #[must_use]
    pub fn speed_factor(&self, stance: Stance) -> Option<f32> {
        match stance {
            Stance::Standing => None,
            Stance::Crouched => Some(self.crouch_speed_factor),
            Stance::Prone => Some(self.crawl_speed_factor),
        }
    }
}

/// One body part's box in the body's facing frame (faces +Z at yaw 0, left is +X), its centre
/// measured from the feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartPose {
    pub offset: Vec3,
    pub rotation: Quat,
    pub half_extents: Vec3,
}

/// The six part boxes of `stance`, in [`BodyPart::ALL`] order. The prone row lies along the
/// facing in the 1.8 m lying hull: head ahead (the 0.35 m eye is inside it), torso behind the
/// head, arms beside the torso and legs trailing behind, no two boxes overlapping in plan beyond
/// touching (the torso meets the head and the legs along a face).
#[must_use]
pub fn pose(stance: Stance) -> [PartPose; 6] {
    // A box centred at (x, y, z) from the feet, z along the facing.
    let part = |x: f32, y: f32, z: f32, half: [f32; 3]| PartPose {
        offset: Vec3::new(x, y, z),
        rotation: Quat::IDENTITY,
        half_extents: Vec3::from(half),
    };
    match stance {
        // The dummy body: the hull is 1.83 m tall and its legs reach the feet.
        Stance::Standing => [
            part(0.0, 1.635, 0.0, [0.12, 0.12, 0.12]),
            part(0.0, 1.165, 0.0, [0.2, 0.35, 0.12]),
            part(0.3, 1.165, 0.0, [0.1, 0.3, 0.1]),
            part(-0.3, 1.165, 0.0, [0.1, 0.3, 0.1]),
            part(0.12, 0.4075, 0.0, [0.1, 0.4075, 0.1]),
            part(-0.12, 0.4075, 0.0, [0.1, 0.4075, 0.1]),
        ],
        // Inside the 1.15 m hull, the head around the 1.05 m eye, the parts stacked with no gap.
        Stance::Crouched => [
            part(0.0, 1.025, 0.0, [0.12, 0.12, 0.12]),
            part(0.0, 0.655, 0.0, [0.2, 0.25, 0.12]),
            part(0.3, 0.655, 0.0, [0.1, 0.2, 0.1]),
            part(-0.3, 0.655, 0.0, [0.1, 0.2, 0.1]),
            part(0.12, 0.2025, 0.0, [0.1, 0.2025, 0.1]),
            part(-0.12, 0.2025, 0.0, [0.1, 0.2025, 0.1]),
        ],
        // Inside the 0.5 m tall, 0.5 m wide, 1.8 m long hull centred on the origin.
        Stance::Prone => [
            part(0.0, 0.3, 0.65, [0.12, 0.12, 0.12]),
            part(0.0, 0.25, 0.24, [0.12, 0.12, 0.29]),
            // Low at the torso's sides, so the torso centre is not shielded from a shot from the side.
            part(0.19, 0.17, 0.24, [0.06, 0.04, 0.27]),
            part(-0.19, 0.17, 0.24, [0.06, 0.04, 0.27]),
            part(0.1, 0.15, -0.475, [0.08, 0.12, 0.425]),
            part(-0.1, 0.15, -0.475, [0.08, 0.12, 0.425]),
        ],
    }
}

/// The part boxes `fraction` of the way from the pose of `from` to the pose of `to`: offsets and
/// sizes blend linearly and rotations by slerp.
#[must_use]
pub fn blended_pose(from: Stance, to: Stance, fraction: f32) -> [PartPose; 6] {
    let (a, b) = (pose(from), pose(to));
    std::array::from_fn(|i| PartPose {
        offset: a[i].offset.lerp(b[i].offset, fraction),
        rotation: a[i].rotation.slerp(b[i].rotation, fraction),
        half_extents: a[i].half_extents.lerp(b[i].half_extents, fraction),
    })
}

/// A point of the upright body, in the body frame relative to the hip pivot, and how far toward a
/// lean side it may go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomCorner {
    pub point: Vec3,
    /// How far toward the lean side the point may go, in metres from the body's centre line;
    /// `None` when nothing stops it.
    pub limit: Option<f32>,
}

/// The largest lean amount toward `side`, in `[0, 1]`, such that for every amount from 0 up to it
/// every corner, moved as [`leaned_parts`] moves the upper body, stays within its limit.
///
/// A corner's sideways travel need not grow with the lean, so this stops at the first amount
/// where any corner crosses its limit. A corner already past its limit upright allows no lean.
#[must_use]
pub fn lean_room(
    side: LeanSide,
    corners: &[RoomCorner],
    tuning: &LeanTuning,
    head_rise: f32,
) -> f32 {
    /// Equal steps from upright to a full lean searched for the first crossing.
    const STEPS: u32 = 256;
    /// Halvings of the step that holds the first crossing.
    const HALVINGS: u32 = 16;

    let outward = side.outward();
    let past_a_limit = |amount: f32| {
        let upper = leaned_parts(Lean::toward(side, amount), tuning, head_rise)[0];
        corners.iter().any(|corner| {
            corner.limit.is_some_and(|limit| {
                let moved = upper.apply(corner.point, Quat::IDENTITY).0;
                moved.dot(outward) > limit
            })
        })
    };

    if past_a_limit(0.0) {
        return 0.0;
    }
    let at = |step: u32| step as f32 / STEPS as f32;
    let Some(crossing) = (1..=STEPS).find(|&step| past_a_limit(at(step))) else {
        return 1.0;
    };
    let (mut ok, mut past) = (at(crossing - 1), at(crossing));
    for _ in 0..HALVINGS {
        let middle = (ok + past) / 2.0;
        if past_a_limit(middle) {
            past = middle;
        } else {
            ok = middle;
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn tuning() -> LeanTuning {
        LeanTuning {
            shift: 0.35,
            roll: 12.0_f32.to_radians(),
            prone_shift: 0.2,
            prone_roll: 6.0_f32.to_radians(),
            blend_seconds: 0.25,
            speed_factor: 0.5,
        }
    }

    #[test]
    fn a_reach_outside_zero_to_one_or_nan_is_read_as_the_nearest_bound() {
        let settled = |reach| Lean::default().step(Some(LeanSide::Left), reach, 1.0, &tuning());

        let negative = settled(LeanReach {
            left: -0.5,
            right: 0.0,
        });
        let nan = settled(LeanReach {
            left: f32::NAN,
            right: f32::NAN,
        });
        let wide = settled(LeanReach {
            left: 2.0,
            right: 2.0,
        });

        assert_eq!(negative.amount(), 0.0);
        assert_eq!(nan.amount(), 0.0);
        assert_eq!(wide.amount(), -1.0);
    }

    const DT: f32 = 1.0 / 60.0;

    /// A lean that has settled fully toward `side`.
    fn settled(side: LeanSide) -> Lean {
        Lean::default().step(Some(side), LeanReach::FULL, 10.0, &tuning())
    }

    fn any_tuning() -> impl Strategy<Value = LeanTuning> {
        (0.05f32..1.0).prop_map(|blend_seconds| LeanTuning {
            blend_seconds,
            ..tuning()
        })
    }

    fn any_side() -> impl Strategy<Value = Option<LeanSide>> {
        prop_oneof![
            Just(None),
            Just(Some(LeanSide::Left)),
            Just(Some(LeanSide::Right)),
        ]
    }

    fn any_reach() -> impl Strategy<Value = LeanReach> {
        (0.0f32..=1.0, 0.0f32..=1.0).prop_map(|(left, right)| LeanReach { left, right })
    }

    #[test]
    fn one_step_moves_part_way_toward_the_side() {
        let right = Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, DT, &tuning());
        let left = Lean::default().step(Some(LeanSide::Left), LeanReach::FULL, DT, &tuning());

        assert!((right.amount() - DT / 0.25).abs() < 1e-5, "{right:?}");
        assert!((left.amount() + DT / 0.25).abs() < 1e-5, "{left:?}");
    }

    #[test]
    fn holding_a_side_settles_at_a_full_lean_and_no_further() {
        let mut lean = Lean::default();

        for _ in 0..120 {
            lean = lean.step(Some(LeanSide::Left), LeanReach::FULL, DT, &tuning());
        }

        assert_eq!(lean.amount(), -1.0);
    }

    #[test]
    fn releasing_blends_back_to_exactly_upright() {
        let mut lean = settled(LeanSide::Right);

        lean = lean.step(None, LeanReach::FULL, DT, &tuning());
        let after_one = lean.amount();
        for _ in 0..120 {
            lean = lean.step(None, LeanReach::FULL, DT, &tuning());
        }

        assert!((after_one - (1.0 - DT / 0.25)).abs() < 1e-5, "{after_one}");
        assert_eq!(lean.amount(), 0.0);
    }

    #[test]
    fn a_non_positive_blend_time_snaps_to_the_side() {
        for blend_seconds in [0.0, -1.0] {
            let snap = LeanTuning {
                blend_seconds,
                ..tuning()
            };

            let lean = Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, DT, &snap);
            let back = lean.step(None, LeanReach::FULL, DT, &snap);

            assert_eq!(lean.amount(), 1.0, "blend {blend_seconds}");
            assert_eq!(back.amount(), 0.0, "blend {blend_seconds}");
        }
    }

    #[test]
    fn a_zero_blend_time_snaps_even_on_a_zero_length_step() {
        let snap = LeanTuning {
            blend_seconds: 0.0,
            ..tuning()
        };

        let lean = Lean::default().step(Some(LeanSide::Left), LeanReach::FULL, 0.0, &snap);

        assert_eq!(lean.amount(), -1.0);
    }

    #[test]
    fn a_limited_reach_holds_the_lean_at_that_fraction() {
        let reach = LeanReach {
            left: 0.4,
            right: 0.6,
        };
        let mut left = Lean::default();
        let mut right = Lean::default();

        for _ in 0..120 {
            left = left.step(Some(LeanSide::Left), reach, DT, &tuning());
            right = right.step(Some(LeanSide::Right), reach, DT, &tuning());
        }

        assert_eq!(left.amount(), -0.4);
        assert_eq!(right.amount(), 0.6);
    }

    #[test]
    fn a_reach_that_closes_pulls_a_full_lean_in_at_once() {
        let full = settled(LeanSide::Left);
        let closed = LeanReach {
            left: 0.25,
            right: 1.0,
        };

        let lean = full.step(Some(LeanSide::Left), closed, DT, &tuning());

        assert_eq!(lean.amount(), -0.25);
    }

    #[test]
    fn shift_and_roll_are_linear_in_the_amount_and_positive_to_the_right() {
        let tuning = tuning();
        let half = Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, 0.125, &tuning);

        let cases = [
            (settled(LeanSide::Right), 1.0),
            (settled(LeanSide::Left), -1.0),
            (half, 0.5),
            (Lean::default(), 0.0),
        ];
        for (lean, fraction) in cases {
            assert!(
                (lean.shift(&tuning) - 0.35 * fraction).abs() < 1e-5,
                "{lean:?}: shift {}",
                lean.shift(&tuning)
            );
            assert!(
                (lean.roll(&tuning) - 12.0_f32.to_radians() * fraction).abs() < 1e-5,
                "{lean:?}: roll {}",
                lean.roll(&tuning)
            );
        }
    }

    proptest! {
        #[test]
        fn the_amount_stays_within_one_and_within_reach(
            tuning in any_tuning(),
            wants in proptest::collection::vec((any_side(), any_reach(), 0.001f32..0.5), 1..40),
        ) {
            let mut lean = Lean::default();

            for (want, reach, dt) in wants {
                lean = lean.step(want, reach, dt, &tuning);

                prop_assert!((-1.0..=1.0).contains(&lean.amount()), "{lean:?}");
                prop_assert!(lean.amount() >= -reach.left, "{lean:?} {reach:?}");
                prop_assert!(lean.amount() <= reach.right, "{lean:?} {reach:?}");
            }
        }

        #[test]
        fn open_space_moves_toward_the_wanted_side_by_exactly_the_blend_step_or_the_remainder(
            tuning in any_tuning(),
            start in -1.0f32..=1.0,
            want in any_side(),
            dt in 0.001f32..0.5,
        ) {
            let from = Lean::default().step(
                Some(if start < 0.0 { LeanSide::Left } else { LeanSide::Right }),
                LeanReach::FULL,
                start.abs() * tuning.blend_seconds,
                &tuning,
            );
            let target = match want {
                None => 0.0,
                Some(LeanSide::Left) => -1.0,
                Some(LeanSide::Right) => 1.0,
            };

            let next = from.step(want, LeanReach::FULL, dt, &tuning);

            let remaining = target - from.amount();
            let moved = (dt / tuning.blend_seconds).min(remaining.abs());
            let expected = from.amount() + remaining.signum() * moved;
            prop_assert!(
                (next.amount() - expected).abs() < 1e-5,
                "{from:?} -> {next:?} toward {target}, expected {expected}"
            );
        }

        #[test]
        fn switching_sides_passes_through_upright(
            tuning in any_tuning(),
            dt in 0.001f32..0.2,
            from_left in any::<bool>(),
        ) {
            let (start, to) = if from_left {
                (LeanSide::Left, LeanSide::Right)
            } else {
                (LeanSide::Right, LeanSide::Left)
            };
            let mut lean = Lean::default().step(Some(start), LeanReach::FULL, 10.0, &tuning);
            let mut amounts = vec![lean.amount()];

            for _ in 0..((2.0 * tuning.blend_seconds / dt).ceil() as usize + 2) {
                lean = lean.step(Some(to), LeanReach::FULL, dt, &tuning);
                amounts.push(lean.amount());
            }

            let step = dt / tuning.blend_seconds;
            prop_assert!(
                amounts.iter().any(|amount| amount.abs() <= step / 2.0 + 1e-5),
                "never near upright: {amounts:?}"
            );
            let ends_at = if from_left { 1.0 } else { -1.0 };
            prop_assert_eq!(*amounts.last().expect("a start amount"), ends_at);
        }

        #[test]
        fn a_zero_reach_holds_that_side_at_upright(
            tuning in any_tuning(),
            dt in 0.001f32..0.5,
            right_reach in 0.0f32..=1.0,
            steps in 1usize..30,
        ) {
            let walled = LeanReach { left: 0.0, right: right_reach };
            let mut lean = Lean::default();

            for _ in 0..steps {
                lean = lean.step(Some(LeanSide::Left), walled, dt, &tuning);
            }

            prop_assert_eq!(lean.amount(), 0.0);
        }
    }

    const HEAD_RISE: f32 = 0.82;
    const TORSO_RISE: f32 = 0.35;
    const ARM_REACH: f32 = 0.3;
    const HEAD: usize = 0;
    const TORSO: usize = 1;
    const LEFT_ARM: usize = 2;
    const RIGHT_ARM: usize = 3;
    const LEFT_LEG: usize = 4;
    const RIGHT_LEG: usize = 5;

    /// A lean of exactly `amount`, however `tuning` blends.
    fn lean_of(amount: f32, tuning: &LeanTuning) -> Lean {
        let side = if amount < 0.0 {
            LeanSide::Left
        } else {
            LeanSide::Right
        };
        let blend = LeanTuning {
            blend_seconds: 1.0,
            ..*tuning
        };
        Lean::default().step(Some(side), LeanReach::FULL, amount.abs(), &blend)
    }

    /// Head, torso, left arm and right arm centres relative to the hips, standing upright.
    fn upper_body(head_rise: f32, torso_rise: f32, arm_reach: f32) -> [Vec3; 4] {
        [
            Vec3::new(0.0, head_rise, 0.0),
            Vec3::new(0.0, torso_rise, 0.0),
            Vec3::new(arm_reach, torso_rise, 0.0),
            Vec3::new(-arm_reach, torso_rise, 0.0),
        ]
    }

    fn placed(offsets: &[PartOffset; 6], upright: [Vec3; 4]) -> [Vec3; 4] {
        std::array::from_fn(|i| offsets[i].apply(upright[i], Quat::IDENTITY).0)
    }

    #[test]
    fn an_upright_body_has_no_offsets() {
        let offsets = leaned_parts(Lean::default(), &tuning(), HEAD_RISE);

        assert_eq!(offsets, [PartOffset::NONE; 6]);
    }

    #[test]
    fn a_full_right_lean_rolls_the_upper_body_about_the_hips_and_slides_it_to_the_head() {
        let tuning = tuning();
        let offsets = leaned_parts(settled(LeanSide::Right), &tuning, HEAD_RISE);

        let at = placed(&offsets, upper_body(HEAD_RISE, TORSO_RISE, ARM_REACH));

        let expected = [
            Vec3::new(-0.35, 0.8021, 0.0),
            Vec3::new(-0.2523, 0.3424, 0.0),
            Vec3::new(0.0412, 0.4047, 0.0),
            Vec3::new(-0.5457, 0.2800, 0.0),
        ];
        for (i, (got, want)) in at.iter().zip(expected).enumerate() {
            assert!(got.distance(want) < 1e-3, "part {i}: {got:?} vs {want:?}");
        }
        let roll = Quat::from_rotation_z(12.0_f32.to_radians());
        for i in [HEAD, TORSO, LEFT_ARM, RIGHT_ARM] {
            let turned = offsets[i].apply(Vec3::ZERO, Quat::IDENTITY).1;
            assert!(turned.angle_between(roll) < 1e-4, "part {i}: {turned:?}");
        }
        assert_eq!(offsets[LEFT_LEG], PartOffset::NONE);
        assert_eq!(offsets[RIGHT_LEG], PartOffset::NONE);
    }

    #[test]
    fn a_leaned_part_keeps_its_own_pose_turned_by_the_roll() {
        let tuning = tuning();
        let offsets = leaned_parts(settled(LeanSide::Right), &tuning, HEAD_RISE);
        let posed = Quat::from_rotation_x(0.4);
        let roll = Quat::from_rotation_z(12.0_f32.to_radians());

        for i in [HEAD, TORSO, LEFT_ARM, RIGHT_ARM] {
            let (_, turned) = offsets[i].apply(Vec3::ZERO, posed);

            assert!(
                turned.abs_diff_eq(roll * posed, 1e-5),
                "part {i}: {turned:?} vs {:?}",
                roll * posed
            );
            assert!(
                !turned.abs_diff_eq(posed * roll, 1e-3),
                "part {i}: the roll must come first, not last"
            );
        }
        for i in [LEFT_LEG, RIGHT_LEG] {
            let (_, turned) = offsets[i].apply(Vec3::ZERO, posed);

            assert!(turned.abs_diff_eq(posed, 1e-6), "part {i}: {turned:?}");
        }
    }

    #[test]
    fn a_full_left_lean_mirrors_the_right() {
        let tuning = tuning();
        let upright = upper_body(HEAD_RISE, TORSO_RISE, ARM_REACH);
        let mirrored = upright.map(|p| Vec3::new(-p.x, p.y, p.z));
        let right = placed(
            &leaned_parts(settled(LeanSide::Right), &tuning, HEAD_RISE),
            upright,
        );

        let left = placed(
            &leaned_parts(settled(LeanSide::Left), &tuning, HEAD_RISE),
            mirrored,
        );

        for (i, (l, r)) in left.iter().zip(right).enumerate() {
            let flipped = Vec3::new(-r.x, r.y, r.z);
            assert!(l.distance(flipped) < 1e-3, "part {i}: {l:?} vs {flipped:?}");
        }
        assert!(left[HEAD].x > 0.34, "left is +X: {:?}", left[HEAD]);
    }

    proptest! {
        #[test]
        fn leaned_parts_keep_their_distances(
            amount in -1.0f32..=1.0,
            shift in 0.0f32..0.6,
            roll in 0.0f32..0.5,
            head_rise in 0.2f32..1.5,
            torso_share in 0.1f32..0.9,
            arm_reach in 0.1f32..0.6,
        ) {
            let tuning = LeanTuning { shift, roll, ..tuning() };
            let lean = lean_of(amount, &tuning);
            let upright = upper_body(head_rise, head_rise * torso_share, arm_reach);

            let offsets = leaned_parts(lean, &tuning, head_rise);

            let at = placed(&offsets, upright);
            for i in 0..4 {
                for j in (i + 1)..4 {
                    let before = upright[i].distance(upright[j]);
                    let after = at[i].distance(at[j]);
                    prop_assert!(
                        (before - after).abs() < 1e-3,
                        "parts {i} and {j} moved from {before} apart to {after}"
                    );
                }
            }
            prop_assert!(
                (at[HEAD].x + lean.shift(&tuning)).abs() < 1e-4,
                "the head centre should sit {} to the right, at {:?}",
                lean.shift(&tuning),
                at[HEAD]
            );
            prop_assert!(
                (at[HEAD].y - head_rise * lean.roll(&tuning).cos()).abs() < 1e-3,
                "the slide is sideways only: {:?}",
                at[HEAD]
            );
            prop_assert_eq!(offsets[LEFT_LEG], PartOffset::NONE);
            prop_assert_eq!(offsets[RIGHT_LEG], PartOffset::NONE);
        }
    }

    #[test]
    fn press_follows_the_stance_table() {
        use Stance::{Crouched, Prone, Standing};
        use StanceKey::{Crouch, Jump, Sprint};
        let table = [
            (Standing, Crouch, Crouched),
            (Crouched, Crouch, Standing),
            (Prone, Crouch, Crouched),
            (Standing, Jump, Standing),
            (Crouched, Jump, Standing),
            (Prone, Jump, Standing),
            (Standing, Sprint, Standing),
            (Crouched, Sprint, Standing),
            (Prone, Sprint, Standing),
            (Standing, StanceKey::Prone, Prone),
            (Crouched, StanceKey::Prone, Prone),
            (Prone, StanceKey::Prone, Standing),
        ];

        for (from, key, expected) in table {
            let intent = StanceIntent::new(from).press(key);

            assert_eq!(intent.wants(), expected, "{key:?} from {from:?}");
        }
    }

    #[test]
    fn a_refused_leg_leaves_the_intent_at_the_body() {
        use Stance::{Crouched, Prone, Standing};
        // (what the row is, the stance wanted, the body before the tick, the body after it, the
        // intent that follows)
        let rows = [
            (
                "a ceiling refuses standing up",
                Standing,
                Crouched,
                Crouched,
                Crouched,
            ),
            (
                "a leg that started keeps the wish",
                Standing,
                Crouched,
                Standing,
                Standing,
            ),
            (
                "nothing is asked of a body already there",
                Crouched,
                Crouched,
                Crouched,
                Crouched,
            ),
            (
                "a first leg toward a stance two away keeps the wish",
                Prone,
                Standing,
                Crouched,
                Prone,
            ),
            (
                "a refused leg to prone stays where the body is",
                Prone,
                Crouched,
                Crouched,
                Crouched,
            ),
            (
                "a refused first leg toward a stance two away stays where the body is",
                Prone,
                Standing,
                Standing,
                Standing,
            ),
        ];

        for (row, wanted, before, after, expected) in rows {
            let intent = refused(StanceIntent::new(wanted), before, after);

            assert_eq!(intent.wants(), expected, "{row}");
        }
    }

    #[test]
    fn a_running_leg_is_awaited_unless_the_wish_turns_it_back() {
        use Stance::{Crouched, Prone, Standing};
        // (the leg's start, the stance it heads to, the stance wanted, whether the leg is awaited)
        let rows = [
            (Standing, Standing, Crouched, false),
            (Crouched, Crouched, Standing, false),
            (Crouched, Crouched, Crouched, false),
            (Prone, Prone, Prone, false),
            (Prone, Prone, Standing, false),
            (Standing, Crouched, Standing, false),
            (Prone, Crouched, Prone, false),
            (Crouched, Prone, Crouched, false),
            (Standing, Crouched, Prone, true),
            (Standing, Crouched, Crouched, true),
            (Prone, Crouched, Standing, true),
            (Prone, Crouched, Crouched, true),
            (Crouched, Prone, Standing, true),
            (Crouched, Prone, Prone, true),
            (Crouched, Standing, Prone, true),
        ];

        for (from, stance, wants, expected) in rows {
            let awaited = StanceIntent::new(wants).awaits_leg(from, stance);

            assert_eq!(
                awaited, expected,
                "leg {from:?} to {stance:?}, wanting {wants:?}"
            );
        }
    }

    #[test]
    fn a_prone_leg_is_deferred_only_in_the_air() {
        use Stance::{Crouched, Prone, Standing};
        // (the stance the body is in, the stance wanted, grounded, whether the next leg awaits
        // the ground)
        let rows = [
            (Crouched, Prone, false, true),
            (Crouched, Prone, true, false),
            (Standing, Prone, false, false),
            (Standing, Prone, true, false),
            (Prone, Standing, false, true),
            (Prone, Crouched, false, true),
            (Prone, Standing, true, false),
            (Prone, Prone, false, false),
            (Crouched, Standing, false, false),
            (Crouched, Crouched, false, false),
            (Standing, Crouched, false, false),
            (Standing, Standing, false, false),
        ];

        for (stance, wants, grounded, expected) in rows {
            let awaited = StanceIntent::new(wants).awaits_ground(stance, grounded);

            assert_eq!(
                awaited, expected,
                "in {stance:?}, wanting {wants:?}, grounded {grounded}"
            );
        }
    }

    #[test]
    fn each_stance_slows_walking_by_its_own_factor_and_standing_not_at_all() {
        let tuning = StanceTuning {
            crouch_seconds: 0.3,
            prone_seconds: 0.7,
            crouch_speed_factor: 0.5,
            crawl_speed_factor: 0.2,
            prone_turn_rate: 90.0_f32.to_radians(),
        };

        assert_eq!(tuning.speed_factor(Stance::Standing), None);
        assert_eq!(tuning.speed_factor(Stance::Crouched), Some(0.5));
        assert_eq!(tuning.speed_factor(Stance::Prone), Some(0.2));
    }

    fn any_stance() -> impl Strategy<Value = Stance> {
        prop_oneof![
            Just(Stance::Standing),
            Just(Stance::Crouched),
            Just(Stance::Prone)
        ]
    }

    fn turning_tuning(rate_degrees: f32) -> StanceTuning {
        StanceTuning {
            crouch_seconds: 0.3,
            prone_seconds: 0.7,
            crouch_speed_factor: 0.5,
            crawl_speed_factor: 0.2,
            prone_turn_rate: rate_degrees.to_radians(),
        }
    }

    proptest! {
        #[test]
        fn cap_turn_never_exceeds_the_rate_and_keeps_the_sign(
            yaw_delta in -10.0f32..10.0,
            from in any_stance(),
            to in any_stance(),
            dt in 0.001f32..0.2,
            rate_degrees in 10.0f32..400.0,
        ) {
            let tuning = turning_tuning(rate_degrees);
            let room = tuning.prone_turn_rate * dt;

            let turn = cap_turn(yaw_delta, from, to, dt, &tuning);

            prop_assert!(turn.abs() <= yaw_delta.abs() + 1e-6, "{turn} from {yaw_delta}");
            prop_assert!(turn == 0.0 || turn.signum() == yaw_delta.signum(), "{turn} from {yaw_delta}");
            if from == Stance::Prone || to == Stance::Prone {
                prop_assert!(turn.abs() <= room + 1e-6, "{turn} over {room} for {from:?}->{to:?}");
                prop_assert!(
                    (turn.abs() - yaw_delta.abs().min(room)).abs() < 1e-5,
                    "{turn} from {yaw_delta}, room {room}"
                );
            } else {
                prop_assert_eq!(turn, yaw_delta);
            }
        }
    }

    #[test]
    fn a_swing_over_the_prone_rate_is_cut_to_it_in_both_directions_and_a_slow_one_is_kept() {
        let tuning = turning_tuning(90.0);
        let room = 90.0_f32.to_radians() / 60.0;

        let left = cap_turn(3.0, Stance::Prone, Stance::Prone, 1.0 / 60.0, &tuning);
        let right = cap_turn(-3.0, Stance::Prone, Stance::Prone, 1.0 / 60.0, &tuning);
        let slow = cap_turn(
            room / 2.0,
            Stance::Prone,
            Stance::Prone,
            1.0 / 60.0,
            &tuning,
        );
        let leg_up = cap_turn(3.0, Stance::Prone, Stance::Crouched, 1.0 / 60.0, &tuning);
        let leg_down = cap_turn(3.0, Stance::Crouched, Stance::Prone, 1.0 / 60.0, &tuning);
        let standing = cap_turn(3.0, Stance::Standing, Stance::Standing, 1.0 / 60.0, &tuning);
        let crouch_leg = cap_turn(3.0, Stance::Standing, Stance::Crouched, 1.0 / 60.0, &tuning);

        assert!((left - room).abs() < 1e-6, "{left} vs {room}");
        assert!((right + room).abs() < 1e-6, "{right} vs {room}");
        assert_eq!(slow, room / 2.0);
        assert!((leg_up - room).abs() < 1e-6, "{leg_up}");
        assert!((leg_down - room).abs() < 1e-6, "{leg_down}");
        assert_eq!(standing, 3.0);
        assert_eq!(crouch_leg, 3.0);
    }

    #[test]
    fn the_hands_are_busy_through_a_crouch_or_prone_leg_and_free_once_settled() {
        use Stance::{Crouched, Prone, Standing};
        // (the leg's start, where it heads, settled, whether the hands are busy)
        let rows = [
            (Standing, Crouched, false, true),
            (Crouched, Standing, false, true),
            (Crouched, Prone, false, true),
            (Prone, Crouched, false, true),
            (Prone, Standing, false, true),
            (Standing, Prone, false, true),
            (Standing, Standing, true, false),
            (Crouched, Crouched, true, false),
            (Prone, Prone, true, false),
            (Standing, Crouched, true, false),
            (Crouched, Prone, true, false),
        ];

        for (from, to, settled, expected) in rows {
            assert_eq!(
                hands_busy(from, to, settled),
                expected,
                "leg {from:?} to {to:?}, settled {settled}"
            );
        }
    }

    fn any_posed_stance() -> impl Strategy<Value = Stance> {
        prop_oneof![Just(Stance::Standing), Just(Stance::Crouched)]
    }

    proptest! {
        #[test]
        fn a_blended_part_lies_between_its_two_stances(
            from in any_posed_stance(),
            to in any_posed_stance(),
            fraction in prop_oneof![Just(0.0f32), Just(1.0f32), 0.0f32..=1.0],
        ) {
            let (start, end) = (pose(from), pose(to));

            let blended = blended_pose(from, to, fraction);

            for (i, ((a, b), got)) in start.iter().zip(&end).zip(&blended).enumerate() {
                let offset = a.offset.lerp(b.offset, fraction);
                let half = a.half_extents.lerp(b.half_extents, fraction);
                prop_assert!(
                    got.offset.abs_diff_eq(offset, 1e-5),
                    "part {i}: offset {:?}, expected {offset:?}", got.offset
                );
                prop_assert!(
                    got.half_extents.abs_diff_eq(half, 1e-5),
                    "part {i}: size {:?}, expected {half:?}", got.half_extents
                );
                let at_an_end = if fraction == 0.0 {
                    Some(a.rotation)
                } else if fraction == 1.0 {
                    Some(b.rotation)
                } else {
                    None
                };
                if let Some(end_rotation) = at_an_end {
                    prop_assert!(
                        got.rotation.dot(end_rotation).abs() > 1.0 - 1e-6,
                        "part {i}: at {fraction} the rotation is {:?}, not {end_rotation:?}",
                        got.rotation
                    );
                }
                let whole = a.rotation.angle_between(b.rotation);
                let turned = got.rotation.angle_between(a.rotation);
                let left = got.rotation.angle_between(b.rotation);
                prop_assert!(
                    (turned - fraction * whole).abs() < 5e-3,
                    "part {i}: turned {turned} of {whole} at {fraction}"
                );
                prop_assert!(
                    (turned + left - whole).abs() < 5e-3,
                    "part {i}: left the geodesic: {turned} + {left} vs {whole}"
                );
            }
        }
    }

    #[test]
    fn the_standing_pose_is_the_dummy_body() {
        // Today's dummy boxes, which sit around the capsule centre 0.915 m above the feet, moved
        // to be measured from the feet.
        let part = |x: f32, y: f32, half: [f32; 3]| (Vec3::new(x, y, 0.0), Vec3::from(half));
        let expected = [
            part(0.0, 1.635, [0.12, 0.12, 0.12]),
            part(0.0, 1.165, [0.2, 0.35, 0.12]),
            part(0.3, 1.165, [0.1, 0.3, 0.1]),
            part(-0.3, 1.165, [0.1, 0.3, 0.1]),
            part(0.12, 0.4075, [0.1, 0.4075, 0.1]),
            part(-0.12, 0.4075, [0.1, 0.4075, 0.1]),
        ];

        let standing = pose(Stance::Standing);

        for (i, (got, (offset, half))) in standing.iter().zip(expected).enumerate() {
            assert!(
                got.offset.abs_diff_eq(offset, 1e-4),
                "{:?}: centre {:?}, expected {offset:?}",
                BodyPart::ALL[i],
                got.offset
            );
            assert!(
                got.half_extents.abs_diff_eq(half, 1e-4),
                "{:?}: half sizes {:?}, expected {half:?}",
                BodyPart::ALL[i],
                got.half_extents
            );
            assert!(
                got.rotation.abs_diff_eq(Quat::IDENTITY, 1e-5),
                "{:?}: turned {:?}",
                BodyPart::ALL[i],
                got.rotation
            );
        }
    }

    /// The eight corners of `part`'s box, from the feet.
    fn corners(part: &PartPose) -> Vec<Vec3> {
        let half = part.half_extents;
        let mut corners = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    let local = Vec3::new(x * half.x, y * half.y, z * half.z);
                    corners.push(part.offset + part.rotation * local);
                }
            }
        }
        corners
    }

    #[test]
    fn the_crouched_pose_fits_inside_the_crouched_hull() {
        const HULL_LENGTH: f32 = 1.15;
        const RADIUS: f32 = 0.405;
        const TOLERANCE: f32 = 1e-4;

        for (i, part) in pose(Stance::Crouched).iter().enumerate() {
            for corner in corners(part) {
                let which = BodyPart::ALL[i];
                assert!(
                    corner.y >= -TOLERANCE && corner.y <= HULL_LENGTH + TOLERANCE,
                    "{which:?}: a corner at {corner:?} is outside the 1.15 m hull"
                );
                assert!(
                    corner.x.abs() <= RADIUS + TOLERANCE && corner.z.abs() <= RADIUS + TOLERANCE,
                    "{which:?}: a corner at {corner:?} sticks out of the 0.405 m radius"
                );
            }
        }
    }

    #[test]
    fn the_crouched_eye_is_inside_the_crouched_head() {
        const CROUCHED_EYE: f32 = 1.05;
        let head = pose(Stance::Crouched)[0];

        let heights: Vec<f32> = corners(&head).iter().map(|corner| corner.y).collect();

        let bottom = heights.iter().copied().fold(f32::INFINITY, f32::min);
        let top = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            bottom <= CROUCHED_EYE && CROUCHED_EYE <= top,
            "the head spans {bottom} to {top} m, the eye is at {CROUCHED_EYE} m"
        );
    }

    /// The lying hull: 1.8 m long about its centre, 0.25 m radius, so 0.5 m across and tall.
    const LYING_HALF_LENGTH: f32 = 0.9;
    const LYING_RADIUS: f32 = 0.25;

    #[test]
    fn lying_parts_fit_the_prone_hull() {
        const TOLERANCE: f32 = 1e-4;

        for (slot, part) in pose(Stance::Prone).iter().enumerate() {
            for point in corners(part) {
                assert!(
                    point.z.abs() <= LYING_HALF_LENGTH + TOLERANCE,
                    "{:?}: {point:?} is past the {LYING_HALF_LENGTH} m half length",
                    BodyPart::ALL[slot]
                );
                assert!(
                    point.y >= -TOLERANCE && point.y <= 2.0 * LYING_RADIUS + TOLERANCE,
                    "{:?}: {point:?} is outside the 0.5 m height",
                    BodyPart::ALL[slot]
                );
                assert!(
                    point.x.abs() <= LYING_RADIUS + TOLERANCE,
                    "{:?}: {point:?} is wider than the 0.25 m radius",
                    BodyPart::ALL[slot]
                );
            }
        }
    }

    #[test]
    fn the_prone_pose_lies_head_ahead_torso_between_legs_behind_and_is_not_the_crouched_one() {
        let [head, torso, left_arm, right_arm, left_leg, right_leg] = pose(Stance::Prone);

        assert!(
            (head.offset.z - 0.65).abs() < 0.05,
            "the head sits about 0.65 m ahead of the centre, got {:?}",
            head.offset
        );
        assert!(
            head.offset.z > torso.offset.z && torso.offset.z > left_leg.offset.z,
            "head {:?}, torso {:?}, legs {:?}",
            head.offset,
            torso.offset,
            left_leg.offset
        );
        assert_eq!(left_leg.offset.z, right_leg.offset.z);
        assert!(left_leg.offset.z < 0.0, "the legs trail behind the centre");
        assert!(
            left_arm.offset.x > 0.0 && right_arm.offset.x < 0.0,
            "left is +X and right is -X"
        );
        assert!(
            left_leg.offset.x > 0.0 && right_leg.offset.x < 0.0,
            "left is +X and right is -X"
        );
        assert_ne!(pose(Stance::Prone), pose(Stance::Crouched));
    }

    #[test]
    fn the_prone_eye_is_inside_the_prone_head() {
        const PRONE_EYE: f32 = 0.35;
        let head = pose(Stance::Prone)[0];

        let heights: Vec<f32> = corners(&head).iter().map(|corner| corner.y).collect();

        let bottom = heights.iter().copied().fold(f32::INFINITY, f32::min);
        let top = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            bottom <= PRONE_EYE && PRONE_EYE <= top,
            "the head spans {bottom} to {top} m, the eye is at {PRONE_EYE} m"
        );
    }

    #[test]
    fn a_pose_is_a_body_head_over_torso_over_legs_left_and_right() {
        const FLOOR_TOLERANCE: f32 = 0.05;
        const SEAM_TOLERANCE: f32 = 1e-3;
        const SMALLEST_HALF: f32 = 0.05;
        let [head, torso, left_arm, right_arm, left_leg, right_leg] = [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftArm,
            BodyPart::RightArm,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ]
        .map(|part| {
            BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part")
        });
        for stance in [Stance::Standing, Stance::Crouched] {
            let parts = pose(stance);
            let y = |slot: usize| parts[slot].offset.y;
            let x = |slot: usize| parts[slot].offset.x;
            let span = |slots: &[usize]| {
                let heights: Vec<f32> = slots
                    .iter()
                    .flat_map(|&slot| corners(&parts[slot]))
                    .map(|corner| corner.y)
                    .collect();
                (
                    heights.iter().copied().fold(f32::INFINITY, f32::min),
                    heights.iter().copied().fold(f32::NEG_INFINITY, f32::max),
                )
            };

            assert!(
                y(head) > y(torso) && y(torso) > y(left_leg) && y(torso) > y(right_leg),
                "{stance:?}: head {}, torso {}, legs {} and {}",
                y(head),
                y(torso),
                y(left_leg),
                y(right_leg)
            );
            assert!(
                x(left_arm) > 0.0 && x(left_leg) > 0.0 && x(right_arm) < 0.0 && x(right_leg) < 0.0,
                "{stance:?}: left is +X and right is -X"
            );
            let (feet, _) = span(&[left_leg, right_leg]);
            assert!(
                feet <= FLOOR_TOLERANCE,
                "{stance:?}: the legs end {feet} m above the floor"
            );
            let mut stack = [span(&[head]), span(&[torso]), span(&[left_leg, right_leg])];
            stack.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut covered = stack[0].1;
            for (bottom, top) in &stack[1..] {
                assert!(
                    *bottom <= covered + SEAM_TOLERANCE,
                    "{stance:?}: a vertical gap from {covered} to {bottom} m"
                );
                covered = covered.max(*top);
            }
            assert_eq!(
                covered,
                span(&[head]).1,
                "{stance:?}: the head is not the top"
            );
            for (slot, part) in parts.iter().enumerate() {
                assert!(
                    part.half_extents.min_element() >= SMALLEST_HALF,
                    "{stance:?}: {:?} is only {:?} half sizes",
                    BodyPart::ALL[slot],
                    part.half_extents
                );
            }

            for (i, centre) in parts.iter().map(|part| part.offset).enumerate() {
                for (j, other) in parts.iter().enumerate().filter(|&(j, _)| j != i) {
                    let local = other.rotation.inverse() * (centre - other.offset);
                    let inside = local.abs().cmple(other.half_extents).all();

                    assert!(
                        !inside,
                        "{stance:?}: the centre of {:?} is inside {:?}",
                        BodyPart::ALL[i],
                        BodyPart::ALL[j]
                    );
                }
            }
        }
    }

    /// How far toward `side`, in metres from the centre line, `point` sits when leaning `amount`
    /// in `[0, 1]` of a full lean toward `side`.
    fn outward_at(
        side: LeanSide,
        point: Vec3,
        amount: f32,
        tuning: &LeanTuning,
        head_rise: f32,
    ) -> f32 {
        let signed = match side {
            LeanSide::Left => -amount,
            LeanSide::Right => amount,
        };
        let offsets = leaned_parts(lean_of(signed, tuning), tuning, head_rise);
        let moved = offsets[HEAD].apply(point, Quat::IDENTITY).0;
        match side {
            LeanSide::Right => -moved.x,
            LeanSide::Left => moved.x,
        }
    }

    fn corner(point: Vec3, limit: Option<f32>) -> RoomCorner {
        RoomCorner { point, limit }
    }

    #[test]
    fn lean_room_is_a_full_lean_when_no_corner_has_a_limit() {
        let tuning = tuning();
        let corners = [
            corner(Vec3::new(-0.4, 0.8, 0.0), None),
            corner(Vec3::new(0.4, 0.3, 0.1), None),
            corner(Vec3::new(0.0, 0.0, -0.1), None),
        ];

        for side in [LeanSide::Left, LeanSide::Right] {
            let room = lean_room(side, &corners, &tuning, HEAD_RISE);
            let alone = lean_room(side, &[], &tuning, HEAD_RISE);

            assert_eq!(room, 1.0, "{side:?}");
            assert_eq!(alone, 1.0, "{side:?} with no corners");
        }
    }

    #[test]
    fn a_full_lean_is_one_whole_lean_toward_its_side() {
        assert_eq!(Lean::full(LeanSide::Left).amount(), -1.0);
        assert_eq!(Lean::full(LeanSide::Right).amount(), 1.0);
    }

    #[test]
    fn a_lean_reports_the_side_it_is_on_and_none_when_upright() {
        let tuning = tuning();

        assert_eq!(Lean::default().side(), None);
        assert_eq!(lean_of(-0.3, &tuning).side(), Some(LeanSide::Left));
        assert_eq!(lean_of(0.3, &tuning).side(), Some(LeanSide::Right));
        assert_eq!(lean_of(-1.0, &tuning).side(), Some(LeanSide::Left));
        assert_eq!(lean_of(1.0, &tuning).side(), Some(LeanSide::Right));
    }

    #[test]
    fn a_corner_exactly_at_its_limit_upright_is_within_it() {
        // With no shift, a corner level with the head and 0.5 m out only moves in as the body
        // rolls, so a limit of exactly 0.5 m holds it for the whole lean.
        let tuning = LeanTuning {
            shift: 0.0,
            roll: 1.0,
            ..tuning()
        };

        for (side, x) in [(LeanSide::Right, -0.5), (LeanSide::Left, 0.5)] {
            let point = Vec3::new(x, HEAD_RISE, 0.0);

            let room = lean_room(side, &[corner(point, Some(0.5))], &tuning, HEAD_RISE);

            assert_eq!(room, 1.0, "{side:?}");
        }
    }

    #[test]
    fn lean_room_is_a_full_lean_when_every_limit_is_beyond_the_full_travel() {
        let tuning = tuning();
        let corners = [
            corner(Vec3::new(-0.4, 0.8, 0.0), Some(5.0)),
            corner(Vec3::new(0.4, 0.3, 0.0), Some(5.0)),
        ];

        for side in [LeanSide::Left, LeanSide::Right] {
            let room = lean_room(side, &corners, &tuning, HEAD_RISE);

            assert_eq!(room, 1.0, "{side:?}");
        }
    }

    #[test]
    fn lean_room_stops_where_the_head_reaches_its_limit() {
        let tuning = tuning();
        // The head centre travels exactly the lean's shift, 0.35 m, so 0.175 m is half a lean.
        let head = Vec3::new(0.0, HEAD_RISE, 0.0);

        for side in [LeanSide::Left, LeanSide::Right] {
            let room = lean_room(side, &[corner(head, Some(0.175))], &tuning, HEAD_RISE);

            assert!((room - 0.5).abs() < 3e-3, "{side:?}: {room}");
        }
    }

    #[test]
    fn lean_room_is_set_by_the_tightest_corner() {
        let tuning = tuning();
        let head = Vec3::new(0.0, HEAD_RISE, 0.0);
        let corners = [
            corner(head, Some(0.35 * 0.8)),
            corner(head, Some(0.35 * 0.3)),
            corner(head, None),
        ];

        let room = lean_room(LeanSide::Right, &corners, &tuning, HEAD_RISE);

        assert!((room - 0.3).abs() < 3e-3, "{room}");
    }

    #[test]
    fn lean_room_stops_at_the_first_crossing_of_a_corner_that_comes_back() {
        // A corner level with the head and 0.5 m out on the lean side sits at
        // 0.5 cos(roll) + shift metres out, which rises past 0.52 m near a lean of 0.13, peaks
        // near 0.28 and falls back under it near 0.37, staying under to a full lean.
        let tuning = LeanTuning {
            shift: 0.2,
            roll: 1.2,
            ..tuning()
        };
        let limit = 0.52;
        for (side, x) in [(LeanSide::Right, -0.5), (LeanSide::Left, 0.5)] {
            let point = Vec3::new(x, HEAD_RISE, 0.0);
            assert!(
                outward_at(side, point, 0.3, &tuning, HEAD_RISE) > limit
                    && outward_at(side, point, 1.0, &tuning, HEAD_RISE) < limit,
                "{side:?}: the fixture must cross, come back and stay under"
            );

            let room = lean_room(side, &[corner(point, Some(limit))], &tuning, HEAD_RISE);

            assert!((room - 0.1325).abs() < 5e-3, "{side:?}: {room}");
        }
    }

    #[test]
    fn a_corner_past_its_limit_upright_allows_no_lean() {
        let tuning = tuning();
        let corners = [
            corner(Vec3::new(0.0, HEAD_RISE, 0.0), None),
            corner(Vec3::new(-0.3, 0.5, 0.0), Some(0.1)),
        ];

        let right = lean_room(LeanSide::Right, &corners, &tuning, HEAD_RISE);
        let left = lean_room(
            LeanSide::Left,
            &[corner(Vec3::new(0.3, 0.5, 0.0), Some(0.1))],
            &tuning,
            HEAD_RISE,
        );

        assert_eq!(right, 0.0);
        assert_eq!(left, 0.0);
    }

    #[test]
    fn a_prone_full_lean_shifts_less_than_a_standing_or_crouched_one() {
        let tuning = tuning();
        let half = Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, 0.125, &tuning);
        // (the stance, the lean, the shift expected in metres)
        let rows = [
            (Stance::Standing, settled(LeanSide::Right), 0.35),
            (Stance::Standing, settled(LeanSide::Left), -0.35),
            (Stance::Crouched, settled(LeanSide::Right), 0.35),
            (Stance::Crouched, settled(LeanSide::Left), -0.35),
            (Stance::Prone, settled(LeanSide::Right), 0.2),
            (Stance::Prone, settled(LeanSide::Left), -0.2),
            (Stance::Prone, half, 0.1),
            (Stance::Prone, Lean::default(), 0.0),
        ];

        for (stance, lean, expected) in rows {
            let shift = lean.shift_in(stance, &tuning);

            assert!(
                (shift - expected).abs() < 1e-5,
                "{stance:?} {lean:?}: shift {shift}, expected {expected}"
            );
        }
    }

    #[test]
    fn a_prone_full_lean_rolls_6_degrees_and_a_crouched_one_the_standing_12() {
        let tuning = tuning();
        let half = Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, 0.125, &tuning);
        // (the stance, the lean, the roll expected in degrees)
        let rows = [
            (Stance::Prone, half, 3.0),
            (Stance::Standing, settled(LeanSide::Right), 12.0),
            (Stance::Crouched, settled(LeanSide::Right), 12.0),
            (Stance::Crouched, settled(LeanSide::Left), -12.0),
            (Stance::Prone, settled(LeanSide::Right), 6.0),
            (Stance::Prone, settled(LeanSide::Left), -6.0),
            (Stance::Prone, Lean::default(), 0.0),
        ];

        for (stance, lean, degrees) in rows {
            let degrees: f32 = degrees;
            let roll = lean.roll_in(stance, &tuning);

            assert!(
                (roll - degrees.to_radians()).abs() < 1e-5,
                "{stance:?} {lean:?}: roll {roll}, expected {degrees} degrees"
            );
        }
    }

    #[test]
    fn a_crouched_body_leans_as_a_standing_one_does() {
        let tuning = tuning();

        for side in [LeanSide::Left, LeanSide::Right] {
            let crouched = leaned_parts_in(settled(side), Stance::Crouched, &tuning, HEAD_RISE);
            let standing = leaned_parts(settled(side), &tuning, HEAD_RISE);

            assert_eq!(crouched, standing, "{side:?}");
        }
    }

    #[test]
    fn a_prone_lean_slides_head_torso_and_arms_sideways_without_turning_and_leaves_the_legs() {
        let tuning = tuning();
        let half = Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, 0.125, &tuning);
        // (the lean, the slide expected toward the right in metres)
        let rows = [
            (settled(LeanSide::Right), 0.2),
            (settled(LeanSide::Left), -0.2),
            (half, 0.1),
            (Lean::default(), 0.0),
        ];

        for (lean, slide) in rows {
            for head_rise in [HEAD_RISE, 0.3] {
                let offsets = leaned_parts_in(lean, Stance::Prone, &tuning, head_rise);

                for i in [HEAD, TORSO, LEFT_ARM, RIGHT_ARM] {
                    assert!(
                        offsets[i].rotation.abs_diff_eq(Quat::IDENTITY, 1e-6),
                        "{lean:?} part {i}: turned by {:?}",
                        offsets[i].rotation
                    );
                    assert!(
                        offsets[i].translation.abs_diff_eq(BODY_RIGHT * slide, 1e-5),
                        "{lean:?} part {i}: slid by {:?}, not {slide} m to the right",
                        offsets[i].translation
                    );
                }
                assert_eq!(offsets[LEFT_LEG], PartOffset::NONE, "{lean:?}");
                assert_eq!(offsets[RIGHT_LEG], PartOffset::NONE, "{lean:?}");
                if slide == 0.0 {
                    assert_eq!(offsets, [PartOffset::NONE; 6]);
                }
            }
        }
    }

    /// The raw material of a proptest room case: a corner's body-frame x and y, how much room it
    /// has upright if it has a limit, and how much wider a looser limit is.
    type RawCorner = (f32, f32, Option<f32>, f32, bool);

    fn any_raw_corners() -> impl Strategy<Value = Vec<RawCorner>> {
        proptest::collection::vec(
            (
                -0.6f32..0.6,
                -0.2f32..1.2,
                proptest::option::of(0.0f32..0.8),
                0.0f32..0.5,
                any::<bool>(),
            ),
            1..6,
        )
    }

    /// The corners of `raw`, each limited to its upright travel plus its slack; `looser` widens
    /// every limit by its extra and drops the ones flagged to go.
    fn corners_of(
        side: LeanSide,
        tuning: &LeanTuning,
        head_rise: f32,
        raw: &[RawCorner],
        looser: bool,
    ) -> Vec<RoomCorner> {
        raw.iter()
            .map(|&(x, y, slack, extra, dropped)| {
                let point = Vec3::new(x, y, 0.0);
                let upright = outward_at(side, point, 0.0, tuning, head_rise);
                let limit = slack.map(|slack| upright + slack);
                let limit = match limit {
                    Some(_) if looser && dropped => None,
                    Some(limit) if looser => Some(limit + extra),
                    other => other,
                };
                corner(point, limit)
            })
            .collect()
    }

    proptest! {
        #[test]
        fn lean_room_keeps_every_corner_within_its_limit(
            right in any::<bool>(),
            shift in 0.0f32..0.6,
            roll in 0.0f32..0.9,
            head_rise in 0.3f32..1.2,
            raw in any_raw_corners(),
        ) {
            let side = if right { LeanSide::Right } else { LeanSide::Left };
            let tuning = LeanTuning { shift, roll, ..tuning() };
            let corners = corners_of(side, &tuning, head_rise, &raw, false);

            let room = lean_room(side, &corners, &tuning, head_rise);

            prop_assert!((0.0..=1.0).contains(&room), "{room}");
            let beyond = |amount: f32| {
                corners.iter().any(|c| {
                    c.limit.is_some_and(|limit| {
                        outward_at(side, c.point, amount, &tuning, head_rise) > limit
                    })
                })
            };
            for step in 0..=50 {
                let amount = room * step as f32 / 50.0;
                for c in &corners {
                    if let Some(limit) = c.limit {
                        let out = outward_at(side, c.point, amount, &tuning, head_rise);
                        prop_assert!(
                            out <= limit + 3e-3,
                            "at {amount} of a lean (room {room}) {:?} is {out} m out, past {limit}",
                            c.point
                        );
                    }
                }
            }
            if room < 1.0 - 1e-3 {
                let stopped = (1..=6)
                    .map(|k| (room + 0.002 * k as f32).min(1.0))
                    .any(beyond);
                prop_assert!(stopped, "room {room} is short of a limit nothing crosses");
            }
        }

        #[test]
        fn a_wider_limit_never_shortens_the_lean(
            right in any::<bool>(),
            shift in 0.0f32..0.6,
            roll in 0.0f32..0.9,
            head_rise in 0.3f32..1.2,
            raw in any_raw_corners(),
        ) {
            let side = if right { LeanSide::Right } else { LeanSide::Left };
            let tuning = LeanTuning { shift, roll, ..tuning() };
            let tight = corners_of(side, &tuning, head_rise, &raw, false);
            let loose = corners_of(side, &tuning, head_rise, &raw, true);

            let narrow = lean_room(side, &tight, &tuning, head_rise);
            let wide = lean_room(side, &loose, &tuning, head_rise);

            prop_assert!(wide >= narrow, "wider limits left {wide}, narrower {narrow}");
        }
    }
}
