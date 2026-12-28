//! hud_draw

use super::{
    Anchor, CarrySheet, ControlAction, Edge, FOV_DEGREES, GameRows, ItemKind, PoisonError, Screen,
    ScreenText, SearchlightAction, SearchlightGame, Stage, Stance, TICK_HZ, UiFrame, UiFrameSource,
    UiImage, UiMesh, UiRect, UiSampler, UiTextureId, UiTextureSet, UseTarget, hud, inventory,
    push_quad, weapon_panel,
};

/// Ticks a damage edge bar takes to fade out.
pub(super) const EDGE_TICKS: u32 = TICK_HZ / 4;

/// Width of a damage edge bar, in pixels.
const EDGE_THICKNESS: f32 = 28.0;

/// Opacity of a damage edge bar at the moment of the hit.
const EDGE_ALPHA: u32 = 190;

pub(super) const EDGE_RGB: [u8; 3] = [200, 20, 20];

/// The use prompt's distance below the crosshair, in logical points, and its size and colour.
pub(super) const PROMPT_OFFSET_Y: f32 = 48.0;

pub(super) const PROMPT_SIZE: f32 = 20.0;

pub(super) const PROMPT_COLOR: [u8; 4] = [255, 255, 255, 230];

/// The rig strip's distance from the bottom edge, in logical points, and its size and colour.
pub(super) const STRIP_OFFSET_Y: f32 = -96.0;

pub(super) const STRIP_SIZE: f32 = 20.0;

pub(super) const STRIP_COLOR: [u8; 4] = [220, 220, 220, 230];

/// The ammunition line's distance from the bottom right corner, in logical points, and its size.
pub(super) const AMMO_OFFSET: [f32; 2] = [-24.0, -24.0];

pub(super) const AMMO_SIZE: f32 = 24.0;

/// The load icon's distance from the bottom left corner, in logical points. It is drawn at the
/// strip's size.
pub(super) const LOAD_ICON_OFFSET: [f32; 2] = [24.0, -24.0];

/// The stance marker's distance from the bottom left corner, in logical points: level with the
/// load icon and clear of its text. It is drawn at the strip's size.
pub(super) const STANCE_MARKER_OFFSET: [f32; 2] = [110.0, -24.0];

/// The weapon panel's offset from the right edge, in logical points. Its rows are centred on the
/// screen's middle height, clear of the crosshair, the prompt and the bottom corners.
const PANEL_OFFSET_X: f32 = -12.0;

/// The distance between the centres of two panel rows, in logical points.
const PANEL_PITCH: f32 = 22.0;

/// The size of a panel row's text, in logical points; small enough that the widest row stays
/// clear of the prompt at 1280x720.
const PANEL_SIZE: f32 = 16.0;

/// The size of a weight line under a list, in logical points.
const WEIGHT_SIZE: f32 = 18.0;

/// The distance from the bottom edge to the bottom of the lowest weight line, and between
/// weight lines, in logical points: two lines fit the free band under the lists.
const WEIGHT_BOTTOM: f32 = 6.0;

const WEIGHT_PITCH: f32 = 22.0;

/// The colour the load icon is drawn in.
pub(super) fn load_icon_color(icon: hud::LoadIcon) -> [u8; 4] {
    match icon {
        hud::LoadIcon::White => [255, 255, 255, 230],
        hud::LoadIcon::Yellow => [255, 214, 51, 230],
        hud::LoadIcon::Red => [230, 51, 51, 230],
    }
}

/// The colour the ammunition line is drawn in.
fn ammo_color(colour: hud::AmmoColour) -> [u8; 4] {
    match colour {
        hud::AmmoColour::White => [255, 255, 255, 230],
        hud::AmmoColour::Yellow => [255, 214, 51, 230],
        hud::AmmoColour::Red => [230, 51, 51, 230],
    }
}

/// The HUD marker naming `stance`, beside the load icon.
pub(super) fn stance_marker(stance: Stance) -> ScreenText {
    ScreenText {
        text: hud::stance_text(stance).to_owned(),
        anchor: Anchor::BottomLeft,
        offset: STANCE_MARKER_OFFSET,
        size: STRIP_SIZE,
        color: STRIP_COLOR,
        clip: None,
    }
}

/// The load line the inventory screen shows for `sheet`.
fn header_of(sheet: &CarrySheet) -> inventory::LoadHeader {
    inventory::load_header(sheet.load_kg, sheet.capacity, sheet.thresholds())
}

/// The horizontal centre of list `index` of the inventory screen's `count` lists, in points from
/// the window's centre, mirroring the layout of `moho_ui_shell::lists`. The loot screen's two
/// lists are both grids; the gear screen's last is the only grid of its four. A grid is
/// `GRID_WIDTH` cells of the shell's largest cell size across, which the shell shrinks on a
/// window too narrow for it. The centre of the gear screen's last list does not move with the
/// cell size, so the weight lines under it hold at any window size.
pub(super) fn list_centre_x(index: usize, count: usize) -> f32 {
    const LIST_WIDTH: f32 = 320.0;
    const LIST_GAP: f32 = 64.0;
    const CELL_PITCH: f32 = 48.0;
    let width = |list: usize| {
        if count == 2 || list + 1 == count {
            f32::from(inventory::GRID_WIDTH) * CELL_PITCH
        } else {
            LIST_WIDTH
        }
    };
    let total: f32 = (0..count).map(width).sum::<f32>() + LIST_GAP * count.saturating_sub(1) as f32;
    let left: f32 = (0..index).map(|list| width(list) + LIST_GAP).sum::<f32>() - total / 2.0;
    left + width(index) / 2.0
}

/// `text` centred under list `index` of `count`, in the band under the lists, with
/// `lines_below` more lines under it.
fn weight_line(text: String, index: usize, count: usize, lines_below: usize) -> ScreenText {
    ScreenText {
        text,
        anchor: Anchor::Bottom,
        offset: [
            list_centre_x(index, count),
            -(WEIGHT_BOTTOM + WEIGHT_PITCH * lines_below as f32),
        ],
        size: WEIGHT_SIZE,
        color: PROMPT_COLOR,
        clip: None,
    }
}

/// Four short bars around the screen centre, drawn as solid rects from a 1x1 white texture,
/// under the damage edge bars and the death tint when they are showing.
#[derive(Debug)]
pub(super) struct Crosshair {
    texture_sent: bool,
    /// Opacity of the four bars in percent; at 0 they are not drawn.
    pub(super) opacity: i32,
    /// Vertical field of view in degrees of the view the gap is measured against.
    pub(super) fov_degrees: f32,
    pub(super) dead: bool,
    /// Opacity of the damage bar on each screen edge, indexed front, right, behind, left.
    pub(super) edges: [u8; 4],
    /// Whether a menu owns the view's overlay: nothing is drawn.
    hidden: bool,
    /// Half-angle in radians of the cone the next shot leaves in; the gap opens to mark it.
    pub(super) spread: f32,
}

impl Default for Crosshair {
    fn default() -> Self {
        Self {
            texture_sent: false,
            opacity: GameRows::CROSSHAIR_OPACITY_MAX,
            fov_degrees: FOV_DEGREES,
            dead: false,
            edges: [0; 4],
            hidden: false,
            spread: 0.0,
        }
    }
}

