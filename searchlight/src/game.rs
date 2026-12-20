//! The prototype as a [`moho_app::Game`]: samples input, ticks the sim, and turns its
//! feedback into sound, a title status line, a hit flash and a crosshair.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use glam::{Affine3A, Mat3, Mat4, Quat, Vec3};
use moho_app::{Event, EventContext, FrameContext, Game, InitContext, TickContext, WindowMode};
use moho_audio::AudioSystem;
use moho_input::action_map::{ActionMap, TickPreview, handle_device_event, handle_window_event};
use moho_input::bindings::{Input, Modifiers, Trigger};
use moho_input::key::Key;
use moho_physics::{CharacterBody, CharacterState, HitVolume, Orbit, first_person_view, orbit_eye};
use moho_render_api::{
    InstanceGpu, Lens, Marker, MarkerId, MarkerStyle, MaterialGpu, MaterialKey, ReflectivePlane,
    ReflectivePlaneId, RenderMaterial, Renderable, TextureId, UiFrame, UiFrameSource, UiImage,
    UiMesh, UiRect, UiSampler, UiSource, UiTextureId, UiTextureSet, UiVertex, ViewCamera,
    WorldMesh, WorldMeshId,
};
use moho_renderer::{
    EffectHandle, LightingGpu, MarkStyle, RendererBackend, Scene, StreakStyle, WorldMeshes,
};
use searchlight_rules::prelude::*;
use winit::event::WindowEvent;
use winit::window::{CursorGrabMode, Window};

use moho_core::prefs::Prefs;
use moho_ui_shell::host::input_of;
use moho_ui_shell::{
    Anchor, EngineSettings, ItemLists, ListId, MenuEvent, MenuItem, Routing, RowRef, ScreenText,
    Slot, UiLayers, UiShell, apply_engine_command, apply_engine_settings,
};

use crate::aim::{Magnification, aimed_fov_y, look_scale};
use crate::arena::{box_mesh, control_mesh_id};
use crate::character;
use crate::console_commands::{self, ConsoleCommand, GodModeArg, HeadBobArg, SimpleArg};
use crate::control::ControlAction;
use crate::controls::{Capture, ControlsDraft, label};
use crate::debug_settings::{DebugSettings, GameRows};
use crate::fp_body::{
    Drawn, FramePose, GrabOffset, HeldModels, drawn_nodes, frame_pose, magazine_place,
    magazine_transform, rifle_transform, view_forward,
};
use crate::head_bob::{Bob, HeadBobLevel};
use crate::hud::Edge;
use crate::input::{
    InventoryCommand, SearchlightAction, SearchlightCommand, build_action_map, look_from,
    look_to_turn, resolve_lean, scale_look,
};
use crate::inventory;
use crate::lean::{lean_offset, rolled_view_matrix};
use crate::load_time::LoadTime;
use crate::menu::{
    MenuAction, conflict_screen, controls_rows_with, controls_screen, main_screen, pause_screen,
    settings_categories_screen, settings_page,
};
use crate::menu_feed::{MenuCamera, MenuFeed};
use crate::mode::ArenaMode;
use crate::sim::{
    CarrySheet, Feedback, RoundTrace, SearchlightSim, UseTarget, dummy_at, dummy_hit_volumes_of,
    standing_floor,
};
use crate::tag::SurfaceTag;
use crate::tracer::{Join, streak_head};
use crate::tuning::{CHECK_SHOW_TICKS, SHIPPED_BODY, STRIP_FADE_TICKS};
use crate::{TICK_HZ, hud};

/// The note on a Controls row whose edit was refused as reserved.
const REFUSED_NOTE: &str = "That input can't be bound";
/// Ticks a struck dummy segment stays lit.
const FLASH_TICKS: u32 = TICK_HZ / 6;
/// Dummy segment mesh ids start here, clear of the arena's (which count up from 0).
const DUMMY_MESH_BASE: u64 = 1 << 32;
/// Ticks a damage edge bar takes to fade out.
const EDGE_TICKS: u32 = TICK_HZ / 4;
/// Width of a damage edge bar, in pixels.
const EDGE_THICKNESS: f32 = 28.0;
/// Opacity of a damage edge bar at the moment of the hit.
const EDGE_ALPHA: u32 = 190;
const EDGE_RGB: [u8; 3] = [200, 20, 20];
/// A mesh handle the renderer never issues, so the empty actor draws are skipped.
const NO_MESH: u32 = u32::MAX;
/// The window title before any status line is appended.
pub const WINDOW_TITLE: &str = "Searchlight";
/// The vertical field of view before a saved one is applied.
const FOV_DEGREES: f32 = 75.0;
const NEAR: f32 = 0.05;
/// How far cascaded shadows reach, in metres.
const SHADOW_DISTANCE: f32 = 500.0;
const SHOT_VOLUME: f32 = 0.8;
/// The use prompt's distance below the crosshair, in logical points, and its size and colour.
const PROMPT_OFFSET_Y: f32 = 48.0;
const PROMPT_SIZE: f32 = 20.0;
const PROMPT_COLOR: [u8; 4] = [255, 255, 255, 230];
/// The rig strip's distance from the bottom edge, in logical points, and its size and colour.
const STRIP_OFFSET_Y: f32 = -96.0;
const STRIP_SIZE: f32 = 20.0;
const STRIP_COLOR: [u8; 4] = [220, 220, 220, 230];
/// The ammunition line's distance from the bottom right corner, in logical points, and its size.
const AMMO_OFFSET: [f32; 2] = [-24.0, -24.0];
const AMMO_SIZE: f32 = 24.0;
/// The load icon's distance from the bottom left corner, in logical points. It is drawn at the
/// strip's size.
const LOAD_ICON_OFFSET: [f32; 2] = [24.0, -24.0];
/// The stance marker's distance from the bottom left corner, in logical points: level with the
/// load icon and clear of its text. It is drawn at the strip's size.
const STANCE_MARKER_OFFSET: [f32; 2] = [110.0, -24.0];
/// The size of a weight line under a list, in logical points.
const WEIGHT_SIZE: f32 = 18.0;
/// The distance from the bottom edge to the bottom of the lowest weight line, and between
/// weight lines, in logical points: two lines fit the free band under the lists.
const WEIGHT_BOTTOM: f32 = 6.0;
const WEIGHT_PITCH: f32 = 22.0;

/// The colour the load icon is drawn in.
fn load_icon_color(icon: hud::LoadIcon) -> [u8; 4] {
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
fn stance_marker(stance: Stance) -> ScreenText {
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
fn list_centre_x(index: usize, count: usize) -> f32 {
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

fn window_title(status: &str) -> String {
    if status.is_empty() {
        WINDOW_TITLE.to_owned()
    } else {
        format!("{WINDOW_TITLE} | {status}")
    }
}

/// The glTF material name of the arena meshes that draw glossy.
const FLOOR_MATERIAL: &str = "floor";
const MARK_MATERIAL: &str = "mark";
const MARK_RUN_MATERIAL: &str = "mark_run";

const ARENA_FLOOR_GLOSS: f32 = 0.6;

/// How long a tracer streak is, in metres.
const TRACER_LENGTH: f32 = 3.0;
/// How wide a tracer streak is, in metres.
const TRACER_WIDTH: f32 = 0.03;
/// How long an ended tracer takes to fade, so a flight of two to four ticks still reads.
const TRACER_FADE: Duration = Duration::from_millis(150);

/// The streak a round in flight is drawn as.
fn tracer_style(material: u32) -> StreakStyle {
    StreakStyle {
        fade: TRACER_FADE,
        ..StreakStyle::new(TRACER_LENGTH, TRACER_WIDTH, material)
    }
}

/// Bullet mark appearance; `material` is the stage's own.
fn impact_style(material: u32) -> MarkStyle {
    MarkStyle {
        size: 0.05,
        material,
        lifetime: Duration::from_secs(20),
        fade: Duration::from_secs(2),
    }
}

/// Roll step between marks: the golden angle (radians), so marks in a row never line up.
const IMPACT_ROLL_STEP: f32 = 2.399_963_2;

/// Surface colours of the greybox world.
#[derive(Clone, Copy, Debug)]
enum Paint {
    Arena,
    ArenaFloor,
    Dummy,
    Struck,
    Control,
    ArenaMark,
    ArenaMarkRun,
    Tracer,
    ImpactMark,
}

impl RenderMaterial for Paint {
    fn to_gpu(&self) -> MaterialGpu {
        // World meshes draw as terrain: `albedo` colours up-facing surfaces, `params.xyz`
        // the rest, and `params.w > 0` makes the surface glow its colour.
        // `albedo.w` is a world mesh's gloss.
        let (top, side, glow, gloss) = match self {
            Paint::Arena => ([0.62, 0.62, 0.64], [0.42, 0.43, 0.46], 0.0, 0.0),
            Paint::ArenaFloor => (
                [0.62, 0.62, 0.64],
                [0.42, 0.43, 0.46],
                0.0,
                ARENA_FLOOR_GLOSS,
            ),
            Paint::Dummy => ([0.85, 0.6, 0.2], [0.7, 0.48, 0.16], 0.0, 0.0),
            Paint::Struck => ([1.0, 0.15, 0.1], [1.0, 0.15, 0.1], 1.0, 0.0),
            Paint::Control => ([0.25, 0.75, 0.35], [0.18, 0.55, 0.26], 0.0, 0.0),
            Paint::ArenaMark => ([0.95, 0.9, 0.2], [0.8, 0.75, 0.15], 0.0, 0.0),
            Paint::ArenaMarkRun => ([0.3, 0.85, 0.35], [0.22, 0.65, 0.26], 0.0, 0.0),
            Paint::Tracer => ([1.0, 0.85, 0.4], [1.0, 0.85, 0.4], 1.0, 0.0),
            Paint::ImpactMark => ([0.05, 0.05, 0.05], [0.05, 0.05, 0.05], 0.0, 0.0),
        };
        MaterialGpu {
            albedo: [top[0], top[1], top[2], gloss],
            params: [side[0], side[1], side[2], glow],
        }
    }

    fn dedup_key(&self) -> MaterialKey {
        MaterialKey {
            variant: *self as u8,
            albedo_bits: [0; 3],
            fuzz_bits: 0,
            ref_idx_bits: 0,
            extra_bits: [0; 3],
        }
    }
}

/// An actor type with no values: the scene draws its world meshes and no actors.
enum NoActor {}

impl Renderable for NoActor {
    type Material = Paint;

    fn material(&self) -> &Paint {
        match *self {}
    }

    fn to_instance_with_material(&self, _material_index: u32) -> InstanceGpu {
        match *self {}
    }
}

/// One drawn body part of a dummy, lit while it flashes.
#[derive(Debug)]
struct Segment {
    tag: SurfaceTag,
    id: WorldMeshId,
    mesh: WorldMesh,
    flash_left: u32,
    /// World-axis bounds `(min, max)` of the part's hit volume.
    bounds: (Vec3, Vec3),
}

/// The dummies' segments, in the frame the world draws them in.
fn dummy_segments(body: &CharacterBody, spawns: &[Vec3]) -> Vec<Segment> {
    let mut segments = Vec::new();
    for (index, &spawn) in spawns.iter().enumerate() {
        let (target, centre) = dummy_at(body, index, spawn);
        for volume in dummy_hit_volumes_of(body, target) {
            segments.push(Segment {
                tag: SurfaceTag::try_from(volume.tag).expect("dummy volumes carry part tags"),
                id: WorldMeshId(DUMMY_MESH_BASE + segments.len() as u64),
                mesh: box_mesh(centre + volume.offset, volume.half_extents),
                flash_left: 0,
                bounds: volume_bounds(centre, 0.0, &volume),
            });
        }
    }
    segments
}

/// The world-axis bounds `(min, max)` of `volume` on a body standing at `position` turned
/// `yaw` about the vertical: the volume's oriented box, axis-aligned.
fn volume_bounds(position: Vec3, yaw: f32, volume: &HitVolume) -> (Vec3, Vec3) {
    let facing = Quat::from_rotation_y(yaw);
    let axes = Mat3::from_quat(facing * volume.rotation);
    let half = axes.x_axis.abs() * volume.half_extents.x
        + axes.y_axis.abs() * volume.half_extents.y
        + axes.z_axis.abs() * volume.half_extents.z;
    let centre = position + facing * volume.offset;
    (centre - half, centre + half)
}

/// Linear RGBA of the outlines of the player's, an enemy's and a dummy's hit volumes.
const PLAYER_OUTLINE: [f32; 4] = [0.2, 1.0, 0.3, 1.0];
const ENEMY_OUTLINE: [f32; 4] = [1.0, 0.2, 0.2, 1.0];
const DUMMY_OUTLINE: [f32; 4] = [1.0, 0.9, 0.2, 1.0];

/// The hit-volume outlines take marker ids counting up from here, renumbered every frame
/// because the markers are cleared before each placement.
const OUTLINE_ID_BASE: u64 = 1 << 32;

/// One enemy's gun flash: its rifle and magazine are placed in the struck material while it
/// flashes.
#[derive(Debug)]
struct EnemyRig {
    target: u16,
    gun_flash: u32,
}

fn push_quad(
    vertices: &mut Vec<UiVertex>,
    indices: &mut Vec<u32>,
    min: [f32; 2],
    max: [f32; 2],
    color: [u8; 4],
) {
    let first = vertices.len() as u32;
    for pos in [min, [max[0], min[1]], max, [min[0], max[1]]] {
        vertices.push(UiVertex {
            pos,
            uv: [0.5, 0.5],
            color,
        });
    }
    indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
}

/// Four short bars around the screen centre, drawn as solid rects from a 1x1 white texture,
/// under the damage edge bars and the death tint when they are showing.
#[derive(Debug)]
struct Crosshair {
    texture_sent: bool,
    /// Opacity of the four bars in percent; at 0 they are not drawn.
    opacity: i32,
    /// Vertical field of view in degrees of the view the gap is measured against.
    fov_degrees: f32,
    dead: bool,
    /// Opacity of the damage bar on each screen edge, indexed front, right, behind, left.
    edges: [u8; 4],
    /// Whether a menu owns the view's overlay: nothing is drawn.
    hidden: bool,
    /// Half-angle in radians of the cone the next shot leaves in; the gap opens to mark it.
    spread: f32,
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
    const GAP: f32 = 4.0;
    const LENGTH: f32 = 9.0;
    const THICKNESS: f32 = 2.0;

    /// Pixels from the screen centre to the inner end of each bar, for a view `fov_y` radians
    /// tall drawn `height` pixels high: the resting gap plus the cone's circle on screen, by a
    /// pinhole projection.
    fn gap(spread: f32, fov_y: f32, height: f32) -> f32 {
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

/// Daylight from above and to one side.
fn lighting() -> LightingGpu {
    let sun = Vec3::new(0.4, 0.8, 0.45).normalize();
    LightingGpu {
        sun_direction: [sun.x, sun.y, sun.z, 1.0],
        moon_direction: [0.0, -1.0, 0.0, 0.0],
        ambient: [0.0, 0.0, 0.0, 0.15],
        params: [12.0, 0.0, 0.0, 0.0],
        ..LightingGpu::default()
    }
}

/// Keeps the pointer inside the window for mouse look; a platform that allows neither
/// grab leaves it free.
fn grab_cursor(window: &Window) {
    window.set_cursor_visible(false);
    let grabbed = window
        .set_cursor_grab(CursorGrabMode::Confined)
        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Locked));
    if let Err(error) = grabbed {
        tracing::warn!(%error, "cursor could not be captured, mouse look may leave the window");
    }
}

/// The player's body, the full body, the rifle and the magazine take mesh ids counting up from
/// here, clear of the arena's, the dummies' and the controls'.
const HELD_MESH_BASE: u64 = 5 << 32;

/// The next mesh and texture ids a staged model takes.
#[derive(Debug)]
struct StagedIds {
    mesh: u64,
    texture: u64,
}

/// One mesh of a staged model: its id, material and base-colour texture.
#[derive(Clone, Copy, Debug)]
struct StagedMesh {
    id: WorldMeshId,
    material: u32,
    texture: Option<TextureId>,
}

impl StagedMesh {
    /// Places this mesh at `transform` for the frame, with its texture when it has one.
    fn place(self, world: &mut WorldMeshes, transform: Affine3A) {
        match self.texture {
            Some(texture) => world.place_textured(self.id, transform, self.material, texture),
            None => world.place(self.id, transform, self.material),
        }
    }
}

/// A model uploaded to the scene, one [`StagedMesh`] per mesh in order.
#[derive(Debug)]
struct StagedModel {
    model: Arc<moho_level::Model>,
    meshes: Vec<StagedMesh>,
}

impl StagedModel {
    /// Places every mesh at rest under `root`, in `material` instead of its own when one is
    /// given.
    fn place_in(&self, world: &mut WorldMeshes, root: Affine3A, material: Option<u32>) {
        for (index, transform) in self.model.placements(root) {
            let mesh = StagedMesh {
                material: material.unwrap_or(self.meshes[index].material),
                ..self.meshes[index]
            };
            mesh.place(world, transform);
        }
    }
}

impl HeldStage {
    /// Places the full body standing at `root` in `pose`, skinned meshes with their palette,
    /// and the rifle on its hand with the magazine in it, both in `flash` when it is set.
    fn place_enemy(
        &mut self,
        world: &mut WorldMeshes,
        root: Affine3A,
        pose: &moho_level::anim::Pose,
        flash: Option<u32>,
    ) {
        let frame = FramePose::standing(root, pose);
        place_skinned_body(&self.enemy_body, &frame, &mut self.palette, world);
        self.place_rifle_and_magazine(&self.enemy_body.model, &frame, world, flash);
    }

    /// Places the rifle on the hand of `body` as `frame` poses it, and the magazine in the rifle,
    /// both in `flash` when it is set.
    fn place_rifle_and_magazine(
        &self,
        body: &moho_level::Model,
        frame: &FramePose,
        world: &mut WorldMeshes,
        flash: Option<u32>,
    ) {
        let rifle_root = self.place_rifle(body, frame, world, flash);
        let magazine_root = magazine_transform(rifle_root, &self.rifle.model, &self.magazine.model)
            .expect("with_held_body checked the rifle's socket and the magazine's attach");
        self.magazine.place_in(world, magazine_root, flash);
    }

    /// Places the rifle on the hand of `body` as `frame` poses it, in `flash` when it is set, and
    /// gives where it stands.
    fn place_rifle(
        &self,
        body: &moho_level::Model,
        frame: &FramePose,
        world: &mut WorldMeshes,
        flash: Option<u32>,
    ) -> Affine3A {
        let rifle_root = rifle_transform(body, frame, &self.rifle.model)
            .expect("with_held_body checked the body's hold and the rifle's grip");
        self.rifle.place_in(world, rifle_root, flash);
        rifle_root
    }

    /// Places the player's rifle, and the magazine where the sim's reload has it: in the well,
    /// in the off hand or nowhere.
    fn place_player_rifle(&self, frame: &FramePose, world: &mut WorldMeshes, sim: &SearchlightSim) {
        self.place_reload_rifle(
            (&self.body.model, &self.models, &self.grab),
            frame,
            world,
            sim,
        );
    }

    /// Places the player's rifle on the full body's hand, and the magazine where the sim's reload
    /// has it, as [`Self::place_player_rifle`] does for the first-person body.
    fn place_observer_rifle(
        &self,
        frame: &FramePose,
        world: &mut WorldMeshes,
        sim: &SearchlightSim,
    ) {
        self.place_reload_rifle(
            (
                &self.enemy_body.model,
                &self.observer_models,
                &self.observer_grab,
            ),
            frame,
            world,
            sim,
        );
    }

    /// Places the rifle on the hand of `body`, and the magazine where the sim's reload has it,
    /// worked out from `models` and `grab` for that body.
    fn place_reload_rifle(
        &self,
        (body, models, grab): (&moho_level::Model, &HeldModels, &GrabOffset),
        frame: &FramePose,
        world: &mut WorldMeshes,
        sim: &SearchlightSim,
    ) {
        let rifle_root = self.place_rifle(body, frame, world, None);
        let place = magazine_place(
            models,
            grab,
            frame,
            sim.reload_view(),
            sim.rifle().magazine().is_some(),
            rifle_root,
        )
        .expect("with_held_body checked the points the magazine is placed by");
        if let Some(root) = place {
            self.magazine.place_in(world, root, None);
        }
    }
}

/// Places every mesh of `body` as `frame` poses it: skinned meshes with their joint palette
/// (written to `palette` once per run of meshes on one skin), the rest at their node.
fn place_skinned_body(
    body: &StagedModel,
    frame: &FramePose,
    palette: &mut Vec<Affine3A>,
    world: &mut WorldMeshes,
) {
    let mut written = None;
    for (mesh, staged) in body.model.meshes().iter().zip(&body.meshes) {
        match &mesh.skin {
            Some(skin) => {
                if written != Some(skin.skin) {
                    frame.write_palette(&body.model, skin.skin, palette);
                    written = Some(skin.skin);
                }
                world.place_skinned(
                    staged.id,
                    frame.root(),
                    staged.material,
                    staged.texture,
                    palette,
                );
            }
            None => staged.place(world, frame.world(mesh.node)),
        }
    }
}

/// The player's body holding the rifle, as uploaded to the scene.
#[derive(Debug)]
struct HeldStage {
    body: StagedModel,
    /// The full body every enemy and dead body is placed from.
    enemy_body: StagedModel,
    rifle: StagedModel,
    magazine: StagedModel,
    /// The models as given, for the magazine's place.
    models: HeldModels,
    /// Where the off hand holds the magazine it takes, worked out once from the models.
    grab: GrabOffset,
    /// The models with the full body in the body's place, for the observer view's magazine.
    observer_models: HeldModels,
    /// [`Self::grab`] worked out from the full body.
    observer_grab: GrabOffset,
    /// The body's joint palette, refilled each frame.
    palette: Vec<Affine3A>,
}

/// The sound file each kind of callout plays, where one is set.
#[derive(Debug, Default)]
struct CalloutSounds {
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

/// Everything drawn or heard; the sim knows nothing of it.
#[derive(Debug)]
struct Stage {
    scene: Scene,
    /// Drawn instead of `scene` behind the main menu of a level without menu cameras.
    backdrop: Scene,
    segments: Vec<Segment>,
    dummy_material: u32,
    struck_material: u32,
    tracer_material: u32,
    impact_material: u32,
    impact_roll: f32,
    /// The streak drawn for each round, by the sim's round id.
    tracers: BTreeMap<u32, EffectHandle>,
    /// Where each traced round was first seen, by the sim's round id: its launch point.
    launches: BTreeMap<u32, Vec3>,
    /// How each round's streak joins the drawn muzzle to its path, by the sim's round id, fixed
    /// on the round's first drawn frame.
    joins: BTreeMap<u32, Join>,
    /// The traces of the ticks since the last frame, or of the last tick if a frame has drawn
    /// them.
    traces: Vec<RoundTrace>,
    /// Whether a frame has drawn `traces`.
    traces_shown: bool,
    /// The hull and eye the dummies and enemies are drawn from, the sim's own.
    body: CharacterBody,
    dummy_count: usize,
    enemies: Vec<EnemyRig>,
    edge_left: [u32; 4],
    crosshair: Arc<Mutex<Crosshair>>,
    /// Vertical field of view in degrees of every scene drawn.
    fov_degrees: f32,
    shot_sound: Option<PathBuf>,
    callout_sounds: CalloutSounds,
    window: Option<Arc<Window>>,
    status: String,
    /// The display name of the weapon in hand, which a dry click names.
    weapon_name: String,
    title: String,
    shell: Arc<Mutex<UiShell<ConsoleCommand, MenuAction>>>,
    /// Whether the cursor is captured for mouse look.
    cursor_captured: bool,
    /// Hit-volume outlines are in the scene.
    outlines_placed: bool,
    /// The player's body holding the rifle, when the game draws one.
    held: Option<HeldStage>,
    /// Times the cursor was captured, windowed or not, so tests can see it.
    #[cfg(test)]
    cursor_captures: u32,
}

impl Stage {
    /// Draws every scene at `fov` degrees (vertical) and sizes the crosshair's gap for it, and
    /// gives the crosshair `opacity` percent.
    fn set_view_rows(&mut self, fov: i32, opacity: i32) {
        self.fov_degrees = fov as f32;
        let mut crosshair = self
            .crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        crosshair.fov_degrees = self.fov_degrees;
        crosshair.opacity = opacity;
    }

    fn set_effects_quality(&mut self, quality: u32) {
        self.scene.effects_mut().set_quality(quality);
    }

    /// Takes in the traces of one tick. Those of ticks no frame has drawn yet merge by round id,
    /// the later tick winning, so a round that stopped between two frames keeps its end; the
    /// first tick after a frame starts afresh.
    fn absorb_traces(&mut self, traces: &[RoundTrace]) {
        if std::mem::take(&mut self.traces_shown) {
            self.traces.clear();
        }
        for trace in traces {
            self.launches.entry(trace.id).or_insert(trace.from);
            match self.traces.iter_mut().find(|held| held.id == trace.id) {
                Some(held) => *held = *trace,
                None => self.traces.push(*trace),
            }
        }
    }

    /// Ends every tracer and forgets the traces, for a sim whose rounds are gone or frozen.
    fn end_tracers(&mut self) {
        let effects = self.scene.effects_mut();
        for handle in std::mem::take(&mut self.tracers).into_values() {
            effects.end(handle);
        }
        self.launches.clear();
        self.joins.clear();
        self.traces.clear();
        self.traces_shown = false;
    }

    /// Draws one streak per absorbed trace, placed `alpha` of the way along its step, and ends
    /// the streak of each round that stopped or is no longer traced. An ended trace stays held
    /// until the next tick, so its streak is kept, ended, until it goes.
    ///
    /// `muzzle` is this frame's drawn muzzle, or `None` with no held body, when each round's
    /// launch point stands in for it. A streak's back end stays on the muzzle (see
    /// [`streak_head`]); a round that stopped within a streak of it draws none.
    fn show_tracers(&mut self, alpha: f32, muzzle: Option<Vec3>) {
        let style = tracer_style(self.tracer_material);
        let effects = self.scene.effects_mut();
        let traces = &self.traces;
        self.traces_shown = true;
        for trace in traces {
            let join = *self.joins.entry(trace.id).or_insert_with(|| {
                let launch = self.launches.get(&trace.id).copied().unwrap_or(trace.from);
                Join {
                    launch,
                    gap: muzzle.unwrap_or(launch) - launch,
                }
            });
            let muzzle = muzzle.unwrap_or(join.launch);
            let at = if trace.ended {
                trace.to
            } else {
                trace.from.lerp(trace.to, alpha)
            };
            let head = streak_head(&join, at, trace.heading, muzzle, trace.ended, TRACER_LENGTH);
            if let Some(head) = head {
                let handle = *self
                    .tracers
                    .entry(trace.id)
                    .or_insert_with(|| effects.begin_streak(style));
                effects.place_streak(handle, head, trace.heading);
            }
            let Some(&handle) = self.tracers.get(&trace.id) else {
                continue;
            };
            if trace.ended {
                effects.end(handle);
            }
        }
        self.tracers.retain(|id, handle| {
            let traced = traces.iter().any(|trace| trace.id == *id);
            if !traced {
                effects.end(*handle);
            }
            traced
        });
        let traced = |id: &u32| traces.iter().any(|trace| trace.id == *id);
        self.launches.retain(|id, _| traced(id));
        self.joins.retain(|id, _| traced(id));
    }

    fn new() -> Self {
        let mut scene = Scene::new();
        let dummy_material = scene.material_table.find_or_push(&Paint::Dummy);
        let struck_material = scene.material_table.find_or_push(&Paint::Struck);
        let tracer_material = scene.material_table.find_or_push(&Paint::Tracer);
        let impact_material = scene.material_table.find_or_push(&Paint::ImpactMark);
        Self {
            scene,
            backdrop: Scene::new(),
            segments: Vec::new(),
            dummy_material,
            struck_material,
            tracer_material,
            impact_material,
            impact_roll: 0.0,
            tracers: BTreeMap::new(),
            launches: BTreeMap::new(),
            joins: BTreeMap::new(),
            traces: Vec::new(),
            traces_shown: false,
            body: SHIPPED_BODY,
            dummy_count: 0,
            enemies: Vec::new(),
            edge_left: [0; 4],
            crosshair: Arc::new(Mutex::new(Crosshair::default())),
            fov_degrees: FOV_DEGREES,
            shot_sound: None,
            callout_sounds: CalloutSounds::default(),
            window: None,
            status: String::new(),
            weapon_name: String::new(),
            title: String::new(),
            shell: Arc::new(Mutex::new(UiShell::new(
                console_commands::console(&BTreeMap::new()).0,
            ))),
            cursor_captured: false,
            outlines_placed: false,
            held: None,
            #[cfg(test)]
            cursor_captures: 0,
        }
    }

    /// Uploads every mesh and base-colour image of the player's body, the rifle and the
    /// magazine, skinned meshes with their skins, to be placed each frame.
    fn add_held_body(&mut self, held: HeldModels, grab: GrabOffset, observer_grab: GrabOffset) {
        let models = held.clone();
        let observer_models = HeldModels {
            body: Arc::clone(&held.full_body),
            ..held.clone()
        };
        let mut next = StagedIds {
            mesh: HELD_MESH_BASE,
            texture: 0,
        };
        let body = self.stage_model(held.body, &mut next);
        let enemy_body = self.stage_model(held.full_body, &mut next);
        let rifle = self.stage_model(held.rifle, &mut next);
        let magazine = self.stage_model(held.magazine, &mut next);
        self.held = Some(HeldStage {
            body,
            enemy_body,
            rifle,
            magazine,
            models,
            grab,
            observer_models,
            observer_grab,
            palette: Vec::new(),
        });
    }

    /// Uploads `model`'s images and meshes under the ids `next` hands out.
    fn stage_model(&mut self, model: Arc<moho_level::Model>, next: &mut StagedIds) -> StagedModel {
        let materials: Vec<u32> = model
            .meshes()
            .iter()
            .map(|mesh| {
                self.scene
                    .material_table
                    .find_or_push(model.material_of(mesh))
            })
            .collect();
        let world = self.scene.world_meshes_mut();
        let textures: Vec<TextureId> = model
            .images()
            .iter()
            .map(|image| {
                let id = TextureId(next.texture);
                next.texture += 1;
                world.upsert_texture(id, image.image.clone());
                id
            })
            .collect();
        let mut meshes = Vec::with_capacity(model.meshes().len());
        for (mesh, material) in model.meshes().iter().zip(materials) {
            let id = WorldMeshId(next.mesh);
            next.mesh += 1;
            let upload = match &mesh.skin {
                Some(skin) => mesh
                    .mesh
                    .clone()
                    .with_skin(skin.joints.clone(), skin.weights.clone())
                    .expect(
                        "the loader gives each vertex of a skinned mesh its joints and weights",
                    ),
                None => mesh.mesh.clone(),
            };
            world.upsert_movable(id, upload);
            meshes.push(StagedMesh {
                id,
                material,
                texture: model
                    .material_of(mesh)
                    .base_colour_image
                    .map(|image| textures[image]),
            });
        }
        StagedModel { model, meshes }
    }

    /// Places the player's body as `pose` (from [`Stage::held_pose`]) draws it, skinned meshes
    /// with their palette, and the rifle in its hand with the magazine where the reload has it.
    /// Nothing without a held body. While the player is not settled standing the body is not
    /// drawn (the standing body would show its inside), but the rifle and magazine still are: the
    /// pose is pinned to the eye, so the standing hold keeps them where the view expects them.
    fn place_held_body(&mut self, sim: &SearchlightSim, pose: &FramePose) {
        let Some(held) = &mut self.held else {
            return;
        };
        let world = self.scene.world_meshes_mut();
        if sim.is_standing() {
            place_skinned_body(&held.body, pose, &mut held.palette, world);
        }
        held.place_player_rifle(pose, world, sim);
    }

    /// The pose of the player's body as this frame draws it from `drawn`. Nothing without a held
    /// body or a sim posing one.
    fn held_pose(&self, sim: &SearchlightSim, drawn: &Drawn) -> Option<FramePose> {
        let (held, animator) = (self.held.as_ref()?, sim.player_animator()?);
        Some(frame_pose(
            &held.body.model,
            animator,
            drawn,
            sim.held_body_tuning(),
            &sim.lean_view_tuning(),
        ))
    }

    /// Where the rifle's muzzle is drawn in `pose`, or `None` for a held body without a rifle
    /// muzzle, which the tracers then treat as no held body.
    fn drawn_muzzle(&self, pose: &FramePose) -> Option<Vec3> {
        let held = self.held.as_ref()?;
        let rifle = rifle_transform(&held.body.model, pose, &held.rifle.model)
            .expect("with_held_body checked the body's hold and the rifle's grip");
        let muzzle = held.rifle.model.node("muzzle")?.rest;
        Some((rifle * muzzle).translation.into())
    }

    /// Places the player's full body for the observer view: the sim's player animator pitched and
    /// leaned as the first-person body is, standing at the drawn yaw and feet with no pin under
    /// the camera, and the rifle on its hand with the magazine where the reload has it. Nothing without a held body or a sim posing one.
    fn place_observer_body(&mut self, sim: &SearchlightSim, drawn: &Drawn) {
        let (Some(held), Some(animator)) = (&mut self.held, sim.player_animator()) else {
            return;
        };
        let nodes = drawn_nodes(
            &held.enemy_body.model,
            animator,
            drawn,
            sim.held_body_tuning(),
            &sim.lean_view_tuning(),
        );
        let root =
            Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet);
        let pose = FramePose::from_nodes(root, nodes);
        let world = self.scene.world_meshes_mut();
        place_skinned_body(&held.enemy_body, &pose, &mut held.palette, world);
        held.place_observer_rifle(&pose, world, sim);
    }

    /// Captures the cursor for mouse look, if there is a window to capture it in.
    fn capture_cursor(&mut self) {
        #[cfg(test)]
        {
            self.cursor_captures += 1;
        }
        if let Some(window) = &self.window {
            grab_cursor(window);
        }
        self.cursor_captured = true;
    }

    fn release_cursor(&mut self) {
        if let Some(window) = &self.window {
            window.set_cursor_visible(true);
            if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
                tracing::warn!(%error, "cursor could not be released");
            }
        }
        self.cursor_captured = false;
    }

    /// The console shell. Never hold the guard across `draw`: the renderer locks the shell
    /// itself when it pulls the UI frame.
    fn shell(&self) -> MutexGuard<'_, UiShell<ConsoleCommand, MenuAction>> {
        self.shell.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add_arena(&mut self, meshes: Vec<WorldMesh>, dummy_spawns: &[Vec3]) {
        self.add_named_arena(meshes, &[], dummy_spawns, &[]);
    }

    /// Draws `meshes` as the arena, the one named `floor` in the glossy [`Paint::ArenaFloor`],
    /// those named `mark` in [`Paint::ArenaMark`], those named `mark_run` in
    /// [`Paint::ArenaMarkRun`] and the rest, or any past the end of `material_names`, in
    /// [`Paint::Arena`]. Declares `mirrors` to the scene as reflective planes, the `i`th
    /// under id `i`.
    fn add_named_arena(
        &mut self,
        meshes: Vec<WorldMesh>,
        material_names: &[Option<String>],
        dummy_spawns: &[Vec3],
        mirrors: &[ReflectivePlane],
    ) {
        for (index, mirror) in mirrors.iter().enumerate() {
            self.scene
                .reflective_planes_mut()
                .upsert(ReflectivePlaneId(index as u64), *mirror);
        }
        let arena_material = self.scene.material_table.find_or_push(&Paint::Arena);
        let floor_material = self.scene.material_table.find_or_push(&Paint::ArenaFloor);
        let mark_material = self.scene.material_table.find_or_push(&Paint::ArenaMark);
        let mark_run_material = self.scene.material_table.find_or_push(&Paint::ArenaMarkRun);
        for (index, mesh) in meshes.into_iter().enumerate() {
            let material = match material_names.get(index).and_then(Option::as_deref) {
                Some(FLOOR_MATERIAL) => floor_material,
                Some(MARK_MATERIAL) => mark_material,
                Some(MARK_RUN_MATERIAL) => mark_run_material,
                _ => arena_material,
            };
            self.scene.world_meshes_mut().upsert(
                crate::arena::arena_mesh_id(index),
                mesh,
                material,
            );
        }
        self.dummy_count = dummy_spawns.len();
        self.segments = dummy_segments(&self.body, dummy_spawns);
        for segment in &self.segments {
            self.scene.world_meshes_mut().upsert(
                segment.id,
                segment.mesh.clone(),
                self.dummy_material,
            );
        }
    }

    fn react(&mut self, feedback: &Feedback, audio: Option<&mut AudioSystem>) {
        if let Some(text) = hud::status_text(feedback, &self.weapon_name) {
            self.status = text;
        }
        match feedback {
            Feedback::Fired => self.play_shot(feedback, audio),
            Feedback::EnemyFired { target, .. } => {
                self.enemy_rig(*target).gun_flash = FLASH_TICKS;
                self.play_shot(feedback, audio);
            }
            Feedback::Hit { target, part, .. } => {
                let tag = SurfaceTag::Part {
                    target: *target,
                    part: *part,
                };
                if let Some(segment) = self.segments.iter_mut().find(|s| s.tag == tag) {
                    segment.flash_left = FLASH_TICKS;
                    self.scene.world_meshes_mut().upsert(
                        segment.id,
                        segment.mesh.clone(),
                        self.struck_material,
                    );
                }
            }
            Feedback::Callout { .. } => self.play_callout(feedback, audio),
            Feedback::Impact { point, normal } => {
                let style = impact_style(self.impact_material);
                self.scene
                    .effects_mut()
                    .mark(*point, *normal, self.impact_roll, style);
                self.impact_roll = (self.impact_roll + IMPACT_ROLL_STEP) % std::f32::consts::TAU;
            }
            _ => {}
        }
    }

    fn rig_index(&mut self, target: u16) -> usize {
        self.enemies
            .iter()
            .position(|rig| rig.target == target)
            .unwrap_or_else(|| {
                self.enemies.push(EnemyRig {
                    target,
                    gun_flash: 0,
                });
                self.enemies.len() - 1
            })
    }

    fn enemy_rig(&mut self, target: u16) -> &mut EnemyRig {
        let index = self.rig_index(target);
        &mut self.enemies[index]
    }

    /// Lights the damage bar on `edge`; it fades over [`EDGE_TICKS`].
    fn show_hit_edge(&mut self, edge: Edge) {
        self.edge_left[edge as usize] = EDGE_TICKS;
    }

    /// Places every living enemy as the full body at its floor point and yaw, in its animator's
    /// pose, with the rifle on its hand and the magazine in it; a dead or missing enemy is not
    /// placed, and without a staged full body none are.
    fn sync_enemies(&mut self, sim: &SearchlightSim) {
        let known = self.dummy_count + sim.enemy_count();
        for rig in &mut self.enemies {
            if usize::from(rig.target) >= known {
                rig.gun_flash = 0;
            }
        }
        for index in 0..sim.enemy_count() {
            let target = u16::try_from(self.dummy_count + index)
                .expect("the sim numbers its targets with a u16");
            let rig = self.enemy_rig(target);
            let Some(state) = sim.enemy_state(index) else {
                // The slot may be refilled by a new enemy, which must not inherit the flash.
                rig.gun_flash = 0;
                continue;
            };
            let flash = (rig.gun_flash > 0).then_some(self.struck_material);
            let (Some(held), Some(animator)) = (&mut self.held, sim.enemy_animator(index)) else {
                continue;
            };
            let floor = standing_floor(sim.character_body(), state.position);
            let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(state.yaw), floor);
            let pose = animator.pose(&held.enemy_body.model);
            held.place_enemy(self.scene.world_meshes_mut(), root, &pose, flash);
        }
    }

    /// Places each body the sim holds as the full body at its point and yaw, in the pose of its
    /// death animator.
    fn sync_bodies(&mut self, sim: &SearchlightSim) {
        let Some(held) = &mut self.held else {
            return;
        };
        for body in sim.bodies().values() {
            let Some(animator) = &body.animator else {
                continue;
            };
            let root =
                Affine3A::from_rotation_translation(Quat::from_rotation_y(body.yaw), body.point);
            let pose = animator.pose(&held.enemy_body.model);
            held.place_enemy(self.scene.world_meshes_mut(), root, &pose, None);
        }
    }

    /// With `shown`, outlines every hit volume of the player and of every living enemy and
    /// dummy where the sim has them; otherwise removes the outlines.
    fn sync_hit_volumes(&mut self, sim: &SearchlightSim, shown: bool) {
        if !shown {
            if std::mem::take(&mut self.outlines_placed) {
                self.scene.markers_mut().clear();
            }
            return;
        }
        self.outlines_placed = true;
        let enemy_volumes = dummy_hit_volumes_of(sim.character_body(), 0);
        let player = sim.player();
        let players = sim.player_hit_volumes().iter().map(|volume| {
            let bounds = volume_bounds(player.position, player.yaw, volume);
            (bounds, PLAYER_OUTLINE)
        });
        let enemies = (0..sim.enemy_count())
            .filter_map(|index| sim.enemy_state(index))
            .flat_map(|state| {
                enemy_volumes.iter().map(move |volume| {
                    let bounds = volume_bounds(state.position, state.yaw, volume);
                    (bounds, ENEMY_OUTLINE)
                })
            });
        let dummies = self
            .segments
            .iter()
            .map(|segment| (segment.bounds, DUMMY_OUTLINE));
        let markers = self.scene.markers_mut();
        markers.clear();
        for (next, (bounds, color)) in
            (OUTLINE_ID_BASE..).zip(players.chain(enemies).chain(dummies))
        {
            let outline = Marker::new(bounds.0.to_array(), bounds.1.to_array(), color)
                .with_style(MarkerStyle::Outline);
            markers.upsert(MarkerId(next), outline);
        }
    }

    /// Pushes the death tint and damage bars to the UI.
    fn refresh_hud(&self, dead: bool) {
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
    fn show_spread(&self, spread: f32) {
        self.crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .spread = spread;
    }

    fn hide_hud(&self) {
        self.crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hidden = true;
    }

    /// The rifle sound for a shot: the player's own from no position, an enemy's from where
    /// it fired. `None` for any other feedback or when no shot file is configured.
    fn shot_sound(&self, feedback: &Feedback) -> Option<moho_audio::AudioSource> {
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
    fn callout_sound(&self, feedback: &Feedback) -> Option<moho_audio::AudioSource> {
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

    fn play_callout(&self, feedback: &Feedback, audio: Option<&mut AudioSystem>) {
        let (Some(audio), Some(source)) = (audio, self.callout_sound(feedback)) else {
            return;
        };
        if let Err(error) = audio.play_audio_source(&source) {
            tracing::warn!(%error, path = source.path(), "callout could not be played");
        }
    }

    fn play_shot(&self, feedback: &Feedback, audio: Option<&mut AudioSystem>) {
        let (Some(audio), Some(source)) = (audio, self.shot_sound(feedback)) else {
            return;
        };
        if let Err(error) = audio.play_audio_source(&source) {
            tracing::warn!(%error, path = source.path(), "rifle shot could not be played");
        }
    }

    fn tick_flashes(&mut self) {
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

    /// Sets the window title to `vitals` and the latest status line.
    fn refresh_title(&mut self, vitals: &str) {
        let Some(window) = &self.window else {
            return;
        };
        let title = if self.status.is_empty() {
            window_title(vitals)
        } else {
            window_title(&format!("{vitals} | {}", self.status))
        };
        if title != self.title {
            window.set_title(&title);
            self.title = title;
        }
    }

    fn draw(&mut self, renderer: &mut dyn RendererBackend, eye: (Mat4, Vec3)) {
        self.draw_at(renderer, eye, self.fov_degrees);
    }

    /// Draws the arena from `eye` with a view `fov_degrees` tall.
    fn draw_at(&mut self, renderer: &mut dyn RendererBackend, eye: (Mat4, Vec3), fov_degrees: f32) {
        draw_scene(&mut self.scene, renderer, eye, fov_degrees);
    }

    fn draw_backdrop(&mut self, renderer: &mut dyn RendererBackend) {
        draw_scene(
            &mut self.backdrop,
            renderer,
            (Mat4::IDENTITY, Vec3::ZERO),
            self.fov_degrees,
        );
    }
}

/// How the observer view stands back from the player's eye: 3 m on open ground, never nearer
/// than 0.5 m, and 0.2 m off a wall.
const OBSERVER_ORBIT: Orbit = Orbit {
    distance: 3.0,
    min_distance: 0.5,
    radius: 0.2,
};

/// Draws `scene` from `eye` with a view `fov_degrees` tall; the renderer gives it the aspect
/// of its surface.
fn draw_scene(
    scene: &mut Scene,
    renderer: &mut dyn RendererBackend,
    eye: (Mat4, Vec3),
    fov_degrees: f32,
) {
    renderer.update_lighting(lighting());
    let (view, eye) = eye;
    let camera = ViewCamera {
        view,
        eye,
        lens: Lens {
            vertical_fov: fov_degrees.to_radians(),
            near: NEAR,
        },
    };
    let no_actors: &[NoActor] = &[];
    if let Err(error) = scene.render(renderer, no_actors, no_actors, NO_MESH, NO_MESH, camera) {
        tracing::warn!(%error, "skipped frame");
    }
}

/// What the player is looking at: the main menu, or the arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    MainMenu,
    Playing,
    Paused,
    /// The inventory: takes input like a menu while the loop keeps running.
    Inventory,
    /// The character screen: the player's stats and what contributes to them; takes input like
    /// a menu while the loop keeps running.
    Character,
}

impl Screen {
    /// Whether this is a screen over play that takes input like a menu while the loop keeps
    /// running: the inventory or the character screen.
    fn is_overlay(self) -> bool {
        matches!(self, Self::Inventory | Self::Character)
    }
}

/// The mode the window opens in for a saved `mode`: both fullscreen kinds open borderless.
pub fn start_window_mode(mode: moho_core::prefs::WindowMode) -> WindowMode {
    moho_ui_shell::runtime_window_mode(mode)
}

/// The FPS prototype's game: one level's rules and the input that drives it.
#[derive(Debug)]
pub struct SearchlightGame {
    screen: Screen,
    mode: ArenaMode,
    input: ActionMap<SearchlightAction>,
    /// The storage `input` previews the next tick into, so a drawn frame allocates nothing once
    /// warm. Drawing reads the game through a shared reference, hence the cell.
    tick_preview: RefCell<TickPreview<SearchlightAction>>,
    /// The player as the tick before the last left them, for blending the view.
    previous: CharacterState,
    /// The player's lean as the tick before the last left it, blended like `previous`.
    previous_lean: Lean,
    /// The lean tuning the view read as the tick before the last left it, blended like
    /// `previous_lean`.
    previous_lean_view: LeanTuning,
    /// The side the last command held a lean toward, for the most-recent-press rule.
    lean_side: Option<LeanSide>,
    /// Whether the window has focus; look is sampled only while it does.
    focused: bool,
    stage: Stage,
    /// The views the main menu cuts between behind itself.
    menu_feed: MenuFeed,
    god_mode: bool,
    /// The grade the `grade` command forces on new enemies; not saved, a force is a tuning
    /// session's lever. A host action like `god_mode`: once commands are per player slot, only
    /// slot 0's is read.
    forced_grade: Option<Grade>,
    /// Simple is on: shots are hitscan. Saved with the debug settings. A host action like
    /// `god_mode`.
    simple: bool,
    /// How hard gravity pulls on rounds; session state, standard at every launch. A host action
    /// like `god_mode`.
    round_gravity: GravityScale,
    /// How much the view bobs while moving. Saved with the game's settings.
    head_bob: HeadBobLevel,
    /// How long loading one round takes. Saved with the game's settings; sent on every command
    /// as a host level.
    /// `None` until a setting is loaded or applied: the commands then carry no load time and the
    /// sim's config applies.
    load_time: Option<LoadTime>,
    /// Aim was held as of the last tick: view state, read from the tick's frame once per tick.
    aiming: bool,
    /// The scale the pending look was sampled under: 1 unless `aiming` as of the last tick.
    /// Kept while the console drops `aiming`, and fixed when sampled so a later zoom change
    /// cannot rescale a look already drawn.
    look_scale: f32,
    /// How much a held Aim magnifies the view. Saved with the debug settings.
    zoom: Magnification,
    /// The view bob after the last tick, and the tick before it for blending.
    bob: Bob,
    previous_bob: Bob,
    /// The sim's view kick as the last tick began, in radians, blended toward the current one by
    /// the frame like `previous_bob`.
    previous_kick: f32,
    /// The listener of the last frame, read from the view that frame draws.
    listener: moho_audio::Listener,
    debug_settings: Option<DebugSettings>,
    /// A `fullscreen` command waiting for a frame, the first place a window mode can be
    /// requested.
    flip_window_pending: bool,
    /// Engine settings waiting for a frame, the first place the renderer, audio and window can
    /// be reached.
    pending_settings: Option<EngineSettings>,
    /// The move the inventory screen asked for since the last tick, sent with the next command.
    queued_inventory: Option<InventoryCommand>,
    /// The inventory as it was when the screen's lists were last built. Rows are indices, so a
    /// tick that changes the inventory under them (a box emptied, a reload's ejected magazine
    /// appended) can shift them, and a pick on a stale row would aim at another item. A pick is
    /// dropped while the live inventory differs from this; a shorter live one also ends a held
    /// `Load` pick.
    shown_inventory: Vec<searchlight_rules::Item>,
    /// The bindings being edited while the Controls page is open.
    controls: Option<ControlsDraft>,
    /// The action whose details the Controls page shows; at most one.
    open_action: Option<SearchlightAction>,
    /// The action whose last edit was refused as reserved; its row notes it on the next refresh.
    refused: Option<SearchlightAction>,
    /// Ticks the rig strip stays up after the last trigger.
    strip_ticks_left: u32,
    /// Outlines of every character's hit volumes are drawn; session state, off at every launch.
    hit_volumes: bool,
    /// The camera orbits behind the player's own body; session state, off at every launch.
    observer: bool,
    /// How the player reads their ammunition.
    ammo_readout: hud::AmmoReadout,
    /// Whether a reading takes its band's colour.
    colour_coding: bool,
    /// The last magazine check, shown while `check_ticks_left` runs.
    check_reading: Option<MagazineReading>,
    /// Ticks the last check's reading stays up.
    check_ticks_left: u32,
}

impl SearchlightGame {
    /// A game ticking `mode` with commands sampled from `input`.
    pub fn new(mode: ArenaMode, input: ActionMap<SearchlightAction>) -> Self {
        let previous = mode.sim().player();
        let previous_lean_view = mode.sim().lean_view_tuning();
        Self {
            screen: Screen::Playing,
            mode,
            input,
            tick_preview: RefCell::new(TickPreview::default()),
            previous,
            previous_lean: Lean::default(),
            previous_lean_view,
            lean_side: None,
            focused: true,
            stage: Stage::new(),
            menu_feed: MenuFeed::new(Vec::new()),
            god_mode: false,
            forced_grade: None,
            simple: false,
            round_gravity: GravityScale::default(),
            head_bob: HeadBobLevel::DEFAULT,
            load_time: None,
            aiming: false,
            look_scale: 1.0,
            zoom: Magnification::DEFAULT,
            bob: Bob::REST,
            previous_bob: Bob::REST,
            previous_kick: 0.0,
            listener: moho_audio::Listener::default(),
            debug_settings: None,
            flip_window_pending: false,
            pending_settings: None,
            queued_inventory: None,
            shown_inventory: Vec::new(),
            controls: None,
            open_action: None,
            refused: None,
            strip_ticks_left: 0,
            hit_volumes: false,
            observer: false,
            ammo_readout: hud::AmmoReadout::CheckPips,
            colour_coding: true,
            check_reading: None,
            check_ticks_left: 0,
        }
    }

    /// The ammunition line the HUD shows now: the constant counter while it is the readout, or a
    /// check's reading for the ticks it stays up; `None` when nothing shows.
    fn ammo_text(&self) -> Option<hud::AmmoText> {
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

    #[must_use]
    pub fn with_main_menu(mut self) -> Self {
        self.screen = Screen::MainMenu;
        self.stage.shell().menu_mut().push(main_screen());
        self
    }

    /// Whether input goes to the console or the menu instead of the game: the loop pauses,
    /// the action map is fed nothing and no look is sampled.
    fn input_captured(&self) -> bool {
        self.screen != Screen::Playing || self.stage.shell().captures_input()
    }

    /// Whether the window opens with the cursor captured: only when it opens in play, since the
    /// main menu needs a free pointer.
    fn captures_cursor_on_start(&self) -> bool {
        self.screen == Screen::Playing
    }

    fn enter_play(&mut self) {
        self.screen = Screen::Playing;
        self.stage.shell().menu_mut().clear();
        // Whatever was pressed or moved over the menu must not act in the arena.
        self.input.release_all();
        self.input.discard_edges();
        self.input.reset_look();
        self.stage.capture_cursor();
    }

    fn pause(&mut self) {
        self.screen = Screen::Paused;
        self.stage.shell().menu_mut().push(pause_screen());
        self.hand_input_to_screen();
    }

    /// Whether `input` is bound to `action`.
    fn is_bound(&self, action: SearchlightAction, input: Input) -> bool {
        self.input
            .bindings()
            .get(action)
            .iter()
            .any(|binding| binding.input == input)
    }

    /// Whether the loop stands still: on the main menu or the pause menu, or with the console
    /// open. The inventory and character screens take input but leave the world running.
    fn loop_paused(&self) -> bool {
        !(self.screen == Screen::Playing || self.screen.is_overlay())
            || self.stage.shell().console_mut().is_open()
    }

    /// The lists the inventory screen shows: the loot screen while a body is open, otherwise
    /// the gear screen.
    fn inventory_lists(&self) -> ItemLists<MenuAction> {
        let sim = self.mode.sim();
        let weapon = sim.weapon_item();
        match sim.looted_remains() {
            Some(remains) => {
                inventory::loot_lists(sim.loadout(), remains, sim.looted_grade(), weapon, |id| {
                    sim.item_def(id)
                })
            }
            None => inventory::gear_lists_in_hand(
                sim.loadout(),
                weapon,
                |id| sim.item_def(id),
                sim.loading(),
                sim.is_reloading(),
            ),
        }
    }

    /// The colour of the HUD's load icon, from the sim's load state.
    pub fn load_icon(&self) -> hud::LoadIcon {
        hud::load_icon(self.mode.sim().carry_sheet().state)
    }

    /// Opens the character screen over play, the world still running behind it.
    fn open_character(&mut self) {
        self.screen = Screen::Character;
        let lists = character::character_lists(self.mode.sim());
        self.stage.shell().menu_mut().push_lists(lists);
        self.hand_input_to_screen();
    }

    /// `command` with the host's levels and the inventory command the screen queued, the parts
    /// of a tick's command that do not come from the player's hands.
    fn with_host_levels(&mut self, command: SearchlightCommand) -> SearchlightCommand {
        SearchlightCommand {
            god_mode: self.god_mode,
            forced_grade: self.forced_grade,
            simple: self.simple,
            round_gravity: self.round_gravity,
            load_ticks: self.load_time.map(|time| time.ticks(TICK_HZ)),
            inventory: self.queued_inventory.take(),
            ..command
        }
    }

    /// Opens the inventory screen over play, the world still running behind it.
    fn open_inventory(&mut self) {
        self.screen = Screen::Inventory;
        let lists = self.inventory_lists();
        self.shown_inventory = self.mode.sim().loadout().inventory().to_vec();
        self.stage.shell().menu_mut().push_lists(lists);
        self.hand_input_to_screen();
    }

    /// Closes the inventory screen and tells the sim, which ends the looting.
    fn close_inventory(&mut self) {
        if self.queued_inventory.is_some() {
            tracing::debug!("inventory move dropped by a close in the same tick");
        }
        self.queued_inventory = Some(InventoryCommand::Close);
        self.enter_play();
    }

    /// Drops what play held or looked at and frees the cursor for a screen to use.
    fn hand_input_to_screen(&mut self) {
        self.input.release_all();
        self.input.discard_edges();
        self.input.reset_look();
        self.stage.release_cursor();
    }

    /// Queues what dropping row `row` of list `from` onto list `to` means, for the next tick: a
    /// move, or on the Weapons list a hand reload that may instead say on the status line why it
    /// cannot be. One command is sent per tick: a second request before it is sent is dropped,
    /// as is one that names worn equipment or a row that is gone.
    fn queue_move(&mut self, row: u32, from: ListId, to: ListId) {
        if !self.can_queue_pick("move") {
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let drop = inventory::drop_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (from, row),
            to,
        );
        match drop {
            Ok(command) => self.queued_inventory = Some(command),
            Err(Some(status)) => self.stage.status = status.to_owned(),
            Err(None) => tracing::debug!(
                from = from.0,
                row,
                to = to.0,
                "inventory move dropped: nothing movable there, or nothing drops on that list"
            ),
        }
    }

    /// Queues the move of the magazine on row `row` of list `list` to a free slot, or says on the
    /// status line why it cannot be. One command is sent per tick and a second request before it
    /// is sent is dropped. A pick on the body list after the body moved out of reach says so and
    /// queues nothing.
    fn queue_put_in_slot(&mut self, row: u32, list: ListId) {
        if !self.can_queue_pick("put in a slot") {
            return;
        }
        if self.refuse_out_of_reach_body_pick(list) {
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let put = inventory::put_in_slot_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (list, row),
        );
        match put {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => self.stage.status = status.to_owned(),
        }
    }

    /// Queues putting the weapon on row `row` of list `list` in a free slot, or says on the status
    /// line why it cannot be. One command is sent per tick and a second request before it is sent
    /// is dropped. A pick on the body list after the body moved out of reach says so and queues
    /// nothing.
    fn queue_equip(&mut self, row: u32, list: ListId) {
        if !self.can_queue_pick("equip") {
            return;
        }
        if self.refuse_out_of_reach_body_pick(list) {
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let equip = inventory::equip_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            (list, row),
            |id| sim.item_def(id),
        );
        match equip {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => self.stage.status = status.to_owned(),
        }
    }

    /// Queues the wearing of row `row` of the inventory list for the next tick. Like a move, one
    /// command is sent per tick and a second request before it is sent is dropped; a wear
    /// picked on any other list is dropped.
    fn queue_wear(&mut self, row: u32, list: ListId) {
        if list != inventory::INVENTORY {
            tracing::debug!(list = list.0, "wear dropped: not an inventory row");
            return;
        }
        if let Some(pending) = self.queued_inventory {
            tracing::debug!(?pending, row, "wear dropped: one is already queued");
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let Some(Source::Inventory(from)) =
            inventory::source_of(list, row, sim.loadout(), None, sim.weapon_item(), |id| {
                sim.item_def(id)
            })
        else {
            tracing::debug!(row, "wear dropped: no inventory item on that row");
            return;
        };
        self.queued_inventory = Some(InventoryCommand::Wear { from });
    }

    /// Whether a pick on `list` must be refused because it is the body's list and the body moved
    /// out of reach; if so the status line says so.
    fn refuse_out_of_reach_body_pick(&mut self, list: ListId) -> bool {
        let refuse = list == inventory::BODY && self.mode.sim().looted_out_of_reach();
        if refuse {
            inventory::OUT_OF_REACH.clone_into(&mut self.stage.status);
        }
        refuse
    }

    /// Whether a pick on the inventory screen (`what` names it for the log) may queue a command:
    /// none is already queued, and no tick since the last frame has changed the inventory under
    /// the rows shown (a box emptied, say), which would point the pick at another item.
    fn can_queue_pick(&self, what: &'static str) -> bool {
        if let Some(pending) = self.queued_inventory {
            tracing::debug!(?pending, what, "pick dropped: one is already queued");
            return false;
        }
        if self.mode.sim().loadout().inventory() != self.shown_inventory {
            tracing::debug!(
                what,
                "pick dropped: the inventory changed since its rows were shown"
            );
            return false;
        }
        true
    }

    /// Queues the loading of the magazine on row `row` of list `list` from the box on row
    /// `target`, for the next tick, or says on the status line why it cannot be. Like a move, one
    /// command is sent per tick and a second request before it is sent is dropped.
    fn queue_load(&mut self, magazine: (ListId, u32), target: &RowRef<MenuAction>) {
        let MenuAction::Item(boxed) = target.item else {
            return;
        };
        if !self.can_queue_pick("load") {
            return;
        }
        let sim = self.mode.sim();
        let row = |row: u32| usize::try_from(row).expect("a row index fits usize");
        match inventory::load_command(
            sim.loadout(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (magazine.0, row(magazine.1)),
            (target.list, row(boxed)),
        ) {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => self.stage.status = status.to_owned(),
        }
    }

    /// Answers what the player chose on the menu screens since the last call.
    fn answer_menu(&mut self, ctx: &mut EventContext<'_>) {
        let events = self.stage.shell().menu_mut().take_events();
        for event in events {
            match event {
                MenuEvent::Chosen(MenuAction::Play | MenuAction::Resume) => self.enter_play(),
                MenuEvent::Chosen(MenuAction::Settings) => {
                    self.stage
                        .shell()
                        .menu_mut()
                        .push(settings_categories_screen());
                }
                MenuEvent::Chosen(MenuAction::Page(page)) => {
                    let settings = self.debug_settings.as_ref().map_or_else(
                        || EngineSettings::from_prefs(&Prefs::default()),
                        |saved| EngineSettings::from_prefs(saved.prefs()),
                    );
                    let rows = self.game_rows();
                    self.stage
                        .shell()
                        .menu_mut()
                        .push(settings_page(page, settings, &rows));
                }
                MenuEvent::Chosen(MenuAction::Controls) => {
                    let draft = ControlsDraft::new(self.input.bindings());
                    self.open_action = None;
                    self.stage.shell().menu_mut().push(controls_screen(&draft));
                    self.controls = Some(draft);
                }
                MenuEvent::Chosen(MenuAction::ApplyControls) => self.apply_controls(),
                MenuEvent::Chosen(MenuAction::ResetControls) => {
                    if let Some(draft) = &mut self.controls {
                        draft.reset_all();
                    }
                    self.show_controls();
                }
                MenuEvent::Chosen(MenuAction::Rebind(_)) => {}
                MenuEvent::Chosen(MenuAction::ResetAction(action)) => {
                    if let Some(draft) = &mut self.controls {
                        draft.reset(action);
                    }
                    self.show_controls();
                }
                MenuEvent::Chosen(MenuAction::Back) if self.screen == Screen::Inventory => {
                    self.close_inventory();
                }
                MenuEvent::Chosen(MenuAction::Back) if self.screen == Screen::Character => {
                    self.enter_play();
                }
                MenuEvent::Chosen(MenuAction::Back) => {
                    self.controls = None;
                    self.open_action = None;
                    self.stage.shell().menu_mut().pop();
                }
                MenuEvent::Chosen(MenuAction::Replace) => self.answer_conflict(true),
                MenuEvent::Chosen(MenuAction::Cancel) => self.answer_conflict(false),
                MenuEvent::Chosen(MenuAction::Quit) => ctx.request_exit(),
                MenuEvent::SettingsApplied(settings) => self.settings_applied(settings),
                MenuEvent::GameSettingsApplied(values) => self.game_settings_applied(&values),
                MenuEvent::MoveRequested {
                    item: MenuAction::Item(row),
                    from,
                    to,
                    at: _,
                } => self.queue_move(row, from, to),
                MenuEvent::Captured {
                    action: MenuAction::Rebind(action),
                    slot,
                    input,
                } => self.captured(action, slot, input),
                MenuEvent::Cleared {
                    action: MenuAction::Rebind(action),
                    slot,
                } => {
                    if let Some(draft) = &mut self.controls {
                        draft.clear(action, slot);
                    }
                    self.show_controls();
                }
                MenuEvent::Captured { .. } | MenuEvent::Cleared { .. } => self.show_controls(),
                MenuEvent::ModeChosen { action, mode } => {
                    if let (MenuAction::Rebind(action), Some(draft)) = (action, &mut self.controls)
                    {
                        draft.set_mode(action, mode);
                    }
                    self.show_controls();
                }
                MenuEvent::DetailsToggled {
                    action: MenuAction::Rebind(action),
                } => {
                    self.open_action = (self.open_action != Some(action)).then_some(action);
                    self.show_controls();
                }
                MenuEvent::Picked {
                    action: MenuAction::Rebind(action),
                    slot,
                    trigger,
                    modifiers,
                } => self.picked(action, slot, trigger, modifiers),
                MenuEvent::DetailsToggled { .. } | MenuEvent::Picked { .. } => {
                    self.show_controls();
                }
                MenuEvent::ActionPicked {
                    action: MenuAction::ItemAction(inventory::ItemAction::Wear),
                    item: MenuAction::Item(row),
                    list,
                    ..
                } => self.queue_wear(row, list),
                MenuEvent::ActionPicked {
                    action: MenuAction::ItemAction(inventory::ItemAction::PutInSlot),
                    item: MenuAction::Item(row),
                    list,
                    ..
                } => self.queue_put_in_slot(row, list),
                MenuEvent::ActionPicked {
                    action: MenuAction::ItemAction(inventory::ItemAction::Equip),
                    item: MenuAction::Item(row),
                    list,
                    ..
                } => self.queue_equip(row, list),
                MenuEvent::ActionPicked {
                    action: MenuAction::ItemAction(inventory::ItemAction::Load),
                    item: MenuAction::Item(row),
                    list,
                    target: Some(target),
                } => self.queue_load((list, row), &target),
                MenuEvent::MoveRequested { .. }
                | MenuEvent::ActionPicked { .. }
                | MenuEvent::BarChosen { .. }
                | MenuEvent::Chosen(MenuAction::Item(_) | MenuAction::ItemAction(_)) => {}
            }
        }
    }

    /// Shows the Controls page's rows from the draft.
    fn show_controls(&mut self) {
        if let Some(draft) = &self.controls {
            let mut rows = controls_rows_with(draft, self.open_action);
            if let Some(refused) = self.refused.take() {
                for row in &mut rows {
                    if let MenuItem::Control {
                        action: MenuAction::Rebind(action),
                        note,
                        ..
                    } = row
                        && *action == refused
                    {
                        *note = Some(REFUSED_NOTE.to_owned());
                    }
                }
            }
            self.stage.shell().menu_mut().set_items(rows);
        }
    }

    /// Stages a captured `input` for `action`'s `slot` on the Controls page, or asks about the
    /// action that holds it.
    fn captured(&mut self, action: SearchlightAction, slot: Slot, input: Input) {
        let Some(draft) = &mut self.controls else {
            return;
        };
        let outcome = draft.capture(action, slot, input);
        self.answer_edit(action, outcome);
    }

    /// Stages the kind and modifiers a picker chose for `action`'s `slot`.
    fn picked(
        &mut self,
        action: SearchlightAction,
        slot: Slot,
        trigger: Trigger,
        modifiers: Modifiers,
    ) {
        let Some(draft) = &mut self.controls else {
            return;
        };
        let outcome = draft.pick(action, slot, trigger, modifiers);
        self.answer_edit(action, outcome);
    }

    /// Answers an edit of `action`'s row: a conflict opens the dialog, a refusal is noted on the
    /// row, anything else refreshes the page.
    fn answer_edit(&mut self, action: SearchlightAction, outcome: Capture) {
        match outcome {
            Capture::Conflict { by, .. } => {
                let held = self
                    .controls
                    .as_ref()
                    .and_then(ControlsDraft::pending_binding)
                    .map_or_else(String::new, moho_input::bindings::Binding::label);
                let dialog = conflict_screen(&held, label(by));
                self.stage.shell().menu_mut().push(dialog);
            }
            Capture::Reserved => {
                self.refused = Some(action);
                self.show_controls();
            }
            Capture::Set | Capture::Unchanged => self.show_controls(),
        }
    }

    /// Closes the conflict dialog, answers it through the draft and refreshes the Controls rows.
    fn answer_conflict(&mut self, replace: bool) {
        if let Some(draft) = &mut self.controls {
            if replace {
                draft.replace();
            } else {
                draft.cancel();
            }
        }
        self.stage.shell().menu_mut().pop();
        self.show_controls();
    }

    /// Makes the drafted bindings live, replacing the action map, and saves them; a failed save
    /// warns and the bindings stay live for the session.
    fn apply_controls(&mut self) {
        let Some(draft) = &self.controls else {
            return;
        };
        let bindings = draft.bindings();
        let prefs = self
            .debug_settings
            .as_ref()
            .map_or_else(Prefs::default, |saved| saved.prefs().clone());
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_bindings(&bindings)
        {
            tracing::warn!(%error, "bindings not saved");
        }
        self.input = build_action_map(bindings, &prefs);
    }

    /// The game rows as the game holds them now.
    fn game_rows(&self) -> GameRows {
        let (fov, opacity) = {
            let crosshair = self
                .stage
                .crosshair
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (self.stage.fov_degrees as i32, crosshair.opacity)
        };
        GameRows {
            fov,
            crosshair_opacity: opacity,
            head_bob: self.head_bob,
            load_time: self.load_time.unwrap_or(LoadTime::DEFAULT),
            ammo_readout: self.ammo_readout,
            colour_coding: self.colour_coding,
        }
    }

    /// Makes `rows` live.
    fn apply_game_rows(&mut self, rows: GameRows) {
        self.ammo_readout = rows.ammo_readout;
        self.colour_coding = rows.colour_coding;
        self.head_bob = rows.head_bob;
        self.load_time = Some(rows.load_time);
        self.stage.set_view_rows(rows.fov, rows.crosshair_opacity);
    }

    /// Applies and saves the game rows a page sent. A row the page does not carry keeps the
    /// value the game holds; a failed save warns and the values stay for the session.
    fn game_settings_applied(&mut self, values: &BTreeMap<String, i32>) {
        let mut rows = self.game_rows();
        if let Some(&fov) = values.get(GameRows::FOV_KEY) {
            rows.fov = fov.clamp(GameRows::FOV_MIN, GameRows::FOV_MAX);
        }
        if let Some(&opacity) = values.get(GameRows::CROSSHAIR_OPACITY_KEY) {
            rows.crosshair_opacity = opacity.clamp(
                GameRows::CROSSHAIR_OPACITY_MIN,
                GameRows::CROSSHAIR_OPACITY_MAX,
            );
        }
        if let Some(&percent) = values.get(HeadBobLevel::KEY) {
            rows.head_bob = HeadBobLevel::nearest(percent);
        }
        if let Some(&ms) = values.get(LoadTime::KEY) {
            rows.load_time = LoadTime::clamped(ms);
        }
        if let Some(readout) = values
            .get(hud::AmmoReadout::KEY)
            .and_then(|&position| hud::AmmoReadout::from_position(position))
        {
            rows.ammo_readout = readout;
        }
        if let Some(on) = values
            .get(GameRows::COLOUR_CODING_KEY)
            .and_then(|&position| GameRows::colour_coding_from_position(position))
        {
            rows.colour_coding = on;
        }
        self.apply_game_rows(rows);
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_game_rows(rows)
        {
            tracing::warn!(%error, "game settings not saved");
        }
    }

    /// Saves the head bob; a failed save warns and the value stays for the session.
    fn save_head_bob(&mut self) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_head_bob(self.head_bob)
        {
            tracing::warn!(%error, head_bob = self.head_bob.percent(), "head bob not saved");
        }
    }

    fn save_zoom(&mut self) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_zoom(self.zoom)
        {
            tracing::warn!(%error, zoom = self.zoom.get(), "zoom not saved");
        }
    }

    /// The scale of the pending look, by the aim state it was sampled under: 1 unzoomed.
    fn aim_look_scale(&self) -> f32 {
        self.look_scale
    }

    /// The vertical field of view the play view draws with, in degrees.
    fn play_fov_degrees(&self) -> f32 {
        if self.aiming {
            aimed_fov_y(self.stage.fov_degrees.to_radians(), self.zoom).to_degrees()
        } else {
            self.stage.fov_degrees
        }
    }

    /// Saves the applied `settings`, sets the look from them and queues them for the next frame,
    /// which hands the renderer, audio and window theirs.
    fn settings_applied(&mut self, settings: EngineSettings) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_engine_settings(settings)
        {
            tracing::warn!(%error, "settings not saved");
        }
        self.input.set_look(look_from(
            settings.mouse_sensitivity,
            settings.mouse_smoothing,
            settings.invert_mouse_y,
        ));
        self.pending_settings = Some(settings);
    }

    /// Saves `applied`, whose shadow quality the renderer lowered because the GPU could not
    /// allocate the asked level, so the next start does not ask for it again.
    fn save_fallen_back_settings(&mut self, applied: EngineSettings) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_engine_settings(applied)
        {
            tracing::warn!(%error, "lowered shadow quality not saved");
        }
    }

    /// Starts in the god mode `settings` holds and saves every change to it. The engine settings
    /// it holds apply on the first frame.
    #[must_use]
    pub fn with_debug_settings(mut self, settings: DebugSettings) -> Self {
        self.god_mode = settings.god_mode();
        self.simple = settings.simple();
        self.zoom = settings.zoom();
        self.apply_game_rows(settings.game_rows());
        self.pending_settings = Some(EngineSettings::from_prefs(settings.prefs()));
        self.debug_settings = Some(settings);
        self
    }

    /// Hands the renderer the Brightness the debug settings' prefs hold.
    fn apply_saved_brightness(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_brightness(settings.prefs().brightness());
        }
    }

    /// Caps the cascaded shadows at `SHADOW_DISTANCE`: with no far plane they would otherwise
    /// stretch to the engine maximum and thin out the near cascades.
    fn apply_shadow_distance(&self, renderer: &mut dyn RendererBackend) {
        renderer.set_shadow_distance(SHADOW_DISTANCE);
    }

    /// Hands the renderer the Mirrors level the debug settings' prefs hold.
    fn apply_saved_mirror_quality(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_mirror_quality(settings.prefs().mirror_quality() as u8);
        }
    }

    fn apply_saved_bloom(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_bloom_quality(settings.prefs().bloom() as u8);
        }
    }

    /// Hands the renderer the Reflections level the debug settings' prefs hold.
    fn apply_saved_reflections(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_reflection_quality(settings.prefs().reflections() as u8);
        }
    }

    /// Hands the renderer the Auto-exposure setting the debug settings' prefs hold.
    fn apply_saved_auto_exposure(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_auto_exposure(settings.prefs().auto_exposure());
        }
    }

    /// Applies the console's queued commands in order, saves god mode once if they changed it,
    /// and reports the value after each bare `tgm`.
    fn apply_console_commands(&mut self) {
        let queued = self.stage.shell().console_mut().take_commands();
        if queued.is_empty() {
            return;
        }
        let before = self.god_mode;
        let simple_before = self.simple;
        for command in queued {
            match command {
                ConsoleCommand::GodMode(GodModeArg::Toggle) => {
                    self.god_mode = !self.god_mode;
                    let text = if self.god_mode {
                        "God mode: on"
                    } else {
                        "God mode: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::GodMode(GodModeArg::Set(on)) => self.god_mode = on,
                ConsoleCommand::Fullscreen => self.flip_window_pending = true,
                ConsoleCommand::ForceGrade(grade) => self.forced_grade = grade,
                ConsoleCommand::Simple(SimpleArg::Toggle) => {
                    self.simple = !self.simple;
                    let text = if self.simple {
                        "Simple: on"
                    } else {
                        "Simple: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::Simple(SimpleArg::Set(on)) => self.simple = on,
                ConsoleCommand::RoundGravity(scale) => self.round_gravity = scale,
                ConsoleCommand::HeadBob(HeadBobArg::Show) => {
                    let text = format!("Head bob: {}", self.head_bob);
                    self.stage.shell().console_mut().print(&text);
                }
                ConsoleCommand::HeadBob(HeadBobArg::Set(level)) => {
                    self.head_bob = level;
                    self.save_head_bob();
                }
                ConsoleCommand::Zoom(zoom) => {
                    self.zoom = zoom;
                    self.save_zoom();
                }
                ConsoleCommand::Observer => {
                    self.observer = !self.observer;
                    let text = if self.observer {
                        "Observer: on"
                    } else {
                        "Observer: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::HitVolumes => {
                    self.hit_volumes = !self.hit_volumes;
                    let text = if self.hit_volumes {
                        "Hit volumes: on"
                    } else {
                        "Hit volumes: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
            }
        }
        if self.simple != simple_before
            && let Some(settings) = &mut self.debug_settings
            && let Err(error) = settings.set_simple(self.simple)
        {
            tracing::warn!(%error, simple = self.simple, "simple not saved");
        }
        if self.god_mode != before
            && let Some(settings) = &mut self.debug_settings
            && let Err(error) = settings.set_god_mode(self.god_mode)
        {
            tracing::warn!(%error, god_mode = self.god_mode, "god mode not saved");
        }
    }

    /// Saves `mode`, releases held keys and re-grabs the cursor after the window changed mode.
    fn window_mode_applied(&mut self, mode: WindowMode) {
        if let Some(settings) = &mut self.debug_settings
            && start_window_mode(settings.window_mode()) != mode
        {
            let saved = match mode {
                WindowMode::Windowed => moho_core::prefs::WindowMode::Windowed,
                WindowMode::Borderless => moho_core::prefs::WindowMode::Borderless,
            };
            if let Err(error) = settings.set_window_mode(saved) {
                tracing::warn!(%error, ?mode, "window mode not saved");
            }
        }
        // The platform drops held keys' releases and the grab across a mode change.
        self.input.release_all();
        self.input.reset_look();
        if !self.input_captured() {
            self.stage.capture_cursor();
        }
    }

    /// Draws `meshes` as the arena and one dummy at each of `dummy_spawns`.
    #[must_use]
    pub fn with_arena(mut self, meshes: Vec<WorldMesh>, dummy_spawns: &[Vec3]) -> Self {
        self.stage.body = *self.mode.sim().character_body();
        self.stage.add_arena(meshes, dummy_spawns);
        self
    }

    /// Like [`Self::with_arena`], with `material_names` (one per mesh) choosing each mesh's
    /// paint: meshes named `floor` draw glossy. `mirrors` are declared to the scene, the `i`th
    /// under plane id `i`.
    #[must_use]
    pub fn with_named_arena(
        mut self,
        meshes: Vec<WorldMesh>,
        material_names: &[Option<String>],
        dummy_spawns: &[Vec3],
        mirrors: &[ReflectivePlane],
    ) -> Self {
        self.stage.body = *self.mode.sim().character_body();
        self.stage
            .add_named_arena(meshes, material_names, dummy_spawns, mirrors);
        self
    }

    /// Shows the main menu over the level from `cameras`, cutting between them.
    #[must_use]
    pub fn with_menu_cameras(mut self, cameras: Vec<MenuCamera>) -> Self {
        self.menu_feed = MenuFeed::new(cameras);
        self
    }

    /// Draws `meshes` as the arena's control posts, the `i`th being control `i`.
    #[must_use]
    pub fn with_controls(mut self, meshes: impl IntoIterator<Item = WorldMesh>) -> Self {
        let material = self
            .stage
            .scene
            .material_table
            .find_or_push(&Paint::Control);
        for (index, mesh) in meshes.into_iter().enumerate() {
            self.stage
                .scene
                .world_meshes_mut()
                .upsert(control_mesh_id(index), mesh, material);
        }
        self
    }

    /// Shows the game's screen text: the prompt of the control in reach below the crosshair, and
    /// the rig strip while it is up, and the stance marker beside the load icon. Only while
    /// playing and alive; otherwise shows none. `lists`
    /// is how many lists the inventory screen was just built with, which the weight lines sit
    /// under.
    fn refresh_screen_texts(&mut self, dead: bool, lists: usize) {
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
        if let Some(sheet) = sheet
            .as_ref()
            .filter(|_| self.screen == Screen::Inventory && !dead && lists > 0)
        {
            if let Some(kg) = sim.looted_weight() {
                texts.push(weight_line(format!("{kg:.1} kg"), 0, lists, 1));
            }
            let header = header_of(sheet);
            texts.push(weight_line(header.text, lists - 1, lists, 1));
            texts.push(weight_line(header.marks_text, lists - 1, lists, 0));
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
    fn strip_marks(&self) -> Option<Vec<hud::SlotMark>> {
        let up = self.strip_ticks_left > 0;
        (self.screen == Screen::Playing && up).then(|| hud::rig_strip(self.mode.sim().rig()))
    }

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

    /// Draws the player's body holding the rifle from `held`. The sim's mode needs the same body
    /// ([`ArenaMode::with_player_body`]) for the pose to exist.
    #[must_use]
    ///
    /// # Panics
    /// When `held` fails [`HeldModels::check`], which [`crate::launch::load_held_models`] runs.
    pub fn with_held_body(mut self, held: HeldModels) -> Self {
        if let Err(error) = held.check() {
            panic!("the held models were checked at launch: {error}");
        }
        let grab = GrabOffset::load(&held)
            .unwrap_or_else(|error| panic!("the held models were checked at launch: {error}"));
        let observer_grab = GrabOffset::load(&HeldModels {
            body: Arc::clone(&held.full_body),
            ..held.clone()
        })
        .unwrap_or_else(|error| panic!("the held models were checked at launch: {error}"));
        self.stage.add_held_body(held, grab, observer_grab);
        self
    }

    pub fn sim(&self) -> &SearchlightSim {
        self.mode.sim()
    }

    #[cfg(test)]
    fn frame_listener(&self) -> moho_audio::Listener {
        self.listener
    }

    /// The view matrix the frame draws at `alpha` between ticks, and where the view is: the
    /// interpolated pose with lean shift, head bob and lean roll, turned by the pending look.
    /// The drawn lean is the last tick's, the one the hit volumes take.
    fn frame_view(&self, alpha: f32) -> (Mat4, Drawn) {
        let sim = self.mode.sim();
        let current = sim.player();
        let (turn_yaw, turn_pitch) =
            look_to_turn(scale_look(self.input.pending_look(), self.aim_look_scale()));
        let next = SearchlightCommand::from_frame(
            &self.input.peek_tick(&mut self.tick_preview.borrow_mut()),
        );
        let turn_yaw = sim.previewed_turn(turn_yaw, 1.0 / crate::TICK_HZ as f32, &next);
        // The shots' kick lifts the drawn view and the body and rifle drawn from it.
        let kick = self.previous_kick + alpha * (sim.player_kick() - self.previous_kick);
        let view = first_person_view(
            &self.previous,
            &current,
            alpha,
            (turn_yaw, turn_pitch + kick),
        );
        let now = sim.lean_view_tuning();
        let tuning = LeanTuning {
            shift: self.previous_lean_view.shift
                + alpha * (now.shift - self.previous_lean_view.shift),
            roll: self.previous_lean_view.roll + alpha * (now.roll - self.previous_lean_view.roll),
            ..now
        };
        let from = self.previous_lean.amount();
        let amount = from + alpha * (sim.player_lean().amount() - from);
        let yaw = view.forward.x.atan2(view.forward.z);
        let bob = self.previous_bob.blend(self.bob, alpha);
        let eye =
            view.eye + lean_offset(yaw, amount * tuning.shift) + bob.offset(self.head_bob, yaw);
        let centre = self.previous.position.lerp(current.position, alpha);
        let drawn = Drawn {
            yaw,
            pitch: view.forward.y.clamp(-1.0, 1.0).asin(),
            eye,
            feet: standing_floor(sim.character_body(), centre),
            lean: sim.player_lean(),
            hold: sim.vertical_hold(),
        };
        (
            rolled_view_matrix(eye, view.forward, amount * tuning.roll),
            drawn,
        )
    }

    /// The input map, for feeding it device events.
    pub fn input_mut(&mut self) -> &mut ActionMap<SearchlightAction> {
        &mut self.input
    }

    /// Replaces the default console shell; a game built to open on the main menu shows it on
    /// the new shell.
    #[must_use]
    pub fn with_shell(mut self, shell: UiShell<ConsoleCommand, MenuAction>) -> Self {
        self.stage.shell = Arc::new(Mutex::new(shell));
        if self.screen == Screen::MainMenu {
            self.stage.shell().menu_mut().push(main_screen());
        }
        self
    }

    /// Opens the inventory on a finished search, and leaves it or the character screen on death,
    /// before the frame reads its view: both discard the pending look, so the listener and the
    /// draw share one view.
    fn settle_screen(&mut self, feedback: &[Feedback]) {
        let searched = feedback
            .iter()
            .any(|f| matches!(f, Feedback::SearchOpened { .. }));
        if searched && self.screen == Screen::Playing {
            self.open_inventory();
        }
        let on_a_screen_over_play = matches!(self.screen, Screen::Inventory | Screen::Character);
        if on_a_screen_over_play && self.mode.sim().player_body().is_dead() {
            self.enter_play();
        }
    }

    /// A frame of the main menu: the title bare, the HUD hidden and the level seen from the
    /// feed's camera, or an empty world on a level without menu cameras; the shell paints the
    /// menu. The feed follows frame time: the sim is paused here.
    fn menu_frame(&mut self, ctx: &mut FrameContext<'_>) {
        self.stage.refresh_title("");
        self.stage.hide_hud();
        self.menu_feed.advance(ctx.frame_dt);
        let view = self.menu_feed.view();
        if let Some(renderer) = ctx.renderer() {
            match view {
                Some(view) => self.stage.draw(renderer, view),
                None => self.stage.draw_backdrop(renderer),
            }
        }
    }

    /// Where one key or button press or release goes: the console sees it first, so a game
    /// action bound to the console key never shadows it. The window-event path calls this once
    /// it has an `Input`, so it is testable without a winit `KeyEvent`.
    fn route_input(
        &mut self,
        ctx: &mut EventContext<'_>,
        input: Input,
        pressed: bool,
        repeat: bool,
    ) -> Routing {
        let routing = self.stage.shell().route(input, pressed, repeat);
        match routing {
            // A key held as the console opened would otherwise stay held: its release goes to
            // the console.
            Routing::Opened => self.input.release_all(),
            Routing::Console | Routing::Closed => {}
            Routing::Menu
                if self.screen == Screen::Inventory
                    && pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Inventory, input) =>
            {
                self.close_inventory();
            }
            Routing::Menu
                if self.screen == Screen::Character
                    && pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Character, input) =>
            {
                self.enter_play();
            }
            Routing::Menu => self.answer_menu(ctx),
            Routing::Game if self.screen != Screen::Playing => {}
            Routing::Game => {
                if pressed && !repeat && input == Input::Key(Key::Escape) {
                    self.pause();
                    return routing;
                }
                if pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Inventory, input)
                    && !self.mode.sim().player_body().is_dead()
                {
                    self.open_inventory();
                    return routing;
                }
                if pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Character, input)
                    && !self.mode.sim().player_body().is_dead()
                {
                    self.open_character();
                    return routing;
                }
                match input {
                    Input::Key(key) => self.input.key(key, pressed),
                    Input::Mouse(button) => self.input.mouse_button(button, pressed),
                    Input::Pad(_) => {}
                }
            }
        }
        routing
    }

    /// The window title's vitals line: health or death, the wave and score when the mode
    /// has them, and god mode.
    fn vitals_line(&self) -> String {
        let sim = self.mode.sim();
        let vitals = hud::death_text(sim.player_body().is_dead()).map_or_else(
            || hud::health_text(sim.player_body().health(), sim.player_max_health()),
            str::to_owned,
        );
        let vitals = hud::vitals_text(&vitals, self.mode.tally());
        hud::god_mode_text(&vitals, self.god_mode)
    }
}

impl Game for SearchlightGame {
    type Command = SearchlightCommand;

    fn command(&mut self) -> SearchlightCommand {
        self.apply_console_commands();
        // The paused loop asks every frame and drops the command; ending the tick would
        // consume the look the frames showed and snap the view back. Edges are dropped
        // instead, so a press made as the console opened does not act when it closes.
        if self.input_captured() {
            self.input.discard_edges();
            self.lean_side = None;
            self.aiming = false;
            // The inventory screen leaves the world running: it keeps the host levels and sends
            // what the player asked of it, and nothing the player's hands would do.
            return if self.screen.is_overlay() && !self.loop_paused() {
                self.with_host_levels(SearchlightCommand::default())
            } else {
                SearchlightCommand::default()
            };
        }
        let frame = self.input.end_tick();
        self.lean_side = resolve_lean(&frame, self.lean_side);
        let mut command = SearchlightCommand::from_frame(&frame);
        // The tick's look was sampled under the aim state before this read.
        (command.movement.yaw_delta, command.movement.pitch_delta) =
            look_to_turn(scale_look(frame.look(), self.aim_look_scale()));
        self.aiming = frame.held(SearchlightAction::Aim);
        self.look_scale = if self.aiming {
            look_scale(self.zoom)
        } else {
            1.0
        };
        self.with_host_levels(SearchlightCommand {
            lean: self.lean_side,
            ..command
        })
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>, command: &SearchlightCommand) {
        self.previous = self.mode.sim().player();
        self.previous_lean = self.mode.sim().player_lean();
        self.previous_lean_view = self.mode.sim().lean_view_tuning();
        self.previous_kick = self.mode.sim().player_kick();
        let was_dead = self.mode.sim().player_body().is_dead();
        self.strip_ticks_left = self.strip_ticks_left.saturating_sub(1);
        self.check_ticks_left = self.check_ticks_left.saturating_sub(1);
        let dt = ctx.tick_length.as_secs_f32();
        self.mode.tick(command, dt);
        self.previous_bob = self.bob;
        let player = self.mode.sim().player();
        // A dead player's sim stops moving them, so their last velocity must not keep the view bobbing.
        self.bob = if self.mode.sim().player_body().is_dead() {
            Bob::REST
        } else {
            self.bob.step(
                player.grounded,
                player.velocity.x.hypot(player.velocity.z),
                self.mode.sim().max_speed(),
                dt,
            )
        };
        if was_dead && !self.mode.sim().player_body().is_dead() {
            self.previous = self.mode.sim().player();
            self.previous_lean = self.mode.sim().player_lean();
            self.previous_lean_view = self.mode.sim().lean_view_tuning();
            self.previous_bob = Bob::REST;
            self.previous_kick = self.mode.sim().player_kick();
            self.bob = Bob::REST;
            self.stage.status.clear();
            self.strip_ticks_left = 0;
            self.check_ticks_left = 0;
        }
        // A dead player's rounds are frozen and a restart numbers rounds from 0 again, so the
        // tracers of either end rather than keep a trace to place.
        if was_dead || self.mode.sim().player_body().is_dead() {
            self.stage.end_tracers();
        } else {
            self.stage.absorb_traces(self.mode.sim().round_traces());
        }
        self.stage.tick_flashes();
    }

    fn init(&mut self, ctx: &mut InitContext<'_>) {
        self.stage.window = Some(ctx.window.clone());
        if self.captures_cursor_on_start() {
            self.stage.capture_cursor();
        }
        self.stage.shell().attach(ctx.window.clone());
        let crosshair: UiSource = self.stage.crosshair.clone();
        let shell: UiSource = self.stage.shell.clone();
        let layers: UiSource = Arc::new(Mutex::new(UiLayers::new(vec![crosshair, shell])));
        ctx.renderer.set_ui_source(Some(layers));
        self.apply_saved_brightness(&mut *ctx.renderer);
        self.apply_saved_bloom(&mut *ctx.renderer);
        self.apply_saved_reflections(&mut *ctx.renderer);
        self.apply_saved_mirror_quality(&mut *ctx.renderer);
        self.apply_shadow_distance(&mut *ctx.renderer);
        self.apply_saved_auto_exposure(&mut *ctx.renderer);
    }

    fn window_mode_changed(&mut self, _ctx: &mut EventContext<'_>, mode: WindowMode) {
        self.window_mode_applied(mode);
    }

    fn event(&mut self, ctx: &mut EventContext<'_>, event: Event) {
        match event {
            Event::Window(event) => {
                if let WindowEvent::Focused(focused) = event {
                    self.focused = focused;
                }
                if let Some((input, pressed, repeat)) = input_of(&event) {
                    let routing = self.route_input(ctx, input, pressed, repeat);
                    self.stage.shell().feed(&event, routing);
                } else if self.stage.shell().on_window_event(&event) == Routing::Game
                    && self.screen == Screen::Playing
                {
                    handle_window_event(&mut self.input, &event);
                }
            }
            Event::Device(event) => {
                if self.focused && !self.input_captured() {
                    handle_device_event(&mut self.input, &event);
                }
            }
        }
        ctx.set_paused(self.loop_paused());
    }

    fn frame(&mut self, ctx: &mut FrameContext<'_>, alpha: f32) {
        let captured = self.input_captured();
        ctx.set_paused(self.loop_paused());
        if self.focused && !captured {
            self.input.sample_frame(ctx.frame_dt);
        }
        let feedback = self.mode.drain_feedback();
        self.settle_screen(&feedback);
        let (view, drawn) = self.frame_view(alpha);
        self.listener = moho_audio::Listener::from_view(view);
        if let Some(audio) = ctx.audio() {
            audio.set_listener(self.listener);
        }
        let engine_commands = self.stage.shell().console_mut().take_engine_commands();
        for command in &engine_commands {
            apply_engine_command(command, ctx);
        }
        if let Some(settings) = self.pending_settings.take() {
            let applied = apply_engine_settings(&settings, ctx);
            if applied.shadow_quality != settings.shadow_quality {
                self.save_fallen_back_settings(applied);
            }
            self.stage.set_effects_quality(settings.effects_quality);
            let mode = start_window_mode(settings.window_mode);
            if mode != ctx.window_mode() {
                self.window_mode_applied(mode);
            }
        }
        if std::mem::take(&mut self.flip_window_pending) {
            let mode = ctx.window_mode().toggled();
            ctx.set_window_mode(mode);
            self.stage.shell().console_mut().print(match mode {
                WindowMode::Windowed => "Window mode: windowed",
                WindowMode::Borderless => "Window mode: fullscreen",
            });
            self.window_mode_applied(mode);
        }
        self.stage.weapon_name = self.mode.sim().held_weapon_name().to_owned();
        if self.screen != Screen::Playing {
            self.check_ticks_left = 0;
        }
        for feedback in feedback {
            if let Feedback::PlayerHit { from, .. } = feedback {
                let player = self.mode.sim().player();
                self.stage
                    .show_hit_edge(hud::hit_edge(player.position, player.yaw, from));
            }
            if hud::shows_strip(&feedback) {
                self.strip_ticks_left = STRIP_FADE_TICKS;
            }
            if let Feedback::MagazineCheck(reading) = &feedback {
                // Only a check under a Check style is shown; switching style must not reveal
                // one made under the counter or None.
                let shown = matches!(
                    self.ammo_readout,
                    hud::AmmoReadout::CheckPips | hud::AmmoReadout::CheckWords
                );
                self.check_reading = shown.then_some(*reading);
                self.check_ticks_left = if shown { CHECK_SHOW_TICKS } else { 0 };
            }
            self.stage.react(&feedback, ctx.audio());
        }
        if self.screen == Screen::MainMenu {
            self.menu_frame(ctx);
            return;
        }
        let dead = self.mode.sim().player_body().is_dead();
        let mut inventory_list_count = 0;
        if self.screen == Screen::Inventory {
            let mut lists = self.inventory_lists();
            let live = self.mode.sim().loadout().inventory().to_vec();
            if live.len() < self.shown_inventory.len() {
                // Showing the rows without `Load` ends a pick held on a row that has moved.
                inventory::remove_load_actions(&mut lists);
            }
            self.shown_inventory = live;
            inventory_list_count = lists.lists.len();
            self.stage.shell().menu_mut().set_lists(lists);
        }
        if self.screen == Screen::Character {
            let lists = character::character_lists(self.mode.sim());
            self.stage.shell().menu_mut().set_lists(lists);
        }
        let vitals = self.vitals_line();
        self.stage.refresh_title(&vitals);
        self.stage.refresh_hud(dead);
        self.stage.show_spread(self.mode.sim().player_spread());
        if self.screen == Screen::Paused {
            self.stage.hide_hud();
        }
        self.refresh_screen_texts(dead, inventory_list_count);
        self.stage.sync_enemies(self.mode.sim());
        self.stage.sync_bodies(self.mode.sim());
        self.stage
            .sync_hit_volumes(self.mode.sim(), self.hit_volumes);
        let orbit = self
            .observer
            .then(|| {
                orbit_eye(
                    self.mode.sim().world(),
                    drawn.eye,
                    view_forward(drawn.yaw, drawn.pitch),
                    &OBSERVER_ORBIT,
                )
            })
            .filter(|orbit| !orbit.held_at_min);
        let held_pose = self.stage.held_pose(self.mode.sim(), &drawn);
        // The first-person rifle is not drawn from the orbit, so its muzzle is no end for a streak.
        let muzzle = held_pose
            .as_ref()
            .filter(|_| orbit.is_none())
            .and_then(|pose| self.stage.drawn_muzzle(pose));
        self.stage.show_tracers(alpha, muzzle);
        self.stage.scene.effects_mut().advance(ctx.frame_dt);
        if let Some(renderer) = ctx.renderer() {
            let sim = self.mode.sim();
            let fov = self.play_fov_degrees();
            if let Some(orbit) = orbit {
                self.stage.place_observer_body(sim, &drawn);
                let behind = view * Mat4::from_translation(drawn.eye - orbit.eye);
                self.stage.draw_at(renderer, (behind, orbit.eye), fov);
            } else {
                if let Some(pose) = &held_pose {
                    self.stage.place_held_body(sim, pose);
                }
                self.stage.draw_at(renderer, (view, drawn.eye), fov);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Duration;

    use glam::Vec3;
    use moho_app::{GameClock, HeadlessLoop, LoopConfig, WindowMode};
    use moho_core::prefs::Prefs;
    use moho_input::bindings::ActionBindings;
    use moho_physics::{Hull, HullShape, Stature};
    use winit::event::{DeviceEvent, WindowEvent};

    use super::*;
    use crate::sim::Feedback;
    use crate::test_support::{
        WaveScore, arena_with, arena_with_controls, mag, press, rifle_from, test_config,
        wave_tuning,
    };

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

    fn game() -> SearchlightGame {
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            test_config(rifle_from(mag(30, 5)), vec![]),
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
    }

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
    fn a_frame_without_audio_or_renderer_still_stores_the_listener_at_its_alpha() {
        let mut game = game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let lean_left = SearchlightCommand {
            lean: Some(LeanSide::Left),
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &lean_left);
        tick_with(&mut game, &mut clock, &lean_left);
        let frame_clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &frame_clock, None, None);

        game.frame(&mut ctx, 0.25);

        let (view, _) = game.frame_view(0.25);
        assert_eq!(game.frame_listener(), moho_audio::Listener::from_view(view));
        assert_ne!(
            game.frame_listener(),
            moho_audio::Listener::from_view(game.frame_view(1.0).0)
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

    #[test]
    fn a_headless_tick_turns_a_trigger_press_into_a_shot() {
        let mut game = game();
        press(game.input_mut(), SearchlightAction::Fire);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));

        headless.step(&mut game, 1);

        assert_eq!(game.sim().pending_feedback(), [Feedback::Fired]);
        assert_eq!(game.sim().rifle().magazine().unwrap().rounds(), 3);
    }

    fn arena_config() -> crate::sim::SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy.damage = 100;
        config.enemy.reaction_ticks = 30;
        config
    }

    fn arena_arena() -> Arc<crate::arena::Arena> {
        arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        )
    }

    fn tick_with(game: &mut SearchlightGame, clock: &mut GameClock, command: &SearchlightCommand) {
        let mut ctx = TickContext {
            tick: 0,
            tick_length: Duration::from_secs_f32(1.0 / 60.0),
            clock,
        };
        game.tick(&mut ctx, command);
    }

    /// A game whose player walked toward an enemy and was shot dead there, with a status shown.
    fn game_with_a_player_dead_away_from_the_spawn() -> (SearchlightGame, GameClock) {
        let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let walk = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..600 {
            tick_with(&mut game, &mut clock, &walk);
            if game.sim().player_body().is_dead() {
                break;
            }
        }
        assert!(game.sim().player_body().is_dead(), "the player never died");
        assert!(
            game.sim().player().position.z > 0.5,
            "the player never left the spawn"
        );
        game.stage.react(&Feedback::Dry, None);
        assert!(!game.stage.status.is_empty());
        (game, clock)
    }

    fn restart_command() -> SearchlightCommand {
        SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn the_view_does_not_blend_from_the_death_position_on_the_restart_tick() {
        let (mut game, mut clock) = game_with_a_player_dead_away_from_the_spawn();
        let spawn = SearchlightSim::start(arena_arena(), arena_config()).player();

        tick_with(&mut game, &mut clock, &restart_command());

        assert_eq!(game.sim().player(), spawn);
        assert_eq!(game.previous, spawn);
    }

    #[test]
    fn a_dead_player_restarts_with_f8_and_enter_does_nothing() {
        let (mut game, mut clock) = game_with_a_player_dead_away_from_the_spawn();
        let spawn = SearchlightSim::start(arena_arena(), arena_config()).player();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        game.route_input(&mut ctx, Input::Key(Key::Enter), false, false);
        let enter = game.command();
        tick_with(&mut game, &mut clock, &enter);
        let dead_after_enter = game.sim().player_body().is_dead();

        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::F8), true, false);
        game.route_input(&mut ctx, Input::Key(Key::F8), false, false);
        let f8 = game.command();
        tick_with(&mut game, &mut clock, &f8);

        assert!(!enter.restart);
        assert!(dead_after_enter, "Enter restarted the game");
        assert!(f8.restart);
        assert!(!game.sim().player_body().is_dead());
        assert_eq!(game.sim().player(), spawn);
    }

    #[test]
    fn restarting_clears_the_status_line() {
        let (mut game, mut clock) = game_with_a_player_dead_away_from_the_spawn();

        tick_with(&mut game, &mut clock, &restart_command());

        assert_eq!(game.stage.status, "");
    }

    #[test]
    fn an_ordinary_alive_tick_blends_from_the_previous_pose_and_keeps_the_status() {
        let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let walk = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..5 {
            tick_with(&mut game, &mut clock, &walk);
        }
        assert!(!game.sim().player_body().is_dead());
        game.stage.react(&Feedback::Dry, None);
        assert!(!game.stage.status.is_empty());
        let before = game.sim().player();

        tick_with(&mut game, &mut clock, &walk);

        assert_eq!(game.previous, before);
        assert_ne!(game.previous, game.sim().player());
        assert!(!game.stage.status.is_empty());
    }

    #[test]
    fn holding_q_puts_lean_left_on_the_command() {
        let mut game = game();
        press(game.input_mut(), SearchlightAction::LeanLeft);

        let first = game.command();
        let held = game.command();
        press(game.input_mut(), SearchlightAction::LeanRight);
        let switched = game.command();
        let both_held = game.command();
        game.input_mut().key(Key::E, false);
        let back = game.command();
        game.input_mut().key(Key::Q, false);
        let released = game.command();

        assert_eq!(
            [
                first.lean,
                held.lean,
                switched.lean,
                both_held.lean,
                back.lean,
                released.lean
            ],
            [
                Some(LeanSide::Left),
                Some(LeanSide::Left),
                Some(LeanSide::Right),
                Some(LeanSide::Right),
                Some(LeanSide::Left),
                None
            ]
        );
    }

    #[test]
    fn a_captured_input_command_leans_nowhere() {
        let mut game = game();
        let clock = GameClock::default();
        press(game.input_mut(), SearchlightAction::LeanLeft);
        assert_eq!(game.command().lean, Some(LeanSide::Left));
        open_the_console(&mut game, &clock);

        let command = game.command();

        assert_eq!(command.lean, None);
    }

    #[test]
    fn the_drawn_eye_blends_the_lean_between_ticks() {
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

        let tick = 1.0 / 60.0 / 0.25;
        let blended = tick + ALPHA * (2.0 * tick - tick);
        let standing = {
            let player = game.sim().player();
            player.eye_position()
        };
        let eye = view.inverse().w_axis.truncate();
        assert!(
            (eye.x - standing.x - 0.35 * blended).abs() < 1e-3,
            "the eye should sit {} m left, at {eye:?}",
            0.35 * blended
        );
        assert!((eye.y - standing.y).abs() < 1e-3 && (eye.z - standing.z).abs() < 1e-3);
        let up = view.transpose().col(1).truncate();
        let roll = blended * 12.0_f32.to_radians();
        assert!(
            (up.x - roll.sin()).abs() < 1e-3,
            "the view should roll {roll} rad left, up is {up:?}"
        );
    }

    #[test]
    fn the_drawn_view_of_a_prone_lean_shifts_0_2_m_and_rolls_6_degrees() {
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        config.move_settings.crouch_ticks = 18;
        config.move_settings.prone_ticks = 42;
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let lie_down = SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &lie_down);
        for _ in 0..120 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        let lean_right = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &lean_right);
        }
        assert_eq!(game.sim().player().stance, moho_physics::Stance::Prone);
        assert!(game.sim().player_lean().amount() > 0.99);
        let mut renderer = SettingsRenderer::default();

        let view = draw_frame(&mut game, &mut renderer);

        let at_rest = {
            let player = game.sim().player();
            player.eye_position()
        };
        let eye = view.inverse().w_axis.truncate();
        assert!(
            (eye.x - at_rest.x + 0.2).abs() < 1e-3,
            "the eye should sit 0.2 m right, at {eye:?} from {at_rest:?}"
        );
        assert!((eye.y - at_rest.y).abs() < 1e-3 && (eye.z - at_rest.z).abs() < 1e-3);
        let up = view.transpose().col(1).truncate();
        assert!(
            (up.x + 6.0_f32.to_radians().sin()).abs() < 1e-3,
            "the view should roll 6 degrees right, up is {up:?}"
        );
    }

    #[test]
    fn a_restart_after_dying_while_leaned_draws_the_first_frame_upright() {
        let mut game = game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let lean_right = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &lean_right);
        }
        assert!(game.sim().player_lean().amount() > 0.99);
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &lean_right);
        assert!(game.sim().player_body().is_dead());

        tick_with(&mut game, &mut clock, &restart_command());

        assert!(!game.sim().player_body().is_dead());
        let standing = {
            let player = game.sim().player();
            player.eye_position()
        };
        for alpha in [0.0, 0.5] {
            let mut renderer = SettingsRenderer::default();
            let ctx_clock = GameClock::default();
            let mut ctx = FrameContext::new(TICK, &ctx_clock, Some(&mut renderer), None);
            game.frame(&mut ctx, alpha);
            let view = *renderer.views.last().expect("a frame began");

            let eye = view.inverse().w_axis.truncate();
            let up = view.transpose().col(1).truncate();
            assert!(
                eye.distance(standing) < 1e-3,
                "alpha {alpha}: the eye is {eye:?}, standing is {standing:?}"
            );
            assert!(
                up.distance(Vec3::Y) < 1e-3,
                "alpha {alpha}: the view is rolled, up is {up:?}"
            );
        }
    }

    const BACKTICK: Input = Input::Key(Key::Backtick);
    const TICK: Duration = Duration::from_millis(16);

    fn open_the_console(game: &mut SearchlightGame, clock: &GameClock) {
        let mut ctx = EventContext::new(clock, None, None);
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        assert_eq!(routing, Routing::Opened);
    }

    /// A game whose enemy is walking toward the player, so every sim tick moves it.
    pub(super) fn game_with_a_moving_enemy() -> SearchlightGame {
        let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
    }

    /// Keeps the unshadowed instances of the last frame, which is where the engine draws streaks.
    #[derive(Default)]
    struct TracerRenderer {
        tracers: Vec<InstanceGpu>,
    }

    impl RendererBackend for TracerRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            0
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            0
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
            self.tracers.clear();
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn enqueue_unshadowed_draw(&mut self, _mesh: u32, instances: &[InstanceGpu]) {
            self.tracers.extend_from_slice(instances);
        }
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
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

    /// Frames enough to outlast a tracer's fade at `TICK` a frame.
    const FADE_FRAMES: usize = 20;

    /// A game on a floor with `boxes` on it, the player at the origin facing +Z, and no waves.
    fn tracer_game(boxes: &[(Vec3, Vec3)], config: crate::sim::SimConfig) -> SearchlightGame {
        let mode = ArenaMode::without_waves(arena_with(boxes, Vec3::ZERO, &[], &[]), config);
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
    }

    fn tracer_config() -> crate::sim::SimConfig {
        test_config(rifle_from(mag(30, 30)), vec![])
    }

    fn pull_command() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn tracer_frame(game: &mut SearchlightGame, renderer: &mut TracerRenderer, alpha: f32) {
        let clock = GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);
        game.frame(&mut ctx, alpha);
    }

    /// Draws `count` frames with no tick between; returns the most effects live in any of them.
    fn tracer_frames(
        game: &mut SearchlightGame,
        renderer: &mut TracerRenderer,
        count: usize,
    ) -> usize {
        let mut most = 0;
        for _ in 0..count {
            tracer_frame(game, renderer, 0.5);
            most = most.max(live_tracers(game, renderer));
        }
        most
    }

    /// Whether `instance` is a bullet mark: drawn in the stage's mark material, not a tracer's.
    /// A fresh stage hands out its materials in the same order as every other.
    fn is_mark(instance: &InstanceGpu) -> bool {
        instance.material == Stage::new().impact_material
    }

    fn tracers_in(renderer: &TracerRenderer) -> Vec<InstanceGpu> {
        renderer
            .tracers
            .iter()
            .filter(|instance| !is_mark(instance))
            .copied()
            .collect()
    }

    /// The live effects that are not marks, which are those the last frame did not draw as one.
    fn live_tracers(game: &mut SearchlightGame, renderer: &TracerRenderer) -> usize {
        let marks = renderer.tracers.iter().filter(|i| is_mark(i)).count();
        live_effects(game).saturating_sub(marks)
    }

    fn live_effects(game: &mut SearchlightGame) -> usize {
        game.stage.scene.effects_mut().live()
    }

    fn column(instance: &InstanceGpu, index: usize) -> Vec3 {
        let [x, y, z, _] = instance.model[index];
        Vec3::new(x, y, z)
    }

    /// Where the drawn streak's head is: its tail plus its length along its heading.
    fn tracer_head(instance: &InstanceGpu) -> Vec3 {
        column(instance, 3) + column(instance, 0)
    }

    /// Where the drawn streak's back end is: its head less its length along its heading.
    fn tracer_back_end(instance: &InstanceGpu) -> Vec3 {
        tracer_head(instance) - column(instance, 0)
    }

    /// Where the configured muzzle sits from the eye of a player looking level along +Z, where
    /// right is -X.
    fn level_muzzle_offset() -> Vec3 {
        let muzzle = tracer_config().muzzle;
        Vec3::new(-muzzle.side(), -muzzle.down(), muzzle.forward())
    }

    #[test]
    fn a_round_in_flight_has_one_tracer_at_its_interpolated_position() {
        let mut game = tracer_game(&[], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());

        tracer_frame(&mut game, &mut renderer, 0.5);

        let muzzle = game.sim().player_eye() + level_muzzle_offset();
        let [at_muzzle] = renderer.tracers.as_slice() else {
            panic!("{} tracers after the shot", renderer.tracers.len());
        };
        assert!(
            tracer_back_end(at_muzzle).distance(muzzle) < 1e-3,
            "the streak's back end is at {}, not the muzzle {muzzle}",
            tracer_back_end(at_muzzle)
        );
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let &[trace] = game.sim().round_traces() else {
            panic!("expected one trace: {:?}", game.sim().round_traces());
        };
        assert!(
            trace.from.distance(trace.to) > 5.0,
            "the round did not move: {trace:?}"
        );
        for alpha in [0.0, 0.25, 0.5, 1.0] {
            tracer_frame(&mut game, &mut renderer, alpha);

            let [tracer] = renderer.tracers.as_slice() else {
                panic!("alpha {alpha}: {} tracers", renderer.tracers.len());
            };
            let at = trace.from.lerp(trace.to, alpha);
            let expected = if (at - muzzle).dot(trace.heading.normalize()) < TRACER_LENGTH {
                muzzle + trace.heading.normalize() * TRACER_LENGTH
            } else {
                at
            };
            assert!(
                tracer_head(tracer).distance(expected) < 1e-3,
                "alpha {alpha}: head {}, expected {expected}",
                tracer_head(tracer)
            );
            let along = column(tracer, 0);
            assert!((along.length() - 3.0).abs() < 1e-3, "length {along}");
            assert!(along.normalize().distance(trace.heading.normalize()) < 1e-3);
            assert!((column(tracer, 1).length() - 0.03).abs() < 1e-4);
            assert_eq!(live_effects(&mut game), 1, "alpha {alpha}");
        }
    }

    #[test]
    fn a_tracer_ends_when_its_round_hits() {
        let wall = (Vec3::new(-5.0, 0.0, 6.0), Vec3::new(5.0, 4.0, 6.2));
        for frame_between in [false, true] {
            let mut game = tracer_game(&[wall], tracer_config());
            let mut clock = GameClock::new(0.0, 1.0, 1.0);
            let mut renderer = TracerRenderer::default();
            tick_with(&mut game, &mut clock, &pull_command());
            if frame_between {
                tracer_frame(&mut game, &mut renderer, 0.5);
                assert_eq!(
                    tracers_in(&renderer).len(),
                    1,
                    "no tracer flew before the hit"
                );
            }

            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
            tracer_frame(&mut game, &mut renderer, 0.5);

            let &[trace] = game.sim().round_traces() else {
                panic!("expected one trace: {:?}", game.sim().round_traces());
            };
            assert!(trace.ended, "the round did not hit the wall");
            let tracers = tracers_in(&renderer);
            let [tracer] = tracers.as_slice() else {
                panic!(
                    "between {frame_between}: {} tracers on the hit",
                    tracers.len()
                );
            };
            assert!(
                tracer_head(tracer).distance(trace.to) < 1e-3,
                "between {frame_between}: the tracer ended at {}, not on the wall at {}",
                tracer_head(tracer),
                trace.to
            );
            let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);
            assert!(most <= 1, "between {frame_between}: {most} tracers lived");
            assert!(tracers_in(&renderer).is_empty(), "between {frame_between}");
            assert_eq!(
                live_tracers(&mut game, &renderer),
                0,
                "between {frame_between}"
            );
        }
    }

    #[test]
    fn a_tracer_ends_when_it_is_spent_or_leaves() {
        let spent_at_once = searchlight_rules::Ballistics {
            muzzle_velocity: 150.0,
            drag: 30.0,
        };
        for (label, ballistics) in [
            ("leaves the level", crate::test_support::TEST_BALLISTICS),
            ("slows too far", spent_at_once),
        ] {
            let mut config = tracer_config();
            config.rounds = BTreeMap::from([(
                searchlight_rules::ItemId::new("test_round"),
                searchlight_rules::RoundStats {
                    ballistics,
                    damage: 30,
                },
            )]);
            let mut game = tracer_game(&[], config);
            let mut clock = GameClock::new(0.0, 1.0, 1.0);
            let mut renderer = TracerRenderer::default();
            let look_up = SearchlightCommand {
                movement: moho_physics::CharacterCommand {
                    pitch_delta: 0.3,
                    ..moho_physics::CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            };
            tick_with(&mut game, &mut clock, &look_up);
            tick_with(&mut game, &mut clock, &pull_command());
            tracer_frame(&mut game, &mut renderer, 0.5);
            let mut flew = !renderer.tracers.is_empty();

            for _ in 0..40 {
                tick_with(&mut game, &mut clock, &SearchlightCommand::default());
                tracer_frame(&mut game, &mut renderer, 0.5);
                flew |= !renderer.tracers.is_empty();
                if game.sim().round_traces().is_empty() {
                    break;
                }
            }

            assert!(flew, "{label}: no tracer was drawn in flight");
            assert!(
                game.sim().round_traces().is_empty(),
                "{label}: the round never ended"
            );
            let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);
            assert!(most <= 1, "{label}: {most} tracers lived");
            assert!(renderer.tracers.is_empty(), "{label}");
            assert_eq!(live_effects(&mut game), 0, "{label}");
        }
    }

    #[test]
    fn restart_ends_every_tracer() {
        let mut game = tracer_game(&[], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        for tick in 0..6 {
            let command = if tick % 4 == 0 {
                pull_command()
            } else {
                SearchlightCommand::default()
            };
            tick_with(&mut game, &mut clock, &command);
            tracer_frame(&mut game, &mut renderer, 0.5);
        }
        assert_eq!(renderer.tracers.len(), 2, "two rounds are in flight");
        game.mode.sim_mut().kill_player();

        tick_with(&mut game, &mut clock, &restart_command());
        let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);

        assert!(game.sim().round_traces().is_empty());
        assert!(most <= 2, "{most} tracers lived");
        assert!(renderer.tracers.is_empty());
        assert_eq!(live_effects(&mut game), 0);
    }

    #[test]
    fn a_dead_players_tracer_holds_still_where_it_was_last_placed() {
        let mut game = tracer_game(&[], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        tracer_frame(&mut game, &mut renderer, 0.5);
        let placed = tracer_head(&renderer.tracers[0]);
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());

        for alpha in [0.0, 1.0, 0.25, 0.75] {
            tracer_frame(&mut game, &mut renderer, alpha);

            for tracer in &renderer.tracers {
                assert!(
                    tracer_head(tracer).distance(placed) < 1e-3,
                    "alpha {alpha}: the head moved to {}",
                    tracer_head(tracer)
                );
            }
        }
        assert!(game.sim().round_traces().is_empty());
    }

    #[test]
    fn a_tracer_ends_at_the_strike_when_later_ticks_pass_before_the_next_frame() {
        let wall = (Vec3::new(-5.0, 0.0, 6.0), Vec3::new(5.0, 4.0, 6.2));
        for frame_before_hit in [false, true] {
            let mut game = tracer_game(&[wall], tracer_config());
            let mut clock = GameClock::new(0.0, 1.0, 1.0);
            let mut renderer = TracerRenderer::default();
            tick_with(&mut game, &mut clock, &pull_command());
            if frame_before_hit {
                tracer_frame(&mut game, &mut renderer, 0.5);
            }
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
            let &[trace] = game.sim().round_traces() else {
                panic!("expected one trace: {:?}", game.sim().round_traces());
            };
            assert!(trace.ended, "the round did not hit the wall");
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());

            tracer_frame(&mut game, &mut renderer, 0.5);

            let tracers = tracers_in(&renderer);
            let [tracer] = tracers.as_slice() else {
                panic!("before {frame_before_hit}: {} tracers", tracers.len());
            };
            assert!(
                tracer_head(tracer).distance(trace.to) < 1e-3,
                "before {frame_before_hit}: ended at {}, not at the strike {}",
                tracer_head(tracer),
                trace.to
            );
        }
    }

    #[test]
    fn a_round_fired_after_a_restart_gets_a_fresh_tracer_not_its_predecessors() {
        let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
        let mut game = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        tracer_frames(&mut game, &mut renderer, 4);
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &restart_command());

        tick_with(&mut game, &mut clock, &pull_command());
        tracer_frame(&mut game, &mut renderer, 0.5);

        let muzzle = game.sim().player_eye() + level_muzzle_offset();
        let fresh: Vec<&InstanceGpu> = renderer
            .tracers
            .iter()
            .filter(|tracer| tracer_back_end(tracer).distance(muzzle) < 1e-3)
            .collect();
        let [tracer] = fresh.as_slice() else {
            panic!("{} tracers at the muzzle", fresh.len());
        };
        assert!(
            (column(tracer, 1).length() - 0.03).abs() < 1e-4,
            "the new round's tracer is fading"
        );
    }

    #[test]
    fn without_a_held_body_the_streak_starts_at_the_launch_point() {
        let mut game = tracer_game(&[], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        let launch = game.sim().player_eye() + level_muzzle_offset();

        tracer_frame(&mut game, &mut renderer, 0.5);

        let [fresh] = renderer.tracers.as_slice() else {
            panic!("{} tracers after the shot", renderer.tracers.len());
        };
        let heading = column(fresh, 0).normalize();
        assert!(
            tracer_back_end(fresh).distance(launch) < 1e-3,
            "fresh: the back end is at {}, not the launch point {launch}",
            tracer_back_end(fresh)
        );
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        for alpha in [0.0, 0.1, 1.0] {
            tracer_frame(&mut game, &mut renderer, alpha);

            let [tracer] = renderer.tracers.as_slice() else {
                panic!("alpha {alpha}: {} tracers", renderer.tracers.len());
            };
            let behind = (tracer_back_end(tracer) - launch).dot(heading);
            assert!(
                behind >= -1e-3,
                "alpha {alpha}: the streak reaches {} m behind the launch point",
                -behind
            );
        }
    }

    #[test]
    fn a_point_blank_shot_draws_no_tracer_and_still_marks_the_wall() {
        let wall = (Vec3::new(-5.0, 0.0, 2.0), Vec3::new(5.0, 4.0, 2.2));
        let mut game = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let &[trace] = game.sim().round_traces() else {
            panic!("expected one trace: {:?}", game.sim().round_traces());
        };
        assert!(trace.ended, "the round did not hit the wall");
        assert!(
            trace
                .to
                .distance(game.sim().player_eye() + level_muzzle_offset())
                < TRACER_LENGTH,
            "the wall is not within a streak of the muzzle"
        );

        let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);

        assert!(tracers_in(&renderer).is_empty(), "a streak was drawn");
        assert_eq!(most, 0, "{most} streaks lived");
        let marks = drawn_marks(&renderer);
        let [mark] = marks.as_slice() else {
            panic!("{} marks on the wall", marks.len());
        };
        assert!(
            column(mark, 3).distance(trace.to) < 0.05,
            "the mark is at {}, not the strike {}",
            column(mark, 3),
            trace.to
        );
    }

    #[test]
    fn a_pinned_round_that_then_stops_within_a_streak_of_the_muzzle_leaves_no_live_streak() {
        let wall = (Vec3::new(-5.0, 0.0, 2.0), Vec3::new(5.0, 4.0, 2.2));
        let mut game = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        tick_with(&mut game, &mut clock, &pull_command());
        let launch = game.sim().player_eye() + level_muzzle_offset();
        tracer_frame(&mut game, &mut renderer, 0.5);
        assert_eq!(
            tracers_in(&renderer).len(),
            1,
            "the round in flight draws its pinned streak"
        );
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let &[trace] = game.sim().round_traces() else {
            panic!("expected one trace: {:?}", game.sim().round_traces());
        };
        assert!(trace.ended, "the round did not hit the wall");
        assert!(trace.to.distance(launch) < TRACER_LENGTH);

        let most = tracer_frames(&mut game, &mut renderer, FADE_FRAMES);

        assert!(most <= 1, "{most} streaks lived");
        assert!(tracers_in(&renderer).is_empty(), "a streak is still drawn");
        assert_eq!(live_tracers(&mut game, &renderer), 0);
        let marks = drawn_marks(&renderer);
        let [mark] = marks.as_slice() else {
            panic!("{} marks on the wall", marks.len());
        };
        assert!(column(mark, 3).distance(trace.to) < 0.05);
    }

    #[test]
    fn a_round_first_drawn_without_a_muzzle_never_draws_behind_a_later_frames_muzzle() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let trace = RoundTrace {
            id: 7,
            from: launch,
            to: launch + Vec3::Z * 15.0,
            heading: Vec3::Z,
            ended: false,
        };
        let mut game = tracer_game(&[], tracer_config());
        let mut renderer = TracerRenderer::default();
        let view = (Mat4::IDENTITY, Vec3::ZERO);
        game.stage.absorb_traces(&[trace]);
        game.stage.show_tracers(0.0, None);
        game.stage.draw_at(&mut renderer, view, 60.0);
        let first = tracers_in(&renderer);
        let [first] = first.as_slice() else {
            panic!("{} streaks on the first frame", first.len());
        };
        assert!(tracer_back_end(first).distance(launch) < 1e-3);
        let muzzle = launch + Vec3::new(0.1, -0.2, 0.4);

        for alpha in [0.0, 0.1, 0.2, 0.5] {
            game.stage.show_tracers(alpha, Some(muzzle));
            game.stage.draw_at(&mut renderer, view, 60.0);

            let streaks = tracers_in(&renderer);
            let [streak] = streaks.as_slice() else {
                panic!("alpha {alpha}: {} streaks", streaks.len());
            };
            let behind = (tracer_back_end(streak) - muzzle).dot(Vec3::Z);
            assert!(
                behind >= -1e-3,
                "alpha {alpha}: the streak reaches {} m behind the muzzle",
                -behind
            );
        }
    }

    #[test]
    fn each_round_keeps_the_gap_it_had_on_its_own_first_drawn_frame_while_strafing() {
        let wall = (Vec3::new(-8.0, 0.0, 100.0), Vec3::new(8.0, 4.0, 100.2));
        let (mut game, models) = observer_game(&[wall]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = HeldRenderer::default();
        settle(&mut game, &mut clock);
        let strafe = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                right: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &strafe);
        }
        let launch_one = fire_after(&mut game, &mut clock, &mut renderer, &strafe, 0);
        let muzzle_one = drawn_muzzle_of(&models, &renderer);
        let [(&id_one, &join_one)] = game.stage.joins.iter().collect::<Vec<_>>()[..] else {
            panic!("{} joins after the first round", game.stage.joins.len());
        };
        assert!(join_one.launch.distance(launch_one) < 1e-4);
        assert!(join_one.gap.distance(muzzle_one - launch_one) < 1e-3);

        for _ in 0..3 {
            tick_with(&mut game, &mut clock, &strafe);
        }
        let fire = SearchlightCommand {
            fire: true,
            ..strafe
        };
        tick_with(&mut game, &mut clock, &fire);
        let launch_two = game
            .sim()
            .round_traces()
            .iter()
            .find(|trace| trace.id != id_one)
            .expect("the second round has a trace")
            .from;
        held_frame(&mut game, &mut renderer, 0.5);
        let muzzle_two = drawn_muzzle_of(&models, &renderer);

        assert_eq!(game.stage.joins.len(), 2, "one join a round");
        assert_eq!(
            game.stage.joins[&id_one], join_one,
            "the first round's join moved when the second was drawn"
        );
        let (&id_two, &join_two) = game
            .stage
            .joins
            .iter()
            .find(|(id, _)| **id != id_one)
            .expect("a second join");
        assert!(join_two.launch.distance(launch_two) < 1e-4);
        assert!(
            join_two.gap.distance(muzzle_two - launch_two) < 1e-3,
            "the second gap {} is not its own muzzle less its launch {}",
            join_two.gap,
            muzzle_two - launch_two
        );
        for _ in 0..3 {
            tick_with(&mut game, &mut clock, &strafe);
            held_frame(&mut game, &mut renderer, 0.5);
        }
        assert_eq!(game.stage.joins[&id_one], join_one);
        assert_eq!(game.stage.joins[&id_two], join_two);
    }

    #[test]
    fn under_simple_no_tracer_starts() {
        let wall = (Vec3::new(-5.0, 0.0, 30.0), Vec3::new(5.0, 4.0, 30.2));
        let mut control = tracer_game(&[wall], tracer_config());
        let mut simple = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        let simple_pull = SearchlightCommand {
            simple: true,
            ..pull_command()
        };

        tick_with(&mut control, &mut clock, &pull_command());
        tracer_frame(&mut control, &mut renderer, 0.5);
        let control_tracers = renderer.tracers.len();
        let mut drawn = 0;
        let mut most = 0;
        tick_with(&mut simple, &mut clock, &simple_pull);
        for _ in 0..4 {
            tracer_frame(&mut simple, &mut renderer, 0.5);
            drawn += tracers_in(&renderer).len();
            most = most.max(live_tracers(&mut simple, &renderer));
            tick_with(&mut simple, &mut clock, &SearchlightCommand::default());
        }

        assert_eq!(control_tracers, 1, "a round in flight has no tracer");
        assert_eq!(drawn, 0);
        assert_eq!(most, 0);
        assert!(simple.sim().round_traces().is_empty());
    }

    fn impact_at(point: Vec3, normal: Vec3) -> Feedback {
        Feedback::Impact { point, normal }
    }

    /// The marks among the last frame's unshadowed instances: those at full size, as
    /// [`impact_style`] sets it.
    fn drawn_marks(renderer: &TracerRenderer) -> Vec<InstanceGpu> {
        renderer
            .tracers
            .iter()
            .filter(|instance| {
                is_mark(instance)
                    && (column(instance, 0).length() - impact_style(0).size).abs() < 1e-3
            })
            .copied()
            .collect()
    }

    #[test]
    fn an_impact_places_one_mark_at_its_point_along_its_normal() {
        let point = Vec3::new(1.0, 2.0, 3.0);
        let cases = [Vec3::NEG_Z, Vec3::Y, Vec3::new(1.0, 1.0, 0.0).normalize()];
        for normal in cases {
            let mut game = tracer_game(&[], tracer_config());
            let mut renderer = TracerRenderer::default();

            game.stage.react(&impact_at(point, normal), None);
            tracer_frame(&mut game, &mut renderer, 0.5);

            let [mark] = renderer.tracers.as_slice() else {
                panic!(
                    "normal {normal}: {} instances drawn",
                    renderer.tracers.len()
                );
            };
            assert_eq!(live_effects(&mut game), 1, "normal {normal}");
            assert!(
                column(mark, 2).distance(normal) < 1e-3,
                "normal {normal}: faces {}",
                column(mark, 2)
            );
            assert!(
                column(mark, 0).dot(normal).abs() < 1e-3
                    && column(mark, 1).dot(normal).abs() < 1e-3,
                "normal {normal}: the mark does not lie flat on its surface"
            );
            assert!(
                column(mark, 3).distance(point) < 0.05
                    && (column(mark, 3) - point).dot(normal) > 0.0,
                "normal {normal}: at {}, not on {point}",
                column(mark, 3)
            );
            assert!(
                (column(mark, 0).length() - 0.05).abs() < 1e-4,
                "normal {normal}"
            );
            let dark = game
                .stage
                .scene
                .material_table
                .find_or_push(&Paint::ArenaMark);
            assert_ne!(
                mark.material, dark,
                "normal {normal}: drawn in the arena's mark paint"
            );
        }
    }

    #[test]
    fn consecutive_impacts_turn_each_mark_by_the_golden_angle() {
        let mut game = tracer_game(&[], tracer_config());
        let mut renderer = TracerRenderer::default();

        game.stage
            .react(&impact_at(Vec3::new(0.0, 1.0, 3.0), Vec3::NEG_Z), None);
        game.stage
            .react(&impact_at(Vec3::new(1.0, 1.0, 3.0), Vec3::NEG_Z), None);
        tracer_frame(&mut game, &mut renderer, 0.5);

        let marks = drawn_marks(&renderer);
        let [first, second] = marks.as_slice() else {
            panic!("{} marks", marks.len());
        };
        let turn = (column(first, 0).dot(column(second, 0)) / (0.05 * 0.05)).acos();
        let step = IMPACT_ROLL_STEP.rem_euclid(std::f32::consts::TAU);
        let expected = if step > std::f32::consts::PI {
            std::f32::consts::TAU - step
        } else {
            step
        };
        assert!(
            (turn - expected).abs() < 1e-2,
            "turned {turn}, not {expected}"
        );
    }

    #[test]
    fn the_roll_stays_within_a_turn_over_many_impacts() {
        let mut game = tracer_game(&[], tracer_config());

        for _ in 0..100 {
            game.stage
                .react(&impact_at(Vec3::new(0.0, 1.0, 3.0), Vec3::NEG_Z), None);

            let roll = game.stage.impact_roll;
            assert!((0.0..std::f32::consts::TAU).contains(&roll), "roll {roll}");
        }
    }

    #[test]
    fn an_impact_with_no_normal_draws_no_mark_and_no_bad_numbers() {
        let mut game = tracer_game(&[], tracer_config());
        let mut renderer = TracerRenderer::default();

        game.stage
            .react(&impact_at(Vec3::new(0.0, 1.0, 3.0), Vec3::ZERO), None);
        tracer_frame(&mut game, &mut renderer, 0.5);

        assert_eq!(live_effects(&mut game), 0);
        for instance in &renderer.tracers {
            for index in 0..4 {
                assert!(column(instance, index).is_finite(), "column {index}");
            }
        }
    }

    #[test]
    fn five_impacts_leave_five_marks() {
        let points = [
            Vec3::new(-2.0, 1.0, 3.0),
            Vec3::new(-1.0, 1.5, 3.0),
            Vec3::new(0.0, 2.0, 3.0),
            Vec3::new(1.0, 1.5, 3.0),
            Vec3::new(2.0, 1.0, 3.0),
        ];
        let mut game = tracer_game(&[], tracer_config());
        let mut renderer = TracerRenderer::default();

        for point in points {
            game.stage.react(&impact_at(point, Vec3::NEG_Z), None);
        }
        tracer_frame(&mut game, &mut renderer, 0.5);

        let marks = drawn_marks(&renderer);
        assert_eq!(marks.len(), 5, "{} instances", renderer.tracers.len());
        assert_eq!(live_effects(&mut game), 5);
        for point in points {
            let at_point = marks
                .iter()
                .filter(|mark| column(mark, 3).distance(point) < 0.05)
                .count();
            assert_eq!(at_point, 1, "marks at {point}");
        }
    }

    #[test]
    fn a_round_striking_a_wall_leaves_a_mark_at_the_strike_lying_flat() {
        let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
        let mut game = tracer_game(&[wall], tracer_config());
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();

        tick_with(&mut game, &mut clock, &pull_command());
        for _ in 0..10 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        tracer_frame(&mut game, &mut renderer, 0.5);

        let marks = drawn_marks(&renderer);
        let [mark] = marks.as_slice() else {
            panic!("{} marks on the wall", marks.len());
        };
        assert!(column(mark, 2).distance(Vec3::NEG_Z) < 1e-3);
        assert!(
            (column(mark, 3).z - 3.0).abs() < 0.05,
            "{}",
            column(mark, 3)
        );
    }

    #[test]
    fn marks_use_the_impact_style_lifetime() {
        let mut game = tracer_game(&[], tracer_config());
        let mut renderer = TracerRenderer::default();
        game.stage
            .react(&impact_at(Vec3::new(0.0, 1.0, 3.0), Vec3::NEG_Z), None);

        game.stage
            .scene
            .effects_mut()
            .advance(Duration::from_secs(17));
        tracer_frame(&mut game, &mut renderer, 0.5);
        let before_fade = drawn_marks(&renderer);
        game.stage
            .scene
            .effects_mut()
            .advance(Duration::from_secs(2));
        tracer_frame(&mut game, &mut renderer, 0.5);
        let fading = renderer.tracers.clone();
        game.stage
            .scene
            .effects_mut()
            .advance(Duration::from_millis(1100));

        assert_eq!(before_fade.len(), 1, "the mark did not last 17 s");
        assert!((column(&before_fade[0], 0).length() - 0.05).abs() < 1e-4);
        let [fading] = fading.as_slice() else {
            panic!("{} marks in the last 2 s", fading.len());
        };
        assert!(
            (column(fading, 0).length() - 0.025).abs() < 0.003,
            "half faded at 19 s, drawn {}",
            column(fading, 0).length()
        );
        assert_eq!(live_effects(&mut game), 0, "the mark outlived 20 s");
    }

    #[test]
    fn with_effects_off_an_impact_places_nothing_and_play_goes_on() {
        let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
        let mut game = tracer_game(&[wall], tracer_config());
        let mut on = tracer_game(&[wall], tracer_config());
        game.stage.set_effects_quality(0);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        let mut on_renderer = TracerRenderer::default();

        for played in [&mut game, &mut on] {
            played
                .stage
                .react(&impact_at(Vec3::new(0.0, 1.0, 3.0), Vec3::NEG_Z), None);
            tick_with(played, &mut clock, &pull_command());
            for _ in 0..10 {
                tick_with(played, &mut clock, &SearchlightCommand::default());
            }
        }
        tracer_frame(&mut game, &mut renderer, 0.5);
        tracer_frame(&mut on, &mut on_renderer, 0.5);

        assert_eq!(
            drawn_marks(&on_renderer).len(),
            2,
            "the control drew no marks"
        );
        assert_eq!(live_effects(&mut game), 0);
        assert!(renderer.tracers.is_empty());
        assert_eq!(
            game.sim().rifle().magazine().unwrap().rounds(),
            on.sim().rifle().magazine().unwrap().rounds()
        );
        assert!(game.sim().round_traces().is_empty());
    }

    #[test]
    fn an_effects_quality_of_off_draws_no_tracer_and_breaks_nothing() {
        let wall = (Vec3::new(-5.0, 0.0, 20.0), Vec3::new(5.0, 4.0, 20.2));
        let mut off = tracer_game(&[wall], tracer_config());
        let mut on = tracer_game(&[wall], tracer_config());
        off.stage.set_effects_quality(0);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut off_renderer = TracerRenderer::default();
        let mut on_renderer = TracerRenderer::default();
        let (mut off_drawn, mut on_drawn) = (0, 0);

        for tick in 0..6 {
            let command = if tick == 0 {
                pull_command()
            } else {
                SearchlightCommand::default()
            };
            tick_with(&mut off, &mut clock, &command);
            tick_with(&mut on, &mut clock, &command);
            tracer_frame(&mut off, &mut off_renderer, 0.5);
            tracer_frame(&mut on, &mut on_renderer, 0.5);
            off_drawn += off_renderer.tracers.len();
            on_drawn += on_renderer.tracers.len();

            assert_eq!(
                off.sim().round_traces(),
                on.sim().round_traces(),
                "tick {tick}: the flight changed"
            );
            assert_eq!(live_effects(&mut off), 0, "tick {tick}");
        }

        assert!(on_drawn > 0, "the control drew no tracer");
        assert_eq!(off_drawn, 0);
    }

    #[test]
    fn an_open_console_freezes_the_simulation() {
        let mut game = game_with_a_moving_enemy();
        let clock = GameClock::default();
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.step(&mut game, 1);
        open_the_console(&mut game, &clock);
        headless.advance(&mut game, Duration::ZERO);
        let (enemy, player, health, next_tick) = (
            game.sim().enemy_state(0),
            game.sim().player(),
            game.sim().player_body().health(),
            headless.next_tick(),
        );

        for _ in 0..120 {
            headless.advance(&mut game, Duration::from_secs(1) / 60);
        }

        assert!(headless.paused());
        assert_eq!(headless.next_tick(), next_tick);
        assert_eq!(game.sim().enemy_state(0), enemy);
        assert_eq!(game.sim().player(), player);
        assert_eq!(game.sim().player_body().health(), health);
    }

    #[test]
    fn opening_the_console_asks_the_loop_to_pause() {
        let mut game = game();
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        let mut ctx = EventContext::new(&clock, None, None);

        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) }),
        );

        assert_eq!(ctx.requested_paused(), Some(true));
    }

    #[test]
    fn closing_the_console_asks_the_loop_to_resume() {
        let mut game = game();
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        let mut ctx = EventContext::new(&clock, None, None);
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        assert_eq!(routing, Routing::Closed);

        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) }),
        );

        assert_eq!(ctx.requested_paused(), Some(false));
    }

    #[test]
    fn closing_the_console_resumes_the_simulation() {
        let mut game = game_with_a_moving_enemy();
        let clock = GameClock::default();
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        open_the_console(&mut game, &clock);
        headless.step(&mut game, 1);
        let mut ctx = EventContext::new(&clock, None, None);
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        assert_eq!(routing, Routing::Closed);
        let frozen = game.sim().enemy_state(0);

        headless.step(&mut game, 30);

        assert_ne!(game.sim().enemy_state(0), frozen);
    }

    #[test]
    fn quit_typed_in_the_console_exits_on_the_next_frame() {
        let mut game = game();
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        game.stage
            .shell
            .lock()
            .unwrap()
            .console_mut()
            .submit("quit");
        let mut ctx = FrameContext::new(TICK, &clock, None, None);

        game.frame(&mut ctx, 0.0);

        assert!(ctx.exit_requested());
    }

    /// Records the engine's renderer settings; the draw calls do nothing.
    #[derive(Default)]
    struct SettingsRenderer {
        shadow: Vec<u8>,
        ssao: Vec<u8>,
        debug_view: Vec<Option<u32>>,
        brightness: Vec<f32>,
        bloom: Vec<u8>,
        mirror: Vec<u8>,
        reflections: Vec<u8>,
        shadow_distance: Vec<f32>,
        auto_exposure: Vec<bool>,
        /// The view matrix of every frame begun.
        views: Vec<Mat4>,
        /// The reflective planes each frame enqueued.
        planes: Vec<Vec<ReflectivePlane>>,
    }

    impl RendererBackend for SettingsRenderer {
        fn enqueue_reflective_planes(&mut self, planes: &[ReflectivePlane]) {
            self.planes.push(planes.to_vec());
        }
        fn set_mirror_quality(&mut self, quality: u8) {
            self.mirror.push(quality);
        }
        fn set_reflection_quality(&mut self, quality: u8) {
            self.reflections.push(quality);
        }
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            0
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            0
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
            self.views.push(camera.view);
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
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
            self.shadow.push(quality);
            quality
        }
        fn set_ssao_quality(&mut self, quality: u8) {
            self.ssao.push(quality);
        }
        fn set_debug_view(&mut self, mode: Option<u32>) {
            self.debug_view.push(mode);
        }
        fn set_brightness(&mut self, brightness: f32) {
            self.brightness.push(brightness);
        }
        fn set_bloom_quality(&mut self, quality: u8) {
            self.bloom.push(quality);
        }
        fn set_shadow_distance(&mut self, metres: f32) {
            self.shadow_distance.push(metres);
        }
        fn set_auto_exposure(&mut self, on: bool) {
            self.auto_exposure.push(on);
        }
    }

    /// `Game::init` needs a window, so this drives the shadow-distance step it runs.
    #[test]
    fn init_sets_the_shadow_distance_to_500_m() {
        let game = game();
        let mut renderer = SettingsRenderer::default();

        game.apply_shadow_distance(&mut renderer);

        assert_eq!(renderer.shadow_distance, vec![500.0]);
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
    fn a_game_without_saved_settings_leaves_the_mirror_quality_alone() {
        let game = game();
        let mut renderer = SettingsRenderer::default();

        game.apply_saved_mirror_quality(&mut renderer);

        assert!(renderer.mirror.is_empty(), "{:?}", renderer.mirror);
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

    #[test]
    fn the_shipped_arena_mirror_reaches_the_renderer() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
        let (level, markers) = crate::arena::load(&path).expect("the shipped arena loads");
        let arena = Arc::new(
            crate::arena::Arena::from_level(&level, &markers).expect("the shipped arena builds"),
        );
        assert!(
            !arena.mirrors.is_empty(),
            "the shipped arena declares a mirror"
        );
        let mode = ArenaMode::without_waves(
            Arc::clone(&arena),
            test_config(rifle_from(mag(30, 5)), vec![]),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_named_arena(
            arena.meshes.clone(),
            &arena.material_names,
            &arena.dummy_spawns,
            &arena.mirrors,
        );
        let mut renderer = SettingsRenderer::default();

        draw_frame(&mut game, &mut renderer);

        assert_eq!(
            renderer.planes.last(),
            Some(&arena.mirrors),
            "the frame hands the arena's mirrors to the renderer, the i-th under plane id i"
        );
    }

    #[test]
    fn several_arena_mirrors_reach_the_renderer_in_arena_order() {
        let mirror_at = |x: f32| {
            ReflectivePlane::new(
                moho_render_api::ReflectiveKind::Mirror,
                Vec3::new(x, 2.0, 11.74),
                Vec3::NEG_Z,
                Vec3::Y,
                [2.5, 1.5],
            )
            .expect("a valid mirror")
        };
        let mirrors = [mirror_at(3.5), mirror_at(-3.5), mirror_at(0.0)];
        let mut game = game().with_named_arena(Vec::new(), &[], &[], &mirrors);
        let mut renderer = SettingsRenderer::default();

        draw_frame(&mut game, &mut renderer);

        assert_eq!(
            renderer.planes.last(),
            Some(&mirrors.to_vec()),
            "every mirror declared, the i-th under id i, so in arena order"
        );
    }

    #[test]
    fn an_arena_without_mirrors_declares_no_planes() {
        let mut game = game().with_named_arena(Vec::new(), &[], &[], &[]);
        let mut renderer = SettingsRenderer::default();

        draw_frame(&mut game, &mut renderer);

        assert_eq!(
            renderer.planes.last(),
            Some(&Vec::new()),
            "a frame was drawn and it carried no planes"
        );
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
    fn a_renderer_command_applies_on_the_next_frame() {
        let mut game = game();
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        {
            let mut shell = game.stage.shell.lock().unwrap();
            shell.console_mut().submit("r_shadow_quality 0");
            shell.console_mut().submit("r_ssao_quality 4");
            shell.console_mut().submit("r_debug_view 3");
        }
        let mut renderer = SettingsRenderer::default();
        let before = (
            renderer.shadow.clone(),
            renderer.ssao.clone(),
            renderer.debug_view.clone(),
        );
        {
            let backend: &mut dyn RendererBackend = &mut renderer;
            let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);

            game.frame(&mut ctx, 0.0);
        }

        assert_eq!(before, (vec![], vec![], vec![]));
        assert_eq!(renderer.shadow, vec![0]);
        assert_eq!(renderer.ssao, vec![4]);
        assert_eq!(renderer.debug_view, vec![Some(3)]);
    }

    #[test]
    fn escape_with_the_console_open_closes_only_the_console() {
        let mut game = game();
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        let mut ctx = EventContext::new(&clock, None, None);

        let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);

        assert_eq!(routing, Routing::Closed);
        assert!(!ctx.exit_requested());
        assert!(!game.stage.shell.lock().unwrap().captures_input());
        assert_eq!(game.screen, Screen::Playing);
    }

    #[test]
    fn an_escape_repeat_in_play_does_not_pause() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, true);

        assert_eq!(routing, Routing::Game);
        assert_eq!(game.screen, Screen::Playing);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn escape_in_play_pauses_frees_the_cursor_and_does_not_exit() {
        let mut game = game();
        game.stage.capture_cursor();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        game.event(&mut ctx, motion());

        assert_eq!(routing, Routing::Game);
        assert_eq!(game.screen, Screen::Paused);
        assert!(!game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
        assert_eq!(ctx.requested_paused(), Some(true));
        assert_eq!(focused(&game), Some(MenuAction::Resume));
        assert_eq!(labels(&game), ["Resume", "Settings", "Quit"]);
    }

    #[test]
    fn an_open_console_stops_movement_and_look() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);

        open_the_console(&mut game, &clock);
        let held = game.command();
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion {
                delta: (40.0, 30.0),
            }),
        );
        let turned = game.command();

        assert_eq!(held.movement.forward, 0.0);
        assert_eq!(turned.movement.yaw_delta, 0.0);
        assert_eq!(turned.movement.pitch_delta, 0.0);
    }

    #[test]
    fn losing_window_focus_releases_a_held_movement_key() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);

        game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
        let command = game.command();

        assert_eq!(command.movement.forward, 0.0);
    }

    #[test]
    fn a_held_movement_key_moves_forward_until_focus_is_lost() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);

        let command = game.command();

        assert_eq!(command.movement.forward, 1.0);
    }

    #[test]
    fn a_headless_frame_drains_the_feedback_without_audio_or_window() {
        let mut game = game();
        press(game.input_mut(), SearchlightAction::Fire);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.step(&mut game, 1);

        headless.advance(&mut game, Duration::ZERO);

        assert!(game.sim().pending_feedback().is_empty());
    }

    #[test]
    fn window_mode_changed_releases_held_keys_and_recaptures_the_cursor_in_play() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        mouse(&mut game, 40.0, 30.0);
        draw_frame(&mut game, &mut SettingsRenderer::default());
        assert_ne!(game.input.pending_look(), (0.0, 0.0));

        game.window_mode_changed(&mut ctx, WindowMode::Borderless);
        let command = game.command();

        assert_eq!(command.movement.forward, 0.0);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert_eq!(game.stage.cursor_captures, 1);
    }

    #[test]
    fn window_mode_changed_leaves_the_cursor_free_in_the_pause_menu() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        mouse(&mut game, 40.0, 30.0);
        draw_frame(&mut game, &mut SettingsRenderer::default());
        open_the_console(&mut game, &clock);
        let mut ctx = EventContext::new(&clock, None, None);

        game.window_mode_changed(&mut ctx, WindowMode::Windowed);

        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert_eq!(game.stage.cursor_captures, 0);
    }

    /// Enters `fullscreen` in the open console and runs one frame with the window in `mode`.
    fn fullscreen_frame(game: &mut SearchlightGame, mode: WindowMode) -> Option<WindowMode> {
        type_into_console(game, "fullscreen");
        game.command();
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &clock, None, None).with_window_mode(mode);
        game.frame(&mut ctx, 0.5);
        ctx.requested_window_mode()
    }

    #[test]
    fn the_fullscreen_console_command_flips_the_mode_and_prints_it() {
        for (before, after, text) in [
            (
                WindowMode::Windowed,
                WindowMode::Borderless,
                "Window mode: fullscreen",
            ),
            (
                WindowMode::Borderless,
                WindowMode::Windowed,
                "Window mode: windowed",
            ),
        ] {
            let mut game = turning_game(false);
            let clock = GameClock::default();
            open_the_console(&mut game, &clock);

            let requested = fullscreen_frame(&mut game, before);

            assert_eq!(requested, Some(after), "{before:?}");
            assert_eq!(
                console_lines(&game).last().map(String::as_str),
                Some(text),
                "{before:?}"
            );
        }
    }

    #[test]
    fn the_fullscreen_command_flips_once_per_entry() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);
        fullscreen_frame(&mut game, WindowMode::Windowed);
        let mut ctx = FrameContext::new(TICK, &clock, None, None);

        game.frame(&mut ctx, 0.5);

        assert_eq!(ctx.requested_window_mode(), None);
    }

    #[test]
    fn the_fullscreen_command_saves_the_mode_and_releases_held_keys() {
        use moho_core::prefs::WindowMode as Saved;
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = turning_game(false).with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        open_the_console(&mut game, &clock);

        fullscreen_frame(&mut game, WindowMode::Windowed);

        assert_eq!(saved_window_mode(&path), Some(Saved::Borderless));
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
    }

    /// The `alpha` the view tests draw with.
    const ALPHA: f32 = 0.5;

    /// A game with a visible-size sensitivity, the window focused and the given smoothing.
    fn turning_game(smoothing: bool) -> SearchlightGame {
        let mut game = game();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing,
                invert_y: false,
                acceleration: 0.0,
            });
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        game
    }

    fn mouse(game: &mut SearchlightGame, dx: f64, dy: f64) {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (dx, dy) }),
        );
    }

    /// Runs one frame and returns the view it drew.
    fn draw_frame(game: &mut SearchlightGame, renderer: &mut SettingsRenderer) -> Mat4 {
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &clock, Some(renderer), None);
        game.frame(&mut ctx, ALPHA);
        *renderer.views.last().expect("a frame began")
    }

    /// The next-wave post, a metre in front of the player at the origin.
    const POST: (Vec3, Vec3) = (Vec3::new(-0.3, 0.0, 1.0), Vec3::new(0.3, 2.0, 1.4));

    /// A game whose player stands at the origin facing +Z, with a post at each of `controls`.
    fn game_with_controls(controls: &[(Vec3, Vec3)]) -> SearchlightGame {
        let mode = ArenaMode::new(
            arena_with_controls(&[], Vec3::ZERO, &[], &[], controls),
            test_config(rifle_from(mag(30, 5)), vec![]),
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
    }

    /// What the shell paints after one more frame of `game`, `None` when it paints nothing.
    fn painted(game: &mut SearchlightGame) -> Option<Vec<UiMesh>> {
        let mut renderer = SettingsRenderer::default();
        draw_frame(game, &mut renderer);
        let frame = game.stage.shell().ui_frame([800, 600]);
        frame.map(|frame| frame.meshes)
    }

    /// The load icon's screen text in the colour of `icon`.
    fn load_text(icon: hud::LoadIcon) -> ScreenText {
        ScreenText {
            text: "LOAD".to_owned(),
            anchor: Anchor::BottomLeft,
            offset: LOAD_ICON_OFFSET,
            size: STRIP_SIZE,
            color: load_icon_color(icon),
            clip: None,
        }
    }

    /// What a fresh shell paints for `texts`, drawn on a twin game's shell so the glyph atlas
    /// history matches a game that painted nothing before.
    ///
    /// A living player in play always has a stance marker right after the load icon. When
    /// `texts` holds the load icon but no stance marker, the standing one is added after it.
    fn painted_texts(mut texts: Vec<ScreenText>) -> Option<Vec<UiMesh>> {
        let has_marker = texts.iter().any(|t| t.offset == STANCE_MARKER_OFFSET);
        if let Some(load) = texts.iter().position(|t| t.offset == LOAD_ICON_OFFSET)
            && !has_marker
        {
            texts.insert(load + 1, stance_marker(Stance::Standing));
        }
        let twin = game_with_controls(&[]);
        twin.stage
            .shell()
            .set_texts(texts)
            .expect("valid screen texts");
        let frame = twin.stage.shell().ui_frame([800, 600]);
        frame.map(|frame| frame.meshes)
    }

    /// Whether one more frame of `game` paints anything beyond the load icon and stance marker a
    /// living player in play always has.
    fn prompt_shows(game: &mut SearchlightGame) -> bool {
        let live = game.screen == Screen::Playing && !game.sim().player_body().is_dead();
        let icon = game.load_icon();
        let paint = painted(game);
        if live {
            let marker = stance_marker(game.sim().player_stance());
            game.stage
                .shell()
                .set_texts(vec![load_text(icon), marker])
                .expect("a valid load icon");
            let load_only = game.stage.shell().ui_frame([800, 600]);
            paint != load_only.map(|frame| frame.meshes)
        } else {
            paint.is_some_and(|meshes| !meshes.is_empty())
        }
    }

    fn turn_around() -> SearchlightCommand {
        SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                yaw_delta: std::f32::consts::PI,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn the_prompt_shows_while_the_button_is_in_reach() {
        let mut in_reach = game_with_controls(&[POST]);
        let mut none_placed = game_with_controls(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        tick_with(&mut in_reach, &mut clock, &SearchlightCommand::default());

        let with_button = prompt_shows(&mut in_reach);
        let without = prompt_shows(&mut none_placed);

        assert!(with_button, "no prompt painted with the button in reach");
        assert!(!without, "a prompt painted with no button placed");
    }

    #[test]
    fn no_prompt_when_looking_away() {
        let mut game = game_with_controls(&[POST]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let facing_it = prompt_shows(&mut game);

        tick_with(&mut game, &mut clock, &turn_around());
        let facing_away = prompt_shows(&mut game);

        assert!(facing_it, "no prompt to take away");
        assert!(!facing_away);
    }

    #[test]
    fn no_prompt_while_dead_or_paused() {
        let mut dead = game_with_controls(&[POST]);
        let mut paused = game_with_controls(&[POST]);
        let mut turned_away_paused = game_with_controls(&[POST]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        for game in [&mut dead, &mut paused, &mut turned_away_paused] {
            tick_with(game, &mut clock, &SearchlightCommand::default());
        }
        let showing = (
            prompt_shows(&mut dead),
            prompt_shows(&mut paused),
            prompt_shows(&mut turned_away_paused),
        );

        dead.mode.sim_mut().kill_player();
        tick_with(&mut dead, &mut clock, &SearchlightCommand::default());
        tick_with(&mut turned_away_paused, &mut clock, &turn_around());
        let away_shows = prompt_shows(&mut turned_away_paused);
        paused.pause();
        turned_away_paused.pause();
        let pause_menu = painted(&mut turned_away_paused);

        assert_eq!(showing, (true, true, true), "no prompt to take away");
        assert!(!away_shows, "the twin still sees the prompt");
        assert!(!prompt_shows(&mut dead), "a dead player sees the prompt");
        assert!(pause_menu.as_ref().is_some_and(|meshes| !meshes.is_empty()));
        assert_eq!(
            painted(&mut paused),
            pause_menu,
            "the pause screen paints a prompt over the menu"
        );
    }

    /// A game with a post in reach whose `Use` action has exactly `bindings`.
    fn game_with_use_bound_to(bindings: Vec<moho_input::bindings::Binding>) -> SearchlightGame {
        let mode = ArenaMode::new(
            arena_with_controls(&[], Vec3::ZERO, &[], &[], &[POST]),
            test_config(rifle_from(mag(30, 5)), vec![]),
            wave_tuning(1),
        );
        let (mut loaded, _) = ActionBindings::load(&BTreeMap::new());
        loaded.set(SearchlightAction::Use, bindings);
        SearchlightGame::new(mode, ActionMap::new(loaded, 1.0))
    }

    /// What a fresh shell paints for the use prompt reading `text`, drawn on a twin game's
    /// shell so the glyph atlas history matches a game that painted nothing before.
    fn painted_prompt_reading(text: &str) -> Option<Vec<UiMesh>> {
        painted_texts(vec![
            ScreenText {
                text: text.to_owned(),
                anchor: Anchor::Center,
                offset: [0.0, PROMPT_OFFSET_Y],
                size: PROMPT_SIZE,
                color: PROMPT_COLOR,
                clip: None,
            },
            load_text(hud::LoadIcon::White),
        ])
    }

    #[test]
    fn the_prompt_names_the_first_use_binding_or_unbound() {
        use moho_input::bindings::Binding;
        use moho_input::key::Key;
        let mut rebound = game_with_use_bound_to(vec![Binding::key(Key::G), Binding::key(Key::H)]);
        let mut unbound = game_with_use_bound_to(vec![]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        for game in [&mut rebound, &mut unbound] {
            tick_with(game, &mut clock, &SearchlightCommand::default());
        }

        let rebound_paint = painted(&mut rebound);
        let unbound_paint = painted(&mut unbound);

        let expected_rebound = painted_prompt_reading("[G] Next wave");
        let expected_unbound = painted_prompt_reading("[unbound] Next wave");
        assert!(expected_rebound.is_some_and(|meshes| !meshes.is_empty()));
        assert_eq!(rebound_paint, painted_prompt_reading("[G] Next wave"));
        assert_eq!(unbound_paint, expected_unbound);
        assert_ne!(rebound_paint, unbound_paint);
    }

    /// A game whose rifle holds an empty magazine and whose three-slot rig holds full ones.
    fn game_with_a_full_rig() -> SearchlightGame {
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            test_config(
                rifle_from(mag(30, 0)),
                vec![mag(30, 30), mag(30, 30), mag(30, 30)],
            ),
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
    }

    /// Ticks `game` through a whole reload, then draws the frame that sees it finish. The
    /// rig is left with slot 0 free and two full magazines; the ejected empty one is in the
    /// inventory.
    fn finish_a_reload(game: &mut SearchlightGame, clock: &mut GameClock) {
        let reload = SearchlightCommand {
            reload: true,
            ..SearchlightCommand::default()
        };
        tick_with(game, clock, &reload);
        for _ in 0..10 {
            tick_with(game, clock, &SearchlightCommand::default());
        }
        assert_eq!(game.sim().pending_feedback(), [Feedback::ReloadDone]);
        draw_frame(game, &mut SettingsRenderer::default());
    }

    fn idle_ticks(game: &mut SearchlightGame, clock: &mut GameClock, count: u32) {
        for _ in 0..count {
            tick_with(game, clock, &SearchlightCommand::default());
        }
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

    /// A game whose rifle holds a magazine of 14 of 30 rounds and a chambered round, reading
    /// `readout` with colour coding `colour_coding`.
    fn game_reading(readout: hud::AmmoReadout, colour_coding: bool) -> SearchlightGame {
        game_reading_with(15, readout, colour_coding)
    }

    /// [`game_reading`] with a 30-round magazine of `loaded` rounds, one of which is chambered.
    fn game_reading_with(
        loaded: u32,
        readout: hud::AmmoReadout,
        colour_coding: bool,
    ) -> SearchlightGame {
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            test_config(rifle_from(mag(30, loaded)), vec![]),
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let rows = GameRows {
            ammo_readout: readout,
            colour_coding,
            ..game.game_rows()
        };
        game.apply_game_rows(rows);
        game
    }

    /// Ticks `game` through one magazine check and draws the frame that sees it.
    fn check_the_magazine(game: &mut SearchlightGame, clock: &mut GameClock) {
        let check = SearchlightCommand {
            check: true,
            ..SearchlightCommand::default()
        };
        tick_with(game, clock, &check);
        draw_frame(game, &mut SettingsRenderer::default());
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
    fn game_settings_applied_with_ammo_readout_1_and_colour_coding_1_reads_words_in_white() {
        let mut game = game_reading(hud::AmmoReadout::CheckPips, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let values = BTreeMap::from([
            ("ammo_readout".to_owned(), 1),
            ("colour_coding".to_owned(), 1),
        ]);

        game.game_settings_applied(&values);
        check_the_magazine(&mut game, &mut clock);

        assert_eq!(
            game.ammo_text(),
            Some(hud::AmmoText {
                text: "About half + 1".to_owned(),
                colour: hud::AmmoColour::White,
            })
        );
        assert_eq!(game.game_rows().ammo_readout, hud::AmmoReadout::CheckWords);
        assert!(!game.game_rows().colour_coding);
    }

    #[test]
    fn a_check_made_under_the_counter_is_not_shown_by_switching_to_a_check_style() {
        let mut game = game_reading(hud::AmmoReadout::Counter, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);

        game.game_settings_applied(&BTreeMap::from([("ammo_readout".to_owned(), 0)]));
        idle_ticks(&mut game, &mut clock, 1);

        assert_eq!(game.ammo_text(), None);
    }

    #[test]
    fn a_check_made_under_none_is_not_shown_by_switching_to_words() {
        let mut game = game_reading(hud::AmmoReadout::None, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);

        game.game_settings_applied(&BTreeMap::from([("ammo_readout".to_owned(), 1)]));

        assert_eq!(game.ammo_text(), None);
    }

    #[test]
    fn a_colour_coding_position_no_option_has_leaves_the_setting_alone() {
        for before in [true, false] {
            let mut game = game_reading(hud::AmmoReadout::CheckWords, before);

            game.game_settings_applied(&BTreeMap::from([("colour_coding".to_owned(), 2)]));
            game.game_settings_applied(&BTreeMap::from([("colour_coding".to_owned(), -1)]));

            assert_eq!(game.game_rows().colour_coding, before, "before {before}");
        }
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
    fn game_settings_applied_without_the_ammo_rows_keeps_them() {
        let mut game = game_reading(hud::AmmoReadout::Counter, false);

        game.game_settings_applied(&BTreeMap::from([("fov".to_owned(), 60)]));

        assert_eq!(game.game_rows().ammo_readout, hud::AmmoReadout::Counter);
        assert!(!game.game_rows().colour_coding);
    }

    /// The ammunition screen text bottom right in `colour`.
    fn ammo_screen_text(text: &str, colour: [u8; 4]) -> ScreenText {
        ScreenText {
            text: text.to_owned(),
            anchor: Anchor::BottomRight,
            offset: AMMO_OFFSET,
            size: AMMO_SIZE,
            color: colour,
            clip: None,
        }
    }

    const WHITE: [u8; 4] = [255, 255, 255, 230];
    const YELLOW: [u8; 4] = [255, 214, 51, 230];
    const RED: [u8; 4] = [230, 51, 51, 230];

    #[test]
    fn a_words_check_is_painted_bottom_right_in_its_band_colour() {
        let mut game = game_reading(hud::AmmoReadout::CheckWords, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let before = painted(&mut game);
        check_the_magazine(&mut game, &mut clock);

        let paint = painted(&mut game);

        let expected = painted_texts(vec![
            load_text(hud::LoadIcon::White),
            ammo_screen_text("About half + 1", YELLOW),
        ]);
        assert!(expected.as_ref().is_some_and(|meshes| !meshes.is_empty()));
        assert_eq!(paint, expected);
        assert_ne!(paint, before, "the check painted nothing");
        assert_ne!(
            paint,
            painted_texts(vec![
                load_text(hud::LoadIcon::White),
                ammo_screen_text("About half + 1", WHITE),
            ]),
            "the reading is not yellow"
        );
    }

    #[test]
    fn a_pips_check_is_painted_in_red_when_almost_empty() {
        let mut game = game_reading_with(5, hud::AmmoReadout::CheckPips, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);

        let paint = painted(&mut game);

        assert_eq!(
            paint,
            painted_texts(vec![
                load_text(hud::LoadIcon::White),
                ammo_screen_text("•○○○○○ +", RED),
            ])
        );
    }

    #[test]
    fn the_counter_is_painted_bottom_right_in_white_whatever_the_band() {
        let mut game = game_reading_with(5, hud::AmmoReadout::Counter, true);

        let paint = painted(&mut game);

        assert_eq!(
            paint,
            painted_texts(vec![
                load_text(hud::LoadIcon::White),
                ammo_screen_text("4 + 1", WHITE),
            ])
        );
    }

    #[test]
    fn the_inventory_magazine_row_reads_14_of_30_with_the_readout_none() {
        let game = game_reading(hud::AmmoReadout::None, true);

        let lists = game.inventory_lists();

        let weapons = lists
            .lists
            .iter()
            .find(|list| list.id == inventory::WEAPONS)
            .expect("the weapons list is on the inventory screen");
        assert!(
            weapons
                .rows
                .iter()
                .any(|row| row.label.contains("Magazine 14/30")),
            "{:?}",
            weapons
                .rows
                .iter()
                .map(|row| &row.label)
                .collect::<Vec<_>>()
        );
    }

    /// What a fresh shell paints for the rig strip reading `text`, on a twin game's shell.
    fn painted_strip_reading(text: &str) -> Option<Vec<UiMesh>> {
        painted_texts(vec![
            load_text(hud::LoadIcon::White),
            ScreenText {
                text: text.to_owned(),
                anchor: Anchor::Bottom,
                offset: [0.0, STRIP_OFFSET_Y],
                size: STRIP_SIZE,
                color: STRIP_COLOR,
                clip: None,
            },
        ])
    }

    #[test]
    fn the_strip_is_painted_after_a_reload_while_playing() {
        let mut game = game_with_a_full_rig();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let before = prompt_shows(&mut game);
        finish_a_reload(&mut game, &mut clock);

        let paint = painted(&mut game);

        let expected = painted_strip_reading("[empty] [mag] [mag]");
        assert!(!before, "something painted before any reload");
        assert!(expected.as_ref().is_some_and(|meshes| !meshes.is_empty()));
        assert_eq!(paint, expected);
        assert_ne!(paint, painted_strip_reading("[mag] [mag] [mag]"));
    }

    #[test]
    fn the_strip_is_not_painted_for_a_dead_player() {
        let mut reloaded = game_with_a_full_rig();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        finish_a_reload(&mut reloaded, &mut clock);
        let alive = prompt_shows(&mut reloaded);

        reloaded.mode.sim_mut().kill_player();
        idle_ticks(&mut reloaded, &mut clock, 1);

        assert!(alive, "no strip to take away");
        assert!(reloaded.sim().player_body().is_dead());
        assert!(!prompt_shows(&mut reloaded), "painted after a reload");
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

    /// The view a frame must draw: the sim's player turned by the look shown but not yet ticked.
    fn expected_view(game: &SearchlightGame) -> Mat4 {
        let (look_x, look_y) = game.input.pending_look();
        first_person_view(
            &game.previous,
            &game.sim().player(),
            ALPHA,
            (-look_x, -look_y),
        )
        .view_matrix()
    }

    #[test]
    fn the_drawn_eye_is_the_configured_height_above_the_players_feet() {
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        config.character_body = CharacterBody {
            standing: Stature {
                hull: Hull {
                    shape: HullShape::Capsule,
                    radius: 0.405,
                    length: 1.83,
                },
                eye_height: 1.5,
            },
            crouched: None,
            prone: None,
            lean: moho_physics::Lean::default(),
        };
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        for _ in 0..90 {
            tick_once(&mut game);
        }
        let mut renderer = SettingsRenderer::default();

        let view = draw_frame(&mut game, &mut renderer);

        let eye = view.inverse().w_axis.truncate();
        assert!(game.sim().player().grounded, "{:?}", game.sim().player());
        assert!(
            (eye.y - 1.5).abs() < 0.03,
            "the floor is at y = 0, the drawn eye is at {eye:?}"
        );
        assert!(eye.x.abs() < 1e-3 && eye.z.abs() < 1e-3, "{eye:?}");
    }

    fn forward_of(view: Mat4) -> Vec3 {
        -view.transpose().col(2).truncate()
    }

    fn tick_once(game: &mut SearchlightGame) {
        let command = game.command();
        let mut clock = GameClock::default();
        tick_with(game, &mut clock, &command);
    }

    #[test]
    fn mouse_motion_turns_the_next_frame_before_any_tick() {
        let mut game = turning_game(false);
        let mut renderer = SettingsRenderer::default();
        let before = draw_frame(&mut game, &mut renderer);
        let player = game.sim().player();

        mouse(&mut game, 400.0, 200.0);
        let after = draw_frame(&mut game, &mut renderer);

        let (was, now) = (forward_of(before), forward_of(after));
        assert!(now.distance(was) > 1e-3, "the frame did not turn");
        assert!(
            now.x.atan2(now.z) < was.x.atan2(was.z),
            "right is negative yaw"
        );
        assert!(now.y < was.y, "down looks down");
        assert_eq!(game.sim().player(), player, "no tick ran");
        assert_eq!(after, expected_view(&game));
    }

    #[test]
    fn tick_lands_on_the_last_frames_view() {
        const MOTION: [(f64, f64); 3] = [(120.0, 40.0), (-30.0, 80.0), (200.0, -150.0)];

        for smoothing in [false, true] {
            let mut game = turning_game(smoothing);
            let mut renderer = SettingsRenderer::default();
            let level = draw_frame(&mut game, &mut renderer);
            let start = game.sim().player();

            for (dx, dy) in MOTION {
                mouse(&mut game, dx, dy);
                draw_frame(&mut game, &mut renderer);
            }
            let last_frame = *renderer.views.last().expect("a frame began");
            assert_ne!(
                last_frame, level,
                "smoothing {smoothing}: the frames turned"
            );
            let (look_x, look_y) = game.input.pending_look();
            tick_once(&mut game);

            let landed = game.sim().player();
            assert_eq!(landed.yaw, start.yaw + (-look_x), "smoothing {smoothing}");
            assert_eq!(
                landed.pitch,
                (start.pitch + (-look_y))
                    .clamp(-moho_physics::PITCH_LIMIT, moho_physics::PITCH_LIMIT),
                "smoothing {smoothing}"
            );
            assert_eq!(
                game.input.pending_look(),
                (0.0, 0.0),
                "smoothing {smoothing}"
            );
        }
    }

    #[test]
    fn drawn_view_is_the_simulation_turned_by_the_pending_look() {
        for smoothing in [false, true] {
            let mut game = turning_game(smoothing);
            let mut renderer = SettingsRenderer::default();
            let mut previous = draw_frame(&mut game, &mut renderer);

            for (dx, dy) in [(120.0, 40.0), (-30.0, 80.0), (200.0, -150.0)] {
                mouse(&mut game, dx, dy);
                let view = draw_frame(&mut game, &mut renderer);

                assert_ne!(view, previous, "smoothing {smoothing}: the frame turned");
                assert_eq!(view, expected_view(&game), "smoothing {smoothing}");
                previous = view;
            }
        }
    }

    /// [`turning_game`] on the shipped crouch and prone legs, with the player lain down and at
    /// rest, or standing at rest when `lie_down` is false.
    fn settled_turning_game(lie_down: bool) -> SearchlightGame {
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        config.move_settings.crouch_ticks = 18;
        config.move_settings.prone_ticks = 42;
        let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config);
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let press = SearchlightCommand {
            prone: lie_down,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &press);
        for _ in 0..120 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        let state = game.sim().player();
        assert_eq!(state.stance == moho_physics::Stance::Prone, lie_down);
        assert_eq!(state.from, state.stance, "the legs have not settled");
        game
    }

    /// The signed turn from yaw `before` to yaw `after`, in `(-PI, PI]`.
    fn yaw_turned(before: f32, after: f32) -> f32 {
        let wrapped = (after - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
        wrapped - std::f32::consts::PI
    }

    #[test]
    fn the_drawn_prone_view_never_turns_past_the_capped_tick() {
        let cap = crate::tuning::SHIPPED_STANCE.prone_turn_rate / crate::TICK_HZ as f32;
        let mut lying = settled_turning_game(true);
        let mut standing = settled_turning_game(false);
        let mut renderer = SettingsRenderer::default();
        let mut standing_renderer = SettingsRenderer::default();
        let start = lying.sim().player().yaw;
        let standing_start = standing.sim().player().yaw;

        for _ in 0..2 {
            mouse(&mut lying, 750.0, 0.0);
            mouse(&mut standing, 750.0, 0.0);
        }
        let drawn = forward_of(draw_frame(&mut lying, &mut renderer));
        let standing_drawn = forward_of(draw_frame(&mut standing, &mut standing_renderer));
        tick_once(&mut lying);

        let drawn_turn = yaw_turned(start, drawn.x.atan2(drawn.z));
        let standing_turn = yaw_turned(standing_start, standing_drawn.x.atan2(standing_drawn.z));
        let landed_turn = yaw_turned(start, lying.sim().player().yaw);
        assert!(
            drawn_turn.abs() <= cap + 1e-4,
            "the drawn view turned {drawn_turn} rad, the tick takes {cap}"
        );
        assert!(
            (drawn_turn.abs() - cap).abs() < 1e-4,
            "the drawn view turned {drawn_turn} rad, not the capped {cap}"
        );
        assert!(
            (drawn_turn - landed_turn).abs() < 1e-4,
            "drawn {drawn_turn} rad, the tick landed {landed_turn}"
        );
        assert!(
            standing_turn.abs() > 2.9,
            "a standing view turns freely, drew {standing_turn}"
        );
    }

    #[test]
    fn the_drawn_view_before_a_routed_prone_press_turns_no_more_than_the_tick_will() {
        let cap = crate::tuning::SHIPPED_STANCE.prone_turn_rate / crate::TICK_HZ as f32;
        let mut game = settled_turning_game(false);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &crouch);
        for _ in 0..60 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        let state = game.sim().player();
        assert_eq!(state.stance, moho_physics::Stance::Crouch);
        assert_eq!(state.from, state.stance, "the crouch has not settled");
        let start = state.yaw;
        let mut renderer = SettingsRenderer::default();

        game.input_mut().key(Key::Z, true);
        game.input_mut().key(Key::Z, false);
        mouse(&mut game, 750.0, 0.0);
        let drawn = forward_of(draw_frame(&mut game, &mut renderer));
        tick_once(&mut game);

        let drawn_turn = yaw_turned(start, drawn.x.atan2(drawn.z));
        let landed_turn = yaw_turned(start, game.sim().player().yaw);
        assert!(
            landed_turn.abs() <= cap + 1e-4,
            "the tick landed {landed_turn}, the cap is {cap}"
        );
        assert!(
            (drawn_turn - landed_turn).abs() < 1e-4,
            "drawn {drawn_turn} rad, the tick landed {landed_turn}"
        );
    }

    #[test]
    fn a_shot_raises_the_drawn_view() {
        /// The frame `alpha` that pins a blend from a non-zero previous kick.
        const EARLY: f32 = 0.25;
        let mut game = turning_game(false);
        let mut renderer = SettingsRenderer::default();
        let mut clock = GameClock::default();
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        for _ in 0..5 {
            tick_once(&mut game);
        }
        let level = forward_of(draw_frame(&mut game, &mut renderer));

        tick_with(&mut game, &mut clock, &fire);
        let kicked = forward_of(draw_frame(&mut game, &mut renderer));

        let kick = game.sim().player_kick();
        assert!(kick > 0.0, "the shot kicked the view");
        assert!(
            kicked.y > level.y,
            "the view did not rise: {level:?} then {kicked:?}"
        );
        // The previous tick was unkicked, so the frame blends from nothing to this tick's kick.
        let drawn = kicked.y.asin() - level.y.asin();
        assert!(
            (drawn - ALPHA * kick).abs() < 1e-5,
            "the view rose {drawn}, the blended kick is {}",
            ALPHA * kick
        );
        assert!(
            kicked.x.abs() < 1e-5,
            "the kick is vertical only: {kicked:?}"
        );
        assert_eq!(
            game.sim().player().pitch,
            0.0,
            "the kick is not the player's aim"
        );
        let before_idle = game.sim().player_kick();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let after_idle = game.sim().player_kick();
        assert!(
            before_idle > 0.0 && after_idle < before_idle,
            "the kick falls between ticks: {before_idle} then {after_idle}"
        );
        let frame_clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &frame_clock, Some(&mut renderer), None);
        game.frame(&mut ctx, EARLY);
        let early = forward_of(*renderer.views.last().expect("a frame began"));
        let blended = before_idle + EARLY * (after_idle - before_idle);
        assert!(
            (early.y.asin() - level.y.asin() - blended).abs() < 1e-5,
            "the view rose {}, the kick blended a quarter of the way is {blended}",
            early.y.asin() - level.y.asin()
        );
        for _ in 0..30 {
            tick_once(&mut game);
        }
        let settled = forward_of(draw_frame(&mut game, &mut renderer));
        assert!(
            settled.distance(level) < 1e-5,
            "the view did not settle back: {level:?} then {settled:?}"
        );
    }

    #[test]
    fn a_restart_after_a_shot_draws_the_first_frame_with_no_kick() {
        let mut game = turning_game(false);
        let mut renderer = SettingsRenderer::default();
        let mut clock = GameClock::default();
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        for _ in 0..5 {
            tick_once(&mut game);
        }
        let level = forward_of(draw_frame(&mut game, &mut renderer));
        tick_with(&mut game, &mut clock, &fire);
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        assert!(game.sim().player_kick() > 0.0, "the kick was running");

        tick_with(
            &mut game,
            &mut clock,
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
        );

        assert!(!game.sim().player_body().is_dead(), "the restart took");
        assert_eq!(game.sim().player_kick(), 0.0);
        let first = forward_of(draw_frame(&mut game, &mut renderer));
        assert!(
            first.distance(level) < 1e-5,
            "the first frame after the restart is kicked: {level:?} then {first:?}"
        );
    }

    #[test]
    fn pitch_held_at_the_limit_in_the_view_and_after_the_tick() {
        let mut game = turning_game(false);
        let mut renderer = SettingsRenderer::default();
        let limit = moho_physics::PITCH_LIMIT;

        for up in [100_000.0, 5_000.0] {
            mouse(&mut game, 0.0, -up);
            let view = draw_frame(&mut game, &mut renderer);
            tick_once(&mut game);

            assert!(
                (forward_of(view).y - limit.sin()).abs() < 1e-5,
                "view at {}",
                forward_of(view).y
            );
            assert_eq!(game.sim().player().pitch, limit);
        }
    }

    #[test]
    fn unfocused_mouse_motion_does_not_turn() {
        let mut game = turning_game(false);
        let mut renderer = SettingsRenderer::default();
        let level = draw_frame(&mut game, &mut renderer);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));

        mouse(&mut game, 400.0, 200.0);
        let unfocused = draw_frame(&mut game, &mut renderer);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        let refocused = draw_frame(&mut game, &mut renderer);
        let command = game.command();

        assert!(forward_of(unfocused).distance(forward_of(level)) < 1e-6);
        assert!(forward_of(refocused).distance(forward_of(level)) < 1e-6);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
    }

    #[test]
    fn a_press_made_as_the_console_opens_does_not_act_on_close() {
        for press_binding in [
            Input::Mouse(moho_input::key::MouseButton::Left),
            Input::Key(Key::Q),
            // Reload taps on R's release, so the release after close must not tap either.
            Input::Key(Key::R),
        ] {
            let mut game = turning_game(false);
            let clock = GameClock::default();
            let mut renderer = SettingsRenderer::default();
            let mut ctx = EventContext::new(&clock, None, None);
            let routing = game.route_input(&mut ctx, press_binding, true, false);
            assert_eq!(routing, Routing::Game);

            open_the_console(&mut game, &clock);
            for _ in 0..3 {
                // A paused loop asks for the command on every frame.
                game.command();
                draw_frame(&mut game, &mut renderer);
            }
            let routing = game.route_input(&mut ctx, BACKTICK, true, false);
            assert_eq!(routing, Routing::Closed);
            let command = game.command();

            assert!(!command.fire, "{press_binding:?}: fire");
            assert!(!command.reload, "{press_binding:?}: reload");
            assert!(!command.check, "{press_binding:?}: check");

            game.route_input(&mut ctx, press_binding, false, false);
            let command = game.command();

            assert!(!command.reload, "{press_binding:?}: reload on release");
            assert!(!command.check, "{press_binding:?}: check on release");
        }
    }

    #[test]
    fn motion_just_before_the_console_opens_waits_for_it_to_close() {
        for stop in ["console", "focus lost"] {
            let mut game = turning_game(false);
            let clock = GameClock::default();
            let mut renderer = SettingsRenderer::default();
            let level = draw_frame(&mut game, &mut renderer);
            mouse(&mut game, 300.0, 150.0);

            if stop == "console" {
                open_the_console(&mut game, &clock);
            } else {
                let mut ctx = EventContext::new(&clock, None, None);
                game.event(&mut ctx, Event::Window(WindowEvent::Focused(false)));
            }
            for _ in 0..3 {
                let view = draw_frame(&mut game, &mut renderer);

                assert_eq!(view, level, "{stop}: the view turned while stopped");
            }
            let mut ctx = EventContext::new(&clock, None, None);
            match stop {
                "console" => {
                    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
                    assert_eq!(routing, Routing::Closed);
                }
                _ => game.event(&mut ctx, Event::Window(WindowEvent::Focused(true))),
            }
            let resumed = draw_frame(&mut game, &mut renderer);

            assert_ne!(
                resumed, level,
                "{stop}: the waiting motion shows once play resumes"
            );
        }
    }

    #[test]
    fn open_console_freezes_the_view() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut renderer = SettingsRenderer::default();
        let level = draw_frame(&mut game, &mut renderer);
        mouse(&mut game, 300.0, 150.0);
        let shown = draw_frame(&mut game, &mut renderer);
        assert_ne!(shown, level, "the look showed before the console opened");
        let (look_x, look_y) = game.input.pending_look();
        let start = game.sim().player();

        open_the_console(&mut game, &clock);
        let mut open_views = Vec::new();
        for _ in 0..3 {
            // A paused loop asks for the command on every frame.
            game.command();
            mouse(&mut game, 500.0, 500.0);
            open_views.push(draw_frame(&mut game, &mut renderer));
        }
        let mut ctx = EventContext::new(&clock, None, None);
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        assert_eq!(routing, Routing::Closed);
        let resumed = draw_frame(&mut game, &mut renderer);
        tick_once(&mut game);

        assert_eq!(resumed, shown, "the first frame after closing the console");
        for view in open_views {
            assert_eq!(view, shown, "the open console changed the view");
        }
        let landed = game.sim().player();
        assert_eq!(landed.yaw, start.yaw + (-look_x));
        assert_eq!(
            landed.pitch,
            (start.pitch + (-look_y)).clamp(-moho_physics::PITCH_LIMIT, moho_physics::PITCH_LIMIT)
        );
    }

    fn type_into_console(game: &SearchlightGame, line: &str) {
        game.stage.shell().console_mut().submit(line);
    }

    fn console_lines(game: &SearchlightGame) -> Vec<String> {
        game.stage
            .shell()
            .console_mut()
            .output()
            .lines()
            .iter()
            .cloned()
            .collect()
    }

    /// Types `line` and runs one `command()`, returning the god mode it carries.
    fn tgm_tick(game: &mut SearchlightGame, line: &str) -> bool {
        type_into_console(game, line);
        game.command().god_mode
    }

    fn settings_in(dir: &tempfile::TempDir) -> (DebugSettings, std::path::PathBuf) {
        let path = dir.path().join("searchlight.ini");
        (DebugSettings::new(Prefs::default(), path.clone()), path)
    }

    fn saved_god_mode(path: &std::path::Path) -> Option<String> {
        let (saved, _) = Prefs::load_from(path);
        saved.debug_value("god_mode").map(str::to_owned)
    }

    #[test]
    fn tgm_flips_god_mode_each_time() {
        let mut game = game();

        let start = game.command().god_mode;
        let first = tgm_tick(&mut game, "tgm");
        let second = tgm_tick(&mut game, "tgm");
        let third = tgm_tick(&mut game, "tgm");

        assert_eq!([start, first, second, third], [false, true, false, true]);
        assert!(game.god_mode);
    }

    #[test]
    fn bare_tgm_prints_the_value_it_set() {
        let mut game = game();

        type_into_console(&game, "tgm");
        game.command();
        type_into_console(&game, "tgm");
        game.command();

        let lines = console_lines(&game);
        let tail = &lines[lines.len() - 4..];
        assert_eq!(tail, ["> tgm", "God mode: on", "> tgm", "God mode: off"]);
    }

    #[test]
    fn tgm_1_twice_leaves_god_mode_on() {
        let mut game = game();

        let first = tgm_tick(&mut game, "tgm 1");
        let second = tgm_tick(&mut game, "tgm 1");

        assert!(first && second);
        assert!(game.god_mode);
    }

    #[test]
    fn tgm_0_turns_god_mode_off() {
        let mut game = game();
        let on = tgm_tick(&mut game, "tgm 1");

        let off = tgm_tick(&mut game, "tgm 0");

        assert!(on);
        assert!(!off);
        assert!(!game.god_mode);
    }

    #[test]
    fn queued_commands_apply_in_order_within_one_command_call() {
        let mut game = game();
        type_into_console(&game, "tgm 1");
        type_into_console(&game, "tgm");
        type_into_console(&game, "tgm");

        let command = game.command();

        assert!(command.god_mode);
        assert!(game.god_mode);
    }

    #[test]
    fn a_refused_tgm_leaves_god_mode_on() {
        let mut game = game();
        tgm_tick(&mut game, "tgm 1");

        let after_two = tgm_tick(&mut game, "tgm 2");
        let after_on = tgm_tick(&mut game, "tgm on");
        let after_two_args = tgm_tick(&mut game, "tgm 1 0");

        assert!(after_two && after_on && after_two_args);
        assert!(game.god_mode);
    }

    #[test]
    fn the_command_carries_god_mode_every_tick() {
        let mut game = game();
        tgm_tick(&mut game, "tgm 1");

        let later: Vec<bool> = (0..3).map(|_| game.command().god_mode).collect();
        tgm_tick(&mut game, "tgm 0");
        let after_off: Vec<bool> = (0..3).map(|_| game.command().god_mode).collect();

        assert_eq!(later, [true, true, true]);
        assert_eq!(after_off, [false, false, false]);
    }

    fn grade_tick(game: &mut SearchlightGame, line: &str) -> Option<Grade> {
        type_into_console(game, line);
        game.command().forced_grade
    }

    #[test]
    fn a_grade_forced_in_the_console_rides_on_every_command() {
        let mut game = game();
        let before = game.command().forced_grade;

        let forced = grade_tick(&mut game, "grade rookie");
        let later: Vec<Option<Grade>> = (0..3).map(|_| game.command().forced_grade).collect();
        let cleared = grade_tick(&mut game, "grade off");
        let after_off: Vec<Option<Grade>> = (0..3).map(|_| game.command().forced_grade).collect();

        assert_eq!(before, None);
        assert_eq!(forced, Some(Grade::Rookie));
        assert_eq!(later, [Some(Grade::Rookie); 3]);
        assert_eq!(cleared, None);
        assert_eq!(after_off, [None; 3]);
    }

    #[test]
    fn an_unknown_grade_leaves_the_force_unchanged() {
        let mut game = game();
        grade_tick(&mut game, "grade professional");

        let after_legend = grade_tick(&mut game, "grade legend");
        let after_bare = grade_tick(&mut game, "grade");

        assert_eq!(after_legend, Some(Grade::Professional));
        assert_eq!(after_bare, Some(Grade::Professional));
        let lines = console_lines(&game);
        let reply = lines.last().expect("the console replied");
        for grade in Grade::LADDER {
            assert!(reply.contains(grade.name()), "{reply:?}");
        }
    }

    #[test]
    fn god_mode_survives_a_restart() {
        let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        game.mode.sim_mut().kill_player();
        assert!(game.sim().player_body().is_dead());
        tgm_tick(&mut game, "tgm 1");

        let restart = SearchlightCommand {
            restart: true,
            ..game.command()
        };
        tick_with(&mut game, &mut clock, &restart);
        let mut hits = 0;
        for _ in 0..300 {
            let command = game.command();
            tick_with(&mut game, &mut clock, &command);
            hits += game
                .mode
                .drain_feedback()
                .iter()
                .filter(|fb| matches!(fb, Feedback::PlayerHit { .. }))
                .count();
        }

        assert!(hits > 0, "no enemy ever hit the player");
        assert!(!game.sim().player_body().is_dead());
        assert_eq!(
            game.sim().player_body().health(),
            game.sim().player_max_health()
        );
    }

    fn saved_window_mode(path: &std::path::Path) -> Option<moho_core::prefs::WindowMode> {
        // Loading a missing file writes defaults, so look before loading.
        if !path.exists() {
            return None;
        }
        let (saved, _) = Prefs::load_from(path);
        Some(saved.window_mode())
    }

    #[test]
    fn a_saved_borderless_or_fullscreen_mode_starts_borderless_and_windowed_starts_windowed() {
        use moho_core::prefs::WindowMode as Saved;

        let table = [
            (Saved::Windowed, WindowMode::Windowed),
            (Saved::Fullscreen, WindowMode::Borderless),
            (Saved::Borderless, WindowMode::Borderless),
        ];

        for (saved, expected) in table {
            assert_eq!(start_window_mode(saved), expected, "{saved:?}");
        }
    }

    #[test]
    fn a_flip_saves_the_new_mode() {
        use moho_core::prefs::WindowMode as Saved;

        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.window_mode_changed(&mut ctx, WindowMode::Borderless);
        let borderless = saved_window_mode(&path);
        game.window_mode_changed(&mut ctx, WindowMode::Windowed);
        let windowed = saved_window_mode(&path);

        assert_eq!(borderless, Some(Saved::Borderless));
        assert_eq!(windowed, Some(Saved::Windowed));
    }

    #[test]
    fn a_requested_mode_is_not_saved_twice_or_looped() {
        use moho_core::prefs::WindowMode as Saved;

        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.window_mode_changed(&mut ctx, WindowMode::Borderless);
        assert_eq!(saved_window_mode(&path), Some(Saved::Borderless));
        std::fs::remove_file(&path).unwrap();

        game.window_mode_changed(&mut ctx, WindowMode::Borderless);

        assert_eq!(saved_window_mode(&path), None, "saved a mode already saved");
        assert_eq!(ctx.requested_window_mode(), None, "asked for a mode again");
    }

    #[test]
    fn a_saved_god_mode_starts_the_game_in_god_mode() {
        let dir = tempfile::tempdir().unwrap();
        let (mut settings, path) = settings_in(&dir);
        settings.set_god_mode(true).unwrap();
        let mut game = game().with_debug_settings(settings);

        let command = game.command();

        assert!(command.god_mode);
        assert!(game.god_mode);
        assert_eq!(saved_god_mode(&path).as_deref(), Some("1"));
    }

    #[test]
    fn a_saved_simple_starts_the_game_in_simple() {
        let dir = tempfile::tempdir().unwrap();
        let (mut settings, _path) = settings_in(&dir);
        settings.set_simple(true).unwrap();
        let mut game = game().with_debug_settings(settings);

        let command = game.command();

        assert!(command.simple);
    }

    #[test]
    fn a_gravity_scale_set_in_one_session_is_not_restored_by_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut first = game().with_debug_settings(settings);
        type_into_console(&first, "round_gravity 30");
        type_into_console(&first, "simple 1");
        let set = first.command();
        let (saved, _) = Prefs::load_from(&path);
        let mut second = game().with_debug_settings(DebugSettings::new(saved, path));

        let restarted = second.command();

        assert_eq!(set.round_gravity, GravityScale::new(30.0).unwrap());
        assert!(restarted.simple, "the saved file was not read");
        assert_eq!(restarted.round_gravity, GravityScale::new(1.0).unwrap());
    }

    #[test]
    fn the_simple_command_saves_the_setting_and_bare_simple_prints_the_new_state() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);
        let saved = |path: &std::path::Path| {
            let (saved, _) = Prefs::load_from(path);
            saved.debug_value("simple").map(str::to_owned)
        };

        type_into_console(&game, "simple");
        let toggled_on = game.command().simple;
        let on = saved(&path);
        type_into_console(&game, "simple 0");
        let set_off = game.command().simple;
        let off = saved(&path);

        assert!(toggled_on);
        assert_eq!(on.as_deref(), Some("1"));
        assert!(!set_off);
        assert_eq!(off.as_deref(), Some("0"));
        let lines = console_lines(&game);
        assert!(lines.contains(&"Simple: on".to_owned()), "{lines:?}");
    }

    #[test]
    fn the_gravity_scale_starts_at_1_and_both_levels_survive_a_restart() {
        let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let at_launch = game.command();
        type_into_console(&game, "round_gravity 30");
        type_into_console(&game, "simple 1");
        let set = game.command();
        game.mode.sim_mut().kill_player();
        assert!(game.sim().player_body().is_dead());

        let restart = SearchlightCommand {
            restart: true,
            ..game.command()
        };
        tick_with(&mut game, &mut clock, &restart);
        let after = game.command();

        assert!(!at_launch.simple);
        assert_eq!(at_launch.round_gravity, GravityScale::new(1.0).unwrap());
        assert!(set.simple);
        assert_eq!(set.round_gravity, GravityScale::new(30.0).unwrap());
        assert!(!game.sim().player_body().is_dead());
        assert!(after.simple);
        assert_eq!(after.round_gravity, GravityScale::new(30.0).unwrap());
    }

    #[test]
    fn tgm_saves_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);

        tgm_tick(&mut game, "tgm 1");
        let on = saved_god_mode(&path);
        tgm_tick(&mut game, "tgm");
        let off = saved_god_mode(&path);

        assert_eq!(on.as_deref(), Some("1"));
        assert_eq!(off.as_deref(), Some("0"));
    }

    #[test]
    fn a_tgm_that_changes_nothing_does_not_save() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);

        tgm_tick(&mut game, "tgm 0");
        tgm_tick(&mut game, "tgm 2");

        assert!(!path.exists());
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

    use crate::menu::MenuAction;
    use moho_input::key::MouseButton;
    use moho_ui_shell::{MenuEvent, MenuItem};

    const FRAME: Duration = Duration::from_micros(16_667);

    fn menu_game() -> SearchlightGame {
        game_with_a_moving_enemy().with_main_menu()
    }

    /// A menu game whose look is set up so mouse motion would turn the view.
    fn turning_menu_game() -> SearchlightGame {
        let mut game = menu_game();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        game
    }

    fn press_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
        for &key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
    }

    /// The action of the focused row of the top menu screen, read by pressing Enter on the shell
    /// directly so the game never answers it; `None` when no screen is open.
    fn focused(game: &SearchlightGame) -> Option<MenuAction> {
        let mut shell = game.stage.shell();
        shell.route(Input::Key(Key::Enter), true, false);
        shell
            .menu_mut()
            .take_events()
            .into_iter()
            .find_map(|event| match event {
                MenuEvent::Chosen(action) => Some(action),
                MenuEvent::SettingsApplied(_)
                | MenuEvent::GameSettingsApplied(_)
                | MenuEvent::Captured { .. }
                | MenuEvent::DetailsToggled { .. }
                | MenuEvent::Picked { .. }
                | MenuEvent::ModeChosen { .. }
                | MenuEvent::BarChosen { .. }
                | MenuEvent::Cleared { .. } => None,
                MenuEvent::MoveRequested { .. } => None,
                MenuEvent::ActionPicked { .. } => None,
            })
    }

    /// The labels of the top menu screen's rows.
    fn labels(game: &SearchlightGame) -> Vec<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, .. } => Some(label.clone()),
                MenuItem::Setting(_)
                | MenuItem::Apply
                | MenuItem::Control { .. }
                | MenuItem::Details { .. }
                | MenuItem::GameSlider(_)
                | MenuItem::GameChoice(_) => None,
            })
            .collect()
    }

    /// The title of the top menu screen.
    fn title(game: &SearchlightGame) -> Option<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.title.clone()
    }

    /// Where row `row` of the top menu screen is drawn, in physical pixels; the test window is
    /// 1280 by 720 at scale 1.
    fn row_point(game: &SearchlightGame, row: usize) -> [f64; 2] {
        let rows = labels(game).len();
        assert!(row < rows, "no menu row {row} among {rows}");
        [640.0, 360.0 + (row as f64 - (rows - 1) as f64 / 2.0) * 56.0]
    }

    fn move_cursor(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
        game.event(
            ctx,
            Event::Window(WindowEvent::CursorMoved {
                device_id: winit::event::DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(at[0], at[1]),
            }),
        );
    }

    fn click_at(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
        let left = Input::Mouse(MouseButton::Left);
        move_cursor(game, ctx, at);
        game.route_input(ctx, left, true, false);
        game.route_input(ctx, left, false, false);
    }

    fn motion() -> Event {
        Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) })
    }

    /// Runs `frames` frames of the headless loop and returns the enemy's pose afterwards.
    fn run_frames(
        game: &mut SearchlightGame,
        headless: &mut HeadlessLoop<SearchlightGame>,
        frames: u32,
    ) -> Option<CharacterState> {
        for _ in 0..frames {
            headless.advance(game, FRAME);
        }
        game.sim().enemy_state(0)
    }

    #[test]
    fn a_game_with_a_main_menu_asks_the_loop_to_pause_and_runs_no_ticks() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        let (enemy, player, next_tick) = (
            game.sim().enemy_state(0),
            game.sim().player(),
            headless.next_tick(),
        );

        game.event(&mut ctx, motion());
        let after = run_frames(&mut game, &mut headless, 120);

        assert_eq!(game.screen, Screen::MainMenu);
        assert_eq!(ctx.requested_paused(), Some(true));
        assert!(headless.paused());
        assert_eq!(headless.next_tick(), next_tick);
        assert_eq!(after, enemy);
        assert_eq!(game.sim().player(), player);
        assert!(!game.stage.cursor_captured);
    }

    #[test]
    fn a_game_built_with_new_still_starts_in_play() {
        let mut game = game_with_a_moving_enemy();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        let enemy = game.sim().enemy_state(0);

        game.event(&mut ctx, motion());
        let after = run_frames(&mut game, &mut headless, 30);

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(ctx.requested_paused(), Some(false));
        assert!(!headless.paused());
        assert_ne!(after, enemy);
    }

    #[test]
    fn play_starts_the_arena_and_captures_the_cursor() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        let enemy = game.sim().enemy_state(0);

        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        game.event(&mut ctx, motion());
        let after = run_frames(&mut game, &mut headless, 30);

        assert_eq!(game.screen, Screen::Playing);
        assert!(game.stage.cursor_captured);
        assert_eq!(ctx.requested_paused(), Some(false));
        assert!(!headless.paused());
        assert_ne!(after, enemy, "the arena runs once Play is chosen");
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn play_from_the_menu_is_a_fresh_first_wave() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        let standing = game.sim().enemy_state(0);
        let on_the_menu = run_frames(&mut game, &mut headless, 60);

        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        game.event(&mut ctx, motion());

        assert_eq!(on_the_menu, standing, "no tick ran before Play");
        assert_eq!(game.screen, Screen::Playing);
        assert!(game.stage.cursor_captured);
        assert_eq!(
            game.sim().enemy_state(0),
            standing,
            "Play ticks nothing itself"
        );
        assert_eq!((game.mode.wave(), game.mode.score()), (1, 0));
        assert!(!game.sim().player_body().is_dead());
        assert_eq!(
            game.sim().player_body().health(),
            game.sim().player_max_health()
        );
        assert_eq!(game.sim().enemies_alive(), 1);
    }

    #[test]
    fn quit_on_the_main_menu_requests_exit() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        press_keys(
            &mut game,
            &mut ctx,
            &[Key::ArrowDown, Key::ArrowDown, Key::Enter],
        );

        assert_eq!(focused(&game), Some(MenuAction::Quit));
        assert!(ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
    }

    #[test]
    fn the_arrow_keys_and_enter_choose_play() {
        let sequences: [&[Key]; 3] = [
            &[Key::Enter],
            &[Key::ArrowDown, Key::ArrowUp, Key::Enter],
            &[Key::ArrowDown, Key::ArrowDown, Key::ArrowDown, Key::Enter],
        ];

        for keys in sequences {
            let mut game = menu_game();
            let clock = GameClock::default();
            let mut ctx = EventContext::new(&clock, None, None);

            press_keys(&mut game, &mut ctx, keys);

            assert_eq!(game.screen, Screen::Playing, "{keys:?}");
            assert!(game.stage.cursor_captured, "{keys:?}");
            assert!(!ctx.exit_requested(), "{keys:?}");
        }
    }

    #[test]
    fn a_click_on_play_starts_the_arena() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        press_keys(&mut game, &mut ctx, &[Key::ArrowUp]);
        assert_eq!(focused(&game), Some(MenuAction::Quit));

        click_at(&mut game, &mut ctx, [0.0, 0.0]);
        let after_a_miss = (game.screen, ctx.exit_requested());
        let play = row_point(&game, 0);
        click_at(&mut game, &mut ctx, play);
        let command = game.command();

        assert_eq!(after_a_miss, (Screen::MainMenu, false));
        assert_eq!(game.screen, Screen::Playing);
        assert!(game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
        assert!(!command.fire, "the click that chose Play did not fire");
    }

    #[test]
    fn a_click_acts_on_the_item_the_cursor_last_moved_over() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let quit = row_point(&game, 2);

        click_at(&mut game, &mut ctx, quit);

        assert!(ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
    }

    #[test]
    fn movement_look_and_fire_do_not_reach_the_sim_at_the_main_menu() {
        let mut game = turning_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));

        move_cursor(&mut game, &mut ctx, [0.0, 0.0]);
        for input in [
            Input::Key(Key::W),
            Input::Key(Key::Space),
            Input::Key(Key::R),
            Input::Mouse(MouseButton::Left),
        ] {
            game.route_input(&mut ctx, input, true, false);
        }
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion {
                delta: (40.0, 30.0),
            }),
        );
        let command = game.command();

        assert_eq!(game.screen, Screen::MainMenu);
        assert_eq!(command.movement.forward, 0.0);
        assert!(!command.movement.jump);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert!(!command.fire);
        assert!(!command.reload);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn the_action_map_sees_no_input_while_the_main_menu_shows() {
        use moho_input::Action;
        use winit::event::DeviceId;

        let mut game = turning_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));

        for input in [
            Input::Key(Key::W),
            Input::Key(Key::Space),
            Input::Key(Key::R),
            Input::Mouse(MouseButton::Left),
        ] {
            game.route_input(&mut ctx, input, true, false);
        }
        game.event(
            &mut ctx,
            Event::Window(WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(12.0, 34.0),
            }),
        );
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion {
                delta: (40.0, 30.0),
            }),
        );
        game.input.sample_frame(Duration::from_millis(16));
        let frame = game.input.end_tick();

        assert_eq!(game.screen, Screen::MainMenu);
        for &action in SearchlightAction::ALL {
            assert!(!frame.held(action), "{action:?} held");
            assert!(!frame.pressed(action), "{action:?} pressed");
            assert!(!frame.released(action), "{action:?} released");
        }
        assert_eq!(frame.look(), (0.0, 0.0));
        assert_eq!(frame.pointer(), None);
        assert_eq!(frame.press_pointer(), None);
    }

    #[test]
    fn escape_at_the_main_menu_does_nothing() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        let routing = game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        game.route_input(&mut ctx, Input::Key(Key::Escape), false, false);

        assert_eq!(routing, Routing::Menu);
        assert!(!ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
        assert_eq!(focused(&game), Some(MenuAction::Play));
        assert!(!game.stage.cursor_captured);
    }

    #[test]
    fn settings_on_the_main_menu_changes_nothing() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let (player, enemy, wave, score) = (
            game.sim().player(),
            game.sim().enemy_state(0),
            game.mode.wave(),
            game.mode.score(),
        );

        press_keys(&mut game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
        let settings_title = title(&game);
        // Back is the last of the categories' seven rows, which all fit at 720 points.
        press_keys(&mut game, &mut ctx, &[Key::ArrowUp]);
        let back = [640.0, 528.0];
        click_at(&mut game, &mut ctx, back);
        game.event(&mut ctx, motion());

        assert_eq!(settings_title.as_deref(), Some("Settings"));
        assert_eq!(title(&game), None, "Back shows the main menu again");
        assert_eq!(focused(&game), Some(MenuAction::Settings));
        assert_eq!(game.screen, Screen::MainMenu);
        assert!(!ctx.exit_requested());
        assert!(!game.stage.cursor_captured);
        assert_eq!(ctx.requested_paused(), Some(true));
        assert_eq!(game.sim().player(), player);
        assert_eq!(game.sim().enemy_state(0), enemy);
        assert_eq!((game.mode.wave(), game.mode.score()), (wave, score));
    }

    #[test]
    fn a_repeated_enter_on_the_main_menu_chooses_nothing() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        press_keys(&mut game, &mut ctx, &[Key::ArrowUp]);
        assert_eq!(focused(&game), Some(MenuAction::Quit));

        game.route_input(&mut ctx, Input::Key(Key::Enter), true, true);

        assert!(!ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
    }

    #[test]
    fn a_repeated_left_button_press_over_an_item_chooses_nothing() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let quit = row_point(&game, 2);
        move_cursor(&mut game, &mut ctx, quit);

        game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), true, true);

        assert!(!ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
        assert!(!game.stage.cursor_captured);
    }

    #[test]
    fn a_repeated_arrow_key_still_moves_the_selection() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.route_input(&mut ctx, Input::Key(Key::ArrowDown), true, true);

        assert_eq!(focused(&game), Some(MenuAction::Settings));
    }

    #[test]
    fn moving_the_cursor_during_play_opens_and_selects_no_menu_item() {
        let mut game = game_with_a_moving_enemy();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        move_cursor(&mut game, &mut ctx, [640.0, 360.0 + 56.0]);

        assert_eq!(game.screen, Screen::Playing);
        assert!(!game.stage.shell().menu_mut().is_open());
    }

    #[test]
    fn moving_the_cursor_over_a_menu_item_selects_it() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let quit = row_point(&game, 2);

        move_cursor(&mut game, &mut ctx, quit);

        assert_eq!(focused(&game), Some(MenuAction::Quit));
    }

    #[test]
    fn only_a_game_that_opens_in_play_captures_the_cursor_on_start() {
        assert!(game_with_a_moving_enemy().captures_cursor_on_start());
        assert!(!menu_game().captures_cursor_on_start());
    }

    #[test]
    fn a_key_held_into_play_does_not_stick_after_play() {
        let mut game = turning_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        game.input.key(Key::W, true);
        game.input.mouse_button(MouseButton::Left, true);
        game.input.mouse_motion(400.0, 300.0);

        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let command = game.command();
        game.route_input(&mut ctx, Input::Key(Key::W), false, false);
        let after_release = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(command.movement.forward, 0.0);
        assert!(!command.fire);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert_eq!(after_release.movement.forward, 0.0);
    }

    fn playing_game() -> SearchlightGame {
        let mut game = game_with_a_moving_enemy();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        game.stage.capture_cursor();
        game
    }

    fn pause(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_keys(game, ctx, &[Key::Escape]);
        assert_eq!(game.screen, Screen::Paused, "Escape did not pause");
    }

    /// Everything a pause must leave as it found it.
    fn world_of(game: &SearchlightGame) -> (CharacterState, Option<CharacterState>, u32, u32, u32) {
        (
            game.sim().player(),
            game.sim().enemy_state(0),
            game.mode.wave(),
            game.mode.score(),
            game.sim().rifle().magazine().unwrap().rounds(),
        )
    }

    #[test]
    fn resuming_by_the_menu_item_or_escape_restores_play_and_recaptures_the_cursor() {
        let ways: [&[Key]; 2] = [&[Key::Enter], &[Key::Escape]];

        for way in ways {
            let mut game = playing_game();
            let clock = GameClock::default();
            let mut ctx = EventContext::new(&clock, None, None);
            pause(&mut game, &mut ctx);
            assert!(!game.stage.cursor_captured, "{way:?}");

            press_keys(&mut game, &mut ctx, way);
            game.event(&mut ctx, motion());

            assert_eq!(game.screen, Screen::Playing, "{way:?}");
            assert!(game.stage.cursor_captured, "{way:?}");
            assert_eq!(ctx.requested_paused(), Some(false), "{way:?}");
            assert!(!ctx.exit_requested(), "{way:?}");
        }
    }

    #[test]
    fn the_world_is_unchanged_across_a_pause_and_resume() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.step(&mut game, 10);
        let before = world_of(&game);
        let health = game.sim().player_body().health();

        pause(&mut game, &mut ctx);
        headless.advance(&mut game, Duration::ZERO);
        game.event(&mut ctx, motion());
        run_frames(&mut game, &mut headless, 10);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(world_of(&game), before);
        assert_eq!(game.sim().player_body().health(), health);
    }

    #[test]
    fn thirty_seconds_while_paused_run_no_tick() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.step(&mut game, 1);
        pause(&mut game, &mut ctx);
        headless.advance(&mut game, Duration::ZERO);
        let (world, next_tick) = (world_of(&game), headless.next_tick());

        for _ in 0..1800 {
            headless.advance(&mut game, Duration::from_secs(1) / 60);
        }

        assert!(headless.paused());
        assert_eq!(headless.next_tick(), next_tick);
        assert_eq!(world_of(&game), world);
    }

    #[test]
    fn movement_look_and_fire_while_paused_change_nothing() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);

        move_cursor(&mut game, &mut ctx, [0.0, 0.0]);
        for input in [
            Input::Key(Key::W),
            Input::Key(Key::Space),
            Input::Key(Key::R),
            Input::Mouse(MouseButton::Left),
        ] {
            game.route_input(&mut ctx, input, true, false);
        }
        mouse(&mut game, 40.0, 30.0);
        let frame = game.input_mut().end_tick();
        let command = game.command();

        assert_eq!(game.screen, Screen::Paused);
        for action in [
            SearchlightAction::MoveForward,
            SearchlightAction::Jump,
            SearchlightAction::Reload,
            SearchlightAction::Fire,
        ] {
            assert!(!frame.held(action), "{action:?} held while paused");
            assert!(!frame.pressed(action), "{action:?} pressed while paused");
        }
        assert_eq!(command.movement.forward, 0.0);
        assert!(!command.movement.jump);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert!(!command.fire);
        assert!(!command.reload);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn a_key_held_at_the_pause_does_not_move_the_player_after_resume() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), true, false);
        assert_eq!(game.command().movement.forward, 1.0);

        pause(&mut game, &mut ctx);
        game.route_input(&mut ctx, Input::Key(Key::W), false, false);
        game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), false, false);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let resumed = game.command();
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        let pressed_again = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(resumed.movement.forward, 0.0);
        assert!(!resumed.fire);
        assert_eq!(pressed_again.movement.forward, 1.0);
    }

    #[test]
    fn a_key_still_held_at_the_resume_does_not_stick() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);

        pause(&mut game, &mut ctx);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let resumed = game.command();
        game.route_input(&mut ctx, Input::Key(Key::W), false, false);
        let after_release = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(resumed.movement.forward, 0.0);
        assert_eq!(after_release.movement.forward, 0.0);
    }

    #[test]
    fn mouse_motion_while_paused_does_not_turn_the_resumed_view() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);

        mouse(&mut game, 400.0, 300.0);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let command = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
    }

    #[test]
    fn quit_on_the_pause_menu_requests_exit() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert!(!ctx.exit_requested());

        press_keys(
            &mut game,
            &mut ctx,
            &[Key::ArrowDown, Key::ArrowDown, Key::Enter],
        );

        assert_eq!(focused(&game), Some(MenuAction::Quit));
        assert!(ctx.exit_requested());
        assert_eq!(game.screen, Screen::Paused);
    }

    #[test]
    fn settings_on_the_pause_menu_changes_nothing_and_stays_paused() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        let world = world_of(&game);

        press_keys(&mut game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
        game.event(&mut ctx, motion());

        assert_eq!(title(&game).as_deref(), Some("Settings"));
        assert_eq!(game.screen, Screen::Paused);
        assert!(!ctx.exit_requested());
        assert!(!game.stage.cursor_captured);
        assert_eq!(ctx.requested_paused(), Some(true));
        assert_eq!(world_of(&game), world);
    }

    #[test]
    fn escape_while_dead_pauses_and_restart_works_only_after_resume() {
        let (mut game, clock) = game_with_a_player_dead_away_from_the_spawn();
        let mut ctx = EventContext::new(&clock, None, None);

        pause(&mut game, &mut ctx);
        let enter = Input::Key(Key::Enter);
        game.route_input(&mut ctx, enter, true, false);
        game.route_input(&mut ctx, enter, false, false);
        let after_resume = game.command();
        game.route_input(&mut ctx, Input::Key(Key::F8), true, false);
        let restart = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert!(
            !after_resume.restart,
            "the Enter that resumed also restarted"
        );
        assert!(restart.restart, "F8 restarts once playing again");
        assert!(!ctx.exit_requested());
    }

    fn head_bob_level(percent: i32) -> HeadBobLevel {
        HeadBobLevel::new(percent).expect("a percentage on the grid")
    }

    /// The flat arena with no enemies, on its main menu, so no enemy walks into the player.
    fn quiet_menu_game() -> SearchlightGame {
        game().with_main_menu()
    }

    /// A game on the flat arena at `percent` head bob, standing at the origin facing +Z.
    fn bobbing_game(percent: i32) -> SearchlightGame {
        let mut game = game();
        game.head_bob = head_bob_level(percent);
        game
    }

    fn walk_command() -> SearchlightCommand {
        SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        }
    }

    /// Lets the player fall onto the floor and stand still.
    fn settle(game: &mut SearchlightGame, clock: &mut GameClock) {
        for _ in 0..90 {
            tick_with(game, clock, &SearchlightCommand::default());
        }
        assert!(game.sim().player().grounded, "{:?}", game.sim().player());
    }

    fn eye_of(view: Mat4) -> Vec3 {
        view.inverse().w_axis.truncate()
    }

    /// Draws a frame at `ALPHA` and returns how far its eye is from the unbobbed eye: the sim's
    /// player blended between the last two ticks, with no lean on these games.
    fn bob_of(game: &mut SearchlightGame, renderer: &mut SettingsRenderer) -> f32 {
        let drawn = eye_of(draw_frame(game, renderer));
        let unbobbed = eye_of(expected_view(game));
        drawn.distance(unbobbed)
    }

    fn horizontal_speed(player: &CharacterState) -> f32 {
        Vec3::new(player.velocity.x, 0.0, player.velocity.z).length()
    }

    #[test]
    fn walking_at_full_head_bob_moves_the_drawn_eye_over_a_step_cycle() {
        let mut game = bobbing_game(100);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);

        let mut most = 0.0_f32;
        for _ in 0..120 {
            tick_with(&mut game, &mut clock, &walk_command());
            most = most.max(bob_of(&mut game, &mut renderer));
        }

        let player = game.sim().player();
        assert!(
            player.grounded && horizontal_speed(&player) > 3.0,
            "the player is walking: {player:?}"
        );
        assert!(most > 0.01, "the eye never left the unbobbed eye: {most} m");
        assert!(most < 0.1, "the bob is {most} m, far from a footstep");
    }

    #[test]
    fn a_dead_player_draws_the_unbobbed_eye_even_after_walking_when_killed() {
        let mut game = bobbing_game(100);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);
        for _ in 0..40 {
            tick_with(&mut game, &mut clock, &walk_command());
        }
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &walk_command());
        assert!(game.sim().player_body().is_dead());

        let mut most = 0.0_f32;
        for _ in 0..60 {
            tick_with(&mut game, &mut clock, &walk_command());
            most = most.max(bob_of(&mut game, &mut renderer));
        }

        assert!(most < 1e-4, "the dead view bobbed {most} m");
    }

    #[test]
    fn a_jumping_player_draws_the_unbobbed_eye_while_airborne() {
        let mut game = bobbing_game(100);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);
        for _ in 0..40 {
            tick_with(&mut game, &mut clock, &walk_command());
        }
        let jump = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                jump: true,
                ..walk_command().movement
            },
            ..SearchlightCommand::default()
        };

        let (mut judged, mut most, mut slowest) = (0, 0.0_f32, f32::MAX);
        let mut airborne_before = false;
        for tick in 0..120 {
            let command = if tick == 0 { jump } else { walk_command() };
            tick_with(&mut game, &mut clock, &command);
            let player = game.sim().player();
            let airborne = !player.grounded;
            let bob = bob_of(&mut game, &mut renderer);
            // The first airborne frame still blends from the last footstep, and the landing
            // frame blends toward the next; only frames between two airborne ticks are pure.
            if airborne && airborne_before {
                judged += 1;
                most = most.max(bob);
                slowest = slowest.min(horizontal_speed(&player));
            }
            airborne_before = airborne;
        }

        assert!(judged > 20, "the jump only had {judged} airborne frames");
        assert!(
            slowest > 3.0,
            "the jumper slowed to {slowest} m/s in the air"
        );
        assert!(most < 1e-4, "the airborne eye bobbed {most} m");
    }

    /// Opens Settings from the main menu, whose Settings row is its second.
    fn open_settings(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_keys(game, ctx, &[Key::ArrowDown, Key::Enter]);
        assert_eq!(title(game).as_deref(), Some("Settings"));
    }

    /// Focuses the first row of the top screen that `wanted` picks, scrolling it into view.
    fn focus_row(
        game: &SearchlightGame,
        what: &str,
        wanted: impl Fn(&MenuItem<MenuAction>) -> bool,
    ) {
        const SIZE: [f32; 2] = [1280.0, 720.0];
        let mut shell = game.stage.shell();
        let menu = shell.menu_mut();
        let screen = menu.top().expect("a menu screen is open");
        let row = screen
            .items
            .iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("the screen lists no {what} row"));
        let first = moho_ui_shell::menu::layout(screen, SIZE)[0];
        let centre = [
            (first.min[0] + first.max[0]) / 2.0,
            (first.min[1] + first.max[1]) / 2.0,
        ];
        menu.scroll(-1000.0);
        menu.hover(centre, SIZE);
        for _ in 0..row {
            menu.on_key(Input::Key(Key::ArrowDown), true, false);
        }
    }

    fn focus_head_bob_slider(game: &SearchlightGame) {
        focus_row(
            game,
            "Head bob",
            |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == HeadBobLevel::KEY),
        );
    }

    fn focus_apply(game: &SearchlightGame) {
        focus_row(game, "Apply", |item| matches!(item, MenuItem::Apply));
    }

    fn focus_back(game: &SearchlightGame) {
        focus_row(
            game,
            "Back",
            |item| matches!(item, MenuItem::Button { label, .. } if label == "Back"),
        );
    }

    /// The value the Head bob slider on the top screen starts from, `None` without that row.
    fn head_bob_on_the_settings_screen(game: &SearchlightGame) -> Option<i32> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.items.iter().find_map(|item| match item {
            MenuItem::GameSlider(slider) if slider.key == HeadBobLevel::KEY => Some(slider.value),
            _ => None,
        })
    }

    /// A game started fresh on its main menu from the prefs file at `path`.
    fn relaunched(path: &Path) -> SearchlightGame {
        let (prefs, warnings) = Prefs::load_from(path);
        assert_eq!(warnings, vec![]);
        quiet_menu_game().with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
    }

    #[test]
    fn head_bob_slider_at_zero_applied_keeps_the_walking_view_still() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Game");
        focus_head_bob_slider(&game);
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 10]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        game.enter_play();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);

        let mut most = 0.0_f32;
        for _ in 0..120 {
            tick_with(&mut game, &mut clock, &walk_command());
            most = most.max(bob_of(&mut game, &mut renderer));
        }

        assert_eq!(game.head_bob, head_bob_level(0));
        assert!(horizontal_speed(&game.sim().player()) > 3.0, "walking");
        assert!(most < 1e-4, "the view bobbed {most} m at 0 %");
    }

    #[test]
    fn a_load_time_set_on_the_page_reaches_the_next_command() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Game");
        focus_row(
            &game,
            "Load time per round",
            |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == crate::load_time::LoadTime::KEY),
        );

        // The slider starts at 750 ms and steps by 50, so 15 steps right reach 1500 ms.
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight; 15]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        game.enter_play();
        let command = game.command();

        // 1500 ms at 60 ticks a second.
        assert_eq!(command.load_ticks, Some(90));
    }

    #[test]
    fn a_saved_load_time_is_on_the_first_command_without_opening_the_settings_page() {
        let dir = tempfile::tempdir().unwrap();
        let (mut settings, path) = settings_in(&dir);
        settings
            .set_load_time(crate::load_time::LoadTime::clamped(500))
            .unwrap();
        let mut game = relaunched(&path);
        game.enter_play();

        let command = game.command();

        // 500 ms at 60 ticks a second.
        assert_eq!(command.load_ticks, Some(30));
    }

    /// A game with a dummy 20 m down the +Z range, at `percent` head bob.
    fn range_game(percent: i32) -> SearchlightGame {
        let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
        arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 20.0)];
        let mode = ArenaMode::without_waves(
            Arc::new(arena),
            test_config(rifle_from(mag(30, 30)), vec![]),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        game.head_bob = head_bob_level(percent);
        game
    }

    /// Every hit of a walk toward the dummy that fires every sixth tick, with the tick it
    /// landed on, and the most the drawn eye left the unbobbed eye.
    fn walk_and_fire(percent: i32) -> (Vec<(usize, Feedback)>, f32) {
        let mut game = range_game(percent);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);
        game.mode.drain_feedback();

        let mut hits = Vec::new();
        let mut most = 0.0_f32;
        for tick in 0..90 {
            let command = SearchlightCommand {
                fire: tick % 6 == 0,
                simple: true,
                ..walk_command()
            };
            tick_with(&mut game, &mut clock, &command);
            hits.extend(
                game.mode
                    .drain_feedback()
                    .into_iter()
                    .filter(|feedback| matches!(feedback, Feedback::Hit { .. }))
                    .map(|feedback| (tick, feedback)),
            );
            most = most.max(bob_of(&mut game, &mut renderer));
        }
        (hits, most)
    }

    #[test]
    fn shots_and_hits_match_at_zero_and_full_head_bob() {
        let (still_hits, still_bob) = walk_and_fire(0);
        let (bobbing_hits, bobbing_bob) = walk_and_fire(100);

        assert!(!bobbing_hits.is_empty(), "no shot ever hit the dummy");
        assert_eq!(still_hits, bobbing_hits);
        assert!(still_bob < 1e-4, "the view bobbed {still_bob} m at 0 %");
        assert!(bobbing_bob > 0.01, "the view never bobbed at 100 %");
    }

    #[test]
    fn bob_moves_only_the_drawn_eye_never_the_view_direction() {
        let mut game = turning_game(false);
        game.head_bob = head_bob_level(100);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);

        let (mut turned, mut off_course, mut bobbed) = (0.0_f32, 0.0_f32, 0.0_f32);
        for _ in 0..120 {
            tick_with(&mut game, &mut clock, &walk_command());
            mouse(&mut game, 5.0, 2.0);
            let drawn = draw_frame(&mut game, &mut renderer);
            let unbobbed = expected_view(&game);
            turned = turned.max(forward_of(drawn).distance(Vec3::Z));
            off_course = off_course.max(forward_of(drawn).distance(forward_of(unbobbed)));
            bobbed = bobbed.max(eye_of(drawn).distance(eye_of(unbobbed)));
        }

        assert!(turned > 0.01, "the view never turned");
        assert!(bobbed > 0.01, "the eye never bobbed");
        assert!(off_course < 1e-4, "the bob turned the view by {off_course}");
    }

    #[test]
    fn head_bob_set_from_the_console_loads_after_a_relaunch_and_shows_in_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        type_into_console(&game, "head_bob 25");
        game.command();

        let mut relaunched = relaunched(&path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut relaunched, &mut ctx);
        choose_page(&mut relaunched, &mut ctx, "Game");

        assert_eq!(relaunched.head_bob, head_bob_level(25));
        assert_eq!(head_bob_on_the_settings_screen(&relaunched), Some(25));
    }

    #[test]
    fn head_bob_applied_from_settings_loads_after_a_relaunch_and_shows_in_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Game");
        focus_head_bob_slider(&game);
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 5]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        let mut relaunched = relaunched(&path);
        open_settings(&mut relaunched, &mut ctx);
        choose_page(&mut relaunched, &mut ctx, "Game");

        assert_eq!(game.head_bob, head_bob_level(25));
        assert_eq!(relaunched.head_bob, head_bob_level(25));
        assert_eq!(head_bob_on_the_settings_screen(&relaunched), Some(25));
    }

    #[test]
    fn back_after_moving_the_head_bob_slider_keeps_the_saved_value_and_reopens_at_it() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Game");
        focus_head_bob_slider(&game);
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 10]);

        focus_back(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        focus_back(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let after_back = (title(&game), game.head_bob);
        let saved_by_back = path.exists();
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        choose_page(&mut game, &mut ctx, "Game");
        let reopened = head_bob_on_the_settings_screen(&game);

        assert_eq!(after_back, (None, head_bob_level(50)));
        assert!(!saved_by_back, "Back saved the discarded change");
        assert_eq!(reopened, Some(50));
    }

    #[test]
    fn a_head_bob_set_from_the_console_shows_on_the_slider() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        type_into_console(&game, "head_bob 30");
        game.command();
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Game");

        assert_eq!(game.head_bob, head_bob_level(30));
        assert_eq!(head_bob_on_the_settings_screen(&game), Some(30));
    }

    #[test]
    fn a_refused_head_bob_keeps_the_previous_value() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);
        type_into_console(&game, "head_bob 25");
        game.command();

        for line in ["head_bob 150", "head_bob 23", "head_bob x", "head_bob 5 10"] {
            type_into_console(&game, line);
            game.command();

            let lines = console_lines(&game);
            assert_eq!(
                lines.last().map(String::as_str),
                Some("Usage: head_bob [percent] (0 to 100, steps of 5)"),
                "{line}"
            );
            assert_eq!(game.head_bob, head_bob_level(25), "{line}");
        }

        let (saved, _) = Prefs::load_from(&path);
        assert_eq!(saved.game_value("head_bob"), Some("25"));
    }

    #[test]
    fn bare_head_bob_prints_the_current_percent() {
        let mut game = game();

        type_into_console(&game, "head_bob");
        game.command();
        type_into_console(&game, "head_bob 25");
        game.command();
        type_into_console(&game, "head_bob");
        game.command();

        let lines = console_lines(&game);
        assert_eq!(
            lines[lines.len() - 6..],
            [
                "> head_bob",
                "Head bob: 50 %",
                "> head_bob 25",
                "Head bob: 25 %",
                "> head_bob",
                "Head bob: 25 %"
            ]
        );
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
    fn game_settings_applied_without_head_bob_leaves_it_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        type_into_console(&game, "head_bob 25");
        game.command();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.stage
            .shell()
            .menu_mut()
            .push(moho_ui_shell::MenuScreen {
                title: Some("Other".to_owned()),
                items: vec![
                    MenuItem::GameSlider(moho_ui_shell::GameSlider {
                        key: "sway".to_owned(),
                        label: "Sway".to_owned(),
                        min: 0,
                        max: 100,
                        step: 5,
                        unit: "%".to_owned(),
                        value: 20,
                    }),
                    MenuItem::Apply,
                ],
                back: None,
                settings: None,
                bar: Vec::new(),
            });

        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        assert_eq!(game.head_bob, head_bob_level(25));
        let (saved, _) = Prefs::load_from(&path);
        assert_eq!(saved.game_value("head_bob"), Some("25"));
    }

    /// Opens the Settings page labelled `page` from the categories screen.
    fn choose_page(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, page: &str) {
        focus_row(
            game,
            page,
            |item| matches!(item, MenuItem::Button { label, .. } if label == page),
        );
        press_keys(game, ctx, &[Key::Enter]);
        assert_eq!(title(game).as_deref(), Some(page));
    }

    fn focus_engine_row(game: &SearchlightGame, setting: moho_ui_shell::EngineSetting) {
        focus_row(game, setting.label(), |item| {
            *item == MenuItem::Setting(setting)
        });
    }

    fn focus_game_slider(game: &SearchlightGame, key: &str) {
        focus_row(
            game,
            key,
            |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == key),
        );
    }

    /// The engine settings the top screen stages.
    fn staged_settings(game: &SearchlightGame) -> EngineSettings {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.settings.expect("the page stages engine settings")
    }

    fn game_with_prefs(prefs: Prefs, path: &std::path::Path) -> SearchlightGame {
        quiet_menu_game().with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
    }

    /// Records the projection of every frame begun; the draw calls do nothing.
    #[derive(Default)]
    struct ProjectionRenderer {
        lenses: Vec<Lens>,
    }

    impl RendererBackend for ProjectionRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            0
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            0
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
            self.lenses.push(camera.lens);
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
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

    /// The vertical field of view, in degrees, the game's next arena frame is drawn with.
    fn drawn_fov_degrees(game: &mut SearchlightGame) -> f32 {
        let mut renderer = ProjectionRenderer::default();
        game.stage.draw(&mut renderer, (Mat4::IDENTITY, Vec3::ZERO));
        let lens = renderer.lenses.pop().expect("a frame began");
        lens.vertical_fov.to_degrees()
    }

    #[test]
    fn settings_opens_on_the_six_categories_in_order() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        open_settings(&mut game, &mut ctx);

        assert_eq!(
            labels(&game),
            [
                "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
            ]
        );
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("Settings is open");
        assert_eq!(screen.items.len(), 7, "no setting row is shown yet");
        assert_eq!(screen.settings, None);
    }

    #[test]
    fn back_from_a_page_without_apply_leaves_the_saved_value() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        *prefs.music_volume_mut() = 4.0;
        let mut game = game_with_prefs(prefs, &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Audio");
        focus_engine_row(&game, moho_ui_shell::EngineSetting::MusicVolume);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::ArrowRight]);

        focus_back(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let after_back = title(&game);
        choose_page(&mut game, &mut ctx, "Audio");

        assert_eq!(after_back.as_deref(), Some("Settings"));
        assert_eq!(staged_settings(&game).music_volume, 4.0);
        let saved = game.debug_settings.as_ref().unwrap().prefs();
        assert_eq!(saved.music_volume(), 4.0);
        assert!(!path.exists(), "nothing was applied, so nothing was saved");
    }

    #[test]
    fn applying_mouse_leaves_graphics_values_as_saved() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(1);
        prefs.set_ssao_quality(2);
        prefs.set_effects_quality(1);
        let mut game = game_with_prefs(prefs, &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let before = staged_sensitivity(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Mouse");
        focus_engine_row(&game, moho_ui_shell::EngineSetting::MouseSensitivity);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight; 5]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        focus_back(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        choose_page(&mut game, &mut ctx, "Graphics");

        let shown = staged_settings(&game);
        assert_eq!(
            (
                shown.shadow_quality,
                shown.ssao_quality,
                shown.effects_quality
            ),
            (1, 2, 1)
        );
        assert!(shown.mouse_sensitivity > before, "the Mouse apply is kept");
        let (reloaded, _) = Prefs::load_from(&path);
        assert_eq!(
            (
                reloaded.shadow_quality(),
                reloaded.ssao_quality(),
                reloaded.effects_quality()
            ),
            (1, 2, 1)
        );
        assert!(reloaded.mouse_sensitivity() > before);
    }

    /// The sensitivity the Mouse page starts from, leaving Settings on its categories.
    fn staged_sensitivity(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) -> f32 {
        open_settings(game, ctx);
        choose_page(game, ctx, "Mouse");
        let sensitivity = staged_settings(game).mouse_sensitivity;
        focus_back(game);
        press_keys(game, ctx, &[Key::Enter]);
        sensitivity
    }

    #[test]
    fn escape_on_a_page_returns_to_the_categories() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Audio");

        press_keys(&mut game, &mut ctx, &[Key::Escape]);

        assert_eq!(title(&game).as_deref(), Some("Settings"));
        assert_eq!(
            labels(&game),
            [
                "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
            ]
        );
    }

    #[test]
    fn applied_field_of_view_sets_the_projection_and_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut game = game_with_prefs(Prefs::default(), &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let before = drawn_fov_degrees(&mut game);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Display");
        focus_game_slider(&game, "fov");

        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 15]);
        let unapplied = drawn_fov_degrees(&mut game);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        assert!(
            (before - 75.0).abs() < 1e-3,
            "starts at 75 degrees: {before}"
        );
        assert!((unapplied - 75.0).abs() < 1e-3, "unapplied: {unapplied}");
        let applied = drawn_fov_degrees(&mut game);
        assert!((applied - 60.0).abs() < 1e-3, "applied: {applied}");
        let (reloaded, _) = Prefs::load_from(&path);
        assert_eq!(reloaded.game_value("fov"), Some("60"));
        let mut relaunched = relaunched(&path);
        let after_relaunch = drawn_fov_degrees(&mut relaunched);
        assert!(
            (after_relaunch - 60.0).abs() < 1e-3,
            "after a relaunch: {after_relaunch}"
        );
    }

    #[test]
    fn applying_display_keeps_the_crosshair_opacity_and_head_bob() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        prefs.set_game_value("crosshair_opacity", "40").unwrap();
        prefs.set_game_value("head_bob", "25").unwrap();
        let mut game = game_with_prefs(prefs, &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Display");
        focus_game_slider(&game, "fov");
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 5]);

        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        let (reloaded, _) = Prefs::load_from(&path);
        assert_eq!(reloaded.game_value("fov"), Some("70"));
        assert_eq!(reloaded.game_value("crosshair_opacity"), Some("40"));
        assert_eq!(reloaded.game_value("head_bob"), Some("25"));
        assert_eq!(game.head_bob, head_bob_level(25));
    }

    #[test]
    fn applying_game_saves_the_crosshair_opacity_and_keeps_the_field_of_view() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        prefs.set_game_value("fov", "60").unwrap();
        prefs.set_game_value("head_bob", "25").unwrap();
        let mut game = game_with_prefs(prefs, &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Game");
        focus_game_slider(&game, "crosshair_opacity");
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 3]);

        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        let (reloaded, _) = Prefs::load_from(&path);
        assert_eq!(reloaded.game_value("crosshair_opacity"), Some("70"));
        assert_eq!(reloaded.game_value("fov"), Some("60"));
        assert_eq!(reloaded.game_value("head_bob"), Some("25"));
        assert_eq!(game.head_bob, head_bob_level(25));
        let drawn = drawn_fov_degrees(&mut game);
        assert!((drawn - 60.0).abs() < 1e-3, "the view stays at 60: {drawn}");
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
    fn applying_the_game_page_after_display_keeps_the_applied_field_of_view() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        prefs.set_game_value("crosshair_opacity", "40").unwrap();
        prefs.set_game_value("head_bob", "25").unwrap();
        let mut game = game_with_prefs(prefs, &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Display");
        focus_game_slider(&game, "fov");
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 5]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let after_display = Prefs::load_from(&path).0;

        focus_back(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        choose_page(&mut game, &mut ctx, "Game");
        focus_game_slider(&game, "crosshair_opacity");
        press_keys(&mut game, &mut ctx, &[Key::ArrowLeft; 2]);
        focus_game_slider(&game, "head_bob");
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight; 2]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let after_game = Prefs::load_from(&path).0;

        let stored = |prefs: &Prefs| {
            ["fov", "crosshair_opacity", "head_bob"]
                .map(|key| prefs.game_value(key).map(str::to_owned))
        };
        assert_eq!(
            stored(&after_display),
            [Some("70"), Some("40"), Some("25")].map(|value| value.map(str::to_owned)),
            "a Display apply writes the other rows as they were"
        );
        assert_eq!(
            stored(&after_game),
            [Some("70"), Some("20"), Some("35")].map(|value| value.map(str::to_owned))
        );
        let drawn = drawn_fov_degrees(&mut game);
        assert!((drawn - 70.0).abs() < 1e-3, "live view: {drawn}");
        assert_eq!(game.head_bob, head_bob_level(35));
    }

    #[test]
    fn respawn_resets_the_bob() {
        let mut game = bobbing_game(100);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = SettingsRenderer::default();
        settle(&mut game, &mut clock);
        let mut most = 0.0_f32;
        for _ in 0..60 {
            tick_with(&mut game, &mut clock, &walk_command());
            most = most.max(bob_of(&mut game, &mut renderer));
        }
        assert!(most > 0.01, "the walk never bobbed before the death");
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &walk_command());
        assert!(game.sim().player_body().is_dead());

        tick_with(&mut game, &mut clock, &restart_command());

        assert!(!game.sim().player_body().is_dead());
        let standing = game.sim().player().eye_position();
        for alpha in [0.0, 0.5] {
            let mut renderer = SettingsRenderer::default();
            let ctx_clock = GameClock::default();
            let mut ctx = FrameContext::new(TICK, &ctx_clock, Some(&mut renderer), None);
            game.frame(&mut ctx, alpha);
            let eye = eye_of(*renderer.views.last().expect("a frame began"));

            assert!(
                eye.distance(standing) < 1e-3,
                "alpha {alpha}: the eye is {eye:?}, standing is {standing:?}"
            );
        }
    }

    use moho_input::Action;
    use moho_input::bindings::Binding;

    use crate::controls::label;

    type ControlRow = ([Option<Binding>; 2], Option<String>);

    fn is_button(wanted: &'static str) -> impl Fn(&MenuItem<MenuAction>) -> bool {
        move |item| matches!(item, MenuItem::Button { label, .. } if label == wanted)
    }

    fn is_apply(item: &MenuItem<MenuAction>) -> bool {
        matches!(item, MenuItem::Apply) || is_button("Apply")(item)
    }

    /// Focuses the first row `wanted` picks on the top screen and presses Enter on it.
    fn press_item(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        what: &str,
        wanted: impl Fn(&MenuItem<MenuAction>) -> bool,
    ) {
        focus_row(game, what, wanted);
        press_keys(game, ctx, &[Key::Enter]);
    }

    fn focus_control(game: &SearchlightGame, action: SearchlightAction) {
        focus_row(
            game,
            "control",
            |item| matches!(item, MenuItem::Control { label: shown, .. } if shown == label(action)),
        );
    }

    /// The slots and refusal note the top screen shows on `action`'s row.
    fn control_row(game: &SearchlightGame, action: SearchlightAction) -> ControlRow {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .find_map(|item| match item {
                MenuItem::Control {
                    label: shown,
                    slots,
                    note,
                    ..
                } if shown == label(action) => Some((*slots, note.clone())),
                _ => None,
            })
            .expect("the screen lists the action")
    }

    fn lists_controls(game: &SearchlightGame) -> bool {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .any(|item| matches!(item, MenuItem::Control { .. }))
    }

    /// Opens the Controls page from the Settings screen on top.
    fn open_controls_from_settings(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_item(game, ctx, "Controls", is_button("Controls"));
        assert!(lists_controls(game), "Controls did not open");
    }

    /// Opens Controls from a game on its main menu.
    fn open_controls(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        open_settings(game, ctx);
        open_controls_from_settings(game, ctx);
    }

    /// Starts a capture on `action`'s primary slot and presses `input` for it.
    fn capture_input(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        action: SearchlightAction,
        input: Input,
    ) {
        focus_control(game, action);
        press_keys(game, ctx, &[Key::Enter]);
        game.route_input(ctx, input, true, false);
        game.route_input(ctx, input, false, false);
    }

    /// Presses and releases `input` in play; returns the commands of the tick after the press and
    /// of the tick after the release.
    fn tap(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        input: Input,
    ) -> [SearchlightCommand; 2] {
        game.route_input(ctx, input, true, false);
        let pressed = game.command();
        game.route_input(ctx, input, false, false);
        let released = game.command();
        [pressed, released]
    }

    fn reloads(commands: [SearchlightCommand; 2]) -> bool {
        commands.iter().any(|command| command.reload)
    }

    fn fires(commands: [SearchlightCommand; 2]) -> bool {
        commands.iter().any(|command| command.fire)
    }

    const KEY_R: Input = Input::Key(Key::R);
    const KEY_T: Input = Input::Key(Key::T);
    const KEY_Q: Input = Input::Key(Key::Q);
    const MIDDLE_BUTTON: Input = Input::Mouse(MouseButton::Middle);
    const LEFT_BUTTON: Input = Input::Mouse(MouseButton::Left);

    #[test]
    fn an_applied_rebinding_does_the_action_and_the_old_input_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        capture_input(&mut game, &mut ctx, SearchlightAction::Fire, MIDDLE_BUTTON);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
        let fire_on_middle = fires(tap(&mut game, &mut ctx, MIDDLE_BUTTON));
        let fire_on_left = fires(tap(&mut game, &mut ctx, LEFT_BUTTON));

        assert!(reload_on_t, "T reloads");
        assert!(!reload_on_r, "R no longer reloads");
        assert!(fire_on_middle, "the middle button fires");
        assert!(!fire_on_left, "the left button no longer fires");
        let (prefs, warnings) = Prefs::load_from(&path);
        let (_toggle_keys, without_fullscreen) =
            moho_app::split_fullscreen_binding(prefs.bindings());
        let (_console, section) = crate::split_console_binding(&without_fullscreen);
        let (saved, game_warnings) = ActionBindings::<SearchlightAction>::load(&section);
        assert_eq!((warnings, game_warnings), (vec![], vec![]));
        assert_eq!(
            saved.get(SearchlightAction::Reload),
            [Binding::key(Key::T)],
            "Apply saved the rebinding"
        );
        assert_eq!(
            saved.get(SearchlightAction::Fire),
            [Binding::mouse(MouseButton::Middle)]
        );
    }

    #[test]
    fn an_applied_secondary_does_the_action_beside_the_primary() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Enter]);
        game.route_input(&mut ctx, KEY_T, true, false);
        game.route_input(&mut ctx, KEY_T, false, false);
        let staged = control_row(&game, SearchlightAction::Reload);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));

        assert_eq!(
            staged.0,
            [Some(Binding::key(Key::R)), Some(Binding::key(Key::T))]
        );
        assert!(reload_on_r, "the primary still reloads");
        assert!(reload_on_t, "the secondary reloads");
        let (prefs, _warnings) = Prefs::load_from(&path);
        let (_toggle_keys, without_fullscreen) =
            moho_app::split_fullscreen_binding(prefs.bindings());
        let (_console, section) = crate::split_console_binding(&without_fullscreen);
        let (saved, _game_warnings) = ActionBindings::<SearchlightAction>::load(&section);
        assert_eq!(
            saved.get(SearchlightAction::Reload),
            [Binding::key(Key::R), Binding::key(Key::T)],
            "Apply saved both"
        );
    }

    #[test]
    fn back_from_controls_keeps_the_old_binding_live_and_shown() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        let staged = control_row(&game, SearchlightAction::Reload);

        press_item(&mut game, &mut ctx, "Back", is_button("Back"));
        press_item(&mut game, &mut ctx, "Back", is_button("Back"));
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        open_controls_from_settings(&mut game, &mut ctx);
        let reopened = control_row(&game, SearchlightAction::Reload);
        game.enter_play();
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));

        assert_eq!(staged.0, [Some(Binding::key(Key::T)), None]);
        assert_eq!(reopened, ([Some(Binding::key(Key::R)), None], None));
        assert!(reload_on_r, "R still reloads");
        assert!(!reload_on_t, "T never became a binding");
        assert!(!path.exists(), "Back saved the discarded capture");
    }

    /// Backs out of Controls and Settings to the main menu, then reopens Controls from a fresh
    /// draft of what is live.
    fn reopen_controls(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_item(game, ctx, "Back", is_button("Back"));
        press_item(game, ctx, "Back", is_button("Back"));
        press_keys(game, ctx, &[Key::Enter]);
        open_controls_from_settings(game, ctx);
    }

    /// The bindings the saved prefs at `path` hold, with defaults for what they leave out.
    fn saved_bindings(path: &std::path::Path) -> ActionBindings<SearchlightAction> {
        let (prefs, _warnings) = Prefs::load_from(path);
        let (_toggle_keys, without_fullscreen) =
            moho_app::split_fullscreen_binding(prefs.bindings());
        let (_console, section) = crate::split_console_binding(&without_fullscreen);
        ActionBindings::<SearchlightAction>::load(&section).0
    }

    fn default_slots(action: SearchlightAction) -> [Option<Binding>; 2] {
        let held = action.default_bindings();
        [held.first().copied(), held.get(1).copied()]
    }

    #[test]
    fn a_cleared_secondary_stops_working_and_the_primary_still_does() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Enter]);
        game.route_input(&mut ctx, KEY_T, true, false);
        game.route_input(&mut ctx, KEY_T, false, false);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        reopen_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);

        press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Backspace]);
        let cleared = control_row(&game, SearchlightAction::Reload);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert_eq!(cleared, ([Some(Binding::key(Key::R)), None], None));
        assert!(!reload_on_t, "the cleared secondary does nothing");
        assert!(reload_on_r, "the primary still reloads");
        assert_eq!(
            saved_bindings(&path).get(SearchlightAction::Reload),
            [Binding::key(Key::R)],
            "Apply saved the cleared slot"
        );
    }

    #[test]
    fn an_applied_reset_puts_every_action_on_its_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        capture_input(&mut game, &mut ctx, SearchlightAction::Fire, MIDDLE_BUTTON);
        focus_control(&game, SearchlightAction::Jump);
        press_keys(&mut game, &mut ctx, &[Key::Backspace]);
        press_item(&mut game, &mut ctx, "Apply", is_apply);

        press_item(&mut game, &mut ctx, "Reset", is_button("Reset"));
        let shown: Vec<_> = SearchlightAction::ALL
            .iter()
            .map(|&action| control_row(&game, action).0)
            .collect();
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let fire_on_left = fires(tap(&mut game, &mut ctx, LEFT_BUTTON));
        let fire_on_middle = fires(tap(&mut game, &mut ctx, MIDDLE_BUTTON));

        let expected: Vec<_> = SearchlightAction::ALL
            .iter()
            .map(|&action| default_slots(action))
            .collect();
        assert_eq!(shown, expected, "Controls shows every default");
        assert!(reload_on_r, "Reload is back on R");
        assert!(!reload_on_t, "T no longer reloads");
        assert!(fire_on_left, "Fire is back on the left button");
        assert!(!fire_on_middle, "the middle button no longer fires");
        let saved = saved_bindings(&path);
        for &action in SearchlightAction::ALL {
            assert_eq!(
                saved.get(action),
                action.default_bindings(),
                "{action:?} saved on its defaults"
            );
        }
    }

    #[test]
    fn reset_then_back_keeps_the_applied_bindings() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        press_item(&mut game, &mut ctx, "Apply", is_apply);

        press_item(&mut game, &mut ctx, "Reset", is_button("Reset"));
        let after_reset = control_row(&game, SearchlightAction::Reload);
        reopen_controls(&mut game, &mut ctx);
        let reopened = control_row(&game, SearchlightAction::Reload);
        game.enter_play();
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert_eq!(after_reset, ([Some(Binding::key(Key::R)), None], None));
        assert_eq!(reopened, ([Some(Binding::key(Key::T)), None], None));
        assert!(reload_on_t, "Reload keeps the player's T");
        assert!(!reload_on_r, "the unapplied reset did not put R back");
        assert_eq!(
            saved_bindings(&path).get(SearchlightAction::Reload),
            [Binding::key(Key::T)],
            "Back saved nothing"
        );
    }

    use moho_input::bindings::{Modifiers, Trigger};
    use moho_ui_shell::Chevron;

    type DetailRow = (SearchlightAction, Slot, Trigger, Modifiers);

    fn top_items(game: &SearchlightGame) -> Vec<MenuItem<MenuAction>> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.items.clone()
    }

    /// The chevron every Controls row on the top screen shows, in row order.
    fn chevrons(game: &SearchlightGame) -> Vec<(SearchlightAction, Chevron)> {
        top_items(game)
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Control {
                    action: MenuAction::Rebind(action),
                    chevron: Some(chevron),
                    ..
                } => Some((action, chevron)),
                _ => None,
            })
            .collect()
    }

    /// The details rows of the top screen, in row order.
    fn detail_rows(game: &SearchlightGame) -> Vec<DetailRow> {
        top_items(game)
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Details {
                    action: MenuAction::Rebind(action),
                    slot,
                    trigger,
                    modifiers,
                } => Some((action, slot, trigger, modifiers)),
                _ => None,
            })
            .collect()
    }

    /// The actions whose reset button the top screen shows.
    fn action_resets(game: &SearchlightGame) -> Vec<SearchlightAction> {
        top_items(game)
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Button {
                    action: MenuAction::ResetAction(action),
                    ..
                } => Some(action),
                _ => None,
            })
            .collect()
    }

    fn open_chevrons(game: &SearchlightGame) -> Vec<SearchlightAction> {
        chevrons(game)
            .into_iter()
            .filter(|(_, chevron)| *chevron == Chevron::Open)
            .map(|(action, _)| action)
            .collect()
    }

    /// Presses the chevron of `action`'s row.
    fn toggle_details(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        action: SearchlightAction,
    ) {
        focus_control(game, action);
        press_keys(game, ctx, &[Key::ArrowLeft, Key::Enter]);
    }

    fn is_details(wanted: SearchlightAction, at: Slot) -> impl Fn(&MenuItem<MenuAction>) -> bool {
        move |item| {
            matches!(
                item,
                MenuItem::Details { action: MenuAction::Rebind(action), slot, .. }
                    if *action == wanted && *slot == at
            )
        }
    }

    /// Steps the kind picker of `action`'s `slot` once.
    fn step_kind(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        action: SearchlightAction,
        slot: Slot,
    ) {
        press_item(game, ctx, "kind picker", is_details(action, slot));
    }

    /// Steps the modifier picker of `action`'s `slot` once.
    fn step_modifier(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        action: SearchlightAction,
        slot: Slot,
    ) {
        focus_row(game, "modifier picker", is_details(action, slot));
        press_keys(game, ctx, &[Key::ArrowRight, Key::Enter]);
    }

    /// Captures `input` into `action`'s secondary slot.
    fn capture_secondary(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        action: SearchlightAction,
        input: Input,
    ) {
        focus_control(game, action);
        press_keys(game, ctx, &[Key::ArrowRight, Key::Enter]);
        game.route_input(ctx, input, true, false);
        game.route_input(ctx, input, false, false);
    }

    /// Whether holding `input` for `ticks` ticks checks the magazine.
    fn checks_when_held(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        input: Input,
        ticks: usize,
    ) -> bool {
        game.route_input(ctx, input, true, false);
        let checked = (0..ticks).any(|_| game.command().check);
        game.route_input(ctx, input, false, false);
        checked
    }

    const KEY_Y: Input = Input::Key(Key::Y);
    const KEY_CTRL: Input = Input::Key(Key::Ctrl);

    #[test]
    fn expanding_one_action_shows_its_pickers_and_reset_only() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        let before = (chevrons(&game), detail_rows(&game), action_resets(&game));

        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);

        let all_closed: Vec<_> = SearchlightAction::ALL
            .iter()
            .map(|&action| (action, Chevron::Closed))
            .collect();
        assert_eq!(
            before,
            (all_closed, vec![], vec![]),
            "nothing starts expanded"
        );
        assert_eq!(open_chevrons(&game), [SearchlightAction::CheckMagazine]);
        assert_eq!(
            detail_rows(&game),
            [
                (
                    SearchlightAction::CheckMagazine,
                    Slot::Primary,
                    Trigger::Hold,
                    Modifiers::NONE
                ),
                (
                    SearchlightAction::CheckMagazine,
                    Slot::Secondary,
                    Trigger::Press,
                    Modifiers::NONE
                ),
            ]
        );
        assert_eq!(action_resets(&game), [SearchlightAction::CheckMagazine]);
    }

    #[test]
    fn toggling_the_open_action_closes_it() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
        let opened = open_chevrons(&game);

        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);

        assert_eq!(opened, [SearchlightAction::CheckMagazine]);
        assert_eq!(open_chevrons(&game), []);
        assert_eq!(detail_rows(&game), []);
        assert_eq!(action_resets(&game), []);
        assert_eq!(chevrons(&game).len(), SearchlightAction::ALL.len());
    }

    #[test]
    fn opening_another_action_closes_the_first() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);

        toggle_details(&mut game, &mut ctx, SearchlightAction::Fire);

        assert_eq!(open_chevrons(&game), [SearchlightAction::Fire]);
        assert_eq!(
            detail_rows(&game),
            [
                (
                    SearchlightAction::Fire,
                    Slot::Primary,
                    Trigger::Press,
                    Modifiers::NONE
                ),
                (
                    SearchlightAction::Fire,
                    Slot::Secondary,
                    Trigger::Press,
                    Modifiers::NONE
                ),
            ]
        );
        assert_eq!(action_resets(&game), [SearchlightAction::Fire]);
    }

    #[test]
    fn an_applied_hold_slot_fires_after_the_hold_threshold() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
        step_kind(
            &mut game,
            &mut ctx,
            SearchlightAction::CheckMagazine,
            Slot::Secondary,
        );
        capture_secondary(&mut game, &mut ctx, SearchlightAction::CheckMagazine, KEY_Y);
        let staged = control_row(&game, SearchlightAction::CheckMagazine);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let tapped = tap(&mut game, &mut ctx, KEY_Y).iter().any(|c| c.check);
        let early = checks_when_held(&mut game, &mut ctx, KEY_Y, 10);
        let held = checks_when_held(&mut game, &mut ctx, KEY_Y, 30);

        assert_eq!(
            staged.0,
            [
                Some(Binding::key(Key::R).held()),
                Some(Binding::key(Key::Y).held())
            ],
            "the slot shows Hold Y"
        );
        assert!(!tapped, "a tap of Y does not check");
        assert!(!early, "ten ticks is short of the hold time");
        assert!(held, "holding Y past the hold time checks the magazine");
        assert_eq!(
            saved_bindings(&path).get(SearchlightAction::CheckMagazine),
            [Binding::key(Key::R).held(), Binding::key(Key::Y).held()],
            "Apply saved the hold"
        );
    }

    #[test]
    fn an_applied_chord_slot_fires_with_its_modifier() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
        step_modifier(
            &mut game,
            &mut ctx,
            SearchlightAction::CheckMagazine,
            Slot::Secondary,
        );
        capture_secondary(&mut game, &mut ctx, SearchlightAction::CheckMagazine, KEY_Y);
        let staged = control_row(&game, SearchlightAction::CheckMagazine);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let bare = tap(&mut game, &mut ctx, KEY_Y).iter().any(|c| c.check);
        game.route_input(&mut ctx, KEY_CTRL, true, false);
        let chord = tap(&mut game, &mut ctx, KEY_Y).iter().any(|c| c.check);
        game.route_input(&mut ctx, KEY_CTRL, false, false);

        assert_eq!(
            staged.0,
            [
                Some(Binding::key(Key::R).held()),
                Some(Binding::key(Key::Y).with(Modifiers::CTRL))
            ],
            "the slot shows Ctrl+Y"
        );
        assert!(!bare, "Y alone does not check");
        assert!(chord, "Ctrl held with a press of Y checks the magazine");
        assert_eq!(
            saved_bindings(&path).get(SearchlightAction::CheckMagazine),
            [
                Binding::key(Key::R).held(),
                Binding::key(Key::Y).with(Modifiers::CTRL)
            ],
            "Apply saved the chord"
        );
    }

    #[test]
    fn a_picker_step_into_a_held_binding_opens_the_conflict_dialog() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
        step_kind(
            &mut game,
            &mut ctx,
            SearchlightAction::CheckMagazine,
            Slot::Primary,
        );
        let after_first = title(&game);

        step_kind(
            &mut game,
            &mut ctx,
            SearchlightAction::CheckMagazine,
            Slot::Primary,
        );
        let dialog = title(&game);
        press_item(&mut game, &mut ctx, "Replace", is_button("Replace"));

        assert_eq!(
            after_first.as_deref(),
            Some("Controls"),
            "Hold to Double is free"
        );
        assert_eq!(dialog.as_deref(), Some("R is used by Reload"));
        assert_eq!(
            control_row(&game, SearchlightAction::CheckMagazine).0,
            [Some(Binding::key(Key::R)), None]
        );
        assert_eq!(
            control_row(&game, SearchlightAction::Reload).0,
            [None, None]
        );
    }

    #[test]
    fn an_applied_action_reset_puts_one_action_on_its_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        capture_input(&mut game, &mut ctx, SearchlightAction::Fire, MIDDLE_BUTTON);
        toggle_details(&mut game, &mut ctx, SearchlightAction::Reload);

        press_item(&mut game, &mut ctx, "action reset", |item| {
            matches!(
                item,
                MenuItem::Button {
                    action: MenuAction::ResetAction(SearchlightAction::Reload),
                    ..
                }
            )
        });
        let reload = control_row(&game, SearchlightAction::Reload).0;
        let fire = control_row(&game, SearchlightAction::Fire).0;
        press_item(&mut game, &mut ctx, "Apply", is_apply);

        assert_eq!(reload, default_slots(SearchlightAction::Reload));
        assert_eq!(fire, [Some(Binding::mouse(MouseButton::Middle)), None]);
        let saved = saved_bindings(&path);
        assert_eq!(
            saved.get(SearchlightAction::Reload),
            SearchlightAction::Reload.default_bindings()
        );
        assert_eq!(
            saved.get(SearchlightAction::Fire),
            [Binding::mouse(MouseButton::Middle)],
            "Fire keeps the player's choice"
        );
    }

    #[test]
    fn a_modifier_key_captured_into_its_own_chord_is_noted_once() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
        step_modifier(
            &mut game,
            &mut ctx,
            SearchlightAction::Jump,
            Slot::Secondary,
        );

        capture_secondary(&mut game, &mut ctx, SearchlightAction::Jump, KEY_CTRL);
        let refused = control_row(&game, SearchlightAction::Jump);
        toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
        let later = control_row(&game, SearchlightAction::Jump);

        assert_eq!(
            refused,
            (
                [Some(Binding::key(Key::Space)), None],
                Some("That input can't be bound".to_owned())
            )
        );
        assert_eq!(later.1, None, "the note is gone after the next refresh");
    }

    #[test]
    fn a_conflict_dialog_names_the_full_binding_for_a_chord_and_a_hold() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::CheckMagazine);
        step_modifier(
            &mut game,
            &mut ctx,
            SearchlightAction::CheckMagazine,
            Slot::Secondary,
        );
        capture_secondary(&mut game, &mut ctx, SearchlightAction::CheckMagazine, KEY_Y);
        toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
        step_modifier(
            &mut game,
            &mut ctx,
            SearchlightAction::Jump,
            Slot::Secondary,
        );

        capture_secondary(&mut game, &mut ctx, SearchlightAction::Jump, KEY_Y);
        let chord = title(&game);
        press_item(&mut game, &mut ctx, "Cancel", is_button("Cancel"));
        toggle_details(&mut game, &mut ctx, SearchlightAction::Reload);
        step_kind(
            &mut game,
            &mut ctx,
            SearchlightAction::Reload,
            Slot::Primary,
        );
        let hold = title(&game);

        assert_eq!(
            chord.as_deref(),
            Some("Ctrl+Y is used by Check magazine"),
            "a capture into a chord slot"
        );
        assert_eq!(
            hold.as_deref(),
            Some("Hold R is used by Check magazine"),
            "a pick into a hold"
        );
    }

    #[test]
    fn backing_out_of_controls_discards_the_open_action_and_a_staged_pick() {
        let mut game = quiet_menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let live = game.input.bindings().clone();
        open_controls(&mut game, &mut ctx);
        toggle_details(&mut game, &mut ctx, SearchlightAction::Jump);
        step_kind(&mut game, &mut ctx, SearchlightAction::Jump, Slot::Primary);
        let staged = detail_rows(&game);

        reopen_controls(&mut game, &mut ctx);

        assert_eq!(
            staged,
            [
                (
                    SearchlightAction::Jump,
                    Slot::Primary,
                    Trigger::Hold,
                    Modifiers::NONE
                ),
                (
                    SearchlightAction::Jump,
                    Slot::Secondary,
                    Trigger::Press,
                    Modifiers::NONE
                ),
            ]
        );
        assert_eq!(open_chevrons(&game), []);
        assert_eq!(detail_rows(&game), []);
        assert_eq!(
            control_row(&game, SearchlightAction::Jump).0,
            default_slots(SearchlightAction::Jump)
        );
        assert_eq!(game.input.bindings(), &live);
    }

    /// The hold/toggle choice the top screen shows on `action`'s row.
    fn shown_mode(
        game: &SearchlightGame,
        action: SearchlightAction,
    ) -> Option<moho_input::bindings::ActionMode> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .find_map(|item| match item {
                MenuItem::Control {
                    label: shown, mode, ..
                } if shown == label(action) => Some(*mode),
                _ => None,
            })
            .expect("the screen lists the action")
    }

    /// Ticks `action`'s hold/toggle checkbox on the Controls page: the focus moves from the
    /// primary slot across the secondary to the checkbox, and Enter reports the other mode.
    fn tick_mode_checkbox(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        action: SearchlightAction,
    ) {
        focus_control(game, action);
        press_keys(game, ctx, &[Key::ArrowRight, Key::ArrowRight, Key::Enter]);
    }

    /// The commands of four ticks after two taps of `input` in play: the press and release of
    /// the first tap, then those of the second.
    fn two_taps(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        input: Input,
    ) -> [SearchlightCommand; 4] {
        let [first_down, first_up] = tap(game, ctx, input);
        let [second_down, second_up] = tap(game, ctx, input);
        [first_down, first_up, second_down, second_up]
    }

    #[test]
    fn a_toggled_lean_holds_after_one_press_and_ends_after_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        tick_mode_checkbox(&mut game, &mut ctx, SearchlightAction::LeanLeft);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let [first_down, first_up, second_down, second_up] = two_taps(&mut game, &mut ctx, KEY_Q);
        let idle = game.command();

        assert_eq!(
            first_down.lean,
            Some(LeanSide::Left),
            "the first press leans"
        );
        assert_eq!(
            first_up.lean,
            Some(LeanSide::Left),
            "the release keeps the lean"
        );
        assert_eq!(
            second_down.lean, None,
            "the press that releases the latch does not lean for a tick"
        );
        assert_eq!(second_up.lean, None, "the second release leans no more");
        assert_eq!(idle.lean, None);
    }

    #[test]
    fn a_chosen_mode_waits_for_apply_and_back_drops_it() {
        use moho_input::bindings::ActionMode;
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        let before = shown_mode(&game, SearchlightAction::LeanLeft);
        assert_eq!(before, Some(ActionMode::Hold), "Hold is the default");

        tick_mode_checkbox(&mut game, &mut ctx, SearchlightAction::LeanLeft);
        let staged = shown_mode(&game, SearchlightAction::LeanLeft);
        let live_while_staged = game.input.bindings().mode(SearchlightAction::LeanLeft);
        let reload_row = shown_mode(&game, SearchlightAction::Reload);
        assert_eq!(
            staged,
            Some(ActionMode::Toggle),
            "the page shows the choice"
        );
        reopen_controls(&mut game, &mut ctx);
        let after_back = shown_mode(&game, SearchlightAction::LeanLeft);
        let live_after_back = game.input.bindings().mode(SearchlightAction::LeanLeft);
        let saved_after_back = path.exists();
        tick_mode_checkbox(&mut game, &mut ctx, SearchlightAction::LeanLeft);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        let live_after_apply = game.input.bindings().mode(SearchlightAction::LeanLeft);

        assert_eq!(
            live_while_staged,
            ActionMode::Hold,
            "nothing is live before Apply"
        );
        assert_eq!(reload_row, None, "Reload offers no checkbox");
        assert_eq!(
            after_back,
            Some(ActionMode::Hold),
            "Back dropped the choice"
        );
        assert_eq!(live_after_back, ActionMode::Hold);
        assert!(!saved_after_back, "Back saved nothing");
        assert_eq!(live_after_apply, ActionMode::Toggle, "Apply made it live");
        let (prefs, _warnings) = Prefs::load_from(&path);
        let mut saved = saved_bindings(&path);
        let mode_warnings = saved.load_modes(prefs.action_modes());
        assert_eq!(mode_warnings, vec![]);
        assert_eq!(
            saved.mode(SearchlightAction::LeanLeft),
            ActionMode::Toggle,
            "Apply saved the mode"
        );
        assert_eq!(saved.mode(SearchlightAction::LeanRight), ActionMode::Hold);
    }

    #[test]
    fn clear_then_back_keeps_the_applied_secondary() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Enter]);
        game.route_input(&mut ctx, KEY_T, true, false);
        game.route_input(&mut ctx, KEY_T, false, false);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        reopen_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight, Key::Backspace]);
        let staged = control_row(&game, SearchlightAction::Reload);

        reopen_controls(&mut game, &mut ctx);
        let reopened = control_row(&game, SearchlightAction::Reload);
        game.enter_play();
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert_eq!(staged.0, [Some(Binding::key(Key::R)), None]);
        assert_eq!(
            reopened.0,
            [Some(Binding::key(Key::R)), Some(Binding::key(Key::T))]
        );
        assert!(reload_on_t, "the applied secondary still reloads");
        assert!(reload_on_r);
        assert_eq!(
            saved_bindings(&path).get(SearchlightAction::Reload),
            [Binding::key(Key::R), Binding::key(Key::T)]
        );
    }

    #[test]
    fn a_cleared_primary_is_reusable_and_applies() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::Backspace]);
        let cleared = control_row(&game, SearchlightAction::Reload);

        capture_input(
            &mut game,
            &mut ctx,
            SearchlightAction::Reload,
            Input::Key(Key::G),
        );
        let recaptured = control_row(&game, SearchlightAction::Reload);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();
        let reload_on_g = reloads(tap(&mut game, &mut ctx, Input::Key(Key::G)));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert_eq!(cleared.0, [None, None]);
        assert_eq!(recaptured.0, [Some(Binding::key(Key::G)), None]);
        assert!(reload_on_g, "G reloads");
        assert!(!reload_on_r, "R does nothing");
    }

    #[test]
    fn a_cleared_slot_then_reset_then_apply_is_on_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::Backspace]);

        press_item(&mut game, &mut ctx, "Reset", is_button("Reset"));
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert!(reload_on_r, "the cleared primary is back");
        let saved = saved_bindings(&path);
        for &action in SearchlightAction::ALL {
            assert_eq!(saved.get(action), action.default_bindings(), "{action:?}");
        }
    }

    #[test]
    fn escape_and_the_console_key_never_reach_capture() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let unchanged: ControlRow = ([Some(Binding::key(Key::R)), None], None);
        open_controls(&mut game, &mut ctx);

        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::Enter, Key::Escape, Key::T]);
        let after_escape = control_row(&game, SearchlightAction::Reload);
        let still_on_controls = lists_controls(&game);
        focus_control(&game, SearchlightAction::Reload);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let opening = game.route_input(&mut ctx, BACKTICK, true, false);
        let closing = game.route_input(&mut ctx, BACKTICK, true, false);
        press_keys(&mut game, &mut ctx, &[Key::T]);
        let after_console = control_row(&game, SearchlightAction::Reload);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));

        assert_eq!(after_escape, unchanged, "Escape cancelled the capture");
        assert!(still_on_controls, "Escape did not leave the page");
        assert_eq!((opening, closing), (Routing::Opened, Routing::Closed));
        assert_eq!(after_console, unchanged, "the console key was not captured");
        assert!(reload_on_r, "Reload keeps R");
        assert!(!reload_on_t);
    }

    /// The title and button labels of the screen on top.
    fn top_dialog(game: &SearchlightGame) -> (Option<String>, Vec<String>) {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        let buttons = screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect();
        (screen.title.clone(), buttons)
    }

    #[test]
    fn capturing_an_input_in_use_pushes_a_dialog_naming_its_action() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);

        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_Q);

        let (title, buttons) = top_dialog(&game);
        assert_eq!(title.as_deref(), Some("Q is used by Lean left"));
        assert_eq!(buttons, ["Replace", "Cancel"]);
        assert!(!lists_controls(&game), "the dialog is on top of Controls");
    }

    #[test]
    fn an_applied_replace_moves_the_input_in_play() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_Q);
        press_item(&mut game, &mut ctx, "Replace", is_button("Replace"));
        let reload_row = control_row(&game, SearchlightAction::Reload).0;
        let lean_row = control_row(&game, SearchlightAction::LeanLeft).0;
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        game.enter_play();

        let on_q = tap(&mut game, &mut ctx, KEY_Q);

        assert_eq!(reload_row, [Some(Binding::key(Key::Q)), None]);
        assert_eq!(lean_row, [None, None], "Lean left shows Unbound");
        assert!(reloads(on_q), "Q reloads");
        assert!(
            on_q.iter().all(|command| command.lean.is_none()),
            "Q no longer leans"
        );
    }

    #[test]
    fn escape_on_the_dialog_cancels_and_returns_to_the_same_row() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, _) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_Q);

        press_keys(&mut game, &mut ctx, &[Key::Escape]);

        assert!(lists_controls(&game), "Escape popped the dialog");
        assert_eq!(
            control_row(&game, SearchlightAction::Reload),
            ([Some(Binding::key(Key::R)), None], None)
        );
        assert_eq!(
            control_row(&game, SearchlightAction::LeanLeft),
            ([Some(Binding::key(Key::Q)), None], None)
        );
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        game.route_input(&mut ctx, KEY_T, true, false);
        game.route_input(&mut ctx, KEY_T, false, false);
        assert_eq!(
            control_row(&game, SearchlightAction::Reload).0,
            [Some(Binding::key(Key::T)), None],
            "focus stayed on the Reload row"
        );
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

    #[test]
    fn a_capture_after_apply_is_discarded_by_back_and_the_applied_binding_stays() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = quiet_menu_game().with_debug_settings(settings);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_controls(&mut game, &mut ctx);
        capture_input(&mut game, &mut ctx, SearchlightAction::Reload, KEY_T);
        press_item(&mut game, &mut ctx, "Apply", is_apply);
        capture_input(
            &mut game,
            &mut ctx,
            SearchlightAction::Reload,
            Input::Key(Key::V),
        );
        let staged = control_row(&game, SearchlightAction::Reload).0;

        press_item(&mut game, &mut ctx, "Back", is_button("Back"));
        press_item(&mut game, &mut ctx, "Back", is_button("Back"));
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        open_controls_from_settings(&mut game, &mut ctx);
        let reopened = control_row(&game, SearchlightAction::Reload).0;
        game.enter_play();
        let reload_on_t = reloads(tap(&mut game, &mut ctx, KEY_T));
        let reload_on_z = reloads(tap(&mut game, &mut ctx, Input::Key(Key::V)));
        let reload_on_r = reloads(tap(&mut game, &mut ctx, KEY_R));

        assert_eq!(staged, [Some(Binding::key(Key::V)), None]);
        assert_eq!(reopened, [Some(Binding::key(Key::T)), None]);
        assert!(reload_on_t, "the applied T still reloads");
        assert!(!reload_on_z && !reload_on_r);
        let (prefs, _) = Prefs::load_from(&path);
        assert_eq!(
            prefs.bindings().get("reload").map(String::as_str),
            Some("T"),
            "the saved file keeps the applied binding"
        );
    }

    use crate::input::InventoryCommand;

    const TAB: Input = Input::Key(Key::Tab);

    #[test]
    fn the_inventory_key_opens_and_closes_the_inventory() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.route_input(&mut ctx, TAB, true, false);
        game.event(&mut ctx, motion());
        let open = (game.screen, ctx.requested_paused());
        game.route_input(&mut ctx, TAB, true, false);
        game.event(&mut ctx, motion());
        let closed = (game.screen, ctx.requested_paused());
        let closing = game.command();
        let after = game.command();

        assert_eq!(open, (Screen::Inventory, Some(false)));
        assert_eq!(closed, (Screen::Playing, Some(false)));
        assert_eq!(closing.inventory, Some(InventoryCommand::Close));
        assert_eq!(after.inventory, None, "the close is sent once");
    }

    #[test]
    fn the_second_inventory_binding_opens_it_too() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.route_input(&mut ctx, Input::Key(Key::I), true, false);

        assert_eq!(game.screen, Screen::Inventory);
    }

    #[test]
    fn a_held_inventory_key_repeating_does_not_open_it() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.route_input(&mut ctx, TAB, true, true);

        assert_eq!(game.screen, Screen::Playing);
    }

    #[test]
    fn escape_closes_the_inventory_and_sends_close() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        assert_eq!(game.screen, Screen::Inventory);

        game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        let closing = game.command();
        let after = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert!(!ctx.exit_requested());
        assert_eq!(closing.inventory, Some(InventoryCommand::Close));
        assert_eq!(after.inventory, None, "the close is sent once");
    }

    #[test]
    fn an_open_inventory_sends_no_movement_fire_or_look_but_keeps_the_host_levels() {
        let mut game = game();
        game.god_mode = true;
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        game.route_input(&mut ctx, TAB, true, false);
        assert_eq!(game.screen, Screen::Inventory);

        press(game.input_mut(), SearchlightAction::Fire);
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion {
                delta: (40.0, 30.0),
            }),
        );
        let command = game.command();

        assert_eq!(command.movement.forward, 0.0);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert!(!command.fire);
        assert!(command.god_mode);
    }

    #[test]
    fn an_enemy_hit_lands_while_the_inventory_is_open() {
        let mut config = arena_config();
        config.enemy.damage = 10;
        let mode = ArenaMode::new(arena_arena(), config, wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let clock = GameClock::default();
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        assert_eq!(game.screen, Screen::Inventory);
        let full = game.sim().player_body().health();

        headless.advance(&mut game, Duration::ZERO);
        for _ in 0..600 {
            headless.advance(&mut game, Duration::from_secs(1) / 60);
            if game.sim().player_body().health() < full {
                break;
            }
        }

        assert!(!headless.paused());
        assert_eq!(game.screen, Screen::Inventory);
        assert!(
            game.sim().player_body().health() < full,
            "the enemy's shots never landed"
        );
    }

    /// The vertical field of view in degrees that shows objects `factor` times larger than a
    /// view `base_degrees` tall, written out here independently of `aim`.
    fn aimed_degrees(base_degrees: f32, factor: f32) -> f32 {
        2.0 * ((base_degrees.to_radians() / 2.0).tan() / factor)
            .atan()
            .to_degrees()
    }

    fn zoom_factor(factor: f32) -> crate::aim::Magnification {
        crate::aim::Magnification::new(factor).expect("a factor from 1 to 12")
    }

    fn hold_aim(game: &mut SearchlightGame) {
        press(game.input_mut(), SearchlightAction::Aim);
    }

    fn release_aim(game: &mut SearchlightGame) {
        match SearchlightAction::Aim.default_bindings()[0].input {
            Input::Key(key) => game.input_mut().key(key, false),
            Input::Mouse(button) => game.input_mut().mouse_button(button, false),
            Input::Pad(_) => panic!("Aim defaults to a pad input"),
        }
    }

    /// Runs one frame and returns the vertical field of view, in degrees, it drew with.
    fn drawn_play_fov(game: &mut SearchlightGame, renderer: &mut ProjectionRenderer) -> f32 {
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &clock, Some(renderer), None);
        game.frame(&mut ctx, ALPHA);
        let lens = *renderer.lenses.last().expect("a frame began");
        lens.vertical_fov.to_degrees()
    }

    #[test]
    fn holding_aim_draws_at_the_zoomed_field_of_view() {
        let mut game = turning_game(false);
        let mut renderer = ProjectionRenderer::default();
        let before = drawn_play_fov(&mut game, &mut renderer);

        hold_aim(&mut game);
        game.command();
        let aimed = drawn_play_fov(&mut game, &mut renderer);

        assert!((before - 75.0).abs() < 1e-3, "before: {before}");
        assert!(
            (aimed - aimed_degrees(75.0, 10.0)).abs() < 1e-3,
            "aimed: {aimed}"
        );
        assert!((aimed - 8.78).abs() < 0.01, "aimed: {aimed}");
    }

    #[test]
    fn releasing_aim_restores_the_base_field_of_view_within_a_tick() {
        let mut game = turning_game(false);
        let mut renderer = ProjectionRenderer::default();
        hold_aim(&mut game);
        game.command();
        let aimed = drawn_play_fov(&mut game, &mut renderer);

        release_aim(&mut game);
        game.command();
        let released = drawn_play_fov(&mut game, &mut renderer);

        assert!(aimed < 10.0, "the view was never zoomed: {aimed}");
        assert!((released - 75.0).abs() < 1e-3, "released: {released}");
    }

    #[test]
    fn aiming_turns_the_command_by_look_over_the_factor() {
        let command_after_motion = |aiming: bool| {
            let mut game = turning_game(false);
            if aiming {
                hold_aim(&mut game);
                game.command();
            }
            let mut renderer = SettingsRenderer::default();
            mouse(&mut game, 120.0, 40.0);
            draw_frame(&mut game, &mut renderer);
            game.command().movement
        };

        let plain = command_after_motion(false);
        let aimed = command_after_motion(true);

        assert!(plain.yaw_delta.abs() > 0.1, "{plain:?}");
        assert!(plain.pitch_delta.abs() > 0.01, "{plain:?}");
        assert!(
            (aimed.yaw_delta - plain.yaw_delta / 10.0).abs() < 1e-6,
            "{aimed:?} vs {plain:?}"
        );
        assert!(
            (aimed.pitch_delta - plain.pitch_delta / 10.0).abs() < 1e-6,
            "{aimed:?} vs {plain:?}"
        );
    }

    #[test]
    fn death_closes_the_inventory() {
        let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let clock = GameClock::default();
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        assert_eq!(game.screen, Screen::Inventory);

        headless.advance(&mut game, Duration::ZERO);
        for _ in 0..600 {
            headless.advance(&mut game, Duration::from_secs(1) / 60);
            if game.sim().player_body().is_dead() {
                break;
            }
        }
        headless.advance(&mut game, Duration::from_secs(1) / 60);

        assert!(game.sim().player_body().is_dead(), "the player never died");
        assert_eq!(game.screen, Screen::Playing);
    }

    use moho_ui_shell::ListId;

    /// A game whose one enemy lies dead 1.5 m ahead of the player carrying one magazine, the
    /// view tilted onto it and the use key not yet pressed.
    fn game_beside_a_body() -> (SearchlightGame, GameClock) {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config.enemy_remains = Remains {
            carried: vec![Item::Magazine(mag(30, 30))],
            ..Remains::default()
        };
        let body_at = Vec3::new(0.0, 0.0, 1.5);
        let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
        let mode = ArenaMode::new(arena, config, wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        game.mode.sim_mut().kill_enemy(0);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
        let look = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -pitch,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look);
        game.mode.drain_feedback();
        (game, clock)
    }

    #[test]
    fn the_prompt_reads_search_with_the_use_key_over_a_body_in_view() {
        let (mut game, _clock) = game_beside_a_body();
        assert_eq!(game.sim().body_in_view(), Some(0));

        let paint = painted(&mut game);

        let expected = painted_prompt_reading("[F] Search");
        assert!(expected.as_ref().is_some_and(|meshes| !meshes.is_empty()));
        assert_eq!(paint, expected);
    }

    #[test]
    fn the_prompt_reads_searching_while_the_search_is_under_way() {
        let (mut game, mut clock) = game_beside_a_body();
        let using = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &using);
        assert_eq!(game.sim().searching(), Some(0), "no search under way");

        let paint = painted(&mut game);

        assert_eq!(paint, painted_prompt_reading("[F] Searching [-----]"));
        assert_ne!(paint, painted_prompt_reading("[F] Search"));
    }

    #[test]
    fn the_prompt_shows_three_steps_at_sixty_percent_of_the_search() {
        let (mut game, mut clock) = game_beside_a_body();
        let press = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &press);
        for _ in 0..4 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        assert_eq!(
            game.sim().search_progress(),
            Some(crate::sim::SearchProgress {
                elapsed: 4,
                total: 6
            })
        );

        let paint = painted(&mut game);

        assert_eq!(paint, painted_prompt_reading("[F] Searching [###--]"));
    }

    #[test]
    fn the_prompt_readout_advances_between_the_press_and_two_ticks_later() {
        let press = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        let (mut pressed, mut clock) = game_beside_a_body();
        tick_with(&mut pressed, &mut clock, &press);
        let (mut game, mut clock) = game_beside_a_body();
        tick_with(&mut game, &mut clock, &press);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        assert_eq!(
            game.sim().search_progress(),
            Some(crate::sim::SearchProgress {
                elapsed: 2,
                total: 6
            })
        );

        let at_press = painted(&mut pressed);
        let later = painted(&mut game);

        assert_eq!(at_press, painted_prompt_reading("[F] Searching [-----]"));
        assert_eq!(later, painted_prompt_reading("[F] Searching [#----]"));
        assert_ne!(at_press, later);
    }

    #[test]
    fn looking_away_mid_search_paints_no_readout() {
        let (mut game, mut clock) = game_beside_a_body();
        let press = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &press);
        tick_with(&mut game, &mut clock, &turn_around());
        assert_eq!(game.sim().search_progress(), None, "the search went on");

        let paint = painted(&mut game);

        assert_eq!(paint, painted(&mut game_beside_a_body_looking_away()));
    }

    /// A fresh game beside a body with the view turned off it, to compare against.
    fn game_beside_a_body_looking_away() -> SearchlightGame {
        let (mut game, mut clock) = game_beside_a_body();
        tick_with(&mut game, &mut clock, &turn_around());
        game
    }

    #[test]
    fn reopening_a_searched_body_paints_no_readout() {
        let (mut game, mut clock) = game_beside_a_body();
        let press = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &press);
        for _ in 0..8 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        assert!(game.sim().looting().is_some(), "the search never finished");
        let closing = SearchlightCommand {
            inventory: Some(InventoryCommand::Close),
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &closing);
        assert_eq!(game.sim().looting(), None, "the screen did not close");
        tick_with(&mut game, &mut clock, &press);

        assert_eq!(game.sim().looting(), Some(0), "the body did not re-open");
        assert_eq!(game.sim().search_progress(), None);
        let paint = painted(&mut game);
        assert_ne!(paint, painted_prompt_reading("[F] Searching [-----]"));
    }

    #[test]
    fn no_search_prompt_shows_once_the_inventory_is_open() {
        let opened_over_the_body = {
            let (mut game, _clock) = game_beside_a_body();
            let events_clock = GameClock::default();
            let mut ctx = EventContext::new(&events_clock, None, None);
            game.route_input(&mut ctx, TAB, true, false);
            assert_eq!(game.screen, Screen::Inventory);
            assert_eq!(game.sim().body_in_view(), Some(0));
            painted(&mut game)
        };
        let opened_looking_away = {
            let (mut game, mut clock) = game_beside_a_body();
            tick_with(&mut game, &mut clock, &turn_around());
            let events_clock = GameClock::default();
            let mut ctx = EventContext::new(&events_clock, None, None);
            game.route_input(&mut ctx, TAB, true, false);
            assert_eq!(game.screen, Screen::Inventory);
            assert_eq!(game.sim().body_in_view(), None);
            painted(&mut game)
        };

        assert!(
            opened_looking_away
                .as_ref()
                .is_some_and(|meshes| !meshes.is_empty())
        );
        assert_eq!(opened_over_the_body, opened_looking_away);
    }

    #[test]
    fn the_inventory_key_does_nothing_while_dead() {
        let (mut game, mut clock) = game_beside_a_body();
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        assert!(game.sim().player_body().is_dead());
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);

        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, Input::Key(Key::I), true, false);

        assert_eq!(game.screen, Screen::Playing);
        assert!(!game.stage.shell().menu_mut().is_open());
        assert_eq!(game.command().inventory, None);
    }

    /// Searches the body of [`game_beside_a_body`] until the sim reports it open.
    fn search_the_body(game: &mut SearchlightGame, clock: &mut GameClock) {
        let using = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(game, clock, &using);
        for _ in 0..30 {
            tick_with(game, clock, &SearchlightCommand::default());
        }
        assert_eq!(game.sim().looting(), Some(0), "the search never finished");
    }

    #[test]
    fn a_search_opening_in_a_frame_is_heard_and_drawn_from_the_view_without_the_look_it_discarded()
    {
        let (mut game, mut clock) = game_beside_a_body();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        search_the_body(&mut game, &mut clock);
        let without_look = game.frame_view(ALPHA).0;
        mouse(&mut game, 200.0, 0.0);
        let mut renderer = SettingsRenderer::default();

        let drawn = draw_frame(&mut game, &mut renderer);

        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(drawn, without_look);
        assert_eq!(
            game.frame_listener(),
            moho_audio::Listener::from_view(drawn)
        );
    }

    #[test]
    fn a_finished_search_opens_the_inventory_with_the_bodys_list() {
        let (mut game, mut clock) = game_beside_a_body();
        assert_eq!(game.screen, Screen::Playing);

        search_the_body(&mut game, &mut clock);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);

        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(
            list_ids_on_top(&game),
            Some(vec![crate::inventory::BODY, crate::inventory::INVENTORY]),
            "the loot screen is the body beside the inventory"
        );
        let mut shell = game.stage.shell();
        let lists = shell
            .menu_mut()
            .top_lists()
            .expect("the inventory shows its lists");
        let body = lists
            .lists
            .iter()
            .find(|list| list.id == crate::inventory::BODY)
            .expect("the body's list is on the screen");
        assert_eq!(body.rows.len(), 1);
    }

    /// Where `list` sits among the lists on top of the screen.
    fn position_of(game: &SearchlightGame, list: ListId) -> usize {
        let mut shell = game.stage.shell();
        let lists = shell.menu_mut().top_lists().expect("the inventory is open");
        lists
            .lists
            .iter()
            .position(|candidate| candidate.id == list)
            .expect("the list is on the screen")
    }

    /// The keys that carry an item held in column `column` of the list at position `from_at` to
    /// the list at `to_at`. A held item steps one cell per key on a grid and leaves it past its
    /// last or first column; a rows list is left by one key. Lists entered on the way hold the
    /// item at their first column.
    fn keys_while_holding(
        game: &SearchlightGame,
        from_at: usize,
        to_at: usize,
        column: usize,
    ) -> Vec<Key> {
        let mut shell = game.stage.shell();
        let lists = &shell
            .menu_mut()
            .top_lists()
            .expect("the inventory is open")
            .lists;
        let rightwards = to_at >= from_at;
        let left: Vec<usize> = if rightwards {
            (from_at..to_at).collect()
        } else {
            (to_at + 1..=from_at).rev().collect()
        };
        left.into_iter()
            .enumerate()
            .flat_map(|(hop, at)| {
                let held_at = if hop == 0 { column } else { 0 };
                let (key, presses) = match (rightwards, &lists[at].layout) {
                    (true, moho_ui_shell::ListLayout::Grid { width }) => {
                        (Key::ArrowRight, usize::from(*width) - held_at)
                    }
                    (true, _) => (Key::ArrowRight, 1),
                    (false, _) => (Key::ArrowLeft, held_at + 1),
                };
                std::iter::repeat_n(key, presses)
            })
            .collect()
    }

    /// Picks the first row of list `from` and drops it on list `to` with the keys, starting from
    /// the list at position `focus`. Returns the position of `to`, where the focus ends.
    fn move_first_row(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        focus: usize,
        from: ListId,
        to: ListId,
    ) -> usize {
        move_row(game, ctx, focus, from, to, 0)
    }

    /// [`move_first_row`] for the row of the first grid row's cell in column `column`: the focus
    /// steps right to it along the row of cells before it is picked.
    fn move_row(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        focus: usize,
        from: ListId,
        to: ListId,
        column: usize,
    ) -> usize {
        let (from_at, to_at) = (position_of(game, from), position_of(game, to));
        let steps = |at: usize, goal: usize| {
            let key = if goal >= at {
                Key::ArrowRight
            } else {
                Key::ArrowLeft
            };
            std::iter::repeat_n(key, at.abs_diff(goal))
        };
        let keys: Vec<Key> = steps(focus, from_at)
            .chain(std::iter::repeat_n(Key::ArrowRight, column))
            .chain([Key::Enter])
            .chain(keys_while_holding(game, from_at, to_at, column))
            .chain([Key::Enter])
            .collect();
        for key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
        to_at
    }

    fn open_body_screen() -> SearchlightGame {
        let (mut game, mut clock) = game_beside_a_body();
        search_the_body(&mut game, &mut clock);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        assert_eq!(game.screen, Screen::Inventory);
        game
    }

    #[test]
    fn a_search_finishing_with_the_gear_screen_open_turns_it_into_the_loot_screen() {
        use crate::inventory::{BODY, INVENTORY};

        let (mut game, mut clock) = game_beside_a_body();
        let clock_for_ctx = GameClock::default();
        let mut ctx = EventContext::new(&clock_for_ctx, None, None);
        let using = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &using);
        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, TAB, false, false);
        assert_eq!(game.screen, Screen::Inventory);
        let before = lists_on_top(&game);

        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        let after = lists_on_top(&game);
        let after_ids = list_ids_on_top(&game);
        game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);

        assert_eq!(before, Some(4), "the gear screen while no body is open");
        assert_eq!(after, Some(2), "the one screen became the loot screen");
        assert_eq!(after_ids, Some(vec![BODY, INVENTORY]));
        assert_eq!(game.screen, Screen::Playing);
        assert!(!game.stage.shell().menu_mut().is_open(), "no screen left");
    }

    /// How many lists the screen on top shows, or `None` when it is not a lists screen.
    fn lists_on_top(game: &SearchlightGame) -> Option<usize> {
        let mut shell = game.stage.shell();
        shell.menu_mut().top_lists().map(|lists| lists.lists.len())
    }

    /// The ids of the lists the screen on top shows, left to right.
    fn list_ids_on_top(game: &SearchlightGame) -> Option<Vec<ListId>> {
        let mut shell = game.stage.shell();
        shell
            .menu_mut()
            .top_lists()
            .map(|lists| lists.lists.iter().map(|list| list.id).collect())
    }

    #[test]
    fn the_inventory_key_opens_the_gear_screen_even_beside_a_body() {
        use crate::inventory::{EQUIPMENT, HANDS, INVENTORY, MAGAZINE_SLOTS};

        let (mut game, _clock) = game_beside_a_body();
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);

        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, TAB, false, false);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);

        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(
            list_ids_on_top(&game),
            Some(vec![HANDS, EQUIPMENT, MAGAZINE_SLOTS, INVENTORY])
        );
    }

    /// A game whose player carries `kg` of ballast against 30 kg of capacity, ticked once.
    fn game_carrying(kg: f32) -> SearchlightGame {
        let config = crate::test_support::carrying(test_config(rifle_from(mag(30, 5)), vec![]), kg);
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        game
    }

    /// The titles of the lists on the top screen and the row labels of each.
    fn character_screen(game: &mut SearchlightGame) -> Vec<(String, Vec<String>)> {
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::K), true, false);
        game.route_input(&mut ctx, Input::Key(Key::K), false, false);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(game, Duration::ZERO);
        let mut shell = game.stage.shell();
        shell
            .menu_mut()
            .top_lists()
            .map(|screen| {
                screen
                    .lists
                    .iter()
                    .map(|list| {
                        let rows = list.rows.iter().map(|row| row.label.clone()).collect();
                        (list.title.clone(), rows)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn character_screen_lists_load_under_movement_speed() {
        let mut game = game_carrying(20.0);

        let screen = character_screen(&mut game);

        let titles: Vec<&str> = screen.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(titles, ["Carry capacity", "Movement speed", "Stamina"]);
        let speed = &screen[1].1;
        assert!(
            speed.contains(&"Load: speed ×0.70".to_owned()),
            "movement speed lists {speed:?}"
        );
    }

    #[test]
    fn the_hud_load_icon_follows_the_sims_load_state() {
        let expected = [
            (15.0, hud::LoadIcon::White),
            (20.0, hud::LoadIcon::Yellow),
            (25.0, hud::LoadIcon::Yellow),
            (30.0, hud::LoadIcon::Red),
        ];

        for (kg, icon) in expected {
            let game = game_carrying(kg);

            assert_eq!(game.load_icon(), icon, "{kg} of 30 kg");
        }
    }

    #[test]
    fn the_hud_paints_the_load_icon_in_the_colour_of_the_load_state() {
        let expected = [
            (15.0, hud::LoadIcon::White),
            (20.0, hud::LoadIcon::Yellow),
            (30.0, hud::LoadIcon::Red),
        ];
        let mut paints = Vec::new();

        for (kg, icon) in expected {
            let mut game = game_carrying(kg);

            let paint = painted(&mut game);

            assert!(paint.is_some(), "{kg} kg: nothing painted");
            assert_eq!(paint, painted_texts(vec![load_text(icon)]), "{kg} kg");
            paints.push(paint);
        }
        assert_ne!(paints[0], paints[1], "white and yellow paint alike");
        assert_ne!(paints[1], paints[2], "yellow and red paint alike");
        assert_ne!(paints[0], paints[2], "white and red paint alike");
    }

    #[test]
    fn the_hud_paints_the_load_icon_white_for_a_player_carrying_nothing() {
        let mut game = game_carrying(0.0);

        let paint = painted(&mut game);

        assert_eq!(game.sim().load_kg(), 0.0);
        assert_eq!(paint, painted_texts(vec![load_text(hud::LoadIcon::White)]));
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

    fn stance_markers_painted(texts: &[PaintedText]) -> Vec<&str> {
        [Stance::Standing, Stance::Crouched, Stance::Prone]
            .map(hud::stance_text)
            .into_iter()
            .filter(|word| is_painted(texts, word))
            .collect()
    }

    #[test]
    fn the_hud_paints_no_stance_marker_for_a_dead_player() {
        let (mut dead, _) = game_with_a_player_dead_away_from_the_spawn();
        let mut living = game_carrying(0.0);

        let dead_texts = texts_painted_at(&mut dead, [800.0, 600.0]);
        let living_texts = texts_painted_at(&mut living, [800.0, 600.0]);

        assert_eq!(dead.screen, Screen::Playing);
        assert_eq!(stance_markers_painted(&living_texts), ["STAND"]);
        assert_eq!(stance_markers_painted(&dead_texts), Vec::<&str>::new());
    }

    #[test]
    fn the_hud_paints_no_stance_marker_on_the_gear_or_pause_screens() {
        let mut gear = game_carrying(0.0);
        open_gear_screen(&mut gear);
        let mut paused = game_carrying(0.0);
        paused.pause();

        let gear_texts = texts_painted_at(&mut gear, [800.0, 600.0]);
        let paused_texts = texts_painted_at(&mut paused, [800.0, 600.0]);

        assert_eq!(paused.screen, Screen::Paused);
        assert_eq!(stance_markers_painted(&gear_texts), Vec::<&str>::new());
        assert_eq!(stance_markers_painted(&paused_texts), Vec::<&str>::new());
    }

    #[test]
    fn the_stance_marker_sits_level_with_the_load_icon_and_past_its_text() {
        let [load_x, load_y] = LOAD_ICON_OFFSET;
        let [stance_x, stance_y] = STANCE_MARKER_OFFSET;

        let load_width = "LOAD".len() as f32 * STRIP_SIZE;

        assert_eq!(stance_y, load_y, "level with the load icon");
        assert!(
            stance_x >= load_x + load_width,
            "the marker starts past the load text"
        );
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

    /// One text the shell painted: what it says and the rectangle it covers, in points.
    struct PaintedText {
        text: String,
        rect: egui::Rect,
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<PaintedText>) {
        match shape {
            egui::Shape::Text(text) => out.push(PaintedText {
                text: text.galley.job.text.clone(),
                rect: text.galley.rect.translate(text.pos.to_vec2()),
            }),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_text(shape, out)),
            _ => {}
        }
    }

    /// Draws a frame of `game`, paints the shell on a window `size` points across and returns
    /// every text on it.
    fn texts_painted_at(game: &mut SearchlightGame, size: [f32; 2]) -> Vec<PaintedText> {
        let mut renderer = SettingsRenderer::default();
        draw_frame(game, &mut renderer);
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0], size[1]),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| game.stage.shell().paint(ui.ctx()));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        output.textures_delta.clear();
        texts
    }

    fn text_named<'a>(texts: &'a [PaintedText], text: &str) -> &'a PaintedText {
        texts
            .iter()
            .find(|painted| painted.text == text)
            .unwrap_or_else(|| {
                let shown: Vec<&str> = texts.iter().map(|t| t.text.as_str()).collect();
                panic!("no painted text {text:?} among {shown:?}")
            })
    }

    fn is_painted(texts: &[PaintedText], text: &str) -> bool {
        texts.iter().any(|painted| painted.text == text)
    }

    /// The titles of the lists on the screen on top, left to right.
    fn titles_on_top(game: &SearchlightGame) -> Vec<String> {
        let mut shell = game.stage.shell();
        let lists = shell
            .menu_mut()
            .top_lists()
            .expect("a lists screen is open");
        lists.lists.iter().map(|list| list.title.clone()).collect()
    }

    fn open_gear_screen(game: &mut SearchlightGame) {
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, TAB, false, false);
        assert_eq!(game.screen, Screen::Inventory);
    }

    /// Tuning where the dead enemy carries one `loot` item of `body_kg`, and the player carries
    /// `carried_kg` of ballast against 30 kg of capacity.
    fn weighed_loot_config(body_kg: f32, carried_kg: f32) -> crate::sim::SimConfig {
        use crate::test_support::{named, weighing};

        let mut config =
            crate::test_support::carrying(test_config(rifle_from(mag(30, 30)), vec![]), carried_kg);
        config.enemy_remains = Remains {
            carried: vec![Item::Other(ItemId::new("loot"))],
            ..Remains::default()
        };
        config
            .carry
            .items
            .insert(ItemId::new("loot"), named("loot", weighing(body_kg)));
        config
    }

    /// A game whose one enemy lies dead 1.5 m ahead, searched, with the loot screen open.
    fn game_looting(config: crate::sim::SimConfig) -> (SearchlightGame, GameClock) {
        game_looting_waves(config, wave_tuning(1))
    }

    /// Like [`game_looting`], on the waves `tuning` sets, which pick the dead enemy's grade.
    fn game_looting_waves(
        mut config: crate::sim::SimConfig,
        tuning: crate::wave::WaveTuning,
    ) -> (SearchlightGame, GameClock) {
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        let body_at = Vec3::new(0.0, 0.0, 1.5);
        let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
        let mode = ArenaMode::new(arena, config, tuning);
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        game.mode.sim_mut().kill_enemy(0);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
        let look = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -pitch,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look);
        search_the_body(&mut game, &mut clock);
        HeadlessLoop::new(LoopConfig::new(60)).advance(&mut game, Duration::ZERO);
        assert_eq!(game.screen, Screen::Inventory);
        (game, clock)
    }

    #[test]
    fn a_searched_body_opens_with_its_list_left_of_the_inventory() {
        use crate::inventory::{BODY, INVENTORY};

        let (mut game, _clock) = game_looting(weighed_loot_config(4.2, 0.0));
        let title_of = |list: ListId| {
            let mut shell = game.stage.shell();
            let lists = shell
                .menu_mut()
                .top_lists()
                .expect("the loot screen is open");
            lists
                .lists
                .iter()
                .find(|candidate| candidate.id == list)
                .expect("the list is on the screen")
                .title
                .clone()
        };
        let (body_title, inventory_title) = (title_of(BODY), title_of(INVENTORY));

        let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

        let body = text_named(&texts, &body_title).rect.center().x;
        let inventory = text_named(&texts, &inventory_title).rect.center().x;
        assert!(body < 640.0, "the body's title is left of centre at {body}");
        assert!(
            inventory > 640.0,
            "the inventory's title is right of centre at {inventory}"
        );
    }

    #[test]
    fn a_searched_novice_opens_a_loot_screen_headed_novice() {
        let tuning = wave_tuning(1).with_mix(searchlight_rules::GradeMix::only(Grade::Novice));
        let (game, _clock) = game_looting_waves(weighed_loot_config(4.2, 0.0), tuning);

        assert_eq!(titles_on_top(&game), ["Novice", "Inventory"]);
    }

    #[test]
    fn the_loot_screen_paints_both_weight_lines() {
        let (mut game, _clock) = game_looting(weighed_loot_config(4.2, 20.0));

        let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

        let body = text_named(&texts, "4.2 kg");
        let load = text_named(&texts, "20.0 of 30.0 kg");
        let marks = text_named(&texts, "slowed 18.0 · no sprint 24.0 · cannot move 30.0");
        for (line, list) in [(body, 0), (load, 1), (marks, 1)] {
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
        assert!(
            load.rect.max.y <= marks.rect.min.y + 1.0,
            "the load line sits over the thresholds line"
        );
    }

    #[test]
    fn taking_a_one_kilo_item_moves_both_weight_lines() {
        use crate::inventory::{BODY, INVENTORY};

        let (mut game, mut clock) = game_looting(weighed_loot_config(1.0, 10.0));
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let before = texts_painted_at(&mut game, [1280.0, 720.0]);

        move_first_row(&mut game, &mut ctx, 0, BODY, INVENTORY);
        tick_and_frame(&mut game, &mut clock);
        let after = texts_painted_at(&mut game, [1280.0, 720.0]);

        assert!(is_painted(&before, "1.0 kg"), "the body weighs 1.0 kg");
        assert!(
            is_painted(&before, "10.0 of 30.0 kg"),
            "the player carries 10.0"
        );
        assert!(is_painted(&after, "0.0 kg"), "the body lost the kilo");
        assert!(
            is_painted(&after, "11.0 of 30.0 kg"),
            "the player gained it"
        );
        assert!(!is_painted(&after, "1.0 kg"));
        assert!(!is_painted(&after, "10.0 of 30.0 kg"));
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
    fn taking_every_item_leaves_the_body_at_zero_and_raises_the_load_by_the_remains_weight() {
        use crate::inventory::{BODY, INVENTORY};
        use crate::test_support::{named, weighing};

        let mut config = weighed_loot_config(1.5, 10.0);
        config.enemy_remains = Remains {
            carried: vec![
                Item::Other(ItemId::new("loot")),
                Item::Other(ItemId::new("more_loot")),
            ],
            ..Remains::default()
        };
        config
            .carry
            .items
            .insert(ItemId::new("more_loot"), named("more loot", weighing(2.7)));
        let (mut game, mut clock) = game_looting(config);
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let before = texts_painted_at(&mut game, [1280.0, 720.0]);

        let mut focus = 0;
        for _ in 0..2 {
            focus = move_first_row(&mut game, &mut ctx, focus, BODY, INVENTORY);
            tick_and_frame(&mut game, &mut clock);
        }
        let after = texts_painted_at(&mut game, [1280.0, 720.0]);

        assert!(is_painted(&before, "4.2 kg"), "the body weighs 4.2 kg");
        assert!(is_painted(&before, "10.0 of 30.0 kg"));
        assert!(is_painted(&after, "0.0 kg"), "the body is empty");
        assert!(
            is_painted(&after, "14.2 of 30.0 kg"),
            "the load rose by the full 4.2 kg"
        );
    }

    #[test]
    fn a_player_over_capacity_sees_the_real_load_on_both_screens() {
        let (mut loot, _clock) = game_looting(weighed_loot_config(1.0, 33.0));
        let mut gear = game_carrying(33.0);
        open_gear_screen(&mut gear);

        let on_loot = texts_painted_at(&mut loot, [1280.0, 720.0]);
        let on_gear = texts_painted_at(&mut gear, [1280.0, 720.0]);

        assert!(is_painted(&on_loot, "33.0 of 30.0 kg"));
        assert!(is_painted(&on_gear, "33.0 of 30.0 kg"));
    }

    #[test]
    fn no_loot_or_gear_screen_text_overlaps_at_720p_and_1080p() {
        for size in [[1280.0, 720.0], [1920.0, 1080.0]] {
            let (mut loot, _clock) = game_looting(weighed_loot_config(4.2, 20.0));
            let mut gear = game_carrying(20.0);
            open_gear_screen(&mut gear);

            for (screen, game) in [("loot", &mut loot), ("gear", &mut gear)] {
                let texts = texts_painted_at(game, size);

                for (at, first) in texts.iter().enumerate() {
                    for second in &texts[at + 1..] {
                        assert!(
                            !first.rect.intersects(second.rect),
                            "{screen} screen at {size:?}: {:?} {:?} overlaps {:?} {:?}",
                            first.text,
                            first.rect,
                            second.text,
                            second.rect
                        );
                    }
                }
            }
        }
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
    fn character_screen_lists_no_load_under_movement_speed_for_a_fine_player() {
        let mut game = game_carrying(15.0);

        let screen = character_screen(&mut game);

        let speed: Vec<&String> = screen
            .iter()
            .filter(|(title, _)| title == "Movement speed")
            .flat_map(|(_, rows)| rows)
            .collect();
        assert!(!screen.is_empty(), "the character screen did not open");
        assert!(
            speed.iter().all(|row| !row.starts_with("Load")),
            "{speed:?}"
        );
    }

    fn key_press(game: &mut SearchlightGame, key: Key) -> Routing {
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let routing = game.route_input(&mut ctx, Input::Key(key), true, false);
        game.route_input(&mut ctx, Input::Key(key), false, false);
        routing
    }

    fn advance_a_frame(game: &mut SearchlightGame) {
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(game, Duration::ZERO);
    }

    /// The row labels of the list titled `title` on the top screen.
    fn rows_of(game: &SearchlightGame, title: &str) -> Vec<String> {
        let mut shell = game.stage.shell();
        shell
            .menu_mut()
            .top_lists()
            .and_then(|screen| screen.lists.iter().find(|list| list.title == title))
            .map(|list| list.rows.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn typing_k_into_the_console_does_not_open_the_character_screen() {
        let mut game = game();
        let clock = GameClock::default();
        open_the_console(&mut game, &clock);

        let routing = key_press(&mut game, Key::K);
        advance_a_frame(&mut game);

        assert_eq!(routing, Routing::Console);
        assert_eq!(game.screen, Screen::Playing);
        assert!(game.stage.shell().menu_mut().top_lists().is_none());
    }

    #[test]
    fn the_character_key_does_nothing_while_paused() {
        let mut game = game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);

        key_press(&mut game, Key::K);
        advance_a_frame(&mut game);

        assert_eq!(game.screen, Screen::Paused);
        assert!(game.stage.shell().menu_mut().top_lists().is_none());
    }

    #[test]
    fn the_character_key_does_nothing_while_dead() {
        let (mut game, mut clock) = game_beside_a_body();
        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        assert!(game.sim().player_body().is_dead());

        key_press(&mut game, Key::K);
        advance_a_frame(&mut game);

        assert_eq!(game.screen, Screen::Playing);
        assert!(!game.stage.shell().menu_mut().is_open());
    }

    #[test]
    fn dying_with_the_character_screen_open_closes_it() {
        let (mut game, mut clock) = game_beside_a_body();
        key_press(&mut game, Key::K);
        advance_a_frame(&mut game);
        assert_eq!(game.screen, Screen::Character);

        game.mode.sim_mut().kill_player();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        advance_a_frame(&mut game);

        assert_eq!(game.screen, Screen::Playing);
        assert!(!game.stage.shell().menu_mut().is_open());
    }

    #[test]
    fn an_open_character_screen_sends_no_movement_fire_or_look_but_keeps_the_host_levels() {
        let mut game = game();
        game.god_mode = true;
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        game.route_input(&mut ctx, Input::Key(Key::K), true, false);
        assert_eq!(game.screen, Screen::Character);

        press(game.input_mut(), SearchlightAction::Fire);
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion {
                delta: (40.0, 30.0),
            }),
        );
        let command = game.command();

        assert_eq!(command.movement.forward, 0.0);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert!(!command.fire);
        assert!(command.god_mode);
    }

    /// Like [`game_beside_a_body`], with the player carrying `kg` of ballast.
    fn game_beside_a_body_carrying(kg: f32) -> (SearchlightGame, GameClock) {
        let mut config =
            crate::test_support::carrying(test_config(rifle_from(mag(30, 30)), vec![]), kg);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config.enemy_remains = Remains::default();
        let body_at = Vec3::new(0.0, 0.0, 1.5);
        let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
        let mode = ArenaMode::new(arena, config, wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        game.mode.sim_mut().kill_enemy(0);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
        let look = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -pitch,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look);
        game.mode.drain_feedback();
        (game, clock)
    }

    #[test]
    fn the_character_screen_drops_the_load_row_when_the_sim_lightens_the_player() {
        let (mut game, mut clock) = game_beside_a_body_carrying(20.0);
        key_press(&mut game, Key::K);
        advance_a_frame(&mut game);
        let before = rows_of(&game, "Movement speed");
        let using = SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &using);
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        assert_eq!(game.sim().looting(), Some(0), "the search never finished");
        assert_eq!(game.screen, Screen::Character);
        let unchanged = rows_of(&game, "Movement speed");

        let unload = SearchlightCommand {
            inventory: Some(InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::Body,
            }),
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &unload);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        advance_a_frame(&mut game);
        let after = rows_of(&game, "Movement speed");

        assert!(
            before.contains(&"Load: speed ×0.70".to_owned()),
            "{before:?}"
        );
        assert_eq!(unchanged, before);
        assert!(
            after.iter().all(|row| !row.starts_with("Load")),
            "{after:?}"
        );
    }

    /// The inventory screen open on a body that carried a magazine and then a rag, and the
    /// clock its ticks are run on.
    fn body_screen_carrying_a_magazine_then_a_rag() -> (SearchlightGame, GameClock) {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config.enemy_remains = Remains {
            carried: vec![
                Item::Magazine(mag(30, 30)),
                Item::Other(searchlight_rules::ItemId::new("rag")),
            ],
            ..Remains::default()
        };
        let body_at = Vec3::new(0.0, 0.0, 1.5);
        let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
        let mode = ArenaMode::new(arena, config, wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        game.mode.sim_mut().kill_enemy(0);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
        let look = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -pitch,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look);
        search_the_body(&mut game, &mut clock);
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.advance(&mut game, Duration::ZERO);
        assert_eq!(game.screen, Screen::Inventory);
        (game, clock)
    }

    /// Takes the queued command, runs one tick on it, and lets a frame rebuild the lists.
    fn tick_and_frame(game: &mut SearchlightGame, clock: &mut GameClock) {
        let command = game.command();
        tick_with(game, clock, &command);
        HeadlessLoop::new(LoopConfig::new(60)).advance(game, Duration::ZERO);
    }

    /// The labels of every row of list `list` on the screen on top.
    fn row_labels(game: &SearchlightGame, list: ListId) -> Vec<String> {
        let mut shell = game.stage.shell();
        let lists = shell.menu_mut().top_lists().expect("the inventory is open");
        lists
            .lists
            .iter()
            .find(|candidate| candidate.id == list)
            .expect("the list is on the screen")
            .rows
            .iter()
            .map(|row| row.label.clone())
            .collect()
    }

    fn tap_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
        for &key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
    }

    #[test]
    fn look_sampled_on_the_press_tick_is_unscaled_and_on_the_release_tick_scaled() {
        let mut renderer = SettingsRenderer::default();
        let mut plain = turning_game(false);
        mouse(&mut plain, 120.0, 40.0);
        draw_frame(&mut plain, &mut renderer);
        let plain = plain.command().movement;
        let mut game = turning_game(false);
        hold_aim(&mut game);
        mouse(&mut game, 120.0, 40.0);
        draw_frame(&mut game, &mut renderer);

        let on_press = game.command().movement;
        mouse(&mut game, 120.0, 40.0);
        draw_frame(&mut game, &mut renderer);
        release_aim(&mut game);
        let on_release = game.command().movement;

        assert!(plain.yaw_delta.abs() > 0.1, "{plain:?}");
        assert_eq!(on_press, plain, "sampled before aim was read");
        assert!(
            (on_release.yaw_delta - plain.yaw_delta / 10.0).abs() < 1e-6,
            "{on_release:?} vs {plain:?}"
        );
        assert!(
            (on_release.pitch_delta - plain.pitch_delta / 10.0).abs() < 1e-6,
            "{on_release:?} vs {plain:?}"
        );
    }

    #[test]
    fn tick_lands_on_the_drawn_view_while_aiming() {
        const MOTION: [(f64, f64); 3] = [(120.0, 40.0), (-30.0, 80.0), (200.0, -150.0)];
        let mut game = turning_game(false);
        hold_aim(&mut game);
        game.command();
        let mut renderer = SettingsRenderer::default();
        draw_frame(&mut game, &mut renderer);
        let start = game.sim().player();

        for (dx, dy) in MOTION {
            mouse(&mut game, dx, dy);
            draw_frame(&mut game, &mut renderer);
        }
        let drawn = *renderer.views.last().expect("a frame began");
        let (look_x, look_y) = game.input.pending_look();
        let (turn_x, turn_y) = (-look_x / 10.0, -look_y / 10.0);
        let scaled = first_person_view(
            &game.previous,
            &game.sim().player(),
            ALPHA,
            (turn_x, turn_y),
        )
        .view_matrix();
        let unscaled = expected_view(&game);
        tick_once(&mut game);

        assert!(look_x.abs() > 0.1, "the frames sampled no look");
        assert!(
            forward_of(drawn).distance(forward_of(scaled)) < 1e-5,
            "the frame did not draw the scaled look"
        );
        assert!(
            forward_of(drawn).distance(forward_of(unscaled)) > 1e-3,
            "the frame drew the unscaled look"
        );
        let landed = game.sim().player();
        assert!(
            (landed.yaw - (start.yaw + turn_x)).abs() < 1e-6,
            "{landed:?}"
        );
        assert!(
            (landed.pitch - (start.pitch + turn_y)).abs() < 1e-6,
            "{landed:?}"
        );
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
    }

    /// The commands of a session on the range with a shot at the dummy, the hits it caused as
    /// `(tick, point)`, and the field of view the last frame drew with. Aim is held from the first
    /// tick when `aiming`.
    fn range_session(aiming: bool) -> (Vec<SearchlightCommand>, Vec<(usize, Vec3)>, f32) {
        let mut game = range_game(0);
        game.simple = true;
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        game.mode.drain_feedback();
        let (mut commands, mut hits) = (Vec::new(), Vec::new());

        for tick in 0..20 {
            if aiming && tick == 0 {
                hold_aim(&mut game);
            }
            if tick == 3 {
                press(game.input_mut(), SearchlightAction::Fire);
            }
            if tick == 4 {
                match SearchlightAction::Fire.default_bindings()[0].input {
                    Input::Mouse(button) => game.input_mut().mouse_button(button, false),
                    other => panic!("Fire defaults to {other:?}"),
                }
            }
            let command = game.command();
            commands.push(command);
            tick_with(&mut game, &mut clock, &command);
            hits.extend(game.mode.drain_feedback().into_iter().filter_map(
                |feedback| match feedback {
                    Feedback::Hit { point, .. } => Some((tick, point)),
                    _ => None,
                },
            ));
        }
        let fov = drawn_play_fov(&mut game, &mut ProjectionRenderer::default());
        (commands, hits, fov)
    }

    #[test]
    fn commands_recorded_while_aiming_replay_to_the_same_hits_without_aim() {
        let (recorded, aimed_hits, aimed_fov) = range_session(true);
        let mut replay = range_game(0);
        replay.simple = true;
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut replay, &mut clock);
        replay.mode.drain_feedback();
        let mut replayed_hits = Vec::new();

        for (tick, command) in recorded.iter().enumerate() {
            tick_with(&mut replay, &mut clock, command);
            replayed_hits.extend(
                replay
                    .mode
                    .drain_feedback()
                    .into_iter()
                    .filter_map(|feedback| match feedback {
                        Feedback::Hit { point, .. } => Some((tick, point)),
                        _ => None,
                    }),
            );
        }
        let replay_fov = drawn_play_fov(&mut replay, &mut ProjectionRenderer::default());
        let (unaimed_commands, unaimed_hits, _) = range_session(false);

        assert!(!aimed_hits.is_empty(), "no shot hit the dummy");
        assert!(
            (aimed_fov - aimed_degrees(75.0, 10.0)).abs() < 1e-3,
            "the recorded game never aimed: {aimed_fov}"
        );
        assert!((replay_fov - 75.0).abs() < 1e-3, "{replay_fov}");
        assert_eq!(replayed_hits, aimed_hits);
        assert_eq!(recorded, unaimed_commands, "aim changed a command");
        assert_eq!(aimed_hits, unaimed_hits);
    }

    #[test]
    fn zoom_command_sets_the_aimed_field_of_view_and_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, path) = settings_in(&dir);
        let mut game = game().with_debug_settings(settings);
        let mut renderer = ProjectionRenderer::default();

        type_into_console(&game, "zoom 5");
        game.command();
        let reply = console_lines(&game).last().cloned();
        hold_aim(&mut game);
        game.command();
        let aimed = drawn_play_fov(&mut game, &mut renderer);
        let (reloaded, warnings) = Prefs::load_from(&path);
        let mut relaunched = game_with_debug(reloaded, &path);
        hold_aim(&mut relaunched);
        relaunched.command();
        let after_relaunch = drawn_play_fov(&mut relaunched, &mut renderer);

        assert_eq!(reply.as_deref(), Some("Zoom: 5x"));
        assert!(
            (aimed - aimed_degrees(75.0, 5.0)).abs() < 1e-3,
            "aimed: {aimed}"
        );
        assert_eq!(warnings, vec![]);
        assert_eq!(
            DebugSettings::new(Prefs::load_from(&path).0, path.clone()).zoom(),
            zoom_factor(5.0)
        );
        assert!(
            (after_relaunch - aimed_degrees(75.0, 5.0)).abs() < 1e-3,
            "after a relaunch: {after_relaunch}"
        );
    }

    /// A game on the flat arena started from `prefs` saved at `path`.
    fn game_with_debug(prefs: Prefs, path: &Path) -> SearchlightGame {
        game().with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
    }

    #[test]
    fn a_refused_zoom_keeps_the_previous_magnification() {
        let mut game = game();
        let mut renderer = ProjectionRenderer::default();
        type_into_console(&game, "zoom 5");
        game.command();

        for line in ["zoom 13", "zoom 0", "zoom x", "zoom"] {
            type_into_console(&game, line);
            game.command();
        }
        hold_aim(&mut game);
        game.command();
        let aimed = drawn_play_fov(&mut game, &mut renderer);

        assert!(
            (aimed - aimed_degrees(75.0, 5.0)).abs() < 1e-3,
            "aimed: {aimed}"
        );
    }

    #[test]
    fn opening_the_console_drops_aim() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut renderer = ProjectionRenderer::default();
        hold_aim(&mut game);
        game.command();
        let aimed = drawn_play_fov(&mut game, &mut renderer);

        open_the_console(&mut game, &clock);
        game.command();
        let behind_the_console = drawn_play_fov(&mut game, &mut renderer);
        let mut ctx = EventContext::new(&clock, None, None);
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        let resumed = drawn_play_fov(&mut game, &mut renderer);

        assert!(aimed < 10.0, "the view was never zoomed: {aimed}");
        assert!(
            (behind_the_console - 75.0).abs() < 1e-3,
            "behind the console: {behind_the_console}"
        );
        assert_eq!(routing, Routing::Closed);
        assert!((resumed - 75.0).abs() < 1e-3, "resumed: {resumed}");
    }

    #[test]
    fn opening_the_console_while_aiming_keeps_the_drawn_look_and_the_tick_lands_on_it() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut renderer = SettingsRenderer::default();
        hold_aim(&mut game);
        game.command();
        let start = game.sim().player();
        mouse(&mut game, 120.0, 40.0);
        let before = draw_frame(&mut game, &mut renderer);
        let (look_x, look_y) = game.input.pending_look();

        open_the_console(&mut game, &clock);
        game.command();
        let behind_the_console = draw_frame(&mut game, &mut renderer);
        let mut ctx = EventContext::new(&clock, None, None);
        let routing = game.route_input(&mut ctx, BACKTICK, true, false);
        let resumed = draw_frame(&mut game, &mut renderer);
        tick_once(&mut game);

        assert!(look_x.abs() > 0.1, "the frames sampled no look");
        assert_eq!(routing, Routing::Closed);
        assert!(
            forward_of(before).distance(forward_of(behind_the_console)) < 1e-5,
            "the view jumped behind the console"
        );
        assert!(
            forward_of(before).distance(forward_of(resumed)) < 1e-5,
            "the view jumped on resume"
        );
        let landed = game.sim().player();
        assert!(
            (landed.yaw - (start.yaw - look_x / 10.0)).abs() < 1e-6,
            "{landed:?}"
        );
        assert!(
            (landed.pitch - (start.pitch - look_y / 10.0)).abs() < 1e-6,
            "{landed:?}"
        );
    }

    #[test]
    fn zooming_from_the_console_does_not_rescale_the_look_already_drawn() {
        let mut game = turning_game(false);
        let clock = GameClock::default();
        let mut renderer = SettingsRenderer::default();
        hold_aim(&mut game);
        game.command();
        let start = game.sim().player();
        mouse(&mut game, 120.0, 40.0);
        let before = draw_frame(&mut game, &mut renderer);
        let (look_x, look_y) = game.input.pending_look();

        open_the_console(&mut game, &clock);
        game.command();
        type_into_console(&game, "zoom 2");
        game.command();
        let behind_the_console = draw_frame(&mut game, &mut renderer);
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, BACKTICK, true, false);
        tick_once(&mut game);

        assert!(look_x.abs() > 0.1, "the frames sampled no look");
        assert!(
            forward_of(before).distance(forward_of(behind_the_console)) < 1e-5,
            "the view jumped when the zoom changed"
        );
        let landed = game.sim().player();
        assert!(
            (landed.yaw - (start.yaw - look_x / 10.0)).abs() < 1e-6,
            "{landed:?}"
        );
        assert!(
            (landed.pitch - (start.pitch - look_y / 10.0)).abs() < 1e-6,
            "{landed:?}"
        );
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

    /// Runs a frame with no renderer; the scene's markers are placed all the same.
    fn frame_headless(game: &mut SearchlightGame) {
        let clock = GameClock::default();
        let mut ctx = FrameContext::new(TICK, &clock, None, None);
        game.frame(&mut ctx, ALPHA);
    }

    /// The outlines the scene would draw, as the renderer inflates them; hit volumes are
    /// outlines, never fills.
    fn outlines_drawn(game: &mut SearchlightGame) -> Vec<moho_render_api::MarkerGpu> {
        let draws = game.stage.scene.markers_mut().draws(Vec3::ZERO);
        assert!(draws.fills.is_empty(), "hit volumes drew fills");
        draws.outlines
    }

    fn run_hitvolumes(game: &mut SearchlightGame) {
        type_into_console(game, "hitvolumes");
        game.command();
    }

    /// The world-axis bounds of `volume` on a body at `position` turned `yaw`, from its eight
    /// oriented corners.
    fn corner_bounds(position: Vec3, yaw: f32, volume: &HitVolume) -> (Vec3, Vec3) {
        let facing = Quat::from_rotation_y(yaw);
        (0..8_u32)
            .map(|bits| {
                let sign = |bit: u32| if bits & bit == 0 { -1.0 } else { 1.0 };
                let corner = volume.half_extents * Vec3::new(sign(1), sign(2), sign(4));
                position + facing * (volume.offset + volume.rotation * corner)
            })
            .fold((Vec3::MAX, Vec3::MIN), |(min, max), corner| {
                (min.min(corner), max.max(corner))
            })
    }

    fn is_outline_of(outline: &moho_render_api::MarkerGpu, bounds: (Vec3, Vec3)) -> bool {
        let grow = Vec3::splat(moho_renderer::MARKER_INFLATE);
        Vec3::from_slice(&outline.min[..3]).abs_diff_eq(bounds.0 - grow, 1e-3)
            && Vec3::from_slice(&outline.max[..3]).abs_diff_eq(bounds.1 + grow, 1e-3)
    }

    fn outlined(outlines: &[moho_render_api::MarkerGpu], bounds: (Vec3, Vec3)) -> bool {
        outlines
            .iter()
            .any(|outline| is_outline_of(outline, bounds))
    }

    const DUMMY_SPAWN: Vec3 = Vec3::new(-8.0, 0.0, 4.0);

    /// A level with one dummy and three enemies, none of them the player.
    fn game_with_a_dummy_and_three_enemies() -> SearchlightGame {
        let mut arena = (*arena_with(
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[
                Vec3::new(-3.0, 0.0, 4.0),
                Vec3::new(3.0, 0.0, 4.0),
                Vec3::new(9.0, 0.0, 4.0),
            ],
            &[Vec3::new(13.0, 0.0, 4.0)],
        ))
        .clone();
        arena.dummy_spawns = vec![DUMMY_SPAWN];
        let mut mode = ArenaMode::without_waves(
            Arc::new(arena),
            test_config(rifle_from(mag(30, 30)), vec![]),
        );
        for marker in 0..3 {
            mode.sim_mut()
                .spawn_enemy(marker, Grade::default())
                .expect("the marker is free");
        }
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_arena(Vec::new(), &[DUMMY_SPAWN])
    }

    #[test]
    fn hit_volume_outlines_are_off_at_launch() {
        let mut game = game_with_a_dummy_and_three_enemies();

        frame_headless(&mut game);

        assert!(outlines_drawn(&mut game).is_empty());
    }

    #[test]
    fn the_hitvolumes_command_shows_then_hides_outlines_for_every_character() {
        let mut game = game_with_a_dummy_and_three_enemies();
        frame_headless(&mut game);
        let before = outlines_drawn(&mut game).len();

        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let shown = outlines_drawn(&mut game).len();
        let after_on = console_lines(&game);
        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let hidden = outlines_drawn(&mut game).len();
        let after_off = console_lines(&game);

        assert_eq!(before, 0);
        assert_eq!(shown, 6 * 5, "the player, a dummy and three enemies");
        assert_eq!(hidden, 0);
        assert_eq!(after_on.last().map(String::as_str), Some("Hit volumes: on"));
        assert_eq!(
            after_off.last().map(String::as_str),
            Some("Hit volumes: off")
        );
    }

    #[test]
    fn outlines_cover_the_player_and_every_living_enemy() {
        let mut game = game_with_a_dummy_and_three_enemies();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let all_alive = outlines_drawn(&mut game).len();

        game.mode.sim_mut().kill_enemy(1);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        frame_headless(&mut game);
        let outlines = outlines_drawn(&mut game);

        let sim = game.sim();
        let body = sim.character_body();
        assert_eq!(all_alive, 6 * 5);
        assert!(sim.enemy_state(1).is_none(), "the enemy died");
        assert_eq!(outlines.len(), 6 * 4, "the dead enemy still has outlines");
        let player = sim.player();
        for volume in sim.player_hit_volumes() {
            let bounds = corner_bounds(player.position, player.yaw, volume);
            assert!(outlined(&outlines, bounds), "player {volume:?}");
        }
        for index in [0, 2] {
            let enemy = sim.enemy_state(index).expect("the enemy lives");
            for volume in dummy_hit_volumes_of(body, 0) {
                let bounds = corner_bounds(enemy.position, enemy.yaw, &volume);
                assert!(outlined(&outlines, bounds), "enemy {index} {volume:?}");
            }
        }
        let (target, centre) = dummy_at(body, 0, DUMMY_SPAWN);
        for volume in dummy_hit_volumes_of(body, target) {
            let bounds = corner_bounds(centre, 0.0, &volume);
            assert!(outlined(&outlines, bounds), "dummy {volume:?}");
        }
    }

    #[test]
    fn outline_markers_follow_the_leaned_volumes() {
        let mut game = game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let upright = outlines_drawn(&mut game);
        let lean_right = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &lean_right);
        }

        frame_headless(&mut game);
        let leaned = outlines_drawn(&mut game);

        let sim = game.sim();
        let player = sim.player();
        let right = lean_offset(player.yaw, 1.0).normalize();
        let upright_volumes = dummy_hit_volumes_of(sim.character_body(), 0);
        assert_eq!(upright.len(), 6);
        assert_eq!(leaned.len(), 6);
        for (slot, volume) in sim.player_hit_volumes().iter().enumerate() {
            let at_rest = corner_bounds(player.position, player.yaw, &upright_volumes[slot]);
            let now = corner_bounds(player.position, player.yaw, volume);
            assert!(outlined(&upright, at_rest), "slot {slot} upright");
            assert!(outlined(&leaned, now), "slot {slot} leaned");
            let slide = ((now.0 + now.1) - (at_rest.0 + at_rest.1)) / 2.0;
            if slot < 4 {
                assert!(slide.dot(right) > 0.05, "slot {slot} slid {slide:?}");
                assert!(!outlined(&leaned, at_rest), "slot {slot} stayed upright");
            } else {
                assert!(outlined(&leaned, at_rest), "the legs stay");
            }
        }
    }

    #[test]
    fn a_picked_row_survives_a_tick_before_it_is_dropped() {
        use crate::inventory::{BODY, INVENTORY};

        let mut game = open_body_screen();
        let mut clock = GameClock::default();
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let (body_at, inventory_at) = (position_of(&game, BODY), position_of(&game, INVENTORY));

        tap_keys(&mut game, &mut ctx, &vec![Key::ArrowRight; body_at]);
        tap_keys(&mut game, &mut ctx, &[Key::Enter]);
        for _ in 0..3 {
            tick_and_frame(&mut game, &mut clock);
        }
        let towards_inventory = keys_while_holding(&game, body_at, inventory_at, 0);
        tap_keys(&mut game, &mut ctx, &towards_inventory);
        tap_keys(&mut game, &mut ctx, &[Key::Enter]);
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Move {
                from: Source::BodyCarried(0),
                to: Place::Inventory,
            })
        );
        assert!(matches!(
            game.sim().loadout().inventory(),
            [Item::Magazine(_)]
        ));
    }

    #[test]
    fn after_a_move_the_rows_shift_and_the_next_move_takes_the_next_item() {
        use crate::inventory::{BODY, INVENTORY};

        let (mut game, mut clock) = body_screen_carrying_a_magazine_then_a_rag();
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let before = (row_labels(&game, BODY), row_labels(&game, INVENTORY));

        let focus = move_row(&mut game, &mut ctx, 0, BODY, INVENTORY, 1);
        tick_and_frame(&mut game, &mut clock);
        let between = (row_labels(&game, BODY), row_labels(&game, INVENTORY));
        move_first_row(&mut game, &mut ctx, focus, BODY, INVENTORY);
        tick_and_frame(&mut game, &mut clock);

        assert_eq!((before.0.len(), before.1.len()), (2, 0));
        assert_eq!((between.0.len(), between.1.len()), (1, 1));
        assert_eq!(between.0, ["rag"], "the rag is now the first row");
        assert!(matches!(
            game.sim().loadout().inventory(),
            [Item::Magazine(_), Item::Other(rag)] if rag.as_str() == "rag"
        ));
        assert!(row_labels(&game, BODY).is_empty());
    }

    #[test]
    fn a_body_left_behind_keeps_its_list_but_refuses_moves() {
        use crate::inventory::{BODY, INVENTORY};

        let (mut game, mut clock) = body_screen_carrying_a_magazine_then_a_rag();
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let backing_away = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..90 {
            tick_with(&mut game, &mut clock, &backing_away);
        }
        tick_and_frame(&mut game, &mut clock);
        let before = (row_labels(&game, BODY), row_labels(&game, INVENTORY));
        let loadout = game.sim().loadout().clone();

        move_first_row(&mut game, &mut ctx, 0, BODY, INVENTORY);
        tick_and_frame(&mut game, &mut clock);

        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(before.0.len(), 2, "the body's list is still shown");
        assert_eq!(
            (row_labels(&game, BODY), row_labels(&game, INVENTORY)),
            before
        );
        assert_eq!(game.sim().loadout(), &loadout);
    }

    #[test]
    fn picking_wear_on_a_gear_screen_rig_row_queues_a_wear() {
        use crate::inventory::INVENTORY;

        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.carry.items.insert(
            ItemId::new("rig_five"),
            ItemDef {
                class: ItemClass::Gear,
                kind: ItemKind::Rig(crate::test_support::rig_spec(5)),
                ..crate::test_support::weighing(0.0)
            },
        );
        config.loadout = config.loadout.with_inventory(vec![
            Item::Other(ItemId::new("bandage")),
            Item::Rig(ItemId::new("rig_five")),
        ]);
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 1.5)],
            &[Vec3::new(0.0, 0.0, 10.0)],
        );
        let mode = ArenaMode::new(arena, config, wave_tuning(1));
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, TAB, false, false);
        assert_eq!(game.screen, Screen::Inventory);
        let inventory_at = position_of(&game, INVENTORY);

        tap_keys(
            &mut game,
            &mut ctx,
            &[
                vec![Key::ArrowRight; inventory_at],
                vec![Key::ArrowDown, Key::Space, Key::Enter],
            ]
            .concat(),
        );
        let command = game.command();

        assert_eq!(command.inventory, Some(InventoryCommand::Wear { from: 1 }));
    }

    /// A game on the gear screen carrying `inventory`, knowing the test rounds, with the focus on
    /// the inventory list's first row.
    fn gear_screen_carrying(inventory: Vec<Item>) -> (SearchlightGame, GameClock) {
        use crate::inventory::INVENTORY;
        use crate::test_support::with_round_defs;

        let mut config = with_round_defs(test_config(rifle_from(mag(30, 30)), vec![]));
        config.loadout = config.loadout.with_inventory(inventory);
        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, TAB, false, false);
        assert_eq!(game.screen, Screen::Inventory);
        let inventory_at = position_of(&game, INVENTORY);
        tap_keys(&mut game, &mut ctx, &vec![Key::ArrowRight; inventory_at]);
        (game, clock)
    }

    /// Picks `Load` on the focused magazine row with the keys.
    fn pick_load_on_the_focused_row(game: &mut SearchlightGame) {
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        tap_keys(game, &mut ctx, &[Key::Space, Key::Enter]);
    }

    fn gear_keys(game: &mut SearchlightGame, keys: &[Key]) {
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        tap_keys(game, &mut ctx, keys);
    }

    #[test]
    fn a_wear_on_a_row_out_of_range_or_on_a_list_that_is_not_the_inventory_queues_nothing() {
        use crate::inventory::{EQUIPMENT, INVENTORY, MAGAZINE_SLOTS};

        let (mut game, _clock) =
            gear_screen_carrying(vec![Item::Other(searchlight_rules::ItemId::new("rag"))]);

        game.queue_wear(1, INVENTORY);
        game.queue_wear(u32::MAX, INVENTORY);
        game.queue_wear(0, EQUIPMENT);
        game.queue_wear(0, MAGAZINE_SLOTS);

        assert_eq!(game.queued_inventory, None);
    }

    #[test]
    fn picking_load_then_a_box_row_queues_a_load() {
        let (mut game, _clock) = gear_screen_carrying(vec![
            Item::Magazine(mag(30, 0)),
            crate::test_support::ammo_box("test_round", 5),
        ]);

        gear_keys(&mut game, &[Key::ArrowRight]);
        pick_load_on_the_focused_row(&mut game);
        gear_keys(&mut game, &[Key::ArrowLeft, Key::Enter]);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Load {
                magazine: Source::Inventory(0),
                from: 1,
            })
        );
        assert_eq!(game.stage.status, "");
    }

    #[test]
    fn picking_load_then_a_box_of_another_caliber_says_so_and_queues_nothing() {
        let (mut game, _clock) = gear_screen_carrying(vec![
            Item::Magazine(mag(30, 0)),
            crate::test_support::ammo_box("test_round_other", 5),
        ]);

        gear_keys(&mut game, &[Key::ArrowRight]);
        pick_load_on_the_focused_row(&mut game);
        gear_keys(&mut game, &[Key::ArrowLeft, Key::Enter]);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, "Wrong caliber");
    }

    /// A game on the gear screen over `config`, with the focus on the inventory list's first row.
    fn gear_screen_over(config: crate::sim::SimConfig) -> (SearchlightGame, GameClock) {
        use crate::inventory::INVENTORY;

        let mode = ArenaMode::new(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            config,
            wave_tuning(1),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
        let mut clock = GameClock::default();
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        game.route_input(&mut ctx, TAB, true, false);
        game.route_input(&mut ctx, TAB, false, false);
        assert_eq!(game.screen, Screen::Inventory);
        let inventory_at = position_of(&game, INVENTORY);
        tap_keys(&mut game, &mut ctx, &vec![Key::ArrowRight; inventory_at]);
        (game, clock)
    }

    /// A gear-screen config whose rig has `slots` free rifle-well slots and whose inventory holds
    /// `inventory`.
    fn config_with_free_slots(slots: u32, inventory: Vec<Item>) -> crate::sim::SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.loadout = searchlight_rules::Loadout::new(
            rifle_from(mag(30, 30)),
            searchlight_rules::Rig::new(
                searchlight_rules::ItemId::new("test_rig"),
                &crate::test_support::rig_spec(slots),
            ),
        )
        .with_inventory(inventory);
        config
    }

    #[test]
    fn dropping_a_magazine_on_the_hands_queues_a_hand_reload() {
        use crate::inventory::{HANDS, INVENTORY};

        let (mut game, _clock) =
            gear_screen_over(config_with_free_slots(0, vec![Item::Magazine(mag(30, 17))]));
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let focus = position_of(&game, INVENTORY);
        assert_eq!(
            list_ids_on_top(&game).and_then(|ids| ids.first().copied()),
            Some(HANDS),
            "the Hands list is first on the gear screen"
        );

        move_first_row(&mut game, &mut ctx, focus, INVENTORY, HANDS);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::HandReload {
                from: Source::Inventory(0)
            })
        );
        assert_eq!(game.stage.status, "");
    }

    #[test]
    fn dropping_a_bandage_on_the_hands_says_so_and_queues_nothing() {
        use crate::inventory::{HANDS, INVENTORY};

        let bandage = Item::Other(searchlight_rules::ItemId::new("bandage"));
        let (mut game, _clock) = gear_screen_over(config_with_free_slots(0, vec![bandage]));
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let focus = position_of(&game, INVENTORY);
        assert_eq!(
            list_ids_on_top(&game).and_then(|ids| ids.first().copied()),
            Some(HANDS),
            "the Hands list is first on the gear screen"
        );

        move_first_row(&mut game, &mut ctx, focus, INVENTORY, HANDS);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, "Not a magazine for this weapon");
    }

    #[test]
    fn picking_put_in_a_slot_queues_a_move_to_the_slots() {
        let (mut game, _clock) =
            gear_screen_over(config_with_free_slots(1, vec![Item::Magazine(mag(30, 17))]));

        gear_keys(&mut game, &[Key::Space, Key::ArrowDown, Key::Enter]);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::MagazineSlots,
            })
        );
        assert_eq!(game.stage.status, "");
    }

    #[test]
    fn picking_put_in_a_slot_with_no_free_slot_says_so_and_queues_nothing() {
        let (mut game, _clock) =
            gear_screen_over(config_with_free_slots(0, vec![Item::Magazine(mag(30, 17))]));

        gear_keys(&mut game, &[Key::Space, Key::ArrowDown, Key::Enter]);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, "No free slot");
    }

    /// A submachine gun of item `test_smg`, a long gun, with a full 30-round magazine.
    fn a_submachine_gun() -> searchlight_rules::Firearm {
        use searchlight_rules::prelude::*;

        let spec = MagazineSpec {
            well: MagazineWell::new("smg"),
            caliber: Caliber::new("test"),
            slot: SlotKind::new("test"),
            capacity: 30,
        };
        let magazine = Magazine::filled(
            ItemId::new("smg_mag"),
            &spec,
            &ItemId::new("test_round"),
            30,
        )
        .expect("the rounds fit the magazine");
        Firearm::loaded(MagazineWell::new("smg"), magazine)
            .expect("the magazine is of the gun's well")
            .with_item(ItemId::new("test_smg"))
    }

    /// `config` knowing the item `test_smg` as a long gun of its own well.
    fn knowing_the_submachine_gun(mut config: crate::sim::SimConfig) -> crate::sim::SimConfig {
        use crate::test_support::{named, weighing};
        use searchlight_rules::prelude::*;

        let def = FirearmDef {
            slot: WeaponSlotKind::LongGun,
            draw_ticks: 5,
            one_handed: false,
            well: MagazineWell::new("smg"),
            fire: FireBehaviour::SemiAuto,
            cooldown_ticks: 2,
            remove_ticks: 3,
            seat_ticks: 5,
            charge_ticks: 0,
            muzzle_velocity_factor: VelocityFactor::default(),
            muzzle: MuzzleOffset::new(0.0, 0.0, 0.5).expect("a muzzle in range"),
        };
        let item = ItemDef {
            class: ItemClass::Weapon,
            kind: ItemKind::Weapon(def.clone()),
            ..named("Submachine gun", weighing(0.0))
        };
        config.carry.items.insert(ItemId::new("test_smg"), item);
        config
            .carry
            .items
            .insert(ItemId::new("smg_mag"), named("SMG magazine", weighing(0.0)));
        config.weapons.insert(ItemId::new("test_smg"), def);
        config
    }

    #[test]
    fn picking_equip_on_a_pack_weapon_queues_an_equip() {
        let mut config = knowing_the_submachine_gun(config_with_free_slots(0, vec![]));
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
        let (mut game, _clock) = gear_screen_over(config);

        gear_keys(&mut game, &[Key::Space, Key::Enter]);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Equip {
                from: Source::Inventory(0),
            })
        );
        assert_eq!(game.stage.status, "");
    }

    #[test]
    fn picking_equip_with_no_free_slot_says_so_and_queues_nothing() {
        let mut config = knowing_the_submachine_gun(config_with_free_slots(0, vec![]));
        config.loadout = config
            .loadout
            .with_secondary(a_submachine_gun())
            .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
        let (mut game, _clock) = gear_screen_over(config);

        gear_keys(&mut game, &[Key::Space, Key::Enter]);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, "No free slot");
    }

    #[test]
    fn picking_equip_on_a_bodys_weapon_or_a_pack_weapon_on_the_loot_screen_queues_an_equip() {
        let mut config = knowing_the_submachine_gun(weighed_loot_config(1.0, 0.0));
        config.enemy_remains = Remains {
            carried: vec![Item::Weapon(a_submachine_gun())],
            ..Remains::default()
        };
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
        let (mut from_the_body, _clock) = game_looting(config.clone());
        let (mut from_the_pack, _clock) = game_looting(config);

        gear_keys(&mut from_the_body, &[Key::Space, Key::Enter]);
        gear_keys(
            &mut from_the_pack,
            &[Key::ArrowRight, Key::Space, Key::Enter],
        );

        assert_eq!(
            from_the_body.command().inventory,
            Some(InventoryCommand::Equip {
                from: Source::BodyCarried(0),
            }),
            "the body's weapon"
        );
        assert_eq!(
            from_the_pack.command().inventory,
            Some(InventoryCommand::Equip {
                from: Source::Inventory(0),
            }),
            "the pack's weapon, on the loot screen's own inventory list"
        );
    }

    /// Backs the player away for 90 ticks, the loot screen staying open, and lets a frame follow.
    fn back_away_from_the_body(game: &mut SearchlightGame, clock: &mut GameClock) {
        let backing = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..90 {
            tick_with(game, clock, &backing);
        }
        HeadlessLoop::new(LoopConfig::new(60)).advance(game, Duration::ZERO);
        assert_eq!(game.screen, Screen::Inventory);
        assert!(game.sim().looting().is_some(), "the screen stays open");
    }

    /// A loot-screen config whose body carries a submachine gun and whose pack holds another.
    fn body_and_pack_each_with_a_submachine_gun() -> crate::sim::SimConfig {
        let mut config = knowing_the_submachine_gun(weighed_loot_config(1.0, 0.0));
        config.enemy_remains = Remains {
            carried: vec![Item::Weapon(a_submachine_gun())],
            ..Remains::default()
        };
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
        config
    }

    #[test]
    fn equip_from_a_body_out_of_reach_says_so_and_changes_nothing() {
        use crate::inventory::{BODY, OUT_OF_REACH};

        let (mut game, mut clock) = game_looting(body_and_pack_each_with_a_submachine_gun());
        let loadout = game.sim().loadout().clone();
        back_away_from_the_body(&mut game, &mut clock);
        assert!(game.sim().looted_out_of_reach(), "the body is out of reach");

        game.queue_equip(0, BODY);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, OUT_OF_REACH);
        assert_eq!(game.sim().loadout(), &loadout);
    }

    #[test]
    fn equip_from_the_pack_with_the_body_out_of_reach_still_queues() {
        use crate::inventory::INVENTORY;

        let (mut game, mut clock) = game_looting(body_and_pack_each_with_a_submachine_gun());
        back_away_from_the_body(&mut game, &mut clock);

        game.queue_equip(0, INVENTORY);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Equip {
                from: Source::Inventory(0),
            })
        );
        assert_ne!(game.stage.status, crate::inventory::OUT_OF_REACH);
    }

    #[test]
    fn put_in_slot_from_a_body_out_of_reach_says_so() {
        use crate::inventory::{BODY, OUT_OF_REACH};

        let mut config = config_with_free_slots(1, vec![]);
        config.enemy_remains = Remains {
            carried: vec![Item::Magazine(mag(30, 30))],
            ..Remains::default()
        };
        let (mut game, mut clock) = game_looting(config);
        game.queue_put_in_slot(0, BODY);
        assert!(
            game.command().inventory.is_some(),
            "in reach, the magazine goes to the free slot"
        );
        back_away_from_the_body(&mut game, &mut clock);
        assert!(game.sim().looted_out_of_reach(), "the body is out of reach");

        game.queue_put_in_slot(0, BODY);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, OUT_OF_REACH);
    }

    /// A gear-screen game with a free slot and the inventory [box of one round, empty magazine,
    /// magazine of 5], the empty one loaded from the box up to the tick that empties the box. No
    /// frame follows that tick, so the screen still shows the three old rows while the inventory
    /// has two.
    fn game_whose_rows_went_stale_when_a_box_emptied() -> (SearchlightGame, GameClock) {
        use crate::test_support::{LOAD_TICKS, ammo_box, with_round_defs};

        let inventory = vec![
            ammo_box("test_round", 1),
            Item::Magazine(mag(30, 0)),
            Item::Magazine(mag(30, 5)),
        ];
        let (mut game, mut clock) =
            gear_screen_over(with_round_defs(config_with_free_slots(1, inventory)));
        gear_keys(&mut game, &[Key::ArrowRight, Key::Space, Key::Enter]);
        gear_keys(&mut game, &[Key::ArrowLeft, Key::Enter]);
        for _ in 0..LOAD_TICKS {
            tick_and_frame(&mut game, &mut clock);
        }
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        assert_eq!(game.sim().loadout().inventory().len(), 2, "the box emptied");
        (game, clock)
    }

    #[test]
    fn a_hand_reload_picked_on_a_row_that_went_stale_stages_nothing() {
        use crate::inventory::{HANDS, INVENTORY};

        let (mut game, mut clock) = game_whose_rows_went_stale_when_a_box_emptied();
        let steps = position_of(&game, INVENTORY) - position_of(&game, HANDS);

        gear_keys(
            &mut game,
            &[
                vec![Key::Enter],
                vec![Key::ArrowLeft; steps],
                vec![Key::Enter],
            ]
            .concat(),
        );
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);

        assert_eq!(
            command.inventory, None,
            "the old row 0 is not what is there"
        );
        assert_eq!(game.sim().loadout().staged(), None);
    }

    #[test]
    fn a_put_in_a_slot_picked_on_a_row_that_went_stale_moves_nothing() {
        let (mut game, mut clock) = game_whose_rows_went_stale_when_a_box_emptied();
        let before = game.sim().loadout().clone();

        gear_keys(&mut game, &[Key::ArrowRight, Key::Space, Key::Enter]);
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);

        assert_eq!(
            command.inventory, None,
            "the old row 1 is not what is there"
        );
        assert_eq!(game.sim().loadout(), &before);
    }

    /// A gear-screen game with a free slot and the inventory [box of one round, empty magazine,
    /// magazine of 5]. The magazine of 5 is hand-reloaded, then the empty one is loaded from the
    /// box, timed so that on one tick, with no frame after it, the reload finishes (the ejected
    /// magazine joins the end of the inventory) and the box empties (it leaves). The inventory
    /// is two items long before and after, but the rows after the box have shifted. The focus is
    /// on the box's row, the screen still shows [box, empty magazine loading].
    fn game_whose_rows_shifted_at_the_same_length() -> (SearchlightGame, GameClock) {
        use crate::inventory::{HANDS, INVENTORY};
        use crate::test_support::{ammo_box, with_round_defs};

        let inventory = vec![
            ammo_box("test_round", 1),
            Item::Magazine(mag(30, 0)),
            Item::Magazine(mag(30, 5)),
        ];
        let (mut game, mut clock) =
            gear_screen_over(with_round_defs(config_with_free_slots(1, inventory)));
        let inventory_at = position_of(&game, INVENTORY);
        let hands_at = position_of(&game, HANDS);
        let hands_to_inventory = inventory_at - hands_at;
        let to_hands = keys_while_holding(&game, inventory_at, hands_at, 2);
        gear_keys(
            &mut game,
            &[
                vec![Key::ArrowRight, Key::ArrowRight, Key::Enter],
                to_hands,
                vec![Key::Enter],
            ]
            .concat(),
        );
        tick_and_frame(&mut game, &mut clock);
        assert!(
            game.sim().loadout().staged().is_some(),
            "the hand reload began"
        );
        for _ in 0..6 {
            tick_and_frame(&mut game, &mut clock);
        }
        gear_keys(
            &mut game,
            &[
                vec![Key::ArrowRight; hands_to_inventory],
                vec![Key::Space, Key::Enter, Key::ArrowLeft, Key::Enter],
            ]
            .concat(),
        );
        tick_and_frame(&mut game, &mut clock);
        assert!(game.sim().loading().is_some(), "the load began");
        tick_and_frame(&mut game, &mut clock);
        tick_and_frame(&mut game, &mut clock);
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        let inventory = game.sim().loadout().inventory().to_vec();
        assert_eq!(
            inventory,
            [Item::Magazine(mag(30, 1)), Item::Magazine(mag(30, 29))],
            "the box emptied and the ejected magazine arrived on the same tick"
        );
        (game, clock)
    }

    #[test]
    fn a_put_in_a_slot_picked_after_a_same_length_shift_moves_nothing() {
        let (mut game, mut clock) = game_whose_rows_shifted_at_the_same_length();
        let before = game.sim().loadout().clone();

        gear_keys(&mut game, &[Key::ArrowRight, Key::Space, Key::Enter]);
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);

        assert_eq!(
            command.inventory, None,
            "the shown row 1 is not the magazine that is there now"
        );
        assert_eq!(game.sim().loadout(), &before);
    }

    #[test]
    fn a_hand_reload_picked_after_a_same_length_shift_stages_nothing() {
        use crate::inventory::{HANDS, INVENTORY};

        let (mut game, mut clock) = game_whose_rows_shifted_at_the_same_length();
        let steps = position_of(&game, INVENTORY) - position_of(&game, HANDS);

        gear_keys(
            &mut game,
            &[
                vec![Key::ArrowRight, Key::Enter],
                vec![Key::ArrowLeft; steps],
                vec![Key::Enter],
            ]
            .concat(),
        );
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);

        assert_eq!(command.inventory, None);
        assert_eq!(game.sim().loadout().staged(), None);
    }

    #[test]
    fn the_hands_row_reads_reloading_while_the_sims_reload_runs() {
        use crate::inventory::HANDS;

        let config = test_config(rifle_from(mag(30, 30)), vec![mag(30, 30)]);
        let (mut game, mut clock) = gear_screen_over(config);
        assert_eq!(
            list_ids_on_top(&game).and_then(|ids| ids.first().copied()),
            Some(HANDS),
            "the Hands list is first on the gear screen"
        );
        let before = row_labels(&game, HANDS);

        let reload = SearchlightCommand {
            reload: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &reload);
        tick_and_frame(&mut game, &mut clock);
        let during = row_labels(&game, HANDS);
        for _ in 0..10 {
            tick_and_frame(&mut game, &mut clock);
        }
        let after = row_labels(&game, HANDS);

        assert_eq!(before.len(), 3, "a row per weapon slot");
        assert!(!before[0].ends_with("Reloading"), "{before:?}");
        assert_eq!(during.len(), 3);
        assert!(during[0].ends_with("· Reloading"), "{during:?}");
        assert!(
            during[1..].iter().all(|row| !row.contains("Reloading")),
            "only the held weapon's row: {during:?}"
        );
        assert!(!after[0].ends_with("Reloading"), "{after:?}");
    }

    #[test]
    fn a_held_load_ends_when_a_box_emptying_shifts_the_rows_under_it() {
        use crate::test_support::{LOAD_TICKS, ammo_box};

        let (mut game, mut clock) = gear_screen_carrying(vec![
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round", 1),
            Item::Magazine(mag(30, 0)),
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round", 5),
        ]);
        gear_keys(&mut game, &[Key::ArrowRight; 2]);
        pick_load_on_the_focused_row(&mut game);
        gear_keys(&mut game, &[Key::ArrowLeft, Key::ArrowLeft, Key::Enter]);
        tick_and_frame(&mut game, &mut clock);
        gear_keys(&mut game, &[Key::ArrowRight; 3]);
        pick_load_on_the_focused_row(&mut game);
        for _ in 0..=LOAD_TICKS {
            tick_and_frame(&mut game, &mut clock);
        }
        assert_eq!(game.sim().loadout().inventory().len(), 4, "the box emptied");

        gear_keys(&mut game, &[Key::ArrowRight, Key::Enter]);
        let command = game.command();
        tick_with(&mut game, &mut clock, &command);
        for _ in 0..=2 * LOAD_TICKS {
            tick_and_frame(&mut game, &mut clock);
        }

        assert_eq!(command.inventory, None, "the hold on the old row 2 is over");
        let rounds: Vec<u32> = game
            .sim()
            .loadout()
            .inventory()
            .iter()
            .filter_map(|item| match item {
                Item::Magazine(magazine) => Some(magazine.rounds()),
                _ => None,
            })
            .collect();
        assert_eq!(rounds, [1, 0, 0], "no other magazine was loaded");
    }

    #[test]
    fn a_held_load_ends_when_the_box_empties_on_a_tick_with_no_frame_after_it() {
        use crate::test_support::{LOAD_TICKS, ammo_box};

        let (mut game, mut clock) = gear_screen_carrying(vec![
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round", 1),
            Item::Magazine(mag(30, 0)),
            Item::Magazine(mag(30, 5)),
            ammo_box("test_round", 5),
        ]);
        gear_keys(&mut game, &[Key::ArrowRight; 2]);
        pick_load_on_the_focused_row(&mut game);
        gear_keys(&mut game, &[Key::ArrowLeft, Key::ArrowLeft, Key::Enter]);
        tick_and_frame(&mut game, &mut clock);
        gear_keys(&mut game, &[Key::ArrowRight; 3]);
        pick_load_on_the_focused_row(&mut game);
        for _ in 0..LOAD_TICKS - 1 {
            tick_and_frame(&mut game, &mut clock);
        }
        // The emptying tick, with input answered before the next frame refreshes the rows.
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        assert_eq!(game.sim().loadout().inventory().len(), 4, "the box emptied");

        gear_keys(&mut game, &[Key::ArrowRight, Key::Enter]);
        let command = game.command();

        assert!(
            matches!(
                command.inventory,
                None | Some(InventoryCommand::Load {
                    magazine: Source::Inventory(1),
                    from: 3
                })
            ),
            "the pick on the moved magazine never loads another: got {:?}",
            command.inventory
        );
    }

    #[test]
    fn a_second_move_before_the_command_is_taken_is_dropped() {
        use crate::inventory::{BODY, INVENTORY};

        let (mut game, _clock) = body_screen_carrying_a_magazine_then_a_rag();
        let events_clock = GameClock::default();
        let mut ctx = EventContext::new(&events_clock, None, None);
        let (body_at, inventory_at) = (position_of(&game, BODY), position_of(&game, INVENTORY));

        let focus = move_row(&mut game, &mut ctx, 0, BODY, INVENTORY, 1);
        assert_eq!(focus, inventory_at);
        // The second pick is the body's other row, so a kept-last queue would show it.
        let to_body = if body_at > inventory_at {
            Key::ArrowRight
        } else {
            Key::ArrowLeft
        };
        let back = keys_while_holding(&game, body_at, inventory_at, 0);
        tap_keys(&mut game, &mut ctx, &[to_body, Key::ArrowLeft, Key::Enter]);
        tap_keys(&mut game, &mut ctx, &back);
        tap_keys(&mut game, &mut ctx, &[Key::Enter]);
        let first = game.command();
        let second = game.command();

        assert_eq!(
            first.inventory,
            Some(InventoryCommand::Move {
                from: Source::BodyCarried(0),
                to: Place::Inventory,
            }),
            "the first pick stays queued"
        );
        assert_eq!(second.inventory, None, "the second pick was dropped");
    }

    #[test]
    fn outlines_of_a_quarter_turned_enemy_use_its_turned_bounds() {
        let mut game = game_with_a_dummy_and_three_enemies();
        run_hitvolumes(&mut game);

        frame_headless(&mut game);
        let outlines = outlines_drawn(&mut game);

        let sim = game.sim();
        let enemy = sim.enemy_state(1).expect("the enemy lives");
        assert!(
            (enemy.yaw - std::f32::consts::FRAC_PI_2).abs() < 0.05,
            "the enemy faces its waypoint at +X: {}",
            enemy.yaw
        );
        let torso = dummy_hit_volumes_of(sim.character_body(), 0)[1];
        let turned = corner_bounds(enemy.position, enemy.yaw, &torso);
        let unturned = corner_bounds(enemy.position, 0.0, &torso);
        assert!(outlined(&outlines, turned), "the turned torso");
        assert!(!outlined(&outlines, unturned), "the yaw-0 torso");
        assert!(
            (turned.1.x - turned.0.x - (unturned.1.z - unturned.0.z)).abs() < 1e-3,
            "half extents on X and Z swap"
        );
    }

    #[test]
    fn hitvolumes_off_and_on_again_while_paused_removes_and_restores_outlines() {
        let mut game = game_with_a_dummy_and_three_enemies();
        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let playing = outlines_drawn(&mut game).len();
        game.pause();
        assert_eq!(game.screen, Screen::Paused);

        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let off = outlines_drawn(&mut game).len();
        run_hitvolumes(&mut game);
        frame_headless(&mut game);
        let on = outlines_drawn(&mut game).len();

        assert_eq!(playing, 6 * 5);
        assert_eq!(off, 0);
        assert_eq!(on, 6 * 5);
    }

    #[test]
    fn a_volume_on_a_quarter_turned_body_has_swapped_half_extents() {
        let mut volume = dummy_hit_volumes_of(&SHIPPED_BODY, 0)[1];
        volume.offset = Vec3::new(0.3, 0.25, 0.0);
        volume.half_extents = Vec3::new(0.2, 0.35, 0.12);

        let (min, max) = volume_bounds(
            Vec3::new(1.0, 2.0, 3.0),
            std::f32::consts::FRAC_PI_2,
            &volume,
        );

        assert!(min.abs_diff_eq(Vec3::new(0.88, 1.9, 2.5), 1e-5), "{min:?}");
        assert!(max.abs_diff_eq(Vec3::new(1.12, 2.6, 2.9), 1e-5), "{max:?}");
    }

    #[test]
    fn a_volume_on_an_eighth_turned_body_is_bounded_by_its_oriented_box() {
        let volume = dummy_hit_volumes_of(&SHIPPED_BODY, 0)[1];
        assert_eq!(volume.half_extents, Vec3::new(0.2, 0.35, 0.12));
        let reach = (0.2 + 0.12) * std::f32::consts::FRAC_1_SQRT_2;

        let (min, max) = volume_bounds(Vec3::ZERO, std::f32::consts::FRAC_PI_4, &volume);

        assert!(
            min.abs_diff_eq(Vec3::new(-reach, -0.1, -reach), 1e-5),
            "{min:?}"
        );
        assert!(
            max.abs_diff_eq(Vec3::new(reach, 0.6, reach), 1e-5),
            "{max:?}"
        );
        assert!(reach > 0.2, "wider than the box on its own axes");
    }

    /// One skinned draw a frame made: where the body stands and its joint palette.
    struct HeldSkinned {
        palette: Vec<[[f32; 4]; 3]>,
        instance: InstanceGpu,
    }

    /// Keeps what the last frame drew: its camera, the skinned draws and the plain placements.
    #[derive(Default)]
    struct HeldRenderer {
        next_handle: u32,
        skins: BTreeSet<u32>,
        camera: Option<(Mat4, Mat4, Vec3)>,
        skinned: Vec<HeldSkinned>,
        placed: Vec<InstanceGpu>,
        /// The unshadowed instances, where the engine draws streaks and marks.
        tracers: Vec<InstanceGpu>,
    }

    impl RendererBackend for HeldRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            self.next_handle += 1;
            self.next_handle
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            self.next_handle += 1;
            self.next_handle
        }
        fn register_skin(&mut self, mesh: u32, _joints: &[[u16; 4]], _weights: &[[f32; 4]]) {
            self.skins.insert(mesh);
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
            self.camera = Some((camera.view, camera.lens.projection(16.0 / 9.0), camera.eye));
            self.skinned.clear();
            self.placed.clear();
            self.tracers.clear();
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn enqueue_unshadowed_draw(&mut self, _mesh: u32, instances: &[InstanceGpu]) {
            self.tracers.extend_from_slice(instances);
        }
        fn enqueue_textured_draw(&mut self, _mesh: u32, _texture: u32, instances: &[InstanceGpu]) {
            self.placed.extend_from_slice(instances);
        }
        fn enqueue_skinned_draw(
            &mut self,
            mesh: u32,
            _texture: u32,
            palette: &[[[f32; 4]; 3]],
            instance: InstanceGpu,
        ) {
            assert!(
                self.skins.contains(&mesh),
                "a skinned draw of an unskinned mesh"
            );
            self.skinned.push(HeldSkinned {
                palette: palette.to_vec(),
                instance,
            });
        }
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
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

    fn held_models() -> crate::fp_body::HeldModels {
        let load = |name: &str| {
            Arc::new(
                moho_level::load_model(&crate::assets_root().join(name))
                    .unwrap_or_else(|error| panic!("{name}: {error}")),
            )
        };
        crate::fp_body::HeldModels {
            body: load(crate::body::PLAYER_BODY),
            full_body: load(crate::body::BODY),
            rifle: load(crate::body::RIFLE),
            magazine: load(crate::body::MAGAZINE),
        }
    }

    /// A game on an empty floor, the player at the origin facing +Z holding the rifle.
    fn held_game() -> (SearchlightGame, crate::fp_body::HeldModels) {
        let models = held_models();
        let mode = ArenaMode::without_waves(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            test_config(rifle_from(mag(30, 5)), vec![]),
        )
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        (game, models)
    }

    fn held_frame(game: &mut SearchlightGame, renderer: &mut HeldRenderer, alpha: f32) {
        let clock = GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);
        game.frame(&mut ctx, alpha);
    }

    fn rows_to_affine(rows: &[[f32; 4]; 3]) -> Affine3A {
        Affine3A::from_cols(
            Vec3::new(rows[0][0], rows[1][0], rows[2][0]).into(),
            Vec3::new(rows[0][1], rows[1][1], rows[2][1]).into(),
            Vec3::new(rows[0][2], rows[1][2], rows[2][2]).into(),
            Vec3::new(rows[0][3], rows[1][3], rows[2][3]).into(),
        )
    }

    /// Where the body bone `name` stands in the world in the first skinned draw.
    fn bone_in_world(
        models: &crate::fp_body::HeldModels,
        renderer: &HeldRenderer,
        name: &str,
    ) -> Affine3A {
        let body = &models.body;
        let draw = renderer
            .skinned
            .first()
            .expect("the body was drawn skinned");
        let node = body
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the body has no node {name}"));
        let skin = &body.skins()[0];
        let joint = skin
            .joints
            .iter()
            .position(|&joint| joint == node)
            .unwrap_or_else(|| panic!("{name} is not a joint"));
        let root = Affine3A::from_mat4(Mat4::from_cols_array_2d(&draw.instance.model));
        root * rows_to_affine(&draw.palette[joint]) * skin.inverse_binds[joint].inverse()
    }

    /// Where the body's `hold_r` point stands in the world: its hand moved by the point's offset.
    fn hold_in_world(models: &crate::fp_body::HeldModels, renderer: &HeldRenderer) -> Affine3A {
        let body = &models.body;
        let hand = body.node("hand_r").expect("hand_r").rest;
        let hold = body.node("hold_r").expect("hold_r").rest;
        bone_in_world(models, renderer, "hand_r") * (hand.inverse() * hold)
    }

    fn at_identity(instance: &InstanceGpu) -> bool {
        instance.model == Mat4::IDENTITY.to_cols_array_2d()
    }

    fn placement(instance: &InstanceGpu) -> Affine3A {
        Affine3A::from_mat4(Mat4::from_cols_array_2d(&instance.model))
    }

    #[test]
    fn playing_places_the_player_body_skinned_and_the_rifle_each_frame() {
        let (mut game, models) = held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let walk = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                yaw_delta: 0.4,
                pitch_delta: 0.2,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..20 {
            tick_with(&mut game, &mut clock, &walk);
        }
        let skinned_meshes = models
            .body
            .meshes()
            .iter()
            .filter(|mesh| mesh.skin.is_some())
            .count();

        for frame in 0..2 {
            held_frame(&mut game, &mut renderer, 1.0);

            assert_eq!(
                renderer.skinned.len(),
                skinned_meshes,
                "frame {frame}: one skinned draw per skinned mesh of the body"
            );
            let joints = models.body.skins()[0].joints.len();
            for draw in &renderer.skinned {
                assert_eq!(draw.palette.len(), joints, "frame {frame}");
                assert!(
                    draw.palette
                        .iter()
                        .flatten()
                        .flatten()
                        .all(|v| v.is_finite()),
                    "frame {frame}: a palette entry is not finite"
                );
            }
            let (view, _, eye) = renderer.camera.expect("a frame began");
            let forward = view.inverse().transform_vector3(Vec3::NEG_Z);
            let level = Vec3::new(forward.x, 0.0, forward.z);
            let spot = eye - level * crate::tuning::SHIPPED_HELD_BODY.eye_ahead;
            let head = bone_in_world(&models, &renderer, "head").translation;
            assert!(
                (head.x - spot.x).abs() < 1e-3 && (head.z - spot.z).abs() < 1e-3,
                "frame {frame}: the head is at {head:?}, not just behind the camera at {eye:?}"
            );
            let hold = hold_in_world(&models, &renderer);
            let grip = models.rifle.node("grip_r").expect("grip_r").rest;
            let held_rifle = renderer
                .placed
                .iter()
                .filter(|instance| !at_identity(instance))
                .map(placement)
                .find(|placed| (*placed * grip).abs_diff_eq(hold, 1e-3));
            let rifle_at = held_rifle.unwrap_or_else(|| {
                panic!("frame {frame}: no placed mesh has its grip_r on the hand's hold_r {hold:?}")
            });
            let socket = rifle_at * models.rifle.node("magazine").expect("magazine point").rest;
            let attach = models.magazine.node("attach").expect("attach").rest;
            assert!(
                renderer
                    .placed
                    .iter()
                    .filter(|instance| !at_identity(instance))
                    .map(placement)
                    .any(|placed| (placed * attach).abs_diff_eq(socket, 1e-3)),
                "frame {frame}: no placed mesh has its attach on the rifle's magazine point"
            );
        }
    }

    /// Where the held rifle's muzzle stands in the world: the placed mesh whose `grip_r` is on the
    /// hand's `hold_r`, moved by the muzzle point's offset.
    fn muzzle_in_world(models: &crate::fp_body::HeldModels, renderer: &HeldRenderer) -> Vec3 {
        let hold = hold_in_world(models, renderer);
        let grip = models.rifle.node("grip_r").expect("grip_r").rest;
        let muzzle = models.rifle.node("muzzle").expect("muzzle").rest;
        let rifle_at = renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .map(placement)
            .find(|placed| (*placed * grip).abs_diff_eq(hold, 1e-3))
            .expect("a placed mesh has its grip_r on the hand's hold_r");
        (rifle_at * muzzle).translation.into()
    }

    /// [`held_game`] with `boxes` standing in the arena, the player at the origin facing +Z.
    fn observer_game(boxes: &[(Vec3, Vec3)]) -> (SearchlightGame, crate::fp_body::HeldModels) {
        let models = held_models();
        let mode = ArenaMode::without_waves(
            arena_with(boxes, Vec3::ZERO, &[], &[]),
            test_config(rifle_from(mag(30, 5)), vec![]),
        )
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        (game, models)
    }

    fn run_observer(game: &mut SearchlightGame) {
        type_into_console(game, "observer");
        game.command();
    }

    /// The direction the frame's camera looks along.
    fn camera_forward(renderer: &HeldRenderer) -> Vec3 {
        let (view, _, _) = renderer.camera.expect("a frame began");
        view.inverse().transform_vector3(Vec3::NEG_Z)
    }

    /// The camera's eye in the last frame.
    fn camera_eye(renderer: &HeldRenderer) -> Vec3 {
        renderer.camera.expect("a frame began").2
    }

    /// Where a body stands that is turned by the frame's drawn yaw and on the player's feet,
    /// with no pin under the camera.
    fn unpinned_root(game: &SearchlightGame, renderer: &HeldRenderer) -> Affine3A {
        let forward = camera_forward(renderer);
        let feet = standing_floor(game.sim().character_body(), game.sim().player().position);
        Affine3A::from_rotation_translation(Quat::from_rotation_y(forward.x.atan2(forward.z)), feet)
    }

    fn skinned_meshes_of(model: &moho_level::Model) -> usize {
        model
            .meshes()
            .iter()
            .filter(|mesh| mesh.skin.is_some())
            .count()
    }

    /// Where `model`'s joint `name` stands in the world in `draw`.
    fn joint_in_world(model: &moho_level::Model, draw: &HeldSkinned, name: &str) -> Affine3A {
        let node = model
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the body has no node {name}"));
        let skin = &model.skins()[0];
        let joint = skin
            .joints
            .iter()
            .position(|&joint| joint == node)
            .unwrap_or_else(|| panic!("{name} is not a joint"));
        placement(&draw.instance)
            * rows_to_affine(&draw.palette[joint])
            * skin.inverse_binds[joint].inverse()
    }

    /// Whether every draw in `a` is the draw at the same place in `b`: its root and each joint.
    fn same_draws(a: &[HeldSkinned], b: &[HeldSkinned]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                placement(&a.instance).abs_diff_eq(placement(&b.instance), 1e-4)
                    && a.palette.len() == b.palette.len()
                    && a.palette
                        .iter()
                        .zip(&b.palette)
                        .all(|(a, b)| rows_to_affine(a).abs_diff_eq(rows_to_affine(b), 1e-4))
            })
    }

    /// Whether `draw`'s joint palette is `animator`'s pose of `model`, joint for joint.
    fn palette_is_pose_of(
        model: &moho_level::Model,
        draw: &HeldSkinned,
        animator: &moho_level::anim::Animator,
    ) -> bool {
        let pose = animator.pose(model);
        let skin = &model.skins()[0];
        draw.palette.len() == skin.joints.len()
            && skin
                .joints
                .iter()
                .zip(&skin.inverse_binds)
                .zip(&draw.palette)
                .all(|((&node, inverse_bind), rows)| {
                    rows_to_affine(rows).abs_diff_eq(pose.nodes()[node] * *inverse_bind, 1e-3)
                })
    }

    #[test]
    fn the_observer_command_draws_the_full_body_and_not_the_first_person_body_from_behind() {
        let (mut game, models) = observer_game(&[]);
        let (mut control, _) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        settle(&mut control, &mut control_clock);
        let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
        held_frame(&mut control, &mut first_person, 1.0);
        let pivot = camera_eye(&first_person);

        run_observer(&mut game);
        held_frame(&mut game, &mut renderer, 1.0);

        let forward = camera_forward(&renderer);
        assert!(
            forward.abs_diff_eq(camera_forward(&first_person), 1e-4),
            "the camera looks where the player looks: {forward:?}"
        );
        let eye = camera_eye(&renderer);
        assert!(
            eye.abs_diff_eq(pivot - forward * 3.0, 1e-3),
            "the eye stands 3 m behind {pivot:?} on open ground: {eye:?}"
        );
        let meshes = skinned_meshes_of(&models.full_body);
        assert!(meshes > 0);
        assert_eq!(
            renderer.skinned.len(),
            meshes,
            "one skinned draw per mesh of the full body and none of the first-person body"
        );
        let root = unpinned_root(&game, &renderer);
        let joints = models.full_body.skins()[0].joints.len();
        for draw in &renderer.skinned {
            assert!(
                placement(&draw.instance).abs_diff_eq(root, 1e-3),
                "the body stands at the drawn yaw and the feet, not pinned under the camera"
            );
            assert_eq!(draw.palette.len(), joints, "the full body's skin");
        }
        assert!(
            first_person
                .skinned
                .iter()
                .all(|draw| !placement(&draw.instance).abs_diff_eq(root, 1e-3)),
            "the first-person body is pinned under the camera"
        );
        let hand = joint_in_world(&models.full_body, &renderer.skinned[0], "hand_r");
        let hold = hand
            * (models
                .full_body
                .node("hand_r")
                .expect("hand_r")
                .rest
                .inverse()
                * models.full_body.node("hold_r").expect("hold_r").rest);
        let grip = models.rifle.node("grip_r").expect("grip_r").rest;
        assert!(
            renderer
                .placed
                .iter()
                .any(|instance| (placement(instance) * grip).abs_diff_eq(hold, 1e-3)),
            "no rifle has its grip_r on the full body's hold_r"
        );
    }

    #[test]
    fn the_observer_camera_backed_against_a_wall_stays_clear_of_it() {
        let wall = [(Vec3::new(-5.0, 0.0, -1.5), Vec3::new(5.0, 4.0, -1.0))];
        let (mut game, models) = observer_game(&wall);
        let (mut control, _) = observer_game(&wall);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        settle(&mut control, &mut control_clock);
        let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
        held_frame(&mut control, &mut first_person, 1.0);
        let pivot = camera_eye(&first_person);

        run_observer(&mut game);
        held_frame(&mut game, &mut renderer, 1.0);

        let eye = camera_eye(&renderer);
        assert!(
            eye.z >= -1.0 + 0.2 - 1e-3,
            "the eye is at least the probe's radius off the wall: {eye:?}"
        );
        assert!(eye.z < pivot.z, "the eye stays behind the pivot: {eye:?}");
        assert!(
            (eye.distance(pivot) - 0.8).abs() < 0.02,
            "the wall pulls the eye in to its 0.8 m of free reach: {eye:?} from {pivot:?}"
        );
        assert_eq!(
            renderer.skinned.len(),
            skinned_meshes_of(&models.full_body),
            "the full body, as the wall is not nearer than the minimum"
        );
    }

    #[test]
    fn an_observer_held_at_its_minimum_draws_that_frame_in_first_person() {
        let wall = [(Vec3::new(-5.0, 0.0, -1.0), Vec3::new(5.0, 4.0, -0.45))];
        let (mut game, models) = observer_game(&wall);
        let (mut control, _) = observer_game(&wall);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        settle(&mut control, &mut control_clock);
        let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
        held_frame(&mut control, &mut first_person, 1.0);

        run_observer(&mut game);
        held_frame(&mut game, &mut renderer, 1.0);

        let (view, _, _) = renderer.camera.expect("a frame began");
        let (first_view, _, _) = first_person.camera.expect("a frame began");
        assert!(
            camera_eye(&renderer).abs_diff_eq(camera_eye(&first_person), 1e-4),
            "the camera is at the eye, not in the wall: {:?}",
            camera_eye(&renderer)
        );
        assert!(view.abs_diff_eq(first_view, 1e-4), "the first-person view");
        assert_eq!(
            renderer.skinned.len(),
            skinned_meshes_of(&models.body),
            "the first-person body's meshes"
        );
        assert!(
            same_draws(&renderer.skinned, &first_person.skinned),
            "the frame draws the first-person body"
        );
        let pivot = camera_eye(&first_person);
        let about_face = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                yaw_delta: std::f32::consts::PI,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &about_face);
        held_frame(&mut game, &mut renderer, 1.0);
        assert!(
            (camera_eye(&renderer).distance(pivot) - 3.0).abs() < 0.05,
            "with the wall in front and open ground behind, the observer view was on: {:?}",
            camera_eye(&renderer)
        );
    }

    /// The commands of the observer session: walk, fire twice, then reload.
    fn observer_script(tick: usize) -> SearchlightCommand {
        let firing = tick == 10 || tick == 20;
        SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: if tick < 30 { 1.0 } else { 0.0 },
                ..moho_physics::CharacterCommand::default()
            },
            fire: firing,
            fire_held: firing,
            reload: tick == 35,
            ..SearchlightCommand::default()
        }
    }

    /// A game on the range with a dummy 20 m ahead, in the simple hitscan mode.
    fn observer_range_game(models: &crate::fp_body::HeldModels) -> SearchlightGame {
        let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
        arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 20.0)];
        let mode = ArenaMode::without_waves(
            Arc::new(arena),
            test_config(rifle_from(mag(30, 30)), vec![]),
        )
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        game.simple = true;
        game
    }

    #[test]
    fn shots_and_sim_state_match_with_the_observer_view_on_and_off() {
        let models = held_models();
        let mut watched = observer_range_game(&models);
        let mut plain = observer_range_game(&models);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut plain_clock = GameClock::new(0.0, 1.0, 1.0);
        let (mut renderer, mut plain_renderer) = (HeldRenderer::default(), HeldRenderer::default());
        run_observer(&mut watched);
        let (mut feedback, mut plain_feedback) = (Vec::new(), Vec::new());

        for tick in 0..60 {
            let command = observer_script(tick);
            tick_with(&mut watched, &mut clock, &command);
            tick_with(&mut plain, &mut plain_clock, &command);
            feedback.extend(watched.mode.drain_feedback());
            plain_feedback.extend(plain.mode.drain_feedback());
            held_frame(&mut watched, &mut renderer, 1.0);
            held_frame(&mut plain, &mut plain_renderer, 1.0);
        }

        assert!(
            plain_feedback
                .iter()
                .any(|feedback| matches!(feedback, Feedback::Hit { .. })),
            "the script never hit the dummy: {plain_feedback:?}"
        );
        assert_eq!(feedback, plain_feedback, "the strikes");
        assert_eq!(watched.sim().player(), plain.sim().player());
        assert_eq!(
            watched.sim().player_kick().to_bits(),
            plain.sim().player_kick().to_bits()
        );
        assert_eq!(watched.sim().player_lean(), plain.sim().player_lean());
        assert!(
            (camera_eye(&renderer).distance(camera_eye(&plain_renderer)) - 3.0).abs() < 0.05,
            "the view really was the observer's: {:?}",
            camera_eye(&renderer)
        );
    }

    #[test]
    fn the_observer_body_plays_the_player_animators_clip() {
        let (mut game, models) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        let walk = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..25 {
            tick_with(&mut game, &mut clock, &walk);
        }
        run_observer(&mut game);
        let mut renderer = HeldRenderer::default();

        held_frame(&mut game, &mut renderer, 1.0);

        let animator = game.sim().player_animator().expect("the player animates");
        let idle = crate::fp_body::idle_animator(&models.full_body);
        assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.full_body));
        let root = unpinned_root(&game, &renderer);
        for draw in &renderer.skinned {
            assert!(
                placement(&draw.instance).abs_diff_eq(root, 1e-3),
                "the observer's full body stands at the drawn yaw and the feet"
            );
            assert!(
                palette_is_pose_of(&models.full_body, draw, animator),
                "the palette is not the player animator's pose"
            );
            assert!(
                !palette_is_pose_of(&models.full_body, draw, &idle),
                "the player is walking, so the body is not in its idle pose"
            );
        }
    }

    #[test]
    fn a_leaning_observer_view_stands_at_the_orbit_eye_with_the_first_person_roll() {
        let (mut game, _) = observer_game(&[]);
        let (mut control, _) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        settle(&mut control, &mut control_clock);
        let lean = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &lean);
            tick_with(&mut control, &mut control_clock, &lean);
        }
        assert!(game.sim().player_lean().amount() > 0.99);
        let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
        held_frame(&mut control, &mut first_person, 1.0);
        let pivot = camera_eye(&first_person);
        let (first_view, _, _) = first_person.camera.expect("a frame began");

        run_observer(&mut game);
        held_frame(&mut game, &mut renderer, 1.0);

        let (view, _, eye) = renderer.camera.expect("a frame began");
        let placed_at = view.inverse().w_axis.truncate();
        assert!(placed_at.abs_diff_eq(eye, 1e-4), "{placed_at:?} vs {eye:?}");
        assert!((eye.distance(pivot) - 3.0).abs() < 1e-3, "{eye:?}");
        assert!(camera_forward(&renderer).abs_diff_eq(camera_forward(&first_person), 1e-4));
        let up = |view: Mat4| view.inverse().transform_vector3(Vec3::Y);
        assert!(
            (up(first_view).x).abs() > 0.05,
            "the lean rolls the first-person view"
        );
        assert!(up(view).abs_diff_eq(up(first_view), 1e-4), "the same roll");
    }

    #[test]
    fn the_observer_command_prints_its_state_each_time() {
        let (mut game, _) = observer_game(&[]);

        run_observer(&mut game);
        let after_on = console_lines(&game);
        run_observer(&mut game);
        let after_off = console_lines(&game);

        assert_eq!(after_on.last().map(String::as_str), Some("Observer: on"));
        assert_eq!(after_off.last().map(String::as_str), Some("Observer: off"));
    }

    /// [`held_game`] on the shipped crouch and prone legs.
    fn held_game_on_shipped_legs() -> (SearchlightGame, crate::fp_body::HeldModels) {
        let models = held_models();
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        config.move_settings.crouch_ticks = 18;
        config.move_settings.prone_ticks = 42;
        let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config)
            .with_player_body(
                Arc::clone(&models.body),
                crate::test_support::measured_gaits(&models.body),
            );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        (game, models)
    }

    /// Where the held body's `hold_r` is relative to the drawn eye in the frame at `alpha`, and
    /// the vertical hold that frame was posed with.
    fn grip_from_the_eye(
        game: &SearchlightGame,
        models: &crate::fp_body::HeldModels,
        alpha: f32,
    ) -> (Vec3, VerticalHold) {
        bone_from_the_eye(game, models, alpha, "hold_r")
    }

    /// [`grip_from_the_eye`] for the body bone `name`.
    fn bone_from_the_eye(
        game: &SearchlightGame,
        models: &crate::fp_body::HeldModels,
        alpha: f32,
        name: &str,
    ) -> (Vec3, VerticalHold) {
        let (_, drawn) = game.frame_view(alpha);
        let sim = game.sim();
        let animator = sim.player_animator().expect("the player animates");
        let pose = crate::fp_body::frame_pose(
            &models.body,
            animator,
            &drawn,
            sim.held_body_tuning(),
            &sim.lean_view_tuning(),
        );
        let hold_r = models
            .body
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the body has {name}"));
        let at = Vec3::from(pose.world(hold_r).translation);
        (at - drawn.eye, drawn.hold)
    }

    #[test]
    fn the_rifle_stays_under_the_eye_on_every_tick_of_a_crouch_a_prone_leg_and_a_rise() {
        let (mut game, models) = held_game_on_shipped_legs();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        let (standing, standing_hold) = grip_from_the_eye(&game, &models, 1.0);
        assert_eq!(standing_hold, VerticalHold::Floor);
        // Standing, the clip's head sits `head_gap` under the eye; the Eye pin puts the head at the
        // eye (plus the lift), so the hands rise by that gap relative to the eye.
        let head_gap = -bone_from_the_eye(&game, &models, 1.0, "head").0.y;
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        let prone = SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        };
        let idle = SearchlightCommand::default();
        let legs = [
            (&crouch, 30, VerticalHold::Eye { lift: 0.0 }),
            (&prone, 70, VerticalHold::Eye { lift: 0.02 }),
            (&prone, 90, VerticalHold::Floor),
        ];
        let mut stances = BTreeSet::new();
        let mut was_settled_standing = true;

        for (press, ticks, settled) in legs {
            for tick in 0..ticks {
                tick_with(&mut game, &mut clock, if tick == 0 { press } else { &idle });
                let state = game.sim().player();
                let settled_standing = state.from == moho_physics::Stance::Stand
                    && state.stance == moho_physics::Stance::Stand;
                // The tick the pin flips to Floor: the drawn eye at alpha 0 still lags by a tick's
                // rise, the settle pop the spec accepts, so this tick alone gets a looser bound.
                let settle_tick = settled_standing && !was_settled_standing;
                was_settled_standing = settled_standing;
                let bound = if settle_tick { 0.05 } else { 0.03 };
                stances.insert(format!("{:?} to {:?}", state.from, state.stance));

                if tick == ticks - 1 {
                    assert_eq!(
                        grip_from_the_eye(&game, &models, 0.5).1,
                        settled,
                        "the leg ends settled"
                    );
                }

                for alpha in [0.0, 0.5] {
                    let (grip, hold) = grip_from_the_eye(&game, &models, alpha);

                    let lift = match hold {
                        VerticalHold::Floor => {
                            assert!(
                                settled_standing,
                                "tick {tick}: {state:?} is pinned to the floor"
                            );
                            0.0
                        }
                        VerticalHold::Eye { lift } => lift + head_gap,
                    };
                    assert!(
                        settled_standing || matches!(hold, VerticalHold::Eye { .. }),
                        "tick {tick}: {state:?} is not pinned to the eye"
                    );
                    assert!(
                        grip.y < 0.0,
                        "tick {tick}, alpha {alpha}: the grip is at {grip:?}"
                    );
                    let expected = standing + Vec3::Y * lift;
                    assert!(
                        grip.distance(expected) < bound,
                        "tick {tick}, alpha {alpha}, {state:?}: the grip is {grip:?} from the eye, standing plus lift and head gap is {expected:?}"
                    );
                }
            }
        }

        let state = game.sim().player();
        assert_eq!(state.stance, moho_physics::Stance::Stand, "the rise ended");
        assert!(
            stances.contains("Crouch to Prone"),
            "the run went from crouched to prone: {stances:?}"
        );
    }

    #[test]
    fn the_observer_body_is_pitched_and_leaned_like_the_first_person_body() {
        let (mut game, models) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        let look_down_leaning = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -0.5,
                ..moho_physics::CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &look_down_leaning);
        }
        let hold = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &hold);
        }
        assert!(game.sim().player_lean().amount() > 0.99);
        run_observer(&mut game);
        let mut renderer = HeldRenderer::default();

        held_frame(&mut game, &mut renderer, 1.0);

        let forward = camera_forward(&renderer);
        let sim = game.sim();
        let drawn = Drawn {
            yaw: forward.x.atan2(forward.z),
            pitch: forward.y.clamp(-1.0, 1.0).asin(),
            eye: camera_eye(&renderer),
            feet: Vec3::ZERO,
            lean: sim.player_lean(),
            hold: VerticalHold::Floor,
        };
        assert!(drawn.pitch < -0.3, "the player looks down: {}", drawn.pitch);
        let animator = sim.player_animator().expect("the player animates");
        let nodes = crate::fp_body::drawn_nodes(
            &models.full_body,
            animator,
            &drawn,
            sim.held_body_tuning(),
            &sim.lean_view_tuning(),
        );
        let skin = &models.full_body.skins()[0];
        assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.full_body));
        for draw in &renderer.skinned {
            assert_eq!(draw.palette.len(), skin.joints.len());
            for ((&node, inverse_bind), rows) in skin
                .joints
                .iter()
                .zip(&skin.inverse_binds)
                .zip(&draw.palette)
            {
                assert!(
                    rows_to_affine(rows).abs_diff_eq(nodes[node] * *inverse_bind, 1e-3),
                    "joint node {node} is not the pitched and leaned pose"
                );
            }
            assert!(
                !palette_is_pose_of(&models.full_body, draw, animator),
                "the palette is the animator's raw pose"
            );
        }
    }

    /// Whether each skinned draw of the frame is the observer's full body (at the unpinned
    /// root) and not the first-person body, as `(full body draws, other draws)`.
    fn body_sets(game: &SearchlightGame, renderer: &HeldRenderer) -> (usize, usize) {
        let root = unpinned_root(game, renderer);
        let full = renderer
            .skinned
            .iter()
            .filter(|draw| placement(&draw.instance).abs_diff_eq(root, 1e-3))
            .count();
        (full, renderer.skinned.len() - full)
    }

    #[test]
    fn toggling_the_observer_across_frames_places_exactly_one_body_set_per_frame() {
        let (mut game, models) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        let meshes = skinned_meshes_of(&models.full_body);
        let mut renderer = HeldRenderer::default();

        for (frame, observing) in [false, true, true, false, true, false]
            .into_iter()
            .enumerate()
        {
            if frame > 0 && observing != (body_sets(&game, &renderer).0 > 0) {
                run_observer(&mut game);
            }
            held_frame(&mut game, &mut renderer, 1.0);

            let (full, other) = body_sets(&game, &renderer);
            let expected = if observing { (meshes, 0) } else { (0, meshes) };
            assert_eq!((full, other), expected, "frame {frame}");
        }
    }

    #[test]
    fn an_observer_view_of_a_dead_or_crouched_player_draws_one_body_and_does_not_panic() {
        let (mut crouched, models) = observer_game(&[]);
        let (mut dead, _) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut crouched, &mut clock);
        settle(&mut dead, &mut clock);
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut crouched, &mut clock, &crouch);
        for _ in 0..90 {
            tick_with(&mut crouched, &mut clock, &SearchlightCommand::default());
        }
        assert!(!crouched.sim().is_standing());
        dead.mode.sim_mut().kill_player();
        assert!(dead.sim().player_body().is_dead());
        let meshes = skinned_meshes_of(&models.full_body);

        for (name, game) in [("crouched", &mut crouched), ("dead", &mut dead)] {
            let mut renderer = HeldRenderer::default();
            held_frame(game, &mut renderer, 1.0);
            let first_person = renderer.skinned.len();
            run_observer(game);
            held_frame(game, &mut renderer, 1.0);

            let (full, other) = body_sets(game, &renderer);
            assert_eq!(
                (full, other),
                (meshes, 0),
                "{name}: the observer draws the full body only (first person drew {first_person})"
            );
            run_observer(game);
            held_frame(game, &mut renderer, 1.0);
            assert_eq!(
                body_sets(game, &renderer).0,
                0,
                "{name}: back in first person"
            );
        }
    }

    #[test]
    fn running_observer_again_restores_the_first_person_camera_and_body() {
        let (mut game, models) = observer_game(&[]);
        let (mut control, _) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        settle(&mut game, &mut clock);
        settle(&mut control, &mut control_clock);
        let (mut renderer, mut first_person) = (HeldRenderer::default(), HeldRenderer::default());
        held_frame(&mut control, &mut first_person, 1.0);
        run_observer(&mut game);
        held_frame(&mut game, &mut renderer, 1.0);
        assert!(
            (camera_eye(&renderer).distance(camera_eye(&first_person)) - 3.0).abs() < 1e-3,
            "the observer view was on: {:?}",
            camera_eye(&renderer)
        );

        run_observer(&mut game);
        held_frame(&mut game, &mut renderer, 1.0);

        assert!(
            camera_eye(&renderer).abs_diff_eq(camera_eye(&first_person), 1e-4),
            "the camera is back at the eye: {:?}",
            camera_eye(&renderer)
        );
        assert_eq!(renderer.skinned.len(), skinned_meshes_of(&models.body));
        assert!(
            same_draws(&renderer.skinned, &first_person.skinned),
            "the first-person body is drawn again"
        );
    }

    /// [`held_game`] with the shipped crouch and prone legs.
    fn held_prone_game() -> SearchlightGame {
        let models = held_models();
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        config.move_settings.crouch_ticks = 18;
        config.move_settings.prone_ticks = 42;
        let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config)
            .with_player_body(
                Arc::clone(&models.body),
                crate::test_support::measured_gaits(&models.body),
            );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models)
    }

    #[test]
    fn a_prone_full_lean_rolls_the_drawn_rifle_by_the_prone_roll() {
        // The body's idle animation moves the rifle with time, so the leaned rifle is compared
        // with a control that takes the same ticks and never leans.
        let mut leaning = held_prone_game();
        let mut control = held_prone_game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        let lie_down = SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        };
        let lean_right = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        tick_with(&mut leaning, &mut clock, &lie_down);
        tick_with(&mut control, &mut control_clock, &lie_down);
        for _ in 0..120 {
            tick_with(&mut leaning, &mut clock, &SearchlightCommand::default());
            tick_with(
                &mut control,
                &mut control_clock,
                &SearchlightCommand::default(),
            );
        }
        for _ in 0..30 {
            tick_with(&mut leaning, &mut clock, &lean_right);
            tick_with(
                &mut control,
                &mut control_clock,
                &SearchlightCommand::default(),
            );
        }
        assert_eq!(leaning.sim().player().stance, moho_physics::Stance::Prone);
        assert!(leaning.sim().player_lean().amount() > 0.99);
        let mut renderer = HeldRenderer::default();
        let mut control_renderer = HeldRenderer::default();

        held_frame(&mut leaning, &mut renderer, 1.0);
        held_frame(&mut control, &mut control_renderer, 1.0);

        let placements = |renderer: &HeldRenderer| -> Vec<Affine3A> {
            renderer
                .placed
                .iter()
                .filter(|instance| !at_identity(instance))
                .map(placement)
                .collect()
        };
        let (leaned, level) = (placements(&renderer), placements(&control_renderer));
        assert!(
            leaned.len() >= 2 && leaned.len() == level.len(),
            "the rifle and magazine are placed in both: {} and {}",
            leaned.len(),
            level.len()
        );
        for (index, (leaned, level)) in leaned.iter().zip(&level).enumerate() {
            let (_, leaned_turn, _) = leaned.to_scale_rotation_translation();
            let (_, level_turn, _) = level.to_scale_rotation_translation();
            let rolled = leaned_turn.angle_between(level_turn);
            assert!(
                (rolled - 6.0_f32.to_radians()).abs() < 0.3_f32.to_radians(),
                "placed mesh {index} rolled {} degrees with the lean, the view rolls 6",
                rolled.to_degrees()
            );
        }
    }

    #[test]
    fn a_shot_raises_the_drawn_rifle_and_it_settles_back() {
        // The body's idle animation moves the rifle with time, so the shot rifle is compared with
        // a control that takes the same ticks and never fires.
        let (mut game, models) = held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let (mut control, control_models) = held_game();
        let mut control_renderer = HeldRenderer::default();
        let mut control_clock = GameClock::new(0.0, 1.0, 1.0);
        let idle = SearchlightCommand::default();
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        for _ in 0..5 {
            tick_with(&mut game, &mut clock, &idle);
            tick_with(&mut control, &mut control_clock, &idle);
        }

        tick_with(&mut game, &mut clock, &fire);
        tick_with(&mut control, &mut control_clock, &idle);
        held_frame(&mut game, &mut renderer, 1.0);
        held_frame(&mut control, &mut control_renderer, 1.0);
        let kicked = muzzle_in_world(&models, &renderer);
        let level = muzzle_in_world(&control_models, &control_renderer);

        assert!(game.sim().player_kick() > 0.0, "the shot kicked the view");
        assert!(
            kicked.y > level.y + 1e-3,
            "the rifle did not rise with the view: {level:?} without a shot, {kicked:?} after one"
        );
        let settle = (test_config(rifle_from(mag(30, 5)), vec![])
            .accuracy
            .settle_seconds
            * 60.0)
            .ceil() as usize
            + 2;
        for _ in 0..settle {
            tick_with(&mut game, &mut clock, &idle);
            tick_with(&mut control, &mut control_clock, &idle);
        }
        held_frame(&mut game, &mut renderer, 1.0);
        held_frame(&mut control, &mut control_renderer, 1.0);
        let settled = muzzle_in_world(&models, &renderer);
        let unshot = muzzle_in_world(&control_models, &control_renderer);
        assert!(
            settled.distance(unshot) < 1e-4,
            "the rifle did not settle back: {unshot:?} without a shot, {settled:?} after one"
        );
    }

    /// The streaks among the last frame's unshadowed instances, the marks left out.
    fn held_streaks(renderer: &HeldRenderer) -> Vec<InstanceGpu> {
        renderer
            .tracers
            .iter()
            .filter(|instance| !is_mark(instance))
            .copied()
            .collect()
    }

    /// Where the drawn rifle's muzzle is: the placed mesh with the magazine in its socket, moved
    /// by the muzzle point's offset. Works with the body undrawn, as when crouched.
    fn drawn_muzzle_of(models: &crate::fp_body::HeldModels, renderer: &HeldRenderer) -> Vec3 {
        let socket = models.rifle.node("magazine").expect("magazine point").rest;
        let attach = models.magazine.node("attach").expect("attach").rest;
        let muzzle = models.rifle.node("muzzle").expect("muzzle").rest;
        let placed: Vec<Affine3A> = renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .map(placement)
            .collect();
        let rifle = placed
            .iter()
            .find(|rifle| {
                placed
                    .iter()
                    .any(|magazine| (*magazine * attach).abs_diff_eq(**rifle * socket, 1e-3))
            })
            .expect("a placed mesh holds the magazine in its socket");
        (*rifle * muzzle).translation.into()
    }

    fn only_streak(renderer: &HeldRenderer) -> InstanceGpu {
        let streaks = held_streaks(renderer);
        let [streak] = streaks.as_slice() else {
            panic!("{} streaks drawn", streaks.len());
        };
        *streak
    }

    /// Settles `game`, runs `ticks` ticks of `before`, then one tick of `before` with the trigger
    /// pulled, and draws a frame at alpha 0.5. Returns the sim's launch point of the round.
    fn fire_after(
        game: &mut SearchlightGame,
        clock: &mut GameClock,
        renderer: &mut HeldRenderer,
        before: &SearchlightCommand,
        ticks: usize,
    ) -> Vec3 {
        for _ in 0..ticks {
            tick_with(game, clock, before);
        }
        let firing = SearchlightCommand {
            fire: true,
            ..*before
        };
        tick_with(game, clock, &firing);
        let &[trace] = game.sim().round_traces() else {
            panic!("expected one trace: {:?}", game.sim().round_traces());
        };
        held_frame(game, renderer, 0.5);
        trace.from
    }

    #[test]
    fn a_fresh_rounds_streak_starts_at_the_drawn_muzzle() {
        let (mut game, models) = held_game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = HeldRenderer::default();
        settle(&mut game, &mut clock);

        fire_after(
            &mut game,
            &mut clock,
            &mut renderer,
            &SearchlightCommand::default(),
            0,
        );

        let streak = only_streak(&renderer);
        let muzzle = drawn_muzzle_of(&models, &renderer);
        let heading = column(&streak, 0).normalize();
        assert!(
            tracer_back_end(&streak).distance(muzzle) < 1e-2,
            "the back end is at {}, the drawn muzzle at {muzzle}",
            tracer_back_end(&streak)
        );
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        for alpha in [0.0, 0.1, 0.5, 1.0] {
            held_frame(&mut game, &mut renderer, alpha);

            let streak = only_streak(&renderer);
            let muzzle = drawn_muzzle_of(&models, &renderer);
            let behind = (tracer_back_end(&streak) - muzzle).dot(heading);
            assert!(
                behind >= -1e-2,
                "alpha {alpha}: the streak reaches {} m behind the drawn muzzle",
                -behind
            );
        }
    }

    #[test]
    fn strafing_the_tracer_leaves_from_the_drawn_barrel_end() {
        let (mut game, models) = held_game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = HeldRenderer::default();
        settle(&mut game, &mut clock);
        let strafe = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                right: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        let launch = fire_after(&mut game, &mut clock, &mut renderer, &strafe, 30);

        let streak = only_streak(&renderer);
        let muzzle = muzzle_in_world(&models, &renderer);
        assert!(
            drawn_muzzle_of(&models, &renderer).distance(muzzle) < 1e-3,
            "the test's own muzzle finder disagrees with the held body's hand"
        );
        assert!(
            launch.distance(muzzle) > 1e-2,
            "the sim fires from {launch}, which is already the drawn muzzle {muzzle}"
        );
        assert!(
            tracer_back_end(&streak).distance(muzzle) < 1e-2,
            "the back end is at {}, the drawn barrel end at {muzzle}",
            tracer_back_end(&streak)
        );
    }

    #[test]
    fn in_observer_view_a_fresh_rounds_back_end_is_at_the_launch_point() {
        let (mut game, _) = observer_game(&[]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = HeldRenderer::default();
        settle(&mut game, &mut clock);
        run_observer(&mut game);
        let strafe = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                right: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        let launch = fire_after(&mut game, &mut clock, &mut renderer, &strafe, 30);

        let eye = game.sim().player_eye();
        assert!(
            camera_eye(&renderer).distance(eye) > 1.0,
            "the view is not orbiting the player"
        );
        let streak = only_streak(&renderer);
        assert!(
            tracer_back_end(&streak).distance(launch) < 1e-3,
            "the back end is at {}, not the launch point {launch}",
            tracer_back_end(&streak)
        );
    }

    #[test]
    fn crouched_and_leaning_the_tracer_leaves_from_the_drawn_barrel_end() {
        let (mut game, models) = crouching_held_game();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = HeldRenderer::default();
        settle(&mut game, &mut clock);
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &crouch);
        for _ in 0..40 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        let lean = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        fire_after(&mut game, &mut clock, &mut renderer, &lean, 30);

        assert!(!game.sim().is_standing(), "the player is crouched");
        assert!(game.sim().player_lean().amount() > 0.99, "the player leans");
        let streak = only_streak(&renderer);
        let muzzle = drawn_muzzle_of(&models, &renderer);
        assert!(
            tracer_back_end(&streak).distance(muzzle) < 1e-2,
            "the back end is at {}, the drawn barrel end at {muzzle}",
            tracer_back_end(&streak)
        );
    }

    /// The ticks the run of [`the_frame_rate_does_not_change_where_rounds_strike`] plays.
    const FRAME_RATE_RUN_TICKS: usize = 60;

    /// Plays [`FRAME_RATE_RUN_TICKS`] ticks of a strafing player firing at a wall, drawing frames at
    /// `fps` a second between them, and returns where each round struck, by tick and round id.
    fn strikes_at(fps: usize) -> Vec<(usize, u32, Vec3)> {
        let wall = (Vec3::new(-8.0, 0.0, 20.0), Vec3::new(8.0, 4.0, 20.2));
        let (mut game, _) = observer_game(&[wall]);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = HeldRenderer::default();
        let strafe_and_fire = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                right: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut strikes = Vec::new();
        for tick in 0..FRAME_RATE_RUN_TICKS {
            tick_with(&mut game, &mut clock, &strafe_and_fire);
            for trace in game.sim().round_traces().iter().filter(|trace| trace.ended) {
                strikes.push((tick, trace.id, trace.to));
            }
            let frames = (tick + 1) * fps / 60 - tick * fps / 60;
            for _ in 0..frames {
                held_frame(&mut game, &mut renderer, 0.5);
            }
        }
        strikes
    }

    #[test]
    fn the_frame_rate_does_not_change_where_rounds_strike() {
        let slow = strikes_at(30);
        let fast = strikes_at(144);

        assert!(
            slow.len() >= 2,
            "the run struck the wall {} times",
            slow.len()
        );
        assert_eq!(slow, fast);
    }

    #[test]
    fn looking_down_keeps_torso_and_leg_bones_inside_the_view() {
        let (mut game, models) = held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let walk_and_turn = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                yaw_delta: 0.02,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &walk_and_turn);
        }
        assert!(
            game.sim().player().position.length() > 1.0,
            "the player left the spawn: {:?}",
            game.sim().player().position
        );
        let look_down = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -3.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look_down);
        assert!(
            game.sim().player().pitch < -1.5,
            "the view is straight down: {}",
            game.sim().player().pitch
        );
        game.stage.set_view_rows(FOV_DEGREES as i32, 100);

        held_frame(&mut game, &mut renderer, 1.0);

        let (view, projection, _) = renderer.camera.expect("a frame began");
        let mut outside = Vec::new();
        for bone in [
            "pelvis", "spine_01", "thigh_l", "thigh_r", "calf_l", "calf_r", "foot_l", "foot_r",
        ] {
            let at = bone_in_world(&models, &renderer, bone).translation;
            let clip = projection * view * Vec3::from(at).extend(1.0);
            let inside = clip.w > 0.0
                && clip.x.abs() <= clip.w
                && clip.y.abs() <= clip.w
                && (0.0..=clip.w).contains(&clip.z);
            if !inside {
                outside.push((bone, at, clip));
            }
        }
        assert!(
            outside.is_empty(),
            "outside the view looking down: {outside:?}"
        );
    }

    #[test]
    fn a_pending_look_down_lowers_the_drawn_rifle_hand_before_any_tick() {
        let (mut game, models) = held_game();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        let mut renderer = HeldRenderer::default();
        held_frame(&mut game, &mut renderer, 0.5);
        let level = hold_in_world(&models, &renderer).translation.y;
        let player = game.sim().player();

        mouse(&mut game, 0.0, 200.0);
        held_frame(&mut game, &mut renderer, 0.5);

        let lowered = hold_in_world(&models, &renderer).translation.y;
        assert!(
            lowered < level - 0.02,
            "the hand is at {lowered} after looking down, {level} before"
        );
        assert_eq!(game.sim().player(), player, "no tick ran");
    }

    /// [`held_game`] with the shipped 18-tick crouch leg.
    fn crouching_held_game() -> (SearchlightGame, crate::fp_body::HeldModels) {
        let models = held_models();
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        config.move_settings.crouch_ticks = 18;
        let mode = ArenaMode::without_waves(arena_with(&[], Vec3::ZERO, &[], &[]), config)
            .with_player_body(
                Arc::clone(&models.body),
                crate::test_support::measured_gaits(&models.body),
            );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        (game, models)
    }

    #[test]
    fn the_first_person_body_is_hidden_while_the_player_is_not_standing() {
        let (mut game, models) = crouching_held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let idle = SearchlightCommand::default();
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        let skinned_meshes = models
            .body
            .meshes()
            .iter()
            .filter(|mesh| mesh.skin.is_some())
            .count();
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &idle);
        }
        held_frame(&mut game, &mut renderer, 1.0);
        let drawn_standing = renderer.skinned.len();
        // (the command, ticks of it) for a crouch, a rest, a stand and a rest.
        let script = [(&crouch, 1), (&idle, 40), (&crouch, 1), (&idle, 40)];
        let mut seen = Vec::new();

        for (command, ticks) in script {
            for _ in 0..ticks {
                tick_with(&mut game, &mut clock, command);
                held_frame(&mut game, &mut renderer, 1.0);
                let state = game.sim().player();
                let standing = state.stance == moho_physics::Stance::Stand
                    && state.from == moho_physics::Stance::Stand;
                seen.push((standing, renderer.skinned.len(), state.stance));
            }
        }

        assert_eq!(
            drawn_standing, skinned_meshes,
            "the standing player's body is drawn"
        );
        assert!(skinned_meshes > 0, "the body has skinned meshes");
        for (tick, (standing, drawn, stance)) in seen.iter().enumerate() {
            let expected = if *standing { skinned_meshes } else { 0 };
            assert_eq!(
                *drawn, expected,
                "tick {tick}: {drawn} skinned draws with the player {stance:?}, standing {standing}"
            );
        }
        assert!(
            seen.iter().any(|(standing, _, _)| !standing),
            "the player never left standing"
        );
        assert!(
            !seen[0].0 && seen.last().is_some_and(|(standing, _, _)| *standing),
            "the first tick of the crouch is not standing and the script ends standing"
        );
    }

    #[test]
    fn a_crouched_player_still_sees_the_rifle_and_magazine_near_the_eye() {
        let (mut game, models) = crouching_held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        let held_meshes = models.rifle.meshes().len() + models.magazine.meshes().len();
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        tick_with(&mut game, &mut clock, &crouch);
        for _ in 0..40 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }

        held_frame(&mut game, &mut renderer, 1.0);

        assert!(!game.sim().is_standing(), "the player is crouched");
        assert!(
            renderer.skinned.is_empty(),
            "the crouched body is not drawn"
        );
        let (_, _, eye) = renderer.camera.expect("a frame began");
        let held: Vec<Vec3> = renderer
            .placed
            .iter()
            .filter(|instance| !at_identity(instance))
            .map(|instance| Vec3::from(placement(instance).translation))
            .collect();
        assert_eq!(
            held.len(),
            held_meshes,
            "one placement per rifle and magazine mesh"
        );
        assert!(
            held.iter().all(|at| at.distance(eye) < 1.0),
            "the rifle and magazine are not by the crouched eye {eye:?}: {held:?}"
        );
    }
    #[test]
    fn an_interrupted_reload_draws_no_magazine_in_the_rifle_or_the_hand() {
        use searchlight_rules::Stage;

        let models = held_models();
        let mode = ArenaMode::without_waves(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            test_config(rifle_from(mag(30, 5)), vec![mag(30, 30)]),
        )
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let idle = SearchlightCommand::default();
        let reload = SearchlightCommand {
            reload: true,
            ..SearchlightCommand::default()
        };
        let sprint = SearchlightCommand {
            sprint: true,
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let drawn = |renderer: &HeldRenderer| {
            renderer
                .placed
                .iter()
                .filter(|instance| !at_identity(instance))
                .count()
        };
        for _ in 0..5 {
            tick_with(&mut game, &mut clock, &idle);
        }
        held_frame(&mut game, &mut renderer, 1.0);
        let loaded = drawn(&renderer);

        tick_with(&mut game, &mut clock, &reload);
        let mut ticks = 0;
        while game.sim().reload_view().map(|view| view.stage) != Some(Stage::Seat) {
            tick_with(&mut game, &mut clock, &idle);
            ticks += 1;
            assert!(ticks < 600, "the reload never reached the seat stage");
        }
        held_frame(&mut game, &mut renderer, 1.0);
        let seating = drawn(&renderer);
        assert!(
            game.sim().rifle().magazine().is_none(),
            "the old magazine is out of the rifle"
        );
        tick_with(&mut game, &mut clock, &sprint);
        held_frame(&mut game, &mut renderer, 1.0);
        let interrupted = drawn(&renderer);

        let magazine_meshes = models.magazine.meshes().len();
        assert!(magazine_meshes > 0, "the magazine has meshes");
        assert!(!game.sim().is_reloading(), "the sprint stopped the reload");
        assert_eq!(game.sim().rifle().magazine(), None, "the well is empty");
        assert_eq!(
            seating, loaded,
            "the new magazine is drawn in the hand while it seats"
        );
        assert_eq!(
            interrupted,
            loaded - magazine_meshes,
            "no magazine is drawn once the reload is cut: {loaded} meshes with one, {interrupted} after"
        );
    }

    #[test]
    fn an_interrupted_reload_draws_no_magazine_in_the_observer_view() {
        use searchlight_rules::Stage;

        let models = held_models();
        let mode = ArenaMode::without_waves(
            arena_with(&[], Vec3::ZERO, &[], &[]),
            test_config(rifle_from(mag(30, 5)), vec![mag(30, 30)]),
        )
        .with_player_body(
            Arc::clone(&models.body),
            crate::test_support::measured_gaits(&models.body),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let idle = SearchlightCommand::default();
        let reload = SearchlightCommand {
            reload: true,
            ..SearchlightCommand::default()
        };
        let sprint = SearchlightCommand {
            sprint: true,
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let drawn = |renderer: &HeldRenderer| {
            renderer
                .placed
                .iter()
                .filter(|instance| !at_identity(instance))
                .count()
        };
        run_observer(&mut game);
        for _ in 0..5 {
            tick_with(&mut game, &mut clock, &idle);
        }
        held_frame(&mut game, &mut renderer, 1.0);
        let loaded = drawn(&renderer);

        tick_with(&mut game, &mut clock, &reload);
        let mut ticks = 0;
        while game.sim().reload_view().map(|view| view.stage) != Some(Stage::Seat) {
            tick_with(&mut game, &mut clock, &idle);
            ticks += 1;
            assert!(ticks < 600, "the reload never reached the seat stage");
        }
        tick_with(&mut game, &mut clock, &sprint);
        held_frame(&mut game, &mut renderer, 1.0);
        let interrupted = drawn(&renderer);

        let magazine_meshes = models.magazine.meshes().len();
        assert!(magazine_meshes > 0, "the magazine has meshes");
        assert!(
            loaded >= magazine_meshes,
            "the observer view draws the rifle and magazine: {loaded} placed"
        );
        assert!(!game.sim().is_reloading(), "the sprint stopped the reload");
        assert_eq!(game.sim().rifle().magazine(), None, "the well is empty");
        assert_eq!(
            interrupted,
            loaded - magazine_meshes,
            "no magazine is drawn in the observer view once the reload is cut: {loaded} meshes with one, {interrupted} after"
        );
    }

    #[test]
    fn restarting_while_crouched_draws_the_first_person_body_again() {
        let (mut game, models) = crouching_held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let crouch = SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        };
        let skinned_meshes = models
            .body
            .meshes()
            .iter()
            .filter(|mesh| mesh.skin.is_some())
            .count();
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        tick_with(&mut game, &mut clock, &crouch);
        for _ in 0..40 {
            tick_with(&mut game, &mut clock, &SearchlightCommand::default());
        }
        held_frame(&mut game, &mut renderer, 1.0);
        let hidden_crouched = renderer.skinned.len();
        game.mode.sim_mut().kill_player();

        tick_with(&mut game, &mut clock, &restart_command());
        held_frame(&mut game, &mut renderer, 1.0);

        assert_eq!(hidden_crouched, 0, "the crouched body is not drawn");
        assert!(
            game.sim().is_standing(),
            "the restarted player should stand"
        );
        assert_eq!(
            renderer.skinned.len(),
            skinned_meshes,
            "the restarted standing player's body is drawn"
        );
    }

    #[test]
    fn closing_the_inventory_with_shift_held_through_it_does_not_stand_a_crouched_player_up() {
        let mut game = game();
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.step(&mut game, 5);
        press(game.input_mut(), SearchlightAction::Sprint);
        headless.step(&mut game, 5);
        press(game.input_mut(), SearchlightAction::Crouch);
        headless.step(&mut game, 5);
        let crouched = game.sim().player().stance;

        game.open_inventory();
        headless.step(&mut game, 5);
        press(game.input_mut(), SearchlightAction::Sprint);
        headless.step(&mut game, 5);
        game.close_inventory();
        headless.step(&mut game, 20);

        assert_eq!(
            crouched,
            moho_physics::Stance::Crouch,
            "the setup never crouched"
        );
        assert_eq!(
            game.sim().player().stance,
            moho_physics::Stance::Crouch,
            "closing the inventory with Shift down stood the player up"
        );
    }
}

/// The menus, observed through the shell's screen stack and the game's outward behavior.
#[cfg(test)]
mod menu_tests {
    use moho_app::GameClock;
    use moho_input::key::MouseButton;
    use moho_ui_shell::MenuItem;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceEvent, DeviceId, WindowEvent};

    use super::tests::game_with_a_moving_enemy;
    use super::*;

    const MAIN: [&str; 3] = ["Play", "Settings", "Quit"];
    const PAUSE: [&str; 3] = ["Resume", "Settings", "Quit"];

    fn menu_game() -> SearchlightGame {
        game_with_a_moving_enemy().with_main_menu()
    }

    /// A game in play, its look set up so mouse motion would turn the view.
    fn playing_game() -> SearchlightGame {
        let mut game = game_with_a_moving_enemy();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        game.stage.capture_cursor();
        game
    }

    fn press_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
        for &key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
    }

    fn pause(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_keys(game, ctx, &[Key::Escape]);
        assert_eq!(game.screen, Screen::Paused, "Escape did not pause");
    }

    /// The labels of the screen the player sees on top.
    fn labels(game: &SearchlightGame) -> Vec<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, .. } => Some(label.clone()),
                MenuItem::Setting(_)
                | MenuItem::Apply
                | MenuItem::Control { .. }
                | MenuItem::Details { .. }
                | MenuItem::GameSlider(_)
                | MenuItem::GameChoice(_) => None,
            })
            .collect()
    }

    fn title(game: &SearchlightGame) -> Option<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.title.clone()
    }

    fn menu_is_open(game: &SearchlightGame) -> bool {
        game.stage.shell().menu_mut().is_open()
    }

    /// The centre of row `row` of a `rows`-row screen on the 1280 by 720 test window.
    fn row_point(rows: usize, row: usize) -> [f64; 2] {
        [640.0, 360.0 + (row as f64 - (rows - 1) as f64 / 2.0) * 56.0]
    }

    fn move_cursor(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
        game.event(
            ctx,
            Event::Window(WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(at[0], at[1]),
            }),
        );
    }

    fn click(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        let left = Input::Mouse(MouseButton::Left);
        game.route_input(ctx, left, true, false);
        game.route_input(ctx, left, false, false);
    }

    fn mouse_motion(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, dx: f64, dy: f64) {
        game.event(
            ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (dx, dy) }),
        );
    }

    #[test]
    fn the_main_menu_survives_replacing_the_shell() {
        let shell = UiShell::new(console_commands::console(&BTreeMap::new()).0);
        let mut game = game_with_a_moving_enemy()
            .with_main_menu()
            .with_shell(shell);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        assert_eq!(game.screen, Screen::MainMenu);
        assert!(menu_is_open(&game), "the new shell has no menu open");
        assert_eq!(labels(&game), MAIN);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        assert_eq!(game.screen, Screen::Playing);
    }

    #[test]
    fn down_from_play_focuses_settings_and_up_focuses_quit() {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut down = menu_game();
        assert_eq!(labels(&down), MAIN);
        let mut up = menu_game();
        let up_clock = GameClock::default();
        let mut up_ctx = EventContext::new(&up_clock, None, None);

        press_keys(&mut down, &mut ctx, &[Key::ArrowDown, Key::Enter]);
        press_keys(&mut up, &mut up_ctx, &[Key::ArrowUp, Key::Enter]);

        assert_eq!(title(&down).as_deref(), Some("Settings"));
        assert!(!ctx.exit_requested());
        assert!(up_ctx.exit_requested());
    }

    #[test]
    fn enter_on_quit_requests_exit() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        assert_eq!(labels(&game), MAIN);

        press_keys(
            &mut game,
            &mut ctx,
            &[Key::ArrowDown, Key::ArrowDown, Key::Enter],
        );

        assert!(ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
    }

    #[test]
    fn clicking_resume_returns_to_play() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);
        assert!(!game.stage.cursor_captured, "the cursor is free in a menu");
        press_keys(&mut game, &mut ctx, &[Key::ArrowDown]);

        move_cursor(&mut game, &mut ctx, row_point(3, 0));
        click(&mut game, &mut ctx);

        assert_eq!(game.screen, Screen::Playing);
        assert!(!menu_is_open(&game));
        assert!(game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn a_click_that_misses_every_row_chooses_nothing() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        assert_eq!(labels(&game), MAIN);

        move_cursor(&mut game, &mut ctx, [10.0, 10.0]);
        click(&mut game, &mut ctx);

        assert_eq!(game.screen, Screen::MainMenu);
        assert_eq!(labels(&game), MAIN);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn back_from_settings_shows_the_menu_it_came_from() {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut main = menu_game();
        let mut paused = playing_game();
        pause(&mut paused, &mut ctx);
        assert_eq!(labels(&main), MAIN);
        assert_eq!(labels(&paused), PAUSE);

        for game in [&mut main, &mut paused] {
            press_keys(game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
            let settings = (title(game), labels(game));
            press_keys(game, &mut ctx, &[Key::Escape]);
            let after_back = (title(game), labels(game));
            press_keys(game, &mut ctx, &[Key::Enter]);
            let reopened = title(game);

            assert_eq!(
                settings,
                (
                    Some("Settings".to_owned()),
                    [
                        "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
                    ]
                    .map(String::from)
                    .to_vec()
                )
            );
            assert_eq!(after_back.0, None);
            assert_eq!(reopened.as_deref(), Some("Settings"), "Back kept the focus");
        }
        assert_eq!(main.screen, Screen::MainMenu);
        assert_eq!(paused.screen, Screen::Paused);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn escape_in_settings_from_pause_shows_the_pause_menu_still_paused() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);
        let world = (game.sim().player(), game.sim().enemy_state(0));
        press_keys(&mut game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
        assert_eq!(title(&game).as_deref(), Some("Settings"));

        press_keys(&mut game, &mut ctx, &[Key::Escape]);

        assert_eq!(labels(&game), PAUSE);
        assert_eq!(game.screen, Screen::Paused);
        assert!(!game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
        assert_eq!((game.sim().player(), game.sim().enemy_state(0)), world);
    }

    #[test]
    fn escape_on_the_pause_menu_resumes_and_on_the_main_menu_does_nothing() {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut paused = playing_game();
        pause(&mut paused, &mut ctx);
        assert_eq!(labels(&paused), PAUSE);
        let mut main = menu_game();
        assert_eq!(labels(&main), MAIN);

        press_keys(&mut paused, &mut ctx, &[Key::Escape]);
        press_keys(&mut main, &mut ctx, &[Key::Escape]);

        assert_eq!(paused.screen, Screen::Playing);
        assert!(!menu_is_open(&paused));
        assert!(paused.stage.cursor_captured);
        assert_eq!(main.screen, Screen::MainMenu);
        assert_eq!(labels(&main), MAIN);
    }

    #[test]
    fn fire_and_mouse_behind_the_pause_menu_do_nothing() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);

        move_cursor(&mut game, &mut ctx, [5.0, 5.0]);
        game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), true, false);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        mouse_motion(&mut game, &mut ctx, 40.0, 30.0);
        let command = game.command();

        assert!(!command.fire);
        assert_eq!(command.movement.forward, 0.0);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(labels(&game), PAUSE);
    }

    #[test]
    fn forward_held_as_the_pause_menu_opens_does_not_move_after_resume() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        assert_eq!(game.command().movement.forward, 1.0);

        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);
        game.route_input(&mut ctx, Input::Key(Key::W), false, false);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let resumed = game.command();
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        let pressed_again = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert!(!menu_is_open(&game));
        assert_eq!(resumed.movement.forward, 0.0);
        assert_eq!(pressed_again.movement.forward, 1.0);
    }
}

#[cfg(test)]
mod read_checks;

/// The Settings screen as the player drives it: through keys and the game's frames, with the
/// prefs file and the renderer as the places a change shows.
#[cfg(test)]
mod settings_tests {
    use std::time::Duration;

    use moho_app::GameClock;
    use moho_core::prefs::{Prefs, WindowMode as Saved};
    use moho_input::bindings::ActionBindings;
    use moho_ui_shell::{EngineSetting, MenuItem};
    use winit::event::DeviceEvent;

    use super::tests::game_with_a_moving_enemy;
    use super::*;
    use crate::input::build_action_map;

    const SIZE: [f32; 2] = [1280.0, 720.0];
    const PAUSE: [&str; 3] = ["Resume", "Settings", "Quit"];

    /// Records the engine's quality calls; the draw calls do nothing.
    #[derive(Default)]
    struct QualityRenderer {
        shadow: Vec<u8>,
        /// Highest shadow level the fake GPU can allocate; `None` allows every level.
        shadow_cap: Option<u8>,
        ssao: Vec<u8>,
    }

    impl RendererBackend for QualityRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            0
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            0
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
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
            self.shadow.push(quality);
            self.shadow_cap.map_or(quality, |cap| quality.min(cap))
        }
        fn set_ssao_quality(&mut self, quality: u8) {
            self.ssao.push(quality);
        }
    }

    #[derive(Debug, PartialEq)]
    struct Requests {
        paused: Option<bool>,
        window_mode: Option<WindowMode>,
        window_size: Option<(u32, u32)>,
    }

    fn run_frame(game: &mut SearchlightGame, renderer: &mut QualityRenderer) -> Requests {
        let clock = GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(Duration::from_millis(16), &clock, Some(backend), None);
        game.frame(&mut ctx, 0.5);
        Requests {
            paused: ctx.requested_paused(),
            window_mode: ctx.requested_window_mode(),
            window_size: ctx.requested_window_size(),
        }
    }

    fn settings_file(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join("searchlight.ini")
    }

    fn with_prefs(game: SearchlightGame, prefs: Prefs, path: &Path) -> SearchlightGame {
        game.with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
    }

    fn main_menu_game(prefs: Prefs, path: &Path) -> SearchlightGame {
        with_prefs(game_with_a_moving_enemy().with_main_menu(), prefs, path)
    }

    fn playing_game(prefs: Prefs, path: &Path) -> SearchlightGame {
        with_prefs(game_with_a_moving_enemy(), prefs, path)
    }

    fn game_prefs(game: &SearchlightGame) -> &Prefs {
        game.debug_settings
            .as_ref()
            .expect("the game holds debug settings")
            .prefs()
    }

    fn saved(path: &Path) -> Prefs {
        assert!(path.exists(), "nothing was saved to {}", path.display());
        let (prefs, warnings) = Prefs::load_from(path);
        assert_eq!(warnings, vec![]);
        prefs
    }

    fn press_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
        for &key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
    }

    fn back_button() -> MenuItem<MenuAction> {
        MenuItem::Button {
            label: "Back".to_owned(),
            action: MenuAction::Back,
        }
    }

    fn focus_item(game: &SearchlightGame, item: &MenuItem<MenuAction>) {
        let mut shell = game.stage.shell();
        let menu = shell.menu_mut();
        let screen = menu.top().expect("a menu screen is open");
        let row = screen
            .items
            .iter()
            .position(|candidate| candidate == item)
            .expect("the screen lists the item");
        let first = moho_ui_shell::menu::layout(screen, SIZE)[0];
        let centre = [
            (first.min[0] + first.max[0]) / 2.0,
            (first.min[1] + first.max[1]) / 2.0,
        ];
        // The sixteen-row Settings screen scrolls at this window size, so a row below the fold
        // has no point to hover: go to the first row, then step down to `row`.
        menu.scroll(-1000.0);
        menu.hover(centre, SIZE);
        for _ in 0..row {
            menu.on_key(Input::Key(Key::ArrowDown), true, false);
        }
    }

    fn change(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        setting: EngineSetting,
        keys: &[Key],
    ) {
        show_page_of(game, ctx, setting);
        focus_item(game, &MenuItem::Setting(setting));
        press_keys(game, ctx, keys);
    }

    /// Opens the Settings page `setting` is on, going back to the categories first when another
    /// page is open; that page's unapplied changes are discarded.
    fn show_page_of(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        setting: EngineSetting,
    ) {
        let page = crate::menu::page_of(setting);
        if title(game).as_deref() == Some(page.label()) {
            return;
        }
        if title(game).as_deref() != Some("Settings") {
            click_back(game, ctx);
        }
        focus_item(
            game,
            &MenuItem::Button {
                label: page.label().to_owned(),
                action: MenuAction::Page(page),
            },
        );
        press_keys(game, ctx, &[Key::Enter]);
        assert_eq!(title(game).as_deref(), Some(page.label()));
    }

    fn click_apply(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        focus_item(game, &MenuItem::Apply);
        press_keys(game, ctx, &[Key::Enter]);
    }

    fn click_back(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        focus_item(game, &back_button());
        press_keys(game, ctx, &[Key::Enter]);
    }

    /// Opens Settings from the main menu, whose Settings row is its second.
    fn open_settings_from_main_menu(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_keys(game, ctx, &[Key::ArrowDown, Key::Enter]);
        assert_eq!(title(game).as_deref(), Some("Settings"));
    }

    fn title(game: &SearchlightGame) -> Option<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.title.clone()
    }

    fn labels(game: &SearchlightGame) -> Vec<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, .. } => Some(label.clone()),
                MenuItem::Setting(_)
                | MenuItem::Apply
                | MenuItem::Control { .. }
                | MenuItem::Details { .. }
                | MenuItem::GameSlider(_)
                | MenuItem::GameChoice(_) => None,
            })
            .collect()
    }

    /// The look one mouse movement turns the game's input map into, leaving the map as it was.
    fn look_of(map: &mut ActionMap<SearchlightAction>) -> (f32, f32) {
        map.reset_look();
        map.mouse_motion(40.0, 25.0);
        map.sample_frame(Duration::from_millis(16));
        let look = map.pending_look();
        map.reset_look();
        look
    }

    fn reference_map(prefs: &Prefs) -> ActionMap<SearchlightAction> {
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        build_action_map(bindings, prefs)
    }

    #[test]
    fn settings_shows_the_saved_sensitivity() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = main_menu_game(
            Prefs::default().with_mouse_sensitivity(2.5),
            &settings_file(&dir),
        );
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        open_settings_from_main_menu(&mut game, &mut ctx);
        show_page_of(&mut game, &mut ctx, EngineSetting::MouseSensitivity);

        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("Mouse is open");
        let expected = vec![
            MenuItem::Setting(EngineSetting::MouseSensitivity),
            MenuItem::Setting(EngineSetting::MouseSmoothing),
            MenuItem::Setting(EngineSetting::InvertMouseY),
            MenuItem::Apply,
            back_button(),
        ];
        assert_eq!(
            screen.items, expected,
            "the three mouse rows, Apply and Back"
        );
        assert_eq!(screen.back, Some(MenuAction::Back));
        assert_eq!(
            screen.settings.map(|settings| settings.mouse_sensitivity),
            Some(2.5)
        );
    }

    #[test]
    fn a_shadow_quality_the_gpu_cannot_allocate_is_saved_at_the_level_it_fell_back_to() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(4);
        let mut game = main_menu_game(prefs, &path);
        let mut renderer = QualityRenderer {
            shadow_cap: Some(2),
            ..QualityRenderer::default()
        };

        run_frame(&mut game, &mut renderer);

        assert_eq!(renderer.shadow, vec![4]);
        assert_eq!(game_prefs(&game).shadow_quality(), 2);
        assert_eq!(
            saved(&path).shadow_quality(),
            2,
            "the next start asks for 2"
        );
    }

    #[test]
    fn a_shadow_quality_the_gpu_allocates_is_not_saved_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(4);
        let mut game = main_menu_game(prefs, &path);

        run_frame(&mut game, &mut QualityRenderer::default());

        assert!(!path.exists(), "nothing changed, so nothing was written");
    }

    #[test]
    fn a_change_before_apply_leaves_prefs_and_audio_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let mut renderer = QualityRenderer::default();
        run_frame(&mut game, &mut renderer);
        let launch = (renderer.shadow.clone(), renderer.ssao.clone());
        let look_before = look_of(&mut game.input);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);

        change(
            &mut game,
            &mut ctx,
            EngineSetting::MusicVolume,
            &[Key::ArrowRight, Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::ShadowQuality,
            &[Key::ArrowLeft],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::WindowMode,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::InvertMouseY,
            &[Key::Enter],
        );
        let requests = run_frame(&mut game, &mut renderer);

        let prefs = game_prefs(&game);
        assert_eq!(prefs.music_volume(), 6.0);
        assert_eq!(prefs.shadow_quality(), 3);
        assert_eq!(prefs.window_mode(), Saved::Windowed);
        assert!(!prefs.invert_mouse_y());
        assert!(!path.exists(), "an unapplied change was saved");
        assert_eq!((renderer.shadow, renderer.ssao), launch);
        assert_eq!(requests.window_mode, None);
        assert_eq!(requests.window_size, None);
        assert_eq!(look_of(&mut game.input), look_before);
    }

    #[test]
    fn apply_sets_the_look_from_the_applied_values() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = main_menu_game(Prefs::default(), &settings_file(&dir));
        let look_before = look_of(&mut game.input);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);
        let mut applied = Prefs::default();
        *applied.mouse_sensitivity_mut() = 10.0;
        *applied.invert_mouse_y_mut() = true;

        change(
            &mut game,
            &mut ctx,
            EngineSetting::MouseSensitivity,
            &[Key::ArrowRight; 80],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::InvertMouseY,
            &[Key::Enter],
        );
        click_apply(&mut game, &mut ctx);

        let look = look_of(&mut game.input);
        assert_ne!(look, look_before, "the look did not change");
        assert_eq!(look, look_of(&mut reference_map(&applied)));
    }

    #[test]
    fn saved_settings_apply_on_the_first_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(1);
        prefs.set_ssao_quality(2);
        prefs.set_window_resolution(1280, 720);
        let mut game = main_menu_game(prefs, &settings_file(&dir));
        let mut unconfigured = game_with_a_moving_enemy().with_main_menu();
        let mut renderer = QualityRenderer::default();
        let mut bare_renderer = QualityRenderer::default();

        let first = run_frame(&mut game, &mut renderer);
        let after_first = (renderer.shadow.clone(), renderer.ssao.clone());
        let second = run_frame(&mut game, &mut renderer);
        run_frame(&mut unconfigured, &mut bare_renderer);

        assert_eq!(after_first, (vec![1], vec![2]));
        assert_eq!(first.window_size, Some((1280, 720)));
        assert_eq!((renderer.shadow, renderer.ssao), after_first);
        assert_eq!(second.window_size, None, "the launch settings apply once");
        assert_eq!(second.window_mode, None);
        assert!(
            bare_renderer.shadow.is_empty(),
            "no saved settings, no apply"
        );
    }

    /// How many streaks the game's scene lets live, found by asking for more than any cap.
    fn effects_cap(game: &mut SearchlightGame) -> usize {
        let effects = game.stage.scene.effects_mut();
        for _ in 0..300 {
            effects.begin_streak(moho_renderer::StreakStyle::new(1.0, 0.1, 0));
        }
        effects.live()
    }

    #[test]
    fn the_saved_effects_quality_applies_on_the_first_frame() {
        for (quality, cap) in [(0, 0), (1, 32)] {
            let dir = tempfile::tempdir().unwrap();
            let mut prefs = Prefs::default();
            prefs.set_effects_quality(quality);
            let mut game = main_menu_game(prefs, &settings_file(&dir));
            let mut renderer = QualityRenderer::default();

            run_frame(&mut game, &mut renderer);

            assert_eq!(effects_cap(&mut game), cap, "saved quality {quality}");
        }
    }

    #[test]
    fn applying_settings_caps_the_scenes_effects() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = main_menu_game(Prefs::default(), &settings_file(&dir));
        let mut renderer = QualityRenderer::default();
        run_frame(&mut game, &mut renderer);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);
        change(
            &mut game,
            &mut ctx,
            EngineSetting::EffectsQuality,
            &[Key::ArrowLeft, Key::ArrowLeft],
        );
        click_apply(&mut game, &mut ctx);
        let untouched_dir = tempfile::tempdir().unwrap();
        let mut untouched = main_menu_game(Prefs::default(), &settings_file(&untouched_dir));
        run_frame(&mut untouched, &mut QualityRenderer::default());
        let default_cap = effects_cap(&mut untouched);

        run_frame(&mut game, &mut renderer);

        assert_ne!(default_cap, 32, "the default cap is not the applied one");
        assert_eq!(game_prefs(&game).effects_quality(), 1);
        assert_eq!(effects_cap(&mut game), 32);
    }

    #[test]
    fn an_applied_change_reaches_the_renderer_and_window_on_the_next_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let mut renderer = QualityRenderer::default();
        run_frame(&mut game, &mut renderer);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);

        change(
            &mut game,
            &mut ctx,
            EngineSetting::ShadowQuality,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::SsaoQuality,
            &[Key::ArrowLeft],
        );
        let before_apply = renderer.shadow.len();
        click_apply(&mut game, &mut ctx);
        change(
            &mut game,
            &mut ctx,
            EngineSetting::WindowMode,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::Resolution,
            &[Key::ArrowRight],
        );
        click_apply(&mut game, &mut ctx);
        let applied = run_frame(&mut game, &mut renderer);
        let after = run_frame(&mut game, &mut renderer);

        assert_eq!(before_apply, 1, "only the launch settings so far");
        assert_eq!(renderer.shadow, vec![3, 4]);
        assert_eq!(renderer.ssao, vec![3, 2]);
        assert_eq!(applied.window_mode, Some(WindowMode::Borderless));
        assert_eq!(applied.window_size, Some((2560, 1440)));
        assert_eq!(after.window_size, None, "an applied value is taken once");
        let reloaded = saved(&path);
        assert_eq!(reloaded.shadow_quality(), 4);
        assert_eq!(reloaded.ssao_quality(), 2);
        assert_eq!(reloaded.window_mode(), Saved::Borderless);
        assert_eq!(reloaded.window_resolution(), (2560, 1440));
    }

    #[test]
    fn back_after_changing_window_mode_keeps_prefs_and_reopens_with_the_old_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);
        change(
            &mut game,
            &mut ctx,
            EngineSetting::WindowMode,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::ShadowQuality,
            &[Key::ArrowLeft],
        );

        click_back(&mut game, &mut ctx);
        click_back(&mut game, &mut ctx);
        let after_back = (title(&game), game_prefs(&game).window_mode());
        let saved_by_back = path.exists();
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        show_page_of(&mut game, &mut ctx, EngineSetting::ShadowQuality);
        let reopened = {
            let mut shell = game.stage.shell();
            shell.menu_mut().top().and_then(|screen| screen.settings)
        };
        click_apply(&mut game, &mut ctx);

        assert_eq!(after_back, (None, Saved::Windowed));
        assert!(!saved_by_back, "Back saved the discarded change");
        let reopened = reopened.expect("Settings reopened with its values");
        assert_eq!(reopened.window_mode, Saved::Windowed);
        assert_eq!(reopened.shadow_quality, 3);
        let applied = saved(&path);
        assert_eq!(applied.window_mode(), Saved::Windowed, "Apply after Back");
        assert_eq!(applied.shadow_quality(), 3);
    }

    #[test]
    fn apply_and_back_from_pause_settings_leave_the_game_paused() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = playing_game(Prefs::default(), &settings_file(&dir));
        let mut renderer = QualityRenderer::default();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        press_keys(&mut game, &mut ctx, &[Key::Escape]);
        assert_eq!(game.screen, Screen::Paused);
        press_keys(&mut game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
        assert_eq!(title(&game).as_deref(), Some("Settings"));
        let world = (game.sim().player(), game.sim().enemy_state(0));

        change(
            &mut game,
            &mut ctx,
            EngineSetting::SoundEffectVolume,
            &[Key::ArrowLeft],
        );
        click_apply(&mut game, &mut ctx);
        let after_apply = (game.screen, title(&game));
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) }),
        );
        let paused_by_event = ctx.requested_paused();
        let applied_frame = run_frame(&mut game, &mut renderer);
        click_back(&mut game, &mut ctx);
        click_back(&mut game, &mut ctx);
        let after_back = (game.screen, labels(&game));
        let back_frame = run_frame(&mut game, &mut renderer);

        assert_eq!(after_apply, (Screen::Paused, Some("Audio".to_owned())));
        assert_eq!(paused_by_event, Some(true));
        assert_eq!(applied_frame.paused, Some(true));
        assert_eq!(
            after_back,
            (Screen::Paused, PAUSE.map(String::from).to_vec())
        );
        assert_eq!(back_frame.paused, Some(true));
        assert_eq!((game.sim().player(), game.sim().enemy_state(0)), world);
    }

    #[test]
    fn a_console_debug_value_survives_a_settings_apply() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.stage.shell().console_mut().submit("tgm 1");
        game.command();
        open_settings_from_main_menu(&mut game, &mut ctx);

        change(
            &mut game,
            &mut ctx,
            EngineSetting::SoundEffectVolume,
            &[Key::ArrowRight, Key::ArrowRight],
        );
        click_apply(&mut game, &mut ctx);
        let after_apply = saved(&path);
        game.stage.shell().console_mut().submit("tgm");
        game.command();
        let after_console = saved(&path);

        assert_eq!(after_apply.sound_effect_volume(), 9.0);
        assert_eq!(after_apply.debug_value("god_mode"), Some("1"));
        assert_eq!(after_console.sound_effect_volume(), 9.0);
        assert_eq!(after_console.debug_value("god_mode"), Some("0"));
    }
}

#[cfg(test)]
mod presentation_tests {

    use super::*;

    #[test]
    fn box_triangles_wind_counter_clockwise_seen_from_outside() {
        let centre = Vec3::new(1.0, 2.0, 3.0);
        let mesh = box_mesh(centre, Vec3::new(0.5, 1.0, 0.25));

        for (tri, indices) in mesh.indices().chunks(3).enumerate() {
            let at = |i: u32| Vec3::from(mesh.positions()[i as usize]);
            let (a, b, c) = (at(indices[0]), at(indices[1]), at(indices[2]));
            let facing = (b - a).cross(c - a);
            let outward = (a + b + c) / 3.0 - centre;
            let stated = Vec3::from(mesh.normals()[indices[0] as usize]);

            assert!(facing.dot(outward) > 0.0, "triangle {tri} faces inward");
            assert!(facing.normalize().dot(stated) > 0.999, "triangle {tri}");
        }
    }

    #[test]
    fn the_crosshair_sends_its_texture_once_and_centres_four_bars() {
        let mut crosshair = Crosshair::default();

        let first = crosshair.ui_frame([800, 600]).expect("a frame");
        let second = crosshair.ui_frame([800, 600]).expect("a frame");

        assert_eq!(first.textures_set.len(), 1);
        assert!(second.textures_set.is_empty());
        let mesh = &first.meshes[0];
        assert_eq!(mesh.vertices.len(), 16);
        assert_eq!(mesh.indices.len(), 24);
        assert!(mesh.indices.iter().all(|&i| (i as usize) < 16));
        let xs: Vec<f32> = mesh.vertices.iter().map(|v| v.pos[0]).collect();
        let ys: Vec<f32> = mesh.vertices.iter().map(|v| v.pos[1]).collect();
        let centre = |v: &[f32]| {
            (v.iter().copied().fold(f32::MAX, f32::min)
                + v.iter().copied().fold(f32::MIN, f32::max))
                / 2.0
        };
        assert_eq!((centre(&xs), centre(&ys)), (400.0, 300.0));
    }

    #[test]
    fn a_hit_lights_only_the_struck_segment_until_the_flash_runs_out() {
        let mut stage = Stage::new();
        stage.add_arena(Vec::new(), &[Vec3::ZERO]);
        let hit = Feedback::Hit {
            target: 0,
            part: BodyPart::Head,
            report: searchlight_rules::Body::new(searchlight_rules::BodyProfile {
                max_health: 10,
                head_status: 10,
                arm_status: 10,
                leg_status: 10,
            })
            .hit(BodyPart::Head, 1),
            point: Vec3::ZERO,
        };

        stage.react(&hit, None);
        let lit: Vec<bool> = stage.segments.iter().map(|s| s.flash_left > 0).collect();
        for _ in 0..FLASH_TICKS {
            stage.tick_flashes();
        }

        assert_eq!(lit, [true, false, false, false, false, false]);
        assert!(stage.segments.iter().all(|s| s.flash_left == 0));
        assert_eq!(stage.status, "hit the head for 1");
    }
}

#[cfg(test)]
mod mutation_tests {
    use moho_renderer::FrameError;

    use crate::sim::{STAND_HEIGHT, dummy_hit_volumes};

    use super::*;

    /// Records what the stage hands the backend; mesh handles count up from 1.
    #[derive(Default)]
    struct FakeRenderer {
        next_handle: u32,
        lighting: Option<LightingGpu>,
        materials: Vec<MaterialGpu>,
        camera: Option<(Mat4, Mat4, Vec3)>,
        draws: Vec<(u32, InstanceGpu)>,
    }

    impl FakeRenderer {
        /// The material each world draw uses, in draw order.
        fn drawn_materials(&self) -> Vec<MaterialGpu> {
            self.draws
                .iter()
                .map(|(_, instance)| self.materials[instance.material as usize])
                .collect()
        }
    }

    impl RendererBackend for FakeRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            unreachable!("world meshes upload indexed meshes")
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            self.next_handle += 1;
            self.next_handle
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), FrameError> {
            self.camera = Some((camera.view, camera.lens.projection(16.0 / 9.0), camera.eye));
            self.draws.clear();
            Ok(())
        }
        fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
            self.draws
                .extend(instances.iter().map(|instance| (mesh, *instance)));
        }
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, materials: &[MaterialGpu]) {
            self.materials = materials.to_vec();
        }
        fn update_lighting(&mut self, lighting: LightingGpu) {
            self.lighting = Some(lighting);
        }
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

    fn head_hit() -> Feedback {
        let report = Body::new(BodyProfile {
            max_health: 10,
            head_status: 10,
            arm_status: 10,
            leg_status: 10,
        })
        .hit(BodyPart::Head, 1);
        Feedback::Hit {
            target: 0,
            part: BodyPart::Head,
            report,
            point: Vec3::ZERO,
        }
    }

    fn assert_material(actual: MaterialGpu, expected: Paint) {
        let expected = expected.to_gpu();
        assert_eq!(
            (actual.albedo, actual.params),
            (expected.albedo, expected.params)
        );
    }

    fn draw_once(stage: &mut Stage, renderer: &mut FakeRenderer) {
        stage.draw(renderer, (Mat4::IDENTITY, Vec3::ZERO));
    }

    #[test]
    fn box_mesh_emits_exact_corners_normals_and_indices() {
        let mesh = box_mesh(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.5, 1.0, 0.25));

        let expected_positions: [[f32; 3]; 24] = [
            [1.5, 1.0, 2.75],
            [1.5, 3.0, 2.75],
            [1.5, 3.0, 3.25],
            [1.5, 1.0, 3.25],
            [0.5, 1.0, 2.75],
            [0.5, 1.0, 3.25],
            [0.5, 3.0, 3.25],
            [0.5, 3.0, 2.75],
            [0.5, 3.0, 2.75],
            [0.5, 3.0, 3.25],
            [1.5, 3.0, 3.25],
            [1.5, 3.0, 2.75],
            [0.5, 1.0, 2.75],
            [1.5, 1.0, 2.75],
            [1.5, 1.0, 3.25],
            [0.5, 1.0, 3.25],
            [0.5, 1.0, 3.25],
            [1.5, 1.0, 3.25],
            [1.5, 3.0, 3.25],
            [0.5, 3.0, 3.25],
            [0.5, 1.0, 2.75],
            [0.5, 3.0, 2.75],
            [1.5, 3.0, 2.75],
            [1.5, 1.0, 2.75],
        ];
        let face_normals = [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ];
        let expected_normals: Vec<[f32; 3]> = face_normals
            .iter()
            .flat_map(|n| [n.to_array(); 4])
            .collect();
        let expected_indices: Vec<u32> = (0..6)
            .flat_map(|face| {
                let f = face * 4;
                [f, f + 1, f + 2, f, f + 2, f + 3]
            })
            .collect();
        assert_eq!(mesh.positions(), expected_positions);
        assert_eq!(mesh.normals(), expected_normals);
        assert_eq!(mesh.indices(), expected_indices);
    }

    #[test]
    fn dummy_segments_sit_at_the_standing_centre_plus_each_volume_offset() {
        let spawns = [Vec3::new(9.0, 0.0, 9.0), Vec3::new(3.0, 0.5, -2.0)];

        let segments = dummy_segments(&SHIPPED_BODY, &spawns);

        assert_eq!(segments.len(), 12);
        let centre = Vec3::new(3.0, 0.5 + STAND_HEIGHT, -2.0);
        for (i, segment) in segments[6..].iter().enumerate() {
            let volume = dummy_hit_volumes(1)[i];
            let positions: Vec<Vec3> = segment
                .mesh
                .positions()
                .iter()
                .map(|&p| Vec3::from(p))
                .collect();
            let min = positions.iter().fold(Vec3::MAX, |a, &p| a.min(p));
            let max = positions.iter().fold(Vec3::MIN, |a, &p| a.max(p));
            let want = centre + volume.offset;
            assert!(
                ((min + max) / 2.0).abs_diff_eq(want, 1e-5),
                "segment {i} centre"
            );
            assert!(
                ((max - min) / 2.0).abs_diff_eq(volume.half_extents, 1e-5),
                "segment {i} size"
            );
            assert_eq!(segment.id, WorldMeshId((1u64 << 32) + 6 + i as u64));
            assert_eq!(segment.tag, SurfaceTag::try_from(volume.tag).unwrap());
        }
    }

    fn expected_bar_vertices(min: [f32; 2], max: [f32; 2]) -> [[f32; 2]; 4] {
        [min, [max[0], min[1]], max, [min[0], max[1]]]
    }

    #[test]
    fn crosshair_bars_leave_a_gap_around_the_centre_of_an_800_by_600_target() {
        let mut crosshair = Crosshair::default();

        let frame = crosshair.ui_frame([800, 600]).expect("a frame");

        let mesh = &frame.meshes[0];
        let positions: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.pos).collect();
        let expected: Vec<[f32; 2]> = [
            ([387.0, 299.0], [396.0, 301.0]),
            ([404.0, 299.0], [413.0, 301.0]),
            ([399.0, 287.0], [401.0, 296.0]),
            ([399.0, 304.0], [401.0, 313.0]),
        ]
        .into_iter()
        .flat_map(|(min, max)| expected_bar_vertices(min, max))
        .collect();
        assert_eq!(positions, expected);
        let expected_indices: Vec<u32> = (0..4)
            .flat_map(|bar| {
                let f = bar * 4;
                [f, f + 1, f + 2, f, f + 2, f + 3]
            })
            .collect();
        assert_eq!(mesh.indices, expected_indices);
        assert_eq!(frame.pixels_per_point, 1.0);
        assert_eq!(mesh.clip_rect.min, [0.0, 0.0]);
        assert_eq!(mesh.clip_rect.max, [800.0, 600.0]);
        assert!(mesh.vertices.iter().all(|v| v.color == [255; 4]));
    }

    #[test]
    fn crosshair_centres_on_each_axis_separately_for_a_tall_odd_target() {
        let mut crosshair = Crosshair::default();

        let frame = crosshair.ui_frame([101, 333]).expect("a frame");

        let positions: Vec<[f32; 2]> = frame.meshes[0].vertices.iter().map(|v| v.pos).collect();
        let (cx, cy) = (50.5, 166.5);
        let expected: Vec<[f32; 2]> = [
            ([cx - 13.0, cy - 1.0], [cx - 4.0, cy + 1.0]),
            ([cx + 4.0, cy - 1.0], [cx + 13.0, cy + 1.0]),
            ([cx - 1.0, cy - 13.0], [cx + 1.0, cy - 4.0]),
            ([cx - 1.0, cy + 4.0], [cx + 1.0, cy + 13.0]),
        ]
        .into_iter()
        .flat_map(|(min, max)| expected_bar_vertices(min, max))
        .collect();
        assert_eq!(positions, expected);
    }

    #[test]
    fn lighting_is_a_normalised_sun_overhead_and_a_moon_below_with_fixed_ambient() {
        let light = lighting();

        let sun = Vec3::new(0.4, 0.8, 0.45).normalize();
        assert_eq!(light.sun_direction, [sun.x, sun.y, sun.z, 1.0]);
        assert_eq!(light.moon_direction, [0.0, -1.0, 0.0, 0.0]);
        assert_eq!(light.ambient, [0.0, 0.0, 0.0, 0.15]);
        assert_eq!(light.params, [12.0, 0.0, 0.0, 0.0]);
        assert_eq!(light.sun_color, LightingGpu::default().sun_color);
        assert_eq!(light.moon_color, LightingGpu::default().moon_color);
    }

    #[test]
    fn drawing_without_a_window_sends_lighting_and_a_widescreen_projection() {
        let mut stage = Stage::new();
        let mut renderer = FakeRenderer::default();
        let eye = Vec3::new(1.0, 2.0, 3.0);

        stage.draw(&mut renderer, (Mat4::IDENTITY, eye));

        let sent = renderer.lighting.expect("lighting is sent every draw");
        assert_eq!(sent.ambient, lighting().ambient);
        let (view, projection, camera_eye) = renderer.camera.expect("a frame began");
        assert_eq!(view, Mat4::IDENTITY);
        assert_eq!(camera_eye, eye);
        let aspect = projection.y_axis.y / projection.x_axis.x;
        assert!((aspect - 16.0 / 9.0).abs() < 1e-4, "aspect {aspect}");
    }

    #[test]
    fn dummy_segments_do_not_share_mesh_ids_with_arena_meshes() {
        let mut stage = Stage::new();
        let arena = box_mesh(Vec3::ZERO, Vec3::ONE);
        stage.add_arena(vec![arena], &[Vec3::new(5.0, 0.0, 5.0)]);
        let mut renderer = FakeRenderer::default();

        draw_once(&mut stage, &mut renderer);

        assert_eq!(renderer.draws.len(), 7);
        assert_material(renderer.drawn_materials()[0], Paint::Arena);
        assert!(
            renderer.drawn_materials()[1..]
                .iter()
                .all(|m| m.params == Paint::Dummy.to_gpu().params)
        );
    }

    #[test]
    fn a_mark_mesh_gets_the_mark_paint() {
        let mut stage = Stage::new();
        let meshes = vec![
            box_mesh(Vec3::ZERO, Vec3::ONE),
            box_mesh(Vec3::new(5.0, 0.0, 0.0), Vec3::ONE),
            box_mesh(Vec3::new(10.0, 0.0, 0.0), Vec3::ONE),
        ];
        let names = [
            Some("floor".to_owned()),
            Some("mark".to_owned()),
            Some("wall".to_owned()),
        ];
        stage.add_named_arena(meshes, &names, &[], &[]);
        let mut renderer = FakeRenderer::default();

        draw_once(&mut stage, &mut renderer);

        let drawn = renderer.drawn_materials();
        assert_eq!(drawn.len(), 3);
        assert_material(drawn[0], Paint::ArenaFloor);
        assert_material(drawn[1], Paint::ArenaMark);
        assert_material(drawn[2], Paint::Arena);
        let (mark, plain) = (Paint::ArenaMark.to_gpu(), Paint::Arena.to_gpu());
        assert_ne!((mark.albedo, mark.params), (plain.albedo, plain.params));
    }

    #[test]
    fn a_mark_run_mesh_gets_its_own_paint() {
        let mut stage = Stage::new();
        let meshes = vec![
            box_mesh(Vec3::ZERO, Vec3::ONE),
            box_mesh(Vec3::new(5.0, 0.0, 0.0), Vec3::ONE),
        ];
        let names = [Some("mark_run".to_owned()), Some("mark".to_owned())];
        stage.add_named_arena(meshes, &names, &[], &[]);
        let mut renderer = FakeRenderer::default();

        draw_once(&mut stage, &mut renderer);

        let drawn = renderer.drawn_materials();
        assert_eq!(drawn.len(), 2);
        assert_material(drawn[0], Paint::ArenaMarkRun);
        assert_material(drawn[1], Paint::ArenaMark);
        for other in [Paint::Arena, Paint::ArenaFloor, Paint::ArenaMark] {
            let (run, other) = (Paint::ArenaMarkRun.to_gpu(), other.to_gpu());
            assert_ne!((run.albedo, run.params), (other.albedo, other.params));
        }
    }

    #[test]
    fn a_struck_segment_is_drawn_lit_for_exactly_the_flash_duration() {
        let mut stage = Stage::new();
        stage.add_arena(Vec::new(), &[Vec3::ZERO]);
        let mut renderer = FakeRenderer::default();
        stage.react(&head_hit(), None);

        draw_once(&mut stage, &mut renderer);
        let at_hit = renderer.drawn_materials();
        for _ in 0..9 {
            stage.tick_flashes();
        }
        draw_once(&mut stage, &mut renderer);
        let one_tick_left = renderer.drawn_materials();
        stage.tick_flashes();
        draw_once(&mut stage, &mut renderer);
        let expired = renderer.drawn_materials();

        assert_material(at_hit[0], Paint::Struck);
        assert_material(one_tick_left[0], Paint::Struck);
        assert_material(expired[0], Paint::Dummy);
        for materials in [&at_hit, &one_tick_left, &expired] {
            assert_eq!(materials.len(), 6);
            for &other in &materials[1..] {
                assert_material(other, Paint::Dummy);
            }
        }
    }

    #[test]
    fn a_hit_keeps_a_segment_lit_for_ten_ticks_at_the_sixty_hertz_tick() {
        let mut stage = Stage::new();
        stage.add_arena(Vec::new(), &[Vec3::ZERO]);

        stage.react(&head_hit(), None);

        assert_eq!(stage.segments[0].flash_left, 10);
        assert_eq!(FLASH_TICKS, 10);
    }

    fn game_with_an_arena_on_the_main_menu() -> SearchlightGame {
        use crate::test_support::{arena_with, mag, rifle_from, test_config, wave_tuning};

        let mode = ArenaMode::new(
            arena_with(
                &[],
                Vec3::ZERO,
                &[Vec3::new(0.0, 0.0, 10.0)],
                &[Vec3::new(0.0, 0.0, 6.0)],
            ),
            test_config(rifle_from(mag(30, 30)), vec![]),
            wave_tuning(1),
        );
        let (bindings, _) = moho_input::bindings::ActionBindings::load(&BTreeMap::new());
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_arena(
                vec![box_mesh(Vec3::ZERO, Vec3::ONE)],
                &[Vec3::new(5.0, 0.0, 5.0)],
            )
            .with_main_menu()
    }

    fn frame_with(game: &mut SearchlightGame, renderer: &mut FakeRenderer) {
        let clock = moho_app::GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(
            std::time::Duration::from_millis(16),
            &clock,
            Some(backend),
            None,
        );
        game.frame(&mut ctx, 0.5);
    }

    fn crosshair_vertices(game: &SearchlightGame) -> usize {
        let mut crosshair = game
            .stage
            .crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        crosshair.ui_frame([800, 600]).map_or(0, |frame| {
            frame.meshes.iter().map(|m| m.vertices.len()).sum()
        })
    }

    #[test]
    fn the_main_menu_frame_draws_no_world_mesh_or_crosshair() {
        let mut game = game_with_an_arena_on_the_main_menu();
        let mut renderer = FakeRenderer::default();

        frame_with(&mut game, &mut renderer);
        let menu_draws = renderer.draws.len();
        let menu_crosshair = crosshair_vertices(&game);
        let menu_enemies = game.stage.enemies.len();

        assert_eq!(menu_draws, 0, "world meshes drawn behind the menu");
        assert_eq!(menu_crosshair, 0, "crosshair drawn on the menu");
        assert_eq!(menu_enemies, 0, "enemies synced behind the menu");
    }

    #[test]
    fn the_arena_and_crosshair_appear_on_the_first_frame_after_play_with_no_enemy_boxes() {
        let mut game = game_with_an_arena_on_the_main_menu();
        let mut renderer = FakeRenderer::default();
        frame_with(&mut game, &mut renderer);
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        frame_with(&mut game, &mut renderer);

        assert_eq!(
            renderer.draws.len(),
            1 + 6,
            "arena and dummy boxes only: enemies are drawn as bodies"
        );
        assert_eq!(crosshair_vertices(&game), 16);
    }

    #[test]
    fn a_paused_frame_still_draws_the_world_with_no_enemy_boxes_but_not_the_crosshair() {
        let mut game = game_with_an_arena_on_the_main_menu();
        let mut renderer = FakeRenderer::default();
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        frame_with(&mut game, &mut renderer);
        assert_eq!(crosshair_vertices(&game), 16);

        game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        frame_with(&mut game, &mut renderer);
        let shown = game.stage.enemies.len();
        let menu = game.stage.shell().ui_frame([1280, 720]);

        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(
            renderer.draws.len(),
            1 + 6,
            "arena and dummy boxes only: enemies are drawn as bodies"
        );
        assert_eq!(shown, 1);
        assert_eq!(crosshair_vertices(&game), 0, "crosshair drawn while paused");
        let menu = menu.expect("the pause menu text makes the shell draw");
        assert!(!menu.meshes.is_empty());
    }

    #[test]
    fn a_frame_after_resuming_draws_the_crosshair_again() {
        let mut game = game_with_an_arena_on_the_main_menu();
        let mut renderer = FakeRenderer::default();
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        frame_with(&mut game, &mut renderer);
        assert_eq!(crosshair_vertices(&game), 0);

        game.route_input(&mut ctx, Input::Key(Key::Escape), true, false);
        frame_with(&mut game, &mut renderer);

        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(crosshair_vertices(&game), 16);
    }

    #[test]
    fn the_main_menu_frame_hands_the_menu_text_to_the_shell() {
        let mut game = game_with_an_arena_on_the_main_menu();
        let mut renderer = FakeRenderer::default();

        frame_with(&mut game, &mut renderer);
        let drawn = game.stage.shell().ui_frame([1280, 720]);

        let frame = drawn.expect("the menu text makes the shell draw with the console closed");
        assert!(!frame.meshes.is_empty());
    }

    fn feed_camera(x: f32, forward: Vec3) -> MenuCamera {
        MenuCamera {
            eye: Vec3::new(x, 1.7, -30.0),
            forward,
        }
    }

    fn two_cameras() -> Vec<MenuCamera> {
        vec![feed_camera(40.0, Vec3::X), feed_camera(-40.0, Vec3::NEG_X)]
    }

    fn frame_of(game: &mut SearchlightGame, renderer: &mut FakeRenderer, dt: Duration) {
        let clock = moho_app::GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(dt, &clock, Some(backend), None);
        game.frame(&mut ctx, 0.5);
    }

    /// The eye the last frame was drawn from, and where its view carries a point `ahead` of it.
    fn seen_from(renderer: &FakeRenderer, ahead: Vec3) -> (Vec3, Vec3) {
        let (view, _, eye) = renderer.camera.expect("a frame began");
        (eye, view.transform_point3(eye + ahead))
    }

    #[test]
    fn the_main_menu_draws_the_level_from_the_first_menu_camera() {
        let mut game = game_with_an_arena_on_the_main_menu().with_menu_cameras(two_cameras());
        let mut renderer = FakeRenderer::default();

        frame_with(&mut game, &mut renderer);
        let (eye, in_view) = seen_from(&renderer, Vec3::X * 3.0);

        assert_eq!(eye, Vec3::new(40.0, 1.7, -30.0));
        assert!(
            (in_view - Vec3::new(0.0, 0.0, -3.0)).length() < 1e-4,
            "the first camera looks along +X: {in_view}"
        );
        assert_eq!(
            renderer.draws.len(),
            1 + 6,
            "the arena and its dummies are drawn, as in play"
        );
        let enemies = game.stage.enemies.len();
        assert_eq!(enemies, 0, "enemies synced behind the menu");
        assert_eq!(crosshair_vertices(&game), 0, "crosshair drawn on the menu");
    }

    #[test]
    fn the_main_menu_cuts_to_the_next_camera_after_five_seconds_of_frames() {
        let mut game = game_with_an_arena_on_the_main_menu().with_menu_cameras(two_cameras());
        let mut renderer = FakeRenderer::default();

        frame_of(&mut game, &mut renderer, Duration::from_millis(4900));
        let (before, _) = seen_from(&renderer, Vec3::X);
        frame_of(&mut game, &mut renderer, Duration::from_millis(100));
        let (after, _) = seen_from(&renderer, Vec3::X);

        assert_eq!(before.x, 40.0, "cut before five seconds");
        assert_eq!(after.x, -40.0, "no cut at five seconds");
    }

    #[test]
    fn the_main_menu_feed_loops_back_to_the_first_camera() {
        let mut game = game_with_an_arena_on_the_main_menu().with_menu_cameras(two_cameras());
        let mut renderer = FakeRenderer::default();
        let mut shown = Vec::new();

        for _ in 0..3 {
            frame_of(&mut game, &mut renderer, Duration::from_secs(5));
            shown.push(seen_from(&renderer, Vec3::X).0.x);
        }

        assert_eq!(shown, [-40.0, 40.0, -40.0]);
    }

    #[test]
    fn without_menu_cameras_the_menu_draws_the_empty_backdrop() {
        let mut game = game_with_an_arena_on_the_main_menu().with_menu_cameras(Vec::new());
        let mut renderer = FakeRenderer::default();

        frame_with(&mut game, &mut renderer);
        let (view, _, eye) = renderer.camera.expect("the backdrop frame began");

        assert!(renderer.draws.is_empty(), "the level drawn without cameras");
        assert_eq!(view, Mat4::IDENTITY);
        assert_eq!(eye, Vec3::ZERO);
    }

    #[test]
    fn play_from_a_camera_view_starts_at_the_player_spawn_with_no_enemy_boxes() {
        let mut game = game_with_an_arena_on_the_main_menu().with_menu_cameras(two_cameras());
        let mut renderer = FakeRenderer::default();
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut reference = game_with_an_arena_on_the_main_menu();
        let mut reference_renderer = FakeRenderer::default();
        reference.enter_play();
        frame_with(&mut reference, &mut reference_renderer);
        frame_with(&mut game, &mut renderer);
        assert_eq!(seen_from(&renderer, Vec3::X).0.x, 40.0, "a camera shows");

        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        frame_with(&mut game, &mut renderer);

        let (eye, _) = seen_from(&renderer, Vec3::X);
        let (spawn_eye, _) = seen_from(&reference_renderer, Vec3::X);
        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(eye, spawn_eye, "play began from a menu camera");
        let player = game.sim().player().position;
        assert!(
            (eye.x - player.x).abs() < 1e-3 && (eye.z - player.z).abs() < 1e-3,
            "{eye} is not over the player at {player}"
        );
        assert_eq!(renderer.draws.len(), 1 + 6);
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn window_title_is_searchlight() {
        assert_eq!(WINDOW_TITLE, "Searchlight");
    }

    #[test]
    fn window_title_with_empty_status_is_just_the_base_title() {
        assert_eq!(window_title(""), "Searchlight");
        assert_eq!(window_title(""), WINDOW_TITLE);
    }

    #[test]
    fn window_title_with_a_status_appends_it_after_a_separator() {
        let title = window_title("Ammo 12/30");

        assert_eq!(title, "Searchlight | Ammo 12/30");
        assert!(title.starts_with(WINDOW_TITLE));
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
        game.tick(&mut ctx, &SearchlightCommand::default());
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
        let rows = [-14.0, -11.0, -8.0, -1.5, 1.0];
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
                game.tick(&mut ctx, command);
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
                game.tick(&mut ctx, command);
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

#[cfg(test)]
mod enemy_body_tests {
    use std::collections::{BTreeSet, HashMap};

    use moho_app::GameClock;
    use moho_input::bindings::ActionBindings;
    use moho_renderer::FrameError;

    use super::*;
    use crate::test_support::{arena_with, mag, rifle_from, test_config};

    /// Half extents of the retired placeholder box; tests check no body is drawn as it.
    const BODY_BOX_HALF: Vec3 = Vec3::new(0.9, 0.15, 0.3);

    /// One skinned draw a frame made: its joint palette and where the body stands.
    struct BodyDraw {
        palette: Vec<[[f32; 4]; 3]>,
        instance: InstanceGpu,
    }

    /// Keeps what the last frame drew: the skinned draws, the textured placements and any plain
    /// draw with the vertices of its mesh.
    #[derive(Default)]
    struct BodyRenderer {
        next_handle: u32,
        skins: BTreeSet<u32>,
        uploads: HashMap<u32, Vec<[f32; 3]>>,
        skinned: Vec<BodyDraw>,
        placed: Vec<InstanceGpu>,
        placed_meshes: Vec<u32>,
        plain: Vec<(u32, InstanceGpu)>,
    }

    impl BodyRenderer {
        /// Whether the last frame placed or drew any instance of the mesh whose vertices are
        /// `positions`, plain or textured.
        fn drew_mesh_with(&self, positions: &[[f32; 3]]) -> bool {
            let handles: Vec<u32> = self
                .uploads
                .iter()
                .filter(|(_, vertices)| vertices.as_slice() == positions)
                .map(|(handle, _)| *handle)
                .collect();
            self.placed_meshes
                .iter()
                .chain(self.plain.iter().map(|(handle, _)| handle))
                .any(|handle| handles.contains(handle))
        }
    }

    impl RendererBackend for BodyRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            self.next_handle += 1;
            self.next_handle
        }
        fn register_indexed_mesh(
            &mut self,
            vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            self.next_handle += 1;
            self.uploads.insert(self.next_handle, vertices.to_vec());
            self.next_handle
        }
        fn register_skin(&mut self, mesh: u32, _joints: &[[u16; 4]], _weights: &[[f32; 4]]) {
            self.skins.insert(mesh);
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), FrameError> {
            self.skinned.clear();
            self.placed.clear();
            self.placed_meshes.clear();
            self.plain.clear();
            Ok(())
        }
        fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
            self.plain
                .extend(instances.iter().map(|instance| (mesh, *instance)));
        }
        fn enqueue_textured_draw(&mut self, mesh: u32, _texture: u32, instances: &[InstanceGpu]) {
            self.placed.extend_from_slice(instances);
            self.placed_meshes
                .extend(std::iter::repeat_n(mesh, instances.len()));
        }
        fn enqueue_skinned_draw(
            &mut self,
            mesh: u32,
            _texture: u32,
            palette: &[[[f32; 4]; 3]],
            instance: InstanceGpu,
        ) {
            assert!(
                self.skins.contains(&mesh),
                "a skinned draw of an unskinned mesh"
            );
            self.skinned.push(BodyDraw {
                palette: palette.to_vec(),
                instance,
            });
        }
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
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

    fn models() -> HeldModels {
        let load = |name: &str| {
            Arc::new(
                moho_level::load_model(&crate::assets_root().join(name))
                    .unwrap_or_else(|error| panic!("{name}: {error}")),
            )
        };
        HeldModels {
            body: load(crate::body::PLAYER_BODY),
            full_body: load(crate::body::BODY),
            rifle: load(crate::body::RIFLE),
            magazine: load(crate::body::MAGAZINE),
        }
    }

    /// A game on an empty floor with one enemy at (3, 0, 4) walking towards +X, which never
    /// notices the player, drawn as the full body in `models`. The player has no body, so
    /// every skinned draw is the enemy's.
    fn enemy_game(models: &HeldModels) -> SearchlightGame {
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[Vec3::new(3.0, 0.0, 4.0)],
            &[Vec3::new(13.0, 0.0, 4.0)],
        );
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        game_on(models, arena, config)
    }

    /// A game on `arena` with an enemy on each of its spawn markers, drawn as the full body in
    /// `models`; the player has no body.
    fn game_on(
        models: &HeldModels,
        arena: Arc<crate::arena::Arena>,
        config: crate::sim::SimConfig,
    ) -> SearchlightGame {
        let markers = arena.enemy_spawns.len();
        let mode = ArenaMode::without_waves(arena, config).with_enemy_body(
            Arc::clone(&models.full_body),
            crate::test_support::measured_gaits(&models.full_body),
        );
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
            .with_held_body(models.clone());
        for marker in 0..markers {
            game.mode
                .sim_mut()
                .spawn_enemy(marker, Grade::default())
                .expect("the marker is free");
        }
        game
    }

    fn tick(game: &mut SearchlightGame, ticks: usize) {
        tick_as(game, &SearchlightCommand::default(), ticks);
    }

    fn tick_as(game: &mut SearchlightGame, command: &SearchlightCommand, ticks: usize) {
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        for _ in 0..ticks {
            let mut ctx = TickContext {
                tick: 0,
                tick_length: Duration::from_secs_f32(1.0 / 60.0),
                clock: &mut clock,
            };
            game.tick(&mut ctx, command);
        }
    }

    fn frame(game: &mut SearchlightGame, renderer: &mut BodyRenderer) {
        let clock = GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(Duration::from_millis(16), &clock, Some(backend), None);
        game.frame(&mut ctx, 1.0);
    }

    fn rows_to_affine(rows: &[[f32; 4]; 3]) -> Affine3A {
        Affine3A::from_cols(
            Vec3::new(rows[0][0], rows[1][0], rows[2][0]).into(),
            Vec3::new(rows[0][1], rows[1][1], rows[2][1]).into(),
            Vec3::new(rows[0][2], rows[1][2], rows[2][2]).into(),
            Vec3::new(rows[0][3], rows[1][3], rows[2][3]).into(),
        )
    }

    fn placement(instance: &InstanceGpu) -> Affine3A {
        Affine3A::from_mat4(Mat4::from_cols_array_2d(&instance.model))
    }

    /// Where `body`'s bone `name` stands in the world in `draw`.
    fn bone_in_world(body: &moho_level::Model, draw: &BodyDraw, name: &str) -> Affine3A {
        let node = body
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the body has no node {name}"));
        let skin = &body.skins()[0];
        let joint = skin
            .joints
            .iter()
            .position(|&joint| joint == node)
            .unwrap_or_else(|| panic!("{name} is not a joint"));
        placement(&draw.instance)
            * rows_to_affine(&draw.palette[joint])
            * skin.inverse_binds[joint].inverse()
    }

    /// Where the body's `hold_r` point stands in the world in `draw`: its hand moved by the
    /// point's offset.
    fn hold_in_world(body: &moho_level::Model, draw: &BodyDraw) -> Affine3A {
        let hand = body.node("hand_r").expect("hand_r").rest;
        let hold = body.node("hold_r").expect("hold_r").rest;
        bone_in_world(body, draw, "hand_r") * (hand.inverse() * hold)
    }

    fn skinned_mesh_count(model: &moho_level::Model) -> usize {
        model
            .meshes()
            .iter()
            .filter(|mesh| mesh.skin.is_some())
            .count()
    }

    /// The textured placements whose `grip_r` sits on the first draw's `hold_r`: the rifle's
    /// meshes.
    fn rifle_placements(models: &HeldModels, renderer: &BodyRenderer) -> Vec<InstanceGpu> {
        let draw = renderer
            .skinned
            .first()
            .expect("the full body was drawn skinned");
        rifle_placements_on(models, renderer, draw)
    }

    /// The textured placements whose `grip_r` sits on `draw`'s `hold_r`.
    fn rifle_placements_on(
        models: &HeldModels,
        renderer: &BodyRenderer,
        draw: &BodyDraw,
    ) -> Vec<InstanceGpu> {
        let hold = hold_in_world(&models.full_body, draw);
        let grip = models.rifle.node("grip_r").expect("grip_r").rest;
        renderer
            .placed
            .iter()
            .filter(|instance| (placement(instance) * grip).abs_diff_eq(hold, 1e-3))
            .copied()
            .collect()
    }

    /// The textured placements whose `attach` sits on the rifle's `magazine` point.
    fn magazine_placements(
        models: &HeldModels,
        renderer: &BodyRenderer,
        rifle: &[InstanceGpu],
    ) -> Vec<InstanceGpu> {
        let rifle_at = placement(rifle.first().expect("the rifle was placed"));
        let socket = rifle_at * models.rifle.node("magazine").expect("magazine point").rest;
        let attach = models.magazine.node("attach").expect("attach").rest;
        renderer
            .placed
            .iter()
            .filter(|instance| (placement(instance) * attach).abs_diff_eq(socket, 1e-3))
            .copied()
            .collect()
    }

    /// Whether every joint of every draw in `a` is where it is in `b`.
    fn same_palettes(a: &[BodyDraw], b: &[BodyDraw]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                a.palette.len() == b.palette.len()
                    && a.palette
                        .iter()
                        .zip(&b.palette)
                        .all(|(a, b)| rows_to_affine(a).abs_diff_eq(rows_to_affine(b), 1e-4))
            })
    }

    /// Whether `draw`'s joint palette is `animator`'s pose of `body`, joint for joint.
    fn palette_is_pose_of(
        body: &moho_level::Model,
        draw: &BodyDraw,
        animator: &moho_level::anim::Animator,
    ) -> bool {
        let pose = animator.pose(body);
        let skin = &body.skins()[0];
        draw.palette.len() == skin.joints.len()
            && skin
                .joints
                .iter()
                .zip(&skin.inverse_binds)
                .zip(&draw.palette)
                .all(|((&node, inverse_bind), rows)| {
                    rows_to_affine(rows).abs_diff_eq(pose.nodes()[node] * *inverse_bind, 1e-3)
                })
    }

    fn draws_at(renderer: &BodyRenderer, root: Affine3A) -> Vec<&BodyDraw> {
        renderer
            .skinned
            .iter()
            .filter(|draw| placement(&draw.instance).abs_diff_eq(root, 1e-3))
            .collect()
    }

    #[test]
    fn a_living_enemy_is_placed_as_the_skinned_full_body_with_the_rifle_on_its_hand() {
        let models = models();
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[Vec3::new(3.0, 0.0, 4.0), Vec3::new(-3.0, 0.0, 4.0)],
            &[Vec3::new(13.0, 0.0, 4.0), Vec3::new(-13.0, 0.0, 4.0)],
        );
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        let mut game = game_on(&models, arena, config);
        tick(&mut game, 30);
        let mut renderer = BodyRenderer::default();

        frame(&mut game, &mut renderer);

        let meshes = skinned_mesh_count(&models.full_body);
        assert!(meshes > 0);
        let unskinned = models.full_body.meshes().len() - meshes;
        assert_eq!(game.sim().enemy_count(), 2);
        assert_eq!(
            renderer.skinned.len(),
            2 * meshes,
            "one skinned draw per mesh of the full body, per enemy"
        );
        let mut yaws = Vec::new();
        let mut accounted = 0;
        for index in 0..2 {
            let state = game.sim().enemy_state(index).expect("the enemy lives");
            yaws.push(state.yaw);
            let floor = standing_floor(game.sim().character_body(), state.position);
            let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(state.yaw), floor);
            let draws = draws_at(&renderer, root);
            assert_eq!(
                draws.len(),
                meshes,
                "enemy {index}: one skinned set at its own floor and yaw"
            );
            let animator = game.sim().enemy_animator(index).expect("an enemy animator");
            for draw in &draws {
                assert!(
                    palette_is_pose_of(&models.full_body, draw, animator),
                    "enemy {index}: the palette is not its animator's pose"
                );
                assert!(
                    draw.palette
                        .iter()
                        .flatten()
                        .flatten()
                        .all(|v| v.is_finite())
                );
            }
            let rifle = rifle_placements_on(&models, &renderer, draws[0]);
            assert!(!rifle.is_empty(), "enemy {index}: no rifle on its hold_r");
            let magazine = magazine_placements(&models, &renderer, &rifle);
            assert!(
                !magazine.is_empty(),
                "enemy {index}: no magazine in the rifle"
            );
            accounted += rifle.len() + magazine.len() + unskinned;
        }
        assert!(
            (yaws[0] - yaws[1]).abs() > 1.0,
            "the enemies face apart: {yaws:?}"
        );
        assert_eq!(
            renderer.placed.len(),
            accounted,
            "every textured placement is a body part, a rifle or a magazine"
        );
        let unit_box = box_mesh(Vec3::ZERO, Vec3::splat(0.5));
        assert!(
            !renderer.drew_mesh_with(unit_box.positions()),
            "an enemy is drawn as a box"
        );
    }

    #[test]
    fn an_enemy_aiming_up_at_a_ledge_draws_its_pose_and_a_rifle_tilted_up() {
        let models = models();
        let level = {
            let mut game = enemy_game(&models);
            tick(&mut game, 30);
            let mut renderer = BodyRenderer::default();
            frame(&mut game, &mut renderer);
            rifle_forward(&models, &renderer)
        };
        let arena = arena_with(
            &[(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 4.0, 1.0))],
            Vec3::new(0.0, 4.0, 0.0),
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, -6.0)],
        );
        let mut game = game_on(&models, arena, test_config(rifle_from(mag(30, 30)), vec![]));
        let god_mode = SearchlightCommand {
            god_mode: true,
            ..SearchlightCommand::default()
        };
        tick_as(&mut game, &god_mode, 40);
        let mut renderer = BodyRenderer::default();

        frame(&mut game, &mut renderer);

        let state = game.sim().enemy_state(0).expect("the enemy lives");
        assert!(state.pitch > 0.2, "the enemy aims up: {}", state.pitch);
        assert_eq!(
            renderer.skinned.len(),
            skinned_mesh_count(&models.full_body)
        );
        let animator = game.sim().enemy_animator(0).expect("an enemy animator");
        assert!(animator.aim_pitch() > 0.2);
        for draw in &renderer.skinned {
            assert!(
                palette_is_pose_of(&models.full_body, draw, animator),
                "the palette is not the pitched animator's pose"
            );
        }
        let forward = rifle_forward(&models, &renderer);
        assert!(
            forward.y > 0.0,
            "the rifle points above horizontal: {forward:?}"
        );
        assert!(
            forward.y > level.y + 0.1,
            "the rifle tilts up from its level hold: {forward:?} against {level:?}"
        );
    }

    /// The unit direction from the drawn rifle's `grip_r` to its `muzzle`, in the world.
    fn rifle_forward(models: &HeldModels, renderer: &BodyRenderer) -> Vec3 {
        let rifle = rifle_placements(models, renderer);
        let at = placement(rifle.first().expect("the rifle was placed"));
        let point = |name: &str| -> Vec3 {
            (at * models
                .rifle
                .node(name)
                .unwrap_or_else(|| panic!("{name}"))
                .rest)
                .translation
                .into()
        };
        (point("muzzle") - point("grip_r")).normalize()
    }

    #[test]
    fn a_dead_body_is_drawn_skinned_from_its_death_pose_and_holds_the_last_frame() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 5);
        game.mode.sim_mut().kill_enemy(0);
        tick(&mut game, 1);
        let mut renderer = BodyRenderer::default();

        frame(&mut game, &mut renderer);

        let meshes = skinned_mesh_count(&models.full_body);
        assert_eq!(game.sim().enemies_alive(), 0);
        assert_eq!(renderer.skinned.len(), meshes, "the body is drawn skinned");
        let body = game.sim().bodies()[&0].clone();
        let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(body.yaw), body.point);
        let pose = body
            .animator
            .as_ref()
            .expect("the body plays its death")
            .pose(&models.full_body);
        let skin = &models.full_body.skins()[0];
        for draw in &renderer.skinned {
            assert!(
                placement(&draw.instance).abs_diff_eq(root, 1e-3),
                "the body lies at its point and yaw"
            );
            for (joint, (&node, inverse_bind)) in
                skin.joints.iter().zip(&skin.inverse_binds).enumerate()
            {
                let want = pose.nodes()[node] * *inverse_bind;
                assert!(
                    rows_to_affine(&draw.palette[joint]).abs_diff_eq(want, 1e-3),
                    "joint {joint} is not from the death pose"
                );
            }
        }
        let early = std::mem::take(&mut renderer.skinned);

        let mut ended = false;
        for _ in 0..600 {
            tick(&mut game, 1);
            let body = &game.sim().bodies()[&0];
            let animator = body.animator.as_ref().expect("the body plays");
            if animator.base().is_finished(&models.full_body) {
                ended = true;
                break;
            }
        }
        assert!(ended, "the death never ended");
        frame(&mut game, &mut renderer);
        let last = std::mem::take(&mut renderer.skinned);
        tick(&mut game, 30);
        frame(&mut game, &mut renderer);

        assert_eq!(last.len(), meshes);
        assert!(
            same_palettes(&last, &renderer.skinned),
            "the body holds its last pose"
        );
        assert!(
            !same_palettes(&early, &last),
            "the death moved the body between its first and last frame"
        );
        let body_box = box_mesh(body.point + Vec3::Y * BODY_BOX_HALF.y, BODY_BOX_HALF);
        assert!(
            !renderer.drew_mesh_with(body_box.positions()),
            "the body is drawn as a box"
        );
    }

    #[test]
    fn a_firing_enemy_draws_its_rifle_struck_for_the_flash_ticks() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 5);
        let mut renderer = BodyRenderer::default();
        let struck = game.stage.struck_material;
        let materials = |placed: &[InstanceGpu]| -> Vec<u32> {
            placed.iter().map(|instance| instance.material).collect()
        };

        frame(&mut game, &mut renderer);
        let rifle = rifle_placements(&models, &renderer);
        let magazine = magazine_placements(&models, &renderer, &rifle);
        let (rifle_before, magazine_before) = (materials(&rifle), materials(&magazine));
        let body_before: Vec<u32> = renderer
            .skinned
            .iter()
            .map(|d| d.instance.material)
            .collect();
        game.stage.react(
            &Feedback::EnemyFired {
                target: 0,
                from: Vec3::ZERO,
            },
            None,
        );
        frame(&mut game, &mut renderer);
        let flashing_rifle = materials(&rifle_placements(&models, &renderer));
        let flashing_magazine = {
            let rifle = rifle_placements(&models, &renderer);
            materials(&magazine_placements(&models, &renderer, &rifle))
        };
        let body_flashing: Vec<u32> = renderer
            .skinned
            .iter()
            .map(|d| d.instance.material)
            .collect();
        for _ in 0..FLASH_TICKS {
            game.stage.tick_flashes();
        }
        frame(&mut game, &mut renderer);
        let rifle_after = rifle_placements(&models, &renderer);
        let magazine_after = magazine_placements(&models, &renderer, &rifle_after);

        assert!(!rifle_before.is_empty() && !magazine_before.is_empty());
        assert!(!rifle_before.contains(&struck), "{rifle_before:?}");
        assert!(!magazine_before.contains(&struck), "{magazine_before:?}");
        assert!(
            flashing_rifle.iter().all(|&material| material == struck),
            "the rifle is struck: {flashing_rifle:?} for {struck}"
        );
        assert!(
            flashing_magazine.iter().all(|&material| material == struck),
            "the magazine is struck: {flashing_magazine:?} for {struck}"
        );
        assert!(!flashing_rifle.is_empty() && !flashing_magazine.is_empty());
        assert_eq!(body_flashing, body_before, "only the rifle flashes");
        assert_eq!(materials(&rifle_after), rifle_before, "the flash runs out");
        assert_eq!(materials(&magazine_after), magazine_before);
    }

    #[test]
    fn an_enemy_respawned_after_a_restart_does_not_inherit_the_flash_of_the_one_before() {
        let models = models();
        let mut game = enemy_game(&models);
        let mut renderer = BodyRenderer::default();
        let struck = game.stage.struck_material;
        game.stage.react(
            &Feedback::EnemyFired {
                target: 0,
                from: Vec3::ZERO,
            },
            None,
        );
        frame(&mut game, &mut renderer);
        assert!(game.stage.enemies[0].gun_flash > 0, "the flash is running");

        game.mode.sim_mut().kill_player();
        game.mode.sim_mut().tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            1.0 / 60.0,
        );
        frame(&mut game, &mut renderer);
        game.mode
            .sim_mut()
            .spawn_enemy(0, Grade::default())
            .expect("the restart emptied the markers");
        frame(&mut game, &mut renderer);

        let rifle = rifle_placements(&models, &renderer);
        assert!(!rifle.is_empty(), "the respawned enemy holds a rifle");
        assert!(
            rifle.iter().all(|instance| instance.material != struck),
            "the new enemy's rifle is struck"
        );
    }

    /// The enemy at `index`'s skinned draws, the materials of its rifle's textured placements and
    /// of its magazine's.
    fn rifle_and_magazine_materials(
        game: &SearchlightGame,
        models: &HeldModels,
        renderer: &BodyRenderer,
        index: usize,
    ) -> (Vec<u32>, Vec<u32>) {
        let state = game.sim().enemy_state(index).expect("the enemy lives");
        let floor = standing_floor(game.sim().character_body(), state.position);
        let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(state.yaw), floor);
        let draws = draws_at(renderer, root);
        let draw = draws.first().expect("the enemy is drawn skinned");
        let rifle = rifle_placements_on(models, renderer, draw);
        let magazine = magazine_placements(models, renderer, &rifle);
        let materials = |placed: &[InstanceGpu]| placed.iter().map(|i| i.material).collect();
        (materials(&rifle), materials(&magazine))
    }

    #[test]
    fn a_shot_by_the_second_enemy_of_an_arena_with_dummies_flashes_only_its_rifle() {
        let models = models();
        let mut arena = (*arena_with(
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[Vec3::new(3.0, 0.0, 4.0), Vec3::new(-3.0, 0.0, 4.0)],
            &[Vec3::new(13.0, 0.0, 4.0), Vec3::new(-13.0, 0.0, 4.0)],
        ))
        .clone();
        arena.dummy_spawns = vec![Vec3::new(10.0, 0.0, -8.0), Vec3::new(12.0, 0.0, -8.0)];
        let dummies = arena.dummy_spawns.clone();
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.sight_range = 0.5;
        let mut game = game_on(&models, Arc::new(arena), config).with_arena(Vec::new(), &dummies);
        tick(&mut game, 5);
        let struck = game.stage.struck_material;
        let mut renderer = BodyRenderer::default();

        game.stage.react(
            &Feedback::EnemyFired {
                target: 3,
                from: Vec3::ZERO,
            },
            None,
        );
        frame(&mut game, &mut renderer);

        assert_eq!(game.sim().enemy_count(), 2);
        let flashing: Vec<u16> = game
            .stage
            .enemies
            .iter()
            .filter(|rig| rig.gun_flash > 0)
            .map(|rig| rig.target)
            .collect();
        assert_eq!(flashing, [3]);
        let (first_rifle, first_magazine) =
            rifle_and_magazine_materials(&game, &models, &renderer, 0);
        let (second_rifle, second_magazine) =
            rifle_and_magazine_materials(&game, &models, &renderer, 1);
        assert!(!first_rifle.is_empty() && !first_magazine.is_empty());
        assert!(
            !first_rifle.contains(&struck) && !first_magazine.contains(&struck),
            "enemy 0 is plain: {first_rifle:?} {first_magazine:?}"
        );
        assert!(!second_rifle.is_empty() && !second_magazine.is_empty());
        assert!(
            second_rifle
                .iter()
                .chain(&second_magazine)
                .all(|&m| m == struck),
            "enemy 1 is struck: {second_rifle:?} {second_magazine:?} for {struck}"
        );
    }

    #[test]
    fn a_paused_frame_still_draws_the_living_enemies_skinned() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 5);
        game.screen = Screen::Paused;
        let mut renderer = BodyRenderer::default();

        frame(&mut game, &mut renderer);

        let meshes = skinned_mesh_count(&models.full_body);
        assert!(meshes > 0);
        assert_eq!(renderer.skinned.len(), meshes);
        let animator = game.sim().enemy_animator(0).expect("an enemy animator");
        for draw in &renderer.skinned {
            assert!(palette_is_pose_of(&models.full_body, draw, animator));
        }
        let rifle = rifle_placements(&models, &renderer);
        assert!(!rifle.is_empty(), "the paused enemy still holds its rifle");
    }

    #[test]
    fn control_mesh_ids_share_no_id_with_arena_or_dummy_meshes() {
        use crate::arena::{arena_mesh_id, control_mesh_id};

        let controls: Vec<u64> = (0..16).map(|i| control_mesh_id(i).0).collect();
        let arena: Vec<u64> = (0..4096).map(|i| arena_mesh_id(i).0).collect();
        let dummies: Vec<u64> = dummy_segments(&SHIPPED_BODY, &[Vec3::ZERO; 8])
            .iter()
            .map(|segment| segment.id.0)
            .collect();

        for (name, others) in [("arena", &arena), ("dummy", &dummies)] {
            let shared: Vec<&u64> = controls.iter().filter(|id| others.contains(id)).collect();
            assert!(shared.is_empty(), "control ids {shared:?} are {name} ids");
        }
        let mut distinct = controls.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), controls.len());
        assert!(controls.iter().all(|&id| id >= 3 << 32), "{controls:?}");
    }
}
