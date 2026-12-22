//! Held body rules: which clip the body the player sees plays, how far the rifle pitches with the
//! view, and where the body stands so its head sits just behind the eye.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::posture::Stance;

/// The clip the player's body plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldClip {
    Idle,
    Walk,
    JogSlow,
    Jog,
    Run,
}

/// When the held body walks and how far it pitches with the view.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldBodyTuning {
    /// Horizontal speed, in metres per second, at and above which the body walks.
    pub walk_from: f32,
    /// How far past a gait band's edge, in metres per second, the speed must go before the clip
    /// changes, so a speed wavering on an edge keeps one clip.
    pub band_margin: f32,
    /// How far a gait clip's rate may stray from 1, as a factor: rates stay within
    /// `[1 / stretch, stretch]`.
    pub stretch: f32,
    /// The most the body pitches up with the view, in radians.
    pub up_limit: f32,
    /// The most the body pitches down with the view, in radians.
    pub down_limit: f32,
    /// How far the eye sits ahead of the head bone, in metres, along the level forward: the head
    /// bone is the skull's centre, and the eyes are in front of it.
    pub eye_ahead: f32,
    /// How far above its standing place under the eye the hold sits when crouched, in metres.
    pub crouch_lift: f32,
    /// How far above its standing place under the eye the hold sits when prone, in metres.
    pub prone_lift: f32,
}

/// What the held body's height is measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VerticalHold {
    /// The settled standing body: its feet are the height reference.
    Floor,
    /// The posed head is pinned to the eye, `lift` metres higher.
    Eye { lift: f32 },
}

/// The vertical hold of a body `fraction` of the way through a leg from `from` to `to`: `Floor`
/// only when both are [`Stance::Standing`], otherwise `Eye` with the stances' lifts blended by
/// `fraction`, clamped to `[0, 1]`.
#[must_use]
pub fn vertical_hold(
    from: Stance,
    to: Stance,
    fraction: f32,
    tuning: &HeldBodyTuning,
) -> VerticalHold {
    if from == Stance::Standing && to == Stance::Standing {
        return VerticalHold::Floor;
    }
    let lift = |stance| match stance {
        Stance::Standing => 0.0,
        Stance::Crouched => tuning.crouch_lift,
        Stance::Prone => tuning.prone_lift,
    };
    let (start, end) = (lift(from), lift(to));
    VerticalHold::Eye {
        lift: start + (end - start) * fraction.clamp(0.0, 1.0),
    }
}

/// The ground speed, in metres per second, each forward gait clip's stride covers, measured from
/// the clip when the body loads. A gait clip the body lacks, or whose stride can't be measured, is
/// `None` and its band is left out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaits {
    walk: f32,
    jog_slow: Option<f32>,
    jog: Option<f32>,
    run: Option<f32>,
}

/// Why a [`Gaits`] table was refused.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum GaitsError {
    /// A stride speed that is not a finite, positive number.
    #[error("gait stride {stride} is not a finite, positive speed")]
    InvalidStride {
        /// The refused stride speed.
        stride: f32,
    },
}

fn valid_stride(stride: f32) -> Result<f32, GaitsError> {
    if stride.is_finite() && stride > 0.0 {
        Ok(stride)
    } else {
        Err(GaitsError::InvalidStride { stride })
    }
}

impl Gaits {
    /// The stride speeds of the walk, which every body has, and of the optional slower jog, jog
    /// and run.
    ///
    /// # Errors
    ///
    /// [`GaitsError::InvalidStride`] for the first stride that is not finite and positive.
    pub fn new(
        walk: f32,
        jog_slow: Option<f32>,
        jog: Option<f32>,
        run: Option<f32>,
    ) -> Result<Self, GaitsError> {
        Ok(Self {
            walk: valid_stride(walk)?,
            jog_slow: jog_slow.map(valid_stride).transpose()?,
            jog: jog.map(valid_stride).transpose()?,
            run: run.map(valid_stride).transpose()?,
        })
    }

    /// The stride speed of `clip`; `None` for idle and for a gait the body has no band for.
    #[must_use]
    pub fn stride(&self, clip: HeldClip) -> Option<f32> {
        match clip {
            HeldClip::Idle => None,
            HeldClip::Walk => Some(self.walk),
            HeldClip::JogSlow => self.jog_slow,
            HeldClip::Jog => self.jog,
            HeldClip::Run => self.run,
        }
    }
}

