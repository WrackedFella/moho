/// Save the current scene to `saves_dir/scene.bin`, creating the directory
/// if needed.
///
/// Writes nothing, and succeeds, while no world is loaded: an app still at the start
/// menu holds an empty grid that would overwrite the player's save.
pub fn auto_save_on_shutdown(
    app: &mut crate::App,
    clock: &moho_app::GameClock,
    saves_dir: &std::path::Path,
    lights: &[moho_render_api::LightDesc],
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(mut spec) = app.generation.last_spec.clone() else {
        tracing::debug!("No world loaded; autosave skipped");
        return Ok(());
    };
    tracing::info!("Auto-saving...");

    std::fs::create_dir_all(saves_dir)?;

    let save_path = saves_dir.join("scene.bin");
    let (yaw, pitch) = app.simulation.yaw_pitch();
    let camera_data = Some((app.simulation.position(), yaw, pitch));

    let scene_bytes =
        flagstone_game::scene_persistence::encode_to_bytes(&app.entities, camera_data, lights)?;
    spec.initial_time_of_day = clock.time_of_day();
    let block_records: Vec<crate::save::BlockRecord> = app
        .light_system
        .as_ref()
        .map(|ls| {
            ls.grid()
                .iter_block_data()
                .map(crate::save::BlockRecord::from_block_data)
                .collect()
        })
        .unwrap_or_default();
    crate::save::write_scene_with_metadata(&save_path, &scene_bytes, &spec, &block_records)?;
    tracing::info!(
        path = %save_path.display(),
        spec = ?spec.name,
        count = block_records.len(),
        "Auto-saved scene (envelope)"
    );

    Ok(())
}

/// How long a world goes between autosaves unless configured otherwise.
pub const DEFAULT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(120);

/// When the world is next due an autosave, counted in simulation ticks (ADR-0009).
///
/// Due once the world has been edited and a full interval has passed since the last
/// save, so an idle world is never rewritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutosaveSchedule {
    pub(crate) interval_ticks: u32,
    pub(crate) ticks_since_save: u32,
    pub(crate) edited: bool,
}

impl AutosaveSchedule {
    pub fn new(interval_ticks: u32) -> Self {
        Self {
            interval_ticks,
            ticks_since_save: 0,
            edited: false,
        }
    }

    /// A schedule that comes due after `interval` of simulation time.
    pub fn for_interval(interval: std::time::Duration) -> Self {
        let ticks = interval.as_millis() * u128::from(flagstone_game::TICK_HZ) / 1000;
        Self::new(u32::try_from(ticks).unwrap_or(u32::MAX))
    }

    /// One simulation tick has passed.
    pub fn tick(&mut self) {
        self.ticks_since_save = self.ticks_since_save.saturating_add(1);
    }

    /// The world changed since the last save.
    pub fn mark_edited(&mut self) {
        self.edited = true;
    }

    pub fn due(&self) -> bool {
        self.edited && self.ticks_since_save >= self.interval_ticks
    }

    /// The world was written: nothing is unsaved and the interval starts over.
    pub fn saved(&mut self) {
        self.ticks_since_save = 0;
        self.edited = false;
    }

