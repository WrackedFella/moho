//! Preferences management for the game.
//!
//! This module handles loading, saving, and managing user preferences including
//! key bindings, mouse sensitivity, input filtering, audio volumes, and video settings.

mod reader;
#[cfg(test)]
mod scatter_quality_tests;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use reader::{PrefsIssue, PrefsWarning};

/// Window display mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowMode {
    #[default]
    Windowed,
    Fullscreen,
    Borderless,
}

impl WindowMode {
    fn as_str(self) -> &'static str {
        match self {
            WindowMode::Windowed => "Windowed",
            WindowMode::Fullscreen => "Fullscreen",
            WindowMode::Borderless => "Borderless",
        }
    }

    /// Inverse of `as_str`: exact names only.
    fn parse(s: &str) -> Option<Self> {
        [
            WindowMode::Windowed,
            WindowMode::Fullscreen,
            WindowMode::Borderless,
        ]
        .into_iter()
        .find(|mode| mode.as_str() == s)
    }
}

/// Standard resolution presets.
pub const RESOLUTION_PRESETS: &[(&str, (u32, u32))] = &[
    ("1280×720 (HD)", (1280, 720)),
    ("1920×1080 (FHD)", (1920, 1080)),
    ("2560×1440 (QHD)", (2560, 1440)),
    ("3840×2160 (4K)", (3840, 2160)),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    mouse_sensitivity: f32,
    mouse_smoothing: bool,
    invert_mouse_y: bool,
    mouse_acceleration: bool,
    mouse_acceleration_strength: f32,
    // Audio settings (values 0.0 to 10.0)
    audio_master_volume: f32,
    audio_sound_effect_volume: f32,
    audio_music_volume: f32,
    audio_ui_volume: f32,
    audio_voice_volume: f32,
    // Graphics settings
    graphics_shadow_quality: u32, // 0=Off, 1=Low, 2=Medium, 3=High, 4=Ultra
    graphics_ssao_quality: u32,   // 0=Off, 1=Low, 2=Medium, 3=High, 4=Ultra
    graphics_effects_quality: u32, // 0=Off, 1=Low, 2=Medium, 3=High, 4=Ultra
    graphics_bloom: u32,          // 0=Off, 1=Low, 2=High
    graphics_reflections: u32,    // 0=Off, 1=Low, 2=High
    graphics_brightness: f32,
    graphics_auto_exposure: bool,
    graphics_mirror_quality: u32,  // 0=Off, 1=Half, 2=Full
    graphics_scatter_quality: u32, // 1=Low, 2=Medium, 3=High, 4=Ultra
    // Video settings
    window_mode: WindowMode,
    window_resolution: (u32, u32),
    vsync: bool,
    fps_max: u32,
    // World / streaming settings
    world_load_radius: u32,
    world_unload_radius: u32,
    world_chunks_per_frame: u32,
    bindings: BTreeMap<String, String>,
    action_modes: BTreeMap<String, String>,
    debug: BTreeMap<String, String>,
    game: BTreeMap<String, String>,
    content_mods: Vec<String>,
}

const MAX_GRAPHICS_QUALITY: u32 = 4;
const MAX_BLOOM_QUALITY: u32 = 2;
const MAX_REFLECTION_QUALITY: u32 = 2;
const MAX_MIRROR_QUALITY: u32 = 2;
/// Brightness is a linear exposure multiplier.
const MIN_BRIGHTNESS: f32 = 0.5;
const MAX_BRIGHTNESS: f32 = 2.0;
const DEFAULT_BRIGHTNESS: f32 = 1.0;
/// Scatter detail has no Off: its levels are 1 (Low) to [`MAX_GRAPHICS_QUALITY`] (Ultra).
const MIN_SCATTER_QUALITY: u32 = 1;
const DEFAULT_SCATTER_QUALITY: u32 = 3;

/// Why a name or value for a game-owned section was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PrefsValueError {
    #[error("name {0:?} must be non-empty lowercase letters, digits or underscores")]
    InvalidName(String),
    #[error("value {0:?} must be non-empty, unpadded and free of ';', '#' and line breaks")]
    InvalidValue(String),
}

fn check_name_and_value(name: &str, value: &str) -> Result<(), PrefsValueError> {
    let name_ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !name_ok {
        return Err(PrefsValueError::InvalidName(name.to_owned()));
    }
    // The INI reader trims values and treats `;` and `#` as comments.
    let value_ok =
        !value.is_empty() && value.trim() == value && !value.contains([';', '#', '\r', '\n']);
    if !value_ok {
        return Err(PrefsValueError::InvalidValue(value.to_owned()));
    }
    Ok(())
}

impl Prefs {
    /// The value a game stored under `name` in `[game]`, if any.
    pub fn game_value(&self, name: &str) -> Option<&str> {
        self.game.get(name).map(String::as_str)
    }

