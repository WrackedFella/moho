use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{ColliderBuilder, ColliderHandle, Pose, RigidBodyBuilder, RigidBodyHandle};
use std::f32::consts::FRAC_PI_2;

/// The rest slope of a world that never calls [`PhysicsWorld::set_rest_slope`]: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0_f32.to_radians();

/// A contact deeper than this, in metres, means two bodies are still being pushed apart, and
/// braking them would freeze the overlap.
const DEEP_CONTACT: f32 = 0.005;

/// Below this length of `axis` x `up` (about 3 degrees of tilt) a shape stands on an end
/// rather than lying on its side, so it has no rolling direction and its travel is not braked.
/// Without it solver noise in a standing shape's tilt would pick the direction.
const MIN_TILT: f32 = 0.05;

/// The velocities after one tick's brake on a body rolling on `radius` about `axis`.
///
/// Spin about `axis` falls by `brake / radius` and travel along `axis` x `up` by `brake`, each
/// stopping at zero rather than reversing. Velocity along `up` and tipping spin are untouched.
fn cut_rolling(
    linear: Vec3,
    angular: Vec3,
    axis: Vec3,
    up: Vec3,
    radius: f32,
    brake: f32,
) -> (Vec3, Vec3) {
    let spin = angular.dot(axis);
    let angular = angular - axis * spin.signum() * (brake / radius).min(spin.abs());
    let across = axis.cross(up);
    let linear = if across.length() < MIN_TILT {
        linear
    } else {
        let across = across.normalize();
        let travel = linear.dot(across);
        linear - across * travel.signum() * brake.min(travel.abs())
    };
    (linear, angular)
}

