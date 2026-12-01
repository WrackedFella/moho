use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, NarrowPhase, Pose, RigidBodyBuilder, RigidBodyHandle, RigidBodySet,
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

    /// The radius a shape rolls on; `None` for a box, which does not roll.
    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
        }
    }
}

/// Steepest ground, radians from level, on which loose objects are braked to rest: 5 degrees.
pub const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// Deepest contact point, m, at which a body still counts as resting rather than being pushed
/// out of another. Braking a body deeper than this would freeze the overlap: the brake would
/// zero the velocity the solver uses to separate the two.
const DEEP_CONTACT: f32 = 0.005;

/// A loose object's engine handle and what the rolling brake needs to know about it.
pub(super) struct Loose {
    body: RigidBodyHandle,
    /// The radius the shape rolls on; `None` for a box.
    roll_radius: Option<f32>,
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

/// `value` moved toward zero by `amount`, stopping at zero.
fn shrink(value: f32, amount: f32) -> f32 {
    value.signum() * (value.abs() - amount).max(0.0)
}

impl PhysicsWorld {
    /// Drop a loose object into the world and return its id.
    ///
    /// The object advances inside [`PhysicsWorld::step`] under the world's gravity.
    ///
    /// A capsule or cylinder rolls, so each step brakes it while it touches ground within
    /// [`PhysicsWorld::rest_slope`] of level: rolling there slows to a stop, and on steeper
    /// ground nothing is braked. A box is never braked.
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, half extent, half height or radius
    /// that is not positive and finite, a friction, restitution or damping that is negative or
    /// not finite, a position or velocity that is not finite, or a rotation that is not finite
    /// or whose squared length is more than 2e-4 from 1 (glam's `Quat::is_normalized`).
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
    /// to rest. 0 turns the brake off. The default is [`DEFAULT_REST_SLOPE`], 5 degrees.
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

    /// The current rest slope; see [`Self::set_rest_slope`].
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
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