    /// Stores a game's own value.
    ///
    /// # Errors
    /// Refuses a name or value that would not read back exactly; prefs stay unchanged.
    pub fn set_game_value(&mut self, name: &str, value: &str) -> Result<(), PrefsValueError> {
        check_name_and_value(name, value)?;
        self.game.insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    /// The value a game stored under `name` in `[debug]`, if any.
    pub fn debug_value(&self, name: &str) -> Option<&str> {
        self.debug.get(name).map(String::as_str)
    }

    /// Stores a game's debug value.
    ///
    /// # Errors
    /// Refuses a name or value that would not read back exactly; prefs stay unchanged.
    pub fn set_debug_value(&mut self, name: &str, value: &str) -> Result<(), PrefsValueError> {
        check_name_and_value(name, value)?;
        self.debug.insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    /// The raw `[bindings]` section: action name to unparsed value.
    pub fn bindings(&self) -> &BTreeMap<String, String> {
        &self.bindings
    }

    pub fn set_bindings(&mut self, section: BTreeMap<String, String>) {
        self.bindings = section;
    }

    /// The raw `[action_modes]` section: action name to unparsed mode.
    pub fn action_modes(&self) -> &BTreeMap<String, String> {
        &self.action_modes
    }

    pub fn set_action_modes(&mut self, section: BTreeMap<String, String>) {
        self.action_modes = section;
    }

    /// The content mod names to load after the base root, in load order.
    pub fn content_mods(&self) -> &[String] {
        &self.content_mods
    }

    /// Replaces the content mod list. Names are saved comma-separated, so a name holding a
    /// comma or edge whitespace does not read back as itself.
    pub fn set_content_mods(&mut self, mods: Vec<String>) {
        self.content_mods = mods;
    }

    // --- Scalar getters ---

    pub fn mouse_sensitivity(&self) -> f32 {
        self.mouse_sensitivity
    }
    pub fn mouse_smoothing(&self) -> bool {
        self.mouse_smoothing
    }
    pub fn invert_mouse_y(&self) -> bool {
        self.invert_mouse_y
    }
    pub fn mouse_acceleration(&self) -> bool {
        self.mouse_acceleration
    }
    pub fn mouse_acceleration_strength(&self) -> f32 {
        self.mouse_acceleration_strength
    }
    pub fn master_volume(&self) -> f32 {
        self.audio_master_volume
    }
    pub fn sound_effect_volume(&self) -> f32 {
        self.audio_sound_effect_volume
    }
    pub fn music_volume(&self) -> f32 {
        self.audio_music_volume
    }
    pub fn ui_volume(&self) -> f32 {
        self.audio_ui_volume
    }
    pub fn voice_volume(&self) -> f32 {
        self.audio_voice_volume
    }
    pub fn shadow_quality(&self) -> u32 {
        self.graphics_shadow_quality
    }
    pub fn ssao_quality(&self) -> u32 {
        self.graphics_ssao_quality
    }
    /// Bloom quality: 0=Off, 1=Low, 2=High.
    pub fn bloom(&self) -> u32 {
        self.graphics_bloom
    }
    /// Scene exposure multiplier, within `0.5..=2.0`.
    pub fn brightness(&self) -> f32 {
        self.graphics_brightness
    }
    /// Whether exposure adapts to the scene's brightness.
    pub fn auto_exposure(&self) -> bool {
        self.graphics_auto_exposure
    }
    /// Mirror detail: 0=Off, 1=Half resolution, 2=Full.
    pub fn mirror_quality(&self) -> u32 {
        self.graphics_mirror_quality
    }
    pub fn world_load_radius(&self) -> u32 {
        self.world_load_radius
    }
    pub fn world_unload_radius(&self) -> u32 {
        self.world_unload_radius
    }
    pub fn world_chunks_per_frame(&self) -> u32 {
        self.world_chunks_per_frame
    }
    pub fn window_mode(&self) -> WindowMode {
        self.window_mode
    }
    pub fn window_resolution(&self) -> (u32, u32) {
        self.window_resolution
    }
    /// Whether presented frames wait for the display refresh.
    pub fn vsync(&self) -> bool {
        self.vsync
    }
    /// Frame-rate cap applied while vsync is off; 0 is uncapped.
    pub fn fps_max(&self) -> u32 {
        self.fps_max
    }
    /// The frame-rate cap these prefs ask for: none while vsync paces frames or
    /// `fps_max` is 0.
    pub fn frame_cap(&self) -> Option<std::num::NonZeroU32> {
        if self.vsync {
            None
        } else {
            std::num::NonZeroU32::new(self.fps_max)
        }
    }

    // --- Mutable accessors (for egui widget binding) ---

    pub fn mouse_sensitivity_mut(&mut self) -> &mut f32 {
        &mut self.mouse_sensitivity
    }
    pub fn mouse_smoothing_mut(&mut self) -> &mut bool {
        &mut self.mouse_smoothing
    }
    pub fn invert_mouse_y_mut(&mut self) -> &mut bool {
        &mut self.invert_mouse_y
    }
    pub fn mouse_acceleration_mut(&mut self) -> &mut bool {
        &mut self.mouse_acceleration
    }
    pub fn mouse_acceleration_strength_mut(&mut self) -> &mut f32 {
        &mut self.mouse_acceleration_strength
    }
    pub fn master_volume_mut(&mut self) -> &mut f32 {
        &mut self.audio_master_volume
    }
    pub fn sound_effect_volume_mut(&mut self) -> &mut f32 {
        &mut self.audio_sound_effect_volume
    }
    pub fn music_volume_mut(&mut self) -> &mut f32 {
        &mut self.audio_music_volume
    }
    pub fn ui_volume_mut(&mut self) -> &mut f32 {
        &mut self.audio_ui_volume
    }
    pub fn voice_volume_mut(&mut self) -> &mut f32 {
        &mut self.audio_voice_volume
    }

    // --- Validated setters ---

    pub fn set_shadow_quality(&mut self, quality: u32) {
        self.graphics_shadow_quality = quality.min(MAX_GRAPHICS_QUALITY);
    }

    pub fn effects_quality(&self) -> u32 {
        self.graphics_effects_quality
    }

    pub fn set_effects_quality(&mut self, quality: u32) {
        self.graphics_effects_quality = quality.min(MAX_GRAPHICS_QUALITY);
    }

    pub fn set_ssao_quality(&mut self, quality: u32) {
        self.graphics_ssao_quality = quality.min(MAX_GRAPHICS_QUALITY);
    }

    /// Scatter detail: 1=Low, 2=Medium, 3=High, 4=Ultra.
    pub fn scatter_quality(&self) -> u32 {
        self.graphics_scatter_quality
    }

    /// Stores the scatter detail, clamped to `1..=4`: there is no Off level.
    pub fn set_scatter_quality(&mut self, quality: u32) {
        self.graphics_scatter_quality = quality.clamp(MIN_SCATTER_QUALITY, MAX_GRAPHICS_QUALITY);
    }

    /// Stores the bloom quality, clamped to `0..=2`.
    pub fn set_bloom(&mut self, quality: u32) {
        self.graphics_bloom = quality.min(MAX_BLOOM_QUALITY);
    }

    /// Screen-space reflections: 0=Off, 1=Low, 2=High.
    pub fn reflections(&self) -> u32 {
        self.graphics_reflections
    }

    /// Stores the reflection quality, clamped to `0..=2`.
    pub fn set_reflections(&mut self, quality: u32) {
        self.graphics_reflections = quality.min(MAX_REFLECTION_QUALITY);
    }

    /// Stores whether exposure adapts to the scene's brightness.
    pub fn set_auto_exposure(&mut self, on: bool) {
        self.graphics_auto_exposure = on;
    }

    /// Stores the mirror detail, clamped to `0..=2`.
    pub fn set_mirror_quality(&mut self, quality: u32) {
        self.graphics_mirror_quality = quality.min(MAX_MIRROR_QUALITY);
    }

    /// Stores the scene exposure multiplier, clamped to `0.5..=2.0`; NaN gives the default.
    pub fn set_brightness(&mut self, brightness: f32) {
        self.graphics_brightness = if brightness.is_nan() {
            DEFAULT_BRIGHTNESS
        } else {
            brightness.clamp(MIN_BRIGHTNESS, MAX_BRIGHTNESS)
        };
    }

    pub fn set_window_mode(&mut self, mode: WindowMode) {
        self.window_mode = mode;
    }

    pub fn set_window_resolution(&mut self, width: u32, height: u32) {
        self.window_resolution = (width, height);
    }

    pub fn vsync_mut(&mut self) -> &mut bool {
        &mut self.vsync
    }

    pub fn fps_max_mut(&mut self) -> &mut u32 {
        &mut self.fps_max
    }

    pub fn set_vsync(&mut self, on: bool) {
        self.vsync = on;
    }

    pub fn set_fps_max(&mut self, fps: u32) {
        self.fps_max = fps;
    }

    // --- Builder methods (for construction in tests) ---

    pub fn with_mouse_sensitivity(mut self, v: f32) -> Self {
        self.mouse_sensitivity = v;
        self
    }
    pub fn with_mouse_smoothing(mut self, v: bool) -> Self {
        self.mouse_smoothing = v;
        self
    }
    pub fn with_invert_mouse_y(mut self, v: bool) -> Self {
        self.invert_mouse_y = v;
        self
    }
    pub fn with_mouse_acceleration(mut self, v: bool) -> Self {
        self.mouse_acceleration = v;
        self
    }
    pub fn with_mouse_acceleration_strength(mut self, v: f32) -> Self {
        self.mouse_acceleration_strength = v;
        self
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            mouse_sensitivity: 3.0,
            mouse_smoothing: false,
            invert_mouse_y: false,
            mouse_acceleration: false,
            mouse_acceleration_strength: 0.04,
            // Audio volumes use a 0 to 10 scale
            audio_master_volume: 10.0,
            audio_sound_effect_volume: 8.0,
            audio_music_volume: 6.0,
            audio_ui_volume: 7.0,
            audio_voice_volume: 9.0,
            // Default graphics settings (High)
            graphics_shadow_quality: 3,
            graphics_ssao_quality: 3,
            graphics_effects_quality: 3,
            graphics_bloom: MAX_BLOOM_QUALITY,
            graphics_reflections: MAX_REFLECTION_QUALITY,
            graphics_brightness: DEFAULT_BRIGHTNESS,
            graphics_auto_exposure: true,
            graphics_mirror_quality: MAX_MIRROR_QUALITY,
            graphics_scatter_quality: DEFAULT_SCATTER_QUALITY,
            // Default video settings
            window_mode: WindowMode::Windowed,
            window_resolution: (1920, 1080),
            vsync: true,
            fps_max: 300,
            // Default streaming settings
            world_load_radius: 8,
            world_unload_radius: 12,
            world_chunks_per_frame: 4,
            bindings: BTreeMap::new(),
            action_modes: BTreeMap::new(),
            debug: BTreeMap::new(),
            game: BTreeMap::new(),
            content_mods: Vec::new(),
        }
    }
}

impl Prefs {
    pub fn config_path() -> PathBuf {
        PathBuf::from("config/prefs.ini")
    }

