//! Engine-drawn effects, placed by handle: a game starts one, places it every frame and
//! ends it; the engine owns its life, fade, cap and unshadowed draw.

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

/// A flash: a camera-facing star that shrinks linearly to nothing over its lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    /// Tip-to-tip size at spawn.
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

/// A mark: a square lying on a surface, full size until the last `fade` of its lifetime,
/// then shrinking linearly to nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    /// Side length while at full size.
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

/// How far a mark floats off its surface; stops it z-fighting with the surface it lies on.
const MARK_OFFSET: f32 = 0.01;

/// Half the star's tip-to-tip size: its tips lie on the axes at this distance.
const STAR_TIP: f32 = 0.5;

/// Where the star's inner corners sit on each axis; a slim waist gives the four points.
const STAR_WAIST: f32 = 0.1;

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

/// Whether a flash or mark with these inputs could ever draw: finite position and roll, a
/// finite positive size and a lifetime.
fn spawnable(at: Vec3, roll: f32, size: f32, lifetime: Duration) -> bool {
    at.is_finite() && roll.is_finite() && size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// `size` scaled by the fraction of `window` still `left`; `window` is non-zero.
fn shrink(size: f32, left: Duration, window: Duration) -> f32 {
    size * left.as_secs_f32() / window.as_secs_f32()
}

#[derive(Debug)]
struct Flash {
    at: Vec3,
    roll: f32,
    style: FlashStyle,
    age: Duration,
}

impl Flash {
    /// `None` for a spawn that could never draw: non-finite inputs, a non-positive size or
    /// no lifetime.
    fn new(at: Vec3, roll: f32, style: FlashStyle) -> Option<Self> {
        spawnable(at, roll, style.size, style.lifetime).then_some(Self {
            at,
            roll,
            style,
            age: Duration::ZERO,
        })
    }

    fn scale(&self) -> f32 {
        let left = self.style.lifetime.saturating_sub(self.age);
        shrink(self.style.size, left, self.style.lifetime)
    }

    /// Faces `eye`, so there is no basis when the eye sits on the flash.
    fn transform(&self, eye: Vec3) -> Option<Affine3A> {
        let toward_eye = (eye - self.at).try_normalize()?;
        Some(rolled_transform(
            self.at,
            toward_eye,
            self.roll,
            self.scale(),
        ))
    }
}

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
    /// `None` for a spawn that could never draw: non-finite inputs, no direction in the
    /// normal, a non-positive size or no lifetime.
    fn new(at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) -> Option<Self> {
        let normal = normal.try_normalize()?;
        if !spawnable(at, roll, style.size, style.lifetime) {
            return None;
        }
        Some(Self {
            at,
            normal,
            roll,
            style,
            age: Duration::ZERO,
        })
    }

    fn scale(&self) -> f32 {
        let left = self.style.lifetime.saturating_sub(self.age);
        // A fade longer than the lifetime starts at spawn, not partway down the ramp.
        let fade = self.style.fade.min(self.style.lifetime);
        if left >= fade {
            return self.style.size;
        }
        shrink(self.style.size, left, fade)
    }

    fn transform(&self) -> Affine3A {
        rolled_transform(
            self.at + self.normal * MARK_OFFSET,
            self.normal,
            self.roll,
            self.scale(),
        )
    }
}

/// One live effect. Flashes and marks have a fixed lifetime; streaks last until ended.
#[derive(Debug)]
enum Effect {
    Streak(Streak),
    Flash(Flash),
    Mark(Mark),
}

/// The built-in meshes effects draw with, one id each from `EFFECT_MESH_IDS_FROM`.
#[derive(Debug, Clone, Copy)]
enum EffectMesh {
    Kite,
    Star,
    Quad,
}

impl EffectMesh {
    fn id(self) -> WorldMeshId {
        let offset = match self {
            Self::Kite => 0,
            Self::Star => 1,
            Self::Quad => 2,
        };
        WorldMeshId(EFFECT_MESH_IDS_FROM + offset)
    }

    fn build(self) -> WorldMesh {
        match self {
            Self::Kite => kite_mesh(),
            Self::Star => star_mesh(),
            Self::Quad => quad_mesh(),
        }
    }
}

impl Effect {
    fn is_fixed_lifetime(&self) -> bool {
        !matches!(self, Self::Streak(_))
    }

