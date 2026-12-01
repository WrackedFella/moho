use std::time::Duration;

/// Simulation time between autosaves of an edited world, unless the app sets another.
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(120);

/// When an edited world is next due an autosave, counted in simulation ticks.
///
/// Due once the world has been edited and `interval_ticks` ticks have passed since
/// the last save.
#[derive(Debug, Clone)]
pub struct AutosaveSchedule {
    interval_ticks: u64,
    ticks_since_save: u64,
    edited: bool,
}

impl AutosaveSchedule {
    pub fn new(interval_ticks: u64) -> Self {
        Self {
            interval_ticks,
            ticks_since_save: 0,
            edited: false,
        }
    }

    /// One simulation tick has passed.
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

    /// A save succeeded: nothing is pending and the interval starts again.
    pub fn saved(&mut self) {
        self.ticks_since_save = 0;
        self.edited = false;
    }

    /// A save failed: the interval starts again but the edit stays pending.
    pub fn save_failed(&mut self) {
        self.ticks_since_save = 0;
    }
}

/// Save the current scene to `saves_dir/scene.bin`, creating the directory
/// if needed. Does nothing when no world is loaded, so a session that never
/// started one cannot overwrite the player's save with an empty world.
///
/// Returns `true` when a save was written, `false` when it was skipped.
pub fn auto_save_on_shutdown(
    app: &mut crate::App,
    clock: &moho_app::GameClock,
    saves_dir: &std::path::Path,
    lights: &[moho_render_api::LightDesc],
) -> Result<bool, Box<dyn std::error::Error>> {
    let Some(mut spec) = app.generation.last_spec.clone() else {
        tracing::debug!("No world loaded; autosave skipped");
        return Ok(false);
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

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use crate::game_state::GameState;
    use flagstone_game::TICK_HZ;
    use flagstone_game::scene_builders::{TerrainConfig, WorldSpec};
    use flagstone_voxel::{BlockChangeReason, StreamingConfig, WorldEvent};
    use glam::{IVec3, Vec3};
    use moho_app::{EventContext, FrameContext, Game, GameClock, HeadlessLoop, LoopConfig};
    use std::path::{Path, PathBuf};

    const SPAWN: (f32, f32) = (8.5, 8.5);

    fn tick_length() -> Duration {
        LoopConfig::new(TICK_HZ).tick_length()
    }

    /// Removes the chunk files a world would write under the working directory's `saves/`.
    /// They belong in the configured saves directory; this keeps a regression to the
    /// working directory from leaving files behind.
    struct RelativeChunkFiles(PathBuf);

    impl RelativeChunkFiles {
        fn of(world: &str) -> Self {
            Self(Path::new("saves").join(world))
        }
    }

    impl Drop for RelativeChunkFiles {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A playing app holding the loaded 256-wide `world`, streamed around the origin
    /// column, whose saves and chunk files go under `saves`.
    fn playing_world(world: &str, saves: &Path) -> App {
        let mut app = App::headless();
        app.saves_dir = saves.to_path_buf();
        app.game_state = GameState::Playing;
        app.generation.last_spec = Some(WorldSpec {
            name: world.to_string(),
            size_xz: 256,
            ..WorldSpec::default()
        });
        app.simulation
            .set_position_yaw_pitch(Vec3::new(SPAWN.0, 100.0, SPAWN.1), 0.0, 0.0);
        let streamer = crate::app::chunk_streamer::ChunkStreamer::new(
            TerrainConfig {
                world_size: 256,
                ..TerrainConfig::default()
            },
            StreamingConfig {
                load_radius_chunks: 1,
                unload_radius_chunks: 2,
                chunks_per_frame: 16,
            },
            world,
            saves,
        );
        streamer.load_columns_now(
            app.light_system
                .as_mut()
                .expect("App starts with a light system")
                .grid_mut(),
            (0, 0),
            1,
        );
        app.chunk_streamer = Some(streamer);
        app
    }

    fn surface_block(app: &App, x: i32, z: i32) -> IVec3 {
        let grid = app.light_system.as_ref().expect("light system").grid();
        let y = grid.get_height(x, z).expect("terrain under the column");
        IVec3::new(x, y, z)
    }

    /// Removes the block as a mining player does: from the grid, then the events the
    /// mine request publishes.
    fn mine(app: &mut App, pos: IVec3) {
        let grid = app.light_system.as_mut().expect("light system").grid_mut();
        assert!(grid.mutator().remove(pos), "a block to mine at {pos}");
        let dirty: Vec<IVec3> =
            flagstone_voxel::chunks_meshed_from(pos, grid.chunk_size()).collect();
        app.event_bus.publish(WorldEvent::BlockRemoved {
            position: pos,
            old_material_id: 1,
            reason: BlockChangeReason::Player,
        });
        for chunk_pos in dirty {
            app.event_bus.publish(WorldEvent::ChunkMeshDirty {
                chunk_pos,
                terrain_dirty: true,
                structure_dirty: true,
            });
        }
    }

    /// Runs exactly `n` ticks, each followed by a frame.
    fn run_ticks(sim: &mut HeadlessLoop<App>, app: &mut App, n: u32) {
        let mut done = 0;
        while done < n {
            done += sim.advance(app, tick_length());
        }
        assert_eq!(done, n, "the loop ran the requested ticks");
    }

    fn walk_to(app: &mut App, sim: &mut HeadlessLoop<App>, x: f32, z: f32) {
        app.simulation
            .set_position_yaw_pitch(Vec3::new(x, 100.0, z), 0.0, 0.0);
        run_ticks(sim, app, 2);
    }

    fn set_autosave_interval(app: &mut App, seconds: u64) {
        app.autosave_interval = Duration::from_secs(seconds);
        app.autosave_schedule = AutosaveSchedule::new(seconds * u64::from(TICK_HZ));
    }

    fn close_window(app: &mut App) {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        Game::event(
            app,
            &mut ctx,
            moho_app::Event::Window(winit::event::WindowEvent::CloseRequested),
        );

        assert!(ctx.exit_requested(), "closing the window ends the session");
    }

    fn exit_from_menu(app: &mut App) {
        app.show_menu();
        app.exit_requested = true;
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(tick_length(), &clock, None, None);

        Game::frame(app, &mut ctx, 0.5);

        assert!(ctx.exit_requested(), "Exit ends the session");
    }

    /// Loads the save in `saves` into a fresh app, as the player does from the menu.
    fn load_save(saves: &Path) -> App {
        let mut loaded = App::headless();
        loaded.saves_dir = saves.to_path_buf();
        crate::app::scene_loader::load_scene(
            &mut loaded,
            &mut GameClock::default(),
            &saves.join("scene.bin"),
        )
        .expect("the save loads");
        loaded
    }

    /// Whether `pos` is air once its column is in the loaded world, however the world
    /// brings the column in.
    fn is_mined_in(loaded: &mut App, pos: IVec3) -> bool {
        let column = (pos.x.div_euclid(16), pos.z.div_euclid(16));
        let grid = loaded
            .light_system
            .as_mut()
            .expect("light system")
            .grid_mut();
        loaded
            .chunk_streamer
            .as_ref()
            .expect("the load sets up streaming")
            .load_columns_now(grid, column, 0);
        let grid = loaded.light_system.as_ref().expect("light system").grid();
        assert!(
            grid.is_solid_at(pos - IVec3::Y),
            "the column of {pos} is loaded: the block below it is solid"
        );
        !grid.is_solid_at(pos)
    }

    #[derive(Clone, Copy)]
    enum Movement {
        StayNear,
        WalkOutAndBack,
        WalkOutAndStay,
    }

    #[derive(Clone, Copy)]
    enum Exit {
        CloseWindow,
        MenuExit,
    }

    /// Mines a block, moves as `movement` says, ends the session by `exit`, loads the
    /// save and says whether the block is gone.
    fn mined_block_is_absent_after(world: &str, movement: Movement, exit: Exit) -> bool {
        let _chunk_files = RelativeChunkFiles::of(world);
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = playing_world(world, &saves);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let mined = surface_block(&app, 8, 8);
        mine(&mut app, mined);
        run_ticks(&mut sim, &mut app, 2);
        let far_x = SPAWN.0 + 6.0 * 16.0;

        match movement {
            Movement::StayNear => {}
            Movement::WalkOutAndBack => {
                walk_to(&mut app, &mut sim, far_x, SPAWN.1);
                walk_to(&mut app, &mut sim, SPAWN.0, SPAWN.1);
            }
            Movement::WalkOutAndStay => walk_to(&mut app, &mut sim, far_x, SPAWN.1),
        }
        match exit {
            Exit::CloseWindow => close_window(&mut app),
            Exit::MenuExit => exit_from_menu(&mut app),
        }
        let mut loaded = load_save(&saves);

        is_mined_in(&mut loaded, mined)
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_closing() {
        let absent = mined_block_is_absent_after(
            "autosave_unit_test_near_close",
            Movement::StayNear,
            Exit::CloseWindow,
        );

        assert!(absent, "the mined block came back after the load");
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_menu_exit() {
        let absent = mined_block_is_absent_after(
            "autosave_unit_test_near_menu",
            Movement::StayNear,
            Exit::MenuExit,
        );

        assert!(absent, "the mined block came back after the load");
    }

    #[test]
    fn mined_block_is_absent_after_walking_back_then_closing() {
        let absent = mined_block_is_absent_after(
            "autosave_unit_test_back_close",
            Movement::WalkOutAndBack,
            Exit::CloseWindow,
        );

        assert!(absent, "the mined block came back after the load");
    }

    #[test]
    fn mined_block_is_absent_after_staying_away_then_closing() {
        let absent = mined_block_is_absent_after(
            "autosave_unit_test_away_close",
            Movement::WalkOutAndStay,
            Exit::CloseWindow,
        );

        assert!(absent, "the mined block came back after the load");
    }

    /// The bytes of a save holding one block, and its block count.
    fn write_previous_save(saves: &Path) -> Vec<u8> {
        let mut saved = App::headless();
        saved.generation.last_spec = Some(WorldSpec::default());
        saved
            .light_system
            .as_mut()
            .expect("light system")
            .grid_mut()
            .mutator()
            .place(IVec3::new(3, 70, 3), 1, None);
        auto_save_on_shutdown(&mut saved, &GameClock::default(), saves, &[]).expect("autosave");
        let bytes = std::fs::read(saves.join("scene.bin")).expect("the save is written");
        let (_, _, blocks) =
            crate::save::read_scene_and_metadata(saves.join("scene.bin")).expect("readable");
        assert_eq!(blocks.len(), 1, "the previous save holds its block");
        bytes
    }

    #[test]
    fn closing_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let previous = write_previous_save(&saves);
        let mut app = App::headless();
        app.saves_dir = saves.clone();

        close_window(&mut app);

        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(
            after == previous,
            "closing from the start menu rewrote the save"
        );
    }

    #[test]
    fn menu_exit_with_no_world_keeps_the_previous_save() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let previous = write_previous_save(&saves);
        let mut app = App::headless();
        app.saves_dir = saves.clone();

        exit_from_menu(&mut app);

        let after = std::fs::read(saves.join("scene.bin")).expect("the save is still there");
        assert!(
            after == previous,
            "Exit from the start menu rewrote the save"
        );
    }

    #[test]
    fn killed_session_keeps_every_edit_before_the_last_autosave() {
        let world = "autosave_unit_test_killed";
        let _chunk_files = RelativeChunkFiles::of(world);
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = playing_world(world, &saves);
        set_autosave_interval(&mut app, 10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let saved_edits: Vec<IVec3> = (8..11).map(|x| surface_block(&app, x, 8)).collect();
        let last_edit = surface_block(&app, 11, 8);

        for &pos in &saved_edits {
            mine(&mut app, pos);
            run_ticks(&mut sim, &mut app, 10 * TICK_HZ);
        }
        mine(&mut app, last_edit);
        run_ticks(&mut sim, &mut app, 5 * TICK_HZ);
        drop(app);
        let mut loaded = load_save(&saves);

        for pos in saved_edits {
            assert!(
                is_mined_in(&mut loaded, pos),
                "{pos} was mined before the last autosave and came back"
            );
        }
    }

    #[test]
    fn interval_of_30_seconds_saves_the_edit_after_30_seconds() {
        let world = "autosave_unit_test_interval";
        let _chunk_files = RelativeChunkFiles::of(world);
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = playing_world(world, &saves);
        set_autosave_interval(&mut app, 30);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let mined = surface_block(&app, 8, 8);
        mine(&mut app, mined);

        run_ticks(&mut sim, &mut app, 30 * TICK_HZ - 1);

        assert!(
            !saves.join("scene.bin").exists(),
            "nothing is saved a tick before the interval is up"
        );
        run_ticks(&mut sim, &mut app, 1);
        assert!(
            saves.join("scene.bin").is_file(),
            "the edit is saved when the interval is up"
        );
        let mut loaded = load_save(&saves);
        assert!(is_mined_in(&mut loaded, mined), "the save holds the edit");
    }

    #[test]
    fn failed_autosave_retries_after_a_full_interval_not_every_frame() {
        let world = "autosave_unit_test_failed_retry";
        let _chunk_files = RelativeChunkFiles::of(world);
        let temp = tempfile::tempdir().expect("temp dir");
        let blocker = temp.path().join("not_a_dir");
        std::fs::write(&blocker, b"file").expect("regular file");
        let mut app = playing_world(world, &blocker.join("saves"));
        set_autosave_interval(&mut app, 10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        let mined = surface_block(&app, 8, 8);
        mine(&mut app, mined);
        run_ticks(&mut sim, &mut app, 10 * TICK_HZ);
        assert!(!app.autosave_schedule.due(), "the failure resets the wait");
        let good = temp.path().join("good");
        app.saves_dir = good.clone();

        run_ticks(&mut sim, &mut app, 1);
        assert!(
            !good.join("scene.bin").exists(),
            "no retry on the next frame"
        );
        run_ticks(&mut sim, &mut app, 10 * TICK_HZ - 1);

        assert!(
            good.join("scene.bin").is_file(),
            "the edit is retried a full interval later"
        );
        let mut loaded = load_save(&good);
        assert!(is_mined_in(&mut loaded, mined), "the retry holds the edit");
    }

    #[test]
    fn idle_world_is_never_autosaved() {
        let world = "autosave_unit_test_idle";
        let _chunk_files = RelativeChunkFiles::of(world);
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = playing_world(world, &saves);
        set_autosave_interval(&mut app, 10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));

        run_ticks(&mut sim, &mut app, 30 * TICK_HZ + 5);

        assert!(!saves.join("scene.bin").exists(), "nothing was edited");
    }

    #[test]
    fn edits_made_while_paused_wait_for_a_full_interval_of_play() {
        let world = "autosave_unit_test_paused_edit";
        let _chunk_files = RelativeChunkFiles::of(world);
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = playing_world(world, &saves);
        set_autosave_interval(&mut app, 10);
        let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ));
        app.game_state = GameState::Paused;
        let mined = surface_block(&app, 8, 8);
        mine(&mut app, mined);

        run_ticks(&mut sim, &mut app, 30 * TICK_HZ);
        assert!(
            !saves.join("scene.bin").exists(),
            "paused time does not count"
        );
        app.game_state = GameState::Playing;
        run_ticks(&mut sim, &mut app, 10 * TICK_HZ - 1);
        assert!(
            !saves.join("scene.bin").exists(),
            "play time is one tick short"
        );
        run_ticks(&mut sim, &mut app, 1);

        assert!(
            saves.join("scene.bin").is_file(),
            "saved after a full interval of play"
        );
        let mut loaded = load_save(&saves);
        assert!(is_mined_in(&mut loaded, mined), "the save holds the edit");
    }

    #[test]
    fn schedule_is_due_only_after_the_interval_and_an_edit() {
        let mut idle = AutosaveSchedule::new(3);
        for _ in 0..10 {
            idle.tick();
        }
        let mut edited = AutosaveSchedule::new(3);
        edited.mark_edited();

        edited.tick();
        edited.tick();
        let before_interval = edited.due();
        edited.tick();

        assert!(!idle.due(), "an idle world is not saved");
        assert!(!before_interval, "not due before the interval");
        assert!(edited.due(), "due once edited and the interval has passed");
    }

    #[test]
    fn schedule_resets_on_save() {
        let mut schedule = AutosaveSchedule::new(3);
        schedule.mark_edited();
        for _ in 0..3 {
            schedule.tick();
        }
        assert!(schedule.due());

        schedule.saved();

        assert!(!schedule.due(), "a saved world is not due");
        for _ in 0..10 {
            schedule.tick();
        }
        assert!(!schedule.due(), "no edit since the save, so still not due");
        schedule.mark_edited();
        schedule.saved();
        schedule.mark_edited();
        schedule.tick();
        schedule.tick();
        assert!(!schedule.due(), "the interval counts from the save");
        schedule.tick();
        assert!(
            schedule.due(),
            "a new edit is due a full interval after the save"
        );
    }

    #[test]
    fn schedule_failed_save_retries_next_interval() {
        let mut schedule = AutosaveSchedule::new(3);
        schedule.mark_edited();
        for _ in 0..3 {
            schedule.tick();
        }
        assert!(schedule.due());

        schedule.save_failed();

        assert!(
            !schedule.due(),
            "a failed save is not retried on the next frame"
        );
        schedule.tick();
        schedule.tick();
        assert!(!schedule.due(), "the retry waits out the interval");
        schedule.tick();
        assert!(
            schedule.due(),
            "the edit is still pending after the interval"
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