    /// Load preferences from config/prefs.ini, logging a warning for each fallback.
    pub fn load() -> Self {
        let (prefs, warnings) = Self::load_from(&Self::config_path());
        for w in warnings {
            tracing::warn!(warning = %w, "Preferences load fallback");
        }
        prefs
    }

    pub fn to_ini_string(&self) -> String {
        let mut text = format!(
            "[prefs]\n\
             mouse_sensitivity={mouse_sensitivity}\n\
             mouse_smoothing={mouse_smoothing}\n\
             invert_mouse_y={invert_mouse_y}\n\
             mouse_acceleration={mouse_acceleration}\n\
             mouse_acceleration_strength={mouse_acceleration_strength}\n\
             \n[audio]\n\
             master_volume={master:.1}\n\
             sound_effect_volume={sfx:.1}\n\
             music_volume={music:.1}\n\
             ui_volume={ui:.1}\n\
             voice_volume={voice:.1}\n\
             \n[graphics]\n\
             shadow_quality={shadow}\n\
             ssao_quality={ssao}\n\
             effects_quality={effects}\n\
             bloom={bloom}\n\
             reflections={reflections}\n\
             brightness={brightness:.2}\n\
             auto_exposure={auto_exposure}\n\
             mirror_quality={mirror}\n\
             scatter_quality={scatter}\n\
             \n[video]\n\
             window_mode={window_mode}\n\
             window_width={width}\n\
             window_height={height}\n\
             vsync={vsync}\n\
             fps_max={fps_max}\n\
             \n[world]\n\
             load_radius={load}\n\
             unload_radius={unload}\n\
             chunks_per_frame={chunks}\n",
            mouse_sensitivity = self.mouse_sensitivity,
            mouse_smoothing = self.mouse_smoothing,
            invert_mouse_y = self.invert_mouse_y,
            mouse_acceleration = self.mouse_acceleration,
            mouse_acceleration_strength = self.mouse_acceleration_strength,
            master = self.audio_master_volume,
            sfx = self.audio_sound_effect_volume,
            music = self.audio_music_volume,
            ui = self.audio_ui_volume,
            voice = self.audio_voice_volume,
            shadow = self.graphics_shadow_quality,
            ssao = self.graphics_ssao_quality,
            effects = self.graphics_effects_quality,
            bloom = self.graphics_bloom,
            reflections = self.graphics_reflections,
            brightness = self.graphics_brightness,
            auto_exposure = self.graphics_auto_exposure,
            mirror = self.graphics_mirror_quality,
            scatter = self.graphics_scatter_quality,
            window_mode = self.window_mode.as_str(),
            width = self.window_resolution.0,
            height = self.window_resolution.1,
            vsync = self.vsync,
            fps_max = self.fps_max,
            load = self.world_load_radius,
            unload = self.world_unload_radius,
            chunks = self.world_chunks_per_frame,
        );
        if !self.content_mods.is_empty() {
            text.push_str("\n[content]\nmods=");
            text.push_str(&self.content_mods.join(","));
            text.push('\n');
        }
        for (section, map) in [
            ("bindings", &self.bindings),
            ("action_modes", &self.action_modes),
            ("debug", &self.debug),
            ("game", &self.game),
        ] {
            if !map.is_empty() {
                text.push_str("\n[");
                text.push_str(section);
                text.push_str("]\n");
                text.extend(map.iter().map(|(key, value)| format!("{key}={value}\n")));
            }
        }
        text
    }

