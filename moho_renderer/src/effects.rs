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

/// How far a mark floats off its surface, the z-fight margin for a flat quad on a flat
/// surface.
pub const MARK_OFFSET: f32 = 0.01;

/// A muzzle flash: a camera-facing star that shrinks linearly to nothing over `lifetime`.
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

/// An impact mark: a flat square that holds its size, then shrinks out over its last
/// `fade` before `lifetime`.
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
pub struct Effects {
    streaks: BTreeMap<EffectHandle, Streak>,
    /// Flashes and marks, keyed by the handle counter they share with the streaks so the
    /// lowest key is the oldest.
    fixed: BTreeMap<EffectHandle, Fixed>,
    next_handle: u64,
    cap: usize,
    /// Per `Shape`, whether its mesh has been uploaded.
    mesh_uploaded: [bool; SHAPES],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            streaks: BTreeMap::new(),
            fixed: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; SHAPES],
        }
    }
}

impl Effects {
    /// Spawn a flash at `at`, drawn facing the eye and rolled by `roll` radians about the
    /// line to it. It shrinks linearly to nothing over `style.lifetime` and then goes.
    ///
    /// At the cap the oldest flash or mark is dropped to make room; with none to drop, or
    /// at quality 0, the spawn is refused. A non-finite position, roll or size, or a
    /// zero lifetime, is refused too. The flash is not sim state and has no handle.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        let kind = FixedKind::Flash { roll };
        if let Some(effect) = Fixed::new(kind, at, style.size, style.material, style.lifetime) {
            self.spawn_fixed(effect);
        }
    }

    /// Spawn a flat mark at `at` lying along `normal` (any non-zero length), rolled by
    /// `roll` radians about it and lifted off the surface by [`MARK_OFFSET`]. It holds full
    /// size until its last `style.fade`, then shrinks to nothing at `style.lifetime`. A
    /// fade longer than the lifetime shrinks from the start; a zero fade does not shrink.
    ///
    /// Eviction and refusal are as for [`Effects::flash`]; a zero or non-finite normal is
    /// refused as well.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        // Scaled down by its largest component first, so a huge normal's squared length
        // cannot overflow and a tiny one's cannot underflow.
        let largest = normal.abs().max_element();
        if !normal.is_finite() || largest <= 0.0 {
            return;
        }
        let normal = (normal / largest).normalize();
        let kind = FixedKind::Mark {
            normal,
            roll,
            fade: style.fade,
        };
        if let Some(effect) = Fixed::new(kind, at, style.size, style.material, style.lifetime) {
            self.spawn_fixed(effect);
        }
    }

    /// Start a streak. At the quality's cap the handle is inert: never stored, so placing
    /// or ending it does nothing.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        if self.live() < self.cap {
            self.streaks.insert(
                handle,
                Streak {
                    style,
                    head: Vec3::ZERO,
                    heading: None,
                    placed_this_frame: false,
                    age: Duration::ZERO,
                    ended_at: None,
                },
            );
        }
        handle
    }

    /// Place the streak's head for this frame. A zero-length heading keeps the last one;
    /// a stale or unknown handle is ignored.
    pub fn place_streak(&mut self, handle: EffectHandle, head: Vec3, heading: Vec3) {
        let Some(streak) = self.streaks.get_mut(&handle) else {
            return;
        };
        streak.head = head;
        streak.heading = heading.try_normalize().or(streak.heading);
        streak.placed_this_frame = true;
    }

    /// Start the fade; the streak then draws at its last placement until it is gone.
    pub fn end(&mut self, handle: EffectHandle) {
        if let Some(streak) = self.streaks.get_mut(&handle) {
            streak.ended_at.get_or_insert(streak.age);
        }
    }

    /// Age every effect by the frame time, start the fade of any past its `max_age` and
    /// drop the finished ones.
    pub fn advance(&mut self, dt: Duration) {
        for streak in self.streaks.values_mut() {
            streak.age += dt;
            if streak.age >= streak.style.max_age {
                streak.ended_at.get_or_insert(streak.style.max_age);
            }
        }
        self.streaks.retain(|_, streak| !streak.finished_fading());
        for effect in self.fixed.values_mut() {
            effect.age += dt;
        }
        self.fixed.retain(|_, effect| effect.age < effect.lifetime);
    }

    /// Cap new effects for `quality` (0 off to 4 ultra; higher clamps). Lowering keeps
    /// what is live; 0 clears it.
    pub fn set_quality(&mut self, quality: u32) {
        self.cap = CAPS
            [usize::try_from(quality.min(MAX_QUALITY)).expect("a quality of at most 4 fits usize")];
        if self.cap == 0 {
            self.streaks.clear();
            self.fixed.clear();
        }
    }

    /// How many effects are live, fading ones included.
    pub fn live(&self) -> usize {
        self.streaks.len() + self.fixed.len()
    }

    /// Place every streak placed this frame or fading, unshadowed, facing `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for streak in self.streaks.values_mut() {
            let placed = std::mem::take(&mut streak.placed_this_frame);
            if !placed && streak.ended_at.is_none() {
                continue;
            }
            let Some(heading) = streak.heading else {
                continue;
            };
            let width = streak.style.width * streak.width_scale();
            if let Some(transform) =
                streak_transform(streak.head, heading, streak.style.length, width, eye)
            {
                place(
                    meshes,
                    &mut self.mesh_uploaded,
                    Shape::Streak,
                    transform,
                    streak.style.material,
                );
            }
        }
        for effect in self.fixed.values() {
            if let Some(transform) = effect.transform(eye) {
                place(
                    meshes,
                    &mut self.mesh_uploaded,
                    effect.kind.shape(),
                    transform,
                    effect.material,
                );
            }
        }
    }

    /// Store a fixed-lifetime effect, making room by dropping the oldest one at the cap;
    /// refused when nothing fixed-lifetime can make room.
    fn spawn_fixed(&mut self, effect: Fixed) {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        let live = self.live();
        if live >= self.cap {
            // Past the cap after a quality drop, one eviction would not make room.
            if live > self.cap {
                return;
            }
            let Some(oldest) = self.fixed.keys().next().copied() else {
                return;
            };
            self.fixed.remove(&oldest);
        }
        self.fixed.insert(handle, effect);
    }
}

