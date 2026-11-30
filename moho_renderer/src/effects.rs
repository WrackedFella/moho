//! Engine-drawn effects. A game follows a streak by handle (starts it, places it every
//! frame, ends it) and fires a flash or a mark and forgets it; the engine owns each one's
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

/// How far a mark floats off its surface along the normal.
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

/// A flash: a camera-facing star that shrinks over its lifetime.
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

/// A mark: a flat square on a surface that holds its size, then shrinks out.
#[derive(Debug)]
struct Mark {
    style: MarkStyle,
    at: Vec3,
    normal: Vec3,
    roll: f32,
    age: Duration,
}

impl Mark {
    /// The size factor: 1 until `lifetime - fade`, then linear to 0 at the lifetime.
    fn scale(&self) -> f32 {
        let remaining = self.style.lifetime.saturating_sub(self.age);
        if remaining.is_zero() {
            return 0.0;
        }
        if self.style.fade.is_zero() {
            return 1.0;
        }
        (remaining.as_secs_f32() / self.style.fade.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// The closed set of effect kinds sharing one store, one cap and one handle counter.
#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

impl Effect {
    /// Flashes and marks end on their own; a streak is followed by its game.
    fn is_fixed_lifetime(&self) -> bool {
        !matches!(self, Self::Streak(_))
    }

    /// The fixed lifetime of a flash or mark; `None` for a streak.
    fn lifetime(&self) -> Option<Duration> {
        match self {
            Self::Streak(_) => None,
            Self::Flash(flash) => Some(flash.style.lifetime),
            Self::Mark(mark) => Some(mark.style.lifetime),
        }
    }
}

/// The built-in meshes effects draw with, each uploaded lazily once.
#[derive(Debug, Clone, Copy)]
enum EffectMesh {
    Streak,
    Star,
    Quad,
}

impl EffectMesh {
    /// How many meshes there are; the length of `Effects::uploaded`.
    const COUNT: usize = 3;

    /// Position in `Effects::uploaded`, and the offset from `EFFECT_MESH_IDS_FROM`.
    fn index(self) -> usize {
        match self {
            Self::Streak => 0,
            Self::Star => 1,
            Self::Quad => 2,
        }
    }

    fn id(self) -> WorldMeshId {
        let offset = u64::try_from(self.index()).expect("a mesh index fits u64");
        WorldMeshId(EFFECT_MESH_IDS_FROM + offset)
    }

    fn mesh(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Star => star_mesh(),
            Self::Quad => quad_mesh(),
        }
    }
}

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    /// Whether the streak, star and quad meshes have been uploaded.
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

    /// Spawn a camera-facing flash at `at`, rolled by `roll` radians about the line of
    /// sight. At the cap the oldest flash or mark is dropped to make room; with none to
    /// drop, or with effects off, or with a zero lifetime, the spawn is refused.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        self.spawn(Effect::Flash(Flash {
            style,
            at,
            roll,
            age: Duration::ZERO,
        }));
    }

    /// Spawn a flat mark at `at` facing along `normal`, rolled by `roll` radians about it.
    /// It is lifted `MARK_OFFSET` off the surface. Capped like `flash`.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        self.spawn(Effect::Mark(Mark {
            style,
            at,
            normal,
            roll,
            age: Duration::ZERO,
        }));
    }

    /// Store a fixed-lifetime effect, evicting the oldest one when full. Streaks are
    /// followed by their game, so they are never evicted. A zero-lifetime effect is refused
    /// before anything is evicted for it.
    fn spawn(&mut self, effect: Effect) {
        if self.cap == 0 || effect.lifetime().is_some_and(|lifetime| lifetime.is_zero()) {
            return;
        }
        if self.store.len() >= self.cap {
            let oldest = self
                .store
                .iter()
                .find_map(|(handle, e)| e.is_fixed_lifetime().then_some(*handle));
            let Some(oldest) = oldest else {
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
    /// `max_age` and drop the finished ones.
    pub fn advance(&mut self, dt: Duration) {
        self.store.retain(|_, effect| match effect {
            Effect::Streak(streak) => {
                streak.age = streak.age.saturating_add(dt);
                if streak.age >= streak.style.max_age {
                    streak.ended_at.get_or_insert(streak.style.max_age);
                }
                !streak.finished_fading()
            }
            Effect::Flash(flash) => {
                flash.age = flash.age.saturating_add(dt);
                flash.age < flash.style.lifetime
            }
            Effect::Mark(mark) => {
                mark.age = mark.age.saturating_add(dt);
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

    /// Place every streak placed this frame or fading, and every live flash and mark,
    /// unshadowed. Streaks and flashes face `eye`.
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
                    let Some(transform) =
                        streak_transform(streak.head, heading, streak.style.length, width, eye)
                    else {
                        continue;
                    };
                    (EffectMesh::Streak, transform, streak.style.material)
                }
                Effect::Flash(flash) => {
                    let size = flash.style.size * flash.scale();
                    let Some(transform) =
                        facing_transform(flash.at, eye - flash.at, 0.0, flash.roll, size)
                    else {
                        continue;
                    };
                    (EffectMesh::Star, transform, flash.style.material)
                }
                Effect::Mark(mark) => {
                    let size = mark.style.size * mark.scale();
                    let Some(transform) =
                        facing_transform(mark.at, mark.normal, MARK_OFFSET, mark.roll, size)
                    else {
                        continue;
                    };
                    (EffectMesh::Quad, transform, mark.style.material)
                }
            };
            if !std::mem::replace(&mut self.uploaded[mesh.index()], true) {
                meshes.upsert_movable(mesh.id(), mesh.mesh());
            }
            meshes.place_unshadowed(mesh.id(), transform, material);
        }
    }
}

/// A mesh with +Z normals and neutral lighting channels.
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
    .expect("the channels are all one vertex count long and the indices are in range")
}

/// A four-point star in the XY plane with its tips at +-0.5, counter-clockwise seen from
/// +Z. Even vertices are tips, odd ones the notches between them.
fn star_mesh() -> WorldMesh {
    const TIP: f32 = 0.5;
    const NOTCH: f32 = 0.1;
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
    // One triangle per tip, then the square of notches in the middle.
    let indices = vec![
        7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, //
        1, 3, 5, 1, 5, 7,
    ];
    flat_mesh(positions, indices)
}

/// A unit square in the XY plane, counter-clockwise seen from +Z.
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

/// The unit X and Y of a basis around the unit `z`, turned by `roll` about it.
fn rolled_basis(z: Vec3, roll: f32) -> (Vec3, Vec3) {
    let x = z.any_orthonormal_vector();
    let y = z.cross(x);
    let (sin, cos) = roll.sin_cos();
    (x * cos + y * sin, y * cos - x * sin)
}

/// Where a square of `size` is drawn when it faces along `facing`, rolled by `roll`, and
/// is centred `offset` from `at` along `facing`; `None` when it has no size or `facing`
/// has no direction.
fn facing_transform(at: Vec3, facing: Vec3, offset: f32, roll: f32, size: f32) -> Option<Affine3A> {
    let finite = at.is_finite() && facing.is_finite() && roll.is_finite() && size.is_finite();
    if !finite || size <= 0.0 {
        return None;
    }
    let z = facing.try_normalize()?;
    let (x, y) = rolled_basis(z, roll);
    Some(Affine3A::from_cols(
        (x * size).into(),
        (y * size).into(),
        z.into(),
        (at + z * offset).into(),
    ))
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

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn is_finite(instance: &InstanceGpu) -> bool {
        instance
            .model
            .iter()
            .all(|column| column.iter().all(|v| v.is_finite()))
    }

    fn assert_near_len(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < EPS,
            "expected length {expected}, got {actual}"
        );
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(3.0, 1.0, -2.0);
        let styled = FlashStyle {
            material: 7,
            ..flash_style(0.4, ms(50))
        };
        rig.effects.flash(at, 0.0, styled);

        let full = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert_eq!(full[0].material, 7);
        assert_near(translation(&full[0]), at);
        assert_near_len(x_axis(&full[0]).length(), 0.4);
        assert_near_len(y_axis(&full[0]).length(), 0.4);
        assert_eq!(rig.effects.live(), 1);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert_eq!(half[0].material, 7);
        assert_near(translation(&half[0]), at);
        assert_near_len(x_axis(&half[0]).length(), 0.2);
        assert_near_len(y_axis(&half[0]).length(), 0.2);
        rig.effects.advance(ms(25));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.3, flash_style(0.4, ms(5_000)));
        for eye in [EYE, Vec3::new(-20.0, 5.0, 8.0)] {
            let drawn = rig.frame(eye);

            assert_eq!(drawn.len(), 1, "eye {eye}");
            assert_near(z_axis(&drawn[0]).normalize(), (eye - at).normalize());
        }

        for eye in [EYE, Vec3::new(-20.0, 5.0, 8.0), at + Vec3::Y * 4.0] {
            let mut rig = Rig::new();
            rig.effects.flash(at, 0.3, flash_style(0.4, ms(50)));

            let drawn = rig.frame(eye);

            assert_eq!(drawn.len(), 1, "eye {eye}");
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            assert!(x.dot(y).abs() < EPS, "X and Y are perpendicular");
            assert_near(z_axis(&drawn[0]).normalize(), (eye - at).normalize());
            assert!(x.cross(y).dot(eye - at) > 0.0, "front face toward the eye");
        }
    }

    #[test]
    fn a_flash_roll_turns_it_about_the_line_of_sight() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));
        let unrolled = rig.frame(EYE);
        let mut rolled_rig = Rig::new();
        rolled_rig
            .effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, ms(50)));

        let rolled = rolled_rig.frame(EYE);

        assert_eq!(unrolled.len(), 1);
        assert_eq!(rolled.len(), 1);
        assert_near(x_axis(&rolled[0]), y_axis(&unrolled[0]));
        assert_near(y_axis(&rolled[0]), -x_axis(&unrolled[0]));
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        for normal in [Vec3::Y, Vec3::new(1.0, 2.0, -2.0).normalize(), Vec3::NEG_X] {
            let mut rig = Rig::new();
            let at = Vec3::new(1.0, 2.0, 3.0);
            let marked = MarkStyle {
                material: 5,
                ..mark_style(0.2, ms(10_000), ms(1_000))
            };
            rig.effects.mark(at, normal, 0.7, marked);

            let drawn = rig.frame(EYE);

            assert_eq!(drawn.len(), 1, "normal {normal}");
            assert_eq!(drawn[0].material, 5);
            assert!(
                ((translation(&drawn[0]) - at).dot(normal) - 0.01).abs() < EPS,
                "lifted 0.01 along the normal"
            );
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            assert_near(translation(&drawn[0]), at + normal * MARK_OFFSET);
            assert_near_len(x.length(), 0.2);
            assert_near_len(y.length(), 0.2);
            assert!(x.dot(y).abs() < EPS, "a square");
            assert!(x.dot(normal).abs() < EPS && y.dot(normal).abs() < EPS);
            assert_near(z_axis(&drawn[0]).normalize(), normal);
            assert!(x.cross(y).dot(normal) > 0.0, "front face along the normal");
        }
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let style = mark_style(0.2, ms(10_000), ms(1_000));
        let mut rig = Rig::new();
        rig.effects.mark(at, Vec3::Y, 0.0, style);
        let unrolled = rig.frame(EYE);
        let mut rolled_rig = Rig::new();
        rolled_rig
            .effects
            .mark(at, Vec3::Y, std::f32::consts::FRAC_PI_2, style);

        let rolled = rolled_rig.frame(EYE);

        assert_eq!(unrolled.len(), 1);
        assert_eq!(rolled.len(), 1);
        assert_near(x_axis(&rolled[0]), y_axis(&unrolled[0]));
        assert_near(y_axis(&rolled[0]), -x_axis(&unrolled[0]));
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );
        let mut sizes = Vec::new();

        for step in [0, 4_000, 5_000, 500, 500] {
            rig.effects.advance(ms(step));
            sizes.push(rig.frame(EYE).first().map(|i| x_axis(i).length()));
        }

        let sizes: Vec<f32> = sizes.iter().map(|s| s.unwrap_or(-1.0)).collect();
        assert_near_len(sizes[0], 0.2);
        assert_near_len(sizes[1], 0.2);
        assert_near_len(sizes[2], 0.2);
        assert_near_len(sizes[3], 0.1);
        assert_eq!(sizes[4], -1.0, "gone at its lifetime");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let style = mark_style(0.2, ms(10_000), ms(1_000));
        for i in 0..32u8 {
            rig.effects
                .mark(Vec3::new(f32::from(i), 0.0, 0.0), Vec3::Y, 0.0, style);
        }

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, style);

        assert_eq!(rig.effects.live(), 32);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        let xs: Vec<f32> = drawn.iter().map(|i| translation(i).x).collect();
        assert!(xs.iter().all(|x| *x > 0.5), "the oldest, at x = 0, is gone");
        assert!(
            xs.iter().any(|x| (*x - 100.0).abs() < EPS),
            "the new one is in"
        );
    }

    #[test]
    fn a_full_cap_skips_streaks_to_drop_the_oldest_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        let style = mark_style(0.2, ms(10_000), ms(1_000));
        for i in 1..32u8 {
            rig.effects
                .mark(Vec3::new(f32::from(i), 0.0, 5.0), Vec3::Y, 0.0, style);
        }

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 5.0), Vec3::Y, 0.0, style);

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(streak, Vec3::new(0.0, 0.0, -5.0), Vec3::X);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "the streak and 31 marks");
        let marks: Vec<f32> = drawn
            .iter()
            .map(translation)
            .filter(|t| t.z > 0.0)
            .map(|t| t.x)
            .collect();
        assert_eq!(marks.len(), 31);
        assert!(
            marks.iter().all(|x| *x > 1.5),
            "the oldest mark, x = 1, is gone"
        );
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));

        assert_eq!(rig.effects.live(), 32);
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X * 4.0, Vec3::X);
        }
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every streak still draws");
        assert!(
            drawn.iter().all(|i| (x_axis(i).length() - 2.0).abs() < EPS),
            "and nothing else does"
        );
    }

    #[test]
    fn a_slot_freed_by_a_finished_streak_takes_a_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        rig.effects.end(handles[0]);
        rig.effects.advance(ms(50));
        assert_eq!(rig.effects.live(), 31);
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );
        assert_eq!(rig.effects.live(), 32, "a freed slot takes the mark");
        assert_eq!(rig.frame(EYE).len(), 1, "the mark draws unplaced");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.set_quality(4);
        assert_eq!(rig.effects.live(), 0, "refused, not queued");
        assert!(rig.frame(EYE).is_empty());
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        assert_eq!(rig.frame(EYE).len(), 1, "raising the quality allows spawns");
    }

    #[test]
    fn flash_and_mark_count_toward_live_and_share_the_cap() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);

        for i in 0..20u8 {
            rig.effects.flash(
                Vec3::new(f32::from(i), 0.0, 0.0),
                0.0,
                flash_style(0.4, ms(5_000)),
            );
        }
        for i in 0..20u8 {
            rig.effects.mark(
                Vec3::new(100.0 + f32::from(i), 0.0, 0.0),
                Vec3::Y,
                0.0,
                mark_style(0.2, ms(10_000), ms(1_000)),
            );
        }

        assert_eq!(rig.effects.live(), 32);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        let marks = drawn.iter().filter(|i| translation(i).x > 50.0).count();
        assert_eq!(marks, 20, "every mark draws");
        let mut flashes: Vec<f32> = drawn
            .iter()
            .map(|i| translation(i).x)
            .filter(|x| *x < 50.0)
            .collect();
        flashes.sort_by(f32::total_cmp);
        let newest: Vec<f32> = (8..20u8).map(f32::from).collect();
        assert_eq!(flashes, newest, "marks evicted the 8 oldest flashes");
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let build = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.4, flash_style(0.4, ms(50)));
            rig.effects.mark(
                Vec3::new(-4.0, 0.0, 2.0),
                Vec3::new(0.0, 0.6, 0.8),
                1.1,
                mark_style(0.2, ms(10_000), ms(1_000)),
            );
            rig.effects.advance(ms(20));
            rig
        };
        let (mut first, mut second) = (build(), build());

        let a = first.frame(EYE);
        let again = first.frame(EYE);
        let b = second.frame(EYE);

        assert_eq!(a.len(), 2);
        for other in [&again, &b] {
            assert_eq!(a.len(), other.len());
            for (left, right) in a.iter().zip(other) {
                assert_eq!(left.model, right.model);
                assert_eq!(left.material, right.material);
            }
        }
    }

    #[test]
    fn the_star_and_quad_are_registered_once_each() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        let mut last = Vec::new();
        rig.effects
            .flash(Vec3::new(0.0, 5.0, 0.0), 0.0, flash_style(0.4, ms(5_000)));
        rig.effects.mark(
            Vec3::new(0.0, 0.0, -5.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );

        for _ in 0..3 {
            rig.effects
                .place_streak(streak, Vec3::new(10.0, 0.0, 0.0), Vec3::X);
            rig.effects.draw(&mut rig.meshes, EYE);
            rig.meshes.flush(&mut rig.backend);
            last = rig.meshes.unshadowed_draws().collect();
            rig.meshes.clear_placements();
        }

        assert_eq!(rig.backend.registered.len(), 3, "kite, star and quad once");
        let handles: std::collections::BTreeSet<u32> = last.iter().map(|(h, _)| *h).collect();
        assert_eq!(handles.len(), 3, "three distinct meshes drawn");
        let mesh_of = |handle: u32| &rig.backend.registered[handle as usize - 1];
        let streaks: Vec<_> = last
            .iter()
            .filter(|(_, i)| translation(i).x > 5.0)
            .collect();
        let flashes: Vec<_> = last
            .iter()
            .filter(|(_, i)| translation(i).y > 4.0)
            .collect();
        let marks: Vec<_> = last
            .iter()
            .filter(|(_, i)| translation(i).z < -4.0)
            .collect();
        assert_eq!((streaks.len(), flashes.len(), marks.len()), (1, 1, 1));
        let (kite, _) = mesh_of(streaks[0].0);
        assert_eq!(kite.len(), 4);
        assert!(kite.contains(&[1.0, 0.0, 0.0]), "the kite has its head tip");
        let (star, _) = mesh_of(flashes[0].0);
        assert_eq!(star.len(), 8, "a four-point star has eight vertices");
        let (quad, _) = mesh_of(marks[0].0);
        assert_eq!(quad.len(), 4);
        assert!(quad.iter().all(|p| (p[0].abs() - 0.5).abs() < EPS));
        for (positions, indices) in &rig.backend.registered {
            assert!(positions.iter().all(|p| p[2] == 0.0), "in the XY plane");
            assert!(indices.len().is_multiple_of(3) && !indices.is_empty());
            assert!(indices.iter().all(|i| (*i as usize) < positions.len()));
        }
    }

    #[test]
    fn the_mark_quad_is_a_unit_square_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );

        rig.frame(EYE);

        assert_eq!(rig.backend.registered.len(), 1);
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 4);
        for p in positions {
            assert_near_len(p[0].abs(), 0.5);
            assert_near_len(p[1].abs(), 0.5);
        }
        assert_eq!(indices.len(), 6, "two triangles");
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!((b - a).cross(c - a).z > 0.0, "{triangle:?} faces +Z");
        }
    }

    #[test]
    fn the_flash_star_is_counter_clockwise_seen_from_plus_z() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));

        rig.frame(EYE);

        assert_eq!(rig.backend.registered.len(), 1);
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8);
        let extent = |axis: usize| {
            positions
                .iter()
                .map(|p| p[axis])
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        for axis in 0..2 {
            let (lo, hi) = extent(axis);
            assert_near_len(lo, -0.5);
            assert_near_len(hi, 0.5);
        }
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!((b - a).cross(c - a).z > 0.0, "{triangle:?} faces +Z");
        }
    }

    #[test]
    fn a_zero_lifetime_flash_draws_nothing_and_expires() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects.flash(Vec3::Y, 0.0, flash_style(0.4, ms(50)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1, "only the flash with a lifetime");
        assert!(is_finite(&drawn[0]));
        rig.effects.advance(ms(1));
        assert_eq!(rig.effects.live(), 1, "the zero-lifetime flash expired");
    }

    #[test]
    fn a_zero_lifetime_mark_draws_nothing_and_expires() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );
        rig.effects.mark(
            Vec3::Y,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1, "only the mark with a lifetime");
        assert!(is_finite(&drawn[0]));
        rig.effects.advance(ms(1));
        assert_eq!(rig.effects.live(), 1, "the zero-lifetime mark expired");
    }

    #[test]
    fn each_effect_mesh_lives_under_its_own_reserved_id() {
        // (id offset, how to tell that kind's instance apart by where it was spawned)
        type Kind = (u64, fn(Vec3) -> bool);
        let kinds: [Kind; 3] = [(0, |t| t.x > 5.0), (1, |t| t.y > 4.0), (2, |t| t.z < -4.0)];
        for (offset, is_kind) in kinds {
            let mut rig = Rig::new();
            let streak = rig.effects.begin_streak(style(2.0, 0.1));
            rig.effects
                .flash(Vec3::new(0.0, 5.0, 0.0), 0.0, flash_style(0.4, ms(5_000)));
            rig.effects.mark(
                Vec3::new(0.0, 0.0, -5.0),
                Vec3::Y,
                0.0,
                mark_style(0.2, ms(10_000), ms(1_000)),
            );
            rig.effects
                .place_streak(streak, Vec3::new(10.0, 0.0, 0.0), Vec3::X);
            assert_eq!(rig.frame(EYE).len(), 3);
            assert_eq!(rig.meshes.live_len(), 3);

            rig.meshes
                .remove(WorldMeshId(EFFECT_MESH_IDS_FROM + offset));
            rig.effects
                .place_streak(streak, Vec3::new(10.0, 0.0, 0.0), Vec3::X);
            let drawn = rig.frame(EYE);

            assert_eq!(rig.meshes.live_len(), 2, "offset {offset}");
            assert_eq!(drawn.len(), 2, "offset {offset}");
            assert!(
                drawn.iter().all(|i| !is_kind(translation(i))),
                "removing id +{offset} takes out exactly its own kind"
            );
        }
    }

    #[test]
    fn facing_transform_accepts_valid_input_and_offsets_along_the_facing() {
        let at = Vec3::new(1.0, 2.0, 3.0);

        let transform = facing_transform(at, Vec3::new(0.0, 4.0, 0.0), 0.5, 0.3, 2.0)
            .expect("finite input with a positive size");

        assert_near(Vec3::from(transform.translation), at + Vec3::Y * 0.5);
        assert_near_len(Vec3::from(transform.matrix3.x_axis).length(), 2.0);
        assert_near(Vec3::from(transform.matrix3.z_axis), Vec3::Y);
    }

    #[test]
    fn facing_transform_rejects_each_non_finite_input_on_its_own() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let facing = Vec3::Y;
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(
                facing_transform(Vec3::new(bad, 2.0, 3.0), facing, 0.0, 0.3, 1.0).is_none(),
                "at {bad}"
            );
            assert!(
                facing_transform(at, Vec3::new(0.0, bad, 0.0), 0.0, 0.3, 1.0).is_none(),
                "facing {bad}"
            );
            assert!(
                facing_transform(at, facing, 0.0, bad, 1.0).is_none(),
                "roll {bad}"
            );
            assert!(
                facing_transform(at, facing, 0.0, 0.3, bad).is_none(),
                "size {bad}"
            );
        }
    }

    #[test]
    fn facing_transform_rejects_a_zero_negative_or_directionless_input() {
        let at = Vec3::new(1.0, 2.0, 3.0);

        assert!(
            facing_transform(at, Vec3::Y, 0.0, 0.3, 0.0).is_none(),
            "zero size"
        );
        assert!(
            facing_transform(at, Vec3::Y, 0.0, 0.3, -1.0).is_none(),
            "negative size"
        );
        assert!(
            facing_transform(at, Vec3::ZERO, 0.0, 0.3, 1.0).is_none(),
            "no facing"
        );
    }

    #[test]
    fn a_fade_longer_than_the_lifetime_starts_below_full_size_and_never_exceeds_it() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(1_000), ms(4_000)),
        );

        let start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let middle = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let end = rig.frame(EYE);

        assert_eq!(start.len(), 1);
        assert!(is_finite(&start[0]));
        assert_near_len(x_axis(&start[0]).length(), 0.05);
        assert_eq!(middle.len(), 1);
        assert_near_len(x_axis(&middle[0]).length(), 0.025);
        assert!(end.is_empty(), "gone at its lifetime");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_zero_lifetime_flash_does_not_evict_a_live_mark_at_a_full_cap() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let style = mark_style(0.2, ms(10_000), ms(1_000));
        for i in 0..32u8 {
            rig.effects
                .mark(Vec3::new(f32::from(i), 0.0, 0.0), Vec3::Y, 0.0, style);
        }

        rig.effects
            .flash(Vec3::ZERO, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );

        assert_eq!(rig.effects.live(), 32);
        let xs: Vec<f32> = rig.frame(EYE).iter().map(|i| translation(i).x).collect();
        assert_eq!(xs.len(), 32);
        assert!(
            xs.iter().any(|x| x.abs() < 0.5),
            "the oldest mark, x = 0, stays"
        );
    }

    #[test]
    fn a_mark_with_an_extreme_normal_draws_a_finite_basis_or_nothing() {
        let normals = [
            Vec3::Y * 1e-30,
            Vec3::Y * 1e30,
            Vec3::Y * 1e-45,
            Vec3::new(f32::NAN, 1.0, 0.0),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
        ];
        for normal in normals {
            let mut rig = Rig::new();
            rig.effects.mark(
                Vec3::ZERO,
                normal,
                0.5,
                mark_style(0.2, ms(10_000), ms(1_000)),
            );

            let drawn = rig.frame(EYE);

            assert!(drawn.len() <= 1, "normal {normal}");
            for instance in &drawn {
                assert!(is_finite(instance), "normal {normal}");
                assert_near_len(x_axis(instance).length(), 0.2);
                assert_near_len(z_axis(instance).length(), 1.0);
            }
            assert_eq!(rig.effects.live(), 1, "still live until it expires");
        }
    }

    #[test]
    fn a_flash_at_the_eye_draws_nothing_then_draws_once_the_eye_moves() {
        let mut rig = Rig::new();
        let at = Vec3::new(3.0, 1.0, -2.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(5_000)));

        let on_it = rig.frame(at);
        let moved = rig.frame(EYE);

        assert!(on_it.is_empty());
        assert_eq!(moved.len(), 1);
        assert!(is_finite(&moved[0]));
        assert_near(z_axis(&moved[0]).normalize(), (EYE - at).normalize());
        assert_eq!(rig.effects.live(), 1);
    }

    #[test]
    fn a_huge_advance_removes_flash_and_mark_without_overflowing() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(
            Vec3::Y,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(streak, Vec3::X, Vec3::X);

        rig.effects
            .advance(Duration::from_secs(u64::from(u32::MAX) * 4));
        rig.effects.advance(Duration::MAX);
        rig.effects.advance(Duration::MAX);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_zero_fade_mark_never_draws_a_non_finite_transform_and_ends_at_its_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(1_000), Duration::ZERO),
        );
        rig.effects.mark(
            Vec3::Y,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );

        for step in [0, 500, 499] {
            rig.effects.advance(ms(step));
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 2, "both draw until the short lifetime");
            assert!(drawn.iter().all(is_finite));
            let short = drawn
                .iter()
                .find(|i| translation(i).x > 0.5)
                .expect("the zero-fade mark, at x = 1");
            assert_near_len(x_axis(short).length(), 0.2);
        }
        rig.effects.advance(ms(1));

        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 1, "the zero-fade mark is gone at 1 s");
        assert!(drawn.iter().all(is_finite));
        assert_eq!(rig.effects.live(), 1);
    }

    #[test]
    fn lowering_quality_to_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(
            Vec3::Y,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_spawn_over_a_lowered_cap_swaps_out_only_the_oldest_effect() {
        let mut rig = Rig::new();
        let style = mark_style(0.2, ms(10_000), ms(1_000));
        for i in 0..40u8 {
            rig.effects
                .mark(Vec3::new(f32::from(i), 0.0, 0.0), Vec3::Y, 0.0, style);
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 40, "kept though over the new cap");

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, style);

        assert_eq!(rig.effects.live(), 40, "one out, one in");
        let xs: Vec<f32> = rig.frame(EYE).iter().map(|i| translation(i).x).collect();
        assert_eq!(xs.len(), 40);
        assert!(xs.iter().all(|x| *x > 0.5), "only the oldest, x = 0, went");
        assert!(xs.iter().any(|x| (*x - 1.0).abs() < EPS), "x = 1 stays");
        assert!(
            xs.iter().any(|x| (*x - 100.0).abs() < EPS),
            "the new one is in"
        );
    }

    #[test]
    fn a_spawn_over_a_lowered_cap_of_streaks_is_refused_and_evicts_nothing() {
        let mut rig = Rig::new();
        let handles: Vec<EffectHandle> = (0..40)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        rig.effects.set_quality(1);

        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );

        assert_eq!(rig.effects.live(), 40);
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X * 4.0, Vec3::X);
        }
        assert_eq!(rig.frame(EYE).len(), 40, "every streak stays");
        rig.effects.set_quality(4);
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(10_000), ms(1_000)),
        );
        assert_eq!(rig.effects.live(), 41, "raising the cap lets a mark in");
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            axis in prop_oneof![
                Just(Vec3::X),
                Just(Vec3::NEG_X),
                Just(Vec3::Y),
                Just(Vec3::NEG_Y),
                Just(Vec3::Z),
                Just(Vec3::NEG_Z),
                (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                    .prop_filter_map("a direction", |(x, y, z)| Vec3::new(x, y, z).try_normalize()),
            ],
            roll in -7.0f32..7.0,
            size in 0.01f32..5.0,
        ) {
            let mut rig = Rig::new();
            rig.effects
                .mark(Vec3::new(1.0, 2.0, 3.0), axis, roll, mark_style(size, ms(10_000), ms(1_000)));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            prop_assert!(is_finite(&drawn[0]));
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            prop_assert!((x.length() - size).abs() < 1e-3);
            prop_assert!((y.length() - size).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3);
            prop_assert!(x.dot(axis).abs() < 1e-3 && y.dot(axis).abs() < 1e-3);
            prop_assert!((z_axis(&drawn[0]).normalize() - axis).length() < 1e-3);
            prop_assert!(x.cross(y).dot(axis) > 0.0, "front face along the normal");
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
