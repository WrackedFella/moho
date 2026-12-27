use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{ColliderBuilder, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle};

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

/// Steepest ground, radians from level, on which loose objects are braked toward rest.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0_f32.to_radians();

/// A contact point deeper than this, in metres, means two bodies are still being pushed
/// apart. Braking then would zero the velocity the solver separates them with, and they would
/// sleep overlapped.
const DEEP_CONTACT: f32 = 0.005;

/// Below this, `axis × up` is too short to give a rolling direction: the shape stands on end.
const MIN_ROLL_DIRECTION: f32 = 1e-6;

/// Cut the spin about `axis` by `cut / radius` and the linear velocity along `axis × up` by
/// `cut`, each to zero at most. `velocities` is `(linear, angular)`.
fn braked_velocities(
    velocities: (Vec3, Vec3),
    axis: Vec3,
    up: Vec3,
    cut: f32,
    radius: f32,
) -> (Vec3, Vec3) {
    let (linvel, angvel) = velocities;
    let across = axis.cross(up);
    let along = if across.length() > MIN_ROLL_DIRECTION {
        across.normalize()
    } else {
        Vec3::ZERO
    };
    let spin = angvel.dot(axis);
    let travel = linvel.dot(along);
    let braked_spin = spin.signum() * (spin.abs() - cut / radius).max(0.0);
    let braked_travel = travel.signum() * (travel.abs() - cut).max(0.0);
    (
        linvel + along * (braked_travel - travel),
        angvel + axis * (braked_spin - spin),
    )
}

/// A loose object's body and what the brake needs to know about its shape.
pub(super) struct Loose {
    /// The rigid body that carries the object's collider.
    pub(super) body: RigidBodyHandle,
    /// The radius of a capsule or cylinder; `None` for a box, which does not roll.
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

impl PhysicsWorld {
    /// Drop a loose object into the world and return its id.
    ///
    /// The object advances inside [`PhysicsWorld::step`] under the world's gravity. A capsule
    /// or cylinder touching ground within the world's rest slope of level is braked toward rest
    /// (see [`PhysicsWorld::set_rest_slope`] for the limit); a box is not.
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves it because the solver treats the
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

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked toward rest. 0 turns the brake off. Default 5 degrees.
    ///
    /// The brake runs after the solver, so on ground steep enough that one tick of gravity
    /// along the slope (`g·sin(slope)·dt`) exceeds rapier's sleep threshold, the object still
    /// creeps and stays awake even inside the rest slope. The default at 60 Hz is well under
    /// the threshold; only unusually large rest slopes hit it.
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

    /// Brake the rolling loose objects that touch near-flat ground, on velocities only.
    ///
    /// Runs after the solver so it reads the contacts the step just computed. Each body reads
    /// only its own contacts and writes only its own velocity; it runs in `LooseId` order
    /// anyway. Sleeping bodies are skipped and never woken.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if self.rest_slope <= 0.0 || gravity <= 0.0 {
            return;
        }
        let up = -self.gravity / gravity;
        let decel = gravity * self.rest_slope.tan();
        let flat = self.rest_slope.cos();

