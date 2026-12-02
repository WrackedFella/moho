//! Engine-drawn effects. A game follows a streak by handle: it starts one, places it
//! every frame and ends it. A flash or a mark is spawned at a point and forgotten. The
//! engine owns every effect's life, fade, cap and unshadowed draw.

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

/// A muzzle-flash-like burst: a camera-facing star that shrinks linearly to nothing.
/// `size` is the star's full width at spawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

impl FlashStyle {
    /// A flash of full width `size` drawn with `material`, living 50 ms.
    pub fn new(size: f32, material: u32) -> Self {
        Self {
            size,
            material,
            lifetime: Duration::from_millis(50),
        }
    }
}

/// An impact mark: a flat square on a surface that holds full size, then shrinks out over
/// its last `fade`. `size` is the square's side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

impl MarkStyle {
    /// A mark of side `size` drawn with `material`, living 10 s and shrinking out over the
    /// last 1 s.
    pub fn new(size: f32, material: u32) -> Self {
        Self {
            size,
            material,
            lifetime: Duration::from_secs(10),
            fade: Duration::from_secs(1),
        }
    }
}

/// How far a mark is lifted off its surface along the normal, so it does not z-fight.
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

    /// The transform and material to draw this frame, or `None` while it is neither
    /// placed this frame nor fading.
    fn draw(&mut self, eye: Vec3) -> Option<(Affine3A, u32)> {
        let placed = std::mem::take(&mut self.placed_this_frame);
        if !placed && self.ended_at.is_none() {
            return None;
        }
        let width = self.style.width * self.width_scale();
        streak_transform(self.head, self.heading?, self.style.length, width, eye)
            .map(|transform| (transform, self.style.material))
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
    fn draw(&self, eye: Vec3) -> (Affine3A, u32) {
        let remaining = 1.0 - self.age.as_secs_f32() / self.style.lifetime.as_secs_f32();
        let scale = self.style.size * remaining.clamp(0.0, 1.0);
        let facing = (eye - self.at).try_normalize().unwrap_or(Vec3::Z);
        (
            plate_transform(self.at, facing, self.roll, scale),
            self.style.material,
        )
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
    /// Full size until `lifetime - fade`, then linearly to zero at `lifetime`.
    fn scale(&self) -> f32 {
        let lifetime = self.style.lifetime;
        let fade = self.style.fade.min(lifetime);
        if self.age <= lifetime.saturating_sub(fade) {
            1.0
        } else if fade.is_zero() {
            0.0
        } else {
            (lifetime.saturating_sub(self.age).as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0)
        }
    }

    fn draw(&self) -> (Affine3A, u32) {
        (
            plate_transform(
                self.at + self.normal * MARK_OFFSET,
                self.normal,
                self.roll,
                self.style.size * self.scale(),
            ),
            self.style.material,
        )
    }
}

/// One effect in the store. Flashes and marks live a fixed time; streaks are followed by
/// their game.
#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

impl Effect {
    /// A flash or mark: it ends on its own and may be dropped to make room.
    fn is_fixed_lifetime(&self) -> bool {
        !matches!(self, Self::Streak(_))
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

    fn is_finished(&self) -> bool {
        match self {
            Self::Streak(streak) => streak.finished_fading(),
            Self::Flash(flash) => flash.age >= flash.style.lifetime,
            Self::Mark(mark) => mark.age >= mark.style.lifetime,
        }
    }

    /// The mesh slot, transform and material to draw this frame, if any.
    fn draw(&mut self, eye: Vec3) -> Option<(usize, Affine3A, u32)> {
        match self {
            Self::Streak(streak) => streak
                .draw(eye)
                .map(|(transform, material)| (KITE, transform, material)),
            Self::Flash(flash) => {
                let (transform, material) = flash.draw(eye);
                Some((STAR, transform, material))
            }
            Self::Mark(mark) => {
                let (transform, material) = mark.draw();
                Some((QUAD, transform, material))
            }
        }
    }
}

/// Whether a flash or mark with these values can be drawn: finite position and roll, a
/// finite positive size and a non-zero lifetime.
fn is_spawnable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// Mesh slots: each is uploaded once, lazily, under `EFFECT_MESH_IDS_FROM + slot`.
const KITE: usize = 0;
const STAR: usize = 1;
const QUAD: usize = 2;
const MESH_BUILDERS: [fn() -> WorldMesh; 3] = [streak_mesh, star_mesh, quad_mesh];
const MESH_SLOTS: usize = MESH_BUILDERS.len();

#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    mesh_uploaded: [bool; MESH_SLOTS],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            store: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; MESH_SLOTS],
        }
    }
}

