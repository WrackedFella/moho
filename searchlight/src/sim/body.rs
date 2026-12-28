//! The player's held body: its model and clip playback, advanced and posed by the sim.

use std::sync::Arc;

use moho_level::anim::{Animator, Pose};
use moho_physics::CharacterBody;
use searchlight_rules::prelude::*;

use super::SearchlightSim;
use crate::tuning::LowStance;

/// The body the player holds the rifle with: its model and the clip playback the sim advances.
/// Simulation state (ADR-0039); a frame poses a clone of the animator and never writes back.
#[derive(Clone, Debug)]
pub(super) struct PlayerBody {
    pub(super) model: Arc<moho_level::Model>,
    pub(super) animator: Animator,
    /// The body of a low stance, held still at time 0 of its clip: present while the tick's
    /// [`SearchlightSim::drawn_posture`] is not standing. Nothing reads it back into the sim.
    low: Option<(Animator, &'static LowStance)>,
    /// The stride speeds of the model's gait clips, measured once.
    gaits: Gaits,
}

impl PlayerBody {
    /// `model` playing `rifle_idle` from its start, looping, its aim chain on the spine bones it
    /// has; `gaits` are the stride speeds measured on it.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    pub(super) fn new(model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        let animator = crate::fp_body::idle_animator(&model);
        Self {
            model,
            animator,
            low: None,
            gaits,
        }
    }
}

/// `body` as a target has it: targets are never asked to lie down, so they have no prone stature.
pub(super) fn standing_or_crouching_only(body: CharacterBody) -> CharacterBody {
    CharacterBody {
        prone: None,
        ..body
    }
}

impl SearchlightSim {
    /// This sim with the player holding the rifle in `model`, a rigged humanoid with the clips
    /// `rifle_idle` and `rifle_walk`, whose measured stride speeds are `gaits` (from
    /// [`crate::body::check`]). Without one the sim has no player pose. A restart keeps it.
    ///
    /// The body starts `rifle_idle` looping, its aim chain on the spine bones it has.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    #[must_use]
    pub fn with_player_body(mut self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        self.origin.0.player_model = Some(Arc::clone(&model));
        self.origin.0.player_gaits = Some(gaits);
        self.held_body = Some(PlayerBody::new(model, gaits));
        self
    }

    /// The player's body posed as of the last tick; `None` for a sim with no player body.
    pub fn player_pose(&self) -> Option<Pose> {
        self.held_body
            .as_ref()
            .map(|body| body.animator.pose(&body.model))
    }

    /// The player's low-stance body posed as of the last tick: `Some` from the first tick of a
    /// change to a low stance to the last tick of the change back, `None` otherwise and for a sim
    /// with no player body.
    pub fn player_low_pose(&self) -> Option<Pose> {
        self.held_body
            .as_ref()
            .and_then(|body| body.low.as_ref().map(|(low, _)| low.pose(&body.model)))
    }

    /// The player's low-stance playback state, which a frame clones to pose the low body; `None`
    /// while a standing body is drawn and for a sim with no player body.
    pub fn player_low_animator(&self) -> Option<&Animator> {
        self.held_body
            .as_ref()
            .and_then(|body| body.low.as_ref().map(|(low, _)| low))
    }

    /// The player's playback state, which a frame clones to pose the body; `None` for a sim with
    /// no player body.
    pub fn player_animator(&self) -> Option<&Animator> {
        self.held_body.as_ref().map(|body| &body.animator)
    }

    /// Advances the player body's clips by `dt`, before the tick's commands (the [`Animator`]
    /// tick order).
    pub(super) fn advance_player_body(&mut self, dt: f32) {
        if let Some(body) = &mut self.held_body {
            body.animator.advance(&body.model, dt);
        }
    }

