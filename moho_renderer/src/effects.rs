//! Engine-drawn effects with one store, cap and unshadowed draw. A streak is placed by
//! handle: a game starts it, places it every frame and ends it. A flash (a camera-facing
//! star) and a mark (a square on a surface) are spawned once and the engine owns their
//! whole life; at the cap the oldest of them is dropped, streaks never are.

use crate::WorldMeshes;
use glam::{Affine3A, Quat, Vec3};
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

/// A camera-facing star that shrinks linearly to nothing over its lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

/// A flat square on a surface; full size until `lifetime - fade`, then shrinks out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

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
    at: Vec3,
    roll: f32,
    style: FlashStyle,
    age: Duration,
}

impl Flash {
    /// The size factor: 1 at spawn, falling linearly to 0 at the end of the lifetime.
    fn scale(&self) -> f32 {
        (1.0 - self.age.as_secs_f32() / self.style.lifetime.as_secs_f32()).clamp(0.0, 1.0)
    }
}

#[derive(Debug)]
struct Mark {
    at: Vec3,
    /// Unit surface normal.
    normal: Vec3,
    roll: f32,
    /// Its `fade` never exceeds its `lifetime`.
    style: MarkStyle,
    age: Duration,
}

impl Mark {
    /// The size factor: 1 until `fade` before the end of the lifetime, then linear to 0.
    fn scale(&self) -> f32 {
        let remaining = self.style.lifetime.saturating_sub(self.age);
        if remaining >= self.style.fade {
            return 1.0;
        }
        remaining.as_secs_f32() / self.style.fade.as_secs_f32()
    }
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

impl Effect {
    fn is_streak(&self) -> bool {
        matches!(self, Self::Streak(_))
    }
}

/// The built-in meshes effects draw with; the discriminant is the offset from
/// `EFFECT_MESH_IDS_FROM` and the index into `Effects::uploaded`.
#[derive(Debug, Clone, Copy)]
enum EffectMesh {
    Streak,
    Flash,
    Mark,
}

impl EffectMesh {
    /// How many built-in meshes there are.
    const COUNT: usize = 3;

    fn id(self) -> WorldMeshId {
        WorldMeshId(EFFECT_MESH_IDS_FROM + self as u64)
    }

    fn build(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Flash => flash_mesh(),
            Self::Mark => mark_mesh(),
        }
    }
}

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    /// Whether each [`EffectMesh`] has been uploaded.
    uploaded: [bool; EffectMesh::COUNT],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            uploaded: [false; EffectMesh::COUNT],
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

    /// Spawn a camera-facing flash at `at`, rolled by `roll` radians about the view axis.
    ///
    /// It shrinks linearly over its lifetime. A zero lifetime, a non-positive or
    /// non-finite size, or a non-finite `at` or `roll` is refused, as is a spawn with no
    /// room (see [`Effects::mark`]).
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if spawnable(at, roll, style.size, style.lifetime) {
            self.spawn(Effect::Flash(Flash {
                at,
                roll,
                style,
                age: Duration::ZERO,
            }));
        }
    }

    /// Spawn a mark on a surface at `at` facing along `normal` (normalised), rolled by
    /// `roll` radians about the normal.
    ///
    /// It keeps its size until `fade` before the end of its lifetime, then shrinks out;
    /// a fade longer than the lifetime is clamped to it. A zero or non-finite normal, a
    /// zero lifetime, a non-positive or non-finite size, or a non-finite `at` or `roll`
    /// is refused. At the quality's cap the oldest flash or mark is dropped to make room;
    /// when streaks alone fill the cap the mark is refused and nothing is dropped.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        if spawnable(at, roll, style.size, style.lifetime) {
            self.spawn(Effect::Mark(Mark {
                at,
                normal,
                roll,
                style: MarkStyle {
                    fade: style.fade.min(style.lifetime),
                    ..style
                },
                age: Duration::ZERO,
            }));
        }
    }

    /// Store a fixed-lifetime effect, dropping the oldest ones to fit the cap; refuse it
    /// when streaks alone fill the cap.
    fn spawn(&mut self, effect: Effect) {
        if self.store.len() >= self.cap {
            let streaks = self.store.values().filter(|e| e.is_streak()).count();
            if streaks >= self.cap {
                return;
            }
        }
        while self.store.len() >= self.cap {
            let oldest = self
                .store
                .iter()
                .find(|(_, e)| !e.is_streak())
                .map(|(handle, _)| *handle)
                .expect("fewer streaks than the cap, so over the cap some effect is not a streak");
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
    /// unshadowed; streaks and flashes face `eye`.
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
                    (EffectMesh::Streak, transform, streak.style.material)
                }
                Effect::Flash(flash) => (
                    EffectMesh::Flash,
                    flash_transform(flash, eye),
                    flash.style.material,
                ),
                Effect::Mark(mark) => (EffectMesh::Mark, mark_transform(mark), mark.style.material),
            };
            let Some(transform) = transform else {
                continue;
            };
            if !std::mem::replace(&mut self.uploaded[mesh as usize], true) {
                meshes.upsert_movable(mesh.id(), mesh.build());
            }
            meshes.place_unshadowed(mesh.id(), transform, material);
        }
    }
}

