//! Engine-drawn effects: streaks a game starts, places by handle every frame and ends, and
//! fire-and-forget flashes and marks it only spawns. The engine owns their life, fade,
//! cap and unshadowed draw.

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
        remaining_fraction(self.age.saturating_sub(ended_at), self.style.fade)
    }

    fn finished_fading(&self) -> bool {
        self.ended_at
            .is_some_and(|ended_at| self.age.saturating_sub(ended_at) >= self.style.fade)
    }

    fn advance(&mut self, dt: Duration) {
        self.age += dt;
        if self.age >= self.style.max_age {
            self.ended_at.get_or_insert(self.style.max_age);
        }
    }

    /// The transform to draw this frame, if it was placed or is fading.
    fn drawn(&mut self, eye: Vec3) -> Option<Affine3A> {
        let placed = std::mem::take(&mut self.placed_this_frame);
        if !placed && self.ended_at.is_none() {
            return None;
        }
        let width = self.style.width * self.width_scale();
        streak_transform(self.head, self.heading?, self.style.length, width, eye)
    }
}

/// A flash: a camera-facing star that shrinks to nothing over its lifetime.
#[derive(Debug)]
struct Flash {
    at: Vec3,
    roll: f32,
    style: FlashStyle,
    age: Duration,
}

impl Flash {
    fn drawn(&self, eye: Vec3) -> Affine3A {
        let facing = (eye - self.at).try_normalize().unwrap_or(Vec3::Z);
        let scale = self.style.size * remaining_fraction(self.age, self.style.lifetime);
        oriented(self.at, facing, self.roll, scale)
    }
}

/// A mark: a quad lying on a surface, full size then shrinking out in its fade.
#[derive(Debug)]
struct Mark {
    at: Vec3,
    /// Unit surface normal.
    normal: Vec3,
    roll: f32,
    style: MarkStyle,
    age: Duration,
}

impl Mark {
    fn drawn(&self) -> Affine3A {
        let until_gone = self.style.lifetime.saturating_sub(self.age);
        let scale = if until_gone >= self.style.fade {
            1.0
        } else {
            remaining_fraction(self.style.fade.saturating_sub(until_gone), self.style.fade)
        };
        oriented(
            self.at + self.normal * MARK_OFFSET,
            self.normal,
            self.roll,
            self.style.size * scale,
        )
    }
}

/// Whether a flash or mark with these inputs can ever draw a finite, non-empty instance.
fn drawable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// `1` at `age` zero falling linearly to `0` at `lifetime`.
fn remaining_fraction(age: Duration, lifetime: Duration) -> f32 {
    if lifetime.is_zero() {
        return 0.0;
    }
    (1.0 - age.as_secs_f32() / lifetime.as_secs_f32()).clamp(0.0, 1.0)
}

/// A square of side `scale` centred at `centre`, facing along the unit `facing` and turned
/// by `roll` radians about it.
fn oriented(centre: Vec3, facing: Vec3, roll: f32, scale: f32) -> Affine3A {
    let base_x = facing.any_orthonormal_vector();
    let base_y = facing.cross(base_x);
    let (sin, cos) = roll.sin_cos();
    let x = base_x * cos + base_y * sin;
    let y = base_y * cos - base_x * sin;
    Affine3A::from_cols(
        (x * scale).into(),
        (y * scale).into(),
        facing.into(),
        centre.into(),
    )
}

/// One entry of the effect store.
#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

impl Effect {
    /// Flashes and marks end on their own, so the cap may evict them; streaks it never does.
    fn is_fixed_lifetime(&self) -> bool {
        !matches!(self, Self::Streak(_))
    }

    fn advance(&mut self, dt: Duration) {
        match self {
            Self::Streak(streak) => streak.advance(dt),
            Self::Flash(flash) => flash.age += dt,
            Self::Mark(mark) => mark.age += dt,
        }
    }

