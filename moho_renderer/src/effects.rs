//! Engine-drawn effects: a game starts a streak by handle, places it every frame and
//! ends it, or spawns a flash or an impact mark and forgets it; the engine owns their
//! life, fade, cap and unshadowed draw.

use crate::WorldMeshes;
use glam::{Affine3A, Vec3};
use moho_render_api::{WorldMesh, WorldMeshId};
use std::collections::BTreeMap;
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

/// A camera-facing star that shrinks linearly to nothing over `lifetime`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    /// The star's radius, from its centre to a tip (a mark's `size` is its full side).
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

/// A flat square on a surface: full size until `lifetime - fade`, then shrinking to
/// nothing at `lifetime`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    /// The square's full side (a flash's `size` is its radius from centre to tip).
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

/// How far a mark is lifted off its surface along the normal.
pub const MARK_OFFSET: f32 = 0.01;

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

#[derive(Debug)]
struct Flash {
    style: FlashStyle,
    at: Vec3,
    roll: f32,
    age: Duration,
}

impl Flash {
    fn scale(&self) -> f32 {
        (1.0 - self.age.as_secs_f32() / self.style.lifetime.as_secs_f32()).clamp(0.0, 1.0)
    }
}

#[derive(Debug)]
struct Mark {
    style: MarkStyle,
    at: Vec3,
    /// Unit surface normal.
    normal: Vec3,
    roll: f32,
    age: Duration,
}

impl Mark {
    fn scale(&self) -> f32 {
        let fade = self.style.fade.min(self.style.lifetime);
        if fade.is_zero() {
            return 1.0;
        }
        let remaining = self.style.lifetime.saturating_sub(self.age);
        (remaining.as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0)
    }
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

impl Effect {
    fn is_fixed_lifetime(&self) -> bool {
        matches!(self, Self::Flash(_) | Self::Mark(_))
    }

    fn age(&mut self, dt: Duration) {
        match self {
            Self::Streak(streak) => {
                streak.age += dt;
                if streak.age >= streak.style.max_age {
                    streak.ended_at.get_or_insert(streak.style.max_age);
                }
            }
            Self::Flash(flash) => flash.age += dt,
            Self::Mark(mark) => mark.age += dt,
        }
    }

    fn expired(&self) -> bool {
        match self {
            Self::Streak(streak) => streak.finished_fading(),
            Self::Flash(flash) => flash.age >= flash.style.lifetime,
            Self::Mark(mark) => mark.age >= mark.style.lifetime,
        }
    }
}

/// Which built-in mesh an effect draws; the discriminant is its offset from
/// `EFFECT_MESH_IDS_FROM`.
#[derive(Debug, Clone, Copy)]
enum EffectMesh {
    Streak = 0,
    Flash = 1,
    Mark = 2,
}

impl EffectMesh {
    fn id(self) -> WorldMeshId {
        WorldMeshId(EFFECT_MESH_IDS_FROM + self as u64)
    }

    fn build(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Flash => star_mesh(),
            Self::Mark => quad_mesh(),
        }
    }
}

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    mesh_uploaded: [bool; 3],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; 3],
        }
    }
}

impl Effects {
    /// Start a streak. At the quality's cap the handle is inert: never stored, so placing
    /// or ending it does nothing.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        if self.store.len() < self.cap {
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

