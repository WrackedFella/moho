//! staging

use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::{HeldBodyTuning, Lean, VerticalHold};

use crate::fp_body::{
    Anchor, ChargeHandle, ELBOW_BALL_RADIUS, ElbowSurfaces, Fist, Ground, Hang, Held, LowBody,
    StillHolds, arm_places, check_magazine_place, drawn_nodes_anchored_with,
    drawn_nodes_low_anchored_on, frame_pose_held_with, frame_pose_low_on, lay_hold_along_forearm,
    low_animator, low_sole_height, observer_root, posed_nodes, surface_from_reach,
};
use crate::held_pose::HeldPose;
use crate::tuning::{SHIPPED_ELBOW_DROP_SPEED, SHIPPED_LOW_STANCE};

/// How far below the shoulder's height the ball that finds the surface under an elbow is dropped,
/// in metres.
const ELBOW_DROP: f32 = 1.0;

use super::grounds::{LevelSurface, SurfaceMeshes};
use super::{
    Affine3A, Arc, AudioSystem, BTreeMap, CalloutSounds, CharacterBody, Crosshair, Drawn,
    FOV_DEGREES, Feedback, FramePose, GrabOffset, HeldModels, HitVolume, InstanceGpu, LeanTuning,
    Lens, LightingGpu, Marker, MarkerId, MarkerStyle, Mat3, Mat4, MaterialGpu, MaterialKey, Mutex,
    Quat, ReflectivePlane, ReflectivePlaneId, RenderMaterial, Renderable, RendererBackend,
    SHIPPED_BODY, Scene, SearchlightCommand, SearchlightGame, SearchlightSim, Stage, SurfaceTag,
    TICK_HZ, TextureId, UiShell, UiVertex, Vec3, ViewCamera, WorldMesh, WorldMeshId, WorldMeshes,
    box_mesh, console_commands, dummy_at, dummy_hit_volumes_of, feet_of, first_person_view, hud,
    impact_style, lean_offset, look_to_turn, magazine_place, magazine_transform, rifle_transform,
    rolled_view_matrix, scale_look,
};

/// Ticks a struck dummy segment stays lit.
pub(super) const FLASH_TICKS: u32 = TICK_HZ / 6;

/// Dummy segment mesh ids start here, clear of the arena's (which count up from 0).
const DUMMY_MESH_BASE: u64 = 1 << 32;

/// A mesh handle the renderer never issues, so the empty actor draws are skipped.
const NO_MESH: u32 = u32::MAX;

const NEAR: f32 = 0.05;

/// The glTF material name of the arena meshes that draw glossy.
const FLOOR_MATERIAL: &str = "floor";

const MARK_MATERIAL: &str = "mark";

const MARK_RUN_MATERIAL: &str = "mark_run";

const ARENA_FLOOR_GLOSS: f32 = 0.6;

/// Roll step between marks: the golden angle (radians), so marks in a row never line up.
pub(super) const IMPACT_ROLL_STEP: f32 = 2.399_963_2;

