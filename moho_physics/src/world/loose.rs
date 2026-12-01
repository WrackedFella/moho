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

    /// The radius a shape rolls on, `None` for a box.
    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
        }
    }

    fn assert_valid(self) {
        match self {
            Self::Box { half_extents } => assert!(
                half_extents.is_finite() && half_extents.min_element() > 0.0,
                "half extents must be positive and finite, got {half_extents}"
            ),
            Self::Capsule {
                half_height,
                radius,
            }
            | Self::Cylinder {
                half_height,
                radius,
            } => assert!(
                half_height.is_finite() && half_height > 0.0 && radius.is_finite() && radius > 0.0,
                "half height and radius must be positive and finite, got {half_height} and {radius}"
            ),
        }
    }
}

/// Steepest ground, radians from level, on which a new world brakes loose objects to rest: 5°.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0_f32.to_radians();

/// Shortest `axis x up`, a sine, at which a shape's travel direction is defined; a shape
/// standing nearly upright has none and is braked only in its spin.
const UPRIGHT: f32 = 1e-3;

/// Deepest contact point, m, at which a body is still braked; deeper means the solver is
/// pushing it out of another body, and the brake would freeze the overlap.
const DEEP_CONTACT: f32 = 0.005;

/// `value` moved toward zero by `amount`, stopping at zero.
fn cut(value: f32, amount: f32) -> f32 {
    value.signum() * (value.abs() - amount).max(0.0)
}

/// The contact facts [`PhysicsWorld::brake_rolling`] decides on.
struct GroundContact {
    near_flat: bool,
    being_separated: bool,
}

/// The linear and angular velocity of `body` after one tick of braking by `slowdown` m/s.
///
/// The spin about the shape's axis loses `slowdown / roll_radius` rad/s and the travel along
/// `axis × up` loses `slowdown`, each stopping at zero. The velocity along `up` and any tipping
/// are left alone. An upright shape has no travel direction and only loses spin.
fn braked_velocities(body: &RigidBody, up: Vec3, roll_radius: f32, slowdown: f32) -> (Vec3, Vec3) {
    let axis = *body.rotation() * Vec3::Y;
    let travel = axis.cross(up);
    let mut linear = body.linvel();
    if travel.length() > UPRIGHT {
        let direction = travel.normalize();
        let along = linear.dot(direction);
        linear += direction * (cut(along, slowdown) - along);
    }
    let mut angular = body.angvel();
    let spin = angular.dot(axis);
    angular += axis * (cut(spin, slowdown / roll_radius) - spin);
    (linear, angular)
}