    /// Spawn a camera-facing flash at `at`, turned by `roll` radians about the view axis.
    /// It draws every frame until its lifetime ends. Refused for a zero lifetime, a size
    /// that is not positive and finite, or a non-finite `at` or `roll`; at the cap it
    /// replaces the oldest flash or mark, and is refused when only streaks are live.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if spawnable(at, roll, style.size, style.lifetime) {
            self.spawn_fixed(Effect::Flash(Flash {
                style,
                at,
                roll,
                age: Duration::ZERO,
            }));
        }
    }

    /// Spawn a mark lying on a surface at `at` with the given `normal`, turned by `roll`
    /// radians about it. It draws every frame until its lifetime ends. Refused like a
    /// flash, and also for a zero or non-finite `normal`.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let valid = spawnable(at, roll, style.size, style.lifetime);
        if let (true, Some(normal)) = (valid, normal.try_normalize()) {
            self.spawn_fixed(Effect::Mark(Mark {
                style,
                at,
                normal,
                roll,
                age: Duration::ZERO,
            }));
        }
    }

    /// Store a fixed-lifetime effect, first dropping the oldest one if the cap is reached.
    fn spawn_fixed(&mut self, effect: Effect) {
        if self.store.len() >= self.cap {
            let Some(oldest) = self
                .store
                .iter()
                .find(|(_, e)| e.is_fixed_lifetime())
                .map(|(handle, _)| *handle)
            else {
                return;
            };
            self.store.remove(&oldest);
        }
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        self.store.insert(handle, effect);
    }

    /// Place the streak's head for this frame. A zero-length heading keeps the last one;
    /// a stale or unknown handle is ignored.
    pub fn place_streak(&mut self, handle: EffectHandle, head: Vec3, heading: Vec3) {
        let Some(Effect::Streak(streak)) = self.store.get_mut(&handle) else {
            return;
        };
        streak.head = head;
        streak.heading = heading.try_normalize().or(streak.heading);
        streak.placed_this_frame = true;
    }

    /// Start the fade; the streak then draws at its last placement until it is gone.
    pub fn end(&mut self, handle: EffectHandle) {
        if let Some(Effect::Streak(streak)) = self.store.get_mut(&handle) {
            streak.ended_at.get_or_insert(streak.age);
        }
    }

    /// Age every effect by the frame time, start the fade of any streak past its
    /// `max_age` and drop the finished and expired ones.
    pub fn advance(&mut self, dt: Duration) {
        self.store.retain(|_, effect| {
            effect.age(dt);
            !effect.expired()
        });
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

    /// Place every streak placed this frame or fading, and every live flash and mark,
    /// unshadowed. Streaks and flashes face `eye`; marks lie on their surface and ignore it.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let drawn = match effect {
                Effect::Streak(streak) => streak_draw(streak, eye),
                Effect::Flash(flash) => {
                    let size = flash.style.size * flash.scale();
                    flash_transform(flash.at, flash.roll, size, eye)
                        .map(|t| (EffectMesh::Flash, t, flash.style.material))
                }
                Effect::Mark(mark) => {
                    let size = mark.style.size * mark.scale();
                    let transform = mark_transform(mark.at, mark.normal, mark.roll, size);
                    Some((EffectMesh::Mark, transform, mark.style.material))
                }
            };
            if let Some((mesh, transform, material)) = drawn {
                if !std::mem::replace(&mut self.mesh_uploaded[mesh as usize], true) {
                    meshes.upsert_movable(mesh.id(), mesh.build());
                }
                meshes.place_unshadowed(mesh.id(), transform, material);
            }
        }
    }
}

/// Whether a flash or mark can exist: a finite position and roll, a finite positive size
/// and a non-zero lifetime.
fn spawnable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// The streak's transform if it is placed this frame or fading and has a heading.
fn streak_draw(streak: &mut Streak, eye: Vec3) -> Option<(EffectMesh, Affine3A, u32)> {
    let placed = std::mem::take(&mut streak.placed_this_frame);
    if !placed && streak.ended_at.is_none() {
        return None;
    }
    let heading = streak.heading?;
    let width = streak.style.width * streak.width_scale();
    streak_transform(streak.head, heading, streak.style.length, width, eye)
        .map(|t| (EffectMesh::Streak, t, streak.style.material))
}

/// A mesh in the XY plane facing +Z with neutral lighting channels.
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
    .expect("every channel has one entry per vertex and the indices are in range")
}

/// A four-point star of radius 1 centred on the origin, counter-clockwise seen from +Z.
fn star_mesh() -> WorldMesh {
    flat_mesh(
        vec![
            [1.0, 0.0, 0.0],
            [0.25, 0.25, 0.0],
            [0.0, 1.0, 0.0],
            [-0.25, 0.25, 0.0],
            [-1.0, 0.0, 0.0],
            [-0.25, -0.25, 0.0],
            [0.0, -1.0, 0.0],
            [0.25, -0.25, 0.0],
        ],
        vec![7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, 1, 3, 5, 1, 5, 7],
    )
}