impl Effects {
    fn issue_handle(&mut self) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        handle
    }

    /// Store a flash or mark. At the cap the oldest fixed-lifetime effect is dropped to
    /// make room; with none to drop (or a cap of 0, where the store is empty) the spawn is
    /// refused and no handle is issued.
    fn spawn_fixed_lifetime(&mut self, effect: Effect) {
        if self.store.len() >= self.cap {
            let Some(oldest) = self
                .store
                .iter()
                .find_map(|(handle, effect)| effect.is_fixed_lifetime().then_some(*handle))
            else {
                return;
            };
            self.store.remove(&oldest);
        }
        let handle = self.issue_handle();
        self.store.insert(handle, effect);
    }

    /// Start a streak. At the quality's cap the handle is inert: never stored, so placing
    /// or ending it does nothing. A streak never evicts another effect.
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

    /// Spawn a camera-facing star at `at`, rolled by `roll` radians, drawn from this frame
    /// and shrinking linearly from `style.size` to nothing over `style.lifetime`.
    ///
    /// Nothing is returned and nothing needs ending. The spawn is refused (no effect, none
    /// dropped) for a non-finite `at`, `roll` or size, a non-positive size, a zero
    /// lifetime or a quality of 0. At the cap the oldest flash or mark is dropped; if the
    /// cap is full of streaks the spawn is refused.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if !is_spawnable(at, roll, style.size, style.lifetime) {
            return;
        }
        self.spawn_fixed_lifetime(Effect::Flash(Flash {
            style,
            at,
            roll,
            age: Duration::ZERO,
        }));
    }

    /// Spawn a flat square of side `style.size` on a surface at `at`, facing along `normal`
    /// (normalised first) and lifted off it by a small fixed offset. `roll` radians turns
    /// it about the normal. It holds full size until `style.lifetime - style.fade`, then
    /// shrinks linearly to nothing at `style.lifetime`.
    ///
    /// Nothing is returned and nothing needs ending. The spawn is refused (no effect, none
    /// dropped) for a zero or non-finite `normal`, a non-finite `at`, `roll` or size, a
    /// non-positive size, a zero lifetime or a quality of 0. At the cap the oldest flash or
    /// mark is dropped; if the cap is full of streaks the spawn is refused.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        if !is_spawnable(at, roll, style.size, style.lifetime) {
            return;
        }
        self.spawn_fixed_lifetime(Effect::Mark(Mark {
            style,
            at,
            normal,
            roll,
            age: Duration::ZERO,
        }));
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
        self.store.retain(|_, effect| {
            effect.age(dt);
            !effect.is_finished()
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
            let Some((slot, transform, material)) = effect.draw(eye) else {
                continue;
            };
            let id = WorldMeshId(EFFECT_MESH_IDS_FROM + slot as u64);
            if !std::mem::replace(&mut self.mesh_uploaded[slot], true) {
                meshes.upsert_movable(id, MESH_BUILDERS[slot]());
            }
            meshes.place_unshadowed(id, transform, material);
        }
    }
}

/// A unit plate centred at `centre`, scaled by `scale`, facing along `facing` (a unit
/// vector) and turned by `roll` about it. X x Y points along `facing`.
fn plate_transform(centre: Vec3, facing: Vec3, roll: f32, scale: f32) -> Affine3A {
    let x = Quat::from_axis_angle(facing, roll) * facing.any_orthonormal_vector();
    let y = facing.cross(x);
    Affine3A::from_cols(
        (x * scale).into(),
        (y * scale).into(),
        facing.into(),
        centre.into(),
    )
}

