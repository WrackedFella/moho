//! Animation clips and the player that poses a [`Model`] from them. A pose is a value
//! computed from a model, a clip and a time; it never changes the model.

use std::num::NonZeroU32;
use std::ops::{Add, Mul};

use glam::{Affine3A, Quat, Vec2, Vec3, Vec4};

use crate::{Model, ModelNode};

mod eye;
mod feet;
mod hands;
mod limb;

pub use eye::Eye;
pub use feet::{Feet, FootTarget, Leg};
pub use hands::{Arm, Arms, HandTarget};

/// How a channel blends between neighbouring keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interpolation {
    Step,
    /// Rotation blends by slerp.
    Linear,
    /// Hermite spline; the track holds in-tangent, value and out-tangent per key. A
    /// rotation is renormalised after the Hermite step.
    CubicSpline,
}

/// Key times with the values of one node property.
#[derive(Clone, Debug)]
pub(crate) enum Track {
    Translation { times: Vec<f32>, values: Vec<Vec3> },
    Rotation { times: Vec<f32>, values: Vec<Quat> },
    Scale { times: Vec<f32>, values: Vec<Vec3> },
}

impl Track {
    fn times(&self) -> &[f32] {
        match self {
            Track::Translation { times, .. }
            | Track::Rotation { times, .. }
            | Track::Scale { times, .. } => times,
        }
    }
}

/// One node property animated by keys.
///
/// Invariant (upheld by the importer): key times are non-empty and strictly increasing,
/// with one value per key, or three (in-tangent, value, out-tangent) for `CubicSpline`.
#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// Index into [`Model::nodes`].
    pub node: usize,
    pub interpolation: Interpolation,
    pub track: Track,
}

impl Channel {
    /// Replace this channel's property of a decomposed `(scale, rotation, translation)`
    /// with its value at `time`.
    fn apply(&self, time: f32, srt: &mut (Vec3, Quat, Vec3)) {
        self.value_at(time).write(srt);
    }

    /// This channel's property at `time`.
    fn value_at(&self, time: f32) -> Property {
        let interpolation = self.interpolation;
        match &self.track {
            Track::Translation { times, values } => {
                Property::Translation(sample(interpolation, times, values, time, Vec3::lerp))
            }
            Track::Scale { times, values } => {
                Property::Scale(sample(interpolation, times, values, time, Vec3::lerp))
            }
            Track::Rotation { times, values } => {
                let sampled = sample(interpolation, times, values, time, Quat::slerp);
                // glTF rotations are unit quaternions; a Hermite blend of them is not.
                Property::Rotation(if interpolation == Interpolation::CubicSpline {
                    sampled.normalize()
                } else {
                    sampled
                })
            }
        }
    }

    /// This channel's property averaged over `MEAN_SAMPLES` samples at `duration * i / 64`
    /// (the loop's half-open cycle); a clip of no duration averages its one value.
    ///
    /// Translations and scales are summed and divided. Rotations flip each sample onto the
    /// first's side, sum and normalise; a sum shorter than 1e-6 keeps the first sample.
    fn mean(&self, duration: f32) -> Property {
        let first = self.value_at(0.0);
        if duration <= 0.0 {
            return first;
        }
        let at = |i: usize| self.value_at(duration * i as f32 / MEAN_SAMPLES as f32);
        match first {
            Property::Translation(_) | Property::Scale(_) => {
                let sum = (0..MEAN_SAMPLES).fold(Vec3::ZERO, |sum, i| match at(i) {
                    Property::Translation(v) | Property::Scale(v) => sum + v,
                    Property::Rotation(_) => sum,
                });
                let mean = sum / MEAN_SAMPLES as f32;
                if matches!(first, Property::Scale(_)) {
                    Property::Scale(mean)
                } else {
                    Property::Translation(mean)
                }
            }
            Property::Rotation(first) => {
                let sum = (0..MEAN_SAMPLES).fold(Vec4::ZERO, |sum, i| match at(i) {
                    Property::Rotation(q) if q.dot(first) < 0.0 => sum - Vec4::from(q),
                    Property::Rotation(q) => sum + Vec4::from(q),
                    _ => sum,
                });
                let length = sum.length();
                Property::Rotation(if length < 1e-6 {
                    first
                } else {
                    Quat::from_vec4(sum / length)
                })
            }
        }
    }
}

/// How many samples a channel's average takes over its clip's loop.
const MEAN_SAMPLES: usize = 64;

/// One animated node property's value.
#[derive(Clone, Copy, Debug)]
enum Property {
    Translation(Vec3),
    Rotation(Quat),
    Scale(Vec3),
}

impl Property {
    /// Replace this property in a decomposed `(scale, rotation, translation)`.
    fn write(self, (scale, rotation, translation): &mut (Vec3, Quat, Vec3)) {
        match self {
            Property::Translation(v) => *translation = v,
            Property::Rotation(q) => *rotation = q,
            Property::Scale(v) => *scale = v,
        }
    }
}

/// The value of a track at `time`, holding the first value before the first key (and on
/// a NaN time) and the last after the last. `linear` blends two values for `Linear`.
fn sample<T>(
    interpolation: Interpolation,
    times: &[f32],
    values: &[T],
    time: f32,
    linear: impl Fn(T, T, f32) -> T,
) -> T
where
    T: Copy + Add<Output = T> + Mul<f32, Output = T>,
{
    let cubic = interpolation == Interpolation::CubicSpline;
    let value = |key: usize| {
        if cubic {
            values[key * 3 + 1]
        } else {
            values[key]
        }
    };
    let last = times.len() - 1;
    if time.is_nan() || time <= times[0] {
        return value(0);
    }
    if time >= times[last] {
        return value(last);
    }
    let key = times.partition_point(|&t| t <= time) - 1;
    let span = times[key + 1] - times[key];
    let u = (time - times[key]) / span;
    match interpolation {
        Interpolation::Step => value(key),
        Interpolation::Linear => linear(value(key), value(key + 1), u),
        Interpolation::CubicSpline => {
            // glTF tangents are per unit of key time, so they scale by the key interval.
            let out_tangent = values[key * 3 + 2] * span;
            let in_tangent = values[(key + 1) * 3] * span;
            let (u2, u3) = (u * u, u * u * u);
            value(key) * (2.0 * u3 - 3.0 * u2 + 1.0)
                + out_tangent * (u3 - 2.0 * u2 + u)
                + value(key + 1) * (3.0 * u2 - 2.0 * u3)
                + in_tangent * (u3 - u2)
        }
    }
}

/// A named set of channels.
#[derive(Clone, Debug)]
pub struct Clip {
    name: Option<String>,
    channels: Vec<Channel>,
    duration: f32,
    /// Each channel's average over the loop, in channel order.
    means: Vec<Property>,
}

impl Clip {
    pub(crate) fn new(name: Option<String>, channels: Vec<Channel>) -> Self {
        let duration = channels
            .iter()
            .filter_map(|c| c.track.times().last().copied())
            .fold(0.0, f32::max);
        let means = channels.iter().map(|c| c.mean(duration)).collect();
        Self {
            name,
            channels,
            duration,
            means,
        }
    }

    /// The animation's name in the file, if it has one.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The latest key time over its channels; 0 with none.
    pub fn duration(&self) -> f32 {
        self.duration
    }

    /// Per node of `nodes`, its decomposed `(scale, rotation, translation)` at `time`:
    /// the node's decomposed `local` with each channel's property replaced, in channel
    /// order, or `None` where no channel targets the node.
    pub(crate) fn locals_at(
        &self,
        nodes: &[ModelNode],
        time: f32,
    ) -> Vec<Option<(Vec3, Quat, Vec3)>> {
        let mut parts: Vec<Option<(Vec3, Quat, Vec3)>> = vec![None; nodes.len()];
        for channel in &self.channels {
            let srt = parts[channel.node]
                .get_or_insert_with(|| nodes[channel.node].local.to_scale_rotation_translation());
            channel.apply(time, srt);
        }
        parts
    }

    /// As [`Clip::locals_at`], with each channel's average over the loop in place of its
    /// sample.
    pub(crate) fn mean_locals(&self, nodes: &[ModelNode]) -> Vec<Option<(Vec3, Quat, Vec3)>> {
        let mut parts: Vec<Option<(Vec3, Quat, Vec3)>> = vec![None; nodes.len()];
        for (channel, mean) in self.channels.iter().zip(&self.means) {
            let srt = parts[channel.node]
                .get_or_insert_with(|| nodes[channel.node].local.to_scale_rotation_translation());
            mean.write(srt);
        }
        parts
    }
}

/// Each node's model-space transform in walk order: the posed counterpart of
/// [`crate::ModelNode::rest`].
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    nodes: Vec<Affine3A>,
}

impl Pose {
    pub(crate) fn new(nodes: Vec<Affine3A>) -> Self {
        Self { nodes }
    }

    /// One model-space transform per [`Model::nodes`] entry, in the same order.
    pub fn nodes(&self) -> &[Affine3A] {
        &self.nodes
    }
}

/// What a player does at the end of its clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Loop,
    Once,
    /// Play once, reaching the clip's end on the n-th advance. Exact for n up to 2^24
    /// (the time is an `f32` ratio of counts).
    Ticks(NonZeroU32),
}

/// The nodes an action poses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    /// Every node.
    Whole,
    /// This node index and every node below it. [`Animator::play_action`] rejects an
    /// index past the last node.
    From(usize),
}

