//! audio

use super::{AudioSystem, CalloutKind, Feedback, Path, PathBuf, SearchlightGame, Stage};

pub(super) const SHOT_VOLUME: f32 = 0.8;

/// The sound file each kind of callout plays, where one is set.
#[derive(Debug, Default)]
pub(super) struct CalloutSounds {
    leader_down: Option<PathBuf>,
}

impl CalloutSounds {
    fn set(&mut self, kind: CalloutKind, path: &Path) {
        match kind {
            CalloutKind::LeaderDown => self.leader_down = Some(path.to_owned()),
        }
    }

    fn path(&self, kind: CalloutKind) -> Option<&Path> {
        match kind {
            CalloutKind::LeaderDown => self.leader_down.as_deref(),
        }
    }
}

impl Stage {
    /// The rifle sound for a shot: the player's own from no position, an enemy's from where
    /// it fired. `None` for any other feedback or when no shot file is configured.
    pub(super) fn shot_sound(&self, feedback: &Feedback) -> Option<moho_audio::AudioSource> {
        let path = self.shot_sound.as_ref()?;
        let source = moho_audio::AudioSource::new(path).with_volume(SHOT_VOLUME);
        match feedback {
            Feedback::Fired => Some(source),
            Feedback::EnemyFired { from, .. } => Some(source.with_position(from.to_array())),
            _ => None,
        }
    }

    /// The sound for a callout, positioned at the caller; `None` for any other feedback or when
    /// no file is set for its kind.
    pub(super) fn callout_sound(&self, feedback: &Feedback) -> Option<moho_audio::AudioSource> {
        let Feedback::Callout { kind, from } = feedback else {
            return None;
        };
        let path = self.callout_sounds.path(*kind)?;
        Some(
            moho_audio::AudioSource::new(path)
                .with_volume(SHOT_VOLUME)
                .with_position(from.to_array()),
        )
    }

    pub(super) fn play_callout(&self, feedback: &Feedback, audio: Option<&mut AudioSystem>) {
        let (Some(audio), Some(source)) = (audio, self.callout_sound(feedback)) else {
            return;
        };
        if let Err(error) = audio.play_audio_source(&source) {
            tracing::warn!(%error, path = source.path(), "callout could not be played");
        }
    }

    pub(super) fn play_shot(&self, feedback: &Feedback, audio: Option<&mut AudioSystem>) {
        let (Some(audio), Some(source)) = (audio, self.shot_sound(feedback)) else {
            return;
        };
        if let Err(error) = audio.play_audio_source(&source) {
            tracing::warn!(%error, path = source.path(), "rifle shot could not be played");
        }
    }
}

impl SearchlightGame {
    /// Plays the sound file at `path` for every shot fired.
    #[must_use]
    pub fn with_shot_sound(mut self, path: &Path) -> Self {
        self.stage.shot_sound = Some(path.to_owned());
        self
    }

    /// Plays the sound file at `path` for every callout of `kind`, from the caller's position.
    #[must_use]
    pub fn with_callout_sound(mut self, kind: CalloutKind, path: &Path) -> Self {
        self.stage.callout_sounds.set(kind, path);
        self
    }

    #[cfg(test)]
    pub(super) fn frame_listener(&self) -> moho_audio::Listener {
        self.listener
    }
}

#[cfg(test)]
mod tests {

    use glam::Vec3;
    use moho_app::GameClock;
    use moho_core::prefs::Prefs;

    use super::*;
    use crate::game::test_fixtures::*;
    use crate::game::*;

    use crate::sim::Feedback;