impl Crosshair {
    const TEXTURE: UiTextureId = UiTextureId(0);
    pub(super) const GAP: f32 = 4.0;
    pub(super) const LENGTH: f32 = 9.0;
    const THICKNESS: f32 = 2.0;

    /// Pixels from the screen centre to the inner end of each bar, for a view `fov_y` radians
    /// tall drawn `height` pixels high: the resting gap plus the cone's circle on screen, by a
    /// pinhole projection.
    pub(super) fn gap(spread: f32, fov_y: f32, height: f32) -> f32 {
        Self::GAP + spread.tan() / (fov_y / 2.0).tan() * (height / 2.0)
    }
}

impl UiFrameSource for Crosshair {
    fn ui_frame(&mut self, size_in_pixels: [u32; 2]) -> Option<UiFrame> {
        if self.hidden {
            return None;
        }
        let size = [size_in_pixels[0] as f32, size_in_pixels[1] as f32];
        let (cx, cy) = (size[0] / 2.0, size[1] / 2.0);
        let gap = Self::gap(self.spread, self.fov_degrees.to_radians(), size[1]);
        let (near, far, half) = (gap, gap + Self::LENGTH, Self::THICKNESS / 2.0);
        let bars = [
            ([cx - far, cy - half], [cx - near, cy + half]),
            ([cx + near, cy - half], [cx + far, cy + half]),
            ([cx - half, cy - far], [cx + half, cy - near]),
            ([cx - half, cy + near], [cx + half, cy + far]),
        ];
        let mut vertices = Vec::with_capacity(16);
        let mut indices = Vec::with_capacity(24);
        let thick = EDGE_THICKNESS;
        let edge_rects = [
            ([0.0, 0.0], [size[0], thick]),
            ([size[0] - thick, 0.0], size),
            ([0.0, size[1] - thick], size),
            ([0.0, 0.0], [thick, size[1]]),
        ];
        for (alpha, (min, max)) in self.edges.into_iter().zip(edge_rects) {
            if alpha > 0 {
                let [r, g, b] = EDGE_RGB;
                push_quad(&mut vertices, &mut indices, min, max, [r, g, b, alpha]);
            }
        }
        if let Some(tint) = hud::death_overlay(self.dead, size_in_pixels) {
            push_quad(&mut vertices, &mut indices, tint.min, tint.max, tint.rgba);
        }
        if self.opacity > 0 {
            let alpha = (255.0 * self.opacity as f32 / 100.0).round() as u8;
            for (min, max) in bars {
                push_quad(
                    &mut vertices,
                    &mut indices,
                    min,
                    max,
                    [255, 255, 255, alpha],
                );
            }
        }
        let textures_set = if self.texture_sent {
            Vec::new()
        } else {
            self.texture_sent = true;
            vec![UiTextureSet {
                id: Self::TEXTURE,
                pos: None,
                image: UiImage {
                    size: [1, 1],
                    pixels: vec![[255; 4]],
                },
                sampler: UiSampler::default(),
            }]
        };
        Some(UiFrame {
            pixels_per_point: 1.0,
            textures_set,
            meshes: vec![UiMesh {
                clip_rect: UiRect {
                    min: [0.0, 0.0],
                    max: size,
                },
                texture: Self::TEXTURE,
                vertices,
                indices,
            }],
            textures_free: Vec::new(),
        })
    }
}

impl Stage {
    /// Lights the damage bar on `edge`; it fades over [`EDGE_TICKS`].
    pub(super) fn show_hit_edge(&mut self, edge: Edge) {
        self.edge_left[edge as usize] = EDGE_TICKS;
    }

    /// Pushes the death tint and damage bars to the UI.
    pub(super) fn refresh_hud(&self, dead: bool) {
        let mut hud = self
            .crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        hud.hidden = false;
        hud.dead = dead;
        hud.edges = self
            .edge_left
            .map(|left| (EDGE_ALPHA * left / EDGE_TICKS) as u8);
    }

    /// Hands the crosshair the cone its next shot leaves in, so the gap can mark it.
    pub(super) fn show_spread(&self, spread: f32) {
        self.crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .spread = spread;
    }

    pub(super) fn hide_hud(&self) {
        self.crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hidden = true;
    }

    pub(super) fn tick_flashes(&mut self) {
        for left in &mut self.edge_left {
            *left = left.saturating_sub(1);
        }
        for rig in &mut self.enemies {
            rig.gun_flash = rig.gun_flash.saturating_sub(1);
        }
        for segment in &mut self.segments {
            if segment.flash_left == 0 {
                continue;
            }
            segment.flash_left -= 1;
            if segment.flash_left == 0 {
                self.scene.world_meshes_mut().upsert(
                    segment.id,
                    segment.mesh.clone(),
                    self.dummy_material,
                );
            }
        }
    }
}

impl SearchlightGame {
    /// The ammunition line the HUD shows now: the constant counter while it is the readout, or a
    /// check's reading for the ticks it stays up; `None` when nothing shows.
    pub(super) fn ammo_text(&self) -> Option<hud::AmmoText> {
        if self.screen != Screen::Playing {
            return None;
        }
        if self.ammo_readout == hud::AmmoReadout::Counter {
            return Some(hud::AmmoText {
                text: hud::counter_text(&self.mode.sim().magazine_reading()),
                colour: hud::AmmoColour::White,
            });
        }
        let reading = self.check_reading.filter(|_| self.check_ticks_left > 0)?;
        hud::check_text(&reading, self.ammo_readout, self.colour_coding)
    }

    /// The colour of the HUD's load icon, from the sim's load state.
    pub fn load_icon(&self) -> hud::LoadIcon {
        hud::load_icon(self.mode.sim().carry_sheet().state)
    }

