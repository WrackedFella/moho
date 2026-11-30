use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, NarrowPhase, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle,
};

/// Stable, engine-issued name of a loose object.
///
/// Issued in increasing order from zero and never reused, so the same call sequence issues the
/// same ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LooseId(u64);

impl LooseId {
    /// The issue number: how many ids the world had issued before this one.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// The collision shape of a loose object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LooseShape {
    /// A box centred on the body, `half_extents` m from the centre to each face.
    Box { half_extents: Vec3 },
    /// A capsule along the body's local Y: a cylinder of `half_height` capped by hemispheres.
    Capsule { half_height: f32, radius: f32 },
    /// A cylinder along the body's local Y.
    Cylinder { half_height: f32, radius: f32 },
}

impl LooseShape {
    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
        }
    }

    fn collider(self) -> ColliderBuilder {
        match self {
            Self::Box { half_extents } => {
                ColliderBuilder::cuboid(half_extents.x, half_extents.y, half_extents.z)
            }
            Self::Capsule {
                half_height,
                radius,
            } => ColliderBuilder::capsule_y(half_height, radius),
            Self::Cylinder {
                half_height,
                radius,
            } => ColliderBuilder::cylinder(half_height, radius),
        }
    }
}

/// A contact point deeper than this, m, means the body is being pushed out of an overlap, and
/// braking it would freeze that overlap.
const DEEP_CONTACT: f32 = 0.005;

/// What the world keeps of a loose object besides its body.
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    /// The radius a shape rolls on about its local Y; `None` for a box, which does not roll.
    pub(super) roll_radius: Option<f32>,
}

/// Move `value` toward zero by `step`, stopping at zero.
fn toward_zero(value: f32, step: f32) -> f32 {
    value.signum() * (value.abs() - step).max(0.0)
}

/// Whether `body` touches a surface within the rest slope of level without being pushed out of
/// an overlap. `cos_limit` is the cosine of the rest slope.
fn on_near_flat_ground(
    narrow_phase: &NarrowPhase,
    body: &RigidBody,
    up: Vec3,
    cos_limit: f32,
) -> bool {
    let mut grounded = false;
    for &collider in body.colliders() {
        for pair in narrow_phase.contact_pairs_with(collider) {
            let into_body = if pair.collider2 == collider {
                1.0
            } else {
                -1.0
            };
            for manifold in pair.manifolds() {
                let normal = manifold.data.normal * into_body;
                for point in &manifold.points {
                    if point.dist < -DEEP_CONTACT {
                        return false;
                    }
                    grounded |= point.dist <= 0.0 && normal.dot(up) >= cos_limit;
                }
            }
        }
    }
    grounded
}

/// The rest slope of a world that never calls [`PhysicsWorld::set_rest_slope`]: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// Everything a game states when it drops a loose object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LooseSpawn {
    pub shape: LooseShape,
    /// Kilograms.
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub position: Vec3,
    pub rotation: Quat,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
}

impl LooseSpawn {
    /// A resting spawn at the origin with friction 0.5, no bounce and no damping.
    pub fn new(shape: LooseShape, mass: f32) -> Self {
        Self {
            shape,
            mass,
            friction: 0.5,
            restitution: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
        }
    }

    /// Panics on any field that would poison the simulation; see [`PhysicsWorld::spawn_loose`].
    fn assert_valid(&self) {
        assert!(
            self.mass.is_finite() && self.mass > 0.0,
            "mass must be positive and finite, got {}",
            self.mass
        );
        match self.shape {
            LooseShape::Box { half_extents } => assert!(
                half_extents.is_finite() && half_extents.min_element() > 0.0,
                "half extents must be positive and finite, got {half_extents}"
            ),
            LooseShape::Capsule {
                half_height,
                radius,
            }
            | LooseShape::Cylinder {
                half_height,
                radius,
            } => assert!(
                half_height.is_finite() && half_height > 0.0 && radius.is_finite() && radius > 0.0,
                "half height and radius must be positive and finite, got {half_height} and {radius}"
            ),
        }
        assert!(
            self.linear_velocity.is_finite() && self.angular_velocity.is_finite(),
            "velocity must be finite, got linear {} and angular {}",
            self.linear_velocity,
            self.angular_velocity
        );
        for (name, value) in [
            ("friction", self.friction),
            ("restitution", self.restitution),
            ("linear damping", self.linear_damping),
            ("angular damping", self.angular_damping),
        ] {
            assert!(
                value.is_finite() && value >= 0.0,
                "{name} must be non-negative and finite, got {value}"
            );
        }
        assert!(
            self.position.is_finite(),
            "position must be finite, got {}",
            self.position
        );
        assert!(
            self.rotation.is_finite() && self.rotation.is_normalized(),
            "rotation must be finite and normalized, got {}",
            self.rotation
        );
    }
}

/// A loose object as the game reads it back: plain data, no engine handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LooseState {
    pub position: Vec3,
    pub rotation: Quat,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
    pub asleep: bool,
}

/// The id names a loose object that was never spawned or was removed.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("unknown loose object")]
pub struct UnknownLoose;

impl PhysicsWorld {
    /// Drop a loose object into the world and return its id.
    ///
    /// The object advances inside [`PhysicsWorld::step`] under the world's gravity.
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, box half extent, or capsule or
    /// cylinder half height or radius that is not positive and finite, a friction, restitution
    /// or damping that is negative or not finite, a position or velocity that is not finite, or
    /// a rotation that is not finite or whose squared length is more than 2e-4 from 1 (glam's
    /// `Quat::is_normalized`).
    pub fn spawn_loose(&mut self, spawn: &LooseSpawn) -> LooseId {
        spawn.assert_valid();

        let body = RigidBodyBuilder::dynamic()
            .pose(Pose::from_parts(spawn.position, spawn.rotation))
            .linvel(spawn.linear_velocity)
            .angvel(spawn.angular_velocity)
            .linear_damping(spawn.linear_damping)
            .angular_damping(spawn.angular_damping)
            .build();
        let handle = self.rigid_body_set.insert(body);
        let collider = spawn
            .shape
            .collider()
            .mass(spawn.mass)
            .friction(spawn.friction)
            .restitution(spawn.restitution)
            .build();
        self.collider_set
            .insert_with_parent(collider, handle, &mut self.rigid_body_set);

        let id = LooseId(self.next_loose);
        self.next_loose += 1;
        self.loose.insert(
            id,
            Loose {
                body: handle,
                roll_radius: spawn.shape.roll_radius(),
            },
        );
        id
    }

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked to rest. 0 turns the brake off. Default 5°.
    ///
    /// # Panics
    /// If `slope` is not finite or not in `[0, π/2)`.
    pub fn set_rest_slope(&mut self, slope: f32) {
        assert!(
            slope.is_finite() && (0.0..std::f32::consts::FRAC_PI_2).contains(&slope),
            "rest slope must be finite and in [0, pi/2), got {slope}"
        );
        self.rest_slope = slope;
    }

