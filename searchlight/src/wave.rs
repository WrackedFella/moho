//! Waves of enemies and the score for killing them, as plain numbers: no physics, no markers.

use searchlight_rules::{GradeMix, WaveGrades};

const DEFAULT_FIRST_SIZE: u32 = 2;
const DEFAULT_GROWTH: u32 = 2;
const DEFAULT_SCORE_PER_KILL: u32 = 100;

/// Why a [`WaveTuning`] was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WaveTuningError {
    /// An empty first wave would count as cleared before it began, forever.
    #[error("the first wave must have at least one enemy")]
    ZeroFirstSize,
    /// With no growth every wave would be as large as the first.
    #[error("each wave must grow by at least one enemy")]
    ZeroGrowth,
}

/// How big the waves are and what a kill is worth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaveTuning {
    first_size: u32,
    growth: u32,
    score_per_kill: u32,
    mix: GradeMix,
}

impl WaveTuning {
    /// Wave 1 holds `first_size` enemies and each later wave `growth` more than the one
    /// before; a kill scores `score_per_kill`.
    ///
    /// # Errors
    /// If `first_size` or `growth` is zero.
    pub fn new(first_size: u32, growth: u32, score_per_kill: u32) -> Result<Self, WaveTuningError> {
        if first_size == 0 {
            return Err(WaveTuningError::ZeroFirstSize);
        }
        if growth == 0 {
            return Err(WaveTuningError::ZeroGrowth);
        }
        Ok(Self {
            first_size,
            growth,
            score_per_kill,
            mix: GradeMix::default(),
        })
    }

    /// These waves with `mix` as their grades.
    pub fn with_mix(self, mix: GradeMix) -> Self {
        Self { mix, ..self }
    }

    pub fn mix(&self) -> &GradeMix {
        &self.mix
    }

    pub fn first_size(&self) -> u32 {
        self.first_size
    }

    pub fn growth(&self) -> u32 {
        self.growth
    }

    pub fn score_per_kill(&self) -> u32 {
        self.score_per_kill
    }

    /// Enemies in `wave`, counting the first wave as 1; saturates at `u32::MAX`.
    pub fn size(&self, wave: u32) -> u32 {
        self.first_size
            .saturating_add(self.growth.saturating_mul(wave.saturating_sub(1)))
    }
}

impl Default for WaveTuning {
    fn default() -> Self {
        Self {
            first_size: DEFAULT_FIRST_SIZE,
            growth: DEFAULT_GROWTH,
            score_per_kill: DEFAULT_SCORE_PER_KILL,
            mix: GradeMix::default(),
        }
    }
}

/// Which wave is running, how many of its enemies are still to appear, and the score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveState {
    wave: u32,
    to_spawn: u32,
    score: u32,
    grades: WaveGrades,
}

impl WaveState {
    /// Wave 1 with nothing spawned yet and no score.
    pub fn begin(tuning: &WaveTuning) -> Self {
        let size = tuning.size(1);
        Self {
            wave: 1,
            to_spawn: size,
            score: 0,
            grades: tuning.mix().grades(1, size, None),
        }
    }

    pub fn grades(&self) -> WaveGrades {
        self.grades
    }

    /// Enemies of the running wave handed out so far.
    pub fn spawned(&self) -> u32 {
        self.grades.size() - self.to_spawn
    }

    /// The running wave, counting from 1.
    pub fn wave(&self) -> u32 {
        self.wave
    }

    pub fn score(&self) -> u32 {
        self.score
    }

    /// Enemies of the running wave that have not appeared yet.
    pub fn to_spawn(&self) -> u32 {
        self.to_spawn
    }

    /// Scores `kills`, starts the next wave if this one is cleared (nothing left to spawn and
    /// none alive), and returns how many enemies to spawn now: as many as `free_spawns`
    /// allows of those still to come.
    pub fn step(
        &mut self,
        tuning: &WaveTuning,
        kills: u32,
        alive: usize,
        free_spawns: usize,
    ) -> u32 {
        self.score = self
            .score
            .saturating_add(kills.saturating_mul(tuning.score_per_kill));
        if self.to_spawn == 0 && alive == 0 {
            self.wave = self.wave.saturating_add(1);
            self.to_spawn = tuning.size(self.wave);
            self.grades = tuning
                .mix()
                .grades(self.wave, self.to_spawn, Some(self.grades));
        }
        let spawn = u32::try_from(free_spawns)
            .unwrap_or(u32::MAX)
            .min(self.to_spawn);
        self.to_spawn -= spawn;
        spawn
    }

    /// Starts the next wave when the running one is cleared (nothing left to spawn and none
    /// `alive`) and returns whether it did; otherwise changes nothing.
    pub fn call_next(&mut self, _tuning: &WaveTuning, _alive: usize) -> bool {
        todo!("start the next wave once the running one is cleared")
    }