    /// The write failed: the edit stays unsaved, and the next try is a full interval away.
    pub fn save_failed(&mut self) {
        self.ticks_since_save = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use crate::app::chunk_streamer::ChunkStreamer;
    use crate::app::scene_loader::load_scene;
    use crate::game_state::GameState;
    use flagstone_game::TICK_HZ;
    use flagstone_game::controller::CameraMode;
    use flagstone_game::scene_builders::{TerrainConfig, WorldSpec};
    use flagstone_voxel::{BlockChangeReason, BlockPos, StreamingConfig, WorldEvent};
    use glam::Vec3;
    use moho_app::{EventContext, FrameContext, Game, GameClock, HeadlessLoop, LoopConfig};
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn autosave_then_load_restores_actors_camera_time_and_blocks() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("not").join("yet").join("created");
        let mut saved = App::headless();
        saved.generation.last_spec = Some(WorldSpec::default());
        let sphere_center = glam::Vec3::new(1.0, 75.0, 2.0);
        saved
            .entities
            .actors
            .spawn_sphere(flagstone_game::actors::Sphere::new(
                sphere_center,
                0.5,
                flagstone_voxel::MaterialType::Lambertian {
                    albedo: glam::Vec3::ONE,
                },
            ));
        saved
            .simulation
            .set_position_yaw_pitch(glam::Vec3::new(3.5, 90.0, 3.5), 1.25, -0.5);
        let mut saved_clock = GameClock::default();
        saved_clock.reset_to(17.5);
        saved
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut()
            .mutator()
            .place(flagstone_voxel::BlockPos::new(3, 70, 3), 1, None);

        auto_save_on_shutdown(&mut saved, &saved_clock, &saves, &[]).expect("autosave");
        let mut loaded = App::headless();
        let mut loaded_clock = GameClock::default();
        crate::app::scene_loader::load_scene(
            &mut loaded,
            &mut loaded_clock,
            &saves.join("scene.bin"),
        )
        .expect("load");

        assert_eq!(loaded.game_state, GameState::Playing);
        let spheres = loaded.entities.actors.spheres();
        assert_eq!(spheres.len(), 1);
        assert_eq!(spheres[0].center, sphere_center);
        assert_eq!(loaded_clock.time_of_day(), 17.5);
        let pos = loaded.simulation.position();
        assert_eq!((pos.x, pos.z), (3.5, 3.5));
        assert_eq!(loaded.simulation.yaw_pitch(), (1.25, -0.5));
        let grid = loaded.light_system.as_ref().expect("light system").grid();
        assert_eq!(grid.get_height(3, 3), Some(70));
        assert!(loaded.chunk_streamer.is_some());
    }

    const SIZE_XZ: u32 = 256;
    const HOME_COLUMN: (i32, i32) = (2, 2);
    /// The player's x when away from home: chunk column 10, outside the unload radius of column 2.
    const AWAY_X: f32 = 170.5;
    const HOME_X: f32 = 40.5;

    fn tick_length() -> Duration {
        LoopConfig::new(TICK_HZ).tick_length()
    }

    fn set_interval(app: &mut App, interval: Duration) {
        app.autosave_interval = interval;
        app.autosave_schedule = AutosaveSchedule::for_interval(interval);
    }

    /// A playing app with a loaded world of terrain around chunk column 2, 2, saving into
    /// `temp`. The world is named after the directory, so no two tests share chunk files.
    fn loaded_world(temp: &Path) -> App {
        let saves = temp.join("saves");
        let name = temp
            .file_name()
            .and_then(|name| name.to_str())
            .expect("temp dir name")
            .to_owned();
        let mut app = App::headless();
        app.saves_dir = saves.clone();
        app.game_state = GameState::Playing;
        app.simulation.set_camera_mode(CameraMode::Isometric);
        app.generation.last_spec = Some(WorldSpec {
            name: name.clone(),
            size_xz: SIZE_XZ,
            ..WorldSpec::default()
        });
        let streamer = ChunkStreamer::new(
            TerrainConfig {
                world_size: SIZE_XZ,
                ..TerrainConfig::default()
            },
            StreamingConfig {
                load_radius_chunks: 1,
                unload_radius_chunks: 2,
                chunks_per_frame: 64,
            },
            name,
        )
        .with_saves_dir(&saves);
        let grid = app
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut();
        streamer.load_columns_now(grid, HOME_COLUMN, 1);
        let surface = grid.get_height(40, 40).expect("terrain at the player");
        app.simulation.set_position_yaw_pitch(
            Vec3::new(HOME_X, surface as f32 + 3.0, 40.5),
            0.0,
            0.0,
        );
        app.chunk_streamer = Some(streamer);
        app
    }

    /// The top block of the terrain at `x`, 40.
    fn surface_block(app: &App, x: i32) -> BlockPos {
        let grid = app.light_system.as_ref().expect("light system").grid();
        BlockPos::new(x, grid.get_height(x, 40).expect("terrain"), 40)
    }

    /// Mines `pos` as the player does: the block goes and the world announces it.
    fn mine(app: &mut App, pos: BlockPos) {
        let grid = app
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut();
        let old_material_id = grid.material_at(pos).expect("a block to mine");
        grid.mutator().remove(pos);
        app.event_bus.publish(WorldEvent::BlockRemoved {
            position: pos,
            old_material_id,
            reason: BlockChangeReason::Player,
        });
    }

