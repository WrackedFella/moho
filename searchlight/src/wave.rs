//! Waves of enemies and the score for killing them, as plain numbers: no physics, no markers.

use searchlight_rules::{Grade, GradeMix, WaveGrades, group_sizes};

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

/// Which wave is running, how many of its groups and enemies are still to appear, and the
/// score. The running wave's groups are [`searchlight_rules::group_sizes`] of its size, handed
/// out in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveState {
    wave: u32,
    to_spawn: u32,
    score: u32,
    grades: WaveGrades,
    /// Groups of the running wave handed out so far.
    groups_out: u32,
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
            groups_out: 0,
        }
    }

    pub fn grades(&self) -> WaveGrades {
        self.grades
    }

    /// How many enemies each group of the running wave holds, in the order the groups are
    /// handed out.
    pub fn group_sizes(&self) -> Vec<u32> {
        group_sizes(self.grades.size())
    }

    /// Groups of the running wave handed out so far.
    pub fn groups_out(&self) -> u32 {
        self.groups_out
    }

    /// The grades of group `group` of the running wave, in the order its members stand: the
    /// wave's grades are dealt to its groups one at a time round the groups, highest grade
    /// first. Empty for a group the wave does not have.
    pub fn group_grades(&self, group: u32) -> Vec<Grade> {
        let sizes = self.group_sizes();
        let Some(&size) = usize::try_from(group)
            .ok()
            .and_then(|group| sizes.get(group))
        else {
            return Vec::new();
        };
        let best_first = Grade::LADDER
            .into_iter()
            .rev()
            .flat_map(|grade| std::iter::repeat_n(grade, self.grades.count(grade) as usize));
        // Dealing one card to each group in turn gives the larger groups, which come first,
        // their extra card last.
        best_first
            .enumerate()
            .filter(|(card, _)| *card % sizes.len() == group as usize)
            .map(|(_, grade)| grade)
            .take(size as usize)
            .collect()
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

    /// Scores `kills` and returns how many enemies to spawn now: the next groups of the wave,
    /// at most one for each of `free_spawns`, whole and in group order. A cleared wave waits
    /// for [`call_next`](Self::call_next).
    pub fn step(
        &mut self,
        tuning: &WaveTuning,
        kills: u32,
        _alive: usize,
        free_spawns: usize,
    ) -> u32 {
        self.score = self
            .score
            .saturating_add(kills.saturating_mul(tuning.score_per_kill));
        let sizes = self.group_sizes();
        let mut spawn = 0;
        for &size in sizes
            .iter()
            .skip(self.groups_out as usize)
            .take(free_spawns)
        {
            spawn += size;
            self.groups_out += 1;
        }
        self.to_spawn -= spawn;
        spawn
    }

    /// Starts the next wave if the running one is cleared (nothing left to spawn and none of
    /// `alive`), returning whether it did; otherwise changes nothing.
    pub fn call_next(&mut self, tuning: &WaveTuning, alive: usize) -> bool {
        if self.to_spawn != 0 || alive != 0 {
            return false;
        }
        self.wave = self.wave.saturating_add(1);
        self.groups_out = 0;
        self.to_spawn = tuning.size(self.wave);
        self.grades = tuning
            .mix()
            .grades(self.wave, self.to_spawn, Some(self.grades));
        true
    }

    /// Gives back the last `count` groups that [`step`](Self::step) handed out but that could
    /// not be spawned, so they stay to come, in their order.
    pub fn unspawned(&mut self, count: u32) {
        let sizes = self.group_sizes();
        self.groups_out = self.groups_out.saturating_sub(count);
        let out: u32 = sizes.iter().take(self.groups_out as usize).sum();
        self.to_spawn = self.grades.size() - out;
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
    fn calling_a_cleared_wave_starts_the_next() {
        let tuning = tuning(2, 3, 10);
        let mut state = WaveState::begin(&tuning);
        let first = state.step(&tuning, 0, 0, 2);
        let waiting = state.step(&tuning, 2, 0, 10);

        let called = state.call_next(&tuning, 0);
        let second = state.step(&tuning, 0, 0, 10);

        assert_eq!(first, 2);
        assert_eq!(waiting, 0);
        assert!(called);
        assert_eq!(state.wave(), 2);
        assert_eq!(state.score(), 20);
        assert_eq!(second, 5);
        assert_eq!(state.to_spawn(), 0);
    }

    #[test]
    fn a_cleared_wave_does_not_advance_on_its_own() {
        let tuning = tuning(2, 3, 10);
        let mut state = WaveState::begin(&tuning);
        state.step(&tuning, 0, 0, 2);

        let handed_out: Vec<u32> = (0..1800)
            .map(|index| state.step(&tuning, if index == 0 { 2 } else { 0 }, 0, 10))
            .collect();

        assert!(
            handed_out.iter().all(|&spawned| spawned == 0),
            "{handed_out:?}"
        );
        assert_eq!(state.wave(), 1);
        assert_eq!(state.to_spawn(), 0);
        assert_eq!(state.score(), 20);
    }

    #[test]
    fn calling_with_enemies_alive_or_to_come_does_nothing() {
        let tuning = tuning(5, 2, 10);
        let mut state = WaveState::begin(&tuning);
        let nothing_out_yet = state;
        let called_unspawned = state.call_next(&tuning, 0);
        let after_unspawned = state;
        state.step(&tuning, 0, 0, 1);
        let two_to_come = state;
        let called_with_some_to_come = state.call_next(&tuning, 0);
        let after_some_to_come = state;
        state.step(&tuning, 0, 1, 10);
        let all_out = state;
        let called_with_one_alive = state.call_next(&tuning, 1);

        assert!(!called_unspawned);
        assert!(!called_with_some_to_come);
        assert!(!called_with_one_alive);
        assert_eq!(after_unspawned, nothing_out_yet);
        assert_eq!(after_some_to_come, two_to_come);
        assert_eq!(two_to_come.to_spawn(), 2);
        assert_eq!(state, all_out);
        assert_eq!(all_out.to_spawn(), 0);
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
        let tuning = tuning(5, 2, 10);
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
        let tuning = tuning(7, 1, 10);
        let mut state = WaveState::begin(&tuning);

        let none = state.step(&tuning, 0, 0, 0);
        let left_after_none = state.to_spawn();
        let fewer = state.step(&tuning, 0, 0, 1);
        let left_after_fewer = state.to_spawn();
        let exactly = state.step(&tuning, 0, 1, 1);
        let left_after_exactly = state.to_spawn();
        let nothing_left = state.step(&tuning, 0, 4, 10);

        assert_eq!((none, left_after_none), (0, 7));
        assert_eq!((fewer, left_after_fewer), (4, 3));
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
        assert_eq!(state.to_spawn(), 2, "the whole group of two came back");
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
            assert!(
                state.call_next(&tuning, 0),
                "wave {} was cleared",
                state.wave()
            );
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
        assert!(state.call_next(&tuning, 0));
        state.step(&tuning, 0, 0, 1);

        assert_eq!(
            (at_start, after_two, after_three, after_a_give_back, all),
            (0, 5, 5, 3, 5),
            "two free markers take both groups, the last of them is given back and comes again"
        );
        assert_eq!(state.wave(), 2);
        assert_eq!(
            state.spawned(),
            3,
            "the first group of wave two, of six in two"
        );
        assert_eq!(state.grades().size(), 6);
    }

    #[test]
    fn a_wave_of_five_hands_out_a_group_of_three_then_a_group_of_two() {
        let tuning = tuning(5, 1, 10);
        let mut state = WaveState::begin(&tuning);
        let sizes = state.group_sizes();

        let first = state.step(&tuning, 0, 0, 1);
        let after_first = (state.groups_out(), state.spawned(), state.to_spawn());
        let second = state.step(&tuning, 0, 3, 1);
        let after_second = (state.groups_out(), state.spawned(), state.to_spawn());
        let none_left = state.step(&tuning, 0, 5, 4);

        assert_eq!(sizes, [3, 2]);
        assert_eq!((first, after_first), (3, (1, 3, 2)));
        assert_eq!((second, after_second), (2, (2, 5, 0)));
        assert_eq!(none_left, 0);
    }

    #[test]
    fn groups_are_handed_out_one_per_free_marker_in_group_order() {
        let tuning = tuning(10, 1, 10);
        let mut state = WaveState::begin(&tuning);

        let none = state.step(&tuning, 0, 0, 0);
        let two = state.step(&tuning, 0, 0, 2);
        let two_out = (state.groups_out(), state.spawned());
        let last = state.step(&tuning, 0, 7, 5);

        assert_eq!(state.group_sizes(), [4, 3, 3]);
        assert_eq!(none, 0);
        assert_eq!((two, two_out), (7, (2, 7)));
        assert_eq!((last, state.groups_out()), (3, 3));
    }

    #[test]
    fn a_group_given_back_comes_again_before_the_ones_after_it() {
        let tuning = tuning(10, 1, 10);
        let mut state = WaveState::begin(&tuning);
        state.step(&tuning, 0, 0, 2);

        state.unspawned(1);
        let back = (state.groups_out(), state.spawned(), state.to_spawn());
        let again = state.step(&tuning, 0, 4, 1);
        let then = (state.groups_out(), state.to_spawn());

        assert_eq!(
            back,
            (1, 4, 6),
            "the last group handed out is the one given back"
        );
        assert_eq!(again, 3, "the group of three, not the one of four");
        assert_eq!(then, (2, 3));
    }

    #[test]
    fn calling_the_next_wave_starts_its_groups_from_the_first() {
        let tuning = tuning(5, 1, 10);
        let mut state = WaveState::begin(&tuning);
        state.step(&tuning, 0, 0, 5);

        let called = state.call_next(&tuning, 0);

        assert!(called);
        assert_eq!(state.group_sizes(), [3, 3], "wave two holds six");
        assert_eq!(state.groups_out(), 0);
        assert_eq!(state.spawned(), 0);
    }

    fn dealt(state: &WaveState) -> Vec<Vec<Grade>> {
        (0..state.group_sizes().len() as u32)
            .map(|group| state.group_grades(group))
            .collect()
    }

    #[test]
    fn the_grades_of_a_wave_are_dealt_round_the_groups_highest_first() {
        let default = WaveState::begin(&tuning(10, 1, 10));
        let veterans = WaveState::begin(&tuning(5, 1, 10).with_mix(GradeMix::only(Grade::Veteran)));

        assert_eq!(
            counts(default.grades()),
            [5, 4, 1, 0, 0],
            "the wave to deal: five rookies, four novices, one experienced"
        );
        assert_eq!(
            dealt(&default),
            [
                vec![
                    Grade::Experienced,
                    Grade::Novice,
                    Grade::Rookie,
                    Grade::Rookie
                ],
                vec![Grade::Novice, Grade::Novice, Grade::Rookie],
                vec![Grade::Novice, Grade::Rookie, Grade::Rookie],
            ]
        );
        assert_eq!(
            dealt(&veterans),
            [vec![Grade::Veteran; 3], vec![Grade::Veteran; 2]]
        );
        assert!(
            default.group_grades(3).is_empty(),
            "a wave of ten has three groups"
        );
    }

    proptest! {
        #[test]
        fn dealing_gives_every_group_its_size_and_every_grade_of_the_wave_once(
            size in 1u32..60,
            wave in 1u32..9,
        ) {
            let tuning = tuning(size, 3, 1);
            let mut state = WaveState::begin(&tuning);
            for _ in 1..wave {
                state.step(&tuning, 0, 0, 100);
                prop_assert!(state.call_next(&tuning, 0));
            }

            let groups = dealt(&state);

            prop_assert_eq!(groups.len(), state.group_sizes().len());
            for (group, expected) in groups.iter().zip(state.group_sizes()) {
                prop_assert_eq!(group.len() as u32, expected);
                prop_assert!(
                    group.windows(2).all(|pair| pair[0] >= pair[1]),
                    "{:?} is not highest first",
                    group
                );
            }
            let mut every: Vec<Grade> = groups.into_iter().flatten().collect();
            every.sort_unstable();
            let expected: Vec<Grade> = (0..state.grades().size())
                .filter_map(|index| state.grades().grade_of(index))
                .collect();
            prop_assert_eq!(every, expected);
        }
    }
}
