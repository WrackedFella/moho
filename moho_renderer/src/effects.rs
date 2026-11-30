//! Engine-drawn effects, placed by handle: a game starts one, places it every frame and
//! ends it; the engine owns its life, fade, cap and unshadowed draw.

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

/// How far a mark floats off its surface along the normal, so it does not z-fight.
pub const MARK_OFFSET: f32 = 0.01;

/// Live-effect cap per effects quality, indexed like `QUALITY_NAMES`.
const CAPS: [usize; 5] = [0, 32, 64, 128, 256];

/// The highest quality level, ultra; higher values clamp to it.
const MAX_QUALITY: u32 = 4;

/// Quality used until a game sets one; matches the default `effects_quality` pref.
const DEFAULT_QUALITY: usize = 3;

/// A streak the game places each frame, then ends to fade out.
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

    /// Whether the fade after `end` has run its course.
    fn finished_fading(&self) -> bool {
        self.ended_at
            .is_some_and(|ended_at| self.age.saturating_sub(ended_at) >= self.style.fade)
    }
}

/// A camera-facing star that shrinks to nothing over its lifetime.
#[derive(Debug)]
struct Flash {
    style: FlashStyle,
    at: Vec3,
    roll: f32,
    age: Duration,
}

impl Flash {
    /// The size factor: 1 at spawn, falling linearly to 0 at the lifetime.
    fn scale(&self) -> f32 {
        (1.0 - self.age.as_secs_f32() / self.style.lifetime.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// A flat square on a surface: full size, then shrinking out over its fade.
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
    /// The size factor: 1 until `lifetime - fade`, then falling linearly to 0 at `lifetime`.
    /// A fade longer than the lifetime counts as the whole lifetime.
    fn scale(&self) -> f32 {
        let fade = self.style.fade.min(self.style.lifetime);
        if fade.is_zero() {
            return 1.0;
        }
        let fade_starts = self.style.lifetime.saturating_sub(fade);
        let into_fade = self.age.saturating_sub(fade_starts);
        (1.0 - into_fade.as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// One stored effect; the kinds share a handle counter, cap and clock.
#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

/// Whether a spawn's position, roll, size and lifetime can be drawn at all: finite, a
/// positive size and a non-zero lifetime.
fn spawnable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// An effect kind's built-in mesh; the discriminant is its offset from
/// `EFFECT_MESH_IDS_FROM` and its index in `Effects::mesh_uploaded`.
#[derive(Debug, Clone, Copy)]
enum Slot {
    Streak = 0,
    Flash = 1,
    Mark = 2,
}

/// The number of `Slot` variants.
const SLOTS: usize = 3;

impl Slot {
    fn id(self) -> WorldMeshId {
        WorldMeshId(EFFECT_MESH_IDS_FROM + self as u64)
    }

    fn mesh(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Flash => flash_mesh(),
            Self::Mark => mark_mesh(),
        }
    }
}

/// The engine's effect store: every live effect, keyed by handle.
#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    /// Whether each slot's mesh has been handed to the world meshes.
    mesh_uploaded: [bool; SLOTS],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; SLOTS],
        }
    }
}

impl Effects {
    /// Start a streak. At the quality's cap the handle is inert: never stored, so placing
    /// or ending it does nothing.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        let handle = self.next_handle();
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