    /// The steepest ground, radians from level, on which loose objects are braked to rest.
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// Brake the rolling of every awake capsule and cylinder that touches near-flat ground.
    ///
    /// Runs after the solver and changes velocities only. "Up" is against gravity. A body is
    /// braked when a contact point at or inside a surface has its normal within the rest slope
    /// of up, unless some contact point is deeper than [`DEEP_CONTACT`] (the solver is still
    /// pushing it out). The brake takes `g * tan(rest_slope) * dt` off the linear speed along
    /// `axis x up` and the matching `/ radius` off the spin about the axis; tipping and the
    /// velocity along up are left alone.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if gravity <= 0.0 || self.rest_slope <= 0.0 {
            return;
        }
        let up = -self.gravity / gravity;
        let cos_limit = self.rest_slope.cos();
        let step = gravity * self.rest_slope.tan() * dt;

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get_mut(loose.body) else {
                continue;
            };
            if body.is_sleeping() || !on_near_flat_ground(&self.narrow_phase, body, up, cos_limit) {
                continue;
            }

            let axis = *body.rotation() * Vec3::Y;
            let mut spin = body.angvel();
            let mut velocity = body.linvel();
            let about_axis = spin.dot(axis);
            spin += axis * (toward_zero(about_axis, step / radius) - about_axis);
            if let Some(rolling) = axis.cross(up).try_normalize() {
                let along = velocity.dot(rolling);
                velocity += rolling * (toward_zero(along, step) - along);
            }
            body.set_linvel(velocity, false);
            body.set_angvel(spin, false);
        }
    }

    /// The object's current state; `None` for an id never spawned or removed.
    pub fn loose(&self, id: LooseId) -> Option<LooseState> {
        let body = self.rigid_body_set.get(self.loose.get(&id)?.body)?;
        Some(LooseState {
            position: body.translation(),
            rotation: *body.rotation(),
            linear_velocity: body.linvel(),
            angular_velocity: body.angvel(),
            asleep: body.is_sleeping(),
        })
    }

    /// Remove the object's body and collider.
    ///
    /// # Errors
    /// [`UnknownLoose`] if `id` was never spawned or was already removed.
    pub fn remove_loose(&mut self, id: LooseId) -> Result<(), UnknownLoose> {
        let handle = self.loose.remove(&id).ok_or(UnknownLoose)?.body;
        self.rigid_body_set.remove(
            handle,
            &mut self.island_manager,
            &mut self.collider_set,
            &mut self.impulse_joint_set,
            &mut self.multibody_joint_set,
            &mut self.soft_body_set,
            true,
        );
        Ok(())
    }

    /// How many loose objects are alive.
    pub fn loose_count(&self) -> usize {
        self.loose.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::test_support::{floor_mesh, slab_mesh, TEST_TAG};
    use crate::world::RayQuery;
    use moho_render_api::{WorldMesh, WorldMeshId};
    use proptest::prelude::*;

    const DT: f32 = 1.0 / 60.0;

    fn world_with_floor(floor: &WorldMesh) -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), floor, TEST_TAG);
        world
    }

    fn run(world: &mut PhysicsWorld, ticks: u32) {
        for _ in 0..ticks {
            world.step(DT);
        }
    }

    fn read(world: &PhysicsWorld, id: LooseId) -> LooseState {
        world.loose(id).expect("the object is alive")
    }

    fn cuboid(half_extents: Vec3) -> LooseShape {
        LooseShape::Box { half_extents }
    }

    fn cube(half: f32) -> LooseShape {
        cuboid(Vec3::splat(half))
    }

    const FLAT_BOX: Vec3 = Vec3::new(0.1, 0.05, 0.07);

    fn flat_box_spawn() -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, 2.0, 0.0),
            linear_velocity: Vec3::new(1.5, 0.0, 0.0),
            ..LooseSpawn::new(cuboid(FLAT_BOX), 0.2)
        }
    }

    fn tumbling_spawn(angular: Vec3, horizontal: Vec3, down: f32) -> LooseSpawn {
        LooseSpawn {
            linear_velocity: horizontal - Vec3::Y * down,
            angular_velocity: angular,
            ..flat_box_spawn()
        }
    }

    fn angle_from_vertical_degrees(axis: Vec3) -> f32 {
        axis.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees()
    }

    /// Whether some local axis is within 0.5 degrees of vertical and the centre sits that
    /// axis's half-extent (within 1 mm) above the floor at y = 0.
    fn rests_on_a_face(state: &LooseState) -> Result<(), String> {
        let faces = [
            (Vec3::X, FLAT_BOX.x),
            (Vec3::Y, FLAT_BOX.y),
            (Vec3::Z, FLAT_BOX.z),
        ];
        for (local, half) in faces {
            let axis = state.rotation * local;
            let tilt = angle_from_vertical_degrees(axis).min(angle_from_vertical_degrees(-axis));
            if tilt <= 0.5 {
                return if (state.position.y - half).abs() <= 0.001 {
                    Ok(())
                } else {
                    Err(format!(
                        "y {} is not {half} above the floor",
                        state.position.y
                    ))
                };
            }
        }
        Err(format!(
            "no local axis is vertical, rotation {:?}",
            state.rotation
        ))
    }

    fn bits(state: &LooseState) -> [u32; 13] {
        let [px, py, pz] = state.position.to_array();
        let [rx, ry, rz, rw] = state.rotation.to_array();
        let [lx, ly, lz] = state.linear_velocity.to_array();
        let [ax, ay, az] = state.angular_velocity.to_array();
        [px, py, pz, rx, ry, rz, rw, lx, ly, lz, ax, ay, az].map(f32::to_bits)
    }

    #[test]
    fn a_dropped_box_comes_to_rest_flat_and_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&flat_box_spawn());

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(
            (state.position.y - 0.05).abs() <= 0.001,
            "the box rests on its half-height, y={}",
            state.position.y
        );
        let tilt = angle_from_vertical_degrees(state.rotation * Vec3::Y);
        assert!(
            tilt <= 0.5,
            "local up is within 0.5 degrees of world up, tilt={tilt}"
        );
        assert!(state.asleep, "the box sleeps after 5 s");
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 16,
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x776),
            ..ProptestConfig::default()
        })]

        #[test]
        fn a_tumbling_box_rests_on_a_face(
            angular in (-20.0f32..20.0, -20.0f32..20.0, -20.0f32..20.0),
            horizontal in (-5.0f32..5.0, -5.0f32..5.0),
            down in 0.0f32..30.0,
        ) {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let spawn = tumbling_spawn(
                Vec3::new(angular.0, angular.1, angular.2),
                Vec3::new(horizontal.0, 0.0, horizontal.1),
                down,
            );
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = world
                .loose(id)
                .ok_or_else(|| TestCaseError::fail("the spawned box reads back"))?;
            prop_assert!(state.asleep, "asleep after 5 s, state {state:?}");
            if let Err(why) = rests_on_a_face(&state) {
                prop_assert!(false, "{why}, state {state:?}");
            }
        }
    }

    /// Drops a 5 cm cube on `floor` in each row and checks it ends resting on top, asleep.
    fn assert_fast_small_box_rests_on(floor: &WorldMesh) {
        const HALF: f32 = 0.025;
        let rows = [(20.0, 0.0), (2.0, 30.0), (2.0, 100.0)];

        for (height, speed) in rows {
            let mut world = world_with_floor(floor);
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, height, 0.0),
                linear_velocity: Vec3::new(0.0, -speed, 0.0),
                ..LooseSpawn::new(cube(HALF), 0.1)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let y = state.position.y;
            assert!(
                y >= HALF - 0.001,
                "{height} m at {speed} m/s: box ended below the floor, y={y}"
            );
            assert!(
                y <= HALF + 0.001,
                "{height} m at {speed} m/s: box never came down to the floor, y={y}"
            );
            assert!(
                state.asleep,
                "{height} m at {speed} m/s: box is not asleep, state {state:?}"
            );
        }
    }

    #[test]
    fn a_fast_small_box_stays_above_a_thin_slab() {
        assert_fast_small_box_rests_on(&slab_mesh(0.0, 0.05));
    }

    #[test]
    fn a_fast_small_box_stays_above_a_one_sided_quad() {
        assert_fast_small_box_rests_on(&floor_mesh(0.0));
    }

    #[test]
    fn rays_pass_through_a_loose_box() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2, 0.0),
            ..LooseSpawn::new(cube(0.2), 1.0)
        });
        run(&mut world, 60);
        let y = read(&world, id).position.y;
        assert!(
            (y - 0.2).abs() <= 0.001,
            "the box rests on the floor, y={y}"
        );

        let hit = world
            .cast_ray(&RayQuery {
                origin: Vec3::new(0.0, 3.0, 0.0),
                direction: Vec3::NEG_Y,
                max_distance: 10.0,
                ignore: None,
            })
            .expect("the floor is in range");

        assert_eq!(hit.tag, TEST_TAG);
        assert!(
            hit.point.y.abs() <= 0.001,
            "hit the floor, not the box: {hit:?}"
        );
        assert!((hit.distance - 3.0).abs() <= 0.001, "{hit:?}");
    }

    #[test]
    fn the_same_drop_twice_ends_bit_equal() {
        let spawn = tumbling_spawn(Vec3::new(7.0, -3.0, 11.0), Vec3::new(2.0, 0.0, -1.5), 4.0);
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_id = first.spawn_loose(&spawn);
        let second_id = second.spawn_loose(&spawn);

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            let (a, b) = (read(&first, first_id), read(&second, second_id));
            assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
            assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
        }
        assert!(read(&first, first_id).position.y < 1.0, "the box fell");
    }

    #[test]
    fn an_unknown_id_reads_nothing() {
        let spawn = flat_box_spawn();
        let mut larger = PhysicsWorld::new();
        let mut smaller = PhysicsWorld::new();
        larger.spawn_loose(&spawn);
        larger.spawn_loose(&spawn);
        let foreign = larger.spawn_loose(&spawn);
        let own = smaller.spawn_loose(&spawn);
        assert!(smaller.loose(own).is_some(), "a live id reads a pose");

        let from_larger_world = smaller.loose(foreign);
        smaller.remove_loose(own).expect("the object is alive");
        let after_removal = smaller.loose(own);

        assert_eq!(from_larger_world, None);
        assert_eq!(after_removal, None);
    }

    #[test]
    fn removing_a_loose_box_frees_its_body_and_collider() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let (bodies, colliders) = (world.rigid_body_set.len(), world.collider_set.len());
        let id = world.spawn_loose(&flat_box_spawn());
        let other = world.spawn_loose(&flat_box_spawn());
        assert_eq!(world.rigid_body_set.len(), bodies + 2);
        assert_eq!(world.collider_set.len(), colliders + 2);

        let first_removal = world.remove_loose(id);
        let second_removal = world.remove_loose(id);
        world
            .remove_loose(other)
            .expect("the other object is alive");

        assert_eq!(first_removal, Ok(()));
        assert_eq!(second_removal, Err(UnknownLoose));
        assert_eq!(world.rigid_body_set.len(), bodies);
        assert_eq!(world.collider_set.len(), colliders);
    }

    proptest! {
        #[test]
        fn loose_ids_are_issued_in_order_and_never_reused(
            ops in proptest::collection::vec((any::<bool>(), 0usize..8), 0..30)
        ) {
            let mut world = PhysicsWorld::new();
            let mut live: Vec<LooseId> = Vec::new();
            let mut removed: Vec<LooseId> = Vec::new();
            let mut last_issued: Option<LooseId> = None;

            for (spawn, pick) in ops {
                if spawn || live.is_empty() {
                    let id = world.spawn_loose(&flat_box_spawn());
                    prop_assert!(last_issued.is_none_or(|last| id > last), "{id:?} follows {last_issued:?}");
                    prop_assert_eq!(id.get(), (live.len() + removed.len()) as u64);
                    last_issued = Some(id);
                    live.push(id);
                } else {
                    let id = live.remove(pick % live.len());
                    prop_assert_eq!(world.remove_loose(id), Ok(()));
                    removed.push(id);
                }
            }

            prop_assert_eq!(world.loose_count(), live.len());
            for id in &live {
                prop_assert!(world.loose(*id).is_some(), "{id:?} is alive");
            }
            for id in &removed {
                prop_assert!(world.loose(*id).is_none(), "{id:?} was removed");
            }
        }
    }

    #[test]
    fn a_spawn_reads_back_as_given_before_any_step() {
        // Half extents in the body frame: a capsule reaches half height plus radius along Y,
        // a cylinder only half height.
        let shapes = [
            ("box", cuboid(Vec3::new(0.1, 0.2, 0.3)), [0.1, 0.2, 0.3]),
            ("capsule", CAPSULE, [0.04, 0.14, 0.04]),
            ("cylinder", CYLINDER, [0.05, 0.08, 0.05]),
        ];

        for (name, shape, local_half_extents) in shapes {
            let mut world = PhysicsWorld::new();
            let spawn = LooseSpawn {
                friction: 0.3,
                restitution: 0.2,
                linear_damping: 0.1,
                angular_damping: 0.4,
                position: Vec3::new(1.0, 2.0, 3.0),
                rotation: Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
                linear_velocity: Vec3::new(0.5, -1.0, 2.0),
                angular_velocity: Vec3::new(0.1, 0.2, 0.3),
                ..LooseSpawn::new(shape, 3.5)
            };

            let id = world.spawn_loose(&spawn);

            let state = read(&world, id);
            assert!(
                state.position.abs_diff_eq(spawn.position, 1e-6),
                "{name}: {state:?}"
            );
            assert!(
                state.rotation.abs_diff_eq(spawn.rotation, 1e-6),
                "{name}: {state:?}"
            );
            assert!(
                state
                    .linear_velocity
                    .abs_diff_eq(spawn.linear_velocity, 1e-6),
                "{name}: {state:?}"
            );
            assert!(
                state
                    .angular_velocity
                    .abs_diff_eq(spawn.angular_velocity, 1e-6),
                "{name}: {state:?}"
            );
            assert!(!state.asleep, "{name}: a fresh object is awake");
            let masses: Vec<f32> = world
                .rigid_body_set
                .iter()
                .map(|(_, body)| body.mass())
                .collect();
            assert_eq!(masses.len(), 1, "{name}: one body in a fresh world");
            assert!(
                (masses[0] - 3.5).abs() <= 1e-4,
                "{name}: the body weighs the stated mass, mass={}",
                masses[0]
            );
            let colliders: Vec<_> = world.collider_set.iter().collect();
            assert_eq!(colliders.len(), 1, "{name}: one collider in a fresh world");
            let half_extents = colliders[0].1.shape().compute_local_aabb().half_extents();
            assert!(
                half_extents.abs_diff_eq(Vec3::from_array(local_half_extents), 1e-4),
                "{name}: the collider reaches {half_extents} from its centre"
            );
        }
    }

    #[test]
    fn loose_boxes_fall_under_the_worlds_gravity() {
        let mut world = PhysicsWorld::new();
        world.set_gravity(9.0);
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 10.0, 0.0),
            ..LooseSpawn::new(cube(0.1), 1.0)
        });

        run(&mut world, 60);

        let y = read(&world, id).position.y;
        assert!(
            (5.2..5.7).contains(&y),
            "a box falls about 4.5 m in 1 s at 9, y={y}"
        );
    }

    /// Height above the resting centre `rest` that the object climbs to after first touching
    /// down, over 3 s.
    fn peak_rebound(world: &mut PhysicsWorld, id: LooseId, rest: f32) -> f32 {
        let mut landed = false;
        let mut peak = 0.0f32;
        for _ in 0..180 {
            world.step(DT);
            let y = read(world, id).position.y;
            landed |= y <= rest + 0.01;
            if landed {
                peak = peak.max(y - rest);
            }
        }
        peak
    }

    #[test]
    fn higher_restitution_bounces_higher() {
        let rebound = |restitution: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                restitution,
                position: Vec3::new(0.0, 2.0, 0.0),
                ..LooseSpawn::new(cube(0.05), 0.2)
            });
            peak_rebound(&mut world, id, 0.05)
        };

        let dead = rebound(0.0);
        let lively = rebound(1.0);

        assert!(dead < 0.05, "a dead box stays down, rebound={dead}");
        assert!(
            lively > dead + 0.2,
            "dead rebound {dead}, lively rebound {lively}"
        );
    }

    #[test]
    fn lower_friction_slides_farther() {
        let slide = |friction: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                friction,
                position: Vec3::new(-5.0, 0.06, 0.0),
                linear_velocity: Vec3::new(4.0, 0.0, 0.0),
                ..LooseSpawn::new(cube(0.05), 0.2)
            });
            run(&mut world, 300);
            read(&world, id).position.x + 5.0
        };

        let grippy = slide(0.9);
        let slick = slide(0.1);

        assert!(
            slick > grippy + 0.3,
            "grippy slid {grippy}, slick slid {slick}"
        );
    }

    fn drifting_world() -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        world.set_gravity(0.0);
        world
    }

    #[test]
    fn linear_damping_slows_a_box_in_the_air() {
        let speed_after_a_second = |linear_damping: f32| {
            let mut world = drifting_world();
            let id = world.spawn_loose(&LooseSpawn {
                linear_damping,
                linear_velocity: Vec3::new(10.0, 0.0, 0.0),
                ..LooseSpawn::new(cube(0.1), 1.0)
            });
            run(&mut world, 60);
            read(&world, id).linear_velocity.length()
        };

        let free = speed_after_a_second(0.0);
        let damped = speed_after_a_second(2.0);

        assert!(free > 9.9, "an undamped box keeps its speed, speed={free}");
        assert!(damped < free - 5.0, "free {free}, damped {damped}");
    }

    #[test]
    fn angular_damping_slows_a_spinning_box() {
        let spin_after_a_second = |angular_damping: f32| {
            let mut world = drifting_world();
            let id = world.spawn_loose(&LooseSpawn {
                angular_damping,
                angular_velocity: Vec3::new(0.0, 5.0, 0.0),
                ..LooseSpawn::new(cube(0.1), 1.0)
            });
            run(&mut world, 60);
            read(&world, id).angular_velocity.length()
        };

        let free = spin_after_a_second(0.0);
        let damped = spin_after_a_second(2.0);

        assert!(free > 4.9, "an undamped box keeps its spin, spin={free}");
        assert!(damped < free - 2.5, "free {free}, damped {damped}");
    }

    fn valid_spawn() -> LooseSpawn {
        LooseSpawn::new(cube(0.1), 1.0)
    }

    /// The panic message of spawning `spawn` into a fresh world; `None` if it did not panic.
    fn spawn_panic_message(spawn: &LooseSpawn) -> Option<String> {
        let mut world = PhysicsWorld::new();
        let payload =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.spawn_loose(spawn)))
                .err()?;
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Some(message)
    }

    /// Every row must panic with a message containing `expected`.
    fn assert_rows_rejected(rows: &[(String, LooseSpawn)], expected: &str) {
        for (name, spawn) in rows {
            match spawn_panic_message(spawn) {
                None => panic!("{name}: the spawn was accepted"),
                Some(message) => assert!(
                    message.contains(expected),
                    "{name}: panic message {message:?} lacks {expected:?}"
                ),
            }
        }
    }

    const BAD_POSITIVE: [(&str, f32); 4] = [
        ("zero", 0.0),
        ("negative", -0.1),
        ("NaN", f32::NAN),
        ("infinite", f32::INFINITY),
    ];

    const BAD_NON_NEGATIVE: [(&str, f32); 3] = [
        ("negative", -0.1),
        ("NaN", f32::NAN),
        ("infinite", f32::INFINITY),
    ];

    const NON_FINITE: [(&str, f32); 3] = [
        ("NaN", f32::NAN),
        ("+inf", f32::INFINITY),
        ("-inf", f32::NEG_INFINITY),
    ];

    const AXES: [(&str, usize); 3] = [("x", 0), ("y", 1), ("z", 2)];

    fn with_component(base: Vec3, axis: usize, value: f32) -> Vec3 {
        let mut parts = base.to_array();
        parts[axis] = value;
        Vec3::from_array(parts)
    }

    #[test]
    fn spawn_rejects_a_bad_mass() {
        let rows: Vec<_> = BAD_POSITIVE
            .iter()
            .map(|&(name, mass)| (format!("{name} mass"), LooseSpawn::new(cube(0.1), mass)))
            .collect();

        assert_rows_rejected(&rows, "mass must be positive and finite");
    }

    #[test]
    fn spawn_rejects_a_bad_half_extent() {
        let mut rows = Vec::new();
        for (axis_name, axis) in AXES {
            for (name, value) in BAD_POSITIVE {
                let half = with_component(Vec3::splat(0.1), axis, value);
                rows.push((
                    format!("{name} half extent on {axis_name}"),
                    LooseSpawn::new(cuboid(half), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half extents must be positive and finite");
    }

    #[test]
    fn spawn_rejects_a_non_finite_velocity() {
        let mut rows = Vec::new();
        for (axis_name, axis) in AXES {
            for (name, value) in NON_FINITE {
                let bad = with_component(Vec3::ZERO, axis, value);
                rows.push((
                    format!("{name} linear velocity on {axis_name}"),
                    LooseSpawn {
                        linear_velocity: bad,
                        ..valid_spawn()
                    },
                ));
                rows.push((
                    format!("{name} angular velocity on {axis_name}"),
                    LooseSpawn {
                        angular_velocity: bad,
                        ..valid_spawn()
                    },
                ));
            }
        }

        assert_rows_rejected(&rows, "velocity must be finite");
    }

    #[test]
    fn spawn_rejects_a_bad_material_or_damping() {
        type Setter = fn(&mut LooseSpawn, f32);
        let fields: [(&str, &str, Setter); 4] = [
            (
                "friction",
                "friction must be non-negative and finite",
                |s, v| {
                    s.friction = v;
                },
            ),
            (
                "restitution",
                "restitution must be non-negative and finite",
                |s, v| s.restitution = v,
            ),
            (
                "linear damping",
                "damping must be non-negative and finite",
                |s, v| s.linear_damping = v,
            ),
            (
                "angular damping",
                "damping must be non-negative and finite",
                |s, v| s.angular_damping = v,
            ),
        ];

        for (field, expected, set) in fields {
            let rows: Vec<_> = BAD_NON_NEGATIVE
                .iter()
                .map(|&(name, value)| {
                    let mut spawn = valid_spawn();
                    set(&mut spawn, value);
                    (format!("{name} {field}"), spawn)
                })
                .collect();

            assert_rows_rejected(&rows, expected);
        }
    }

    #[test]
    fn spawn_rejects_a_non_finite_pose() {
        let mut position_rows = Vec::new();
        let mut rotation_rows = Vec::new();
        for (axis_name, axis) in AXES {
            for (name, value) in NON_FINITE {
                position_rows.push((
                    format!("{name} position on {axis_name}"),
                    LooseSpawn {
                        position: with_component(Vec3::ZERO, axis, value),
                        ..valid_spawn()
                    },
                ));
            }
        }
        for component in 0..4 {
            for (name, value) in NON_FINITE {
                let mut parts = Quat::IDENTITY.to_array();
                parts[component] = value;
                rotation_rows.push((
                    format!("{name} rotation component {component}"),
                    LooseSpawn {
                        rotation: Quat::from_array(parts),
                        ..valid_spawn()
                    },
                ));
            }
        }

        assert_rows_rejected(&position_rows, "position must be finite");
        assert_rows_rejected(&rotation_rows, "rotation must be finite");
    }

    #[test]
    fn spawn_rejects_a_non_unit_rotation() {
        let rows: Vec<_> = [
            ("zero quaternion", Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)),
            ("length-2 quaternion", Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)),
        ]
        .into_iter()
        .map(|(name, rotation)| {
            (
                name.to_owned(),
                LooseSpawn {
                    rotation,
                    ..valid_spawn()
                },
            )
        })
        .collect();

        assert_rows_rejected(&rows, "rotation must be finite and normalized");
    }

    #[test]
    fn spawn_accepts_a_normalised_non_identity_rotation() {
        let mut world = PhysicsWorld::new();
        let rotation = Quat::from_rotation_y(0.7);
        let spawn = LooseSpawn {
            rotation,
            ..valid_spawn()
        };

        let message = spawn_panic_message(&spawn);
        let id = world.spawn_loose(&spawn);

        assert_eq!(message, None, "a unit rotation is valid");
        let state = read(&world, id);
        assert!(
            state.rotation.abs_diff_eq(rotation, 1e-6),
            "{:?}",
            state.rotation
        );
    }

    #[test]
    fn removing_a_box_wakes_the_box_resting_on_it() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let bottom = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2, 0.0),
            ..LooseSpawn::new(cube(0.2), 1.0)
        });
        let top = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.5, 0.0),
            ..LooseSpawn::new(cube(0.1), 1.0)
        });
        let mut ticks = 0;
        while ticks < 300 && !(read(&world, bottom).asleep && read(&world, top).asleep) {
            world.step(DT);
            ticks += 1;
        }
        assert!(
            read(&world, bottom).asleep && read(&world, top).asleep,
            "both boxes sleep within 300 ticks"
        );

        world.remove_loose(bottom).expect("the bottom box is alive");
        run(&mut world, 60);

        let state = read(&world, top);
        assert!(
            (state.position.y - 0.1).abs() <= 0.005,
            "the top box falls to the floor, y={}",
            state.position.y
        );
    }

    #[test]
    fn spawn_accepts_zero_friction_restitution_and_damping() {
        let mut world = PhysicsWorld::new();
        let spawn = LooseSpawn {
            friction: 0.0,
            restitution: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            position: Vec3::new(1.0, 2.0, 3.0),
            ..valid_spawn()
        };

        let message = spawn_panic_message(&spawn);
        let id = world.spawn_loose(&spawn);

        assert_eq!(message, None, "zero material values are valid");
        let state = read(&world, id);
        assert!(
            state.position.abs_diff_eq(spawn.position, 1e-6),
            "{state:?}"
        );
    }

    use crate::world::test_support::slope_mesh;
    use std::f32::consts::{FRAC_PI_2, TAU};

    const CAPSULE: LooseShape = LooseShape::Capsule {
        half_height: 0.1,
        radius: 0.04,
    };
    const CYLINDER: LooseShape = LooseShape::Cylinder {
        half_height: 0.08,
        radius: 0.05,
    };
    const BOX: LooseShape = LooseShape::Box {
        half_extents: FLAT_BOX,
    };
    const ALL_SHAPES: [(&str, LooseShape); 3] =
        [("box", BOX), ("capsule", CAPSULE), ("cylinder", CYLINDER)];

    /// A small deterministic generator, so the random drops are the same on every run.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, low: f32, high: f32) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let top = u16::try_from(self.0 >> 48).expect("48 bits shifted out leaves 16");
            low + (high - low) * f32::from(top) / 65536.0
        }

        fn vec(&mut self, low: f32, high: f32) -> Vec3 {
            Vec3::new(
                self.next(low, high),
                self.next(low, high),
                self.next(low, high),
            )
        }

        fn rotation(&mut self) -> Quat {
            let axis = self.vec(-1.0, 1.0).try_normalize().unwrap_or(Vec3::Y);
            Quat::from_axis_angle(axis, self.next(0.0, TAU))
        }
    }

    fn radius_of(shape: LooseShape) -> f32 {
        match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { .. } => panic!("a box has no radius"),
        }
    }

    /// How far the shape reaches below its centre for a body turned by `rotation`.
    fn reach_below_centre(shape: LooseShape, rotation: Quat) -> f32 {
        let axis_up = (rotation * Vec3::Y).y.abs();
        match shape {
            LooseShape::Box { half_extents } => [Vec3::X, Vec3::Y, Vec3::Z]
                .into_iter()
                .zip(half_extents.to_array())
                .map(|(local, half)| half * (rotation * local).y.abs())
                .sum(),
            LooseShape::Capsule {
                half_height,
                radius,
            } => half_height * axis_up + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => half_height * axis_up + radius * (1.0 - axis_up * axis_up).max(0.0).sqrt(),
        }
    }

    /// The height of the lowest point of the shape, m.
    fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
        state.position.y - reach_below_centre(shape, state.rotation)
    }

    /// Deepest penetration, m, of a loose body into the floor and into another loose body.
    fn deepest_overlaps(world: &PhysicsWorld) -> (f32, f32) {
        let (mut floor, mut between) = (0.0f32, 0.0f32);
        for pair in world.narrow_phase.contact_pairs() {
            let touches_floor = world.collider_set[pair.collider1].parent().is_none()
                || world.collider_set[pair.collider2].parent().is_none();
            for manifold in pair.manifolds() {
                for point in &manifold.points {
                    let depth = -point.dist;
                    if touches_floor {
                        floor = floor.max(depth);
                    } else {
                        between = between.max(depth);
                    }
                }
            }
        }
        (floor, between)
    }

    fn random_drop(rng: &mut Lcg, shape: LooseShape) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, 1.0, 0.0),
            rotation: rng.rotation(),
            linear_velocity: Vec3::new(rng.next(-3.0, 3.0), 0.0, rng.next(-3.0, 3.0)),
            angular_velocity: rng.vec(-20.0, 20.0),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        for (name, shape) in ALL_SHAPES {
            let mut rng = Lcg(0x807);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&random_drop(&mut rng, shape));

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(shape, &state);
                assert!(
                    bottom.abs() <= 0.001,
                    "{name} drop {drop}: lowest point is {bottom} from the floor, {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: not asleep, {state:?}");
            }
        }
    }

    /// A capsule lying along z at `x`, rolling toward +x at 2 m/s exactly as fast as it spins.
    fn rolling_capsule(world: &mut PhysicsWorld, x: f32) -> LooseId {
        rolling_capsule_at(world, Vec3::new(x, 0.04, 0.0))
    }

    /// The same capsule, rolling at 2 m/s, at `position`.
    fn rolling_capsule_at(world: &mut PhysicsWorld, position: Vec3) -> LooseId {
        world.spawn_loose(&LooseSpawn {
            position,
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            linear_velocity: Vec3::new(2.0, 0.0, 0.0),
            angular_velocity: Vec3::new(0.0, 0.0, -2.0 / 0.04),
            ..LooseSpawn::new(CAPSULE, 0.2)
        })
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = rolling_capsule(&mut world, -5.0);
        let rolling_speed = |world: &PhysicsWorld| {
            let velocity = read(world, id).linear_velocity;
            Vec3::new(velocity.x, 0.0, velocity.z).length()
        };
        let mut speed = rolling_speed(&world);

        for tick in 1..=300 {
            world.step(DT);
            let now = rolling_speed(&world);
            assert!(
                now <= speed + 1e-5,
                "tick {tick}: speed rose from {speed} to {now}"
            );
            speed = now;
        }

        let state = read(&world, id);
        let travelled = (state.position.x + 5.0).abs();
        assert!(travelled < 1.5, "it rolled {travelled} m, {state:?}");
        assert!(state.asleep, "it came to rest, {state:?}");
    }

    /// `shape` lying with its axis along x on a slope of `degrees` that rises toward +z, so
    /// downhill is -z, touching the surface at the origin.
    fn lying_on_slope(
        shape: LooseShape,
        degrees: f32,
        rest_slope: Option<f32>,
    ) -> (PhysicsWorld, LooseId) {
        let rise = degrees.to_radians().tan();
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(
            WorldMeshId(0),
            &slope_mesh(-10.0, -10.0 * rise, 10.0, 10.0 * rise),
            TEST_TAG,
        );
        if let Some(slope) = rest_slope {
            world.set_rest_slope(slope);
        }
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, radius_of(shape) / degrees.to_radians().cos(), 0.0),
            rotation: Quat::from_rotation_z(-FRAC_PI_2),
            ..LooseSpawn::new(shape, 0.2)
        });
        (world, id)
    }

    /// Runs 5 s and returns how far downhill (-z) the shape went and where it ended.
    fn slope_outcome(world: &mut PhysicsWorld, id: LooseId) -> SlopeOutcome {
        let start = read(world, id).position;
        run(world, 300);
        let end = read(world, id);
        SlopeOutcome {
            moved: (end.position - start).length(),
            downhill: start.z - end.position.z,
            end,
        }
    }

    #[derive(Debug)]
    struct SlopeOutcome {
        /// Straight-line distance from the start, m.
        moved: f32,
        /// How far it went toward -z, m.
        downhill: f32,
        end: LooseState,
    }

    #[test]
    fn the_rest_slope_decides() {
        let rows = [
            ("capsule", CAPSULE, 2.0, false),
            ("capsule", CAPSULE, 4.9, false),
            ("cylinder", CYLINDER, 4.9, false),
            ("capsule", CAPSULE, 5.5, true),
            ("cylinder", CYLINDER, 10.0, true),
        ];

        for (name, shape, degrees, rolls) in rows {
            let (mut world, id) = lying_on_slope(shape, degrees, None);

            let outcome = slope_outcome(&mut world, id);

            if rolls {
                assert!(
                    outcome.downhill > 1.0,
                    "{name} on {degrees} degrees rolled only {} m, {outcome:?}",
                    outcome.downhill
                );
            } else {
                assert!(
                    outcome.moved < 0.02,
                    "{name} on {degrees} degrees moved {} m, {outcome:?}",
                    outcome.moved
                );
                assert!(
                    outcome.end.asleep,
                    "{name} on {degrees} degrees is awake, {outcome:?}"
                );
            }
        }
    }

    #[test]
    fn the_rest_slope_is_game_data() {
        let (mut steeper, id) = lying_on_slope(CAPSULE, 8.0, Some(10f32.to_radians()));
        let mut flat = world_with_floor(&floor_mesh(0.0));
        flat.set_rest_slope(0.0);
        let rolling = rolling_capsule(&mut flat, -5.0);

        let outcome = slope_outcome(&mut steeper, id);
        run(&mut flat, 120);

        assert!(
            outcome.moved < 0.02 && outcome.end.asleep,
            "10 degree rest slope: a capsule on 8 degrees did not sleep in place, {outcome:?}"
        );
        let after = read(&flat, rolling);
        assert!(
            after.linear_velocity.length() > 1.5 && after.position.x > -2.5,
            "rest slope 0: the capsule is still rolling, {after:?}"
        );
        assert_eq!(steeper.rest_slope(), 10f32.to_radians());
        assert_eq!(flat.rest_slope(), 0.0);
    }

    #[test]
    fn a_new_world_rests_objects_within_five_degrees() {
        let world = PhysicsWorld::new();

        let slope = world.rest_slope();

        assert!((slope - 5f32.to_radians()).abs() < 1e-6, "slope={slope}");
    }

    #[test]
    fn set_rest_slope_reads_back_an_in_range_value() {
        let mut world = PhysicsWorld::new();

        for slope in [0.0, 0.3, 1.5] {
            world.set_rest_slope(slope);

            assert_eq!(world.rest_slope(), slope);
        }
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let rows = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.1),
            ("pi/2", FRAC_PI_2),
            ("beyond pi/2", 2.0),
        ];

        for (name, slope) in rows {
            let mut world = PhysicsWorld::new();
            let before = world.rest_slope();

            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            assert!(outcome.is_err(), "{name}: the slope was accepted");
            assert_eq!(world.rest_slope(), before, "{name}: the slope changed");
        }
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let tumbling = tumbling_spawn(Vec3::new(3.0, 2.0, 1.0), Vec3::new(1.0, 0.0, 0.5), 1.0);
        let braked_box = braked.spawn_loose(&tumbling);
        let free_box = free.spawn_loose(&tumbling);

        for tick in 1..=300 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_box), read(&free, free_box));
            assert_eq!(bits(&a), bits(&b), "box tick {tick}: a box was braked");
            assert_eq!(a.asleep, b.asleep, "box tick {tick}: asleep differs");
        }
        assert!(read(&braked, braked_box).position.y < 1.0, "the box fell");
    }

    #[test]
    fn the_brake_never_touches_a_bouncing_capsules_vertical_velocity() {
        let bouncing = LooseSpawn {
            position: Vec3::new(0.0, 0.5, 0.0),
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            restitution: 0.5,
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&bouncing);
        let free_id = free.spawn_loose(&bouncing);
        let mut peak_rebound = 0.0f32;

        for tick in 1..=60 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            // The brake's spin and sideways cut feeds back into vertical velocity through the
            // solver after the bounce; a brake that cut vertical velocity would differ by m/s.
            assert!(
                (a.linear_velocity.y - b.linear_velocity.y).abs() <= 5e-4,
                "tick {tick}: vertical velocity {} against {} without the brake",
                a.linear_velocity.y,
                b.linear_velocity.y
            );
            peak_rebound = peak_rebound.max(b.linear_velocity.y);
        }

        assert!(
            peak_rebound > 1.0,
            "the capsule bounced up at {peak_rebound} m/s"
        );
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        for degrees in [10.0f32, 18.0, 27.0, 35.0, 45.0] {
            let tilt = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.08 * tilt.cos() + 0.05 * tilt.sin() + 0.001, 0.0),
                rotation: Quat::from_rotation_z(tilt),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let from_vertical = angle_from_vertical_degrees(state.rotation * Vec3::Y);
            let standing = from_vertical <= 1.0 || from_vertical >= 179.0;
            let lying = (from_vertical - 90.0).abs() <= 1.0;
            assert!(
                standing || lying,
                "released at {degrees} degrees, it froze at {from_vertical} degrees, {state:?}"
            );
            assert!(
                state.asleep,
                "released at {degrees} degrees, it is awake, {state:?}"
            );
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let hover = Vec3::new(-5.0, 0.04 + 0.019, 0.0);
        let braked_id = rolling_capsule_at(&mut braked, hover);
        let free_id = rolling_capsule_at(&mut free, hover);

        run(&mut braked, 2);
        run(&mut free, 2);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert!(
            lowest_point(CAPSULE, &a) > 0.0,
            "the capsule is still in the air, {a:?}"
        );
        assert_eq!(bits(&a), bits(&b), "the brake acted above the floor");
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let lying = |x: f32| LooseSpawn {
            position: Vec3::new(x, 0.04, 0.0),
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let left = world.spawn_loose(&lying(-0.035));
        let right = world.spawn_loose(&lying(0.035));

        run(&mut world, 300);

        let (a, b) = (read(&world, left), read(&world, right));
        let apart = (a.position - b.position).truncate().length();
        assert!(
            apart >= 0.08 - 0.005,
            "the capsules froze {} m deep, {a:?} and {b:?}",
            0.08 - apart
        );
        let (_, between) = deepest_overlaps(&world);
        assert!(between <= 0.005, "contact depth {between} m");
        assert!(a.asleep && b.asleep, "both sleep, {a:?} and {b:?}");
    }

    /// Twenty objects of all three shapes dropped over a 1 m square, no damping.
    fn pile(seed: u64) -> Vec<LooseSpawn> {
        let mut rng = Lcg(seed);
        let shapes = [
            LooseShape::Box {
                half_extents: Vec3::new(0.05, 0.04, 0.06),
            },
            LooseShape::Capsule {
                half_height: 0.06,
                radius: 0.03,
            },
            LooseShape::Cylinder {
                half_height: 0.05,
                radius: 0.04,
            },
        ];
        (0..20u8)
            .map(|i| LooseSpawn {
                position: Vec3::new(
                    rng.next(-0.5, 0.5),
                    0.3 + 0.2 * f32::from(i),
                    rng.next(-0.5, 0.5),
                ),
                rotation: rng.rotation(),
                linear_velocity: Vec3::new(rng.next(-0.5, 0.5), 0.0, rng.next(-0.5, 0.5)),
                angular_velocity: rng.vec(-5.0, 5.0),
                ..LooseSpawn::new(shapes[usize::from(i) % 3], 0.2)
            })
            .collect()
    }

    fn pile_world(seed: u64) -> (PhysicsWorld, Vec<LooseId>) {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let ids = pile(seed)
            .iter()
            .map(|spawn| world.spawn_loose(spawn))
            .collect();
        (world, ids)
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [11, 22, 33, 44] {
            let (mut world, ids) = pile_world(seed);

            run(&mut world, 600);

            for id in &ids {
                let state = read(&world, *id);
                assert!(state.asleep, "seed {seed}: {id:?} is awake, {state:?}");
            }
            let (floor, between) = deepest_overlaps(&world);
            assert!(floor <= 0.001, "seed {seed}: {floor} m into the floor");
            assert!(between <= 0.005, "seed {seed}: {between} m into another");
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let (mut first, first_ids) = pile_world(11);
        let (mut second, second_ids) = pile_world(11);

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            for (a_id, b_id) in first_ids.iter().zip(&second_ids) {
                let (a, b) = (read(&first, *a_id), read(&second, *b_id));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick}, {a_id:?}: state bits differ"
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick}, {a_id:?}: asleep differs");
            }
        }
        assert!(
            first_ids
                .iter()
                .all(|id| read(&first, *id).position.y < 1.0),
            "the pile fell"
        );
    }

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        type Maker = fn(f32, f32) -> LooseShape;
        let makers: [(&str, Maker); 2] = [
            ("capsule", |half_height, radius| LooseShape::Capsule {
                half_height,
                radius,
            }),
            ("cylinder", |half_height, radius| LooseShape::Cylinder {
                half_height,
                radius,
            }),
        ];
        let mut rows = Vec::new();
        for (shape, make) in makers {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} half height of a {shape}"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} radius of a {shape}"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    #[test]
    fn a_capsule_rolling_on_a_loose_box_comes_to_rest_on_it_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(0.5, 0.1, 0.5)), 20.0)
        });
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(-0.3, 0.24, 0.0),
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            angular_velocity: Vec3::new(0.0, 0.0, -1.0 / 0.04),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        run(&mut world, 300);

        let state = read(&world, capsule);
        assert!(
            state.position.x.abs() < 0.5 && (state.position.y - 0.24).abs() <= 0.005,
            "the capsule stays on top of the box, {state:?}"
        );
        assert!(state.asleep, "the capsule rests, {state:?}");
    }

    #[test]
    fn the_brake_strength_follows_gravity() {
        let rows = [(4.9, false), (5.5, true)];

        for (degrees, rolls) in rows {
            let (mut world, id) = lying_on_slope(CAPSULE, degrees, None);
            world.set_gravity(36.0);

            let outcome = slope_outcome(&mut world, id);

            if rolls {
                assert!(
                    outcome.downhill > 1.0,
                    "at gravity 36 a capsule on {degrees} degrees rolled only {} m, {outcome:?}",
                    outcome.downhill
                );
            } else {
                // The solver adds speed inside each step before the end-of-step brake cuts it,
                // so at gravity 36 the capsule creeps about 11 cm and may not sleep; a brake
                // fixed at gravity 18 would let it roll metres.
                assert!(
                    outcome.moved < 0.25,
                    "at gravity 36 a capsule on {degrees} degrees crept {} m, {outcome:?}",
                    outcome.moved
                );
            }
        }
    }

    #[test]
    fn a_spinning_capsule_under_zero_gravity_is_not_braked_and_stays_finite() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        braked.set_gravity(0.0);
        free.set_gravity(0.0);
        free.set_rest_slope(0.0);
        let spin = |world: &mut PhysicsWorld| {
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.04, 0.0),
                rotation: Quat::from_rotation_x(FRAC_PI_2),
                linear_velocity: Vec3::new(1.0, 0.0, 0.0),
                angular_velocity: Vec3::new(0.0, 0.0, -10.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            })
        };
        let braked_id = spin(&mut braked);
        let free_id = spin(&mut free);

        for tick in 1..=120 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert!(
                bits(&a)
                    .iter()
                    .all(|&word| f32::from_bits(word).is_finite()),
                "tick {tick}: the state is not finite, {a:?}"
            );
            assert_eq!(bits(&a), bits(&b), "tick {tick}: braked without gravity");
        }
    }

    #[test]
    fn a_standing_cylinder_loses_its_spin_and_comes_to_rest() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.08, 0.0),
            linear_velocity: Vec3::new(0.3, 0.0, 0.0),
            angular_velocity: Vec3::new(0.0, 10.0, 0.0),
            ..LooseSpawn::new(CYLINDER, 0.2)
        });

        run(&mut world, 60);
        let spin = read(&world, id).angular_velocity.length();
        run(&mut world, 240);

        let state = read(&world, id);
        assert!(spin < 1e-2, "the spin is gone after 1 s, spin={spin}");
        assert!(
            state.position.length() < 0.5,
            "it slid {} m, {state:?}",
            state.position.length()
        );
        assert!(state.asleep, "it rests, {state:?}");
    }

    #[test]
    fn a_rest_slope_near_a_right_angle_stops_a_rolling_capsule_cleanly() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(1.5);
        let id = rolling_capsule(&mut world, -5.0);
        let mut speed = 2.0f32;

        for tick in 1..=120 {
            world.step(DT);
            let state = read(&world, id);
            assert!(
                bits(&state)
                    .iter()
                    .all(|&word| f32::from_bits(word).is_finite()),
                "tick {tick}: the state is not finite, {state:?}"
            );
            let now = Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z).length();
            assert!(
                now <= speed + 1e-5,
                "tick {tick}: speed rose from {speed} to {now}"
            );
            speed = now;
        }

        let state = read(&world, id);
        assert!(
            (state.position.x + 5.0).abs() < 0.2,
            "it rolled on to {}, {state:?}",
            state.position.x
        );
    }

    #[test]
    fn removing_a_braked_rolling_capsule_leaves_the_others_stopping() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let first = rolling_capsule_at(&mut world, Vec3::new(-5.0, 0.04, -2.0));
        let second = rolling_capsule_at(&mut world, Vec3::new(-5.0, 0.04, 2.0));
        run(&mut world, 30);

        world
            .remove_loose(first)
            .expect("the first capsule is alive");
        run(&mut world, 270);

        let state = read(&world, second);
        assert_eq!(world.loose_count(), 1);
        assert!(
            (state.position.x + 5.0).abs() < 1.5,
            "the second capsule rolled on, {state:?}"
        );
        assert!(state.asleep, "the second capsule rests, {state:?}");
    }

    #[test]
    fn a_rolling_capsule_spawned_before_the_floor_still_comes_to_rest() {
        let mut world = PhysicsWorld::new();
        let id = rolling_capsule(&mut world, -5.0);
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);

        run(&mut world, 300);

        let state = read(&world, id);
        let travelled = (state.position.x + 5.0).abs();
        assert!(travelled < 1.5, "it rolled {travelled} m, {state:?}");
        assert!(state.asleep, "it came to rest, {state:?}");
    }
}
