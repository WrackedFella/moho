//! Engine-drawn effects: a streak is placed by handle (a game starts it, places it every
//! frame and ends it); a flash or mark is spawned once and expires on its own. The engine
//! owns life, fade, cap and unshadowed draw.

use crate::WorldMeshes;
use glam::{Affine3A, Vec3};
use moho_render_api::{WorldMesh, WorldMeshId};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// First mesh id reserved for engine effects; games keep their own ids below it.
pub const EFFECT_MESH_IDS_FROM: u64 = u64::MAX - 63;

/// Engine-issued, monotonic and never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EffectHandle(u64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreakStyle {
    pub length: f32,
    pub width: f32,
    pub material: u32,
    pub fade: Duration,
    pub max_age: Duration,
}

impl StreakStyle {
    pub fn new(length: f32, width: f32, material: u32) -> Self {
        Self {
            length,
            width,
            material,
            fade: Duration::from_millis(50),
            max_age: Duration::from_secs(10),
        }
    }
}

/// A brief camera-facing star that shrinks to nothing over its lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

/// A flat square laid on a surface; full size until its fade, then shrinks out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

/// How far a mark is lifted off its surface along the normal.
const MARK_OFFSET: f32 = 0.01;

/// Live-effect cap per effects quality, indexed like `QUALITY_NAMES`.
const CAPS: [usize; 5] = [0, 32, 64, 128, 256];

/// The highest quality level, ultra; higher values clamp to it.
const MAX_QUALITY: u32 = 4;

/// Quality used until a game sets one; matches the default `effects_quality` pref.
const DEFAULT_QUALITY: usize = 3;

#[derive(Debug)]
struct Streak {
    style: StreakStyle,
    head: Vec3,
    /// Unit heading; `None` until a non-zero one is placed.
    heading: Option<Vec3>,
    placed_this_frame: bool,
    age: Duration,
    ended_at: Option<Duration>,
}

impl Streak {
    /// The width factor of the fade: 1 until ended, then falling linearly to 0.
    fn width_scale(&self) -> f32 {
        let Some(ended_at) = self.ended_at else {
            return 1.0;
        };
        if self.style.fade.is_zero() {
            return 0.0;
        }
        let since_end = self.age.saturating_sub(ended_at);
        (1.0 - since_end.as_secs_f32() / self.style.fade.as_secs_f32()).clamp(0.0, 1.0)
    }

    fn finished_fading(&self) -> bool {
        self.ended_at
            .is_some_and(|ended_at| self.age.saturating_sub(ended_at) >= self.style.fade)
    }
}

/// The built-in meshes effects draw, each uploaded once under its reserved id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EffectMesh {
    Kite,
    Star,
    Quad,
}

impl EffectMesh {
    fn id(self) -> WorldMeshId {
        WorldMeshId(match self {
            Self::Kite => EFFECT_MESH_IDS_FROM,
            Self::Star => EFFECT_MESH_IDS_FROM + 1,
            Self::Quad => EFFECT_MESH_IDS_FROM + 2,
        })
    }

    fn build(self) -> WorldMesh {
        match self {
            Self::Kite => streak_mesh(),
            Self::Star => star_mesh(),
            Self::Quad => quad_mesh(),
        }
    }
}

/// A flash or mark: fixed lifetime, drawn every frame, never placed or ended.
#[derive(Debug)]
struct Timed {
    at: Vec3,
    /// Unit normal of a mark's plane; `None` for a flash, which faces the eye.
    normal: Option<Vec3>,
    roll: f32,
    size: f32,
    material: u32,
    lifetime: Duration,
    /// The last stretch of the lifetime over which it shrinks to nothing; a flash's is
    /// all of it.
    fade: Duration,
    age: Duration,
}

impl Timed {
    fn usable(&self) -> bool {
        self.at.is_finite()
            && self.roll.is_finite()
            && self.size.is_finite()
            && self.size > 0.0
            && !self.lifetime.is_zero()
    }

    fn mesh(&self) -> EffectMesh {
        if self.normal.is_some() {
            EffectMesh::Quad
        } else {
            EffectMesh::Star
        }
    }

    /// The size factor: 1 until the fade starts, then falling linearly to 0.
    fn scale(&self) -> f32 {
        let hold = self.lifetime.saturating_sub(self.fade);
        if self.age <= hold {
            return 1.0;
        }
        let shrinking = self.lifetime.saturating_sub(hold).as_secs_f32();
        if shrinking <= 0.0 {
            return 0.0;
        }
        let left = self.lifetime.saturating_sub(self.age).as_secs_f32();
        (left / shrinking).clamp(0.0, 1.0)
    }

    /// Where it is drawn, facing `eye` for a flash.
    fn transform(&self, eye: Vec3) -> Option<Affine3A> {
        let size = self.size * self.scale();
        if size <= 0.0 {
            return None;
        }
        let (facing, centre) = match self.normal {
            Some(normal) => (normal, self.at + normal * MARK_OFFSET),
            None => ((eye - self.at).try_normalize()?, self.at),
        };
        let start = facing.any_orthonormal_vector();
        let (sin, cos) = self.roll.sin_cos();
        let across = facing.cross(start);
        let x = start * cos + across * sin;
        let y = across * cos - start * sin;
        Some(Affine3A::from_cols(
            (x * size).into(),
            (y * size).into(),
            facing.into(),
            centre.into(),
        ))
    }
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Timed(Timed),
}

impl Effect {
    /// Whether it stays live after the frame's aging.
    fn alive(&self) -> bool {
        match self {
            Self::Streak(streak) => !streak.finished_fading(),
            Self::Timed(timed) => timed.age < timed.lifetime,
        }
    }
}

#[derive(Debug)]
pub struct Effects {
    /// Every live effect; one handle counter and one cap cover them all.
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    uploaded: BTreeSet<EffectMesh>,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            uploaded: BTreeSet::new(),
        }
    }
}

