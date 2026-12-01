//! Engine-drawn effects with one cap and unshadowed draw. A streak is placed by handle: a
//! game starts it, places it every frame and ends it. A flash or mark takes no handle: a
//! game spawns it at a point and it expires by itself.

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

impl FlashStyle {
    pub fn new(size: f32, material: u32, lifetime: Duration) -> Self {
        Self {
            size,
            material,
            lifetime,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

impl MarkStyle {
    pub fn new(size: f32, material: u32, lifetime: Duration, fade: Duration) -> Self {
        Self {
            size,
            material,
            lifetime,
            fade,
        }
    }
}

/// How far a mark floats off its surface along the normal, the z-fight margin for a flat
/// quad on a flat surface.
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

/// A flash: fixed lifetime, shrinking linearly to nothing.
#[derive(Debug)]
struct Flash {
    style: FlashStyle,
    at: Vec3,
    roll: f32,
    age: Duration,
}

impl Flash {
    fn scale(&self) -> f32 {
        let life = self.style.lifetime.as_secs_f32();
        self.style.size * (1.0 - self.age.as_secs_f32() / life).clamp(0.0, 1.0)
    }
}

/// A mark: fixed lifetime, full size until its fade, then shrinking to nothing.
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
        let hold = self.style.lifetime.saturating_sub(self.style.fade);
        if self.age <= hold {
            return self.style.size;
        }
        let left = self.style.lifetime.saturating_sub(self.age).as_secs_f32();
        self.style.size * (left / self.style.fade.as_secs_f32()).clamp(0.0, 1.0)
    }
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

/// Which built-in mesh an effect draws, in the order of the reserved ids.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Kite,
    Star,
    Quad,
}

impl Shape {
    const COUNT: usize = Shape::Quad as usize + 1;

    fn id(self) -> WorldMeshId {
        WorldMeshId(EFFECT_MESH_IDS_FROM + self as u64)
    }

    fn mesh(self) -> WorldMesh {
        match self {
            Shape::Kite => streak_mesh(),
            Shape::Star => star_mesh(),
            Shape::Quad => quad_mesh(),
        }
    }
}

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    uploaded: [bool; Shape::COUNT],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            uploaded: [false; Shape::COUNT],
        }
    }
}