/// What the held body plays: the clip and the rate it plays at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaitPlay {
    /// The clip.
    pub clip: HeldClip,
    /// The playback rate, 1 for idle; a gait's is the speed over the clip's stride speed, within
    /// `[1 / stretch, stretch]`.
    pub rate: f32,
}

/// The clip and rate for a body moving `horizontal_speed` m/s along the ground that played
/// `previous` last tick.
///
/// Below `tuning.walk_from` (and for a NaN speed) the body idles at rate 1. Above it the bands are
/// the walk and each gait clip `gaits` has, slowest first. A band ends at the geometric mean of
/// its stride speed and the next band's, so for strides in order and no more than stretch² apart
/// a speed in a band plays its clip within the stretch (else the rate is clamped and the feet
/// slide).
/// The body keeps `previous` until the speed is `tuning.band_margin` past the edge it would leave
/// by, so a speed wavering on an edge keeps one clip. A gait clip plays at the speed over its
/// stride speed, within `[1 / stretch, stretch]`.
#[must_use]
pub fn held_clip(
    horizontal_speed: f32,
    previous: HeldClip,
    gaits: &Gaits,
    tuning: &HeldBodyTuning,
) -> GaitPlay {
    if horizontal_speed.is_nan() || horizontal_speed < tuning.walk_from {
        return GaitPlay {
            clip: HeldClip::Idle,
            rate: 1.0,
        };
    }
    let mut bands = [(HeldClip::Walk, 0.0_f32); 4];
    let mut count = 0;
    for clip in [
        HeldClip::Walk,
        HeldClip::JogSlow,
        HeldClip::Jog,
        HeldClip::Run,
    ] {
        if let Some(stride) = gaits.stride(clip) {
            bands[count] = (clip, stride);
            count += 1;
        }
    }
    let bands = &bands[..count];
    let edge_after = |band: usize| (bands[band].1 * bands[band + 1].1).sqrt();
    let chosen = bands
        .iter()
        .position(|&(clip, _)| clip == previous)
        .filter(|&held| {
            let from = if held == 0 {
                f32::NEG_INFINITY
            } else {
                edge_after(held - 1) - tuning.band_margin
            };
            let to = if held + 1 == bands.len() {
                f32::INFINITY
            } else {
                edge_after(held) + tuning.band_margin
            };
            (from..to).contains(&horizontal_speed)
        })
        .unwrap_or_else(|| {
            (0..bands.len() - 1)
                .take_while(|&band| horizontal_speed >= edge_after(band))
                .count()
        });
    let (clip, stride) = bands[chosen];
    GaitPlay {
        clip,
        rate: (horizontal_speed / stride).clamp(1.0 / tuning.stretch, tuning.stretch),
    }
}

/// The pitch, in radians (positive up), the body takes for a view pitched `view_pitch`: the view
/// clamped to `[-down_limit, up_limit]`. Beyond the limit only the camera moves.
#[must_use]
pub fn body_pitch(view_pitch: f32, tuning: &HeldBodyTuning) -> f32 {
    view_pitch.clamp(-tuning.down_limit, tuning.up_limit)
}

/// Where the head bone sits, horizontally, for an eye at `eye` looking along the unit `forward`:
/// the eye sits `tuning.eye_ahead` ahead of the skull's centre along the view, so the spot is that
/// far back along the view's level part. Looking level it is the whole distance; looking straight
/// up or down the eye is over the head bone. The spot is at the eye's height.
#[must_use]
pub fn head_spot(eye: Vec3, forward: Vec3, tuning: &HeldBodyTuning) -> Vec3 {
    eye - Vec3::new(forward.x, 0.0, forward.z) * tuning.eye_ahead
}