/// One node of an aim chain and its shares of the aim pitch and yaw; see
/// [`Animator::set_aim_pitch`] and [`Animator::set_aim_yaw`].
///
/// Shares need not sum to 1: the body above the chain turns by `pitch × Σ pitch_share` and
/// `yaw × Σ yaw_share`. The chain's shape is not checked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimLink {
    /// Index into [`Model::nodes`].
    pub node: usize,
    /// The fraction of the pitch this node turns by, relative to its parent.
    pub pitch_share: f32,
    /// The fraction of the yaw this node turns by, relative to its parent.
    pub yaw_share: f32,
    /// The fraction of the look pitch this node turns by, relative to its parent, like
    /// `pitch_share`; see [`Animator::set_look_pitch`].
    pub look_share: f32,
}

/// A running action: its player and the nodes it poses.
#[derive(Clone, Debug, PartialEq)]
struct Action {
    player: ClipPlayer,
    region: Region,
}

/// Why a clip could not be played.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipError {
    #[error("model has no clip named `{name}`")]
    UnknownClip { name: String },
    #[error("region starts at node {node}, but the model has {count} nodes")]
    NodeOutOfRange { node: usize, count: usize },
}

/// One character's playback position in one clip of a model.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPlayer {
    clip: usize,
    time: f32,
    speed: f32,
    playback: Playback,
    elapsed: u32,
}

impl ClipPlayer {
    /// A player at time 0 and speed 1 on the first clip of `model` called `clip`.
    ///
    /// # Errors
    /// [`ClipError::UnknownClip`] when the model has no such clip.
    pub fn new(model: &Model, clip: &str, playback: Playback) -> Result<Self, ClipError> {
        Ok(Self {
            clip: find(model, clip)?,
            time: 0.0,
            speed: 1.0,
            playback,
            elapsed: 0,
        })
    }

    /// Switch to `clip` and restart at time 0; speed is kept.
    ///
    /// # Errors
    /// [`ClipError::UnknownClip`] when the model has no such clip; nothing changes.
    pub fn play(&mut self, model: &Model, clip: &str, playback: Playback) -> Result<(), ClipError> {
        self.clip = find(model, clip)?;
        self.time = 0.0;
        self.elapsed = 0;
        self.playback = playback;
        Ok(())
    }

    /// Multiplier on every later [`ClipPlayer::advance`] step; negative plays backwards.
    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn playback(&self) -> Playback {
        self.playback
    }

    /// Add `dt * speed` to the time; `Loop` wraps into `[0, duration)`, `Once` clamps to
    /// `[0, duration]`. A non-finite step or a zero-length clip leaves the time unchanged.
    ///
    /// `Ticks(n)` ignores `dt` and speed: the n-th call sets the time to exactly the clip's
    /// duration (computed from the call count, so it does not drift) and later calls hold it.
    /// A zero-length clip still counts its calls.
    ///
    /// # Panics
    /// When `model` has fewer clips than the one this player was made on.
    pub fn advance(&mut self, model: &Model, dt: f32) {
        let duration = model.clips()[self.clip].duration();
        match self.playback {
            Playback::Ticks(total) => {
                self.elapsed = self.elapsed.saturating_add(1).min(total.get());
                self.time = duration * (self.elapsed as f32 / total.get() as f32);
            }
            Playback::Loop => self.step(dt, duration, true),
            Playback::Once => self.step(dt, duration, false),
        }
    }

    /// Add `dt * speed` to the time, wrapping when `wrap` and clamping otherwise.
    fn step(&mut self, dt: f32, duration: f32, wrap: bool) {
        let step = dt * self.speed;
        if !step.is_finite() || duration <= 0.0 {
            return;
        }
        let time = self.time + step;
        self.time = if wrap {
            // A tiny negative time rounds up to exactly `duration`, which is the next loop's 0.
            let wrapped = time.rem_euclid(duration);
            if wrapped < duration { wrapped } else { 0.0 }
        } else {
            time.clamp(0.0, duration)
        };
    }

    /// Whether the clip has reached its end and will not move again: `Ticks` after its
    /// n-th advance, `Once` at its clamp end (the duration for speed >= 0, 0 for a negative
    /// speed), `Loop` never.
    ///
    /// # Panics
    /// When `model` has fewer clips than the one this player was made on.
    pub fn is_finished(&self, model: &Model) -> bool {
        match self.playback {
            Playback::Loop => false,
            Playback::Once if self.speed < 0.0 => self.time <= 0.0,
            Playback::Once => self.time >= model.clips()[self.clip].duration(),
            Playback::Ticks(total) => self.elapsed >= total.get(),
        }
    }

    /// Index into [`Model::clips`].
    pub fn clip(&self) -> usize {
        self.clip
    }

    /// Seconds into the clip.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// The model posed by this player's clip at its time; see [`Model::pose`].
    ///
    /// # Panics
    /// When `model` has fewer clips than the one this player was made on.
    pub fn pose(&self, model: &Model) -> Pose {
        model.pose(self.clip, self.time)
    }
}

/// One character's playback: a base clip (locomotion) and an optional action clip (a
/// reload) that poses its [`Region`] of the body while it plays; the rest follows the base.
///
/// The base keeps advancing under an action, so cancelling or finishing the action returns
/// the pose the character would have had with no action.
///
/// Tick order: call [`Animator::advance`] once per tick, before that tick's commands. A clip
/// started on a tick then shows its first pose on that tick. An action started on tick 100
/// as `Playback::Ticks(156)` (2.6 s at 60 Hz) shows its last pose on tick 256, and the base
/// returns on tick 257. Advancing after the commands makes a timed clip end one tick early.
///
/// It also holds an aim chain, an aim pitch, a look pitch and an aim yaw the sim sets;
/// [`Animator::advance`] leaves them alone, so set them each tick from the eye, in that tick's
/// commands.
///
/// It holds the legs, a target per foot and a weight too, set the same way each tick; see
/// [`Animator::pose`]. The pose order is: clip, upper-body layer, aim pitch, look pitch and aim
/// yaw, then the feet, then the hands.
///
/// The arms, a target per hand, an elbow direction per arm (in the model's frame, like the foot
/// targets) and a hand weight are held the same way; the targets ride a posed node, so a held
/// item moves with the aimed and dropped torso (see [`HandTarget`]).
/// Nothing interpolates between ticks: `pose` poses the held tick state only. Presentation
/// interpolation, when it lands, blends the target points (lerp), the target ups and elbow
/// directions (nlerp) and the weight beside clip time, never the posed bones, which would let a
/// sole drift off the surface mid-blend.
#[derive(Clone, Debug, PartialEq)]
pub struct Animator {
    base: ClipPlayer,
    action: Option<Action>,
    aim: Vec<AimLink>,
    pitch: f32,
    yaw: f32,
    look: f32,
    feet: Option<Feet>,
    targets: [Option<FootTarget>; 2],
    weight: f32,
    arms: Option<Arms>,
    hand_targets: [Option<HandTarget>; 2],
    hand_weight: f32,
    elbow_directions: [Option<Vec3>; 2],
}

impl Animator {
    /// An animator playing `base` with no action, an empty aim chain, no pitch, no legs, no
    /// foot targets and foot weight 0.
    pub fn new(base: ClipPlayer) -> Self {
        Self {
            base,
            action: None,
            aim: Vec::new(),
            pitch: 0.0,
            yaw: 0.0,
            look: 0.0,
            feet: None,
            targets: [None; 2],
            weight: 0.0,
            arms: None,
            hand_targets: [None; 2],
            hand_weight: 0.0,
            elbow_directions: [None; 2],
        }
    }

    /// Hold the left and right elbow directions, in the model's frame (+Y up, +Z front, before
    /// the root transform), until set again. `None` leaves that elbow on the clip's side.
    ///
    /// # Panics
    /// In debug builds, when a direction is not finite or is zero.
    pub fn set_elbow_directions(&mut self, left: Option<Vec3>, right: Option<Vec3>) {
        for direction in [left, right].into_iter().flatten() {
            debug_assert!(
                direction.is_finite(),
                "elbow direction must be finite, got {direction}"
            );
            debug_assert!(
                direction != Vec3::ZERO,
                "elbow direction must be non-zero, got {direction}"
            );
        }
        self.elbow_directions = [left, right];
    }

    /// The held `[left, right]` elbow directions; `None` until set.
    pub fn elbow_directions(&self) -> [Option<Vec3>; 2] {
        self.elbow_directions
    }

    /// Replace the arms the hand targets reach, or clear them with `None`.
    pub fn set_arms(&mut self, arms: Option<Arms>) {
        self.arms = arms;
    }

    /// Hold the left and right hand targets until set again. `None` leaves that arm as the
    /// clip poses it.
    ///
    /// # Panics
    /// In debug builds, when an offset is not finite.
    pub fn set_hand_targets(&mut self, left: Option<HandTarget>, right: Option<HandTarget>) {
        for target in [left, right].into_iter().flatten() {
            debug_assert!(
                target.offset.to_cols_array().iter().all(|v| v.is_finite()),
                "hand target offset must be finite, got {target:?}"
            );
        }
        self.hand_targets = [left, right];
    }

    /// The held `[left, right]` hand targets; `None` until set.
    pub fn hand_targets(&self) -> [Option<HandTarget>; 2] {
        self.hand_targets
    }

