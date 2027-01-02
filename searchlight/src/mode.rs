//! The waves of a level that places enemy spawns: enemies that spawn at the enemy markers, and
//! a score for the kills. The sim underneath knows neither.

use std::sync::Arc;

use glam::Vec3;
use searchlight_rules::prelude::*;

use crate::arena::Arena;
use crate::control::ControlAction;
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim, SimConfig, SpawnError, Start, feet_of};
use crate::wave::{WaveState, WaveTuning};

/// The player slot of the only player until slots exist; it is the host.
const HOST_SLOT: u8 = 0;

/// The running wave, counting from 1, and the points scored since the last restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub wave: u32,
    pub score: u32,
}

/// The waves of a level that has them.
#[derive(Debug)]
struct Waves {
    state: WaveState,
    tuning: WaveTuning,
    /// Kills of the sim already scored.
    seen_kills: u32,
}

/// The place and look a save-checkpoint control stored: the floor point under the player.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Checkpoint {
    feet: Vec3,
    yaw: f32,
    pitch: f32,
}

/// A sim that starts empty and, on a level with waves, is fed enemies as the player clears them.
#[derive(Debug)]
pub struct ArenaMode {
    sim: SearchlightSim,
    /// Read for what each placed control does.
    arena: Arc<Arena>,
    /// `None` on a level without waves: nothing spawns and nothing is scored.
    waves: Option<Waves>,
    /// The one saved checkpoint, if any.
    checkpoint: Option<Checkpoint>,
    /// A return is queued in the sim for the coming tick.
    return_pending: bool,
}

impl ArenaMode {
    /// A mode over `arena` whose first wave is already standing, as far as the enemy markers
    /// allow, before the first tick.
    pub fn new(arena: Arc<Arena>, config: SimConfig, waves: WaveTuning) -> Self {
        Self::new_forcing(arena, config, waves, None)
    }

    /// [`ArenaMode::new`] whose first wave is all of the `forced` grade, as a restart's is under
    /// the `grade` console command.
    pub fn new_forcing(
        arena: Arc<Arena>,
        config: SimConfig,
        waves: WaveTuning,
        forced: Option<Grade>,
    ) -> Self {
        let mut mode = Self {
            sim: SearchlightSim::with_start(Arc::clone(&arena), config, Start::Empty),
            arena,
            waves: Some(Waves {
                state: WaveState::begin(&waves),
                tuning: waves,
                seen_kills: 0,
            }),
            checkpoint: None,
            return_pending: false,
        };
        mode.step_waves(forced);
        mode
    }

    /// Scores the sim's new kills and spawns the wave's groups at the first free markers, one
    /// group to a marker, each member of `forced` or else the grade the wave deals its group;
    /// none while the player is dead. Does nothing on a level without waves.
    fn step_waves(&mut self, forced: Option<Grade>) {
        let Some(waves) = self.waves.as_mut() else {
            return;
        };
        let kills = self.sim.kills();
        let scan = !self.sim.player_body().is_dead()
            && (waves.state.to_spawn() != 0 || self.sim.enemies_alive() == 0);
        let free = if scan {
            self.sim.free_enemy_spawns()
        } else {
            Vec::new()
        };
        let first = waves.state.groups_out();
        waves.state.step(
            &waves.tuning,
            kills - waves.seen_kills,
            self.sim.enemies_alive(),
            free.len(),
        );
        waves.seen_kills = kills;
        let handed_out = waves.state.groups_out() - first;
        let mut placed = 0;
        let mut markers = free.iter();
        'groups: for group in first..first + handed_out {
            let mut grades = waves.state.group_grades(group);
            if let Some(forced) = forced {
                grades.fill(forced);
            }
            // A marker with too little room is passed over for this tick; each marker is tried
            // once, and a group that finds none stays to come.
            for &marker in markers.by_ref() {
                match self.sim.spawn_group(marker, &grades) {
                    Ok(()) => {
                        placed += 1;
                        continue 'groups;
                    }
                    Err(error @ SpawnError::NoRoomForGroup { .. }) => {
                        tracing::warn!(%error, marker, "wave group has no room at this marker");
                    }
                    Err(error) => {
                        tracing::warn!(%error, marker, "wave group not spawned");
                        break 'groups;
                    }
                }
            }
            break;
        }
        waves.state.unspawned(handed_out - placed);
    }

    /// Runs one tick of `dt` seconds: the sim, then the score of its kills and the wave's
    /// spawns. A restart of a dead player begins wave 1 again with no score.
    pub fn tick(&mut self, command: &SearchlightCommand, dt: f32) {
        let restarting = command.restart && self.sim.player_body().is_dead();
        let began_on_a_ladder = self.sim.on_ladder().is_some();
        self.sim.tick(command, dt);
        self.return_pending = false;
        if restarting && let Some(waves) = self.waves.as_mut() {
            waves.state = WaveState::begin(&waves.tuning);
            waves.seen_kills = 0;
        }
        if command.use_pressed && !began_on_a_ladder {
            self.use_control();
        }
        self.step_waves(command.forced_grade);
    }

    /// Applies the action of the control in reach, if the host slot may trigger it.
    fn use_control(&mut self) {
        let Some(index) = self.sim.control_in_reach() else {
            return;
        };
        let Some(action) = self.control_action(index) else {
            return;
        };
        if !action.honored_from(HOST_SLOT) {
            return;
        }
        match action {
            ControlAction::NextWave => {
                if let Some(waves) = self.waves.as_mut() {
                    waves
                        .state
                        .call_next(&waves.tuning, self.sim.enemies_alive());
                }
            }
            ControlAction::Give { item, count } => self.sim.give(&item, count),
            ControlAction::SaveCheckpoint => {
                let player = self.sim.player();
                self.checkpoint = Some(Checkpoint {
                    feet: feet_of(self.sim.character_body(), &player),
                    yaw: player.yaw,
                    pitch: player.pitch,
                });
            }
            ControlAction::ReturnToCheckpoint => {
                let saved = self.checkpoint.unwrap_or(Checkpoint {
                    feet: self.arena.player_spawn,
                    yaw: 0.0,
                    pitch: 0.0,
                });
                self.sim
                    .return_player_to(saved.feet, saved.yaw, saved.pitch);
                self.return_pending = true;
            }
        }
    }

    /// Whether a return to the checkpoint is queued for the coming tick, so the view must jump
    /// to it rather than blend.
    pub fn return_pending(&self) -> bool {
        self.return_pending
    }

    /// What control `index` of the arena does, or `None` if there is no such control.
    pub fn control_action(&self, index: u16) -> Option<ControlAction> {
        self.arena
            .controls
            .get(usize::from(index))
            .map(|control| control.action.clone())
    }

    pub fn sim(&self) -> &SearchlightSim {
        &self.sim
    }

    /// The level this mode plays.
    pub fn arena(&self) -> &Arc<Arena> {
        &self.arena
    }

    /// Takes the sim's pending feedback, oldest first.
    pub fn drain_feedback(&mut self) -> Vec<Feedback> {
        self.sim.drain_feedback()
    }

    /// The wave and score, or `None` on a level without waves, which has neither.
    pub fn tally(&self) -> Option<Tally> {
        self.waves.as_ref().map(|waves| Tally {
            wave: waves.state.wave(),
            score: waves.state.score(),
        })
    }

    /// This mode with the player holding the rifle in `model`; see
    /// [`SearchlightSim::with_player_body`].
    #[must_use]
    pub fn with_player_body(self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        Self {
            sim: self.sim.with_player_body(model, gaits),
            ..self
        }
    }

    /// This mode with every enemy drawn as `model`; see [`SearchlightSim::with_enemy_body`].
    #[must_use]
    pub fn with_enemy_body(self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        Self {
            sim: self.sim.with_enemy_body(model, gaits),
            ..self
        }
    }

    /// A mode over `arena` with no waves: nothing spawns and nothing is scored.
    pub fn without_waves(arena: Arc<Arena>, config: SimConfig) -> Self {
        Self {
            sim: SearchlightSim::with_start(Arc::clone(&arena), config, Start::Empty),
            arena,
            waves: None,
            checkpoint: None,
            return_pending: false,
        }
    }

    /// The waves `arena` earns: [`ArenaMode::new`] when the level places an enemy spawn,
    /// [`ArenaMode::without_waves`] otherwise.
    pub fn for_level(arena: Arc<Arena>, config: SimConfig, waves: WaveTuning) -> Self {
        Self::for_level_forcing(arena, config, waves, None)
    }

    /// [`ArenaMode::for_level`] whose first wave, if the level has waves, is all of the `forced`
    /// grade.
    pub fn for_level_forcing(
        arena: Arc<Arena>,
        config: SimConfig,
        waves: WaveTuning,
        forced: Option<Grade>,
    ) -> Self {
        if arena.enemy_spawns.is_empty() {
            Self::without_waves(arena, config)
        } else {
            Self::new_forcing(arena, config, waves, forced)
        }
    }

    /// Whether this level runs waves and keeps a score.
    pub fn has_waves(&self) -> bool {
        self.waves.is_some()
    }

    #[cfg(test)]
    pub(crate) fn sim_mut(&mut self) -> &mut SearchlightSim {
        &mut self.sim
    }
}

