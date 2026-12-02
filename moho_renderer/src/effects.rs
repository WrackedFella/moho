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

/// How far a mark floats off its surface along the normal, in world units.
pub const MARK_OFFSET: f32 = 0.01;

/// Live-effect cap per effects quality, indexed like `QUALITY_NAMES`.
const CAPS: [usize; 5] = [0, 32, 64, 128, 256];

/// The highest quality level, ultra; higher values clamp to it.
const MAX_QUALITY: u32 = 4;

/// Quality used until a game sets one; matches the default `effects_quality` pref.
const DEFAULT_QUALITY: usize = 3;

/// The built-in meshes effects draw; each takes one reserved id and is uploaded once.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Streak,
    Flash,
    Mark,
}

impl Shape {
    /// How many shapes there are; keep `Mark` the last variant.
    const ALL: usize = Self::Mark as usize + 1;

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

const _: () = assert!(
    Shape::ALL as u64 <= u64::MAX - EFFECT_MESH_IDS_FROM + 1,
    "every shape needs a reserved mesh id"
);

/// What a fixed-lifetime effect looks like.
#[derive(Debug, Clone, Copy)]
enum TimedKind {
    Flash,
    /// Lies flat on a surface with this unit normal.
    Mark {
        normal: Vec3,
    },
}

/// A flash or mark: it ages from spawn, shrinks over its last `fade` and expires.
#[derive(Debug)]
struct Timed {
    kind: TimedKind,
    at: Vec3,
    roll: f32,
    size: f32,
    material: u32,
    lifetime: Duration,
    /// At most `lifetime`.
    fade: Duration,
    age: Duration,
}

impl Timed {
    /// A fresh effect, or `None` for a non-finite position, roll or size, a size that is
    /// not positive, or a zero lifetime. `fade` is clamped to `lifetime`.
    fn new(
        kind: TimedKind,
        at: Vec3,
        roll: f32,
        size: f32,
        material: u32,
        lifetime: Duration,
        fade: Duration,
    ) -> Option<Self> {
        let valid = at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0;
        if !valid || lifetime.is_zero() {
            return None;
        }
        Some(Self {
            kind,
            at,
            roll,
            size,
            material,
            lifetime,
            fade: fade.min(lifetime),
            age: Duration::ZERO,
        })
    }

    /// 1 until `fade` before the end of the lifetime, then falling linearly to 0.
    fn scale(&self) -> f32 {
        let remaining = self.lifetime.saturating_sub(self.age);
        if self.fade.is_zero() {
            return if remaining.is_zero() { 0.0 } else { 1.0 };
        }
        (remaining.as_secs_f32() / self.fade.as_secs_f32()).clamp(0.0, 1.0)
    }

    fn expired(&self) -> bool {
        self.age >= self.lifetime
    }

    fn shape(&self) -> Shape {
        match self.kind {
            TimedKind::Flash => Shape::Flash,
            TimedKind::Mark { .. } => Shape::Mark,
        }
    }

    fn transform(&self, eye: Vec3) -> Affine3A {
        let scale = self.size * self.scale();
        match self.kind {
            TimedKind::Flash => {
                let facing = (eye - self.at).try_normalize().unwrap_or(Vec3::Z);
                facing_transform(facing, self.at, self.roll, scale)
            }
            TimedKind::Mark { normal } => {
                facing_transform(normal, self.at + normal * MARK_OFFSET, self.roll, scale)
            }
        }
    }
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Timed(Timed),
}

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
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    mesh_uploaded: [bool; Shape::ALL],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; Shape::ALL],
        }
    }
}