    fn shot_file() -> &'static Path {
        Path::new("rifle.wav")
    }

    fn enemy_shot_from(from: Vec3) -> Feedback {
        Feedback::EnemyFired { target: 0, from }
    }

    #[test]
    fn an_enemy_shot_is_louder_in_the_ear_on_its_side() {
        let mut game = game().with_shot_sound(shot_file());
        let mut renderer = SettingsRenderer::default();
        let view = draw_frame(&mut game, &mut renderer);
        let eye = moho_audio::Listener::from_view(view);
        let listener = game.frame_listener();

        for (side, louder_right) in [(1.0, true), (-1.0, false)] {
            let from = eye.position + eye.right() * (10.0 * side);
            let source = game
                .stage
                .shot_sound(&enemy_shot_from(from))
                .expect("an enemy shot with a shot file has a sound");
            let at = Vec3::from(source.position().expect("an enemy shot is positioned"));

            let pan = moho_audio::spatial::stereo_pan(&listener, at);

            assert_eq!(pan.right > pan.left, louder_right, "side {side}: {pan:?}");
            assert_ne!(pan.right, pan.left, "side {side}: {pan:?}");
        }
    }

    #[test]
    fn a_far_enemy_shot_plays_quieter_than_a_near_one() {
        let mut stage = Stage::new();
        stage.shot_sound = Some(shot_file().to_owned());
        let listener = moho_audio::Listener::default();
        let heard = |distance: f32| {
            let source = stage
                .shot_sound(&enemy_shot_from(Vec3::new(0.0, 0.0, -distance)))
                .expect("an enemy shot with a shot file has a sound");
            let at = Vec3::from(source.position().expect("an enemy shot is positioned"));
            let gain = moho_audio::spatial::distance_gain(listener.position.distance(at))
                .expect("within audible range");
            source.volume() * gain
        };

        let near = heard(5.0);
        let far = heard(40.0);

        assert!(far < near, "far {far}, near {near}");
        assert!(far > 0.0, "far {far}");
    }

    #[test]
    fn the_players_own_shot_plays_from_no_position() {
        let mut stage = Stage::new();
        stage.shot_sound = Some(shot_file().to_owned());

        let source = stage
            .shot_sound(&Feedback::Fired)
            .expect("the player's shot has a sound");

        assert_eq!(source.position(), None);
        assert_eq!(source.volume(), SHOT_VOLUME);
        assert_eq!(*source.category(), moho_audio::AudioCategory::SoundEffect);
        assert_eq!(source.path(), shot_file().to_string_lossy());
    }

    #[test]
    fn the_listener_is_the_eye_the_frame_draws() {
        let mut game = game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let lean_left = SearchlightCommand {
            lean: Some(LeanSide::Left),
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &lean_left);
        tick_with(&mut game, &mut clock, &lean_left);
        let mut renderer = SettingsRenderer::default();

        let view = draw_frame(&mut game, &mut renderer);

        let standing = game.sim().player().eye_position();
        let listener = game.frame_listener();
        assert_eq!(listener, moho_audio::Listener::from_view(view));
        assert!(
            listener.position.distance(standing) > 0.01,
            "the lean moved the eye off {standing:?}: {listener:?}"
        );
    }

    #[test]
    fn no_shot_file_plays_no_shot_sound() {
        let stage = Stage::new();

        let own = stage.shot_sound(&Feedback::Fired);
        let enemy = stage.shot_sound(&enemy_shot_from(Vec3::new(0.0, 0.0, 10.0)));

        assert!(own.is_none(), "{own:?}");
        assert!(enemy.is_none(), "{enemy:?}");
    }

    fn leader_down_at(from: Vec3) -> Feedback {
        Feedback::Callout {
            kind: CalloutKind::LeaderDown,
            from,
        }
    }

    #[test]
    fn a_callout_plays_positioned_at_its_caller() {
        let game = game().with_callout_sound(CalloutKind::LeaderDown, Path::new("leader_down.wav"));
        let from = Vec3::new(3.0, 1.6, -7.5);

        let source = game
            .stage
            .callout_sound(&leader_down_at(from))
            .expect("a callout with a file set has a sound");

        assert_eq!(source.position(), Some(from.to_array()));
        assert_eq!(source.path(), "leader_down.wav");
        assert_eq!(*source.category(), moho_audio::AudioCategory::SoundEffect);
        assert!(source.volume() > 0.0, "{}", source.volume());
    }

    #[test]
    fn no_callout_file_plays_no_callout_sound() {
        let stage = Stage::new();

        let sound = stage.callout_sound(&leader_down_at(Vec3::ZERO));

        assert!(sound.is_none(), "{sound:?}");
    }

    #[test]
    fn only_callouts_have_a_callout_sound() {
        let game = game().with_callout_sound(CalloutKind::LeaderDown, Path::new("leader_down.wav"));

        for feedback in [
            Feedback::Fired,
            Feedback::Dry,
            enemy_shot_from(Vec3::new(0.0, 0.0, 10.0)),
        ] {
            let sound = game.stage.callout_sound(&feedback);

            assert!(sound.is_none(), "{feedback:?}: {sound:?}");
        }
    }

    #[test]
    fn a_callout_is_not_a_shot() {
        let mut game =
            game().with_callout_sound(CalloutKind::LeaderDown, Path::new("leader_down.wav"));
        game.stage.shot_sound = Some(shot_file().to_owned());

        let as_a_shot = game.stage.shot_sound(&leader_down_at(Vec3::ZERO));

        assert!(as_a_shot.is_none(), "{as_a_shot:?}");
    }

    #[test]
    fn only_shots_have_a_shot_sound() {
        let mut stage = Stage::new();
        stage.shot_sound = Some(shot_file().to_owned());
        let hit = Feedback::Hit {
            target: 0,
            part: searchlight_rules::BodyPart::Head,
            report: searchlight_rules::Body::new(searchlight_rules::BodyProfile {
                max_health: 10,
                head_status: 10,
                arm_status: 10,
                leg_status: 10,
            })
            .hit(searchlight_rules::BodyPart::Head, 1),
            point: Vec3::ZERO,
        };
        let impact = Feedback::Impact {
            point: Vec3::ZERO,
            normal: Vec3::Y,
        };

        for feedback in [Feedback::Dry, hit, impact] {
            let sound = stage.shot_sound(&feedback);

            assert!(sound.is_none(), "{feedback:?}: {sound:?}");
        }
    }

    /// `Game::init` needs a window, so this drives the Auto-exposure step it runs.
    #[test]
    fn init_applies_the_saved_auto_exposure() {
        for on in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut prefs = Prefs::default();
            prefs.set_auto_exposure(on);
            let settings = DebugSettings::new(prefs, dir.path().join("searchlight.ini"));
            let game = game().with_debug_settings(settings);
            let mut renderer = SettingsRenderer::default();

            game.apply_saved_auto_exposure(&mut renderer);

            assert_eq!(renderer.auto_exposure, vec![on]);
        }
    }

    /// `Game::init` needs a window, so this drives the Mirrors step it runs.
    #[test]
    fn init_applies_the_saved_mirror_quality() {
        for quality in [0, 1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let mut prefs = Prefs::default();
            prefs.set_mirror_quality(quality);
            let settings = DebugSettings::new(prefs, dir.path().join("searchlight.ini"));
            let game = game().with_debug_settings(settings);
            let mut renderer = SettingsRenderer::default();

            game.apply_saved_mirror_quality(&mut renderer);

            assert_eq!(renderer.mirror, vec![quality as u8], "saved {quality}");
        }
    }

    #[test]
    fn the_mirror_quality_console_command_applies_on_the_next_frame_and_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("searchlight.ini");
        let mut game =
            game().with_debug_settings(DebugSettings::new(Prefs::default(), path.clone()));
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        game.stage
            .shell
            .lock()
            .unwrap()
            .console_mut()
            .submit("r_mirror_quality 1");
        let mut renderer = SettingsRenderer::default();

        {
            let backend: &mut dyn RendererBackend = &mut renderer;
            let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);
            game.frame(&mut ctx, 0.0);
        }

        assert_eq!(renderer.mirror, vec![1]);
        let kept = game.debug_settings.as_ref().expect("settings kept");
        assert_eq!(kept.prefs().mirror_quality(), 2, "session-only");
        assert!(!path.exists(), "nothing was written");
    }

    /// `Game::init` needs a window, so this drives the Bloom step it runs.
    #[test]
    fn init_applies_the_saved_bloom() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_bloom(1);
        let settings = DebugSettings::new(prefs, dir.path().join("searchlight.ini"));
        let game = game().with_debug_settings(settings);
        let mut renderer = SettingsRenderer::default();

        game.apply_saved_bloom(&mut renderer);

        assert_eq!(renderer.bloom, vec![1]);
    }

    /// `Game::init` needs a window, so this drives the Reflections step it runs.
    #[test]
    fn init_applies_the_saved_reflections() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_reflections(1);
        let settings = DebugSettings::new(prefs, dir.path().join("searchlight.ini"));
        let game = game().with_debug_settings(settings);
        let mut renderer = SettingsRenderer::default();

        game.apply_saved_reflections(&mut renderer);

        assert_eq!(renderer.reflections, vec![1]);
    }

    /// `Game::init` needs a window, so this drives the brightness step it runs.
    #[test]
    fn init_applies_the_saved_brightness() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_brightness(1.5);
        let settings = DebugSettings::new(prefs, dir.path().join("searchlight.ini"));
        let game = game().with_debug_settings(settings);
        let mut renderer = SettingsRenderer::default();

        game.apply_saved_brightness(&mut renderer);

        assert_eq!(renderer.brightness, vec![1.5]);
    }

    #[test]
    fn a_failed_save_keeps_god_mode_for_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "a file, not a directory").unwrap();
        let settings = DebugSettings::new(Prefs::default(), blocker.join("searchlight.ini"));
        let mut game = game().with_debug_settings(settings);

        let on = tgm_tick(&mut game, "tgm 1");
        let later = game.command().god_mode;
        let off = tgm_tick(&mut game, "tgm");

        assert!(on && later);
        assert!(!off);
    }

    #[test]
    fn a_failed_head_bob_save_keeps_the_value_for_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "a file, not a directory").unwrap();
        let settings = DebugSettings::new(Prefs::default(), blocker.join("searchlight.ini"));
        let mut game = game().with_debug_settings(settings);

        type_into_console(&game, "head_bob 15");
        game.command();

        assert_eq!(game.head_bob, head_bob_level(15));
    }

    #[test]
    fn a_failed_bindings_save_keeps_the_rebinding_live_for_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "a file, not a directory").unwrap();
        let settings = DebugSettings::new(Prefs::default(), blocker.join("searchlight.ini"));
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert!(reload_on_t, "T reloads although the save failed");
        assert!(!reload_on_r, "R no longer reloads");
    }
}