    /// Shows the game's screen text: the prompt of the control in reach below the crosshair, and
    /// the rig strip while it is up, and the stance marker beside the load icon. Only while
    /// playing and alive; otherwise shows none. `lists`
    /// is how many lists the inventory screen was just built with, which the weight lines sit
    /// under.
    #[expect(clippy::too_many_lines, reason = "existing debt")]
    pub(super) fn refresh_screen_texts(&mut self, dead: bool, lists: usize) {
        /// The use prompt that shows below the crosshair.
        enum Prompt {
            Use(ControlAction),
            Search { steps: Option<u32> },
        }

        let sim = self.mode.sim();
        let live = self.screen == Screen::Playing && !dead;
        let steps = live
            .then(|| sim.search_progress())
            .flatten()
            .map(|progress| hud::search_steps(progress.elapsed, progress.total));
        let prompt = match live.then(|| sim.use_target()).flatten() {
            Some(UseTarget::Control(index)) => self.mode.control_action(index).map(Prompt::Use),
            Some(UseTarget::Body(_)) => Some(Prompt::Search { steps }),
            None => steps.map(|steps| Prompt::Search { steps: Some(steps) }),
        };
        let mut texts: Vec<ScreenText> = prompt
            .map(|prompt| {
                let key = self
                    .input
                    .bindings()
                    .get(SearchlightAction::Use)
                    .first()
                    .map_or_else(|| "unbound".to_owned(), |binding| binding.label());
                match prompt {
                    Prompt::Use(ControlAction::Give { item, count }) => {
                        let kind = match sim.item_def(&item).map(|def| &def.kind) {
                            Some(ItemKind::Magazine(_)) => hud::GiveKind::Magazine,
                            Some(ItemKind::Round(_)) => hud::GiveKind::RoundBox,
                            _ => hud::GiveKind::Other,
                        };
                        hud::give_prompt(&key, &item, count, kind)
                    }
                    Prompt::Use(action) => hud::use_prompt(&key, action),
                    Prompt::Search { steps } => hud::search_prompt(&key, steps),
                }
            })
            .map(|text| ScreenText {
                text,
                anchor: Anchor::Center,
                offset: [0.0, PROMPT_OFFSET_Y],
                size: PROMPT_SIZE,
                color: PROMPT_COLOR,
                clip: None,
            })
            .into_iter()
            .collect();
        let sheet = (live || self.screen == Screen::Inventory).then(|| sim.carry_sheet());
        if let Some(sheet) = sheet.as_ref().filter(|_| live) {
            texts.push(ScreenText {
                text: "LOAD".to_owned(),
                anchor: Anchor::BottomLeft,
                offset: LOAD_ICON_OFFSET,
                size: STRIP_SIZE,
                color: load_icon_color(hud::load_icon(sheet.state)),
                clip: None,
            });
        }
        if live {
            texts.push(stance_marker(sim.player_stance()));
            if let Some(ammo) = self.ammo_text() {
                texts.push(ScreenText {
                    text: ammo.text,
                    anchor: Anchor::BottomRight,
                    offset: AMMO_OFFSET,
                    size: AMMO_SIZE,
                    color: ammo_color(ammo.colour),
                    clip: None,
                });
            }
        }
        if live && self.weapon_panel {
            let rows = weapon_panel::rows(&sim.weapon_readout(), &mut self.panel_latch);
            let middle = (rows.len() as f32 - 1.0) / 2.0;
            texts.extend(rows.into_iter().enumerate().map(|(index, row)| ScreenText {
                text: row.text,
                anchor: Anchor::Right,
                offset: [PANEL_OFFSET_X, (index as f32 - middle) * PANEL_PITCH],
                size: PANEL_SIZE,
                color: row.colour,
                clip: None,
            }));
        }
        if let Some(sheet) = sheet
            .as_ref()
            .filter(|_| self.screen == Screen::Inventory && !dead && lists > 0)
        {
            let header = header_of(sheet);
            // The thresholds line is left out on the loot screen: it runs under the key bar's Close.
            let looted = sim.looted_weight();
            if let Some(kg) = looted {
                texts.push(weight_line(format!("{kg:.1} kg"), 0, lists, 1));
            }
            texts.push(weight_line(header.text, lists - 1, lists, 1));
            if looted.is_none() {
                texts.push(weight_line(header.marks_text, lists - 1, lists, 0));
            }
        }
        if let Some(marks) = self.strip_marks().filter(|_| !dead) {
            texts.push(ScreenText {
                text: hud::strip_text(&marks),
                anchor: Anchor::Bottom,
                offset: [0.0, STRIP_OFFSET_Y],
                size: STRIP_SIZE,
                color: STRIP_COLOR,
                clip: None,
            });
        }
        if let Err(error) = self.stage.shell().set_texts(texts) {
            tracing::warn!(%error, "screen text not shown");
        }
    }

    /// The marks the rig strip shows, or `None` while it is hidden: shown for the fade ticks
    /// after a trigger, and never off the playing screen.
    pub(super) fn strip_marks(&self) -> Option<Vec<hud::SlotMark>> {
        let up = self.strip_ticks_left > 0;
        (self.screen == Screen::Playing && up).then(|| hud::rig_strip(self.mode.sim().rig()))
    }