impl Effects {
    /// Start a streak. At the quality's cap the oldest flash or mark makes room; when the
    /// cap is full of streaks the handle is inert: never stored, so placing or ending it
    /// does nothing. Streaks are never evicted to make room.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        let handle = self.alloc_handle();
        if self.store.len() < self.cap || self.drop_oldest_fixed_lifetime() {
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

    /// Spawn a flash at `at`: a camera-facing star, rolled by `roll` radians, that shrinks
    /// linearly over its lifetime and then goes by itself.
    ///
    /// Nothing spawns for a non-finite or non-positive size, a zero lifetime, a
    /// non-finite position or roll, or when the cap is full of streaks.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if is_spawnable(at, roll, style.size, style.lifetime) {
            self.spawn(Effect::Flash(Flash {
                style,
                at,
                roll,
                age: Duration::ZERO,
            }));
        }
    }

    /// Spawn a mark at `at`, a flat square lying along `normal` (any length but not zero),
    /// rolled by `roll` radians and lifted by [`MARK_OFFSET`]. It keeps its full size until
    /// `lifetime - fade` (a fade longer than the lifetime counts as the lifetime), shrinks
    /// to nothing at `lifetime` and then goes by itself.
    ///
    /// Nothing spawns for a zero or non-finite normal, a non-finite or non-positive size,
    /// a zero lifetime, a non-finite position or roll, or when the cap is full of streaks.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, mut style: MarkStyle) {
        style.fade = style.fade.min(style.lifetime);
        if !is_spawnable(at, roll, style.size, style.lifetime) {
            return;
        }
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        self.spawn(Effect::Mark(Mark {
            style,
            at,
            normal,
            roll,
            age: Duration::ZERO,
        }));
    }

    /// Store a fixed-lifetime effect. At the cap the oldest fixed-lifetime effect makes
    /// room; with none to drop the spawn is refused.
    fn spawn(&mut self, effect: Effect) {
        if self.store.len() >= self.cap && !self.drop_oldest_fixed_lifetime() {
            return;
        }
        let handle = self.alloc_handle();
        self.store.insert(handle, effect);
    }

    fn alloc_handle(&mut self) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        handle
    }

    /// Drop the lowest-handle flash or mark. Returns whether that leaves room under the cap.
    fn drop_oldest_fixed_lifetime(&mut self) -> bool {
        let oldest = self
            .store
            .iter()
            .find(|(_, effect)| !matches!(effect, Effect::Streak(_)))
            .map(|(handle, _)| *handle);
        let Some(oldest) = oldest else {
            return false;
        };
        self.store.remove(&oldest);
        self.store.len() < self.cap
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
    /// `max_age` and drop the finished effects.
    pub fn advance(&mut self, dt: Duration) {
        self.store.retain(|_, effect| match effect {
            Effect::Streak(streak) => {
                streak.age += dt;
                if streak.age >= streak.style.max_age {
                    streak.ended_at.get_or_insert(streak.style.max_age);
                }
                !streak.finished_fading()
            }
            Effect::Flash(flash) => {
                flash.age += dt;
                flash.age < flash.style.lifetime
            }
            Effect::Mark(mark) => {
                mark.age += dt;
                mark.age < mark.style.lifetime
            }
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
    /// unshadowed, facing `eye` where they face it.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let drawn = match effect {
                Effect::Streak(streak) => {
                    let placed = std::mem::take(&mut streak.placed_this_frame);
                    let heading = streak.heading;
                    heading
                        .filter(|_| placed || streak.ended_at.is_some())
                        .and_then(|heading| {
                            let width = streak.style.width * streak.width_scale();
                            streak_transform(streak.head, heading, streak.style.length, width, eye)
                        })
                        .map(|transform| (Shape::Kite, transform, streak.style.material))
                }
                Effect::Flash(flash) => flash_transform(flash.at, flash.roll, flash.scale(), eye)
                    .map(|transform| (Shape::Star, transform, flash.style.material)),
                Effect::Mark(mark) => Some((
                    Shape::Quad,
                    mark_transform(mark.at, mark.normal, mark.roll, mark.scale()),
                    mark.style.material,
                )),
            };
            if let Some((shape, transform, material)) = drawn {
                if !std::mem::replace(&mut self.uploaded[shape as usize], true) {
                    meshes.upsert_movable(shape.id(), shape.mesh());
                }
                meshes.place_unshadowed(shape.id(), transform, material);
            }
        }
    }
}

/// Whether a flash or mark with these inputs can be drawn at all.
fn is_spawnable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// A four-point star in the XY plane, tips on the axes at unit distance, counter-clockwise
/// seen from +Z.
fn star_mesh() -> WorldMesh {
    WorldMesh::new(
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
        vec![[0.0, 0.0, 1.0]; 8],
        vec![1.0; 8],
        vec![[1.0; 3]; 8],
        vec![1.0; 8],
        vec![0; 8],
        vec![7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, 1, 3, 5, 1, 5, 7],
    )
    .expect("the star's channels are all eight vertices long and its indices are in range")
}

/// A unit square centred on the origin in the XY plane, counter-clockwise seen from +Z.
fn quad_mesh() -> WorldMesh {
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
    .expect("the quad's channels are all four vertices long and its indices are in range")
}

/// The unit axes `(x, y)` perpendicular to the unit `z`, turned by `roll` about it, so that
/// `x × y = z`.
fn rolled_basis(z: Vec3, roll: f32) -> (Vec3, Vec3) {
    let x = z.any_orthonormal_vector();
    let y = z.cross(x);
    let (sin, cos) = roll.sin_cos();
    (x * cos + y * sin, y * cos - x * sin)
}

/// Where a flash of `scale` is drawn at `at` so that it faces `eye`; `None` when the eye
/// is on it or the scale is not positive.
fn flash_transform(at: Vec3, roll: f32, scale: f32, eye: Vec3) -> Option<Affine3A> {
    if !eye.is_finite() || scale <= 0.0 {
        return None;
    }
    let toward_eye = (eye - at).try_normalize()?;
    let (x, y) = rolled_basis(toward_eye, roll);
    Some(Affine3A::from_cols(
        (x * scale).into(),
        (y * scale).into(),
        (toward_eye * scale).into(),
        at.into(),
    ))
}