    pub fn save(&self) -> Result<(), std::io::Error> {
        self.save_to(&Self::config_path())
    }

    /// Write the preferences to `path`, creating its parent directory.
    ///
    /// # Errors
    /// Returns the I/O error if the directory or file cannot be written.
    pub fn save_to(&self, path: &Path) -> Result<(), std::io::Error> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, self.to_ini_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Restores the working directory when dropped, even if the test panics.
    struct CwdGuard(PathBuf);

    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    /// `load` and `save` read and write the working-directory-relative `config_path()`.
    /// No other test depends on the working directory, and nextest runs each test in
    /// its own process.
    #[test]
    fn save_then_load_round_trips_through_config_path() {
        let dir = tempfile::tempdir().unwrap();
        let _restore = CwdGuard(std::env::current_dir().unwrap());
        std::env::set_current_dir(dir.path()).unwrap();
        let mut prefs = Prefs::default();
        *prefs.mouse_sensitivity_mut() = 2.5;
        prefs.set_window_mode(WindowMode::Fullscreen);

        prefs.save().unwrap();
        let loaded = Prefs::load();

        assert!(dir.path().join("config/prefs.ini").is_file());
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn brightness_defaults_to_one() {
        assert_eq!(Prefs::default().brightness(), 1.0);
    }

    #[test]
    fn brightness_round_trips() {
        for brightness in [0.5, 0.75, 1.0, 1.5, 2.0] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config").join("prefs.ini");
            let mut prefs = Prefs::default();
            prefs.set_brightness(brightness);

            prefs.save_to(&path).unwrap();
            let (loaded, warnings) = Prefs::load_from(&path);

            assert_eq!(warnings, vec![], "brightness {brightness}");
            assert_eq!(loaded.brightness(), brightness);
            assert!(
                prefs
                    .to_ini_string()
                    .contains(&format!("brightness={brightness:.2}\n"))
            );
        }
    }

    #[test]
    fn brightness_clamps_to_range() {
        let mut prefs = Prefs::default();

        prefs.set_brightness(0.1);
        let low = prefs.brightness();
        prefs.set_brightness(9.0);
        let high = prefs.brightness();
        prefs.set_brightness(f32::NAN);
        let nan = prefs.brightness();

        assert_eq!(low, 0.5);
        assert_eq!(high, 2.0);
        assert_eq!(nan, 1.0);
    }