/// How far a mark is lifted off its surface along the normal.
const MARK_OFFSET: f32 = 0.01;

/// Whether a flash or mark with these values can be drawn: finite placement and roll, a
/// positive finite size and a non-zero lifetime.
fn spawnable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// A four-point star of tip radius 1 in the XY plane, counter-clockwise seen from +Z.
fn flash_mesh() -> WorldMesh {
    const INNER: f32 = 0.35;
    let positions: Vec<[f32; 3]> = (0..8_u8)
        .map(|i| {
            let angle = f32::from(i) * std::f32::consts::FRAC_PI_4;
            let radius = if i % 2 == 0 { 1.0 } else { INNER };
            [radius * angle.cos(), radius * angle.sin(), 0.0]
        })
        .collect();
    let mut indices: Vec<u32> = Vec::new();
    for tip in [0_u32, 2, 4, 6] {
        indices.extend([(tip + 7) % 8, tip, tip + 1]);
    }
    indices.extend([1, 3, 5, 1, 5, 7]);
    flat_mesh(positions, indices)
}

/// A unit square centred on the origin in the XY plane, counter-clockwise seen from +Z.
fn mark_mesh() -> WorldMesh {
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

/// A mesh in the XY plane facing +Z with full light and ambient occlusion and material 0.
fn flat_mesh(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> WorldMesh {
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 0.0, 1.0]; n],
        vec![1.0; n],
        vec![[1.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        indices,
    )
    .expect("every channel has one entry per vertex and the built-in indices are in range")
}

/// The flash scaled to its age, facing `eye` and rolled about the view axis; `None` once
/// it has shrunk to nothing or when `eye` is not finite.
fn flash_transform(flash: &Flash, eye: Vec3) -> Option<Affine3A> {
    if !eye.is_finite() {
        return None;
    }
    let view = (eye - flash.at).try_normalize().unwrap_or(Vec3::Z);
    facing_transform(flash.at, view, flash.roll, flash.style.size * flash.scale())
}

/// The mark lying on its surface, lifted by [`MARK_OFFSET`] and scaled by its fade;
/// `None` once it has shrunk to nothing.
fn mark_transform(mark: &Mark) -> Option<Affine3A> {
    facing_transform(
        mark.at + mark.normal * MARK_OFFSET,
        mark.normal,
        mark.roll,
        mark.style.size * mark.scale(),
    )
}

/// A square basis centred on `origin` with Z along the unit `axis`, X and Y turned by
/// `roll` about it and scaled by `scale`; `None` when `scale` is not positive.
fn facing_transform(origin: Vec3, axis: Vec3, roll: f32, scale: f32) -> Option<Affine3A> {
    if scale <= 0.0 {
        return None;
    }
    let x = Quat::from_axis_angle(axis, roll) * axis.any_orthonormal_vector();
    let y = axis.cross(x);
    Some(Affine3A::from_cols(
        (x * scale).into(),
        (y * scale).into(),
        axis.into(),
        origin.into(),
    ))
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

    impl Rig {
        /// Like `frame`, with each instance's backend mesh handle.
        fn frame_with_meshes(&mut self, eye: Vec3) -> Vec<(u32, InstanceGpu)> {
            self.effects.draw(&mut self.meshes, eye);
            self.meshes.flush(&mut self.backend);
            let drawn = self.meshes.unshadowed_draws().collect();
            self.meshes.clear_placements();
            drawn
        }

        fn at_quality(quality: u32) -> Self {
            let mut rig = Self::new();
            rig.effects.set_quality(quality);
            rig
        }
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

    fn plain_mark() -> MarkStyle {
        mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1))
    }

    fn plain_flash() -> FlashStyle {
        flash_style(0.4, ms(50))
    }

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn assert_len(actual: Vec3, expected: f32) {
        assert!(
            (actual.length() - expected).abs() < EPS,
            "expected length {expected}, got {}",
            actual.length()
        );
    }

    /// The rounded x of each drawn instance's translation, sorted.
    fn xs(drawn: &[InstanceGpu]) -> Vec<i32> {
        let mut xs: Vec<i32> = drawn
            .iter()
            .map(|i| translation(i).x.round() as i32)
            .collect();
        xs.sort_unstable();
        xs
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        rig.effects.flash(at, 0.0, plain_flash());

        let full = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert_near(translation(&full[0]), at);
        assert_len(x_axis(&full[0]), 0.4);
        assert_len(y_axis(&full[0]), 0.4);
        assert_eq!(full[0].material, 3);
        assert_eq!(
            rig.frame(EYE).len(),
            1,
            "it draws every frame without a place"
        );

        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);

        assert_eq!(half.len(), 1);
        assert_near(translation(&half[0]), at);
        assert_len(x_axis(&half[0]), 0.2);
        assert_len(y_axis(&half[0]), 0.2);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let eyes = [
            EYE,
            at + Vec3::Y * 5.0,
            at - Vec3::Y * 5.0,
            at + Vec3::Z * 5.0,
            at + Vec3::new(-3.0, 1.0, -7.0),
        ];
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, plain_flash());
        for eye in eyes {
            let drawn = rig.frame(eye);

            assert_eq!(drawn.len(), 1, "eye {eye}");
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            let view = (eye - at).normalize();
            assert_len(x, 0.4);
            assert_len(y, 0.4);
            assert!(x.dot(y).abs() < EPS, "eye {eye}: axes are orthogonal");
            assert!(x.dot(view).abs() < EPS, "eye {eye}: X is across the view");
            assert!(y.dot(view).abs() < EPS, "eye {eye}: Y is across the view");
            assert!(
                x.cross(y).dot(view) > 0.0,
                "eye {eye}: X x Y points at the eye"
            );
        }
    }

    #[test]
    fn a_flash_roll_turns_it_about_the_view_axis() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, plain_flash());
        let base = rig.frame(EYE);
        let view = (EYE - at).normalize();
        let size = 0.4_f32;

        for roll in [std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 1.0, -0.5] {
            let mut rolled = Rig::new();
            rolled.effects.flash(at, roll, plain_flash());

            let drawn = rolled.frame(EYE);

            assert_eq!(drawn.len(), 1);
            assert_near(translation(&drawn[0]), at);
            assert_len(x_axis(&drawn[0]), size);
            assert_len(y_axis(&drawn[0]), size);
            assert!(
                x_axis(&drawn[0]).dot(y_axis(&drawn[0])).abs() < EPS,
                "roll {roll}: axes stay orthogonal"
            );
            let cosine = x_axis(&base[0]).dot(x_axis(&drawn[0])) / (size * size);
            assert!(
                (cosine - roll.cos()).abs() < EPS,
                "roll {roll}: cos {cosine}"
            );
            let y_cosine = y_axis(&base[0]).dot(y_axis(&drawn[0])) / (size * size);
            assert!(
                (y_cosine - roll.cos()).abs() < EPS,
                "roll {roll}: Y cos {y_cosine}"
            );
            assert!(
                x_axis(&drawn[0]).dot(view).abs() < EPS,
                "still across the view"
            );
            assert!(
                x_axis(&drawn[0]).cross(y_axis(&drawn[0])).dot(view) > 0.0,
                "still faces the eye"
            );
        }
    }

    /// A flash's size is the star's tip radius: the mesh is a unit star scaled by `size`.
    #[test]
    fn the_flash_star_is_eight_vertices_in_the_xy_plane_with_four_points() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, plain_flash());

        for _ in 0..3 {
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "registered once");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8);
        assert!(positions.iter().all(|p| p[2] == 0.0), "in the XY plane");
        let radii: Vec<f32> = positions.iter().map(|p| Vec3::from(*p).length()).collect();
        let tip = radii.iter().copied().fold(0.0_f32, f32::max);
        assert!((tip - 1.0).abs() < EPS, "unit star, tips at radius {tip}");
        let tips: Vec<Vec3> = positions
            .iter()
            .map(|p| Vec3::from(*p))
            .filter(|p| (p.length() - tip).abs() < EPS)
            .collect();
        assert_eq!(tips.len(), 4, "four points");
        for (i, a) in tips.iter().enumerate() {
            for b in &tips[i + 1..] {
                let cosine = a.dot(*b) / (tip * tip);
                assert!(
                    cosine.abs() < EPS || (cosine + 1.0).abs() < EPS,
                    "points are a quarter turn apart, got cosine {cosine}"
                );
            }
        }
        let valleys = radii
            .iter()
            .filter(|r| **r > EPS && **r < tip - 0.1)
            .count();
        assert_eq!(valleys, 4, "four inner vertices between the points");
        let centroid: Vec3 = positions.iter().map(|p| Vec3::from(*p)).sum::<Vec3>() / 8.0;
        assert!(centroid.length() < EPS, "centred on the origin");
        assert!(!indices.is_empty() && indices.len() % 3 == 0);
        assert!(indices.iter().all(|i| (*i as usize) < 8));
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn the_mark_quad_is_a_unit_square_in_the_xy_plane_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, plain_mark());

        for _ in 0..3 {
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "registered once");
        let (positions, indices) = &rig.backend.registered[0];
        let mut corners: Vec<[i32; 3]> = positions
            .iter()
            .map(|p| p.map(|v| (v * 2.0).round() as i32))
            .collect();
        corners.sort_unstable();
        assert_eq!(
            corners,
            vec![[-1, -1, 0], [-1, 1, 0], [1, -1, 0], [1, 1, 0]],
            "corners at plus and minus half"
        );
        assert!(
            positions
                .iter()
                .all(|p| p[0].abs() == 0.5 && p[1].abs() == 0.5 && p[2] == 0.0)
        );
        assert_eq!(indices.len(), 6, "a square is two triangles");
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    /// A streak, a flash and a mark in one rig, each on its own mesh.
    fn all_three_kinds() -> (Rig, EffectHandle) {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.mark(Vec3::X * 6.0, Vec3::Y, 0.0, plain_mark());
        rig.effects.flash(Vec3::X * 3.0, 0.0, plain_flash());
        (rig, streak)
    }

    /// Which built-in mesh a backend handle was registered for.
    fn mesh_kind(rig: &Rig, handle: u32) -> &'static str {
        let positions = &rig.backend.registered[handle as usize - 1].0;
        match positions.len() {
            8 => "star",
            _ if positions[2] == [1.0, 0.0, 0.0] => "kite",
            _ => "quad",
        }
    }

    #[test]
    fn the_flash_and_mark_meshes_take_the_two_ids_after_the_streak() {
        let cases: [(Option<u64>, &[&str]); 4] = [
            (None, &["kite", "star", "quad"]),
            (Some(0), &["star", "quad"]),
            (Some(1), &["kite", "quad"]),
            (Some(2), &["kite", "star"]),
        ];
        for (removed, expected) in cases {
            let (mut rig, streak) = all_three_kinds();
            for _ in 0..3 {
                rig.effects.place_streak(streak, Vec3::X * 9.0, Vec3::X);
                rig.frame_with_meshes(EYE);
            }
            assert_eq!(
                rig.backend.registered.len(),
                3,
                "removing {removed:?}: each mesh is registered once"
            );
            if let Some(offset) = removed {
                rig.meshes
                    .remove(WorldMeshId(EFFECT_MESH_IDS_FROM + offset));
            }

            rig.effects.place_streak(streak, Vec3::X * 9.0, Vec3::X);
            let drawn = rig.frame_with_meshes(EYE);

            let kinds: Vec<&str> = drawn.iter().map(|d| mesh_kind(&rig, d.0)).collect();
            assert_eq!(kinds, expected, "removing id offset {removed:?}");
            for (handle, instance) in &drawn {
                let at = match mesh_kind(&rig, *handle) {
                    "kite" => Vec3::X * 7.0,
                    "star" => Vec3::X * 3.0,
                    _ => Vec3::X * 6.0 + Vec3::Y * 0.01,
                };
                assert_near(translation(instance), at);
            }
        }
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let normals = [
            Vec3::Y,
            Vec3::NEG_Z,
            Vec3::new(1.0, 2.0, 2.0) / 3.0,
            Vec3::new(-2.0, 1.0, -2.0) / 3.0,
        ];
        for normal in normals {
            let mut rig = Rig::new();
            let at = Vec3::new(4.0, 1.0, -2.0);
            rig.effects.mark(at, normal, 0.0, plain_mark());

            let drawn = rig.frame(EYE);

            assert_eq!(drawn.len(), 1, "normal {normal}");
            assert_near(translation(&drawn[0]), at + normal * 0.01);
            assert_near(z_axis(&drawn[0]).normalize(), normal);
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            assert_len(x, 0.2);
            assert_len(y, 0.2);
            assert!(
                x.dot(normal).abs() < EPS,
                "normal {normal}: X is flat on the surface"
            );
            assert!(
                y.dot(normal).abs() < EPS,
                "normal {normal}: Y is flat on the surface"
            );
            assert!(x.dot(y).abs() < EPS, "normal {normal}: axes are orthogonal");
            assert!(
                x.cross(y).dot(normal) > 0.0,
                "normal {normal}: the square faces along the normal"
            );
            assert_eq!(drawn[0].material, 5);
        }
    }

    #[test]
    fn a_mark_roll_turns_its_axes_about_the_normal() {
        let normal = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        let at = Vec3::new(4.0, 1.0, -2.0);
        let size = 0.2;
        let mut rig = Rig::new();
        rig.effects.mark(at, normal, 0.0, plain_mark());
        let base = rig.frame(EYE);
        assert_near(x_axis(&base[0]), normal.any_orthonormal_vector() * size);

        for roll in [std::f32::consts::FRAC_PI_2, 1.0, -0.7, std::f32::consts::PI] {
            let mut rolled = Rig::new();
            rolled.effects.mark(at, normal, roll, plain_mark());

            let drawn = rolled.frame(EYE);

            let turn = glam::Quat::from_axis_angle(normal, roll);
            assert_near(x_axis(&drawn[0]), turn * x_axis(&base[0]));
            assert_near(y_axis(&drawn[0]), turn * y_axis(&base[0]));
            assert_near(translation(&drawn[0]), at + normal * 0.01);
            assert!(x_axis(&drawn[0]).dot(normal).abs() < EPS);
        }
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        let at = Vec3::new(2.0, 0.0, 2.0);
        rig.effects.mark(at, Vec3::Y, 0.0, plain_mark());
        let steps = [
            (Duration::from_secs(5), Some(0.2)),
            (Duration::from_secs(4), Some(0.2)),
            (ms(250), Some(0.15)),
            (ms(250), Some(0.1)),
            (ms(250), Some(0.05)),
            (ms(250), None),
        ];

        for (dt, expected) in steps {
            rig.effects.advance(dt);
            let drawn = rig.frame(EYE);

            if let Some(size) = expected {
                assert_eq!(drawn.len(), 1);
                assert_len(x_axis(&drawn[0]), size);
                assert_len(y_axis(&drawn[0]), size);
                assert_near(translation(&drawn[0]), at + Vec3::Y * 0.01);
                assert_eq!(rig.effects.live(), 1);
            } else {
                assert!(drawn.is_empty());
                assert_eq!(rig.effects.live(), 0);
            }
        }
    }

    #[test]
    fn a_mark_with_no_fade_vanishes_at_its_lifetime() {
        let mut rig = Rig::new();
        let abrupt = mark_style(0.2, Duration::from_secs(2), Duration::ZERO);
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, abrupt);

        rig.effects.advance(ms(1999));
        let before = rig.frame(EYE);
        rig.effects.advance(ms(1));

        assert_eq!(before.len(), 1);
        assert_len(x_axis(&before[0]), 0.2);
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::at_quality(1);
        for i in 0..32 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, plain_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 32);
        let expected: Vec<i32> = (1..32).chain([100]).collect();
        assert_eq!(xs(&rig.frame(EYE)), expected, "the first mark is dropped");

        rig.effects
            .mark(Vec3::X * 200.0, Vec3::Y, 0.0, plain_mark());

        let expected: Vec<i32> = (2..32).chain([100, 200]).collect();
        assert_eq!(xs(&rig.frame(EYE)), expected, "then the next oldest");
    }

    #[test]
    fn a_full_cap_drops_the_oldest_across_flashes_and_marks() {
        let mut rig = Rig::at_quality(1);
        rig.effects
            .flash(Vec3::X * -1000.0, 0.0, flash_style(0.4, ms(500)));
        for i in 1..32 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, plain_mark());
        }

        rig.effects
            .mark(Vec3::X * 1000.0, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 32);
        let expected: Vec<i32> = (1..32).chain([1000]).collect();
        assert_eq!(
            xs(&rig.frame(EYE)),
            expected,
            "a mark drops the oldest, a flash"
        );

        rig.effects
            .flash(Vec3::X * 2000.0, 0.0, flash_style(0.4, ms(500)));

        let expected: Vec<i32> = (2..32).chain([1000, 2000]).collect();
        assert_eq!(
            xs(&rig.frame(EYE)),
            expected,
            "a flash then drops the oldest, a mark"
        );
    }

    #[test]
    fn a_full_cap_skips_an_older_streak_to_drop_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::at_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        for i in 1..32 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, plain_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(streak, Vec3::new(-500.0, 0.0, 0.0), Vec3::X);
        let expected: Vec<i32> = [-502].into_iter().chain(2..32).chain([100]).collect();
        assert_eq!(xs(&rig.frame(EYE)), expected, "the streak stays");
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::at_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects.mark(Vec3::X * 50.0, Vec3::Y, 0.0, plain_mark());
        rig.effects.flash(Vec3::X * 60.0, 0.0, plain_flash());

        assert_eq!(rig.effects.live(), 32, "both refused");
        for (i, handle) in handles.iter().enumerate() {
            rig.effects
                .place_streak(*handle, Vec3::X * (i as f32 * 10.0 + 200.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every streak stays and nothing else draws");
        assert!(drawn.iter().all(|d| translation(d).x >= 198.0));
    }

    #[test]
    fn a_full_cap_of_fading_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::at_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        for (i, handle) in handles.iter().enumerate() {
            rig.effects
                .place_streak(*handle, Vec3::X * (i as f32 * 10.0 + 200.0), Vec3::X);
            rig.effects.end(*handle);
        }
        rig.effects.advance(ms(10));

        rig.effects.mark(Vec3::X * 50.0, Vec3::Y, 0.0, plain_mark());
        rig.effects.flash(Vec3::X * 60.0, 0.0, plain_flash());

        assert_eq!(rig.effects.live(), 32, "both refused");
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every fading streak stays");
        assert!(drawn.iter().all(|d| translation(d).x >= 198.0));
    }

    #[test]
    fn a_streak_started_at_a_cap_full_of_marks_is_inert_and_drops_no_mark() {
        let mut rig = Rig::at_quality(1);
        for i in 0..32 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, plain_mark());
        }

        let handle = rig.effects.begin_streak(style(2.0, 0.1));

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(handle, Vec3::new(-500.0, 0.0, 0.0), Vec3::X);
        let expected: Vec<i32> = (0..32).collect();
        assert_eq!(xs(&rig.frame(EYE)), expected, "every mark stays");
    }

    #[test]
    fn a_spawn_after_lowering_quality_drops_fixed_lifetime_effects_down_to_the_cap() {
        let mut rig = Rig::new();
        for i in 0..40 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, plain_mark());
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 40);

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 32);
        let expected: Vec<i32> = (9..40).chain([100]).collect();
        assert_eq!(xs(&rig.frame(EYE)), expected, "the nine oldest are dropped");
    }

    #[test]
    fn a_spawn_over_a_cap_filled_by_streaks_is_refused_and_drops_nothing() {
        let mut rig = Rig::new();
        let handles: Vec<EffectHandle> = (0..40)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        for i in 0..5 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, plain_mark());
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 45);

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 45, "refused, nothing dropped");
        for handle in &handles {
            rig.effects
                .place_streak(*handle, Vec3::new(-500.0, 0.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 45);
        let marks: Vec<i32> = xs(&drawn).into_iter().filter(|x| *x >= 0).collect();
        assert_eq!(marks, (0..5).collect::<Vec<i32>>(), "no new mark, no loss");
    }

    #[test]
    fn expired_effects_make_room_without_evicting_the_live_ones() {
        let mut rig = Rig::at_quality(1);
        for i in 0..32 {
            rig.effects
                .flash(Vec3::X * i as f32, 0.0, flash_style(0.4, ms(10 + i)));
        }
        rig.effects.advance(ms(20));
        assert_eq!(rig.effects.live(), 21, "lifetimes 21 to 41 ms survive");

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 22, "nothing live was dropped");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::at_quality(0);

        rig.effects.flash(Vec3::X, 0.0, plain_flash());
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, plain_mark());

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_mark_with_a_fade_longer_than_its_lifetime_shrinks_from_the_start() {
        let mut rig = Rig::new();
        let long_fade = mark_style(0.2, Duration::from_secs(2), Duration::from_secs(5));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_fade);

        let start = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(1));
        let middle = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(1));
        let end = rig.frame(EYE);

        assert_eq!(start.len(), 1);
        assert_len(x_axis(&start[0]), 0.2);
        assert_eq!(middle.len(), 1);
        assert_len(x_axis(&middle[0]), 0.1);
        assert!(end.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_or_mark_that_cannot_be_drawn_is_refused() {
        let nan = f32::NAN;
        let mut rig = Rig::new();
        let zero = Duration::ZERO;

        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, zero));
        rig.effects
            .mark(Vec3::X, Vec3::Y, 0.0, mark_style(0.2, zero, zero));
        assert_eq!(rig.effects.live(), 0, "a zero lifetime");
        for normal in [Vec3::ZERO, Vec3::new(nan, 1.0, 0.0), Vec3::INFINITY] {
            rig.effects.mark(Vec3::X, normal, 0.0, plain_mark());
            assert_eq!(rig.effects.live(), 0, "normal {normal}");
        }
        for at in [Vec3::new(nan, 0.0, 0.0), Vec3::INFINITY] {
            rig.effects.flash(at, 0.0, plain_flash());
            rig.effects.mark(at, Vec3::Y, 0.0, plain_mark());
            assert_eq!(rig.effects.live(), 0, "at {at}");
        }
        for roll in [nan, f32::INFINITY] {
            rig.effects.flash(Vec3::X, roll, plain_flash());
            rig.effects.mark(Vec3::X, Vec3::Y, roll, plain_mark());
            assert_eq!(rig.effects.live(), 0, "roll {roll}");
        }
        for size in [nan, f32::INFINITY] {
            rig.effects.flash(Vec3::X, 0.0, flash_style(size, ms(50)));
            let sized = mark_style(size, Duration::from_secs(10), Duration::from_secs(1));
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, sized);
            assert_eq!(rig.effects.live(), 0, "size {size}");
        }
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_or_mark_of_no_size_is_refused() {
        for size in [0.0, -0.5] {
            let mut rig = Rig::new();

            rig.effects.flash(Vec3::X, 0.0, flash_style(size, ms(50)));
            let sized = mark_style(size, Duration::from_secs(10), Duration::from_secs(1));
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, sized);

            assert_eq!(rig.effects.live(), 0, "size {size}");
            assert!(rig.frame(EYE).is_empty());
        }
    }

    #[test]
    fn a_non_unit_normal_is_normalised() {
        let at = Vec3::new(4.0, 1.0, -2.0);
        let unit = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        let mut expected = Rig::new();
        expected.effects.mark(at, unit, 0.4, plain_mark());
        let mut scaled = Rig::new();

        scaled.effects.mark(at, unit * 7.0, 0.4, plain_mark());

        let (want, got) = (expected.frame(EYE), scaled.frame(EYE));
        assert_eq!(got.len(), 1);
        assert_eq!(want.len(), 1);
        assert_near(translation(&got[0]), translation(&want[0]));
        assert_near(x_axis(&got[0]), x_axis(&want[0]));
        assert_near(y_axis(&got[0]), y_axis(&want[0]));
    }

    #[test]
    fn switching_effects_off_clears_live_flashes_and_marks() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, plain_flash());
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, plain_mark());
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            let streak = rig.effects.begin_streak(style(2.0, 0.1));
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.7, plain_flash());
            rig.effects
                .mark(Vec3::new(4.0, 5.0, 6.0), Vec3::Y, 1.3, plain_mark());
            let mut frames = Vec::new();
            for step in 0..4 {
                rig.effects
                    .place_streak(streak, Vec3::X * step as f32, Vec3::X);
                frames.push(
                    rig.frame(EYE)
                        .iter()
                        .map(|i| (i.model, i.material))
                        .collect::<Vec<_>>(),
                );
                rig.effects.advance(ms(20));
            }
            frames
        };

        let first = run();

        assert_eq!(first, run());
        assert_eq!(first[0].len(), 3, "the run draws something to compare");
    }

    fn unit_normal() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::NEG_X),
            Just(Vec3::Y),
            Just(Vec3::NEG_Y),
            Just(Vec3::Z),
            Just(Vec3::NEG_Z),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0).prop_filter_map(
                "a direction",
                |(x, y, z)| Vec3::new(x, y, z)
                    .try_normalize()
                    .filter(|n| n.length() > 0.99)
            ),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in unit_normal(),
            roll in -10.0f32..10.0,
            size in 0.01f32..2.0,
        ) {
            let mut rig = Rig::new();

            rig.effects.mark(
                Vec3::new(1.0, 2.0, 3.0),
                normal,
                roll,
                mark_style(size, Duration::from_secs(10), Duration::from_secs(1)),
            );
            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            prop_assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            prop_assert!((x.length() - size).abs() < 1e-3);
            prop_assert!((y.length() - size).abs() < 1e-3);
            prop_assert!(x.dot(normal).abs() < 1e-3);
            prop_assert!(y.dot(normal).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3);
            prop_assert!(x.cross(y).dot(normal) > 0.0);
        }
    }
}