    fn walk_to(app: &mut App, x: f32) {
        let y = app.simulation.position().y;
        app.simulation
            .set_position_yaw_pitch(Vec3::new(x, y, 40.5), 0.0, 0.0);
    }

    fn run_frame(app: &mut App, clock: &GameClock) -> bool {
        let mut ctx = FrameContext::new(tick_length(), clock, None, None);
        Game::frame(app, &mut ctx, 0.0);
        ctx.exit_requested()
    }

    /// `ticks` ticks, then one frame.
    fn play(app: &mut App, sim: &mut HeadlessLoop<App>, ticks: u32) {
        sim.step(app, ticks);
        run_frame(app, sim.clock());
    }

    fn close_window(app: &mut App) -> bool {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        Game::event(
            app,
            &mut ctx,
            moho_app::Event::Window(winit::event::WindowEvent::CloseRequested),
        );
        ctx.exit_requested()
    }

    fn headless_loop() -> HeadlessLoop<App> {
        HeadlessLoop::new(LoopConfig::new(TICK_HZ))
    }

    /// What a player who loads the save in `saves` finds at `positions`, once the streamer has
    /// brought in whatever columns the save left to it.
    fn materials_after_load(saves: &Path, positions: &[BlockPos]) -> Vec<Option<u32>> {
        let mut app = App::headless();
        app.saves_dir = saves.to_path_buf();
        load_scene(
            &mut app,
            &mut GameClock::default(),
            &saves.join("scene.bin"),
        )
        .expect("the save loads");
        let streamer = app.chunk_streamer.as_ref().expect("a loaded world streams");
        let grid = app
            .light_system
            .as_mut()
            .expect("a loaded world has a light system")
            .grid_mut();
        for pos in positions {
            streamer.load_columns_now(grid, (pos.x.div_euclid(16), pos.z.div_euclid(16)), 0);
        }
        positions.iter().map(|&pos| grid.material_at(pos)).collect()
    }

    /// Asserts the save in `saves` has `mined` gone and `kept` still there.
    fn assert_mined_is_gone_after_load(saves: &Path, mined: BlockPos, kept: BlockPos) {
        let found = materials_after_load(saves, &[mined, kept]);

        assert_eq!(found[0], None, "the mined block {mined} is back");
        assert!(found[1].is_some(), "the terrain at {kept} did not load");
    }