    /// Slow every awake rolling object that rests on near-flat ground, in id order.
    ///
    /// Reads the contacts the step just computed and changes velocities only, never waking a
    /// sleeping body. The pull `g * tan(rest slope)` is exactly what holds a sliding object on
    /// the rest slope, so on steeper ground nothing is braked and objects roll down. Spin about
    /// the axis and travel across it are cut together at matching rates, keeping `v = ω r` while
    /// both reach zero. Motion in the plane of the axis and up is not braked, so a shape tipping
    /// over an edge cannot freeze part-way.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let Some(up) = (-self.gravity).try_normalize() else {
            return;
        };
        if self.rest_slope <= 0.0 {
            return;
        }
        let pull = self.gravity.length() * self.rest_slope.tan();
        let min_alignment = self.rest_slope.cos();

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let handle = loose.body;
            let body = &self.rigid_body_set[handle];
            if body.is_sleeping()
                || !Self::rests_on_near_flat_ground(
                    &self.rigid_body_set,
                    &self.narrow_phase,
                    handle,
                    up,
                    min_alignment,
                )
            {
                continue;
            }
            let axis = body.rotation() * Vec3::Y;
            let (mut linvel, mut angvel) = (body.linvel(), body.angvel());
            let spin = angvel.dot(axis);
            angvel += axis * (shrink(spin, pull * dt / radius) - spin);
            if let Some(across) = axis.cross(up).try_normalize() {
                let speed = linvel.dot(across);
                linvel += across * (shrink(speed, pull * dt) - speed);
            }
            let body = &mut self.rigid_body_set[handle];
            body.set_linvel(linvel, false);
            body.set_angvel(angvel, false);
        }
    }

    /// Whether the body touches ground within the rest slope of level and is not being pushed
    /// out of an overlap deeper than [`DEEP_CONTACT`]. A contact is near flat when its normal is
    /// at least `min_alignment` (the cosine of the rest slope) along `up`.
    fn rests_on_near_flat_ground(
        bodies: &RigidBodySet,
        narrow_phase: &NarrowPhase,
        body: RigidBodyHandle,
        up: Vec3,
        min_alignment: f32,
    ) -> bool {
        let mut on_ground = false;
        for &collider in bodies[body].colliders() {
            for pair in narrow_phase.contact_pairs_with(collider) {
                // A manifold normal points from collider 1 to collider 2, so it points out of
                // the body when the body is collider 1: flip it to point into the body.
                let into_body_sign = if pair.collider1 == collider {
                    -1.0
                } else {
                    1.0
                };
                for manifold in pair.manifolds() {
                    let into_body = manifold.data.normal * into_body_sign;
                    let flat = into_body.dot(up) >= min_alignment;
                    for point in &manifold.points {
                        if point.dist < -DEEP_CONTACT {
                            return false;
                        }
                        on_ground |= flat && point.dist <= 0.0;
                    }
                }
            }
        }
        on_ground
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
        for shape in [cuboid(Vec3::new(0.1, 0.2, 0.3)), CAPSULE, CYLINDER] {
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
            let mass = world.rigid_body_set[world.loose[&id].body].mass();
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

    use crate::world::test_support::slope_mesh;
    use std::f32::consts::{FRAC_PI_2, PI};

    /// A small deterministic generator (an LCG), so every drop is the same on every machine.
    struct Seeded(u64);

    impl Seeded {
        fn unit(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let top = u16::try_from(self.0 >> 48).expect("a 48-bit shift leaves 16 bits");
            f32::from(top) / 65_536.0
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        fn vec(&mut self, extent: f32) -> Vec3 {
            Vec3::new(
                self.range(-extent, extent),
                self.range(-extent, extent),
                self.range(-extent, extent),
            )
        }
    }

    const CAPSULE_RADIUS: f32 = 0.04;
    const CYLINDER_RADIUS: f32 = 0.05;
    const CAPSULE: LooseShape = LooseShape::Capsule {
        half_height: 0.1,
        radius: CAPSULE_RADIUS,
    };
    const CYLINDER: LooseShape = LooseShape::Cylinder {
        half_height: 0.08,
        radius: CYLINDER_RADIUS,
    };

    /// How far the lowest point of `shape` posed at `rotation` hangs below its centre.
    fn depth_below_centre(shape: LooseShape, rotation: Quat) -> f32 {
        match shape {
            LooseShape::Box { half_extents } => {
                (rotation * Vec3::X).y.abs() * half_extents.x
                    + (rotation * Vec3::Y).y.abs() * half_extents.y
                    + (rotation * Vec3::Z).y.abs() * half_extents.z
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => (rotation * Vec3::Y).y.abs() * half_height + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let along = (rotation * Vec3::Y).y.abs();
                along * half_height + (1.0 - along * along).max(0.0).sqrt() * radius
            }
        }
    }

    /// The height of the lowest point of the object, the floor being at y = 0.
    fn bottom(shape: LooseShape, state: &LooseState) -> f32 {
        state.position.y - depth_below_centre(shape, state.rotation)
    }

    /// A body lying on its side: its local Y along world X, so it rolls along z.
    fn lying() -> Quat {
        Quat::from_rotation_z(FRAC_PI_2)
    }

    fn rolling_capsule(speed: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / CAPSULE_RADIUS, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    /// Ground that falls away toward +z at `degrees`, through y = 0 at z = 0.
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = 10.0 * degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, rise, 10.0, -rise))
    }

    /// `shape` lying across that slope with its axis along x, touching the ground at z = 0.
    fn across_the_slope(shape: LooseShape, radius: f32, degrees: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, radius / degrees.to_radians().cos(), 0.0),
            rotation: lying(),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        let shapes = [
            ("box", cuboid(FLAT_BOX), 11),
            ("capsule", CAPSULE, 12),
            ("cylinder", CYLINDER, 13),
        ];

        for (name, shape, seed) in shapes {
            let mut random = Seeded(seed);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let sideways = random.vec(3.0);
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    linear_velocity: Vec3::new(sideways.x, 0.0, sideways.z),
                    angular_velocity: random.vec(15.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let low = bottom(shape, &state);
                assert!(
                    low.abs() <= 0.001,
                    "{name} drop {drop}: bottom is {low} from the floor, state {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: not asleep, {state:?}");
            }
        }
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        // Below this horizontal speed the capsule is at rest and only solver jitter remains.
        const REST_SPEED: f32 = 1e-3;
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule(2.0));
        let mut previous = read(&world, id).linear_velocity.length();

        for tick in 1..=300 {
            world.step(DT);
            let speed = read(&world, id).linear_velocity.with_y(0.0).length();
            if previous > REST_SPEED {
                assert!(
                    speed <= previous + 1e-6,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
            } else {
                assert!(
                    speed <= REST_SPEED,
                    "tick {tick}: speed {speed} after coming to rest"
                );
            }
            previous = speed;
        }

        let state = read(&world, id);
        assert!(state.asleep, "the capsule is at rest, {state:?}");
        let travelled = state.position.z;
        assert!(
            (0.5..=1.5).contains(&travelled),
            "it rolled a while but stopped within 1.5 m, travelled {travelled}"
        );
    }

    #[test]
    fn the_rest_slope_decides() {
        let rows = [
            ("capsule", CAPSULE, CAPSULE_RADIUS, 2.0, false),
            ("capsule", CAPSULE, CAPSULE_RADIUS, 4.9, false),
            ("cylinder", CYLINDER, CYLINDER_RADIUS, 4.9, false),
            ("capsule", CAPSULE, CAPSULE_RADIUS, 5.5, true),
            ("cylinder", CYLINDER, CYLINDER_RADIUS, 10.0, true),
        ];

        for (name, shape, radius, degrees, rolls) in rows {
            let mut world = slope_world(degrees);
            let spawn = across_the_slope(shape, radius, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = state.position.distance(spawn.position);
            if rolls {
                assert!(
                    moved > 1.0,
                    "{name} on {degrees} degrees rolled only {moved} m"
                );
                let down = state.position.z - spawn.position.z;
                assert!(
                    down > 1.0,
                    "{name} on {degrees} degrees rolled {down} m down the slope"
                );
            } else {
                assert!(moved < 0.02, "{name} on {degrees} degrees moved {moved} m");
                assert!(
                    state.asleep,
                    "{name} on {degrees} degrees is not asleep, {state:?}"
                );
            }
        }
    }

    #[test]
    fn the_default_rest_slope_is_five_degrees() {
        let world = PhysicsWorld::new();

        let slope = world.rest_slope();

        assert!(
            (slope - 5.0_f32.to_radians()).abs() <= 1e-6,
            "slope={slope}"
        );
        assert_eq!(slope.to_bits(), DEFAULT_REST_SLOPE.to_bits());
    }

    #[test]
    fn a_raised_rest_slope_holds_a_capsule_on_8_degrees() {
        let mut world = slope_world(8.0);
        world.set_rest_slope(10.0_f32.to_radians());
        let spawn = across_the_slope(CAPSULE, CAPSULE_RADIUS, 8.0);
        let id = world.spawn_loose(&spawn);

        run(&mut world, 300);

        let held = read(&world, id);
        assert!(
            held.asleep && held.position.distance(spawn.position) < 0.02,
            "the capsule rests on 8 degrees with a 10 degree rest slope, {held:?}"
        );
    }

    #[test]
    fn a_zero_rest_slope_lets_a_capsule_keep_rolling() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(0.0);
        let id = world.spawn_loose(&rolling_capsule(2.0));

        run(&mut world, 120);

        let still = read(&world, id);
        assert!(
            !still.asleep && still.linear_velocity.length() > 1.5,
            "with no brake the capsule keeps rolling, {still:?}"
        );
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let rows = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.1),
            ("a right angle", FRAC_PI_2),
            ("past a right angle", 2.0),
        ];

        for (name, slope) in rows {
            let mut world = PhysicsWorld::new();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            assert!(outcome.is_err(), "{name}: the slope was accepted");
        }
    }

    #[test]
    fn set_rest_slope_accepts_zero_and_just_under_a_right_angle() {
        let mut world = PhysicsWorld::new();

        world.set_rest_slope(0.0);
        let off = world.rest_slope();
        world.set_rest_slope(FRAC_PI_2 - 0.01);
        let steep = world.rest_slope();

        assert_eq!(off, 0.0);
        assert_eq!(steep, FRAC_PI_2 - 0.01);
    }

    /// Vertical velocity after each tick of a drop, until the object first touches the floor.
    fn fall_until_contact(shape: LooseShape, rest_slope: f32) -> Vec<u32> {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(rest_slope);
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 1.0, 0.0),
            linear_velocity: Vec3::new(1.0, 0.0, 0.5),
            angular_velocity: Vec3::new(3.0, 1.0, -2.0),
            ..LooseSpawn::new(shape, 0.2)
        });
        let mut vertical = Vec::new();
        for _ in 0..120 {
            world.step(DT);
            let state = read(&world, id);
            vertical.push(state.linear_velocity.y.to_bits());
            if bottom(shape, &state) <= 0.0 {
                break;
            }
        }
        vertical
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        for (name, shape) in [
            ("box", cuboid(FLAT_BOX)),
            ("capsule", CAPSULE),
            ("cylinder", CYLINDER),
        ] {
            let braked = fall_until_contact(shape, DEFAULT_REST_SLOPE);
            let free = fall_until_contact(shape, 0.0);

            assert!(braked.len() > 10, "{name}: it fell for a while");
            assert_eq!(braked, free, "{name}: vertical velocity differs");
        }
    }

    /// Vertical velocity after each of 90 ticks of a flat capsule dropped from 1 m with
    /// restitution 0.5 and no sideways motion or spin.
    fn bounce_velocities(rest_slope: f32) -> Vec<f32> {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(rest_slope);
        let id = world.spawn_loose(&LooseSpawn {
            restitution: 0.5,
            position: Vec3::new(0.0, 1.0, 0.0),
            rotation: lying(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });
        (0..90)
            .map(|_| {
                world.step(DT);
                read(&world, id).linear_velocity.y
            })
            .collect()
    }

    #[test]
    fn the_brake_leaves_a_bounce_alone() {
        // The capsule lands at tick 20 and the first bounce peaks as v.y crosses zero at tick 27;
        // the two runs are bit-equal through tick 35. After that the brake legitimately cuts the
        // spin and sideways drift the landing left, which feeds back into v.y at the ULP level
        // and lets the braked capsule sleep, so later ticks only have to stay close.
        const BIT_EQUAL_TICKS: usize = 35;
        let braked = bounce_velocities(DEFAULT_REST_SLOPE);
        let free = bounce_velocities(0.0);

        let rebound = braked.iter().copied().fold(f32::MIN, f32::max);
        assert!(rebound > 1.0, "the capsule bounced up at {rebound} m/s");
        let (braked_early, braked_late) = braked.split_at(BIT_EQUAL_TICKS);
        let (free_early, free_late) = free.split_at(BIT_EQUAL_TICKS);
        let braked_bits: Vec<u32> = braked_early.iter().map(|v| v.to_bits()).collect();
        let free_bits: Vec<u32> = free_early.iter().map(|v| v.to_bits()).collect();
        assert_eq!(braked_bits, free_bits, "vertical velocity differs per tick");
        for (tick, (b, f)) in braked_late.iter().zip(free_late).enumerate() {
            assert!(
                (b - f).abs() <= 1e-3,
                "tick {}: braked v.y {b} strays from free v.y {f}",
                tick + BIT_EQUAL_TICKS + 1
            );
        }
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        for degrees in [10.0_f32, 15.0, 20.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let rotation = Quat::from_rotation_z(degrees.to_radians());
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, depth_below_centre(CYLINDER, rotation) + 0.0005, 0.0),
                rotation,
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let axis_tilt = angle_from_vertical_degrees(state.rotation * Vec3::Y);
            let standing = axis_tilt <= 1.0 || axis_tilt >= 179.0;
            let lying_down = (axis_tilt - 90.0).abs() <= 1.0;
            assert!(
                standing || lying_down,
                "released at {degrees} degrees it froze at {axis_tilt}, {state:?}"
            );
            assert!(
                state.asleep,
                "released at {degrees} degrees it is not asleep, {state:?}"
            );
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let after_two_ticks = |rest_slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, CAPSULE_RADIUS + 0.019, 0.0),
                ..rolling_capsule(2.0)
            });
            run(&mut world, 2);
            bits(&read(&world, id))
        };

        let braked = after_two_ticks(DEFAULT_REST_SLOPE);
        let free = after_two_ticks(0.0);

        assert_eq!(braked, free);
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let overlap = 0.01;
        let gap = 2.0 * CAPSULE_RADIUS - overlap;
        let spawn = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, z),
            rotation: lying(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let left = world.spawn_loose(&spawn(-gap / 2.0));
        let right = world.spawn_loose(&spawn(gap / 2.0));

        run(&mut world, 300);

        let (left, right) = (read(&world, left), read(&world, right));
        let apart = right.position.z - left.position.z;
        assert!(
            apart >= 2.0 * CAPSULE_RADIUS - 0.005,
            "the capsules still overlap by {} m",
            2.0 * CAPSULE_RADIUS - apart
        );
        assert!(left.asleep && right.asleep, "{left:?} {right:?}");
    }

    const PILE_SHAPES: [LooseShape; 3] = [
        LooseShape::Box {
            half_extents: FLAT_BOX,
        },
        CAPSULE,
        CYLINDER,
    ];

    /// Twenty objects of all shapes over a 1 m square, in random poses, 0.3 m apart in height.
    fn pile(seed: u64) -> Vec<LooseSpawn> {
        let mut random = Seeded(seed);
        (0..20)
            .map(|index: u16| {
                let axis = random.vec(1.0).try_normalize().unwrap_or(Vec3::Y);
                let angle = random.range(0.0, PI);
                LooseSpawn {
                    position: Vec3::new(
                        random.range(-0.5, 0.5),
                        0.3 + 0.3 * f32::from(index),
                        random.range(-0.5, 0.5),
                    ),
                    rotation: Quat::from_axis_angle(axis, angle),
                    linear_velocity: random.vec(1.0),
                    angular_velocity: random.vec(5.0),
                    ..LooseSpawn::new(PILE_SHAPES[usize::from(index) % 3], 0.2)
                }
            })
            .collect()
    }

    /// The deepest penetration between two loose objects in the last step's contacts, and how
    /// many loose pairs touch.
    fn deepest_pair_overlap(world: &PhysicsWorld) -> (f32, usize) {
        let mut deepest = 0.0_f32;
        let mut pairs = 0;
        for pair in world.narrow_phase.contact_pairs() {
            let both_loose = [pair.collider1, pair.collider2]
                .iter()
                .all(|handle| world.collider_set[*handle].parent().is_some());
            if !both_loose {
                continue;
            }
            pairs += 1;
            for manifold in pair.manifolds() {
                for point in &manifold.points {
                    deepest = deepest.max(-point.dist);
                }
            }
        }
        (deepest, pairs)
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [1, 2, 3, 4] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let spawns = pile(seed);
            let ids: Vec<_> = spawns.iter().map(|s| world.spawn_loose(s)).collect();

            run(&mut world, 600);

            for (id, spawn) in ids.iter().zip(&spawns) {
                let state = read(&world, *id);
                assert!(state.asleep, "seed {seed}: {id:?} is awake, {state:?}");
                let low = bottom(spawn.shape, &state);
                assert!(
                    low >= -0.001,
                    "seed {seed}: {id:?} is {} m into the floor",
                    -low
                );
            }
            let (deepest, pairs) = deepest_pair_overlap(&world);
            assert!(pairs > 0, "seed {seed}: the pile has objects touching");
            assert!(
                deepest <= 0.005,
                "seed {seed}: two objects overlap by {deepest} m"
            );
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let spawns = pile(7);
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_ids: Vec<_> = spawns.iter().map(|s| first.spawn_loose(s)).collect();
        let second_ids: Vec<_> = spawns.iter().map(|s| second.spawn_loose(s)).collect();

        for tick in 1..=600 {
            first.step(DT);
            second.step(DT);
            for (index, (a, b)) in first_ids.iter().zip(&second_ids).enumerate() {
                let (a, b) = (read(&first, *a), read(&second, *b));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick}, object {index}: state bits differ"
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick}, object {index}: asleep");
            }
        }
    }

    fn capsule_with(half_height: f32, radius: f32) -> LooseShape {
        LooseShape::Capsule {
            half_height,
            radius,
        }
    }

    fn cylinder_with(half_height: f32, radius: f32) -> LooseShape {
        LooseShape::Cylinder {
            half_height,
            radius,
        }
    }

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        type Maker = fn(f32, f32) -> LooseShape;
        let makers: [(&str, Maker); 2] = [("capsule", capsule_with), ("cylinder", cylinder_with)];
        let mut rows = Vec::new();
        for (kind, make) in makers {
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
    fn capsule_and_cylinder_colliders_span_their_dimensions() {
        let rows = [
            (CAPSULE, CAPSULE_RADIUS, 2.0 * (0.1 + CAPSULE_RADIUS)),
            (CYLINDER, CYLINDER_RADIUS, 2.0 * 0.08),
        ];

        for (shape, radius, height) in rows {
            let mut world = PhysicsWorld::new();
            world.spawn_loose(&LooseSpawn::new(shape, 1.0));

            let (_, collider) = world
                .collider_set
                .iter()
                .next()
                .expect("the object has a collider");
            let aabb = collider.compute_aabb();

            let extent = aabb.maxs - aabb.mins;
            assert!(
                (extent.y - height).abs() <= 1e-4,
                "{shape:?}: height {} not {height}",
                extent.y
            );
            assert!(
                (extent.x - 2.0 * radius).abs() <= 1e-4,
                "{shape:?}: width {} not {}",
                extent.x,
                2.0 * radius
            );
            assert!(
                (extent.z - 2.0 * radius).abs() <= 1e-4,
                "{shape:?}: depth {} not {}",
                extent.z,
                2.0 * radius
            );
        }
    }

    #[test]
    fn the_rest_slope_does_not_depend_on_gravity() {
        let rows = [
            ("capsule", CAPSULE, CAPSULE_RADIUS, 4.9, false),
            ("capsule", CAPSULE, CAPSULE_RADIUS, 5.5, true),
        ];

        for (name, shape, radius, degrees, rolls) in rows {
            let mut world = slope_world(degrees);
            world.set_gravity(9.0);
            let spawn = across_the_slope(shape, radius, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = state.position.distance(spawn.position);
            if rolls {
                assert!(
                    moved > 1.0,
                    "{name} on {degrees} degrees at gravity 9 rolled only {moved} m"
                );
                let down = state.position.z - spawn.position.z;
                assert!(
                    down > 1.0,
                    "{name} on {degrees} degrees at gravity 9 rolled {down} m down the slope"
                );
            } else {
                assert!(
                    moved < 0.02 && state.asleep,
                    "{name} on {degrees} degrees at gravity 9 moved {moved} m, {state:?}"
                );
            }
        }
    }

    #[test]
    fn a_rolling_capsule_in_zero_gravity_is_not_braked() {
        let states = |rest_slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_gravity(0.0);
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&rolling_capsule(2.0));
            (0..60)
                .map(|_| {
                    world.step(DT);
                    bits(&read(&world, id))
                })
                .collect::<Vec<_>>()
        };

        let braked = states(DEFAULT_REST_SLOPE);
        let free = states(0.0);

        assert_eq!(braked, free);
    }

    #[test]
    fn a_capsule_rolling_on_a_box_comes_to_rest_on_it() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(1.0, 0.1, 1.0)), 5.0)
        });
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2 + CAPSULE_RADIUS, 0.0),
            ..rolling_capsule(0.5)
        });

        run(&mut world, 300);

        let state = read(&world, capsule);
        assert!(state.asleep, "the capsule is at rest, {state:?}");
        assert!(
            (state.position.y - (0.2 + CAPSULE_RADIUS)).abs() <= 0.005,
            "it stopped on top of the box, {state:?}"
        );
    }

    #[test]
    fn a_capsule_is_braked_on_a_box_whichever_was_spawned_first() {
        for capsule_first in [false, true] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let box_spawn = LooseSpawn {
                position: Vec3::new(0.0, 0.1, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(1.0, 0.1, 1.0)), 5.0)
            };
            let capsule_spawn = LooseSpawn {
                position: Vec3::new(0.0, 0.2 + CAPSULE_RADIUS, 0.0),
                ..rolling_capsule(0.5)
            };
            let capsule = if capsule_first {
                let capsule = world.spawn_loose(&capsule_spawn);
                world.spawn_loose(&box_spawn);
                capsule
            } else {
                world.spawn_loose(&box_spawn);
                world.spawn_loose(&capsule_spawn)
            };

            run(&mut world, 300);

            let state = read(&world, capsule);
            assert!(
                state.asleep,
                "capsule first {capsule_first}: at rest, {state:?}"
            );
            assert!(
                state.position.z.abs() <= 0.3,
                "capsule first {capsule_first}: it rolled only a little, {state:?}"
            );
            assert!(
                (state.position.y - (0.2 + CAPSULE_RADIUS)).abs() <= 0.005,
                "capsule first {capsule_first}: it stayed on top, {state:?}"
            );
        }
    }

    #[test]
    fn the_brake_cuts_spin_and_travel_at_matching_rates() {
        const TICKS: u16 = 20;
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule(2.0));

        run(&mut world, u32::from(TICKS));

        let state = read(&world, id);
        let speed = state.linear_velocity.z;
        let rolling_speed = state.angular_velocity.x.abs() * CAPSULE_RADIUS;
        let pull = world.gravity() * DEFAULT_REST_SLOPE.tan();
        let expected = 2.0 - pull * DT * f32::from(TICKS);
        assert!(
            (speed - expected).abs() <= 0.25,
            "speed {speed} follows the pull down to about {expected}"
        );
        // The contact solver keeps the two within about 5 percent of each other while rolling.
        assert!(
            (speed - rolling_speed).abs() <= 0.1 * speed,
            "speed {speed} and spin {} stay matched, rolling speed {rolling_speed}",
            state.angular_velocity.x
        );
    }

    use crate::world::test_support::wall_mesh;

    fn is_finite(state: &LooseState) -> bool {
        state.position.is_finite()
            && state.rotation.is_finite()
            && state.linear_velocity.is_finite()
            && state.angular_velocity.is_finite()
    }

    #[test]
    fn a_cylinder_standing_on_its_cap_comes_to_rest_without_nan() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.08 + 0.002, 0.0),
            linear_velocity: Vec3::X,
            angular_velocity: Vec3::new(0.0, 5.0, 0.0),
            ..LooseSpawn::new(CYLINDER, 0.2)
        });

        for tick in 1..=600 {
            world.step(DT);
            let state = read(&world, id);
            assert!(is_finite(&state), "tick {tick}: not finite, {state:?}");
        }

        let state = read(&world, id);
        assert!(state.asleep, "the cylinder is at rest, {state:?}");
    }

    #[test]
    fn a_rest_slope_just_under_a_right_angle_stops_a_roll_at_once() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(1.5);
        let id = world.spawn_loose(&rolling_capsule(2.0));

        for tick in 1..=5 {
            world.step(DT);
            let state = read(&world, id);
            assert!(is_finite(&state), "tick {tick}: not finite, {state:?}");
        }

        let speed = read(&world, id).linear_velocity.with_y(0.0).length();
        assert!(
            speed <= 0.01,
            "the roll stopped within 5 ticks, speed {speed}"
        );
    }

    #[test]
    fn a_falling_capsule_is_not_braked_at_any_rest_slope() {
        let states = |rest_slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 3.0, 0.0),
                linear_velocity: Vec3::new(1.0, 0.0, 2.0),
                angular_velocity: Vec3::new(5.0, 2.0, 1.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            });
            (0..20)
                .map(|_| {
                    world.step(DT);
                    bits(&read(&world, id))
                })
                .collect::<Vec<_>>()
        };

        let braked = states(1.5);
        let free = states(0.0);

        assert_eq!(braked, free);
    }

    #[test]
    fn removing_a_loose_object_mid_run_leaves_the_rest_to_settle() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let ids: Vec<_> = pile(5)
            .iter()
            .take(3)
            .map(|spawn| world.spawn_loose(spawn))
            .collect();
        run(&mut world, 30);

        world.remove_loose(ids[1]).expect("the capsule is alive");
        run(&mut world, 120);

        for id in [ids[0], ids[2]] {
            let state = read(&world, id);
            assert!(state.asleep, "{id:?} is awake, {state:?}");
        }
    }

    #[test]
    fn a_capsule_rolling_into_a_wall_ends_on_the_floor_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_world_mesh(WorldMeshId(1), &wall_mesh(1.0), TEST_TAG);
        let id = world.spawn_loose(&rolling_capsule(2.0));

        for tick in 1..=600 {
            world.step(DT);
            let state = read(&world, id);
            assert!(is_finite(&state), "tick {tick}: not finite, {state:?}");
        }

        let state = read(&world, id);
        assert!(state.asleep, "the capsule is at rest, {state:?}");
        assert!(
            state.position.y <= CAPSULE_RADIUS + 0.005,
            "it rests on the floor, not in the air, {state:?}"
        );
    }

    #[test]
    fn a_capsule_lying_along_the_fall_line_still_slides_down_a_steep_slope() {
        let degrees = 5.5_f32;
        let mut world = slope_world(degrees);
        let angle = degrees.to_radians();
        let up = Vec3::new(0.0, angle.cos(), angle.sin());
        let fall_line = Vec3::new(0.0, -angle.sin(), angle.cos());
        let spawn = LooseSpawn {
            position: up * CAPSULE_RADIUS,
            rotation: Quat::from_rotation_arc(Vec3::Y, fall_line),
            // The floor's own friction (averaged in) holds a still capsule on 5.5 degrees, so it
            // is thrown down the fall line and has to keep going on its own: about 2.9 m.
            friction: 0.0,
            linear_velocity: fall_line * 4.0,
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let id = world.spawn_loose(&spawn);

        run(&mut world, 270);

        let moved = read(&world, id).position.distance(spawn.position);
        assert!(moved > 1.0, "the capsule slid only {moved} m");
    }
}
