//! Changing level while the game runs: asking for one, building it, and swapping it in whole.

use std::ffi::OsStr;

use moho_core::assets::AssetRoots;
use moho_level::LoadedLevel;
use moho_render_api::WorldMeshRange;
use searchlight_rules::prelude::Grade;

use super::{
    Arc, Bob, ItemId, MenuFeed, PlanLatch, Prefs, SCATTER_MESH_BASE, ScatterSetupError,
    SearchlightGame, WorldMeshId, control_mesh_id,
};
use crate::arena::{Arena, ArenaMarkers, arena_mesh_id, baked_solids};
use crate::levels::{self, LevelChoice, LevelSwitch};
use crate::mode::ArenaMode;
use crate::sim::SimConfig;
use crate::wave::WaveTuning;

/// What building the next level needs, kept from launch: where level names resolve, the sim's
/// config and the wave tuning.
#[derive(Debug)]
pub(super) struct LevelKeeper {
    pub(super) assets: AssetRoots,
    config: SimConfig,
    tuning: WaveTuning,
}

impl SearchlightGame {
    /// Keeps what a level switch builds the next level from.
    #[must_use]
    pub fn with_level_switching(
        mut self,
        assets: AssetRoots,
        config: SimConfig,
        tuning: WaveTuning,
    ) -> Self {
        self.keeper = Some(LevelKeeper {
            assets,
            config,
            tuning,
        });
        self
    }

    /// Records `name`, a [`crate::levels::LEVELS`] name, as the level the game was launched on.
    /// A level launched by path has no name to record.
    #[must_use]
    pub fn with_level_name(mut self, name: &'static str) -> Self {
        self.level_name = Some(name);
        self
    }

    /// Scatters every level installed from now on with `rules`. Pieces resolve against the asset
    /// roots [`Self::with_level_switching`] keeps; without them a level is installed unscattered,
    /// with a warning.
    #[must_use]
    pub fn with_scatter_rules(
        mut self,
        rules: Arc<moho_core::content::Definitions<moho_level::ScatterRule>>,
    ) -> Self {
        self.scatter_rules = Some(rules);
        self
    }

    /// Stages `arena`, opened as `loaded`, as the level in play: its meshes, control posts,
    /// mirrors and water, menu cameras and scatter, and the notices it earns. The mode is the
    /// caller's; a switch builds it first.
    ///
    /// # Errors
    /// [`ScatterSetupError`] when a scatter piece's model cannot be loaded; the level is still
    /// installed, without that scatter.
    pub fn install_level(
        &mut self,
        loaded: LoadedLevel,
        arena: Arc<Arena>,
    ) -> Result<(), ScatterSetupError> {
        self.menu_feed = MenuFeed::new(arena.menu_cameras.clone());
        self.stage.body = *self.mode.sim().character_body();
        self.stage.add_named_arena(
            arena.meshes.clone(),
            &arena.material_names,
            &arena.dummy_spawns,
            &arena.mirrors,
            &arena.water,
        );
        let material = self
            .stage
            .scene
            .material_table
            .find_or_push(&super::staging::Paint::Control);
        for (index, control) in arena.controls.iter().enumerate() {
            self.stage.scene.world_meshes_mut().upsert(
                control_mesh_id(index),
                control.mesh.clone(),
                material,
            );
        }
        let scattered = match (self.scatter_rules.clone(), &self.keeper) {
            (Some(rules), Some(keeper)) => {
                let assets = keeper.assets.clone();
                self.stage_scatter(&rules, &arena, &assets)
            }
            (Some(_), None) => {
                tracing::warn!("Scatter skipped: no asset roots to resolve pieces from");
                self.print("Scatter skipped: no asset roots to resolve pieces from");
                Ok(())
            }
            (None, _) => Ok(()),
        };
        for notice in levels::load_notices(&arena) {
            tracing::warn!(notice, "Level loaded with a notice");
            self.print(notice);
        }
        self.loaded = Some(loaded);
        scattered
    }

    fn print(&self, text: &str) {
        self.stage.shell().console_mut().print(text);
    }

    /// Queues a switch to `choice` for the next command: hashes its file now, so the step records
    /// what was asked for. A level that cannot be found or read prints why and queues nothing.
    ///
    /// Clears the main menu's start-play flag: a request starts play only when the main menu's
    /// level pick sets the flag again after this call.
    ///
    /// Returns whether a switch was queued.
    pub(super) fn request_level(&mut self, choice: &LevelChoice) -> bool {
        self.switch_starts_play = false;
        let Some(keeper) = &self.keeper else {
            self.print("This game cannot switch level");
            return false;
        };
        let path = match choice.path(&keeper.assets) {
            Ok(path) => path,
            Err(error) => {
                self.print(&error.to_string());
                return false;
            }
        };
        let name = match choice {
            LevelChoice::Named(level) => Some(level.name),
            LevelChoice::Path(path) => path.to_str(),
        };
        let Some(name) = name.map(str::to_owned) else {
            self.print(&format!(
                "{}: the path is not UTF-8, so a switch cannot record it",
                path.display()
            ));
            return false;
        };
        match moho_level::level_hash(&path) {
            Ok(hash) => {
                self.queued_switch = Some(LevelSwitch { name, hash });
                true
            }
            Err(error) => {
                self.print(&error.to_string());
                false
            }
        }
    }