#[cfg(test)]
#[path = "mode_ladder_tests.rs"]
mod ladder_tests;

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    use super::*;
    use crate::sim::stand_height;
    use crate::test_support::{
        DT, WaveScore, arena_with, arena_with_controls, mag, rifle_from, test_config,
    };

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn using() -> SearchlightCommand {
        SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        }
    }

    /// The next-wave post, a metre in front of the player at the origin and in the way of
    /// nothing else.
    fn button() -> (Vec3, Vec3) {
        (Vec3::new(-0.3, 0.0, 1.0), Vec3::new(0.3, 2.0, 1.4))
    }

    fn restart() -> SearchlightCommand {
        SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        }
    }

    /// `count` markers in a row, three metres apart, well clear of the player at the origin.
    fn markers(count: usize) -> Vec<Vec3> {
        (0..count)
            .map(|index| Vec3::new(-9.0 + 3.0 * index as f32, 0.0, 12.0))
            .collect()
    }

    /// Enemies that neither see the player nor leave their markers.
    fn calm_config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config
    }

    fn tuning(first_size: u32, growth: u32, score_per_kill: u32) -> WaveTuning {
        mixed_tuning(first_size, growth, score_per_kill)
            .with_mix(GradeMix::only(Grade::Experienced))
    }

    fn mixed_tuning(first_size: u32, growth: u32, score_per_kill: u32) -> WaveTuning {
        WaveTuning::new(first_size, growth, score_per_kill).expect("a valid tuning")
    }

    /// A mode over `markers(marker_count)` with the button in front of the player, who faces it.
    fn calm_mode(marker_count: usize, waves: WaveTuning) -> ArenaMode {
        calm_mode_with_walls(marker_count, waves, &[])
    }

    fn calm_mode_with_walls(
        marker_count: usize,
        waves: WaveTuning,
        walls: &[(Vec3, Vec3)],
    ) -> ArenaMode {
        let arena = arena_with_controls(
            walls,
            Vec3::ZERO,
            &markers(marker_count),
            &[Vec3::new(0.0, 0.0, 25.0)],
            &[button()],
        );
        ArenaMode::new(arena, calm_config(), waves)
    }

    /// A one-enemy wave of `calm_mode_with_walls`, its enemy killed and one tick run with
    /// `command`.
    fn cleared_then(walls: &[(Vec3, Vec3)], command: &SearchlightCommand) -> ArenaMode {
        let mut mode = calm_mode_with_walls(4, tuning(1, 2, 100), walls);
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        mode.tick(command, DT);
        mode
    }

    fn assert_enemy_at(mode: &ArenaMode, index: usize, marker: Vec3) {
        let state = mode
            .sim()
            .enemy_state(index)
            .unwrap_or_else(|| panic!("enemy {index} is not in the world"));
        assert!(
            (state.position.x - marker.x).abs() < 1e-3
                && (state.position.z - marker.z).abs() < 1e-3
                && (state.position.y - stand_height()).abs() < 1e-3,
            "enemy {index} at {:?}, marker {marker:?}",
            state.position
        );
    }

    /// Metres from its marker a member of a group other than the first stands.
    const FORMATION_RING: f32 = 1.2;

    /// Asserts enemy `index` stands on the formation ring of `marker`, not on the marker.
    fn assert_enemy_in_formation_of(mode: &ArenaMode, index: usize, marker: Vec3) {
        let state = mode
            .sim()
            .enemy_state(index)
            .unwrap_or_else(|| panic!("enemy {index} is not in the world"));
        let apart = Vec2::new(state.position.x - marker.x, state.position.z - marker.z).length();
        assert!(
            (apart - FORMATION_RING).abs() < 1e-3
                && (state.position.y - stand_height()).abs() < 1e-3,
            "enemy {index} at {:?}, {apart} m from marker {marker:?}",
            state.position
        );
    }

    #[test]
    fn the_first_wave_spawns_at_enemy_markers() {
        let markers = markers(3);

        let mode = calm_mode(3, tuning(2, 2, 100));

        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.score(), 0);
        assert_eq!(mode.sim().enemy_count(), 2);
        assert_eq!(mode.sim().enemies_alive(), 2);
        assert_enemy_at(&mode, 0, markers[0]);
        assert_enemy_in_formation_of(&mode, 1, markers[0]);
        assert_eq!(mode.sim().free_enemy_spawns(), [1, 2]);
    }

    #[test]
    fn using_the_button_after_a_clear_spawns_wave_two_at_the_markers() {
        let markers = markers(4);
        let mut mode = calm_mode(4, tuning(1, 2, 100));
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        let waiting = (mode.wave(), mode.sim().enemy_count());

        mode.tick(&using(), DT);

        assert_eq!(waiting, (1, 1));
        assert_eq!(mode.wave(), 2);
        assert_eq!(mode.score(), 100);
        assert_eq!(mode.sim().enemies_alive(), 3);
        assert_eq!(mode.sim().enemy_count(), 4);
        assert_enemy_at(&mode, 1, markers[0]);
        assert_enemy_in_formation_of(&mode, 2, markers[0]);
        assert_enemy_in_formation_of(&mode, 3, markers[0]);
    }

    #[test]
    fn a_wave_of_five_stands_as_three_and_two_at_two_markers() {
        let markers = markers(3);

        let mode = calm_mode(3, tuning(5, 1, 100));

        assert_eq!(mode.sim().enemy_count(), 5);
        assert_enemy_at(&mode, 0, markers[0]);
        assert_enemy_in_formation_of(&mode, 1, markers[0]);
        assert_enemy_in_formation_of(&mode, 2, markers[0]);
        assert_enemy_at(&mode, 3, markers[1]);
        assert_enemy_in_formation_of(&mode, 4, markers[1]);
        assert_eq!(mode.sim().free_enemy_spawns(), [2]);
        for a in 0..5 {
            for b in a + 1..5 {
                let (a_at, b_at) = (position_of(&mode, a), position_of(&mode, b));
                let apart = Vec2::new(a_at.x - b_at.x, a_at.z - b_at.z).length();
                assert!(apart >= 0.81, "enemies {a} and {b} stand {apart} m apart");
            }
        }
    }

    fn position_of(mode: &ArenaMode, index: usize) -> Vec3 {
        mode.sim()
            .enemy_state(index)
            .unwrap_or_else(|| panic!("enemy {index} is not in the world"))
            .position
    }

    /// Four walls round `marker` that leave 1.6 m between them, too little for a group to stand.
    fn closet_round(marker: Vec3) -> Vec<(Vec3, Vec3)> {
        let corner = |x: f32, z: f32, to_x: f32, to_z: f32| {
            (
                Vec3::new(marker.x + x, 0.0, marker.z + z),
                Vec3::new(marker.x + to_x, 3.0, marker.z + to_z),
            )
        };
        vec![
            corner(-1.2, -1.2, -0.8, 1.2),
            corner(0.8, -1.2, 1.2, 1.2),
            corner(-1.2, -1.2, 1.2, -0.8),
            corner(-1.2, 0.8, 1.2, 1.2),
        ]
    }

    #[test]
    fn a_group_with_no_room_at_one_marker_stands_at_the_next_free_one() {
        let markers = markers(2);
        let closet = closet_round(markers[0]);

        let mut mode = calm_mode_with_walls(2, tuning(4, 1, 100), &closet);
        mode.tick(&idle(), DT);

        assert_eq!(mode.sim().enemy_count(), 4, "the group of four stands");
        assert_enemy_at(&mode, 0, markers[1]);
        for member in 1..4 {
            assert_enemy_in_formation_of(&mode, member, markers[1]);
        }
        assert_eq!(mode.wave(), 1);
    }

    #[test]
    fn a_group_that_cannot_stand_stays_to_come() {
        let closet = closet_round(markers(1)[0]);
        let mut mode = calm_mode_with_walls(1, tuning(3, 1, 100), &closet);

        for _ in 0..60 {
            mode.tick(&idle(), DT);
        }

        mode.tick(&using(), DT);

        assert_eq!(mode.sim().enemy_count(), 0, "nobody stood in the closet");
        assert_eq!(mode.sim().enemies_alive(), 0);
        assert_eq!((mode.wave(), mode.score()), (1, 0));
    }

    #[test]
    fn a_cleared_wave_waits_thirty_seconds_without_a_use() {
        let mut mode = calm_mode(4, tuning(1, 2, 100));
        mode.sim_mut().kill_enemy(0);

        for _ in 0..30 * 60 {
            mode.tick(&idle(), DT);
        }

        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.score(), 100);
        assert_eq!(mode.sim().enemy_count(), 1, "no enemy of wave 2 appeared");
        assert_eq!(mode.sim().enemies_alive(), 0);
    }

    #[test]
    fn a_use_through_a_wall_calls_no_wave() {
        let wall = (Vec3::new(-2.0, 0.0, 0.5), Vec3::new(2.0, 4.0, 0.6));

        let open = cleared_then(&[], &using());
        let walled = cleared_then(&[wall], &using());

        assert_eq!(
            open.wave(),
            2,
            "the same use calls the wave without the wall"
        );
        assert_eq!(walled.wave(), 1);
        assert_eq!(walled.sim().enemy_count(), 1);
        assert_eq!(walled.sim().enemies_alive(), 0);
    }

    #[test]
    fn using_the_button_with_enemies_left_changes_nothing() {
        let mut with_enemies = calm_mode(4, tuning(2, 2, 100));
        with_enemies.sim_mut().kill_enemy(0);
        let mut yet_to_appear = calm_mode(1, tuning(5, 2, 100));
        yet_to_appear.sim_mut().kill_enemy(0);

        with_enemies.tick(&using(), DT);
        yet_to_appear.tick(&using(), DT);

        assert_eq!(with_enemies.wave(), 1);
        assert_eq!(with_enemies.sim().enemy_count(), 2);
        assert_eq!(with_enemies.sim().enemies_alive(), 1);
        assert_eq!(yet_to_appear.wave(), 1);
        assert_eq!(
            yet_to_appear.sim().enemy_count(),
            5,
            "the wave's group of two came after its group of three, as the marker freed"
        );
        assert_eq!(yet_to_appear.sim().enemies_alive(), 4);
    }

    #[test]
    fn a_restart_while_a_wave_waits_brings_wave_one() {
        let markers = markers(4);
        let mut mode = calm_mode(4, tuning(1, 1, 100));
        clear_wave(&mut mode);
        kill_all(&mut mode);
        mode.tick(&idle(), DT);
        let waiting = (mode.wave(), mode.score(), mode.sim().enemies_alive());
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);

        mode.tick(&restart(), DT);

        assert_eq!(
            waiting,
            (2, 300, 0),
            "wave 2 is cleared and wave 3 uncalled"
        );
        assert_eq!((mode.wave(), mode.score()), (1, 0));
        assert!(!mode.sim().player_body().is_dead());
        assert_eq!(mode.sim().enemy_count(), 1);
        assert_eq!(mode.sim().enemies_alive(), 1);
        assert_enemy_at(&mode, 0, markers[0]);
    }

    #[test]
    fn a_use_while_dead_does_nothing() {
        let mut alive = calm_mode(4, tuning(1, 2, 100));
        alive.sim_mut().kill_enemy(0);
        alive.tick(&idle(), DT);
        let mut dead = calm_mode(4, tuning(1, 2, 100));
        dead.sim_mut().kill_enemy(0);
        dead.tick(&idle(), DT);
        dead.sim_mut().kill_player();

        alive.tick(&using(), DT);
        dead.tick(&using(), DT);

        assert_eq!(alive.wave(), 2, "the same use calls the wave while alive");
        assert!(dead.sim().player_body().is_dead());
        assert_eq!(dead.wave(), 1);
        assert_eq!(dead.sim().enemy_count(), 1);
        assert_eq!(dead.sim().enemies_alive(), 0);
    }

    #[test]
    fn a_wave_with_enemies_left_stays_the_wave() {
        let mut mode = calm_mode(4, tuning(2, 2, 100));
        mode.sim_mut().kill_enemy(0);

        mode.tick(&idle(), DT);

        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.sim().enemies_alive(), 1);
        assert_eq!(mode.sim().enemy_count(), 2);
    }

    #[test]
    fn a_kill_in_the_arena_scores() {
        let mut mode = calm_mode(4, tuning(3, 1, 50));
        assert_eq!(mode.score(), 0);
        mode.sim_mut().kill_enemy(0);

        mode.tick(&idle(), DT);
        let after_one = mode.score();
        mode.tick(&idle(), DT);
        let after_a_quiet_tick = mode.score();
        mode.sim_mut().kill_enemy(1);
        mode.tick(&idle(), DT);

        assert_eq!((after_one, after_a_quiet_tick), (50, 50));
        assert_eq!(mode.score(), 100);
        assert_eq!(mode.wave(), 1);
    }

    #[test]
    fn two_kills_in_one_tick_both_score() {
        let mut mode = calm_mode(4, tuning(3, 1, 50));
        mode.sim_mut().kill_enemy(0);
        mode.sim_mut().kill_enemy(1);

        mode.tick(&idle(), DT);

        assert_eq!(mode.score(), 100);
    }

    #[test]
    fn restart_after_death_returns_to_wave_one_with_no_score() {
        let markers = markers(4);
        let mut mode = calm_mode(4, tuning(1, 1, 100));
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        mode.tick(&using(), DT);
        mode.sim_mut().kill_enemy(1);
        mode.sim_mut().kill_enemy(2);
        mode.tick(&idle(), DT);
        mode.tick(&using(), DT);
        assert_eq!((mode.wave(), mode.score()), (3, 300));
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);
        assert_eq!((mode.wave(), mode.score()), (3, 300));

        mode.tick(&restart(), DT);
        let right_after = (mode.wave(), mode.score());
        mode.tick(&idle(), DT);

        assert_eq!(right_after, (1, 0));
        assert_eq!((mode.wave(), mode.score()), (1, 0));
        assert!(!mode.sim().player_body().is_dead());
        assert_eq!(mode.sim().enemy_count(), 1);
        assert_eq!(mode.sim().enemies_alive(), 1);
        assert_enemy_at(&mode, 0, markers[0]);
    }

    #[test]
    fn restart_while_alive_keeps_wave_and_score() {
        let mut mode = calm_mode(4, tuning(1, 1, 100));
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        mode.tick(&using(), DT);
        assert_eq!((mode.wave(), mode.score()), (2, 100));
        let enemies = mode.sim().enemy_count();

        mode.tick(&restart(), DT);

        assert_eq!((mode.wave(), mode.score()), (2, 100));
        assert_eq!(mode.sim().enemy_count(), enemies);
        assert_eq!(mode.sim().enemies_alive(), 2);
    }

    /// The arena where the group at the second marker faces the player and one shot of theirs
    /// kills, and a wall hides the group at the first marker from him.
    fn firing_squad() -> (Arc<Arena>, SimConfig) {
        let wall = (Vec3::new(-10.0, 0.0, 4.9), Vec3::new(-0.5, 4.0, 5.1));
        let arena = arena_with(
            &[wall],
            Vec3::ZERO,
            &[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let mut config = calm_config();
        config.enemy.sight_range = 30.0;
        config.enemy.damage = 100;
        (arena, config)
    }

    /// The tick on which an unattended player dies in a wave of nine over `arena`.
    fn tick_of_death(arena: &Arc<Arena>, config: &SimConfig) -> usize {
        let mut mode = ArenaMode::new(arena.clone(), config.clone(), tuning(9, 1, 100));
        (0..300)
            .find(|_| {
                mode.tick(&idle(), DT);
                mode.sim().player_body().is_dead()
            })
            .expect("the enemies kill the player")
    }

    #[test]
    fn no_enemies_spawn_while_the_player_is_dead() {
        let (arena, config) = firing_squad();
        let death = tick_of_death(&arena, &config);
        let mut mode = ArenaMode::new(arena, config, tuning(9, 1, 100));
        assert_eq!(mode.sim().enemy_count(), 6);
        for _ in 0..death {
            mode.tick(&idle(), DT);
        }
        assert!(!mode.sim().player_body().is_dead());

        // The marker one enemy leaves by dying frees up on the tick the other kills the player.
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        let on_death = (mode.score(), mode.wave(), mode.sim().enemy_count());
        for _ in 0..5 {
            mode.tick(&idle(), DT);
        }
        mode.tick(&restart(), DT);
        let after_restart = (mode.score(), mode.wave(), mode.sim().enemy_count());
        mode.tick(&idle(), DT);

        assert_eq!(on_death, (100, 1, 6));
        assert_eq!(after_restart, (0, 1, 6));
        assert_eq!((mode.score(), mode.wave()), (0, 1));
        assert!(!mode.sim().player_body().is_dead());
    }

    #[test]
    fn a_wave_larger_than_the_markers_spawns_as_they_free_up() {
        let markers = markers(1);
        let mut mode = calm_mode(1, tuning(5, 1, 100));
        for _ in 0..3 {
            mode.tick(&idle(), DT);
        }
        let waiting = mode.sim().enemy_count();

        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        let freed = (
            mode.sim().enemy_count(),
            mode.sim().enemies_alive(),
            mode.wave(),
            mode.score(),
        );
        for index in 1..5 {
            mode.sim_mut().kill_enemy(index);
        }
        mode.tick(&idle(), DT);
        mode.tick(&using(), DT);

        assert_eq!(
            waiting, 3,
            "the group of three stands, the group of two waits"
        );
        assert_eq!(freed, (5, 4, 1, 100));
        assert_enemy_at(&mode, 5, markers[0]);
        assert_enemy_in_formation_of(&mode, 6, markers[0]);
        assert_enemy_in_formation_of(&mode, 7, markers[0]);
        assert_eq!(mode.wave(), 2);
        assert_eq!(mode.score(), 500);
        assert_eq!(mode.sim().enemies_alive(), 3);
        assert_eq!(mode.sim().enemy_count(), 8);
    }

    #[test]
    fn a_marker_that_turns_out_blocked_does_not_shorten_the_wave() {
        let close = [Vec3::new(0.0, 0.0, 12.0), Vec3::new(0.4, 0.0, 12.0)];
        let arena = arena_with(&[], Vec3::ZERO, &close, &[Vec3::new(0.0, 0.0, 25.0)]);
        let mut mode = ArenaMode::new(arena, calm_config(), tuning(5, 2, 100));
        let standing = (mode.sim().enemy_count(), mode.sim().enemies_alive());
        let wave_at_start = mode.wave();
        mode.sim_mut().kill_enemy(0);

        mode.tick(&idle(), DT);

        assert_eq!(
            standing,
            (3, 3),
            "the group of two found its marker blocked"
        );
        assert_eq!(wave_at_start, 1);
        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.sim().enemy_count(), 5);
        assert_eq!(mode.sim().enemies_alive(), 4);
    }

    fn forcing(grade: Option<Grade>) -> SearchlightCommand {
        SearchlightCommand {
            forced_grade: grade,
            ..SearchlightCommand::default()
        }
    }

    fn grades_from(mode: &ArenaMode, from: usize) -> Vec<Option<Grade>> {
        (from..mode.sim().enemy_count())
            .map(|index| mode.sim().enemy_grade(index))
            .collect()
    }

    fn kill_all(mode: &mut ArenaMode) {
        for index in 0..mode.sim().enemy_count() {
            if mode.sim().enemy_state(index).is_some() {
                mode.sim_mut().kill_enemy(index);
            }
        }
    }

    /// Kills every enemy standing, ticks with `command`, then ticks with `command` and the use
    /// key down, so the player calls the next wave.
    fn clear_wave_with(mode: &mut ArenaMode, command: &SearchlightCommand) {
        kill_all(mode);
        mode.tick(command, DT);
        mode.tick(
            &SearchlightCommand {
                use_pressed: true,
                ..*command
            },
            DT,
        );
    }

    fn clear_wave(mode: &mut ArenaMode) {
        clear_wave_with(mode, &idle());
    }

    /// Five rookies, four novices and an experienced enemy, dealt round three groups of four,
    /// three and three, highest grade first.
    const WAVE_ONE_OF_TEN: [Grade; 10] = [
        Grade::Experienced,
        Grade::Novice,
        Grade::Rookie,
        Grade::Rookie,
        Grade::Novice,
        Grade::Novice,
        Grade::Rookie,
        Grade::Novice,
        Grade::Rookie,
        Grade::Rookie,
    ];

    #[test]
    fn an_unforced_first_wave_spawns_mostly_rookies_and_novices() {
        let mode = calm_mode(12, mixed_tuning(10, 2, 100));

        let grades = grades_from(&mode, 0);

        assert_eq!(grades, WAVE_ONE_OF_TEN.map(Some));
    }

    #[test]
    fn wave_five_spawns_a_larger_high_share_than_wave_one() {
        let mut mode = calm_mode(12, mixed_tuning(2, 2, 100));
        let wave_one = grades_from(&mode, 0);
        for _ in 1..5 {
            clear_wave(&mut mode);
        }

        let wave_five = grades_from(&mode, 20);

        assert_eq!(mode.wave(), 5);
        assert_eq!(mode.sim().enemy_count(), 30);
        assert_eq!(wave_one, [Some(Grade::Novice), Some(Grade::Rookie)]);
        assert_eq!(
            wave_five,
            [
                Grade::Professional,
                Grade::Experienced,
                Grade::Experienced,
                Grade::Rookie,
                Grade::Veteran,
                Grade::Experienced,
                Grade::Novice,
                Grade::Veteran,
                Grade::Experienced,
                Grade::Novice,
            ]
            .map(Some)
        );
    }

    #[test]
    fn a_forced_grade_sets_every_new_spawn() {
        let mut mode = calm_mode(4, tuning(1, 2, 100));
        mode.sim_mut().kill_enemy(0);

        mode.tick(&forcing(Some(Grade::Rookie)), DT);
        mode.tick(
            &SearchlightCommand {
                use_pressed: true,
                ..forcing(Some(Grade::Rookie))
            },
            DT,
        );

        assert_eq!(mode.sim().enemy_count(), 4);
        assert_eq!(grades_from(&mode, 0)[0], Some(Grade::Experienced));
        assert_eq!(grades_from(&mode, 1), [Some(Grade::Rookie); 3]);
    }

    #[test]
    fn a_forced_grade_holds_for_the_wave_a_restart_brings() {
        let mut mode = calm_mode(4, tuning(2, 2, 100));
        mode.tick(&forcing(Some(Grade::Rookie)), DT);
        mode.sim_mut().kill_player();
        mode.tick(&forcing(Some(Grade::Rookie)), DT);

        mode.tick(
            &SearchlightCommand {
                restart: true,
                forced_grade: Some(Grade::Rookie),
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.sim().enemy_count(), 2);
        assert_eq!(grades_from(&mode, 0), [Some(Grade::Rookie); 2]);
    }

    fn effective_grades(mode: &ArenaMode) -> Vec<Option<Grade>> {
        (0..mode.sim().enemy_count())
            .map(|index| mode.sim().enemy_effective(index))
            .collect()
    }

    #[test]
    fn a_restart_leaves_no_member_lifted_until_the_first_tick() {
        let mut mode = calm_mode(4, mixed_tuning(2, 2, 100));
        mode.tick(&idle(), DT);
        let lifted_before = effective_grades(&mode) != grades_from(&mode, 0);
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);

        mode.tick(&restart(), DT);
        let right_after = effective_grades(&mode);
        let lifts_after: Vec<Option<Grade>> = (0..mode.sim().enemy_count())
            .map(|index| mode.sim().enemy_lift(index))
            .collect();
        mode.tick(&idle(), DT);

        assert!(
            lifted_before,
            "a novice and a rookie: the rookie was lifted"
        );
        assert_eq!(right_after, grades_from(&mode, 0));
        assert_eq!(lifts_after, vec![None; mode.sim().enemy_count()]);
        assert_ne!(
            effective_grades(&mode),
            grades_from(&mode, 0),
            "the lift is back after the first tick"
        );
    }

    #[test]
    fn a_forced_professional_wave_lifts_nobody() {
        let mut mode = calm_mode(4, mixed_tuning(2, 2, 100));
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);
        mode.tick(
            &SearchlightCommand {
                restart: true,
                forced_grade: Some(Grade::Professional),
                ..SearchlightCommand::default()
            },
            DT,
        );

        mode.tick(&forcing(Some(Grade::Professional)), DT);

        assert_eq!(mode.sim().enemy_count(), 2);
        assert_eq!(effective_grades(&mode), [Some(Grade::Professional); 2]);
        assert_eq!(grades_from(&mode, 0), [Some(Grade::Professional); 2]);
    }

    #[test]
    fn a_forced_professional_fills_the_wave_a_restart_brings() {
        let mut mode = calm_mode(4, mixed_tuning(2, 2, 100));
        let before = grades_from(&mode, 0);
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);

        mode.tick(
            &SearchlightCommand {
                restart: true,
                forced_grade: Some(Grade::Professional),
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(before, [Some(Grade::Novice), Some(Grade::Rookie)]);
        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.sim().enemy_count(), 2);
        assert_eq!(grades_from(&mode, 0), [Some(Grade::Professional); 2]);
    }

    #[test]
    fn clearing_the_force_spawns_the_mix_again() {
        let mut mode = calm_mode(1, mixed_tuning(3, 2, 100));
        clear_wave_with(&mut mode, &forcing(Some(Grade::Veteran)));
        let forced = grades_from(&mode, 3);
        for index in 3..6 {
            mode.sim_mut().kill_enemy(index);
        }

        mode.tick(&forcing(None), DT);

        assert_eq!(mode.wave(), 2);
        assert_eq!(mode.sim().enemy_count(), 8);
        assert_eq!(forced, [Some(Grade::Veteran); 3]);
        assert_eq!(
            grades_from(&mode, 6),
            [Some(Grade::Novice), Some(Grade::Rookie)],
            "the second group of a wave of rookie, rookie, novice, novice, experienced"
        );
    }

    #[test]
    fn a_wave_held_back_by_busy_markers_keeps_its_grades_in_order() {
        let mut mode = calm_mode(1, mixed_tuning(5, 2, 100));

        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        clear_wave(&mut mode);
        mode.sim_mut().kill_enemy(5);
        mode.tick(&idle(), DT);

        assert_eq!(mode.wave(), 2);
        assert_eq!(
            grades_from(&mode, 0),
            [
                Grade::Experienced,
                Grade::Novice,
                Grade::Rookie,
                Grade::Novice,
                Grade::Rookie,
                Grade::Experienced,
                Grade::Novice,
                Grade::Rookie,
                Grade::Rookie,
                Grade::Experienced,
                Grade::Novice,
                Grade::Rookie,
            ]
            .map(Some)
        );
    }

    #[test]
    fn a_restart_begins_the_mix_again_from_wave_one() {
        let mut mode = calm_mode(4, mixed_tuning(2, 2, 100));
        clear_wave(&mut mode);
        assert_eq!(mode.wave(), 2);
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);

        mode.tick(&restart(), DT);

        assert_eq!(mode.wave(), 1);
        assert_eq!(mode.sim().enemy_count(), 2);
        assert_eq!(
            grades_from(&mode, 0),
            [Some(Grade::Novice), Some(Grade::Rookie)]
        );
    }

    #[test]
    fn a_forced_wave_does_not_feed_the_next_waves_floor() {
        let mut mode = calm_mode(8, mixed_tuning(2, 2, 100));
        clear_wave_with(&mut mode, &forcing(Some(Grade::Professional)));
        let forced = grades_from(&mode, 2);

        clear_wave_with(&mut mode, &forcing(None));

        assert_eq!(forced, [Some(Grade::Professional); 4]);
        assert_eq!(mode.wave(), 3);
        assert_eq!(mode.sim().enemy_count(), 12);
        assert_eq!(
            grades_from(&mode, 6),
            [
                Grade::Experienced,
                Grade::Novice,
                Grade::Rookie,
                Grade::Experienced,
                Grade::Novice,
                Grade::Rookie,
            ]
            .map(Some)
        );
    }

    #[test]
    fn an_enemy_whose_marker_turns_out_blocked_keeps_its_grade() {
        let close = [Vec3::new(0.0, 0.0, 12.0), Vec3::new(0.4, 0.0, 12.0)];
        let arena = arena_with(&[], Vec3::ZERO, &close, &[Vec3::new(0.0, 0.0, 25.0)]);
        let mut mode = ArenaMode::new(arena, calm_config(), mixed_tuning(5, 2, 100));
        mode.sim_mut().kill_enemy(0);

        mode.tick(&idle(), DT);

        assert_eq!(mode.wave(), 1);
        assert_eq!(
            grades_from(&mode, 0),
            [
                Grade::Experienced,
                Grade::Novice,
                Grade::Rookie,
                Grade::Novice,
                Grade::Rookie,
            ]
            .map(Some),
            "the group of two that found its marker blocked came later with its own grades"
        );
    }

    #[test]
    fn the_feedback_of_the_sim_is_drained_through_the_mode() {
        let mut mode = calm_mode(1, tuning(1, 1, 100));
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);

        let feedback = mode.drain_feedback();

        assert!(
            feedback.contains(&Feedback::EnemyDied { target: 0 }),
            "{feedback:?}"
        );
        assert!(mode.drain_feedback().is_empty());
    }

    /// An arena whose enemy markers would fill a first wave of three.
    fn arena_with_enemy_markers() -> Arc<Arena> {
        arena_with(&[], Vec3::ZERO, &markers(3), &[Vec3::new(0.0, 0.0, 25.0)])
    }

    #[test]
    fn a_mode_without_waves_spawns_no_enemy_in_sixty_seconds() {
        let arena = arena_with_enemy_markers();
        let waves_mode = ArenaMode::new(arena.clone(), calm_config(), tuning(3, 1, 100));
        let mut mode = ArenaMode::without_waves(arena, calm_config());

        for _ in 0..3600 {
            mode.tick(&idle(), DT);
        }

        assert_eq!(
            waves_mode.sim().enemy_count(),
            3,
            "the fixture must be one where waves would spawn"
        );
        assert_eq!(mode.sim().enemy_count(), 0);
        assert_eq!(mode.sim().enemies_alive(), 0);
    }

    #[test]
    fn a_mode_without_waves_has_no_tally() {
        let mut mode = ArenaMode::without_waves(arena_with_enemy_markers(), calm_config());
        let at_start = mode.tally();

        mode.tick(&idle(), DT);

        assert_eq!(at_start, None);
        assert_eq!(mode.tally(), None);
    }

    /// A level that places no enemy spawn.
    fn arena_without_enemy_spawns() -> Arc<Arena> {
        arena_with(&[], Vec3::ZERO, &[], &[])
    }

    #[test]
    fn a_level_without_enemy_spawns_builds_no_waves() {
        let mut mode = ArenaMode::for_level(
            arena_without_enemy_spawns(),
            calm_config(),
            tuning(3, 1, 100),
        );

        mode.tick(&idle(), DT);

        assert!(!mode.has_waves());
        assert_eq!(mode.tally(), None);
        assert_eq!(mode.sim().enemy_count(), 0);
    }

    #[test]
    fn a_level_with_enemy_spawns_builds_waves_on_wave_one() {
        let mode =
            ArenaMode::for_level(arena_with_enemy_markers(), calm_config(), tuning(3, 1, 100));

        assert!(mode.has_waves());
        assert_eq!(mode.tally(), Some(Tally { wave: 1, score: 0 }));
        assert_eq!(mode.sim().enemy_count(), 3);
    }

    #[test]
    fn a_dead_player_restarts_a_level_with_enemy_spawns_on_wave_one_with_no_score() {
        let arena = arena_with_controls(
            &[],
            Vec3::ZERO,
            &markers(4),
            &[Vec3::new(0.0, 0.0, 25.0)],
            &[button()],
        );
        let mut mode = ArenaMode::for_level(arena, calm_config(), tuning(1, 1, 100));
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        mode.tick(&using(), DT);
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);
        let before = mode.tally();

        mode.tick(&restart(), DT);
        mode.tick(&idle(), DT);

        assert_eq!(
            before,
            Some(Tally {
                wave: 2,
                score: 100
            })
        );
        assert_eq!(mode.tally(), Some(Tally { wave: 1, score: 0 }));
        assert!(!mode.sim().player_body().is_dead());
    }

    #[test]
    fn a_dead_player_restarts_on_a_level_without_waves() {
        let mut mode = ArenaMode::for_level(
            arena_without_enemy_spawns(),
            calm_config(),
            tuning(3, 1, 100),
        );
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);
        let dead = mode.sim().player_body().is_dead();

        mode.tick(&restart(), DT);
        mode.tick(&idle(), DT);

        assert!(dead);
        assert!(!mode.sim().player_body().is_dead());
        assert_eq!(mode.tally(), None);
        assert_eq!(mode.sim().enemy_count(), 0);
    }

    use crate::test_support::{
        TEST_BOX_SIZE, ammo_box, empty_mag, full_ap_box, giving, with_actions, with_giveable_defs,
    };

    /// A mode whose one control, in front of the player, runs `action`; with `waves` the level
    /// also places an enemy marker.
    fn spawner_mode(action: ControlAction, waves: bool) -> ArenaMode {
        let enemies = if waves { markers(1) } else { Vec::new() };
        let arena = arena_with_controls(
            &[],
            Vec3::ZERO,
            &enemies,
            &[Vec3::new(0.0, 0.0, 25.0)],
            &[button()],
        );
        let arena = with_actions(arena, &[action]);
        let config = with_giveable_defs(calm_config());
        ArenaMode::for_level(arena, config, tuning(1, 1, 100))
    }

    fn carried(mode: &ArenaMode) -> Vec<Item> {
        mode.sim().loadout().inventory().to_vec()
    }

    #[test]
    fn using_each_spawner_adds_its_items_to_the_inventory() {
        let cases = [
            ("test_mag", Item::Magazine(empty_mag())),
            ("test_round", ammo_box("test_round", TEST_BOX_SIZE)),
            ("test_round_ap", full_ap_box()),
        ];

        for (item, expected) in cases {
            let mut mode = spawner_mode(giving(item, 1), true);
            mode.tick(&idle(), DT);
            let before = carried(&mode);

            mode.tick(&using(), DT);

            assert!(mode.has_waves(), "{item}: the level runs waves");
            assert!(
                before.is_empty(),
                "{item}: the player starts with an empty inventory"
            );
            assert_eq!(carried(&mode), [expected], "{item}");
        }
    }

    #[test]
    fn a_fourth_use_of_the_magazine_spawner_adds_a_fourth_magazine() {
        let mut mode = spawner_mode(giving("test_mag", 1), false);
        mode.tick(&idle(), DT);
        let mut counts = Vec::new();

        for _ in 0..4 {
            mode.tick(&using(), DT);
            counts.push(carried(&mode).len());
        }

        assert_eq!(counts, [1, 2, 3, 4]);
        assert_eq!(carried(&mode), vec![Item::Magazine(empty_mag()); 4]);
    }

    #[test]
    fn a_spawner_works_on_a_level_without_waves() {
        let mut mode = spawner_mode(giving("test_mag", 1), false);
        mode.tick(&idle(), DT);

        mode.tick(&using(), DT);

        assert!(!mode.has_waves());
        assert_eq!(mode.tally(), None);
        assert_eq!(carried(&mode), [Item::Magazine(empty_mag())]);
    }

    #[test]
    fn using_a_spawner_reports_what_it_gave() {
        let mut mode = spawner_mode(giving("test_round_ap", 2), true);
        mode.tick(&idle(), DT);
        mode.drain_feedback();

        mode.tick(&using(), DT);

        let given: Vec<Feedback> = mode
            .drain_feedback()
            .into_iter()
            .filter(|f| matches!(f, Feedback::Given { .. }))
            .collect();
        assert_eq!(
            given,
            [Feedback::Given {
                item: ItemId::new("test_round_ap"),
                count: std::num::NonZeroU32::new(2).expect("two"),
            }]
        );
        assert_eq!(carried(&mode), [full_ap_box(), full_ap_box()]);
    }

    /// How far a settled place or look may be from the one asked for.
    const CHECKPOINT_TOLERANCE: f32 = 0.01;

    /// A command that moves, turns and looks as given, and presses use when `used`.
    fn acting(forward: f32, right: f32, turn: (f32, f32), used: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward,
                right,
                yaw_delta: turn.0,
                pitch_delta: turn.1,
                ..moho_physics::CharacterCommand::default()
            },
            use_pressed: used,
            ..SearchlightCommand::default()
        }
    }

    /// A level without enemy spawns whose player stands at `spawn` facing +Z, with a save post
    /// 1 m ahead and a return post 1 m behind, both wide enough to be used from a step aside.
    fn checkpoint_mode(spawn: Vec3) -> ArenaMode {
        let save = (
            spawn + Vec3::new(-1.5, 0.0, 1.0),
            spawn + Vec3::new(1.5, 2.0, 1.4),
        );
        let back = (
            spawn + Vec3::new(-1.5, 0.0, -1.4),
            spawn + Vec3::new(1.5, 2.0, -1.0),
        );
        let arena = arena_with_controls(&[], spawn, &[], &[], &[save, back]);
        let arena = with_actions(
            arena,
            &[
                ControlAction::SaveCheckpoint,
                ControlAction::ReturnToCheckpoint,
            ],
        );
        ArenaMode::for_level(arena, calm_config(), tuning(1, 1, 100))
    }

    /// Where the player's feet stand.
    fn feet_now(mode: &ArenaMode) -> Vec3 {
        crate::sim::feet_of(mode.sim().character_body(), &mode.sim().player())
    }

    /// Turns the player to face the return post and steps toward it, still within its reach.
    fn face_the_return_post(mode: &mut ArenaMode, look: f32) {
        mode.tick(&acting(0.0, 0.0, (std::f32::consts::PI, look), false), DT);
        for _ in 0..3 {
            mode.tick(&acting(1.0, 0.0, (0.0, 0.0), false), DT);
        }
    }

    fn assert_feet_at(mode: &ArenaMode, wanted: Vec3) {
        let feet = feet_now(mode);
        assert!(
            feet.abs_diff_eq(wanted, CHECKPOINT_TOLERANCE),
            "the feet are at {feet:?}, wanted {wanted:?}"
        );
    }

    fn assert_look(mode: &ArenaMode, yaw: f32, pitch: f32) {
        let state = mode.sim().player();
        assert!(
            (state.yaw - yaw).abs() < CHECKPOINT_TOLERANCE
                && (state.pitch - pitch).abs() < CHECKPOINT_TOLERANCE,
            "the look is yaw {} pitch {}, wanted yaw {yaw} pitch {pitch}",
            state.yaw,
            state.pitch
        );
    }

    #[test]
    fn return_puts_the_player_at_the_saved_checkpoint_facing_its_way() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        mode.tick(&acting(0.0, 0.0, (0.0, 0.1), false), DT);
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let saved_feet = feet_now(&mode);
        face_the_return_post(&mut mode, -0.3);
        let away = (feet_now(&mode) - saved_feet).length();
        assert!(
            away > 0.05,
            "the player walked {away} m from the checkpoint"
        );
        assert!(
            mode.sim().player().yaw.abs() > 1.0,
            "the player turned around"
        );

        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        mode.tick(&idle(), DT);

        assert_feet_at(&mode, saved_feet);
        assert_look(&mode, 0.0, 0.1);
    }

    #[test]
    fn return_without_a_checkpoint_goes_to_the_player_spawn() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        mode.tick(&idle(), DT);
        face_the_return_post(&mut mode, -0.3);
        let away = (feet_now(&mode) - spawn).length();
        assert!(away > 0.05, "the player walked {away} m from the start");

        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        mode.tick(&idle(), DT);

        assert_feet_at(&mode, spawn);
        assert_look(&mode, 0.0, 0.0);
    }

    #[test]
    fn a_second_save_replaces_the_first() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let first = feet_now(&mode);
        for _ in 0..8 {
            mode.tick(&acting(0.0, 1.0, (0.0, 0.0), false), DT);
        }
        mode.tick(&acting(0.0, 0.0, (0.2, 0.15), false), DT);
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let second = feet_now(&mode);
        let second_yaw = mode.sim().player().yaw;
        assert!(
            (second - first).length() > 0.1,
            "the second save is {} m from the first",
            (second - first).length()
        );
        face_the_return_post(&mut mode, -0.3 - 0.15);

        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        mode.tick(&idle(), DT);

        assert_feet_at(&mode, second);
        assert_look(&mode, second_yaw, 0.15);
    }

    #[test]
    fn a_restart_keeps_the_saved_checkpoint() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        for _ in 0..8 {
            mode.tick(&acting(0.0, 1.0, (0.0, 0.0), false), DT);
        }
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let saved = feet_now(&mode);
        assert!(
            (saved - spawn).length() > 0.1,
            "the checkpoint is not at the start"
        );
        mode.sim_mut().kill_player();
        mode.tick(&idle(), DT);
        mode.tick(&restart(), DT);
        mode.tick(&idle(), DT);
        assert!(!mode.sim().player_body().is_dead());
        assert_feet_at(&mode, spawn);
        mode.tick(&acting(0.0, 0.0, (std::f32::consts::PI, 0.0), false), DT);

        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        mode.tick(&idle(), DT);

        assert_feet_at(&mode, saved);
    }

    #[test]
    fn return_leaves_the_player_still() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let saved = feet_now(&mode);
        face_the_return_post(&mut mode, 0.0);
        let running = mode.sim().player().velocity.length();
        assert!(running > 0.5, "the player moves at {running} m/s");

        mode.tick(&acting(1.0, 0.0, (0.0, 0.0), true), DT);
        mode.tick(&idle(), DT);
        let first = mode.sim().player();
        mode.tick(&idle(), DT);
        mode.tick(&idle(), DT);

        assert!(
            first.velocity.length() < 1e-3,
            "the returned player moves at {:?}",
            first.velocity
        );
        assert_feet_at(&mode, saved);
    }

    #[test]
    fn checkpoint_controls_work_without_waves() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        mode.tick(&acting(0.0, 1.0, (0.0, 0.0), false), DT);
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let saved = feet_now(&mode);
        face_the_return_post(&mut mode, 0.0);

        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        mode.tick(&idle(), DT);

        assert!(!mode.has_waves());
        assert_eq!(mode.tally(), None);
        assert_eq!(mode.sim().enemy_count(), 0);
        assert_feet_at(&mode, saved);
    }

    #[test]
    fn the_return_is_pending_from_its_use_until_the_tick_that_applies_it() {
        let spawn = Vec3::new(2.0, 0.0, -3.0);
        let mut mode = checkpoint_mode(spawn);
        let at_start = mode.return_pending();
        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let after_save = mode.return_pending();
        face_the_return_post(&mut mode, 0.0);
        let before_use = mode.return_pending();

        mode.tick(&acting(0.0, 0.0, (0.0, 0.0), true), DT);
        let after_use = mode.return_pending();
        mode.tick(&idle(), DT);
        let after_applied = mode.return_pending();

        assert_eq!(
            [at_start, after_save, before_use, after_use, after_applied],
            [false, false, false, true, false]
        );
    }
}