/// How many built-in meshes there are, one `Shape` each.
const SHAPES: usize = 3;

/// The built-in meshes, one reserved id each.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Streak,
    Flash,
    Mark,
}

impl Shape {
    fn index(self) -> usize {
        match self {
            Self::Streak => 0,
            Self::Flash => 1,
            Self::Mark => 2,
        }
    }

    fn mesh(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Flash => flash_mesh(),
            Self::Mark => mark_mesh(),
        }
    }
}

/// Upload the shape's mesh on first use, then place it unshadowed.
fn place(
    meshes: &mut WorldMeshes,
    uploaded: &mut [bool; SHAPES],
    shape: Shape,
    transform: Affine3A,
    material: u32,
) {
    let id = WorldMeshId(
        EFFECT_MESH_IDS_FROM + u64::try_from(shape.index()).expect("a three-entry index fits u64"),
    );
    if !std::mem::replace(&mut uploaded[shape.index()], true) {
        meshes.upsert_movable(id, shape.mesh());
    }
    meshes.place_unshadowed(id, transform, material);
}

#[derive(Debug, Clone, Copy)]
enum FixedKind {
    /// Faces the eye at draw time.
    Flash { roll: f32 },
    /// Lies along the unit `normal`.
    Mark {
        normal: Vec3,
        roll: f32,
        fade: Duration,
    },
}

impl FixedKind {
    fn roll(self) -> f32 {
        match self {
            Self::Flash { roll } | Self::Mark { roll, .. } => roll,
        }
    }

    fn shape(self) -> Shape {
        match self {
            Self::Flash { .. } => Shape::Flash,
            Self::Mark { .. } => Shape::Mark,
        }
    }
}

/// A flash or mark: it ages by `advance` alone and is gone at `lifetime`.
#[derive(Debug)]
struct Fixed {
    kind: FixedKind,
    at: Vec3,
    size: f32,
    material: u32,
    lifetime: Duration,
    age: Duration,
}

impl Fixed {
    /// The effect at age zero, or `None` when its position, roll or size is not finite, its
    /// size is not positive or its lifetime is zero.
    fn new(
        kind: FixedKind,
        at: Vec3,
        size: f32,
        material: u32,
        lifetime: Duration,
    ) -> Option<Self> {
        let valid = at.is_finite()
            && kind.roll().is_finite()
            && size.is_finite()
            && size > 0.0
            && !lifetime.is_zero();
        valid.then_some(Self {
            kind,
            at,
            size,
            material,
            lifetime,
            age: Duration::ZERO,
        })
    }

