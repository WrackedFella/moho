/// When an edited world is next due a save, counted in simulation ticks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutosaveSchedule {
    pub interval_ticks: u64,
    pub ticks_since_save: u64,
    pub edited: bool,
}

impl AutosaveSchedule {
    /// One tick of play passes.
    pub fn tick(&mut self) {
        self.ticks_since_save = self.ticks_since_save.saturating_add(1);
    }

    /// The world changed since the last save.
    pub fn mark_edited(&mut self) {
        self.edited = true;
    }

    /// Whether the world is edited and a full interval has passed since the last save.
    pub fn due(&self) -> bool {
        self.edited && self.ticks_since_save >= self.interval_ticks
    }

    /// A save succeeded: nothing is waiting to be saved.
    pub fn saved(&mut self) {
        self.ticks_since_save = 0;
        self.edited = false;
    }

    /// A different world is now loaded: the old world's edits and elapsed time do not carry
    /// over. The interval stays.
    pub fn reset(&mut self) {
        self.ticks_since_save = 0;
        self.edited = false;
    }

    /// A save failed: wait a full interval before trying again, keeping the edit.
    pub fn save_failed(&mut self) {
        self.ticks_since_save = 0;
    }
}

/// The ticks that make up `interval` at the simulation's tick rate (ADR-0009).
pub fn interval_ticks(interval: std::time::Duration) -> u64 {
    (interval.as_secs_f64() * f64::from(flagstone_game::TICK_HZ)).round() as u64
}