    /// Plays the clip the player's ground speed calls for, switching only when it changes, and
    /// pitches the body with the view within its limit.
    pub(super) fn pose_player_body(&mut self) {
        let state = self.player();
        let tuning = self.held_body_tuning;
        let low_stance = self.low_stance();
        let Some(body) = &mut self.held_body else {
            return;
        };
        match (&body.low, low_stance) {
            (Some((_, built)), Some(want)) if *built == want => {}
            (_, Some(want)) => {
                body.low = Some((crate::fp_body::low_animator(&body.model, want), want));
            }
            (_, None) => body.low = None,
        }
        crate::fp_body::pose_from_state(
            &body.model,
            &mut body.animator,
            &state,
            &body.gaits,
            &tuning,
        );
    }

    /// When the player's held body walks and how far it pitches with the view.
    pub fn held_body_tuning(&self) -> &HeldBodyTuning {
        &self.held_body_tuning
    }
}
#[cfg(test)]
mod tests {
    use moho_physics::CharacterCommand;

    use super::super::test_fixtures::*;
    use super::super::*;
    use crate::test_support::{DT, arena_with, flat_floor, long_floor, test_config};

    fn held_sim() -> (SearchlightSim, Arc<moho_level::Model>) {
        let model = held_model();
        let sim = arena_sim(rifle_with(5), vec![]).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
        (sim, model)
    }

    fn base_time(sim: &SearchlightSim) -> f32 {
        sim.player_animator()
            .expect("the sim has a player body")
            .base()
            .time()
    }

    #[test]
    fn walking_switches_the_base_to_rifle_walk_and_stopping_back_to_idle() {
        let model = held_model();
        let mut config = test_config(rifle_with(5), vec![]);
        config.move_settings.max_speed = 2.0;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );

        sim.tick(&idle(), DT);

        let animator = sim.player_animator().expect("the sim has a player body");
        assert_eq!(base_clip(&sim, &model), "rifle_idle");
        assert_eq!(animator.base().playback(), moho_level::anim::Playback::Loop);

        let mut switched = false;
        for _ in 0..60 {
            sim.tick(&walk_forward(), DT);
            if base_clip(&sim, &model) == "rifle_walk" {
                switched = true;
                break;
            }
        }
        assert!(switched, "the base never switched to rifle_walk");
        hold(&mut sim, &walk_forward(), 30);
        assert_eq!(base_clip(&sim, &model), "rifle_walk");
        assert!(
            base_time(&sim) > 0.3,
            "the walk keeps playing and is not restarted every tick: {}",
            base_time(&sim)
        );

        hold(&mut sim, &idle(), 180);