    /// The window title's vitals line: health or death, the wave and score when the mode
    /// has them, and god mode.
    pub(super) fn vitals_line(&self) -> String {
        let sim = self.mode.sim();
        let vitals = hud::death_text(sim.player_body().is_dead()).map_or_else(
            || hud::health_text(sim.player_body().health(), sim.player_max_health()),
            str::to_owned,
        );
        let vitals = hud::vitals_text(&vitals, self.mode.tally());
        hud::god_mode_text(&vitals, self.god_mode)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use glam::Vec3;
    use moho_app::GameClock;
    use moho_core::prefs::Prefs;
    use moho_input::bindings::ActionBindings;

    use super::*;
    use crate::game::test_fixtures::*;
    use crate::game::*;

    use crate::test_support::{arena_with, mag, rifle_from, test_config, wave_tuning};

    #[test]
    fn a_title_line_without_waves_has_no_wave() {
        let arena = arena_with(&[], Vec3::ZERO, &[], &[]);
        let config = || test_config(rifle_from(mag(30, 30)), vec![]);
        let actions = || {
            let (bindings, _) = ActionBindings::load(&BTreeMap::new());
            ActionMap::new(bindings, 1.0)
        };
        let waves = SearchlightGame::new(
            ArenaMode::new(arena.clone(), config(), wave_tuning(1)),
            actions(),
        );
        let quiet = SearchlightGame::new(ArenaMode::without_waves(arena, config()), actions());

        let quiet_line = quiet.vitals_line();

        assert_eq!(waves.vitals_line(), "HP 100/100 | Wave 1  Score 0");
        assert_eq!(quiet_line, "HP 100/100");
    }

    #[test]
    fn reload_done_shows_the_strip() {
        let mut game = game_with_a_full_rig();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let before = game.strip_marks();

        finish_a_reload(&mut game, &mut clock);

        assert_eq!(before, None, "the strip starts hidden");
        assert_eq!(
            game.strip_marks(),
            Some(vec![
                hud::SlotMark::Empty,
                hud::SlotMark::Present,
                hud::SlotMark::Present
            ])
        );
    }

    #[test]
    fn the_strip_hides_after_the_fade_ticks() {
        let mut game = game_with_a_full_rig();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        finish_a_reload(&mut game, &mut clock);

        idle_ticks(&mut game, &mut clock, crate::tuning::STRIP_FADE_TICKS - 1);
        let just_before = game.strip_marks();
        idle_ticks(&mut game, &mut clock, 1);
        let at_the_fade = game.strip_marks();
        idle_ticks(&mut game, &mut clock, 30);
        let long_after = game.strip_marks();

        assert!(just_before.is_some(), "hidden one tick early");
        assert_eq!(at_the_fade, None, "still showing at the fade time");
        assert_eq!(long_after, None);
    }

    fn ammo_words(game: &SearchlightGame) -> Option<String> {
        game.ammo_text().map(|shown| shown.text)
    }

    #[test]
    fn the_counter_reads_13_plus_1_after_a_shot_and_a_check_adds_nothing() {
        let mut game = game_reading(hud::AmmoReadout::Counter, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &fire);
        idle_ticks(&mut game, &mut clock, 3);
        draw_frame(&mut game, &mut SettingsRenderer::default());
        let after_the_shot = game.ammo_text();

        check_the_magazine(&mut game, &mut clock);
        let after_the_check = game.ammo_text();
        idle_ticks(&mut game, &mut clock, crate::tuning::CHECK_SHOW_TICKS + 10);
        let long_after = game.ammo_text();

        assert_eq!(
            after_the_shot.as_ref().map(|shown| shown.text.as_str()),
            Some("13 + 1")
        );
        assert_eq!(after_the_check, after_the_shot, "a check adds nothing");
        assert_eq!(long_after, after_the_shot, "the counter stays on screen");
    }

    #[test]
    fn a_check_reading_clears_after_check_show_ticks() {
        let mut game = game_reading(hud::AmmoReadout::CheckPips, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let before = game.ammo_text();

        check_the_magazine(&mut game, &mut clock);
        let shown = ammo_words(&game);
        idle_ticks(&mut game, &mut clock, crate::tuning::CHECK_SHOW_TICKS - 1);
        let just_before = ammo_words(&game);
        idle_ticks(&mut game, &mut clock, 1);
        let at_the_end = game.ammo_text();
        idle_ticks(&mut game, &mut clock, 30);
        let long_after = game.ammo_text();

        assert_eq!(before, None, "nothing shows before a check");
        assert_eq!(shown.as_deref(), Some("•••○○○ +"));
        assert_eq!(
            just_before.as_deref(),
            Some("•••○○○ +"),
            "hidden one tick early"
        );
        assert_eq!(at_the_end, None, "still showing at the time");
        assert_eq!(long_after, None);
    }

    #[test]
    fn a_second_check_renews_the_reading_time_in_full() {
        let mut game = game_reading(hud::AmmoReadout::CheckWords, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);
        idle_ticks(&mut game, &mut clock, crate::tuning::CHECK_SHOW_TICKS - 40);

        check_the_magazine(&mut game, &mut clock);
        idle_ticks(&mut game, &mut clock, crate::tuning::CHECK_SHOW_TICKS - 1);
        let just_before = ammo_words(&game);
        idle_ticks(&mut game, &mut clock, 1);
        let at_the_end = game.ammo_text();

        assert_eq!(just_before.as_deref(), Some("About half + 1"));
        assert_eq!(at_the_end, None, "the times added up");
    }

    #[test]
    fn a_words_check_reads_yellow_with_colour_coding_and_white_without() {
        let mut coded = game_reading(hud::AmmoReadout::CheckWords, true);
        let mut plain = game_reading(hud::AmmoReadout::CheckWords, false);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);

        check_the_magazine(&mut coded, &mut clock);
        check_the_magazine(&mut plain, &mut clock);

        assert_eq!(
            coded.ammo_text(),
            Some(hud::AmmoText {
                text: "About half + 1".to_owned(),
                colour: hud::AmmoColour::Yellow,
            })
        );
        assert_eq!(
            plain.ammo_text(),
            Some(hud::AmmoText {
                text: "About half + 1".to_owned(),
                colour: hud::AmmoColour::White,
            })
        );
    }

    #[test]
    fn a_check_under_none_shows_nothing() {
        let mut game = game_reading(hud::AmmoReadout::None, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);

        check_the_magazine(&mut game, &mut clock);
        let under_none = game.ammo_text();
        let rows = GameRows {
            ammo_readout: hud::AmmoReadout::CheckWords,
            ..game.game_rows()
        };
        game.apply_game_rows(rows);
        check_the_magazine(&mut game, &mut clock);

        assert_eq!(under_none, None);
        assert_eq!(ammo_words(&game).as_deref(), Some("About half + 1"));
    }

    #[test]
    fn a_restart_hides_a_check_reading_the_last_life_left_up() {
        let mut game = game_reading(hud::AmmoReadout::CheckWords, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);
        let showing = game.ammo_text().is_some();
        game.mode.sim_mut().kill_player();
        idle_ticks(&mut game, &mut clock, 1);
        let restart = SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        };

        tick_with(&mut game, &mut clock, &restart);

        assert!(showing, "no reading to take away");
        assert!(
            !game.sim().player_body().is_dead(),
            "the restart did not run"
        );
        assert_eq!(game.ammo_text(), None);
    }

    #[test]
    fn a_check_reading_does_not_come_back_after_leaving_play_within_the_window() {
        let mut game = game_reading(hud::AmmoReadout::CheckWords, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);
        let showing = game.ammo_text().is_some();

        game.screen = Screen::Paused;
        draw_frame(&mut game, &mut SettingsRenderer::default());
        game.screen = Screen::Playing;

        assert!(showing, "no reading to take away");
        assert_eq!(game.ammo_text(), None);
    }

    #[test]
    fn a_restart_hides_the_strip_the_last_life_left_up() {
        let mut game = game_with_a_full_rig();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        finish_a_reload(&mut game, &mut clock);
        let showing = game.strip_marks().is_some();
        game.mode.sim_mut().kill_player();
        idle_ticks(&mut game, &mut clock, 1);
        let restart = SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        };

        tick_with(&mut game, &mut clock, &restart);

