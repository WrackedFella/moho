//! Engine-drawn effects. Streaks are placed by handle: a game starts one, places it every
//! frame and ends it. Flashes and marks are fire-and-forget: spawned once with no handle
//! and gone when their lifetime ends. The engine owns every effect's life, fade, the one
//! shared cap and the unshadowed draw.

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

/// A camera-facing star that shrinks linearly to nothing over its lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

/// A flat quad on a surface that holds full size, then shrinks out over its fade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

/// Lifts a mark off its surface so it does not z-fight with it.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpotKind {
    Flash,
    Mark,
}

/// A fixed-lifetime effect with no handle for the game: a flash or a mark.
#[derive(Debug)]
struct Spot {
    kind: SpotKind,
    at: Vec3,
    /// Unit normal of a mark; unused by a flash, which faces the eye.
    normal: Vec3,
    roll: f32,
    size: f32,
    material: u32,
    lifetime: Duration,
    /// How long before `lifetime` the shrink starts; a flash shrinks over all of it.
    fade: Duration,
    age: Duration,
}

impl Spot {
    /// The size factor: 1 until `fade` before the end of life, then falling linearly to 0.
    fn scale(&self) -> f32 {
        let remaining = self.lifetime.saturating_sub(self.age);
        if remaining >= self.fade {
            return 1.0;
        }
        (remaining.as_secs_f32() / self.fade.as_secs_f32()).clamp(0.0, 1.0)
    }

    fn expired(&self) -> bool {
        self.age >= self.lifetime
    }

    /// The world transform of the unit mesh, or `None` when it cannot be drawn.
    fn transform(&self, eye: Vec3) -> Option<Affine3A> {
        let (z, centre) = match self.kind {
            SpotKind::Flash => ((eye - self.at).try_normalize().unwrap_or(Vec3::Z), self.at),
            SpotKind::Mark => (self.normal, self.at + self.normal * MARK_OFFSET),
        };
        let size = self.size * self.scale();
        if !(eye.is_finite() && size.is_finite() && size > 0.0) {
            return None;
        }
        let x0 = z.any_orthonormal_vector();
        let y0 = z.cross(x0);
        let (sin, cos) = self.roll.sin_cos();
        let x = x0 * cos + y0 * sin;
        let y = y0 * cos - x0 * sin;
        Some(Affine3A::from_cols(
            (x * size).into(),
            (y * size).into(),
            (z * size).into(),
            centre.into(),
        ))
    }
}

#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Spot(Spot),
}

/// The built-in meshes effects draw with, each under its own reserved id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MeshSlot {
    Streak,
    Flash,
    Mark,
}

impl MeshSlot {
    fn id(self) -> WorldMeshId {
        WorldMeshId(
            EFFECT_MESH_IDS_FROM
                + match self {
                    Self::Streak => 0,
                    Self::Flash => 1,
                    Self::Mark => 2,
                },
        )
    }

    fn mesh(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Flash => star_mesh(),
            Self::Mark => quad_mesh(),
        }
    }
}

