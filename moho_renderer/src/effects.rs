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

/// A muzzle-flash-style star that faces the camera and shrinks linearly to nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
}

/// A flat impact mark that holds full size, then shrinks out over its last `fade`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub size: f32,
    pub material: u32,
    pub lifetime: Duration,
    pub fade: Duration,
}

/// How far a mark floats off its surface, so a flat quad does not z-fight a flat wall.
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

#[derive(Debug)]
pub struct Effects {
    streaks: BTreeMap<EffectHandle, Streak>,
    /// Flashes and marks; they share the handle counter, so the lowest key is the oldest.
    fixed: BTreeMap<EffectHandle, Fixed>,
    next_handle: u64,
    cap: usize,
    mesh_uploaded: [bool; 3],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            streaks: BTreeMap::new(),
            fixed: BTreeMap::new(),
            next_handle: 0,
            cap: CAPS[DEFAULT_QUALITY],
            mesh_uploaded: [false; 3],
        }
    }
}

impl Effects {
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

    /// Spawn a flash facing the camera, rolled by `roll` radians, shrinking to nothing over
    /// its lifetime. At the cap it drops the oldest flash or mark; with none to drop, or
    /// for a non-finite `at` or `roll`, a non-positive size or a zero lifetime, it is
    /// refused.
    pub fn flash(&mut self, at: Vec3, roll: f32, style: FlashStyle) {
        if !at.is_finite() || !roll.is_finite() || !can_draw(style.size, style.lifetime) {
            return;
        }
        self.store(Fixed {
            at,
            age: Duration::ZERO,
            lifetime: style.lifetime,
            shape: Shape::Flash {
                roll,
                size: style.size,
                material: style.material,
            },
        });
    }

    /// Spawn a mark lying along `normal`, rolled by `roll` radians, full size until its
    /// last `fade`. Eviction and refusal are as for [`Self::flash`]; a zero or non-finite
    /// `normal` is refused too.
    pub fn mark(&mut self, at: Vec3, normal: Vec3, roll: f32, style: MarkStyle) {
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        if !at.is_finite() || !roll.is_finite() || !can_draw(style.size, style.lifetime) {
            return;
        }
        let (x, y) = rolled_axes(normal, roll);
        self.store(Fixed {
            at,
            age: Duration::ZERO,
            lifetime: style.lifetime,
            shape: Shape::Mark {
                normal,
                x,
                y,
                size: style.size,
                material: style.material,
                fade: style.fade,
            },
        });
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
        for fixed in self.fixed.values_mut() {
            fixed.age += dt;
        }
        self.fixed.retain(|_, fixed| fixed.age < fixed.lifetime);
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
                    Slot::Streak,
                    transform,
                    streak.style.material,
                );
            }
        }
        for fixed in self.fixed.values() {
            let Some((slot, transform, material)) = fixed.transform(eye) else {
                continue;
            };
            place(meshes, &mut self.mesh_uploaded, slot, transform, material);
        }
    }

    /// Make room for one more fixed-lifetime effect by dropping the oldest ones; `false`
    /// when the cap is zero or too many live effects are streaks to make room.
    fn make_room(&mut self) -> bool {
        let needed = (self.live() + 1).saturating_sub(self.cap);
        if self.cap == 0 || self.fixed.len() < needed {
            return false;
        }
        for _ in 0..needed {
            self.fixed.pop_first();
        }
        true
    }

    fn store(&mut self, fixed: Fixed) {
        if !self.make_room() {
            return;
        }
        let handle = EffectHandle(self.next_handle);
        self.next_handle += 1;
        self.fixed.insert(handle, fixed);
    }
}

/// Which built-in mesh an effect draws, in `EFFECT_MESH_IDS_FROM` order.
#[derive(Debug, Clone, Copy)]
enum Slot {
    Streak,
    Flash,
    Mark,
}

impl Slot {
    fn index(self) -> usize {
        self as usize
    }

    fn id(self) -> WorldMeshId {
        WorldMeshId(EFFECT_MESH_IDS_FROM + self as u64)
    }

    fn mesh(self) -> WorldMesh {
        match self {
            Self::Streak => streak_mesh(),
            Self::Flash => star_mesh(),
            Self::Mark => quad_mesh(),
        }
    }
}