impl Effects {
    /// Start a streak. At the quality's cap the handle is inert: never stored, so placing
    /// or ending it does nothing.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        if self.live() < self.cap {
            self.store.insert(
                handle,
                Effect::Streak(Streak {
                    style,
                    head: Vec3::ZERO,
                    heading: None,
                    placed_this_frame: false,
                    age: Duration::ZERO,
                    ended_at: None,
                }),
            );
        }
        handle
    }

    fn streak_mut(&mut self, handle: EffectHandle) -> Option<&mut Streak> {
        match self.store.get_mut(&handle) {
            Some(Effect::Streak(streak)) => Some(streak),
            _ => None,
        }
    }

    /// Place the streak's head for this frame. A zero-length heading keeps the last one;
    /// a stale or unknown handle is ignored.
    pub fn place_streak(&mut self, handle: EffectHandle, head: Vec3, heading: Vec3) {
        let Some(streak) = self.streak_mut(handle) else {
            return;
        };
        streak.head = head;
        streak.heading = heading.try_normalize().or(streak.heading);
        streak.placed_this_frame = true;
    }

    /// Spawn a camera-facing star at `at`, rolled by `roll` radians, that shrinks linearly
    /// to nothing over its lifetime. Needs no placement and no ending.
    ///
    /// At the cap the oldest flash or mark is dropped to make room; with none to drop,
    /// or at quality 0, the flash is refused. A non-finite input, a non-positive size or
    /// a zero lifetime also refuses it.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        self.spawn_timed(Timed {
            at,
            normal: None,
            roll,
            size: style.size,
            material: style.material,
            lifetime: style.lifetime,
            fade: style.lifetime,
            age: Duration::ZERO,
        });
    }

    /// Spawn a flat square at `at` lying along `normal` (lifted off the surface by a
    /// small offset), rolled by `roll` radians. It holds full size until `fade` before
    /// its lifetime ends, then shrinks to nothing; a fade longer than the lifetime
    /// shrinks it over the whole lifetime. Needs no placement and no ending.
    ///
    /// Refused like [`Effects::flash`], and also for a zero or non-finite normal.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        self.spawn_timed(Timed {
            at,
            normal: Some(normal),
            roll,
            size: style.size,
            material: style.material,
            lifetime: style.lifetime,
            fade: style.fade,
            age: Duration::ZERO,
        });
    }

    /// Store a flash or mark if it is usable, first dropping the oldest of them if the
    /// cap is full. Streaks are never dropped, so with none to drop it is refused.
    fn spawn_timed(&mut self, timed: Timed) {
        if !timed.usable() {
            return;
        }
        if self.live() >= self.cap {
            let oldest = self
                .store
                .iter()
                .find_map(|(handle, effect)| matches!(effect, Effect::Timed(_)).then_some(*handle));
            let Some(oldest) = oldest else {
                return;
            };
            self.store.remove(&oldest);
        }
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        self.store.insert(handle, Effect::Timed(timed));
    }

    /// Start the fade; the streak then draws at its last placement until it is gone.
    pub fn end(&mut self, handle: EffectHandle) {
        if let Some(streak) = self.streak_mut(handle) {
            streak.ended_at.get_or_insert(streak.age);
        }
    }

    /// Age every effect by the frame time, start the fade of any streak past its
    /// `max_age` and drop the finished ones.
    pub fn advance(&mut self, dt: Duration) {
        for effect in self.store.values_mut() {
            match effect {
                Effect::Streak(streak) => {
                    streak.age += dt;
                    if streak.age >= streak.style.max_age {
                        streak.ended_at.get_or_insert(streak.style.max_age);
                    }
                }
                Effect::Timed(timed) => timed.age += dt,
            }
        }
        self.store.retain(|_, effect| effect.alive());
    }

    /// Cap new effects for `quality` (0 off to 4 ultra; higher clamps). Lowering keeps
    /// what is live; 0 clears it.
    pub fn set_quality(&mut self, quality: u32) {
        self.cap = CAPS
            [usize::try_from(quality.min(MAX_QUALITY)).expect("a quality of at most 4 fits usize")];
        if self.cap == 0 {
            self.store.clear();
        }
    }

    /// How many effects are live, fading ones included.
    pub fn live(&self) -> usize {
        self.store.len()
    }

    /// Place every streak placed this frame or fading and every flash and mark,
    /// unshadowed, facing `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let (mesh, transform, material) = match effect {
                Effect::Streak(streak) => {
                    let placed = std::mem::take(&mut streak.placed_this_frame);
                    if !placed && streak.ended_at.is_none() {
                        continue;
                    }
                    let Some(heading) = streak.heading else {
                        continue;
                    };
                    let width = streak.style.width * streak.width_scale();
                    let transform =
                        streak_transform(streak.head, heading, streak.style.length, width, eye);
                    (EffectMesh::Kite, transform, streak.style.material)
                }
                Effect::Timed(timed) => (timed.mesh(), timed.transform(eye), timed.material),
            };
            let Some(transform) = transform else {
                continue;
            };
            if self.uploaded.insert(mesh) {
                meshes.upsert_movable(mesh.id(), mesh.build());
            }
            meshes.place_unshadowed(mesh.id(), transform, material);
        }
    }
}

/// A unit-span four-point star about the origin in the XY plane, counter-clockwise seen
/// from +Z: tips at the axes' ends, inner corners on the diagonals.
fn star_mesh() -> WorldMesh {
    flat_mesh(
        vec![
            [0.5, 0.0, 0.0],
            [0.1, 0.1, 0.0],
            [0.0, 0.5, 0.0],
            [-0.1, 0.1, 0.0],
            [-0.5, 0.0, 0.0],
            [-0.1, -0.1, 0.0],
            [0.0, -0.5, 0.0],
            [0.1, -0.1, 0.0],
        ],
        vec![0, 1, 7, 2, 3, 1, 4, 5, 3, 6, 7, 5, 1, 3, 5, 1, 5, 7],
    )
}

/// A unit square about the origin in the XY plane, counter-clockwise seen from +Z.
fn quad_mesh() -> WorldMesh {
    flat_mesh(
        vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ],
        vec![0, 1, 2, 0, 2, 3],
    )
}

/// A mesh facing +Z with full light and the first material slot.
fn flat_mesh(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> WorldMesh {
    let count = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 0.0, 1.0]; count],
        vec![1.0; count],
        vec![[1.0; 3]; count],
        vec![1.0; count],
        vec![0; count],
        indices,
    )
    .expect("the channels all match the vertex count and the indices are in range")
}