    /// Switches to the level `switch` names, or prints why it cannot and keeps the level in play.
    /// Nothing is torn down until the new level has built.
    ///
    /// The new level's first wave is all of the `forced` grade, as a restart's is.
    ///
    /// Returns whether the level changed.
    pub(super) fn apply_switch(&mut self, switch: &LevelSwitch, forced: Option<Grade>) -> bool {
        match self.build_level(switch, forced) {
            Ok((loaded, arena, mode)) => {
                self.enter_level(loaded, arena, mode);
                self.level_name = levels::LEVELS
                    .iter()
                    .find(|level| level.name == switch.name)
                    .map(|level| level.name);
                self.print(&format!("Level: {}", switch.name));
                true
            }
            Err(reason) => {
                tracing::warn!(level = switch.name, reason, "Level switch refused");
                self.print(&reason);
                false
            }
        }
    }

    fn build_level(
        &self,
        switch: &LevelSwitch,
        forced: Option<Grade>,
    ) -> Result<(LoadedLevel, Arc<Arena>, ArenaMode), String> {
        let keeper = self
            .keeper
            .as_ref()
            .ok_or_else(|| "This game cannot switch level".to_owned())?;
        let choice = levels::choose(Some(OsStr::new(&switch.name))).map_err(|e| e.to_string())?;
        let path = choice.path(&keeper.assets).map_err(|e| e.to_string())?;
        let loaded = LoadedLevel::open(&path, Some(&switch.hash), arena_mesh_id(0))
            .map_err(|error| error.to_string())?;
        let markers = ArenaMarkers::from_level(loaded.level())
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let solids = baked_solids(loaded.level(), &keeper.assets)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let arena = Arc::new(
            Arena::from_level(loaded.level(), &markers, solids)
                .map_err(|error| format!("{}: {error}", path.display()))?,
        );
        let gives = arena.give_items();
        let lacking: Vec<&str> = gives
            .iter()
            .filter(|item| !keeper.config.carry.items.contains_key(item))
            .map(ItemId::as_str)
            .collect();
        if !lacking.is_empty() {
            return Err(format!(
                "{}: its posts give items the loaded content lacks: {}",
                path.display(),
                lacking.join(", ")
            ));
        }
        let mut mode = ArenaMode::for_level_forcing(
            Arc::clone(&arena),
            keeper.config.clone(),
            keeper.tuning.clone(),
            forced,
        );
        if let Some(models) = self.stage.held_models() {
            let gaits = |model: &moho_level::Model| {
                crate::body::gaits(model).expect("the held bodies' strides were measured at launch")
            };
            mode = mode
                .with_player_body(Arc::clone(&models.body), gaits(&models.body))
                .with_enemy_body(Arc::clone(&models.full_body), gaits(&models.full_body));
        }
        Ok((loaded, arena, mode))
    }

    /// Swaps the level in play for `arena` and its fresh `mode`: the old level leaves the renderer
    /// at the next flush, and the view, bob and lean start from the new spawn as a restart's do.
    fn enter_level(&mut self, loaded: LoadedLevel, arena: Arc<Arena>, mode: ArenaMode) {
        self.unstage_level();
        self.mode = mode;
        if self.screen.is_overlay() {
            self.enter_play();
        }
        self.previous = self.mode.sim().player();
        self.previous_lean = self.mode.sim().player_lean();
        self.previous_lean_view = self.mode.sim().lean_view_tuning();
        self.previous_kick = self.mode.sim().player_kick();
        self.bob = Bob::REST;
        self.previous_bob = Bob::REST;
        self.lean_side = None;
        self.strip_ticks_left = 0;
        self.check_ticks_left = 0;
        self.check_reading = None;
        self.panel_latch = PlanLatch::default();
        self.queued_inventory = None;
        self.shown_inventory.clear();
        self.selected = None;
        self.stage.status.clear();
        if let Err(error) = self.install_level(loaded, arena) {
            tracing::error!(%error, "Scatter piece refused");
            self.print(&format!("Scatter piece refused: {error}"));
        }
    }

    /// Queues the removal of everything the level in play put in the scene.
    fn unstage_level(&mut self) {
        let arena_ids = if let Some(loaded) = self.loaded.take() {
            loaded.unload()
        } else {
            let len = u32::try_from(self.mode.arena().meshes.len())
                .expect("an arena's mesh count fits a u32");
            WorldMeshRange::new(arena_mesh_id(0), len)
                .expect("a u32 count of ids from id 0 cannot pass u64::MAX")
        };
        let scatter_ids = WorldMeshRange::new(WorldMeshId(SCATTER_MESH_BASE), self.scatter_meshes);
        let controls = self.mode.arena().controls.len();
        let segments: Vec<WorldMeshId> = self.stage.segments.iter().map(|s| s.id).collect();
        let world = self.stage.scene.world_meshes_mut();
        for range in std::iter::once(arena_ids).chain(scatter_ids) {
            world.remove_range(range);
        }
        for id in segments {
            world.remove(id);
        }
        for index in 0..controls {
            world.remove(control_mesh_id(index));
        }
        self.scatter_meshes = 0;
        // The old level's field would otherwise keep placing pieces whose meshes are gone when
        // the next level stages none, or fails to.
        self.stage.scene.scatter_mut().clear();
        self.stage.segments.clear();
        self.stage.grounds.clear();
        self.stage.enemies.clear();
        self.stage.end_tracers();
        // Impact marks and flashes belong to the old level's walls; quality off drops every
        // effect, and the saved quality caps the new level's again.
        let saved = self.debug_settings.as_ref().map_or_else(
            || Prefs::default().effects_quality(),
            |saved| saved.prefs().effects_quality(),
        );
        self.stage.set_effects_quality(0);
        self.stage.set_effects_quality(saved);
        self.stage.scene.reflective_planes_mut().clear();
    }
}
