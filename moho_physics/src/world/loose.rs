use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, NarrowPhase, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle,
};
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

/// Steepest ground, radians from level, on which a world brakes loose objects to rest unless
/// told otherwise: 5°.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0_f32.to_radians();

/// A contact point deeper than this means two bodies are still being pushed apart, so the brake
/// leaves them alone: braking would zero the velocity the solver uses to separate them and
/// they would sleep overlapped.
const DEEP_CONTACT: f32 = 0.005;

/// `value` moved toward zero by `amount`, stopping at zero.
fn shrink(value: f32, amount: f32) -> f32 {
    value.signum() * (value.abs() - amount).max(0.0)
}

/// Whether `body` touches a surface within the rest slope of level and is not being pushed out
/// of an overlap.
fn is_braked_ground(
    narrow_phase: &NarrowPhase,
    body: &RigidBody,
    up: Vec3,
    cos_limit: f32,
) -> bool {
    let mut on_ground = false;
    for &collider in body.colliders() {
        for pair in narrow_phase.contact_pairs_with(collider) {
            let ours_first = pair.collider1 == collider;
            for manifold in pair.manifolds() {
                let into_body = if ours_first {
                    -manifold.data.normal
                } else {
                    manifold.data.normal
                };
                for point in &manifold.points {
                    if -point.dist > DEEP_CONTACT {
                        return false;
                    }
                    on_ground |= point.dist <= 0.0 && into_body.dot(up) >= cos_limit;
                }
            }
        }
    }
    on_ground
}