    /// Spawn a camera-facing four-point star at `at`, rolled by `roll` radians, that
    /// shrinks linearly to nothing over `style.lifetime`.
    ///
    /// Refused, storing nothing, when `at`, `roll` or `style.size` is not finite, the size
    /// is not positive, the lifetime is zero or the quality is 0. At the cap the oldest
    /// flash or mark is dropped to make room; with none to drop the spawn is refused.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if spawnable(at, roll, style.size, style.lifetime) {
            self.spawn(Effect::Flash(Flash {
                style,
                at,
                roll,
                age: Duration::ZERO,
            }));
        }
    }

    /// Spawn a flat square lying on a surface at `at` facing along `normal`, rolled by
    /// `roll` radians and floated `MARK_OFFSET` off the surface. It keeps full size until
    /// `style.lifetime - style.fade`, then shrinks linearly to nothing at the lifetime. A
    /// fade longer than the lifetime is clamped to it.
    ///
    /// Refused, storing nothing, when `at`, `normal` or `roll` is not finite, the normal
    /// is zero, the size is not finite and positive, the lifetime is zero or the quality
    /// is 0. At the cap the oldest flash or mark is dropped to make room; with none to
    /// drop the spawn is refused.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        if spawnable(at, roll, style.size, style.lifetime) {
            self.spawn(Effect::Mark(Mark {
                style,
                at,
                normal,
                roll,
                age: Duration::ZERO,
            }));
        }
    }

    /// Store a fixed-lifetime effect, dropping the lowest-handle one first when full.
    /// Streaks are never dropped; with nothing else to drop the spawn is refused.
    fn spawn(&mut self, effect: Effect) {
        if self.cap == 0 {
            return;
        }
        if self.store.len() >= self.cap {
            let oldest = self
                .store
                .iter()
                .find(|(_, stored)| !matches!(stored, Effect::Streak(_)))
                .map(|(handle, _)| *handle);
            let Some(oldest) = oldest else {
                return;
            };
            self.store.remove(&oldest);
        }
        let handle = self.next_handle();
        self.store.insert(handle, effect);
    }

    fn next_handle(&mut self) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        handle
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
    /// `max_age` and drop the finished ones, flashes and marks at their lifetime.
    pub fn advance(&mut self, dt: Duration) {
        for effect in self.store.values_mut() {
            match effect {
                Effect::Streak(streak) => {
                    streak.age += dt;
                    if streak.age >= streak.style.max_age {
                        streak.ended_at.get_or_insert(streak.style.max_age);
                    }
                }
                Effect::Flash(flash) => flash.age += dt,
                Effect::Mark(mark) => mark.age += dt,
            }
        }
        self.store.retain(|_, effect| match effect {
            Effect::Streak(streak) => !streak.finished_fading(),
            Effect::Flash(flash) => flash.age < flash.style.lifetime,
            Effect::Mark(mark) => mark.age < mark.style.lifetime,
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

    /// Place every streak placed this frame or fading, and every flash and mark,
    /// unshadowed, facing `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let placement = match effect {
                Effect::Streak(streak) => {
                    let placed = std::mem::take(&mut streak.placed_this_frame);
                    if !placed && streak.ended_at.is_none() {
                        continue;
                    }
                    let Some(heading) = streak.heading else {
                        continue;
                    };
                    let width = streak.style.width * streak.width_scale();
                    streak_transform(streak.head, heading, streak.style.length, width, eye)
                        .map(|t| (Slot::Streak, t, streak.style.material))
                }
                Effect::Flash(flash) => {
                    let size = flash.style.size * flash.scale();
                    flash_transform(flash.at, flash.roll, size, eye)
                        .map(|t| (Slot::Flash, t, flash.style.material))
                }
                Effect::Mark(mark) => {
                    let size = mark.style.size * mark.scale();
                    let transform = mark_transform(mark.at, mark.normal, mark.roll, size);
                    Some((Slot::Mark, transform, mark.style.material))
                }
            };
            let Some((slot, transform, material)) = placement else {
                continue;
            };
            if !std::mem::replace(&mut self.mesh_uploaded[slot as usize], true) {
                meshes.upsert_movable(slot.id(), slot.mesh());
            }
            meshes.place_unshadowed(slot.id(), transform, material);
        }
    }
}

/// Closer than this to its flash the eye has no usable facing direction.
const MIN_EYE_DISTANCE: f32 = 1e-6;

/// A square basis of side `size` in the plane across unit `normal`, turned by `roll`
/// radians about it and centred on `origin`; its Z is `normal`.
fn plane_transform(origin: Vec3, normal: Vec3, roll: f32, size: f32) -> Affine3A {
    let x = normal.any_orthonormal_vector();
    let y = normal.cross(x);
    let (sin, cos) = roll.sin_cos();
    Affine3A::from_cols(
        ((x * cos + y * sin) * size).into(),
        ((y * cos - x * sin) * size).into(),
        normal.into(),
        origin.into(),
    )
}

/// A flash of `size` at `at`, its Z toward `eye`; `None` for an eye that is non-finite or
/// within `MIN_EYE_DISTANCE` of `at`, which gives no direction to face.
fn flash_transform(at: Vec3, roll: f32, size: f32, eye: Vec3) -> Option<Affine3A> {
    let to_eye = eye - at;
    if to_eye.length_squared() < MIN_EYE_DISTANCE * MIN_EYE_DISTANCE {
        return None;
    }
    let z = to_eye.try_normalize()?;
    Some(plane_transform(at, z, roll, size))
}

/// A mark of `size` lying on the surface at `at` with unit `normal`, floated off it.
fn mark_transform(at: Vec3, normal: Vec3, roll: f32, size: f32) -> Affine3A {
    plane_transform(at + normal * MARK_OFFSET, normal, roll, size)
}