    fn mined_and_kept(app: &App) -> (BlockPos, BlockPos) {
        let mined = surface_block(app, 40);
        (mined, mined - BlockPos::Y)
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_closing() {
        let temp = tempfile::tempdir().expect("temp dir");
        let mut app = loaded_world(temp.path());
        let (mined, kept) = mined_and_kept(&app);
        mine(&mut app, mined);
        let mut sim = headless_loop();
        play(&mut app, &mut sim, 5);

        let exit = close_window(&mut app);

        assert!(exit);
        assert_mined_is_gone_after_load(&temp.path().join("saves"), mined, kept);
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_menu_exit() {
        let temp = tempfile::tempdir().expect("temp dir");
        let mut app = loaded_world(temp.path());
        let (mined, kept) = mined_and_kept(&app);
        mine(&mut app, mined);
        let mut sim = headless_loop();
        play(&mut app, &mut sim, 5);
        app.game_state = GameState::Paused;
        app.exit_requested = true;

        let exit = run_frame(&mut app, &GameClock::default());

        assert!(exit);
        assert_mined_is_gone_after_load(&temp.path().join("saves"), mined, kept);
    }

    #[test]
    fn mined_block_is_absent_after_walking_back_then_closing() {
        let temp = tempfile::tempdir().expect("temp dir");
        let mut app = loaded_world(temp.path());
        let (mined, kept) = mined_and_kept(&app);
        let mined_chunk = mined >> 4;
        mine(&mut app, mined);
        let mut sim = headless_loop();
        play(&mut app, &mut sim, 5);

        walk_to(&mut app, AWAY_X);
        play(&mut app, &mut sim, 1);
        let evicted = !app
            .light_system
            .as_ref()
            .expect("light system")
            .grid()
            .has_chunk(mined_chunk);
        walk_to(&mut app, HOME_X);
        play(&mut app, &mut sim, 1);
        let exit = close_window(&mut app);

        assert!(evicted, "the walk left the mined chunk's column");
        assert!(exit);
        assert_mined_is_gone_after_load(&temp.path().join("saves"), mined, kept);
    }

    #[test]
    fn mined_block_is_absent_after_staying_away_then_closing() {
        let temp = tempfile::tempdir().expect("temp dir");
        let mut app = loaded_world(temp.path());
        let (mined, kept) = mined_and_kept(&app);
        let mined_chunk = mined >> 4;
        mine(&mut app, mined);
        let mut sim = headless_loop();
        play(&mut app, &mut sim, 5);

        walk_to(&mut app, AWAY_X);
        play(&mut app, &mut sim, 1);
        let evicted = !app
            .light_system
            .as_ref()
            .expect("light system")
            .grid()
            .has_chunk(mined_chunk);
        let exit = close_window(&mut app);

        assert!(evicted, "the walk left the mined chunk's column");
        assert!(exit);
        assert_mined_is_gone_after_load(&temp.path().join("saves"), mined, kept);
    }

    /// A save made by a loaded world, as the bytes on disk.
    fn previous_save(saves: &Path) -> Vec<u8> {
        let mut previous = App::headless();
        previous.generation.last_spec = Some(WorldSpec::default());
        previous
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut()
            .mutator()
            .place(BlockPos::new(3, 70, 3), 1, None);
        auto_save_on_shutdown(&mut previous, &GameClock::default(), saves, &[])
            .expect("the previous save");
        std::fs::read(saves.join("scene.bin")).expect("the previous save is on disk")
    }

    /// An app that has loaded no world, as at the start menu.
    fn app_at_start_menu(saves: &Path) -> App {
        let mut app = App::headless();
        app.saves_dir = saves.to_path_buf();
        assert!(app.generation.last_spec.is_none());
        app
    }

    #[test]
    fn closing_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let before = previous_save(&saves);
        let mut app = app_at_start_menu(&saves);

        let exit = close_window(&mut app);

        assert!(exit);
        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(after == before, "closing from the menu rewrote the save");
    }

    #[test]
    fn menu_exit_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let before = previous_save(&saves);
        let mut app = app_at_start_menu(&saves);
        app.exit_requested = true;

        let exit = run_frame(&mut app, &GameClock::default());

        assert!(exit);
        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(after == before, "Exit in the menu rewrote the save");
    }

    #[test]
    fn main_menu_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let before = previous_save(&saves);
        let mut app = app_at_start_menu(&saves);
        app.main_menu_requested = true;

        let exit = run_frame(&mut app, &GameClock::default());