/// The vector that moves a body whose posed head bone is at `head` so the bone sits under `spot`.
/// Its Y is 0 for [`VerticalHold::Floor`], so the feet stay on the floor, and
/// `spot.y + lift - head.y` for [`VerticalHold::Eye`]: the body moves to the eye, not the floor.
#[must_use]
pub fn pin_offset(head: Vec3, spot: Vec3, hold: VerticalHold) -> Vec3 {
    let y = match hold {
        VerticalHold::Floor => 0.0,
        VerticalHold::Eye { lift } => spot.y + lift - head.y,
    };
    Vec3::new(spot.x - head.x, y, spot.z - head.z)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// The starting values: walk from 0.3 m/s, pitch 45 degrees either way.
    fn starting() -> HeldBodyTuning {
        HeldBodyTuning {
            walk_from: 0.3,
            band_margin: 0.15,
            stretch: 1.6,
            up_limit: 45.0_f32.to_radians(),
            down_limit: 45.0_f32.to_radians(),
            eye_ahead: 0.10,
            crouch_lift: 0.0,
            prone_lift: 0.02,
        }
    }

    const STANCES: [Stance; 3] = [Stance::Standing, Stance::Crouched, Stance::Prone];

    fn lift_of(hold: VerticalHold) -> f32 {
        match hold {
            VerticalHold::Eye { lift } => lift,
            VerticalHold::Floor => panic!("expected Eye, got Floor"),
        }
    }

    #[test]
    fn floor_only_when_settled_standing() {
        let tuning = starting();

        for from in STANCES {
            for to in STANCES {
                let hold = vertical_hold(from, to, 0.5, &tuning);

                if from == Stance::Standing && to == Stance::Standing {
                    assert_eq!(hold, VerticalHold::Floor, "{from:?} to {to:?}");
                } else {
                    assert!(
                        matches!(hold, VerticalHold::Eye { .. }),
                        "{from:?} to {to:?} gave {hold:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_lift_blends_over_the_leg() {
        let tuning = HeldBodyTuning {
            crouch_lift: 0.1,
            prone_lift: 0.5,
            ..starting()
        };
        let rows = [
            (Stance::Crouched, Stance::Prone, 0.0, 0.1),
            (Stance::Crouched, Stance::Prone, 0.5, 0.3),
            (Stance::Crouched, Stance::Prone, 1.0, 0.5),
            (Stance::Crouched, Stance::Prone, -1.0, 0.1),
            (Stance::Crouched, Stance::Prone, 7.0, 0.5),
            (Stance::Prone, Stance::Standing, 0.5, 0.25),
            (Stance::Crouched, Stance::Crouched, 1.0, 0.1),
            (Stance::Prone, Stance::Prone, 0.0, 0.5),
        ];

        for (from, to, fraction, expected) in rows {
            let lift = lift_of(vertical_hold(from, to, fraction, &tuning));

            assert!(
                (lift - expected).abs() < 1e-6,
                "{from:?} to {to:?} at {fraction}: {lift}"
            );
        }
    }

    /// A body with only the required walk, strided at 1.9 m/s.
    fn walk_only() -> Gaits {
        Gaits::new(1.9, None, None, None).unwrap()
    }

    /// A body with all four gait clips, strided at the speeds the game uses.
    fn all_four() -> Gaits {
        Gaits::new(1.9, Some(3.75), Some(6.0), Some(8.0)).unwrap()
    }

    /// Where the speed leaves each band for the next with all four clips: the geometric mean of
    /// the two clips' stride speeds.
    fn edges() -> [(HeldClip, HeldClip, f32); 3] {
        [
            (HeldClip::Walk, HeldClip::JogSlow, (1.9_f32 * 3.75).sqrt()),
            (HeldClip::JogSlow, HeldClip::Jog, (3.75_f32 * 6.0).sqrt()),
            (HeldClip::Jog, HeldClip::Run, (6.0_f32 * 8.0).sqrt()),
        ]
    }

    fn any_clip() -> impl Strategy<Value = HeldClip> {
        prop_oneof![
            Just(HeldClip::Idle),
            Just(HeldClip::Walk),
            Just(HeldClip::JogSlow),
            Just(HeldClip::Jog),
            Just(HeldClip::Run),
        ]
    }

    fn assert_rate(play: GaitPlay, expected: f32, context: &str) {
        assert!(
            (play.rate - expected).abs() < 1e-4,
            "{context}: rate {} for {expected}",
            play.rate
        );
    }

    #[test]
    fn speed_at_threshold_walks_and_below_idles() {
        let rows = [
            (0.3, 0.3, HeldClip::Walk),
            (0.3, 0.3 - 1e-4, HeldClip::Idle),
            (0.3, 5.9, HeldClip::Walk),
            (0.3, 0.0, HeldClip::Idle),
            (2.5, 2.5, HeldClip::Walk),
            (2.5, 2.4, HeldClip::Idle),
            (2.5, 0.3, HeldClip::Idle),
        ];

        for (walk_from, speed, expected) in rows {
            let tuning = HeldBodyTuning {
                walk_from,
                ..starting()
            };

            assert_eq!(
                held_clip(speed, HeldClip::Idle, &walk_only(), &tuning).clip,
                expected,
                "walk_from {walk_from}, speed {speed}"
            );
        }
    }

    #[test]
    fn a_nan_or_negative_speed_holds_idle() {
        let tuning = starting();

        for previous in [HeldClip::Idle, HeldClip::Walk, HeldClip::Run] {
            let nan = held_clip(f32::NAN, previous, &all_four(), &tuning);
            let backwards = held_clip(-1.0, previous, &all_four(), &tuning);

            assert_eq!(nan.clip, HeldClip::Idle, "after {previous:?}");
            assert_eq!(backwards.clip, HeldClip::Idle, "after {previous:?}");
        }
    }

    #[test]
    fn speed_picks_its_band_and_a_stride_matched_rate() {
        let rows = [
            (0.0, HeldClip::Idle, 1.0),
            (1.9, HeldClip::Walk, 1.0),
            (2.64, HeldClip::Walk, 2.64 / 1.9),
            (2.70, HeldClip::JogSlow, 2.70 / 3.75),
            (3.0, HeldClip::JogSlow, 0.8),
            (4.72, HeldClip::JogSlow, 4.72 / 3.75),
            (4.77, HeldClip::Jog, 4.77 / 6.0),
            (6.0, HeldClip::Jog, 1.0),
            (6.90, HeldClip::Jog, 6.90 / 6.0),
            (6.96, HeldClip::Run, 6.96 / 8.0),
            (8.0, HeldClip::Run, 1.0),
        ];

        for (speed, clip, rate) in rows {
            let play = held_clip(speed, HeldClip::Idle, &all_four(), &starting());

            assert_eq!(play.clip, clip, "speed {speed}");
            assert_rate(play, rate, &format!("speed {speed}"));
        }
    }

    #[test]
    fn a_band_is_picked_from_the_stride_speeds_of_the_clips_the_body_has() {
        let no_slow_jog = Gaits::new(1.9, None, Some(6.0), Some(8.0)).unwrap();
        let no_run = Gaits::new(1.9, Some(3.75), Some(6.0), None).unwrap();
        let rows = [
            (no_slow_jog, HeldClip::Idle, 3.0, HeldClip::Walk, 3.0 / 1.9),
            (no_slow_jog, HeldClip::Idle, 3.3, HeldClip::Walk, 1.6),
            (no_slow_jog, HeldClip::Idle, 3.4, HeldClip::Jog, 0.625),
            (no_slow_jog, HeldClip::Idle, 6.0, HeldClip::Jog, 1.0),
            (no_slow_jog, HeldClip::Idle, 8.0, HeldClip::Run, 1.0),
            (no_run, HeldClip::Jog, 8.0, HeldClip::Jog, 8.0 / 6.0),
            (no_run, HeldClip::Jog, 12.0, HeldClip::Jog, 1.6),
        ];

        for (gaits, previous, speed, clip, rate) in rows {
            let play = held_clip(speed, previous, &gaits, &starting());

            assert_eq!(play.clip, clip, "speed {speed}");
            assert_rate(play, rate, &format!("speed {speed}"));
        }
    }

    #[test]
    fn a_body_without_gait_clips_plays_the_walk_at_the_stretch_limit() {
        let rows = [
            (1.0, HeldClip::Walk, 1.0 / 1.6),
            (1.9, HeldClip::Walk, 1.0),
            (3.0, HeldClip::Walk, 3.0 / 1.9),
            (6.0, HeldClip::Walk, 1.6),
            (8.0, HeldClip::Walk, 1.6),
        ];

        for (speed, clip, rate) in rows {
            let play = held_clip(speed, HeldClip::Walk, &walk_only(), &starting());

            assert_eq!(play.clip, clip, "speed {speed}");
            assert_rate(play, rate, &format!("speed {speed}"));
        }
    }

    #[test]
    fn a_speed_past_the_margin_leaves_the_clip_and_inside_it_keeps_it() {
        let margin = starting().band_margin;
        let [walk_edge, jog_edge, run_edge] = edges().map(|(_, _, at)| at);
        let rows = [
            (HeldClip::Jog, jog_edge, -0.05, HeldClip::Jog),
            (HeldClip::Jog, jog_edge, -margin - 0.02, HeldClip::JogSlow),
            (HeldClip::JogSlow, jog_edge, 0.05, HeldClip::JogSlow),
            (HeldClip::JogSlow, jog_edge, margin + 0.02, HeldClip::Jog),
            (HeldClip::Walk, walk_edge, margin - 0.02, HeldClip::Walk),
            (HeldClip::Walk, walk_edge, margin + 0.02, HeldClip::JogSlow),
            (HeldClip::Run, run_edge, -margin + 0.02, HeldClip::Run),
            (HeldClip::Run, run_edge, -margin - 0.02, HeldClip::Jog),
        ];

        for (previous, edge, offset, expected) in rows {
            let speed = edge + offset;

            let play = held_clip(speed, previous, &all_four(), &starting());

            assert_eq!(
                play.clip, expected,
                "after {previous:?}, speed {speed} ({offset:+} from the edge)"
            );
            assert_rate(
                play,
                speed / all_four().stride(expected).expect("a gait clip"),
                &format!("speed {speed}"),
            );
        }
    }

    #[test]
    fn a_jump_over_several_bands_takes_the_band_of_the_speed() {
        let sprint = held_clip(8.0, HeldClip::Walk, &all_four(), &starting());
        let stop_to_walk = held_clip(1.9, HeldClip::Run, &all_four(), &starting());

        assert_eq!(sprint.clip, HeldClip::Run);
        assert_eq!(stop_to_walk.clip, HeldClip::Walk);
    }

    #[test]
    fn a_wider_margin_holds_the_clip_further_past_the_edge() {
        let wide = HeldBodyTuning {
            band_margin: 0.5,
            ..starting()
        };
        let speed = edges()[1].2 + 0.3;

        let held = held_clip(speed, HeldClip::JogSlow, &all_four(), &wide);
        let switched = held_clip(speed, HeldClip::JogSlow, &all_four(), &starting());

        assert_eq!(held.clip, HeldClip::JogSlow);
        assert_eq!(switched.clip, HeldClip::Jog);
    }

    #[test]
    fn a_wider_stretch_lets_the_rate_go_further() {
        let wide = HeldBodyTuning {
            stretch: 2.0,
            ..starting()
        };

        let play = held_clip(6.0, HeldClip::Walk, &walk_only(), &wide);

        assert_eq!(play.clip, HeldClip::Walk);
        assert_rate(play, 2.0, "a 2x stretch");
    }

    proptest! {
        #[test]
        fn a_speed_wavering_inside_the_margin_keeps_its_clip(
            edge in 0usize..3,
            start_upper in any::<bool>(),
            offsets in proptest::collection::vec(-0.9f32..0.9, 1..40),
        ) {
            let tuning = starting();
            let (lower, upper, at) = edges()[edge];
            let start = if start_upper { upper } else { lower };
            let mut previous = start;

            for offset in offsets {
                let speed = at + offset * tuning.band_margin;

                let play = held_clip(speed, previous, &all_four(), &tuning);

                prop_assert_eq!(play.clip, start, "speed {} after {:?}", speed, previous);
                previous = play.clip;
            }
        }

        #[test]
        fn odd_measured_strides_never_panic_or_play_a_clip_without_one(
            walk in 0.05f32..15.0,
            jog_slow in proptest::option::of(0.05f32..15.0),
            jog in proptest::option::of(0.05f32..15.0),
            run in proptest::option::of(0.05f32..15.0),
            speed in 0.0f32..20.0,
            previous in any_clip(),
        ) {
            let tuning = starting();
            let gaits = Gaits::new(walk, jog_slow, jog, run).unwrap();

            let play = held_clip(speed, previous, &gaits, &tuning);

            if play.clip != HeldClip::Idle {
                prop_assert!(gaits.stride(play.clip).is_some(), "{:?} has no stride", play.clip);
            }
            prop_assert!(play.rate.is_finite(), "{}", play.rate);
            prop_assert!(play.rate >= 1.0 / tuning.stretch - 1e-4, "{}", play.rate);
            prop_assert!(play.rate <= tuning.stretch + 1e-4, "{}", play.rate);
        }

        #[test]
        fn rate_never_exceeds_the_stretch_limit(
            speed in 0.0f32..8.0,
            previous in any_clip(),
            has_slow in any::<bool>(),
            has_jog in any::<bool>(),
            has_run in any::<bool>(),
        ) {
            let tuning = starting();
            let gaits = Gaits::new(
                1.9,
                has_slow.then_some(3.75),
                has_jog.then_some(6.0),
                has_run.then_some(8.0),
            )
            .unwrap();

            let play = held_clip(speed, previous, &gaits, &tuning);

            if play.clip == HeldClip::Idle {
                prop_assert_eq!(play.rate, 1.0);
            } else {
                let stride = gaits.stride(play.clip);
                prop_assert!(stride.is_some(), "{:?} played without a stride", play.clip);
                prop_assert!(play.rate >= 1.0 / tuning.stretch - 1e-4, "{}", play.rate);
                prop_assert!(play.rate <= tuning.stretch + 1e-4, "{}", play.rate);
                let wanted = (speed / stride.unwrap_or(1.0)).clamp(1.0 / tuning.stretch, tuning.stretch);
                prop_assert!(
                    (play.rate - wanted).abs() < 1e-3,
                    "{:?} at {} plays at {}, not {}", play.clip, speed, play.rate, wanted
                );
            }
        }

        #[test]
        fn from_one_point_two_up_every_speed_is_stride_matched_with_all_four_clips(
            speed in 1.2f32..12.0,
            previous in any_clip(),
        ) {
            let gaits = all_four();

            let play = held_clip(speed, previous, &gaits, &starting());

            let stride = gaits.stride(play.clip);
            prop_assert!(stride.is_some(), "{:?} has no stride", play.clip);
            let matched = speed / stride.unwrap_or(1.0);
            prop_assert!(
                (play.rate - matched).abs() < 1e-3,
                "{:?} at {} plays at {}, not {}", play.clip, speed, play.rate, matched
            );
        }

        #[test]
        fn body_pitch_clamps_to_limits_and_passes_inside(
            up in 0.1f32..1.5,
            down in 0.1f32..1.5,
            view in -1.54f32..1.54,
        ) {
            let tuning = HeldBodyTuning { up_limit: up, down_limit: down, ..starting() };

            let pitch = body_pitch(view, &tuning);

            if view > up {
                prop_assert_eq!(pitch, up);
            } else if view < -down {
                prop_assert_eq!(pitch, -down);
            } else {
                prop_assert_eq!(pitch, view);
            }
        }

        #[test]
        fn pin_offset_has_no_vertical_and_closes_horizontal_gap(
            head in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
            eye in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
        ) {
            let head = Vec3::new(head.0, head.1, head.2);
            let eye = Vec3::new(eye.0, eye.1, eye.2);

            let offset = pin_offset(head, eye, VerticalHold::Floor);

            prop_assert_eq!(offset.y, 0.0);
            prop_assert!(((head + offset).x - eye.x).abs() < 1e-4, "{head:?} + {offset:?} vs {eye:?}");
            prop_assert!(((head + offset).z - eye.z).abs() < 1e-4, "{head:?} + {offset:?} vs {eye:?}");
        }

        #[test]
        fn eye_pin_puts_the_head_at_the_eye_plus_lift(
            head in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
            spot in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
            lift in -0.5f32..0.5,
        ) {
            let head = Vec3::new(head.0, head.1, head.2);
            let spot = Vec3::new(spot.0, spot.1, spot.2);

            let offset = pin_offset(head, spot, VerticalHold::Eye { lift });

            let pinned = head + offset;
            prop_assert!((pinned.x - spot.x).abs() < 1e-4, "{pinned:?} vs {spot:?}");
            prop_assert!((pinned.y - (spot.y + lift)).abs() < 1e-4, "{pinned:?} vs {spot:?} + {lift}");
            prop_assert!((pinned.z - spot.z).abs() < 1e-4, "{pinned:?} vs {spot:?}");
        }

        #[test]
        fn head_spot_is_eye_ahead_back_along_the_view_level_part(
            eye in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
            yaw in -3.1f32..3.1,
            pitch in -1.5f32..1.5,
            ahead in 0.0f32..0.3,
        ) {
            let eye = Vec3::new(eye.0, eye.1, eye.2);
            let level = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let forward = level * pitch.cos() + Vec3::Y * pitch.sin();
            let tuning = HeldBodyTuning { eye_ahead: ahead, ..starting() };

            let spot = head_spot(eye, forward, &tuning);

            prop_assert!((spot.y - eye.y).abs() < 1e-5, "{spot:?} vs {eye:?}");
            let back = eye - spot;
            let expected = level * pitch.cos() * ahead;
            prop_assert!((back - expected).length() < 1e-4, "{back:?} vs {expected:?}");
        }
    }

    /// Every stride a gait can't have: not a number, zero, negative, infinite either way.
    const BAD_STRIDES: [f32; 5] = [f32::NAN, 0.0, -1.9, f32::INFINITY, f32::NEG_INFINITY];

    #[test]
    fn gaits_new_bad_walk_stride_is_refused() {
        for bad in BAD_STRIDES {
            let result: Result<Gaits, GaitsError> =
                Gaits::new(bad, Some(3.75), Some(6.0), Some(8.0));

            assert!(result.is_err(), "walk {bad} was accepted");
        }
    }

    #[test]
    fn gaits_new_bad_jog_slow_stride_is_refused() {
        for bad in BAD_STRIDES {
            let result: Result<Gaits, GaitsError> =
                Gaits::new(1.9, Some(bad), Some(6.0), Some(8.0));

            assert!(result.is_err(), "jog_slow {bad} was accepted");
        }
    }

    #[test]
    fn gaits_new_bad_jog_stride_is_refused() {
        for bad in BAD_STRIDES {
            let result: Result<Gaits, GaitsError> =
                Gaits::new(1.9, Some(3.75), Some(bad), Some(8.0));

            assert!(result.is_err(), "jog {bad} was accepted");
        }
    }

    #[test]
    fn gaits_new_bad_run_stride_is_refused() {
        for bad in BAD_STRIDES {
            let result: Result<Gaits, GaitsError> =
                Gaits::new(1.9, Some(3.75), Some(6.0), Some(bad));

            assert!(result.is_err(), "run {bad} was accepted");
        }
    }

    #[test]
    fn gaits_new_bad_stride_on_walk_only_body_is_refused() {
        for bad in BAD_STRIDES {
            let result: Result<Gaits, GaitsError> = Gaits::new(bad, None, None, None);

            assert!(result.is_err(), "walk {bad} was accepted");
        }
    }

    #[test]
    fn gaits_new_valid_strides_are_kept() {
        let gaits = Gaits::new(1.9, Some(3.75), Some(6.0), Some(8.0)).unwrap();

        assert_eq!(gaits.stride(HeldClip::Idle), None);
        assert_eq!(gaits.stride(HeldClip::Walk), Some(1.9));
        assert_eq!(gaits.stride(HeldClip::JogSlow), Some(3.75));
        assert_eq!(gaits.stride(HeldClip::Jog), Some(6.0));
        assert_eq!(gaits.stride(HeldClip::Run), Some(8.0));
    }

    #[test]
    fn gaits_new_absent_optional_strides_are_accepted_as_none() {
        let gaits = Gaits::new(1.9, None, None, None).unwrap();

        assert_eq!(gaits.stride(HeldClip::Walk), Some(1.9));
        assert_eq!(gaits.stride(HeldClip::JogSlow), None);
        assert_eq!(gaits.stride(HeldClip::Jog), None);
        assert_eq!(gaits.stride(HeldClip::Run), None);
    }

    #[test]
    fn gaits_new_tiny_positive_stride_is_accepted() {
        let gaits = Gaits::new(f32::MIN_POSITIVE, None, None, None).unwrap();

        assert_eq!(gaits.stride(HeldClip::Walk), Some(f32::MIN_POSITIVE));
    }
}