    fn advance(&mut self, dt: Duration) {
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

    fn finished(&self) -> bool {
        match self {
            Self::Streak(streak) => streak.finished_fading(),
            Self::Flash(flash) => flash.age >= flash.style.lifetime,
            Self::Mark(mark) => mark.age >= mark.style.lifetime,
        }
    }

    /// The mesh, transform and material to draw this frame, if it draws at all.
    fn placement(&mut self, eye: Vec3) -> Option<(EffectMesh, Affine3A, u32)> {
        match self {
            Self::Streak(streak) => {
                let placed = std::mem::take(&mut streak.placed_this_frame);
                if !placed && streak.ended_at.is_none() {
                    return None;
                }
                let heading = streak.heading?;
                let width = streak.style.width * streak.width_scale();
                let transform =
                    streak_transform(streak.head, heading, streak.style.length, width, eye)?;
                Some((EffectMesh::Kite, transform, streak.style.material))
            }
            Self::Flash(flash) => Some((
                EffectMesh::Star,
                flash.transform(eye)?,
                flash.style.material,
            )),
            Self::Mark(mark) => Some((EffectMesh::Quad, mark.transform(), mark.style.material)),
        }
    }
}

/// One store for every effect: a single handle counter, cap and clock.
#[derive(Debug)]
pub struct Effects {
    store: BTreeMap<EffectHandle, Effect>,
    next_handle: u64,
    cap: usize,
    uploaded: BTreeSet<WorldMeshId>,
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

    /// Flash a star at `at`, rolled by `roll` radians around the view axis. A spawn that
    /// could never draw (non-finite inputs, a non-positive size, no lifetime) is refused.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if let Some(flash) = Flash::new(at, roll, style) {
            self.spawn_fixed_lifetime(Effect::Flash(flash));
        }
    }

    /// Lay a square on a surface at `at`, facing along `normal` (any length) and rolled by
    /// `roll` radians about it. A spawn that could never draw (non-finite inputs, a zero
    /// normal, a non-positive size, no lifetime) is refused.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        if let Some(mark) = Mark::new(at, normal, roll, style) {
            self.spawn_fixed_lifetime(Effect::Mark(mark));
        }
    }

    fn issue_handle(&mut self) -> EffectHandle {
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        handle
    }

    /// Store a flash or mark. At the cap the oldest fixed-lifetime effect makes room, so
    /// the newest impact shows; with none to drop (all streaks) the spawn is refused.
    fn spawn_fixed_lifetime(&mut self, effect: Effect) {
        if self.cap == 0 {
            return;
        }
        if self.store.len() >= self.cap {
            let oldest = self
                .store
                .iter()
                .find_map(|(handle, effect)| effect.is_fixed_lifetime().then_some(*handle));
            let Some(oldest) = oldest else {
                return;
            };
            self.store.remove(&oldest);
        }
        let handle = self.issue_handle();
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
        for effect in self.store.values_mut() {
            effect.advance(dt);
        }
        self.store.retain(|_, effect| !effect.finished());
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

    /// Place every effect that draws this frame, unshadowed, facing `eye`: streaks placed
    /// or fading, and every live flash and mark.
    pub(crate) fn draw(&mut self, meshes: &mut WorldMeshes, eye: Vec3) {
        for effect in self.store.values_mut() {
            let Some((mesh, transform, material)) = effect.placement(eye) else {
                continue;
            };
            if self.uploaded.insert(mesh.id()) {
                meshes.upsert_movable(mesh.id(), mesh.build());
            }
            meshes.place_unshadowed(mesh.id(), transform, material);
        }
    }
}

/// A flat mesh in the XY plane facing +Z, from its corners and counter-clockwise triangles.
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
    .expect("the channels all match the vertex count and the indices are in range")
}