/// Where a mark of `scale` is drawn on the surface at `at` with unit `normal`.
fn mark_transform(at: Vec3, normal: Vec3, roll: f32, scale: f32) -> Affine3A {
    let (x, y) = rolled_basis(normal, roll);
    Affine3A::from_cols(
        (x * scale).into(),
        (y * scale).into(),
        normal.into(),
        (at + normal * MARK_OFFSET).into(),
    )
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

    impl Rig {
        /// One frame's draw as `(mesh positions, instance)`, the mesh being the one
        /// the instance was queued against.
        fn frame_meshes(&mut self, eye: Vec3) -> Vec<(Vec<[f32; 3]>, InstanceGpu)> {
            self.effects.draw(&mut self.meshes, eye);
            self.meshes.flush(&mut self.backend);
            let drawn = self
                .meshes
                .unshadowed_draws()
                .map(|(handle, instance)| {
                    let index = usize::try_from(handle).expect("small handle") - 1;
                    (self.backend.registered[index].0.clone(), instance)
                })
                .collect();
            self.meshes.clear_placements();
            drawn
        }
    }

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    /// The local-space `(min, max)` along X of a mesh.
    fn x_extent(positions: &[[f32; 3]]) -> (f32, f32) {
        positions.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p[0]), hi.max(p[0]))
        })
    }

    /// Where the mesh's local centroid lands in the world.
    fn world_centroid(positions: &[[f32; 3]], instance: &InstanceGpu) -> Vec3 {
        let count = u16::try_from(positions.len()).expect("few vertices");
        let sum: Vec3 = positions.iter().map(|p| Vec3::from(*p)).sum();
        let c = sum / f32::from(count);
        translation(instance)
            + x_axis(instance) * c.x
            + y_axis(instance) * c.y
            + z_axis(instance) * c.z
    }

    /// How wide a drawn quad is along its own X edge.
    fn side(positions: &[[f32; 3]], instance: &InstanceGpu) -> f32 {
        let (lo, hi) = x_extent(positions);
        x_axis(instance).length() * (hi - lo)
    }

    fn flash_style(size: f32, lifetime_ms: u64) -> FlashStyle {
        FlashStyle::new(size, 3, ms(lifetime_ms))
    }

    fn mark_style(size: f32, lifetime_ms: u64, fade_ms: u64) -> MarkStyle {
        MarkStyle::new(size, 4, ms(lifetime_ms), ms(fade_ms))
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::new(1.0, 2.0, 3.0), 0.0, flash_style(0.4, 50));

        let full = rig.frame_meshes(EYE);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].0.len(), 8, "a four-point star is eight vertices");
        assert!((x_axis(&full[0].1).length() - 0.4).abs() < EPS);
        assert_eq!(full[0].1.material, 3);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));
        let half = rig.frame_meshes(EYE);
        assert_eq!(half.len(), 1);
        assert!(
            (x_axis(&half[0].1).length() - 0.2).abs() < EPS,
            "half size, got {}",
            x_axis(&half[0].1).length()
        );
        assert_near(translation(&half[0].1), Vec3::new(1.0, 2.0, 3.0));

        rig.effects.advance(ms(25));
        assert!(rig.frame_meshes(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let toward_eye = (EYE - at).normalize();
        let mut unrolled = Rig::new();
        unrolled.effects.flash(at, 0.0, flash_style(0.4, 50));
        let mut rolled = Rig::new();
        rolled
            .effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, 50));

        let plain = unrolled.frame(EYE);
        let turned = rolled.frame(EYE);

        assert_eq!(plain.len(), 1);
        assert_eq!(turned.len(), 1);
        for instance in [&plain[0], &turned[0]] {
            assert_near(translation(instance), at);
            assert_near(
                x_axis(instance).cross(y_axis(instance)).normalize(),
                toward_eye,
            );
            assert!(x_axis(instance).dot(y_axis(instance)).abs() < EPS);
            assert!((x_axis(instance).length() - 0.4).abs() < EPS);
            assert!((y_axis(instance).length() - 0.4).abs() < EPS);
        }
        assert!(
            x_axis(&plain[0]).dot(x_axis(&turned[0])).abs() < EPS,
            "a quarter-turn roll turns the star in its plane"
        );
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(4.0, 1.0, -2.0);
        let normal = Vec3::new(0.0, 0.6, 0.8);
        let mut rig = Rig::new();
        rig.effects
            .mark(at, normal, 0.7, mark_style(0.2, 10_000, 1_000));

        let drawn = rig.frame_meshes(EYE);

        assert_eq!(drawn.len(), 1);
        let (positions, instance) = &drawn[0];
        assert_eq!(positions.len(), 4, "a quad");
        assert!((side(positions, instance) - 0.2).abs() < EPS);
        assert_near(z_axis(instance).normalize(), normal);
        assert_near(
            world_centroid(positions, instance),
            at + normal * MARK_OFFSET,
        );
        assert!(
            x_axis(instance).dot(normal).abs() < EPS,
            "flat on the surface"
        );
        assert!(
            y_axis(instance).dot(normal).abs() < EPS,
            "flat on the surface"
        );
        assert!(x_axis(instance).dot(y_axis(instance)).abs() < EPS);
        assert_eq!(instance.material, 4);
        let ys: Vec<f32> = positions.iter().map(|p| p[1]).collect();
        let y_span = ys.iter().copied().fold(f32::MIN, f32::max)
            - ys.iter().copied().fold(f32::MAX, f32::min);
        assert!(
            (y_axis(instance).length() * y_span - 0.2).abs() < EPS,
            "square"
        );
        for p in positions {
            let world = translation(instance)
                + x_axis(instance) * p[0]
                + y_axis(instance) * p[1]
                + z_axis(instance) * p[2];
            assert!(
                ((world - at).dot(normal) - MARK_OFFSET).abs() < EPS,
                "every vertex sits one mark offset above the surface plane"
            );
        }

        let mut turned = Rig::new();
        turned.effects.mark(
            at,
            normal,
            0.7 + std::f32::consts::FRAC_PI_2,
            mark_style(0.2, 10_000, 1_000),
        );
        let quarter = turned.frame(EYE);
        assert_eq!(quarter.len(), 1);
        assert!(
            x_axis(instance).dot(x_axis(&quarter[0])).abs() < EPS,
            "a quarter-turn roll turns the mark in its plane"
        );
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 10_000, 1_000));

        let start = rig.frame_meshes(EYE);
        rig.effects.advance(Duration::from_secs(9));
        let held = rig.frame_meshes(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame_meshes(EYE);
        let live_at_half = rig.effects.live();
        rig.effects.advance(ms(500));
        let gone = rig.frame_meshes(EYE);

        assert_eq!(start.len(), 1);
        assert!((side(&start[0].0, &start[0].1) - 0.2).abs() < EPS);
        assert_eq!(held.len(), 1);
        assert!(
            (side(&held[0].0, &held[0].1) - 0.2).abs() < EPS,
            "full size at 9 s"
        );
        assert_eq!(half.len(), 1);
        assert!(
            (side(&half[0].0, &half[0].1) - 0.1).abs() < EPS,
            "half size at 9.5 s"
        );
        assert_eq!(live_at_half, 1);
        assert!(gone.is_empty(), "gone at 10 s");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        assert_eq!(rig.effects.live(), 32);
        let centres: Vec<f32> = rig
            .frame_meshes(EYE)
            .iter()
            .map(|(positions, instance)| world_centroid(positions, instance).x.round())
            .collect();
        assert_eq!(centres.len(), 32);
        assert!(!centres.contains(&0.0), "the oldest mark is dropped");
        assert!(centres.contains(&1.0), "the next oldest stays");
        assert!(centres.contains(&100.0), "the new mark is live");
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects
            .mark(Vec3::ZERO, Vec3::Z, 0.0, mark_style(0.2, 10_000, 1_000));
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));

        assert_eq!(rig.effects.live(), 32);
        for (i, handle) in handles.iter().enumerate() {
            let x = f32::from(u8::try_from(i).expect("few"));
            rig.effects
                .place_streak(*handle, Vec3::new(x, 0.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(
            drawn.len(),
            32,
            "every streak stays and no mark or flash draws"
        );
        assert!(
            drawn.iter().all(|i| i.material == 0),
            "every draw is a streak"
        );
        let mut heads: Vec<f32> = drawn.iter().map(|i| head_of(i).x.round()).collect();
        heads.sort_by(f32::total_cmp);
        let expected: Vec<f32> = (0..32u8).map(f32::from).collect();
        assert_eq!(heads, expected, "exactly the 32 streaks");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 10_000, 1_000));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn the_same_spawns_and_advances_draw_identical_frames_deterministically() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.4, flash_style(0.4, 50));
            rig.effects.mark(
                Vec3::new(-2.0, 0.0, 5.0),
                Vec3::new(0.0, 0.6, 0.8),
                1.1,
                mark_style(0.2, 10_000, 1_000),
            );
            let mut frames = vec![rig.frame(EYE)];
            rig.effects.advance(ms(20));
            frames.push(rig.frame(EYE));
            frames
        };

        let first = run();
        let second = run();

        assert_eq!(first.len(), second.len());
        assert_eq!(first[0].len(), 2, "a flash and a mark draw");
        assert_eq!(first[1].len(), 2);
        for (frame_a, frame_b) in first.iter().zip(&second) {
            assert_eq!(frame_a.len(), frame_b.len());
            for (a, b) in frame_a.iter().zip(frame_b) {
                assert_eq!(a.model, b.model);
                assert_eq!(a.material, b.material);
            }
        }
    }

    fn any_normal() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::NEG_X),
            Just(Vec3::Y),
            Just(Vec3::NEG_Y),
            Just(Vec3::Z),
            Just(Vec3::NEG_Z),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                .prop_filter_map("a direction needs length", |(x, y, z)| {
                    Vec3::new(x, y, z).try_normalize()
                }),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in any_normal(),
            roll in -7.0f32..7.0,
        ) {
            let mut rig = Rig::new();
            rig.effects
                .mark(Vec3::new(1.0, 2.0, 3.0), normal, roll, mark_style(1.0, 10_000, 1_000));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let basis = [x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0])];
            for column in &drawn[0].model {
                prop_assert!(column.iter().all(|v| v.is_finite()));
            }
            for (i, v) in basis.iter().enumerate() {
                prop_assert!((v.length() - 1.0).abs() < 1e-3, "axis {i} is unit");
                for w in &basis[i + 1..] {
                    prop_assert!(v.dot(*w).abs() < 1e-3, "axes are orthogonal");
                }
            }
            prop_assert!((basis[2] - normal).length() < 1e-3, "Z is the normal");
            prop_assert!(
                basis[0].cross(basis[1]).dot(normal) > 0.0,
                "X x Y points along the normal"
            );
        }
    }

    /// Whether `mesh` is flat in Z and every triangle is counter-clockwise seen from +Z.
    fn assert_flat_and_ccw(positions: &[[f32; 3]], indices: &[u32]) {
        assert!(
            positions.iter().all(|p| p[2] == 0.0),
            "every vertex has z = 0"
        );
        assert!(!indices.is_empty());
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn the_star_and_quad_meshes_are_flat_and_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));
        rig.effects
            .mark(Vec3::X, Vec3::Y, 0.0, mark_style(0.2, 10_000, 1_000));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 2);
        assert_eq!(rig.backend.registered.len(), 2, "a star and a quad");
        let mut sizes: Vec<usize> = rig.backend.registered.iter().map(|m| m.0.len()).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [4, 8]);
        for (positions, indices) in &rig.backend.registered {
            assert_flat_and_ccw(positions, indices);
        }
    }

    #[test]
    fn each_effect_draws_against_its_own_mesh() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(handle, Vec3::new(5.0, 0.0, 0.0), Vec3::X);
        rig.effects
            .flash(Vec3::new(0.0, 5.0, 0.0), 0.0, flash_style(0.4, 50));
        rig.effects.mark(
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        let drawn = rig.frame_meshes(EYE);

        assert_eq!(drawn.len(), 3);
        for (positions, instance) in &drawn {
            let expected = match instance.material {
                0 => 4,
                3 => 8,
                4 => 4,
                other => panic!("unexpected material {other}"),
            };
            assert_eq!(positions.len(), expected, "material {}", instance.material);
        }
        let star = drawn
            .iter()
            .find(|(_, i)| i.material == 3)
            .expect("a flash drew");
        let quad = drawn
            .iter()
            .find(|(_, i)| i.material == 4)
            .expect("a mark drew");
        let kite = drawn
            .iter()
            .find(|(_, i)| i.material == 0)
            .expect("a streak drew");
        assert_near(translation(&star.1), Vec3::new(0.0, 5.0, 0.0));
        assert_near(
            world_centroid(&quad.0, &quad.1),
            Vec3::new(0.0, 0.0, 5.0 + MARK_OFFSET),
        );
        assert_near(head_of(&kite.1), Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(rig.backend.registered.len(), 3, "three distinct meshes");
    }

    #[test]
    fn a_full_cap_with_streaks_drops_the_oldest_fixed_lifetime_effect_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streaks: Vec<EffectHandle> = (0..3)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        rig.effects
            .flash(Vec3::new(0.0, 7.0, 0.0), 0.0, flash_style(0.4, 5_000));
        for i in 0..28u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        assert_eq!(rig.effects.live(), 32);
        for (i, handle) in streaks.iter().enumerate() {
            let head = Vec3::new(f32::from(u8::try_from(i).expect("few")), 0.0, 50.0);
            rig.effects.place_streak(*handle, head, Vec3::X);
        }
        let drawn = rig.frame_meshes(EYE);
        assert_eq!(drawn.len(), 32);
        let streak_draws = drawn.iter().filter(|(_, i)| i.material == 0).count();
        assert_eq!(streak_draws, 3, "every streak stays");
        let flashes = drawn.iter().filter(|(_, i)| i.material == 3).count();
        assert_eq!(
            flashes, 0,
            "the oldest fixed-lifetime effect, the flash, is dropped"
        );
        let mark_xs: Vec<f32> = drawn
            .iter()
            .filter(|(_, i)| i.material == 4)
            .map(|(p, i)| world_centroid(p, i).x.round())
            .collect();
        assert_eq!(mark_xs.len(), 29);
        assert!(mark_xs.contains(&0.0), "the older marks stay");
        assert!(mark_xs.contains(&100.0), "the new mark is live");
    }

    #[test]
    fn a_flash_drawn_from_a_second_eye_in_a_later_frame_faces_that_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let second_eye = Vec3::new(-8.0, 1.0, 12.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, 50));
        let first = rig.frame(EYE);
        rig.effects.advance(ms(10));

        let later = rig.frame(second_eye);

        assert_eq!(first.len(), 1);
        assert_eq!(later.len(), 1);
        assert_near(
            x_axis(&later[0]).cross(y_axis(&later[0])).normalize(),
            (second_eye - at).normalize(),
        );
        assert_near(translation(&later[0]), at);
    }

    /// The rounded world X of every drawn mark (material 4).
    fn mark_xs(drawn: &[(Vec<[f32; 3]>, InstanceGpu)]) -> Vec<f32> {
        drawn
            .iter()
            .filter(|(_, i)| i.material == 4)
            .map(|(p, i)| world_centroid(p, i).x.round())
            .collect()
    }

    /// The rounded head X of every drawn streak (material 0), sorted.
    fn streak_head_xs(drawn: &[(Vec<[f32; 3]>, InstanceGpu)]) -> Vec<f32> {
        let mut xs: Vec<f32> = drawn
            .iter()
            .filter(|(_, i)| i.material == 0)
            .map(|(_, i)| head_of(i).x.round())
            .collect();
        xs.sort_by(f32::total_cmp);
        xs
    }

    #[test]
    fn a_mark_with_a_long_normal_draws_with_a_unit_z_at_the_unit_offset() {
        let at = Vec3::new(2.0, 3.0, 4.0);
        let mut rig = Rig::new();
        rig.effects.mark(
            at,
            Vec3::new(0.0, 0.0, 5.0),
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        let drawn = rig.frame_meshes(EYE);

        assert_eq!(drawn.len(), 1);
        let (positions, instance) = &drawn[0];
        assert!((z_axis(instance).length() - 1.0).abs() < EPS);
        assert_near(z_axis(instance), Vec3::Z);
        assert_near(
            world_centroid(positions, instance),
            at + Vec3::Z * MARK_OFFSET,
        );
        assert!((side(positions, instance) - 0.2).abs() < EPS);
    }

    #[test]
    fn a_mark_with_a_zero_nan_or_infinite_normal_or_a_nan_position_spawns_nothing() {
        let bad_normals = [
            Vec3::ZERO,
            Vec3::splat(f32::NAN),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
        ];
        for normal in bad_normals {
            let mut rig = Rig::new();

            rig.effects
                .mark(Vec3::ZERO, normal, 0.0, mark_style(0.2, 10_000, 1_000));

            assert_eq!(rig.effects.live(), 0, "normal {normal}");
            assert!(rig.frame(EYE).is_empty());
        }
        let mut rig = Rig::new();

        rig.effects.mark(
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_at_the_eye_draws_nothing_but_stays_live_until_its_lifetime_ends() {
        let mut rig = Rig::new();
        rig.effects.flash(EYE, 0.0, flash_style(0.4, 50));

        let drawn = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let later = rig.frame(EYE);
        let live_midway = rig.effects.live();
        rig.effects.advance(ms(25));

        assert!(drawn.is_empty());
        assert!(later.is_empty());
        assert_eq!(live_midway, 1, "still live");
        assert_eq!(rig.effects.live(), 0, "gone when its lifetime ends");
    }

    #[test]
    fn a_mark_with_no_fade_holds_full_size_until_its_lifetime_then_is_gone() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 1_000, 0));

        rig.effects.advance(ms(999));
        let held = rig.frame_meshes(EYE);
        rig.effects.advance(ms(1));
        let gone = rig.frame_meshes(EYE);

        assert_eq!(held.len(), 1);
        assert!((side(&held[0].0, &held[0].1) - 0.2).abs() < EPS);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_mark_whose_fade_exceeds_its_lifetime_shrinks_from_the_start_without_nan() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 1_000, 2_000));

        rig.effects.advance(ms(500));
        let drawn = rig.frame_meshes(EYE);

        assert_eq!(drawn.len(), 1);
        let width = side(&drawn[0].0, &drawn[0].1);
        assert!(width.is_finite());
        assert!(width > 0.0 && width < 0.2, "shrinking, got {width}");
        assert!(drawn[0].1.model.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn lowering_quality_over_the_cap_never_lets_spawns_grow_the_store() {
        let mut rig = Rig::new();
        for i in 0..40u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        assert_eq!(rig.effects.live(), 40);
        rig.effects.set_quality(1);

        let mut previous = rig.effects.live();
        for i in 0..11u8 {
            rig.effects.mark(
                Vec3::new(100.0 + f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );

            let now = rig.effects.live();
            assert!(now <= previous, "spawn {i}: {now} grew from {previous}");
            assert!(now <= 40);
            previous = now;
        }
    }

    #[test]
    fn a_mixed_store_at_the_cap_evicts_the_flash_then_the_oldest_mark_and_keeps_streaks() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let first_streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .flash(Vec3::new(0.0, 9.0, 0.0), 0.0, flash_style(0.4, 5_000));
        rig.effects.mark(
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );
        let second_streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.mark(
            Vec3::new(20.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );
        for i in 0..27u8 {
            rig.effects.mark(
                Vec3::new(30.0 + f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        assert_eq!(rig.effects.live(), 32);
        let place = |rig: &mut Rig| {
            rig.effects
                .place_streak(first_streak, Vec3::new(1.0, 0.0, 50.0), Vec3::X);
            rig.effects
                .place_streak(second_streak, Vec3::new(2.0, 0.0, 50.0), Vec3::X);
        };

        rig.effects.mark(
            Vec3::new(200.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );
        place(&mut rig);
        let after_first = rig.frame_meshes(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert!(
            after_first.iter().all(|(_, i)| i.material != 3),
            "the flash went first"
        );
        assert!(
            mark_xs(&after_first).contains(&10.0),
            "the oldest mark stays"
        );
        assert_eq!(streak_head_xs(&after_first), [1.0, 2.0]);

        rig.effects.mark(
            Vec3::new(201.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );
        place(&mut rig);
        let after_second = rig.frame_meshes(EYE);

        assert_eq!(rig.effects.live(), 32);
        let xs = mark_xs(&after_second);
        assert!(!xs.contains(&10.0), "then the oldest mark");
        assert!(xs.contains(&20.0));
        assert!(xs.contains(&200.0) && xs.contains(&201.0));
        assert_eq!(streak_head_xs(&after_second), [1.0, 2.0]);
    }

    #[test]
    fn a_spawn_after_the_oldest_flash_expires_evicts_nothing() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        rig.effects
            .flash(Vec3::new(0.0, 9.0, 0.0), 0.0, flash_style(0.4, 50));
        for i in 0..31u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        assert_eq!(rig.effects.live(), 32);
        rig.effects.advance(ms(50));
        assert_eq!(rig.effects.live(), 31, "the flash expired");

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        assert_eq!(rig.effects.live(), 32);
        let xs = mark_xs(&rig.frame_meshes(EYE));
        assert_eq!(xs.len(), 32);
        assert!(xs.contains(&0.0), "no mark was evicted");
        assert!(xs.contains(&100.0));
    }

    #[test]
    fn a_mark_scales_by_the_fraction_of_its_fade_left() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 10_000, 4_000));

        rig.effects.advance(Duration::from_secs(8));
        let at_eight = rig.frame_meshes(EYE);
        rig.effects.advance(Duration::from_secs(1));
        let at_nine = rig.frame_meshes(EYE);

        assert_eq!(at_eight.len(), 1);
        assert!((side(&at_eight[0].0, &at_eight[0].1) - 0.1).abs() < EPS);
        assert_eq!(at_nine.len(), 1);
        assert!((side(&at_nine[0].0, &at_nine[0].1) - 0.05).abs() < EPS);
    }

    #[test]
    fn the_star_and_quad_take_the_second_and_third_reserved_mesh_ids() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 5_000));
        rig.effects
            .mark(Vec3::X, Vec3::Y, 0.0, mark_style(0.2, 10_000, 1_000));
        assert_eq!(rig.frame_meshes(EYE).len(), 2);

        rig.meshes.remove(WorldMeshId(EFFECT_MESH_IDS_FROM + 1));
        let without_star = rig.frame_meshes(EYE);
        rig.meshes.remove(WorldMeshId(EFFECT_MESH_IDS_FROM + 2));
        let without_either = rig.frame_meshes(EYE);

        assert_eq!(without_star.len(), 1);
        assert_eq!(without_star[0].1.material, 4, "only the mark is left");
        assert!(without_either.is_empty());
    }

    #[test]
    fn a_spawn_that_leaves_the_store_at_the_cap_after_one_eviction_is_refused() {
        let mut rig = Rig::new();
        for i in 0..33u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 33);

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Z,
            0.0,
            mark_style(0.2, 10_000, 1_000),
        );

        assert_eq!(rig.effects.live(), 32);
        let xs = mark_xs(&rig.frame_meshes(EYE));
        assert!(!xs.contains(&0.0), "the oldest was dropped");
        assert!(!xs.contains(&100.0), "and the new mark was refused");
    }

    #[test]
    fn flash_transform_rejects_a_non_positive_scale_or_a_non_finite_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);

        for scale in [0.0, -0.4] {
            assert!(
                flash_transform(at, 0.3, scale, EYE).is_none(),
                "scale {scale}"
            );
        }
        for eye in [
            Vec3::splat(f32::NAN),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
            Vec3::new(0.0, f32::NEG_INFINITY, 0.0),
        ] {
            assert!(flash_transform(at, 0.3, 0.4, eye).is_none(), "eye {eye}");
        }
        assert!(
            flash_transform(at, 0.3, 0.4, at).is_none(),
            "eye on the flash"
        );
    }

    #[test]
    fn flash_transform_scales_every_axis_uniformly_and_keeps_z_toward_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let toward_eye = (EYE - at).normalize();

        for scale in [0.2, 0.4, 2.5] {
            let transform = flash_transform(at, 0.9, scale, EYE).expect("a valid flash");

            let x = Vec3::from(transform.matrix3.x_axis);
            let y = Vec3::from(transform.matrix3.y_axis);
            let z = Vec3::from(transform.matrix3.z_axis);
            assert!((x.length() - scale).abs() < EPS, "x at scale {scale}");
            assert!((y.length() - scale).abs() < EPS, "y at scale {scale}");
            assert!((z.length() - scale).abs() < EPS, "z at scale {scale}");
            assert_near(z, toward_eye * scale);
            assert!(x.cross(y).dot(z) > 0.0, "X x Y is aligned with Z");
            assert_near(Vec3::from(transform.translation), at);
        }
    }

    #[test]
    fn a_streak_at_a_cap_full_of_marks_drops_the_oldest_mark_and_draws() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_style(0.2, 10_000, 1_000),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(handle, Vec3::new(100.0, 0.0, 50.0), Vec3::X);

        assert_eq!(rig.effects.live(), 32);
        let drawn = rig.frame_meshes(EYE);
        assert_eq!(streak_head_xs(&drawn), [100.0], "the streak draws");
        let xs = mark_xs(&drawn);
        assert_eq!(xs.len(), 31);
        assert!(!xs.contains(&0.0), "the oldest mark is gone");
        assert!(xs.contains(&1.0));
    }

    #[test]
    fn a_mark_whose_fade_exceeds_its_lifetime_shrinks_from_full_size_at_spawn() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 1_000, 2_000));

        let start = rig.frame_meshes(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame_meshes(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame_meshes(EYE);

        assert_eq!(start.len(), 1);
        assert!((side(&start[0].0, &start[0].1) - 0.2).abs() < EPS);
        assert_eq!(half.len(), 1);
        assert!((side(&half[0].0, &half[0].1) - 0.1).abs() < EPS);
        assert!(gone.is_empty());
    }

    #[test]
    fn a_zero_lifetime_flash_or_a_zero_size_mark_spawns_nothing() {
        let mut rig = Rig::new();

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 0));
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.0, 50));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.0, 10_000, 1_000));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, 0, 0));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }
}
