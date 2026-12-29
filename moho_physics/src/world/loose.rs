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

/// Steepest ground, radians from level, on which loose objects are braked to rest: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// A loose object's body and, for a shape that rolls, the radius it rolls on.
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    /// `None` for a box, which does not roll and is not braked.
    pub(super) roll_radius: Option<f32>,
}

/// What a body's contacts say about braking it.
struct GroundContacts {
    /// Some contact point is at or inside near-flat ground.
    on_ground: bool,
    /// Some contact point is deeper than [`DEEP_CONTACT`].
    too_deep: bool,
}

/// A contact point deeper than this means two bodies are being pushed apart, so the brake
/// leaves their velocity to the solver.
const DEEP_CONTACT: f32 = 0.005;

/// `value` moved toward zero by `amount`, stopping at zero.
fn shrink(value: f32, amount: f32) -> f32 {
    if value.abs() <= amount {
        0.0
    } else {
        value - amount.copysign(value)
    }
}

impl LooseShape {
    /// The radius the shape rolls on; `None` for a box, which does not roll.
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
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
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

    /// Slows rolling loose objects on near-flat ground to rest; see [`PhysicsWorld::set_rest_slope`].
    ///
    /// Runs after the step on velocities only, reading the contacts the step just computed.
    /// Each awake capsule or cylinder touching ground within the rest slope of level, and not
    /// being pushed out of an overlap, loses `g * tan(rest_slope)` of velocity per second along
    /// the direction it rolls, and the matching spin about its axis. Tipping is not braked.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity;
        if self.rest_slope <= 0.0 {
            return;
        }
        let Some(up) = (-gravity).try_normalize() else {
            return;
        };
        let min_alignment = self.rest_slope.cos();
        let cut = gravity.length() * self.rest_slope.tan() * dt;

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let handle = loose.body;
            let body = &self.rigid_body_set[handle];
            if body.is_sleeping() {
                continue;
            }
            let contacts = self.ground_contacts(body, up, min_alignment);
            if !contacts.on_ground || contacts.too_deep {
                continue;
            }

            let axis = *body.rotation() * Vec3::Y;
            let roll = axis.cross(up).normalize_or_zero();
            let linear = body.linvel();
            let angular = body.angvel();
            let travel = linear.dot(roll);
            let spin = angular.dot(axis);
            let new_linear = linear + roll * (shrink(travel, cut) - travel);
            let new_angular = angular + axis * (shrink(spin, cut / radius) - spin);