    /// The size factor: a flash shrinks over its whole life, a mark holds full size until
    /// its last `fade` (clamped to the lifetime).
    fn scale(&self) -> f32 {
        let age = self.age.as_secs_f32();
        let lifetime = self.lifetime.as_secs_f32();
        let shrink_from = match self.kind {
            FixedKind::Flash { .. } => 0.0,
            FixedKind::Mark { fade, .. } => lifetime - fade.as_secs_f32().min(lifetime),
        };
        if age <= shrink_from {
            return 1.0;
        }
        (1.0 - (age - shrink_from) / (lifetime - shrink_from)).clamp(0.0, 1.0)
    }

    fn transform(&self, eye: Vec3) -> Option<Affine3A> {
        let scale = self.size * self.scale();
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let (facing, roll, centre) = match self.kind {
            FixedKind::Flash { roll } => ((eye - self.at).try_normalize()?, roll, self.at),
            FixedKind::Mark { normal, roll, .. } => (normal, roll, self.at + normal * MARK_OFFSET),
        };
        let x = facing.any_orthonormal_vector();
        let y = facing.cross(x);
        let (sin, cos) = roll.sin_cos();
        Some(Affine3A::from_cols(
            ((x * cos + y * sin) * scale).into(),
            ((y * cos - x * sin) * scale).into(),
            facing.into(),
            centre.into(),
        ))
    }
}

/// A unit quad in the XY plane, counter-clockwise seen from +Z.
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

/// A four-point star in the XY plane with its points on the axes at 0.5, counter-clockwise
/// seen from +Z: points at even indices, the notches between them at odd ones.
fn flash_mesh() -> WorldMesh {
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
        vec![
            7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, // the points
            1, 3, 5, 1, 5, 7, // the middle
        ],
    )
}