/// A loose object's body and what the brake needs to know about its shape.
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    /// The radius it rolls on about its local Y axis; `None` for a shape that does not roll.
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
    /// Characters do not ignore loose objects: a loose box blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the box because the solver treats the
    /// character as infinitely heavy. Rays skip loose boxes because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, half extent, half height or radius that
    /// is not positive and finite, a friction, restitution or damping that is negative or not
    /// finite, a position or velocity that is not finite, or a rotation that is not finite or
    /// whose squared length is more than 2e-4 from 1 (glam's `Quat::is_normalized`).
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

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked to rest. 0 turns the brake off. Default 5°.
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

    /// The steepest ground, radians from level, on which loose objects are braked to rest.
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// Slows each awake rolling loose object that rests on near-flat ground, so it comes to
    /// rest instead of rolling on. Reads the contacts of the step just run and changes
    /// velocities only.
    ///
    /// The strength `g * tan(rest_slope)` is the pull that holds a sliding object on the rest
    /// slope, so ground at or under it stops everything and steeper ground is left alone. Spin
    /// about the shape's axis and travel across the axis are cut at matching rates, which keeps
    /// rolling without slipping while it slows. A shape standing on its end does not roll, so
    /// the travel cut shrinks with the sine of the angle between its axis and up. Tipping, in
    /// the plane of the axis and up, and the velocity along up are untouched.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let Some(up) = (-self.gravity).try_normalize() else {
            return;
        };
        if self.rest_slope <= 0.0 {
            return;
        }
        let decel = self.gravity.length() * self.rest_slope.tan();
        let cos_limit = self.rest_slope.cos();

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get_mut(loose.body) else {
                continue;
            };
            if body.is_sleeping() || !is_braked_ground(&self.narrow_phase, body, up, cos_limit) {
                continue;
            }
            let axis = *body.rotation() * Vec3::Y;
            let spin = body.angvel();
            let along_axis = spin.dot(axis);
            let spin = spin + axis * (shrink(along_axis, decel * dt / radius) - along_axis);
            let mut velocity = body.linvel();
            let across = axis.cross(up);
            let rolls = across.length();
            if rolls > 1e-6 {
                let roll = across / rolls;
                let along_roll = velocity.dot(roll);
                velocity += roll * (shrink(along_roll, decel * dt * rolls) - along_roll);
            }
            body.set_linvel(velocity, false);
            body.set_angvel(spin, false);
        }
    }

    /// How many loose objects are alive.
    pub fn loose_count(&self) -> usize {
        self.loose.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::RayQuery;
    use crate::world::test_support::{TEST_TAG, floor_mesh, slab_mesh};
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

    /// The mass of the body behind `id`; the one place tests reach from an id to its body.
    fn mass_of(world: &PhysicsWorld, id: LooseId) -> f32 {
        world.rigid_body_set[world.loose[&id].body].mass()
    }

    #[test]
    fn a_spawn_reads_back_as_given_before_any_step() {
        let shapes = [
            cuboid(Vec3::new(0.1, 0.2, 0.3)),
            LooseShape::Capsule {
                half_height: 0.2,
                radius: 0.1,
            },
            LooseShape::Cylinder {
                half_height: 0.2,
                radius: 0.1,
            },
        ];
        for shape in shapes {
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
            let mass = mass_of(&world, id);
            assert!(
                (mass - 3.5).abs() <= 1e-4,
                "{shape:?}: the body weighs the stated mass, mass={mass}"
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

    mod capsule_cylinder_and_rest_slope {
        use super::*;
        use crate::world::test_support::slope_mesh;
        use std::f32::consts::{FRAC_PI_2, TAU};

        const CAPSULE_HALF_HEIGHT: f32 = 0.1;
        const CAPSULE_RADIUS: f32 = 0.04;
        const CYLINDER_HALF_HEIGHT: f32 = 0.08;
        const CYLINDER_RADIUS: f32 = 0.05;
        const MASS: f32 = 0.2;
        const BAD_SHAPE_MESSAGE: &str = "half height and radius must be positive and finite";

        fn capsule() -> LooseShape {
            LooseShape::Capsule {
                half_height: CAPSULE_HALF_HEIGHT,
                radius: CAPSULE_RADIUS,
            }
        }

        fn cylinder() -> LooseShape {
            LooseShape::Cylinder {
                half_height: CYLINDER_HALF_HEIGHT,
                radius: CYLINDER_RADIUS,
            }
        }

        fn all_shapes() -> [(&'static str, LooseShape); 3] {
            [
                ("box", cuboid(FLAT_BOX)),
                ("capsule", capsule()),
                ("cylinder", cylinder()),
            ]
        }

        fn radius(shape: LooseShape) -> f32 {
            match shape {
                LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
                LooseShape::Box { .. } => panic!("a box has no roll radius"),
            }
        }

        /// How far the lowest point of `shape` sits below its centre when turned by `rotation`.
        fn drop_below_centre(shape: LooseShape, rotation: Quat) -> f32 {
            let axis_y = (rotation * Vec3::Y).y.abs();
            match shape {
                LooseShape::Box { half_extents } => [Vec3::X, Vec3::Y, Vec3::Z]
                    .into_iter()
                    .zip(half_extents.to_array())
                    .map(|(axis, half)| half * (rotation * axis).y.abs())
                    .sum(),
                LooseShape::Capsule {
                    half_height,
                    radius,
                } => half_height * axis_y + radius,
                LooseShape::Cylinder {
                    half_height,
                    radius,
                } => half_height * axis_y + radius * (1.0 - axis_y * axis_y).max(0.0).sqrt(),
            }
        }

        /// A small seeded generator, so every run draws the same drops and piles.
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

            fn vec(&mut self, limit: f32) -> Vec3 {
                Vec3::new(
                    self.range(-limit, limit),
                    self.range(-limit, limit),
                    self.range(-limit, limit),
                )
            }
        }

        fn ground_speed(state: &LooseState) -> f32 {
            Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z).length()
        }

        /// A capsule of the test size lying across +X on level ground, `above` m clear of the
        /// floor, rolling along +Z at `speed` without slipping.
        fn rolling_capsule(above: f32, speed: f32) -> LooseSpawn {
            LooseSpawn {
                position: Vec3::new(0.0, CAPSULE_RADIUS + above, 0.0),
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                linear_velocity: Vec3::new(0.0, 0.0, speed),
                angular_velocity: Vec3::new(speed / CAPSULE_RADIUS, 0.0, 0.0),
                ..LooseSpawn::new(capsule(), MASS)
            }
        }

        /// A world whose only ground is a plane rising toward +Z at `degrees`, so down the
        /// slope is -Z.
        fn slope_world(degrees: f32) -> PhysicsWorld {
            let rise = 10.0 * degrees.to_radians().tan();
            world_with_floor(&slope_mesh(-10.0, -rise, 10.0, rise))
        }

        /// `shape` resting on the slope at the origin with its axis along X, across the fall
        /// line, a millimetre above the surface.
        fn lying_across_slope(shape: LooseShape, degrees: f32) -> LooseSpawn {
            let angle = degrees.to_radians();
            let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
            LooseSpawn {
                position: normal * (radius(shape) + 0.001),
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                ..LooseSpawn::new(shape, MASS)
            }
        }

        /// Runs `ticks` on a slope of `degrees` and returns the start position and the end
        /// state of a `shape` placed across it.
        fn settle_across_slope(
            world: &mut PhysicsWorld,
            shape: LooseShape,
            degrees: f32,
            ticks: u32,
        ) -> (Vec3, LooseState) {
            let spawn = lying_across_slope(shape, degrees);
            let id = world.spawn_loose(&spawn);

            run(world, ticks);

            (spawn.position, read(world, id))
        }

        /// The deepest overlap, in metres, between any two of `ids`, from a direct shape query
        /// at their current poses.
        fn deepest_pair_overlap(world: &PhysicsWorld, ids: &[LooseId]) -> f32 {
            let colliders: Vec<_> = ids
                .iter()
                .map(|id| {
                    let body = &world.rigid_body_set[world.loose[id].body];
                    &world.collider_set[body.colliders()[0]]
                })
                .collect();
            let mut deepest = 0.0f32;
            for (index, first) in colliders.iter().enumerate() {
                for second in &colliders[index + 1..] {
                    let relative = first.position().inv_mul(second.position());
                    let contact = world
                        .narrow_phase
                        .query_dispatcher()
                        .contact(&relative, first.shape(), second.shape(), 0.0)
                        .expect("box, capsule and cylinder pairs have a contact query");
                    if let Some(contact) = contact {
                        deepest = deepest.max(-contact.dist);
                    }
                }
            }
            deepest
        }

        #[test]
        fn each_shape_comes_to_rest_asleep() {
            for (name, shape) in all_shapes() {
                for drop in 0..8 {
                    let mut rng = Lcg::new(drop);
                    let mut world = world_with_floor(&floor_mesh(0.0));
                    let id = world.spawn_loose(&LooseSpawn {
                        position: Vec3::new(0.0, 1.0, 0.0),
                        linear_velocity: Vec3::new(rng.range(-3.0, 3.0), 0.0, rng.range(-3.0, 3.0)),
                        angular_velocity: rng.vec(15.0),
                        ..LooseSpawn::new(shape, MASS)
                    });

                    run(&mut world, 300);

                    let state = read(&world, id);
                    let bottom = state.position.y - drop_below_centre(shape, state.rotation);
                    assert!(
                        bottom.abs() <= 0.001,
                        "{name} drop {drop}: bottom is {bottom} from the floor, {state:?}"
                    );
                    assert!(
                        state.asleep,
                        "{name} drop {drop}: awake after 5 s, {state:?}"
                    );
                }
            }
        }

        #[test]
        fn a_rolling_capsule_slows_every_tick_and_stops() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&rolling_capsule(0.0, 2.0));
            let mut previous = ground_speed(&read(&world, id));

            for tick in 1..=600 {
                world.step(DT);
                let speed = ground_speed(&read(&world, id));
                // Once the capsule has all but stopped, solver noise lifts the speed by at most
                // 8.8e-5 m/s (measured); while it is moving, the speed never rises at all.
                let noise = if previous > 1e-3 { 0.0 } else { 1e-4 };
                assert!(
                    speed <= previous + noise,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
                previous = speed;
            }

            let state = read(&world, id);
            let travelled = (state.position - Vec3::new(0.0, CAPSULE_RADIUS, 0.0)).length();
            assert!(
                travelled <= 1.5,
                "it rolled {travelled} m before stopping, {state:?}"
            );
            assert!(state.asleep, "it is asleep after 10 s, {state:?}");
        }

        #[test]
        fn the_rest_slope_decides() {
            let rows = [
                (capsule(), 2.0, false),
                (capsule(), 4.9, false),
                (cylinder(), 4.9, false),
                (capsule(), 5.5, true),
                (cylinder(), 10.0, true),
            ];

            for (shape, degrees, rolls) in rows {
                let mut world = slope_world(degrees);

                let (start, state) = settle_across_slope(&mut world, shape, degrees, 300);

                let moved = (state.position - start).length();
                if rolls {
                    let down = start.z - state.position.z;
                    assert!(
                        down > 1.0,
                        "{shape:?} on {degrees} degrees rolled only {down} m down the slope, \
                         {state:?}"
                    );
                } else {
                    assert!(
                        moved < 0.02,
                        "{shape:?} on {degrees} degrees moved {moved} m, {state:?}"
                    );
                    assert!(
                        state.asleep,
                        "{shape:?} on {degrees} degrees is awake, {state:?}"
                    );
                }
            }
        }

        #[test]
        fn a_raised_rest_slope_holds_a_capsule_on_a_steeper_slope() {
            let mut steep_rest = slope_world(8.0);
            steep_rest.set_rest_slope(10.0f32.to_radians());
            let mut default_rest = slope_world(8.0);

            let (start, held) = settle_across_slope(&mut steep_rest, capsule(), 8.0, 300);
            let (_, free) = settle_across_slope(&mut default_rest, capsule(), 8.0, 300);

            let moved = (held.position - start).length();
            assert!(
                moved < 0.02,
                "10 degree rest slope held 8 degrees: {held:?}"
            );
            assert!(held.asleep, "it sleeps on 8 degrees, {held:?}");
            assert!(
                (free.position - start).length() > 1.0,
                "the default rest slope lets 8 degrees roll, {free:?}"
            );
        }

        #[test]
        fn a_rest_slope_of_zero_keeps_a_rolling_capsule_rolling() {
            let mut no_brake = world_with_floor(&floor_mesh(0.0));
            no_brake.set_rest_slope(0.0);
            let rolling = no_brake.spawn_loose(&rolling_capsule(0.0, 2.0));
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let slowing = braked.spawn_loose(&rolling_capsule(0.0, 2.0));

            run(&mut no_brake, 120);
            run(&mut braked, 120);

            let still = read(&no_brake, rolling);
            assert!(
                ground_speed(&still) > 1.0 && !still.asleep,
                "with rest slope 0 the capsule is still rolling after 2 s, {still:?}"
            );
            let stopped = read(&braked, slowing);
            assert!(
                ground_speed(&stopped) < 0.5,
                "with the default rest slope it has nearly stopped, {stopped:?}"
            );
        }

        #[test]
        fn the_rest_slope_defaults_to_five_degrees() {
            let world = PhysicsWorld::new();

            assert!(
                (world.rest_slope() - 5.0f32.to_radians()).abs() <= 1e-6,
                "default rest slope is {}",
                world.rest_slope()
            );
        }

        #[test]
        fn set_rest_slope_reads_back_what_was_set() {
            let mut world = PhysicsWorld::new();

            world.set_rest_slope(0.2);
            let set = world.rest_slope();
            world.set_rest_slope(0.0);
            let off = world.rest_slope();
            let almost_vertical = FRAC_PI_2 - 0.01;
            world.set_rest_slope(almost_vertical);
            let steep = world.rest_slope();

            assert_eq!(set, 0.2);
            assert_eq!(off, 0.0);
            assert_eq!(steep, almost_vertical);
        }

        #[test]
        fn set_rest_slope_rejects_out_of_range() {
            let rows = [
                ("NaN", f32::NAN),
                ("+inf", f32::INFINITY),
                ("-inf", f32::NEG_INFINITY),
                ("negative", -0.1),
                ("just below zero", -1e-6),
                ("pi/2", FRAC_PI_2),
                ("above pi/2", 1.6),
                ("huge", 100.0),
            ];
            let mut world = PhysicsWorld::new();
            let before = world.rest_slope();

            for (name, slope) in rows {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    world.set_rest_slope(slope);
                }));

                assert!(outcome.is_err(), "{name}: the rest slope was accepted");
                assert_eq!(world.rest_slope(), before, "{name}: the slope changed");
            }
        }

        #[test]
        fn the_brake_never_touches_vertical_velocity() {
            for (name, shape) in all_shapes() {
                let spawn = LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    linear_velocity: Vec3::new(1.0, 0.0, 0.5),
                    angular_velocity: Vec3::new(3.0, 0.0, 2.0),
                    ..LooseSpawn::new(shape, MASS)
                };
                let mut braked = world_with_floor(&floor_mesh(0.0));
                let mut free = world_with_floor(&floor_mesh(0.0));
                free.set_rest_slope(0.0);
                let braked_id = braked.spawn_loose(&spawn);
                let free_id = free.spawn_loose(&spawn);
                let mut airborne_ticks = 0;

                for tick in 1..=120 {
                    braked.step(DT);
                    free.step(DT);
                    let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                    let clearance = a.position.y - drop_below_centre(shape, a.rotation);
                    if clearance < 0.02 {
                        break;
                    }
                    airborne_ticks += 1;
                    assert_eq!(
                        a.linear_velocity.y.to_bits(),
                        b.linear_velocity.y.to_bits(),
                        "{name} tick {tick}: vertical velocity differs, {a:?} vs {b:?}"
                    );
                }

                assert!(
                    airborne_ticks >= 5,
                    "{name}: only {airborne_ticks} ticks of free fall were compared"
                );
            }
        }

        #[test]
        fn a_bouncing_rolling_capsule_rebounds_as_high_with_the_brake_as_without() {
            let rebound = |rest_slope: Option<f32>| {
                let mut world = world_with_floor(&floor_mesh(0.0));
                if let Some(slope) = rest_slope {
                    world.set_rest_slope(slope);
                }
                let id = world.spawn_loose(&LooseSpawn {
                    restitution: 0.6,
                    ..rolling_capsule(0.5, 1.0)
                });
                peak_rebound(&mut world, id, CAPSULE_RADIUS)
            };

            let braked = rebound(None);
            let free = rebound(Some(0.0));

            assert!(free > 0.02, "the capsule bounces at all, rebound={free}");
            assert!(
                (braked - free).abs() <= 0.001,
                "braked rebound {braked}, unbraked rebound {free}"
            );
        }

        #[test]
        fn a_sliding_box_is_the_same_with_and_without_the_brake() {
            let spawn = LooseSpawn {
                friction: 0.0,
                position: Vec3::new(0.0, FLAT_BOX.y, 0.0),
                linear_velocity: Vec3::new(3.0, 0.0, 1.0),
                ..LooseSpawn::new(cuboid(FLAT_BOX), MASS)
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
                assert_eq!(bits(&a), bits(&b), "tick {tick}: {a:?} vs {b:?}");
                assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
            }

            let end = read(&braked, braked_id);
            assert!(end.position.x > 0.5, "the box slid on, {end:?}");
        }

        #[test]
        fn a_moving_capsule_in_zero_gravity_is_not_braked() {
            let spawn = rolling_capsule(0.0, 2.0);
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            braked.set_gravity(0.0);
            free.set_gravity(0.0);
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            for tick in 1..=60 {
                braked.step(DT);
                free.step(DT);
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                assert!(
                    a.linear_velocity.is_finite() && a.angular_velocity.is_finite(),
                    "tick {tick}: non-finite velocity, {a:?}"
                );
                assert_eq!(bits(&a), bits(&b), "tick {tick}: {a:?} vs {b:?}");
            }
        }

        #[test]
        fn a_capsule_rolling_on_a_resting_box_stops_on_it() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let slab = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.2, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(1.0, 0.2, 3.0)), 20.0)
            });
            run(&mut world, 120);
            assert!(read(&world, slab).asleep, "the slab settles first");
            let start = Vec3::new(0.0, 0.4 + CAPSULE_RADIUS, -1.5);
            // 1 m/s: a faster roll presses deeper into the box, and a contact deeper than
            // 5 mm is a separation the brake leaves alone.
            let id = world.spawn_loose(&LooseSpawn {
                position: start,
                ..rolling_capsule(0.0, 1.0)
            });

            run(&mut world, 600);

            let state = read(&world, id);
            assert!(
                (state.position - start).length() <= 1.5,
                "it rolled on past the brake, {state:?}"
            );
            assert!(
                state.position.y > 0.4,
                "it is still on top of the slab, {state:?}"
            );
            assert!(state.asleep, "it sleeps on the slab, {state:?}");
        }

        #[test]
        fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
            for degrees in [10.0f32, 15.0, 20.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let rotation = Quat::from_rotation_z(degrees.to_radians());
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, drop_below_centre(cylinder(), rotation) + 0.0005, 0.0),
                    rotation,
                    ..LooseSpawn::new(cylinder(), MASS)
                });

                run(&mut world, 600);

                let state = read(&world, id);
                let upright = (state.rotation * Vec3::Y).y.abs();
                let standing = upright >= 0.5f32.to_radians().cos();
                let lying = upright <= 0.5f32.to_radians().sin();
                assert!(
                    standing || lying,
                    "{degrees} degrees: stuck at an angle, {state:?}"
                );
                let bottom = state.position.y - drop_below_centre(cylinder(), state.rotation);
                assert!(
                    bottom.abs() <= 0.001,
                    "{degrees} degrees: bottom is {bottom} from the floor, {state:?}"
                );
                assert!(
                    state.asleep,
                    "{degrees} degrees: awake after 10 s, {state:?}"
                );
            }
        }

        #[test]
        fn a_shape_just_above_the_floor_is_not_braked() {
            let spawn = rolling_capsule(0.019, 2.0);
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            run(&mut braked, 2);
            run(&mut free, 2);

            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(bits(&a), bits(&b), "{a:?} vs {b:?}");
            assert!(
                a.position.y - CAPSULE_RADIUS > 0.005,
                "the capsule is still clear of the floor, {a:?}"
            );
        }

        #[test]
        fn the_brake_spares_overlapping_bodies() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let side = |z: f32| LooseSpawn {
                position: Vec3::new(0.0, CAPSULE_RADIUS, z),
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                ..LooseSpawn::new(capsule(), MASS)
            };
            let ids = [
                world.spawn_loose(&side(-0.035)),
                world.spawn_loose(&side(0.035)),
            ];

            run(&mut world, 300);

            let [a, b] = ids.map(|id| read(&world, id));
            let overlap = 2.0 * CAPSULE_RADIUS - capsule_axis_distance(&a, &b);
            assert!(overlap <= 0.005, "they end {overlap} m deep in each other");
            for (state, start_z) in [(a, -0.035), (b, 0.035)] {
                assert!(state.asleep, "{state:?}");
                assert!(
                    (state.position - Vec3::new(0.0, CAPSULE_RADIUS, start_z)).length() < 0.05,
                    "the capsule was shoved far from its spawn, {state:?}"
                );
            }
        }

        /// The distance between the axis segments of two test capsules.
        fn capsule_axis_distance(first: &LooseState, second: &LooseState) -> f32 {
            let ends = |state: &LooseState| {
                let half = state.rotation * Vec3::Y * CAPSULE_HALF_HEIGHT;
                (state.position - half, state.position + half)
            };
            let ((p1, q1), (p2, q2)) = (ends(first), ends(second));
            let (d1, d2, offset) = (q1 - p1, q2 - p2, p1 - p2);
            let (len1, len2) = (d1.dot(d1), d2.dot(d2));
            let (along, cross, toward) = (d1.dot(offset), d1.dot(d2), d2.dot(offset));
            let denom = len1 * len2 - cross * cross;
            let mut on_first = if denom > 1e-9 {
                ((cross * toward - along * len2) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut on_second = (cross * on_first + toward) / len2;
            if on_second < 0.0 {
                on_second = 0.0;
                on_first = (-along / len1).clamp(0.0, 1.0);
            } else if on_second > 1.0 {
                on_second = 1.0;
                on_first = ((cross - along) / len1).clamp(0.0, 1.0);
            }
            ((p1 + d1 * on_first) - (p2 + d2 * on_second)).length()
        }

        fn spawn_pile(world: &mut PhysicsWorld, seed: u64) -> Vec<(LooseId, LooseShape)> {
            let mut rng = Lcg::new(seed);
            let shapes = all_shapes();
            (0..20)
                .map(|i| {
                    let (_, shape) = shapes[i % 3];
                    let axis = Vec3::new(1.0, rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
                    let spawn = LooseSpawn {
                        position: Vec3::new(
                            rng.range(-0.5, 0.5),
                            0.3 + 0.3 * i as f32,
                            rng.range(-0.5, 0.5),
                        ),
                        rotation: Quat::from_axis_angle(axis.normalize(), rng.range(0.0, TAU)),
                        linear_velocity: Vec3::new(rng.range(-0.5, 0.5), 0.0, rng.range(-0.5, 0.5)),
                        angular_velocity: rng.vec(5.0),
                        ..LooseSpawn::new(shape, MASS)
                    };
                    (world.spawn_loose(&spawn), shape)
                })
                .collect()
        }

        #[test]
        fn a_pile_of_every_shape_settles() {
            for seed in [1, 2, 3, 4] {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let pile = spawn_pile(&mut world, seed);

                run(&mut world, 600);

                for (id, shape) in &pile {
                    let state = read(&world, *id);
                    assert!(state.asleep, "seed {seed}: {id:?} is awake, {state:?}");
                    let floor_depth = drop_below_centre(*shape, state.rotation) - state.position.y;
                    assert!(
                        floor_depth <= 0.001,
                        "seed {seed}: {id:?} is {floor_depth} m into the floor, {state:?}"
                    );
                }
                let ids: Vec<LooseId> = pile.iter().map(|(id, _)| *id).collect();
                let deepest = deepest_pair_overlap(&world, &ids);
                assert!(
                    deepest <= 0.005,
                    "seed {seed}: objects overlap by {deepest} m"
                );
            }
        }

        #[test]
        fn the_same_pile_twice_ends_bit_equal() {
            let mut first = world_with_floor(&floor_mesh(0.0));
            let mut second = world_with_floor(&floor_mesh(0.0));
            let first_pile = spawn_pile(&mut first, 7);
            let second_pile = spawn_pile(&mut second, 7);

            for tick in 1..=600 {
                first.step(DT);
                second.step(DT);
                for ((a_id, _), (b_id, _)) in first_pile.iter().zip(&second_pile) {
                    let (a, b) = (read(&first, *a_id), read(&second, *b_id));
                    assert_eq!(
                        bits(&a),
                        bits(&b),
                        "tick {tick}, {a_id:?}: state bits differ"
                    );
                    assert_eq!(a.asleep, b.asleep, "tick {tick}, {a_id:?}: asleep differs");
                }
            }

            let (id, _) = first_pile[19];
            assert!(read(&first, id).position.y < 1.0, "the pile fell");
        }

        #[test]
        fn spawn_rejects_a_bad_capsule_or_cylinder() {
            let mut rows = Vec::new();
            for kind in ["capsule", "cylinder"] {
                for field in ["half height", "radius"] {
                    for (name, value) in BAD_POSITIVE {
                        let (half_height, radius) = if field == "radius" {
                            (0.1, value)
                        } else {
                            (value, 0.05)
                        };
                        let shape = if kind == "capsule" {
                            LooseShape::Capsule {
                                half_height,
                                radius,
                            }
                        } else {
                            LooseShape::Cylinder {
                                half_height,
                                radius,
                            }
                        };
                        rows.push((
                            format!("{name} {kind} {field}"),
                            LooseSpawn::new(shape, 1.0),
                        ));
                    }
                }
            }

            assert_rows_rejected(&rows, BAD_SHAPE_MESSAGE);
        }

        mod only_rolling_is_braked {
            use super::*;
            use rapier3d::prelude::CoefficientCombineRule;

            /// Spawns `spawn` with a contact friction of 0 against any surface, so only the
            /// brake can change its velocity along the ground.
            fn spawn_frictionless(world: &mut PhysicsWorld, spawn: &LooseSpawn) -> LooseId {
                let id = world.spawn_loose(&LooseSpawn {
                    friction: 0.0,
                    ..*spawn
                });
                let handle = world.rigid_body_set[world.loose[&id].body].colliders()[0];
                world.collider_set[handle].set_friction_combine_rule(CoefficientCombineRule::Min);
                id
            }

            /// Runs `spawn` for `ticks` in a default-slope world and a slope-0 world and asserts
            /// its velocity along X is bit-equal in both every tick. Spin about the shape's own
            /// axis is braked on any ground, so the rest of the state may differ by solver
            /// noise. Stops comparing once the shape's axis has tipped 1 degree from where it
            /// started, since a tipped shape rolls and is braked as one. Returns the ticks
            /// compared and the last compared state of the default-slope world.
            fn assert_brake_changes_nothing(
                spawn: &LooseSpawn,
                ticks: u32,
                tolerance: f32,
            ) -> (u32, LooseState) {
                let mut braked = world_with_floor(&floor_mesh(0.0));
                let mut free = world_with_floor(&floor_mesh(0.0));
                free.set_rest_slope(0.0);
                let braked_id = spawn_frictionless(&mut braked, spawn);
                let free_id = spawn_frictionless(&mut free, spawn);

                let start_axis = spawn.rotation * Vec3::Y;
                let mut compared = 0;
                let mut last = read(&braked, braked_id);
                for tick in 1..=ticks {
                    braked.step(DT);
                    free.step(DT);
                    let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                    if (a.rotation * Vec3::Y).dot(start_axis) < 1.0f32.to_radians().cos() {
                        break;
                    }
                    assert!(
                        a.linear_velocity.is_finite() && a.angular_velocity.is_finite(),
                        "tick {tick}: non-finite state, {a:?}"
                    );
                    assert!(
                        (a.linear_velocity.x - b.linear_velocity.x).abs() <= tolerance,
                        "tick {tick}: {a:?} vs {b:?}"
                    );
                    compared += 1;
                    last = a;
                }
                (compared, last)
            }

            #[test]
            fn a_capsule_sliding_along_its_own_axis_is_not_braked() {
                let spawn = LooseSpawn {
                    position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
                    rotation: Quat::from_rotation_z(FRAC_PI_2),
                    linear_velocity: Vec3::new(2.0, 0.0, 0.0),
                    ..LooseSpawn::new(capsule(), MASS)
                };

                let (compared, end) = assert_brake_changes_nothing(&spawn, 60, 0.0);

                assert_eq!(compared, 60, "the lying capsule stays lying");
                assert!(
                    end.linear_velocity.x > 1.9,
                    "the capsule is still sliding along its axis, {end:?}"
                );
            }

            #[test]
            fn a_standing_capsule_or_cylinder_sliding_sideways_is_not_braked() {
                for (name, shape, half_height) in [
                    ("capsule", capsule(), CAPSULE_HALF_HEIGHT + CAPSULE_RADIUS),
                    ("cylinder", cylinder(), CYLINDER_HALF_HEIGHT),
                ] {
                    let spawn = LooseSpawn {
                        position: Vec3::new(0.0, half_height, 0.0),
                        linear_velocity: Vec3::new(2.0, 0.0, 0.0),
                        ..LooseSpawn::new(shape, MASS)
                    };

                    // Solver noise leaves a standing shape up to about 0.01 degrees off vertical,
                    // so its travel is cut by well under 1e-4 m/s; a cut along an arbitrary
                    // horizontal direction would be 0.026 m/s.
                    let (compared, end) = assert_brake_changes_nothing(&spawn, 60, 1e-4);

                    assert!(
                        compared >= 20,
                        "the standing {name} was compared for only {compared} ticks"
                    );
                    assert!(
                        end.linear_velocity.x > 1.9,
                        "the standing {name} is still sliding, {end:?}"
                    );
                }
            }

            /// Two capsules lying along X, end to end and overlapping by `overlap` m, on the
            /// floor; the first rolls along +Z.
            fn end_to_end_capsules(overlap: f32) -> [LooseSpawn; 2] {
                let reach = 2.0 * (CAPSULE_HALF_HEIGHT + CAPSULE_RADIUS) - overlap;
                let lying = |x: f32| LooseSpawn {
                    position: Vec3::new(x, CAPSULE_RADIUS, 0.0),
                    rotation: Quat::from_rotation_z(FRAC_PI_2),
                    ..LooseSpawn::new(capsule(), MASS)
                };
                [
                    LooseSpawn {
                        linear_velocity: Vec3::new(0.0, 0.0, 1.0),
                        angular_velocity: Vec3::new(1.0 / CAPSULE_RADIUS, 0.0, 0.0),
                        ..lying(0.0)
                    },
                    lying(reach),
                ]
            }

            /// The first capsule's state bits after each of the first `ticks` ticks, in worlds
            /// with the default rest slope and with 0.
            fn first_capsule_bits(overlap: f32, ticks: usize) -> (Vec<[u32; 13]>, Vec<[u32; 13]>) {
                let run_world = |rest_slope: Option<f32>| {
                    let mut world = world_with_floor(&floor_mesh(0.0));
                    if let Some(slope) = rest_slope {
                        world.set_rest_slope(slope);
                    }
                    let ids = end_to_end_capsules(overlap).map(|spawn| world.spawn_loose(&spawn));
                    (0..ticks)
                        .map(|_| {
                            world.step(DT);
                            bits(&read(&world, ids[0]))
                        })
                        .collect::<Vec<_>>()
                };
                (run_world(None), run_world(Some(0.0)))
            }

            #[test]
            fn a_deep_contact_with_a_second_body_stops_the_brake_on_ground() {
                let (braked, free) = first_capsule_bits(0.01, 2);

                assert_eq!(braked, free, "the overlapped capsule was braked");
            }

            #[test]
            fn the_same_capsules_without_the_overlap_are_braked() {
                let (braked, free) = first_capsule_bits(-0.1, 2);

                assert_ne!(braked, free, "a separated rolling capsule is braked");
            }

            /// The brake's strength in m/s², `g * tan(5 degrees)`.
            fn default_decel() -> f32 {
                18.0 * 5.0f32.to_radians().tan()
            }

            #[test]
            fn a_capsule_that_is_first_in_its_contact_pair_is_braked() {
                let mut world = PhysicsWorld::new();
                let id = world.spawn_loose(&rolling_capsule(0.0, 2.0));
                world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
                let handle = world.rigid_body_set[world.loose[&id].body].colliders()[0];

                world.step(DT);

                let first = world
                    .narrow_phase
                    .contact_pairs_with(handle)
                    .any(|pair| pair.collider1 == handle);
                assert!(
                    first,
                    "the loose capsule is collider1 of its pair with the floor"
                );
                run(&mut world, 599);
                let state = read(&world, id);
                let travelled = (state.position - Vec3::new(0.0, CAPSULE_RADIUS, 0.0)).length();
                assert!(travelled <= 1.5, "it rolled on past the brake, {state:?}");
                assert!(state.asleep, "it sleeps, {state:?}");
            }

            #[test]
            fn the_spin_cut_per_tick_is_the_decel_over_the_radius() {
                let spawn = LooseSpawn {
                    position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
                    rotation: Quat::from_rotation_z(FRAC_PI_2),
                    angular_velocity: Vec3::new(10.0, 0.0, 0.0),
                    ..LooseSpawn::new(capsule(), MASS)
                };
                let mut braked = world_with_floor(&floor_mesh(0.0));
                let mut free = world_with_floor(&floor_mesh(0.0));
                free.set_rest_slope(0.0);
                let braked_id = spawn_frictionless(&mut braked, &spawn);
                let free_id = spawn_frictionless(&mut free, &spawn);
                let expected = default_decel() * DT / CAPSULE_RADIUS;
                let (mut braked_before, mut free_before) = (10.0f32, 10.0f32);

                for tick in 1..=8 {
                    braked.step(DT);
                    free.step(DT);
                    let braked_spin = read(&braked, braked_id).angular_velocity.x;
                    let free_spin = read(&free, free_id).angular_velocity.x;
                    if tick >= 3 {
                        let cut = braked_before - braked_spin;
                        assert!(
                            (cut - expected).abs() <= 5e-3,
                            "tick {tick}: spin fell by {cut}, expected {expected}"
                        );
                    }
                    assert!(
                        (free_before - free_spin).abs() <= 1e-2,
                        "tick {tick}: spin fell by {} with the brake off",
                        free_before - free_spin
                    );
                    (braked_before, free_before) = (braked_spin, free_spin);
                }
            }

            #[test]
            fn the_travel_cut_scales_with_the_sine_of_the_axis_tilt() {
                let spawn = LooseSpawn {
                    position: Vec3::new(0.0, 0.5 * CAPSULE_HALF_HEIGHT + CAPSULE_RADIUS, 0.0),
                    rotation: Quat::from_rotation_z(-60.0f32.to_radians()),
                    linear_velocity: Vec3::new(0.0, 0.0, 2.0),
                    ..LooseSpawn::new(capsule(), MASS)
                };
                let mut braked = world_with_floor(&floor_mesh(0.0));
                let mut free = world_with_floor(&floor_mesh(0.0));
                free.set_rest_slope(0.0);
                let braked_id = spawn_frictionless(&mut braked, &spawn);
                let free_id = spawn_frictionless(&mut free, &spawn);
                let (mut braked_before, mut free_before) = (2.0f32, 2.0f32);

                let mut tilted_ticks_braked = 0;

                for tick in 1..=6 {
                    braked.step(DT);
                    free.step(DT);
                    let state = read(&braked, braked_id);
                    let braked_z = state.linear_velocity.z;
                    let free_z = read(&free, free_id).linear_velocity.z;
                    let sine = (state.rotation * Vec3::Y).cross(Vec3::Y).length();
                    let expected = default_decel() * DT * sine;
                    let extra_cut = (free_z - free_before) - (braked_z - braked_before);
                    // The shape falls over from its end, so the brake only starts once it
                    // touches down; before that the two worlds agree.
                    let braked_now = (extra_cut - expected).abs() <= 1e-4;
                    assert!(
                        braked_now || extra_cut.abs() <= 1e-6,
                        "tick {tick}: the brake cut {extra_cut} m/s, expected 0 or {expected} \
                         at sine {sine}"
                    );
                    if braked_now && sine < 0.999 {
                        tilted_ticks_braked += 1;
                    }
                    (braked_before, free_before) = (braked_z, free_z);
                }

                assert!(
                    tilted_ticks_braked >= 2,
                    "only {tilted_ticks_braked} tilted ticks were braked"
                );
            }

            #[test]
            fn the_brake_follows_gravity_not_world_y() {
                let degrees = 30.0f32;
                let angle = degrees.to_radians();
                let mut world = slope_world(degrees);
                let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
                world.gravity = -normal * 18.0;
                let along_slope = Vec3::new(0.0, angle.sin(), angle.cos());
                let spawn = LooseSpawn {
                    linear_velocity: along_slope * 2.0,
                    angular_velocity: Vec3::new(2.0 / CAPSULE_RADIUS, 0.0, 0.0),
                    ..lying_across_slope(capsule(), degrees)
                };
                let id = world.spawn_loose(&spawn);

                run(&mut world, 600);

                let state = read(&world, id);
                assert!(
                    (state.position - spawn.position).length() <= 1.5,
                    "it rolled on past the brake, {state:?}"
                );
                assert!(state.asleep, "it sleeps on the tilted floor, {state:?}");
            }
        }

        #[test]
        fn a_capsule_and_a_cylinder_rest_at_their_stated_size() {
            let upright = Quat::IDENTITY;
            let lying = Quat::from_rotation_z(FRAC_PI_2);
            let rows = [
                ("upright capsule", capsule(), upright, 0.14),
                ("lying capsule", capsule(), lying, 0.04),
                ("upright cylinder", cylinder(), upright, 0.08),
                ("lying cylinder", cylinder(), lying, 0.05),
            ];

            for (name, shape, rotation, rest_y) in rows {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, rest_y + 0.01, 0.0),
                    rotation,
                    ..LooseSpawn::new(shape, MASS)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                assert!(
                    (state.position.y - rest_y).abs() <= 0.001,
                    "{name}: rests at y={}, expected {rest_y}",
                    state.position.y
                );
                assert!(state.asleep, "{name}: awake after 5 s, {state:?}");
            }
        }
    }
}