    /// Gives back `count` enemies that [`step`](Self::step) asked for but that could not be
    /// spawned, so they stay to come.
    pub fn unspawned(&mut self, count: u32) {
        self.to_spawn = self.to_spawn.saturating_add(count);
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use searchlight_rules::Grade;

    use super::*;

    fn tuning(first_size: u32, growth: u32, score_per_kill: u32) -> WaveTuning {
        WaveTuning::new(first_size, growth, score_per_kill).expect("a valid tuning")
    }

    #[test]
    fn the_first_wave_has_its_configured_size() {
        let tuning = tuning(3, 2, 100);

        let state = WaveState::begin(&tuning);

        assert_eq!(state.wave(), 1);
        assert_eq!(state.to_spawn(), 3);
        assert_eq!(state.score(), 0);
        assert_eq!(tuning.size(1), 3);
        assert_eq!(tuning.size(2), 5);
        assert_eq!(tuning.size(3), 7);
    }

    #[test]
    fn the_default_tuning_starts_with_two_enemies_and_grows_by_two() {
        let tuning = WaveTuning::default();

        assert_eq!(
            (
                tuning.first_size(),
                tuning.growth(),
                tuning.score_per_kill()
            ),
            (2, 2, 100)
        );
        assert_eq!((tuning.size(1), tuning.size(2)), (2, 4));
    }

    #[test]
    fn clearing_the_last_enemy_starts_the_next_wave() {
        let tuning = tuning(2, 3, 10);
        let mut state = WaveState::begin(&tuning);
        let first = state.step(&tuning, 0, 0, 2);
        state.step(&tuning, 2, 0, 10);

        let called = state.call_next(&tuning, 0);
        let second = state.step(&tuning, 0, 0, 10);

        assert!(called);
        assert_eq!(first, 2);
        assert_eq!(state.wave(), 2);
        assert_eq!(state.score(), 20);
        assert_eq!(second, 5);
        assert_eq!(state.to_spawn(), 0);
    }

    #[test]
    fn a_wave_with_enemies_left_does_not_advance() {
        let tuning = tuning(2, 3, 10);
        let mut state = WaveState::begin(&tuning);
        state.step(&tuning, 0, 0, 2);

        let spawned = state.step(&tuning, 1, 1, 10);

        assert_eq!(spawned, 0);
        assert_eq!(state.wave(), 1);
        assert_eq!(state.to_spawn(), 0);
        assert_eq!(state.score(), 10);
    }

    #[test]
    fn a_wave_with_enemies_still_to_spawn_is_not_cleared() {
        let tuning = tuning(3, 2, 10);
        let mut state = WaveState::begin(&tuning);
        state.step(&tuning, 0, 0, 1);

        let spawned = state.step(&tuning, 1, 0, 0);

        assert_eq!(spawned, 0);
        assert_eq!(state.wave(), 1);
        assert_eq!(state.to_spawn(), 2);
    }

    #[test]
    fn the_wave_before_its_first_spawn_is_not_cleared() {
        let tuning = tuning(2, 2, 10);
        let mut state = WaveState::begin(&tuning);

        let spawned = state.step(&tuning, 0, 0, 0);

        assert_eq!(spawned, 0);
        assert_eq!(state.wave(), 1);
        assert_eq!(state.to_spawn(), 2);
    }

    proptest! {
        #[test]
        fn each_wave_is_larger_than_the_last(
            first_size in 1..=u32::MAX,
            growth in 1..=u32::MAX,
            wave in 1..u32::MAX,
        ) {
            let tuning = tuning(first_size, growth, 1);

            let this = tuning.size(wave);
            let next = tuning.size(wave + 1);

            let exact = u128::from(first_size) + u128::from(growth) * u128::from(wave - 1);
            let saturated = exact.min(u128::from(u32::MAX));
            prop_assert_eq!(u128::from(this), saturated);
            prop_assert!(next >= this);
            if this < u32::MAX {
                prop_assert!(next > this);
            }
        }
    }

    #[test]
    fn the_size_saturates_instead_of_overflowing() {
        let tuning = tuning(u32::MAX, u32::MAX, 1);

        assert_eq!(tuning.size(1), u32::MAX);
        assert_eq!(tuning.size(2), u32::MAX);
        assert_eq!(tuning.size(u32::MAX), u32::MAX);
    }

    #[test]
    fn growth_of_zero_is_rejected() {
        assert_eq!(WaveTuning::new(2, 0, 100), Err(WaveTuningError::ZeroGrowth));
    }

    #[test]
    fn a_first_wave_of_zero_is_rejected() {
        assert_eq!(
            WaveTuning::new(0, 2, 100),
            Err(WaveTuningError::ZeroFirstSize)
        );
    }

    #[test]
    fn a_kill_worth_nothing_is_accepted() {
        let tuning = WaveTuning::new(1, 1, 0).expect("scoring nothing is allowed");

        assert_eq!(tuning.score_per_kill(), 0);
    }

    #[test]
    fn a_kill_adds_the_configured_score() {
        let tuning = tuning(5, 1, 25);
        let mut state = WaveState::begin(&tuning);

        state.step(&tuning, 0, 1, 0);
        let none = state.score();
        state.step(&tuning, 1, 1, 0);
        let one = state.score();
        state.step(&tuning, 3, 1, 0);
        let several = state.score();

        assert_eq!((none, one, several), (0, 25, 100));
    }

    #[test]
    fn score_saturates_instead_of_overflowing() {
        let tuning = tuning(5, 1, u32::MAX);
        let mut state = WaveState::begin(&tuning);

        state.step(&tuning, 1, 1, 0);
        let one = state.score();
        state.step(&tuning, 1, 1, 0);
        let two = state.score();
        let huge = WaveTuning::new(5, 1, 2).expect("valid");
        let mut other = WaveState::begin(&huge);
        other.step(&huge, u32::MAX, 1, 0);

        assert_eq!((one, two), (u32::MAX, u32::MAX));
        assert_eq!(other.score(), u32::MAX);
    }

    #[test]
    fn enemies_spawn_only_into_free_markers() {
        let tuning = tuning(4, 1, 10);
        let mut state = WaveState::begin(&tuning);

        let none = state.step(&tuning, 0, 0, 0);
        let left_after_none = state.to_spawn();
        let fewer = state.step(&tuning, 0, 0, 1);
        let left_after_fewer = state.to_spawn();
        let exactly = state.step(&tuning, 0, 1, 3);
        let left_after_exactly = state.to_spawn();
        let nothing_left = state.step(&tuning, 0, 4, 10);

        assert_eq!((none, left_after_none), (0, 4));
        assert_eq!((fewer, left_after_fewer), (1, 3));
        assert_eq!((exactly, left_after_exactly), (3, 0));
        assert_eq!(nothing_left, 0);
    }

    #[test]
    fn enemies_that_could_not_spawn_go_back_to_the_wave() {
        let tuning = tuning(2, 2, 10);
        let mut state = WaveState::begin(&tuning);
        let spawned = state.step(&tuning, 0, 0, 5);

        state.unspawned(1);
        let again = state.step(&tuning, 0, 0, 0);

        assert_eq!(spawned, 2);
        assert_eq!(again, 0);
        assert_eq!(state.to_spawn(), 1);
        assert_eq!(state.wave(), 1);
    }

    #[test]
    fn more_free_markers_than_enemies_to_come_spawns_only_those_to_come() {
        let tuning = tuning(2, 1, 10);
        let mut state = WaveState::begin(&tuning);

        let spawned = state.step(&tuning, 0, 0, 5);

        assert_eq!(spawned, 2);
        assert_eq!(state.to_spawn(), 0);
    }

    fn counts(grades: WaveGrades) -> [u32; 5] {
        Grade::LADDER.map(|grade| grades.count(grade))
    }

    #[test]
    fn begin_takes_wave_one_from_the_mix() {
        let default = tuning(2, 2, 100);
        let veterans = tuning(3, 2, 100).with_mix(GradeMix::only(Grade::Veteran));

        let from_default = WaveState::begin(&default);
        let from_veterans = WaveState::begin(&veterans);

        assert_eq!(default.mix(), &GradeMix::default());
        assert_eq!(veterans.mix(), &GradeMix::only(Grade::Veteran));
        assert_eq!(counts(from_default.grades()), [1, 1, 0, 0, 0]);
        assert_eq!(counts(from_veterans.grades()), [0, 0, 0, 3, 0]);
        assert_eq!((veterans.first_size(), veterans.growth()), (3, 2));
    }

    #[test]
    fn the_next_wave_is_built_on_the_one_before() {
        let tuning = WaveTuning::default();
        let mut state = WaveState::begin(&tuning);
        let mut high = Vec::new();

        state.step(&tuning, 0, 0, 100);
        while state.wave() < 8 {
            high.push(state.grades().experienced_and_above());
            state.call_next(&tuning, 0);
            state.step(&tuning, 0, 0, 100);
        }

        assert_eq!(state.wave(), 8);
        assert_eq!(high, [0, 1, 2, 4, 7, 10, 13]);
        assert_eq!(state.grades().size(), 16);
        assert_eq!(state.grades().experienced_and_above(), 15);
        assert_eq!(counts(state.grades()), [0, 1, 5, 5, 5]);
    }

    #[test]
    fn spawned_counts_the_wave_handed_out() {
        let tuning = tuning(5, 1, 10);
        let mut state = WaveState::begin(&tuning);
        let at_start = state.spawned();

        state.step(&tuning, 0, 0, 2);
        let after_two = state.spawned();
        state.step(&tuning, 0, 2, 1);
        let after_three = state.spawned();
        state.unspawned(1);
        let after_a_give_back = state.spawned();
        state.step(&tuning, 0, 2, 10);
        let all = state.spawned();
        state.call_next(&tuning, 0);
        state.step(&tuning, 0, 0, 1);

        assert_eq!(
            (at_start, after_two, after_three, after_a_give_back, all),
            (0, 2, 3, 2, 5)
        );
        assert_eq!(state.wave(), 2);
        assert_eq!(state.spawned(), 1);
        assert_eq!(state.grades().size(), 6);
    }
}

#[cfg(test)]
mod call_next_tests {
    use super::*;