/// A loose object's body and, for a shape that rolls, the radius it rolls on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    pub(super) roll_radius: Option<f32>,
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
        self.shape.assert_valid();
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
    /// Capsules and cylinders that touch near-flat ground are braked to rest, see
    /// [`PhysicsWorld::set_rest_slope`]; boxes are not.
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, a box half extent, or a capsule or
    /// cylinder half height or radius that is not positive and
    /// finite, a friction, restitution or damping that is negative or not finite, a position or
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

    /// Brakes every awake rolling loose object that touches near-flat ground, on velocities
    /// only, after the step that computed its contacts.
    ///
    /// The strength `g * tan(rest slope)` is the pull that holds a sliding object on the rest
    /// slope, so under it everything stops and over it nothing is braked.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if gravity <= 0.0 || self.rest_slope <= 0.0 {
            return;
        }
        let up = -self.gravity / gravity;
        let flat = self.rest_slope.cos();
        let deceleration = gravity * self.rest_slope.tan();

        let mut braked = Vec::new();
        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get(loose.body) else {
                continue;
            };
            if body.is_sleeping() {
                continue;
            }
            let ground = self.ground_contact(body, up, flat);
            if ground.near_flat && !ground.being_separated {
                let (linear, angular) = braked_velocities(body, up, radius, deceleration * dt);
                braked.push((loose.body, linear, angular));
            }
        }

        for (handle, linear, angular) in braked {
            if let Some(body) = self.rigid_body_set.get_mut(handle) {
                body.set_linvel(linear, false);
                body.set_angvel(angular, false);
            }
        }
    }

    /// What the contacts of the last step say about `body`: whether it touches ground within
    /// the rest slope of level (`flat` is that slope's cosine) and whether any contact is deep
    /// enough that the solver is still pushing it out of another body.
    fn ground_contact(&self, body: &RigidBody, up: Vec3, flat: f32) -> GroundContact {
        let mut ground = GroundContact {
            near_flat: false,
            being_separated: false,
        };
        for &collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(collider) {
                for manifold in pair.manifolds() {
                    let into_body = if pair.collider2 == collider {
                        manifold.data.normal
                    } else {
                        -manifold.data.normal
                    };
                    for point in &manifold.points {
                        ground.being_separated |= point.dist < -DEEP_CONTACT;
                        ground.near_flat |= point.dist <= 0.0 && into_body.dot(up) >= flat;
                    }
                }
            }
        }
        ground
    }

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked to rest. 0 turns the brake off. Default 5°.
    ///
    /// After every step, each awake capsule or cylinder that touches ground within this slope
    /// of level (against gravity, any surface including other loose objects) and is not being
    /// pushed out of a deep overlap loses spin and rolling speed at the rate `g * tan(slope)`,
    /// so it stops on that slope and rolls on anything steeper. Velocity along gravity is
    /// untouched; boxes and sleeping bodies are skipped. See `brake_rolling`.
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
    use crate::world::test_support::{
        floor_mesh, seam_floor_meshes, slab_mesh, slope_mesh, wall_mesh, TEST_TAG,
    };
    use crate::world::RayQuery;
    use moho_render_api::{WorldMesh, WorldMeshId};
    use proptest::prelude::*;
    use std::f32::consts::FRAC_PI_2;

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

    const BOX: LooseShape = LooseShape::Box {
        half_extents: FLAT_BOX,
    };
    const CAPSULE_RADIUS: f32 = 0.04;
    const CAPSULE: LooseShape = LooseShape::Capsule {
        half_height: 0.1,
        radius: CAPSULE_RADIUS,
    };
    const CYLINDER_RADIUS: f32 = 0.05;
    const CYLINDER: LooseShape = LooseShape::Cylinder {
        half_height: 0.08,
        radius: CYLINDER_RADIUS,
    };

    /// A small seeded xorshift generator, so every run drops the same objects.
    struct Rng(u64);

    impl Rng {
        /// Uniform in `[0, 1)`.
        fn unit(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u32 << 24) as f32
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        /// Each component uniform in `[-limit, limit)`.
        fn vec(&mut self, limit: f32) -> Vec3 {
            Vec3::new(
                self.range(-limit, limit),
                self.range(-limit, limit),
                self.range(-limit, limit),
            )
        }
    }

    /// Height of the lowest point of the object's collider.
    fn lowest_point(world: &PhysicsWorld, id: LooseId) -> f32 {
        let body = &world.rigid_body_set[world.loose[&id].body];
        world.collider_set[body.colliders()[0]]
            .compute_aabb()
            .mins
            .y
    }

    /// A capsule lying along world X on level ground at z = 0, rolling without slipping at
    /// `speed` m/s along +Z.
    fn rolling_capsule(speed: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / CAPSULE_RADIUS, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    /// A world whose ground rises along +Z at `degrees` from level, passing y = 0 at z = -10.
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = 20.0 * degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, 0.0, 10.0, rise))
    }

    /// A capsule or cylinder (`radius` m) lying across the slope of [`slope_world`] at z = 0,
    /// touching it and at rest.
    fn lying_across_slope(shape: LooseShape, radius: f32, degrees: f32) -> LooseSpawn {
        let angle = degrees.to_radians();
        let surface = Vec3::new(0.0, 10.0 * angle.tan(), 0.0);
        let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
        LooseSpawn {
            position: surface + normal * radius,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        for (name, shape) in [("box", BOX), ("capsule", CAPSULE), ("cylinder", CYLINDER)] {
            let mut rng = Rng(0x7_0707);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let sideways = rng.vec(3.0);
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    linear_velocity: Vec3::new(sideways.x, 0.0, sideways.z),
                    angular_velocity: rng.vec(20.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                assert!(state.asleep, "{name} drop {drop}: still awake, {state:?}");
                let bottom = lowest_point(&world, id);
                assert!(
                    bottom.abs() <= 0.001,
                    "{name} drop {drop}: not resting on the floor, bottom={bottom}, {state:?}"
                );
            }
        }
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule(2.0));
        let mut previous = 2.0f32;

        for tick in 1..=300 {
            world.step(DT);
            // The capsule settles about 4 mm into the floor over its first ticks, so its
            // vertical velocity wobbles; the speed that must fall is the one along the floor.
            let velocity = read(&world, id).linear_velocity;
            let speed = Vec3::new(velocity.x, 0.0, velocity.z).length();
            // Below 1 mm/s the capsule has stopped and only solver jitter is left.
            assert!(
                previous <= 1e-3 || speed <= previous + 1e-5,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        assert!(state.asleep, "the capsule stopped and slept, {state:?}");
        assert!(
            state.position.z.abs() <= 1.5,
            "it came to rest within 1.5 m, z={}",
            state.position.z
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
            let spawn = lying_across_slope(shape, radius, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = (state.position - spawn.position).length();
            if rolls {
                assert!(
                    moved > 1.0,
                    "{name} on {degrees} degrees should roll down, moved {moved}"
                );
            } else {
                assert!(
                    moved < 0.02,
                    "{name} on {degrees} degrees should stay put, moved {moved}"
                );
                assert!(
                    state.asleep,
                    "{name} on {degrees} degrees should sleep, {state:?}"
                );
            }
        }
    }

    #[test]
    fn the_rest_slope_decides_at_any_gravity() {
        let rows = [(9.0, 4.9, false), (9.0, 5.5, true), (36.0, 5.5, true)];

        for (gravity, degrees, rolls) in rows {
            let mut world = slope_world(degrees);
            world.set_gravity(gravity);
            let spawn = lying_across_slope(CAPSULE, CAPSULE_RADIUS, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = (state.position - spawn.position).length();
            if rolls {
                assert!(
                    moved > 1.0,
                    "gravity {gravity}, {degrees} degrees should roll down, moved {moved}"
                );
            } else {
                assert!(
                    moved < 0.02 && state.asleep,
                    "gravity {gravity}, {degrees} degrees should sleep in place, moved {moved}, {state:?}"
                );
            }
        }
    }

    #[test]
    fn a_rest_slope_raised_to_ten_degrees_holds_a_capsule_on_eight() {
        let mut world = slope_world(8.0);
        world.set_rest_slope(10.0f32.to_radians());
        let spawn = lying_across_slope(CAPSULE, CAPSULE_RADIUS, 8.0);
        let id = world.spawn_loose(&spawn);

        run(&mut world, 300);

        let held = read(&world, id);
        assert!(
            held.asleep,
            "a capsule sleeps on 8 degrees under a 10 degree rest slope, {held:?}"
        );
        let moved = (held.position - spawn.position).length();
        assert!(moved < 0.02, "it stayed put, moved {moved}");
    }

    #[test]
    fn a_rest_slope_of_zero_leaves_a_rolling_capsule_rolling() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(0.0);
        let id = world.spawn_loose(&rolling_capsule(2.0));

        run(&mut world, 120);

        let state = read(&world, id);
        let along_floor = Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z);
        assert!(
            !state.asleep && along_floor.length() > 1.0,
            "with rest slope 0 the capsule keeps rolling, {state:?}"
        );
    }

    #[test]
    fn a_rolling_capsule_in_zero_gravity_is_not_braked() {
        let drift = |rest_slope: f32| {
            let mut world = PhysicsWorld::new();
            world.set_gravity(0.0);
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 5.0, 0.0),
                ..rolling_capsule(2.0)
            });
            (0..30)
                .map(|_| {
                    world.step(DT);
                    bits(&read(&world, id))
                })
                .collect::<Vec<_>>()
        };
        let default = PhysicsWorld::new().rest_slope();

        let braked = drift(default);
        let free = drift(0.0);

        assert_eq!(braked, free);
    }

    #[test]
    fn a_capsule_rolling_on_a_box_sleeps_without_leaving_it() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let slab = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.05, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.05, 2.0)), 50.0)
        });
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS + 0.001, 0.0),
            ..rolling_capsule(1.0)
        });

        run(&mut world, 300);

        let (rider, base) = (read(&world, capsule), read(&world, slab));
        assert!(
            rider.asleep,
            "the capsule stopped on the box, {rider:?} on {base:?}"
        );
        assert!(
            rider.position.z.abs() < 2.0 && rider.position.y > 0.1,
            "it stayed on top of the box, {rider:?}"
        );
    }

    #[test]
    fn a_standing_capsule_and_cylinder_have_the_stated_height() {
        let rows = [
            ("capsule", CAPSULE, 0.1 + CAPSULE_RADIUS),
            ("cylinder", CYLINDER, 0.08),
        ];

        for (name, shape, half_height) in rows {
            let mut world = PhysicsWorld::new();
            let id = world.spawn_loose(&LooseSpawn::new(shape, 0.2));

            let body = &world.rigid_body_set[world.loose[&id].body];
            let aabb = world.collider_set[body.colliders()[0]].compute_aabb();

            let height = aabb.maxs.y - aabb.mins.y;
            assert!(
                (height - 2.0 * half_height).abs() <= 1e-4,
                "{name}: height {height}, expected {}",
                2.0 * half_height
            );
        }
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let rows = [
            ("NaN", f32::NAN),
            ("infinite", f32::INFINITY),
            ("negative infinity", f32::NEG_INFINITY),
            ("negative", -0.01),
            ("pi/2", FRAC_PI_2),
            ("above pi/2", 2.0),
        ];

        for (name, slope) in rows {
            let mut world = PhysicsWorld::new();
            let before = world.rest_slope();

            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            assert!(result.is_err(), "{name}: the slope was accepted");
            assert_eq!(world.rest_slope(), before, "{name}: the slope changed");
        }
    }

    #[test]
    fn set_rest_slope_accepts_zero_and_just_under_a_right_angle() {
        let mut world = PhysicsWorld::new();

        let default = world.rest_slope();
        world.set_rest_slope(0.0);
        let zero = world.rest_slope();
        world.set_rest_slope(1.5);
        let steep = world.rest_slope();

        assert!(
            (default - 5.0f32.to_radians()).abs() <= 1e-6,
            "default {default}"
        );
        assert_eq!(zero, 0.0);
        assert_eq!(steep, 1.5);
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        let vertical_speeds = |shape: LooseShape, rotation: Quat, rest_slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&LooseSpawn {
                restitution: 0.5,
                position: Vec3::new(0.0, 0.5, 0.0),
                rotation,
                ..LooseSpawn::new(shape, 0.2)
            });
            (0..60)
                .map(|_| {
                    world.step(DT);
                    read(&world, id).linear_velocity.y
                })
                .collect::<Vec<_>>()
        };
        let default = PhysicsWorld::new().rest_slope();

        let flat_capsule = Quat::from_rotation_z(FRAC_PI_2);
        let braked_capsule = vertical_speeds(CAPSULE, flat_capsule, default);
        let free_capsule = vertical_speeds(CAPSULE, flat_capsule, 0.0);

        assert!(
            braked_capsule.iter().any(|&speed| speed > 0.5),
            "the capsule bounced, so the test covers a landing: {braked_capsule:?}"
        );
        for (tick, (braked, free)) in braked_capsule.iter().zip(&free_capsule).enumerate() {
            assert!(
                (braked - free).abs() <= 1e-3,
                "capsule tick {tick}: braked {braked}, free {free}"
            );
        }
    }

    #[test]
    fn boxes_are_not_braked() {
        let tumble = |rest_slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_rest_slope(rest_slope);
            let id = world.spawn_loose(&tumbling_spawn(
                Vec3::new(7.0, -3.0, 11.0),
                Vec3::new(2.0, 0.0, -1.5),
                1.0,
            ));
            (0..120)
                .map(|_| {
                    world.step(DT);
                    let state = read(&world, id);
                    (bits(&state), state.asleep)
                })
                .collect::<Vec<_>>()
        };
        let default = PhysicsWorld::new().rest_slope();

        let braked = tumble(default);
        let free = tumble(0.0);

        assert_eq!(braked, free);
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let (half_height, radius) = (0.08f32, CYLINDER_RADIUS);

        for degrees in [10.0f32, 15.0, 20.0, 25.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
            let tilt = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, half_height * tilt.cos() + radius * tilt.sin(), 0.0),
                rotation: Quat::from_rotation_x(tilt),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let from_vertical = angle_from_vertical_degrees(state.rotation * Vec3::Y);
            let standing = from_vertical.min(180.0 - from_vertical) <= 0.5;
            let lying = (from_vertical - 90.0).abs() <= 0.5;
            assert!(
                standing || lying,
                "{degrees} degrees: froze at {from_vertical} degrees from vertical, {state:?}"
            );
            assert!(state.asleep, "{degrees} degrees: still awake, {state:?}");
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS + 0.019, 0.0),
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
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
        }

        let height = read(&braked, braked_id).position.y;
        assert!(
            height > CAPSULE_RADIUS + 0.001,
            "the capsule is still in the air, y={height}"
        );
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let side_by_side = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, z),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let left = world.spawn_loose(&side_by_side(-0.035));
        let right = world.spawn_loose(&side_by_side(0.035));

        run(&mut world, 300);

        let (a, b) = (read(&world, left), read(&world, right));
        let overlap = deepest_object_overlap(&world);
        assert!(
            overlap <= 0.005,
            "still overlapped by {overlap} m, more than 5 mm"
        );
        assert!(a.asleep && b.asleep, "both sleep, {a:?} and {b:?}");
    }

    /// Twenty objects of all shapes, modestly tilted and spinning, dropped from at most 0.9 m
    /// over a 1 m square: three layers 0.3 m apart of up to seven objects, each in its own cell
    /// of a 3 by 3 grid so none starts overlapped.
    fn spawn_pile(world: &mut PhysicsWorld, seed: u64) -> Vec<LooseId> {
        let mut rng = Rng(seed);
        let shapes = [BOX, CAPSULE, CYLINDER];
        (0..20)
            .map(|index| {
                let axis = rng.vec(1.0).try_normalize().unwrap_or(Vec3::Y);
                let sideways = rng.vec(0.1);
                let (layer, cell) = (index / 7, index % 7);
                let x = ((cell % 3) as f32 - 1.0) / 3.0;
                let z = ((cell / 3) as f32 - 1.0) / 3.0;
                world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(
                        x + rng.range(-0.02, 0.02),
                        0.2 + 0.3 * layer as f32,
                        z + rng.range(-0.02, 0.02),
                    ),
                    rotation: Quat::from_axis_angle(axis, rng.range(0.0, 0.4)),
                    linear_velocity: Vec3::new(sideways.x, 0.0, sideways.z),
                    angular_velocity: rng.vec(1.0),
                    ..LooseSpawn::new(shapes[index % shapes.len()], 0.2)
                })
            })
            .collect()
    }

    /// The deepest overlap, m, between two loose objects that the broad phase pairs, measured
    /// on their shapes and poses. The manifold points of sleeping bodies are not recomputed
    /// and keep the depth of the impact that put them to sleep, so they overstate the overlap.
    fn deepest_object_overlap(world: &PhysicsWorld) -> f32 {
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            let (first, second) = (
                &world.collider_set[pair.collider1],
                &world.collider_set[pair.collider2],
            );
            if first.parent().is_none() || second.parent().is_none() {
                continue;
            }
            let contact = rapier3d::parry::query::contact(
                first.position(),
                first.shape(),
                second.position(),
                second.shape(),
                0.01,
            );
            if let Ok(Some(contact)) = contact {
                deepest = deepest.max(-contact.dist);
            }
        }
        deepest
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [0x11, 0x22, 0x33, 0x44] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let ids = spawn_pile(&mut world, seed);

            run(&mut world, 600);

            for (index, &id) in ids.iter().enumerate() {
                let state = read(&world, id);
                assert!(
                    state.asleep,
                    "seed {seed:#x} object {index}: still awake, {state:?}"
                );
                let bottom = lowest_point(&world, id);
                assert!(
                    bottom >= -0.001,
                    "seed {seed:#x} object {index}: {bottom} m into the floor"
                );
            }
            let overlap = deepest_object_overlap(&world);
            assert!(
                overlap <= 0.005,
                "seed {seed:#x}: two objects overlap by {overlap} m"
            );
        }
    }

    fn along_floor(state: &LooseState) -> f32 {
        Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z).length()
    }

    fn assert_finite(state: &LooseState, tick: u32) {
        assert!(
            state.position.is_finite()
                && state.rotation.is_finite()
                && state.linear_velocity.is_finite()
                && state.angular_velocity.is_finite(),
            "tick {tick}: non-finite state {state:?}"
        );
    }

    #[test]
    fn a_rest_slope_just_under_a_right_angle_stops_a_capsule_without_blowing_up() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(FRAC_PI_2 - 1e-3);
        let id = world.spawn_loose(&rolling_capsule(2.0));

        for tick in 1..=300 {
            world.step(DT);
            assert_finite(&read(&world, id), tick);
        }

        let state = read(&world, id);
        assert!(state.asleep, "the capsule stopped and slept, {state:?}");
        assert!(
            state.position.z < 0.5,
            "a near-vertical rest slope stops it almost at once, z={}",
            state.position.z
        );
    }

    #[test]
    fn an_upright_capsule_spinning_on_the_floor_stops_spinning() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS, 0.0),
            angular_velocity: Vec3::new(0.0, 10.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });
        let mut previous = 10.0f32;

        for tick in 1..=60 {
            world.step(DT);
            let state = read(&world, id);
            assert_finite(&state, tick);
            let spin = state.angular_velocity.length();
            assert!(
                spin <= previous + 1e-5,
                "tick {tick}: spin rose from {previous} to {spin}"
            );
            previous = spin;
        }

        assert!(previous < 0.01, "the spin stopped within 1 s, {previous}");
    }

    #[test]
    fn removing_a_braked_body_mid_roll_leaves_the_other_to_stop() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let removed = world.spawn_loose(&rolling_capsule(2.0));
        let other = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(1.0, CAPSULE_RADIUS, 0.0),
            ..rolling_capsule(2.0)
        });
        run(&mut world, 20);

        world.remove_loose(removed).expect("the capsule is alive");
        run(&mut world, 300);

        let state = read(&world, other);
        assert!(state.asleep, "the other capsule slept, {state:?}");
        assert!(
            state.position.z <= 1.5,
            "it stopped within 1.5 m, z={}",
            state.position.z
        );
    }

    #[test]
    fn a_capsule_keeps_braking_across_a_seam_in_the_floor() {
        let mut world = PhysicsWorld::new();
        for (index, mesh) in seam_floor_meshes(0.005).iter().enumerate() {
            world.set_world_mesh(WorldMeshId(index as u64), mesh, TEST_TAG);
        }
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, -0.3),
            ..rolling_capsule(2.0)
        });
        let mut previous = 2.0f32;
        let mut crossed = false;

        for tick in 1..=300 {
            world.step(DT);
            let state = read(&world, id);
            crossed |= state.position.z > 0.02;
            let speed = along_floor(&state);
            // The capsule hops over the seam and is airborne for a few ticks, so the brake
            // is off there by design and the landing can add speed; it must brake again once
            // it is 0.2 m past the seam.
            let clear = state.position.z > 0.2;
            assert!(
                !clear || previous <= 1e-3 || speed <= previous + 1e-5,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        assert!(crossed, "the capsule rolled over the seam, {state:?}");
        assert!(state.asleep, "it came to rest, {state:?}");
        assert!(
            state.position.z <= 1.4,
            "it stopped within 1.7 m of where it started, z={}",
            state.position.z
        );
    }

    #[test]
    fn a_capsule_spawned_before_the_floor_still_rolls_to_rest() {
        let mut world = PhysicsWorld::new();
        let id = world.spawn_loose(&rolling_capsule(2.0));
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(state.asleep, "the capsule came to rest, {state:?}");
        assert!(
            state.position.z <= 1.5,
            "it stopped within 1.5 m, z={}",
            state.position.z
        );
    }

    #[test]
    fn a_capsule_spawned_before_the_box_it_rolls_on_still_rolls_to_rest() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS + 0.001, 0.0),
            ..rolling_capsule(1.0)
        });
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.05, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.05, 2.5)), 50.0)
        });

        run(&mut world, 300);

        let state = read(&world, capsule);
        assert!(state.asleep, "the capsule came to rest, {state:?}");
        assert!(
            state.position.z <= 1.5 && state.position.y > 0.1,
            "it stopped on the box within 1.5 m, {state:?}"
        );
    }

    #[test]
    fn a_sleeping_capsule_is_left_asleep_while_another_body_slides_past() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let sleeper = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });
        run(&mut world, 300);
        assert!(read(&world, sleeper).asleep, "the capsule fell asleep");
        let before = bits(&read(&world, sleeper));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(1.0, 0.05, -3.0),
            linear_velocity: Vec3::new(0.0, 0.0, 3.0),
            ..LooseSpawn::new(BOX, 0.2)
        });

        for tick in 1..=120 {
            world.step(DT);
            let state = read(&world, sleeper);
            assert!(state.asleep, "tick {tick}: the sleeper woke, {state:?}");
            assert_eq!(bits(&state), before, "tick {tick}: the sleeper changed");
        }
    }

    #[test]
    fn a_capsule_rolling_into_a_wall_is_braked_by_the_floor_and_stops_at_it() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_world_mesh(WorldMeshId(1), &wall_mesh(1.25), TEST_TAG);
        let id = world.spawn_loose(&rolling_capsule(2.0));
        let mut previous = 2.0f32;

        for tick in 1..=300 {
            world.step(DT);
            let speed = along_floor(&read(&world, id));
            assert!(
                previous <= 1e-3 || speed <= previous + 1e-5,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        let body = &world.rigid_body_set[world.loose[&id].body];
        let front = world.collider_set[body.colliders()[0]]
            .compute_aabb()
            .maxs
            .z;
        assert!(state.asleep, "the capsule came to rest, {state:?}");
        assert!(front <= 1.255, "it is {} m into the wall", front - 1.25);
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_ids = spawn_pile(&mut first, 0x11);
        let second_ids = spawn_pile(&mut second, 0x11);

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            for (index, (&a_id, &b_id)) in first_ids.iter().zip(&second_ids).enumerate() {
                let (a, b) = (read(&first, a_id), read(&second, b_id));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick} object {index}: state bits differ"
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick} object {index}: asleep");
            }
        }

        let heights: Vec<f32> = first_ids
            .iter()
            .map(|&id| read(&first, id).position.y)
            .collect();
        assert!(
            heights.iter().all(|&y| y < 1.0),
            "the whole pile fell to the floor, {heights:?}"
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
}
