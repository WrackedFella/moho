use std::time::{Duration, Instant};

/// How often a world with unsaved edits is autosaved unless configured otherwise.
pub const DEFAULT_AUTOSAVE_INTERVAL: Duration = Duration::from_secs(120);

/// The whole simulation ticks in `interval`, rounded up.
pub fn interval_ticks(interval: Duration) -> u64 {
    let nano_ticks = interval.as_nanos() * u128::from(flagstone_game::TICK_HZ);
    // An interval too long for u64 ticks is effectively never.
    u64::try_from(nano_ticks.div_ceil(1_000_000_000)).unwrap_or(u64::MAX)
}

/// When the world is next due an autosave, counted in simulation ticks (ADR-0009).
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

    /// Changes the interval; the ticks already counted stay.
    pub fn set_interval_ticks(&mut self, interval_ticks: u64) {
        self.interval_ticks = interval_ticks;
    }

    /// One simulation tick has passed.
    pub fn tick(&mut self) {
        self.ticks_since_save = self.ticks_since_save.saturating_add(1);
    }

    /// The world changed since the last save.
    pub fn mark_edited(&mut self) {
        self.edited = true;
    }

    /// Whether an edited world has gone a full interval without a save.
    pub fn due(&self) -> bool {
        self.edited && self.ticks_since_save >= self.interval_ticks
    }

    /// The world was saved.
    pub fn saved(&mut self) {
        self.ticks_since_save = 0;
        self.edited = false;
    }

    /// A save was attempted and failed: retry after another interval.
    pub fn save_failed(&mut self) {
        self.ticks_since_save = 0;
    }

    #[cfg(test)]
    pub fn ticks_since_save(&self) -> u64 {
        self.ticks_since_save
    }

    #[cfg(test)]
    pub fn edited(&self) -> bool {
        self.edited
    }
}