            let body = &mut self.rigid_body_set[handle];
            body.set_linvel(new_linear, false);
            body.set_angvel(new_angular, false);
        }
    }

    /// What the contacts the last step computed say about `body`.
    ///
    /// `min_alignment` is the cosine of the rest slope: a surface counts as ground when its
    /// normal, turned to point into the body, is at least that aligned with `up`.
    fn ground_contacts(&self, body: &RigidBody, up: Vec3, min_alignment: f32) -> GroundContacts {
        let mut contacts = GroundContacts {
            on_ground: false,
            too_deep: false,
        };
        for collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(*collider) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let is_second = pair.collider2 == *collider;
                for manifold in pair.manifolds() {
                    let inward = if is_second {
                        manifold.data.normal
                    } else {
                        -manifold.data.normal
                    };
                    let near_flat = inward.dot(up) >= min_alignment;
                    for point in &manifold.points {
                        contacts.too_deep |= point.dist < -DEEP_CONTACT;
                        contacts.on_ground |= near_flat && point.dist <= 0.0;
                    }
                }
            }
        }
        contacts
    }

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked to rest. 0 turns the brake off. Default 5 degrees.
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

    /// The rest slope in radians.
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
    use crate::world::test_support::{ceiling_mesh, floor_mesh, slab_mesh, slope_mesh, TEST_TAG};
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

    /// The radius a capsule or cylinder rolls on.
    fn roll_radius(shape: LooseShape) -> f32 {
        match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { .. } => panic!("a box does not roll"),
        }
    }

    /// Turns the shape's local Y axis onto world X, so it lies across a slope along z.
    fn lying() -> Quat {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    }

    /// A capsule or cylinder lying on level ground `gap` m above the floor at y = 0, at z = `z`,
    /// rolling along +z at `speed` without slipping.
    fn rolling_spawn(shape: LooseShape, z: f32, speed: f32, gap: f32) -> LooseSpawn {
        let radius = roll_radius(shape);
        LooseSpawn {
            position: Vec3::new(0.0, radius + gap, z),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / radius, 0.0, 0.0),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    /// A world whose floor rises along +z at `degrees` through the origin.
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, -10.0 * rise, 10.0, 10.0 * rise))
    }

    /// A capsule or cylinder lying across the slope of `degrees`, at rest on it at the origin.
    fn slope_spawn(shape: LooseShape, degrees: f32) -> LooseSpawn {
        let tilt = degrees.to_radians();
        let normal = Vec3::new(0.0, tilt.cos(), -tilt.sin());
        LooseSpawn {
            position: normal * roll_radius(shape),
            rotation: lying(),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    /// Steps `ticks` and returns the farthest the object got from `from`.
    fn farthest_from(world: &mut PhysicsWorld, id: LooseId, from: Vec3, ticks: u32) -> f32 {
        let mut farthest = 0.0f32;
        for _ in 0..ticks {
            world.step(DT);
            farthest = farthest.max((read(world, id).position - from).length());
        }
        farthest
    }

    /// The bounding box of the object's collider.
    fn aabb(world: &PhysicsWorld, id: LooseId) -> rapier3d::prelude::Aabb {
        let (_, body) = world
            .rigid_body_set
            .iter()
            .nth(usize::try_from(id.get()).expect("a small id"))
            .expect("the body was spawned in id order");
        let collider = body.colliders()[0];
        world.collider_set[collider].compute_aabb()
    }

    /// The lowest point of the object's collider, from its bounding box.
    fn lowest_point(world: &PhysicsWorld, id: LooseId) -> f32 {
        aabb(world, id).mins.y
    }

    /// Whether some pair touches with a contact point still above the surface, as a shape
    /// within the prediction distance does.
    fn has_predicted_contact(world: &PhysicsWorld) -> bool {
        world.narrow_phase.contact_pairs().any(|pair| {
            pair.manifolds()
                .iter()
                .any(|manifold| manifold.points.iter().any(|point| point.dist > 0.0))
        })
    }

    /// Whether some pair has a contact point at or inside the surface.
    fn has_touching_contact(world: &PhysicsWorld) -> bool {
        world.narrow_phase.contact_pairs().any(|pair| {
            pair.manifolds()
                .iter()
                .any(|manifold| manifold.points.iter().any(|point| point.dist <= 0.0))
        })
    }

    /// A seeded stream of floats in [-1, 1).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        }

        fn vec(&mut self, scale: f32) -> Vec3 {
            Vec3::new(self.next(), self.next(), self.next()) * scale
        }
    }

    fn each_shape() -> [(&'static str, LooseShape); 3] {
        [
            ("box", cuboid(FLAT_BOX)),
            ("capsule", CAPSULE),
            ("cylinder", CYLINDER),
        ]
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        for (name, shape) in each_shape() {
            let mut rng = Lcg(0x804);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    linear_velocity: Vec3::new(rng.next() * 3.0, 0.0, rng.next() * 3.0),
                    angular_velocity: rng.vec(20.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(&world, id);
                assert!(
                    bottom.abs() <= 0.001,
                    "{name} drop {drop}: bottom {bottom} is not on the floor, {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: not asleep, {state:?}");
            }
        }
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_spawn(CAPSULE, 0.0, 2.0, 0.0));
        let along_the_floor = |world: &PhysicsWorld| {
            let velocity = read(world, id).linear_velocity;
            Vec3::new(velocity.x, 0.0, velocity.z).length()
        };
        let mut previous = along_the_floor(&world);
        // Once stopped, the solver's tipping jitter moves the capsule by about 1e-4 m/s.
        let noise_floor = 1e-3;

        for tick in 1..=300 {
            world.step(DT);
            let speed = along_the_floor(&world);
            assert!(
                speed <= previous || speed <= noise_floor,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        assert!(previous <= noise_floor, "it stops, final speed {previous}");
        assert!(
            state.position.z < 1.5 && state.position.z > 1.0,
            "it rolls about 1.27 m before stopping, rolled {} m",
            state.position.z
        );
        assert!(state.asleep, "it comes to rest, {state:?}");
    }

    #[test]
    fn the_rest_slope_holds_shapes_below_it() {
        let rows = [
            ("capsule", CAPSULE, 2.0),
            ("capsule", CAPSULE, 4.9),
            ("cylinder", CYLINDER, 4.9),
        ];

        for (name, shape, degrees) in rows {
            let mut world = slope_world(degrees);
            let spawn = slope_spawn(shape, degrees);
            let id = world.spawn_loose(&spawn);

            let farthest = farthest_from(&mut world, id, spawn.position, 300);

            let state = read(&world, id);
            assert!(
                farthest < 0.02,
                "{name} on {degrees} degrees moved {farthest} m"
            );
            assert!(
                state.asleep,
                "{name} on {degrees} degrees is awake, {state:?}"
            );
        }
    }

    #[test]
    fn the_rest_slope_lets_shapes_roll_down_above_it() {
        let rows = [("capsule", CAPSULE, 5.5), ("cylinder", CYLINDER, 10.0)];

        for (name, shape, degrees) in rows {
            let mut world = slope_world(degrees);
            let spawn = slope_spawn(shape, degrees);
            let id = world.spawn_loose(&spawn);

            let mut down = 0.0f32;
            for _ in 0..300 {
                world.step(DT);
                down = down.max(spawn.position.z - read(&world, id).position.z);
            }

            assert!(
                down > 1.0,
                "{name} on {degrees} degrees rolled only {down} m down the slope"
            );
        }
    }

    #[test]
    fn a_higher_rest_slope_holds_a_capsule_on_a_steeper_slope() {
        let mut world = slope_world(8.0);
        world.set_rest_slope(10.0f32.to_radians());
        let spawn = slope_spawn(CAPSULE, 8.0);
        let id = world.spawn_loose(&spawn);

        let moved = farthest_from(&mut world, id, spawn.position, 300);

        assert!(moved < 0.02, "the capsule moved {moved} m on 8 degrees");
        assert!(
            read(&world, id).asleep,
            "the capsule sleeps on 8 degrees under a 10 degree rest slope"
        );
    }

    #[test]
    fn a_zero_rest_slope_leaves_a_rolling_capsule_rolling() {
        let spawn = rolling_spawn(CAPSULE, -5.0, 2.0, 0.0);
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut off = world_with_floor(&floor_mesh(0.0));
        off.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let off_id = off.spawn_loose(&spawn);

        run(&mut braked, 120);
        run(&mut off, 120);

        let (stopped, rolling) = (read(&braked, braked_id), read(&off, off_id));
        assert!(
            stopped.linear_velocity.z < 0.1,
            "the default 5 degree brake has stopped it by now, {stopped:?}"
        );
        assert!(
            rolling.linear_velocity.z > 1.0,
            "with the brake off it is still rolling, {rolling:?}"
        );
        assert!(!rolling.asleep, "with the brake off it stays awake");
    }

    #[test]
    fn the_default_rest_slope_is_five_degrees() {
        let world = PhysicsWorld::new();

        assert!((world.rest_slope() - 5.0f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let bad = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.01),
            ("tiny negative", -f32::MIN_POSITIVE),
            ("pi/2", std::f32::consts::FRAC_PI_2),
            ("above pi/2", 2.0),
        ];
        for (name, slope) in bad {
            let mut world = PhysicsWorld::new();
            let before = world.rest_slope();

            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            assert!(result.is_err(), "{name}: the slope was accepted");
            assert_eq!(world.rest_slope(), before, "{name}: the slope changed");
        }
        for slope in [0.0, 0.5, 1.5] {
            let mut world = PhysicsWorld::new();

            world.set_rest_slope(slope);

            assert_eq!(world.rest_slope(), slope);
        }
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        for (name, shape) in each_shape() {
            let spawn = LooseSpawn {
                position: Vec3::new(0.0, 1.0, 0.0),
                linear_velocity: Vec3::new(0.0, -1.0, 1.0),
                angular_velocity: Vec3::new(3.0, 1.0, 2.0),
                ..LooseSpawn::new(shape, 0.2)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            let mut compared = 0;
            for tick in 1..=60 {
                braked.step(DT);
                free.step(DT);
                if lowest_point(&braked, braked_id) < 0.03 {
                    break;
                }
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                assert_eq!(
                    a.linear_velocity.y.to_bits(),
                    b.linear_velocity.y.to_bits(),
                    "{name} tick {tick}: vertical velocity differs before contact"
                );
                compared += 1;
            }

            assert!(compared >= 10, "{name}: only {compared} ticks of free fall");
        }
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let (half_height, radius) = (0.08, 0.05);
        for degrees in [10.0f32, 15.0, 20.0, 27.0, 35.0, 45.0] {
            let tilt = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, half_height * tilt.cos() + radius * tilt.sin(), 0.0),
                rotation: Quat::from_rotation_z(tilt),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let axis_up = (state.rotation * Vec3::Y).y.abs();
            let lying_down = axis_up < 0.02 && (state.position.y - radius).abs() <= 0.001;
            let standing = axis_up > 0.998 && (state.position.y - half_height).abs() <= 0.001;
            assert!(
                lying_down || standing,
                "{degrees} degrees: neither lying nor standing, {state:?}"
            );
            assert!(state.asleep, "{degrees} degrees: not asleep, {state:?}");
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let spawn = rolling_spawn(CAPSULE, 0.0, 2.0, 0.019);
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=2 {
            run(&mut braked, 1);
            run(&mut free, 1);
            assert!(
                has_predicted_contact(&braked) && !has_touching_contact(&braked),
                "tick {tick}: the capsule must be in predicted contact without touching"
            );
        }

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b), "{a:?} against {b:?}");
        assert!(
            a.linear_velocity.z > 1.99,
            "the capsule is still rolling, {a:?}"
        );
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let radius = roll_radius(CAPSULE);
        let side = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, radius, z),
            rotation: lying(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let left = world.spawn_loose(&side(-(radius - 0.005)));
        let right = world.spawn_loose(&side(radius - 0.005));

        run(&mut world, 300);

        let (a, b) = (read(&world, left), read(&world, right));
        let overlap = 2.0 * radius - (b.position.z - a.position.z).abs();
        assert!(overlap <= 0.005, "still {overlap} m deep, {a:?} and {b:?}");
        assert!(a.asleep && b.asleep, "both sleep, {a:?} and {b:?}");
    }

    fn pile(seed: u64) -> Vec<LooseSpawn> {
        let mut rng = Lcg(seed);
        let shapes = [cuboid(FLAT_BOX), CAPSULE, CYLINDER];
        (0..20)
            .map(|i| {
                let angles = rng.vec(std::f32::consts::PI);
                LooseSpawn {
                    position: Vec3::new(rng.next() * 0.5, 0.3 + 0.3 * i as f32, rng.next() * 0.5),
                    rotation: Quat::from_euler(glam::EulerRot::XYZ, angles.x, angles.y, angles.z),
                    ..LooseSpawn::new(shapes[i % 3], 0.2)
                }
            })
            .collect()
    }

    /// The deepest any two loose objects sink into each other, in metres; 0 if none touch.
    fn deepest_overlap(world: &PhysicsWorld) -> f32 {
        let colliders: Vec<_> = world
            .rigid_body_set
            .iter()
            .map(|(_, body)| &world.collider_set[body.colliders()[0]])
            .collect();
        let mut deepest = 0.0f32;
        for (i, a) in colliders.iter().enumerate() {
            for b in &colliders[i + 1..] {
                let touching = rapier3d::parry::query::contact(
                    a.position(),
                    a.shape(),
                    b.position(),
                    b.shape(),
                    0.0,
                );
                if let Ok(Some(contact)) = touching {
                    deepest = deepest.max(-contact.dist);
                }
            }
        }
        deepest
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [1, 2, 3, 4] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let ids: Vec<_> = pile(seed).iter().map(|s| world.spawn_loose(s)).collect();

            run(&mut world, 600);

            for id in ids {
                let state = read(&world, id);
                assert!(state.asleep, "seed {seed} {id:?}: awake, {state:?}");
                let bottom = lowest_point(&world, id);
                assert!(
                    bottom >= -0.001,
                    "seed {seed} {id:?}: {bottom} m into the floor"
                );
            }
            let deepest = deepest_overlap(&world);
            assert!(
                deepest <= 0.005,
                "seed {seed}: two objects {deepest} m deep"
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
            for (a, b) in first_ids.iter().zip(&second_ids) {
                let (a, b) = (read(&first, *a), read(&second, *b));
                assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
                assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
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
    fn a_capsule_and_cylinder_spawn_read_back_as_given_before_any_step() {
        for (name, shape) in [("capsule", CAPSULE), ("cylinder", CYLINDER)] {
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
            let (_, body) = world.rigid_body_set.iter().next().expect("one body");
            assert!(
                (body.mass() - 3.5).abs() <= 1e-4,
                "{name}: the body weighs the stated mass, mass={}",
                body.mass()
            );
        }
    }

    #[test]
    fn a_capsule_and_cylinder_collider_match_their_dimensions() {
        let rows = [
            ("capsule", CAPSULE, 2.0 * (0.1 + 0.04), 0.08),
            ("cylinder", CYLINDER, 2.0 * 0.08, 0.10),
        ];
        for (name, shape, height, width) in rows {
            let mut world = PhysicsWorld::new();
            let id = world.spawn_loose(&LooseSpawn::new(shape, 0.2));

            let bounds = aabb(&world, id);

            let size = bounds.maxs - bounds.mins;
            assert!(
                (size.y - height).abs() <= 1e-4,
                "{name}: height {} is not {height}",
                size.y
            );
            assert!(
                (size.x - width).abs() <= 1e-4 && (size.z - width).abs() <= 1e-4,
                "{name}: width {} by {} is not {width}",
                size.x,
                size.z
            );
        }
    }

    #[test]
    fn a_bouncing_capsule_peaks_as_high_with_the_brake_as_without() {
        let spawn = LooseSpawn {
            restitution: 0.5,
            ..rolling_spawn(CAPSULE, 0.0, 2.0, 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        let braked_peak = peak_rebound(&mut braked, braked_id, 0.04);
        let free_peak = peak_rebound(&mut free, free_id, 0.04);

        assert!(free_peak > 0.01, "the capsule bounces, peak {free_peak}");
        assert!(
            (braked_peak - free_peak).abs() <= 0.001,
            "braked peak {braked_peak}, free peak {free_peak}"
        );
    }

    #[test]
    fn a_capsule_in_zero_gravity_keeps_its_velocity() {
        let spawn = rolling_spawn(CAPSULE, 0.0, 2.0, 0.0);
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
            assert!(a.linear_velocity.is_finite(), "tick {tick}: {a:?}");
            assert_eq!(bits(&a), bits(&b), "tick {tick}: {a:?} against {b:?}");
        }
        let state = read(&braked, braked_id);
        assert!(
            state.linear_velocity.z > 1.99,
            "it keeps rolling, {state:?}"
        );
    }

    #[test]
    fn a_capsule_rests_on_a_slope_at_double_gravity() {
        let mut world = slope_world(4.9);
        world.set_gravity(36.0);
        let spawn = slope_spawn(CAPSULE, 4.9);
        let id = world.spawn_loose(&spawn);

        let moved = farthest_from(&mut world, id, spawn.position, 300);

        // The test asserts travel, not sleep: at this gravity the velocity the solver leaves
        // each tick before the brake runs stays above rapier's default sleep thresholds, so
        // the capsule creeps about 11 cm in 5 s without sleeping. A brake that assumed
        // gravity 18 would let it roll many metres.
        assert!(moved < 0.5, "the capsule moved {moved} m");
    }

    #[test]
    fn a_capsule_rolling_on_a_box_top_comes_to_rest_on_it() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let slab = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(0.5, 0.1, 0.5)), 20.0)
        });
        let radius = roll_radius(CAPSULE);
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2 + radius, -0.2),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, 0.3),
            angular_velocity: Vec3::new(0.3 / radius, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        run(&mut world, 300);

        let (on_top, below) = (read(&world, capsule), read(&world, slab));
        assert!(
            (on_top.position.y - (0.2 + radius)).abs() <= 0.002,
            "the capsule stays on the box, {on_top:?}"
        );
        assert!(on_top.asleep, "the capsule sleeps, {on_top:?}");
        assert!(below.asleep, "the box sleeps, {below:?}");
    }

    #[test]
    fn a_sliding_box_is_not_braked() {
        let spawn = LooseSpawn {
            friction: 0.0,
            position: Vec3::new(0.0, FLAT_BOX.y, 0.0),
            linear_velocity: Vec3::new(1.5, 0.0, 0.0),
            ..LooseSpawn::new(cuboid(FLAT_BOX), 0.2)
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
            assert_eq!(bits(&a), bits(&b), "tick {tick}: {a:?} against {b:?}");
        }
        let state = read(&braked, braked_id);
        assert!(state.position.x > 0.1, "the box slid, {state:?}");
    }

    #[test]
    fn gravity_switched_off_while_rolling_leaves_the_capsule_alone() {
        let spawn = rolling_spawn(CAPSULE, -2.0, 2.0, 0.0);
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);
        braked.set_rest_slope(0.0);
        run(&mut braked, 5);
        run(&mut free, 5);
        braked.set_rest_slope(DEFAULT_REST_SLOPE);
        braked.set_gravity(0.0);
        free.set_gravity(0.0);

        for tick in 1..=30 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_finite(&a, &format!("tick {tick}"));
            assert_eq!(bits(&a), bits(&b), "tick {tick}: {a:?} against {b:?}");
        }
    }

    #[test]
    fn a_capsule_spawned_before_the_floor_still_comes_to_rest() {
        let mut world = PhysicsWorld::new();
        let id = world.spawn_loose(&rolling_spawn(CAPSULE, 0.0, 2.0, 0.0));
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(state.position.z < 1.5, "it stops, {state:?}");
        assert!(state.asleep, "it sleeps, {state:?}");
    }

    #[test]
    fn a_capsule_pressed_to_a_ceiling_is_not_braked() {
        let ceiling = ceiling_mesh(1.0, -10.0, 10.0);
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.9, 0.0),
            linear_velocity: Vec3::new(0.0, 3.0, 2.0),
            ..rolling_spawn(CAPSULE, 0.0, 2.0, 0.0)
        };
        let mut braked = world_with_floor(&ceiling);
        let mut free = world_with_floor(&ceiling);
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        let mut peak = 0.0f32;
        for tick in 1..=20 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(bits(&a), bits(&b), "tick {tick}: {a:?} against {b:?}");
            peak = peak.max(a.position.y);
        }
        assert!(
            (0.95..=0.97).contains(&peak),
            "the capsule met the ceiling at about 0.96, peak {peak}"
        );
    }

    fn assert_finite(state: &LooseState, context: &str) {
        assert!(
            state.position.is_finite()
                && state.rotation.is_finite()
                && state.linear_velocity.is_finite()
                && state.angular_velocity.is_finite(),
            "{context}: not finite, {state:?}"
        );
    }

    #[test]
    fn an_upright_cylinder_loses_its_spin_and_sleeps() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.08, 0.0),
            angular_velocity: Vec3::new(0.0, 3.0, 0.0),
            ..LooseSpawn::new(CYLINDER, 0.2)
        });

        for tick in 1..=300 {
            world.step(DT);
            assert_finite(&read(&world, id), &format!("tick {tick}"));
        }

        let state = read(&world, id);
        assert!(
            state.angular_velocity.y.abs() < 0.01,
            "the spin is gone, {state:?}"
        );
        assert!(state.asleep, "it sleeps, {state:?}");
    }

    #[test]
    fn an_extreme_rest_slope_stops_a_rolling_capsule_without_blowing_up() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(1.55);
        let id = world.spawn_loose(&rolling_spawn(CAPSULE, 0.0, 2.0, 0.0));

        for tick in 1..=300 {
            world.step(DT);
            assert_finite(&read(&world, id), &format!("tick {tick}"));
        }

        let state = read(&world, id);
        assert!(state.position.z < 0.5, "it stops within 0.5 m, {state:?}");
        assert!(state.asleep, "it sleeps, {state:?}");
    }

    #[test]
    fn removing_objects_mid_pile_leaves_the_rest_finite() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let ids: Vec<_> = pile(11)
            .iter()
            .take(10)
            .map(|spawn| world.spawn_loose(spawn))
            .collect();
        run(&mut world, 60);
        let asleep = ids.iter().copied().find(|id| read(&world, *id).asleep);
        let awake = ids.iter().copied().find(|id| !read(&world, *id).asleep);
        let first = asleep.or(awake).expect("the pile has objects");
        let second = awake
            .filter(|id| *id != first)
            .or_else(|| ids.iter().copied().find(|id| *id != first))
            .expect("the pile has two objects");

        world.remove_loose(first).expect("the first is alive");
        world.remove_loose(second).expect("the second is alive");
        run(&mut world, 300);

        assert_eq!(world.loose_count(), 8);
        for id in ids.iter().filter(|id| **id != first && **id != second) {
            assert_finite(&read(&world, *id), &format!("{id:?}"));
        }
    }

    #[test]
    fn a_capsule_rolling_up_a_slope_is_braked_and_stays_put() {
        let degrees = 4.9f32;
        let tilt = degrees.to_radians();
        let uphill = Vec3::new(0.0, tilt.sin(), tilt.cos());
        let mut world = slope_world(degrees);
        let start = slope_spawn(CAPSULE, degrees);
        let id = world.spawn_loose(&LooseSpawn {
            linear_velocity: uphill * 2.0,
            angular_velocity: Vec3::new(2.0 / roll_radius(CAPSULE), 0.0, 0.0),
            ..start
        });

        let mut farthest_up = 0.0f32;
        for _ in 0..300 {
            world.step(DT);
            farthest_up = farthest_up.max((read(&world, id).position - start.position).dot(uphill));
        }

        let state = read(&world, id);
        let back = farthest_up - (state.position - start.position).dot(uphill);
        assert!(farthest_up < 1.5, "it rolled {farthest_up} m up");
        assert!(back < 0.02, "it slid {back} m back down, {state:?}");
        assert!(state.asleep, "it sleeps, {state:?}");
    }
}