        assert_eq!(base_clip(&sim, &model), "rifle_idle");
        let animator = sim.player_animator().expect("the sim has a player body");
        assert_eq!(animator.base().playback(), moho_level::anim::Playback::Loop);
    }

    /// The shipped paces: a jog of 6.0 m/s and a sprint of 8.0, on a floor long enough to run along.
    fn paced_config() -> SimConfig {
        let mut config = test_config(rifle_with(5), vec![]);
        config.move_settings.max_speed = crate::tuning::SHIPPED_JOG_SPEED;
        config.sprint_speed = crate::tuning::SHIPPED_SPRINT_SPEED;
        config.walk_speed = crate::tuning::SHIPPED_WALK_SPEED;
        config
    }

    fn paced_sim_with(model: Arc<moho_level::Model>) -> SearchlightSim {
        let gaits = crate::test_support::measured_gaits(&model);
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], paced_config())
            .with_player_body(model, gaits)
    }

    fn paced_sim() -> (SearchlightSim, Arc<moho_level::Model>) {
        let model = held_model();
        (paced_sim_with(Arc::clone(&model)), model)
    }

    fn sprint_forward() -> SearchlightCommand {
        SearchlightCommand {
            sprint: true,
            ..walk_forward()
        }
    }

    fn base_rate(sim: &SearchlightSim) -> f32 {
        sim.player_animator()
            .expect("the sim has a player body")
            .base()
            .speed()
    }

    /// Asserts the player moves at `speed` m/s on the ground, so a clip checked next belongs to it.
    fn assert_moving_at(sim: &SearchlightSim, speed: f32) {
        let now = ground_speed(sim);
        assert!(
            (now - speed).abs() < 0.05,
            "the player moves at {now} m/s, not {speed}"
        );
    }

    /// Asserts the body plays `clip` at the rate that matches the player's speed to the clip's
    /// measured stride.
    fn assert_plays_at_its_stride_rate(
        sim: &SearchlightSim,
        model: &moho_level::Model,
        clip: &str,
    ) {
        let stride = crate::body::stride_speed(model, clip)
            .unwrap_or_else(|| panic!("the placeholder body strides {clip}"));
        let wanted = ground_speed(sim) / stride;
        assert_eq!(base_clip(sim, model), clip);
        assert!(
            (base_rate(sim) - wanted).abs() < 0.01,
            "{clip} plays at {}, the speed over its stride is {wanted}",
            base_rate(sim)
        );
    }

    #[test]
    fn jogging_plays_rifle_jog_and_sprinting_rifle_run_each_at_its_stride_rate() {
        let (mut sim, model) = paced_sim();

        hold(&mut sim, &walk_forward(), 150);

        assert_moving_at(&sim, 6.0);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_jog");
        assert!((base_rate(&sim) - 1.0).abs() < 0.1, "{}", base_rate(&sim));

        hold(&mut sim, &sprint_forward(), 150);

        assert_moving_at(&sim, 8.0);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_run");
        assert!((base_rate(&sim) - 1.0).abs() < 0.1, "{}", base_rate(&sim));
    }

    #[test]
    fn leaning_mid_jog_drops_the_legs_to_the_slower_jog_clip() {
        let (mut sim, model) = paced_sim();
        hold(&mut sim, &walk_forward(), 150);
        assert_moving_at(&sim, 6.0);
        assert_eq!(base_clip(&sim, &model), "rifle_jog");

        hold(&mut sim, &walking(Some(LeanSide::Left)), 240);

        assert_moving_at(&sim, 3.0);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_jog_slow");
    }

    #[test]
    fn backing_up_at_the_backpedal_pace_plays_the_walk_at_its_stride_rate() {
        let (mut sim, model) = paced_sim();
        let backwards = SearchlightCommand {
            movement: CharacterCommand {
                forward: -1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        hold(&mut sim, &backwards, 150);

        assert_moving_at(&sim, crate::tuning::SHIPPED_WALK_SPEED);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_walk");
    }

    #[test]
    fn a_body_without_gait_clips_scales_the_walk_to_the_stretch_limit() {
        let model = Arc::new(crate::test_support::model_without_clip(
            crate::body::PLAYER_BODY,
            &["rifle_jog_slow", "rifle_jog", "rifle_run"],
        ));
        let mut sim = paced_sim_with(Arc::clone(&model));

        hold(&mut sim, &walk_forward(), 150);

        assert_moving_at(&sim, 6.0);
        assert_eq!(base_clip(&sim, &model), "rifle_walk");
        assert!(
            (base_rate(&sim) - 1.6).abs() < 1e-3,
            "the walk plays at {}, not the 1.6 stretch limit",
            base_rate(&sim)
        );
    }

    #[test]
    fn crossing_the_jog_edge_past_the_margin_and_back_inside_it_switches_clip_once() {
        let (mut sim, model) = paced_sim();
        let stride = |clip| crate::body::stride_speed(&model, clip).expect("a measured clip");
        let edge = (stride("rifle_jog_slow") * stride("rifle_jog")).sqrt();
        let margin = crate::tuning::SHIPPED_HELD_BODY.band_margin;
        let at = |speed: f32| SearchlightCommand {
            movement: CharacterCommand {
                forward: speed / crate::tuning::SHIPPED_JOG_SPEED,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        hold(&mut sim, &at(edge - 0.8), 120);
        assert_moving_at(&sim, edge - 0.8);
        assert_eq!(base_clip(&sim, &model), "rifle_jog_slow");
        let mut clips = vec![base_clip(&sim, &model)];
        let mut slowest_inside = f32::MAX;

        for (speed, ticks) in [(edge + margin + 0.25, 120), (edge + 0.02, 120)] {
            for _ in 0..ticks {
                sim.tick(&at(speed), DT);
                clips.push(base_clip(&sim, &model));
                if speed < edge + 0.1 {
                    slowest_inside = slowest_inside.min(ground_speed(&sim));
                }
            }
        }

        assert!(
            slowest_inside > edge - margin,
            "the speed fell to {slowest_inside}, out of the margin of {edge}"
        );
        assert_moving_at(&sim, edge + 0.02);
        clips.dedup();
        assert_eq!(clips, ["rifle_jog_slow", "rifle_jog"]);
    }

    #[test]
    fn each_character_plays_its_own_stride_table() {
        let player_model = held_model();
        let enemy_model = Arc::new(crate::test_support::model_with_clip_stretched(
            crate::body::BODY,
            "rifle_walk",
            1.9 / 1.5,
        ));
        let mut config = test_config(rifle_with(5), vec![]);
        config.move_settings.max_speed = 2.0;
        config.enemy.patrol_speed = 1.0;
        config.enemy.sight_range = 0.5;
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[Vec3::new(3.0, 0.0, 4.0)],
            &[Vec3::new(13.0, 0.0, 4.0)],
        );
        let mut sim = SearchlightSim::start(arena, config)
            .with_player_body(
                Arc::clone(&player_model),
                crate::test_support::measured_gaits(&player_model),
            )
            .with_enemy_body(
                Arc::clone(&enemy_model),
                crate::test_support::measured_gaits(&enemy_model),
            );

        hold(&mut sim, &walk_forward(), 120);

        let player_stride = crate::body::stride_speed(&player_model, "rifle_walk").expect("walk");
        let enemy_stride = crate::body::stride_speed(&enemy_model, "rifle_walk").expect("walk");
        assert!(
            (player_stride - enemy_stride).abs() > 0.3,
            "the bodies stride alike: {player_stride}, {enemy_stride}"
        );
        let enemy = sim.enemy_state(0).expect("the enemy lives").velocity;
        let enemy_speed = Vec2::new(enemy.x, enemy.z).length();
        assert!((enemy_speed - 2.0).abs() < 0.05, "{enemy_speed}");
        assert_moving_at(&sim, 2.0);
        let player_rate = base_rate(&sim);
        let enemy_rate = sim.enemy_animator(0).expect("an enemy body").base().speed();
        assert!(
            (player_rate - ground_speed(&sim) / player_stride).abs() < 0.01,
            "the player plays at {player_rate}, its stride calls for {}",
            ground_speed(&sim) / player_stride
        );
        assert!(
            (enemy_rate - enemy_speed / enemy_stride).abs() < 0.01,
            "the enemy plays at {enemy_rate}, its stride calls for {}",
            enemy_speed / enemy_stride
        );
    }

    #[test]
    fn two_sims_with_the_same_inputs_match_clip_and_rate_every_tick() {
        let (mut first, model) = paced_sim();
        let (mut second, _) = paced_sim();
        let script: Vec<SearchlightCommand> = (0..420)
            .map(|tick| match tick / 60 {
                0 => idle(),
                1 | 2 => walk_forward(),
                3 | 4 => walking(Some(LeanSide::Right)),
                5 => sprint_forward(),
                _ => idle(),
            })
            .collect();
        let mut clips = std::collections::BTreeSet::new();
        let mut rates = Vec::new();

        for (tick, command) in script.iter().enumerate() {
            first.tick(command, DT);
            second.tick(command, DT);

            let (clip, rate) = (base_clip(&first, &model), base_rate(&first));
            assert_eq!(clip, base_clip(&second, &model), "tick {tick}");
            assert_eq!(rate, base_rate(&second), "tick {tick}");
            clips.insert(clip);
            rates.push(rate);
        }

        assert!(
            clips.len() >= 4,
            "the run should show idle, a jog, a slower jog and a run: {clips:?}"
        );
        assert!(
            rates.iter().any(|rate| (rate - 1.0).abs() > 0.05),
            "the rate never left 1"
        );
    }

    #[test]
    fn a_clip_switched_on_a_tick_shows_its_first_pose_that_tick() {
        let (mut sim, model) = held_sim();
        sim.tick(&idle(), DT);

        let mut switch_time = None;
        for _ in 0..60 {
            sim.tick(&walk_forward(), DT);
            if base_clip(&sim, &model) == "rifle_walk" {
                switch_time = Some(base_time(&sim));
                break;
            }
        }

        assert_eq!(switch_time, Some(0.0));
    }

    #[test]
    fn a_dead_player_keeps_the_last_pose() {
        let (mut sim, _) = held_sim();
        hold(&mut sim, &walk_forward(), 20);
        let last = sim.player_pose().expect("a living player has a pose");
        sim.kill_player();
        assert!(sim.player_body().is_dead());

        for _ in 0..30 {
            sim.tick(&walk_forward(), DT);

            assert_eq!(sim.player_pose().as_ref(), Some(&last));
        }
    }

    #[test]
    fn looking_up_and_down_sets_the_aim_pitch_within_the_limit() {
        let limit = 45.0_f32.to_radians();
        let (mut sim, _) = held_sim();
        let looks = [
            (0.3, 0.3, 0.3),
            (0.3, 0.6, 0.6),
            (0.6, 1.2, limit),
            (-2.4, -1.2, -limit),
            (0.9, -0.3, -0.3),
        ];

        for (delta, view, body) in looks {
            sim.tick(&turning(0.0, delta), DT);

            let pitch = sim.player().pitch;
            let aim = sim
                .player_animator()
                .expect("the sim has a player body")
                .aim_pitch();
            assert!(
                (pitch - view).abs() < 1e-4,
                "the view is at {pitch}, not {view}"
            );
            assert!(
                (aim - body).abs() < 1e-4,
                "the view at {view} aims the body at {aim}, not {body}"
            );
        }
    }

    #[test]
    fn two_runs_of_the_same_inputs_give_equal_player_poses_every_tick() {
        let (mut first, _) = held_sim();
        let (mut second, _) = held_sim();
        let script: Vec<SearchlightCommand> = (0..240)
            .map(|tick| match tick / 60 {
                0 => walk_forward(),
                1 => SearchlightCommand {
                    lean: Some(LeanSide::Left),
                    ..turning(0.01, 0.01)
                },
                2 => SearchlightCommand {
                    lean: Some(LeanSide::Right),
                    ..walking(None)
                },
                _ => turning(-0.005, -0.012),
            })
            .collect();
        let mut poses = Vec::new();

        for command in &script {
            first.tick(command, DT);
            second.tick(command, DT);

            let a = first.player_pose().expect("the first sim has a body");
            let b = second.player_pose().expect("the second sim has a body");
            assert_eq!(a, b);
            poses.push(a);
        }

        assert!(
            poses.windows(2).any(|pair| pair[0] != pair[1]),
            "the pose never changed over the run"
        );
        assert_ne!(
            poses[0], poses[239],
            "walking, leaning and looking moves the body"
        );
    }

    #[test]
    fn two_runs_of_the_same_inputs_give_equal_low_poses_every_tick() {
        let model = held_model();
        let crouching_sim = || {
            SearchlightSim::new(long_floor(), Vec3::ZERO, &[], crouching_config()).with_player_body(
                Arc::clone(&model),
                crate::test_support::measured_gaits(&model),
            )
        };
        let (mut first, mut second) = (crouching_sim(), crouching_sim());
        // Stand, crouch, hold, move, rise, stand.
        let script: Vec<SearchlightCommand> = (0..260)
            .map(|tick| match tick {
                0..30 => idle(),
                30 => crouch_press(),
                31..90 => idle(),
                90..150 => walk_forward(),
                150 => crouch_press(),
                _ => idle(),
            })
            .collect();
        let mut seen = Vec::new();

        for (tick, command) in script.iter().enumerate() {
            first.tick(command, DT);
            second.tick(command, DT);

            let low = first.player_low_pose();
            assert_eq!(low, second.player_low_pose(), "tick {tick}");
            assert_eq!(
                low.is_some(),
                first.drawn_posture() != Posture::Standing,
                "tick {tick}: the low pose is there while a low stance is drawn"
            );
            seen.push(low);
        }

        assert!(seen[0].is_none(), "standing has no low pose");
        assert!(
            seen[30].is_some(),
            "the first tick of the crouch has a low pose"
        );
        assert!(seen[149].is_some(), "moving crouched keeps the low pose");
        assert!(
            seen[150].is_some(),
            "the first tick of the rise still has the low pose"
        );
        assert!(
            seen.last().is_some_and(Option::is_none),
            "standing again has none"
        );
        let held: Vec<_> = seen.iter().flatten().collect();
        assert!(
            held.windows(2).all(|pair| pair[0] == pair[1]),
            "the low pose is held still: no tick, walking included, moves it"
        );
    }

    #[test]
    fn a_crouched_low_pose_does_not_drift_over_six_hundred_ticks() {
        let model = held_model();
        let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], crouching_config())
            .with_player_body(
                Arc::clone(&model),
                crate::test_support::measured_gaits(&model),
            );
        hold(&mut sim, &idle(), 30);
        sim.tick(&crouch_press(), DT);
        let at_tick_30 = sim.player_low_pose().expect("the crouch has a low pose");
        let rifle_time = base_time(&sim);

        hold(&mut sim, &idle(), 600);

        assert_ne!(
            base_time(&sim),
            rifle_time,
            "the rifle's clip played on through the run"
        );
        assert_eq!(sim.player_low_pose(), Some(at_tick_30));
    }

    #[test]
    fn a_sim_without_a_player_body_has_no_pose() {
        let mut sim = arena_sim(rifle_with(5), vec![]);

        sim.tick(&idle(), DT);
        hold(&mut sim, &walk_forward(), 10);

        assert!(sim.player_pose().is_none());
        assert!(sim.player_animator().is_none());
    }

    #[test]
    fn a_restarted_sim_poses_the_player_like_a_fresh_one() {
        let (mut restarted, _) = held_sim();
        let (mut fresh, _) = held_sim();
        hold(&mut restarted, &walk_forward(), 40);
        hold(&mut restarted, &turning(0.3, 0.4), 5);
        restarted.kill_player();
        let restart = SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        };
        restarted.tick(&restart, DT);
        assert!(!restarted.player_body().is_dead());
        assert_eq!(restarted.player_pose(), fresh.player_pose());
        let script: Vec<SearchlightCommand> = (0..90)
            .map(|tick| match tick / 30 {
                0 => walk_forward(),
                1 => turning(0.01, 0.02),
                _ => idle(),
            })
            .collect();

        for (tick, command) in script.iter().enumerate() {
            restarted.tick(command, DT);
            fresh.tick(command, DT);

            assert_eq!(
                restarted.player_pose(),
                fresh.player_pose(),
                "tick {tick} after the restart"
            );
        }
        assert_eq!(restarted.player_animator(), fresh.player_animator());
    }
}

#[cfg(test)]
mod dummy_pose_tests {

    use super::super::*;
    use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_hit, test_config};

    #[test]
    fn a_dummy_still_takes_hits_where_it_stood_after_many_ticks() {
        let torso = SurfaceTag::Part {
            target: 0,
            part: BodyPart::Torso,
        };
        let volume = dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == torso.into())
            .expect("a torso volume");
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, volume.offset.y);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );
        for _ in 0..600 {
            sim.tick(&SearchlightCommand::default(), DT);
        }

        run_until_hit(
            &mut sim,
            &SearchlightCommand {
                fire: true,
                ..SearchlightCommand::default()
            },
        );

        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 70);
    }
}