        assert!(showing, "no strip to take away");
        assert!(
            !game.sim().player_body().is_dead(),
            "the restart did not run"
        );
        assert_eq!(game.strip_marks(), None);
    }

    #[test]
    fn a_second_reload_restarts_the_fade_in_full() {
        let mut game = game_with_a_full_rig();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        finish_a_reload(&mut game, &mut clock);
        idle_ticks(&mut game, &mut clock, crate::tuning::STRIP_FADE_TICKS - 40);

        finish_a_reload(&mut game, &mut clock);
        idle_ticks(&mut game, &mut clock, crate::tuning::STRIP_FADE_TICKS - 1);
        let just_before = game.strip_marks();
        idle_ticks(&mut game, &mut clock, 1);
        let at_the_fade = game.strip_marks();

        assert!(
            just_before.is_some(),
            "the second reload did not renew the fade"
        );
        assert_eq!(at_the_fade, None, "the fades added up");
    }

    #[test]
    fn crosshair_at_zero_opacity_draws_no_bars_but_keeps_edge_bars() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut hidden_prefs = Prefs::default();
        hidden_prefs
            .set_game_value("crosshair_opacity", "0")
            .unwrap();
        let hidden = game().with_debug_settings(DebugSettings::new(hidden_prefs, path.clone()));
        let shown = game().with_debug_settings(DebugSettings::new(Prefs::default(), path));
        let frame_of = |game: &SearchlightGame| {
            let mut crosshair = game.stage.crosshair.lock().unwrap();
            crosshair.dead = true;
            crosshair.edges = [100, 0, 0, 0];
            crosshair.ui_frame([800, 600]).expect("a frame")
        };

        let without_bars = frame_of(&hidden);
        let with_bars = frame_of(&shown);

        let [r, g, b] = EDGE_RGB;
        let mesh = &without_bars.meshes[0];
        assert_eq!(
            mesh.vertices.len(),
            8,
            "the edge bar and the death tint, no crosshair bars"
        );
        assert_eq!(mesh.indices.len(), 12);
        assert!(mesh.vertices[..4].iter().all(|v| v.color == [r, g, b, 100]));
        assert_eq!(
            with_bars.meshes[0].vertices.len(),
            24,
            "at full opacity the bars show"
        );
    }

    #[test]
    fn crosshair_bars_scale_their_alpha_with_the_opacity_and_keep_white() {
        let bar_colors = |opacity: i32| {
            let mut crosshair = Crosshair {
                opacity,
                ..Crosshair::default()
            };
            let frame = crosshair.ui_frame([800, 600]).expect("a frame");
            frame.meshes[0]
                .vertices
                .iter()
                .map(|vertex| vertex.color)
                .collect::<Vec<_>>()
        };

        for (opacity, alpha) in [(100, 255), (50, 128), (10, 26)] {
            let colors = bar_colors(opacity);

            assert_eq!(colors.len(), 16, "opacity {opacity}");
            assert!(
                colors.iter().all(|&color| color == [255, 255, 255, alpha]),
                "opacity {opacity}: {colors:?}"
            );
        }
    }

    #[test]
    fn a_saved_field_of_view_draws_the_first_frame_and_sizes_the_crosshair_gap() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        prefs.set_game_value("fov", "50").unwrap();
        let mut saved = game().with_debug_settings(DebugSettings::new(prefs, path.clone()));
        let mut default = game().with_debug_settings(DebugSettings::new(Prefs::default(), path));
        let spread = 0.05_f32;
        let first_bar_left = |game: &SearchlightGame| {
            let mut crosshair = game.stage.crosshair.lock().unwrap();
            crosshair.spread = spread;
            let frame = crosshair.ui_frame([800, 600]).expect("a frame");
            frame.meshes[0].vertices[0].pos[0]
        };

        let drawn_saved = drawn_fov_degrees(&mut saved);
        let drawn_default = drawn_fov_degrees(&mut default);
        let saved_left = first_bar_left(&saved);
        let default_left = first_bar_left(&default);

        assert!((drawn_saved - 50.0).abs() < 1e-3, "saved: {drawn_saved}");
        assert!(
            (drawn_default - 75.0).abs() < 1e-3,
            "default: {drawn_default}"
        );
        let left_at =
            |fov: f32| 400.0 - Crosshair::gap(spread, fov.to_radians(), 600.0) - Crosshair::LENGTH;
        assert!((saved_left - left_at(50.0)).abs() < 1e-3, "{saved_left}");
        assert!(
            (default_left - left_at(75.0)).abs() < 1e-3,
            "{default_left}"
        );
        assert!(
            saved_left < default_left,
            "a narrower view opens the gap wider"
        );
    }

    #[test]
    fn the_hud_paints_the_stance_marker_for_the_sims_stance() {
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        let prone = SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        };
        let expected = [
            (SearchlightCommand::default(), Stance::Standing),
            (crouch, Stance::Crouched),
            (prone, Stance::Prone),
        ];
        let mut paints = Vec::new();

        for (command, stance) in expected {
            let mut game = game_carrying(0.0);
            let mut clock = GameClock::default();
            tick_with(&mut game, &mut clock, &command);

            let paint = painted(&mut game);

            assert_eq!(game.sim().player_stance(), stance);
            assert_eq!(
                paint,
                painted_texts(vec![load_text(hud::LoadIcon::White), stance_marker(stance)]),
                "{stance:?}"
            );
            paints.push(paint);
        }
        assert_ne!(paints[0], paints[1], "standing and crouched paint alike");
        assert_ne!(paints[1], paints[2], "crouched and prone paint alike");
        assert_ne!(paints[0], paints[2], "standing and prone paint alike");
    }

    #[test]
    fn the_open_inventory_paints_the_load_header_with_the_threshold_marks() {
        let mut game = game_carrying(20.0);
        let playing = texts_painted_at(&mut game, [1280.0, 720.0]);

        open_gear_screen(&mut game);
        let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

        assert!(
            !playing
                .iter()
                .any(|painted| painted.text.ends_with(" of 30.0 kg")),
            "no load line while playing"
        );
        let load = text_named(&texts, "20.0 of 30.0 kg");
        let marks = text_named(&texts, "slowed 18.0 · no sprint 24.0 · cannot move 30.0");
        for line in [load, marks] {
            let centre = line.rect.center().x - 640.0;
            assert!(
                (centre - list_centre_x(3, 4)).abs() <= 1.0,
                "{:?} is centred {centre} from the middle, not under the Inventory list",
                line.text
            );
            assert!(
                line.rect.min.y >= 720.0 - 56.0 - 1.0 && line.rect.max.y <= 720.0 + 1.0,
                "{:?} is not in the bottom band: {:?}",
                line.text,
                line.rect
            );
        }
    }

    #[test]
    fn the_loot_screen_paints_the_body_and_load_weight_lines() {
        let (mut game, _clock) = game_looting(weighed_loot_config(4.2, 20.0));

        let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

        let body = text_named(&texts, "4.2 kg");
        let load = text_named(&texts, "20.0 of 30.0 kg");
        for (line, list) in [(body, 0), (load, 1)] {
            let centre = line.rect.center().x - 640.0;
            assert!(
                (centre - list_centre_x(list, 2)).abs() <= 1.0,
                "{:?} is centred {centre} from the middle, not under list {list}",
                line.text
            );
            assert!(
                line.rect.min.y >= 720.0 - 56.0 - 1.0 && line.rect.max.y <= 720.0 + 1.0,
                "{:?} is not in the bottom band: {:?}",
                line.text,
                line.rect
            );
        }
    }

    #[test]
    fn no_weight_line_crosses_the_key_bar_at_1080p() {
        let (mut game, _clock) = game_looting(weighed_loot_config(4.2, 20.0));

        let texts = texts_painted_at(&mut game, [1920.0, 1080.0]);

        let entries = ["Use [F]", "Close [Tab / I]"].map(|text| text_named(&texts, text));
        let weights = ["4.2 kg", "20.0 of 30.0 kg"].map(|text| text_named(&texts, text));
        for weight in weights {
            for entry in entries {
                assert!(
                    !weight.rect.intersects(entry.rect),
                    "{:?} at {:?} crosses {:?} at {:?}",
                    weight.text,
                    weight.rect,
                    entry.text,
                    entry.rect
                );
            }
        }
    }

    #[test]
    fn the_loot_screen_paints_no_thresholds_line() {
        let (mut game, _clock) = game_looting(weighed_loot_config(4.2, 20.0));

        let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

        assert!(
            is_painted(&texts, "20.0 of 30.0 kg"),
            "the setup: the load line is painted"
        );
        assert!(
            !texts
                .iter()
                .any(|painted| painted.text.starts_with("slowed ")),
            "the thresholds line is left out on the loot screen"
        );
    }

    #[test]
    fn a_body_that_carried_nothing_still_paints_its_weight_line() {
        let mut config = weighed_loot_config(1.0, 10.0);
        config.enemy_remains = Remains::default();
        let (mut game, _clock) = game_looting(config);

        let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

        let body = text_named(&texts, "0.0 kg");
        let centre = body.rect.center().x - 640.0;
        assert!(
            (centre - list_centre_x(0, 2)).abs() <= 1.0,
            "the line is centred {centre} from the middle, not under the body list"
        );
        assert!(is_painted(&texts, "10.0 of 30.0 kg"));
    }

    #[test]
    fn list_centre_x_matches_the_painted_titles() {
        let (mut loot, _clock) = game_looting(weighed_loot_config(4.2, 20.0));
        let mut gear = game_carrying(20.0);
        open_gear_screen(&mut gear);

        for size in [[1280.0, 720.0], [1920.0, 1080.0]] {
            for (screen, game) in [("loot", &mut loot), ("gear", &mut gear)] {
                let titles = titles_on_top(game);
                let texts = texts_painted_at(game, size);

                for (index, title) in titles.iter().enumerate() {
                    // The shell shrinks a grid's cells with the window, so a list before a grid
                    // is where `list_centre_x` says only at the full cell size; the last list,
                    // which the weight lines sit under, is where it says at any size.
                    if screen == "gear" && index + 1 < titles.len() && size[0] < 1920.0 {
                        continue;
                    }
                    let centre = text_named(&texts, title).rect.center().x - size[0] / 2.0;
                    let expected = list_centre_x(index, titles.len());
                    assert!(
                        (centre - expected).abs() <= 1.0,
                        "{screen} at {size:?}: {title:?} is centred {centre}, list_centre_x says {expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_crosshair_keeps_its_gap_while_aiming() {
        let mut game = game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = ProjectionRenderer::default();
        for _ in 0..2 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        hold_aim(&mut game);
        game.command();
        for _ in 0..10 {
            tick_with(&mut game, &mut clock, &walk_command());
        }

        let aimed = drawn_play_fov(&mut game, &mut renderer);

        let spread = game.sim().player_spread();
        let gap = Crosshair::gap(spread, FOV_DEGREES.to_radians(), 600.0);
        assert!(aimed < 10.0, "the view was never zoomed: {aimed}");
        assert!(spread > 0.0, "the walking player's shot cone is closed");
        assert!(gap > Crosshair::GAP + 1.0, "{gap}");
        let mut crosshair = game
            .stage
            .crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let frame = crosshair.ui_frame([800, 600]).expect("a frame");
        assert_eq!(frame.meshes[0].vertices[4].pos[0], 400.0 + gap);
    }
}

#[cfg(test)]
mod enemy_and_hud_tests {
    use std::collections::HashMap;

    use moho_app::GameClock;
    use moho_input::bindings::ActionBindings;
    use moho_renderer::FrameError;

    use super::*;
    use crate::arena::{Arena, ArenaMarkers};
    use crate::game::*;
    use crate::test_support::{level_marker, mag, rifle_from, test_config};

    /// Keeps the vertices of every mesh uploaded, the draws of the last frame, and counts what
    /// crosses the backend seam: uploads over the renderer's life, draw calls and instances in
    /// the last frame.
    #[derive(Default)]
    struct RecordingRenderer {
        next_handle: u32,
        uploads: HashMap<u32, Vec<[f32; 3]>>,
        normals: HashMap<u32, Vec<[f32; 3]>>,
        materials: Vec<MaterialGpu>,
        draws: Vec<(u32, InstanceGpu)>,
        /// `register_indexed_mesh` calls so far.
        registered: usize,
        /// `enqueue_*draw` calls with at least one instance in the last frame.
        draw_calls: usize,
        /// Instances in those calls.
        instances: usize,
    }

    impl RecordingRenderer {
        fn count(&mut self, instances: &[InstanceGpu]) {
            if !instances.is_empty() {
                self.draw_calls += 1;
                self.instances += instances.len();
            }
        }

        /// Each draw as its mesh's world-space centre and half extents, then its material, in
        /// draw order.
        fn drawn(&self) -> Vec<(Vec3, Vec3, MaterialGpu)> {
            self.draws
                .iter()
                .map(|(handle, instance)| {
                    let model = Mat4::from_cols_array_2d(&instance.model);
                    let points: Vec<Vec3> = self.uploads[handle]
                        .iter()
                        .map(|&p| model.transform_point3(Vec3::from(p)))
                        .collect();
                    let min = points.iter().fold(Vec3::MAX, |a, &p| a.min(p));
                    let max = points.iter().fold(Vec3::MIN, |a, &p| a.max(p));
                    (
                        (min + max) / 2.0,
                        (max - min) / 2.0,
                        self.materials[instance.material as usize],
                    )
                })
                .collect()
        }
    }

    impl RendererBackend for RecordingRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            unreachable!("world meshes upload indexed meshes")
        }
        fn register_indexed_mesh(
            &mut self,
            vertices: &[[f32; 3]],
            normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            self.next_handle += 1;
            self.registered += 1;
            self.uploads.insert(self.next_handle, vertices.to_vec());
            self.normals.insert(self.next_handle, normals.to_vec());
            self.next_handle
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), FrameError> {
            self.draws.clear();
            self.draw_calls = 0;
            self.instances = 0;
            Ok(())
        }
        fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
            self.count(instances);
            self.draws
                .extend(instances.iter().map(|instance| (mesh, *instance)));
        }
        fn enqueue_shadow_only_draw(&mut self, _mesh: u32, instances: &[InstanceGpu]) {
            self.count(instances);
        }
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, materials: &[MaterialGpu]) {
            self.materials = materials.to_vec();
        }
        fn update_lighting(&mut self, _lighting: LightingGpu) {}
        fn add_point_light(&mut self, _p: Vec3, _c: Vec3, _intensity: f32, _range: f32) -> u32 {
            0
        }
        fn remove_light(&mut self, _id: u32) -> bool {
            true
        }
        fn set_light_position(&mut self, _id: u32, _position: Vec3) {}
        fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
        fn set_shadow_quality(&mut self, quality: u8) -> u8 {
            quality
        }
        fn set_ssao_quality(&mut self, _quality: u8) {}
    }

    fn is_paint(material: MaterialGpu, paint: Paint) -> bool {
        let expected = paint.to_gpu();
        (material.albedo, material.params) == (expected.albedo, expected.params)
    }

    #[test]
    fn the_arena_floor_draws_in_the_glossy_paint() {
        let floor_at = Vec3::new(0.0, -0.5, 0.0);
        let wall_at = Vec3::new(10.0, 1.0, 0.0);
        let mut stage = Stage::new();
        stage.add_named_arena(
            vec![
                box_mesh(floor_at, Vec3::new(30.0, 0.5, 30.0)),
                box_mesh(wall_at, Vec3::new(0.5, 1.0, 5.0)),
            ],
            &[Some("floor".to_owned()), Some("wall".to_owned())],
            &[],
            &[],
            &[],
        );
        let mut renderer = RecordingRenderer::default();

        stage.draw(&mut renderer, (Mat4::IDENTITY, Vec3::ZERO));
        let drawn = renderer.drawn();

        let material_at = |centre: Vec3| {
            drawn
                .iter()
                .find(|d| d.0.abs_diff_eq(centre, 1e-4))
                .map(|d| d.2)
                .expect("the mesh is drawn")
        };
        let floor = material_at(floor_at);
        let wall = material_at(wall_at);
        assert_eq!(floor.albedo[3], 0.6, "floor gloss");
        assert_eq!(wall.albedo[3], 0.0, "wall gloss");
        let flat = Paint::Arena.to_gpu();
        assert_eq!(floor.albedo[..3], flat.albedo[..3], "floor top colour");
        assert_eq!(floor.params, flat.params, "floor side colour");
        assert!(is_paint(wall, Paint::Arena));
    }

    #[test]
    fn an_enemy_shot_starts_a_ten_tick_gun_flash_on_that_enemys_rig() {
        let mut stage = Stage::new();

        stage.react(
            &Feedback::EnemyFired {
                target: 4,
                from: Vec3::ZERO,
            },
            None,
        );
        stage.react(
            &Feedback::EnemyFired {
                target: 9,
                from: Vec3::ZERO,
            },
            None,
        );

        let flashes: Vec<(u16, u32)> = stage
            .enemies
            .iter()
            .map(|rig| (rig.target, rig.gun_flash))
            .collect();
        assert_eq!(flashes, [(4, 10), (9, 10)]);
        assert_eq!(stage.status, "");
    }

    #[test]
    fn looking_up_a_rig_twice_returns_the_same_rig_and_a_new_target_adds_one() {
        let mut stage = Stage::new();

        stage.enemy_rig(3).gun_flash = 7;
        let again = stage.enemy_rig(3).gun_flash;
        let other = stage.enemy_rig(8).gun_flash;

        assert_eq!((again, other), (7, 0));
        assert_eq!(stage.enemies.len(), 2);
        assert_eq!(stage.enemy_rig(8).target, 8);
        assert_eq!(stage.enemy_rig(3).target, 3);
    }

    /// A game on `arena` with `enemies` enemies spawned from its first markers, loaded as the
    /// binary loads one. The enemies never notice the player, so only their routes move them.
    fn game_on(arena: Arc<Arena>, enemies: usize) -> SearchlightGame {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        let mode = ArenaMode::without_waves(Arc::clone(&arena), config);
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_named_arena(
                arena.meshes.clone(),
                &arena.material_names,
                &arena.dummy_spawns,
                &arena.mirrors,
                &arena.water,
            )
            .with_controls(arena.controls.iter().map(|control| control.mesh.clone()));
        for marker in 0..enemies {
            game.mode
                .sim_mut()
                .spawn_enemy(marker, Grade::default())
                .expect("the marker is free");
        }
        game
    }

    /// One enemy at (3, 0, 4) whose only waypoint is ten metres to +X, so it faces +X.
    fn play_tick(game: &mut SearchlightGame) {
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut ctx = TickContext {
            tick: 0,
            tick_length: Duration::from_secs_f32(1.0 / 60.0),
            clock: &mut clock,
        };
        game.tick(&mut ctx, &GameCommand::default());
    }

    fn play_frame(game: &mut SearchlightGame, renderer: &mut RecordingRenderer) {
        let clock = GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(Duration::from_millis(16), &clock, Some(backend), None);
        game.frame(&mut ctx, 0.5);
    }

    /// The shipped arena with fifty enemy spawn markers added on a grid over its open floor,
    /// and fifty enemies spawned. Also how many static arena meshes and control posts it draws.
    fn fifty_enemy_game() -> (SearchlightGame, usize) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
        let mut level = moho_level::load(&path).expect("the shipped arena loads");
        level
            .markers
            .retain(|marker| !marker.name.starts_with("enemy_spawn_"));
        let rows = [-11.0, -8.0, -2.5, -1.5, 1.0];
        let spawns = rows.into_iter().flat_map(|z| {
            (0..10u8).map(move |column| Vec3::new(-12.0 + 2.5 * f32::from(column), 0.0, z))
        });
        for (number, at) in spawns.enumerate() {
            level
                .markers
                .push(level_marker(&format!("enemy_spawn_{:02}", number + 1), at));
        }
        let markers = ArenaMarkers::from_level(&level).expect("the markers sort");
        let arena = Arena::from_level(&level, &markers).expect("the arena builds");
        assert_eq!(arena.enemy_spawns.len(), 50);
        let statics = arena.meshes.len() + arena.controls.len();
        (game_on(Arc::new(arena), 50), statics)
    }

    #[test]
    fn fifty_moving_enemies_upload_nothing_after_the_first_frame() {
        let (mut game, _) = fifty_enemy_game();
        let mut renderer = RecordingRenderer::default();
        for _ in 0..5 {
            play_tick(&mut game);
        }
        play_frame(&mut game, &mut renderer);
        let first = renderer.registered;
        let start = game.sim().enemy_state(0).expect("the enemy lives").position;

        for _ in 0..10 {
            play_tick(&mut game);
            play_frame(&mut game, &mut renderer);
        }

        let end = game.sim().enemy_state(0).expect("the enemy lives").position;
        assert!(start.distance(end) > 0.05, "the enemies must be moving");
        assert!(first > 0, "the first frame uploads the world");
        assert_eq!(
            renderer.registered, first,
            "meshes uploaded after frame one"
        );
    }

    #[test]
    fn a_hit_edge_lights_its_bar_for_fifteen_ticks_and_fades_one_per_tick() {
        let mut stage = Stage::new();

        stage.show_hit_edge(Edge::Right);
        stage.tick_flashes();

        assert_eq!(stage.edge_left, [0, 14, 0, 0]);
        assert_eq!(EDGE_TICKS, 15);
    }

    #[test]
    fn refreshing_the_hud_hands_the_crosshair_the_death_flag_and_scaled_edge_opacity() {
        let mut stage = Stage::new();
        stage.edge_left = [15, 5, 0, 1];

        stage.refresh_hud(true);

        let hud = stage.crosshair.lock().expect("not poisoned");
        assert!(hud.dead);
        assert_eq!(hud.edges, [190, 63, 0, 12]);
    }

    #[test]
    fn edge_bars_hug_their_own_sides_of_the_screen_in_the_edge_colour() {
        let mut crosshair = Crosshair {
            edges: [10, 20, 30, 40],
            ..Crosshair::default()
        };

        let frame = crosshair.ui_frame([800, 600]).expect("a frame");

        let mesh = &frame.meshes[0];
        assert_eq!(mesh.vertices.len(), 16 + 16);
        let quad = |index: usize| -> Vec<([f32; 2], [u8; 4])> {
            mesh.vertices[index * 4..index * 4 + 4]
                .iter()
                .map(|v| (v.pos, v.color))
                .collect()
        };
        let expect = |min: [f32; 2], max: [f32; 2], alpha: u8| {
            let color = [200, 20, 20, alpha];
            vec![
                (min, color),
                ([max[0], min[1]], color),
                (max, color),
                ([min[0], max[1]], color),
            ]
        };
        assert_eq!(quad(0), expect([0.0, 0.0], [800.0, 28.0], 10));
        assert_eq!(quad(1), expect([772.0, 0.0], [800.0, 600.0], 20));
        assert_eq!(quad(2), expect([0.0, 572.0], [800.0, 600.0], 30));
        assert_eq!(quad(3), expect([0.0, 0.0], [28.0, 600.0], 40));
        assert_eq!(mesh.indices.len(), 48);
    }

    #[test]
    fn a_bar_with_no_opacity_is_not_drawn_and_the_rest_keep_their_order() {
        let mut crosshair = Crosshair {
            edges: [0, 0, 77, 0],
            ..Crosshair::default()
        };

        let frame = crosshair.ui_frame([300, 200]).expect("a frame");

        let mesh = &frame.meshes[0];
        assert_eq!(mesh.vertices.len(), 4 + 16);
        assert_eq!(mesh.vertices[0].pos, [0.0, 172.0]);
        assert_eq!(mesh.vertices[2].pos, [300.0, 200.0]);
        assert_eq!(mesh.vertices[0].color, [200, 20, 20, 77]);
    }

    #[test]
    fn the_death_tint_is_drawn_under_the_crosshair_bars() {
        let mut crosshair = Crosshair {
            dead: true,
            ..Crosshair::default()
        };

        let frame = crosshair.ui_frame([800, 600]).expect("a frame");

        let mesh = &frame.meshes[0];
        assert_eq!(mesh.vertices.len(), 4 + 16);
        assert_eq!(mesh.vertices[0].color, [120, 0, 0, 140]);
        assert_eq!(mesh.vertices[2].pos, [800.0, 600.0]);
    }
}