    #[test]
    fn bloom_defaults_to_high() {
        assert_eq!(Prefs::default().bloom(), 2);
    }

    #[test]
    fn bloom_round_trips() {
        for quality in [0, 1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config").join("prefs.ini");
            let mut prefs = Prefs::default();
            prefs.set_bloom(quality);

            prefs.save_to(&path).unwrap();
            let (loaded, warnings) = Prefs::load_from(&path);

            assert_eq!(warnings, vec![], "bloom {quality}");
            assert_eq!(loaded.bloom(), quality);
            assert!(
                prefs
                    .to_ini_string()
                    .contains(&format!("bloom={quality}\n"))
            );
        }
    }

    #[test]
    fn auto_exposure_defaults_to_on() {
        assert!(Prefs::default().auto_exposure());
    }

    #[test]
    fn auto_exposure_round_trips() {
        for on in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config").join("prefs.ini");
            let mut prefs = Prefs::default();
            prefs.set_auto_exposure(on);

            prefs.save_to(&path).unwrap();
            let (loaded, warnings) = Prefs::load_from(&path);

            assert_eq!(warnings, vec![], "auto_exposure {on}");
            assert_eq!(loaded.auto_exposure(), on);
            assert!(
                prefs
                    .to_ini_string()
                    .contains(&format!("auto_exposure={on}\n"))
            );
        }
    }

    #[test]
    fn auto_exposure_reads_as_on_when_the_key_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.ini");
        std::fs::write(&path, "[graphics]\nbloom=1\n").unwrap();

        let (loaded, _) = Prefs::load_from(&path);

