//! Auto-exposure: metering a luminance histogram and adapting exposure toward a target.

use std::time::Duration;

/// Number of bins in the luminance histogram.
pub(crate) const HISTOGRAM_BINS: usize = 64;
/// `log2` of the luminance the first in-range bin starts at.
pub(crate) const HISTOGRAM_MIN_LOG2: f32 = -10.0;
/// `log2` of the luminance the last bin ends at.
pub(crate) const HISTOGRAM_MAX_LOG2: f32 = 6.0;

/// Longest frame time one observation counts; a hitch must not snap the eye.
pub(crate) const MAX_OBSERVED_DT: Duration = Duration::from_millis(250);

/// The game's bounds and bias on auto-exposure.
///
/// Construct with `..Default::default()`: fields may be added without breaking callers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExposureSettings {
    /// Average scene luminance the adapted exposure aims for.
    pub target: f32,
    /// Lowest exposure multiplier adaptation may reach.
    pub min_exposure: f32,
    /// Highest exposure multiplier adaptation may reach.
    pub max_exposure: f32,
    /// Time to cover 95% of a step in brightness.
    pub adaptation_time: Duration,
}

impl Default for ExposureSettings {
    fn default() -> Self {
        Self {
            target: 0.18,
            min_exposure: 0.125,
            max_exposure: 8.0,
            adaptation_time: Duration::from_secs(1),
        }
    }
}

impl ExposureSettings {
    /// The adaptable range in EV. `max`/`min` rather than `clamp` downstream, so a
    /// game's inverted or non-positive range degrades instead of panicking.
    fn ev_range(&self) -> (f32, f32) {
        (self.min_exposure.log2(), self.max_exposure.log2())
    }

    fn clamp_ev(&self, ev: f32) -> f32 {
        let (low, high) = self.ev_range();
        ev.max(low).min(high)
    }
}

/// Width in `log2` luminance of each in-range bin; bin 0 is the below-range bin.
fn bin_width_log2() -> f32 {
    (HISTOGRAM_MAX_LOG2 - HISTOGRAM_MIN_LOG2) / (HISTOGRAM_BINS - 1) as f32
}

/// `log2` of the luminance at the centre of in-range histogram `bin` (1..64).
pub(crate) fn bin_centre_log2(bin: usize) -> f32 {
    HISTOGRAM_MIN_LOG2 + (bin as f32 - 0.5) * bin_width_log2()
}

/// Mean `log2` luminance of the pixels between the 10th and 90th percentile of
/// `histogram`; `None` when it holds no pixels.
pub(crate) fn meter(histogram: &[u32; HISTOGRAM_BINS]) -> Option<f32> {
    let total: u64 = histogram.iter().map(|&count| u64::from(count)).sum();
    if total == 0 {
        return None;
    }
    let low = total as f64 * 0.1;
    let high = total as f64 * 0.9;
    let mut start = 0.0;
    let mut weighted = 0.0;
    for (bin, &count) in histogram.iter().enumerate() {
        let end = start + f64::from(count);
        let kept = (end.min(high) - start.max(low)).max(0.0);
        weighted += kept * f64::from(bin_centre_log2(bin));
        start = end;
    }
    Some((weighted / (high - low)) as f32)
}

/// Adapted exposure, held as EV (`log2` of the multiplier).
pub(crate) struct AutoExposure {
    settings: ExposureSettings,
    ev: f32,
    /// Whether an observation has been made; the first one snaps to its goal.
    settled: bool,
}

impl AutoExposure {
    pub(crate) fn new(settings: ExposureSettings) -> Self {
        Self {
            settings,
            ev: settings.clamp_ev(0.0),
            settled: false,
        }
    }

    /// Restarts from exposure 1.0 (clamped into the range), so the tone map starts from
    /// the fixed Brightness exposure; the next observation adapts gradually, not snapping.
    pub(crate) fn resume_from_fixed(&mut self) {
        self.ev = self.settings.clamp_ev(0.0);
        self.settled = true;
    }

    /// The current exposure multiplier.
    pub(crate) fn exposure(&self) -> f32 {
        self.ev().exp2()
    }

    /// The current exposure in EV.
    pub(crate) fn ev(&self) -> f32 {
        self.ev
    }