    /// Hold the hand weight, clamped to `[0, 1]`, until set again.
    ///
    /// # Panics
    /// In debug builds, when `weight` is not finite.
    pub fn set_hand_weight(&mut self, weight: f32) {
        debug_assert!(
            weight.is_finite(),
            "hand weight must be finite, got {weight}"
        );
        self.hand_weight = weight.clamp(0.0, 1.0);
    }

    /// The held hand weight; 0 until set.
    pub fn hand_weight(&self) -> f32 {
        self.hand_weight
    }

    /// Replace the legs the foot targets plant, or clear them with `None`.
    pub fn set_feet(&mut self, feet: Option<Feet>) {
        self.feet = feet;
    }

    /// Hold the left and right foot targets, in the model's frame (+Y up, +Z front, before the
    /// root transform), until set again. `None` leaves that foot as the clip poses it.
    ///
    /// # Panics
    /// In debug builds, when a point or up is not finite, or an up is zero.
    pub fn set_foot_targets(&mut self, left: Option<FootTarget>, right: Option<FootTarget>) {
        for target in [left, right].into_iter().flatten() {
            debug_assert!(
                target.point.is_finite() && target.up.is_finite(),
                "foot target point and up must be finite, got {target:?}"
            );
            debug_assert!(
                target.up != Vec3::ZERO,
                "foot target up must be non-zero, got {target:?}"
            );
        }
        self.targets = [left, right];
    }

    /// The held `[left, right]` foot targets; `None` until set.
    pub fn foot_targets(&self) -> [Option<FootTarget>; 2] {
        self.targets
    }

    /// Hold the foot weight, clamped to `[0, 1]`, until set again. 0 poses the clip exactly;
    /// 1 plants the feet fully; see [`Animator::pose`].
    ///
    /// # Panics
    /// In debug builds, when `weight` is not finite.
    pub fn set_foot_weight(&mut self, weight: f32) {
        debug_assert!(
            weight.is_finite(),
            "foot weight must be finite, got {weight}"
        );
        self.weight = weight.clamp(0.0, 1.0);
    }

    /// The held foot weight; 0 until set.
    pub fn foot_weight(&self) -> f32 {
        self.weight
    }

    pub fn base(&self) -> &ClipPlayer {
        &self.base
    }

    pub fn base_mut(&mut self) -> &mut ClipPlayer {
        &mut self.base
    }

    pub fn action(&self) -> Option<&ClipPlayer> {
        self.action.as_ref().map(|action| &action.player)
    }

    /// Replace any running action with `clip` over `region`, restarted at time 0.
    ///
    /// # Errors
    /// [`ClipError::UnknownClip`] when the model has no such clip;
    /// [`ClipError::NodeOutOfRange`] when `region` starts past the model's last node.
    /// Nothing changes on an error.
    pub fn play_action(
        &mut self,
        model: &Model,
        clip: &str,
        playback: Playback,
        region: Region,
    ) -> Result<(), ClipError> {
        let count = model.nodes().len();
        if let Region::From(node) = region
            && node >= count
        {
            return Err(ClipError::NodeOutOfRange { node, count });
        }
        self.action = Some(Action {
            player: ClipPlayer::new(model, clip, playback)?,
            region,
        });
        Ok(())
    }

    /// Replace the aim chain: the nodes the aim pitch turns, each by its share.
    pub fn set_aim_chain(&mut self, links: impl IntoIterator<Item = AimLink>) {
        self.aim = links.into_iter().collect();
    }

    /// Hold the aim pitch, in radians, until it is set again; see [`Animator::pose`] for what
    /// it does.
    ///
    /// Positive raises the front. Bodies face +Z with +Y up (glTF's front), so a pitch `θ` up
    /// turns a node by `Quat::from_rotation_x(-θ)`. A rig exported facing -Z pitches inverted;
    /// that is an export fix.
    ///
    /// # Panics
    /// In debug builds, when `radians` is not finite.
    pub fn set_aim_pitch(&mut self, radians: f32) {
        debug_assert!(
            radians.is_finite(),
            "aim pitch must be finite, got {radians}"
        );
        self.pitch = radians;
    }

    /// The held aim pitch in radians; 0 until set.
    pub fn aim_pitch(&self) -> f32 {
        self.pitch
    }

    /// Hold the aim yaw, in radians, until it is set again: the angle of the aim from the legs'
    /// facing, which is the model frame (+Z front, +Y up, before the root transform). See
    /// [`Animator::pose`] for what it does.
    ///
    /// Positive turns the front toward +X (the model's left), as `Quat::from_rotation_y(θ)`
    /// and Searchlight's own yaw. The angle is not wrapped or clamped.
    ///
    /// # Panics
    /// In debug builds, when `radians` is not finite.
    pub fn set_aim_yaw(&mut self, radians: f32) {
        debug_assert!(radians.is_finite(), "aim yaw must be finite, got {radians}");
        self.yaw = radians;
    }

    /// The held aim yaw in radians; 0 until set.
    pub fn aim_yaw(&self) -> f32 {
        self.yaw
    }

    /// Hold the look pitch, in radians, until it is set again: the pitch the neck and head take
    /// past what the spine's aim pitch gives, through each link's `look_share`. See
    /// [`Animator::pose`].
    ///
    /// Sign as the aim pitch: positive raises the front. [`Animator::advance`] leaves it alone, so
    /// set it each tick from the commands, like the aim pitch.
    ///
    /// # Panics
    /// In debug builds, when `radians` is not finite.
    pub fn set_look_pitch(&mut self, radians: f32) {
        debug_assert!(
            radians.is_finite(),
            "look pitch must be finite, got {radians}"
        );
        self.look = radians;
    }

    /// The held look pitch in radians; 0 until set.
    pub fn look_pitch(&self) -> f32 {
        self.look
    }

    /// Drop the action; the pose is the base's from now on.
    pub fn cancel_action(&mut self) {
        self.action = None;
    }

    /// Advance the base by `dt`. An action that was already finished before this call is
    /// dropped; otherwise it advances too. So an action's last pose is read on the tick it
    /// is reached and the base returns on the next. See the type docs for tick order.
    ///
    /// # Panics
    /// When `model` has fewer clips than a player was made on.
    pub fn advance(&mut self, model: &Model, dt: f32) {
        self.base.advance(model, dt);
        if self
            .action
            .as_ref()
            .is_some_and(|action| action.player.is_finished(model))
        {
            self.action = None;
        } else if let Some(action) = &mut self.action {
            action.player.advance(model, dt);
        }
    }

    /// The base's pose, with the action's clip posing its region if one is running (see
    /// [`Model::layered_pose`]), then the aim pitch, look pitch and aim yaw applied. The order
    /// is: clip, upper-body layer, aim pitch, look pitch and aim yaw, feet, hands.
    ///
    /// The look pitch joins the aim pitch in one angle per link, `pitch × pitch_share + look ×
    /// look_share`, the look term added only when the link's look share is non-zero. Everywhere
    /// below, "the pitch turn" means that angle, and the cumulative `P · pitch` is
    /// `pitch × Σ pitch_share + look × Σ look_share` over the links at or above the node. A link
    /// whose combined angle is exactly 0 turns nothing, and a look share or look pitch of 0 gives
    /// the pose without a look pitch, bit for bit.
    ///
    /// The pitch turns each aim-chain node's posed global by `pitch_share × pitch` about the
    /// model's X axis (the character's side axis, whatever the clip does to the pelvis),
    /// pivoting on the node's own origin, which stays where its already turned parent puts it.
    /// Everything above the chain moves by one rigid motion whose rotation is
    /// `pitch × Σ pitch_share`; with shares summing to 1 that is the full pitch. Links with a
    /// pitch share of exactly 0, a zero pitch or an empty chain turn nothing, so the pose is
    /// then bit-equal to the unpitched one. Sign and axis are as in
    /// [`Animator::set_aim_pitch`].
    ///
    /// While any link has a non-zero yaw share the chain turns by cumulative angles instead:
    /// a node whose links at or above it sum to `Y` (yaw) and `P` (pitch) turns by
    /// `Ry(Y·yaw) · Rx(−P·pitch) · Ry(−Y·ψ)`, and each link by that over its parent's. `ψ` is
    /// the twist about model +Y of the chain's last node (the highest index) in the clip and
    /// layer pose, from its rest, so with yaw shares summing to 1 the chest holds the aim
    /// whatever the clip does to the hips: the clip's twist is taken out first, then the pitch
    /// is applied about the legs' side axis, then the yaw. Link order and duplicate links
    /// do not matter. With every yaw share exactly 0 the pose is bit-equal to the one without
    /// a yaw. Sign and frame are as in [`Animator::set_aim_yaw`].
    ///
    /// Then, with legs set, a weight above 0 and a target on a foot, the feet are planted on
    /// the finished globals. The pelvis and everything below it drop by `weight` times the
    /// lowest target's offset below its clip sole, at most `max_drop`, along model -Y; it never
    /// rises. Each targeted foot's goal is the clip sole blended toward the target point by the
    /// weight, and its sole's up turns toward the normalised target up by the same blend. The
    /// knee bends in the plane of the clip's thigh and calf (forward, +Z, for a straight clip
    /// leg), and a goal out of reach straightens the leg toward it without stretching. With no
    /// legs, no target or a weight of exactly 0 the pose is the unplanted one, bit for bit.
    ///
    /// Last, with arms set, a hand weight above 0 and a target on a hand, the hands reach their
    /// targets on the planted globals. A target's global is its anchor node's posed global (after
    /// the aim and the feet, before the hands) times its offset; both are resolved before either
    /// arm moves. Each targeted grip's goal is the clip grip blended toward the target point by
    /// the hand weight, and the hand turns toward the target's rotation by the same blend. The
    /// elbow bends in the plane of the clip's upper arm and forearm (down, -Y, then back, -Z,
    /// for a straight clip arm), and a goal out of reach straightens the arm toward it without
    /// stretching. With no arms, no target or a hand weight of exactly 0 the pose is the
    /// unheld one, bit for bit.
    ///
    /// An arm with an elbow direction (see [`Animator::set_elbow_directions`]) turns about its
    /// shoulder-to-hand line, the hand staying on its target, until the elbow lies on the side
    /// of that line the direction points to; at hand weight `w` it goes `w` of the angle from
    /// the side it has without a direction (see below). A direction within about 0.6 degrees of the line
    /// (a square part of its unit vector of 0.01 or less) gives no side, and the elbow keeps the
    /// clip's. Each bone turns so that the elbow stays a hinge about the same axis of the bone
    /// as in the clip. Without a direction the side is the clip's, measured against the clip's
    /// own shoulder-to-hand line and turned by the shortest arc to the new line, so a limb that
    /// is nearly straight does not flip its bend, and the same holds for a knee on its hip-to-ankle line.
    ///
    /// # Panics
    /// When `model` has fewer clips than a player was made on, or when a link's node is not a
    /// node of `model` (with yaw shares set every link is checked; otherwise only a link whose
    /// pitch turn is not exactly 0).
    pub fn pose(&self, model: &Model) -> Pose {
        let pose = self.turned(model, self.locals(model));
        let pose = match &self.feet {
            Some(feet) => feet::plant(model, pose, feet, self.targets, self.weight),
            None => pose,
        };
        match &self.arms {
            Some(arms) => hands::grip(
                model,
                pose,
                arms,
                self.hand_targets,
                self.elbow_directions,
                self.hand_weight,
            ),
            None => pose,
        }
    }