impl SpotKind {
    fn slot(self) -> MeshSlot {
        match self {
            Self::Flash => MeshSlot::Flash,
            Self::Mark => MeshSlot::Mark,
        }
    }
}

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    /// Slots already inserted into the world meshes, so each is inserted once.
    uploaded: BTreeSet<MeshSlot>,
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

    /// Spawn a camera-facing star at `at`, rolled by `roll` radians about the line of
    /// sight. It shrinks linearly from `style.size` to nothing over `style.lifetime`.
    /// Refused, spawning nothing, at quality 0, for a non-finite `at` or `roll`, a zero
    /// lifetime or a non-finite or non-positive size, or when the cap is full of streaks.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        self.spawn(Spot {
            kind: SpotKind::Flash,
            at,
            normal: Vec3::ZERO,
            roll,
            size: style.size,
            material: style.material,
            lifetime: style.lifetime,
            fade: style.lifetime,
            age: Duration::ZERO,
        });
    }

    /// Spawn a flat quad at `at` lying along `normal` (normalised), lifted off the surface
    /// by a hair and rolled by `roll` radians about it. It holds `style.size` until
    /// `style.fade` before `style.lifetime`, then shrinks linearly to nothing. Refused like
    /// a flash, and also for a zero or non-finite normal.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        self.spawn(Spot {
            kind: SpotKind::Mark,
            at,
            normal,
            roll,
            size: style.size,
            material: style.material,
            lifetime: style.lifetime,
            fade: style.fade.min(style.lifetime),
            age: Duration::ZERO,
        });
    }

    /// Store `spot` unless it is invalid or the cap leaves no room. At or over the cap the
    /// oldest flashes and marks are dropped until one slot is free; streaks never are.
    fn spawn(&mut self, spot: Spot) {
        let valid = spot.at.is_finite()
            && spot.roll.is_finite()
            && spot.size.is_finite()
            && spot.size > 0.0
            && !spot.lifetime.is_zero();
        if !valid {
            return;
        }
        let spots_to_drop = (self.store.len() + 1).saturating_sub(self.cap);
        let victims: Vec<EffectHandle> = self.spot_handles().take(spots_to_drop).collect();
        if victims.len() < spots_to_drop {
            return;
        }
        for victim in victims {
            self.store.remove(&victim);
        }
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        self.store.insert(handle, Effect::Spot(spot));
    }

    /// The flashes and marks, oldest first; the only effects the cap may evict.
    fn spot_handles(&self) -> impl Iterator<Item = EffectHandle> + '_ {
        self.store
            .iter()
            .filter(|(_, effect)| matches!(effect, Effect::Spot(_)))
            .map(|(handle, _)| *handle)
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

    /// Age every effect by the frame time, start the fade of any streak past its `max_age`
    /// and drop the finished ones.
    pub fn advance(&mut self, dt: Duration) {
        self.store.retain(|_, effect| match effect {
            Effect::Streak(streak) => {
                streak.age += dt;
                if streak.age >= streak.style.max_age {
                    streak.ended_at.get_or_insert(streak.style.max_age);
                }
                !streak.finished_fading()
            }
            Effect::Spot(spot) => {
                spot.age += dt;
                !spot.expired()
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
    /// unshadowed, facing `eye`.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let (slot, transform, material) = match effect {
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
                    (MeshSlot::Streak, transform, streak.style.material)
                }
                Effect::Spot(spot) => (spot.kind.slot(), spot.transform(eye), spot.material),
            };
            let Some(transform) = transform else {
                continue;
            };
            if self.uploaded.insert(slot) {
                meshes.upsert_movable(slot.id(), slot.mesh());
            }
            meshes.place_unshadowed(slot.id(), transform, material);
        }
    }
}

/// A mesh lying in the XY plane, counter-clockwise seen from +Z, with up-facing normals.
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

/// A four-point star in the XY plane: tips at radius 0.5 on the axes alternating with
/// inner corners at radius 0.15 on the diagonals, counter-clockwise seen from +Z.
fn star_mesh() -> WorldMesh {
    const INNER: f32 = 0.15 * std::f32::consts::FRAC_1_SQRT_2;
    flat_mesh(
        vec![
            [0.5, 0.0, 0.0],
            [INNER, INNER, 0.0],
            [0.0, 0.5, 0.0],
            [-INNER, INNER, 0.0],
            [-0.5, 0.0, 0.0],
            [-INNER, -INNER, 0.0],
            [0.0, -0.5, 0.0],
            [INNER, -INNER, 0.0],
        ],
        vec![
            7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, // the four tips
            1, 3, 5, 1, 5, 7, // the middle
        ],
    )
}