/// Place `transform` on the slot's mesh, uploading it on first use.
fn place(
    meshes: &mut WorldMeshes,
    uploaded: &mut [bool; 3],
    slot: Slot,
    transform: Affine3A,
    material: u32,
) {
    if !std::mem::replace(&mut uploaded[slot.index()], true) {
        meshes.upsert_movable(slot.id(), slot.mesh());
    }
    meshes.place_unshadowed(slot.id(), transform, material);
}

#[derive(Debug)]
enum Shape {
    Flash {
        roll: f32,
        size: f32,
        material: u32,
    },
    Mark {
        /// Unit surface normal, and the unit in-surface axes already rolled.
        normal: Vec3,
        x: Vec3,
        y: Vec3,
        size: f32,
        material: u32,
        fade: Duration,
    },
}

/// A flash or mark: fixed lifetime, drawn every frame, never placed.
#[derive(Debug)]
struct Fixed {
    at: Vec3,
    age: Duration,
    lifetime: Duration,
    shape: Shape,
}

impl Fixed {
    /// The slot, transform and material to draw this frame, or `None` when it has shrunk
    /// away or cannot face `eye`.
    fn transform(&self, eye: Vec3) -> Option<(Slot, Affine3A, u32)> {
        match self.shape {
            Shape::Flash {
                roll,
                size,
                material,
            } => {
                let remaining = if self.lifetime.is_zero() {
                    0.0
                } else {
                    (1.0 - self.age.as_secs_f32() / self.lifetime.as_secs_f32()).clamp(0.0, 1.0)
                };
                let scale = size * remaining;
                let facing = (eye - self.at).try_normalize()?;
                if scale <= 0.0 {
                    return None;
                }
                let (x, y) = rolled_axes(facing, roll);
                let transform = Affine3A::from_cols(
                    (x * scale).into(),
                    (y * scale).into(),
                    facing.into(),
                    self.at.into(),
                );
                Some((Slot::Flash, transform, material))
            }
            Shape::Mark {
                normal,
                x,
                y,
                size,
                material,
                fade,
            } => {
                let fade_from = self.lifetime.saturating_sub(fade);
                let remaining = if self.age <= fade_from {
                    1.0
                } else {
                    let span = self.lifetime.saturating_sub(fade_from).as_secs_f32();
                    let into_fade = self.age.saturating_sub(fade_from).as_secs_f32();
                    (1.0 - into_fade / span).clamp(0.0, 1.0)
                };
                let scale = size * remaining;
                if scale <= 0.0 {
                    return None;
                }
                let transform = Affine3A::from_cols(
                    (x * scale).into(),
                    (y * scale).into(),
                    normal.into(),
                    (self.at + normal * MARK_OFFSET).into(),
                );
                Some((Slot::Mark, transform, material))
            }
        }
    }
}

/// Whether a flash or mark of this size and lifetime would ever draw; one that would not
/// must not push a visible effect out at the cap.
fn can_draw(size: f32, lifetime: Duration) -> bool {
    size.is_finite() && size > 0.0 && !lifetime.is_zero()
}

/// Unit axes `(x, y)` in the plane facing `normal` with `x × y = normal`, turned by `roll`.
fn rolled_axes(normal: Vec3, roll: f32) -> (Vec3, Vec3) {
    let x = normal.any_orthonormal_vector();
    let y = normal.cross(x);
    let (sin, cos) = roll.sin_cos();
    (x * cos + y * sin, y * cos - x * sin)
}

/// A four-point star in the XY plane, tips at radius 0.5 on the axes and notches at 0.2,
/// counter-clockwise seen from +Z.
fn star_mesh() -> WorldMesh {
    let notch = 0.2 * std::f32::consts::FRAC_1_SQRT_2;
    WorldMesh::new(
        vec![
            [0.5, 0.0, 0.0],
            [notch, notch, 0.0],
            [0.0, 0.5, 0.0],
            [-notch, notch, 0.0],
            [-0.5, 0.0, 0.0],
            [-notch, -notch, 0.0],
            [0.0, -0.5, 0.0],
            [notch, -notch, 0.0],
        ],
        vec![[0.0, 0.0, 1.0]; 8],
        vec![1.0; 8],
        vec![[1.0; 3]; 8],
        vec![1.0; 8],
        vec![0; 8],
        vec![
            7, 0, 1, 1, 2, 3, 3, 4, 5, 5, 6, 7, // the four tips
            1, 3, 5, 1, 5, 7, // the square between the notches
        ],
    )
    .expect("the star's channels are all eight vertices long and its indices are in range")
}