impl Effects {
    /// Start a streak. At the quality's cap the handle is inert: never stored, so placing
    /// or ending it does nothing.
    pub fn begin_streak(&mut self, style: StreakStyle) -> EffectHandle {
        let handle = self.issue_handle();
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

    /// Spawn a muzzle flash at `at`, facing the eye and rolled by `roll` radians. It shrinks
    /// linearly over its lifetime and expires. Refused for a zero lifetime, a size that is not
    /// positive and finite, a non-finite position or roll, at quality 0, and at the cap when
    /// the fixed-lifetime effects cannot make room.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        let timed = Timed::new(
            TimedKind::Flash,
            at,
            roll,
            style.size,
            style.material,
            style.lifetime,
            style.lifetime,
        );
        if let Some(timed) = timed {
            self.spawn_timed(timed);
        }
    }

    /// Spawn an impact mark at `at`, lying flat along `normal` (any length) and rolled by
    /// `roll` radians. It keeps full size until its fade (at most its lifetime) before
    /// expiry. Refused like [`flash`](Self::flash), and for a zero or non-finite normal.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        let timed = Timed::new(
            TimedKind::Mark { normal },
            at,
            roll,
            style.size,
            style.material,
            style.lifetime,
            style.fade,
        );
        if let Some(timed) = timed {
            self.spawn_timed(timed);
        }
    }

    fn issue_handle(&mut self) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        handle
    }

    /// Store a flash or mark, dropping the oldest fixed-lifetime effects to fit the cap;
    /// if dropping them all would not make room, it is refused and nothing is dropped.
    /// Streaks are never dropped.
    fn spawn_timed(&mut self, timed: Timed) {
        // Room for one more means ending below the cap; over a lowered cap that takes
        // more than one drop, and if every fixed-lifetime effect would not be enough,
        // drop none.
        let needed = (self.store.len() + 1).saturating_sub(self.cap);
        if needed > 0 {
            let is_timed = |effect: &&Effect| matches!(effect, Effect::Timed(_));
            if self.store.values().filter(is_timed).count() < needed {
                return;
            }
            let oldest: Vec<EffectHandle> = self
                .store
                .iter()
                .filter(|(_, effect)| is_timed(effect))
                .map(|(handle, _)| *handle)
                .take(needed)
                .collect();
            for handle in oldest {
                self.store.remove(&handle);
            }
        }
        let handle = self.issue_handle();
        self.store.insert(handle, Effect::Timed(timed));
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

    /// Start the fade; the streak then draws at its last placement until it is gone.
    pub fn end(&mut self, handle: EffectHandle) {
        if let Some(streak) = self.streak_mut(handle) {
            streak.ended_at.get_or_insert(streak.age);
        }
    }

    /// Age every effect by the frame time, start the fade of any streak past its `max_age`
    /// and drop the finished and expired ones.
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
        self.store.retain(|_, effect| match effect {
            Effect::Streak(streak) => !streak.finished_fading(),
            Effect::Timed(timed) => !timed.expired(),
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

    /// Place every streak placed this frame or fading and every flash and mark, unshadowed.
    /// Streaks and flashes face `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let (shape, transform, material) = match effect {
                Effect::Streak(streak) => {
                    let placed = std::mem::take(&mut streak.placed_this_frame);
                    if !placed && streak.ended_at.is_none() {
                        continue;
                    }
                    let Some(heading) = streak.heading else {
                        continue;
                    };
                    let width = streak.style.width * streak.width_scale();
                    let Some(transform) =
                        streak_transform(streak.head, heading, streak.style.length, width, eye)
                    else {
                        continue;
                    };
                    (Shape::Streak, transform, streak.style.material)
                }
                Effect::Timed(timed) => (timed.shape(), timed.transform(eye), timed.material),
            };
            if !std::mem::replace(&mut self.mesh_uploaded[shape as usize], true) {
                meshes.upsert_movable(shape.id(), shape.mesh());
            }
            meshes.place_unshadowed(shape.id(), transform, material);
        }
    }
}

/// A flat mesh in the XY plane, facing +Z, with every other channel neutral.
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
    .expect("every channel is as long as the positions and the indices are in range")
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

/// A four-point star: tips at radius 0.5 on the axes alternate with inner notches on the
/// diagonals, wound counter-clockwise seen from +Z.
fn flash_mesh() -> WorldMesh {
    const NOTCH: f32 = 0.1;
    flat_mesh(
        vec![
            [0.5, 0.0, 0.0],
            [NOTCH, NOTCH, 0.0],
            [0.0, 0.5, 0.0],
            [-NOTCH, NOTCH, 0.0],
            [-0.5, 0.0, 0.0],
            [-NOTCH, -NOTCH, 0.0],
            [0.0, -0.5, 0.0],
            [NOTCH, -NOTCH, 0.0],
        ],
        vec![
            // Each tip with the notches either side of it.
            7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, // The square of notches in the middle.
            1, 3, 5, 1, 5, 7,
        ],
    )
}