    fn tuning(first_size: u32, growth: u32, score_per_kill: u32) -> WaveTuning {
        WaveTuning::new(first_size, growth, score_per_kill).expect("a valid tuning")
    }

    /// Wave 1 of `tuning`, fully handed out and with every enemy dead.
    fn cleared(tuning: &WaveTuning) -> WaveState {
        let mut state = WaveState::begin(tuning);
        state.step(tuning, 0, 0, 100);
        state.step(tuning, state.spawned(), 0, 100);
        state
    }

    #[test]
    fn a_cleared_wave_does_not_advance_on_its_own() {
        let tuning = tuning(2, 3, 10);
        let mut state = cleared(&tuning);

        let spawned: Vec<u32> = (0..100).map(|_| state.step(&tuning, 0, 0, 100)).collect();

        assert_eq!(spawned, [0; 100]);
        assert_eq!(state.wave(), 1);
        assert_eq!(state.to_spawn(), 0);
        assert_eq!(state.score(), 20);
    }

    #[test]
    fn calling_a_cleared_wave_starts_the_next() {
        let tuning = tuning(2, 3, 10);
        let mut state = cleared(&tuning);

        let called = state.call_next(&tuning, 0);
        let spawned = state.step(&tuning, 0, 0, 100);

        assert!(called);
        assert_eq!(state.wave(), 2);
        assert_eq!(spawned, 5);
        assert_eq!(state.grades().size(), 5);
        assert_eq!(state.score(), 20, "the score carries over");
    }

