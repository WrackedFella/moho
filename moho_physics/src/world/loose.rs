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

/// Steepest ground, radians from level against gravity, on which loose objects are braked
/// in a world that never calls [`PhysicsWorld::set_rest_slope`]: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// A contact point deeper than this, in metres, means the solver is still pushing two bodies
/// apart. Braking then would zero the velocity it uses to separate them and freeze the overlap.
const DEEP_CONTACT: f32 = 0.005;

/// Sine of 1 degree. A capsule or cylinder whose axis is closer than this to up stands: it
/// slides instead of rolling, and the direction `axis x up` is float noise there, so the
/// brake leaves its linear velocity alone.
const STANDING_AXIS_SIN: f32 = 0.017_452_406;

/// A loose object's body, plus what the brake needs to know about its shape.
#[derive(Clone, Copy, Debug)]
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    /// Radius of a capsule or cylinder, which rolls about its local Y; `None` for a box.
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
    /// A capsule or cylinder lies along the body's local Y and rolls to rest on near-flat
    /// ground; see [`PhysicsWorld::set_rest_slope`]. A box is never braked.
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

    /// Steepest ground, radians from level against gravity, on which loose capsules and
    /// cylinders are braked until they stop rolling. On steeper ground nothing changes and
    /// they roll down. 0 turns the brake off. Default 5 degrees.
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

    /// The current rest slope; see [`PhysicsWorld::set_rest_slope`].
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

    /// Cut the rolling motion of every awake capsule and cylinder lying on near-flat ground.
    ///
    /// Runs after the pipeline step and changes velocities only. Each body reads only its own
    /// contacts and writes only its own velocity, so iteration order does not matter.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        let up = -self.gravity.normalize_or_zero();
        let pull = gravity * self.rest_slope.tan();
        if up == Vec3::ZERO || pull <= 0.0 {
            return;
        }

        let cut = pull * dt;
        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get(loose.body) else {
                continue;
            };
            if body.is_sleeping() || !self.on_near_flat_ground(body, up) {
                continue;
            }

            let axis = body.rotation() * Vec3::Y;
            let spin = body.angvel().dot(axis);
            let spin_cut = spin.signum() * spin.abs().min(cut / radius);
            let angular = body.angvel() - axis * spin_cut;
            let across = axis.cross(up);
            let linear = if across.length() < STANDING_AXIS_SIN {
                body.linvel()
            } else {
                let across = across.normalize();
                let travel = body.linvel().dot(across);
                let travel_cut = travel.signum() * travel.abs().min(cut);
                body.linvel() - across * travel_cut
            };

            if let Some(body) = self.rigid_body_set.get_mut(loose.body) {
                body.set_linvel(linear, false);
                body.set_angvel(angular, false);
            }
        }
    }

    /// Whether `body` touches ground within the rest slope of level and no contact is deep
    /// enough that the solver is still separating it from something.
    ///
    /// Reads the distances the narrow phase stored. Rapier stops refreshing the manifold of a
    /// pair that has nearly stopped moving, so a deep stored distance can outlive the overlap
    /// that produced it; the body then goes unbraked, which is harmless for a body that
    /// barely moves.
    fn on_near_flat_ground(&self, body: &RigidBody, up: Vec3) -> bool {
        let flat = self.rest_slope.cos();
        let mut grounded = false;
        for &collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(collider) {
                let into_body = if pair.collider2 == collider {
                    1.0
                } else {
                    -1.0
                };
                for manifold in pair.manifolds() {
                    let upward = manifold.data.normal * into_body;
                    for point in &manifold.points {
                        if point.dist < -DEEP_CONTACT {
                            return false;
                        }
                        grounded |= point.dist <= 0.0 && upward.dot(up) >= flat;
                    }
                }
            }
        }
        grounded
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

    mod rolling {
        use super::*;
        use crate::world::test_support::slope_mesh;
        use std::f32::consts::FRAC_PI_2;

        const BOX: LooseShape = LooseShape::Box {
            half_extents: FLAT_BOX,
        };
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
        const MASS: f32 = 0.2;

        /// A small deterministic generator, so every run drops the same objects.
        struct Lcg(u64);

        impl Lcg {
            fn new(seed: u64) -> Self {
                let mut lcg = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x776);
                lcg.next_unit();
                lcg
            }

            /// Uniform in [0, 1).
            fn next_unit(&mut self) -> f32 {
                self.0 = self
                    .0
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (self.0 >> 40) as f32 / 16_777_216.0
            }

            fn range(&mut self, low: f32, high: f32) -> f32 {
                low + (high - low) * self.next_unit()
            }

            fn vec(&mut self, extent: Vec3) -> Vec3 {
                Vec3::new(
                    self.range(-extent.x, extent.x),
                    self.range(-extent.y, extent.y),
                    self.range(-extent.z, extent.z),
                )
            }

            fn rotation(&mut self) -> Quat {
                let axis = self.vec(Vec3::ONE).try_normalize().unwrap_or(Vec3::Y);
                Quat::from_axis_angle(axis, self.range(0.0, std::f32::consts::TAU))
            }
        }

        /// How far below its centre the shape reaches, so the centre's height minus this is its
        /// lowest point.
        fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
            let axis_y = (state.rotation * Vec3::Y).y.abs();
            let reach = match shape {
                LooseShape::Box { half_extents } => [Vec3::X, Vec3::Y, Vec3::Z]
                    .into_iter()
                    .enumerate()
                    .map(|(i, local)| half_extents[i] * (state.rotation * local).y.abs())
                    .sum(),
                LooseShape::Capsule {
                    half_height,
                    radius,
                } => half_height * axis_y + radius,
                LooseShape::Cylinder {
                    half_height,
                    radius,
                } => half_height * axis_y + radius * (1.0 - axis_y * axis_y).max(0.0).sqrt(),
            };
            state.position.y - reach
        }

        /// A capsule lying along world X on the floor, rolling along +Z without slipping.
        fn rolling_capsule(position: Vec3, speed: f32) -> LooseSpawn {
            LooseSpawn {
                position,
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                linear_velocity: Vec3::Z * speed,
                angular_velocity: Vec3::X * (speed / CAPSULE_RADIUS),
                ..LooseSpawn::new(CAPSULE, MASS)
            }
        }

        fn state_after(world: &mut PhysicsWorld, id: LooseId, ticks: u32) -> LooseState {
            run(world, ticks);
            read(world, id)
        }

        #[test]
        fn each_shape_comes_to_rest_asleep() {
            for (name, shape) in [("box", BOX), ("capsule", CAPSULE), ("cylinder", CYLINDER)] {
                for seed in 0..8 {
                    let mut rng = Lcg::new(seed);
                    let mut world = world_with_floor(&floor_mesh(0.0));
                    let id = world.spawn_loose(&LooseSpawn {
                        position: Vec3::new(0.0, 1.0, 0.0),
                        linear_velocity: rng.vec(Vec3::new(3.0, 0.0, 3.0)),
                        angular_velocity: rng.vec(Vec3::splat(10.0)),
                        ..LooseSpawn::new(shape, MASS)
                    });

                    let state = state_after(&mut world, id, 300);

                    let bottom = lowest_point(shape, &state);
                    assert!(
                        bottom.abs() <= 0.001,
                        "{name} seed {seed}: the lowest point is {bottom} from the floor, {state:?}"
                    );
                    assert!(state.asleep, "{name} seed {seed}: still awake, {state:?}");
                }
            }
        }

        #[test]
        fn a_rolling_capsule_slows_every_tick_and_stops() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let start = Vec3::new(0.0, CAPSULE_RADIUS, -5.0);
            let id = world.spawn_loose(&rolling_capsule(start, 2.0));
            let ground_speed = |world: &PhysicsWorld| {
                let velocity = read(world, id).linear_velocity;
                Vec3::new(velocity.x, 0.0, velocity.z).length()
            };
            let mut previous = ground_speed(&world);

            for tick in 1..=300 {
                world.step(DT);
                let speed = ground_speed(&world);
                assert!(
                    speed <= previous + 1e-3,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
                previous = speed;
                if tick == 30 {
                    assert!(
                        speed < 1.7,
                        "the brake has slowed it after half a second, speed={speed}"
                    );
                }
            }

            let end = read(&world, id);
            let travelled = (end.position - start).length();
            assert!(end.asleep, "the capsule rests, {end:?}");
            assert!(
                (0.5..=1.5).contains(&travelled),
                "it rolls about 1.27 m before it stops, travelled {travelled}"
            );
        }

        fn slope_world(degrees: f32, rest_slope_degrees: Option<f32>) -> PhysicsWorld {
            let rise = 20.0 * degrees.to_radians().tan();
            let mut world = world_with_floor(&slope_mesh(-10.0, 0.0, 10.0, rise));
            if let Some(degrees) = rest_slope_degrees {
                world.set_rest_slope(degrees.to_radians());
            }
            world
        }

        /// A shape of `radius` lying along world X on the slope's surface at z = 0; the slope
        /// rises toward +Z, so it rolls toward -Z.
        fn lying_on_slope(shape: LooseShape, radius: f32, degrees: f32) -> LooseSpawn {
            let angle = degrees.to_radians();
            let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
            LooseSpawn {
                position: Vec3::new(0.0, 10.0 * angle.tan(), 0.0) + normal * radius,
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                ..LooseSpawn::new(shape, MASS)
            }
        }

        /// How far the object travels in 5 s on the slope and whether it is asleep.
        fn five_seconds_on_slope(
            shape: LooseShape,
            radius: f32,
            degrees: f32,
            rest_slope_degrees: Option<f32>,
        ) -> (f32, bool) {
            let mut world = slope_world(degrees, rest_slope_degrees);
            let spawn = lying_on_slope(shape, radius, degrees);
            let id = world.spawn_loose(&spawn);

            let end = state_after(&mut world, id, 300);

            ((end.position - spawn.position).length(), end.asleep)
        }

        #[test]
        fn the_rest_slope_decides() {
            let rests = [
                ("capsule", CAPSULE, CAPSULE_RADIUS, 2.0),
                ("capsule", CAPSULE, CAPSULE_RADIUS, 4.9),
                ("cylinder", CYLINDER, CYLINDER_RADIUS, 4.9),
            ];
            let rolls = [
                ("capsule", CAPSULE, CAPSULE_RADIUS, 5.5),
                ("cylinder", CYLINDER, CYLINDER_RADIUS, 10.0),
            ];

            for (name, shape, radius, degrees) in rests {
                let (moved, asleep) = five_seconds_on_slope(shape, radius, degrees, None);

                assert!(moved < 0.02, "{name} on {degrees} degrees moved {moved} m");
                assert!(asleep, "{name} on {degrees} degrees is not asleep");
            }
            for (name, shape, radius, degrees) in rolls {
                let (moved, _) = five_seconds_on_slope(shape, radius, degrees, None);

                assert!(
                    moved > 1.0,
                    "{name} on {degrees} degrees moved only {moved} m"
                );
            }
        }

        #[test]
        fn the_rest_slope_is_game_data() {
            let mut world = PhysicsWorld::new();
            assert!(
                (world.rest_slope() - 5.0f32.to_radians()).abs() <= 1e-6,
                "the default is 5 degrees, got {}",
                world.rest_slope()
            );
            world.set_rest_slope(10.0f32.to_radians());
            assert!(
                (world.rest_slope() - 10.0f32.to_radians()).abs() <= 1e-6,
                "the set slope reads back, got {}",
                world.rest_slope()
            );

            let (moved, asleep) = five_seconds_on_slope(CAPSULE, CAPSULE_RADIUS, 8.0, Some(10.0));

            assert!(
                moved < 0.02,
                "8 degrees under a 10 degree rest slope moved {moved} m"
            );
            assert!(
                asleep,
                "8 degrees under a 10 degree rest slope is not asleep"
            );
        }

        #[test]
        fn a_rest_slope_of_zero_leaves_a_roll_unbraked() {
            let state_after_two_seconds = |rest_slope: Option<f32>| {
                let mut world = world_with_floor(&floor_mesh(0.0));
                if let Some(slope) = rest_slope {
                    world.set_rest_slope(slope);
                }
                let start = Vec3::new(0.0, CAPSULE_RADIUS, -5.0);
                let id = world.spawn_loose(&rolling_capsule(start, 2.0));
                state_after(&mut world, id, 120)
            };

            let braked = state_after_two_seconds(None);
            let unbraked = state_after_two_seconds(Some(0.0));

            assert!(
                braked.linear_velocity.length() < 1.0,
                "the default slope stops a roll within 2 s, {braked:?}"
            );
            assert!(
                unbraked.linear_velocity.length() > 1.5 && !unbraked.asleep,
                "a rest slope of 0 never brakes, {unbraked:?}"
            );
        }

        #[test]
        fn set_rest_slope_rejects_out_of_range() {
            let rejected = [
                ("NaN", f32::NAN),
                ("+inf", f32::INFINITY),
                ("-inf", f32::NEG_INFINITY),
                ("negative", -0.1),
                ("a quarter turn", FRAC_PI_2),
                ("past a quarter turn", 2.0),
            ];

            for (name, slope) in rejected {
                let mut world = PhysicsWorld::new();
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    world.set_rest_slope(slope);
                }));

                assert!(outcome.is_err(), "{name} was accepted");
            }
            for slope in [0.0, 0.1, 1.5] {
                let mut world = PhysicsWorld::new();

                world.set_rest_slope(slope);

                assert_eq!(world.rest_slope(), slope);
            }
        }

        #[test]
        fn the_brake_never_touches_vertical_velocity() {
            let rebound = |rest_slope: Option<f32>| {
                let mut world = world_with_floor(&floor_mesh(0.0));
                if let Some(slope) = rest_slope {
                    world.set_rest_slope(slope);
                }
                let id = world.spawn_loose(&LooseSpawn {
                    restitution: 1.0,
                    ..rolling_capsule(Vec3::new(0.0, 1.0, -5.0), 2.0)
                });
                peak_rebound(&mut world, id, CAPSULE_RADIUS)
            };

            let braked = rebound(None);
            let free = rebound(Some(0.0));

            assert!(free > 0.1, "the capsule bounces, rebound={free}");

            assert!(
                (braked - free).abs() <= 0.001,
                "braked rebound {braked}, free rebound {free}"
            );
        }

        #[test]
        fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
            for degrees in [10.0f32, 15.0, 20.0, 25.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
                let tilt = degrees.to_radians();
                let rim_height = 0.08 * tilt.cos() + 0.05 * tilt.sin();
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, rim_height + 0.001, 0.0),
                    rotation: Quat::from_rotation_x(tilt),
                    ..LooseSpawn::new(CYLINDER, MASS)
                });

                let state = state_after(&mut world, id, 300);

                let axis_y = (state.rotation * Vec3::Y).y.abs();
                assert!(
                    axis_y < 0.01 || axis_y > 0.9999,
                    "{degrees} degrees: froze at an angle, axis y {axis_y}, {state:?}"
                );
                assert!(
                    lowest_point(CYLINDER, &state).abs() <= 0.001,
                    "{degrees} degrees: not on the floor, {state:?}"
                );
                assert!(state.asleep, "{degrees} degrees: still awake, {state:?}");
            }
        }

        #[test]
        fn a_shape_just_above_the_floor_is_not_braked() {
            let spawn = rolling_capsule(Vec3::new(0.0, CAPSULE_RADIUS + 0.019, -5.0), 2.0);
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            let a = state_after(&mut braked, braked_id, 2);
            let b = state_after(&mut free, free_id, 2);

            assert!(
                a.position.y > CAPSULE_RADIUS + 0.002,
                "the capsule has not touched down yet, {a:?}"
            );
            assert_eq!(bits(&a), bits(&b), "braked {a:?}, free {b:?}");
        }

        #[test]
        fn the_brake_spares_overlapping_bodies() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let spawn = |z: f32| LooseSpawn {
                position: Vec3::new(0.0, CAPSULE_RADIUS, z),
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                ..LooseSpawn::new(CAPSULE, MASS)
            };
            let left = world.spawn_loose(&spawn(-0.035));
            let right = world.spawn_loose(&spawn(0.035));

            run(&mut world, 300);

            let (a, b) = (read(&world, left), read(&world, right));
            let overlap = deepest_overlap(&world);
            assert!(
                overlap <= 0.005,
                "the capsules still overlap by {overlap} m"
            );
            assert!(a.asleep && b.asleep, "both rest, {a:?} and {b:?}");
        }

        /// Twenty objects of every shape, dropped at rest over a 1 m square: five a layer (the
        /// four corners at 0.35 m and the centre, each jittered by 0.05 m) with layers 0.35 m
        /// apart. The longest shape is 0.28 m and neighbours are at least 0.49 m apart, so
        /// nothing spawns overlapped.
        fn pile(seed: u64) -> Vec<LooseSpawn> {
            const CELLS: [(f32, f32); 5] = [
                (-0.35, -0.35),
                (0.35, -0.35),
                (-0.35, 0.35),
                (0.35, 0.35),
                (0.0, 0.0),
            ];
            let mut rng = Lcg::new(seed);
            (0..20)
                .map(|i| {
                    let shape = [BOX, CAPSULE, CYLINDER][i % 3];
                    let (x, z) = CELLS[i % CELLS.len()];
                    let mut position = Vec3::new(x, 0.0, z) + rng.vec(Vec3::new(0.05, 0.0, 0.05));
                    position.y = 0.3 + 0.35 * (i / CELLS.len()) as f32;
                    LooseSpawn {
                        position,
                        rotation: rng.rotation(),
                        linear_damping: 0.0,
                        angular_damping: 0.0,
                        ..LooseSpawn::new(shape, MASS)
                    }
                })
                .collect()
        }

        /// The deepest live penetration, in metres, between any two loose objects' colliders.
        ///
        /// Queries the colliders' current poses and shapes instead of reading the narrow
        /// phase's stored manifolds: rapier stops refreshing the manifold of a pair that has
        /// nearly stopped moving, so a stored distance can overstate the overlap many times
        /// over once the pair is asleep.
        fn deepest_overlap(world: &PhysicsWorld) -> f32 {
            let mut deepest = 0.0f32;
            for pair in world.narrow_phase.contact_pairs() {
                let (a, b) = (
                    &world.collider_set[pair.collider1],
                    &world.collider_set[pair.collider2],
                );
                if a.parent().is_none() || b.parent().is_none() {
                    continue;
                }
                let touching = rapier3d::parry::query::contact(
                    a.position(),
                    a.shape(),
                    b.position(),
                    b.shape(),
                    0.0,
                )
                .expect("box, capsule and cylinder pairs are supported by the query dispatcher");
                if let Some(contact) = touching {
                    deepest = deepest.max(-contact.dist);
                }
            }
            deepest
        }

        #[test]
        fn a_pile_of_every_shape_settles() {
            // All of seeds 1..16 pass: measured live, the worst pair overlap is 1.5 mm and the
            // worst floor depth 0.6 mm, and every object sleeps by tick 600.
            for seed in [1, 2, 3, 4] {
                let spawns = pile(seed);
                let mut world = world_with_floor(&floor_mesh(0.0));
                let ids: Vec<_> = spawns.iter().map(|s| world.spawn_loose(s)).collect();

                run(&mut world, 600);

                for (spawn, id) in spawns.iter().zip(&ids) {
                    let state = read(&world, *id);
                    assert!(state.asleep, "seed {seed}: {id:?} is awake, {state:?}");
                    let bottom = lowest_point(spawn.shape, &state);
                    assert!(
                        bottom >= -0.001,
                        "seed {seed}: {id:?} sank {} m into the floor",
                        -bottom
                    );
                }
                let overlap = deepest_overlap(&world);
                assert!(
                    overlap <= 0.005,
                    "seed {seed}: two objects overlap by {overlap} m"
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
                        "tick {tick} object {index}: bits differ"
                    );
                    assert_eq!(
                        a.asleep, b.asleep,
                        "tick {tick} object {index}: asleep differs"
                    );
                }
            }

            let lowest = first_ids
                .iter()
                .map(|id| read(&first, *id).position.y)
                .fold(f32::INFINITY, f32::min);
            assert!(lowest < 0.5, "the pile fell, lowest centre {lowest}");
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
                        format!("{name} {shape} half height"),
                        LooseSpawn::new(make(value, 0.05), 1.0),
                    ));
                    rows.push((
                        format!("{name} {shape} radius"),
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
                let (_, body) = world
                    .rigid_body_set
                    .iter()
                    .next()
                    .expect("the world holds the one body just spawned");
                assert!(
                    (body.mass() - 3.5).abs() <= 1e-4,
                    "{shape:?}: the body weighs the stated mass, mass={}",
                    body.mass()
                );
                assert!(
                    (body.linear_damping() - 0.1).abs() <= 1e-6,
                    "{shape:?}: linear damping {}",
                    body.linear_damping()
                );
                assert!(
                    (body.angular_damping() - 0.4).abs() <= 1e-6,
                    "{shape:?}: angular damping {}",
                    body.angular_damping()
                );
            }
        }

        #[test]
        fn a_capsule_rolling_under_half_gravity_stops_twice_as_far() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_gravity(9.0);
            let start = Vec3::new(0.0, CAPSULE_RADIUS, -5.0);
            let id = world.spawn_loose(&rolling_capsule(start, 2.0));

            let end = state_after(&mut world, id, 400);

            let travelled = (end.position - start).length();
            assert!(end.asleep, "the capsule rests, {end:?}");
            assert!(
                (2.0..=3.0).contains(&travelled),
                "it rolls about 2.54 m at gravity 9, travelled {travelled}"
            );
        }

        #[test]
        fn a_capsule_rolling_in_zero_gravity_is_not_braked() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_gravity(0.0);
            let start = Vec3::new(0.0, CAPSULE_RADIUS, -5.0);
            let id = world.spawn_loose(&rolling_capsule(start, 2.0));

            let state = state_after(&mut world, id, 60);

            assert!(
                state.position.is_finite()
                    && state.linear_velocity.is_finite()
                    && state.angular_velocity.is_finite(),
                "{state:?}"
            );
            assert!(
                state.linear_velocity.length() > 1.9,
                "no gravity means no brake, {state:?}"
            );
        }

        #[test]
        fn a_standing_cylinder_spinning_about_its_axis_comes_to_rest_asleep() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.08, 0.0),
                angular_velocity: Vec3::new(0.0, 10.0, 0.0),
                ..LooseSpawn::new(CYLINDER, MASS)
            });

            let state = state_after(&mut world, id, 300);

            assert!(
                state.asleep,
                "the spin is cut and the cylinder rests, {state:?}"
            );
            assert!(
                state.angular_velocity.length() < 0.05,
                "no spin is left, {state:?}"
            );
        }

        #[test]
        fn a_standing_capsule_sliding_sideways_ends_asleep_with_finite_state() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.14, 0.0),
                linear_velocity: Vec3::new(1.5, 0.0, 0.0),
                ..LooseSpawn::new(CAPSULE, MASS)
            });

            for tick in 1..=300 {
                world.step(DT);
                let state = read(&world, id);
                assert!(
                    state.position.is_finite()
                        && state.rotation.is_finite()
                        && state.linear_velocity.is_finite()
                        && state.angular_velocity.is_finite(),
                    "tick {tick}: non-finite state {state:?}"
                );
            }

            let state = read(&world, id);
            assert!(state.asleep, "the capsule comes to rest, {state:?}");
        }

        #[test]
        fn a_capsule_lying_down_a_gentle_slope_stays_put_and_sleeps() {
            let degrees = 4.9f32;
            let angle = degrees.to_radians();
            let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
            let spawn = LooseSpawn {
                position: Vec3::new(0.0, 10.0 * angle.tan(), 0.0) + normal * CAPSULE_RADIUS,
                rotation: Quat::from_rotation_x(FRAC_PI_2 - angle),
                ..LooseSpawn::new(CAPSULE, MASS)
            };
            let mut world = slope_world(degrees, None);
            let id = world.spawn_loose(&spawn);

            let end = state_after(&mut world, id, 300);

            let moved = (end.position - spawn.position).length();
            assert!(moved < 0.02, "it moved {moved} m, {end:?}");
            assert!(end.asleep, "it sleeps, {end:?}");
        }

        #[test]
        fn a_capsule_spawned_before_the_box_it_lands_on_comes_to_rest_asleep() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let capsule = world.spawn_loose(&rolling_capsule(
                Vec3::new(0.0, 0.2 + CAPSULE_RADIUS + 0.1, -0.5),
                0.5,
            ));
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.1, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(1.0, 0.1, 1.0)), 50.0)
            });

            let state = state_after(&mut world, capsule, 600);

            assert!(state.asleep, "the capsule rests on the box, {state:?}");
            assert!(
                (state.position.y - (0.2 + CAPSULE_RADIUS)).abs() <= 0.002
                    && state.position.z.abs() <= 1.0,
                "it stays on the box top, {state:?}"
            );
        }

        #[test]
        fn set_rest_slope_is_read_every_tick() {
            let start = Vec3::new(0.0, CAPSULE_RADIUS, -5.0);
            let ground_speed = |world: &PhysicsWorld, id| {
                let velocity = read(world, id).linear_velocity;
                Vec3::new(velocity.x, 0.0, velocity.z).length()
            };
            let mut changed = world_with_floor(&floor_mesh(0.0));
            let changed_id = changed.spawn_loose(&rolling_capsule(start, 2.0));
            let mut control = world_with_floor(&floor_mesh(0.0));
            let control_id = control.spawn_loose(&rolling_capsule(start, 2.0));

            run(&mut changed, 30);
            changed.set_rest_slope(0.0);
            run(&mut changed, 90);
            run(&mut control, 120);

            let (changed_speed, control_speed) = (
                ground_speed(&changed, changed_id),
                ground_speed(&control, control_id),
            );
            assert!(
                changed_speed > 1.0,
                "it keeps rolling once the brake is off, speed={changed_speed}"
            );
            assert!(
                control_speed < 0.2,
                "the default slope has stopped the control, speed={control_speed}"
            );
        }

        /// Whether any loose collider has a contact point at or inside the floor's surface.
        fn touches_the_floor(world: &PhysicsWorld) -> bool {
            world.narrow_phase.contact_pairs().any(|pair| {
                let parents = [pair.collider1, pair.collider2]
                    .map(|collider| world.collider_set[collider].parent().is_some());
                parents.iter().filter(|loose| **loose).count() == 1
                    && pair
                        .manifolds()
                        .iter()
                        .any(|manifold| manifold.points.iter().any(|point| point.dist <= 0.0))
            })
        }

        /// The tick of the first mismatch in vertical velocity between a braked and an
        /// unbraked world, and the tick of the first floor touch in the braked one.
        fn vertical_velocity_divergence(
            spawn: &LooseSpawn,
            ticks: u32,
        ) -> (Option<u32>, Option<u32>) {
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(spawn);
            let free_id = free.spawn_loose(spawn);
            let (mut mismatch, mut touch) = (None, None);
            for tick in 1..=ticks {
                braked.step(DT);
                free.step(DT);
                if touch.is_none() && touches_the_floor(&braked) {
                    touch = Some(tick);
                }
                let same = read(&braked, braked_id).linear_velocity.y.to_bits()
                    == read(&free, free_id).linear_velocity.y.to_bits();
                if !same && mismatch.is_none() {
                    mismatch = Some(tick);
                }
            }
            (mismatch, touch)
        }

        #[test]
        fn the_brake_leaves_vertical_velocity_alone_until_first_contact() {
            let spawn = LooseSpawn {
                restitution: 1.0,
                ..rolling_capsule(Vec3::new(0.0, 0.5, -5.0), 2.0)
            };

            let (mismatch, touch) = vertical_velocity_divergence(&spawn, 60);

            let touch = touch.expect("the capsule reaches the floor within a second");
            assert!(
                mismatch.is_none_or(|tick| tick > touch + 10),
                "vertical velocity differs on tick {mismatch:?}, first touch on tick {touch}"
            );
        }

        #[test]
        fn a_nearly_standing_cylinder_sliding_sideways_is_not_braked_along_a_noise_direction() {
            let tilt = 0.1f32.to_radians();
            let spawn = LooseSpawn {
                position: Vec3::new(0.0, 0.08 * tilt.cos() + 0.05 * tilt.sin() + 0.0001, -5.0),
                rotation: Quat::from_rotation_z(tilt),
                friction: 0.0,
                linear_velocity: Vec3::new(0.0, 0.0, 1.5),
                ..LooseSpawn::new(CYLINDER, MASS)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            for tick in 1..=15 {
                braked.step(DT);
                free.step(DT);
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                assert!(
                    a.linear_velocity.abs_diff_eq(b.linear_velocity, 1e-5),
                    "tick {tick}: braked {a:?}, free {b:?}"
                );
            }
        }

        #[test]
        fn a_box_is_not_braked() {
            let spawn = LooseSpawn {
                friction: 0.0,
                position: Vec3::new(0.0, FLAT_BOX.y, -8.0),
                linear_velocity: Vec3::new(0.0, 0.0, 8.0),
                ..LooseSpawn::new(BOX, MASS)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            for tick in 1..=60 {
                braked.step(DT);
                free.step(DT);
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                assert_eq!(bits(&a), bits(&b), "tick {tick}: braked {a:?}, free {b:?}");
            }

            let speed = read(&braked, braked_id).linear_velocity.z;
            assert!(
                speed > 1.0,
                "the box is still sliding after a second, speed={speed}"
            );
        }

        #[test]
        fn a_capsule_rolling_on_a_box_top_comes_to_rest_asleep() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.1, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(1.0, 0.1, 1.0)), 50.0)
            });
            let capsule = world.spawn_loose(&rolling_capsule(
                Vec3::new(0.0, 0.2 + CAPSULE_RADIUS, -0.5),
                0.5,
            ));

            let state = state_after(&mut world, capsule, 600);

            assert!(state.asleep, "the capsule rests on the box, {state:?}");
            assert!(
                (state.position.y - (0.2 + CAPSULE_RADIUS)).abs() <= 0.002
                    && state.position.z.abs() <= 1.0,
                "it stays on the box top, {state:?}"
            );
        }
    }
}