/// A four-point star in the XY plane centred on the origin, counter-clockwise seen from
/// +Z: tips at 0.5 on the axes (even vertices), notches at 45 degrees (odd vertices).
fn flash_mesh() -> WorldMesh {
    const TIP: f32 = 0.5;
    const NOTCH: f32 = 0.15;
    let positions = vec![
        [TIP, 0.0, 0.0],
        [NOTCH, NOTCH, 0.0],
        [0.0, TIP, 0.0],
        [-NOTCH, NOTCH, 0.0],
        [-TIP, 0.0, 0.0],
        [-NOTCH, -NOTCH, 0.0],
        [0.0, -TIP, 0.0],
        [NOTCH, -NOTCH, 0.0],
    ];
    WorldMesh::new(
        positions,
        vec![[0.0, 0.0, 1.0]; 8],
        vec![1.0; 8],
        vec![[1.0; 3]; 8],
        vec![1.0; 8],
        vec![0; 8],
        vec![
            7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, // the four points
            1, 3, 5, 1, 5, 7, // the middle
        ],
    )
    .expect("the star's channels are all eight vertices long and its indices are in range")
}

/// A unit square in the XY plane centred on the origin, counter-clockwise seen from +Z.
fn mark_mesh() -> WorldMesh {
    WorldMesh::new(
        vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ],
        vec![[0.0, 0.0, 1.0]; 4],
        vec![1.0; 4],
        vec![[1.0; 3]; 4],
        vec![1.0; 4],
        vec![0; 4],
        vec![0, 1, 2, 0, 2, 3],
    )
    .expect("the square's channels are all four vertices long and its indices are in range")
}

