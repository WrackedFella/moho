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

/// A muzzle-flash star: it faces the eye and shrinks linearly to nothing over its lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    /// Width across the star at spawn.
    pub size: f32,
    pub material: u32,
    /// How long it lives; zero refuses the spawn.
    pub lifetime: Duration,
}

/// An impact mark: a flat square that holds full size, then shrinks out over its fade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    /// Side length of the square.
    pub size: f32,
    pub material: u32,
    /// How long it lives; zero refuses the spawn.
    pub lifetime: Duration,
    /// The shrinking span at the end of the lifetime; longer than the lifetime clamps to it.
    pub fade: Duration,
}

/// How far a mark floats off its surface along the normal, the z-fight margin.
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

/// What a fixed-lifetime effect looks like and where it sits.
#[derive(Debug)]
enum Shape {
    Flash {
        at: Vec3,
        roll: f32,
        size: f32,
    },
    Mark {
        at: Vec3,
        /// Unit surface normal.
        normal: Vec3,
        roll: f32,
        size: f32,
        fade: Duration,
    },
}

/// A flash or mark: it lives a fixed lifetime and is never placed or ended by its game.
#[derive(Debug)]
struct Timed {
    shape: Shape,
    material: u32,
    lifetime: Duration,
    age: Duration,
}

impl Timed {
    /// Where it draws now, which mesh it uses and its material, or `None` when it has
    /// nothing to draw.
    fn placement(&self, eye: Vec3) -> Option<(Slot, Affine3A, u32)> {
        let (slot, size, centre, normal, roll) = match self.shape {
            Shape::Flash { at, roll, size } => {
                let facing = (eye - at).try_normalize().unwrap_or(Vec3::Z);
                (
                    Slot::Star,
                    size * self.scale(self.lifetime),
                    at,
                    facing,
                    roll,
                )
            }
            Shape::Mark {
                at,
                normal,
                roll,
                size,
                fade,
            } => (
                Slot::Quad,
                size * self.scale(fade.min(self.lifetime)),
                at + normal * MARK_OFFSET,
                normal,
                roll,
            ),
        };
        if !(is_drawable_size(size) && eye.is_finite()) {
            return None;
        }
        let x0 = normal.any_orthonormal_vector();
        let y0 = normal.cross(x0);
        let (sin, cos) = roll.sin_cos();
        let transform = Affine3A::from_cols(
            ((x0 * cos + y0 * sin) * size).into(),
            ((y0 * cos - x0 * sin) * size).into(),
            normal.into(),
            centre.into(),
        );
        transform
            .is_finite()
            .then_some((slot, transform, self.material))
    }

    /// 1 until `span` before the end of the lifetime, then falling linearly to 0; a zero
    /// span holds 1 to the end.
    fn scale(&self, span: Duration) -> f32 {
        if span.is_zero() {
            return 1.0;
        }
        let remaining = self.lifetime.saturating_sub(self.age);
        (remaining.as_secs_f32() / span.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// A flash or mark of this size can be seen; anything else is refused at spawn.
fn is_drawable_size(size: f32) -> bool {
    size.is_finite() && size > 0.0
}

/// A flash or mark with this position, roll and size can be spawned.
fn is_spawnable(at: Vec3, roll: f32, size: f32) -> bool {
    at.is_finite() && roll.is_finite() && is_drawable_size(size)
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Timed(Timed),
}

/// Which of the effect meshes a draw uses; ids follow `EFFECT_MESH_IDS_FROM` in order.
#[derive(Debug, Clone, Copy)]
enum Slot {
    Streak,
    Star,
    Quad,
}

impl Slot {
    fn offset(self) -> u8 {
        match self {
            Self::Streak => 0,
            Self::Star => 1,
            Self::Quad => 2,
        }
    }

    fn index(self) -> usize {
        usize::from(self.offset())
    }

    fn id(self) -> WorldMeshId {
        WorldMeshId(EFFECT_MESH_IDS_FROM + u64::from(self.offset()))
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
    uploaded: [bool; 3],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            uploaded: [false; 3],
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

    /// Spawn a flash at `at` that faces the eye, turned by `roll` radians. It is refused,
    /// changing nothing, for a zero lifetime, a non-finite `at` or `roll`, or a size that
    /// is not finite and above zero; it also follows the cap rules of `mark`.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if !is_spawnable(at, roll, style.size) {
            return;
        }
        self.spawn_timed(
            Shape::Flash {
                at,
                roll,
                size: style.size,
            },
            style.material,
            style.lifetime,
        );
    }

    /// Spawn a flat mark at `at` lying along `normal` (any length), turned by `roll`
    /// radians. It is refused, changing nothing, for a zero lifetime, a non-finite `at` or
    /// `roll`, a size that is not finite and above zero, or a zero or non-finite `normal`.
    /// At the cap the oldest flashes and marks are dropped to make room; if streaks alone
    /// fill the cap the mark is refused and nothing is dropped.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        if !is_spawnable(at, roll, style.size) {
            return;
        }
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        self.spawn_timed(
            Shape::Mark {
                at,
                normal,
                roll,
                size: style.size,
                fade: style.fade,
            },
            style.material,
            style.lifetime,
        );
    }