#[cfg(test)]
mod crosshair_spread_tests {
    use super::*;
    use crate::game::*;

    /// Hand-computed as 4 + tan(spread) / tan(fov / 2) * height / 2: tan(0.03) = 0.030009,
    /// tan(37.5 deg) = 0.76733, tan(15 deg) = 0.26795. The 30 deg row is a narrow aimed view.
    #[test]
    fn the_crosshair_gap_is_today_s_gap_when_settled_and_opens_with_spread() {
        let table = [
            (0.0, 75.0_f32, 600.0, 4.0),
            (0.03, 75.0, 600.0, 15.73),
            (0.03, 30.0, 600.0, 37.60),
            (0.03, 75.0, 300.0, 9.87),
            (0.03, 75.0, 1200.0, 27.47),
        ];

        for (spread, fov_degrees, height, expected) in table {
            let gap = Crosshair::gap(spread, fov_degrees.to_radians(), height);

            assert!(
                (gap - expected).abs() < 1e-2,
                "spread {spread}, fov {fov_degrees}, height {height}: gap {gap}, expected {expected}"
            );
        }
    }

    #[test]
    fn a_crosshair_with_spread_draws_its_bars_out_at_the_gap() {
        let spread = 0.03;
        let mut crosshair = Crosshair {
            spread,
            ..Crosshair::default()
        };
        let gap = Crosshair::gap(spread, FOV_DEGREES.to_radians(), 600.0);

        let frame = crosshair.ui_frame([800, 600]).expect("a frame");

        let vertices = &frame.meshes[0].vertices;
        assert!(gap > Crosshair::GAP);
        assert_eq!(
            vertices[0].pos[0],
            400.0 - gap - Crosshair::LENGTH,
            "left bar outer"
        );
        assert_eq!(vertices[4].pos[0], 400.0 + gap, "right bar inner");
        assert_eq!(
            vertices[8].pos[1],
            300.0 - gap - Crosshair::LENGTH,
            "top bar outer"
        );
        assert_eq!(vertices[12].pos[1], 300.0 + gap, "bottom bar inner");
    }