    fn finished(&self) -> bool {
        match self {
            Self::Streak(streak) => streak.finished_fading(),
            Self::Flash(flash) => flash.age >= flash.style.lifetime,
            Self::Mark(mark) => mark.age >= mark.style.lifetime,
        }
    }

    /// The mesh, transform and material to draw this frame, if any.
    fn drawn(&mut self, eye: Vec3) -> Option<(MeshKind, Affine3A, u32)> {
        match self {
            Self::Streak(streak) => {
                Some((MeshKind::Streak, streak.drawn(eye)?, streak.style.material))
            }
            Self::Flash(flash) => Some((MeshKind::Flash, flash.drawn(eye), flash.style.material)),
            Self::Mark(mark) => Some((MeshKind::Mark, mark.drawn(), mark.style.material)),
        }
    }
}

/// The built-in meshes, each uploaded once under the reserved id at its offset.
#[derive(Debug, Clone, Copy)]
enum MeshKind {
    Streak,
    Flash,
    Mark,
}

impl MeshKind {
    const COUNT: usize = 3;

    fn index(self) -> usize {
        self as usize
    }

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

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    mesh_uploaded: [bool; MeshKind::COUNT],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; MeshKind::COUNT],
        }
    }
}

impl Effects {
    fn next_handle(&mut self) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        handle
    }

    fn streak_mut(&mut self, handle: EffectHandle) -> Option<&mut Streak> {
        match self.store.get_mut(&handle) {
            Some(Effect::Streak(streak)) => Some(streak),
            _ => None,
        }
    }

    /// Issue a handle and store `effect` under it. At the cap the oldest fixed-lifetime
    /// effect makes room; with none to drop, the effect is refused and the handle is
    /// inert: never stored.
    fn spawn(&mut self, effect: Effect) -> EffectHandle {
        let handle = self.next_handle();
        if self.store.len() >= self.cap {
            let oldest = self
                .store
                .iter()
                .find(|(_, effect)| effect.is_fixed_lifetime())
                .map(|(handle, _)| *handle);
            let Some(oldest) = oldest else {
                return handle;
            };
            self.store.remove(&oldest);
        }
        self.store.insert(handle, effect);
        handle
    }

    /// Start a streak. At the quality's cap the oldest flash or mark makes room; with only
    /// streaks live the handle is inert: never stored, so placing or ending it does
    /// nothing.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        self.spawn(Effect::Streak(Streak {
            style,
            head: Vec3::ZERO,
            heading: None,
            placed_this_frame: false,
            age: Duration::ZERO,
            ended_at: None,
        }))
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

    /// Start a flash at `at`: a star facing the eye, turned by `roll` radians, that shrinks
    /// linearly from `style.size` to nothing over `style.lifetime`. Nothing to place or
    /// end. At the cap it replaces the oldest flash or mark; if only streaks are live, or
    /// quality is off, it is refused. A non-finite point, roll or size, a size of zero or
    /// less, or a zero lifetime is refused too.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if !drawable(at, roll, style.size, style.lifetime) {
            return;
        }
        self.spawn(Effect::Flash(Flash {
            at,
            roll,
            style,
            age: Duration::ZERO,
        }));
    }

    /// Start a mark at `at`: a square `style.size` across lying along `normal` (any
    /// length; a zero or non-finite one refuses the spawn), lifted off the surface by
    /// [`MARK_OFFSET`] and turned by `roll` radians. It holds full size until `style.fade`
    /// before `style.lifetime`, then shrinks to nothing; a fade longer than the lifetime
    /// starts already shrunk, at `lifetime / fade` of its size. The cap and refusal rules
    /// are the flash's.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        if !drawable(at, roll, style.size, style.lifetime) {
            return;
        }
        self.spawn(Effect::Mark(Mark {
            at,
            normal,
            roll,
            style,
            age: Duration::ZERO,
        }));
    }

    /// Start the fade; the streak then draws at its last placement until it is gone.
    pub fn end(&mut self, handle: EffectHandle) {
        if let Some(streak) = self.streak_mut(handle) {
            streak.ended_at.get_or_insert(streak.age);
        }
    }

    /// Age every effect by the frame time, start the fade of any streak past its `max_age`
    /// and drop the finished ones.
    pub fn advance(&mut self, dt: Duration) {
        self.store.retain(|_, effect| {
            effect.advance(dt);
            !effect.finished()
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

    /// Place every streak placed this frame or fading, and every flash and mark, unshadowed;
    /// streaks and flashes face `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let Some((kind, transform, material)) = effect.drawn(eye) else {
                continue;
            };
            if !std::mem::replace(&mut self.mesh_uploaded[kind.index()], true) {
                meshes.upsert_movable(kind.id(), kind.mesh());
            }
            meshes.place_unshadowed(kind.id(), transform, material);
        }
    }
}