    fn spawn_timed(&mut self, shape: Shape, material: u32, lifetime: Duration) {
        if lifetime.is_zero() {
            return;
        }
        let timed = self
            .store
            .values()
            .filter(|effect| matches!(effect, Effect::Timed(_)))
            .count();
        if self.store.len() - timed >= self.cap {
            return;
        }
        while self.store.len() >= self.cap {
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
        self.store.insert(
            handle,
            Effect::Timed(Timed {
                shape,
                material,
                lifetime,
                age: Duration::ZERO,
            }),
        );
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
                    streak.age = streak.age.saturating_add(dt);
                    if streak.age >= streak.style.max_age {
                        streak.ended_at.get_or_insert(streak.style.max_age);
                    }
                }
                Effect::Timed(timed) => timed.age = timed.age.saturating_add(dt),
            }
        }
        self.store.retain(|_, effect| match effect {
            Effect::Streak(streak) => !streak.finished_fading(),
            Effect::Timed(timed) => timed.age < timed.lifetime,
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

    /// Place every flash and mark, and every streak placed this frame or fading,
    /// unshadowed; streaks and flashes face `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let placement = match effect {
                Effect::Streak(streak) => streak_placement(streak, eye),
                Effect::Timed(timed) => timed.placement(eye),
            };
            let Some((slot, transform, material)) = placement else {
                continue;
            };
            if !std::mem::replace(&mut self.uploaded[slot.index()], true) {
                meshes.upsert_movable(slot.id(), slot.mesh());
            }
            meshes.place_unshadowed(slot.id(), transform, material);
        }
    }
}

/// Where a streak draws this frame, or `None` when it is not placed, fading or drawable.
/// Consumes the streak's placement for the frame.
fn streak_placement(streak: &mut Streak, eye: Vec3) -> Option<(Slot, Affine3A, u32)> {
    let placed = std::mem::take(&mut streak.placed_this_frame);
    if !placed && streak.ended_at.is_none() {
        return None;
    }
    let heading = streak.heading?;
    let width = streak.style.width * streak.width_scale();
    streak_transform(streak.head, heading, streak.style.length, width, eye)
        .map(|transform| (Slot::Streak, transform, streak.style.material))
}

/// A flat mesh facing +Z: the given outline and triangles, counter-clockwise seen from +Z.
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

/// A four-point star centred on the origin, points on the axes at 0.5, notches between.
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
        vec![7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, 1, 3, 5, 1, 5, 7],
    )
}