/// A unit square in the XY plane centred on the origin, counter-clockwise seen from +Z.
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
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, secs(100)));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, lasting_mark());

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

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A mark that lives long enough that no cap test ever ages it out.
    fn lasting_mark() -> MarkStyle {
        mark_style(0.2, secs(100), ms(500))
    }

    fn assert_near_f(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < EPS,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_flash_shrinks_linearly_and_expires() {
        let mut rig = Rig::new();
        let at = Vec3::new(3.0, 1.0, 2.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let full = rig.frame(EYE);

        assert_eq!(full.len(), 1, "drawn without being placed");
        assert_near(translation(&full[0]), at);
        assert_near_f(x_axis(&full[0]).length(), 0.4, "full size x");
        assert_near_f(y_axis(&full[0]).length(), 0.4, "full size y");
        assert_eq!(full[0].material, 3);
        rig.effects.advance(ms(25));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert_near(translation(&half[0]), at);
        assert_near_f(x_axis(&half[0]).length(), 0.2, "half size x");
        assert_near_f(y_axis(&half[0]).length(), 0.2, "half size y");
        assert_eq!(rig.effects.live(), 1);
        rig.effects.advance(ms(25));
        assert!(rig.frame(EYE).is_empty(), "gone at its whole lifetime");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_flash_faces_the_eye() {
        let mut rig = Rig::new();
        let at = Vec3::new(3.0, 1.0, 2.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
        assert_near(z.normalize(), (EYE - at).normalize());
        assert!(x.cross(y).dot(EYE - at) > 0.0, "front face toward the eye");
        assert!(x.dot(y).abs() < EPS, "X and Y are perpendicular");
        assert!(x.dot(z).abs() < EPS, "X lies in the facing plane");
        assert!(y.dot(z).abs() < EPS, "Y lies in the facing plane");
        let other_eye = Vec3::new(-4.0, 8.0, -5.0);
        let turned = rig.frame(other_eye);
        assert_eq!(turned.len(), 1, "a flash draws every frame");
        assert_near(z_axis(&turned[0]).normalize(), (other_eye - at).normalize());
        assert!(
            x_axis(&turned[0])
                .cross(y_axis(&turned[0]))
                .dot(other_eye - at)
                > 0.0,
            "front face toward the other eye"
        );
    }

    #[test]
    fn a_flash_roll_turns_it_in_its_facing_plane() {
        let mut rig = Rig::new();
        let at = Vec3::new(3.0, 1.0, 2.0);
        rig.effects.flash(at, 0.0, flash_style(0.4, ms(50)));
        rig.effects
            .flash(at, std::f32::consts::FRAC_PI_2, flash_style(0.4, ms(50)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 2);
        assert_near(x_axis(&drawn[1]).normalize(), y_axis(&drawn[0]).normalize());
        assert_near(z_axis(&drawn[1]).normalize(), z_axis(&drawn[0]).normalize());
    }

    #[test]
    fn a_flash_and_a_mark_far_past_their_lifetime_are_gone() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::ZERO, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(Vec3::ZERO, Vec3::Y, 0.0, lasting_mark());
        assert_eq!(rig.effects.live(), 2);

        rig.effects.advance(secs(1000));

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
    }

    #[test]
    fn a_mark_lies_along_its_normal_offset_by_the_mark_offset() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        let normal = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        rig.effects
            .mark(at, normal, 0.0, mark_style(0.2, secs(10), secs(1)));

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 1);
        let (x, y, z) = (x_axis(&drawn[0]), y_axis(&drawn[0]), z_axis(&drawn[0]));
        assert_eq!(MARK_OFFSET, 0.01);
        assert_near(translation(&drawn[0]), at + normal * MARK_OFFSET);
        assert_near(z.normalize(), normal);
        assert_near_f(x.length(), 0.2, "x spans the size");
        assert_near_f(y.length(), 0.2, "y spans the size");
        assert!(x.dot(y).abs() < EPS, "X and Y are perpendicular");
        assert!(x.dot(normal).abs() < EPS, "X lies in the surface");
        assert!(y.dot(normal).abs() < EPS, "Y lies in the surface");
        assert!(x.cross(y).dot(normal) > 0.0, "front face along the normal");
        assert_eq!(drawn[0].material, 5);
        let far_eye = Vec3::new(-40.0, 9.0, 77.0);
        let again = rig.frame(far_eye);
        assert_eq!(again.len(), 1);
        assert_near(translation(&again[0]), translation(&drawn[0]));
        assert_near(z_axis(&again[0]).normalize(), normal);
    }

    #[test]
    fn a_mark_roll_turns_it_about_its_normal() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        let normal = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        rig.effects.mark(at, normal, 0.0, lasting_mark());
        rig.effects
            .mark(at, normal, std::f32::consts::FRAC_PI_2, lasting_mark());

        let drawn = rig.frame(EYE);

        assert_eq!(drawn.len(), 2);
        assert_near(x_axis(&drawn[1]).normalize(), y_axis(&drawn[0]).normalize());
        assert_near(translation(&drawn[1]), translation(&drawn[0]));
    }

    #[test]
    fn a_mark_holds_full_size_then_shrinks_out_in_its_fade() {
        let mut rig = Rig::new();
        let at = Vec3::new(1.0, 2.0, 3.0);
        rig.effects
            .mark(at, Vec3::Y, 0.0, mark_style(0.2, secs(10), secs(1)));
        assert_eq!(rig.frame(EYE).len(), 1, "drawn the frame it is spawned");

        rig.effects.advance(secs(9));
        let full = rig.frame(EYE);

        assert_eq!(full.len(), 1, "drawn without being placed");
        assert_near_f(x_axis(&full[0]).length(), 0.2, "full at 9 s");
        assert_near_f(y_axis(&full[0]).length(), 0.2, "full at 9 s");
        rig.effects.advance(ms(500));
        let half = rig.frame(EYE);
        assert_eq!(half.len(), 1);
        assert_near_f(x_axis(&half[0]).length(), 0.1, "half at 9.5 s");
        assert_near_f(y_axis(&half[0]).length(), 0.1, "half at 9.5 s");
        assert_near(translation(&half[0]), translation(&full[0]));
        assert_eq!(rig.effects.live(), 1);
        rig.effects.advance(ms(500));
        assert!(rig.frame(EYE).is_empty(), "gone at 10 s");
        assert_eq!(rig.effects.live(), 0);
    }

    #[test]
    fn a_full_cap_drops_the_oldest_fixed_lifetime_effect() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        for i in 0..32 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, lasting_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, lasting_mark());

        assert_eq!(rig.effects.live(), 32);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        let mut xs: Vec<i32> = drawn
            .iter()
            .map(|d| translation(d).x.round() as i32)
            .collect();
        xs.sort_unstable();
        let mut expected: Vec<i32> = (1..32).collect();
        expected.push(100);
        assert_eq!(xs, expected, "the first mark went, the new one is in");
    }

    #[test]
    fn a_full_cap_drops_a_flash_or_a_mark_by_age_across_kinds() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        rig.effects
            .flash(Vec3::X * -50.0, 0.0, flash_style(0.4, secs(100)));
        for i in 0..31 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, lasting_mark());
        }
        assert_eq!(rig.effects.live(), 32);

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, lasting_mark());

        assert_eq!(rig.effects.live(), 32);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32);
        assert!(
            drawn.iter().all(|d| translation(d).x > -1.0),
            "the oldest, a flash, was dropped"
        );
    }

    #[test]
    fn a_full_cap_never_evicts_a_streak_to_make_room() {
        let mut rig = Rig::new();
        rig.effects.set_quality(1);
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        for i in 0..31 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, lasting_mark());
        }

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, lasting_mark());

        assert_eq!(rig.effects.live(), 32);
        rig.effects
            .place_streak(streak, Vec3::new(0.0, 50.0, 0.0), Vec3::X);
        let drawn = rig.frame(EYE);
        assert_eq!(drawn.len(), 32, "the streak and 31 marks");
        assert!(
            drawn.iter().any(|d| (translation(d).y - 50.0).abs() < 0.5),
            "the streak is still there"
        );
        assert!(
            drawn.iter().all(|d| translation(d).x.round() as i32 != 0),
            "the oldest mark went"
        );
    }

    #[test]
    fn a_full_cap_of_streaks_refuses_a_mark_and_keeps_every_streak() {
        for n in [32usize, 40] {
            let mut rig = Rig::new();
            let handles: Vec<EffectHandle> = (0..n)
                .map(|_| rig.effects.begin_streak(style(2.0, 0.1)))
                .collect();
            rig.effects.set_quality(1);

            rig.effects.mark(Vec3::X, Vec3::Y, 0.0, lasting_mark());
            rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, secs(100)));

            assert_eq!(rig.effects.live(), n, "{n} streaks, nothing added");
            for handle in &handles {
                rig.effects
                    .place_streak(*handle, Vec3::new(0.0, 50.0, 0.0), Vec3::X);
            }
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), n, "every streak and nothing else");
            assert!(drawn.iter().all(|d| (translation(d).y - 50.0).abs() < 0.5));
        }
    }

    #[test]
    fn a_spawn_over_the_cap_evicts_oldest_until_under_then_stores() {
        let mut rig = Rig::new();
        for i in 0..40 {
            rig.effects
                .mark(Vec3::X * i as f32, Vec3::Y, 0.0, lasting_mark());
        }
        rig.effects.set_quality(1);
        assert_eq!(rig.effects.live(), 40, "lowering keeps what is live");

        rig.effects
            .mark(Vec3::X * 100.0, Vec3::Y, 0.0, lasting_mark());

        assert_eq!(rig.effects.live(), 32, "never above the cap");
        let drawn = rig.frame(EYE);
        let mut xs: Vec<i32> = drawn
            .iter()
            .map(|d| translation(d).x.round() as i32)
            .collect();
        xs.sort_unstable();
        let mut expected: Vec<i32> = (9..40).collect();
        expected.push(100);
        assert_eq!(xs, expected, "the nine oldest went");
    }

    #[test]
    fn quality_zero_refuses_flash_and_mark() {
        let mut rig = Rig::new();
        rig.effects.set_quality(0);

        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, ms(50)));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, lasting_mark());

        assert_eq!(rig.effects.live(), 0);
        assert!(rig.frame(EYE).is_empty());
        rig.effects.set_quality(1);
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, lasting_mark());
        assert_eq!(rig.effects.live(), 1, "spawning works once effects are on");
    }

    #[test]
    fn streak_flash_and_mark_take_the_first_three_reserved_mesh_ids_once() {
        let mut rig = Rig::new();
        let streak = rig.effects.begin_streak(style(2.0, 0.1));
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, secs(100)));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, lasting_mark());

        for _ in 0..3 {
            rig.effects.place_streak(streak, Vec3::X * 5.0, Vec3::X);
            assert_eq!(rig.frame(EYE).len(), 3);
            rig.effects.advance(ms(1));
        }

        assert_eq!(rig.backend.registered.len(), 3, "one upload each");
        assert_eq!(rig.meshes.live_len(), 3, "three distinct effect meshes");
        let range = moho_render_api::WorldMeshRange::new(WorldMeshId(EFFECT_MESH_IDS_FROM), 3)
            .expect("the reserved ids do not overflow");
        rig.meshes.remove_range(range);
        rig.meshes.flush(&mut rig.backend);
        assert_eq!(
            rig.meshes.live_len(),
            0,
            "the three ids are FROM, FROM+1 and FROM+2"
        );
    }

    #[test]
    fn the_flash_and_mark_meshes_are_a_four_point_star_and_a_unit_quad_wound_toward_plus_z() {
        let mut rig = Rig::new();
        rig.effects.flash(Vec3::X, 0.0, flash_style(0.4, secs(100)));
        rig.effects.mark(Vec3::X, Vec3::Y, 0.0, lasting_mark());

        rig.frame(EYE);

        assert_eq!(rig.backend.registered.len(), 2);
        let star = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 8)
            .expect("the star has eight vertices");
        let quad = rig
            .backend
            .registered
            .iter()
            .find(|(positions, _)| positions.len() == 4)
            .expect("the quad has four vertices");
        let inner = 0.2 * std::f32::consts::FRAC_1_SQRT_2;
        let expected_star = [
            [0.5, 0.0],
            [inner, inner],
            [0.0, 0.5],
            [-inner, inner],
            [-0.5, 0.0],
            [-inner, -inner],
            [0.0, -0.5],
            [inner, -inner],
        ];
        assert_eq!(star.0.len(), expected_star.len());
        for (actual, expected) in star.0.iter().zip(expected_star) {
            assert_near_f(actual[0], expected[0], "star x");
            assert_near_f(actual[1], expected[1], "star y");
            assert_eq!(actual[2], 0.0, "in the XY plane");
        }
        let mut corners: Vec<[i32; 2]> = quad
            .0
            .iter()
            .map(|p| [(p[0] * 2.0).round() as i32, (p[1] * 2.0).round() as i32])
            .collect();
        corners.sort_unstable();
        assert_eq!(corners, vec![[-1, -1], [-1, 1], [1, -1], [1, 1]]);
        assert!(quad.0.iter().all(|p| p[2] == 0.0 && p[0].abs() == 0.5));
        for (positions, indices) in [star, quad] {
            assert!(!indices.is_empty() && indices.len() % 3 == 0);
            assert!(indices.iter().all(|i| (*i as usize) < positions.len()));
        }
        let area = |(positions, indices): &(Vec<[f32; 3]>, Vec<u32>)| -> f32 {
            indices
                .chunks(3)
                .map(|triangle| {
                    let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[triangle[i] as usize]));
                    let doubled = (b - a).cross(c - a).z;
                    assert!(
                        doubled > 0.0,
                        "triangle {triangle:?} is counter-clockwise seen from +Z"
                    );
                    doubled / 2.0
                })
                .sum()
        };
        assert_near_f(area(quad), 1.0, "the quad covers the unit square");
        assert_near_f(
            area(star),
            8.0 * 0.5 * 0.5 * 0.2 * std::f32::consts::FRAC_1_SQRT_2,
            "the star's triangles cover exactly its outline",
        );
    }

    #[test]
    fn a_degenerate_lifetime_or_fade_draws_only_finite_instances_and_is_gone_after_an_advance() {
        type Spawn = Box<dyn Fn(&mut Effects)>;
        let cases: [(&str, Spawn); 3] = [
            (
                "zero-lifetime flash",
                Box::new(|e| e.flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO))),
            ),
            (
                "mark with zero fade",
                Box::new(|e| {
                    e.mark(
                        Vec3::X,
                        Vec3::Y,
                        0.0,
                        mark_style(0.2, secs(1), Duration::ZERO),
                    );
                }),
            ),
            (
                "mark with fade longer than lifetime",
                Box::new(|e| e.mark(Vec3::X, Vec3::Y, 0.0, mark_style(0.2, secs(1), secs(5)))),
            ),
        ];
        for (name, spawn) in cases {
            let mut rig = Rig::new();
            rig.effects.mark(Vec3::Z, Vec3::Y, 0.0, lasting_mark());
            spawn(&mut rig.effects);

            let drawn = rig.frame(EYE);

            assert!(!drawn.is_empty(), "{name}: the companion mark draws");
            assert!(
                drawn
                    .iter()
                    .all(|d| d.model.iter().flatten().all(|v| v.is_finite())),
                "{name}: finite instances only"
            );
            rig.effects.advance(secs(1));
            assert_eq!(
                rig.effects.live(),
                1,
                "{name}: gone, only the companion lives"
            );
        }
    }

    #[test]
    fn a_flash_at_or_beside_the_eye_draws_finite_instances_or_nothing() {
        let eye = Vec3::new(2.0, 3.0, 4.0);
        for at in [eye, eye + Vec3::splat(1e-9), eye + Vec3::X * 1e-5] {
            let mut rig = Rig::new();
            rig.effects.mark(Vec3::Z, Vec3::Y, 0.0, lasting_mark());
            rig.effects.flash(at, 0.5, flash_style(0.4, secs(100)));

            let drawn = rig.frame(eye);

            assert!(!drawn.is_empty(), "the companion mark draws");
            assert!(
                drawn
                    .iter()
                    .all(|d| d.model.iter().flatten().all(|v| v.is_finite())),
                "at {at}: finite instances only"
            );
        }
    }

    #[test]
    fn the_same_spawns_draw_the_same_instances() {
        let run = || {
            let mut rig = Rig::new();
            rig.effects
                .flash(Vec3::new(1.0, 2.0, 3.0), 0.7, flash_style(0.4, ms(50)));
            rig.effects.mark(
                Vec3::new(4.0, 5.0, 6.0),
                Vec3::new(0.0, 0.6, 0.8),
                1.3,
                mark_style(0.2, secs(10), secs(1)),
            );
            let mut frames = Vec::new();
            for dt in [0, 20, 20, 5_000] {
                rig.effects.advance(ms(dt));
                frames.push(
                    rig.frame(EYE)
                        .iter()
                        .map(|d| (d.model, d.material))
                        .collect::<Vec<_>>(),
                );
            }
            frames
        };

        let first = run();
        let second = run();

        assert_eq!(first, second);
        assert_eq!(first[0].len(), 2, "both draw");
        assert_eq!(first[3].len(), 1, "only the mark outlives the flash");
    }

    fn unit_normal() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            Just(Vec3::X),
            Just(Vec3::NEG_X),
            Just(Vec3::Y),
            Just(Vec3::NEG_Y),
            Just(Vec3::Z),
            Just(Vec3::NEG_Z),
            (0.0f32..std::f32::consts::TAU, -1.5f32..1.5).prop_map(|(yaw, pitch)| {
                Vec3::new(
                    pitch.cos() * yaw.cos(),
                    pitch.sin(),
                    pitch.cos() * yaw.sin(),
                )
            }),
        ]
    }

    proptest! {
        #[test]
        fn a_mark_basis_is_finite_for_any_normal(
            normal in unit_normal(),
            roll in -7.0f32..7.0,
            size in 0.01f32..2.0,
        ) {
            let mut rig = Rig::new();
            rig.effects.mark(
                Vec3::new(1.0, 2.0, 3.0),
                normal,
                roll,
                mark_style(size, secs(10), secs(1)),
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
            prop_assert!(z.length() > 0.0 && (z.normalize() - normal).length() < 1e-3);
            prop_assert!((translation(&drawn[0]) - (Vec3::new(1.0, 2.0, 3.0) + normal * MARK_OFFSET)).length() < 1e-3);
        }
    }

    #[test]
    fn a_spawn_that_could_never_draw_is_refused_and_evicts_nothing() {
        type Spawn = fn(&mut Effects);
        let cases: [(&str, Spawn); 8] = [
            ("zero-size mark", |e| {
                e.mark(Vec3::X, Vec3::Y, 0.0, mark_style(0.0, secs(100), ms(500)));
            }),
            ("negative-size mark", |e| {
                e.mark(Vec3::X, Vec3::Y, 0.0, mark_style(-0.2, secs(100), ms(500)));
            }),
            ("zero-lifetime mark", |e| {
                e.mark(
                    Vec3::X,
                    Vec3::Y,
                    0.0,
                    mark_style(0.2, Duration::ZERO, Duration::ZERO),
                );
            }),
            ("zero-size flash", |e| {
                e.flash(Vec3::X, 0.0, flash_style(0.0, secs(100)));
            }),
            ("negative-size flash", |e| {
                e.flash(Vec3::X, 0.0, flash_style(-0.4, secs(100)));
            }),
            ("zero-lifetime flash", |e| {
                e.flash(Vec3::X, 0.0, flash_style(0.4, Duration::ZERO));
            }),
            ("zero-lifetime mark with a fade", |e| {
                e.mark(
                    Vec3::X,
                    Vec3::Y,
                    0.0,
                    mark_style(0.2, Duration::ZERO, secs(1)),
                );
            }),
            ("negative-size mark, zero fade", |e| {
                e.mark(
                    Vec3::X,
                    Vec3::Y,
                    0.0,
                    mark_style(-1.0, secs(100), Duration::ZERO),
                );
            }),
        ];
        for (name, spawn) in cases {
            let mut rig = Rig::new();
            rig.effects.set_quality(1);
            for i in 0..32 {
                rig.effects
                    .mark(Vec3::X * i as f32, Vec3::Y, 0.0, lasting_mark());
            }

            spawn(&mut rig.effects);

            assert_eq!(rig.effects.live(), 32, "{name}: nothing was evicted");
            let drawn = rig.frame(EYE);
            assert_eq!(drawn.len(), 32, "{name}: every mark still draws");
            assert!(
                drawn.iter().any(|d| translation(d).x.abs() < 0.5),
                "{name}: the oldest mark still draws"
            );
        }
    }
}