    /// The steady pose: [`Animator::pose`] with a looping base clip replaced by its average over
    /// one loop, and nothing else changed. An eye read from it has none of the clip's head
    /// motion (a walk's bob), at any aim pitch, look pitch and aim yaw, yet follows what is not
    /// bob: a `Once` or `Ticks` base clip (a crouch) plays as sampled, a running action keeps its
    /// motion in its region, the aim, look and yaw turn the body as in `pose`, and the feet's
    /// pelvis drop is applied.
    ///
    /// With legs, a target and a weight above 0 the pelvis and everything below it move by the
    /// drop `pose`'s rule gives for this pose's own averaged soles, not the clip's: those bob,
    /// so a drop measured on them would carry the bob into the steady eye. The legs are not
    /// planted and are averaged too, so this is not a pose to draw or to ride hit volumes on:
    /// it is for reading the steady eye and anything else that must not bob.
    ///
    /// The sim reads its eye from the steady pose and presentation draws a share of the clip's
    /// head motion on top, a per-player setting the sim never reads:
    ///
    /// ```
    /// # use glam::{Affine3A, Quat};
    /// # use moho_level::Model;
    /// # use moho_level::anim::{Animator, Eye};
    /// # fn read(animator: &Animator, model: &Model, eye: Eye, root: Affine3A, view: Quat, share: f32) {
    /// let steady = eye.point(animator.steady_pose(model).nodes(), root, view);
    /// let posed = eye.point(animator.pose(model).nodes(), root, view);
    /// let drawn = Eye::bobbed(steady, posed, share);
    /// # }
    /// ```
    ///
    /// # Panics
    /// As [`Animator::pose`].
    pub fn steady_pose(&self, model: &Model) -> Pose {
        let locals = match self.base.playback() {
            Playback::Loop => model.steady_locals(self.base.clip(), self.action_source()),
            Playback::Once | Playback::Ticks(_) => self.locals(model),
        };
        let steady = self.turned(model, locals);
        match &self.feet {
            Some(feet) => {
                let drop = feet::pelvis_drop(&steady, feet, self.targets, self.weight);
                feet::lower(model, steady, feet.pelvis, drop)
            }
            None => steady,
        }
    }

    /// The running action's (clip, time) and region, as the model's locals take them.
    fn action_source(&self) -> Option<((usize, f32), Region)> {
        self.action
            .as_ref()
            .map(|action| ((action.player.clip(), action.player.time()), action.region))
    }

    /// The base and action locals at this tick's clip times.
    fn locals(&self, model: &Model) -> Vec<Affine3A> {
        model.locals((self.base.clip(), self.base.time()), self.action_source())
    }

    /// `locals` composed with the aim, look and yaw turns.
    fn turned(&self, model: &Model, locals: Vec<Affine3A>) -> Pose {
        if self.aim.iter().any(|link| link.yaw_share != 0.0) {
            self.yawed(model, locals)
        } else {
            model.compose(locals, &self.aim_turns())
        }
    }

    /// The turn about the side axis for the shares; both pose paths use it. The look term is
    /// skipped for a zero look share so the angle stays bit-equal to the pitch-only one.
    fn pitch_angle(&self, pitch_share: f32, look_share: f32) -> f32 {
        let pitched = self.pitch * pitch_share;
        if look_share == 0.0 {
            -pitched
        } else {
            -(pitched + self.look * look_share)
        }
    }

    /// One `(node, turn)` per aim link whose angle is not exactly 0.
    fn aim_turns(&self) -> Vec<(usize, Quat)> {
        let mut turns = Vec::new();
        for link in &self.aim {
            let angle = self.pitch_angle(link.pitch_share, link.look_share);
            if angle != 0.0 {
                turns.push((link.node, Quat::from_rotation_x(angle)));
            }
        }
        turns
    }

    /// The pose with the chain turned by yaw and pitch together: the clip's own twist at the
    /// chain's last node is held out, then the pitch and the yaw are applied; see
    /// [`Animator::pose`].
    fn yawed(&self, model: &Model, locals: Vec<Affine3A>) -> Pose {
        let count = model.nodes().len();
        // Per node: `None` when it has no link, else its (yaw, pitch, look) shares summed over
        // duplicates.
        let mut own: Vec<Option<Vec3>> = vec![None; count];
        let mut last = 0;
        for link in &self.aim {
            assert!(
                link.node < count,
                "aim link node {} is not a node of the model (count {count})",
                link.node
            );
            let shares = Vec3::new(link.yaw_share, link.pitch_share, link.look_share);
            own[link.node] = Some(own[link.node].map_or(shares, |sum| sum + shares));
            last = last.max(link.node);
        }
        let clip = model.compose(locals.clone(), &[]);
        let hold = hold_angle(
            clip.nodes()[last].to_scale_rotation_translation().1,
            model.nodes()[last].rest.to_scale_rotation_translation().1,
        );
        let cumulative_turn = |sum: Vec3| {
            Quat::from_rotation_y(sum.x * self.yaw)
                * Quat::from_rotation_x(self.pitch_angle(sum.y, sum.z))
                * Quat::from_rotation_y(-sum.x * hold)
        };
        let mut sums = vec![Vec3::ZERO; count];
        let mut turns = Vec::new();
        for (index, node) in model.nodes().iter().enumerate() {
            let inherited = node.parent.map_or(Vec3::ZERO, |parent| sums[parent]);
            sums[index] = inherited + own[index].unwrap_or(Vec3::ZERO);
            if own[index].is_some() {
                let turn = cumulative_turn(sums[index]) * cumulative_turn(inherited).conjugate();
                turns.push((index, turn));
            }
        }
        model.compose(locals, &turns)
    }
}

/// The twist about model +Y, in radians, of `clip` relative to `rest` (the swing-twist twist of
/// `clip · rest⁻¹`, the shorter way round). A half-turn swing has no twist and gives 0.
fn hold_angle(clip: Quat, rest: Quat) -> f32 {
    let delta = clip * rest.conjugate();
    let (w, y) = if delta.w < 0.0 {
        (-delta.w, -delta.y)
    } else {
        (delta.w, delta.y)
    };
    2.0 * Vec2::new(w, y).to_angle()
}