/// Surface colours of the greybox world.
#[derive(Clone, Copy, Debug)]
pub(super) enum Paint {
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
pub(super) struct Segment {
    pub(super) tag: SurfaceTag,
    pub(super) id: WorldMeshId,
    pub(super) mesh: WorldMesh,
    pub(super) flash_left: u32,
    /// World-axis bounds `(min, max)` of the part's hit volume.
    bounds: (Vec3, Vec3),
}

/// The dummies' segments, in the frame the world draws them in.
pub(super) fn dummy_segments(body: &CharacterBody, spawns: &[Vec3]) -> Vec<Segment> {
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
pub(super) fn volume_bounds(position: Vec3, yaw: f32, volume: &HitVolume) -> (Vec3, Vec3) {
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
pub(super) struct EnemyRig {
    pub(super) target: u16,
    pub(super) gun_flash: u32,
}

pub(super) fn push_quad(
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

/// Daylight from above and to one side.
pub(super) fn lighting() -> LightingGpu {
    let sun = Vec3::new(0.4, 0.8, 0.45).normalize();
    LightingGpu {
        sun_direction: [sun.x, sun.y, sun.z, 1.0],
        moon_direction: [0.0, -1.0, 0.0, 0.0],
        ambient: [0.0, 0.0, 0.0, 0.15],
        params: [12.0, 0.0, 0.0, 0.0],
        ..LightingGpu::default()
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
    /// Places the full body standing at `root` in `animator`'s pose with the fist laid over its
    /// hands, skinned meshes with their palette, and the rifle on its hand with the magazine in
    /// it, both in `flash` when it is set.
    fn place_enemy(
        &mut self,
        world: &mut WorldMeshes,
        root: Affine3A,
        animator: &moho_level::anim::Animator,
        flash: Option<u32>,
    ) {
        let mut nodes = posed_nodes(&self.enemy_body.model, animator, self.fist.as_ref());
        lay_hold_along_forearm(&self.enemy_body.model, &mut nodes);
        self.place_enemy_nodes(world, root, nodes, flash);
    }

    /// Places the full body standing at `root` in posed `nodes`, and the rifle and magazine on its
    /// hand, both in `flash` when it is set.
    fn place_enemy_nodes(
        &mut self,
        world: &mut WorldMeshes,
        root: Affine3A,
        nodes: Vec<Affine3A>,
        flash: Option<u32>,
    ) {
        let frame = FramePose::from_nodes(root, nodes);
        place_skinned_body(&self.enemy_body, &frame, &mut self.palette, world);
        self.place_rifle_and_magazine(&self.enemy_body.model, &frame, world, flash);
    }

    /// Places a living enemy standing at `root` as `drawn` aims it: the full body in `animator`'s
    /// clips with its rifle hung from the right shoulder, raised, and the fist laid over its hands.
    /// The rifle and the magazine are in `flash` when it is set. A dead body keeps the death
    /// clip's arms through [`Self::place_enemy`].
    fn place_living_enemy(
        &mut self,
        world: &mut WorldMeshes,
        (root, drawn): (Affine3A, &Drawn),
        animator: &moho_level::anim::Animator,
        tuning: (&HeldBodyTuning, &LeanTuning),
        flash: Option<u32>,
    ) {
        let hang = Hang {
            pose: &HeldPose::SHOULDERED,
            anchor: Anchor::Shoulder,
            raised: 1.0,
            work: None,
        };
        let nodes = drawn_nodes_anchored_with(
            &self.enemy_body.model,
            animator,
            drawn,
            tuning,
            self.fist.as_ref(),
            (hang, Some(&self.enemy_still)),
        );
        self.place_enemy_nodes(world, root, nodes, flash);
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
            (&self.body.model, &self.models, &self.grab, &self.check_grab),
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
                &self.observer_check_grab,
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
        (body, models, grab, check_grab): (
            &moho_level::Model,
            &HeldModels,
            &GrabOffset,
            &GrabOffset,
        ),
        frame: &FramePose,
        world: &mut WorldMeshes,
        sim: &SearchlightSim,
    ) {
        let rifle_root = self.place_rifle(body, frame, world, None);
        let holds_magazine = sim.rifle().magazine().is_some();
        let place = match sim.check_view() {
            Some(check) => check_magazine_place(
                models,
                check_grab,
                frame,
                Some(check),
                holds_magazine,
                rifle_root,
            ),
            None => magazine_place(
                models,
                grab,
                frame,
                sim.reload_view(),
                holds_magazine,
                rifle_root,
            ),
        }
        .expect("with_held_body checked the points the magazine is placed by");
        if let Some(root) = place {
            self.magazine.place_in(world, root, None);
        }
    }
}

/// The sim's low-stance body, or `None` while it has none.
fn low_body(sim: &SearchlightSim) -> Option<LowBody<'_>> {
    Some(LowBody {
        animator: sim.player_low_animator()?,
        place: sim.low_place()?,
    })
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
pub(super) struct HeldStage {
    body: StagedModel,
    /// The full body every enemy and dead body is placed from.
    enemy_body: StagedModel,
    /// What the full body's still pose gives the rifle and the hands, worked out once at load.
    enemy_still: StillHolds,
    rifle: StagedModel,
    magazine: StagedModel,
    /// The models as given, for the magazine's place.
    models: HeldModels,
    /// Where the off hand holds the magazine it takes, worked out once from the models.
    grab: GrabOffset,
    /// Where the rifle's charging handle is, worked out once from the models.
    handle: ChargeHandle,
    /// The models with the full body in the body's place, for the observer view's magazine.
    observer_models: HeldModels,
    /// [`Self::grab`] worked out from the full body.
    observer_grab: GrabOffset,
    /// Where the off hand holds the magazine it draws in a check.
    check_grab: GrabOffset,
    /// [`Self::check_grab`] worked out from the full body.
    observer_check_grab: GrabOffset,
    /// How far the full body is lowered to stand on the floor crouched, worked out once from its
    /// held pose.
    observer_sole_height: f32,
    /// The body's joint palette, refilled each frame.
    palette: Vec<Affine3A>,
    /// The fist laid over the hands of every body drawn.
    fist: Option<Fist>,
    /// The cap on the heights the player's elbows rest on. Presentation smoothing only: no rule
    /// reads it and nothing is written back to the sim (ADR-0011 rule 4).
    elbows: ElbowSurfaces,
    /// The heights the player's elbows rest on this frame, `[left, right]`, in the world.
    elbow_heights: [Option<f32>; 2],
}

impl Stage {
    pub(super) fn new() -> Self {
        let mut scene = Scene::new();
        let dummy_material = scene.material_table.find_or_push(&Paint::Dummy);
        let struck_material = scene.material_table.find_or_push(&Paint::Struck);
        let tracer_material = scene.material_table.find_or_push(&Paint::Tracer);
        let impact_material = scene.material_table.find_or_push(&Paint::ImpactMark);
        Self {
            scene,
            backdrop: Scene::new(),
            segments: Vec::new(),
            grounds: SurfaceMeshes::default(),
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

    /// The models the held body was staged from, if one was.
    pub(super) fn held_models(&self) -> Option<&HeldModels> {
        self.held.as_ref().map(|held| &held.models)
    }

    /// Uploads every mesh and base-colour image of the player's body, the rifle and the
    /// magazine, skinned meshes with their skins, to be placed each frame.
    fn add_held_body(&mut self, held: HeldModels, grab: GrabOffset, observer_grab: GrabOffset) {
        let models = held.clone();
        let observer_models = HeldModels {
            body: Arc::clone(&held.full_body),
            ..held.clone()
        };
        let handle = ChargeHandle::load(&models)
            .unwrap_or_else(|error| panic!("the held models were checked at launch: {error}"));
        let check_grab = GrabOffset::load_check(&models)
            .unwrap_or_else(|error| panic!("the held models were checked at launch: {error}"));
        let observer_check_grab = GrabOffset::load_check(&observer_models)
            .unwrap_or_else(|error| panic!("the held models were checked at launch: {error}"));
        let observer_sole_height = low_sole_height(
            &held.full_body,
            &low_animator(&held.full_body, &SHIPPED_LOW_STANCE),
        );
        let mut next = StagedIds {
            mesh: HELD_MESH_BASE,
            texture: 0,
        };
        let enemy_still = StillHolds::load(&held.full_body);
        let body = self.stage_model(held.body, &mut next);
        let enemy_body = self.stage_model(held.full_body, &mut next);
        let rifle = self.stage_model(held.rifle, &mut next);
        let magazine = self.stage_model(held.magazine, &mut next);
        self.held = Some(HeldStage {
            body,
            enemy_body,
            enemy_still,
            rifle,
            magazine,
            models,
            grab,
            handle,
            observer_models,
            observer_grab,
            check_grab,
            observer_check_grab,
            observer_sole_height,
            palette: Vec::new(),
            fist: None,
            elbows: ElbowSurfaces::default(),
            elbow_heights: [None; 2],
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
    /// Nothing without a held body. The body is drawn in every stance, on every tick of a change
    /// between them.
    pub(super) fn place_held_body(&mut self, sim: &SearchlightSim, pose: &FramePose) {
        let Some(held) = &mut self.held else {
            return;
        };
        let world = self.scene.world_meshes_mut();
        place_skinned_body(&held.body, pose, &mut held.palette, world);
        held.place_player_rifle(pose, world, sim);
    }

    /// The pose of the player's body as this frame draws it from `drawn`. Nothing without a held
    /// body or a sim posing one.
    pub(super) fn held_pose(&self, sim: &SearchlightSim, drawn: &Drawn) -> Option<FramePose> {
        self.player_pose(sim, drawn, self.held.as_ref()?.elbow_heights)
    }

    /// [`Self::held_pose`] with the elbows resting on `heights`, the world heights of `[left,
    /// right]`.
    fn player_pose(
        &self,
        sim: &SearchlightSim,
        drawn: &Drawn,
        heights: [Option<f32>; 2],
    ) -> Option<FramePose> {
        let (held, animator) = (self.held.as_ref()?, sim.player_animator()?);
        let tuning = (sim.held_body_tuning(), &sim.lean_view_tuning());
        let (pose, work) = (sim.held_pose(), sim.hand_work());
        let rifle = Held {
            pose: &pose,
            work: Some((&work, &held.handle)),
        };
        let Some(low) = low_body(sim) else {
            return Some(frame_pose_held_with(
                &held.body.model,
                animator,
                drawn,
                tuning,
                held.fist.as_ref(),
                rifle,
            ));
        };
        let ground = Ground {
            heights,
            root_y: None,
        };
        Some(frame_pose_low_on(
            &held.body.model,
            animator,
            &low,
            drawn,
            tuning,
            held.fist.as_ref(),
            (rifle, &ground),
        ))
    }

    /// Advances the cap on the heights the player's elbows rest on by `seconds`: once a frame,
    /// before anything is posed, because the pose is worked out more than once in a frame (the
    /// observer's too) and a cap advanced inside it would run twice.
    ///
    /// A prone body drops a ball per arm from the shoulder's height over where the elbow would
    /// close to; any other body has nothing near the ground and its cap is reset. `observer` says
    /// whether the frame draws the observer's body, which stands where the capsule puts it, or the
    /// first-person one, pinned under the eye.
    pub(super) fn advance_elbows(
        &mut self,
        sim: &SearchlightSim,
        (drawn, observer): (&Drawn, bool),
        seconds: f32,
    ) {
        let open = (sim.drawn_posture() == Posture::Prone)
            .then(|| self.open_arm_places(sim, drawn, observer))
            .flatten();
        let Some(held) = &mut self.held else {
            return;
        };
        let Some(places) = open else {
            held.elbows.reset();
            held.elbow_heights = [None; 2];
            return;
        };
        let reads = places.map(|[shoulder, elbow]| {
            let from = Vec3::new(elbow.x, shoulder.y, elbow.z);
            let reach = sim
                .world()
                .ball_reach(from, Vec3::NEG_Y, ELBOW_DROP, ELBOW_BALL_RADIUS);
            surface_from_reach(from.y, reach, ELBOW_DROP)
        });
        held.elbow_heights = held
            .elbows
            .advance(reads, seconds, SHIPPED_ELBOW_DROP_SPEED);
    }

    /// Where each arm's shoulder and elbow are, `[left, right]`, in the world, in the pose the
    /// frame would draw with no surface under either elbow: the elbows at their closing limits.
    fn open_arm_places(
        &self,
        sim: &SearchlightSim,
        drawn: &Drawn,
        observer: bool,
    ) -> Option<[[Vec3; 2]; 2]> {
        let held = self.held.as_ref()?;
        let open = [None; 2];
        if observer {
            let pose = self.observer_pose(sim, drawn, open)?;
            Some(arm_places(&held.enemy_body.model, &pose))
        } else {
            let pose = self.player_pose(sim, drawn, open)?;
            Some(arm_places(&held.body.model, &pose))
        }
    }

    /// Where the rifle's muzzle is drawn in `pose`, or `None` for a held body without a rifle
    /// muzzle, which the tracers then treat as no held body.
    pub(super) fn drawn_muzzle(&self, pose: &FramePose) -> Option<Vec3> {
        let held = self.held.as_ref()?;
        let rifle = rifle_transform(&held.body.model, pose, &held.rifle.model)
            .expect("with_held_body checked the body's hold and the rifle's grip");
        let muzzle = held.rifle.model.node("muzzle")?.rest;
        Some((rifle * muzzle).translation.into())
    }

    /// Places the player's full body for the observer view: the sim's player animator pitched and
    /// leaned as the first-person body is, standing at the drawn yaw and feet with no pin under
    /// the camera, and the rifle on its hand with the magazine where the reload has it (no rifle
    /// while the weapon is away). Nothing without a held body or a sim posing one.
    pub(super) fn place_observer_body(&mut self, sim: &SearchlightSim, drawn: &Drawn) {
        let Some(held) = &self.held else {
            return;
        };
        let Some(pose) = self.observer_pose(sim, drawn, held.elbow_heights) else {
            return;
        };
        let Some(held) = &mut self.held else {
            return;
        };
        let world = self.scene.world_meshes_mut();
        place_skinned_body(&held.enemy_body, &pose, &mut held.palette, world);
        if !sim.is_away() {
            held.place_observer_rifle(&pose, world, sim);
        }
    }

    /// The pose of the player's full body for the observer view with the elbows resting on
    /// `heights`, the world heights of `[left, right]`. Nothing without a held body or a sim
    /// posing one.
    fn observer_pose(
        &self,
        sim: &SearchlightSim,
        drawn: &Drawn,
        heights: [Option<f32>; 2],
    ) -> Option<FramePose> {
        let (held, animator) = (self.held.as_ref()?, sim.player_animator()?);
        let tuning = (sim.held_body_tuning(), &sim.lean_view_tuning());
        let model = &held.enemy_body.model;
        let low = low_body(sim);
        let sole_height = if sim.low_stance().is_some_and(|stance| stance.on_sole) {
            held.observer_sole_height
        } else {
            0.0
        };
        let pose = sim.held_pose();
        let work = sim.hand_work();
        // A prone body hangs the rifle from the body already (ADR-0050), so it keeps first
        // person's hold.
        let anchor = if sim.drawn_posture() == Posture::Prone {
            Anchor::View
        } else {
            Anchor::Shoulder
        };
        let hang = Hang {
            pose: &pose,
            anchor,
            raised: sim.held_raised(),
            work: Some((&work, &held.handle)),
        };
        let root_y = drawn.feet.y - sole_height;
        let ground = Ground {
            heights,
            root_y: Some(root_y),
        };
        let nodes = match &low {
            Some(low) => drawn_nodes_low_anchored_on(
                model,
                animator,
                low,
                drawn,
                tuning,
                (held.fist.as_ref(), hang, &ground),
            ),
            None => drawn_nodes_anchored_with(
                model,
                animator,
                drawn,
                tuning,
                held.fist.as_ref(),
                (hang, Some(&held.enemy_still)),
            ),
        };
        let root = match &low {
            Some(_) => observer_root(drawn, sole_height),
            None => {
                Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet)
            }
        };
        Some(FramePose::from_nodes(root, nodes))
    }

    pub(super) fn add_arena(&mut self, meshes: Vec<WorldMesh>, dummy_spawns: &[Vec3]) {
        self.add_named_arena(meshes, &[], dummy_spawns, &[], &[]);
    }

    /// Draws `meshes` as the arena, the one named `floor` in the glossy [`Paint::ArenaFloor`],
    /// those named `mark` in [`Paint::ArenaMark`], those named `mark_run` in
    /// [`Paint::ArenaMarkRun`], those named after a [`LevelSurface`] as that surface and the rest,
    /// or any past the end of `material_names`, in [`Paint::Arena`]. The `mirrors` are declared under ids from 0 and the `water` under the
    /// ids after them.
    pub(super) fn add_named_arena(
        &mut self,
        meshes: Vec<WorldMesh>,
        material_names: &[Option<String>],
        dummy_spawns: &[Vec3],
        mirrors: &[ReflectivePlane],
        water: &[ReflectivePlane],
    ) {
        for (index, plane) in mirrors.iter().chain(water).enumerate() {
            self.scene
                .reflective_planes_mut()
                .upsert(ReflectivePlaneId(index as u64), *plane);
        }
        let arena_material = self.scene.material_table.find_or_push(&Paint::Arena);
        let floor_material = self.scene.material_table.find_or_push(&Paint::ArenaFloor);
        let mark_material = self.scene.material_table.find_or_push(&Paint::ArenaMark);
        let mark_run_material = self.scene.material_table.find_or_push(&Paint::ArenaMarkRun);
        self.grounds.clear();
        for (index, mesh) in meshes.into_iter().enumerate() {
            let id = crate::arena::arena_mesh_id(index);
            let name = material_names.get(index).and_then(Option::as_deref);
            if let Some(surface) = name.and_then(LevelSurface::of) {
                let material = self.scene.material_table.find_or_push(&surface);
                self.grounds.add(
                    self.scene.world_meshes_mut(),
                    id,
                    &mesh,
                    (surface, material),
                );
                continue;
            }
            let material = match name {
                Some(FLOOR_MATERIAL) => floor_material,
                Some(MARK_MATERIAL) => mark_material,
                Some(MARK_RUN_MATERIAL) => mark_run_material,
                _ => arena_material,
            };
            self.scene.world_meshes_mut().upsert(id, mesh, material);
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

    pub(super) fn react(&mut self, feedback: &Feedback, audio: Option<&mut AudioSystem>) {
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

    pub(super) fn enemy_rig(&mut self, target: u16) -> &mut EnemyRig {
        let index = self.rig_index(target);
        &mut self.enemies[index]
    }

    /// Places every living enemy as the full body at its floor point and yaw, in its animator's
    /// pose, with the rifle on its hand and the magazine in it; a dead or missing enemy is not
    /// placed, and without a staged full body none are.
    pub(super) fn sync_enemies(&mut self, sim: &SearchlightSim) {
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
            let floor = feet_of(sim.character_body(), &state);
            let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(state.yaw), floor);
            let drawn = Drawn {
                yaw: state.yaw,
                pitch: state.pitch,
                eye: floor,
                feet: floor,
                lean: Lean::default(),
                hold: VerticalHold::Floor,
            };
            let tuning = (sim.held_body_tuning(), &sim.lean_view_tuning());
            held.place_living_enemy(
                self.scene.world_meshes_mut(),
                (root, &drawn),
                animator,
                tuning,
                flash,
            );
        }
    }

    /// Places each body the sim holds as the full body at its point and yaw, in the pose of its
    /// death animator.
    pub(super) fn sync_bodies(&mut self, sim: &SearchlightSim) {
        let Some(held) = &mut self.held else {
            return;
        };
        for body in sim.bodies().values() {
            let Some(animator) = &body.animator else {
                continue;
            };
            let root =
                Affine3A::from_rotation_translation(Quat::from_rotation_y(body.yaw), body.point);
            held.place_enemy(self.scene.world_meshes_mut(), root, animator, None);
        }
    }

    /// With `shown`, outlines every hit volume of the player and of every living enemy and
    /// dummy where the sim has them; otherwise removes the outlines.
    pub(super) fn sync_hit_volumes(&mut self, sim: &SearchlightSim, shown: bool) {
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

    pub(super) fn draw(&mut self, renderer: &mut dyn RendererBackend, eye: (Mat4, Vec3)) {
        self.draw_at(renderer, eye, self.fov_degrees);
    }

    /// Draws the arena from `eye` with a view `fov_degrees` tall.
    pub(super) fn draw_at(
        &mut self,
        renderer: &mut dyn RendererBackend,
        eye: (Mat4, Vec3),
        fov_degrees: f32,
    ) {
        self.grounds.place(self.scene.world_meshes_mut());
        draw_scene(&mut self.scene, renderer, eye, fov_degrees);
    }

    pub(super) fn draw_backdrop(&mut self, renderer: &mut dyn RendererBackend) {
        draw_scene(
            &mut self.backdrop,
            renderer,
            (Mat4::IDENTITY, Vec3::ZERO),
            self.fov_degrees,
        );
    }
}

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

impl SearchlightGame {
    /// Draws the player's body holding the rifle from `held`. The sim's mode needs the same body
    /// ([`ArenaMode::with_player_body`]) for the pose to exist. The hands keep the clips' fingers
    /// unless [`Self::with_fist`] is called after.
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

    /// Draws the hands of every body [`Self::with_held_body`] staged with `fist`: the player's,
    /// the observer's, every enemy's and every dead body's.
    ///
    /// # Panics
    /// Without a held body, which `with_fist` must follow.
    #[must_use]
    pub fn with_fist(mut self, fist: Fist) -> Self {
        let held = self
            .stage
            .held
            .as_mut()
            .expect("with_fist follows with_held_body, which stages the bodies");
        held.fist = Some(fist);
        self
    }

    /// The view matrix the frame draws at `alpha` between ticks, and where the view is: the
    /// interpolated pose with lean shift, head bob and lean roll, turned by the pending look.
    /// The drawn lean is the last tick's, the one the hit volumes take.
    pub(super) fn frame_view(&self, alpha: f32) -> (Mat4, Drawn) {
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
        let body = sim.character_body();
        let feet = feet_of(body, &self.previous).lerp(feet_of(body, &current), alpha);
        let drawn = Drawn {
            yaw,
            pitch: view.forward.y.clamp(-1.0, 1.0).asin(),
            eye,
            feet,
            lean: sim.player_lean(),
            hold: sim.vertical_hold(),
        };
        (
            rolled_view_matrix(eye, view.forward, amount * tuning.roll),
            drawn,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use glam::Vec3;
    use moho_app::GameClock;

    use moho_input::bindings::ActionBindings;

    use winit::event::WindowEvent;

    use super::*;
    use crate::game::test_fixtures::*;
    use crate::game::*;

    use crate::sim::Feedback;
    use crate::test_support::wave_tuning;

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
        use_the_body(&mut game, &mut clock);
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
        // The torso's centre is 1.165 m above the feet, which are `stand_height()` under the hull
        // centre.
        let centre = 1.165 - crate::sim::stand_height();

        let (min, max) = volume_bounds(Vec3::ZERO, std::f32::consts::FRAC_PI_4, &volume);

        assert!(
            min.abs_diff_eq(Vec3::new(-reach, centre - 0.35, -reach), 1e-5),
            "{min:?}"
        );
        assert!(
            max.abs_diff_eq(Vec3::new(reach, centre + 0.35, reach), 1e-5),
            "{max:?}"
        );
        assert!(reach > 0.2, "wider than the box on its own axes");
    }
}

#[cfg(test)]
mod presentation_tests {

    use super::*;
    use crate::game::*;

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

    use crate::sim::{dummy_hit_volumes, stand_height};

    use super::*;
    use crate::game::test_fixtures::{launched_on_the_default_level, pick_the_default_level};
    use crate::game::*;

    /// Records what the stage hands the backend; mesh handles count up from 1.
    #[derive(Default)]
    struct FakeRenderer {
        next_handle: u32,
        lighting: Option<LightingGpu>,
        materials: Vec<MaterialGpu>,
        camera: Option<(Mat4, Mat4, Vec3)>,
        draws: Vec<(u32, InstanceGpu)>,
        /// The texture of each textured-path draw of the last frame; 0 is the white default.
        drawn_textures: Vec<u32>,
        next_texture: u32,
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
            self.drawn_textures.clear();
            Ok(())
        }
        fn register_texture(&mut self, _image: &moho_render_api::Rgba8Image) -> u32 {
            self.next_texture += 1;
            self.next_texture
        }
        fn enqueue_textured_draw(&mut self, mesh: u32, texture: u32, instances: &[InstanceGpu]) {
            self.drawn_textures
                .extend(std::iter::repeat_n(texture, instances.len()));
            self.enqueue_draw(mesh, instances);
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
        let centre = Vec3::new(3.0, 0.5 + stand_height(), -2.0);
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
        stage.add_named_arena(meshes, &names, &[], &[], &[]);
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
    fn each_surface_draws_in_a_texture_of_its_own_every_frame() {
        let names = [
            "grass", "dirt", "stone", "reeds", "rock", "grass", "wall", "brick", "concrete",
            "wood", "shingles",
        ];
        let mut stage = Stage::new();
        let meshes = (0..names.len())
            .map(|i| box_mesh(Vec3::X * 5.0 * i as f32, Vec3::ONE))
            .collect();
        let names = names.map(|name| Some(name.to_owned()));
        stage.add_named_arena(meshes, &names, &[], &[], &[]);
        let mut renderer = FakeRenderer::default();

        draw_once(&mut stage, &mut renderer);
        draw_once(&mut stage, &mut renderer);

        // The plain wall is drawn first, then the surfaces in the level's order.
        let drawn = &renderer.drawn_textures;
        assert_eq!(drawn.len(), names.len());
        assert_eq!(drawn[0], 0, "the wall has no texture");
        assert_eq!(drawn[1], drawn[6], "both grass meshes share one");
        let distinct: std::collections::BTreeSet<u32> = drawn.iter().copied().collect();
        assert_eq!(distinct.len(), names.len() - 1);
    }

    #[test]
    fn a_new_arena_drops_the_old_ones_grounds() {
        let mut stage = Stage::new();
        let grass = [Some("grass".to_owned())];
        let mesh = || vec![box_mesh(Vec3::ZERO, Vec3::ONE)];
        stage.add_named_arena(mesh(), &grass, &[], &[], &[]);
        let mut renderer = FakeRenderer::default();
        draw_once(&mut stage, &mut renderer);

        stage.add_named_arena(mesh(), &[], &[], &[], &[]);
        draw_once(&mut stage, &mut renderer);

        assert_eq!(renderer.drawn_textures, [0]);
    }

    #[test]
    fn a_mark_run_mesh_gets_its_own_paint() {
        let mut stage = Stage::new();
        let meshes = vec![
            box_mesh(Vec3::ZERO, Vec3::ONE),
            box_mesh(Vec3::new(5.0, 0.0, 0.0), Vec3::ONE),
        ];
        let names = [Some("mark_run".to_owned()), Some("mark".to_owned())];
        stage.add_named_arena(meshes, &names, &[], &[], &[]);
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
        let mut game = launched_on_the_default_level(game_with_an_arena_on_the_main_menu());
        let mut renderer = FakeRenderer::default();
        frame_with(&mut game, &mut renderer);
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        pick_the_default_level(&mut game, &mut ctx);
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
        let mut game = launched_on_the_default_level(game_with_an_arena_on_the_main_menu());
        let mut renderer = FakeRenderer::default();
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        pick_the_default_level(&mut game, &mut ctx);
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
        let mut game = launched_on_the_default_level(game_with_an_arena_on_the_main_menu());
        let mut renderer = FakeRenderer::default();
        let clock = moho_app::GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::Enter), true, false);
        pick_the_default_level(&mut game, &mut ctx);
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
        let mut game = launched_on_the_default_level(game_with_an_arena_on_the_main_menu())
            .with_menu_cameras(two_cameras());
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
        pick_the_default_level(&mut game, &mut ctx);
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
mod enemy_body_tests {
    use std::collections::{BTreeSet, HashMap};

    use moho_app::GameClock;
    use moho_input::bindings::ActionBindings;
    use moho_renderer::FrameError;

    use super::*;
    use crate::fp_body::drawn_nodes_anchored;
    use crate::game::*;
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
            game.tick(&mut ctx, &(*command).into());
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

    /// Where the body's right elbow and hand stand in the world in `draw`.
    fn forearm_in_world(body: &moho_level::Model, draw: &BodyDraw) -> (Vec3, Vec3) {
        (
            bone_in_world(body, draw, "lowerarm_r").translation.into(),
            bone_in_world(body, draw, "hand_r").translation.into(),
        )
    }

    /// Where `hold_r` stands in `draw` once a dead body's hold is laid along its forearm: in place,
    /// turned by the smallest rotation taking its +Z onto the elbow-to-hand line.
    fn turned_hold_in_world(body: &moho_level::Model, draw: &BodyDraw) -> Affine3A {
        let hold = hold_in_world(body, draw);
        let (elbow, hand) = forearm_in_world(body, draw);
        let barrel = Vec3::from(hold.matrix3.z_axis).normalize();
        let turn = Quat::from_rotation_arc(barrel, (hand - elbow).normalize());
        Affine3A {
            matrix3: glam::Mat3A::from_quat(turn) * hold.matrix3,
            translation: hold.translation,
        }
    }

    /// The textured placements whose `grip_r` sits on `hold`.
    fn rifle_placements_at(
        models: &HeldModels,
        renderer: &BodyRenderer,
        hold: Affine3A,
    ) -> Vec<InstanceGpu> {
        let grip = models.rifle.node("grip_r").expect("grip_r").rest;
        renderer
            .placed
            .iter()
            .filter(|instance| (placement(instance) * grip).abs_diff_eq(hold, 1e-3))
            .copied()
            .collect()
    }

    /// The textured placements whose `grip_r` stands at `point`, turned however the rifle is.
    fn rifle_grips_at(models: &HeldModels, renderer: &BodyRenderer, point: Vec3) -> Vec<Affine3A> {
        let grip = models.rifle.node("grip_r").expect("grip_r").rest;
        renderer
            .placed
            .iter()
            .map(|instance| placement(instance) * grip)
            .filter(|at| Vec3::from(at.translation).abs_diff_eq(point, 1e-3))
            .collect()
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

    /// Whether `draw` poses the pelvis and legs of the full body as enemy `index`'s animator does,
    /// and every joint as the shoulder rule poses a raised rifle on a body aimed as the enemy is.
    fn palette_is_hung_from_shoulder(
        game: &SearchlightGame,
        body: &moho_level::Model,
        draw: &BodyDraw,
        index: usize,
    ) -> bool {
        let sim = game.sim();
        let animator = sim.enemy_animator(index).expect("an enemy animator");
        let state = sim.enemy_state(index).expect("the enemy lives");
        let drawn = Drawn {
            yaw: state.yaw,
            pitch: state.pitch,
            eye: Vec3::ZERO,
            feet: Vec3::ZERO,
            lean: searchlight_rules::prelude::Lean::default(),
            hold: searchlight_rules::prelude::VerticalHold::Floor,
        };
        let hang = Hang {
            pose: &HeldPose::SHOULDERED,
            anchor: crate::fp_body::Anchor::Shoulder,
            raised: 1.0,
            work: None,
        };
        let rule = drawn_nodes_anchored(
            body,
            animator,
            &drawn,
            (sim.held_body_tuning(), &sim.lean_view_tuning()),
            None,
            hang,
        );
        let clip = animator.pose(body);
        let skin = &body.skins()[0];
        let spine = body
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some("spine_01"))
            .expect("the body has spine_01");
        draw.palette.len() == skin.joints.len()
            && skin
                .joints
                .iter()
                .zip(&skin.inverse_binds)
                .zip(&draw.palette)
                .all(|((&node, inverse_bind), rows)| {
                    let drawn = rows_to_affine(rows);
                    let legs_ok = crate::body::is_under(body, node, spine)
                        || drawn.abs_diff_eq(clip.nodes()[node] * *inverse_bind, 1e-3);
                    legs_ok && drawn.abs_diff_eq(rule[node] * *inverse_bind, 1e-3)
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
            let floor = feet_of(game.sim().character_body(), &state);
            let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(state.yaw), floor);
            let draws = draws_at(&renderer, root);
            assert_eq!(
                draws.len(),
                meshes,
                "enemy {index}: one skinned set at its own floor and yaw"
            );
            for draw in &draws {
                assert!(
                    palette_is_hung_from_shoulder(&game, &models.full_body, draw, index),
                    "enemy {index}: the pelvis and legs are not its animator's pose, or the rest \
                     is not the shoulder rule's"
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
                palette_is_hung_from_shoulder(&game, &models.full_body, draw, 0),
                "the pelvis and legs are not the pitched animator's pose, or the rest is not the \
                 shoulder rule's"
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
    fn a_dying_enemy_keeps_the_death_clips_arms() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 30);
        game.mode.sim_mut().kill_enemy(0);
        let mut renderer = BodyRenderer::default();
        let skin = &models.full_body.skins()[0];
        let arms = [
            "upperarm_l",
            "lowerarm_l",
            "hand_l",
            "upperarm_r",
            "lowerarm_r",
            "hand_r",
        ];
        let mut seen = Vec::new();
        let joint_of = |name: &str| {
            let node = models
                .full_body
                .nodes()
                .iter()
                .position(|node| node.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("the body has no node {name}"));
            let joint = skin
                .joints
                .iter()
                .position(|&joint| joint == node)
                .unwrap_or_else(|| panic!("{name} is not a joint"));
            (node, joint)
        };

        for _ in 0..6 {
            tick(&mut game, 4);
            frame(&mut game, &mut renderer);

            let body = game.sim().bodies()[&0].clone();
            let pose = body
                .animator
                .as_ref()
                .expect("the body plays its death")
                .pose(&models.full_body);
            assert!(!renderer.skinned.is_empty(), "the body is drawn skinned");
            for name in arms {
                let (node, joint) = joint_of(name);
                let want = pose.nodes()[node] * skin.inverse_binds[joint];
                for draw in &renderer.skinned {
                    assert!(
                        rows_to_affine(&draw.palette[joint]).abs_diff_eq(want, 1e-3),
                        "{name} is not where the death clip has it"
                    );
                }
            }
            let (_, hand) = joint_of("hand_r");
            seen.push(rows_to_affine(&renderer.skinned[0].palette[hand]));
        }

        assert!(
            seen.windows(2)
                .any(|pair| !pair[0].abs_diff_eq(pair[1], 1e-3)),
            "the death clip's arms never moved while the body fell"
        );
    }

    #[test]
    fn a_dead_body_is_drawn_joint_for_joint_from_its_death_pose_with_the_rifle_on_its_hand() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 30);
        game.mode.sim_mut().kill_enemy(0);
        let mut renderer = BodyRenderer::default();
        let skin = &models.full_body.skins()[0];

        for _ in 0..8 {
            tick(&mut game, 5);
            frame(&mut game, &mut renderer);

            let body = game.sim().bodies()[&0].clone();
            let pose = body
                .animator
                .as_ref()
                .expect("the body plays its death")
                .pose(&models.full_body);
            assert!(!renderer.skinned.is_empty());
            for draw in &renderer.skinned {
                for ((&node, inverse_bind), rows) in skin
                    .joints
                    .iter()
                    .zip(&skin.inverse_binds)
                    .zip(&draw.palette)
                {
                    assert!(
                        rows_to_affine(rows).abs_diff_eq(pose.nodes()[node] * *inverse_bind, 1e-4),
                        "node {node} is not from the death pose"
                    );
                }
            }
            let hold = turned_hold_in_world(&models.full_body, &renderer.skinned[0]);
            let rifle = rifle_placements_at(&models, &renderer, hold);
            assert!(
                !rifle.is_empty(),
                "the rifle is not on the dead body's hand"
            );
        }
    }

    #[test]
    fn a_dead_bodys_rifle_lies_along_its_forearm_through_the_fall() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 30);
        game.mode.sim_mut().kill_enemy(0);
        let mut renderer = BodyRenderer::default();
        let mut checked = 0;
        let mut ended = false;

        for _ in 0..600 {
            tick(&mut game, 1);
            frame(&mut game, &mut renderer);

            let draw = &renderer.skinned[0];
            let (elbow, hand) = forearm_in_world(&models.full_body, draw);
            let hold = hold_in_world(&models.full_body, draw);
            let rifle = rifle_grips_at(&models, &renderer, hold.translation.into());
            assert!(
                !rifle.is_empty(),
                "tick {checked}: the rifle left the hold point on the right hand"
            );
            let barrel = Vec3::from(rifle[0].matrix3.z_axis).normalize();
            let off = barrel
                .angle_between((hand - elbow).normalize())
                .to_degrees();
            assert!(
                off < 0.5,
                "tick {checked}: the rifle is {off} degrees off its forearm"
            );
            checked += 1;
            let body = &game.sim().bodies()[&0];
            let animator = body.animator.as_ref().expect("the body plays");
            if animator.base().is_finished(&models.full_body) {
                ended = true;
                break;
            }
        }

        assert!(ended, "the death never ended");
        assert!(checked > 10, "the fall was too short to check: {checked}");
    }

    #[test]
    fn a_living_enemys_hold_is_left_alone() {
        let models = models();
        let mut game = enemy_game(&models);
        tick(&mut game, 30);
        let mut renderer = BodyRenderer::default();

        frame(&mut game, &mut renderer);

        let draw = &renderer.skinned[0];
        let rifle = rifle_placements_on(&models, &renderer, draw);
        assert!(
            !rifle.is_empty(),
            "a living enemy's rifle is not on its unturned hold_r"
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
        let floor = feet_of(game.sim().character_body(), &state);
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
        for draw in &renderer.skinned {
            assert!(palette_is_hung_from_shoulder(
                &game,
                &models.full_body,
                draw,
                0
            ));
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