    /// Moves exposure toward the goal for a scene whose metered `log2` luminance is
    /// `metered_log2`, over a frame of `dt`.
    ///
    /// The goal is `log2(target) - metered_log2`, clamped to the range. Each frame covers
    /// `1 - exp(-dt / tau)` of the gap with `tau = adaptation_time / 3`, so 95% of a step
    /// is covered in the adaptation time. The first observation snaps to the goal; `dt` is
    /// capped at [`MAX_OBSERVED_DT`]; a non-finite `metered_log2` or goal is ignored.
    pub(crate) fn observe(&mut self, metered_log2: f32, dt: Duration) {
        let goal = self
            .settings
            .clamp_ev(self.settings.target.log2() - metered_log2);
        if !metered_log2.is_finite() || !goal.is_finite() {
            return;
        }
        if !self.settled {
            self.ev = goal;
            self.settled = true;
            return;
        }
        if dt.is_zero() {
            return;
        }
        let dt = dt.min(MAX_OBSERVED_DT).as_secs_f32();
        let tau = self.settings.adaptation_time.as_secs_f32() / 3.0;
        let share = if tau > 0.0 {
            1.0 - (-dt / tau).exp()
        } else {
            1.0
        };
        self.ev += (goal - self.ev) * share;
    }

    /// Replaces the settings and clamps the current exposure into the new range at once.
    pub(crate) fn set_settings(&mut self, settings: ExposureSettings) {
        self.settings = settings;
        self.ev = settings.clamp_ev(self.ev);
    }
}