/// A kite from the tail at the origin to the head at x = 1, counter-clockwise seen from +Z.
fn streak_mesh() -> WorldMesh {
    WorldMesh::new(
        vec![
            [0.0, 0.0, 0.0],
            [0.8, -0.5, 0.0],
            [1.0, 0.0, 0.0],
            [0.8, 0.5, 0.0],
        ],
        vec![[0.0, 0.0, 1.0]; 4],
        vec![1.0; 4],
        vec![[1.0; 3]; 4],
        vec![1.0; 4],
        vec![0; 4],
        vec![0, 1, 2, 0, 2, 3],
    )
    .expect("the kite's channels are all four vertices long and its indices are in range")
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

    const STAR_VERTICES: usize = 8;
    const QUAD_VERTICES: usize = 4;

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
            material: 9,
            lifetime,
            fade,
        }
    }

    fn secs(n: f32) -> Duration {
        Duration::from_secs_f32(n)
    }

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn all_finite(instance: &InstanceGpu) -> bool {
        instance.model.iter().flatten().all(|v| v.is_finite())
    }

    /// The registered mesh with `count` vertices, as `(positions, indices)`.
    fn registered_with(rig: &Rig, count: usize) -> (Vec<Vec3>, Vec<u32>) {
        let (positions, indices) = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == count)
            .unwrap_or_else(|| panic!("no registered mesh has {count} vertices"));
        (
            positions.iter().copied().map(Vec3::from).collect(),
            indices.clone(),
        )
    }

    fn world_vertices(rig: &Rig, instance: &InstanceGpu, count: usize) -> Vec<Vec3> {
        let (positions, _) = registered_with(rig, count);
        let model = glam::Mat4::from_cols_array_2d(&instance.model);
        positions
            .iter()
            .map(|p| model.transform_point3(*p))
            .collect()
    }

    fn centroid(points: &[Vec3]) -> Vec3 {
        points.iter().copied().sum::<Vec3>() / points.len() as f32
    }

    /// Side of the square whose corners are `corners`, from its longest diagonal.
    fn square_side(corners: &[Vec3]) -> f32 {
        let mut longest = 0.0f32;
        for a in corners {
            for b in corners {
                longest = longest.max(a.distance(*b));
            }
        }
        longest / std::f32::consts::SQRT_2
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(4.0, 2.0, -3.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let full = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1, "a flash draws without being placed");
        assert_near(translation(&full[0]), at);
        assert!((x_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert!((y_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert_eq!(full[0].material, 3);
        assert_eq!(half.len(), 1);
        assert_near(translation(&half[0]), at);
        assert!((x_axis(&half[0]).length() - 0.2).abs() < EPS);
        assert!((y_axis(&half[0]).length() - 0.2).abs() < EPS);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 1.0, 1.0);
        let other_eye = Vec3::new(-20.0, 3.0, 7.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let from_eye = rig.frame(EYE);
        let from_other_eye = rig.frame(other_eye);

        assert_eq!(from_eye.len(), 1);
        assert_eq!(from_other_eye.len(), 1);
        for (drawn, eye) in [(&from_eye[0], EYE), (&from_other_eye[0], other_eye)] {
            let normal = x_axis(drawn).cross(y_axis(drawn)).normalize();
            assert_near(normal, (eye - at).normalize());
            assert!(x_axis(drawn).dot(y_axis(drawn)).abs() < EPS);
        }
    }

    #[test]
    fn a_flash_roll_turns_its_basis_about_the_eye_direction() {
        let at = Vec3::new(1.0, 1.0, 1.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));
        let plain = rig.frame(EYE)[0];
        let mut half_turn = Rig::new();
        half_turn
            .effects
            .flash(at, std::f32::consts::PI, flash_style(0.4, ms(50)));
        let mut quarter_turn = Rig::new();
        quarter_turn
            .effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, ms(50)));

        let flipped = half_turn.frame(EYE)[0];
        let turned = quarter_turn.frame(EYE)[0];

        assert_near(x_axis(&flipped), -x_axis(&plain));
        assert_near(y_axis(&flipped), -y_axis(&plain));
        assert!(x_axis(&turned).dot(x_axis(&plain)).abs() < EPS);
        assert!((x_axis(&turned).length() - 0.4).abs() < EPS);
        let facing = x_axis(&turned).cross(y_axis(&turned));
        assert!(facing.dot(EYE - at) > 0.0, "still faces the eye");
    }

    #[test]
    fn the_flash_star_is_registered_once_as_eight_vertices_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects.flash(Vec3::Y, 0.3, flash_style(0.4, ms(50)));

        for _ in 0..3 {
            rig.frame(EYE);
            rig.effects.advance(ms(1));
        }

        let uploads = rig
            .backend
            .registered
            .iter()
            .filter(|(positions, _)| positions.len() == STAR_VERTICES)
            .count();
        assert_eq!(uploads, 1, "one upload for every flash");
        let (positions, indices) = registered_with(&rig, STAR_VERTICES);
        assert_near(centroid(&positions), Vec3::ZERO);
        assert!(positions.iter().all(|p| p.z.abs() < EPS), "in the XY plane");
        assert!(!indices.is_empty() && indices.len() % 3 == 0);
        assert!(indices.iter().all(|i| (*i as usize) < STAR_VERTICES));
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| positions[triangle[i] as usize]);
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn the_mark_quad_is_registered_once() {
        let mut rig = Rig::new();
        let style = mark_style(0.2, Duration::from_secs(10), ms(500));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, style);
        rig.effects.mark(Vec3::Z, Vec3::X, 0.5, style);

        for _ in 0..3 {
            rig.frame(EYE);
            rig.effects.advance(ms(1));
        }

        let uploads = rig
            .backend
            .registered
            .iter()
            .filter(|(positions, _)| positions.len() == QUAD_VERTICES)
            .count();
        assert_eq!(uploads, 1, "one upload for every mark");
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let normal = Vec3::new(1.0, 2.0, -2.0).normalize();
        let mut rig = Rig::new();
        rig.effects.mark(
            at,
            normal,
            0.0,
            mark_style(0.2, Duration::from_secs(10), secs(1.0)),
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].material, 9);
        let corners = world_vertices(&rig, &drawn[0], QUAD_VERTICES);
        assert_near(centroid(&corners), at + normal * MARK_OFFSET);
        assert!(
            (centroid(&corners) - at).dot(normal) > 0.0,
            "lifted off the surface, not sunk into it"
        );
        assert!((square_side(&corners) - 0.2).abs() < EPS);
        for corner in &corners {
            let off_plane = (*corner - (at + normal * MARK_OFFSET)).dot(normal);
            assert!(off_plane.abs() < EPS, "flat against the surface");
        }
        assert_near(z_axis(&drawn[0]).normalize(), normal);
        let (_, indices) = registered_with(&rig, QUAD_VERTICES);
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| corners[triangle[i] as usize]);
            assert!(
                (b - a).cross(c - a).dot(normal) > 0.0,
                "faces along the normal"
            );
        }
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let normal = Vec3::new(0.0, 1.0, 0.0);
        let style = mark_style(0.2, Duration::from_secs(10), secs(1.0));
        let mut plain = Rig::new();
        plain.effects.mark(Vec3::ZERO, normal, 0.0, style);
        let mut flipped = Rig::new();
        flipped
            .effects
            .mark(Vec3::ZERO, normal, std::f32::consts::PI, style);
        let mut turned = Rig::new();
        turned
            .effects
            .mark(Vec3::ZERO, normal, std::f32::consts::FRAC_PI_2, style);

        let plain_drawn = plain.frame(EYE)[0];
        let flipped_drawn = flipped.frame(EYE)[0];
        let turned_drawn = turned.frame(EYE)[0];

        assert_near(x_axis(&flipped_drawn), -x_axis(&plain_drawn));
        assert_near(y_axis(&flipped_drawn), -y_axis(&plain_drawn));
        assert!(x_axis(&turned_drawn).dot(x_axis(&plain_drawn)).abs() < EPS);
        assert!((x_axis(&turned_drawn).length() - 0.2).abs() < EPS);
        assert_near(z_axis(&turned_drawn).normalize(), normal);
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
        let side = |rig: &mut Rig| {
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 1);
            square_side(&world_vertices(rig, &drawn[0], QUAD_VERTICES))
        };

        rig.effects.advance(Duration::from_secs(9));
        let full = side(&mut rig);
        rig.effects.advance(ms(500));
        let half = side(&mut rig);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert!((full - 0.2).abs() < EPS, "full at 9 s, got {full}");
        assert!((half - 0.1).abs() < EPS, "half at 9.5 s, got {half}");
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_mark_with_no_fade_stays_full_until_its_lifetime_then_vanishes() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(2), Duration::ZERO),
        );

        rig.effects.advance(ms(1999));
        let near_end = rig.frame(EYE);
        rig.effects.advance(ms(1));
        let end = rig.frame(EYE);

        assert_eq!(near_end.len(), 1);
        assert!((x_axis(&near_end[0]).length() - 0.2).abs() < EPS);
        assert!(end.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let long = Duration::from_secs(10);
        rig.effects
            .flash(Vec3::X * 0.0, 0.0, flash_style(0.4, long));
        for i in 1..32 {
            rig.effects.mark(
                Vec3::X * i as f32,
                Vec3::Y,
                0.0,
                mark_style(0.2, long, ms(500)),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::X * 100.0,
            Vec3::Y,
            0.0,
            mark_style(0.2, long, ms(500)),
        );

        assert_eq!(rig.effects.live(), 32, "one evicted for the one spawned");
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        assert!(
            drawn.iter().all(|i| i.material != 3),
            "the oldest, a flash, is the one dropped"
        );
        assert!(
            drawn.iter().any(|i| world_vertices(&rig, i, QUAD_VERTICES)
                .iter()
                .any(|v| v.x > 99.0)),
            "the new mark is live"
        );

        rig.effects.mark(
            Vec3::X * 200.0,
            Vec3::Y,
            0.0,
            mark_style(0.2, long, ms(500)),
        );
        rig.effects
            .flash(Vec3::X * 300.0, 0.0, flash_style(0.4, long));
        assert_eq!(rig.effects.live(), 32, "one eviction per spawn");
        let oldest_gone = rig.frame(EYE);
        assert_eq!(oldest_gone.len(), 32);
        let mark_xs: Vec<f32> = oldest_gone
            .iter()
            .filter(|i| i.material == 9)
            .map(|i| centroid(&world_vertices(&rig, i, QUAD_VERTICES)).x)
            .collect();
        assert!(
            mark_xs.iter().all(|x| *x > 2.5),
            "marks at x = 1 and x = 2 were the next oldest and are dropped: {mark_xs:?}"
        );
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(StreakStyle::new(2.0, 0.1, 5)))
            .collect();

        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), ms(500)),
        );
        rig.effects
            .flash(Vec3::ZERO, 0.0, flash_style(0.4, Duration::from_secs(10)));

        assert_eq!(rig.effects.live(), 32);
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        assert!(drawn.iter().all(|i| i.material == 5), "only streaks draw");
    }

    #[test]
    fn a_streak_is_refused_when_the_cap_is_full_of_marks_and_flashes() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let long = Duration::from_secs(10);
        for i in 0..16 {
            rig.effects.mark(
                Vec3::X * i as f32,
                Vec3::Y,
                0.0,
                mark_style(0.2, long, ms(500)),
            );
            rig.effects
                .flash(Vec3::Z * i as f32, 0.0, flash_style(0.4, long));
        }

        let handle = rig.effects.begin_streak(StreakStyle::new(2.0, 0.1, 5));
        rig.effects.place_streak(handle, Vec3::X, Vec3::X);
        rig.effects.end(handle);

        assert_eq!(rig.effects.live(), 32, "nothing evicted for a streak");
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every mark and flash still draws");
        assert!(drawn.iter().all(|i| i.material != 5), "no streak drew");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::from_secs(1)));
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), ms(500)),
        );

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn live_flashes_and_marks_count_and_clear_at_quality_zero() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::from_secs(1)));
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), ms(500)),
        );
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::X, 0.7, flash_style(0.4, Duration::from_secs(1)));
            rig.effects.mark(
                Vec3::Y,
                Vec3::new(1.0, 1.0, 0.0).normalize(),
                0.3,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );
            rig.effects.advance(ms(300));
            rig.frame(EYE)
                .iter()
                .map(|i| (i.model, i.material))
                .collect::<Vec<_>>()
        };

        let first = run();
        let second = run();

        assert_eq!(first.len(), 2);
        assert_eq!(first, second);
    }

    #[test]
    fn a_flash_or_mark_with_no_lifetime_draws_nothing() {
        let mut rig = Rig::new();

        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );

        assert!(rig.frame(EYE).is_empty());
        rig.effects.advance(ms(1));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    const LONG: Duration = Duration::from_secs(10);

    fn assert_flash_refused(at: Vec3, roll: f32, style: FlashStyle) {
        let mut rig = Rig::new();

        rig.effects.flash(at, roll, style);

        assert_eq!(rig.effects.live(), 0, "refused, not stored");
        assert!(rig.frame(EYE).is_empty());
    }

    fn assert_mark_refused(at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let mut rig = Rig::new();

        rig.effects.mark(at, normal, roll, style);

        assert_eq!(rig.effects.live(), 0, "refused, not stored");
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_at_a_non_finite_point_is_refused() {
        assert_flash_refused(Vec3::splat(f32::NAN), 0.0, flash_style(0.4, LONG));
    }

    #[test]
    fn a_flash_with_a_non_finite_roll_is_refused() {
        assert_flash_refused(Vec3::X, f32::NAN, flash_style(0.4, LONG));
    }

    #[test]
    fn a_flash_with_a_non_finite_size_is_refused() {
        assert_flash_refused(Vec3::X, 0.0, flash_style(f32::NAN, LONG));
    }

    #[test]
    fn a_flash_with_a_zero_size_is_refused() {
        assert_flash_refused(Vec3::X, 0.0, flash_style(0.0, LONG));
    }

    #[test]
    fn a_flash_with_a_negative_size_is_refused() {
        assert_flash_refused(Vec3::X, 0.0, flash_style(-1.0, LONG));
    }

    #[test]
    fn a_mark_at_a_non_finite_point_is_refused() {
        let style = mark_style(0.2, LONG, ms(500));
        assert_mark_refused(Vec3::splat(f32::NAN), Vec3::Y, 0.0, style);
    }

    #[test]
    fn a_mark_with_a_non_finite_normal_is_refused() {
        let style = mark_style(0.2, LONG, ms(500));
        assert_mark_refused(Vec3::X, Vec3::splat(f32::NAN), 0.0, style);
    }

    #[test]
    fn a_mark_with_a_zero_normal_is_refused() {
        let style = mark_style(0.2, LONG, ms(500));
        assert_mark_refused(Vec3::X, Vec3::ZERO, 0.0, style);
    }

    #[test]
    fn a_mark_with_a_non_finite_roll_is_refused() {
        let style = mark_style(0.2, LONG, ms(500));
        assert_mark_refused(Vec3::X, Vec3::Y, f32::NAN, style);
    }

    #[test]
    fn a_mark_with_a_non_finite_size_is_refused() {
        assert_mark_refused(Vec3::X, Vec3::Y, 0.0, mark_style(f32::NAN, LONG, ms(500)));
    }

    #[test]
    fn a_mark_with_a_zero_size_is_refused() {
        assert_mark_refused(Vec3::X, Vec3::Y, 0.0, mark_style(0.0, LONG, ms(500)));
    }

    #[test]
    fn a_non_finite_eye_draws_no_non_finite_instance() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, LONG));
        rig.effects
            .mark(Vec3::Y, Vec3::Y, 0.0, mark_style(0.2, LONG, ms(500)));

        let drawn = rig.frame(Vec3::splat(f32::NAN));

        assert!(drawn.iter().all(all_finite));
    }

    #[test]
    fn a_fade_longer_than_the_lifetime_is_clamped_to_it() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::from_secs(2)),
        );

        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert_eq!(half.len(), 1);
        assert!(
            (x_axis(&half[0]).length() - 0.1).abs() < EPS,
            "half size at half the lifetime, got {}",
            x_axis(&half[0]).length()
        );
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_with_a_streak_oldest_drops_the_oldest_mark_and_keeps_the_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(StreakStyle::new(2.0, 0.1, 5));
        for i in 1..=31 {
            rig.effects.mark(
                Vec3::X * (10.0 * i as f32),
                Vec3::Y,
                0.0,
                mark_style(0.2, LONG, ms(500)),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::X * 1000.0,
            Vec3::Y,
            0.0,
            mark_style(0.2, LONG, ms(500)),
        );

        assert_eq!(rig.effects.live(), 32);
        rig.effects.place_streak(streak, Vec3::X, Vec3::X);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.iter().filter(|i| i.material == 5).count(), 1);
        let mark_xs: Vec<f32> = drawn
            .iter()
            .filter(|i| i.material == 9)
            .map(|i| centroid(&world_vertices(&rig, i, QUAD_VERTICES)).x)
            .collect();
        assert_eq!(mark_xs.len(), 31);
        assert!(
            mark_xs.iter().all(|x| *x > 15.0),
            "the mark at x = 10 was dropped, not the streak: {mark_xs:?}"
        );
        assert!(mark_xs.iter().any(|x| *x > 999.0), "the new mark is live");
    }

    #[test]
    fn a_streak_a_flash_and_a_mark_draw_from_three_distinct_meshes() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(StreakStyle::new(2.0, 0.1, 5));
        rig.effects.place_streak(streak, Vec3::X, Vec3::X);
        rig.effects.flash(Vec3::Y, 0.0, flash_style(0.4, LONG));
        rig.effects
            .mark(Vec3::Z, Vec3::Y, 0.0, mark_style(0.2, LONG, ms(500)));

        rig.effects.draw(&mut rig.meshes, EYE);
        rig.meshes.flush(&mut rig.backend);
        let drawn: Vec<(u32, InstanceGpu)> = rig.meshes.unshadowed_draws().collect();

        assert_eq!(drawn.len(), 3);
        let materials: Vec<u32> = drawn.iter().map(|(_, i)| i.material).collect();
        assert_eq!(
            materials,
            vec![5, 3, 9],
            "streak, flash, mark: ids +0, +1, +2 in id order"
        );
        let handles: std::collections::BTreeSet<u32> = drawn.iter().map(|(h, _)| *h).collect();
        assert_eq!(handles.len(), 3, "three distinct meshes");
        let vertex_counts: Vec<usize> = drawn
            .iter()
            .map(|(h, _)| rig.backend.registered[*h as usize - 1].0.len())
            .collect();
        assert_eq!(vertex_counts, vec![4, STAR_VERTICES, QUAD_VERTICES]);
        let kite = &rig.backend.registered[drawn[0].0 as usize - 1].0;
        let quad = &rig.backend.registered[drawn[2].0 as usize - 1].0;
        assert!(kite.contains(&[1.0, 0.0, 0.0]), "the streak uses the kite");
        assert!(!quad.contains(&[1.0, 0.0, 0.0]), "the mark uses the quad");
    }

    #[test]
    fn a_flash_with_the_eye_on_it_draws_nothing_until_the_eye_moves() {
        let at = Vec3::new(2.0, 3.0, 4.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let on_it = rig.frame(at);
        let near_it = rig.frame(at + Vec3::new(5e-7, 0.0, 0.0));
        let still_live = rig.effects.live();
        let moved = rig.frame(EYE);

        assert!(on_it.is_empty());
        assert!(near_it.is_empty(), "an eye within 1e-6 has no direction");
        assert_eq!(still_live, 1, "stays live until its lifetime");
        assert_eq!(moved.len(), 1);
        assert!(all_finite(&moved[0]));
        assert_near(translation(&moved[0]), at);
    }

    #[test]
    fn a_spawn_at_a_lowered_cap_drops_exactly_the_oldest_effect_each_time() {
        let mut rig = Rig::new();
        for i in 0..40 {
            rig.effects
                .flash(Vec3::X * (10.0 * i as f32), 0.0, flash_style(0.4, LONG));
        }
        rig.effects.set_quality(1);
        let flash_xs = |drawn: &[InstanceGpu]| -> Vec<f32> {
            drawn
                .iter()
                .filter(|i| i.material == 3)
                .map(|i| translation(i).x)
                .collect()
        };

        rig.effects.mark(
            Vec3::Y * 500.0,
            Vec3::Y,
            0.0,
            mark_style(0.2, LONG, ms(500)),
        );
        let first = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 40, "one out, one in");
        let xs = flash_xs(&first);
        assert_eq!(xs.len(), 39);
        assert!(xs.iter().all(|x| *x > 5.0), "the flash at x = 0 is gone");
        assert!(xs.iter().any(|x| (*x - 10.0).abs() < EPS), "and only it");
        assert_eq!(first.iter().filter(|i| i.material == 9).count(), 1);

        rig.effects.mark(
            Vec3::Y * 600.0,
            Vec3::Y,
            0.0,
            mark_style(0.2, LONG, ms(500)),
        );
        let second = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 40);
        let xs = flash_xs(&second);
        assert_eq!(xs.len(), 38);
        assert!(xs.iter().all(|x| *x > 15.0), "then the flash at x = 10");
        assert!(xs.iter().any(|x| (*x - 20.0).abs() < EPS));
    }

    #[test]
    fn an_unnormalised_mark_normal_draws_like_the_unit_normal() {
        let style = mark_style(0.2, LONG, ms(500));
        let mut scaled = Rig::new();
        scaled
            .effects
            .mark(Vec3::ONE, Vec3::new(0.0, 0.0, 5.0), 0.3, style);
        let mut unit = Rig::new();
        unit.effects.mark(Vec3::ONE, Vec3::Z, 0.3, style);

        let from_scaled = scaled.frame(EYE);
        let from_unit = unit.frame(EYE);

        assert_eq!(from_scaled.len(), 1);
        assert_eq!(from_unit.len(), 1);
        for (a, b) in from_scaled[0].model.iter().zip(&from_unit[0].model) {
            for (x, y) in a.iter().zip(b) {
                assert!(
                    (x - y).abs() < EPS,
                    "{:?} vs {:?}",
                    from_scaled[0].model,
                    from_unit[0].model
                );
            }
        }
    }

    #[test]
    fn a_refused_mark_normal_stores_nothing_and_takes_no_cap_slot() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..31 {
            rig.effects
                .flash(Vec3::X * (10.0 * i as f32), 0.0, flash_style(0.4, LONG));
        }
        let style = mark_style(0.2, LONG, ms(500));

        rig.effects.mark(Vec3::X, Vec3::ZERO, 0.0, style);
        rig.effects.mark(Vec3::X, Vec3::splat(f32::NAN), 0.0, style);
        rig.effects
            .mark(Vec3::X, Vec3::new(0.0, f32::NAN, 1.0), 0.0, style);

        assert_eq!(rig.effects.live(), 31);
        rig.effects
            .flash(Vec3::X * 400.0, 0.0, flash_style(0.4, LONG));
        assert_eq!(rig.effects.live(), 32);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "no flash was evicted for a refused mark");
        assert!(drawn.iter().any(|i| translation(i).x.abs() < EPS));
    }

    #[test]
    fn small_advances_summing_to_the_lifetime_expire_a_flash_and_a_mark() {
        let spawn = |rig: &mut Rig| {
            rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
            rig.effects
                .mark(Vec3::Z, Vec3::Y, 0.0, mark_style(0.2, ms(50), ms(10)));
        };
        let mut at_the_sum = Rig::new();
        spawn(&mut at_the_sum);
        let mut just_short = Rig::new();
        spawn(&mut just_short);

        for _ in 0..5 {
            at_the_sum.effects.advance(ms(10));
        }
        for _ in 0..4 {
            just_short.effects.advance(ms(10));
        }
        just_short.effects.advance(ms(9));

        assert_eq!(at_the_sum.effects.live(), 0);
        assert!(at_the_sum.frame(EYE).is_empty());
        assert_eq!(just_short.effects.live(), 2);
        assert_eq!(just_short.frame(EYE).len(), 2);
    }

    #[test]
    fn a_mark_fade_that_is_not_a_second_shrinks_in_exact_proportion() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(1.0, Duration::from_secs(10), Duration::from_secs(4)),
        );
        let mut scales = Vec::new();

        rig.effects.advance(Duration::from_secs(6));
        for _ in 0..4 {
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 1);
            scales.push(x_axis(&drawn[0]).length());
            rig.effects.advance(Duration::from_secs(1));
        }

        for (got, want) in scales.iter().zip([1.0, 0.75, 0.5, 0.25]) {
            assert!((got - want).abs() < EPS, "got {scales:?}");
        }
    }

    #[test]
    fn a_flash_draws_from_exactly_the_minimum_eye_distance_out() {
        let draws_with_eye_at = |distance: f32| {
            let mut rig = Rig::new();
            rig.effects.flash(Vec3::ZERO, 0.0, flash_style(1.0, LONG));
            rig.frame(Vec3::X * distance).len()
        };

        assert_eq!(draws_with_eye_at(MIN_EYE_DISTANCE), 1, "the limit draws");
        assert_eq!(draws_with_eye_at(1e-4), 1);
        assert_eq!(draws_with_eye_at(1e-3), 1);
        assert_eq!(draws_with_eye_at(5e-7), 0);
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
                .prop_filter_map("a direction needs length", |(x, y, z)| {
                    Vec3::new(x, y, z).try_normalize()
                }),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in unit_normal(),
            roll in -10.0f32..10.0,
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
            prop_assert!(all_finite(&drawn[0]));
            let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
            prop_assert!((x.length() - 0.2).abs() < 1e-3);
            prop_assert!((y.length() - 0.2).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3, "X and Y are perpendicular");
            prop_assert!(x.dot(normal).abs() < 1e-3 && y.dot(normal).abs() < 1e-3);
            prop_assert!((z.normalize() - normal).length() < 1e-3, "Z is the normal");
            prop_assert!((translation(&drawn[0]) - (at + normal * MARK_OFFSET)).length() < 1e-3);
        }
    }
}