/// Save the current scene to `saves_dir/scene.bin`, creating the directory
/// if needed. Does nothing when no world is loaded, so a session that never
/// left the menu cannot overwrite the previous save.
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
    let started = Instant::now();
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
        elapsed_ms = started.elapsed().as_millis(),
        "Auto-saved scene (envelope)"
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use crate::game_state::GameState;
    use moho_app::GameClock;

    #[test]
    fn autosave_then_load_restores_actors_camera_time_and_blocks() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("not").join("yet").join("created");
        let mut saved = App::headless();
        saved.generation.last_spec = Some(flagstone_game::scene_builders::WorldSpec::default());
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

    fn ticks(schedule: &mut AutosaveSchedule, n: u64) {
        for _ in 0..n {
            schedule.tick();
        }
    }
    #[test]
    fn schedule_is_due_only_after_the_interval_and_an_edit() {
        let mut unedited = AutosaveSchedule::new(3);
        let mut edited = AutosaveSchedule::new(3);
        edited.mark_edited();

        ticks(&mut unedited, 10);
        ticks(&mut edited, 2);
        let one_tick_short = edited.due();
        ticks(&mut edited, 1);

        assert!(!unedited.due(), "an idle world is not rewritten");
        assert!(!one_tick_short, "not due before the interval has passed");
        assert!(edited.due(), "due once the interval has passed");
        ticks(&mut edited, 5);
        assert!(edited.due(), "stays due until saved");
    }

    #[test]
    fn schedule_edit_after_the_interval_is_due_at_once() {
        let mut schedule = AutosaveSchedule::new(3);
        ticks(&mut schedule, 8);

        schedule.mark_edited();

        assert!(schedule.due());
    }

    #[test]
    fn schedule_resets_on_save() {
        let mut schedule = AutosaveSchedule::new(2);
        schedule.mark_edited();
        ticks(&mut schedule, 2);
        assert!(schedule.due());

        schedule.saved();

        assert!(!schedule.due());
        assert_eq!(schedule.ticks_since_save(), 0);
        assert!(!schedule.edited());
        ticks(&mut schedule, 5);
        assert!(!schedule.due(), "no new edit, nothing to save");
        schedule.mark_edited();
        schedule.saved();
        schedule.mark_edited();
        schedule.tick();
        assert!(!schedule.due(), "the interval restarts at the save");
        schedule.tick();
        assert!(schedule.due());
    }

    #[test]
    fn schedule_failed_save_retries_next_interval() {
        let mut schedule = AutosaveSchedule::new(2);
        schedule.mark_edited();
        ticks(&mut schedule, 5);
        assert!(schedule.due());

        schedule.save_failed();

        assert!(!schedule.due(), "a full disk is not retried every frame");
        assert_eq!(schedule.ticks_since_save(), 0);
        assert!(schedule.edited(), "the edit is still unsaved");
        schedule.tick();
        assert!(!schedule.due());
        schedule.tick();
        assert!(schedule.due(), "retried after one more interval");
    }

    use crate::app::event_loop::EventProcessor;
    use crate::input_event::InputEvent;
    use flagstone_game::TICK_HZ;
    use flagstone_game::controller::CameraMode;
    use flagstone_game::scene_builders::WorldSpec;
    use flagstone_voxel::BlockPos;
    use moho_app::{EventContext, Game, HeadlessLoop, LoopConfig};
    use moho_core::events::UiEvent;
    use std::path::{Path, PathBuf};
    use winit::event::WindowEvent;

    /// The block the player mines first: the camera looks down -Z at the wall's front face.
    const FIRST: BlockPos = BlockPos::new(4, 70, 3);
    /// Behind `FIRST` along the same line of sight.
    const SECOND: BlockPos = BlockPos::new(4, 70, 2);
    const THIRD: BlockPos = BlockPos::new(4, 70, 1);
    /// A wall block no test mines.
    const UNTOUCHED: BlockPos = BlockPos::new(3, 70, 3);

    fn spec(world: &str) -> WorldSpec {
        WorldSpec {
            name: world.to_string(),
            size_xz: 64,
            ..WorldSpec::default()
        }
    }

    fn tick_length() -> std::time::Duration {
        LoopConfig::new(TICK_HZ).tick_length()
    }

    /// A wall of blocks 5 wide, 5 high and 3 deep standing in chunk column (0, 0).
    fn wall() -> impl Iterator<Item = BlockPos> {
        (2..=6)
            .flat_map(|x| (68..=72).flat_map(move |y| (1..=3).map(move |z| BlockPos::new(x, y, z))))
    }

    /// A temp dir holding a save of the wall, with the saving app discarded.
    fn saved_wall(world: &str) -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut seed = App::headless();
        seed.generation.last_spec = Some(spec(world));
        seed.simulation
            .set_position_yaw_pitch(glam::Vec3::new(4.5, 80.0, 2.5), 0.0, 0.0);
        let grid = seed
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut();
        for pos in wall() {
            grid.mutator().place(pos, 1, None);
        }
        auto_save_on_shutdown(&mut seed, &GameClock::default(), &saves, &[])
            .expect("the starting save is written");
        (temp, saves)
    }

    /// A fresh app that loads the save in `saves`, as a new session does.
    fn load_world(saves: &Path) -> App {
        let mut app = App::headless();
        app.saves_dir = saves.to_path_buf();
        crate::app::scene_loader::load_scene(
            &mut app,
            &mut GameClock::default(),
            &saves.join("scene.bin"),
        )
        .expect("the save loads");
        app
    }

    /// A loaded world with the pawn able to mine, and the input channel mining arrives on.
    fn mining_session(saves: &Path) -> App {
        let mut app = load_world(saves);
        assert_eq!(app.game_state, GameState::Playing);
        app.simulation.set_camera_mode(CameraMode::FirstPerson);
        app.pawn.select_slot(flagstone_game::pawn::TOOL_SLOT);
        let (tx, rx) = std::sync::mpsc::channel();
        app.input.unconsumed_tx = Some(tx);
        app.input.unconsumed_rx = Some(rx);
        app
    }

    /// The player's mine action on the block in the line of sight: `FIRST`, then `SECOND`, ...
    fn mine_next_block(app: &mut App) {
        app.camera.0 = glam::Mat4::from_translation(glam::Vec3::new(4.5, 70.5, 6.5)).inverse();
        app.input
            .unconsumed_tx
            .as_ref()
            .expect("a mining session")
            .send(InputEvent::MineRequested)
            .expect("channel open");
        let processor = EventProcessor::new();
        processor.process_input_events(app);
        processor.process_world_events(app);
    }

    fn is_solid(app: &App, pos: BlockPos) -> bool {
        app.light_system
            .as_ref()
            .expect("light system")
            .grid()
            .is_solid_at(pos)
    }

    /// Runs `n` ticks, a frame after each, as the window's loop does.
    fn play(app: &mut App, sim: &mut HeadlessLoop<App>, n: u32) {
        let mut ran = 0;
        while ran < n {
            ran += sim.advance(app, tick_length());
        }
    }

    fn new_loop() -> HeadlessLoop<App> {
        HeadlessLoop::<App>::new(LoopConfig::new(TICK_HZ))
    }

    /// Teleports the player and runs the ticks that stream chunks around the new spot.
    fn walk_to(app: &mut App, sim: &mut HeadlessLoop<App>, spot: glam::Vec3, ticks: u32) {
        let (yaw, pitch) = app.simulation.yaw_pitch();
        app.simulation.set_position_yaw_pitch(spot, yaw, pitch);
        app.physics.teleport_character(spot);
        play(app, sim, ticks);
    }

    const NEAR: glam::Vec3 = glam::Vec3::new(4.5, 80.0, 2.5);
    const FAR: glam::Vec3 = glam::Vec3::new(640.5, 80.0, 640.5);

    /// Closing the window; whether the game asked the loop to exit.
    fn close_window(app: &mut App) -> bool {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        Game::event(
            app,
            &mut ctx,
            moho_app::Event::Window(WindowEvent::CloseRequested),
        );
        ctx.exit_requested()
    }

    /// Choosing Exit (or the main menu) in a menu, then the frame that acts on it.
    fn menu_request(app: &mut App, request: UiEvent) {
        app.event_bus.publish(request);
        app.event_bus.process_deferred();
        let mut sim = new_loop();
        play(app, &mut sim, 1);
    }

    /// The next session: loads the save, and streams in the wall's column the way
    /// the player walking up to it would.
    fn next_session(saves: &Path) -> App {
        let mut app = load_world(saves);
        let streamer = app.chunk_streamer.as_ref().expect("a loaded world streams");
        let grid = app.light_system.as_mut().expect("light system").grid_mut();
        streamer.load_columns_now(grid, (0, 0), 0);
        app
    }

    fn assert_mined_blocks_absent_but_the_wall_stands(app: &App, mined: &[BlockPos]) {
        for &pos in mined {
            assert!(!is_solid(app, pos), "{pos} is mined and must stay mined");
        }
        assert!(
            is_solid(app, UNTOUCHED),
            "the rest of the wall is there, so the column did load"
        );
    }

    fn saved_blocks(saves: &Path) -> Vec<BlockPos> {
        let (_, _, blocks) = crate::save::read_scene_and_metadata(saves.join("scene.bin"))
            .expect("the save is readable");
        blocks
            .iter()
            .map(|block| BlockPos::new(block.x, block.y, block.z))
            .collect()
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_closing() {
        let (_temp, saves) = saved_wall("autosave_unit_near_closing");
        let mut app = mining_session(&saves);
        let mut sim = new_loop();
        mine_next_block(&mut app);
        assert!(!is_solid(&app, FIRST), "the player mined the block");
        play(&mut app, &mut sim, 10);

        let exits = close_window(&mut app);

        let next = next_session(&saves);
        assert!(exits);
        assert_mined_blocks_absent_but_the_wall_stands(&next, &[FIRST]);
    }

    #[test]
    fn mined_block_is_absent_after_staying_near_then_menu_exit() {
        let (_temp, saves) = saved_wall("autosave_unit_near_menu_exit");
        let mut app = mining_session(&saves);
        let mut sim = new_loop();
        mine_next_block(&mut app);
        assert!(!is_solid(&app, FIRST), "the player mined the block");
        play(&mut app, &mut sim, 10);

        menu_request(&mut app, UiEvent::ExitRequested);

        let next = next_session(&saves);
        assert_mined_blocks_absent_but_the_wall_stands(&next, &[FIRST]);
    }

    #[test]
    fn mined_block_is_absent_after_walking_back_then_closing() {
        let (_temp, saves) = saved_wall("autosave_unit_walk_back");
        let mut app = mining_session(&saves);
        let mut sim = new_loop();
        mine_next_block(&mut app);
        play(&mut app, &mut sim, 10);
        walk_to(&mut app, &mut sim, FAR, 30);
        walk_to(&mut app, &mut sim, NEAR, 60);
        assert!(
            !is_solid(&app, FIRST),
            "the mined block stayed mined on return"
        );
        assert!(is_solid(&app, UNTOUCHED), "the wall's column is back");

        let exits = close_window(&mut app);

        let next = next_session(&saves);
        assert!(exits);
        assert_mined_blocks_absent_but_the_wall_stands(&next, &[FIRST]);
    }

    #[test]
    fn mined_block_is_absent_after_staying_away_then_closing() {
        let (_temp, saves) = saved_wall("autosave_unit_stay_away");
        let mut app = mining_session(&saves);
        let mut sim = new_loop();
        mine_next_block(&mut app);
        play(&mut app, &mut sim, 10);
        walk_to(&mut app, &mut sim, FAR, 30);
        assert!(
            app.light_system
                .as_ref()
                .expect("light system")
                .grid()
                .chunk_positions()
                .all(|pos| (pos.x, pos.z) != (0, 0)),
            "the wall's column was evicted"
        );

        let exits = close_window(&mut app);

        let next = next_session(&saves);
        assert!(exits);
        assert_mined_blocks_absent_but_the_wall_stands(&next, &[FIRST]);
    }

    #[test]
    fn closing_with_no_world_keeps_the_previous_save() {
        let (_temp, saves) = saved_wall("autosave_unit_no_world_closing");
        let before = std::fs::read(saves.join("scene.bin")).expect("the starting save");
        let mut at_the_menu = App::headless();
        at_the_menu.saves_dir.clone_from(&saves);

        let exits = close_window(&mut at_the_menu);

        assert!(exits, "closing the window still quits");
        assert_eq!(
            std::fs::read(saves.join("scene.bin")).expect("the save is still there"),
            before,
            "no world was loaded, so nothing is written over the save"
        );
    }

    #[test]
    fn menu_exit_with_no_world_keeps_the_previous_save() {
        let (_temp, saves) = saved_wall("autosave_unit_no_world_exit");
        let before = std::fs::read(saves.join("scene.bin")).expect("the starting save");
        let mut at_the_menu = App::headless();
        at_the_menu.saves_dir.clone_from(&saves);

        menu_request(&mut at_the_menu, UiEvent::ExitRequested);

        assert_eq!(
            std::fs::read(saves.join("scene.bin")).expect("the save is still there"),
            before,
            "no world was loaded, so nothing is written over the save"
        );
    }

    #[test]
    fn main_menu_with_no_world_keeps_the_previous_save() {
        let (_temp, saves) = saved_wall("autosave_unit_no_world_main_menu");
        let before = std::fs::read(saves.join("scene.bin")).expect("the starting save");
        let mut at_the_menu = App::headless();
        at_the_menu.saves_dir.clone_from(&saves);

        menu_request(&mut at_the_menu, UiEvent::MainMenuRequested);

        assert_eq!(
            std::fs::read(saves.join("scene.bin")).expect("the save is still there"),
            before,
            "no world was loaded, so nothing is written over the save"
        );
    }

    #[test]
    fn killed_session_keeps_every_edit_before_the_last_autosave() {
        let (_temp, saves) = saved_wall("autosave_unit_killed");
        let mut app = mining_session(&saves);
        app.autosave_interval = std::time::Duration::from_secs(10);
        let mut sim = new_loop();
        let interval_ticks = 10 * TICK_HZ;
        mine_next_block(&mut app);
        play(&mut app, &mut sim, interval_ticks + 50);
        mine_next_block(&mut app);
        play(&mut app, &mut sim, interval_ticks + 50);
        mine_next_block(&mut app);
        play(&mut app, &mut sim, 100);
        assert!(
            !is_solid(&app, THIRD),
            "the last edit happened in this session"
        );

        drop(app);

        let next = next_session(&saves);
        assert_mined_blocks_absent_but_the_wall_stands(&next, &[FIRST, SECOND]);
    }

    #[test]
    fn interval_of_30_seconds_saves_the_edit_after_30_seconds() {
        let (_temp, saves) = saved_wall("autosave_unit_interval_30s");
        let mut app = mining_session(&saves);
        app.autosave_interval = std::time::Duration::from_secs(30);
        let mut sim = new_loop();
        mine_next_block(&mut app);

        play(&mut app, &mut sim, 29 * TICK_HZ + 54);
        let at_29_9_seconds = saved_blocks(&saves).contains(&FIRST);
        play(&mut app, &mut sim, 6);

        assert!(at_29_9_seconds, "nothing was saved before the interval");
        assert!(
            !saved_blocks(&saves).contains(&FIRST),
            "a save holding the edit exists after 30 seconds"
        );
    }

    #[test]
    fn idle_world_is_not_rewritten_after_the_interval() {
        let (_temp, saves) = saved_wall("autosave_unit_idle");
        let before = std::fs::read(saves.join("scene.bin")).expect("the starting save");
        let mut app = load_world(&saves);
        app.autosave_interval = std::time::Duration::from_secs(5);
        let mut sim = new_loop();

        play(&mut app, &mut sim, 12 * TICK_HZ);

        assert_eq!(
            std::fs::read(saves.join("scene.bin")).expect("the save is still there"),
            before,
            "no edit, so no write"
        );
    }

    fn secs(n: u64) -> std::time::Duration {
        std::time::Duration::from_secs(n)
    }

    fn scene_bytes(saves: &Path) -> Vec<u8> {
        std::fs::read(saves.join("scene.bin")).expect("the save is there")
    }

    #[test]
    fn loaded_world_with_events_drained_is_not_rewritten_after_the_interval() {
        let (_temp, saves) = saved_wall("autosave_unit_idle_drained");
        let before = scene_bytes(&saves);
        let mut app = load_world(&saves);
        let _ = app.world_event_rx.try_iter().count();
        app.autosave_interval = secs(5);
        let mut sim = new_loop();

        play(&mut app, &mut sim, 30 * TICK_HZ);

        assert_eq!(scene_bytes(&saves), before, "loading is not an edit");
    }

    #[test]
    fn generated_world_is_not_rewritten_after_the_interval() {
        let temp = tempfile::tempdir().expect("temp dir");
        let saves = temp.path().join("saves");
        let mut app = App::headless();
        app.saves_dir.clone_from(&saves);
        app.autosave_interval = secs(5);
        let mut sim = new_loop();
        app.generate_new_world(spec("autosave_unit_generated"))
            .expect("generation starts");
        for _ in 0..1000 {
            play(&mut app, &mut sim, 1);
            if app.generation.last_spec.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            app.generation.last_spec.is_some(),
            "generation completed in time"
        );
        let before = scene_bytes(&saves);

        play(&mut app, &mut sim, 30 * TICK_HZ);

        assert_eq!(scene_bytes(&saves), before, "generating is not an edit");
    }

    #[test]
    fn failed_autosave_is_retried_once_per_interval_and_keeps_the_edit() {
        let (temp, saves) = saved_wall("autosave_unit_failing");
        let mut app = mining_session(&saves);
        app.autosave_interval = secs(10);
        let blocker = temp.path().join("not_a_directory");
        std::fs::write(&blocker, b"in the way").expect("blocker file");
        app.saves_dir = blocker;
        let mut sim = new_loop();
        mine_next_block(&mut app);

        play(&mut app, &mut sim, 10 * TICK_HZ);
        play(&mut app, &mut sim, 10);

        assert_eq!(
            app.autosave_schedule.ticks_since_save(),
            10,
            "the failed save is not retried on the frames after it"
        );
        assert!(app.autosave_schedule.edited(), "the edit is still unsaved");
        app.saves_dir.clone_from(&saves);
        play(&mut app, &mut sim, 10 * TICK_HZ - 11);
        assert!(
            saved_blocks(&saves).contains(&FIRST),
            "not retried before a full interval has passed"
        );
        play(&mut app, &mut sim, 1);
        assert!(
            !saved_blocks(&saves).contains(&FIRST),
            "the next interval saves the edit"
        );
    }

    #[test]
    fn edit_after_a_save_waits_a_full_interval_and_is_then_saved() {
        let (_temp, saves) = saved_wall("autosave_unit_after_save");
        let mut app = mining_session(&saves);
        app.autosave_interval = secs(10);
        let mut sim = new_loop();
        mine_next_block(&mut app);
        play(&mut app, &mut sim, 10 * TICK_HZ);
        assert!(!saved_blocks(&saves).contains(&FIRST), "the first save ran");
        play(&mut app, &mut sim, 1);

        mine_next_block(&mut app);
        play(&mut app, &mut sim, 10 * TICK_HZ - 2);
        let early = saved_blocks(&saves).contains(&SECOND);
        play(&mut app, &mut sim, 2);

        assert!(early, "no immediate re-save of the new edit");
        assert!(
            !saved_blocks(&saves).contains(&SECOND),
            "the edit is saved a full interval after the save"
        );
    }

    #[test]
    fn shortening_the_interval_saves_a_pending_edit_on_the_next_frame() {
        let (_temp, saves) = saved_wall("autosave_unit_shorten");
        let mut app = mining_session(&saves);
        app.autosave_interval = secs(40);
        let mut sim = new_loop();
        mine_next_block(&mut app);
        play(&mut app, &mut sim, 20 * TICK_HZ);
        assert!(saved_blocks(&saves).contains(&FIRST), "not saved yet");

        app.autosave_interval = secs(10);
        play(&mut app, &mut sim, 1);

        assert!(!saved_blocks(&saves).contains(&FIRST));
    }

    #[test]
    fn zero_interval_does_not_save_an_unedited_world() {
        let (_temp, saves) = saved_wall("autosave_unit_zero");
        let before = scene_bytes(&saves);
        let mut app = load_world(&saves);
        app.autosave_interval = secs(0);
        let mut sim = new_loop();

        play(&mut app, &mut sim, 120);

        assert_eq!(scene_bytes(&saves), before, "no edit, so no write");
    }

    #[test]
    fn zero_interval_saves_an_edit_on_the_next_frame() {
        let (_temp, saves) = saved_wall("autosave_unit_zero_edit");
        let mut app = mining_session(&saves);
        app.autosave_interval = secs(0);
        let mut sim = new_loop();
        mine_next_block(&mut app);

        play(&mut app, &mut sim, 1);

        assert!(!saved_blocks(&saves).contains(&FIRST));
    }

    #[test]
    fn interval_ticks_rounds_up_to_whole_ticks() {
        let hz = u64::from(TICK_HZ);
        assert_eq!(hz, 60, "the cases below assume 60 ticks a second");

        let whole_second = interval_ticks(secs(1));
        let half_second = interval_ticks(Duration::from_millis(500));
        let zero = interval_ticks(Duration::ZERO);
        let ten_ms_over = interval_ticks(Duration::from_millis(1010));
        let just_over_a_tick = interval_ticks(Duration::from_millis(17));
        let just_under_a_tick = interval_ticks(Duration::from_millis(16));
        let one_ms = interval_ticks(Duration::from_millis(1));
        let sub_millisecond_over = interval_ticks(Duration::from_micros(1_000_500));
        let nanosecond_over = interval_ticks(Duration::new(1, 1));
        let default = interval_ticks(DEFAULT_AUTOSAVE_INTERVAL);
        let never = interval_ticks(Duration::MAX);

        assert_eq!(whole_second, 60);
        assert_eq!(half_second, 30);
        assert_eq!(zero, 0);
        assert_eq!(ten_ms_over, 61, "60.6 ticks rounds up");
        assert_eq!(just_over_a_tick, 2, "1.02 ticks rounds up");
        assert_eq!(just_under_a_tick, 1, "0.96 ticks rounds up");
        assert_eq!(one_ms, 1);
        assert_eq!(
            sub_millisecond_over, 61,
            "a fraction of a millisecond counts"
        );
        assert_eq!(
            nanosecond_over, 61,
            "a nanosecond over a whole tick count counts"
        );
        assert_eq!(default, 7200);
        assert_eq!(never, u64::MAX);
    }
}