/// A unit square centred on the origin, counter-clockwise seen from +Z.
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

/// `normal` with its in-plane axes turned by `roll`: `(x, y)` with `x` cross `y` = `normal`.
fn rolled_axes(normal: Vec3, roll: f32) -> (Vec3, Vec3) {
    let x0 = normal.any_orthonormal_vector();
    let y0 = normal.cross(x0);
    let (sin, cos) = roll.sin_cos();
    let x = x0 * cos + y0 * sin;
    (x, normal.cross(x))
}

/// A star of radius `size` at `at`, turned by `roll`, whose front faces `eye`.
fn flash_transform(at: Vec3, roll: f32, size: f32, eye: Vec3) -> Option<Affine3A> {
    let facing = (eye - at).try_normalize()?;
    let (x, y) = rolled_axes(facing, roll);
    Some(Affine3A::from_cols(
        (x * size).into(),
        (y * size).into(),
        facing.into(),
        at.into(),
    ))
}

/// A square `size` across lying on the surface through `at` with unit `normal`, lifted
/// off it by `MARK_OFFSET`.
fn mark_transform(at: Vec3, normal: Vec3, roll: f32, size: f32) -> Affine3A {
    let (x, y) = rolled_axes(normal, roll);
    Affine3A::from_cols(
        (x * size).into(),
        (y * size).into(),
        normal.into(),
        (at + normal * MARK_OFFSET).into(),
    )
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

    fn flash_style(size: f32, lifetime: Duration) -> FlashStyle {
        FlashStyle {
            size,
            material: 0,
            lifetime,
        }
    }

    fn mark_style(size: f32, lifetime: Duration, fade: Duration) -> MarkStyle {
        MarkStyle {
            size,
            material: 0,
            lifetime,
            fade,
        }
    }

    fn column(instance: &InstanceGpu, index: usize) -> Vec3 {
        let [x, y, z, _] = instance.model[index];
        Vec3::new(x, y, z)
    }

    /// Where the registered mesh's vertices land under the instance's transform.
    fn world_points(instance: &InstanceGpu, positions: &[[f32; 3]]) -> Vec<Vec3> {
        let model = glam::Mat4::from_cols_array_2d(&instance.model);
        positions
            .iter()
            .map(|p| model.transform_point3(Vec3::from(*p)))
            .collect()
    }

    fn centroid(points: &[Vec3]) -> Vec3 {
        points.iter().copied().sum::<Vec3>() / points.len() as f32
    }

    fn materials(drawn: &[InstanceGpu]) -> Vec<u32> {
        let mut found: Vec<u32> = drawn.iter().map(|i| i.material).collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::new(3.0, 1.0, -2.0), 0.0, flash_style(0.4, ms(50)));

        let full = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1, "drawn without a place call");
        assert!((column(&full[0], 0).length() - 0.4).abs() < EPS);
        assert!((column(&full[0], 1).length() - 0.4).abs() < EPS);
        assert_eq!(half.len(), 1, "drawn again the next frame");
        assert!((column(&half[0], 0).length() - 0.2).abs() < EPS);
        assert!((column(&half[0], 1).length() - 0.2).abs() < EPS);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
        let (positions, _) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8, "a four-point star has eight vertices");
        assert!(positions.iter().all(|p| p[2] == 0.0), "in the XY plane");
        assert_near(
            centroid(&world_points(&full[0], positions)),
            Vec3::new(3.0, 1.0, -2.0),
        );
    }

    proptest! {
        #[test]
        fn a_flash_faces_the_eye(
            eye in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
            roll in -7.0f32..7.0,
        ) {
            let at = Vec3::new(3.0, 1.0, -2.0);
            let eye = Vec3::new(eye.0, eye.1, eye.2);
            prop_assume!((eye - at).length() > 1.0);
            let mut rig = Rig::new();
            rig.effects.flash(at, roll, flash_style(0.4, ms(50)));

            let drawn = rig.frame(eye);

            prop_assert_eq!(drawn.len(), 1);
            let (x, y) = (column(&drawn[0], 0), column(&drawn[0], 1));
            let view = (eye - at).normalize();
            prop_assert!(x.cross(y).dot(view) > 0.0, "front face toward the eye");
            prop_assert!(x.dot(view).abs() < 1e-3, "X is across the view");
            prop_assert!(y.dot(view).abs() < 1e-3, "Y is across the view");
            prop_assert!(x.dot(y).abs() < 1e-3, "an undistorted star");
            let (positions, indices) = &rig.backend.registered[0];
            let points = world_points(&drawn[0], positions);
            for triangle in indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|i| points[triangle[i] as usize]);
                prop_assert!(
                    (b - a).cross(c - a).dot(eye - a) > 0.0,
                    "triangle {:?} is counter-clockwise seen from the eye",
                    triangle
                );
            }
        }
    }

    #[test]
    fn a_flash_roll_turns_it_about_the_view_axis() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));
        rig.effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, ms(50)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 2);
        let (a, b) = (column(&drawn[0], 0), column(&drawn[1], 0));
        assert!(a.dot(b).abs() < EPS, "a quarter turn is perpendicular");
        assert!((a.length() - b.length()).abs() < EPS);
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(4.0, 2.0, 1.0);
        let normal = Vec3::new(1.0, 2.0, 2.0).normalize();
        let mut rig = Rig::new();
        rig.effects.mark(
            at,
            normal,
            0.7,
            mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 4, "a quad");
        assert_eq!(indices.len(), 6, "two triangles");
        let points = world_points(&drawn[0], positions);
        let centre = at + normal * MARK_OFFSET;
        assert_near(centroid(&points), centre);
        for p in &points {
            assert!((*p - centre).dot(normal).abs() < EPS, "flat on the plane");
        }
        let widest = points
            .iter()
            .flat_map(|a| points.iter().map(move |b| (*a - *b).length()))
            .fold(0.0, f32::max);
        assert!(
            (widest - 0.2 * 2.0_f32.sqrt()).abs() < EPS,
            "0.2 across, diagonal {widest}"
        );
        assert_near(column(&drawn[0], 2).normalize(), normal);
        let (right, up) = (column(&drawn[0], 0), column(&drawn[0], 1));
        assert!(right.dot(normal).abs() < EPS);
        assert!(up.dot(normal).abs() < EPS);
        assert!(
            right.cross(up).dot(normal) > 0.0,
            "front face along the normal"
        );
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let normal = Vec3::new(1.0, 2.0, 2.0).normalize();
        let mut rig = Rig::new();
        let style = mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1));
        rig.effects.mark(Vec3::ZERO, normal, 0.0, style);
        rig.effects
            .mark(Vec3::ZERO, normal, std::f32::consts::FRAC_PI_2, style);

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 2);
        let (a, b) = (column(&drawn[0], 0), column(&drawn[1], 0));
        assert!(a.dot(b).abs() < EPS, "a quarter turn is perpendicular");
        assert!((a.length() - b.length()).abs() < EPS);
        assert!(a.length() > 0.0);
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
        );

        let early = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(9));
        let held = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        for (label, drawn, size) in [
            ("early", &early, 0.2),
            ("9 s", &held, 0.2),
            ("9.5 s", &half, 0.1),
        ] {
            assert_eq!(drawn.len(), 1, "{label}");
            assert!(
                (column(&drawn[0], 0).length() - size).abs() < EPS,
                "{label}"
            );
            assert!(
                (column(&drawn[0], 1).length() - size).abs() < EPS,
                "{label}"
            );
        }
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_zero_lifetime_or_fade_never_produces_nan() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects.mark(
            Vec3::Y,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::ZERO),
        );

        rig.effects.advance(Duration::ZERO);
        let drawn = rig.frame(EYE);

        assert_eq!(
            drawn.len(),
            1,
            "only the zero-fade mark draws; the zero-lifetime flash is gone at once"
        );
        assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
        assert!((column(&drawn[0], 0).length() - 0.2).abs() < EPS);
        assert_eq!(rig.effects.live(), 1, "the zero-lifetime flash is not live");
    }

    #[test]
    fn a_zero_fade_mark_holds_full_size_until_its_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::ZERO),
        );

        rig.effects.advance(ms(900));
        let held = rig.frame(EYE);
        rig.effects.advance(ms(100));
        let gone = rig.frame(EYE);

        assert_eq!(held.len(), 1);
        assert!((column(&held[0], 0).length() - 0.2).abs() < EPS);
        assert!(gone.is_empty());
    }

    #[test]
    fn effect_meshes_upload_once_each_and_draw_as_separate_meshes() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(500)));
        rig.effects.mark(
            Vec3::Z,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(5), ms(500)),
        );

        for _ in 0..3 {
            rig.effects.place_streak(streak, Vec3::X * 5.0, Vec3::X);
            rig.effects.draw(&mut rig.meshes, EYE);
            rig.meshes.flush(&mut rig.backend);
            let handles: std::collections::BTreeSet<u32> =
                rig.meshes.unshadowed_draws().map(|(h, _)| h).collect();
            assert_eq!(handles.len(), 3, "three distinct meshes");
            rig.meshes.clear_placements();
            rig.effects.advance(ms(10));
        }

        let mut sizes: Vec<usize> = rig.backend.registered.iter().map(|m| m.0.len()).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, vec![4, 4, 8], "kite, quad and star, once each");
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let long = Duration::from_secs(10);
        let mut first = flash_style(0.4, long);
        first.material = 0;
        rig.effects.flash(Vec3::ZERO, 0.0, first);
        for material in 1..32 {
            let mut m = mark_style(0.2, long, ms(500));
            m.material = material;
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, m);
        }
        assert_eq!(rig.effects.live(), 32);

        let mut newest = mark_style(0.2, long, ms(500));
        newest.material = 32;
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, newest);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(materials(&drawn), (1..=32).collect::<Vec<u32>>());
    }

    #[test]
    fn a_full_cap_drops_the_oldest_flash_or_mark_for_a_new_flash_too() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let long = Duration::from_secs(10);
        for material in 0..32 {
            let mut m = mark_style(0.2, long, ms(500));
            m.material = material;
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, m);
        }

        let mut newest = flash_style(0.4, long);
        newest.material = 32;
        rig.effects.flash(Vec3::X, 0.0, newest);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(materials(&drawn), (1..=32).collect::<Vec<u32>>());
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        let mut refused = mark_style(0.2, Duration::from_secs(10), ms(500));
        refused.material = 99;
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, refused);
        let mut flash = flash_style(0.4, ms(500));
        flash.material = 98;
        rig.effects.flash(Vec3::X, 0.0, flash);
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32, "every streak still draws");
        assert!(drawn.iter().all(|i| i.material == 0), "no mark or flash");
    }

    #[test]
    fn a_full_cap_of_streaks_and_one_mark_replaces_the_mark_not_a_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..31)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        let mut old = mark_style(0.2, Duration::from_secs(10), ms(500));
        old.material = 50;
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, old);

        let mut new = mark_style(0.2, Duration::from_secs(10), ms(500));
        new.material = 51;
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, new);
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let found = materials(&drawn);
        assert_eq!(found.len(), 32);
        assert_eq!(found.iter().filter(|m| **m == 51).count(), 1);
        assert_eq!(found.iter().filter(|m| **m == 50).count(), 0);
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(500)));
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(5), ms(500)),
        );

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.3, flash_style(0.4, ms(50)));
            rig.effects.mark(
                Vec3::new(4.0, 0.0, 1.0),
                Vec3::Y,
                1.1,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );
            let mut frames = Vec::new();
            for _ in 0..4 {
                frames.push(format!("{:?}", rig.frame(EYE)));
                rig.effects.advance(ms(20));
            }
            frames
        };

        let (a, b) = (run(), run());

        assert_eq!(a, b);
        assert!(a[0].contains("model"), "something was drawn");
        assert_ne!(a[0], a[3], "and it changed as the flash shrank");
    }

    #[test]
    fn effect_meshes_take_consecutive_ids_from_the_reserved_base() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(StreakStyle::new(2.0, 0.1, 10));
        rig.effects.place_streak(streak, Vec3::X * 5.0, Vec3::X);
        let mut flash = flash_style(0.4, ms(500));
        flash.material = 11;
        rig.effects.flash(Vec3::X, 0.0, flash);
        let mut mark = mark_style(0.2, Duration::from_secs(5), ms(500));
        mark.material = 12;
        rig.effects.mark(Vec3::Z, Vec3::Y, 0.0, mark);

        rig.effects.draw(&mut rig.meshes, EYE);
        rig.meshes.flush(&mut rig.backend);
        let by_material: std::collections::BTreeMap<u32, u32> = rig
            .meshes
            .unshadowed_draws()
            .map(|(handle, instance)| (instance.material, handle))
            .collect();

        let sizes: Vec<usize> = rig.backend.registered.iter().map(|m| m.0.len()).collect();
        assert_eq!(sizes, vec![4, 8, 4], "streak, flash, mark in id order");
        assert_eq!(by_material[&10], 1, "streak is the base id");
        assert_eq!(by_material[&11], 2, "flash is base + 1");
        assert_eq!(by_material[&12], 3, "mark is base + 2");
    }

    #[test]
    fn invalid_flash_and_mark_inputs_are_refused() {
        let long = Duration::from_secs(5);
        let bad_points = [
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
            Vec3::new(0.0, 0.0, f32::NEG_INFINITY),
        ];
        let bad_floats = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        let bad_sizes = [f32::INFINITY, -0.4];
        let mut rig = Rig::new();

        for at in bad_points {
            rig.effects.flash(at, 0.0, flash_style(0.4, long));
            rig.effects
                .mark(at, Vec3::Y, 0.0, mark_style(0.2, long, ms(500)));
        }
        for roll in bad_floats {
            rig.effects.flash(Vec3::X, roll, flash_style(0.4, long));
            rig.effects
                .mark(Vec3::X, Vec3::Y, roll, mark_style(0.2, long, ms(500)));
        }
        for size in bad_sizes {
            rig.effects.flash(Vec3::X, 0.0, flash_style(size, long));
            rig.effects
                .mark(Vec3::X, Vec3::Y, 0.0, mark_style(size, long, ms(500)));
        }
        for normal in [
            Vec3::new(f32::NAN, 1.0, 0.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ] {
            rig.effects
                .mark(Vec3::X, normal, 0.0, mark_style(0.2, long, ms(500)));
        }

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_thirty_third_mark_drops_the_oldest_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let long = Duration::from_secs(10);
        for material in 0..32 {
            let mut m = mark_style(0.2, long, ms(500));
            m.material = material;
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, m);
        }

        let mut newest = mark_style(0.2, long, ms(500));
        newest.material = 32;
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, newest);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let found = materials(&drawn);
        assert!(!found.contains(&0), "the oldest mark is dropped");
        assert!(found.contains(&32), "the new mark draws");
        assert_eq!(found.len(), 32);
    }

    #[test]
    fn a_zero_size_flash_or_mark_is_refused() {
        let mut rig = Rig::new();

        rig.effects.flash(Vec3::X, 0.0, flash_style(0.0, ms(500)));
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.0, Duration::from_secs(5), ms(500)),
        );

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_mark_rolls_counter_clockwise_about_its_normal() {
        let normal = Vec3::new(1.0, 2.0, 2.0).normalize();
        let mut rig = Rig::new();
        let style = mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1));
        rig.effects.mark(Vec3::ZERO, normal, 0.0, style);
        rig.effects
            .mark(Vec3::ZERO, normal, std::f32::consts::FRAC_PI_2, style);

        let drawn = rig.frame(EYE);

        let (start, turned) = (column(&drawn[0], 0), column(&drawn[1], 0));
        assert_near(turned.normalize(), normal.cross(start.normalize()));
    }

    #[test]
    fn a_flash_rolls_counter_clockwise_about_its_facing() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let facing = (EYE - at).normalize();
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(500)));
        rig.effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, ms(500)));

        let drawn = rig.frame(EYE);

        let (start, turned) = (column(&drawn[0], 0), column(&drawn[1], 0));
        assert_near(turned.normalize(), facing.cross(start.normalize()));
    }

    #[test]
    fn refused_spawns_at_a_full_cap_evict_nothing() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let long = Duration::from_secs(10);
        for material in 0..32 {
            let mut m = mark_style(0.2, long, ms(500));
            m.material = material;
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, m);
        }

        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects
            .flash(Vec3::X, 0.0, flash_style(f32::NAN, ms(50)));
        rig.effects
            .mark(Vec3::X, Vec3::ZERO, 0.0, mark_style(0.2, long, ms(500)));
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(materials(&drawn), (0..32).collect::<Vec<u32>>());
    }

    #[test]
    fn a_fade_longer_than_the_lifetime_shrinks_over_the_whole_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(2), Duration::from_secs(5)),
        );

        let start = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(1));
        let middle = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(1));
        let end = rig.frame(EYE);

        for (label, drawn, size) in [("0 s", &start, 0.2), ("1 s", &middle, 0.1)] {
            assert_eq!(drawn.len(), 1, "{label}");
            assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
            assert!(
                (column(&drawn[0], 0).length() - size).abs() < EPS,
                "{label}"
            );
        }
        assert!(end.is_empty());
    }

    #[test]
    fn lowering_quality_then_flashing_drops_exactly_the_oldest() {
        let mut rig = Rig::new();
        let long = Duration::from_secs(10);
        for material in 0..40 {
            let mut m = mark_style(0.2, long, ms(500));
            m.material = material;
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, m);
        }
        rig.effects.set_quality(1);

        let mut newest = flash_style(0.4, long);
        newest.material = 99;
        rig.effects.flash(Vec3::X, 0.0, newest);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 40);
        let mut expected: Vec<u32> = (1..40).collect();
        expected.push(99);
        assert_eq!(materials(&drawn), expected);
    }

    #[test]
    fn a_flash_with_the_eye_on_it_draws_nothing_then_draws_when_the_eye_moves() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(500)));

        let blind = rig.frame(at);
        let seen = rig.frame(EYE);

        assert!(blind.is_empty());
        assert_eq!(rig.effects.live(), 1);
        assert_eq!(seen.len(), 1);
        assert!(seen[0].model.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn the_star_survives_a_quality_clear_and_uploads_once() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(500)));
        assert_eq!(rig.frame(EYE).len(), 1);

        rig.effects.set_quality(0);
        rig.effects.set_quality(3);
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(500)));
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_eq!(rig.backend.registered.len(), 1, "uploaded once overall");
        assert_eq!(rig.backend.registered[0].0.len(), 8);
    }

    fn unit_normal() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::Y),
            Just(Vec3::Z),
            Just(-Vec3::X),
            Just(-Vec3::Y),
            Just(-Vec3::Z),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                .prop_filter_map("a direction", |(x, y, z)| Vec3::new(x, y, z)
                    .try_normalize()),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in unit_normal(),
            roll in -7.0f32..7.0,
            at in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
        ) {
            let at = Vec3::new(at.0, at.1, at.2);
            let mut rig = Rig::new();
            rig.effects.mark(
                at,
                normal,
                roll,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let model = &drawn[0].model;
            prop_assert!(model.iter().flatten().all(|v| v.is_finite()));
            let (x, y, z) = (column(&drawn[0], 0), column(&drawn[0], 1), column(&drawn[0], 2));
            prop_assert!((x.length() - 0.2).abs() < 1e-3);
            prop_assert!((y.length() - 0.2).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3, "X and Y are perpendicular");
            prop_assert!(x.dot(normal).abs() < 1e-3);
            prop_assert!(y.dot(normal).abs() < 1e-3);
            prop_assert!((z.normalize() - normal).length() < 1e-3);
            prop_assert!(x.cross(y).dot(normal) > 0.0, "front face along the normal");
        }
    }
}