    /// The right bar's inner edge on an 800 by 600 target, whose centre is at x = 400.
    fn right_bar_inner(game: &SearchlightGame) -> f32 {
        let mut crosshair = game
            .stage
            .crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let frame = crosshair.ui_frame([800, 600]).expect("a frame");
        frame.meshes[0].vertices[4].pos[0]
    }

    #[test]
    fn a_frame_while_walking_opens_the_crosshair_and_it_closes_after_the_settle_time() {
        // `test_config` friction coasts a walking player to rest in about 36 ticks; the
        // spread follows that speed down, then settles.
        const COAST_TICKS: usize = 40;
        let config = crate::test_support::test_config(
            crate::test_support::rifle_from(crate::test_support::mag(30, 5)),
            vec![],
        );
        let settle_ticks = (config.accuracy.settle_seconds * 60.0).ceil() as usize;
        let mode = ArenaMode::new(
            crate::test_support::arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            crate::test_support::wave_tuning(1),
        );
        let (bindings, _) = moho_input::bindings::ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = moho_app::GameClock::new(0.0, 1.0, 1.0);
        let walk = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut step = |game: &mut SearchlightGame, command: &SearchlightCommand, ticks: usize| {
            for _ in 0..ticks {
                let mut ctx = TickContext {
                    tick: 0,
                    tick_length: std::time::Duration::from_secs_f32(1.0 / 60.0),
                    clock: &mut clock,
                };
                game.tick(&mut ctx, &(*command).into());
            }
            let frame_clock = moho_app::GameClock::default();
            let mut ctx = FrameContext::new(
                std::time::Duration::from_millis(16),
                &frame_clock,
                None,
                None,
            );
            game.frame(&mut ctx, 0.5);
            right_bar_inner(game)
        };

        let settled = step(&mut game, &SearchlightCommand::default(), 2);
        let walking = step(&mut game, &walk, 10);
        let stopped = step(
            &mut game,
            &SearchlightCommand::default(),
            COAST_TICKS + settle_ticks + 3,
        );

        assert_eq!(settled, 400.0 + Crosshair::GAP);
        assert!(
            walking > 400.0 + Crosshair::GAP + 1.0,
            "the bar is at {walking} while walking"
        );
        assert_eq!(stopped, 400.0 + Crosshair::GAP);
    }