        assert!(!exit);
        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(after == before, "returning to the menu rewrote the save");
    }

    #[test]
    fn killed_session_keeps_every_edit_before_the_last_autosave() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = loaded_world(temp.path());
        set_interval(&mut app, Duration::from_secs(1));
        let first = surface_block(&app, 40);
        let second = surface_block(&app, 41);
        let kept = first - BlockPos::Y;
        let mut sim = headless_loop();

        mine(&mut app, first);
        play(&mut app, &mut sim, 70);
        assert!(
            saves.join("scene.bin").is_file(),
            "an interval passed with an edit, so a save exists"
        );
        mine(&mut app, second);
        play(&mut app, &mut sim, 30);
        let killed_early = materials_after_load(&saves, &[first, kept]);
        play(&mut app, &mut sim, 40);
        let killed_late = materials_after_load(&saves, &[first, second, kept]);
        drop(app);
        let after_kill = materials_after_load(&saves, &[first, second, kept]);

        assert_eq!(
            killed_early[0], None,
            "the first edit predates the autosave"
        );
        assert!(killed_early[1].is_some(), "the terrain loads");
        assert_eq!(killed_late[0], None, "the first edit is still gone");
        assert_eq!(
            killed_late[1], None,
            "the second edit is over one interval old"
        );
        assert_eq!(after_kill, killed_late, "dropping the app wrote nothing");
    }

    #[test]
    fn interval_of_30_seconds_saves_the_edit_after_30_seconds() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = loaded_world(temp.path());
        set_interval(&mut app, Duration::from_secs(30));
        let (mined, kept) = mined_and_kept(&app);
        let mut sim = headless_loop();
        mine(&mut app, mined);

        play(&mut app, &mut sim, 29 * TICK_HZ + 54);
        let saved_at_29_9_seconds = saves.join("scene.bin").exists();
        play(&mut app, &mut sim, 6);

        assert!(!saved_at_29_9_seconds, "saved before the interval passed");
        assert!(
            saves.join("scene.bin").is_file(),
            "no save after 30 seconds"
        );
        assert_mined_is_gone_after_load(&saves, mined, kept);
    }

    #[test]
    fn idle_world_is_not_autosaved() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = loaded_world(temp.path());
        set_interval(&mut app, Duration::from_secs(1));
        let mut sim = headless_loop();

        play(&mut app, &mut sim, 3 * TICK_HZ);

        assert!(!saves.exists(), "an unedited world was written");
    }

    #[test]
    fn autosave_defaults_to_every_two_minutes() {
        let app = App::headless();

        assert_eq!(app.autosave_interval, Duration::from_secs(120));
        assert_eq!(app.autosave_schedule.interval_ticks, 120 * TICK_HZ);
    }

    #[test]
    fn schedule_is_due_only_after_the_interval_and_an_edit() {
        let mut unedited = AutosaveSchedule::new(3);
        let mut edited = AutosaveSchedule::new(3);
        edited.mark_edited();

        for _ in 0..10 {
            unedited.tick();
        }
        edited.tick();
        edited.tick();
        let before_the_interval = edited.due();
        edited.tick();

        assert!(!unedited.due(), "nothing was edited");
        assert!(!before_the_interval, "two of three ticks have passed");
        assert!(edited.due(), "three ticks passed with an edit");
        let mut late_edit = AutosaveSchedule::new(3);
        for _ in 0..5 {
            late_edit.tick();
        }
        late_edit.mark_edited();
        assert!(late_edit.due(), "an edit after the interval is due at once");
    }

    #[test]
    fn zero_interval_is_due_at_once_but_only_once_edited() {
        let mut schedule = AutosaveSchedule::for_interval(Duration::ZERO);
        let idle_before_a_tick = schedule.due();
        schedule.tick();
        let idle_after_a_tick = schedule.due();
        schedule.mark_edited();

        assert!(!idle_before_a_tick, "an unedited world is not due");
        assert!(!idle_after_a_tick, "an unedited world is not due");
        assert!(schedule.due(), "an edit is due immediately");
    }

    #[test]
    fn schedule_resets_on_save() {
        let mut schedule = AutosaveSchedule::new(2);
        schedule.mark_edited();
        schedule.tick();
        schedule.tick();
        let due_before = schedule.due();

        schedule.saved();
        let due_after = schedule.due();
        schedule.tick();
        schedule.tick();
        let due_without_new_edit = schedule.due();
        schedule.mark_edited();
        let due_on_edit_alone = schedule.due();

        assert!(due_before);
        assert!(!due_after);
        assert!(!due_without_new_edit, "the save cleared the edit");
        assert!(due_on_edit_alone, "two ticks have passed since the save");
        let mut fresh = AutosaveSchedule::new(2);
        fresh.mark_edited();
        fresh.tick();
        fresh.saved();
        fresh.tick();
        assert!(!fresh.due(), "the save restarted the count");
    }

    #[test]
    fn schedule_failed_save_retries_next_interval() {
        let mut schedule = AutosaveSchedule::new(3);
        schedule.mark_edited();
        for _ in 0..3 {
            schedule.tick();
        }
        let due_before = schedule.due();

        schedule.save_failed();
        let due_at_once = schedule.due();
        schedule.tick();
        schedule.tick();
        let due_before_retry = schedule.due();
        schedule.tick();

        assert!(due_before);
        assert!(!due_at_once, "a failed save is not retried every frame");
        assert!(!due_before_retry, "two of three ticks since the failure");
        assert!(
            schedule.due(),
            "the edit is still unsaved a full interval on"
        );
    }
}