/// The index of `model`'s first clip called `name`.
fn find(model: &Model, name: &str) -> Result<usize, ClipError> {
    model.clip(name).ok_or_else(|| ClipError::UnknownClip {
        name: name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use glam::{Affine3A, Quat, Vec3};
    use proptest::prelude::*;

    use super::{
        Animator, Channel, Clip, ClipError, ClipPlayer, Interpolation, Playback, Region, Track,
        hold_angle,
    };
    use crate::{Model, ModelNode};

    fn track_x(times: &[f32], xs: &[f32]) -> Track {
        Track::Translation {
            times: times.to_vec(),
            values: xs.iter().map(|&x| Vec3::new(x, 0.0, 0.0)).collect(),
        }
    }

    fn clip(name: &str, channels: Vec<Channel>) -> Clip {
        Clip::new(Some(name.to_owned()), channels)
    }

    fn channel(interpolation: Interpolation, track: Track) -> Channel {
        Channel {
            node: 0,
            interpolation,
            track,
        }
    }

    fn model_with(clips: Vec<Clip>) -> Model {
        let node = ModelNode {
            name: None,
            parent: None,
            local: Affine3A::IDENTITY,
            rest: Affine3A::IDENTITY,
        };
        Model::for_tests(vec![node], clips)
    }

    /// A 4-second clip moving node 0 along x from 0 to 4 at one unit per second.
    fn ramp() -> Clip {
        clip(
            "ramp",
            vec![channel(
                Interpolation::Linear,
                track_x(&[0.0, 4.0], &[0.0, 4.0]),
            )],
        )
    }

    fn x_at(player: &ClipPlayer, model: &Model) -> f32 {
        player.pose(model).nodes()[0].translation.x
    }

    fn x_after(model: &Model, playback: Playback, dt: f32) -> f32 {
        let mut player = ClipPlayer::new(model, "ramp", playback).expect("clip exists");
        player.advance(model, dt);
        x_at(&player, model)
    }

    fn assert_near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() <= 1e-5, "{actual} != {expected}");
    }

    #[test]
    fn duration_is_the_latest_key_time_over_all_channels_and_zero_with_none() {
        let two = clip(
            "two",
            vec![
                channel(
                    Interpolation::Step,
                    Track::Scale {
                        times: vec![0.0, 2.0, 3.5],
                        values: vec![Vec3::ONE; 3],
                    },
                ),
                channel(Interpolation::Linear, track_x(&[0.0, 1.5], &[0.0, 1.0])),
            ],
        );
        let empty = clip("empty", Vec::new());

        assert_eq!(two.duration(), 3.5);
        assert_eq!(empty.duration(), 0.0);
        assert_eq!(two.name(), Some("two"));
    }

    #[test]
    fn a_looping_player_after_one_and_a_quarter_durations_is_at_a_quarter() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");

        player.advance(&model, 5.0);

        assert_near(player.time(), 1.0);
        assert_near(x_at(&player, &model), 1.0);
    }

    #[test]
    fn a_once_player_holds_the_end_after_twice_its_duration() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Once).expect("clip exists");

        player.advance(&model, 8.0);

        assert_eq!(player.time(), 4.0);
        assert_near(x_at(&player, &model), 4.0);
    }

    #[test]
    fn playing_another_clip_restarts_at_time_zero() {
        let other = clip(
            "other",
            vec![channel(
                Interpolation::Linear,
                track_x(&[0.0, 2.0], &[7.0, 9.0]),
            )],
        );
        let model = model_with(vec![ramp(), other]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
        player.set_speed(2.0);
        player.advance(&model, 1.0);

        player
            .play(&model, "other", Playback::Once)
            .expect("clip exists");

        assert_eq!(player.clip(), 1);
        assert_eq!(player.time(), 0.0);
        assert_eq!(player.playback(), Playback::Once);
        assert_eq!(player.speed(), 2.0);
        assert_near(x_at(&player, &model), 7.0);
    }

    #[test]
    fn a_looping_player_advanced_by_exactly_one_duration_is_at_time_zero() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");

        player.advance(&model, 4.0);

        assert_eq!(player.time(), 0.0);
        assert_near(x_at(&player, &model), 0.0);
    }

    #[test]
    fn the_first_of_two_clips_sharing_a_name_is_found() {
        let first = clip("same", Vec::new());
        let second = clip("same", Vec::new());
        let model = model_with(vec![ramp(), first, second]);

        assert_eq!(model.clip("same"), Some(1));
        assert_eq!(model.clip("ramp"), Some(0));
        assert_eq!(model.clip("missing"), None);
    }

    #[test]
    fn translation_and_rotation_channels_on_one_node_both_apply() {
        let quarter_turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let translation = || {
            channel(
                Interpolation::Step,
                Track::Translation {
                    times: vec![0.0],
                    values: vec![Vec3::new(3.0, 0.0, 0.0)],
                },
            )
        };
        let rotation = || {
            channel(
                Interpolation::Step,
                Track::Rotation {
                    times: vec![0.0],
                    values: vec![quarter_turn],
                },
            )
        };
        let moves_then_turns = clip("a", vec![translation(), rotation()]);
        let turns_then_moves = clip("b", vec![rotation(), translation()]);
        let model = model_with(vec![moves_then_turns, turns_then_moves]);

        let expected = Affine3A::from_rotation_translation(quarter_turn, Vec3::new(3.0, 0.0, 0.0));
        for name in ["a", "b"] {
            let player = ClipPlayer::new(&model, name, Playback::Once).expect("clip exists");
            let posed = player.pose(&model).nodes()[0];
            assert!(posed.abs_diff_eq(expected, 1e-5), "{name}: {posed:?}");
        }
    }

    #[test]
    fn a_cubic_rotation_is_renormalised_after_the_hermite_step() {
        let quarter_turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let zero = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);
        // Zero tangents: the midpoint is the raw average of the two keys, which is
        // shorter than unit length.
        let spline = clip(
            "ramp",
            vec![channel(
                Interpolation::CubicSpline,
                Track::Rotation {
                    times: vec![0.0, 2.0],
                    values: vec![zero, Quat::IDENTITY, zero, zero, quarter_turn, zero],
                },
            )],
        );
        let model = model_with(vec![spline]);
        let raw = (Quat::IDENTITY * 0.5) + (quarter_turn * 0.5);
        assert!(raw.length() < 0.95, "the raw Hermite result is not unit");

        let mut player = ClipPlayer::new(&model, "ramp", Playback::Once).expect("clip exists");
        player.advance(&model, 1.0);

        let posed = player.pose(&model).nodes()[0];
        let expected = Affine3A::from_quat(raw.normalize());
        assert!(
            posed.abs_diff_eq(expected, 1e-5),
            "{posed:?} != {expected:?}"
        );
        for axis in [posed.x_axis, posed.y_axis, posed.z_axis] {
            assert_near(axis.length(), 1.0);
        }
    }

    #[test]
    fn playing_an_unknown_clip_fails_naming_it_and_keeps_clip_and_time() {
        let other = clip(
            "other",
            vec![channel(
                Interpolation::Step,
                track_x(&[0.0, 1.0], &[0.0, 1.0]),
            )],
        );
        let model = model_with(vec![ramp(), other]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
        player.advance(&model, 1.5);

        let err = player
            .play(&model, "dance", Playback::Once)
            .expect_err("no such clip");
        let at_creation =
            ClipPlayer::new(&model, "dance", Playback::Loop).expect_err("no such clip either");

        assert_eq!(
            err,
            ClipError::UnknownClip {
                name: "dance".into()
            }
        );
        assert_eq!(err.to_string(), "model has no clip named `dance`");
        assert_eq!(at_creation, err);
        assert_eq!(player.clip(), 0);
        assert_eq!(player.time(), 1.5);
        assert_eq!(player.playback(), Playback::Loop);
        player.advance(&model, 3.0);
        assert_near(player.time(), 0.5);
    }

    #[test]
    fn step_holds_the_previous_key() {
        let stepped = clip(
            "ramp",
            vec![channel(
                Interpolation::Step,
                track_x(&[0.0, 1.0, 2.0], &[0.0, 10.0, 20.0]),
            )],
        );
        let model = model_with(vec![stepped]);

        let before = x_after(&model, Playback::Once, 0.99);
        let on = x_after(&model, Playback::Once, 1.0);
        let between = x_after(&model, Playback::Once, 1.5);
        let end = x_after(&model, Playback::Once, 2.0);

        assert_eq!(before, 0.0);
        assert_eq!(on, 10.0);
        assert_eq!(between, 10.0);
        assert_eq!(end, 20.0);
    }

    #[test]
    fn linear_rotation_slerps() {
        let quarter_turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let turning = clip(
            "ramp",
            vec![channel(
                Interpolation::Linear,
                Track::Rotation {
                    times: vec![0.0, 1.0],
                    values: vec![Quat::IDENTITY, quarter_turn],
                },
            )],
        );
        let model = model_with(vec![turning]);

        let (eighth, half, whole) = (0.25_f32, 0.5_f32, 1.0_f32);
        let at = |t: f32| {
            let mut player = ClipPlayer::new(&model, "ramp", Playback::Once).expect("clip exists");
            player.advance(&model, t);
            player.pose(&model).nodes()[0]
        };

        for t in [eighth, half, whole] {
            let expected =
                Affine3A::from_quat(Quat::from_rotation_z(t * std::f32::consts::FRAC_PI_2));
            assert!(
                at(t).abs_diff_eq(expected, 1e-5),
                "t={t}: {:?} != {expected:?}",
                at(t)
            );
        }
    }

    #[test]
    fn cubic_spline_passes_through_keys_and_follows_tangents() {
        // Per key: in-tangent, value, out-tangent. Keys at 0, 2 and 4, so a tangent
        // contributes `0.125 * 2 * tangent` at a segment's midpoint. Second segment
        // midpoint: 0.5 * 1 + 0.25 * 2 + 0.5 * 3 - 0.25 * 4 = 1.5.
        let spline = |out_of_first: f32, into_second: f32| {
            let v = |x: f32| Vec3::new(x, 0.0, 0.0);
            clip(
                "ramp",
                vec![channel(
                    Interpolation::CubicSpline,
                    Track::Translation {
                        times: vec![0.0, 2.0, 4.0],
                        values: vec![
                            v(9.0),
                            v(0.0),
                            v(out_of_first),
                            v(into_second),
                            v(1.0),
                            v(2.0),
                            v(4.0),
                            v(3.0),
                            v(9.0),
                        ],
                    },
                )],
            )
        };
        let out_tangent = model_with(vec![spline(1.0, 0.0)]);
        let in_tangent = model_with(vec![spline(0.0, 1.0)]);

        let start = x_after(&out_tangent, Playback::Once, 0.0);
        let end = x_after(&out_tangent, Playback::Once, 2.0);
        let mid_out = x_after(&out_tangent, Playback::Once, 1.0);
        let mid_in = x_after(&in_tangent, Playback::Once, 1.0);
        let second_mid = x_after(&out_tangent, Playback::Once, 3.0);
        let last = x_after(&out_tangent, Playback::Once, 4.0);

        assert_near(start, 0.0);
        assert_near(end, 1.0);
        assert_near(mid_out, 0.75);
        assert_near(mid_in, 0.25);
        assert_near(second_mid, 1.5);
        assert_near(last, 3.0);
    }

    #[test]
    fn outside_the_keys_holds_the_first_or_last_value() {
        let held = clip(
            "ramp",
            vec![
                channel(Interpolation::Linear, track_x(&[1.0, 2.0], &[10.0, 20.0])),
                channel(
                    Interpolation::Linear,
                    Track::Scale {
                        times: vec![0.0, 4.0],
                        values: vec![Vec3::ONE, Vec3::splat(3.0)],
                    },
                ),
            ],
        );
        let model = model_with(vec![held]);

        let before = x_after(&model, Playback::Once, 0.5);
        let after = x_after(&model, Playback::Once, 3.0);

        assert_eq!(before, 10.0);
        assert_eq!(after, 20.0);
    }

    #[test]
    fn a_scale_channel_replaces_only_the_scale_of_a_decomposed_local() {
        let local = Affine3A::from_scale_rotation_translation(
            Vec3::splat(2.0),
            Quat::from_rotation_y(0.5),
            Vec3::new(1.0, 2.0, 3.0),
        );
        let node = ModelNode {
            name: None,
            parent: None,
            local,
            rest: local,
        };
        let growing = clip(
            "grow",
            vec![channel(
                Interpolation::Linear,
                Track::Scale {
                    times: vec![0.0, 1.0],
                    values: vec![Vec3::ONE, Vec3::splat(4.0)],
                },
            )],
        );
        let model = Model::for_tests(vec![node], vec![growing]);
        let mut player = ClipPlayer::new(&model, "grow", Playback::Once).expect("clip exists");

        player.advance(&model, 1.0);

        let expected = Affine3A::from_scale_rotation_translation(
            Vec3::splat(4.0),
            Quat::from_rotation_y(0.5),
            Vec3::new(1.0, 2.0, 3.0),
        );
        assert!(
            player.pose(&model).nodes()[0].abs_diff_eq(expected, 1e-5),
            "{:?}",
            player.pose(&model).nodes()[0]
        );
    }

    #[test]
    fn advance_scales_by_speed_and_negative_speed_wraps_backwards() {
        let model = model_with(vec![ramp()]);
        let mut fast = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
        fast.set_speed(2.0);
        let mut backwards = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
        backwards.set_speed(-1.0);
        let mut backwards_once =
            ClipPlayer::new(&model, "ramp", Playback::Once).expect("clip exists");
        backwards_once.set_speed(-1.0);

        fast.advance(&model, 1.0);
        let after_one = fast.time();
        fast.advance(&model, 1.5);
        backwards.advance(&model, 1.0);
        backwards_once.advance(&model, 1.0);

        assert_near(after_one, 2.0);
        assert_near(fast.time(), 1.0);
        assert_near(backwards.time(), 3.0);
        assert_eq!(backwards_once.time(), 0.0);
        assert_eq!(fast.speed(), 2.0);
    }

    #[test]
    fn a_looping_player_stepped_back_by_a_hair_stays_below_its_duration() {
        let model = model_with(vec![ramp()]);
        let duration = model.clips()[0].duration();

        for hair in [1e-8_f32, 1e-7] {
            let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
            player.set_speed(-1.0);

            player.advance(&model, hair);

            assert!(
                (0.0..duration).contains(&player.time()),
                "stepping back {hair} gave {} outside [0, {duration})",
                player.time()
            );
        }
    }

    #[test]
    fn a_non_finite_step_or_zero_length_clip_leaves_time_unchanged() {
        let still = clip("still", Vec::new());
        let model = model_with(vec![ramp(), still]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
        player.advance(&model, 1.0);
        let mut empty_loop = ClipPlayer::new(&model, "still", Playback::Loop).expect("clip exists");
        let mut empty_once = ClipPlayer::new(&model, "still", Playback::Once).expect("clip exists");

        player.advance(&model, f32::NAN);
        player.advance(&model, f32::INFINITY);
        player.advance(&model, f32::NEG_INFINITY);
        player.set_speed(f32::INFINITY);
        player.advance(&model, 1.0);
        player.advance(&model, 0.0);
        empty_loop.advance(&model, 1.0);
        empty_once.advance(&model, 1.0);

        assert_eq!(player.time(), 1.0);
        assert_eq!(empty_loop.time(), 0.0);
        assert_eq!(empty_once.time(), 0.0);
    }

    fn ticks(n: u32) -> Playback {
        Playback::Ticks(NonZeroU32::new(n).expect("n is positive"))
    }

    #[test]
    fn ticks_playback_ignores_dt_and_speed() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", ticks(4)).expect("clip exists");
        player.set_speed(-3.0);
        let mut times = Vec::new();

        for dt in [100.0, f32::NAN, 0.0, -5.0] {
            player.advance(&model, dt);
            times.push(player.time());
        }
        player.advance(&model, 1.0);

        assert_eq!(times, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(player.time(), 4.0);
        assert_eq!(player.speed(), -3.0);
        assert!(player.is_finished(&model));
    }

    #[test]
    fn play_resets_ticks_elapsed() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", ticks(4)).expect("clip exists");
        for _ in 0..3 {
            player.advance(&model, 0.0);
        }

        player.play(&model, "ramp", ticks(4)).expect("clip exists");

        assert_eq!(player.time(), 0.0);
        assert!(!player.is_finished(&model));
        for _ in 0..3 {
            player.advance(&model, 0.0);
        }
        assert_eq!(player.time(), 3.0);
        assert!(!player.is_finished(&model));
        player.advance(&model, 0.0);
        assert_eq!(player.time(), 4.0);
        assert!(player.is_finished(&model));
    }

    #[test]
    fn once_backwards_is_finished_at_zero() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Once).expect("clip exists");

        assert!(!player.is_finished(&model));
        player.set_speed(-1.0);
        assert!(player.is_finished(&model));

        player.set_speed(1.0);
        player.advance(&model, 2.0);
        assert!(!player.is_finished(&model));
        player.set_speed(-1.0);
        assert!(!player.is_finished(&model));
        player.advance(&model, 2.0);
        assert_eq!(player.time(), 0.0);
        assert!(player.is_finished(&model));

        player.set_speed(1.0);
        player.advance(&model, 4.0);
        assert!(player.is_finished(&model));
    }

    /// A 2-second clip moving node 0 along x from 0 to `to`.
    fn moving(name: &str, to: f32) -> Clip {
        clip(
            name,
            vec![channel(
                Interpolation::Linear,
                track_x(&[0.0, 2.0], &[0.0, to]),
            )],
        )
    }

    fn animator_on(model: &Model) -> Animator {
        Animator::new(ClipPlayer::new(model, "ramp", Playback::Loop).expect("clip exists"))
    }

    #[test]
    fn a_one_tick_action_shows_its_last_pose_at_once_and_is_dropped_on_the_next_advance() {
        let model = model_with(vec![ramp(), moving("act", 9.0)]);
        let mut animator = animator_on(&model);
        animator
            .play_action(&model, "act", ticks(1), Region::Whole)
            .expect("clip exists");

        animator.advance(&model, 0.5);

        let action = animator.action().expect("held on its last tick");
        assert!(action.is_finished(&model));
        assert_eq!(action.time(), 2.0);
        assert_eq!(animator.pose(&model), model.pose(1, 2.0));
        animator.advance(&model, 0.5);
        assert!(animator.action().is_none());
        assert_eq!(animator.pose(&model), animator.base().pose(&model));
        assert_eq!(animator.base().time(), 1.0);
    }

    #[test]
    fn ticks_playback_at_the_end_of_a_maximal_count_holds_without_overflow() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", ticks(u32::MAX)).expect("clip exists");
        player.elapsed = u32::MAX;

        player.advance(&model, 1.0);

        assert_eq!(player.elapsed, u32::MAX);
        assert_eq!(player.time(), 4.0);
        assert!(player.is_finished(&model));
    }

    #[test]
    fn a_once_action_on_a_zero_length_clip_is_finished_and_dropped_on_the_next_advance() {
        let model = model_with(vec![ramp(), clip("still", Vec::new())]);
        let mut animator = animator_on(&model);

        animator
            .play_action(&model, "still", Playback::Once, Region::Whole)
            .expect("clip exists");

        assert!(animator.action().expect("playing").is_finished(&model));
        animator.advance(&model, 0.5);
        assert!(animator.action().is_none());
        assert_eq!(animator.pose(&model), animator.base().pose(&model));
    }

    #[test]
    fn switching_the_base_clip_under_an_action_leaves_the_action_alone() {
        let model = model_with(vec![ramp(), moving("act", 9.0), moving("other", 5.0)]);
        let mut animator = animator_on(&model);
        animator
            .play_action(&model, "act", ticks(10), Region::Whole)
            .expect("clip exists");
        for _ in 0..3 {
            animator.advance(&model, 0.5);
        }
        let action_before = animator.action().expect("playing").clone();

        animator
            .base_mut()
            .play(&model, "other", Playback::Loop)
            .expect("clip exists");

        assert_eq!(animator.action(), Some(&action_before));
        assert_eq!(animator.pose(&model), action_before.pose(&model));
        animator.cancel_action();
        assert_eq!(animator.pose(&model), model.pose(2, 0.0));
    }

    #[test]
    fn play_action_from_a_node_past_the_last_is_rejected_naming_the_node_and_count() {
        let model = model_with(vec![ramp(), moving("act", 9.0)]);
        let count = model.nodes().len();

        for node in [count, count + 5] {
            let mut animator = animator_on(&model);

            let result = animator.play_action(&model, "act", Playback::Once, Region::From(node));

            let error = result.expect_err("region starts past the last node");
            assert_eq!(error, ClipError::NodeOutOfRange { node, count });
            let text = error.to_string();
            assert!(text.contains(&node.to_string()), "{text}");
            assert!(text.contains(&count.to_string()), "{text}");
            assert!(animator.action().is_none());
        }
    }

    #[test]
    fn a_rejected_region_leaves_the_running_action_and_the_animator_unchanged() {
        let model = model_with(vec![ramp(), moving("act", 9.0), moving("other", 5.0)]);
        let count = model.nodes().len();
        let mut animator = animator_on(&model);
        animator
            .play_action(&model, "act", ticks(10), Region::Whole)
            .expect("clip exists");
        animator.advance(&model, 0.5);
        let before = animator.clone();

        let result = animator.play_action(&model, "other", Playback::Once, Region::From(count));

        assert_eq!(
            result,
            Err(ClipError::NodeOutOfRange { node: count, count })
        );
        assert_eq!(animator, before);
        assert_eq!(animator.action(), before.action());
    }

    #[test]
    fn play_action_from_the_last_node_is_accepted() {
        let model = model_with(vec![ramp(), moving("act", 9.0)]);
        let last = model.nodes().len() - 1;
        let mut animator = animator_on(&model);

        let result = animator.play_action(&model, "act", Playback::Once, Region::From(last));

        assert_eq!(result, Ok(()));
        assert!(animator.action().is_some());
    }

    #[test]
    fn a_looping_player_is_never_finished() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");

        for _ in 0..3 {
            player.advance(&model, 4.0);
            assert!(!player.is_finished(&model));
        }

        let mut backwards = ClipPlayer::new(&model, "ramp", Playback::Loop).expect("clip exists");
        backwards.set_speed(-1.0);
        assert_eq!(backwards.time(), 0.0);
        assert!(!backwards.is_finished(&model));
    }

    #[test]
    fn a_once_player_at_speed_zero_and_time_zero_is_not_finished() {
        let model = model_with(vec![ramp()]);
        let mut player = ClipPlayer::new(&model, "ramp", Playback::Once).expect("clip exists");

        player.set_speed(0.0);

        assert_eq!(player.time(), 0.0);
        assert!(!player.is_finished(&model));
    }

    #[test]
    fn ticks_playback_on_a_zero_length_clip_still_finishes_on_the_nth_advance() {
        let model = model_with(vec![clip("still", Vec::new())]);
        let mut player = ClipPlayer::new(&model, "still", ticks(3)).expect("clip exists");

        for _ in 0..2 {
            player.advance(&model, 0.0);
            assert!(!player.is_finished(&model));
        }
        player.advance(&model, 0.0);

        assert!(player.is_finished(&model));
        assert_eq!(player.time(), 0.0);
    }

    #[test]
    fn hold_angle_of_a_half_turn_twist_keeps_its_sign() {
        let positive = hold_angle(Quat::from_xyzw(0.0, 1.0, 0.0, 0.0), Quat::IDENTITY);
        let negative = hold_angle(Quat::from_xyzw(0.0, -1.0, 0.0, 0.0), Quat::IDENTITY);

        assert!(
            (positive - std::f32::consts::PI).abs() <= 1e-6,
            "{positive}"
        );
        assert!(
            (negative + std::f32::consts::PI).abs() <= 1e-6,
            "{negative}"
        );
    }

    #[test]
    fn hold_angle_is_the_same_for_a_quaternion_and_its_negation() {
        let rest = Quat::from_rotation_x(0.4) * Quat::from_rotation_y(0.3);

        for angle in [0.7_f32, -0.7, 2.9, -2.9] {
            let twist = Quat::from_rotation_y(angle);

            let plain = hold_angle(-twist, Quat::IDENTITY);
            let rested = hold_angle(-(twist * rest), rest);

            assert!((plain - angle).abs() <= 1e-5, "{angle}: {plain}");
            assert!((rested - angle).abs() <= 1e-5, "{angle}: {rested}");
        }
    }

    #[test]
    fn hold_angle_of_a_half_turn_about_x_is_zero_and_finite() {
        let angle = hold_angle(Quat::from_rotation_x(std::f32::consts::PI), Quat::IDENTITY);

        assert!(angle.is_finite(), "{angle}");
        assert_eq!(angle, 0.0);
    }

    /// The `(scale, rotation, translation)` average of the only targeted node of `clip`.
    fn mean_of(clip: &Clip) -> (Vec3, Quat, Vec3) {
        let model = model_with(Vec::new());
        clip.mean_locals(model.nodes())
            .into_iter()
            .next()
            .flatten()
            .expect("the clip targets node 0")
    }

    #[test]
    fn channel_average_of_a_ramp_is_the_mean_of_64_samples_over_the_half_open_loop() {
        let averaged = mean_of(&ramp());

        // Samples at 4 * i / 64 for i in 0..64 average to 4 * 31.5 / 64; the loop's end,
        // which is its start again, is not sampled.
        assert_near(averaged.2.x, 1.96875);
        assert_eq!(averaged.2.y, 0.0);
        assert_eq!(averaged.2.z, 0.0);
    }

    #[test]
    fn rotation_average_ignores_quaternion_sign() {
        // Half the samples are one rotation, half another written with the opposite sign;
        // the average is the rotation between them, which only holds when the sign is undone.
        let first = Quat::from_rotation_y(0.6);
        let second = Quat::from_rotation_y(0.8);
        let expected = Quat::from_rotation_y(0.7);
        let signed = clip(
            "flip",
            vec![channel(
                Interpolation::Step,
                Track::Rotation {
                    times: vec![0.0, 0.5, 1.0],
                    values: vec![first, -second, -second],
                },
            )],
        );

        let (_, rotation, _) = mean_of(&signed);

        assert!(
            rotation.abs_diff_eq(expected, 1e-6),
            "{rotation:?} != {expected:?}"
        );
    }

    #[test]
    fn rotation_average_keeps_a_sample_square_to_the_first_unflipped() {
        // A half turn about X is exactly square to the identity (dot 0): it is not negated,
        // so the average is the quarter turn between them, not the negated one.
        let half_turn = Quat::from_xyzw(1.0, 0.0, 0.0, 0.0);
        let square = clip(
            "square",
            vec![channel(
                Interpolation::Step,
                Track::Rotation {
                    times: vec![0.0, 0.5, 1.0],
                    values: vec![Quat::IDENTITY, half_turn, half_turn],
                },
            )],
        );
        let expected = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let flipped = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);

        let (_, rotation, _) = mean_of(&square);

        assert!(!expected.abs_diff_eq(flipped, 0.1), "the two must differ");
        assert!(
            rotation.abs_diff_eq(expected, 1e-6),
            "{rotation:?} != {expected:?}"
        );
    }

    fn held_rotation(q: Quat) -> Clip {
        clip(
            "held",
            vec![channel(
                Interpolation::Step,
                Track::Rotation {
                    times: vec![0.0, 1.0],
                    values: vec![q, q],
                },
            )],
        )
    }

    #[test]
    fn rotation_average_of_all_zero_quaternions_is_the_first_sample_and_finite() {
        let zero = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);

        let (_, rotation, _) = mean_of(&held_rotation(zero));

        assert!(rotation.is_finite(), "{rotation:?}");
        assert_eq!(rotation, zero);
    }

    #[test]
    fn rotation_average_whose_sum_is_exactly_the_threshold_is_normalised() {
        use glam::Vec4;

        let threshold = 1e-6_f32;
        let sum_of = |q: Quat| (0..64).fold(Vec4::ZERO, |sum, _| sum + Vec4::from(q));
        // Find a tiny (z, w) whose 64 sequential f32 additions have a length of exactly the
        // threshold; z nudges the length by single ulps that w alone cannot reach.
        let start = (threshold / 64.0).to_bits();
        let tiny = (start - 64..start + 64)
            .map(f32::from_bits)
            .flat_map(|w| (0..400).map(move |k| Quat::from_xyzw(0.0, 0.0, k as f32 * 1e-12, w)))
            .find(|&q| sum_of(q).length() == threshold)
            .expect("some tiny quaternion sums to a length of exactly the threshold");
        let sum = sum_of(tiny);
        let normalised = Quat::from_xyzw(sum.x, sum.y, sum.z, sum.w) * (1.0 / threshold);

        let (_, rotation, _) = mean_of(&held_rotation(tiny));

        assert!(
            rotation.abs_diff_eq(normalised, 1e-6),
            "{rotation:?} is not the normalised sum {normalised:?}"
        );
        assert!(
            !rotation.abs_diff_eq(tiny, 0.5),
            "{rotation:?} is the first sample"
        );
    }

    #[test]
    fn zero_duration_clip_averages_its_one_value() {
        let rotation = Quat::from_rotation_z(0.3);
        let still = clip(
            "still",
            vec![
                channel(
                    Interpolation::Step,
                    Track::Translation {
                        times: vec![0.0],
                        values: vec![Vec3::new(1.0, 2.0, 3.0)],
                    },
                ),
                channel(
                    Interpolation::Step,
                    Track::Rotation {
                        times: vec![0.0],
                        values: vec![rotation],
                    },
                ),
                channel(
                    Interpolation::Step,
                    Track::Scale {
                        times: vec![0.0],
                        values: vec![Vec3::new(2.0, 3.0, 4.0)],
                    },
                ),
            ],
        );

        let (scale, mean_rotation, translation) = mean_of(&still);

        assert_eq!(still.duration(), 0.0);
        assert_eq!(translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(scale, Vec3::new(2.0, 3.0, 4.0));
        assert!(
            mean_rotation.abs_diff_eq(rotation, 1e-6),
            "{mean_rotation:?} != {rotation:?}"
        );
    }

    /// A channel on node 0 that only fixes the clip's duration at `end`.
    fn lasting_until(end: f32) -> Channel {
        channel(
            Interpolation::Step,
            Track::Scale {
                times: vec![0.0, end],
                values: vec![Vec3::ONE; 2],
            },
        )
    }

    #[test]
    fn channel_average_holds_the_last_value_after_a_track_that_ends_before_the_clip() {
        let ending_early = clip(
            "early",
            vec![
                channel(Interpolation::Linear, track_x(&[0.0, 0.5], &[0.0, 1.0])),
                lasting_until(1.0),
            ],
        );

        let (_, _, translation) = mean_of(&ending_early);

        let expected: f32 = (0..64)
            .map(|i| (i as f32 / 64.0 / 0.5).min(1.0))
            .sum::<f32>()
            / 64.0;
        assert_eq!(ending_early.duration(), 1.0);
        assert!(
            (translation.x - expected).abs() <= 1e-6,
            "{} != {expected}",
            translation.x
        );
    }

    #[test]
    fn channel_average_of_a_step_track_counts_each_held_value_by_its_samples() {
        let stepped = clip(
            "step",
            vec![
                channel(Interpolation::Step, track_x(&[0.0, 0.5], &[0.0, 2.0])),
                lasting_until(1.0),
            ],
        );

        let (_, _, translation) = mean_of(&stepped);

        assert_eq!(translation.x, 1.0);
    }

    #[test]
    fn channel_average_of_a_cubic_spline_rotation_is_a_finite_unit_quaternion() {
        let zero = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);
        let quarter_turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let spline = clip(
            "spline",
            vec![channel(
                Interpolation::CubicSpline,
                Track::Rotation {
                    times: vec![0.0, 1.0],
                    values: vec![zero, Quat::IDENTITY, zero, zero, quarter_turn, zero],
                },
            )],
        );

        let (_, rotation, _) = mean_of(&spline);

        assert!(rotation.is_finite(), "{rotation:?}");
        assert!((rotation.length() - 1.0).abs() <= 1e-6, "{rotation:?}");
    }

    fn bits_of(pose: &super::Pose) -> Vec<[u32; 12]> {
        pose.nodes()
            .iter()
            .map(|m| m.to_cols_array().map(f32::to_bits))
            .collect()
    }

    #[test]
    fn steady_pose_with_a_whole_body_action_is_the_pose_bit_for_bit() {
        let model = model_with(vec![ramp(), moving("act", 9.0)]);
        let mut animator = animator_on(&model);
        animator
            .play_action(&model, "act", Playback::Once, Region::Whole)
            .expect("clip exists");

        for _ in 0..3 {
            animator.advance(&model, 0.25);
            assert_eq!(
                bits_of(&animator.steady_pose(&model)),
                bits_of(&animator.pose(&model))
            );
        }
    }

    #[test]
    fn steady_pose_of_a_looping_zero_duration_clip_is_the_pose_bit_for_bit() {
        let still = clip(
            "still",
            vec![channel(
                Interpolation::Step,
                Track::Translation {
                    times: vec![0.0],
                    values: vec![Vec3::new(0.3, 0.7, -1.1)],
                },
            )],
        );
        let model = model_with(vec![still]);
        let mut animator =
            Animator::new(ClipPlayer::new(&model, "still", Playback::Loop).expect("clip exists"));
        animator.advance(&model, 0.5);

        assert_eq!(
            bits_of(&animator.steady_pose(&model)),
            bits_of(&animator.pose(&model))
        );
    }

    proptest! {
        #[test]
        fn channel_average_of_a_constant_track_is_that_value(
            translation in prop::array::uniform3(-1000_i16..1000),
            scale in prop::array::uniform3(1_i16..1000),
            axis in prop::array::uniform3(-1.0_f32..1.0),
            angle in -3.0_f32..3.0,
            end in 0.1_f32..9.0,
        ) {
            // Sixteenths keep the 64-term sum exact, so the translation must come back exactly.
            let translation = Vec3::from(translation.map(|v| f32::from(v) / 16.0));
            let scale = Vec3::from(scale.map(|v| f32::from(v) / 16.0));
            let rotation =
                Quat::from_axis_angle(Vec3::from(axis).try_normalize().unwrap_or(Vec3::X), angle);
            let held = clip(
                "held",
                vec![
                    channel(
                        Interpolation::Linear,
                        Track::Translation { times: vec![0.0, end], values: vec![translation; 2] },
                    ),
                    channel(
                        Interpolation::Linear,
                        Track::Scale { times: vec![0.0, end], values: vec![scale; 2] },
                    ),
                    channel(
                        Interpolation::Linear,
                        Track::Rotation { times: vec![0.0, end], values: vec![rotation; 2] },
                    ),
                ],
            );

            let (mean_scale, mean_rotation, mean_translation) = mean_of(&held);

            prop_assert_eq!(mean_translation, translation);
            prop_assert_eq!(mean_scale, scale);
            prop_assert!(
                mean_rotation.abs_diff_eq(rotation, 1e-6),
                "{mean_rotation:?} != {rotation:?}"
            );
        }
    }

    proptest! {
        #[test]
        fn hold_angle_is_the_twist_about_y_and_zero_for_a_half_turn_swing(
            twist in -3.0_f32..3.0,
            swing_axis in 0.0_f32..std::f32::consts::TAU,
            swing_angle in -2.5_f32..2.5,
            rest_axis in prop::array::uniform3(-1.0_f32..1.0),
            rest_angle in -3.0_f32..3.0,
        ) {
            let swing = Quat::from_axis_angle(
                Vec3::new(swing_axis.cos(), 0.0, swing_axis.sin()),
                swing_angle,
            );
            let rest = Quat::from_axis_angle(
                Vec3::from(rest_axis).try_normalize().unwrap_or(Vec3::X),
                rest_angle,
            );
            let clip = swing * Quat::from_rotation_y(twist) * rest;

            let angle = hold_angle(clip, rest);

            prop_assert!((angle - twist).abs() <= 1e-5, "{angle} != {twist}");
        }

        #[test]
        fn hold_angle_of_a_half_turn_swing_about_any_horizontal_axis_is_zero_and_finite(
            swing_axis in 0.0_f32..std::f32::consts::TAU,
        ) {
            let axis = Vec3::new(swing_axis.cos(), 0.0, swing_axis.sin());
            let half_turn = Quat::from_axis_angle(axis, std::f32::consts::PI);

            let angle = hold_angle(half_turn, Quat::IDENTITY);

            prop_assert!(angle.is_finite(), "{angle}");
            prop_assert_eq!(angle, 0.0);
        }

        #[test]
        fn ticks_playback_ends_on_the_nth_advance_for_any_n_and_duration(
            n in 1_u32..10_000,
            duration in 0.01_f32..120.0,
        ) {
            let long = clip(
                "long",
                vec![channel(Interpolation::Linear, track_x(&[0.0, duration], &[0.0, 1.0]))],
            );
            let model = model_with(vec![long]);
            let mut player = ClipPlayer::new(&model, "long", ticks(n)).expect("clip exists");

            for _ in 1..n {
                player.advance(&model, 1.0 / 60.0);
                prop_assert!(player.time() < duration, "{} >= {duration}", player.time());
                prop_assert!(!player.is_finished(&model));
            }
            player.advance(&model, 1.0 / 60.0);

            prop_assert_eq!(player.time(), duration);
            prop_assert!(player.is_finished(&model));
        }

        #[test]
        fn linear_translation_stays_between_neighbouring_keys(
            a in -100.0_f32..100.0,
            b in -100.0_f32..100.0,
            start in 0.0_f32..10.0,
            span in 0.5_f32..10.0,
            fraction in 0.0_f32..1.0,
        ) {
            let end = start + span;
            let moving = clip(
                "ramp",
                vec![channel(Interpolation::Linear, track_x(&[start, end], &[a, b]))],
            );
            let model = model_with(vec![moving]);
            let time = start + span * fraction;

            let x = x_after(&model, Playback::Once, time);

            let (low, high) = (a.min(b), a.max(b));
            prop_assert!(x >= low - 1e-3 && x <= high + 1e-3, "{x} outside [{low}, {high}]");
            prop_assert!((x - (a + (b - a) * fraction)).abs() <= 0.05, "{x}");
        }
    }
}