/// Save the current scene to `saves_dir/scene.bin`, creating the directory
/// if needed. Writes nothing and succeeds when no world is loaded, so a session that
/// never left the start menu cannot overwrite an earlier save.
pub fn auto_save_on_shutdown(
    app: &mut crate::App,
    clock: &moho_app::GameClock,
    saves_dir: &std::path::Path,
    lights: &[moho_render_api::LightDesc],
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(mut spec) = app.generation.last_spec.clone() else {
        tracing::info!("No world is loaded; nothing to auto-save");
        return Ok(());
    };
    let started = std::time::Instant::now();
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
        duration_ms = started.elapsed().as_millis() as u64,
        "Auto-saved scene (envelope)"
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use crate::game_state::GameState;
    use flagstone_game::TICK_HZ;
    use flagstone_game::scene_builders::{TerrainConfig, WorldSpec};
    use flagstone_voxel::{BlockChangeReason, BlockPos, StreamingConfig, WorldEvent};
    use moho_app::{EventContext, FrameContext, Game, GameClock, HeadlessLoop, LoopConfig};
    use std::path::Path;
    use std::time::Duration;
    use winit::event::WindowEvent;

    const WORLD_SIZE: u32 = 256;

    fn tick_length() -> Duration {
        LoopConfig::new(TICK_HZ).tick_length()
    }

    /// Removes the chunk folder that eviction writes under the working directory's `saves/`.
    struct CwdChunkFiles(String);

    impl Drop for CwdChunkFiles {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(Path::new("saves").join(&self.0));
            let _ = std::fs::remove_dir("saves");
        }
    }

    fn streamer(world: &str, saves: &Path) -> crate::app::chunk_streamer::ChunkStreamer {
        crate::app::chunk_streamer::ChunkStreamer::new(
            TerrainConfig {
                world_size: WORLD_SIZE,
                ..TerrainConfig::default()
            },
            StreamingConfig {
                load_radius_chunks: 0,
                unload_radius_chunks: 1,
                chunks_per_frame: 4,
            },
            world,
            saves,
        )
    }

    /// A playing app on a loaded world: column (0, 0) is in the grid, the world is named
    /// `world`, and its saves go to `saves`.
    fn world_app(saves: &Path, world: &str) -> App {
        let mut app = App::headless();
        app.game_state = GameState::Playing;
        app.saves_dir = saves.to_path_buf();
        app.generation.last_spec = Some(WorldSpec {
            name: world.to_string(),
            size_xz: WORLD_SIZE,
            ..WorldSpec::default()
        });
        app.simulation
            .set_position_yaw_pitch(glam::Vec3::new(8.5, 100.0, 8.5), 0.0, 0.0);
        let streamer = streamer(world, saves);
        streamer.load_columns_now(grid_of(&mut app), (0, 0), 0);
        app.chunk_streamer = Some(streamer);
        app
    }

    fn grid_of(app: &mut App) -> &mut flagstone_voxel::VoxelGrid {
        app.light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut()
    }

    /// The highest block of the column at `(x, z)`.
    fn surface_block(app: &mut App, x: i32, z: i32) -> BlockPos {
        let height = grid_of(app)
            .get_height(x, z)
            .expect("the column has terrain");
        BlockPos::new(x, height, z)
    }

    /// Mines `pos` the way the player does: the grid changes, then the world event is published.
    fn mine(app: &mut App, pos: BlockPos) {
        assert!(
            grid_of(app).is_solid_at(pos),
            "{pos} is solid before it is mined"
        );
        let old_material_id = grid_of(app)
            .material_at(pos)
            .expect("a solid block has a material");
        assert!(grid_of(app).mutator().remove(pos));
        app.event_bus.publish(WorldEvent::BlockRemoved {
            position: pos,
            old_material_id,
            reason: BlockChangeReason::Player,
        });
    }

    fn walk_to(app: &mut App, x: f32, z: f32) {
        app.simulation
            .set_position_yaw_pitch(glam::Vec3::new(x, 100.0, z), 0.0, 0.0);
        let player = app.simulation.position();
        let grid = app.light_system.as_mut().expect("light system").grid_mut();
        app.chunk_streamer
            .as_mut()
            .expect("a loaded world streams")
            .update(grid, player);
    }

    fn close_window(app: &mut App) {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        Game::event(
            app,
            &mut ctx,
            moho_app::Event::Window(WindowEvent::CloseRequested),
        );
        assert!(ctx.exit_requested());
    }

    fn choose_exit_in_the_menu(app: &mut App) {
        app.game_state = GameState::Menu;
        app.exit_requested = true;
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(tick_length(), &clock, None, None);
        Game::frame(app, &mut ctx, 0.5);
        assert!(ctx.exit_requested());
    }

    /// Loads the save in `saves` into a fresh app and reports whether `pos` is solid once the
    /// streamer has filled in its column.
    fn solid_after_loading(saves: &Path, pos: BlockPos) -> bool {
        let mut loaded = App::headless();
        loaded.saves_dir = saves.to_path_buf();
        let mut clock = GameClock::default();
        crate::app::scene_loader::load_scene(&mut loaded, &mut clock, &saves.join("scene.bin"))
            .expect("the save loads");
        let column = (pos.x.div_euclid(16), pos.z.div_euclid(16));
        let grid = loaded
            .light_system
            .as_mut()
            .expect("light system")
            .grid_mut();
        loaded
            .chunk_streamer
            .as_ref()
            .expect("a loaded world streams")
            .load_columns_now(grid, column, 0);
        grid.is_solid_at(pos)
    }

    /// Runs `ticks` simulation ticks, each followed by a frame.
    fn play(sim: &mut HeadlessLoop<App>, app: &mut App, ticks: u32) {
        let mut ran = 0;
        while ran < ticks {
            ran += sim.advance(app, tick_length());
        }
        assert_eq!(ran, ticks, "frames deliver exactly the requested ticks");
    }

    fn ticks_for(seconds: u32) -> u32 {
        seconds * TICK_HZ
    }

    #[derive(Clone, Copy)]
    enum Movement {
        StaysNear,
        WalksOutAndBack,
        WalksOutAndStaysAway,
    }

    #[derive(Clone, Copy)]
    enum Exit {
        ClosingTheWindow,
        ExitInTheMenu,
    }

    fn mined_block_survives(world: &str, movement: Movement, exit: Exit) {
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = world_app(&saves, world);
        let mined = surface_block(&mut app, 4, 4);
        mine(&mut app, mined);
        match movement {
            Movement::StaysNear => {}
            Movement::WalksOutAndBack => {
                walk_to(&mut app, 200.0, 200.0);
                walk_to(&mut app, 8.5, 8.5);
            }
            Movement::WalksOutAndStaysAway => walk_to(&mut app, 200.0, 200.0),
        }

        match exit {
            Exit::ClosingTheWindow => close_window(&mut app),
            Exit::ExitInTheMenu => choose_exit_in_the_menu(&mut app),
        }

        assert!(
            !solid_after_loading(&saves, mined),
            "the mined block {mined} is back after the reload"
        );
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_closing() {
        mined_block_survives(
            "autosave_unit_test_near_close",
            Movement::StaysNear,
            Exit::ClosingTheWindow,
        );
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_menu_exit() {
        mined_block_survives(
            "autosave_unit_test_near_menu",
            Movement::StaysNear,
            Exit::ExitInTheMenu,
        );
    }

    #[test]
    fn mined_block_is_absent_after_walking_back_then_closing() {
        mined_block_survives(
            "autosave_unit_test_back_close",
            Movement::WalksOutAndBack,
            Exit::ClosingTheWindow,
        );
    }

    #[test]
    fn mined_block_is_absent_after_staying_away_then_closing() {
        mined_block_survives(
            "autosave_unit_test_away_close",
            Movement::WalksOutAndStaysAway,
            Exit::ClosingTheWindow,
        );
    }

    /// A save of a world with one mined block, written to `saves`, as raw bytes.
    fn previous_save(saves: &Path, world: &str) -> Vec<u8> {
        let mut app = world_app(saves, world);
        let mined = surface_block(&mut app, 4, 4);
        mine(&mut app, mined);
        app.auto_save_on_shutdown(&GameClock::default(), &[])
            .expect("the world saves");
        std::fs::read(saves.join("scene.bin")).expect("the save exists")
    }

    #[test]
    fn closing_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let before = previous_save(&saves, "autosave_unit_test_no_world_close");
        let mut menu_app = App::headless();
        menu_app.saves_dir = saves.clone();

        close_window(&mut menu_app);

        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(
            after == before,
            "closing from the start menu rewrote the save"
        );
    }

    #[test]
    fn menu_exit_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let before = previous_save(&saves, "autosave_unit_test_no_world_menu");
        let mut menu_app = App::headless();
        menu_app.saves_dir = saves.clone();

        choose_exit_in_the_menu(&mut menu_app);

        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(after == before, "Exit in the start menu rewrote the save");
    }

    #[test]
    fn killed_session_keeps_every_edit_before_the_last_autosave() {
        let world = "autosave_unit_test_killed";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = world_app(&saves, world);
        app.autosave_interval = Duration::from_secs(10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let autosaved: Vec<BlockPos> = (0..3)
            .map(|n| surface_block(&mut app, 2 + 2 * n, 4))
            .collect();
        let after_the_last_autosave = surface_block(&mut app, 12, 4);
        for &pos in &autosaved {
            mine(&mut app, pos);
            play(&mut sim, &mut app, ticks_for(10));
        }
        mine(&mut app, after_the_last_autosave);
        play(&mut sim, &mut app, ticks_for(5));

        drop(app);

        assert!(
            saves.join("scene.bin").is_file(),
            "no autosave was written during the session"
        );
        for pos in autosaved {
            assert!(
                !solid_after_loading(&saves, pos),
                "{pos} was mined before the last autosave and is back"
            );
        }
        assert!(
            solid_after_loading(&saves, after_the_last_autosave),
            "an edit after the last autosave is lost with the killed session"
        );
    }

    #[test]
    fn interval_of_30_seconds_saves_the_edit_after_30_seconds() {
        let world = "autosave_unit_test_interval";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = world_app(&saves, world);
        app.autosave_interval = Duration::from_secs(30);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let mined = surface_block(&mut app, 4, 4);
        mine(&mut app, mined);

        play(&mut sim, &mut app, 1794);
        let saved_at_29_9_seconds = saves.join("scene.bin").exists();
        play(&mut sim, &mut app, 6);

        assert!(!saved_at_29_9_seconds, "saved before the interval passed");
        assert!(saves.join("scene.bin").is_file(), "no save at 30 seconds");
        assert!(
            !solid_after_loading(&saves, mined),
            "the save at 30 seconds lacks the mined block"
        );
    }

    #[test]
    fn schedule_is_due_only_after_the_interval_and_an_edit() {
        let mut idle = AutosaveSchedule {
            interval_ticks: 3,
            ..AutosaveSchedule::default()
        };
        let mut edited = idle.clone();
        edited.mark_edited();

        for _ in 0..10 {
            idle.tick();
        }
        edited.tick();
        edited.tick();
        let one_tick_short = edited.due();
        edited.tick();

        assert!(!idle.due(), "an unedited world is never due");
        assert!(!one_tick_short, "due before the interval passed");
        assert!(edited.due(), "an edited world is due at the interval");
        edited.tick();
        assert!(edited.due(), "it stays due until it is saved");
    }

    #[test]
    fn schedule_resets_on_save() {
        let mut schedule = AutosaveSchedule {
            interval_ticks: 3,
            ticks_since_save: 5,
            edited: true,
        };

        schedule.saved();

        assert_eq!(schedule.ticks_since_save, 0);
        assert!(!schedule.edited);
        for _ in 0..10 {
            schedule.tick();
        }
        assert!(!schedule.due(), "saved and unedited since: nothing to save");
        schedule.mark_edited();
        assert!(
            schedule.due(),
            "a later edit is due once the interval has passed"
        );
    }

    #[test]
    fn schedule_failed_save_retries_next_interval() {
        let mut schedule = AutosaveSchedule {
            interval_ticks: 3,
            ticks_since_save: 7,
            edited: true,
        };

        schedule.save_failed();

        assert_eq!(schedule.ticks_since_save, 0);
        assert!(schedule.edited, "the edit is still unsaved");
        assert!(!schedule.due(), "retries wait a full interval");
        schedule.tick();
        schedule.tick();
        assert!(!schedule.due());
        schedule.tick();
        assert!(schedule.due(), "retries once the interval has passed");
    }

    /// An edited world, five seconds into a ten second interval, with the edit not yet saved.
    fn edited_world_mid_interval(saves: &Path, world: &str) -> (App, HeadlessLoop<App>) {
        let mut app = world_app(saves, world);
        app.autosave_interval = Duration::from_secs(10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let mined = surface_block(&mut app, 4, 4);
        mine(&mut app, mined);
        play(&mut sim, &mut app, ticks_for(5));
        assert!(
            app.autosave_schedule.edited,
            "the edit is waiting to be saved"
        );
        (app, sim)
    }

    fn assert_idle_world_is_not_rewritten(
        app: &mut App,
        sim: &mut HeadlessLoop<App>,
        saves: &Path,
    ) {
        assert!(
            !app.autosave_schedule.edited && app.autosave_schedule.ticks_since_save == 0,
            "a successful save resets the schedule: {:?}",
            app.autosave_schedule
        );
        std::fs::remove_file(saves.join("scene.bin")).expect("the save was written");
        app.game_state = GameState::Playing;

        play(sim, app, ticks_for(25));

        assert!(
            !saves.join("scene.bin").exists(),
            "an unedited world was rewritten"
        );
    }

    #[test]
    fn returning_to_the_menu_saves_the_edit_and_leaves_the_idle_world_alone() {
        let world = "autosave_unit_test_menu_resets_schedule";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let (mut app, mut sim) = edited_world_mid_interval(&saves, world);
        app.main_menu_requested = true;
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(tick_length(), &clock, None, None);

        Game::frame(&mut app, &mut ctx, 0.5);

        assert_idle_world_is_not_rewritten(&mut app, &mut sim, &saves);
    }

    #[test]
    fn exit_saves_the_edit_and_resets_the_schedule() {
        let world = "autosave_unit_test_exit_resets_schedule";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let (mut app, mut sim) = edited_world_mid_interval(&saves, world);

        close_window(&mut app);

        assert_idle_world_is_not_rewritten(&mut app, &mut sim, &saves);
    }

    #[test]
    fn zero_interval_saves_an_edit_on_the_next_frame_and_an_idle_world_never() {
        let world = "autosave_unit_test_zero_interval";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = world_app(&saves, world);
        app.autosave_interval = Duration::ZERO;
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        play(&mut sim, &mut app, 5);
        let idle_saved = saves.join("scene.bin").exists();
        let mined = surface_block(&mut app, 4, 4);
        mine(&mut app, mined);

        play(&mut sim, &mut app, 1);

        assert!(!idle_saved, "an unedited world was saved");
        assert!(saves.join("scene.bin").is_file(), "the edit was not saved");
    }

    /// A saves directory that cannot be created: a plain file stands where it should be.
    fn blocked_saves_dir(temp: &Path) -> std::path::PathBuf {
        let blocker = temp.join("not_a_directory");
        std::fs::write(&blocker, b"in the way").expect("blocker file");
        blocker
    }

    #[test]
    fn failed_autosave_keeps_the_edit_and_waits_a_full_interval() {
        let world = "autosave_unit_test_failed_save";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let mut app = world_app(&blocked_saves_dir(temp.path()), world);
        app.autosave_interval = Duration::from_secs(10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let mined = surface_block(&mut app, 4, 4);
        mine(&mut app, mined);

        play(&mut sim, &mut app, ticks_for(10));

        assert!(
            app.autosave_schedule.edited,
            "a failed save cleared the edit"
        );
        assert_eq!(
            app.autosave_schedule.ticks_since_save, 0,
            "the retry waits a full interval"
        );
        assert!(!app.autosave_schedule.due());
    }

    #[test]
    fn loading_a_world_clears_the_previous_worlds_unsaved_edit() {
        let world = "autosave_unit_test_stale_load";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let good = temp.path().join("good");
        previous_save(&good, "autosave_unit_test_stale_load_b");
        let (mut app, mut sim) = edited_world_mid_interval(&blocked_saves_dir(temp.path()), world);
        app.main_menu_requested = true;
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(tick_length(), &clock, None, None);
        Game::frame(&mut app, &mut ctx, 0.5);
        assert!(
            app.autosave_schedule.edited,
            "the failed save keeps the edit"
        );
        app.saves_dir = good.clone();

        let mut load_clock = GameClock::default();
        crate::app::scene_loader::load_scene(&mut app, &mut load_clock, &good.join("scene.bin"))
            .expect("world B loads");

        assert!(!app.autosave_schedule.edited && app.autosave_schedule.ticks_since_save == 0);
        assert_eq!(
            app.autosave_schedule.interval_ticks, 600,
            "the interval stays"
        );
        std::fs::remove_file(good.join("scene.bin")).expect("the save exists");
        play(&mut sim, &mut app, ticks_for(25));
        assert!(
            !good.join("scene.bin").exists(),
            "the idle world B was rewritten"
        );
    }

    #[test]
    fn generating_a_world_clears_the_previous_worlds_unsaved_edit() {
        let world = "autosave_unit_test_stale_generate";
        let _cleanup = CwdChunkFiles(world.to_string());
        let temp = tempfile::tempdir().expect("temp dir");
        let (mut app, _sim) = edited_world_mid_interval(&blocked_saves_dir(temp.path()), world);
        app.main_menu_requested = true;
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(tick_length(), &clock, None, None);
        Game::frame(&mut app, &mut ctx, 0.5);
        assert!(
            app.autosave_schedule.edited,
            "the failed save keeps the edit"
        );
        app.saves_dir = temp.path().join("good");
        app.generate_new_world(WorldSpec {
            name: "autosave_unit_test_stale_generate_b".to_string(),
            seed: Some(7),
            ..WorldSpec::default()
        })
        .expect("generation starts");
        let _cleanup_b = CwdChunkFiles("autosave_unit_test_stale_generate_b".to_string());
        let processor = crate::app::event_loop::GenerationProcessor::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while app.generation.receiver.is_some() {
            assert!(std::time::Instant::now() < deadline, "generation timed out");
            processor.poll_generation(&mut app);
            std::thread::sleep(Duration::from_millis(5));
        }

        assert!(!app.autosave_schedule.edited && app.autosave_schedule.ticks_since_save == 0);
        assert_eq!(
            app.autosave_schedule.interval_ticks, 600,
            "the interval stays"
        );
    }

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
}
