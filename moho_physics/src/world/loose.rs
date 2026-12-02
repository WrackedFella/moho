use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{ColliderBuilder, Pose, RigidBodyBuilder, RigidBodyHandle};
use std::f32::consts::FRAC_PI_2;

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

/// Steepest ground, radians from level, on which a world brakes loose objects to rest until a
/// game calls [`PhysicsWorld::set_rest_slope`]: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// Contact depth, m, past which two bodies are being pushed apart and the brake leaves them
/// alone: braking would zero the velocity the solver uses to separate them, and they would sleep
/// overlapped.
const DEEP_CONTACT: f32 = 0.005;

/// A loose object's body and what the brake needs to know about its shape.
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    /// The radius of a capsule or cylinder, which roll about their axis; `None` for a box.
    roll_radius: Option<f32>,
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
    /// Capsules and cylinders touching ground within the world's rest slope of level are braked
    /// until they stop (see [`PhysicsWorld::set_rest_slope`]); boxes are not.
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, half extent, half height or radius that
    /// is not positive and finite, a friction, restitution or damping that is negative or not finite, a position or
    /// velocity that is not finite, or a rotation that is not finite or whose squared length is
    /// more than 2e-4 from 1 (glam's `Quat::is_normalized`).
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

    /// Steepest ground, radians from level against gravity, on which loose objects are braked
    /// to rest. 0 turns the brake off.
    ///
    /// # Panics
    /// If `slope` is not finite or not in `[0, π/2)`.
    pub fn set_rest_slope(&mut self, slope: f32) {
        assert!(
            slope.is_finite() && (0.0..FRAC_PI_2).contains(&slope),
            "rest slope must be finite and in [0, pi/2), got {slope}"
        );
        self.rest_slope = slope;
    }

    /// The rest slope, radians; 5 degrees until a game sets it.
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// The rigid body behind a loose object; `None` for an id never spawned or removed.
    fn body_handle(&self, id: LooseId) -> Option<RigidBodyHandle> {
        self.loose.get(&id).map(|loose| loose.body)
    }

    /// Brakes every awake capsule and cylinder that touches near-flat ground, so rolling
    /// objects stop where they would otherwise roll on without end.
    ///
    /// Runs after the physics step on velocities only, reading the contacts the step just made.
    /// Each body's update reads only its own contacts and writes only its own velocity.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if gravity <= 0.0 || self.rest_slope <= 0.0 {
            return;
        }
        let up = -self.gravity / gravity;
        let brake = gravity * self.rest_slope.tan() * dt;
        let min_up = self.rest_slope.cos();

        let mut updates = Vec::new();
        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get(loose.body) else {
                continue;
            };
            if body.is_sleeping() || !self.on_near_flat_ground(loose.body, up, min_up) {
                continue;
            }
            let axis = body.rotation() * Vec3::Y;
            let mut linear = body.linvel();
            let mut angular = body.angvel();
            let spin = angular.dot(axis);
            angular += axis * (toward_zero(spin, brake / radius) - spin);
            // Flattened onto the ground plane so the velocity along up stays untouched to the bit.
            let rolling = axis.cross(up);
            if let Some(direction) = (rolling - up * rolling.dot(up)).try_normalize() {
                let along = linear.dot(direction);
                linear += direction * (toward_zero(along, brake) - along);
            }
            updates.push((loose.body, linear, angular));
        }
        for (handle, linear, angular) in updates {
            if let Some(body) = self.rigid_body_set.get_mut(handle) {
                body.set_linvel(linear, false);
                body.set_angvel(angular, false);
            }
        }
    }

    /// Whether the body rests on ground within the rest slope of level, and is not being pushed
    /// out of another body.
    ///
    /// Ground is an active contact point at or inside the surface whose normal, turned to
    /// point into the body, is at least `min_up` (the cosine of the rest slope) along `up`.
    fn on_near_flat_ground(&self, handle: RigidBodyHandle, up: Vec3, min_up: f32) -> bool {
        let Some(body) = self.rigid_body_set.get(handle) else {
            return false;
        };
        let mut grounded = false;
        for &collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(collider) {
                let into_body = if pair.collider1 == collider {
                    -1.0
                } else {
                    1.0
                };
                for manifold in pair.manifolds() {
                    for point in &manifold.points {
                        if -point.dist > DEEP_CONTACT {
                            return false;
                        }
                        if point.dist <= 0.0 && (manifold.data.normal * into_body).dot(up) >= min_up
                        {
                            grounded = true;
                        }
                    }
                }
            }
        }
        grounded
    }

    /// The object's current state; `None` for an id never spawned or removed.
    pub fn loose(&self, id: LooseId) -> Option<LooseState> {
        let body = self.rigid_body_set.get(self.body_handle(id)?)?;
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
        let loose = self.loose.remove(&id).ok_or(UnknownLoose)?;
        self.rigid_body_set.remove(
            loose.body,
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

/// `value` moved `step` toward zero, stopping at zero.
fn toward_zero(value: f32, step: f32) -> f32 {
    if value.abs() <= step {
        0.0
    } else {
        value - step.copysign(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::RayQuery;
    use crate::world::test_support::{TEST_TAG, floor_mesh, slab_mesh, slope_mesh};
    use moho_render_api::{WorldMesh, WorldMeshId};
    use proptest::prelude::*;
    use std::f32::consts::{FRAC_PI_2, TAU};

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
            ..LooseSpawn::new(cuboid(Vec3::new(0.1, 0.2, 0.3)), 3.5)
        };

        let id = world.spawn_loose(&spawn);

        let state = read(&world, id);
        assert!(
            state.position.abs_diff_eq(spawn.position, 1e-6),
            "{state:?}"
        );
        assert!(
            state.rotation.abs_diff_eq(spawn.rotation, 1e-6),
            "{state:?}"
        );
        assert!(
            state
                .linear_velocity
                .abs_diff_eq(spawn.linear_velocity, 1e-6),
            "{state:?}"
        );
        assert!(
            state
                .angular_velocity
                .abs_diff_eq(spawn.angular_velocity, 1e-6),
            "{state:?}"
        );
        assert!(!state.asleep, "a fresh object is awake");
        let mass = world.rigid_body_set[world.body_handle(id).unwrap()].mass();
        assert!(
            (mass - 3.5).abs() <= 1e-4,
            "the body weighs the stated mass, mass={mass}"
        );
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
    const ALL_SHAPES: [LooseShape; 3] = [BOX, CAPSULE, CYLINDER];

    /// Rotates the shape's local Y onto world X, so it lies across a slope that runs along z.
    fn lying() -> Quat {
        Quat::from_rotation_z(-FRAC_PI_2)
    }

    fn roll_radius(shape: LooseShape) -> f32 {
        match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { .. } => panic!("a box does not roll"),
        }
    }

    /// A tiny deterministic generator, so every run draws the same drops and piles.
    struct Lcg(u64);

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
        }

        fn unit(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        fn vec(&mut self, low: f32, high: f32) -> Vec3 {
            Vec3::new(
                self.range(low, high),
                self.range(low, high),
                self.range(low, high),
            )
        }

        fn rotation(&mut self) -> Quat {
            let axis = self.vec(-1.0, 1.0).normalize_or(Vec3::Y);
            Quat::from_axis_angle(axis, self.range(0.0, TAU))
        }
    }

    /// Height of the lowest point of the shape in `state`, exact for each shape.
    fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
        let down_reach = match shape {
            LooseShape::Box { half_extents } => {
                let local = [Vec3::X, Vec3::Y, Vec3::Z];
                local
                    .iter()
                    .zip(half_extents.to_array())
                    .map(|(axis, half)| half * (state.rotation * *axis).y.abs())
                    .sum()
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => half_height * (state.rotation * Vec3::Y).y.abs() + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let along = (state.rotation * Vec3::Y).y.abs();
                half_height * along + radius * (1.0 - along * along).max(0.0).sqrt()
            }
        };
        state.position.y - down_reach
    }

    /// Speed along the ground: gravity's settling push into the floor is not rolling.
    fn speed(state: &LooseState) -> f32 {
        state.linear_velocity.x.hypot(state.linear_velocity.z)
    }

    /// A capsule lying on level ground at y = 0, rolling along +z at `speed` m/s.
    fn rolling_capsule(speed: f32) -> LooseSpawn {
        let radius = roll_radius(CAPSULE);
        LooseSpawn {
            position: Vec3::new(0.0, radius, 0.0),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / radius, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    /// Ground along z that rises `degrees` from level, spanning z in [-10, 10].
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = 20.0 * degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, 0.0, 10.0, rise))
    }

    /// `shape` resting on the `degrees` slope of [`slope_world`] at z = 0, its axis across it.
    fn lying_on_slope(shape: LooseShape, degrees: f32) -> LooseSpawn {
        let theta = degrees.to_radians();
        let surface = Vec3::new(0.0, 10.0 * theta.tan(), 0.0);
        let normal = Vec3::new(0.0, theta.cos(), -theta.sin());
        LooseSpawn {
            position: surface + normal * roll_radius(shape),
            rotation: lying(),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    /// Moves the object made by `spawn` for 300 ticks and returns how far it ended from its
    /// start and whether it sleeps.
    fn settle_on_slope(world: &mut PhysicsWorld, spawn: &LooseSpawn) -> (Vec3, bool) {
        let id = world.spawn_loose(spawn);

        run(world, 300);

        let state = read(world, id);
        (state.position - spawn.position, state.asleep)
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        for (shape_index, shape) in ALL_SHAPES.into_iter().enumerate() {
            for drop in 0..8u64 {
                let mut rng = Lcg::new(100 * shape_index as u64 + drop);
                let spawn = LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    linear_velocity: Vec3::new(rng.range(-3.0, 3.0), 0.0, rng.range(-3.0, 3.0)),
                    angular_velocity: rng.vec(-15.0, 15.0),
                    ..LooseSpawn::new(shape, 0.2)
                };
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&spawn);

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(shape, &state);
                assert!(
                    bottom.abs() <= 0.001,
                    "{shape:?} drop {drop}: bottom {bottom} m from the floor, {state:?}"
                );
                assert!(state.asleep, "{shape:?} drop {drop}: awake, {state:?}");
            }
        }
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let spawn = rolling_capsule(2.0);
        let id = world.spawn_loose(&spawn);
        let mut previous = speed(&read(&world, id));

        for tick in 1..=300 {
            world.step(DT);
            let now = speed(&read(&world, id));
            assert!(
                now <= previous + 1e-5,
                "tick {tick}: speed rose from {previous} to {now}"
            );
            previous = now;
        }

        let state = read(&world, id);
        let travelled = (state.position - spawn.position).length();
        assert!(
            (0.5..=1.5).contains(&travelled),
            "it rolls a little and stops within 1.5 m, travelled {travelled}"
        );
        assert!(speed(&state) < 1e-3, "it has stopped, {state:?}");
        assert!(state.asleep, "it sleeps, {state:?}");
    }

    #[test]
    fn the_rest_slope_decides() {
        let rows = [
            (CAPSULE, 2.0, false),
            (CAPSULE, 4.9, false),
            (CYLINDER, 4.9, false),
            (CAPSULE, 5.5, true),
            (CYLINDER, 10.0, true),
        ];

        for (shape, degrees, rolls) in rows {
            let mut world = slope_world(degrees);
            let (moved, asleep) = settle_on_slope(&mut world, &lying_on_slope(shape, degrees));

            if rolls {
                assert!(
                    moved.z < -1.0,
                    "{shape:?} on {degrees} degrees rolls down, moved {moved}"
                );
            } else {
                assert!(
                    moved.length() < 0.02,
                    "{shape:?} on {degrees} degrees stays, moved {moved}"
                );
                assert!(asleep, "{shape:?} on {degrees} degrees sleeps");
            }
        }
    }

    #[test]
    fn the_default_rest_slope_is_5_degrees_and_lets_a_capsule_roll_down_8() {
        let mut world = slope_world(8.0);

        let (rolled, _) = settle_on_slope(&mut world, &lying_on_slope(CAPSULE, 8.0));

        assert!(
            (world.rest_slope() - 5.0f32.to_radians()).abs() < 1e-6,
            "the default is 5 degrees, got {}",
            world.rest_slope()
        );
        assert!(
            rolled.z < -1.0,
            "8 degrees rolls by default, moved {rolled}"
        );
    }

    #[test]
    fn a_rest_slope_of_10_degrees_holds_a_capsule_on_8() {
        let mut world = slope_world(8.0);
        world.set_rest_slope(10.0f32.to_radians());

        let (moved, asleep) = settle_on_slope(&mut world, &lying_on_slope(CAPSULE, 8.0));

        assert!(
            (world.rest_slope() - 10.0f32.to_radians()).abs() < 1e-6,
            "the setting reads back, got {}",
            world.rest_slope()
        );
        assert!(moved.length() < 0.02, "10 degrees holds 8, moved {moved}");
        assert!(asleep, "10 degrees lets a capsule on 8 sleep");
    }

    #[test]
    fn a_rest_slope_of_zero_leaves_a_rolling_capsule_rolling() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(0.0);
        let id = world.spawn_loose(&rolling_capsule(2.0));

        run(&mut world, 120);

        let state = read(&world, id);
        assert_eq!(world.rest_slope(), 0.0);
        assert!(
            state.linear_velocity.z > 1.5,
            "rest slope 0 never brakes, {state:?}"
        );
    }

    #[test]
    fn the_rest_slope_decides_at_double_gravity() {
        let rows = [(CAPSULE, 4.9, false), (CAPSULE, 5.5, true)];

        for (shape, degrees, rolls) in rows {
            let mut world = slope_world(degrees);
            world.set_gravity(36.0);

            let (moved, asleep) = settle_on_slope(&mut world, &lying_on_slope(shape, degrees));

            if rolls {
                assert!(moved.z < -1.0, "{degrees} degrees rolls, moved {moved}");
            } else {
                assert!(
                    moved.length() < 0.02,
                    "{degrees} degrees stays, moved {moved}"
                );
                assert!(asleep, "{degrees} degrees sleeps");
            }
        }
    }

    #[test]
    fn without_gravity_there_is_no_brake() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        braked.set_gravity(0.0);
        free.set_gravity(0.0);
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&rolling_capsule(2.0));
        let free_id = free.spawn_loose(&rolling_capsule(2.0));

        for tick in 1..=60 {
            braked.step(DT);
            free.step(DT);

            let (with, without) = (read(&braked, braked_id), read(&free, free_id));
            assert!(
                with.linear_velocity.is_finite() && with.angular_velocity.is_finite(),
                "tick {tick}: {with:?}"
            );
            assert_eq!(bits(&with), bits(&without), "tick {tick}");
        }
        assert!(
            read(&braked, braked_id).linear_velocity.z > 1.9,
            "it keeps rolling"
        );
    }

    #[test]
    fn a_box_sliding_on_flat_ground_is_never_braked() {
        let spawn = LooseSpawn {
            friction: 0.0,
            position: Vec3::new(0.0, FLAT_BOX.y, 0.0),
            linear_velocity: Vec3::new(3.0, 0.0, 0.0),
            ..LooseSpawn::new(BOX, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=20 {
            braked.step(DT);
            free.step(DT);

            let (with, without) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(bits(&with), bits(&without), "tick {tick}");
        }
        assert!(
            read(&braked, braked_id).linear_velocity.x > 0.5,
            "the box is still sliding, so the comparison covers real motion"
        );
    }

    #[test]
    fn a_capsule_rolling_on_a_resting_box_is_braked_and_stays_on_it() {
        let radius = roll_radius(CAPSULE);
        let mut world = world_with_floor(&floor_mesh(0.0));
        let slab = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.1, 2.0)), 20.0)
        });
        run(&mut world, 120);
        assert!(read(&world, slab).asleep, "the box rests first");
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2 + radius, -1.0),
            ..rolling_capsule(2.0)
        });

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(
            state.position.z.abs() < 2.0 && (state.position.y - (0.2 + radius)).abs() < 0.002,
            "it stays on top of the box, {state:?}"
        );
        assert!(speed(&state) < 1e-3, "it has stopped, {state:?}");
        assert!(state.asleep, "it sleeps, {state:?}");
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let bad = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.01),
            ("a quarter turn", FRAC_PI_2),
            ("past a quarter turn", 2.0),
        ];
        for (name, slope) in bad {
            let mut world = PhysicsWorld::new();

            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            assert!(result.is_err(), "{name} was accepted");
            assert!(
                (world.rest_slope() - DEFAULT_REST_SLOPE).abs() < 1e-9,
                "{name} left the setting changed"
            );
        }
        let mut world = PhysicsWorld::new();
        let just_under = FRAC_PI_2 - 1e-3;

        world.set_rest_slope(0.0);
        assert_eq!(world.rest_slope(), 0.0);
        world.set_rest_slope(just_under);
        assert_eq!(world.rest_slope(), just_under);
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        for shape in ALL_SHAPES {
            let spawn = LooseSpawn {
                position: Vec3::new(0.0, 1.0, 0.0),
                linear_velocity: Vec3::new(1.0, 0.0, -0.5),
                angular_velocity: Vec3::new(3.0, -2.0, 5.0),
                ..LooseSpawn::new(shape, 0.2)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);
            let mut touched = false;
            let mut ticks = 0;

            while !touched && ticks < 120 {
                braked.step(DT);
                free.step(DT);
                ticks += 1;
                let (with, without) = (read(&braked, braked_id), read(&free, free_id));
                assert_eq!(
                    with.linear_velocity.y.to_bits(),
                    without.linear_velocity.y.to_bits(),
                    "{shape:?} tick {ticks}: vertical velocity differs"
                );
                touched = lowest_point(shape, &without) <= 0.0;
            }

            assert!(touched, "{shape:?} never reached the floor");
            assert!(ticks > 10, "{shape:?} fell for {ticks} ticks");
        }
    }

    #[test]
    fn a_box_is_never_braked_over_a_whole_run() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 1.0, 0.0),
            linear_velocity: Vec3::new(1.0, 0.0, -0.5),
            angular_velocity: Vec3::new(3.0, -2.0, 5.0),
            ..LooseSpawn::new(BOX, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=300 {
            braked.step(DT);
            free.step(DT);

            let (with, without) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(bits(&with), bits(&without), "tick {tick}");
        }
    }

    #[test]
    fn a_bouncing_capsule_keeps_its_vertical_velocity_through_every_bounce() {
        let spawn = LooseSpawn {
            restitution: 0.6,
            position: Vec3::new(0.0, 1.0, 0.0),
            rotation: lying(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);
        let mut bounced = false;

        for tick in 1..=300 {
            braked.step(DT);
            free.step(DT);

            let (with, without) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(
                with.linear_velocity.y.to_bits(),
                without.linear_velocity.y.to_bits(),
                "tick {tick}: vertical velocity differs"
            );
            bounced |= without.linear_velocity.y > 1.0;
        }
        assert!(bounced, "the capsule bounced");
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let LooseShape::Cylinder {
            half_height,
            radius,
        } = CYLINDER
        else {
            unreachable!("CYLINDER is a cylinder");
        };

        for degrees in [10.0f32, 20.0, 27.0, 35.0, 45.0] {
            let tilt = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(
                    0.0,
                    half_height * tilt.cos() + radius * tilt.sin() + 5e-4,
                    0.0,
                ),
                rotation: Quat::from_rotation_z(tilt),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 600);

            let state = read(&world, id);
            let axis = state.rotation * Vec3::Y;
            let off_vertical =
                angle_from_vertical_degrees(axis).min(angle_from_vertical_degrees(-axis));
            assert!(
                off_vertical < 1.0 || (90.0 - off_vertical).abs() < 1.0,
                "{degrees} degrees: froze at {off_vertical} degrees off vertical, {state:?}"
            );
            assert!(state.asleep, "{degrees} degrees: awake, {state:?}");
            let bottom = lowest_point(CYLINDER, &state);
            assert!(
                bottom.abs() <= 0.001,
                "{degrees} degrees: bottom {bottom} m from the floor"
            );
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let radius = roll_radius(CAPSULE);
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, radius + 0.019, 0.0),
            ..rolling_capsule(2.0)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=2 {
            braked.step(DT);
            free.step(DT);

            let (with, without) = (read(&braked, braked_id), read(&free, free_id));
            let gaps = floor_contact_gaps(&braked, braked_id);
            assert!(
                gaps.iter().any(|gap| *gap > 0.0),
                "tick {tick}: no predicted contact with the floor, so nothing is tested: {gaps:?}"
            );
            assert!(
                gaps.iter().all(|gap| *gap > 0.0),
                "tick {tick}: the capsule touches the floor, gaps {gaps:?}"
            );
            assert_eq!(bits(&with), bits(&without), "tick {tick}");
        }
    }

    /// The distance of every contact point between the floor and the loose object `id`, m;
    /// positive means a predicted contact that does not touch.
    fn floor_contact_gaps(world: &PhysicsWorld, id: LooseId) -> Vec<f32> {
        let body = world.body_handle(id).expect("the object is alive");
        let mut gaps = Vec::new();
        for pair in world.narrow_phase.contact_pairs() {
            let parents =
                [pair.collider1, pair.collider2].map(|handle| world.collider_set[handle].parent());
            if parents.contains(&Some(body)) && parents.contains(&None) {
                for manifold in pair.manifolds() {
                    gaps.extend(manifold.points.iter().map(|point| point.dist));
                }
            }
        }
        gaps
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let radius = roll_radius(CAPSULE);
        let mut world = world_with_floor(&floor_mesh(0.0));
        let ids = [-1.0f32, 1.0].map(|side| {
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, radius, side * (radius - 0.005)),
                rotation: lying(),
                ..LooseSpawn::new(CAPSULE, 0.2)
            })
        });

        run(&mut world, 300);

        let [first, second] = ids.map(|id| read(&world, id));
        let overlap = deepest_pair_overlap(&world);
        assert!(overlap <= 0.005, "still {overlap} m into each other");
        assert!(first.asleep && second.asleep, "{first:?} {second:?}");
    }

    /// Twenty objects of every shape in a 1 m square, stacked 0.2 m apart above the floor.
    fn spawn_pile(world: &mut PhysicsWorld, seed: u64) -> Vec<(LooseId, LooseShape)> {
        let mut rng = Lcg::new(seed);
        (0..20)
            .map(|index| {
                let shape = ALL_SHAPES[index % ALL_SHAPES.len()];
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(
                        rng.range(-0.5, 0.5),
                        0.3 + 0.2 * index as f32,
                        rng.range(-0.5, 0.5),
                    ),
                    rotation: rng.rotation(),
                    linear_velocity: rng.vec(-1.0, 1.0),
                    angular_velocity: rng.vec(-5.0, 5.0),
                    ..LooseSpawn::new(shape, 0.2)
                });
                (id, shape)
            })
            .collect()
    }

    /// The deepest penetration, m, between two loose objects in the world's contacts.
    fn deepest_pair_overlap(world: &PhysicsWorld) -> f32 {
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            let both_loose = [pair.collider1, pair.collider2]
                .iter()
                .all(|handle| world.collider_set[*handle].parent().is_some());
            if both_loose {
                for manifold in pair.manifolds() {
                    for point in &manifold.points {
                        deepest = deepest.max(-point.dist);
                    }
                }
            }
        }
        deepest
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [1u64, 2, 3, 4] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let pile = spawn_pile(&mut world, seed);

            run(&mut world, 600);

            for (id, shape) in &pile {
                let state = read(&world, *id);
                assert!(state.asleep, "seed {seed}: {shape:?} is awake, {state:?}");
                let into_floor = -lowest_point(*shape, &state);
                assert!(
                    into_floor <= 0.001,
                    "seed {seed}: {shape:?} is {into_floor} m into the floor"
                );
            }
            let overlap = deepest_pair_overlap(&world);
            assert!(overlap <= 0.005, "seed {seed}: a pair is {overlap} m deep");
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_pile = spawn_pile(&mut first, 7);
        let second_pile = spawn_pile(&mut second, 7);

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            for ((a_id, _), (b_id, _)) in first_pile.iter().zip(&second_pile) {
                let (a, b) = (read(&first, *a_id), read(&second, *b_id));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick}, object {}: state bits differ",
                    a_id.get()
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
            }
        }
        assert!(
            read(&first, first_pile[19].0).position.y < 2.0,
            "the pile fell"
        );
    }

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        type Make = fn(f32, f32) -> LooseShape;
        let makers: [(&str, Make); 2] = [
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
        for (shape_name, make) in makers {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} half height of a {shape_name}"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} radius of a {shape_name}"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    #[test]
    fn a_capsule_or_cylinder_spawn_reads_back_as_given_before_any_step() {
        for shape in [CAPSULE, CYLINDER] {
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
                "{shape:?}: {state:?}"
            );
            assert!(
                state.rotation.abs_diff_eq(spawn.rotation, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(
                state
                    .linear_velocity
                    .abs_diff_eq(spawn.linear_velocity, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(
                state
                    .angular_velocity
                    .abs_diff_eq(spawn.angular_velocity, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(!state.asleep, "{shape:?}: a fresh object is awake");
            let handle = world.body_handle(id).expect("the object is alive");
            let mass = world.rigid_body_set[handle].mass();
            assert!(
                (mass - 3.5).abs() <= 1e-4,
                "{shape:?}: the body weighs the stated mass, mass={mass}"
            );
        }
    }

    #[test]
    fn an_upright_capsule_or_cylinder_rests_on_its_own_extent() {
        let rows = [(CAPSULE, 0.1 + 0.04), (CYLINDER, 0.08)];

        for (shape, rest_height) in rows {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, rest_height + 0.2, 0.0),
                ..LooseSpawn::new(shape, 0.2)
            });

            run(&mut world, 120);

            let state = read(&world, id);
            assert!(
                (state.position.y - rest_height).abs() <= 0.001,
                "{shape:?} stands with its centre {rest_height} m up, {state:?}"
            );
            assert!(state.asleep, "{shape:?} sleeps standing, {state:?}");
        }
    }
}