/// A kite from the tail at the origin to the head at x = 1, counter-clockwise seen from +Z.
fn streak_mesh() -> WorldMesh {
    flat_mesh(
        vec![
            [0.0, 0.0, 0.0],
            [0.8, -0.5, 0.0],
            [1.0, 0.0, 0.0],
            [0.8, 0.5, 0.0],
        ],
        vec![0, 1, 2, 0, 2, 3],
    )
}

/// Where a streak from `head - dir * length` to `head` is drawn so that it faces `eye`.
pub(crate) fn streak_transform(
    head: Vec3,
    dir: Vec3,
    length: f32,
    width: f32,
    eye: Vec3,
) -> Option<Affine3A> {
    let finite = head.is_finite() && dir.is_finite() && eye.is_finite() && length.is_finite();
    if !finite || !width.is_finite() || width <= 0.0 || length <= 0.0 {
        return None;
    }
    let tail = head - dir * length;
    // Any point on the streak's axis gives the same cross product with `dir`.
    let across = (eye - head).cross(dir);
    let y = if across.length() < 1e-4 {
        dir.any_orthonormal_vector()
    } else {
        across.normalize()
    };
    Some(Affine3A::from_cols(
        (dir * length).into(),
        (y * width).into(),
        dir.cross(y).into(),
        tail.into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InstanceGpu, RendererBackend};
    use moho_render_api::WorldMesh;
    use proptest::prelude::*;

    const EPS: f32 = 1e-4;

    /// Records the world meshes it is asked to register; every other call is inert.
    #[derive(Default)]
    struct MeshLog {
        /// Each `register_world_mesh` call as `(positions, indices)`.
        registered: Vec<(Vec<[f32; 3]>, Vec<u32>)>,
    }

    impl RendererBackend for MeshLog {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            unreachable!("effects upload world meshes through register_world_mesh")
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
            unreachable!("effects upload world meshes through register_world_mesh")
        }
        fn register_world_mesh(&mut self, mesh: &WorldMesh, _material: &[u32]) -> u32 {
            self.registered
                .push((mesh.positions().to_vec(), mesh.indices().to_vec()));
            u32::try_from(self.registered.len()).expect("few meshes")
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(
            &mut self,
            _camera: (glam::Mat4, glam::Mat4, glam::Vec3),
        ) -> Result<(), crate::FrameError> {
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[crate::MaterialGpu]) {}
        fn update_lighting(&mut self, _lighting: crate::LightingGpu) {}
        fn add_point_light(
            &mut self,
            _position: glam::Vec3,
            _color: glam::Vec3,
            _intensity: f32,
            _range: f32,
        ) -> u32 {
            0
        }
        fn remove_light(&mut self, _id: u32) -> bool {
            true
        }
        fn set_light_position(&mut self, _id: u32, _position: glam::Vec3) {}
        fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
        fn set_shadow_quality(&mut self, quality: u8) -> u8 {
            quality
        }
        fn set_ssao_quality(&mut self, _quality: u8) {}
    }

    /// Effects at Ultra quality (cap 256), with the world meshes and backend they draw into.
    struct Rig {
        effects: Effects,
        meshes: WorldMeshes,
        backend: MeshLog,
    }

    impl Rig {
        fn new() -> Self {
            let mut effects = Effects::default();
            effects.set_quality(4);
            Self {
                effects,
                meshes: WorldMeshes::new(),
                backend: MeshLog::default(),
            }
        }

        /// One frame's draw: the unshadowed instances the effects queued.
        fn frame(&mut self, eye: Vec3) -> Vec<InstanceGpu> {
            self.effects.draw(&mut self.meshes, eye);
            self.meshes.flush(&mut self.backend);
            let drawn = self.meshes.unshadowed_draws().map(|(_, i)| i).collect();
            assert_eq!(
                self.meshes.draws().count(),
                0,
                "effects never use ordinary placements"
            );
            self.meshes.clear_placements();
            drawn
        }
    }

    impl Rig {
        /// Like `frame`, with the backend mesh handle each unshadowed instance draws.
        fn frame_with_meshes(&mut self, eye: Vec3) -> Vec<(u32, InstanceGpu)> {
            self.effects.draw(&mut self.meshes, eye);
            self.meshes.flush(&mut self.backend);
            let drawn = self.meshes.unshadowed_draws().collect();
            self.meshes.clear_placements();
            drawn
        }
    }

    const EYE: Vec3 = Vec3::new(9.0, 6.0, 3.0);

    fn style(length: f32, width: f32) -> StreakStyle {
        StreakStyle::new(length, width, 0)
    }

    fn translation(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[3];
        Vec3::new(x, y, z)
    }

    fn x_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[0];
        Vec3::new(x, y, z)
    }

    fn y_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[1];
        Vec3::new(x, y, z)
    }

    fn head_of(instance: &InstanceGpu) -> Vec3 {
        translation(instance) + x_axis(instance)
    }

    fn assert_near(actual: Vec3, expected: Vec3) {
        assert!(
            (actual - expected).length() < EPS,
            "expected {expected}, got {actual}"
        );
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_streak_spans_tail_to_head_along_the_heading() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));

        rig.effects
            .place_streak(handle, Vec3::new(10.0, 1.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), Vec3::new(8.0, 1.0, 0.0));
        assert_near(head_of(&drawn[0]), Vec3::new(10.0, 1.0, 0.0));
    }

    #[test]
    fn a_streak_normalises_its_heading_and_carries_its_material() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(StreakStyle::new(2.0, 0.1, 7));

        rig.effects
            .place_streak(handle, Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 5.0));
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), Vec3::new(0.0, 0.0, 8.0));
        assert_eq!(drawn[0].material, 7);
    }

    #[test]
    fn the_streak_mesh_is_registered_once_as_a_kite_wound_toward_plus_z() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));

        for x in [1.0, 2.0, 3.0] {
            rig.effects
                .place_streak(handle, Vec3::new(x, 0.0, 0.0), Vec3::X);
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "moving never re-uploads");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(
            positions,
            &vec![
                [0.0, 0.0, 0.0],
                [0.8, -0.5, 0.0],
                [1.0, 0.0, 0.0],
                [0.8, 0.5, 0.0]
            ]
        );
        assert_eq!(indices.len(), 6, "a kite is two triangles");
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn a_bounce_is_the_next_placement_with_a_new_heading() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        let head = Vec3::new(4.0, 1.0, 4.0);
        rig.effects.place_streak(handle, head, Vec3::X);
        rig.frame(EYE);

        rig.effects.place_streak(handle, head, Vec3::Z);
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), head - Vec3::Z * 2.0);
        assert_near(head_of(&drawn[0]), head);
    }

    #[test]
    fn a_zero_heading_is_ignored_and_keeps_the_last_one() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        let head = Vec3::new(4.0, 1.0, 4.0);
        rig.effects.place_streak(handle, head, Vec3::Z);
        rig.frame(EYE);

        let moved = head + Vec3::X;
        rig.effects.place_streak(handle, moved, Vec3::ZERO);
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), moved - Vec3::Z * 2.0);
        assert_near(head_of(&drawn[0]), moved);
    }

    #[test]
    fn a_zero_heading_on_the_first_placement_draws_nothing() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));

        rig.effects
            .place_streak(handle, Vec3::new(4.0, 1.0, 4.0), Vec3::ZERO);

        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 1, "still live");
    }

    #[test]
    fn an_unplaced_streak_draws_nothing_and_stays_live() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(handle, Vec3::X * 5.0, Vec3::X);
        assert_eq!(rig.frame(EYE).len(), 1, "drawn on the frame it is placed");

        let drawn = rig.frame(EYE);

        assert!(drawn.is_empty());
        assert_eq!(rig.effects.live(), 1);
        rig.effects.place_streak(handle, Vec3::X * 6.0, Vec3::X);
        assert_eq!(rig.frame(EYE).len(), 1, "placing again draws again");
    }

    #[test]
    fn ending_fades_width_linearly_then_removes_the_handle() {
        let mut rig = Rig::new();
        let mut fading = style(2.0, 0.2);
        fading.fade = ms(60);
        let handle = rig.effects.begin_streak(fading);
        let head = Vec3::new(10.0, 1.0, 0.0);
        rig.effects.place_streak(handle, head, Vec3::X);
        let full = rig.frame(EYE);
        rig.effects.advance(ms(100));
        rig.effects.end(handle);

        rig.effects.advance(ms(30));
        let half = rig.frame(EYE);

        assert_eq!(half.len(), 1, "a fading streak draws without being placed");
        assert_near(translation(&half[0]), translation(&full[0]));
        assert_near(x_axis(&half[0]), x_axis(&full[0]));
        assert!(
            (y_axis(&half[0]).length() - 0.1).abs() < EPS,
            "half the width, got {}",
            y_axis(&half[0]).length()
        );
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(30));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
        rig.effects.place_streak(handle, head, Vec3::X);
        assert!(rig.frame(EYE).is_empty(), "the handle is gone");
    }

    #[test]
    fn a_zero_fade_removes_at_the_end() {
        let mut rig = Rig::new();
        let mut abrupt = style(2.0, 0.2);
        abrupt.fade = Duration::ZERO;
        let handle = rig.effects.begin_streak(abrupt);
        rig.effects.place_streak(handle, Vec3::X * 5.0, Vec3::X);
        assert_eq!(rig.frame(EYE).len(), 1);

        rig.effects.end(handle);
        rig.effects.advance(ms(1));

        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn max_age_ends_a_streak_that_was_never_ended() {
        let mut rig = Rig::new();
        let mut forgotten = style(2.0, 0.2);
        forgotten.max_age = Duration::from_secs(2);
        forgotten.fade = ms(60);
        let handle = rig.effects.begin_streak(forgotten);
        let head = Vec3::new(3.0, 1.0, 0.0);
        rig.effects.place_streak(handle, head, Vec3::X);

        rig.effects.advance(Duration::from_secs(1));
        let young = rig.frame(EYE);
        assert_eq!(young.len(), 1);
        assert!(
            (y_axis(&young[0]).length() - 0.2).abs() < EPS,
            "not fading yet"
        );
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(Duration::from_secs(1));
        rig.effects.advance(ms(30));
        let fading = rig.frame(EYE);
        assert_eq!(fading.len(), 1, "fades like an ended one without a place");
        assert!((y_axis(&fading[0]).length() - 0.1).abs() < EPS);

        rig.effects.advance(ms(30));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn stale_and_unknown_handles_are_ignored() {
        let mut rig = Rig::new();
        let finished = rig.effects.begin_streak(style(2.0, 0.2));
        rig.effects.end(finished);
        rig.effects.advance(Duration::from_secs(1));
        assert_eq!(rig.effects.live(), 0);
        let bystander = rig.effects.begin_streak(style(2.0, 0.2));
        let unknown = EffectHandle(u64::MAX / 2);

        for handle in [finished, unknown] {
            rig.effects.place_streak(handle, Vec3::X, Vec3::X);
            rig.effects.end(handle);
        }
        let drawn = rig.frame(EYE);

        assert!(drawn.is_empty());
        assert_eq!(rig.effects.live(), 1, "only the bystander is live");
        rig.effects.place_streak(bystander, Vec3::X, Vec3::X);
        assert_eq!(rig.frame(EYE).len(), 1, "and it was not ended");
    }

    #[test]
    fn quality_caps_new_streaks_and_returns_inert_handles() {
        let rows = [
            (0, 3, 0),
            (1, 40, 32),
            (2, 100, 64),
            (3, 200, 128),
            (4, 300, 256),
        ];
        for (quality, asked, live) in rows {
            let mut rig = Rig::new();
            rig.effects.set_quality(quality);

            let handles: Vec<EffectHandle> = (0..asked)
                .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
                .collect();

            assert_eq!(rig.effects.live(), live, "quality {quality}");
            for handle in &handles {
                rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
            }
            assert_eq!(rig.frame(EYE).len(), live, "inert handles draw nothing");
            let (kept, inert) = handles.split_at(live);
            let distinct: std::collections::BTreeSet<_> = handles.iter().collect();
            assert_eq!(distinct.len(), handles.len(), "every handle is distinct");
            assert_eq!(kept.len(), live);
            for handle in inert {
                rig.effects.end(*handle);
            }
            rig.effects.advance(ms(1));
            assert_eq!(
                rig.effects.live(),
                live,
                "ending inert handles does nothing"
            );
        }
    }

    #[test]
    fn streak_transform_rejects_a_zero_or_negative_length() {
        for length in [0.0, -2.0] {
            let drawn = streak_transform(Vec3::X, Vec3::X, length, 0.1, Vec3::new(0.0, 0.0, 5.0));
            assert!(drawn.is_none(), "length {length}");
        }
    }

    #[test]
    fn the_reserved_mesh_ids_are_the_top_sixty_four() {
        assert_eq!(EFFECT_MESH_IDS_FROM, 0xFFFF_FFFF_FFFF_FFC0);
        assert_eq!(u64::MAX - EFFECT_MESH_IDS_FROM + 1, 64);
    }

    #[test]
    fn quality_above_four_clamps_to_ultra() {
        for quality in [5, 9, u32::MAX] {
            let mut rig = Rig::new();
            rig.effects.set_quality(1);
            rig.effects.set_quality(quality);

            for _ in 0..300 {
                rig.effects.begin_streak(style(2.0, 0.1));
            }

            assert_eq!(rig.effects.live(), 256, "quality {quality}");
        }
    }

    #[test]
    fn quality_zero_clears_live_effects() {
        let mut rig = Rig::new();
        let handles: Vec<EffectHandle> = (0..3)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
        }

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn lowering_quality_keeps_live_effects() {
        let mut rig = Rig::new();
        let handles: Vec<EffectHandle> = (0..40)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects.set_quality(1);

        assert_eq!(rig.effects.live(), 40, "kept though over the new cap");
        rig.effects.begin_streak(style(2.0, 0.1));
        assert_eq!(rig.effects.live(), 40, "but no new one starts");
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
        }
        assert_eq!(rig.frame(EYE).len(), 40);
    }

    fn assert_faces_eye(transform: Affine3A, eye: Vec3) {
        let x = Vec3::from(transform.matrix3.x_axis);
        let y = Vec3::from(transform.matrix3.y_axis);
        let midpoint = Vec3::from(transform.translation) + x * 0.5;
        assert!(
            x.cross(y).dot(eye - midpoint) > 0.0,
            "X x Y points away from the eye"
        );
    }

    proptest! {
        #[test]
        fn streak_transform_faces_the_eye_with_ccw_winding(
            head in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
            yaw in 0.0f32..std::f32::consts::TAU,
            pitch in -1.5f32..1.5,
            eye in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
            length in 0.1f32..10.0,
            width in 0.01f32..2.0,
        ) {
            let head = Vec3::new(head.0, head.1, head.2);
            let eye = Vec3::new(eye.0, eye.1, eye.2);
            let dir = Vec3::new(
                pitch.cos() * yaw.cos(),
                pitch.sin(),
                pitch.cos() * yaw.sin(),
            );
            let midpoint = head - dir * length * 0.5;
            prop_assume!((eye - midpoint).cross(dir).length() > 1e-2);

            let transform = streak_transform(head, dir, length, width, eye)
                .expect("finite inputs and a positive width");

            let tail = Vec3::from(transform.translation);
            let x = Vec3::from(transform.matrix3.x_axis);
            let y = Vec3::from(transform.matrix3.y_axis);
            prop_assert!((tail - (head - dir * length)).length() < 1e-3);
            prop_assert!((x - dir * length).length() < 1e-3);
            prop_assert!((y.length() - width).abs() < 1e-3);
            prop_assert!(y.dot(dir).abs() < 1e-3, "the width is across the heading");
            assert_faces_eye(transform, eye);
            let z = Vec3::from(transform.matrix3.z_axis);
            prop_assert!((z.length() - 1.0).abs() < 1e-3, "Z is a unit vector");
            let normal = x.cross(y).normalize();
            prop_assert!((z - normal).length() < 1e-3, "Z is along X x Y");
            prop_assert!(
                (z - dir.cross(y.normalize())).length() < 1e-3,
                "Z is dir x unit Y"
            );
        }
    }

    #[test]
    fn streak_transform_looking_down_the_streak_is_finite() {
        let head = Vec3::new(1.0, 2.0, 3.0);
        let dir = Vec3::new(0.0, 0.6, 0.8);
        for eye in [head + dir * 20.0, head - dir * 20.0, head + dir * 0.5] {
            let transform = streak_transform(head, dir, 2.0, 0.3, eye)
                .expect("looking down the streak is still drawable");

            let columns = [
                transform.matrix3.x_axis,
                transform.matrix3.y_axis,
                transform.matrix3.z_axis,
                transform.translation,
            ];
            assert!(
                columns
                    .iter()
                    .all(|c| c.to_array().iter().all(|v| v.is_finite()))
            );
            let y = Vec3::from(transform.matrix3.y_axis);
            assert!((y.length() - 0.3).abs() < EPS);
            assert!(y.dot(dir).abs() < EPS, "still across the heading");
        }
    }

    #[test]
    fn streak_transform_rejects_non_finite_inputs_and_non_positive_width() {
        let head = Vec3::new(1.0, 2.0, 3.0);

        assert!(streak_transform(head, Vec3::X, 2.0, 0.0, EYE).is_none());
        assert!(streak_transform(head, Vec3::X, 2.0, -0.1, EYE).is_none());
        assert!(streak_transform(head, Vec3::X, 2.0, f32::NAN, EYE).is_none());
        assert!(streak_transform(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::X, 2.0, 0.1, EYE).is_none());
        assert!(streak_transform(head, Vec3::X, f32::INFINITY, 0.1, EYE).is_none());
        assert!(streak_transform(head, Vec3::X, 2.0, 0.1, Vec3::splat(f32::NAN)).is_none());
    }

    fn flash_style(size: f32, lifetime: Duration) -> FlashStyle {
        FlashStyle {
            size,
            material: 3,
            lifetime,
        }
    }

    fn mark_style(size: f32, lifetime: Duration, fade: Duration) -> MarkStyle {
        MarkStyle {
            size,
            material: 5,
            lifetime,
            fade,
        }
    }

    fn long_mark(size: f32) -> MarkStyle {
        mark_style(size, Duration::from_secs(10), Duration::from_secs(1))
    }

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn assert_finite(instance: &InstanceGpu) {
        assert!(
            instance.model.iter().flatten().all(|v| v.is_finite()),
            "non-finite model {:?}",
            instance.model
        );
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(2.0, 1.0, -3.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let full = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1, "drawn without being placed");
        assert!((x_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert!((y_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert_near(translation(&full[0]), at);
        assert_eq!(full[0].material, 3);
        assert_eq!(half.len(), 1);
        assert!((x_axis(&half[0]).length() - 0.2).abs() < EPS);
        assert!((y_axis(&half[0]).length() - 0.2).abs() < EPS);
        assert_near(translation(&half[0]), at);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0, "an expired flash is removed");
    }

    #[test]
    fn a_flash_faces_the_eye() {
        for eye in [EYE, Vec3::new(-20.0, 4.0, 7.0), Vec3::new(0.0, 30.0, 0.5)] {
            let mut rig = Rig::new();
            let at = Vec3::new(2.0, 1.0, -3.0);
            rig.effects.flash(at, 0.7, flash_style(0.4, ms(50)));

            let drawn = rig.frame(eye);

            assert_eq!(drawn.len(), 1);
            let x = x_axis(&drawn[0]);
            let y = y_axis(&drawn[0]);
            assert!(
                x.cross(y).dot(eye - at) > 0.0,
                "the star's front points away from {eye}"
            );
            assert!(x.dot(y).abs() < EPS, "the star is not sheared");
            assert!(x.normalize().dot(eye - at).abs() < EPS * (eye - at).length());
            assert!(
                x.cross(y).normalize().dot((eye - at).normalize()) > 1.0 - EPS,
                "the star squarely faces {eye}, not only about one axis"
            );
        }
    }

    #[test]
    fn a_flash_roll_turns_the_star_in_its_plane() {
        let at = Vec3::new(2.0, 1.0, -3.0);
        let spun = |roll: f32| {
            let mut rig = Rig::new();
            rig.effects.flash(at, roll, flash_style(0.4, ms(50)));
            rig.frame(EYE)
        };

        let flat = spun(0.0);
        let quarter = spun(std::f32::consts::FRAC_PI_2);

        assert_eq!(flat.len(), 1);
        assert_eq!(quarter.len(), 1);
        let before = x_axis(&flat[0]).normalize();
        let after = x_axis(&quarter[0]).normalize();
        assert!(before.dot(after).abs() < EPS, "a quarter turn");
        assert!((x_axis(&quarter[0]).length() - 0.4).abs() < EPS);
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(4.0, 2.0, 1.0);
        let normal = Vec3::new(0.0, 0.6, 0.8);
        let mut rig = Rig::new();
        rig.effects.mark(at, normal, 0.0, long_mark(0.2));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let instance = &drawn[0];
        assert_near(translation(instance), at + normal * MARK_OFFSET);
        assert!((x_axis(instance).length() - 0.2).abs() < EPS);
        assert!((y_axis(instance).length() - 0.2).abs() < EPS);
        assert!(x_axis(instance).dot(normal).abs() < EPS, "X is flat");
        assert!(y_axis(instance).dot(normal).abs() < EPS, "Y is flat");
        assert!(x_axis(instance).dot(y_axis(instance)).abs() < EPS);
        assert!(
            z_axis(instance).normalize().dot(normal) > 1.0 - EPS,
            "Z faces along the normal"
        );
        assert!(
            x_axis(instance)
                .cross(y_axis(instance))
                .normalize()
                .dot(normal)
                > 1.0 - EPS,
            "X x Y is along the normal: the basis is not mirrored"
        );
        assert!(
            (translation(instance) - at).dot(normal) > 0.0,
            "lifted off the surface, not sunk into it"
        );
        assert_eq!(instance.material, 5);
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let at = Vec3::new(4.0, 2.0, 1.0);
        let spun = |roll: f32| {
            let mut rig = Rig::new();
            rig.effects.mark(at, Vec3::Y, roll, long_mark(0.2));
            rig.frame(EYE)
        };

        let flat = spun(0.0);
        let quarter = spun(std::f32::consts::FRAC_PI_2);

        assert_eq!(flat.len(), 1);
        assert_eq!(quarter.len(), 1);
        let before = x_axis(&flat[0]).normalize();
        let after = x_axis(&quarter[0]).normalize();
        assert!(before.dot(after).abs() < EPS, "a quarter turn");
        assert_near(translation(&quarter[0]), translation(&flat[0]));
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        let at = Vec3::new(4.0, 2.0, 1.0);
        rig.effects.mark(at, Vec3::Y, 0.0, long_mark(0.2));

        rig.effects.advance(Duration::from_secs(9));
        let full = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1, "full size until the fade starts");
        assert!((x_axis(&full[0]).length() - 0.2).abs() < EPS);
        assert_eq!(half.len(), 1);
        assert!((x_axis(&half[0]).length() - 0.1).abs() < EPS);
        assert!((y_axis(&half[0]).length() - 0.1).abs() < EPS);
        assert_near(translation(&half[0]), translation(&full[0]));
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0, "an expired mark is removed");
    }

    #[test]
    fn a_mark_with_no_fade_holds_full_size_until_its_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(2), Duration::ZERO),
        );

        rig.effects.advance(ms(1999));
        let last = rig.frame(EYE);
        rig.effects.advance(ms(1));
        let gone = rig.frame(EYE);

        assert_eq!(last.len(), 1);
        assert!((x_axis(&last[0]).length() - 0.2).abs() < EPS);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32u8 {
            let at = Vec3::new(f32::from(i) * 10.0, 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, long_mark(0.2));
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::new(1000.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark(0.2));

        assert_eq!(rig.effects.live(), 32, "one in, one out");
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|i| translation(i).x.round())
            .collect();
        assert_eq!(xs.len(), 32);
        assert!(!xs.contains(&0.0), "the oldest mark is gone: {xs:?}");
        assert!(xs.contains(&10.0), "the next oldest stays");
        assert!(xs.contains(&1000.0), "the new mark is live");

        rig.effects
            .flash(Vec3::new(2000.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(50)));

        assert_eq!(rig.effects.live(), 32);
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|i| translation(i).x.round())
            .collect();
        assert!(!xs.contains(&10.0), "a flash evicts the next oldest too");
        assert!(xs.contains(&2000.0));
    }

    #[test]
    fn a_full_cap_never_evicts_a_streak_for_a_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        for i in 0..31u8 {
            let at = Vec3::new(f32::from(i) * 10.0 + 100.0, 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, long_mark(0.2));
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::new(1000.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark(0.2));

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(streak, Vec3::new(-50.0, 0.0, 0.0), Vec3::X);
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|i| translation(i).x.round())
            .collect();
        assert_eq!(xs.len(), 32);
        assert!(
            xs.contains(&-52.0),
            "the streak (tail at -52) is still live"
        );
        assert!(!xs.contains(&100.0), "the oldest mark went instead");
        assert!(xs.contains(&1000.0));
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects
            .mark(Vec3::new(1000.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark(0.2));
        rig.effects
            .flash(Vec3::new(2000.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(50)));

        assert_eq!(rig.effects.live(), 32, "refused, nothing evicted");
        for (i, handle) in handles.iter().enumerate() {
            let head = Vec3::new(f32::from(u8::try_from(i).expect("few")) * 10.0, 0.0, 0.0);
            rig.effects.place_streak(*handle, head, Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every streak still draws");
        assert!(
            drawn.iter().all(|i| translation(i).x < 500.0),
            "no mark or flash drew"
        );
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, long_mark(0.2));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, long_mark(0.2));
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn the_star_and_quad_meshes_upload_once_under_distinct_ids() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        let mut last = Vec::new();
        for frame in 0..3u8 {
            let at = Vec3::new(f32::from(frame), 0.0, 0.0);
            if frame == 0 {
                rig.effects.flash(at, 0.0, flash_style(0.4, ms(500)));
                rig.effects.mark(at, Vec3::Y, 0.0, long_mark(0.2));
            }
            rig.effects
                .place_streak(streak, at + Vec3::Y * 5.0, Vec3::X);
            last = rig.frame_with_meshes(EYE);
        }

        assert_eq!(
            rig.backend.registered.len(),
            3,
            "one kite, one star, one quad"
        );
        let mut vertex_counts: Vec<usize> = rig
            .backend
            .registered
            .iter()
            .map(|(positions, _)| positions.len())
            .collect();
        vertex_counts.sort_unstable();
        assert_eq!(vertex_counts, vec![4, 4, 8], "kite, quad, 8-vertex star");
        for (positions, indices) in &rig.backend.registered {
            assert!(!indices.is_empty());
            assert!(indices.iter().all(|i| (*i as usize) < positions.len()));
            assert_eq!(indices.len() % 3, 0);
        }
        assert_eq!(last.len(), 3, "streak, flash and mark all drew");
        let mesh_of = |material: u32| {
            last.iter()
                .find(|(_, instance)| instance.material == material)
                .expect("an instance with that material")
                .0
        };
        let streak_mesh = mesh_of(0);
        let flash_mesh = mesh_of(3);
        let mark_mesh = mesh_of(5);
        assert_ne!(streak_mesh, flash_mesh);
        assert_ne!(streak_mesh, mark_mesh);
        assert_ne!(flash_mesh, mark_mesh);
    }

    #[test]
    fn the_star_is_a_four_point_star_in_the_xy_plane() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(1.0, ms(50)));
        rig.frame(EYE);

        let star = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 8)
            .expect("an 8-vertex star was uploaded");

        assert!(!star.1.is_empty(), "the star has triangles");
        assert!(star.0.iter().all(|p| p[2] == 0.0), "flat in XY");
        for axis in 0..2 {
            let low = star.0.iter().map(|p| p[axis]).fold(f32::INFINITY, f32::min);
            let high = star
                .0
                .iter()
                .map(|p| p[axis])
                .fold(f32::NEG_INFINITY, f32::max);
            assert_eq!((low, high), (-0.5, 0.5), "tip to tip spans one unit");
        }
        for triangle in star.1.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(star.0[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn the_mark_mesh_is_a_unit_quad_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_mark(0.2));
        rig.frame(EYE);

        let quad = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 4)
            .expect("a 4-vertex quad was uploaded");

        assert!(!quad.1.is_empty(), "the quad has triangles");
        assert!(quad.0.iter().all(|p| p[2] == 0.0), "flat in XY");
        for axis in 0..2 {
            let low = quad.0.iter().map(|p| p[axis]).fold(f32::INFINITY, f32::min);
            let high = quad
                .0
                .iter()
                .map(|p| p[axis])
                .fold(f32::NEG_INFINITY, f32::max);
            assert_eq!((low, high), (-0.5, 0.5), "a unit square about the origin");
        }
        for triangle in quad.1.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(quad.0[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            let mut frames = Vec::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.3, flash_style(0.4, ms(50)));
            rig.effects.mark(
                Vec3::new(4.0, 5.0, 6.0),
                Vec3::new(0.0, 0.6, 0.8),
                1.1,
                long_mark(0.2),
            );
            for _ in 0..3 {
                frames.push(rig.frame(EYE));
                rig.effects.advance(ms(20));
            }
            frames
        };

        let first = run();
        let second = run();

        assert_eq!(first[0].len(), 2, "both effects drew");
        assert_eq!(first.len(), second.len());
        for (a, b) in first.iter().zip(&second) {
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b) {
                assert_eq!(x.model, y.model);
                assert_eq!(x.material, y.material);
            }
        }
    }

    #[test]
    fn a_fade_longer_than_the_lifetime_shrinks_over_the_whole_lifetime() {
        let mut rig = Rig::new();
        let long_fade = mark_style(0.2, Duration::from_secs(10), Duration::from_secs(20));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_fade);

        let start = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(5));
        let middle = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(5));
        let gone = rig.frame(EYE);

        assert_eq!(start.len(), 1);
        assert!((x_axis(&start[0]).length() - 0.2).abs() < EPS);
        assert_eq!(middle.len(), 1);
        assert!((x_axis(&middle[0]).length() - 0.1).abs() < EPS);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_at_the_eye_draws_finite_or_nothing_and_still_expires() {
        let mut rig = Rig::new();
        rig.effects.flash(EYE, 0.4, flash_style(0.4, ms(50)));

        let drawn = rig.frame(EYE);

        for instance in &drawn {
            assert_finite(instance);
        }
        rig.effects.advance(ms(50));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0, "it expires on schedule");
    }

    #[test]
    fn lowering_quality_keeps_marks_and_a_new_one_replaces_the_oldest() {
        let mut rig = Rig::new();
        for i in 0..40u8 {
            let at = Vec3::new(f32::from(i) * 10.0, 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, long_mark(0.2));
        }
        assert_eq!(rig.effects.live(), 40);

        rig.effects.set_quality(1);
        rig.effects
            .mark(Vec3::new(1000.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark(0.2));

        assert_eq!(rig.effects.live(), 40, "does not grow");
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|i| translation(i).x.round())
            .collect();
        assert!(!xs.contains(&0.0), "the oldest was dropped");
        assert!(xs.contains(&1000.0));
    }

    #[test]
    fn invalid_flashes_and_marks_are_refused() {
        let mut rig = Rig::new();
        let flash = flash_style(0.4, ms(50));
        let mark = long_mark(0.2);

        rig.effects.flash(Vec3::new(f32::NAN, 0.0, 0.0), 0.0, flash);
        rig.effects.flash(Vec3::INFINITY, 0.0, flash);
        rig.effects.flash(Vec3::ZERO, f32::NAN, flash);
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.0, ms(50)));
        rig.effects
            .flash(Vec3::ZERO, 0.0, flash_style(-1.0, ms(50)));
        rig.effects
            .flash(Vec3::ZERO, 0.0, flash_style(f32::NAN, ms(50)));
        rig.effects
            .flash(Vec3::ZERO, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects.mark(Vec3::ZERO, Vec3::ZERO, 0.0, mark);
        rig.effects
            .mark(Vec3::ZERO, Vec3::new(f32::NAN, 1.0, 0.0), 0.0, mark);
        rig.effects.mark(Vec3::NAN, Vec3::Y, 0.0, mark);
        rig.effects.mark(Vec3::ZERO, Vec3::Y, f32::NAN, mark);
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_mark(0.0));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_mark(-0.2));
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn the_oldest_by_spawn_order_is_dropped_not_the_nearest_to_expiry() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_mark(0.2));
        rig.effects.set_quality(1);
        rig.effects.flash(Vec3::NAN, 0.0, flash_style(0.4, ms(50)));
        let long_lived = mark_style(0.2, Duration::from_secs(100), Duration::from_secs(1));
        let short_lived = mark_style(0.2, Duration::from_secs(5), Duration::from_secs(1));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_lived);
        rig.effects
            .mark(Vec3::new(10.0, 0.0, 0.0), Vec3::Y, 0.0, short_lived);
        for i in 0..30u8 {
            let at = Vec3::new(f32::from(i) * 10.0 + 100.0, 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, long_lived);
        }
        assert_eq!(rig.effects.live(), 32);
        rig.effects.advance(Duration::from_secs(1));

        rig.effects
            .mark(Vec3::new(1000.0, 0.0, 0.0), Vec3::Y, 0.0, long_lived);

        assert_eq!(rig.effects.live(), 32);
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|i| translation(i).x.round())
            .collect();
        assert!(!xs.contains(&0.0), "the first spawned went");
        assert!(xs.contains(&10.0), "the shorter-lived, later one stays");
        assert!(xs.contains(&1000.0));
    }

    #[test]
    fn the_effect_meshes_take_the_first_three_reserved_ids() {
        let ids = [EffectMesh::Kite, EffectMesh::Star, EffectMesh::Quad].map(|m| m.id().0);

        assert_eq!(
            ids,
            [
                EFFECT_MESH_IDS_FROM,
                EFFECT_MESH_IDS_FROM + 1,
                EFFECT_MESH_IDS_FROM + 2
            ]
        );
    }

    fn unit_normal() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::NEG_X),
            Just(Vec3::Y),
            Just(Vec3::NEG_Y),
            Just(Vec3::Z),
            Just(Vec3::NEG_Z),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                .prop_filter_map("a non-zero direction", |(x, y, z)| {
                    Vec3::new(x, y, z).try_normalize()
                }),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in unit_normal(),
            roll in -7.0f32..7.0,
            size in 0.01f32..2.0,
        ) {
            let mut rig = Rig::new();
            rig.effects.mark(Vec3::new(1.0, 2.0, 3.0), normal, roll, long_mark(size));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            assert_finite(&drawn[0]);
            let x = x_axis(&drawn[0]);
            let y = y_axis(&drawn[0]);
            prop_assert!((x.length() - size).abs() < 1e-3);
            prop_assert!((y.length() - size).abs() < 1e-3);
            prop_assert!(x.dot(normal).abs() < 1e-3 * size.max(1.0));
            prop_assert!(y.dot(normal).abs() < 1e-3 * size.max(1.0));
            prop_assert!(x.dot(y).abs() < 1e-3 * size * size.max(1.0));
            prop_assert!(z_axis(&drawn[0]).normalize().dot(normal) > 0.999);
            prop_assert!(
                x.cross(y).normalize().dot(normal) > 1.0 - 1e-3,
                "X x Y is along the normal: the basis is not mirrored"
            );
        }
    }

    #[derive(Debug, Clone)]
    enum Op {
        Begin,
        End(usize),
        Advance(u64),
        SetQuality(u32),
    }

    fn ops() -> impl Strategy<Value = Vec<Op>> {
        prop::collection::vec(
            prop_oneof![
                4 => Just(Op::Begin),
                2 => (0usize..64).prop_map(Op::End),
                2 => (0u64..200).prop_map(Op::Advance),
                1 => (0u32..6).prop_map(Op::SetQuality),
            ],
            0..80,
        )
    }

    proptest! {
        #[test]
        fn handles_are_never_reused(ops in ops()) {
            let mut effects = Effects::default();
            effects.set_quality(4);
            let mut issued: Vec<EffectHandle> = Vec::new();
            let mut live_handles: Vec<EffectHandle> = Vec::new();

            for op in ops {
                match op {
                    Op::Begin => {
                        let before = effects.live();
                        let handle = effects.begin_streak(StreakStyle {
                            fade: ms(50),
                            max_age: ms(300),
                            ..style(2.0, 0.1)
                        });
                        prop_assert!(!issued.contains(&handle), "{handle:?} issued twice");
                        if effects.live() > before {
                            live_handles.push(handle);
                        }
                        issued.push(handle);
                    }
                    Op::End(index) => {
                        if let Some(handle) = live_handles.get(index % live_handles.len().max(1)) {
                            effects.end(*handle);
                        }
                    }
                    Op::Advance(millis) => effects.advance(ms(millis)),
                    Op::SetQuality(quality) => effects.set_quality(quality),
                }
            }
        }
    }
}