    #[test]
    fn rapid_fire_opens_the_crosshair_gap_and_a_pause_closes_it() {
        let mut config = crate::test_support::test_config(
            crate::test_support::rifle_from(crate::test_support::mag(400, 400)),
            vec![],
        );
        config.cooldown_ticks = 6;
        let settle_ticks = (config.accuracy.settle_seconds * 60.0).ceil() as usize;
        let mode = ArenaMode::new(
            crate::test_support::arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            crate::test_support::wave_tuning(1),
        );
        let (bindings, _) = moho_input::bindings::ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = moho_app::GameClock::new(0.0, 1.0, 1.0);
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut step = |game: &mut SearchlightGame, command: &SearchlightCommand, ticks: usize| {
            for _ in 0..ticks {
                let mut ctx = TickContext {
                    tick: 0,
                    tick_length: std::time::Duration::from_secs_f32(1.0 / 60.0),
                    clock: &mut clock,
                };
                game.tick(&mut ctx, &(*command).into());
            }
            let frame_clock = moho_app::GameClock::default();
            let mut ctx = FrameContext::new(
                std::time::Duration::from_millis(16),
                &frame_clock,
                None,
                None,
            );
            game.frame(&mut ctx, 0.5);
            right_bar_inner(game)
        };

        let settled = step(&mut game, &SearchlightCommand::default(), 2);
        let first = step(&mut game, &fire, 1);
        let third = step(&mut game, &fire, 12);
        let fifth = step(&mut game, &fire, 12);
        let paused = step(&mut game, &SearchlightCommand::default(), settle_ticks + 3);

        assert_eq!(settled, 400.0 + Crosshair::GAP);
        assert!(
            first > settled + 1.0,
            "one shot left the gap at {first}, settled {settled}"
        );
        assert!(third > first + 1.0, "{third} is not wider than {first}");
        assert!(fifth > third, "{fifth} is not wider than {third}");
        assert_eq!(paused, 400.0 + Crosshair::GAP);
    }
}