/// A kite from the tail at the origin to the head at x = 1, counter-clockwise seen from +Z.
fn kite_mesh() -> WorldMesh {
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

/// A four-point star: tips on the axes at `STAR_TIP`, a square waist between them.
fn star_mesh() -> WorldMesh {
    let (t, w) = (STAR_TIP, STAR_WAIST);
    flat_mesh(
        vec![
            [t, 0.0, 0.0],
            [0.0, t, 0.0],
            [-t, 0.0, 0.0],
            [0.0, -t, 0.0],
            [w, w, 0.0],
            [-w, w, 0.0],
            [-w, -w, 0.0],
            [w, -w, 0.0],
        ],
        vec![
            // Each tip with the two waist corners beside it.
            7, 0, 4, 4, 1, 5, 5, 2, 6, 6, 3, 7, // The waist.
            4, 5, 6, 4, 6, 7,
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

/// `scale` times a basis turned `roll` radians about `z`, at `centre`, with Z left unit
/// length so a flat mesh stays flat. X x Y points along `z`.
fn rolled_transform(centre: Vec3, z: Vec3, roll: f32, scale: f32) -> Affine3A {
    let x0 = z.any_orthonormal_vector();
    let y0 = z.cross(x0);
    let (sin, cos) = roll.sin_cos();
    let x = x0 * cos + y0 * sin;
    let y = y0 * cos - x0 * sin;
    Affine3A::from_cols(
        (x * scale).into(),
        (y * scale).into(),
        z.into(),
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

    impl Rig {
        /// Like `frame`, with each instance's backend mesh handle.
        fn frame_with_handles(&mut self, eye: Vec3) -> Vec<(u32, InstanceGpu)> {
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

    const OFFSET: f32 = 0.01;

    type Spawn = Box<dyn Fn(&mut Effects)>;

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

    fn long_flash() -> FlashStyle {
        flash_style(0.4, Duration::from_secs(10))
    }

    fn long_mark() -> MarkStyle {
        mark_style(0.2, Duration::from_secs(10), ms(100))
    }

    fn z_axis(instance: &InstanceGpu) -> Vec3 {
        let [x, y, z, _] = instance.model[2];
        Vec3::new(x, y, z)
    }

    fn is_finite(instance: &InstanceGpu) -> bool {
        instance.model.iter().flatten().all(|v| v.is_finite())
    }

    fn assert_size(instance: &InstanceGpu, size: f32) {
        for axis in [x_axis(instance), y_axis(instance)] {
            assert!(
                (axis.length() - size).abs() < EPS,
                "expected size {size}, got {}",
                axis.length()
            );
        }
    }

    /// The `x` of every drawn instance, rounded, in a stable order.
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
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let full = rig.frame(EYE);
        let again = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(25));
        let gone = rig.frame(EYE);

        assert_eq!(full.len(), 1);
        assert_near(translation(&full[0]), at);
        assert_eq!(full[0].material, 3);
        assert_size(&full[0], 0.4);
        assert_eq!(again.len(), 1, "draws every frame without a placement");
        assert_eq!(half.len(), 1);
        assert_near(translation(&half[0]), at);
        assert_size(&half[0], 0.2);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, long_flash());
        let frame = rig.frame(EYE);
        assert_eq!(frame.len(), 1);
        let base = frame[0];
        let x = x_axis(&base);
        let y = y_axis(&base);
        assert!(x.dot(y).abs() < EPS, "X and Y are perpendicular");
        assert!(x.cross(y).dot(EYE - at) > 0.0, "X x Y points at the eye");
        assert!(x.dot(EYE - at).abs() < EPS && y.dot(EYE - at).abs() < EPS);

        let other_eye = Vec3::new(-8.0, 1.0, -5.0);
        rig.effects.advance(ms(1));
        let moved = rig.frame(other_eye);
        assert_eq!(moved.len(), 1, "still live after a tick");
        assert!(
            x_axis(&moved[0])
                .cross(y_axis(&moved[0]))
                .dot(other_eye - at)
                > 0.0,
            "the basis follows the eye at draw time"
        );

        for offset in [
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::X,
            Vec3::NEG_X,
        ] {
            let eye = at + offset * 7.0;
            let mut axial = Rig::new();
            axial.effects.flash(at, 0.3, long_flash());
            let drawn = axial.frame(eye);
            assert_eq!(drawn.len(), 1, "eye {offset}");
            assert!(is_finite(&drawn[0]), "eye {offset}");
            assert_size(&drawn[0], 0.4);
            assert!(
                x_axis(&drawn[0]).cross(y_axis(&drawn[0])).dot(eye - at) > 0.0,
                "eye {offset}"
            );
        }
    }

    #[test]
    fn a_flash_roll_turns_it_about_the_eye_direction() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects.flash(at, 0.0, long_flash());
        let frame = rig.frame(EYE);
        assert_eq!(frame.len(), 1);
        let (x, y) = (x_axis(&frame[0]), y_axis(&frame[0]));

        for (roll, expected_x, expected_y) in [
            (std::f32::consts::FRAC_PI_2, y, -x),
            (std::f32::consts::PI, -x, -y),
        ] {
            let mut rolled = Rig::new();
            rolled.effects.flash(at, roll, long_flash());
            let drawn = rolled.frame(EYE);
            assert_eq!(drawn.len(), 1, "roll {roll}");
            assert_near(x_axis(&drawn[0]), expected_x);
            assert_near(y_axis(&drawn[0]), expected_y);
        }
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        for normal in [Vec3::Y, Vec3::new(1.0, 2.0, 2.0), Vec3::new(0.0, 0.0, -4.0)] {
            let unit = normal.normalize();
            let mut rig = Rig::new();
            rig.effects
                .mark(at, normal, 0.0, mark_style(0.2, ms(5000), ms(100)));

            let drawn = rig.frame(EYE);

            assert_eq!(drawn.len(), 1, "normal {normal}");
            let mark = drawn[0];
            assert_near(translation(&mark), at + unit * OFFSET);
            assert_eq!(mark.material, 5);
            assert_size(&mark, 0.2);
            assert!(x_axis(&mark).dot(unit).abs() < EPS, "X lies in the surface");
            assert!(y_axis(&mark).dot(unit).abs() < EPS, "Y lies in the surface");
            assert!(x_axis(&mark).dot(y_axis(&mark)).abs() < EPS);
            assert!(x_axis(&mark).cross(y_axis(&mark)).dot(unit) > 0.0);
            assert_near(z_axis(&mark).normalize(), unit);
        }
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let mut rig = Rig::new();
        rig.effects.mark(at, Vec3::Y, 0.0, long_mark());
        let frame = rig.frame(EYE);
        assert_eq!(frame.len(), 1);
        let base = frame[0];
        let mut turned = Rig::new();
        turned
            .effects
            .mark(at, Vec3::Y, std::f32::consts::FRAC_PI_2, long_mark());

        let drawn = turned.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert_near(x_axis(&drawn[0]), y_axis(&base));
        assert_near(y_axis(&drawn[0]), -x_axis(&base));
        assert_near(translation(&drawn[0]), translation(&base));
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        let at = Vec3::new(4.0, 0.0, 0.0);
        rig.effects.mark(
            at,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(10), Duration::from_secs(1)),
        );

        rig.effects.advance(Duration::from_secs(5));
        let early = rig.frame(EYE);
        rig.effects.advance(Duration::from_secs(4));
        let at_fade_start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert_eq!(early.len(), 1);
        assert_size(&early[0], 0.2);
        assert_eq!(at_fade_start.len(), 1);
        assert_size(&at_fade_start[0], 0.2);
        assert_eq!(half.len(), 1);
        assert_size(&half[0], 0.1);
        assert_near(translation(&half[0]), at + Vec3::Y * OFFSET);
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_mark_with_no_fade_holds_full_size_until_its_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, ms(1000), Duration::ZERO),
        );

        rig.effects.advance(ms(999));
        let last = rig.frame(EYE);
        rig.effects.advance(ms(1));
        let gone = rig.frame(EYE);

        assert_eq!(last.len(), 1);
        assert_size(&last[0], 0.2);
        assert!(last.iter().all(is_finite));
        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_zero_lifetime_flash_or_mark_never_draws() {
        let mut rig = Rig::new();
        rig.effects
            .flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO));
        rig.effects.mark(
            Vec3::Y,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::ZERO, Duration::ZERO),
        );
        rig.effects
            .flash(Vec3::new(5.0, 0.0, 0.0), 0.0, long_flash());
        rig.effects
            .mark(Vec3::new(6.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark());

        let drawn = rig.frame(EYE);
        rig.effects.advance(ms(1));
        let after = rig.frame(EYE);

        assert_eq!(xs(&drawn), vec![5, 6], "only the controls draw");
        assert_eq!(xs(&after), vec![5, 6]);
        assert_eq!(rig.effects.live(), 2);
    }

    #[test]
    fn a_degenerate_flash_or_mark_draws_nothing() {
        let nan = f32::NAN;
        let bad_flash = |at: Vec3, roll: f32, style: FlashStyle| -> Box<dyn Fn(&mut Effects)> {
            Box::new(move |e| e.flash(at, roll, style))
        };
        let bad_mark =
            |at: Vec3, normal: Vec3, roll: f32, style: MarkStyle| -> Box<dyn Fn(&mut Effects)> {
                Box::new(move |e| e.mark(at, normal, roll, style))
            };
        let cases: Vec<(&str, Spawn)> = vec![
            (
                "flash at NaN",
                bad_flash(Vec3::splat(nan), 0.0, long_flash()),
            ),
            ("flash roll NaN", bad_flash(Vec3::X, nan, long_flash())),
            (
                "flash size NaN",
                bad_flash(Vec3::X, 0.0, flash_style(nan, ms(50))),
            ),
            (
                "flash size negative",
                bad_flash(Vec3::X, 0.0, flash_style(-0.4, ms(50))),
            ),
            (
                "flash size zero",
                bad_flash(Vec3::X, 0.0, flash_style(0.0, ms(50))),
            ),
            (
                "mark at NaN",
                bad_mark(Vec3::splat(nan), Vec3::Y, 0.0, long_mark()),
            ),
            (
                "mark zero normal",
                bad_mark(Vec3::X, Vec3::ZERO, 0.0, long_mark()),
            ),
            (
                "mark NaN normal",
                bad_mark(Vec3::X, Vec3::splat(nan), 0.0, long_mark()),
            ),
            (
                "mark roll NaN",
                bad_mark(Vec3::X, Vec3::Y, nan, long_mark()),
            ),
            (
                "mark size NaN",
                bad_mark(Vec3::X, Vec3::Y, 0.0, mark_style(nan, ms(50), ms(10))),
            ),
            (
                "mark size negative",
                bad_mark(Vec3::X, Vec3::Y, 0.0, mark_style(-0.2, ms(50), ms(10))),
            ),
        ];
        for (name, spawn) in cases {
            let mut rig = Rig::new();
            spawn(&mut rig.effects);
            rig.effects
                .flash(Vec3::new(5.0, 0.0, 0.0), 0.0, long_flash());
            rig.effects
                .mark(Vec3::new(6.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark());

            let drawn = rig.frame(EYE);

            assert_eq!(xs(&drawn), vec![5, 6], "{name}: only the controls draw");
            assert!(drawn.iter().all(is_finite), "{name}");
        }
    }

    #[test]
    fn a_spawn_above_the_cap_evicts_exactly_one_oldest() {
        let mut rig = Rig::new();
        for i in 0..40_i16 {
            rig.effects
                .flash(Vec3::new(f32::from(i) * 2.0, 0.0, 0.0), 0.0, long_flash());
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 40);

        rig.effects
            .flash(Vec3::new(100.0, 0.0, 0.0), 0.0, long_flash());
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 40, "one out, one in");
        let mut expected: Vec<i32> = (1..40).map(|i| i * 2).collect();
        expected.push(100);
        assert_eq!(xs(&drawn), expected, "only the oldest is gone");
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let spawn = |rig: &mut Rig, i: u8| {
            let at = Vec3::new(f32::from(i) * 2.0, 0.0, 0.0);
            if i.is_multiple_of(2) {
                rig.effects.flash(at, 0.0, long_flash());
            } else {
                rig.effects.mark(at, Vec3::Y, 0.0, long_mark());
            }
        };
        for i in 0..32 {
            spawn(&mut rig, i);
        }
        assert_eq!(rig.effects.live(), 32);

        spawn(&mut rig, 32);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let expected: Vec<i32> = (1..=32).map(|i| i * 2).collect();
        assert_eq!(xs(&drawn), expected, "the first, a flash, made room");

        spawn(&mut rig, 33);
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        let expected: Vec<i32> = (2..=33).map(|i| i * 2).collect();
        assert_eq!(xs(&drawn), expected, "then the next, a mark");
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..32)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();

        rig.effects
            .mark(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark());
        rig.effects
            .flash(Vec3::new(60.0, 0.0, 0.0), 0.0, long_flash());
        for handle in &handles {
            rig.effects
                .place_streak(*handle, Vec3::new(10.0, 5.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32, "every streak, no mark or flash");
        assert!(drawn.iter().all(|i| translation(i).x < 20.0));
    }

    #[test]
    fn a_full_cap_makes_room_from_a_fixed_lifetime_effect_never_a_streak() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let handles: Vec<EffectHandle> = (0..31)
            .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
            .collect();
        rig.effects
            .mark(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, 0.0, long_mark());

        rig.effects
            .flash(Vec3::new(60.0, 0.0, 0.0), 0.0, long_flash());
        for handle in &handles {
            rig.effects
                .place_streak(*handle, Vec3::new(10.0, 5.0, 0.0), Vec3::X);
        }
        let drawn = rig.frame(EYE);

        assert_eq!(rig.effects.live(), 32);
        assert_eq!(drawn.len(), 32);
        assert_eq!(
            drawn
                .iter()
                .filter(|i| translation(i).x.round() == 8.0)
                .count(),
            31
        );
        assert_eq!(xs(&drawn).last(), Some(&60), "the flash is in");
        assert!(!xs(&drawn).contains(&50), "the mark made room");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut control = Rig::new();
        control.effects.set_quality(1);
        control.effects.flash(Vec3::X, 0.0, long_flash());
        control.effects.mark(Vec3::Y, Vec3::Y, 0.0, long_mark());
        assert_eq!(control.effects.live(), 2, "quality 1 takes both");
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::X, 0.0, long_flash());
        rig.effects.mark(Vec3::Y, Vec3::Y, 0.0, long_mark());

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn quality_zero_clears_live_flashes_and_marks() {
        let mut cleared = Rig::new();
        cleared.effects.flash(Vec3::X, 0.0, long_flash());
        cleared.effects.mark(Vec3::Y, Vec3::Y, 0.0, long_mark());
        assert_eq!(cleared.effects.live(), 2);

        cleared.effects.set_quality(0);

        assert_eq!(cleared.effects.live(), 0);
        assert!(cleared.frame(EYE).is_empty());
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
                1.9,
                long_mark(),
            );
            for _ in 0..4 {
                frames.push(rig.frame(EYE));
                rig.effects.advance(ms(20));
            }
            frames
                .into_iter()
                .map(|f| f.iter().map(|i| (i.model, i.material)).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };

        let first = run();

        assert_eq!(first, run());
        assert_eq!(first[0].len(), 2);
        assert_eq!(first[3].len(), 1, "the flash is gone, the mark is not");
    }

    #[test]
    fn the_flash_and_mark_meshes_register_once_after_the_streak_mesh() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.place_streak(streak, Vec3::X, Vec3::X);
        rig.effects.flash(Vec3::ZERO, 0.0, long_flash());
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, long_mark());

        let first = rig.frame_with_handles(EYE);
        rig.effects.flash(Vec3::X, 0.0, long_flash());
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, long_mark());
        rig.frame(EYE);

        let registered = &rig.backend.registered;
        assert_eq!(registered.len(), 3, "kite, star, quad: each uploaded once");
        assert_eq!(rig.meshes.live_len(), 3);
        assert_eq!(first.len(), 3);
        let vertices_drawn_with = |material: u32| {
            let (handle, _) = first
                .iter()
                .find(|(_, i)| i.material == material)
                .unwrap_or_else(|| panic!("no instance with material {material}"));
            registered[*handle as usize - 1].0.len()
        };
        assert_eq!(vertices_drawn_with(0), 4, "the streak is drawn as the kite");
        assert_eq!(vertices_drawn_with(3), 8, "the flash is drawn as the star");
        assert_eq!(vertices_drawn_with(5), 4, "the mark is drawn as the quad");
        let (star, star_indices) = &registered[1];
        assert_eq!(star.len(), 8, "a four-point star");
        let reach = |axis: usize| star.iter().map(|p| p[axis].abs()).fold(0.0, f32::max);
        assert_eq!(reach(0), 0.5, "tips reach 0.5 along X");
        assert_eq!(reach(1), 0.5, "tips reach 0.5 along Y");
        assert!(star.iter().all(|p| p[2] == 0.0), "in the XY plane");
        assert_eq!(star_indices.len() % 3, 0);
        assert!(star_indices.iter().all(|i| (*i as usize) < star.len()));
        for triangle in star_indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(star[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "{triangle:?} is counter-clockwise"
            );
        }
        let (quad, quad_indices) = &registered[2];
        let mut corners = quad.clone();
        corners.sort_by(|a, b| a.partial_cmp(b).expect("finite corners"));
        assert_eq!(
            corners,
            vec![
                [-0.5, -0.5, 0.0],
                [-0.5, 0.5, 0.0],
                [0.5, -0.5, 0.0],
                [0.5, 0.5, 0.0]
            ],
            "a unit quad centred on the origin"
        );
        assert_eq!(quad_indices.len(), 6);
        for triangle in quad_indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(quad[triangle[i] as usize]));
            assert!(
                (b - a).cross(c - a).z > 0.0,
                "{triangle:?} is counter-clockwise"
            );
        }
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
                (-1000.0f32..1000.0, -1000.0f32..1000.0, -1000.0f32..1000.0)
                    .prop_map(|(x, y, z)| Vec3::new(x, y, z)),
            ],
            roll in -10.0f32..10.0,
            size in 0.01f32..2.0,
            at in (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0),
        ) {
            prop_assume!(normal.length() > 1e-2);
            let at = Vec3::new(at.0, at.1, at.2);
            let unit = normal.normalize();
            let mut rig = Rig::new();
            rig.effects.mark(at, normal, roll, mark_style(size, ms(5000), ms(100)));

            let drawn = rig.frame(EYE);

            prop_assert_eq!(drawn.len(), 1);
            let mark = drawn[0];
            prop_assert!(is_finite(&mark));
            let (x, y) = (x_axis(&mark), y_axis(&mark));
            prop_assert!((x.length() - size).abs() < 1e-3);
            prop_assert!((y.length() - size).abs() < 1e-3);
            prop_assert!(x.dot(y).abs() < 1e-3);
            prop_assert!(x.dot(unit).abs() < 1e-3);
            prop_assert!(y.dot(unit).abs() < 1e-3);
            prop_assert!(x.cross(y).dot(unit) > 0.0);
            prop_assert!((translation(&mark) - (at + unit * OFFSET)).length() < 1e-3);
        }
    }

    #[test]
    fn a_mark_fading_longer_than_its_lifetime_starts_full_and_ends_at_the_lifetime() {
        let mut rig = Rig::new();
        rig.effects.mark(
            Vec3::ZERO,
            Vec3::Y,
            0.0,
            mark_style(0.2, Duration::from_secs(1), Duration::from_secs(3)),
        );

        let start = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        rig.effects.advance(ms(500));
        let gone = rig.frame(EYE);

        assert_eq!(start.len(), 1);
        assert_size(&start[0], 0.2);
        assert_eq!(half.len(), 1);
        assert_size(&half[0], 0.1);
        assert!(gone.is_empty());
    }

    #[test]
    fn one_step_past_the_lifetime_removes_flash_and_mark_and_later_spawns_draw() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects
            .mark(Vec3::Y, Vec3::Y, 0.0, mark_style(0.2, ms(50), ms(10)));

        rig.effects.advance(Duration::from_secs(3600));
        let gone = rig.frame(EYE);
        rig.effects
            .flash(Vec3::new(5.0, 0.0, 0.0), 0.0, long_flash());
        let later = rig.frame(EYE);

        assert!(gone.is_empty());
        assert_eq!(rig.effects.live(), 1);
        assert_eq!(later.len(), 1);
        assert_size(&later[0], 0.4);
    }

    #[test]
    fn a_flash_one_nanosecond_from_expiry_draws_a_tiny_positive_size() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));

        rig.effects.advance(Duration::from_nanos(49_999_999));
        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        assert!(is_finite(&drawn[0]));
        let size = x_axis(&drawn[0]).length();
        assert!(size > 0.0 && size < 1e-6, "size {size}");
    }

    #[test]
    fn a_mark_with_a_tiny_normal_is_refused_or_drawn_finite_along_it() {
        for scale in [1e-20_f32, 1e-30, 1e-38] {
            let mut rig = Rig::new();
            rig.effects
                .mark(Vec3::ZERO, Vec3::new(scale, 0.0, 0.0), 0.0, long_mark());

            let drawn = rig.frame(EYE);

            assert!(drawn.len() <= 1, "scale {scale}");
            for mark in &drawn {
                assert!(is_finite(mark), "scale {scale}");
                assert_size(mark, 0.2);
                assert_near(z_axis(mark).normalize(), Vec3::X);
            }
        }
    }
}