/// A mesh whose vertices all face +Z with full light and no occlusion.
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
    .expect("every channel has one entry per vertex and the indices are in range")
}

/// A four-point star spanning [-0.5, 0.5] in XY, counter-clockwise seen from +Z: outer
/// points on the axes (even vertices) between inner points on the diagonals (odd ones).
fn star_mesh() -> WorldMesh {
    const INNER: f32 = 0.1;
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
            7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, // the four points
            1, 3, 5, 1, 5, 7, // the middle
        ],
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
            lifetime: ms(lifetime_ms),
            ..FlashStyle::new(size, 0)
        }
    }

    fn mark_style(size: f32, lifetime: Duration, fade: Duration) -> MarkStyle {
        MarkStyle {
            lifetime,
            fade,
            ..MarkStyle::new(size, 0)
        }
    }

    fn secs(n: f32) -> Duration {
        Duration::from_secs_f32(n)
    }

    /// The side length a drawn unit square or star spans along its X and Y columns.
    fn side(instance: &InstanceGpu) -> (f32, f32) {
        (x_axis(instance).length(), y_axis(instance).length())
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, 50));

        let full = rig.frame(EYE);
        assert_eq!(full.len(), 1, "drawn the frame it spawns, without a place");
        let (width, height) = side(&full[0]);
        assert!((width - 0.4).abs() < EPS, "full size, got {width}");
        assert!((height - 0.4).abs() < EPS, "full size, got {height}");
        assert_near(translation(&full[0]), at);
        assert_eq!(rig.effects.live(), 1);

        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        let (width, height) = side(&half[0]);
        assert!((width - 0.2).abs() < EPS, "half size, got {width}");
        assert!((height - 0.2).abs() < EPS, "half size, got {height}");
        assert_near(translation(&half[0]), at);

        rig.effects.advance(ms(25));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_registers_an_eight_vertex_star_in_the_xy_plane() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, FlashStyle::new(0.4, 0));

        rig.frame(EYE);

        let star = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 8);
        let (positions, indices) = star.expect("an eight-vertex star was registered");
        for p in positions {
            assert!(p[2].abs() < EPS, "in the XY plane, got {p:?}");
            assert!(p[0].abs() <= 0.5 + EPS && p[1].abs() <= 0.5 + EPS, "{p:?}");
        }
        let reach = positions
            .iter()
            .map(|p| p[0].abs().max(p[1].abs()))
            .fold(0.0f32, f32::max);
        assert!(
            (reach - 0.5).abs() < EPS,
            "the star spans [-0.5, 0.5], so the scale is its full width"
        );
        assert!(indices.len() >= 3 && indices.len() % 3 == 0);
        for triangle in indices.chunks(3) {
            assert!(triangle.iter().all(|i| (*i as usize) < positions.len()));
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!((b - a).cross(c - a).z > 0.0, "{triangle:?} faces +Z");
        }
    }

    fn assert_flash_faces(instance: &InstanceGpu, at: Vec3, eye: Vec3, roll: f32) {
        let (x, y) = (x_axis(instance), y_axis(instance));
        assert!(
            x.cross(y).normalize().dot((eye - at).normalize()) > 1.0 - EPS,
            "X x Y does not point squarely at the eye {eye} at roll {roll}"
        );
        assert!(x.dot(y).abs() < EPS, "a rotation, not a shear");
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        for roll in [0.0, std::f32::consts::FRAC_PI_2, -2.5] {
            let mut rig = Rig::new();
            rig.effects.flash(at, roll, FlashStyle::new(0.4, 0));

            let drawn = rig.frame(EYE);

            assert_eq!(drawn.len(), 1, "roll {roll}");
            assert_flash_faces(&drawn[0], at, EYE, roll);
        }
    }

    #[test]
    fn a_flash_faces_the_eye_of_each_frame() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let other_eye = Vec3::new(-7.0, 1.0, -4.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, flash_style(0.4, 100));
        assert_eq!(rig.frame(EYE).len(), 1);

        rig.effects.advance(ms(10));
        let drawn = rig.frame(other_eye);

        assert_eq!(drawn.len(), 1);
        assert_flash_faces(&drawn[0], at, other_eye, 0.0);
    }

    #[test]
    fn a_flash_roll_turns_the_star_about_the_eye_direction() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut unrolled = Rig::new();
        unrolled.effects.flash(at, 0.0, FlashStyle::new(0.4, 0));
        let mut rolled = Rig::new();
        rolled
            .effects
            .flash(at, std::f32::consts::FRAC_PI_2, FlashStyle::new(0.4, 0));

        let before = x_axis(&unrolled.frame(EYE)[0]).normalize();
        let after = x_axis(&rolled.frame(EYE)[0]).normalize();

        assert!(before.dot(after).abs() < EPS, "a quarter turn of roll");
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        for normal in [Vec3::Y, Vec3::new(1.0, 2.0, -2.0).normalize()] {
            let mut rig = Rig::new();
            rig.effects.mark(
                at,
                normal,
                0.7,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );

            let drawn = rig.frame(EYE);

            assert_eq!(drawn.len(), 1, "normal {normal}");
            let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
            assert!((x.length() - 0.2).abs() < EPS, "0.2 across, got {x}");
            assert!((y.length() - 0.2).abs() < EPS, "0.2 across, got {y}");
            assert!(x.dot(y).abs() < EPS, "a square, not a shear");
            assert!(
                x.dot(normal).abs() < EPS && y.dot(normal).abs() < EPS,
                "flat"
            );
            assert!(
                x.cross(y).normalize().dot(normal) > 1.0 - EPS,
                "its front faces along the normal"
            );
            assert!(z.normalize().dot(normal) > 1.0 - EPS);
            assert_near(translation(&drawn[0]), at + normal * 0.01);
        }
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let style = mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1));
        let mut flat = Rig::new();
        flat.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, style);
        let mut turned = Rig::new();
        turned
            .effects
            .mark(Vec3::ZERO, Vec3::Y, std::f32::consts::FRAC_PI_2, style);

        let before = x_axis(&flat.frame(EYE)[0]).normalize();
        let after = x_axis(&turned.frame(EYE)[0]).normalize();

        assert!(before.dot(after).abs() < EPS, "a quarter turn of roll");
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
        assert!((side(&full[0]).0 - 0.2).abs() < EPS, "full at 9 s");
        assert!((side(&full[0]).1 - 0.2).abs() < EPS, "full at 9 s");

        rig.effects.advance(secs(0.5));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert!((side(&half[0]).0 - 0.1).abs() < EPS, "half at 9.5 s");
        assert!((side(&half[0]).1 - 0.1).abs() < EPS, "half at 9.5 s");

        rig.effects.advance(secs(0.5));
        assert!(rig.frame(EYE).is_empty(), "gone at 10 s");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_mark_with_no_fade_vanishes_at_its_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(2), Duration::ZERO),
        );

        rig.effects.advance(ms(1900));
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 1);
        assert!((side(&drawn[0]).0 - 0.2).abs() < EPS);

        rig.effects.advance(ms(100));
        assert!(rig.frame(EYE).is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let style = MarkStyle::new(0.2, 0);
        for i in 0..32u8 {
            rig.effects
                .mark(Vec3::new(f32::from(i), 0.0, 0.0), Vec3::Y, 0.0, style);
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::new(100.0, 0.0, 0.0), Vec3::Y, 0.0, style);

        assert_eq!(rig.effects.live(), 32);
        let mut xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|instance| translation(instance).x.round())
            .collect();
        xs.sort_by(f32::total_cmp);
        let mut expected: Vec<f32> = (1..32u8).map(f32::from).collect();
        expected.push(100.0);
        assert_eq!(xs, expected, "the oldest (x = 0) went, the newest stayed");
    }

    #[test]
    fn a_full_cap_drops_a_flash_or_mark_alike_by_age() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        rig.effects
            .flash(Vec3::new(-5.0, 0.0, 0.0), 0.0, flash_style(0.4, 10_000));
        for i in 0..31u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Y,
                0.0,
                MarkStyle::new(0.2, 0),
            );
        }

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0),
        );

        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|instance| translation(instance).x.round())
            .collect();
        assert_eq!(xs.len(), 32);
        assert!(!xs.contains(&-5.0), "the oldest effect was the flash");
        assert!(xs.contains(&100.0));
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        for handle in &handles {
            rig.effects.place_streak(*handle, Vec3::X * 5.0, Vec3::X);
        }

        rig.effects.mark(
            Vec3::new(7.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0),
        );
        rig.effects
            .flash(Vec3::new(8.0, 0.0, 0.0), 0.0, FlashStyle::new(0.4, 0));

        assert_eq!(rig.effects.live(), 32, "refused, nothing evicted");
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "every streak still draws");
        assert!(
            drawn
                .iter()
                .all(|instance| (translation(instance).x - 3.0).abs() < EPS),
            "only streaks (tail at x = 3) draw; no mark or flash"
        );
    }

    #[test]
    fn a_slot_freed_by_an_ended_streak_takes_the_next_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        rig.effects.end(handles[0]);
        rig.effects.advance(ms(50));
        assert_eq!(rig.effects.live(), 31);

        rig.effects.mark(
            Vec3::new(7.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0),
        );

        assert_eq!(rig.effects.live(), 32, "a freed slot takes the mark");
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 1, "only the mark draws; streaks are unplaced");
        assert_near(translation(&drawn[0]), Vec3::new(7.0, 0.01, 0.0));
    }

    #[test]
    fn a_full_cap_with_a_streak_first_evicts_the_oldest_mark_not_the_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        for i in 0..31u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Y,
                0.0,
                MarkStyle::new(0.2, 0),
            );
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects.mark(
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0),
        );

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(streak, Vec3::new(500.0, 0.0, 0.0), Vec3::X);
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|instance| translation(instance).x.round())
            .collect();
        assert_eq!(xs.len(), 32, "the streak survived and draws");
        assert!(xs.contains(&498.0), "the streak's tail (500 - 2)");
        assert!(!xs.contains(&0.0), "the oldest mark went");
        assert!(xs.contains(&1.0), "the next-oldest mark stayed");
        assert!(xs.contains(&100.0), "the new mark was taken");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::X, 0.0, FlashStyle::new(0.4, 0));
        rig.effects
            .mark(Vec3::X, Vec3::Y, 0.0, MarkStyle::new(0.2, 0));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_clears_a_live_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, FlashStyle::new(0.4, 0));
        rig.effects
            .mark(Vec3::X, Vec3::Y, 0.0, MarkStyle::new(0.2, 0));
        assert_eq!(rig.effects.live(), 2);

        rig.effects.set_quality(0);

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_and_a_mark_carry_their_materials() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::new(0.0, 0.0, 0.0), 0.0, FlashStyle::new(0.4, 3));
        rig.effects.mark(
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 5),
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 2);
        let flash = drawn.iter().find(|i| translation(i).x < 5.0);
        let mark = drawn.iter().find(|i| translation(i).x > 5.0);
        assert_eq!(flash.map(|i| i.material), Some(3));
        assert_eq!(mark.map(|i| i.material), Some(5));
    }

    #[test]
    fn a_mark_registers_a_unit_quad_in_the_xy_plane_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects
            .mark(Vec3::ZERO, Vec3::Y, 0.0, MarkStyle::new(0.2, 0));
        let kite = [
            [0.0, 0.0, 0.0],
            [0.8, -0.5, 0.0],
            [1.0, 0.0, 0.0],
            [0.8, 0.5, 0.0],
        ];

        rig.frame(EYE);

        let quad = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 4 && positions.as_slice() != kite);
        let (positions, indices) = quad.expect("a four-vertex mesh that is not the kite");
        assert_eq!(indices.len(), 6, "two triangles");
        for p in positions {
            assert!(p[2].abs() < EPS, "in the XY plane, got {p:?}");
            assert!(
                (p[0].abs() - 0.5).abs() < EPS && (p[1].abs() - 0.5).abs() < EPS,
                "a corner of the unit square, got {p:?}"
            );
        }
        for triangle in indices.chunks(3) {
            assert!(triangle.iter().all(|i| (*i as usize) < positions.len()));
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
            assert!((b - a).cross(c - a).z > 0.0, "{triangle:?} faces +Z");
        }
    }

    #[test]
    fn a_streak_a_flash_and_a_mark_in_one_frame_use_three_meshes() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects
            .place_streak(streak, Vec3::new(50.0, 0.0, 0.0), Vec3::X);
        rig.effects
            .flash(Vec3::new(0.0, 0.0, 0.0), 0.0, FlashStyle::new(0.4, 0));
        rig.effects.mark(
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::Y,
            0.0,
            MarkStyle::new(0.2, 0),
        );

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 3);
        assert_eq!(
            rig.backend.registered.len(),
            3,
            "kite, star and quad are distinct meshes"
        );
        let streak_instance = drawn
            .iter()
            .find(|i| (translation(i).x - 48.0).abs() < EPS)
            .expect("the streak's tail is at 48");
        assert!(
            (x_axis(streak_instance).length() - 2.0).abs() < EPS,
            "the streak is still scaled as the kite, its length along X"
        );
    }

    #[test]
    fn a_mark_normalises_its_normal() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects
            .mark(at, Vec3::new(0.0, 5.0, 0.0), 0.0, MarkStyle::new(0.2, 0));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), at + Vec3::Y * 0.01);
        assert!((x_axis(&drawn[0]).length() - 0.2).abs() < EPS);
    }

    #[test]
    fn a_mark_with_a_zero_or_non_finite_normal_is_refused() {
        let good = MarkStyle::new(0.2, 0);
        let nan = f32::NAN;
        let cases = [
            (Vec3::ZERO, Vec3::ZERO, 0.0, good),
            (Vec3::ZERO, Vec3::new(nan, 1.0, 0.0), 0.0, good),
            (Vec3::ZERO, Vec3::new(f32::INFINITY, 0.0, 0.0), 0.0, good),
            (Vec3::new(nan, 0.0, 0.0), Vec3::Y, 0.0, good),
            (Vec3::ZERO, Vec3::Y, nan, good),
            (Vec3::ZERO, Vec3::Y, 0.0, MarkStyle::new(nan, 0)),
        ];
        for (at, normal, roll, style) in cases {
            let mut rig = Rig::new();
            rig.effects
                .mark(Vec3::new(9.0, 0.0, 0.0), Vec3::Y, 0.0, good);

            rig.effects.mark(at, normal, roll, style);

            assert_eq!(rig.effects.live(), 1, "refused: {at} {normal} {roll}");
            assert_eq!(rig.frame(EYE).len(), 1, "only the good mark draws");
        }
    }

    #[test]
    fn a_flash_with_a_non_finite_position_roll_or_size_is_refused() {
        let nan = f32::NAN;
        let cases = [
            (Vec3::new(nan, 0.0, 0.0), 0.0, FlashStyle::new(0.4, 0)),
            (Vec3::ZERO, nan, FlashStyle::new(0.4, 0)),
            (Vec3::ZERO, 0.0, FlashStyle::new(nan, 0)),
        ];
        for (at, roll, style) in cases {
            let mut rig = Rig::new();
            rig.effects.flash(Vec3::X, 0.0, FlashStyle::new(0.4, 0));

            rig.effects.flash(at, roll, style);

            assert_eq!(rig.effects.live(), 1, "refused: {at} {roll}");
            assert_eq!(rig.frame(EYE).len(), 1);
        }
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.3, flash_style(0.4, 50));
            rig.effects.mark(
                Vec3::new(4.0, 0.0, 1.0),
                Vec3::Y,
                1.1,
                MarkStyle::new(0.2, 3),
            );
            let mut frames = vec![rig.frame(EYE)];
            rig.effects.advance(ms(20));
            frames.push(rig.frame(EYE));
            frames
                .iter()
                .map(|frame| {
                    frame
                        .iter()
                        .map(|instance| (instance.model, instance.material))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };

        let (first, second) = (run(), run());

        assert_eq!(first, second);
        assert_eq!(first[0].len(), 2, "both drew");
        assert_eq!(first[1].len(), 2, "both still live after 20 ms");
    }

    #[test]
    fn a_spawn_over_a_lowered_cap_evicts_one_and_inserts_one() {
        let mut rig = Rig::new();
        for i in 0..40u8 {
            rig.effects.mark(
                Vec3::new(f32::from(i), 0.0, 0.0),
                Vec3::Y,
                0.0,
                MarkStyle::new(0.2, 0),
            );
        }
        rig.effects.set_quality(1);

        rig.effects
            .flash(Vec3::new(-100.0, 0.0, 0.0), 0.0, FlashStyle::new(0.4, 0));

        assert_eq!(rig.effects.live(), 40);
        let xs: Vec<f32> = rig
            .frame(EYE)
            .iter()
            .map(|instance| translation(instance).x.round())
            .collect();
        assert_eq!(xs.len(), 40);
        assert!(!xs.contains(&0.0), "the oldest mark was evicted");
        assert!(xs.contains(&1.0), "the next-oldest stayed");
        assert!(xs.contains(&-100.0), "the flash was inserted");
    }

    #[test]
    fn a_mark_fade_longer_than_its_lifetime_fades_over_the_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(2), Duration::from_secs(5)),
        );
        let at_start = rig.frame(EYE);
        assert_eq!(at_start.len(), 1);
        assert!((side(&at_start[0]).0 - 0.2).abs() < EPS, "full at age 0");

        rig.effects.advance(Duration::from_secs(1));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert!((side(&half[0]).0 - 0.1).abs() < EPS, "half at 1 s");

        rig.effects.advance(Duration::from_secs(1));
        assert!(rig.frame(EYE).is_empty(), "gone at 2 s");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_with_the_eye_on_it_draws_finite_columns() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.4, flash_style(0.4, 100));
        rig.effects.advance(ms(50));

        let drawn = rig.frame(at);

        assert_eq!(drawn.len(), 1);
        assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
        assert!((side(&drawn[0]).0 - 0.2).abs() < EPS, "half size");
    }

    #[test]
    fn a_non_finite_eye_never_panics_and_draws_only_finite_columns() {
        for eye in [
            Vec3::splat(f32::NAN),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
            Vec3::new(0.0, f32::NEG_INFINITY, f32::NAN),
        ] {
            let mut rig = Rig::new();
            let streak = rig.effects.begin_streak(style(2.0, 0.1));
            rig.effects.place_streak(streak, Vec3::X * 5.0, Vec3::X);
            rig.effects.flash(Vec3::Y, 0.0, FlashStyle::new(0.4, 0));
            rig.effects
                .mark(Vec3::Z, Vec3::Y, 0.0, MarkStyle::new(0.2, 0));

            let drawn = rig.frame(eye);

            for instance in &drawn {
                assert!(
                    instance.model.iter().flatten().all(|v| v.is_finite()),
                    "eye {eye}"
                );
            }
        }
    }

    #[test]
    fn a_mark_spawned_after_another_expired_in_the_same_advance_is_alone() {
        let mut rig = Rig::new();
        let short = mark_style(0.2, ms(100), Duration::ZERO);
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, short);

        rig.effects.advance(ms(100));
        rig.effects
            .mark(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, 0.0, short);

        assert_eq!(rig.effects.live(), 1);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 1);
        assert_near(translation(&drawn[0]), Vec3::new(5.0, 0.01, 0.0));
        rig.effects
            .mark(Vec3::new(6.0, 0.0, 0.0), Vec3::Y, 0.0, short);
        assert_eq!(rig.effects.live(), 2, "a new handle, not a reused one");
    }

    #[test]
    fn a_flash_or_mark_of_zero_or_negative_size_is_refused() {
        for size in [0.0, -0.4] {
            let mut rig = Rig::new();

            rig.effects.flash(Vec3::X, 0.0, FlashStyle::new(size, 0));
            rig.effects
                .mark(Vec3::X, Vec3::Y, 0.0, MarkStyle::new(size, 0));

            assert_eq!(rig.effects.live(), 0, "size {size}");
            assert!(rig.frame(EYE).is_empty(), "size {size}");
        }
    }

    #[test]
    fn the_streak_flash_and_mark_draw_under_the_first_three_reserved_mesh_ids() {
        // The instances carry backend handles, not mesh ids, so each id is pinned by removing
        // it: the effect drawn from it is the one that disappears from the next frame.
        let kinds = [("streak", 2.0f32), ("flash", 0.4), ("mark", 0.2)];
        for (removed, (name, _)) in kinds.iter().enumerate() {
            let mut rig = Rig::new();
            let streak = rig.effects.begin_streak(style(2.0, 0.1));
            rig.effects
                .place_streak(streak, Vec3::new(50.0, 0.0, 0.0), Vec3::X);
            rig.effects.flash(Vec3::ZERO, 0.0, FlashStyle::new(0.4, 0));
            rig.effects.mark(
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::Y,
                0.0,
                MarkStyle::new(0.2, 0),
            );
            assert_eq!(rig.frame(EYE).len(), 3);
            assert_eq!(rig.meshes.live_len(), 3, "three meshes uploaded");
            let id = EFFECT_MESH_IDS_FROM + removed as u64;
            assert!(id >= EFFECT_MESH_IDS_FROM);
            rig.meshes.remove(WorldMeshId(id));
            rig.effects
                .place_streak(streak, Vec3::new(50.0, 0.0, 0.0), Vec3::X);

            let drawn = rig.frame(EYE);

            let mut lengths: Vec<f32> = drawn.iter().map(|i| x_axis(i).length()).collect();
            lengths.sort_by(f32::total_cmp);
            let mut expected: Vec<f32> = kinds
                .iter()
                .enumerate()
                .filter(|(slot, _)| *slot != removed)
                .map(|(_, (_, length))| *length)
                .collect();
            expected.sort_by(f32::total_cmp);
            assert_eq!(lengths.len(), 2, "removing the {name}'s id removes only it");
            for (got, want) in lengths.iter().zip(&expected) {
                assert!((got - want).abs() < EPS, "without the {name}: {lengths:?}");
            }
        }
    }

    #[test]
    fn a_flash_or_mark_with_a_zero_lifetime_is_refused() {
        let mut rig = Rig::new();

        rig.effects.flash(
            Vec3::X,
            0.0,
            FlashStyle {
                lifetime: Duration::ZERO,
                ..FlashStyle::new(0.4, 0)
            },
        );
        rig.effects.mark(
            Vec3::X,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );

        assert_eq!(rig.effects.live(), 0, "stored, though already expired");
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_flash_or_mark_with_an_infinite_position_roll_or_size_is_refused() {
        for infinity in [f32::INFINITY, f32::NEG_INFINITY] {
            let mut rig = Rig::new();
            let at = Vec3::new(infinity, 0.0, 0.0);

            rig.effects.flash(at, 0.0, FlashStyle::new(0.4, 0));
            rig.effects
                .flash(Vec3::X, infinity, FlashStyle::new(0.4, 0));
            rig.effects
                .flash(Vec3::X, 0.0, FlashStyle::new(infinity, 0));
            rig.effects.mark(at, Vec3::Y, 0.0, MarkStyle::new(0.2, 0));
            rig.effects
                .mark(Vec3::X, Vec3::Y, infinity, MarkStyle::new(0.2, 0));
            rig.effects
                .mark(Vec3::X, Vec3::Y, 0.0, MarkStyle::new(infinity, 0));

            assert_eq!(rig.effects.live(), 0, "infinity {infinity}");
            assert!(rig.frame(EYE).is_empty(), "infinity {infinity}");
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
                .prop_filter_map("a non-zero direction", |(x, y, z)| {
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
            rig.effects.mark(
                Vec3::new(1.0, 2.0, 3.0),
                normal,
                roll,
                mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
            );

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            prop_assert!(drawn[0].model.iter().flatten().all(|v| v.is_finite()));
            let (x, y) = (x_axis(&drawn[0]), y_axis(&drawn[0]));
            prop_assert!((x.length() - 0.2).abs() < 1e-3);
            prop_assert!((y.length() - 0.2).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3);
            prop_assert!(x.dot(normal).abs() < 1e-3 && y.dot(normal).abs() < 1e-3);
            prop_assert!(x.cross(y).normalize().dot(normal) > 0.999);
        }
    }
}