        assert!(loaded.auto_exposure());
    }

    #[test]
    fn bloom_clamps_to_high() {
        let mut prefs = Prefs::default();

        prefs.set_bloom(3);
        let above = prefs.bloom();
        prefs.set_bloom(u32::MAX);
        let max = prefs.bloom();

        assert_eq!(above, 2);
        assert_eq!(max, 2);
    }

    #[test]
    fn reflections_defaults_to_high() {
        assert_eq!(Prefs::default().reflections(), 2);
    }

    #[test]
    fn reflections_round_trips() {
        for quality in [0, 1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config").join("prefs.ini");
            let mut prefs = Prefs::default();
            prefs.set_reflections(quality);

            prefs.save_to(&path).unwrap();
            let (loaded, warnings) = Prefs::load_from(&path);

            assert_eq!(warnings, vec![], "reflections {quality}");
            assert_eq!(loaded.reflections(), quality);
            assert!(
                prefs
                    .to_ini_string()
                    .contains(&format!("reflections={quality}\n"))
            );
        }
    }

    #[test]
    fn reflections_clamps_to_high() {
        let mut prefs = Prefs::default();

        prefs.set_reflections(3);
        let above = prefs.reflections();
        prefs.set_reflections(u32::MAX);
        let max = prefs.reflections();

        assert_eq!(above, 2);
        assert_eq!(max, 2);
    }

    #[test]
    fn mirror_quality_defaults_to_full() {
        assert_eq!(Prefs::default().mirror_quality(), 2);
    }

    #[test]
    fn mirror_quality_round_trips() {
        for quality in [0, 1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config").join("prefs.ini");
            let mut prefs = Prefs::default();
            prefs.set_mirror_quality(quality);

            prefs.save_to(&path).unwrap();
            let (loaded, warnings) = Prefs::load_from(&path);

            assert_eq!(warnings, vec![], "mirror_quality {quality}");
            assert_eq!(loaded.mirror_quality(), quality);
            assert!(
                prefs
                    .to_ini_string()
                    .contains(&format!("mirror_quality={quality}\n"))
            );
        }
    }

    #[test]
    fn mirror_quality_clamps_to_full() {
        let mut prefs = Prefs::default();

        prefs.set_mirror_quality(3);
        let above = prefs.mirror_quality();
        prefs.set_mirror_quality(u32::MAX);
        let max = prefs.mirror_quality();

        assert_eq!(above, 2);
        assert_eq!(max, 2);
    }

    #[test]
    fn mirror_quality_reads_as_full_when_the_key_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.ini");
        std::fs::write(&path, "[graphics]\nbloom=1\n").unwrap();

        let (loaded, _) = Prefs::load_from(&path);

        assert_eq!(loaded.mirror_quality(), 2);
    }

    #[test]
    fn mirror_quality_in_the_file_is_clamped_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.ini");
        std::fs::write(&path, "[graphics]\nmirror_quality=9\n").unwrap();

        let (loaded, _) = Prefs::load_from(&path);

        assert_eq!(loaded.mirror_quality(), 2);
    }

    #[test]
    fn effects_quality_round_trips_through_the_file() {
        for quality in 0..=4 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config").join("prefs.ini");
            let mut prefs = Prefs::default();
            prefs.set_effects_quality(quality);

            prefs.save_to(&path).unwrap();
            let (loaded, warnings) = Prefs::load_from(&path);

            assert_eq!(warnings, vec![], "effects_quality {quality}");
            assert_eq!(loaded.effects_quality(), quality);
            assert!(
                prefs
                    .to_ini_string()
                    .contains(&format!("effects_quality={quality}\n"))
            );
        }
    }

    #[test]
    fn effects_quality_defaults_to_high_and_clamps_to_ultra() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.ini");
        let absent = dir.path().join("absent.ini");
        let over = dir.path().join("over.ini");
        fs::write(&absent, "[graphics]\nssao_quality=1\n").unwrap();
        fs::write(&over, "[graphics]\neffects_quality=9\n").unwrap();

        let default = Prefs::default().effects_quality();
        let from_missing_file = Prefs::load_from(&missing).0.effects_quality();
        let from_absent_key = Prefs::load_from(&absent).0.effects_quality();
        let from_over_range = Prefs::load_from(&over).0.effects_quality();
        let mut prefs = Prefs::default();
        prefs.set_effects_quality(u32::MAX);

        assert_eq!(default, 3);
        assert_eq!(from_missing_file, 3);
        assert_eq!(from_absent_key, 3);
        assert_eq!(from_over_range, 4);
        assert_eq!(prefs.effects_quality(), 4);
    }

    #[test]
    fn vsync_is_on_by_default() {
        assert!(Prefs::default().vsync());
    }

    #[test]
    fn fps_max_is_300_by_default() {
        assert_eq!(Prefs::default().fps_max(), 300);
    }

    #[test]
    fn frame_cap_is_none_while_vsync_is_on_even_with_fps_max_set() {
        let mut prefs = Prefs::default();
        prefs.set_vsync(true);
        prefs.set_fps_max(144);

        assert_eq!(prefs.frame_cap(), None);
    }

    #[test]
    fn frame_cap_is_none_when_vsync_is_off_and_fps_max_is_zero() {
        let mut prefs = Prefs::default();
        prefs.set_vsync(false);
        prefs.set_fps_max(0);

        assert_eq!(prefs.frame_cap(), None);
    }

    #[test]
    fn frame_cap_is_fps_max_when_vsync_is_off() {
        let mut prefs = Prefs::default();
        prefs.set_vsync(false);

        prefs.set_fps_max(144);
        let custom = prefs.frame_cap();
        prefs.set_fps_max(300);
        let default_cap = prefs.frame_cap();

        assert_eq!(custom, std::num::NonZeroU32::new(144));
        assert_eq!(default_cap, std::num::NonZeroU32::new(300));
    }

    #[test]
    fn vsync_mut_edits_are_visible_through_vsync() {
        let mut prefs = Prefs::default();

        *prefs.vsync_mut() = false;
        let after_off = prefs.vsync();
        *prefs.vsync_mut() = true;
        let after_on = prefs.vsync();

        assert!(!after_off);
        assert!(after_on);
    }

    #[test]
    fn fps_max_mut_edits_are_visible_through_fps_max() {
        let mut prefs = Prefs::default();

        *prefs.fps_max_mut() = 144;

        assert_eq!(prefs.fps_max(), 144);
    }

    #[test]
    fn video_setters_replace_the_defaults() {
        let mut prefs = Prefs::default();

        prefs.set_vsync(false);
        prefs.set_fps_max(0);

        assert!(!prefs.vsync());
        assert_eq!(prefs.fps_max(), 0);
    }

    #[test]
    fn default_prefs_have_mouse_smoothing_off() {
        assert!(!Prefs::default().mouse_smoothing());
    }

    #[test]
    fn defaults_hold_source_sensitivity_three() {
        assert_eq!(Prefs::default().mouse_sensitivity(), 3.0);
    }

    #[test]
    fn default_prefs_have_invert_mouse_y_off() {
        assert!(!Prefs::default().invert_mouse_y());
    }

    #[test]
    fn acceleration_is_off_by_default() {
        let prefs = Prefs::default();

        assert!(!prefs.mouse_acceleration());
        assert_eq!(prefs.mouse_acceleration_strength(), 0.04);
    }

    #[test]
    fn with_invert_mouse_y_sets_the_flag() {
        assert!(Prefs::default().with_invert_mouse_y(true).invert_mouse_y());
        assert!(
            !Prefs::default()
                .with_invert_mouse_y(true)
                .with_invert_mouse_y(false)
                .invert_mouse_y()
        );
    }

    #[test]
    fn invert_mouse_y_mut_edits_the_flag() {
        let mut prefs = Prefs::default();

        *prefs.invert_mouse_y_mut() = true;

        assert!(prefs.invert_mouse_y());
    }

    #[test]
    fn mouse_acceleration_mut_edits_the_flag() {
        let mut prefs = Prefs::default().with_mouse_acceleration(false);

        *prefs.mouse_acceleration_mut() = true;
        let after_enable = prefs.mouse_acceleration();
        *prefs.mouse_acceleration_mut() = false;

        assert!(after_enable);
        assert!(!prefs.mouse_acceleration());
    }

    #[test]
    fn mouse_acceleration_strength_mut_edits_the_value() {
        let mut prefs = Prefs::default();

        *prefs.mouse_acceleration_strength_mut() = 0.25;

        assert_eq!(prefs.mouse_acceleration_strength(), 0.25);
    }

    #[test]
    fn with_mouse_sensitivity_sets_the_value() {
        let prefs = Prefs::default().with_mouse_sensitivity(2.5);

        assert_eq!(prefs.mouse_sensitivity(), 2.5);
    }

    #[test]
    fn with_mouse_smoothing_sets_the_flag() {
        assert!(
            Prefs::default()
                .with_mouse_smoothing(true)
                .mouse_smoothing()
        );
        assert!(
            !Prefs::default()
                .with_mouse_smoothing(true)
                .with_mouse_smoothing(false)
                .mouse_smoothing()
        );
    }

    #[test]
    fn window_mode_parse_accepts_only_exact_names() {
        let cases = [
            ("Windowed", Some(WindowMode::Windowed)),
            ("Fullscreen", Some(WindowMode::Fullscreen)),
            ("Borderless", Some(WindowMode::Borderless)),
            ("windowed", None),
            ("fullscreen", None),
            ("unknown", None),
            ("", None),
        ];

        for (input, expected) in cases {
            assert_eq!(WindowMode::parse(input), expected, "input {input:?}");
        }
    }

    #[test]
    fn bindings_section_round_trips() {
        let raw: BTreeMap<String, String> = [
            ("move_forward", "Z"),
            ("jump", "Unbound"),
            ("sprint", "Shift, Ctrl"),
            ("not_an_action", "Banana"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let mut prefs = Prefs::default();
        prefs.set_bindings(raw.clone());

        let (parsed, issues) = Prefs::parse(&prefs.to_ini_string());

        assert_eq!(issues, vec![]);
        assert_eq!(parsed.bindings(), &raw);
    }

    #[test]
    fn action_modes_section_round_trips() {
        let raw: BTreeMap<String, String> = [
            ("sprint", "toggle"),
            ("crouch", "Hold"),
            ("not_an_action", "sometimes"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let mut prefs = Prefs::default();
        prefs.set_action_modes(raw.clone());

        let (parsed, issues) = Prefs::parse(&prefs.to_ini_string());

        assert_eq!(issues, vec![]);
        assert_eq!(parsed.action_modes(), &raw);
        assert!(parsed.bindings().is_empty());
    }

    #[test]
    fn no_action_modes_section_is_written_when_empty() {
        let text = Prefs::default().to_ini_string();

        assert!(!text.contains("[action_modes]"), "{text}");
    }

    #[test]
    fn hand_written_action_modes_section_is_read_verbatim() {
        let (prefs, issues) = Prefs::parse("[action_modes]\nsprint = Toggle\n");

        assert_eq!(issues, vec![]);
        assert_eq!(
            prefs.action_modes().get("sprint").map(String::as_str),
            Some("Toggle")
        );
    }

    #[test]
    fn a_debug_value_survives_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config").join("game.ini");
        let mut prefs = Prefs::default();
        prefs.set_debug_value("god", "1").unwrap();

        prefs.save_to(&path).unwrap();
        let (loaded, warnings) = Prefs::load_from(&path);

        assert_eq!(warnings, vec![]);
        assert_eq!(loaded.debug_value("god"), Some("1"));
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn storing_a_debug_value_again_overwrites_it() {
        let mut prefs = Prefs::default();
        prefs.set_debug_value("god", "0").unwrap();
        prefs.set_debug_value("tgm", "1").unwrap();

        prefs.set_debug_value("god", "1").unwrap();
        assert_eq!(prefs.debug_value("god"), Some("1"));

        prefs.set_debug_value("tgm", "0").unwrap();
        assert_eq!(prefs.debug_value("tgm"), Some("0"));
        assert_eq!(prefs.debug_value("god"), Some("1"));
    }

    #[test]
    fn an_unstored_debug_value_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.ini");
        let mut prefs = Prefs::default();
        assert_eq!(prefs.debug_value("god"), None);
        prefs.set_debug_value("tgm", "on").unwrap();
        prefs.save_to(&path).unwrap();

        let (loaded, _) = Prefs::load_from(&path);

        assert_eq!(loaded.debug_value("god"), None);
        assert_eq!(loaded.debug_value("tgm"), Some("on"));
    }

    const BAD_NAMES: [&str; 8] = ["God", "a b", "", "a-b", "a=b", "a;b", "é", "a\n"];
    const BAD_VALUES: [&str; 10] = [
        "", "a;b", "a#b", "a\nb", "a\rb", " 1", "1 ", "\t1", "1\n", "  ",
    ];

    #[test]
    fn invalid_debug_value_is_refused() {
        let mut prefs = Prefs::default();
        prefs.set_debug_value("kept", "yes").unwrap();
        let before = prefs.clone();

        for name in BAD_NAMES {
            let result = prefs.set_debug_value(name, "1");

            assert!(
                matches!(result, Err(PrefsValueError::InvalidName(_))),
                "name {name:?}: {result:?}"
            );
            assert_eq!(prefs, before, "name {name:?} changed prefs");
        }
        for value in BAD_VALUES {
            let result = prefs.set_debug_value("kept", value);

            assert!(
                matches!(result, Err(PrefsValueError::InvalidValue(_))),
                "value {value:?}: {result:?}"
            );
            assert_eq!(prefs, before, "value {value:?} changed prefs");
        }
    }

    #[test]
    fn invalid_game_value_is_refused() {
        let mut prefs = Prefs::default();
        prefs.set_game_value("kept", "yes").unwrap();
        let before = prefs.clone();

        for name in BAD_NAMES {
            let result = prefs.set_game_value(name, "1");

            assert!(
                matches!(result, Err(PrefsValueError::InvalidName(_))),
                "name {name:?}: {result:?}"
            );
            assert_eq!(prefs, before, "name {name:?} changed prefs");
        }
        for value in BAD_VALUES {
            let result = prefs.set_game_value("kept", value);

            assert!(
                matches!(result, Err(PrefsValueError::InvalidValue(_))),
                "value {value:?}: {result:?}"
            );
            assert_eq!(prefs, before, "value {value:?} changed prefs");
        }
        assert_eq!(prefs.game_value("kept"), Some("yes"));
    }

    #[test]
    fn no_game_section_is_written_when_empty() {
        let text = Prefs::default().to_ini_string();

        assert!(!text.contains("[debug]"), "{text}");
    }

    #[test]
    fn a_game_value_survives_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config").join("game.ini");
        let mut prefs = Prefs::default();
        prefs.set_game_value("head_bob", "25").unwrap();

        prefs.save_to(&path).unwrap();
        let (loaded, warnings) = Prefs::load_from(&path);
        let text = fs::read_to_string(&path).unwrap();

        assert_eq!(warnings, vec![]);
        assert_eq!(loaded.game_value("head_bob"), Some("25"));
        assert_eq!(loaded, prefs);
        assert!(text.contains("\n[game]\nhead_bob=25\n"), "{text}");
    }

    #[test]
    fn game_and_debug_values_are_separate() {
        let mut prefs = Prefs::default();
        prefs.set_game_value("head_bob", "25").unwrap();
        prefs.set_debug_value("head_bob", "1").unwrap();

        let (loaded, issues) = Prefs::parse(&prefs.to_ini_string());

        assert_eq!(issues, vec![]);
        assert_eq!(prefs.game_value("head_bob"), Some("25"));
        assert_eq!(prefs.debug_value("head_bob"), Some("1"));
        assert_eq!(loaded.game_value("head_bob"), Some("25"));
        assert_eq!(loaded.debug_value("head_bob"), Some("1"));
    }

    #[test]
    fn no_game_values_writes_no_game_section() {
        let mut prefs = Prefs::default();
        prefs.set_debug_value("god", "1").unwrap();

        let without = prefs.to_ini_string();
        prefs.set_game_value("head_bob", "25").unwrap();
        let with = prefs.to_ini_string();

        assert!(without.contains("[debug]"), "{without}");
        assert!(!without.contains("[game]"), "{without}");
        assert!(
            !Prefs::default().to_ini_string().contains("[game]"),
            "defaults wrote a [game] section"
        );
        let debug_at = with.find("[debug]").expect("a [debug] section");
        let game_at = with.find("[game]").expect("a [game] section");
        assert!(game_at > debug_at, "[game] follows [debug]: {with}");
    }

    #[test]
    fn content_mods_round_trip_through_ini() {
        let mods = vec!["heavy".to_owned(), "light".to_owned()];
        let mut prefs = Prefs::default();
        prefs.set_content_mods(mods.clone());

        let text = prefs.to_ini_string();
        let (parsed, issues) = Prefs::parse(&text);

        assert!(text.contains("[content]"), "{text}");
        assert_eq!(issues, vec![]);
        assert_eq!(parsed.content_mods(), mods.as_slice());
        assert_eq!(parsed, prefs);
    }

    #[test]
    fn default_prefs_write_no_content_section() {
        let prefs = Prefs::default();

        let text = prefs.to_ini_string();

        assert!(prefs.content_mods().is_empty());
        assert!(!text.contains("[content]"), "{text}");
        assert!(!text.contains("mods"), "{text}");
    }

    proptest::proptest! {
        #[test]
        fn accepted_debug_values_round_trip(
            name in "[a-z0-9_]{1,16}",
            value in "[A-Za-z0-9_.,:/=+-]([A-Za-z0-9_.,:/=+ -]{0,12}[A-Za-z0-9_.,:/=+-])?",
        ) {
            let mut prefs = Prefs::default();
            prefs.set_debug_value(&name, &value).unwrap();

            let (parsed, issues) = Prefs::parse(&prefs.to_ini_string());

            proptest::prop_assert_eq!(issues, vec![]);
            proptest::prop_assert_eq!(parsed.debug_value(&name), Some(value.as_str()));
            proptest::prop_assert_eq!(parsed, prefs);
        }

        #[test]
        fn accepted_game_values_round_trip(
            name in "[a-z0-9_]{1,16}",
            value in "[A-Za-z0-9_.,:/=+-]([A-Za-z0-9_.,:/=+ -]{0,12}[A-Za-z0-9_.,:/=+-])?",
        ) {
            let mut prefs = Prefs::default();
            prefs.set_game_value(&name, &value).unwrap();

            let (parsed, issues) = Prefs::parse(&prefs.to_ini_string());

            proptest::prop_assert_eq!(issues, vec![]);
            proptest::prop_assert_eq!(parsed.game_value(&name), Some(value.as_str()));
            proptest::prop_assert_eq!(parsed, prefs);
        }
    }

    #[test]
    fn master_volume_round_trips_through_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config").join("prefs.ini");
        let mut prefs = Prefs::default();
        *prefs.master_volume_mut() = 3.0;

        prefs.save_to(&path).unwrap();
        let (loaded, warnings) = Prefs::load_from(&path);

        assert_eq!(warnings, vec![]);
        assert_eq!(loaded.master_volume(), 3.0);
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn master_volume_is_written_first_in_audio_with_one_decimal() {
        let mut prefs = Prefs::default();
        *prefs.master_volume_mut() = 3.0;

        let text = prefs.to_ini_string();

        assert!(
            text.contains("\n[audio]\nmaster_volume=3.0\nsound_effect_volume=8.0\n"),
            "{text}"
        );
    }

    #[test]
    fn hand_written_bindings_section_is_read_verbatim() {
        let (prefs, issues) = Prefs::parse("[bindings]\njump = F\nsprint = Shift, Ctrl\n");

        let expected: BTreeMap<String, String> = [("jump", "F"), ("sprint", "Shift, Ctrl")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(issues, vec![]);
        assert_eq!(prefs.bindings(), &expected);
    }
}