/// A loose object's body and what the brake needs to know about its shape.
pub(super) struct Loose {
    body: RigidBodyHandle,
    /// The radius it rolls on about its local Y; `None` for a box, which is not braked.
    roll_radius: Option<f32>,
}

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

    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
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
    /// Characters do not ignore loose objects: a loose box, capsule or cylinder blocks a
    /// character or is stepped onto like geometry, and any overlap shoves the object because
    /// the solver treats the character as infinitely heavy. Rays skip loose objects of every
    /// shape because their colliders carry no tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, half extent, half height or radius that is
    /// not positive and finite, a friction, restitution or damping that is negative or not finite, a position or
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

    /// The rest slope, radians.
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// Slow every awake rolling object that touches near-flat ground, so it comes to rest.
    ///
    /// Runs after the physics step and only changes velocities, in `LooseId` order. Each body
    /// reads only its own contacts and writes only its own velocity. The velocity along up is
    /// never touched.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if self.rest_slope <= 0.0 || gravity <= 0.0 || !gravity.is_finite() {
            return;
        }
        let up = -self.gravity / gravity;
        let brake = gravity * self.rest_slope.tan() * dt;
        let flat = self.rest_slope.cos();

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let body = &self.rigid_body_set[loose.body];
            if body.is_sleeping() {
                continue;
            }
            let Some(&collider) = body.colliders().first() else {
                continue;
            };

            if !self.resting_on_flat_ground(collider, up, flat) {
                continue;
            }

            let axis = body.rotation() * Vec3::Y;
            let (linear, angular) =
                cut_rolling(body.linvel(), body.angvel(), axis, up, radius, brake);
            if let Some(body) = self.rigid_body_set.get_mut(loose.body) {
                body.set_linvel(linear, false);
                body.set_angvel(angular, false);
            }
        }
    }

    /// Whether the collider has a contact point at or inside a surface that faces within
    /// `flat_cos` (a cosine) of `up`, and none deeper than [`DEEP_CONTACT`].
    fn resting_on_flat_ground(&self, collider: ColliderHandle, up: Vec3, flat_cos: f32) -> bool {
        let mut on_flat_ground = false;
        let mut separating = false;
        for pair in self.narrow_phase.contact_pairs_with(collider) {
            let into_body = if pair.collider2 == collider {
                1.0
            } else {
                -1.0
            };
            for manifold in pair.manifolds() {
                let faces_up = (manifold.data.normal * into_body).dot(up) >= flat_cos;
                for point in &manifold.points {
                    separating |= point.dist < -DEEP_CONTACT;
                    on_flat_ground |= faces_up && point.dist <= 0.0;
                }
            }
        }
        on_flat_ground && !separating
    }

    /// How many loose objects are alive.
    pub fn loose_count(&self) -> usize {
        self.loose.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::test_support::slope_mesh;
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
        let mass = world.rigid_body_set[world.loose[&id].body].mass();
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

    fn capsule(half_height: f32, radius: f32) -> LooseShape {
        LooseShape::Capsule {
            half_height,
            radius,
        }
    }

    fn cylinder(half_height: f32, radius: f32) -> LooseShape {
        LooseShape::Cylinder {
            half_height,
            radius,
        }
    }

    fn flat_box() -> LooseShape {
        cuboid(FLAT_BOX)
    }

    /// A xorshift generator, so every "random" scene is the same on every run.
    struct Rng(u32);

    impl Rng {
        /// Uniform in [0, 1).
        fn unit(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 8) as f32 / 16_777_216.0
        }

        fn between(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        fn vec(&mut self, low: f32, high: f32) -> Vec3 {
            Vec3::new(
                self.between(low, high),
                self.between(low, high),
                self.between(low, high),
            )
        }

        fn rotation(&mut self) -> Quat {
            let parts = [
                self.between(-1.0, 1.0),
                self.between(-1.0, 1.0),
                self.between(-1.0, 1.0),
                self.between(-1.0, 1.0),
            ];
            Quat::from_array(parts).normalize()
        }
    }

    /// Height of the object's lowest point, so 0 means touching a floor at y = 0.
    fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
        let along = |local: Vec3| (state.rotation * local).y.abs();
        let reach = match shape {
            LooseShape::Box { half_extents } => {
                along(Vec3::X) * half_extents.x
                    + along(Vec3::Y) * half_extents.y
                    + along(Vec3::Z) * half_extents.z
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => along(Vec3::Y) * half_height + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let axis = along(Vec3::Y);
                axis * half_height + radius * (1.0 - axis * axis).max(0.0).sqrt()
            }
        };
        state.position.y - reach
    }

    /// The deepest overlap, in metres, between any two loose colliders; 0 if none overlap.
    fn deepest_pair_overlap(world: &PhysicsWorld) -> f32 {
        use rapier3d::parry::query::{DefaultQueryDispatcher, QueryDispatcher};
        let loose: Vec<_> = world
            .collider_set
            .iter()
            .map(|(_, collider)| collider)
            .filter(|collider| collider.parent().is_some())
            .collect();
        let mut deepest = 0.0f32;
        for (index, first) in loose.iter().enumerate() {
            for second in &loose[index + 1..] {
                let relative = first.position().inv_mul(second.position());
                let contact = DefaultQueryDispatcher
                    .contact(&relative, first.shape(), second.shape(), 0.0)
                    .expect("convex shapes have a contact query");
                if let Some(contact) = contact {
                    deepest = deepest.max(-contact.dist);
                }
            }
        }
        deepest
    }

    /// A capsule lying along X on level ground at x = 0, rolling toward +Z at 2 m/s.
    fn rolling_capsule() -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, 0.04, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            linear_velocity: Vec3::new(0.0, 0.0, 2.0),
            angular_velocity: Vec3::new(2.0 / 0.04, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    /// Ground through the origin that falls `degrees` toward +Z.
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = 10.0 * degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, rise, 10.0, -rise))
    }

    /// A spawn at rest touching [`slope_world`]'s ground at the origin, its axis along X so
    /// it can only roll down the slope.
    fn lying_across_slope(shape: LooseShape, degrees: f32) -> LooseSpawn {
        let radius = match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { .. } => unreachable!("boxes do not roll"),
        };
        let theta = degrees.to_radians();
        LooseSpawn {
            position: Vec3::new(0.0, theta.cos(), theta.sin()) * radius,
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        for (name, shape) in [
            ("box", flat_box()),
            ("capsule", CAPSULE),
            ("cylinder", CYLINDER),
        ] {
            let mut rng = Rng(0x0807);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    rotation: rng.rotation(),
                    linear_velocity: Vec3::new(rng.between(-3.0, 3.0), 0.0, rng.between(-3.0, 3.0)),
                    angular_velocity: rng.vec(-10.0, 10.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(shape, &state);
                assert!(
                    bottom.abs() <= 0.001,
                    "{name} drop {drop}: bottom {bottom} m from the floor, state {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: awake, state {state:?}");
            }
        }
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule());
        let along_the_floor = |velocity: Vec3| Vec3::new(velocity.x, 0.0, velocity.z).length();
        let mut previous = along_the_floor(read(&world, id).linear_velocity);

        for tick in 1..=300 {
            world.step(DT);
            let speed = along_the_floor(read(&world, id).linear_velocity);
            // The solver alone, with no brake, raises the speed by up to 1.8 mm/s in a tick;
            // the brake cuts 26 mm/s a tick.
            assert!(
                speed <= previous + 2e-3,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        let travelled = state.position.z;
        assert!(state.asleep, "the capsule sleeps, state {state:?}");
        assert!(
            (0.5..1.5).contains(&travelled),
            "it rolls about 1.3 m and stops within 1.5 m, travelled {travelled}"
        );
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
            let spawn = lying_across_slope(shape, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = (state.position - spawn.position).length();
            if rolls {
                assert!(
                    moved > 1.0 && state.position.z > spawn.position.z,
                    "{shape:?} on {degrees} degrees rolls down, moved {moved}"
                );
            } else {
                assert!(
                    moved < 0.02,
                    "{shape:?} on {degrees} degrees stays put, moved {moved}"
                );
                assert!(
                    state.asleep,
                    "{shape:?} on {degrees} degrees sleeps, state {state:?}"
                );
            }
        }
    }

    #[test]
    fn the_rest_slope_is_game_data() {
        let mut steep = slope_world(8.0);
        steep.set_rest_slope(10.0f32.to_radians());
        let spawn = lying_across_slope(CAPSULE, 8.0);
        let lying = steep.spawn_loose(&spawn);
        let mut off = world_with_floor(&floor_mesh(0.0));
        off.set_rest_slope(0.0);
        let rolling = off.spawn_loose(&rolling_capsule());

        run(&mut steep, 300);
        run(&mut off, 120);

        let held = read(&steep, lying);
        let moved = (held.position - spawn.position).length();
        assert!(moved < 0.02, "held on 8 degrees, moved {moved}");
        assert!(held.asleep, "sleeps on 8 degrees, state {held:?}");
        let free = read(&off, rolling);
        assert!(
            free.linear_velocity.length() > 1.5 && !free.asleep,
            "still rolling with the brake off, state {free:?}"
        );
    }

    #[test]
    fn a_raised_rest_slope_still_lets_steeper_ground_roll() {
        let mut world = slope_world(12.0);
        world.set_rest_slope(10.0f32.to_radians());
        let spawn = lying_across_slope(CAPSULE, 12.0);
        let id = world.spawn_loose(&spawn);

        run(&mut world, 300);

        let moved = (read(&world, id).position - spawn.position).length();
        assert!(moved > 1.0, "rolls down 12 degrees, moved {moved}");
    }

    #[test]
    fn the_default_rest_slope_is_five_degrees() {
        let world = PhysicsWorld::new();

        let slope = world.rest_slope();

        assert!(
            (slope - 5.0f32.to_radians()).abs() <= 1e-6,
            "slope {slope} rad"
        );
    }

    #[test]
    fn set_rest_slope_reads_back_zero_and_values_below_a_right_angle() {
        let mut world = PhysicsWorld::new();

        let readings: Vec<f32> = [0.0, 0.3, 1.5]
            .into_iter()
            .map(|slope| {
                world.set_rest_slope(slope);
                world.rest_slope()
            })
            .collect();

        assert_eq!(readings, [0.0, 0.3, 1.5]);
    }

    #[test]
    #[should_panic(expected = "rest slope")]
    fn set_rest_slope_rejects_nan() {
        PhysicsWorld::new().set_rest_slope(f32::NAN);
    }

    #[test]
    #[should_panic(expected = "rest slope")]
    fn set_rest_slope_rejects_infinity() {
        PhysicsWorld::new().set_rest_slope(f32::INFINITY);
    }

    #[test]
    #[should_panic(expected = "rest slope")]
    fn set_rest_slope_rejects_negative_infinity() {
        PhysicsWorld::new().set_rest_slope(f32::NEG_INFINITY);
    }

    #[test]
    #[should_panic(expected = "rest slope")]
    fn set_rest_slope_rejects_a_negative_slope() {
        PhysicsWorld::new().set_rest_slope(-0.1);
    }

    #[test]
    #[should_panic(expected = "rest slope")]
    fn set_rest_slope_rejects_a_right_angle() {
        PhysicsWorld::new().set_rest_slope(std::f32::consts::FRAC_PI_2);
    }

    #[test]
    #[should_panic(expected = "rest slope")]
    fn set_rest_slope_rejects_more_than_a_right_angle() {
        PhysicsWorld::new().set_rest_slope(2.0);
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        for (shape, radius) in [(CAPSULE, 0.04), (CYLINDER, 0.05)] {
            let spawn = LooseSpawn {
                restitution: 1.0,
                position: Vec3::new(0.0, radius + 0.2, 0.0),
                rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
                linear_velocity: Vec3::new(0.0, 0.0, 2.0),
                angular_velocity: Vec3::new(2.0 / radius, 0.0, 0.0),
                ..LooseSpawn::new(shape, 0.2)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);
            let mut ticks = 0;
            let mut touched = false;

            while !touched {
                assert!(ticks < 60, "{shape:?} never touched the floor");
                braked.step(DT);
                free.step(DT);
                ticks += 1;
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                assert_eq!(
                    a.linear_velocity.y.to_bits(),
                    b.linear_velocity.y.to_bits(),
                    "{shape:?} tick {ticks}: vertical velocity differs"
                );
                touched = b.linear_velocity.y > 0.0;
            }

            let bounce = read(&free, free_id).linear_velocity.y;
            assert!(bounce > 0.5, "{shape:?} bounces on touchdown, vy {bounce}");
        }
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        for degrees in [10.0f32, 15.0, 20.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
            let alpha = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.08 * alpha.cos() + 0.05 * alpha.sin(), 0.0),
                rotation: Quat::from_rotation_z(alpha),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 600);

            let state = read(&world, id);
            let from_vertical = angle_from_vertical_degrees(state.rotation * Vec3::Y);
            let tilt = from_vertical.min(180.0 - from_vertical);
            assert!(
                tilt <= 1.0 || tilt >= 89.0,
                "released at {degrees} degrees it ends tilted {tilt} degrees, state {state:?}"
            );
            assert!(
                state.asleep,
                "released at {degrees} degrees it is awake, state {state:?}"
            );
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.04 + 0.019, 0.0),
            ..rolling_capsule()
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 1);
        run(&mut free, 1);
        let distances: Vec<f32> = braked
            .narrow_phase
            .contact_pairs()
            .flat_map(|pair| pair.manifolds().iter())
            .flat_map(|manifold| manifold.points.iter().map(|point| point.dist))
            .collect();
        assert!(
            !distances.is_empty() && distances.iter().all(|dist| *dist > 0.0),
            "a predicted contact that does not touch exists, distances {distances:?}"
        );
        run(&mut braked, 1);
        run(&mut free, 1);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b));
        assert_eq!(a.asleep, b.asleep);
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let side_by_side = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, 0.04, z),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let first = world.spawn_loose(&side_by_side(0.0));
        let second = world.spawn_loose(&side_by_side(0.07));

        run(&mut world, 300);

        let overlap = deepest_pair_overlap(&world);
        assert!(overlap <= 0.005, "the capsules end {overlap} m deep");
        assert!(read(&world, first).asleep && read(&world, second).asleep);
    }

    /// Twenty objects of every shape dropped one above another into a 1 m square, from 0.3 m
    /// up in 0.3 m steps so none starts overlapped.
    fn pile(seed: u32) -> Vec<LooseSpawn> {
        let mut rng = Rng(seed);
        (0..20)
            .map(|index| {
                let shape = match (rng.unit() * 3.0) as u32 {
                    0 => cuboid(rng.vec(0.03, 0.08)),
                    1 => CAPSULE,
                    _ => CYLINDER,
                };
                LooseSpawn {
                    position: Vec3::new(
                        rng.between(-0.5, 0.5),
                        0.3 + 0.3 * index as f32,
                        rng.between(-0.5, 0.5),
                    ),
                    rotation: rng.rotation(),
                    linear_velocity: rng.vec(-1.0, 1.0),
                    angular_velocity: rng.vec(-5.0, 5.0),
                    ..LooseSpawn::new(shape, 0.2)
                }
            })
            .collect()
    }

    const PILE_SEEDS: [u32; 4] = [0x001a_2b3c, 0x002b_3c4d, 0x003c_4d5e, 0x004d_5e6f];

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in PILE_SEEDS {
            let spawns = pile(seed);
            let mut world = world_with_floor(&floor_mesh(0.0));
            let ids: Vec<_> = spawns
                .iter()
                .map(|spawn| world.spawn_loose(spawn))
                .collect();

            run(&mut world, 600);

            for (index, (id, spawn)) in ids.iter().zip(&spawns).enumerate() {
                let state = read(&world, *id);
                assert!(
                    state.asleep,
                    "seed {seed:#x} object {index} ({:?}) is awake, state {state:?}",
                    spawn.shape
                );
                let depth = -lowest_point(spawn.shape, &state);
                assert!(
                    depth <= 0.001,
                    "seed {seed:#x} object {index} ({:?}) sank {depth} m into the floor",
                    spawn.shape
                );
            }
            let overlap = deepest_pair_overlap(&world);
            assert!(
                overlap <= 0.005,
                "seed {seed:#x}: the deepest pair overlaps {overlap} m"
            );
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let spawns = pile(PILE_SEEDS[0]);
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_ids: Vec<_> = spawns
            .iter()
            .map(|spawn| first.spawn_loose(spawn))
            .collect();
        let second_ids: Vec<_> = spawns
            .iter()
            .map(|spawn| second.spawn_loose(spawn))
            .collect();

        for tick in 1..=600 {
            first.step(DT);
            second.step(DT);
            for (index, (a, b)) in first_ids.iter().zip(&second_ids).enumerate() {
                let (a, b) = (read(&first, *a), read(&second, *b));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick} object {index}: state bits differ"
                );
            }
        }

        let top = read(&first, first_ids[19]);
        assert!(top.position.y < 1.0, "the pile fell, top {top:?}");
    }

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        type Make = fn(f32, f32) -> LooseShape;
        let kinds: [(&str, Make); 2] = [("capsule", capsule), ("cylinder", cylinder)];
        let mut rows = Vec::new();
        for (kind, make) in kinds {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} {kind} half height"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} {kind} radius"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    #[test]
    fn a_capsule_and_a_cylinder_read_back_as_given_before_any_step() {
        let rows = [
            (capsule(0.2, 0.05), Vec3::new(0.05, 0.25, 0.05)),
            (cylinder(0.2, 0.05), Vec3::new(0.05, 0.2, 0.05)),
        ];

        for (shape, extents) in rows {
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
            let (_, body) = world.rigid_body_set.iter().next().expect("one body");
            assert!(
                (body.mass() - 3.5).abs() <= 1e-4,
                "{shape:?}: mass {}",
                body.mass()
            );
            let (_, collider) = world.collider_set.iter().next().expect("one collider");
            let half = collider.shape().compute_local_aabb().half_extents();
            assert!(
                half.abs_diff_eq(extents, 1e-5),
                "{shape:?}: collider half extents {half}"
            );
        }
    }

    #[test]
    fn a_sliding_box_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.05, 0.0),
            linear_velocity: Vec3::new(1.5, 0.0, 0.0),
            ..LooseSpawn::new(flat_box(), 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 90);
        run(&mut free, 90);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b));
        assert_eq!(a.asleep, b.asleep);
        assert!(a.position.x > 0.05, "the box slid, state {a:?}");
    }

    #[test]
    fn the_brake_follows_the_gravity_input() {
        let rows = [(4.9, false), (5.5, true)];

        for (degrees, rolls) in rows {
            let mut world = slope_world(degrees);
            world.set_gravity(27.0);
            let spawn = lying_across_slope(CAPSULE, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = (state.position - spawn.position).length();
            if rolls {
                assert!(moved > 1.0, "rolls down {degrees} degrees, moved {moved}");
            } else {
                assert!(moved < 0.02, "holds on {degrees} degrees, moved {moved}");
                assert!(state.asleep, "sleeps on {degrees} degrees, state {state:?}");
            }
        }
    }

    #[test]
    fn zero_gravity_means_no_brake() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        braked.set_gravity(0.0);
        free.set_gravity(0.0);
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&rolling_capsule());
        let free_id = free.spawn_loose(&rolling_capsule());

        for tick in 1..=60 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert!(
                bits(&a)
                    .iter()
                    .all(|word| f32::from_bits(*word).is_finite()),
                "tick {tick}: non-finite state {a:?}"
            );
            assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
        }
    }

    #[test]
    fn another_loose_object_counts_as_ground() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.1, 2.0)), 20.0)
        });
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2 + 0.04, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            linear_velocity: Vec3::new(0.0, 0.0, 0.5),
            angular_velocity: Vec3::new(0.5 / 0.04, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(
            state.asleep,
            "the capsule sleeps on the box, state {state:?}"
        );
        assert!(
            (state.position.y - 0.24).abs() <= 0.002 && state.position.z.abs() < 0.3,
            "it stopped on top of the box, state {state:?}"
        );
    }

    fn is_finite(state: &LooseState) -> bool {
        bits(state)
            .iter()
            .all(|word| f32::from_bits(*word).is_finite())
    }

    #[test]
    fn a_sleeping_capsule_stays_asleep_and_unchanged() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule());
        let mut ticks = 0;
        while !read(&world, id).asleep && ticks < 300 {
            world.step(DT);
            ticks += 1;
        }
        let resting = read(&world, id);
        assert!(resting.asleep, "the capsule sleeps within 300 ticks");

        run(&mut world, 60);

        let later = read(&world, id);
        assert!(later.asleep, "still asleep, state {later:?}");
        assert_eq!(bits(&resting), bits(&later));
    }

    #[test]
    fn the_brake_never_reverses_a_slow_roll() {
        // The solver leaves float noise of this size after the brake has cut a speed to zero;
        // one tick's cut is 0.026, far above it.
        const NOISE: f32 = 1e-6;
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            linear_velocity: Vec3::new(0.0, 0.0, 0.05),
            angular_velocity: Vec3::new(0.05 / 0.04, 0.0, 0.0),
            ..rolling_capsule()
        });
        let mut before = read(&world, id);

        for tick in 1..=30 {
            world.step(DT);
            let after = read(&world, id);
            assert!(
                after.linear_velocity.z * before.linear_velocity.z >= 0.0
                    || after.linear_velocity.z.abs() < NOISE,
                "tick {tick}: travel reversed from {} to {}",
                before.linear_velocity.z,
                after.linear_velocity.z
            );
            assert!(
                after.angular_velocity.x * before.angular_velocity.x >= 0.0
                    || after.angular_velocity.x.abs() < NOISE,
                "tick {tick}: spin reversed from {} to {}",
                before.angular_velocity.x,
                after.angular_velocity.x
            );
            before = after;
        }
    }

    #[test]
    fn an_upright_cylinder_sliding_is_not_braked_by_noise_in_its_tilt() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.08, 0.0),
            rotation: Quat::from_rotation_x(1e-4),
            linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            ..LooseSpawn::new(CYLINDER, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);
        let mut compared = 0;

        for tick in 1..=30 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            if (a.rotation * Vec3::Y).cross(Vec3::Y).length() > 0.05 {
                break;
            }
            assert_eq!(
                [a.linear_velocity.x.to_bits(), a.linear_velocity.z.to_bits()],
                [b.linear_velocity.x.to_bits(), b.linear_velocity.z.to_bits()],
                "tick {tick}: sliding is braked in a direction picked by noise"
            );
            compared += 1;
            // Once the solver has spun it about its axis the spin cut, which stays, changes
            // later velocities legitimately.
            if b.angular_velocity.dot(b.rotation * Vec3::Y) != 0.0 {
                break;
            }
        }

        assert!(compared >= 1, "it slid upright for {compared} ticks");
    }

    #[test]
    fn a_standing_capsule_slides_without_nan() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.14, 0.0),
            linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=120 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert!(is_finite(&a), "tick {tick}: non-finite state {a:?}");
            if tick <= 3 {
                assert_eq!(
                    a.linear_velocity.to_array().map(f32::to_bits),
                    b.linear_velocity.to_array().map(f32::to_bits),
                    "tick {tick}: sliding is braked"
                );
            }
        }
    }

    #[test]
    fn two_capsules_rolling_head_on_end_finite_and_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let toward = |z: f32, direction: f32| LooseSpawn {
            position: Vec3::new(0.0, 0.04, z),
            linear_velocity: Vec3::new(0.0, 0.0, 2.0 * direction),
            angular_velocity: Vec3::new(2.0 / 0.04 * direction, 0.0, 0.0),
            ..rolling_capsule()
        };
        let first = world.spawn_loose(&toward(-0.5, 1.0));
        let second = world.spawn_loose(&toward(0.5, -1.0));

        for tick in 1..=300 {
            world.step(DT);
            for id in [first, second] {
                let state = read(&world, id);
                assert!(is_finite(&state), "tick {tick}: non-finite state {state:?}");
            }
        }

        for id in [first, second] {
            let state = read(&world, id);
            assert!(state.asleep, "ends asleep, state {state:?}");
        }
    }

    #[test]
    fn a_capsule_on_a_moving_box_ends_finite_and_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let carrier = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            linear_velocity: Vec3::new(0.0, 0.0, 1.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.1, 2.0)), 20.0)
        });
        let rider = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.24, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        for tick in 1..=600 {
            world.step(DT);
            for id in [carrier, rider] {
                let state = read(&world, id);
                assert!(is_finite(&state), "tick {tick}: non-finite state {state:?}");
            }
        }

        let (box_state, capsule) = (read(&world, carrier), read(&world, rider));
        assert!(
            box_state.asleep && capsule.asleep,
            "both sleep, box {box_state:?}, capsule {capsule:?}"
        );
        assert!(
            (capsule.position.y - 0.24).abs() <= 0.005,
            "the capsule rides on the box, state {capsule:?}"
        );
    }

    #[test]
    fn a_capsule_spawned_before_the_box_under_it_is_braked() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2 + 0.04, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            linear_velocity: Vec3::new(0.0, 0.0, 0.5),
            angular_velocity: Vec3::new(0.5 / 0.04, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.1, 2.0)), 20.0)
        });

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(
            state.asleep,
            "the capsule sleeps on the box, state {state:?}"
        );
        assert!(
            (state.position.y - 0.24).abs() <= 0.002 && state.position.z.abs() < 0.3,
            "it stopped on top of the box, state {state:?}"
        );
        let collider = world.rigid_body_set[world.loose[&id].body].colliders()[0];
        let first_of_a_pair = world
            .narrow_phase
            .contact_pairs_with(collider)
            .any(|pair| pair.collider1 == collider);
        assert!(
            first_of_a_pair,
            "the capsule is collider1 of a contact pair"
        );
    }
}