/// A four-point star in the XY plane, one unit tip to tip, counter-clockwise seen from +Z.
fn flash_mesh() -> WorldMesh {
    const INNER: f32 = 0.12;
    let positions = vec![
        [0.5, 0.0, 0.0],
        [INNER, INNER, 0.0],
        [0.0, 0.5, 0.0],
        [-INNER, INNER, 0.0],
        [-0.5, 0.0, 0.0],
        [-INNER, -INNER, 0.0],
        [0.0, -0.5, 0.0],
        [INNER, -INNER, 0.0],
    ];
    WorldMesh::new(
        positions,
        vec![[0.0, 0.0, 1.0]; 8],
        vec![1.0; 8],
        vec![[1.0; 3]; 8],
        vec![1.0; 8],
        vec![0; 8],
        // One triangle per tip between its two inner corners, then the inner square.
        vec![
            7, 0, 1, //
            1, 2, 3, //
            3, 4, 5, //
            5, 6, 7, //
            1, 3, 5, //
            1, 5, 7,
        ],
    )
    .expect("the star's channels are all eight vertices long and its indices are in range")
}

/// A unit square in the XY plane, counter-clockwise seen from +Z.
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
    .expect("the quad's channels are all four vertices long and its indices are in range")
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

        /// One frame's draw as `(backend mesh handle, instance)` pairs; handles count up
        /// from 1 in upload order, which is world-mesh-id order.
        fn frame_with_ids(&mut self, eye: Vec3) -> Vec<(u32, InstanceGpu)> {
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

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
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

    fn quick_mark() -> MarkStyle {
        mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1))
    }

    fn assert_len(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < EPS,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let fresh = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let gone = rig.frame(EYE);

        assert_eq!(fresh.len(), 1);
        assert_near(translation(&fresh[0]), at);
        assert_len(x_axis(&fresh[0]).length(), 0.4, "full width");
        assert_len(y_axis(&fresh[0]).length(), 0.4, "full height");
        assert_eq!(half.len(), 1, "drawn without being placed");
        assert_near(translation(&half[0]), at);
        assert_len(x_axis(&half[0]).length(), 0.2, "half width");
        assert_len(y_axis(&half[0]).length(), 0.2, "half height");
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_and_a_mark_carry_their_material() {
        let spawn_flash = |rig: &mut Rig, material| {
            rig.effects.flash(
                Vec3::ZERO,
                0.0,
                FlashStyle {
                    material,
                    ..flash_style(0.4, ms(50))
                },
            );
        };
        let spawn_mark = |rig: &mut Rig, material| {
            rig.effects.mark(
                Vec3::ZERO,
                Vec3::Y,
                0.0,
                MarkStyle {
                    material,
                    ..quick_mark()
                },
            );
        };

        let mut flash_rig = Rig::new();
        spawn_flash(&mut flash_rig, 5);
        let flash = flash_rig.frame(EYE);
        let mut mark_rig = Rig::new();
        spawn_mark(&mut mark_rig, 9);
        let mark = mark_rig.frame(EYE);

        assert_eq!(flash.len(), 1);
        assert_eq!(flash[0].material, 5);
        assert_eq!(mark.len(), 1);
        assert_eq!(mark[0].material, 9);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
        assert!(x.dot(y).abs() < EPS, "X and Y are perpendicular");
        assert_near(x.cross(y).normalize(), (EYE - at).normalize());
        assert_near(z, (EYE - at).normalize());
    }

    #[test]
    fn a_flash_follows_the_eye_each_frame() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        let first = rig.frame(Vec3::new(0.0, 0.0, 10.0));

        let second = rig.frame(Vec3::new(10.0, 0.0, 0.0));

        assert_near(z_axis(&first[0]), Vec3::Z);
        assert_near(z_axis(&second[0]), Vec3::X);
    }

    #[test]
    fn a_flash_roll_turns_it_about_the_eye_axis() {
        let eye = Vec3::new(0.0, 0.0, 10.0);
        let mut plain = Rig::new();
        plain
            .effects
            .flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        let mut rolled = Rig::new();
        rolled.effects.flash(
            Vec3::ZERO,
            std::f32::consts::FRAC_PI_2,
            flash_style(0.4, ms(50)),
        );

        let before = plain.frame(eye);
        let after = rolled.frame(eye);

        assert_near(x_axis(&after[0]), y_axis(&before[0]));
        assert_near(y_axis(&after[0]), -x_axis(&before[0]));
        assert_near(z_axis(&after[0]), z_axis(&before[0]));
    }

    #[test]
    fn the_flash_mesh_is_a_four_point_star_registered_once() {
        let mut rig = Rig::new();
        for _ in 0..3 {
            rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
            rig.frame(EYE);
        }

        assert_eq!(
            rig.backend.registered.len(),
            1,
            "one upload for any flashes"
        );
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8, "four tips and four inner corners");
        assert!(positions.iter().all(|p| p[2] == 0.0), "in the XY plane");
        for tip in [
            [0.5, 0.0, 0.0],
            [-0.5, 0.0, 0.0],
            [0.0, 0.5, 0.0],
            [0.0, -0.5, 0.0],
        ] {
            assert!(positions.contains(&tip), "a tip at {tip:?}");
        }
        let reach = positions
            .iter()
            .map(|p| p[0].abs().max(p[1].abs()))
            .fold(0.0, f32::max);
        assert_len(reach, 0.5, "the tips span one unit across");
        let non_tips: Vec<&[f32; 3]> = positions
            .iter()
            .filter(|p| {
                ![
                    [0.5, 0.0, 0.0],
                    [-0.5, 0.0, 0.0],
                    [0.0, 0.5, 0.0],
                    [0.0, -0.5, 0.0],
                ]
                .contains(*p)
            })
            .collect();
        assert_eq!(non_tips.len(), 4, "four non-tip vertices");
        for p in non_tips {
            assert!(
                Vec3::from(*p).length() < 0.5,
                "{p:?} is inside the tips: a star, not an octagon"
            );
        }
        assert!(!indices.is_empty() && indices.len() % 3 == 0);
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let mut rig = Rig::new();
        let at = Vec3::new(4.0, 1.0, -2.0);
        let normal = Vec3::new(0.0, 0.6, 0.8);
        rig.effects.mark(at, normal, 0.0, quick_mark());

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), at + normal * 0.01);
        assert_len(x_axis(&drawn[0]).length(), 0.2, "width");
        assert_len(y_axis(&drawn[0]).length(), 0.2, "height");
        assert!(x_axis(&drawn[0]).dot(y_axis(&drawn[0])).abs() < EPS);
        assert!(
            x_axis(&drawn[0]).dot(normal).abs() < EPS,
            "X is in the surface"
        );
        assert!(
            y_axis(&drawn[0]).dot(normal).abs() < EPS,
            "Y is in the surface"
        );
        assert_near(z_axis(&drawn[0]), normal);
        assert_near(
            x_axis(&drawn[0]).cross(y_axis(&drawn[0])).normalize(),
            normal,
        );
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let mut plain = Rig::new();
        plain.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, quick_mark());
        let mut rolled = Rig::new();
        rolled.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            std::f32::consts::FRAC_PI_2,
            quick_mark(),
        );

        let before = plain.frame(EYE);
        let after = rolled.frame(EYE);

        assert_near(x_axis(&after[0]), y_axis(&before[0]));
        assert_near(y_axis(&after[0]), -x_axis(&before[0]));
        assert_near(z_axis(&after[0]), Vec3::Y);
    }

    #[test]
    fn the_mark_mesh_is_a_unit_quad_wound_toward_plus_z_registered_once() {
        let mut rig = Rig::new();
        for _ in 0..3 {
            rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, quick_mark());
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "one upload for any marks");
        let (positions, indices) = &rig.backend.registered[0];
        let mut corners = positions.clone();
        corners.sort_by(|a, b| a.partial_cmp(b).expect("finite corners"));
        assert_eq!(
            corners,
            vec![
                [-0.5, -0.5, 0.0],
                [-0.5, 0.5, 0.0],
                [0.5, -0.5, 0.0],
                [0.5, 0.5, 0.0]
            ]
        );
        assert_eq!(indices.len(), 6, "a quad is two triangles");
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn a_flash_and_a_mark_register_two_distinct_meshes() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        let place = |rig: &mut Rig| {
            rig.effects
                .place_streak(streak, Vec3::new(0.0, 5.0, 0.0), Vec3::X);
            rig.effects
                .flash(Vec3::new(1.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(50)));
            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, quick_mark());
        };

        place(&mut rig);
        let first = rig.frame_with_ids(EYE);
        place(&mut rig);
        rig.frame_with_ids(EYE);

        let mut handles: Vec<u32> = first.iter().map(|(handle, _)| *handle).collect();
        handles.sort_unstable();
        assert_eq!(handles, vec![1, 2, 3], "three distinct meshes");
        let size_of = |handle: u32| {
            let (_, instance) = first
                .iter()
                .find(|(h, _)| *h == handle)
                .expect("an instance on that mesh");
            x_axis(instance).length()
        };
        assert_len(
            size_of(1),
            2.0,
            "the streak (id from) draws on the first mesh",
        );
        assert_len(size_of(2), 0.4, "the flash (id from + 1) on the second");
        assert_len(size_of(3), 0.2, "the mark (id from + 2) on the third");
        let vertex_counts: Vec<usize> = rig
            .backend
            .registered
            .iter()
            .map(|(p, _)| p.len())
            .collect();
        assert_eq!(vertex_counts, vec![4, 8, 4], "kite, star, quad: once each");
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        let at = Vec3::new(2.0, 0.0, 2.0);
        rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());

        let spawned = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(5));
        let middle = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(4));
        let fade_start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        for full in [&spawned, &middle, &fade_start] {
            assert_eq!(full.len(), 1);
            assert_len(x_axis(&full[0]).length(), 0.2, "full width");
            assert_len(y_axis(&full[0]).length(), 0.2, "full height");
        }
        assert_eq!(half.len(), 1, "drawn without being placed");
        assert_near(translation(&half[0]), at + Vec3::Y * 0.01);
        assert_len(x_axis(&half[0]).length(), 0.1, "half width");
        assert_len(y_axis(&half[0]).length(), 0.1, "half height");
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_mark_with_no_fade_holds_full_size_then_vanishes_at_its_lifetime() {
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
        assert_len(x_axis(&last[0]).length(), 0.2, "full until the end");
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32_i16 {
            let at = Vec3::new(f32::from(i), 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, quick_mark());
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let mut xs: Vec<f32> = drawn.iter().map(|d| translation(d).x).collect();
        xs.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        let mut expected: Vec<f32> = (1..32_i16).map(f32::from).collect();
        expected.push(100.0);
        assert_eq!(xs, expected, "mark 0 was dropped, the new one is kept");
    }

    #[test]
    fn a_full_cap_of_mixed_effects_drops_the_oldest_flash_or_mark_not_a_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .flash(Vec3::new(50.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(500)));
        for i in 0..30_i16 {
            let at = Vec3::new(f32::from(i), 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, quick_mark());
        rig.effects
            .place_streak(streak, Vec3::new(0.0, 5.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let xs: Vec<f32> = drawn.iter().map(|d| translation(d).x).collect();
        assert!(
            !xs.contains(&50.0),
            "the flash was the oldest fixed-lifetime effect"
        );
        assert!(xs.contains(&100.0));
        assert_eq!(drawn.len(), 32, "the streak and the other marks all draw");
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, quick_mark());
        rig.effects
            .flash(Vec3::new(100.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(50)));
        for handle in &handles {
            rig.effects
                .place_streak(*handle, Vec3::new(0.0, 5.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32, "every streak draws and nothing else does");
        assert!(drawn.iter().all(|d| translation(d).x < 50.0));
    }

    #[test]
    fn lowering_quality_keeps_flashes_and_marks_and_a_new_spawn_evicts_one() {
        let mut rig = Rig::new();
        for i in 0..40_i16 {
            let at = Vec3::new(f32::from(i), 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());
        }

        rig.effects.set_quality(1);

        assert_eq!(rig.effects.live(), 40, "set_quality never trims");
        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, quick_mark());
        assert_eq!(rig.effects.live(), 40, "one in, one out");
        let xs: Vec<f32> = rig.frame(EYE).iter().map(|d| translation(d).x).collect();
        assert!(!xs.contains(&0.0), "the oldest went");
        assert!(xs.contains(&100.0));
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, quick_mark());

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, quick_mark());
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_or_mark_never_aliases_or_overwrites_a_streak_key() {
        let mut rig = Rig::new();
        let first = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .flash(Vec3::new(10.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(500)));
        rig.effects.mark(
            Vec3::new(20.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
        );
        let second = rig.effects.begin_streak(style(2.0, 0.1));
        let head = Vec3::new(0.0, 5.0, 0.0);
        rig.effects.place_streak(first, head, Vec3::X);
        rig.effects.place_streak(second, head, Vec3::X);

        let drawn = rig.frame(EYE);

        assert!(second > first, "handles stay monotonic and distinct");
        assert_eq!(rig.effects.live(), 4);
        assert_eq!(drawn.len(), 4, "every effect draws");
        rig.effects.end(second);
        rig.effects.advance(ms(60));
        rig.effects.place_streak(first, head, Vec3::X);
        let after = rig.frame(EYE);
        assert_eq!(rig.effects.live(), 3, "only the ended streak went");
        assert_eq!(after.len(), 3, "the other streak, the flash and the mark");
        let xs: Vec<f32> = after.iter().map(|d| translation(d).x).collect();
        assert!(xs.iter().any(|x| (x - 10.0).abs() < EPS), "the flash draws");
        assert!(xs.iter().any(|x| (x - 20.0).abs() < EPS), "the mark draws");
    }

    #[test]
    fn a_mark_normal_is_normalised() {
        let at = Vec3::new(4.0, 1.0, -2.0);
        let unit = Vec3::new(0.0, 0.6, 0.8);
        let mut plain = Rig::new();
        plain.effects.mark(at, unit, 0.0, quick_mark());
        let mut long = Rig::new();
        long.effects.mark(at, unit * 5.0, 0.0, quick_mark());

        let expected = plain.frame(EYE);
        let drawn = long.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(z_axis(&drawn[0]), unit);
        assert_len(z_axis(&drawn[0]).length(), 1.0, "Z is a unit column");
        assert_near(translation(&drawn[0]), at + unit * 0.01);
        assert_near(translation(&drawn[0]), translation(&expected[0]));
        assert_len(x_axis(&drawn[0]).length(), 0.2, "width");
        assert_len(y_axis(&drawn[0]).length(), 0.2, "height");
    }

    #[test]
    fn a_mark_with_a_zero_or_non_finite_normal_is_refused() {
        for normal in [
            Vec3::ZERO,
            Vec3::new(f32::NAN, 0.0, 1.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ] {
            let mut rig = Rig::new();

            rig.effects.mark(Vec3::ZERO, normal, 0.0, quick_mark());

            assert_eq!(rig.effects.live(), 0, "normal {normal}");
            assert!(rig.frame(EYE).is_empty(), "normal {normal}");
        }
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.7, flash_style(0.4, ms(50)));
            rig.effects.mark(
                Vec3::new(4.0, 0.0, 1.0),
                Vec3::new(0.0, 0.6, 0.8),
                1.3,
                quick_mark(),
            );
            let mut frames = vec![rig.frame(EYE)];
            rig.effects.advance(ms(25));
            frames.push(rig.frame(EYE));
            rig.effects.advance(Duration::from_secs(9));
            frames.push(rig.frame(EYE));
            let drawn = frames
                .iter()
                .map(|f| f.iter().map(|i| (i.model, i.material)).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            (drawn, rig.backend.registered)
        };

        let (first, first_meshes) = run();
        let (second, second_meshes) = run();

        assert_eq!(first[0].len(), 2);
        assert_eq!(first, second);
        assert_eq!(first_meshes.len(), 2);
        assert_eq!(first_meshes, second_meshes);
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
            roll in -7.0f32..7.0,
            at in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
            size in 0.05f32..2.0,
        ) {
            let at = Vec3::new(at.0, at.1, at.2);
            let mut rig = Rig::new();
            rig.effects.mark(
                at,
                normal,
                roll,
                mark_style(size, Duration::from_secs(10), Duration::from_secs(1)),
            );

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let model = drawn[0].model;
            prop_assert!(model.iter().flatten().all(|v| v.is_finite()));
            let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
            prop_assert!((x.length() - size).abs() < 1e-3);
            prop_assert!((y.length() - size).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3);
            prop_assert!(x.dot(normal).abs() < 1e-3);
            prop_assert!(y.dot(normal).abs() < 1e-3);
            prop_assert!((z - normal).length() < 1e-3);
            prop_assert!(x.cross(y).dot(normal) > 0.0, "front face along the normal");
            prop_assert!((translation(&drawn[0]) - (at + normal * 0.01)).length() < 1e-3);
        }
    }

    #[test]
    fn a_flash_or_mark_with_non_finite_input_or_a_non_positive_size_is_refused() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let bad_points = [
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ];
        let bad_sizes = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.4, 0.0];
        let mut rig = Rig::new();

        for point in bad_points {
            rig.effects.flash(point, 0.0, flash_style(0.4, ms(50)));
            rig.effects.mark(point, Vec3::Y, 0.0, quick_mark());
        }
        rig.effects.flash(at, f32::NAN, flash_style(0.4, ms(50)));
        rig.effects.mark(at, Vec3::Y, f32::NAN, quick_mark());
        rig.effects
            .flash(at, f32::INFINITY, flash_style(0.4, ms(50)));
        for size in bad_sizes {
            rig.effects.flash(at, 0.0, flash_style(size, ms(50)));
            rig.effects.mark(
                at,
                Vec3::Y,
                0.0,
                mark_style(size, Duration::from_secs(10), Duration::from_secs(1)),
            );
        }

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_or_mark_with_a_zero_lifetime_is_refused() {
        let mut rig = Rig::new();

        rig.effects
            .flash(Vec3::ZERO, 0.0, flash_style(0.4, Duration::ZERO));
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
    fn a_mark_whose_fade_exceeds_its_lifetime_shrinks_by_remaining_over_fade() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::from_secs(4)),
        );

        let start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let middle = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert_len(x_axis(&start[0]).length(), 0.05, "a quarter at spawn");
        assert_len(x_axis(&middle[0]).length(), 0.025, "an eighth at 0.5 s");
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_basis_stays_finite_with_the_eye_on_the_point_or_straight_above_or_below() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        for eye in [
            at,
            at + Vec3::Y * 10.0,
            at - Vec3::Y * 10.0,
            at + Vec3::X * 10.0,
            at - Vec3::Z * 10.0,
        ] {
            for roll in [0.0, 1.0] {
                let mut rig = Rig::new();
                rig.effects.flash(at, roll, flash_style(0.4, ms(50)));

                let drawn = rig.frame(eye);

                assert_eq!(drawn.len(), 1, "eye {eye}");
                assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
                let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
                assert_len(x.length(), 0.4, "width");
                assert_len(y.length(), 0.4, "height");
                assert_len(z.length(), 1.0, "Z is a unit column");
                assert!(x.dot(y).abs() < EPS && x.dot(z).abs() < EPS);
                assert_near(translation(&drawn[0]), at);
            }
        }
    }

    #[test]
    fn a_streak_at_a_cap_full_of_marks_evicts_the_oldest_mark_and_is_stored() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32_i16 {
            let at = Vec3::new(f32::from(i), 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());
        }

        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(streak, Vec3::new(500.0, 5.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32, "the streak and thirty-one marks");
        let streaks = drawn
            .iter()
            .filter(|d| (x_axis(d).length() - 2.0).abs() < EPS)
            .count();
        assert_eq!(streaks, 1, "the streak draws");
        let marks: Vec<f32> = drawn
            .iter()
            .filter(|d| (x_axis(d).length() - 0.2).abs() < EPS)
            .map(|d| translation(d).x)
            .collect();
        assert_eq!(marks.len(), 31);
        assert!(!marks.contains(&0.0), "the oldest mark went");
    }

    #[test]
    fn a_streak_at_a_cap_of_marks_and_one_streak_evicts_a_mark_not_the_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let first = rig.effects.begin_streak(style(2.0, 0.1));
        for i in 0..31_i16 {
            let at = Vec3::new(f32::from(i), 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        let second = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(first, Vec3::new(500.0, 5.0, 0.0), Vec3::X);
        rig.effects
            .place_streak(second, Vec3::new(600.0, 5.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let streak_count = drawn
            .iter()
            .filter(|d| (x_axis(d).length() - 2.0).abs() < EPS)
            .count();
        assert_eq!(streak_count, 2, "both streaks are kept and draw");
        let marks: Vec<f32> = drawn
            .iter()
            .filter(|d| (x_axis(d).length() - 0.2).abs() < EPS)
            .map(|d| translation(d).x)
            .collect();
        assert_eq!(marks.len(), 30);
        assert!(!marks.contains(&0.0), "the oldest mark went");
    }

    #[test]
    fn a_hundred_flashes_at_the_cap_keep_the_newest_thirty_two() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32_i16 {
            let at = Vec3::new(f32::from(i), 0.0, 0.0);
            rig.effects.mark(at, Vec3::Y, 0.0, quick_mark());
        }

        for i in 0..100_i16 {
            let at = Vec3::new(1000.0 + f32::from(i), 0.0, 0.0);
            rig.effects.flash(at, 0.0, flash_style(0.4, ms(500)));
            assert!(rig.effects.live() <= 32, "after flash {i}");
        }
        let mut xs: Vec<f32> = rig.frame(EYE).iter().map(|d| translation(d).x).collect();
        xs.sort_by(|a, b| a.partial_cmp(b).expect("finite"));

        let expected: Vec<f32> = (68..100_i16).map(|i| 1000.0 + f32::from(i)).collect();
        assert_eq!(
            xs, expected,
            "the newest thirty-two, oldest dropped in order"
        );
    }
}