    #[test]
    fn a_called_wave_has_its_enemies_to_come_before_any_step() {
        let tuning = tuning(2, 3, 10);
        let mut state = cleared(&tuning);

        state.call_next(&tuning, 0);

        assert_eq!(state.to_spawn(), 5);
        assert_eq!(state.spawned(), 0);
    }

    #[test]
    fn calling_with_enemies_alive_or_to_come_does_nothing() {
        let tuning = tuning(3, 2, 10);
        let fresh = WaveState::begin(&tuning);
        let mut part_way = WaveState::begin(&tuning);
        part_way.step(&tuning, 0, 0, 1);
        let mut all_out = WaveState::begin(&tuning);
        all_out.step(&tuning, 0, 0, 100);

        let cases = [
            ("before the first spawn", fresh, 0),
            ("part way through the spawns", part_way, 0),
            ("part way, some alive", part_way, 1),
            ("all spawned, one alive", all_out, 1),
            ("all spawned, all alive", all_out, 3),
        ];
        for (name, state, alive) in cases {
            let mut called = state;

            let did = called.call_next(&tuning, alive);

            assert!(!did, "{name}");
            assert_eq!(called, state, "{name}");
        }
    }

    #[test]
    fn a_second_call_before_the_called_wave_is_handed_out_does_nothing() {
        let tuning = tuning(2, 3, 10);
        let mut state = cleared(&tuning);
        assert!(state.call_next(&tuning, 0));
        let called = state;

        let again = state.call_next(&tuning, 0);

        assert!(!again);
        assert_eq!(state, called);
        assert_eq!(state.wave(), 2);
    }

    #[test]
    fn a_called_wave_cleared_again_can_be_followed_by_another_call() {
        let tuning = tuning(2, 3, 10);
        let mut state = cleared(&tuning);
        state.call_next(&tuning, 0);
        state.step(&tuning, 0, 0, 100);
        assert!(!state.call_next(&tuning, 5), "wave 2 still stands");

        let called = state.call_next(&tuning, 0);

        assert!(called);
        assert_eq!(state.wave(), 3);
        assert_eq!(state.to_spawn(), 8);
    }

    #[test]
    fn calling_the_wave_after_a_cleared_one_builds_on_its_grades() {
        let tuning = WaveTuning::default();
        let mut state = cleared(&tuning);
        let before = state.grades();

        state.call_next(&tuning, 0);

        assert_eq!(state.wave(), 2);
        assert_eq!(
            state.grades(),
            tuning.mix().grades(2, tuning.size(2), Some(before))
        );
    }
}