/// A unit square centred on the origin in the XY plane, counter-clockwise seen from +Z.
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

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn flash_style(size: f32, lifetime_ms: u64) -> FlashStyle {
        FlashStyle {
            size,
            material: 3,
            lifetime: ms(lifetime_ms),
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

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn is_finite(instance: &InstanceGpu) -> bool {
        instance.model.iter().flatten().all(|v| v.is_finite())
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(2.0, 1.0, -3.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, 50));

        let full = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert_eq!(full[0].material, 3);
        assert_near(translation(&full[0]), at);
        assert!((x_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert!((y_axis(&full[0]).length() - 0.4).abs() < EPS);
        assert_eq!(half.len(), 1, "a flash draws without being placed");
        assert_near(translation(&half[0]), at);
        assert!(
            (x_axis(&half[0]).length() - 0.2).abs() < EPS,
            "half size at half life, got {}",
            x_axis(&half[0]).length()
        );
        assert!((y_axis(&half[0]).length() - 0.2).abs() < EPS);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));

        assert!(rig.frame(EYE).is_empty(), "gone at its lifetime");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(2.0, 1.0, -3.0);
        let toward_eye = (EYE - at).normalize();
        let mut rolled = Vec::new();
        for roll in [0.0, std::f32::consts::FRAC_PI_2] {
            let mut rig = Rig::new();
            rig.effects.flash(at, roll, flash_style(0.4, 50));
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 1, "roll {roll}");
            rolled.push(drawn[0]);
        }

        for instance in &rolled {
            assert!(
                (z_axis(instance).normalize() - toward_eye).length() < EPS,
                "Z points at the eye"
            );
            assert!(x_axis(instance).dot(y_axis(instance)).abs() < EPS);
            assert!(x_axis(instance).dot(toward_eye).abs() < EPS);
            assert!(
                x_axis(instance).cross(y_axis(instance)).dot(toward_eye) > 0.0,
                "counter-clockwise seen from the eye"
            );
            assert!(y_axis(instance).dot(toward_eye).abs() < EPS);
        }
        assert_near(x_axis(&rolled[1]), y_axis(&rolled[0]));

        let moved_eye = Vec3::new(-7.0, 4.0, 11.0);
        let toward_moved = (moved_eye - at).normalize();
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, 50));
        rig.frame(EYE);
        let again = rig.frame(moved_eye);
        assert_eq!(again.len(), 1, "drawn again from the new eye");
        assert!(
            (z_axis(&again[0]).normalize() - toward_moved).length() < EPS,
            "facing is recomputed each draw"
        );
        assert!(x_axis(&again[0]).dot(toward_moved).abs() < EPS);
        assert!(y_axis(&again[0]).dot(toward_moved).abs() < EPS);
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let mut rig = Rig::new();
        let at = Vec3::new(4.0, 2.0, 1.0);
        let normal = Vec3::new(1.0, 2.0, -2.0).normalize();
        rig.effects
            .mark(at, normal, 0.0, mark_style(0.2, secs(10), secs(1)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let mark = &drawn[0];
        assert_eq!(mark.material, 5);
        assert_near(translation(mark), at + normal * 0.01);
        assert!(
            (z_axis(mark).normalize() - normal).length() < EPS,
            "faces along the normal"
        );
        assert!((x_axis(mark).length() - 0.2).abs() < EPS);
        assert!((y_axis(mark).length() - 0.2).abs() < EPS);
        assert!(x_axis(mark).dot(normal).abs() < EPS);
        assert!(y_axis(mark).dot(normal).abs() < EPS);
        assert!(x_axis(mark).dot(y_axis(mark)).abs() < EPS);
        assert!(x_axis(mark).cross(y_axis(mark)).dot(normal) > 0.0);
    }

    #[test]
    fn a_mark_rolls_about_its_normal() {
        let normal = Vec3::Y;
        let mut axes = Vec::new();
        for roll in [0.0, std::f32::consts::FRAC_PI_2] {
            let mut rig = Rig::new();
            rig.effects
                .mark(Vec3::ZERO, normal, roll, mark_style(0.2, secs(10), secs(1)));
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 1, "roll {roll}");
            axes.push((x_axis(&drawn[0]), y_axis(&drawn[0])));
        }

        assert_near(axes[1].0, axes[0].1);
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        let at = Vec3::new(4.0, 2.0, 1.0);
        rig.effects
            .mark(at, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));

        rig.effects.advance(secs(9));
        let full = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert!((x_axis(&full[0]).length() - 0.2).abs() < EPS, "full at 9 s");
        assert_eq!(half.len(), 1);
        assert_near(translation(&half[0]), at + Vec3::Y * 0.01);
        assert!(
            (x_axis(&half[0]).length() - 0.1).abs() < EPS,
            "half at 9.5 s, got {}",
            x_axis(&half[0]).length()
        );
        assert!((y_axis(&half[0]).length() - 0.1).abs() < EPS);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(500));

        assert!(rig.frame(EYE).is_empty(), "gone at 10 s");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(streak, Vec3::new(500.0, 5.0, 0.0), Vec3::X);
        for i in 0..31_i16 {
            rig.effects.mark(
                Vec3::new(f32::from(i) * 3.0, 0.0, 0.0),
                Vec3::Y,
                0.0,
                mark_style(0.2, secs(10), secs(1)),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        rig.effects
            .place_streak(streak, Vec3::new(500.0, 5.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32, "32 stay live");
        assert_eq!(drawn.len(), 32);
        let at = |p: Vec3| drawn.iter().any(|i| (translation(i) - p).length() < EPS);
        assert!(
            !at(Vec3::new(0.0, 0.01, 0.0)),
            "the oldest mark was dropped"
        );
        assert!(at(Vec3::new(3.0, 0.01, 0.0)), "the next oldest stays");
        assert!(at(Vec3::new(100.0, 0.01, 0.0)), "the new mark is live");
        assert!(at(Vec3::new(498.0, 5.0, 0.0)), "the streak stays");
    }

    #[test]
    fn a_full_cap_drops_the_oldest_flash_for_a_mark_and_the_oldest_mark_for_a_flash() {
        // Oldest is a flash: a new mark drops it.
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        rig.effects
            .flash(Vec3::new(0.0, 0.0, 7.0), 0.0, flash_style(0.4, 1000));
        for i in 1..32_i16 {
            rig.effects.mark(
                Vec3::new(f32::from(i) * 3.0, 0.0, 0.0),
                Vec3::Y,
                0.0,
                mark_style(0.2, secs(10), secs(1)),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        let at = |p: Vec3| drawn.iter().any(|i| (translation(i) - p).length() < EPS);
        assert!(
            !at(Vec3::new(0.0, 0.0, 7.0)),
            "the oldest, a flash, was dropped"
        );
        assert!(at(Vec3::new(3.0, 0.01, 0.0)), "the oldest mark stays");
        assert!(at(Vec3::new(100.0, 0.01, 0.0)), "the new mark is live");

        // Oldest is a mark: a new flash drops it.
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        rig.effects.mark(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        for i in 1..32_i16 {
            rig.effects.flash(
                Vec3::new(f32::from(i) * 3.0, 0.0, 7.0),
                0.0,
                flash_style(0.4, 1000),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .flash(Vec3::new(100.0, 0.0, 7.0), 0.0, flash_style(0.4, 1000));
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        let at = |p: Vec3| drawn.iter().any(|i| (translation(i) - p).length() < EPS);
        assert!(
            !at(Vec3::new(0.0, 0.01, 0.0)),
            "the oldest, a mark, was dropped"
        );
        assert!(at(Vec3::new(3.0, 0.0, 7.0)), "the oldest flash stays");
        assert!(at(Vec3::new(100.0, 0.0, 7.0)), "the new flash is live");
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 1000));
        for handle in &handles {
            rig.effects
                .place_streak(*handle, Vec3::new(10.0, 5.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32, "every streak draws and nothing else");
        assert!(
            drawn
                .iter()
                .all(|i| (head_of(i) - Vec3::new(10.0, 5.0, 0.0)).length() < EPS),
            "only streaks are drawn"
        );
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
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
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.7, flash_style(0.4, 50));
            rig.effects.mark(
                Vec3::new(-4.0, 0.0, 2.0),
                Vec3::new(0.0, 0.6, 0.8),
                1.3,
                mark_style(0.2, secs(10), secs(1)),
            );
            rig.effects.advance(ms(10));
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

    #[test]
    fn the_flash_mesh_is_a_four_point_star_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));

        rig.frame(EYE);
        rig.effects.advance(ms(10));
        rig.frame(EYE);

        assert_eq!(rig.backend.registered.len(), 1, "uploaded once");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 8, "four tips and four inner corners");
        assert!(positions.iter().all(|p| p[2] == 0.0), "flat in XY");
        assert!(!indices.is_empty() && indices.len() % 3 == 0);
        assert!(indices.iter().all(|i| (*i as usize) < positions.len()));
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "triangle {triangle:?} is counter-clockwise seen from +Z"
            );
        }
        let mut radii: Vec<f32> = positions.iter().map(|p| Vec3::from(*p).length()).collect();
        radii.sort_by(f32::total_cmp);
        assert!(
            radii[..4].iter().all(|r| (r - radii[0]).abs() < EPS),
            "four inner corners at one radius, got {radii:?}"
        );
        assert!(
            radii[4..].iter().all(|r| (r - radii[7]).abs() < EPS),
            "four tips at one radius, got {radii:?}"
        );
        assert!(
            radii[7] > radii[0] + EPS,
            "tips reach farther than the inner corners"
        );
        for p in positions {
            let turned = [-p[1], p[0], 0.0];
            assert!(
                positions
                    .iter()
                    .any(|q| { (Vec3::from(*q) - Vec3::from(turned)).length() < EPS }),
                "four-fold symmetric: {p:?} turned a quarter has no partner"
            );
        }
    }

    #[test]
    fn the_mark_mesh_is_a_unit_quad_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));

        rig.frame(EYE);
        rig.effects.advance(ms(10));
        rig.frame(EYE);

        assert_eq!(rig.backend.registered.len(), 1, "uploaded once");
        let (positions, indices) = &rig.backend.registered[0];
        assert_eq!(positions.len(), 4);
        for corner in [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
            assert!(
                positions.contains(&[corner[0], corner[1], 0.0]),
                "missing corner {corner:?}"
            );
        }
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
    fn flash_and_mark_use_the_two_ids_after_the_streak_mesh() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(handle, Vec3::X, Vec3::X);
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 3);
        assert_eq!(rig.backend.registered.len(), 3, "one mesh per kind");
        let vertex_counts: std::collections::BTreeSet<usize> = rig
            .backend
            .registered
            .iter()
            .map(|(p, _)| p.len())
            .collect();
        assert_eq!(vertex_counts, [4, 8].into(), "kite and quad share 4");
        // Materials: streak 0, flash 3, mark 5. Removing one reserved id stops only its kind.
        let removed_flash = {
            rig.meshes.remove(WorldMeshId(EFFECT_MESH_IDS_FROM + 1));
            rig.effects.place_streak(handle, Vec3::X, Vec3::X);
            let mut materials: Vec<u32> = rig.frame(EYE).iter().map(|i| i.material).collect();
            materials.sort_unstable();
            materials
        };
        assert_eq!(removed_flash, vec![0, 5], "id +1 is the flash mesh");
    }

    #[test]
    fn the_mark_mesh_takes_the_id_two_after_the_streak_mesh() {
        let mut rig = Rig::new();
        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(handle, Vec3::X, Vec3::X);
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 1000));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        assert_eq!(rig.frame(EYE).len(), 3);

        rig.meshes.remove(WorldMeshId(EFFECT_MESH_IDS_FROM + 2));
        rig.effects.place_streak(handle, Vec3::X, Vec3::X);
        let mut materials: Vec<u32> = rig.frame(EYE).iter().map(|i| i.material).collect();
        materials.sort_unstable();

        assert_eq!(materials, vec![0, 3], "id +2 is the mark mesh");
    }

    #[test]
    fn a_flash_with_the_eye_at_or_beside_it_stays_finite_and_draws() {
        let at = Vec3::new(2.0, 1.0, -3.0);
        for eye in [at, at + Vec3::splat(1e-7), at + Vec3::new(0.0, 1e-6, 0.0)] {
            let mut rig = Rig::new();
            rig.effects.flash(at, 0.5, flash_style(0.4, 50));

            let drawn = rig.frame(eye);

            assert_eq!(drawn.len(), 1, "eye {eye}");
            assert!(is_finite(&drawn[0]), "eye {eye}");
        }
    }

    #[test]
    fn a_mark_with_zero_fade_holds_full_size_until_its_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, secs(2), Duration::ZERO),
        );

        rig.effects.advance(ms(1999));
        let held = rig.frame(EYE);
        rig.effects.advance(ms(1));

        assert_eq!(held.len(), 1);
        assert!(is_finite(&held[0]));
        assert!((x_axis(&held[0]).length() - 0.2).abs() < EPS);
        assert!(rig.frame(EYE).is_empty(), "gone at its lifetime");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_with_zero_lifetime_is_refused() {
        let mut rig = Rig::new();

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 0));
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 0);
        assert!(drawn.is_empty());
    }

    #[test]
    fn a_mark_with_zero_lifetime_is_refused() {
        let mut rig = Rig::new();

        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 0);
        assert!(drawn.is_empty());
    }

    #[test]
    fn a_mark_normal_that_is_not_unit_length_is_normalised() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);

        rig.effects.mark(
            at,
            Vec3::new(0.0, 5.0, 0.0),
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), at + Vec3::Y * 0.01);
        assert!((z_axis(&drawn[0]).normalize() - Vec3::Y).length() < EPS);
        assert!((x_axis(&drawn[0]).length() - 0.2).abs() < EPS);
    }

    #[test]
    fn a_mark_with_a_zero_or_non_finite_normal_is_refused() {
        for normal in [
            Vec3::ZERO,
            Vec3::new(f32::NAN, 0.0, 1.0),
            Vec3::new(0.0, f32::INFINITY, 0.0),
        ] {
            let mut rig = Rig::new();

            rig.effects
                .mark(Vec3::ZERO, normal, 0.0, mark_style(0.2, secs(10), secs(1)));
            let drawn = rig.frame(EYE);

            assert_eq!(rig.effects.live(), 0, "normal {normal}");
            assert!(drawn.is_empty(), "normal {normal}");
        }
    }

    #[test]
    fn a_spawn_over_a_lowered_cap_evicts_the_oldest_until_one_below_it() {
        let mut rig = Rig::new();
        for i in 0..40_i16 {
            rig.effects.mark(
                Vec3::new(f32::from(i) * 3.0, 0.0, 0.0),
                Vec3::Y,
                0.0,
                mark_style(0.2, secs(10), secs(1)),
            );
        }
        assert_eq!(rig.effects.live(), 40);
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 40, "lowering keeps what is live");

        rig.effects.mark(
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        let at = |p: Vec3| drawn.iter().any(|i| (translation(i) - p).length() < EPS);
        assert!(!at(Vec3::new(0.0, 0.01, 0.0)), "the oldest went");
        assert!(
            !at(Vec3::new(8.0 * 3.0, 0.01, 0.0)),
            "nine evicted, down to 31"
        );
        assert!(at(Vec3::new(9.0 * 3.0, 0.01, 0.0)), "the 25th oldest stays");
        assert!(at(Vec3::new(500.0, 0.01, 0.0)), "the new mark is live");
    }

    #[test]
    fn a_spawn_over_a_lowered_cap_held_by_streaks_is_refused() {
        let mut rig = Rig::new();
        let streaks: Vec<EffectHandle> = (0..33)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        rig.effects.set_quality(1);

        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        for handle in &streaks {
            rig.effects
                .place_streak(*handle, Vec3::new(10.0, 5.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 33);
        assert_eq!(drawn.len(), 33, "only streaks");
    }

    #[test]
    fn a_mark_with_a_fade_longer_than_its_lifetime_shrinks_over_the_lifetime() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(1), secs(5)));

        let start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));

        assert_eq!(start.len(), 1);
        assert!(
            (x_axis(&start[0]).length() - 0.2).abs() < EPS,
            "full at age 0"
        );
        assert_eq!(half.len(), 1);
        assert!(
            (x_axis(&half[0]).length() - 0.1).abs() < EPS,
            "half at 0.5 s"
        );
        assert!(rig.frame(EYE).is_empty(), "gone at 1 s");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_drawn_with_a_nan_eye_draws_nothing_and_draws_again_with_a_finite_one() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::new(1.0, 2.0, 3.0), 0.3, flash_style(0.4, 50));

        let blind = rig.frame(Vec3::splat(f32::NAN));
        let later = rig.frame(EYE);

        assert!(blind.is_empty());
        assert_eq!(rig.effects.live(), 1, "still live");
        assert_eq!(later.len(), 1);
        assert!(is_finite(&later[0]));
        assert!((x_axis(&later[0]).length() - 0.4).abs() < EPS);
    }

    #[test]
    fn extreme_finite_inputs_never_produce_a_non_finite_instance() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::splat(f32::MAX), 0.0, flash_style(0.4, 50));
        rig.effects.mark(
            Vec3::new(f32::MAX, 0.0, 0.0),
            Vec3::new(1e-3, 0.0, 0.0),
            1e10,
            mark_style(0.2, secs(10), secs(1)),
        );

        let drawn = rig.frame(Vec3::splat(-f32::MAX));

        assert_eq!(drawn.len(), 2, "the flash and the mark both draw");
        assert!(
            drawn.iter().all(is_finite),
            "no NaN or infinity in a column"
        );
    }

    #[test]
    fn begin_streak_with_the_cap_full_of_marks_returns_an_inert_handle() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32_i16 {
            rig.effects.mark(
                Vec3::new(f32::from(i) * 3.0, 0.0, 0.0),
                Vec3::Y,
                0.0,
                mark_style(0.2, secs(10), secs(1)),
            );
        }

        let handle = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(handle, Vec3::new(500.0, 5.0, 0.0), Vec3::X);
        rig.effects.end(handle);
        rig.effects.advance(ms(1));
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32, "nothing stored");
        assert_eq!(drawn.len(), 32);
        assert!(
            drawn.iter().all(|i| (translation(i).y - 0.01).abs() < EPS),
            "only marks draw"
        );
    }

    #[test]
    fn refused_spawns_change_nothing_and_the_next_accepted_spawn_draws() {
        let mut rig = Rig::new();
        let kept = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0)];
        for at in kept {
            rig.effects
                .mark(at, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        }

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 0));
        rig.effects.mark(
            Vec3::new(9.0, 0.0, 0.0),
            Vec3::ZERO,
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        let after_refusals = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 2);
        assert_eq!(after_refusals.len(), 2);
        for at in kept {
            assert!(
                after_refusals
                    .iter()
                    .any(|i| (translation(i) - (at + Vec3::Y * 0.01)).length() < EPS)
            );
        }
        rig.effects
            .flash(Vec3::new(0.0, 0.0, 6.0), 0.0, flash_style(0.4, 50));
        assert_eq!(rig.effects.live(), 3);
        assert_eq!(rig.frame(EYE).len(), 3, "the next accepted spawn draws");
    }

    #[test]
    fn a_mark_refused_by_a_cap_full_of_streaks_changes_nothing_and_a_later_one_draws() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        let place_all = |rig: &mut Rig, handles: &[EffectHandle]| {
            for handle in handles {
                rig.effects
                    .place_streak(*handle, Vec3::new(10.0, 5.0, 0.0), Vec3::X);
            }
        };
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        place_all(&mut rig, &handles);
        assert_eq!(rig.effects.live(), 32);
        assert_eq!(rig.frame(EYE).len(), 32);

        rig.effects.end(handles[0]);
        rig.effects.advance(ms(100));
        rig.effects.mark(
            Vec3::new(0.0, 0.0, 8.0),
            Vec3::Y,
            0.0,
            mark_style(0.2, secs(10), secs(1)),
        );
        place_all(&mut rig, &handles[1..]);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        assert!(
            drawn
                .iter()
                .any(|i| (translation(i) - Vec3::new(0.0, 0.01, 8.0)).length() < EPS),
            "the accepted mark draws"
        );
    }

    #[test]
    fn a_one_nanosecond_flash_is_gone_after_one_nanosecond_and_full_before() {
        let tiny = || FlashStyle {
            size: 0.4,
            material: 3,
            lifetime: Duration::from_nanos(1),
        };
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, tiny());

        rig.effects.advance(Duration::ZERO);
        let fresh = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 1);
        assert_eq!(fresh.len(), 1);
        assert!((x_axis(&fresh[0]).length() - 0.4).abs() < EPS);
        rig.effects.advance(Duration::from_nanos(1));
        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn many_small_advances_size_a_mark_like_one_big_advance() {
        let size_after = |steps: &[(u32, Duration)]| {
            let mut rig = Rig::new();
            rig.effects
                .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
            for (count, dt) in steps {
                for _ in 0..*count {
                    rig.effects.advance(*dt);
                }
            }
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 1);
            x_axis(&drawn[0]).length()
        };

        let stepped = size_after(&[(900, ms(10)), (50, ms(10))]);
        let at_once = size_after(&[(1, ms(9500))]);

        assert!((stepped - at_once).abs() < 1e-3, "{stepped} vs {at_once}");
        assert!((at_once - 0.1).abs() < EPS, "half size at 9.5 s");
    }

    fn spot(kind: SpotKind, age: Duration) -> Spot {
        Spot {
            kind,
            at: Vec3::new(1.0, 2.0, 3.0),
            normal: Vec3::Y,
            roll: 0.0,
            size: 0.4,
            material: 0,
            lifetime: secs(1),
            fade: secs(1),
            age,
        }
    }

    #[test]
    fn a_spot_transform_is_none_at_zero_scale_and_some_while_it_has_size() {
        for kind in [SpotKind::Flash, SpotKind::Mark] {
            let spent = spot(kind, secs(1));
            let alive = spot(kind, ms(500));

            assert!(spent.transform(EYE).is_none(), "{kind:?} at zero size");
            assert!(alive.transform(EYE).is_some(), "{kind:?} at half size");
        }
    }

    #[test]
    fn a_drawn_instances_z_column_is_scaled_by_the_drawn_size() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, 50));
        let flash = rig.frame(EYE);
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        rig.effects.advance(ms(9500));
        let mark = rig.frame(EYE);

        assert_eq!(flash.len(), 1);
        assert_eq!(mark.len(), 1);
        assert!((z_axis(&flash[0]).length() - 0.4).abs() < EPS);
        assert!((z_axis(&mark[0]).length() - 0.1).abs() < EPS);
    }

    #[test]
    fn a_flash_or_mark_of_size_zero_is_refused() {
        let mut rig = Rig::new();

        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.0, 50));
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, mark_style(0.0, secs(10), secs(1)));
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 0);
        assert!(drawn.is_empty());
    }

    #[test]
    fn the_star_has_tips_at_half_a_unit_and_inner_corners_on_the_diagonals_at_0_15() {
        let positions = star_mesh().positions().to_vec();

        let mut tips = 0;
        let mut inner = 0;
        for p in &positions {
            let radius = Vec3::from(*p).length();
            if (radius - 0.5).abs() < 1e-6 {
                tips += 1;
                assert!(p[0] == 0.0 || p[1] == 0.0, "a tip is on an axis: {p:?}");
            } else if (radius - 0.15).abs() < 1e-6 {
                inner += 1;
                assert!(
                    (p[0].abs() - p[1].abs()).abs() < 1e-6,
                    "a corner is on a diagonal: {p:?}"
                );
            }
        }
        assert_eq!((tips, inner), (4, 4));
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
                .prop_filter_map("a direction", |(x, y, z)| Vec3::new(x, y, z)
                    .try_normalize()),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in any_normal(),
            roll in -7.0f32..7.0,
            at in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
        ) {
            let at = Vec3::new(at.0, at.1, at.2);
            let mut rig = Rig::new();
            rig.effects.mark(at, normal, roll, mark_style(0.2, secs(10), secs(1)));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let mark = &drawn[0];
            prop_assert!(is_finite(mark));
            prop_assert!((translation(mark) - (at + normal * 0.01)).length() < 1e-3);
            prop_assert!((x_axis(mark).length() - 0.2).abs() < 1e-3);
            prop_assert!((y_axis(mark).length() - 0.2).abs() < 1e-3);
            prop_assert!(x_axis(mark).dot(normal).abs() < 1e-3);
            prop_assert!(y_axis(mark).dot(normal).abs() < 1e-3);
            prop_assert!(x_axis(mark).cross(y_axis(mark)).dot(normal) > 0.0);
        }
    }
}