        let mut updates = Vec::new();
        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get(loose.body) else {
                continue;
            };
            if body.is_sleeping() || !self.on_near_flat_ground(body, up, flat) {
                continue;
            }
            let axis = *body.rotation() * Vec3::Y;
            let (linvel, angvel) =
                braked_velocities((body.linvel(), body.angvel()), axis, up, decel * dt, radius);
            updates.push((loose.body, linvel, angvel));
        }
        for (handle, linvel, angvel) in updates {
            if let Some(body) = self.rigid_body_set.get_mut(handle) {
                body.set_linvel(linvel, false);
                body.set_angvel(angvel, false);
            }
        }
    }

    /// Whether `body` touches ground at or inside the surface whose normal is within the rest
    /// slope of `up` (`flat` is its cosine), and none of its contact points is deeper than
    /// [`DEEP_CONTACT`].
    fn on_near_flat_ground(&self, body: &RigidBody, up: Vec3, flat: f32) -> bool {
        let mut grounded = false;
        for &collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(collider) {
                for manifold in pair.manifolds() {
                    let normal = if pair.collider1 == collider {
                        -manifold.data.normal
                    } else {
                        manifold.data.normal
                    };
                    for point in &manifold.points {
                        if point.dist < -DEEP_CONTACT {
                            return false;
                        }
                        grounded |= point.dist <= 0.0 && normal.dot(up) >= flat;
                    }
                }
            }
        }
        grounded
    }

    /// The steepest ground, radians from level, on which loose objects are braked toward rest.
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
        for shape in [
            cuboid(Vec3::new(0.1, 0.2, 0.3)),
            LooseShape::Capsule {
                half_height: 0.1,
                radius: 0.04,
            },
            LooseShape::Cylinder {
                half_height: 0.08,
                radius: 0.05,
            },
        ] {
            assert_spawn_reads_back(shape);
        }
    }

    fn assert_spawn_reads_back(shape: LooseShape) {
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

    use crate::world::test_support::slope_mesh;

    const GRAVITY: f32 = 18.0;
    const CAPSULE: LooseShape = LooseShape::Capsule {
        half_height: 0.1,
        radius: 0.04,
    };
    const CYLINDER: LooseShape = LooseShape::Cylinder {
        half_height: 0.08,
        radius: 0.05,
    };
    const CAPSULE_RADIUS: f32 = 0.04;
    const CYLINDER_RADIUS: f32 = 0.05;

    /// A small deterministic generator, so seeds fix the scenario on every machine.
    struct Seeded(u64);

    impl Seeded {
        fn next_unit(&mut self) -> f32 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            (z >> 40) as f32 / (1u64 << 24) as f32
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.next_unit()
        }

        fn vec(&mut self, extent: f32) -> Vec3 {
            Vec3::new(
                self.range(-extent, extent),
                self.range(-extent, extent),
                self.range(-extent, extent),
            )
        }

        fn rotation(&mut self) -> Quat {
            let axis = loop {
                let candidate = self.vec(1.0);
                if candidate.length() > 0.1 {
                    break candidate.normalize();
                }
            };
            Quat::from_axis_angle(axis, self.range(0.0, std::f32::consts::TAU))
        }
    }

    /// How far below the centre the shape's lowest point sits, given its rotation.
    fn depth_below_centre(shape: LooseShape, rotation: Quat) -> f32 {
        match shape {
            LooseShape::Box { half_extents } => {
                half_extents.x * (rotation * Vec3::X).y.abs()
                    + half_extents.y * (rotation * Vec3::Y).y.abs()
                    + half_extents.z * (rotation * Vec3::Z).y.abs()
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => {
                let axis_y = (rotation * Vec3::Y).y.abs();
                axis_y * half_height + radius
            }
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let axis_y = (rotation * Vec3::Y).y.abs();
                axis_y * half_height + radius * (1.0 - axis_y * axis_y).max(0.0).sqrt()
            }
        }
    }

    fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
        state.position.y - depth_below_centre(shape, state.rotation)
    }

    fn lying_along_x() -> Quat {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    }

    /// A capsule lying across z on level ground, rolling toward +z at `speed`.
    fn rolling_capsule(speed: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
            rotation: lying_along_x(),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / CAPSULE_RADIUS, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    fn world_with_gravity(floor: &WorldMesh) -> PhysicsWorld {
        let mut world = world_with_floor(floor);
        world.set_gravity(GRAVITY);
        world
    }

    /// A slope of `degrees` that falls toward -z through the origin, and a spawn that lies
    /// across it (axis along x), touching, at the origin.
    fn slope_world_and_spawn(
        degrees: f32,
        shape: LooseShape,
        radius: f32,
    ) -> (PhysicsWorld, LooseSpawn) {
        let rise = 10.0 * degrees.to_radians().tan();
        let world = world_with_gravity(&slope_mesh(-10.0, -rise, 10.0, rise));
        let normal = Vec3::new(0.0, degrees.to_radians().cos(), -degrees.to_radians().sin());
        let spawn = LooseSpawn {
            position: normal * radius,
            rotation: lying_along_x(),
            ..LooseSpawn::new(shape, 0.2)
        };
        (world, spawn)
    }

    fn moved_and_asleep_after(world: &mut PhysicsWorld, id: LooseId, ticks: u32) -> (f32, bool) {
        let start = read(world, id).position;
        run(world, ticks);
        let end = read(world, id);
        ((end.position - start).length(), end.asleep)
    }

    fn drop_spawn(shape: LooseShape, seed: u64) -> LooseSpawn {
        let mut rng = Seeded(seed);
        let angular = rng.vec(20.0);
        let sideways = Vec3::new(rng.range(-3.0, 3.0), 0.0, rng.range(-3.0, 3.0));
        LooseSpawn {
            position: Vec3::new(0.0, 1.0, 0.0),
            rotation: rng.rotation(),
            linear_velocity: sideways,
            angular_velocity: angular,
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        let shapes = [
            ("box", cuboid(FLAT_BOX)),
            ("capsule", CAPSULE),
            ("cylinder", CYLINDER),
        ];
        let mut failures = Vec::new();

        for (name, shape) in shapes {
            for seed in 1..=8 {
                let mut world = world_with_gravity(&floor_mesh(0.0));
                let id = world.spawn_loose(&drop_spawn(shape, seed));

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(shape, &state);
                if bottom.abs() > 0.001 || !state.asleep {
                    failures.push(format!(
                        "{name} seed {seed}: bottom {bottom}, asleep {}, speed {}",
                        state.asleep,
                        state.linear_velocity.length()
                    ));
                }
            }
        }

        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_gravity(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule(2.0));
        let across_up = |state: LooseState| {
            Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z).length()
        };
        let mut previous = across_up(read(&world, id));

        for tick in 1..=600 {
            world.step(DT);
            let speed = across_up(read(&world, id));
            assert!(
                speed <= previous + 1e-4,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        assert!(
            state.position.z <= 1.5,
            "it stops within 1.5 m, z={}",
            state.position.z
        );
        assert!(state.asleep, "it is at rest, state {state:?}");
    }

    #[test]
    fn the_rest_slope_decides() {
        let rows = [
            (CAPSULE, CAPSULE_RADIUS, 2.0, true),
            (CAPSULE, CAPSULE_RADIUS, 4.9, true),
            (CYLINDER, CYLINDER_RADIUS, 4.9, true),
            (CAPSULE, CAPSULE_RADIUS, 5.5, false),
            (CYLINDER, CYLINDER_RADIUS, 10.0, false),
        ];
        let mut failures = Vec::new();

        for (shape, radius, degrees, rests) in rows {
            let (mut world, spawn) = slope_world_and_spawn(degrees, shape, radius);
            let id = world.spawn_loose(&spawn);

            let (moved, asleep) = moved_and_asleep_after(&mut world, id, 300);

            let ok = if rests {
                moved < 0.02 && asleep
            } else {
                moved > 1.0
            };
            if !ok {
                failures.push(format!(
                    "{shape:?} on {degrees} degrees (rests {rests}): moved {moved}, asleep {asleep}"
                ));
            }
        }

        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn a_raised_rest_slope_holds_a_capsule_on_a_steeper_slope() {
        let (mut steep, spawn) = slope_world_and_spawn(8.0, CAPSULE, CAPSULE_RADIUS);
        steep.set_rest_slope(10.0_f32.to_radians());
        let on_slope = steep.spawn_loose(&spawn);

        let (moved, asleep) = moved_and_asleep_after(&mut steep, on_slope, 300);

        assert!(
            moved < 0.02 && asleep,
            "8 degrees rests under a 10 degree rest slope: moved {moved}, asleep {asleep}"
        );
    }

    #[test]
    fn a_rest_slope_of_zero_leaves_a_rolling_capsule_rolling() {
        let mut flat = world_with_gravity(&floor_mesh(0.0));
        flat.set_rest_slope(0.0);
        let rolling = flat.spawn_loose(&rolling_capsule(2.0));

        run(&mut flat, 120);

        let speed = read(&flat, rolling).linear_velocity.length();
        assert!(
            speed > 1.5,
            "with the rest slope at 0 the roll is not braked, speed {speed}"
        );
    }

    #[test]
    fn the_default_rest_slope_is_five_degrees() {
        let world = PhysicsWorld::new();

        assert!((world.rest_slope() - 5.0_f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let half_pi = std::f32::consts::FRAC_PI_2;
        let rows = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.01),
            ("pi/2", half_pi),
            ("above pi/2", half_pi + 0.1),
            ("large", 100.0),
        ];

        for (name, slope) in rows {
            let mut world = PhysicsWorld::new();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));
            assert!(result.is_err(), "{name} was accepted");
            assert_eq!(
                world.rest_slope(),
                5.0_f32.to_radians(),
                "{name} changed the rest slope"
            );
        }
    }

    #[test]
    fn set_rest_slope_accepts_zero_and_values_below_a_right_angle() {
        let mut world = PhysicsWorld::new();

        for slope in [0.0, 0.1, 1.5] {
            world.set_rest_slope(slope);

            assert_eq!(world.rest_slope(), slope);
        }
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        let spawn = LooseSpawn {
            restitution: 0.5,
            position: Vec3::new(0.0, 1.0, 0.0),
            rotation: lying_along_x(),
            linear_velocity: Vec3::new(0.0, 0.0, 2.0),
            angular_velocity: Vec3::new(30.0, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let mut braked = world_with_gravity(&floor_mesh(0.0));
        let mut free = world_with_gravity(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);
        let mut landed = false;
        let mut diverged_on_the_ground = false;

        for tick in 1..=180 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            landed |= b.position.y <= CAPSULE_RADIUS + 0.005;
            assert_eq!(
                a.linear_velocity.y.to_bits(),
                b.linear_velocity.y.to_bits(),
                "tick {tick}: vertical velocity differs"
            );
            let horizontal_differs = a.linear_velocity.x.to_bits() != b.linear_velocity.x.to_bits()
                || a.linear_velocity.z.to_bits() != b.linear_velocity.z.to_bits()
                || a.angular_velocity != b.angular_velocity;
            if horizontal_differs {
                diverged_on_the_ground = landed;
                break;
            }
        }

        assert!(
            diverged_on_the_ground,
            "the brake acted on a tick after first ground contact"
        );
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let mut failures = Vec::new();

        for degrees in [10.0_f32, 15.0, 20.0, 25.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
            let mut world = world_with_gravity(&floor_mesh(0.0));
            let rotation = Quat::from_rotation_z(degrees.to_radians());
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, depth_below_centre(CYLINDER, rotation), 0.0),
                rotation,
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 600);

            let state = read(&world, id);
            let tilt = angle_from_vertical_degrees(state.rotation * Vec3::Y);
            let standing = tilt <= 0.5 || tilt >= 179.5;
            let lying = (tilt - 90.0).abs() <= 0.5;
            let bottom = lowest_point(CYLINDER, &state);
            if !(standing || lying) || !state.asleep || bottom.abs() > 0.001 {
                failures.push(format!(
                    "{degrees} degrees: tilt {tilt}, bottom {bottom}, asleep {}",
                    state.asleep
                ));
            }
        }

        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS + 0.019, 0.0),
            ..rolling_capsule(2.0)
        };
        let mut braked = world_with_gravity(&floor_mesh(0.0));
        let mut free = world_with_gravity(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 2);
        run(&mut free, 2);

        assert_eq!(
            bits(&read(&braked, braked_id)),
            bits(&read(&free, free_id)),
            "a predicted contact is not ground"
        );
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_gravity(&floor_mesh(0.0));
        let spawn = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, z),
            rotation: lying_along_x(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let first = world.spawn_loose(&spawn(0.0));
        let second = world.spawn_loose(&spawn(2.0 * CAPSULE_RADIUS - 0.01));

        run(&mut world, 300);

        let (a, b) = (read(&world, first), read(&world, second));
        let overlap = deepest_object_overlap(&world);
        assert!(
            overlap <= 0.005,
            "the capsules end separated, overlap {overlap}"
        );
        assert!(a.asleep && b.asleep, "both sleep, {a:?} {b:?}");
    }

    const PILE_SIZE: usize = 20;

    /// Four corners and the middle of a 1 m square: any two are at least 0.49 m apart, more than
    /// the 0.28 m across the largest shape, so an object drops clear of those in its layer.
    const PILE_CELLS: [(f32, f32); 5] = [
        (-0.35, -0.35),
        (0.35, -0.35),
        (0.0, 0.0),
        (-0.35, 0.35),
        (0.35, 0.35),
    ];

    fn pile_spawns(seed: u64) -> Vec<(LooseShape, LooseSpawn)> {
        let mut rng = Seeded(seed);
        let shapes = [cuboid(FLAT_BOX), CAPSULE, CYLINDER];
        (0..PILE_SIZE)
            .map(|index| {
                let shape = shapes[index % shapes.len()];
                let (cell_x, cell_z) = PILE_CELLS[index % PILE_CELLS.len()];
                let layer = (index / PILE_CELLS.len()) as f32;
                let spawn = LooseSpawn {
                    position: Vec3::new(
                        cell_x + rng.range(-0.05, 0.05),
                        0.3 + 0.3 * layer,
                        cell_z + rng.range(-0.05, 0.05),
                    ),
                    rotation: rng.rotation(),
                    ..LooseSpawn::new(shape, 0.2)
                };
                (shape, spawn)
            })
            .collect()
    }

    fn spawn_pile(world: &mut PhysicsWorld, seed: u64) -> Vec<(LooseShape, LooseId)> {
        pile_spawns(seed)
            .into_iter()
            .map(|(shape, spawn)| (shape, world.spawn_loose(&spawn)))
            .collect()
    }

    /// The deepest overlap, in metres, among contacts between two loose bodies.
    fn deepest_object_overlap(world: &PhysicsWorld) -> f32 {
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            let both_loose = [pair.collider1, pair.collider2]
                .iter()
                .all(|handle| world.collider_set[*handle].parent().is_some());
            if !both_loose {
                continue;
            }
            for manifold in pair.manifolds() {
                for point in &manifold.points {
                    deepest = deepest.max(-point.dist);
                }
            }
        }
        deepest
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        let mut failures = Vec::new();

        for seed in [11, 22, 33, 44] {
            let mut world = world_with_gravity(&floor_mesh(0.0));
            let pile = spawn_pile(&mut world, seed);

            run(&mut world, 600);

            let awake = pile
                .iter()
                .filter(|(_, id)| !read(&world, *id).asleep)
                .count();
            let floor_depth = pile
                .iter()
                .map(|(shape, id)| -lowest_point(*shape, &read(&world, *id)))
                .fold(f32::MIN, f32::max);
            let overlap = deepest_object_overlap(&world);
            if awake > 0 || floor_depth > 0.001 || overlap > 0.005 {
                failures.push(format!(
                    "seed {seed}: {awake} awake, floor depth {floor_depth}, object overlap {overlap}"
                ));
            }
        }

        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let mut first = world_with_gravity(&floor_mesh(0.0));
        let mut second = world_with_gravity(&floor_mesh(0.0));
        let first_pile = spawn_pile(&mut first, 7);
        let second_pile = spawn_pile(&mut second, 7);

        for tick in 1..=600 {
            first.step(DT);
            second.step(DT);
            for ((_, a_id), (_, b_id)) in first_pile.iter().zip(&second_pile) {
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
        let moved = first_pile
            .iter()
            .any(|(_, id)| read(&first, *id).position.y < 1.0);
        assert!(moved, "the pile fell");
    }

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        let mut rows = Vec::new();
        for (shape_name, make) in [
            (
                "capsule",
                (|half_height, radius| LooseShape::Capsule {
                    half_height,
                    radius,
                }) as fn(f32, f32) -> LooseShape,
            ),
            ("cylinder", |half_height, radius| LooseShape::Cylinder {
                half_height,
                radius,
            }),
        ] {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} {shape_name} half height"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} {shape_name} radius"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    #[test]
    fn zero_gravity_leaves_a_rolling_capsule_unbraked() {
        let braked_ticks = |rest_slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_gravity(0.0);
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&rolling_capsule(2.0));
            let mut trace = Vec::new();
            for _ in 0..5 {
                world.step(DT);
                trace.push(read(&world, id));
            }
            trace
        };

        let default = braked_ticks(5.0_f32.to_radians());
        let off = braked_ticks(0.0);

        for (tick, (a, b)) in default.iter().zip(&off).enumerate() {
            assert!(a.position.is_finite() && a.linear_velocity.is_finite());
            assert_eq!(
                bits(a),
                bits(b),
                "tick {}: zero gravity is not braked",
                tick + 1
            );
        }
        assert!(
            default[4].linear_velocity.length() > 1.9,
            "the roll keeps its speed, {:?}",
            default[4]
        );
    }

    #[test]
    fn a_capsule_rolling_on_a_boxs_top_stops_and_sleeps_there() {
        let mut world = world_with_gravity(&floor_mesh(0.0));
        let pedestal = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.5, 0.0),
            ..LooseSpawn::new(cube(0.5), 50.0)
        });
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 1.0 + CAPSULE_RADIUS, 0.0),
            rotation: lying_along_x(),
            linear_velocity: Vec3::new(0.0, 0.0, 0.3),
            angular_velocity: Vec3::new(0.3 / CAPSULE_RADIUS, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        run(&mut world, 600);

        let (top, base) = (read(&world, capsule), read(&world, pedestal));
        assert!(
            top.position.z.abs() <= 0.45 && top.position.y > 1.0,
            "it stays on the box top, {top:?}"
        );
        assert!(top.asleep && base.asleep, "both sleep, {top:?} {base:?}");
    }

    fn assert_finite(state: &LooseState, context: &str) {
        assert!(
            state.position.is_finite()
                && state.rotation.is_finite()
                && state.linear_velocity.is_finite()
                && state.angular_velocity.is_finite(),
            "{context}: state is not finite, {state:?}"
        );
    }

    #[test]
    fn a_rolling_capsule_stops_at_a_different_tick_rate() {
        let mut world = world_with_gravity(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule(2.0));

        for _ in 0..1200 {
            world.step(1.0 / 120.0);
        }

        let state = read(&world, id);
        assert!(
            state.position.z <= 1.5,
            "it stops within 1.5 m at 120 Hz, z={}",
            state.position.z
        );
        assert!(state.asleep, "it is at rest, state {state:?}");
    }

    #[test]
    fn a_capsule_rolling_under_a_ceiling_stops_when_gravity_points_up() {
        use crate::world::test_support::ceiling_mesh;
        let mut world = world_with_floor(&ceiling_mesh(1.0, -10.0, 10.0));
        world.set_gravity(-GRAVITY);
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 1.0 - CAPSULE_RADIUS, 0.0),
            rotation: lying_along_x(),
            linear_velocity: Vec3::new(0.0, 0.0, 2.0),
            angular_velocity: Vec3::new(-2.0 / CAPSULE_RADIUS, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        run(&mut world, 600);

        let state = read(&world, id);
        assert!(
            state.position.z.abs() <= 1.5,
            "it stops within 1.5 m, z={}",
            state.position.z
        );
        assert!(state.asleep, "it is at rest, state {state:?}");
    }

    #[test]
    fn a_standing_cylinder_with_spin_and_slide_stays_finite_and_sleeps() {
        let mut world = world_with_gravity(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.08, 0.0),
            linear_velocity: Vec3::new(0.5, 0.0, 0.0),
            angular_velocity: Vec3::new(0.0, 5.0, 0.0),
            ..LooseSpawn::new(CYLINDER, 0.2)
        });

        for tick in 1..=600 {
            world.step(DT);
            assert_finite(&read(&world, id), &format!("tick {tick}"));
        }

        let state = read(&world, id);
        assert!(state.asleep, "it is at rest, state {state:?}");
    }

    #[test]
    fn an_extreme_rest_slope_stays_finite_and_still_stops_a_roll() {
        let mut flat = world_with_gravity(&floor_mesh(0.0));
        flat.set_rest_slope(1.5);
        let rolling = flat.spawn_loose(&rolling_capsule(2.0));

        for tick in 1..=300 {
            flat.step(DT);
            assert_finite(&read(&flat, rolling), &format!("tick {tick}"));
        }

        let state = read(&flat, rolling);
        assert!(state.position.z <= 1.5, "it stops, z={}", state.position.z);
        assert!(state.asleep, "the roll is at rest, state {state:?}");
    }

    #[test]
    fn a_capsule_released_on_its_end_tips_over_and_lies_asleep() {
        let mut world = world_with_gravity(&floor_mesh(0.0));
        let rotation = Quat::from_rotation_z(20.0_f32.to_radians());
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, depth_below_centre(CAPSULE, rotation), 0.0),
            rotation,
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        run(&mut world, 600);

        let state = read(&world, id);
        let tilt = angle_from_vertical_degrees(state.rotation * Vec3::Y);
        assert!(
            (tilt - 90.0).abs() <= 1.0,
            "it lies on its side, tilt {tilt}"
        );
        assert!(state.asleep, "it is at rest, state {state:?}");
    }

    #[test]
    fn a_box_is_never_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, FLAT_BOX.x, 0.0),
            rotation: lying_along_x(),
            linear_velocity: Vec3::new(0.0, 0.0, 2.0),
            angular_velocity: Vec3::new(10.0, 0.0, 0.0),
            ..LooseSpawn::new(cuboid(FLAT_BOX), 0.2)
        };
        let mut braked = world_with_gravity(&floor_mesh(0.0));
        let mut free = world_with_gravity(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=120 {
            braked.step(DT);
            free.step(DT);
            assert_eq!(
                bits(&read(&braked, braked_id)),
                bits(&read(&free, free_id)),
                "tick {tick}: a box is braked"
            );
        }

        assert!(
            read(&braked, braked_id).position.z > 0.2,
            "the box slid along the floor"
        );
    }

    #[test]
    fn braked_velocities_ignores_a_direction_of_exactly_the_minimum_length() {
        let axis = Vec3::new(MIN_ROLL_DIRECTION, 1.0, 0.0);
        let travelling = Vec3::new(0.0, 0.0, 1.0);

        let (linvel, _) = braked_velocities((travelling, Vec3::ZERO), axis, Vec3::Y, 0.1, 0.04);

        assert_eq!(linvel, travelling);
    }

    /// Where a capsule rolling at 2 m/s on level ground ends, and whether it sleeps.
    fn roll_stop(gravity: f32, rest_degrees: f32) -> (f32, bool) {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_gravity(gravity);
        world.set_rest_slope(rest_degrees.to_radians());
        let id = world.spawn_loose(&rolling_capsule(2.0));

        run(&mut world, 900);

        let state = read(&world, id);
        (state.position.z, state.asleep)
    }

    #[test]
    fn the_brake_strength_follows_gravity_and_the_rest_slope() {
        let rows = [(18.0, 5.0, 0.84, 1.27), (9.0, 10.0, 0.88, 1.31)];

        for (gravity, degrees, low, high) in rows {
            let (stop, asleep) = roll_stop(gravity, degrees);

            assert!(
                (low..=high).contains(&stop) && asleep,
                "gravity {gravity}, rest slope {degrees}: stopped at {stop}, asleep {asleep}"
            );
        }
    }

    #[test]
    fn a_capsule_on_a_box_top_is_braked_whichever_was_spawned_first() {
        for capsule_first in [true, false] {
            let mut world = world_with_gravity(&floor_mesh(0.0));
            let capsule_spawn = LooseSpawn {
                position: Vec3::new(0.0, 1.0 + CAPSULE_RADIUS, 0.0),
                rotation: lying_along_x(),
                linear_velocity: Vec3::new(0.0, 0.0, 0.3),
                angular_velocity: Vec3::new(0.3 / CAPSULE_RADIUS, 0.0, 0.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            };
            let pedestal_spawn = LooseSpawn {
                position: Vec3::new(0.0, 0.5, 0.0),
                ..LooseSpawn::new(cube(0.5), 50.0)
            };
            let capsule = if capsule_first {
                let capsule = world.spawn_loose(&capsule_spawn);
                world.spawn_loose(&pedestal_spawn);
                capsule
            } else {
                world.spawn_loose(&pedestal_spawn);
                world.spawn_loose(&capsule_spawn)
            };

            run(&mut world, 600);

            let top = read(&world, capsule);
            assert!(
                top.position.z.abs() <= 0.45 && top.position.y > 1.0 && top.asleep,
                "capsule spawned first {capsule_first}: {top:?}"
            );
        }
    }

    #[test]
    fn a_capsule_touching_the_floor_at_zero_gravity_is_left_alone() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS - 0.002, 0.0),
            ..rolling_capsule(2.0)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        braked.set_gravity(0.0);
        free.set_gravity(0.0);
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=30 {
            braked.step(DT);
            free.step(DT);
            let state = read(&braked, braked_id);
            assert_finite(&state, &format!("tick {tick}"));
            assert_eq!(
                bits(&state),
                bits(&read(&free, free_id)),
                "tick {tick}: zero gravity is braked"
            );
        }
    }
}