/// A mesh facing +Z with no lighting variation, from positions and triangle indices.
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
    .expect("every channel has one entry per position and the indices are in range")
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

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn assert_wound_toward_plus_z(positions: &[[f32; 3]], indices: &[u32]) {
        assert!(!indices.is_empty() && indices.len().is_multiple_of(3));
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    fn flash_style() -> FlashStyle {
        FlashStyle::new(0.4, 0, ms(50))
    }

    fn mark_style(size: f32) -> MarkStyle {
        MarkStyle::new(size, 0, Duration::from_secs(10), ms(1000))
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::new(1.0, 2.0, 3.0), 0.0, flash_style());

        let full = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert!((x_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert!((y_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert_eq!(half.len(), 1);
        assert!(
            (x_axis(&half[0]).length() - 0.2).abs() < EPS,
            "half size, got {}",
            x_axis(&half[0]).length()
        );
        assert!((y_axis(&half[0]).length() - 0.2).abs() < EPS);
        assert_near(translation(&half[0]), Vec3::new(1.0, 2.0, 3.0));
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_carries_its_material_and_is_a_four_point_star() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::ZERO, 0.0, FlashStyle::new(0.4, 5, ms(50)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].material, 5);
        assert_eq!(rig.backend.registered.len(), 1);
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8, "a four-point star");
        assert!(
            positions.iter().all(|p| p[2] == 0.0),
            "in the XY plane: {positions:?}"
        );
        let centre = positions.iter().map(|p| Vec3::from(*p)).sum::<Vec3>() / 8.0;
        assert_near(centre, Vec3::ZERO);
        for p in positions {
            let mirrored = [-p[0], -p[1], 0.0];
            assert!(
                positions
                    .iter()
                    .any(|q| (Vec3::from(*q) - Vec3::from(mirrored)).length() < EPS),
                "{p:?} has no opposite point"
            );
        }
        assert_wound_toward_plus_z(positions, indices);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let eyes = [
            EYE,
            Vec3::new(-20.0, 4.0, 7.0),
            at + Vec3::Y * 10.0,
            at - Vec3::Z * 5.0,
        ];
        for eye in eyes {
            for roll in [0.0, 0.7, 2.5] {
                let mut rig = Rig::new();
                rig.effects.flash(at, roll, flash_style());

                let drawn = rig.frame(eye);

                assert_eq!(drawn.len(), 1, "eye {eye}, roll {roll}");
                assert_flash_faces(&drawn[0], at, eye, roll);
            }
        }
    }

    fn assert_flash_faces(flash: &InstanceGpu, at: Vec3, eye: Vec3, roll: f32) {
        let to_eye = (eye - at).normalize();
        let (x, y) = (x_axis(flash), y_axis(flash));
        assert!(
            x.dot(to_eye).abs() < EPS,
            "eye {eye}, roll {roll}: X is across the view"
        );
        assert!(
            y.dot(to_eye).abs() < EPS,
            "eye {eye}, roll {roll}: Y is across the view"
        );
        assert!(
            x.dot(y).abs() < EPS,
            "eye {eye}, roll {roll}: X and Y are square"
        );
        assert!(
            x.cross(y).dot(to_eye) > 0.0,
            "eye {eye}, roll {roll}: the star's front looks at the eye"
        );
        assert!(
            (translation(flash) - at).length() < EPS,
            "eye {eye}, roll {roll}: centred on the spawn point"
        );
    }

    #[test]
    fn a_flash_follows_the_eye_between_frames() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let (first_eye, second_eye) = (EYE, Vec3::new(-20.0, 4.0, 7.0));
        let mut rig = Rig::new();
        rig.effects
            .flash(at, 0.7, FlashStyle::new(0.4, 0, Duration::from_secs(10)));

        let first = rig.frame(first_eye);
        let second = rig.frame(second_eye);

        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_flash_faces(&first[0], at, first_eye, 0.7);
        assert_flash_faces(&second[0], at, second_eye, 0.7);
    }

    #[test]
    fn a_flash_is_rolled_by_the_roll() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut unrolled = Rig::new();
        unrolled.effects.flash(at, 0.0, flash_style());
        let base = x_axis(&unrolled.frame(EYE)[0]);

        for roll in [0.5f32, 1.2, 2.9] {
            let mut rig = Rig::new();
            rig.effects.flash(at, roll, flash_style());

            let drawn = rig.frame(EYE);

            let cosine = x_axis(&drawn[0]).dot(base) / (0.4 * 0.4);
            assert!((cosine - roll.cos()).abs() < EPS, "roll {roll}");
        }
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(4.0, 1.0, -2.0);
        let normal = Vec3::new(0.0, 0.6, 0.8);
        let mut rig = Rig::new();
        rig.effects.mark(
            at,
            normal,
            0.0,
            MarkStyle::new(0.2, 3, Duration::from_secs(10), ms(1000)),
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let mark = &drawn[0];
        assert_eq!(mark.material, 3);
        assert_near(translation(mark), at + normal * MARK_OFFSET);
        assert!((x_axis(mark).length() - 0.2).abs() < EPS, "0.2 across");
        assert!((y_axis(mark).length() - 0.2).abs() < EPS, "0.2 across");
        assert!(x_axis(mark).dot(normal).abs() < EPS, "flat on the surface");
        assert!(y_axis(mark).dot(normal).abs() < EPS, "flat on the surface");
        assert!(x_axis(mark).dot(y_axis(mark)).abs() < EPS);
        assert_near(z_axis(mark).normalize(), normal);
        assert_eq!(rig.backend.registered.len(), 1);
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
            ],
            "a unit quad in the XY plane"
        );
        assert_wound_toward_plus_z(positions, indices);
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0, Duration::from_secs(10), Duration::from_secs(1)),
        );

        rig.effects.advance(Duration::from_secs(9));
        let full = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert!((x_axis(&full[0]).length() - 0.2).abs() < EPS, "full size");
        assert_eq!(half.len(), 1);
        assert!(
            (x_axis(&half[0]).length() - 0.1).abs() < EPS,
            "half size, got {}",
            x_axis(&half[0]).length()
        );
        assert!((y_axis(&half[0]).length() - 0.1).abs() < EPS);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_mark_is_rolled_by_the_roll() {
        let normal = Vec3::new(0.0, 0.6, 0.8);
        let mut unrolled = Rig::new();
        unrolled
            .effects
            .mark(Vec3::ZERO, normal, 0.0, mark_style(1.0));
        let base = x_axis(&unrolled.frame(EYE)[0]);

        for roll in [0.5f32, 1.2, 2.9] {
            let mut rig = Rig::new();
            rig.effects.mark(Vec3::ZERO, normal, roll, mark_style(1.0));

            let drawn = rig.frame(EYE);

            assert!(
                (x_axis(&drawn[0]).dot(base) - roll.cos()).abs() < EPS,
                "roll {roll}"
            );
        }
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let spawn = |effects: &mut Effects, flash: bool, x: f32| {
            if flash {
                effects.flash(
                    Vec3::X * x,
                    0.0,
                    FlashStyle::new(0.4, 0, Duration::from_secs(10)),
                );
            } else {
                effects.mark(Vec3::X * x, Vec3::Y, 0.0, mark_style(0.2));
            }
        };
        for (oldest_is_flash, new_is_flash) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let case = format!("oldest flash {oldest_is_flash}, new flash {new_is_flash}");
            let mut rig = Rig::new();
            rig.effects.set_quality(1);
            spawn(&mut rig.effects, oldest_is_flash, 0.0);
            for i in 1..32 {
                spawn(&mut rig.effects, false, i as f32 * 10.0);
            }
            assert_eq!(rig.effects.live(), 32, "{case}");

            spawn(&mut rig.effects, new_is_flash, 1000.0);
            let drawn = rig.frame(EYE);

            assert_eq!(rig.effects.live(), 32, "{case}");
            assert_eq!(drawn.len(), 32, "{case}");
            let xs: Vec<f32> = drawn.iter().map(|d| translation(d).x).collect();
            assert!(
                xs.iter().all(|x| *x > 5.0),
                "{case}: the oldest (at x = 0) is gone: {xs:?}"
            );
            assert!(
                xs.iter().any(|x| (*x - 1000.0).abs() < EPS),
                "{case}: the new one drew"
            );
            assert!(
                xs.iter().any(|x| (*x - 10.0).abs() < EPS),
                "{case}: the second oldest stays"
            );
        }
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects
            .mark(Vec3::X * 1000.0, Vec3::Y, 0.0, mark_style(0.2));
        rig.effects.flash(
            Vec3::X * 1000.0,
            0.0,
            FlashStyle::new(0.4, 0, Duration::from_secs(10)),
        );
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X, Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32, "every streak draws");
        assert!(
            drawn.iter().all(|d| translation(d).x < 100.0),
            "no mark or flash was admitted"
        );
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style());
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_full_cap_with_a_streak_oldest_drops_the_oldest_mark_and_keeps_the_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        for i in 1..32 {
            rig.effects
                .mark(Vec3::X * (i as f32 * 10.0), Vec3::Y, 0.0, mark_style(0.2));
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::X * 1000.0, Vec3::Y, 0.0, mark_style(0.2));
        rig.effects
            .place_streak(streak, Vec3::new(0.0, 5.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        assert!(
            drawn
                .iter()
                .any(|d| (head_of(d) - Vec3::new(0.0, 5.0, 0.0)).length() < EPS),
            "the streak stays"
        );
        let mark_xs: Vec<f32> = drawn
            .iter()
            .map(translation)
            .filter(|t| t.y < 1.0)
            .map(|t| t.x)
            .collect();
        assert_eq!(mark_xs.len(), 31);
        assert!(
            mark_xs.iter().all(|x| (*x - 10.0).abs() > EPS),
            "the oldest mark (x = 10) is dropped: {mark_xs:?}"
        );
        assert!(
            mark_xs.iter().any(|x| (*x - 20.0).abs() < EPS),
            "the second oldest mark stays"
        );
        assert!(
            mark_xs.iter().any(|x| (*x - 1000.0).abs() < EPS),
            "the new mark drew"
        );
    }

    #[test]
    fn a_streak_a_flash_and_a_mark_each_upload_their_own_mesh_once() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.flash(
            Vec3::new(0.0, 5.0, 0.0),
            0.0,
            FlashStyle::new(0.4, 0, Duration::from_secs(10)),
        );
        rig.effects
            .mark(Vec3::new(0.0, 0.0, 5.0), Vec3::Y, 0.0, mark_style(0.2));

        for frame in 0..4 {
            rig.effects
                .place_streak(streak, Vec3::new(frame as f32, 0.0, 0.0), Vec3::X);
            rig.effects.draw(&mut rig.meshes, EYE);
            rig.meshes.flush(&mut rig.backend);
            let ids: Vec<u32> = rig.meshes.unshadowed_draws().map(|(id, _)| id).collect();
            rig.meshes.clear_placements();
            rig.effects.advance(ms(10));

            let distinct: std::collections::BTreeSet<u32> = ids.iter().copied().collect();
            assert_eq!(ids.len(), 3, "frame {frame}: one instance each");
            assert_eq!(distinct.len(), 3, "frame {frame}: three distinct mesh ids");
            assert_eq!(
                rig.backend.registered.len(),
                3,
                "frame {frame}: no re-upload"
            );
        }

        let mut counts: Vec<usize> = rig.backend.registered.iter().map(|m| m.0.len()).collect();
        counts.sort_unstable();
        assert_eq!(counts, vec![4, 4, 8], "kite, quad and star");
    }

    #[test]
    fn a_mark_fade_that_is_zero_or_longer_than_the_lifetime_clamps() {
        let at_age = |fade: Duration, age: Duration| {
            let mut rig = Rig::new();
            rig.effects.mark(
                Vec3::ZERO,
                Vec3::Y,
                0.0,
                MarkStyle::new(1.0, 0, Duration::from_secs(2), fade),
            );
            rig.effects.advance(age);
            rig.frame(EYE)
        };

        let abrupt_before = at_age(Duration::ZERO, ms(1999));
        let abrupt_after = at_age(Duration::ZERO, Duration::from_secs(2));
        let long_start = at_age(Duration::from_secs(5), Duration::ZERO);
        let long_half = at_age(Duration::from_secs(5), Duration::from_secs(1));
        let long_end = at_age(Duration::from_secs(5), Duration::from_secs(2));

        assert_eq!(abrupt_before.len(), 1);
        assert!(
            (x_axis(&abrupt_before[0]).length() - 1.0).abs() < EPS,
            "a zero fade holds full size until the lifetime"
        );
        assert!(abrupt_after.is_empty(), "and is then gone");
        assert_eq!(long_start.len(), 1);
        assert!((x_axis(&long_start[0]).length() - 1.0).abs() < EPS);
        assert_eq!(long_half.len(), 1);
        assert!(
            (x_axis(&long_half[0]).length() - 0.5).abs() < EPS,
            "a fade past the lifetime shrinks linearly over the lifetime"
        );
        assert!(long_end.is_empty());
        for drawn in [&abrupt_before, &long_start, &long_half] {
            assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.4, flash_style());
            rig.effects
                .mark(Vec3::new(4.0, 0.0, 1.0), Vec3::Y, 1.1, mark_style(0.2));
            rig.effects.advance(ms(20));
            rig.frame(EYE)
        };

        let first = run();
        let second = run();

        assert_eq!(first.len(), 2);
        assert_eq!(first.len(), second.len());
        for (a, b) in first.iter().zip(&second) {
            assert_eq!(a.model, b.model);
            assert_eq!(a.material, b.material);
        }
    }

    fn unit_normals() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::NEG_X),
            Just(Vec3::Y),
            Just(Vec3::NEG_Y),
            Just(Vec3::Z),
            Just(Vec3::NEG_Z),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                .prop_filter_map("a direction", |(x, y, z)| Vec3::new(x, y, z)
                    .try_normalize()),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in unit_normals(),
            roll in -7.0f32..7.0,
            size in 0.01f32..2.0,
        ) {
            let mut rig = Rig::new();
            rig.effects.mark(Vec3::new(1.0, 2.0, 3.0), normal, roll, mark_style(size));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let mark = &drawn[0];
            prop_assert!(mark.model.iter().flatten().all(|v| v.is_finite()));
            prop_assert!((x_axis(mark).length() - size).abs() < 1e-3);
            prop_assert!((y_axis(mark).length() - size).abs() < 1e-3);
            prop_assert!(x_axis(mark).dot(normal).abs() < 1e-3);
            prop_assert!(y_axis(mark).dot(normal).abs() < 1e-3);
            prop_assert!(x_axis(mark).dot(y_axis(mark)).abs() < 1e-3);
            prop_assert!((z_axis(mark).normalize() - normal).length() < 1e-3);
        }
    }

    #[test]
    fn a_flash_or_mark_with_no_size_is_refused_without_evicting() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32 {
            rig.effects
                .mark(Vec3::X * (i as f32 * 10.0), Vec3::Y, 0.0, mark_style(0.2));
        }

        for size in [0.0, -0.4] {
            rig.effects
                .flash(Vec3::X * 500.0, 0.0, FlashStyle::new(size, 0, ms(50)));
            rig.effects.mark(
                Vec3::X * 500.0,
                Vec3::Y,
                0.0,
                MarkStyle::new(size, 0, Duration::from_secs(10), ms(1000)),
            );
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        assert!(
            drawn.iter().any(|d| translation(d).x.abs() < EPS),
            "the oldest mark was not evicted"
        );
    }

    #[test]
    fn a_non_finite_size_is_refused_and_a_zero_fade_mark_is_not() {
        let mut rig = Rig::new();

        for size in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            rig.effects
                .flash(Vec3::ZERO, 0.0, FlashStyle::new(size, 0, ms(50)));
            rig.effects.mark(
                Vec3::ZERO,
                Vec3::Y,
                0.0,
                MarkStyle::new(size, 0, Duration::from_secs(10), ms(1000)),
            );
        }
        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());

        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0, Duration::from_secs(1), Duration::ZERO),
        );
        assert_eq!(rig.effects.live(), 1);
        assert_eq!(rig.frame(EYE).len(), 1);
    }

    #[test]
    fn lowering_quality_keeps_fixed_effects_and_refuses_new_ones_until_below_the_cap() {
        let mut rig = Rig::new();
        for i in 0..40 {
            let lifetime = if i < 20 { 1 } else { 10 };
            rig.effects.mark(
                Vec3::X * (i as f32 * 10.0),
                Vec3::Y,
                0.0,
                MarkStyle::new(0.2, 0, Duration::from_secs(lifetime), ms(100)),
            );
        }

        rig.effects.set_quality(1);
        rig.effects.flash(Vec3::X * 1000.0, 0.0, flash_style());

        assert_eq!(rig.effects.live(), 40, "kept, and the new flash refused");
        assert_eq!(rig.frame(EYE).len(), 40);
        rig.effects.advance(Duration::from_secs(2));
        assert_eq!(rig.effects.live(), 20);
        rig.effects.flash(Vec3::X * 1000.0, 0.0, flash_style());
        assert_eq!(rig.effects.live(), 21, "spawning works below the cap");
        assert_eq!(rig.frame(EYE).len(), 21);
    }

    #[test]
    fn a_flash_with_the_eye_on_it_draws_nothing_then_draws_from_another_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects
            .flash(at, 0.3, FlashStyle::new(0.4, 0, Duration::from_secs(10)));

        let on_it = rig.frame(at);
        let later = rig.frame(EYE);

        assert!(on_it.is_empty());
        assert_eq!(rig.effects.live(), 1);
        assert_eq!(later.len(), 1);
        assert_flash_faces(&later[0], at, EYE, 0.3);
    }

    #[test]
    fn a_mark_normal_of_any_magnitude_lies_along_its_direction() {
        for magnitude in [1e20f32, 1e-20, 1e30, 1e-30] {
            let mut rig = Rig::new();
            rig.effects.mark(
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, magnitude),
                0.0,
                mark_style(0.2),
            );

            let drawn = rig.frame(EYE);

            assert_eq!(drawn.len(), 1, "magnitude {magnitude}");
            assert_near(z_axis(&drawn[0]), Vec3::Z);
            assert!(x_axis(&drawn[0]).dot(Vec3::Z).abs() < EPS);
            assert!((x_axis(&drawn[0]).length() - 0.2).abs() < EPS);
        }
    }

    #[test]
    fn a_mark_with_a_non_finite_or_zero_normal_is_refused() {
        let normals = [
            Vec3::ZERO,
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(f32::NAN, 1.0, 0.0),
            Vec3::new(1.0, f32::NAN, f32::NAN),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
            Vec3::new(0.0, f32::NEG_INFINITY, 1.0),
            Vec3::splat(f32::INFINITY),
        ];
        for normal in normals {
            let mut rig = Rig::new();

            rig.effects.mark(Vec3::ZERO, normal, 0.0, mark_style(0.2));

            assert_eq!(rig.effects.live(), 0, "normal {normal}");
            assert!(rig.frame(EYE).is_empty(), "normal {normal}");
        }
    }

    #[test]
    fn a_new_flash_over_the_cap_is_refused_and_leaves_the_oldest_drawing() {
        let mut rig = Rig::new();
        for i in 0..40 {
            rig.effects
                .mark(Vec3::X * (i as f32 * 10.0), Vec3::Y, 0.0, mark_style(0.2));
        }
        rig.effects.set_quality(1);

        rig.effects.flash(
            Vec3::X * 1000.0,
            0.0,
            FlashStyle::new(0.4, 0, Duration::from_secs(10)),
        );
        let drawn = rig.frame(EYE);

        let xs: Vec<f32> = drawn.iter().map(|d| translation(d).x).collect();
        assert_eq!(xs.len(), 40);
        assert!(xs.iter().any(|x| x.abs() < EPS), "the oldest still draws");
        assert!(
            xs.iter().all(|x| (*x - 1000.0).abs() > EPS),
            "the new flash did not draw"
        );
    }

    #[test]
    fn each_effect_kind_draws_under_its_own_reserved_mesh_id() {
        type Spawn = fn(&mut Effects);
        let spawns: [(&str, u64, Spawn); 3] = [
            ("streak", 0, |effects| {
                let handle = effects.begin_streak(style(2.0, 0.1));
                effects.place_streak(handle, Vec3::X, Vec3::X);
            }),
            ("flash", 1, |effects| {
                effects.flash(Vec3::X, 0.0, FlashStyle::new(0.4, 0, ms(500)));
            }),
            ("mark", 2, |effects| {
                effects.mark(Vec3::X, Vec3::Y, 0.0, mark_style(0.2));
            }),
        ];
        for (name, offset, spawn) in spawns {
            let mut rig = Rig::new();
            spawn(&mut rig.effects);
            assert_eq!(rig.frame(EYE).len(), 1, "{name} draws");
            assert_eq!(rig.meshes.live_len(), 1, "{name} uploaded one mesh");

            rig.meshes
                .remove(WorldMeshId(EFFECT_MESH_IDS_FROM + offset));
            rig.meshes.flush(&mut rig.backend);

            assert_eq!(
                rig.meshes.live_len(),
                0,
                "{name} lives under reserved id {offset}"
            );
        }
    }

    #[test]
    fn a_non_finite_roll_is_refused_for_flash_and_mark() {
        for roll in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut rig = Rig::new();

            rig.effects.flash(Vec3::ZERO, roll, flash_style());
            rig.effects.mark(Vec3::ZERO, Vec3::Y, roll, mark_style(0.2));

            assert_eq!(rig.effects.live(), 0, "roll {roll}");
            assert!(rig.frame(EYE).is_empty(), "roll {roll}");
        }
    }

    #[test]
    fn a_roll_of_zero_one_and_minus_one_turns_the_effect_by_that_much() {
        let normal = Vec3::new(0.0, 0.6, 0.8);
        let mut base_rig = Rig::new();
        base_rig
            .effects
            .mark(Vec3::ZERO, normal, 0.0, mark_style(1.0));
        let base = x_axis(&base_rig.frame(EYE)[0]);

        for roll in [1.0f32, -1.0] {
            let mut rig = Rig::new();
            rig.effects.mark(Vec3::ZERO, normal, roll, mark_style(1.0));

            let drawn = rig.frame(EYE);

            assert!(
                (x_axis(&drawn[0]).dot(base) - roll.cos()).abs() < EPS,
                "roll {roll}"
            );
            let sine = z_axis(&drawn[0]).dot(base.cross(x_axis(&drawn[0])));
            assert!(
                (sine - roll.sin()).abs() < EPS,
                "turns by {roll}, not its reverse"
            );
        }
    }

    #[test]
    fn an_effect_a_nanosecond_from_the_end_draws_nothing_but_is_still_live() {
        let mut flash = Rig::new();
        flash
            .effects
            .flash(Vec3::X, 0.0, FlashStyle::new(0.4, 0, ms(50)));
        flash.effects.advance(Duration::from_nanos(49_999_999));
        let mut mark = Rig::new();
        mark.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0, Duration::from_secs(10), Duration::from_secs(1)),
        );
        mark.effects.advance(Duration::from_nanos(9_999_999_999));

        assert_eq!(flash.effects.live(), 1, "the flash is not yet expired");
        assert!(flash.frame(EYE).is_empty(), "too small to draw");
        assert_eq!(mark.effects.live(), 1, "the mark is not yet expired");
        assert!(mark.frame(EYE).is_empty(), "too small to draw");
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