/// A square of side 1 centred on the origin, counter-clockwise seen from +Z.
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

/// The transform of a unit mesh scaled by `scale`, centred at `centre`, facing along the
/// unit `facing`, with its X axis any perpendicular turned by `roll` radians about `facing`.
fn facing_transform(facing: Vec3, centre: Vec3, roll: f32, scale: f32) -> Affine3A {
    let x = facing.any_orthonormal_vector();
    let y = facing.cross(x);
    let (sin, cos) = roll.sin_cos();
    Affine3A::from_cols(
        ((x * cos + y * sin) * scale).into(),
        ((y * cos - x * sin) * scale).into(),
        facing.into(),
        centre.into(),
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

    fn assert_close(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < EPS,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::new(1.0, 2.0, 3.0), 0.0, flash_style(0.4, ms(50)));

        let full = rig.frame(EYE);
        assert_eq!(full.len(), 1, "drawn without being placed");
        assert_close(x_axis(&full[0]).length(), 0.4, "full width");
        assert_close(y_axis(&full[0]).length(), 0.4, "full height");
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert_close(x_axis(&half[0]).length(), 0.2, "half width");
        assert_close(y_axis(&half[0]).length(), 0.2, "half height");
        assert_near(translation(&half[0]), Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let to_eye = (EYE - at).normalize();
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));
        let plain = rig.frame(EYE);
        rig.effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, ms(50)));
        rig.effects.advance(ms(1));
        let rolled = rig.frame(EYE);

        assert_eq!(plain.len(), 1);
        let (x, y) = (x_axis(&plain[0]), y_axis(&plain[0]));
        assert_near(translation(&plain[0]), at);
        assert_close(x.dot(to_eye), 0.0, "X lies across the view");
        assert_close(y.dot(to_eye), 0.0, "Y lies across the view");
        assert_close(x.dot(y), 0.0, "X and Y are perpendicular");
        assert!(x.cross(y).dot(to_eye) > 0.0, "front face toward the eye");
        assert_eq!(rolled.len(), 2);
        let turned = rolled
            .iter()
            .find(|i| (x_axis(i) - y * (x_axis(i).length() / y.length())).length() < 1e-2)
            .is_some();
        assert!(turned, "a quarter-turn roll takes X to where Y was");
    }

    #[test]
    fn a_flash_faces_the_eye_wherever_the_eye_is() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects
            .flash(at, 0.0, flash_style(0.4, Duration::from_secs(10)));
        for eye in [EYE, Vec3::new(-8.0, 5.0, 0.0), Vec3::new(1.0, 30.0, 3.5)] {
            let drawn = rig.frame(eye);

            let to_eye = (eye - at).normalize();
            assert_eq!(drawn.len(), 1);
            assert!(
                x_axis(&drawn[0]).cross(y_axis(&drawn[0])).dot(to_eye) > 0.0,
                "eye {eye}"
            );
            assert_close(
                z_axis(&drawn[0]).normalize().dot(to_eye),
                1.0,
                "Z at the eye",
            );
        }
    }

    #[test]
    fn the_flash_mesh_is_a_four_point_star_registered_once() {
        let mut rig = Rig::new();
        for _ in 0..3 {
            rig.effects
                .flash(Vec3::X, 0.0, flash_style(0.4, Duration::from_secs(1)));
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "uploaded once");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8, "four points and four notches");
        assert!(positions.iter().all(|p| p[2] == 0.0), "in the XY plane");
        assert!(!indices.is_empty() && indices.len() % 3 == 0);
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
        let mut radii: Vec<f32> = positions.iter().map(|p| Vec3::from(*p).length()).collect();
        radii.sort_by(f32::total_cmp);
        let (notches, tips) = radii.split_at(4);
        for tip in tips {
            assert_close(*tip, 0.5, "a tip is half the size from the centre");
        }
        for notch in notches {
            assert!(*notch < 0.5 - 1e-3, "a notch ({notch}) is inside the tips");
        }
    }

    #[test]
    fn the_mark_mesh_is_a_unit_quad_and_apart_from_the_flash_mesh() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::from_secs(1)));
        for _ in 0..3 {
            rig.effects.mark(
                Vec3::ZERO,
                Vec3::Y,
                0.0,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 2, "one mesh each, once");
        let quad = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 4)
            .expect("the quad is registered");
        assert!(quad.0.iter().all(|p| p[2] == 0.0), "flat in XY");
        for axis in 0..2 {
            let values = quad.0.iter().map(|p| p[axis]);
            assert_close(values.clone().fold(f32::MAX, f32::min), -0.5, "min");
            assert_close(values.fold(f32::MIN, f32::max), 0.5, "max");
        }
        assert_eq!(quad.1.len(), 6, "two triangles");
        for triangle in quad.1.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(quad.0[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let normal = Vec3::new(0.0, 0.6, 0.8);
        let style = mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1));
        let mut rig = Rig::new();
        rig.effects.mark(at, normal, 0.0, style);
        let plain = rig.frame(EYE);
        rig.effects
            .mark(at, normal, std::f32::consts::FRAC_PI_2, style);
        let both = rig.frame(EYE);

        assert_eq!(plain.len(), 1, "drawn without being placed");
        let (x, y, z) = (x_axis(&plain[0]), y_axis(&plain[0]), z_axis(&plain[0]));
        assert_near(translation(&plain[0]), at + normal * MARK_OFFSET);
        assert_near(z.normalize(), normal);
        assert_close(x.length(), 0.2, "width");
        assert_close(y.length(), 0.2, "height");
        assert_close(x.dot(normal), 0.0, "X lies in the surface");
        assert_close(y.dot(normal), 0.0, "Y lies in the surface");
        assert!(x.cross(y).dot(normal) > 0.0, "front face along the normal");
        assert_near(x, normal.any_orthonormal_vector() * 0.2);
        assert_eq!(both.len(), 2);
        let rolled = both
            .iter()
            .find(|i| (x_axis(i) - y).length() < 1e-3)
            .is_some();
        assert!(rolled, "a quarter-turn roll takes X to where Y was");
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

        rig.effects.advance(Duration::from_secs(9));
        let full = rig.frame(EYE);
        assert_eq!(full.len(), 1);
        assert_close(x_axis(&full[0]).length(), 0.2, "full at 9 s");
        assert_close(y_axis(&full[0]).length(), 0.2, "full at 9 s");

        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert_close(x_axis(&half[0]).length(), 0.1, "half at 9.5 s");
        assert_close(y_axis(&half[0]).length(), 0.1, "half at 9.5 s");
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(500));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    fn mark_at_x(rig: &mut Rig, x: f32) {
        rig.effects.mark(
            Vec3::new(x, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
        );
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .flash(Vec3::new(50.0, 0.0, 0.0), 0.0, flash_style(0.4, ms(5000)));
        for i in 0..30_i16 {
            mark_at_x(&mut rig, f32::from(i));
        }
        assert_eq!(rig.effects.live(), 32);

        mark_at_x(&mut rig, 100.0);

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(streak, Vec3::new(500.0, 0.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        let mut xs: Vec<f32> = drawn.iter().map(|i| translation(i).x).collect();
        xs.sort_by(f32::total_cmp);
        let mut expected: Vec<f32> = (0..30_i16).map(f32::from).collect();
        expected.extend([100.0, 498.0]);
        assert_eq!(xs.len(), expected.len());
        for (actual, wanted) in xs.iter().zip(&expected) {
            assert_close(
                *actual,
                *wanted,
                "the flash went; the streak and marks stayed",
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

        mark_at_x(&mut rig, 100.0);

        assert_eq!(rig.effects.live(), 32);
        for (i, handle) in handles.iter().enumerate() {
            rig.effects
                .place_streak(*handle, Vec3::new(i as f32, 0.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every streak draws and no mark does");
        assert!(
            drawn.iter().all(|i| (x_axis(i).length() - 2.0).abs() < EPS),
            "all drawn instances are streaks"
        );
        for handle in &handles {
            rig.effects.end(*handle);
        }
        rig.effects.advance(ms(60));
        assert_eq!(rig.effects.live(), 0, "the streaks faded out");
        mark_at_x(&mut rig, 100.0);
        assert_eq!(rig.effects.live(), 1, "room again, so the mark is taken");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::from_secs(1)));
        mark_at_x(&mut rig, 1.0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.set_quality(1);
        mark_at_x(&mut rig, 1.0);
        assert_eq!(rig.effects.live(), 1, "only quality 0 refused them");
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            let mut frames = Vec::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.7, flash_style(0.4, ms(50)));
            rig.effects.mark(
                Vec3::new(4.0, 0.0, 1.0),
                Vec3::new(0.0, 1.0, 1.0),
                1.3,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );
            for step in [0, 20, 30, 9000, 500] {
                rig.effects.advance(ms(step));
                frames.extend(rig.frame(EYE).iter().map(|i| (i.model, i.material)));
            }
            frames
        };

        let first = run();

        assert_eq!(first.len(), 7, "flash and mark twice, then the mark thrice");
        assert_eq!(first, run());
    }

    fn any_normal() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::Y),
            Just(Vec3::Z),
            Just(-Vec3::X),
            Just(-Vec3::Y),
            Just(-Vec3::Z),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                .prop_map(|(x, y, z)| Vec3::new(x, y, z))
                .prop_filter("not near zero", |n| n.length() > 0.05),
            (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0, 0.1f32..50.0)
                .prop_map(|(x, y, z, s)| Vec3::new(x, y, z).normalize_or(Vec3::Y) * s),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in any_normal(),
            roll in -7.0f32..7.0,
        ) {
            let mut rig = Rig::new();
            rig.effects.mark(
                Vec3::new(1.0, 2.0, 3.0),
                normal,
                roll,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let model = drawn[0].model;
            prop_assert!(model.iter().flatten().all(|v| v.is_finite()));
            let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
            let unit = normal.normalize();
            prop_assert!((x.length() - 0.2).abs() < 1e-3);
            prop_assert!((y.length() - 0.2).abs() < 1e-3);
            prop_assert!((z.normalize() - unit).length() < 1e-3, "Z along the normal");
            prop_assert!(x.normalize().dot(y.normalize()).abs() < 1e-3);
            prop_assert!(x.normalize().dot(unit).abs() < 1e-3);
            prop_assert!(y.normalize().dot(unit).abs() < 1e-3);
            prop_assert!(x.cross(y).dot(unit) > 0.0, "front face along the normal");
            prop_assert!(
                (translation(&drawn[0]) - (Vec3::new(1.0, 2.0, 3.0) + unit * MARK_OFFSET))
                    .length()
                    < 1e-3,
                "lifted off the surface"
            );
        }
    }

    #[test]
    fn a_streak_a_flash_and_a_mark_draw_from_their_own_reserved_meshes() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(streak, Vec3::X * 5.0, Vec3::X);
        rig.effects
            .flash(Vec3::Y, 0.0, flash_style(0.4, Duration::from_secs(1)));
        mark_at_x(&mut rig, 2.0);

        rig.effects.draw(&mut rig.meshes, EYE);
        rig.meshes.flush(&mut rig.backend);
        let drawn: Vec<InstanceGpu> = rig.meshes.unshadowed_draws().map(|(_, i)| i).collect();

        assert_eq!(rig.backend.registered.len(), 3);
        assert_eq!(rig.meshes.live_len(), 3);
        let sizes: Vec<f32> = drawn.iter().map(|i| x_axis(i).length()).collect();
        assert_eq!(sizes.len(), 3);
        for (size, wanted) in sizes.iter().zip([2.0, 0.4, 0.2]) {
            assert_close(*size, wanted, "streak, flash, mark in id order");
        }
        for (removed, id) in [0, 1, 2].into_iter().enumerate() {
            rig.meshes.remove(WorldMeshId(EFFECT_MESH_IDS_FROM + id));
            rig.meshes.flush(&mut rig.backend);
            assert_eq!(
                rig.meshes.live_len(),
                2 - removed,
                "reserved id {id} was live"
            );
        }
    }

    #[test]
    fn effects_share_one_handle_counter_and_one_store() {
        let mut rig = Rig::new();
        let first = rig.effects.begin_streak(style(2.0, 0.1));
        mark_at_x(&mut rig, 100.0);
        let second = rig.effects.begin_streak(style(2.0, 0.1));

        assert_eq!(rig.effects.live(), 3);
        assert_ne!(first, second);
        rig.effects.place_streak(first, Vec3::X * 5.0, Vec3::X);
        rig.effects.place_streak(second, Vec3::X * 9.0, Vec3::X);
        assert_eq!(rig.frame(EYE).len(), 3, "both streaks and the mark draw");
    }

    #[test]
    fn a_flash_and_a_mark_carry_their_own_materials() {
        let mut rig = Rig::new();
        rig.effects.flash(
            Vec3::Y,
            0.0,
            FlashStyle {
                material: 3,
                ..flash_style(0.4, Duration::from_secs(1))
            },
        );
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            MarkStyle {
                material: 5,
                ..mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1))
            },
        );

        let mut materials: Vec<u32> = rig.frame(EYE).iter().map(|i| i.material).collect();

        materials.sort_unstable();
        assert_eq!(materials, [3, 5]);
    }

    #[test]
    fn a_mark_with_no_fade_stays_full_until_its_lifetime_then_is_gone() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::ZERO),
        );

        rig.effects.advance(ms(999));
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_close(x_axis(&drawn[0]).length(), 0.2, "full at 999 ms");
        assert_close(y_axis(&drawn[0]).length(), 0.2, "full at 999 ms");
        rig.effects.advance(ms(1));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_fade_longer_than_the_lifetime_shrinks_from_spawn() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::from_secs(5)),
        );

        let start = rig.frame(EYE);
        assert_eq!(start.len(), 1);
        assert_close(x_axis(&start[0]).length(), 0.2, "full at spawn");
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);

        assert_eq!(half.len(), 1);
        assert_close(x_axis(&half[0]).length(), 0.1, "half at half the lifetime");
        rig.effects.advance(ms(500));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn quality_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::Y, 0.0, flash_style(0.4, Duration::from_secs(1)));
        mark_at_x(&mut rig, 1.0);
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_mark_with_a_zero_or_non_finite_normal_is_refused() {
        let mut rig = Rig::new();
        let style = mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1));

        for normal in [
            Vec3::ZERO,
            Vec3::new(f32::NAN, 0.0, 1.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ] {
            rig.effects.mark(Vec3::ZERO, normal, 0.0, style);
        }

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, style);
        assert_eq!(rig.effects.live(), 1, "a good normal is taken");
    }

    #[test]
    fn a_flash_or_mark_with_zero_lifetime_is_refused() {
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
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        assert_eq!(rig.effects.live(), 1, "a real lifetime is taken");
    }

    #[test]
    fn a_flash_or_mark_with_a_non_finite_position_or_size_is_refused() {
        let mut rig = Rig::new();
        let long = Duration::from_secs(10);

        for at in [Vec3::new(f32::NAN, 0.0, 0.0), Vec3::splat(f32::INFINITY)] {
            rig.effects.flash(at, 0.0, flash_style(0.4, long));
            rig.effects
                .mark(at, Vec3::Y, 0.0, mark_style(0.2, long, ms(500)));
        }
        for size in [f32::NAN, f32::INFINITY] {
            rig.effects.flash(Vec3::ZERO, 0.0, flash_style(size, long));
            rig.effects
                .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(size, long, ms(500)));
        }

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, long));
        assert_eq!(rig.effects.live(), 1, "finite inputs are taken");
    }

    #[test]
    fn a_spawn_that_cannot_get_under_a_lowered_cap_is_refused_and_evicts_nothing() {
        let mut rig = Rig::new();
        for _ in 0..40 {
            rig.effects.begin_streak(style(2.0, 0.1));
        }
        mark_at_x(&mut rig, 7.0);
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 41);

        mark_at_x(&mut rig, 100.0);

        assert_eq!(rig.effects.live(), 41, "the live mark was not sacrificed");
        let drawn = rig.frame(EYE);
        assert_eq!(
            drawn.len(),
            1,
            "only the mark draws, unplaced streaks do not"
        );
        assert_near(translation(&drawn[0]), Vec3::new(7.0, 0.01, 0.0));
    }

    #[test]
    fn a_spawn_over_a_lowered_cap_drops_exactly_the_oldest_marks_it_needs() {
        let mut rig = Rig::new();
        let streaks: Vec<EffectHandle> = (0..8)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        for i in 0..34_i16 {
            mark_at_x(&mut rig, f32::from(i));
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 42);

        mark_at_x(&mut rig, 100.0);

        assert_eq!(
            rig.effects.live(),
            32,
            "11 oldest marks dropped, then one added"
        );
        for (i, handle) in streaks.iter().enumerate() {
            rig.effects
                .place_streak(*handle, Vec3::new(500.0 + i as f32, 0.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);
        let mut mark_xs: Vec<f32> = drawn
            .iter()
            .filter(|i| x_axis(i).length() < 1.0)
            .map(|i| translation(i).x)
            .collect();
        mark_xs.sort_by(f32::total_cmp);
        let mut expected: Vec<f32> = (11..34_i16).map(f32::from).collect();
        expected.push(100.0);
        assert_eq!(mark_xs.len(), expected.len());
        for (actual, wanted) in mark_xs.iter().zip(&expected) {
            assert_close(*actual, *wanted, "marks 11..34 and the new one remain");
        }
        assert_eq!(drawn.len(), 32, "all 8 streaks stayed too");
    }

    /// Places every streak, draws, and returns the sorted x of each flash or mark drawn
    /// and how many streaks drew.
    fn drawn_marks_and_streaks(rig: &mut Rig, streaks: &[EffectHandle]) -> (Vec<f32>, usize) {
        for (i, handle) in streaks.iter().enumerate() {
            rig.effects
                .place_streak(*handle, Vec3::new(500.0 + i as f32, 0.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);
        let mut marks: Vec<f32> = drawn
            .iter()
            .filter(|i| x_axis(i).length() < 1.0)
            .map(|i| translation(i).x)
            .collect();
        marks.sort_by(f32::total_cmp);
        let streak_count = drawn.len() - marks.len();
        (marks, streak_count)
    }

    #[test]
    fn a_lone_mark_among_streaks_at_the_cap_is_replaced_by_a_new_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streaks: Vec<EffectHandle> = (0..31)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        mark_at_x(&mut rig, 7.0);
        assert_eq!(rig.effects.live(), 32);

        mark_at_x(&mut rig, 100.0);

        assert_eq!(rig.effects.live(), 32);
        let (marks, streak_count) = drawn_marks_and_streaks(&mut rig, &streaks);
        assert_eq!(marks.len(), 1, "one mark: the old one went");
        assert_close(marks[0], 100.0, "the new mark");
        assert_eq!(streak_count, 31, "every streak stayed");
    }

    #[test]
    fn exactly_as_many_marks_as_needed_over_a_lowered_cap_all_drop_for_the_new_one() {
        let mut rig = Rig::new();
        let streaks: Vec<EffectHandle> = (0..31)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        for x in [1.0, 2.0, 3.0] {
            mark_at_x(&mut rig, x);
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 34, "3 over the cap of 32, so 3 must go");

        mark_at_x(&mut rig, 100.0);

        assert_eq!(rig.effects.live(), 32);
        let (marks, streak_count) = drawn_marks_and_streaks(&mut rig, &streaks);
        assert_eq!(marks.len(), 1, "all three old marks went");
        assert_close(marks[0], 100.0, "the new mark");
        assert_eq!(streak_count, 31, "every streak stayed");
    }

    #[test]
    fn a_flash_or_mark_with_a_non_finite_roll_is_refused() {
        let mut rig = Rig::new();
        let long = Duration::from_secs(10);

        for roll in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            rig.effects.flash(Vec3::ZERO, roll, flash_style(0.4, long));
            rig.effects
                .mark(Vec3::ZERO, Vec3::Y, roll, mark_style(0.2, long, ms(500)));
        }

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.flash(Vec3::ZERO, 1.5, flash_style(0.4, long));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 1.5, mark_style(0.2, long, ms(500)));
        assert_eq!(rig.effects.live(), 2, "a finite roll is taken");
    }

    #[test]
    fn a_flash_or_mark_with_a_zero_or_negative_size_is_refused() {
        let mut rig = Rig::new();
        let long = Duration::from_secs(10);

        for size in [0.0, -0.4] {
            rig.effects.flash(Vec3::ZERO, 0.0, flash_style(size, long));
            rig.effects
                .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(size, long, ms(500)));
        }

        assert_eq!(rig.effects.live(), 0, "no cap slot is taken");
        assert!(rig.frame(EYE).is_empty());
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, long));
        assert_eq!(rig.effects.live(), 1, "a positive size is taken");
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