/// A unit square centred on the origin.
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

    const AT: Vec3 = Vec3::new(1.0, 2.0, 3.0);

    fn flash_of(size: f32, lifetime: Duration) -> FlashStyle {
        FlashStyle {
            size,
            material: 0,
            lifetime,
        }
    }

    fn mark_of(size: f32, lifetime: Duration, fade: Duration) -> MarkStyle {
        MarkStyle {
            size,
            material: 0,
            lifetime,
            fade,
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn is_finite(instance: &InstanceGpu) -> bool {
        instance.model.iter().flatten().all(|v| v.is_finite())
    }

    fn assert_length(axis: Vec3, expected: f32) {
        assert!(
            (axis.length() - expected).abs() < EPS,
            "expected length {expected}, got {}",
            axis.length()
        );
    }

    /// The x of every drawn instance, ascending.
    fn drawn_xs(drawn: &[InstanceGpu]) -> Vec<f32> {
        let mut xs: Vec<f32> = drawn.iter().map(|i| translation(i).x).collect();
        xs.sort_by(f32::total_cmp);
        xs
    }

    fn assert_xs(drawn: &[InstanceGpu], expected: &[f32]) {
        let xs = drawn_xs(drawn);
        assert_eq!(xs.len(), expected.len(), "drawn x positions {xs:?}");
        for (actual, wanted) in xs.iter().zip(expected) {
            assert!(
                (actual - wanted).abs() < EPS,
                "drawn {xs:?}, want {expected:?}"
            );
        }
    }

    fn marks_at_x(rig: &mut Rig, xs: impl Iterator<Item = u8>) {
        for x in xs {
            rig.effects.mark(
                Vec3::new(f32::from(x), 0.0, 0.0),
                Vec3::Z,
                0.0,
                mark_of(0.2, secs(10), secs(1)),
            );
        }
    }

    impl Rig {
        /// Like `frame`, with the backend mesh handle of every instance.
        fn frame_by_mesh(&mut self, eye: Vec3) -> Vec<(u32, InstanceGpu)> {
            self.effects.draw(&mut self.meshes, eye);
            self.meshes.flush(&mut self.backend);
            let drawn = self.meshes.unshadowed_draws().collect();
            self.meshes.clear_placements();
            drawn
        }
    }

    /// Triangle indices all in range and counter-clockwise seen from +Z; the summed area.
    fn ccw_area_seen_from_plus_z(positions: &[[f32; 3]], indices: &[u32]) -> f32 {
        assert_eq!(indices.len() % 3, 0, "whole triangles");
        let mut area = 0.0;
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2]
                .map(|i| Vec3::from(positions[usize::try_from(triangle[i]).expect("index fits")]));
            let twice_area = (b - a).cross(c - a).z;
            assert!(
                twice_area > 0.0,
                "triangle {triangle:?} is counter-clockwise"
            );
            area += twice_area / 2.0;
        }
        area
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let style = FlashStyle {
            size: 0.4,
            material: 5,
            lifetime: ms(50),
        };
        rig.effects.flash(AT, 0.0, style);

        let full = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert_near(translation(&full[0]), AT);
        assert_length(x_axis(&full[0]), 0.4);
        assert_length(y_axis(&full[0]), 0.4);
        assert_eq!(full[0].material, 5);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);

        assert_eq!(half.len(), 1);
        assert_near(translation(&half[0]), AT);
        assert_length(x_axis(&half[0]), 0.2);
        assert_length(y_axis(&half[0]), 0.2);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));

        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let eyes = [
            EYE,
            AT + Vec3::Y * 5.0,
            AT - Vec3::Y * 4.0,
            AT - Vec3::Z * 3.0,
            AT + Vec3::new(-2.0, 1.0, 7.0),
        ];
        for eye in eyes {
            let mut rolled = Rig::new();
            let mut flat = Rig::new();
            rolled
                .effects
                .flash(AT, std::f32::consts::FRAC_PI_2, flash_of(0.4, ms(50)));
            flat.effects.flash(AT, 0.0, flash_of(0.4, ms(50)));

            let drawn = flat.frame(eye);
            let turned = rolled.frame(eye);

            assert_eq!(drawn.len(), 1, "eye {eye}");
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            assert_length(x, 0.4);
            assert_length(y, 0.4);
            assert!(x.dot(y).abs() < EPS, "square on, eye {eye}");
            assert_near(x.cross(y).normalize(), (eye - AT).normalize());
            assert_eq!(turned.len(), 1);
            assert_near(x_axis(&turned[0]), y);
            assert_near(y_axis(&turned[0]), -x);
        }
    }

    #[test]
    fn a_flash_is_finite_when_the_eye_is_on_its_spot() {
        let mut rig = Rig::new();
        rig.effects.flash(AT, 0.3, flash_of(0.4, ms(50)));

        let drawn = rig.frame(AT);

        assert_eq!(drawn.len(), 1);
        assert!(drawn.iter().all(is_finite));
        assert_length(x_axis(&drawn[0]), 0.4);
        assert_length(y_axis(&drawn[0]), 0.4);
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let normal = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, normal, 0.0, mark_of(0.2, secs(10), secs(1)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
        assert_near(translation(&drawn[0]), AT + normal * MARK_OFFSET);
        let lift = (translation(&drawn[0]) - AT).dot(normal);
        assert!(
            lift > 0.0 && lift < 0.05,
            "a small lift off the surface, got {lift}"
        );
        assert_length(x, 0.2);
        assert_length(y, 0.2);
        assert!(x.dot(normal).abs() < EPS, "x lies in the surface");
        assert!(y.dot(normal).abs() < EPS, "y lies in the surface");
        assert!(x.dot(y).abs() < EPS, "square");
        assert_near(x.cross(y).normalize(), normal);
    }

    #[test]
    fn a_mark_normalises_its_normal_and_carries_its_material() {
        let mut rig = Rig::new();
        let style = MarkStyle {
            material: 9,
            ..mark_of(0.2, secs(10), secs(1))
        };

        rig.effects.mark(AT, Vec3::Z * 4.0, 0.0, style);
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), AT + Vec3::Z * MARK_OFFSET);
        assert_length(x_axis(&drawn[0]), 0.2);
        assert_near(
            x_axis(&drawn[0]).cross(y_axis(&drawn[0])).normalize(),
            Vec3::Z,
        );
        assert_eq!(drawn[0].material, 9);
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let normal = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        let mut flat = Rig::new();
        let mut rolled = Rig::new();
        flat.effects
            .mark(AT, normal, 0.0, mark_of(0.2, secs(10), secs(1)));
        rolled.effects.mark(
            AT,
            normal,
            std::f32::consts::FRAC_PI_2,
            mark_of(0.2, secs(10), secs(1)),
        );

        let before = flat.frame(EYE);
        let after = rolled.frame(EYE);

        assert_eq!((before.len(), after.len()), (1, 1));
        assert_near(translation(&after[0]), translation(&before[0]));
        assert_near(x_axis(&after[0]), y_axis(&before[0]));
        assert_near(y_axis(&after[0]), -x_axis(&before[0]));
    }

    #[test]
    fn a_mark_does_not_turn_to_the_eye() {
        let mut near = Rig::new();
        let mut far = Rig::new();
        near.effects
            .mark(AT, Vec3::Y, 0.4, mark_of(0.2, secs(10), secs(1)));
        far.effects
            .mark(AT, Vec3::Y, 0.4, mark_of(0.2, secs(10), secs(1)));

        let first = near.frame(EYE);
        let second = far.frame(Vec3::new(-30.0, 8.0, 2.0));

        assert_eq!(first.len(), 1);
        assert_eq!(first[0].model, second[0].model);
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));

        rig.effects.advance(secs(5));
        let early = rig.frame(EYE);
        rig.effects.advance(secs(4));
        let full = rig.frame(EYE);

        assert_eq!((early.len(), full.len()), (1, 1));
        assert_length(x_axis(&early[0]), 0.2);
        assert_length(x_axis(&full[0]), 0.2);
        assert_length(y_axis(&full[0]), 0.2);

        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);

        assert_eq!(half.len(), 1);
        assert_length(x_axis(&half[0]), 0.1);
        assert_length(y_axis(&half[0]), 0.1);
        assert_near(translation(&half[0]), translation(&full[0]));
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(500));

        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        fn spawn(rig: &mut Rig, flash: bool, x: u8) {
            if flash {
                rig.effects.flash(
                    Vec3::new(f32::from(x), 0.0, 0.0),
                    0.0,
                    flash_of(0.4, secs(10)),
                );
            } else {
                marks_at_x(rig, x..=x);
            }
        }
        for (oldest_is_flash, newcomer_is_flash) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let mut rig = Rig::new();
            rig.effects.set_quality(1);
            spawn(&mut rig, oldest_is_flash, 0);
            marks_at_x(&mut rig, 1..32);
            assert_eq!(rig.effects.live(), 32);

            spawn(&mut rig, newcomer_is_flash, 100);

            let case =
                format!("oldest flash {oldest_is_flash}, newcomer flash {newcomer_is_flash}");
            assert_eq!(rig.effects.live(), 32, "{case}");
            let mut expected: Vec<f32> = (1u8..32).map(f32::from).collect();
            expected.push(100.0);
            assert_xs(&rig.frame(EYE), &expected);
        }
    }

    #[test]
    fn a_full_cap_never_evicts_a_streak_older_than_the_marks() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        marks_at_x(&mut rig, 0..31);
        assert_eq!(rig.effects.live(), 32);

        marks_at_x(&mut rig, 100..101);
        rig.effects
            .place_streak(streak, Vec3::new(500.0, 0.0, 0.0), Vec3::X);

        assert_eq!(rig.effects.live(), 32);
        let mut expected: Vec<f32> = (1u8..31).map(f32::from).collect();
        expected.push(100.0);
        expected.push(498.0);
        assert_xs(&rig.frame(EYE), &expected);
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let mut streaks = Vec::new();
        for x in 0u8..32 {
            let handle = rig.effects.begin_streak(style(2.0, 0.1));
            rig.effects
                .place_streak(handle, Vec3::new(f32::from(x), 0.0, 0.0), Vec3::X);
            streaks.push(handle);
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::new(0.0, 50.0, 0.0),
            Vec3::Z,
            0.0,
            mark_of(0.2, secs(10), secs(1)),
        );
        rig.effects
            .flash(Vec3::new(0.0, 60.0, 0.0), 0.0, flash_of(0.4, secs(10)));
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let expected: Vec<f32> = (0u8..32).map(|x| f32::from(x) - 2.0).collect();
        assert_xs(&drawn, &expected);
        assert!(drawn.iter().all(|i| translation(i).y.abs() < EPS));

        for handle in streaks {
            rig.effects.end(handle);
        }
        rig.effects.advance(secs(1));

        assert_eq!(rig.effects.live(), 0, "the refused ones were not kept");
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(AT, 0.0, flash_of(0.4, ms(50)));
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.flash(AT, 0.0, flash_of(0.4, ms(50)));
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn flashes_and_marks_count_against_the_cap_with_streaks() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for _ in 0..31 {
            rig.effects.begin_streak(style(2.0, 0.1));
        }
        rig.effects.flash(AT, 0.0, flash_of(0.4, secs(10)));
        assert_eq!(rig.effects.live(), 32, "the flash took the last place");

        rig.effects.begin_streak(style(2.0, 0.1));

        assert_eq!(rig.effects.live(), 32, "the streak did not fit");
    }

    fn spawn_and_draw() -> Vec<Vec<([[f32; 4]; 4], u32)>> {
        let mut rig = Rig::new();
        rig.effects.flash(AT, 0.7, flash_of(0.4, ms(50)));
        rig.effects.mark(
            AT + Vec3::X,
            Vec3::new(0.0, 1.0, 1.0),
            1.3,
            mark_of(0.2, ms(100), ms(40)),
        );
        let mut frames = Vec::new();
        for step in [0, 20, 50, 40] {
            rig.effects.advance(ms(step));
            let drawn = rig.frame(EYE);
            frames.push(drawn.iter().map(|i| (i.model, i.material)).collect());
        }
        frames
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let first = spawn_and_draw();
        let second = spawn_and_draw();

        let mut fresh = Rig::new();
        assert_eq!(first, second);
        assert_eq!(fresh.effects.live(), 0, "nothing carries between stores");
        assert!(fresh.frame(EYE).is_empty());
        assert_eq!(first[0].len(), 2, "both drew at the start");
        assert_eq!(first[3].len(), 0, "and both expired by the end");
    }

    #[test]
    fn the_flash_star_is_a_four_point_star_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.flash(AT, 0.0, flash_of(0.4, ms(50)));

        for _ in 0..3 {
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "uploaded once");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8);
        assert!(positions.iter().all(|p| p[2] == 0.0), "in the XY plane");
        let radii: Vec<f32> = positions.iter().map(|p| p[0].hypot(p[1])).collect();
        let points = radii.iter().filter(|r| (**r - 0.5).abs() < EPS).count();
        let notches = radii
            .iter()
            .filter(|r| **r > EPS && **r < 0.5 - EPS)
            .count();
        assert_eq!((points, notches), (4, 4), "radii {radii:?}");
        for p in positions {
            let turned = [-p[1], p[0]];
            assert!(
                positions
                    .iter()
                    .any(|q| (q[0] - turned[0]).abs() < EPS && (q[1] - turned[1]).abs() < EPS),
                "four-fold symmetric: {p:?} turned has no partner"
            );
        }
        let area = ccw_area_seen_from_plus_z(positions, indices);
        assert!(area > 0.1 && area < 0.5, "a star's area, got {area}");
        for vertex in 0..8u32 {
            assert!(indices.contains(&vertex), "vertex {vertex} is used");
        }
    }

    #[test]
    fn the_mark_quad_is_a_unit_square_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));

        for _ in 0..3 {
            rig.frame(EYE);
        }

        assert_eq!(rig.backend.registered.len(), 1, "uploaded once");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 4);
        for corner in [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
            assert!(
                positions
                    .iter()
                    .any(|p| p[0] == corner[0] && p[1] == corner[1] && p[2] == 0.0),
                "corner {corner:?} in {positions:?}"
            );
        }
        let area = ccw_area_seen_from_plus_z(positions, indices);
        assert!((area - 1.0).abs() < EPS, "unit area, got {area}");
    }

    #[test]
    fn streak_flash_and_mark_use_three_distinct_meshes() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(streak, Vec3::X * 5.0, Vec3::X);
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));
        rig.effects.flash(AT, 0.0, flash_of(0.4, ms(50)));

        let drawn = rig.frame_by_mesh(EYE);

        assert_eq!(drawn.len(), 3);
        let handles: std::collections::BTreeSet<u32> = drawn.iter().map(|(h, _)| *h).collect();
        assert_eq!(handles.len(), 3, "three meshes");
        assert_eq!(rig.backend.registered.len(), 3);
        let shapes: std::collections::BTreeSet<&str> = drawn
            .iter()
            .map(|(handle, _)| {
                let index = usize::try_from(*handle).expect("handle fits") - 1;
                let positions = &rig.backend.registered[index].0;
                let min_x = positions.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
                match (positions.len(), min_x) {
                    (4, 0.0) => "kite",
                    (4, -0.5) => "quad",
                    (8, _) => "star",
                    _ => "unknown",
                }
            })
            .collect();
        assert_eq!(shapes, ["kite", "quad", "star"].into_iter().collect());
    }

    #[test]
    fn a_zero_lifetime_flash_or_mark_is_refused() {
        for flash in [true, false] {
            let mut rig = Rig::new();
            let spawn = |rig: &mut Rig, lifetime: Duration| {
                if flash {
                    rig.effects.flash(AT, 0.0, flash_of(0.4, lifetime));
                } else {
                    rig.effects
                        .mark(AT, Vec3::Y, 0.0, mark_of(0.2, lifetime, ms(500)));
                }
            };

            spawn(&mut rig, Duration::ZERO);

            assert_eq!(rig.effects.live(), 0, "flash {flash}");
            assert!(rig.frame(EYE).is_empty(), "flash {flash}");
            spawn(&mut rig, secs(1));
            assert_eq!(rig.effects.live(), 1, "a normal one is live, flash {flash}");
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 1, "only the normal one draws, flash {flash}");
            assert!(is_finite(&drawn[0]));
        }
    }

    #[test]
    fn a_mark_fade_longer_than_its_lifetime_is_clamped_to_it() {
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(1), secs(4)));

        let start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(250));
        let quarter = rig.frame(EYE);
        rig.effects.advance(ms(250));

        assert_eq!((start.len(), half.len(), quarter.len()), (1, 1, 1));
        assert_length(x_axis(&start[0]), 0.2);
        assert_length(x_axis(&half[0]), 0.1);
        assert_length(y_axis(&half[0]), 0.1);
        assert_length(x_axis(&quarter[0]), 0.05);
        assert!(rig.frame(EYE).is_empty(), "gone at its lifetime");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_or_mark_with_a_bad_normal_or_position_is_refused() {
        let style = mark_of(0.2, secs(10), secs(1));
        let bad_normals = [
            Vec3::ZERO,
            Vec3::new(f32::NAN, 0.0, 1.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ];
        let bad_positions = [
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ];
        let mut rig = Rig::new();

        for normal in bad_normals {
            rig.effects.mark(AT, normal, 0.0, style);
        }
        for at in bad_positions {
            rig.effects.mark(at, Vec3::Y, 0.0, style);
            rig.effects.flash(at, 0.0, flash_of(0.4, secs(1)));
        }

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.mark(AT, Vec3::Y, 0.0, style);
        assert_eq!(rig.effects.live(), 1, "a good one still spawns");
    }

    #[test]
    fn lowering_the_quality_below_the_live_marks_drops_the_oldest_on_the_next_spawn() {
        let mut rig = Rig::new();
        marks_at_x(&mut rig, 0..40);
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 40, "lowering keeps what is live");

        marks_at_x(&mut rig, 100..101);

        assert_eq!(rig.effects.live(), 32);
        let mut expected: Vec<f32> = (9u8..40).map(f32::from).collect();
        expected.push(100.0);
        assert_xs(&rig.frame(EYE), &expected);
    }

    #[test]
    fn streaks_over_a_lowered_cap_refuse_a_mark_and_stay() {
        let mut rig = Rig::new();
        for _ in 0..40 {
            rig.effects.begin_streak(style(2.0, 0.1));
        }
        rig.effects.set_quality(1);

        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));

        assert_eq!(rig.effects.live(), 40);
        rig.effects.flash(AT, 0.0, flash_of(0.4, secs(10)));
        assert_eq!(rig.effects.live(), 40);
    }

    #[test]
    fn a_mark_with_a_zero_fade_holds_full_size_then_vanishes() {
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(2), Duration::ZERO));

        rig.effects.advance(ms(1999));
        let last = rig.frame(EYE);
        rig.effects.advance(ms(1));

        assert_eq!(last.len(), 1);
        assert_length(x_axis(&last[0]), 0.2);
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in prop_oneof![
                Just(Vec3::X),
                Just(Vec3::NEG_X),
                Just(Vec3::Y),
                Just(Vec3::NEG_Y),
                Just(Vec3::Z),
                Just(Vec3::NEG_Z),
                (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0).prop_map(|(x, y, z)| Vec3::new(x, y, z)),
            ],
            roll in -10.0f32..10.0,
            at in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
            size in 0.05f32..2.0,
        ) {
            prop_assume!(normal.length() > 0.05);
            let normal = normal.normalize();
            let at = Vec3::new(at.0, at.1, at.2);
            let mut rig = Rig::new();
            rig.effects.mark(at, normal, roll, mark_of(size, secs(10), secs(1)));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            prop_assert!(is_finite(&drawn[0]), "model {:?}", drawn[0].model);
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            prop_assert!((x.length() - size).abs() < 1e-3);
            prop_assert!((y.length() - size).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3);
            prop_assert!(x.dot(normal).abs() < 1e-3);
            prop_assert!((x.cross(y).normalize() - normal).length() < 1e-3);
            prop_assert!((translation(&drawn[0]) - (at + normal * MARK_OFFSET)).length() < 1e-3);
        }
    }

    fn spawn_flash_and_mark(rig: &mut Rig, size: f32, roll: f32) {
        rig.effects.flash(AT, roll, flash_of(size, ms(50)));
        rig.effects
            .mark(AT, Vec3::Y, roll, mark_of(size, secs(10), secs(1)));
    }

    #[test]
    fn a_flash_or_mark_with_a_bad_size_is_refused() {
        for size in [0.0, -0.4, f32::NAN, f32::INFINITY] {
            let mut rig = Rig::new();

            spawn_flash_and_mark(&mut rig, size, 0.0);

            assert_eq!(rig.effects.live(), 0, "size {size}");
            assert!(rig.frame(EYE).is_empty(), "size {size}");
            spawn_flash_and_mark(&mut rig, 0.3, 0.0);
            assert_eq!(rig.effects.live(), 2, "valid ones spawn after, size {size}");
            assert_eq!(rig.frame(EYE).len(), 2, "and draw, size {size}");
        }
    }

    #[test]
    fn a_flash_or_mark_with_a_bad_roll_is_refused() {
        for roll in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut rig = Rig::new();

            spawn_flash_and_mark(&mut rig, 0.3, roll);

            assert_eq!(rig.effects.live(), 0, "roll {roll}");
            assert!(rig.frame(EYE).is_empty(), "roll {roll}");
            spawn_flash_and_mark(&mut rig, 0.3, 0.0);
            assert_eq!(rig.effects.live(), 2, "valid ones spawn after, roll {roll}");
        }
    }

    #[test]
    fn a_refused_spawn_at_a_full_cap_evicts_nothing() {
        let bad = [(0.0, 0.0), (f32::NAN, 0.0), (0.3, f32::NAN)];
        for (size, roll) in bad {
            let mut rig = Rig::new();
            rig.effects.set_quality(1);
            marks_at_x(&mut rig, 0..32);
            assert_eq!(rig.effects.live(), 32);

            spawn_flash_and_mark(&mut rig, size, roll);

            assert_eq!(rig.effects.live(), 32, "size {size}, roll {roll}");
            let expected: Vec<f32> = (0u8..32).map(f32::from).collect();
            assert_xs(&rig.frame(EYE), &expected);
        }
    }

    #[test]
    fn advancing_by_the_largest_duration_does_not_overflow_any_age() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(streak, Vec3::X, Vec3::X);
        spawn_flash_and_mark(&mut rig, 0.3, 0.0);
        rig.effects.advance(ms(1));
        assert_eq!(rig.effects.live(), 3);

        rig.effects.advance(Duration::MAX);
        rig.effects.advance(Duration::MAX);

        assert_eq!(rig.effects.live(), 0, "all three are past their end");
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_mark_with_a_zero_fade_is_full_until_its_lifetime_and_gone_at_it() {
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), Duration::ZERO));

        let start = rig.frame(EYE);
        rig.effects.advance(secs(10).saturating_sub(ms(1)));
        let last = rig.frame(EYE);
        rig.effects.advance(ms(1));

        assert_length(x_axis(&start[0]), 0.2);
        assert_length(x_axis(&last[0]), 0.2);
        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_mark_whose_fade_is_its_lifetime_shrinks_from_the_start() {
        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(10)));

        let start = rig.frame(EYE);
        rig.effects.advance(secs(5));
        let half = rig.frame(EYE);
        rig.effects.advance(secs(5));

        assert_length(x_axis(&start[0]), 0.2);
        assert_length(x_axis(&half[0]), 0.1);
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn interleaved_flashes_and_a_mark_keep_their_own_places_and_materials() {
        let (first, second, third) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, 0.0, 9.0),
        );
        let mut rig = Rig::new();
        rig.effects.flash(
            first,
            0.0,
            FlashStyle {
                material: 1,
                ..flash_of(0.4, secs(1))
            },
        );
        rig.effects.mark(
            second,
            Vec3::Z,
            0.0,
            MarkStyle {
                material: 2,
                ..mark_of(0.2, secs(10), secs(1))
            },
        );
        rig.effects.flash(
            third,
            0.0,
            FlashStyle {
                material: 3,
                ..flash_of(0.4, secs(1))
            },
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 3);
        let seen: Vec<(u32, Vec3)> = drawn.iter().map(|i| (i.material, translation(i))).collect();
        let wanted = [(1, first), (3, third), (2, second + Vec3::Z * MARK_OFFSET)];
        for ((material, place), (want_material, want_place)) in seen.iter().zip(wanted) {
            assert_eq!(*material, want_material, "seen {seen:?}");
            assert_near(*place, want_place);
        }
    }

    #[test]
    fn a_flash_and_a_mark_draw_nothing_for_a_non_finite_eye_and_draw_for_a_finite_one() {
        let bad_eyes = [
            Vec3::splat(f32::NAN),
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
            Vec3::new(0.0, 0.0, f32::NEG_INFINITY),
        ];
        let mut rig = Rig::new();
        spawn_flash_and_mark(&mut rig, 0.3, 0.0);

        for eye in bad_eyes {
            assert!(rig.frame(eye).is_empty(), "eye {eye}");
        }

        assert_eq!(rig.effects.live(), 2, "still live");
        assert_eq!(rig.frame(EYE).len(), 2, "and drawn for a finite eye");
    }

    #[test]
    fn a_spawn_that_cannot_fit_even_by_dropping_every_mark_changes_nothing() {
        let mut rig = Rig::new();
        for _ in 0..40 {
            rig.effects.begin_streak(style(2.0, 0.1));
        }
        marks_at_x(&mut rig, 0..5);
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 45);

        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));
        rig.effects.flash(AT, 0.0, flash_of(0.4, secs(10)));

        assert_eq!(rig.effects.live(), 45, "nothing dropped, nothing added");
        let expected: Vec<f32> = (0u8..5).map(f32::from).collect();
        assert_xs(&rig.frame(EYE), &expected);
    }

    #[test]
    fn an_effect_consumed_in_one_advance_is_gone() {
        let mut rig = Rig::new();
        spawn_flash_and_mark(&mut rig, 0.3, 0.0);

        rig.effects.advance(ms(50));
        assert_eq!(rig.effects.live(), 1, "the flash is gone, the mark stays");

        rig.effects.advance(secs(10).saturating_sub(ms(50)));
        assert_eq!(rig.effects.live(), 0, "the mark is gone at its lifetime");
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn an_effect_a_nanosecond_short_of_its_lifetime_is_live_and_drawn() {
        let nanosecond = Duration::from_nanos(1);
        let mut rig = Rig::new();
        rig.effects.flash(AT, 0.0, flash_of(0.4, ms(50)));
        rig.effects.advance(ms(50).saturating_sub(nanosecond));

        let flash = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 1);
        assert_eq!(flash.len(), 1, "drawn");
        assert!(x_axis(&flash[0]).length() > 0.0, "with a positive size");
        assert!(x_axis(&flash[0]).length() < 1e-6, "but almost none");

        let mut rig = Rig::new();
        rig.effects
            .mark(AT, Vec3::Y, 0.0, mark_of(0.2, secs(10), secs(1)));
        rig.effects.advance(secs(10).saturating_sub(nanosecond));

        let mark = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 1);
        assert_eq!(mark.len(), 1, "drawn");
        assert!(x_axis(&mark[0]).length() > 0.0, "with a positive size");
        assert!(x_axis(&mark[0]).length() < 1e-6, "but almost none");
    }
}