/// The exposure the tone-map pass reads: `adapted` biased by Brightness while auto is on
/// (`Some`), the fixed Brightness exposure alone while it is off (`None`).
pub(crate) fn tone_map_exposure(adapted: Option<f32>, brightness: f32) -> f32 {
    let fixed = crate::tone_map::brightness_exposure(brightness);
    match adapted {
        Some(adapted) => adapted * fixed,
        None => fixed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone_map::brightness_exposure;
    use proptest::prelude::*;

    /// Metered `log2` luminance for which `settings` aims at `goal_ev`.
    fn metered_for(settings: &ExposureSettings, goal_ev: f32) -> f32 {
        settings.target.log2() - goal_ev
    }

    /// Settings wide enough that the tests' goals are never clamped.
    fn wide() -> ExposureSettings {
        ExposureSettings {
            min_exposure: 1.0 / 64.0,
            max_exposure: 64.0,
            ..ExposureSettings::default()
        }
    }

    /// An exposure that has settled at `ev`.
    fn settled_at(settings: ExposureSettings, ev: f32) -> AutoExposure {
        let mut auto = AutoExposure::new(settings);
        auto.observe(metered_for(&settings, ev), Duration::from_millis(16));
        auto
    }

    fn histogram(bins: &[(usize, u32)]) -> [u32; HISTOGRAM_BINS] {
        let mut h = [0; HISTOGRAM_BINS];
        for &(bin, count) in bins {
            h[bin] = count;
        }
        h
    }

    #[test]
    fn defaults_match_the_spec() {
        let s = ExposureSettings::default();

        assert_eq!(s.target, 0.18);
        assert_eq!(s.min_exposure, 0.125);
        assert_eq!(s.max_exposure, 8.0);
        assert_eq!(s.adaptation_time, Duration::from_secs(1));
    }

    #[test]
    fn bright_scene_reaches_target_within_adaptation_time() {
        let settings = ExposureSettings::default();
        let mut auto = settled_at(settings, 0.0);
        assert!((auto.exposure() - 1.0).abs() < 1e-5);
        let metered = settings.target.log2() + 2.0;
        let goal = -2.0;
        let frame = Duration::from_millis(16);

        for _ in 0..63 {
            auto.observe(metered, frame);
        }
        let after_one_second = (auto.ev() - goal).abs();
        for _ in 0..63 {
            auto.observe(metered, frame);
        }
        let after_two_seconds = (auto.ev() - goal).abs();

        assert!(
            after_one_second <= 0.05 * 2.0,
            "gap after 1 s: {after_one_second}"
        );
        assert!(
            after_two_seconds <= 0.003 * 2.0,
            "gap after 2 s: {after_two_seconds}"
        );
        assert!(
            (metered + auto.ev() - settings.target.log2()).abs() < 0.01,
            "the exposed average reaches the target"
        );
    }

    #[test]
    fn one_frame_moves_only_its_share_of_the_step() {
        let settings = wide();
        let mut auto = settled_at(settings, 0.0);
        let dt = Duration::from_millis(16);
        let tau = settings.adaptation_time.as_secs_f32() / 3.0;
        let share = 1.0 - (-dt.as_secs_f32() / tau).exp();

        auto.observe(metered_for(&settings, -4.0), dt);

        assert!(
            (auto.ev() - (-4.0 * share)).abs() < 1e-4,
            "ev {}",
            auto.ev()
        );
        assert!(auto.ev().abs() < 2.0, "well under half the 4 EV step");
        assert!(auto.ev() < 0.0, "moves toward the goal");
    }

    proptest! {
        #[test]
        fn adaptation_is_monotonic_and_never_overshoots(
            start in -5.0f32..5.0,
            goal in -5.0f32..5.0,
            dts in proptest::collection::vec(0u64..600, 1..40),
        ) {
            let settings = wide();
            let mut auto = settled_at(settings, start);
            let metered = metered_for(&settings, goal);

            for ms in dts {
                let before = auto.ev();
                auto.observe(metered, Duration::from_millis(ms));
                let after = auto.ev();

                prop_assert!(
                    (after - goal).abs() <= (before - goal).abs() + 1e-4,
                    "moved away: {before} -> {after}, goal {goal}"
                );
                prop_assert!(
                    (before - goal) * (after - goal) >= -1e-4,
                    "overshot: {before} -> {after}, goal {goal}"
                );
            }
        }

        #[test]
        fn adapted_exposure_stays_within_the_game_range(
            min in 0.01f32..4.0,
            span in 0.0f32..16.0,
            target in 0.05f32..0.5,
            adaptation_ms in 100u64..5000,
            steps in proptest::collection::vec(
                (
                    prop_oneof![
                        Just(f32::INFINITY),
                        Just(f32::NEG_INFINITY),
                        Just(f32::NAN),
                        -100.0f32..100.0,
                        proptest::num::f32::ANY,
                    ],
                    0u64..1000,
                ),
                1..10,
            ),
        ) {
            let settings = ExposureSettings {
                target,
                min_exposure: min,
                max_exposure: min + span,
                adaptation_time: Duration::from_millis(adaptation_ms),
            };
            let mut auto = AutoExposure::new(settings);
            let within = |e: f32| e >= settings.min_exposure * 0.9999 && e <= settings.max_exposure * 1.0001;
            prop_assert!(within(auto.exposure()), "initial {}", auto.exposure());

            for (metered, ms) in steps {
                auto.observe(metered, Duration::from_millis(ms));

                prop_assert!(
                    within(auto.exposure()),
                    "{} outside [{}, {}]",
                    auto.exposure(),
                    settings.min_exposure,
                    settings.max_exposure
                );
            }
        }
    }

    #[test]
    fn narrowing_the_range_clamps_at_once() {
        let mut high = settled_at(ExposureSettings::default(), 2.0);
        let mut low = settled_at(ExposureSettings::default(), -1.0);

        high.set_settings(ExposureSettings {
            max_exposure: 2.0,
            ..ExposureSettings::default()
        });
        low.set_settings(ExposureSettings {
            min_exposure: 1.0,
            ..ExposureSettings::default()
        });

        assert!((high.exposure() - 2.0).abs() < 1e-4, "{}", high.exposure());
        assert!((low.exposure() - 1.0).abs() < 1e-4, "{}", low.exposure());
    }

    #[test]
    fn off_gives_the_brightness_exposure_exactly() {
        for brightness in [1.0, 0.75, 0.5, 2.0, 0.1, 7.0, -3.0, f32::NAN, f32::INFINITY] {
            let fixed = tone_map_exposure(None, brightness);

            assert_eq!(
                fixed.to_bits(),
                brightness_exposure(brightness).to_bits(),
                "brightness {brightness}"
            );
        }
    }

    #[test]
    fn brightness_biases_the_adapted_value() {
        assert_eq!(tone_map_exposure(Some(4.0), 1.5), 6.0);
        assert_eq!(tone_map_exposure(Some(0.25), 0.5), 0.125);
        assert_eq!(
            tone_map_exposure(Some(8.0), 2.0),
            16.0,
            "brightness is not clamped by the game's range"
        );
        assert_eq!(tone_map_exposure(Some(2.0), f32::NAN), 2.0);
    }

    #[test]
    fn meter_trims_the_brightest_and_darkest_tenth() {
        let centre = bin_centre_log2(32);
        let with_sky = histogram(&[(32, 950), (63, 50)]);
        let with_black = histogram(&[(0, 50), (32, 950)]);
        let with_both = histogram(&[(0, 50), (32, 900), (63, 50)]);
        let boundary = histogram(&[(20, 100), (30, 800), (40, 100)]);

        for h in [with_sky, with_black, with_both] {
            let metered = meter(&h).expect("pixels present");

            assert!((metered - centre).abs() < 1e-4, "{metered} vs {centre}");
        }
        let metered = meter(&boundary).expect("pixels present");
        assert!((metered - bin_centre_log2(30)).abs() < 1e-4, "{metered}");
    }

    #[test]
    fn meter_of_an_empty_histogram_is_none() {
        assert_eq!(meter(&[0; HISTOGRAM_BINS]), None);
    }

    #[test]
    fn bin_centres_cover_the_log_range() {
        let width = (HISTOGRAM_MAX_LOG2 - HISTOGRAM_MIN_LOG2) / (HISTOGRAM_BINS as f32 - 1.0);

        assert!((bin_centre_log2(1) - (HISTOGRAM_MIN_LOG2 + width / 2.0)).abs() < 1e-5);
        assert!(
            (bin_centre_log2(HISTOGRAM_BINS - 1) - (HISTOGRAM_MAX_LOG2 - width / 2.0)).abs() < 1e-5
        );
        for bin in 1..HISTOGRAM_BINS - 1 {
            let step = bin_centre_log2(bin + 1) - bin_centre_log2(bin);
            assert!((step - width).abs() < 1e-4, "bin {bin} step {step}");
        }
    }

    #[test]
    fn first_observation_snaps() {
        let settings = ExposureSettings::default();
        let mut auto = AutoExposure::new(settings);

        auto.observe(metered_for(&settings, 1.5), Duration::from_millis(16));
        assert!((auto.ev() - 1.5).abs() < 1e-5, "snapped to {}", auto.ev());
        auto.observe(metered_for(&settings, -1.5), Duration::from_millis(16));

        assert!(
            auto.ev() > 1.0,
            "the second observation adapts, got {}",
            auto.ev()
        );
    }

    #[test]
    fn long_frame_is_clamped_to_250_ms() {
        let settings = wide();
        let mut hitch = settled_at(settings, 0.0);
        let mut capped = settled_at(settings, 0.0);
        let metered = metered_for(&settings, -4.0);

        hitch.observe(metered, Duration::from_secs(10));
        capped.observe(metered, Duration::from_millis(250));

        assert!((hitch.ev() - capped.ev()).abs() < 1e-5);
        assert!(
            hitch.ev() > -4.0 + 0.1,
            "a hitch does not snap: {}",
            hitch.ev()
        );
    }

    #[test]
    fn zero_dt_changes_nothing() {
        let settings = wide();
        let mut auto = settled_at(settings, 1.0);
        let before = auto.ev();

        auto.observe(metered_for(&settings, -3.0), Duration::ZERO);

        assert_eq!(auto.ev().to_bits(), before.to_bits());
    }

    #[test]
    fn meter_of_one_in_range_bin_is_that_bins_centre() {
        let h = histogram(&[(32, 1000)]);

        let metered = meter(&h).expect("pixels present");

        assert!((metered - bin_centre_log2(32)).abs() < 1e-4, "{metered}");
    }

    #[test]
    fn meter_of_only_the_below_range_bin_is_below_the_range() {
        let h = histogram(&[(0, 1000)]);

        let metered = meter(&h).expect("pixels present");

        assert!(metered < HISTOGRAM_MIN_LOG2, "{metered}");
    }

    #[test]
    fn meter_with_counts_near_u32_max_does_not_overflow() {
        let h = histogram(&[(20, u32::MAX - 1), (40, u32::MAX - 2)]);

        let metered = meter(&h).expect("pixels present");

        assert!(
            metered.is_finite() && metered >= bin_centre_log2(20) && metered <= bin_centre_log2(40),
            "{metered}"
        );
    }

    #[test]
    fn non_finite_observation_does_not_consume_the_first_snap() {
        let settings = ExposureSettings::default();
        let mut auto = AutoExposure::new(settings);

        auto.observe(f32::INFINITY, Duration::from_millis(16));
        auto.observe(metered_for(&settings, 1.5), Duration::from_millis(16));

        assert!((auto.ev() - 1.5).abs() < 1e-5, "{}", auto.ev());
    }

    #[test]
    fn settings_change_before_any_observation_snaps_to_the_new_target() {
        let mut auto = AutoExposure::new(ExposureSettings::default());
        let new = ExposureSettings {
            target: 0.36,
            ..ExposureSettings::default()
        };
        let metered = 0.36f32.log2() - 1.0;

        auto.set_settings(new);
        auto.observe(metered, Duration::from_millis(16));

        assert!((auto.ev() - 1.0).abs() < 1e-5, "{}", auto.ev());
    }

    #[test]
    fn zero_adaptation_time_reaches_the_goal_in_one_frame() {
        let settings = ExposureSettings {
            adaptation_time: Duration::ZERO,
            ..wide()
        };
        let mut auto = settled_at(settings, 1.0);

        auto.observe(metered_for(&settings, -3.0), Duration::from_millis(16));

        assert!(auto.ev().is_finite());
        assert!((auto.ev() - -3.0).abs() < 1e-5, "{}", auto.ev());
    }
}
