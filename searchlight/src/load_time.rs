//! The load-time setting: how long loading one round into a magazine takes, in whole
//! milliseconds.

/// The load time per round, 250 to 2000 ms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadTime(i32);

impl LoadTime {
    /// The load time a fresh install starts at.
    pub const DEFAULT: Self = Self(750);
    /// The name of the saved entry and of the Settings slider.
    pub const KEY: &'static str = "load_time";
    /// The shortest load time, in milliseconds.
    pub const MIN: i32 = 250;
    /// The longest load time, in milliseconds.
    pub const MAX: i32 = 2000;
    /// The grid the slider steps on, in milliseconds.
    pub const STEP: i32 = 50;

    /// The load time for `ms`, clamped to the range.
    pub fn clamped(ms: i32) -> Self {
        Self(ms.clamp(Self::MIN, Self::MAX))
    }

    /// The load time in milliseconds.
    pub fn ms(self) -> i32 {
        self.0
    }

    /// The load time in whole ticks at `tick_hz` ticks a second, rounded to the nearest tick.
    pub fn ticks(self, tick_hz: u32) -> u32 {
        let ms = u64::from(self.0.unsigned_abs());
        let ticks = (ms * u64::from(tick_hz) + 500) / 1000;
        u32::try_from(ticks).expect("a load time of at most 2000 ms is a small tick count")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_time_of_750_ms_is_45_ticks_and_values_clamp_to_the_range() {
        let default = LoadTime::DEFAULT;
        let slowest = LoadTime::clamped(LoadTime::MAX);
        let quickest = LoadTime::clamped(LoadTime::MIN);

        assert_eq!(default.ms(), 750);
        assert_eq!(default.ticks(60), 45);
        assert_eq!(slowest.ticks(60), 120);
        assert_eq!(quickest.ticks(60), 15);
        assert_eq!(LoadTime::clamped(1500).ticks(60), 90);
        assert_eq!(LoadTime::clamped(500).ms(), 500);
        assert_eq!(LoadTime::clamped(LoadTime::MIN - 1).ms(), LoadTime::MIN);
        assert_eq!(LoadTime::clamped(0).ms(), LoadTime::MIN);
        assert_eq!(LoadTime::clamped(i32::MIN).ms(), LoadTime::MIN);
        assert_eq!(LoadTime::clamped(LoadTime::MAX + 1).ms(), LoadTime::MAX);
        assert_eq!(LoadTime::clamped(i32::MAX).ms(), LoadTime::MAX);
        assert_eq!(LoadTime::KEY, "load_time");
    }

    #[test]
    fn the_default_load_time_is_the_production_configs_load_ticks() {
        assert_eq!(
            LoadTime::DEFAULT.ticks(crate::TICK_HZ),
            crate::tuning::LOAD_TICKS
        );
    }

    #[test]
    fn a_load_time_that_is_not_a_whole_number_of_ticks_rounds_to_the_nearest_tick() {
        // 60 Hz ticks are 16.67 ms: 260 ms is 15.6 ticks and 250 ms is 15.0.
        assert_eq!(LoadTime::clamped(260).ticks(60), 16);
        assert_eq!(LoadTime::clamped(250).ticks(60), 15);
        assert_eq!(LoadTime::clamped(1000).ticks(30), 30);
    }
}
