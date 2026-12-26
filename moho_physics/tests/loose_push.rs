//! Rays that reach loose objects and pushes at a point, through the public API.

use glam::{Quat, Vec3};
use moho_physics::{
    HitTag, HitVolume, LooseId, LooseShape, LooseSpawn, LooseState, PhysicsWorld, RayQuery,
    RayTarget, UnknownLoose,
};
use moho_render_api::{WorldMesh, WorldMeshId};

const DT: f32 = 1.0 / 60.0;
const EPS: f32 = 1e-3;

fn mesh(verts: &[[f32; 3]], idxs: &[u32]) -> WorldMesh {
    let n = verts.len();
    WorldMesh::new(
        verts.to_vec(),
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[0.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        idxs.to_vec(),
    )
    .expect("valid mesh")
}

/// A wall in the plane `x`, spanning y and z in [-10, 10].
fn wall(x: f32) -> WorldMesh {
    mesh(
        &[
            [x, -10.0, -10.0],
            [x, 10.0, -10.0],
            [x, 10.0, 10.0],
            [x, -10.0, 10.0],
        ],
        &[0, 2, 1, 0, 3, 2],
    )
}

/// A closed slab spanning x and z in [-10, 10] whose top is the plane y = 0.
fn ground() -> WorldMesh {
    let (x0, x1, y0, y1, z0, z1) = (-10.0, 10.0, -1.0, 0.0, -10.0, 10.0);
    mesh(
        &[
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ],
        &[
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 3, 7, 6, 3, 6, 2, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6,
            5, 0, 1, 5, 0, 5, 4,
        ],
    )
}

fn can_at(x: f32) -> LooseSpawn {
    LooseSpawn {
        position: Vec3::new(x, 0.0, 0.0),
        ..LooseSpawn::new(
            LooseShape::Cylinder {
                half_height: 0.15,
                radius: 0.1,
            },
            0.4,
        )
    }
}

fn box_at(position: Vec3) -> LooseSpawn {
    LooseSpawn {
        position,
        ..LooseSpawn::new(
            LooseShape::Box {
                half_extents: Vec3::splat(0.2),
            },
            1.0,
        )
    }
}

fn along_x() -> RayQuery {
    RayQuery {
        origin: Vec3::ZERO,
        direction: Vec3::X,
        max_distance: 20.0,
        ignore: None,
    }
}

const WALL_TAG: HitTag = HitTag(7);

/// A weightless world with a can at x = 3 and, optionally, a tagged wall at `wall_x`.
fn can_and_wall(wall_x: f32) -> (PhysicsWorld, LooseId) {
    let mut world = PhysicsWorld::new();
    world.set_gravity(0.0);
    world.set_world_mesh(WorldMeshId(1), &wall(wall_x), WALL_TAG);
    let can = world.spawn_loose(&can_at(3.0));
    world.step(DT);
    (world, can)
}

fn assert_near(actual: Vec3, expected: Vec3) {
    assert!(
        (actual - expected).length() < EPS,
        "expected {expected:?}, got {actual:?}"
    );
}

#[test]
fn a_ray_with_loose_reports_the_can_and_its_point() {
    let mut world = PhysicsWorld::new();
    world.set_gravity(0.0);
    world.set_world_mesh(WorldMeshId(1), &wall(5.0), WALL_TAG);
    let decoy = world.spawn_loose(&can_at(4.0));
    let target = world.spawn_loose(&can_at(3.0));
    world.step(DT);

    let hit = world
        .cast_ray_with_loose(&along_x())
        .expect("the can is in range");

    assert_ne!(target, decoy);
    assert_eq!(hit.target, RayTarget::Loose(target));
    assert_near(hit.point, Vec3::new(2.9, 0.0, 0.0));
    assert!(
        (hit.distance - 2.9).abs() < EPS,
        "distance {}",
        hit.distance
    );
    assert_near(hit.normal, Vec3::NEG_X);
}

#[test]
fn an_ordinary_ray_passes_the_can_to_the_wall() {
    let (world, _can) = can_and_wall(5.0);

    let hit = world.cast_ray(&along_x()).expect("the wall is in range");

    assert_eq!(hit.tag, WALL_TAG);
    assert!(
        (hit.distance - 5.0).abs() < EPS,
        "distance {}",
        hit.distance
    );
}

#[test]
fn a_ray_with_loose_reports_a_nearer_surface_first() {
    let (world, _can) = can_and_wall(2.0);

    let hit = world
        .cast_ray_with_loose(&along_x())
        .expect("the wall is in range");

    assert_eq!(hit.target, RayTarget::Surface(WALL_TAG));
    assert!(
        (hit.distance - 2.0).abs() < EPS,
        "distance {}",
        hit.distance
    );
}

#[test]
fn a_ray_with_loose_ignores_the_named_character() {
    let (mut world, can) = can_and_wall(5.0);
    let character = world.add_character(Vec3::new(1.0, 0.0, 0.0));
    world
        .set_hit_volumes(
            character,
            &[HitVolume {
                offset: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                half_extents: Vec3::splat(0.5),
                tag: HitTag(3),
            }],
        )
        .expect("the character is alive");
    world.step(DT);

    let blocked = world.cast_ray_with_loose(&along_x());
    let ignoring = world.cast_ray_with_loose(&RayQuery {
        ignore: Some(character),
        ..along_x()
    });

    assert_eq!(
        blocked.map(|hit| hit.target),
        Some(RayTarget::Surface(HitTag(3))),
        "the character's hit volume stops the ray"
    );
    assert_eq!(
        ignoring.map(|hit| hit.target),
        Some(RayTarget::Loose(can)),
        "ignoring the character lets the ray reach the can"
    );
}

#[test]
fn an_invalid_direction_hits_nothing() {
    let (world, can) = can_and_wall(5.0);
    let bad_directions = [
        Vec3::ZERO,
        Vec3::new(f32::NAN, 0.0, 0.0),
        Vec3::new(f32::INFINITY, 0.0, 0.0),
        Vec3::new(1.0, 0.0, f32::NAN),
    ];
    let bad_origins = [
        Vec3::new(f32::NAN, 0.0, 0.0),
        Vec3::new(0.0, f32::INFINITY, 0.0),
        Vec3::new(0.0, 0.0, f32::NEG_INFINITY),
    ];

    let control = world.cast_ray_with_loose(&along_x());

    assert_eq!(control.map(|hit| hit.target), Some(RayTarget::Loose(can)));
    for direction in bad_directions {
        let hit = world.cast_ray_with_loose(&RayQuery {
            direction,
            ..along_x()
        });
        assert_eq!(hit, None, "direction {direction:?}");
    }
    for origin in bad_origins {
        let hit = world.cast_ray_with_loose(&RayQuery {
            origin,
            ..along_x()
        });
        assert_eq!(hit, None, "origin {origin:?}");
    }
}

#[test]
fn a_non_positive_or_nan_max_distance_hits_nothing() {
    let (world, can) = can_and_wall(5.0);

    let control = world.cast_ray_with_loose(&along_x());

    assert_eq!(control.map(|hit| hit.target), Some(RayTarget::Loose(can)));
    for max_distance in [0.0, -1.0, f32::NEG_INFINITY, f32::NAN] {
        let hit = world.cast_ray_with_loose(&RayQuery {
            max_distance,
            ..along_x()
        });
        assert_eq!(hit, None, "max_distance {max_distance}");
    }
}

#[test]
fn max_distance_limits_a_ray_with_loose() {
    let (world, can) = can_and_wall(5.0);

    let short = world.cast_ray_with_loose(&RayQuery {
        max_distance: 2.0,
        ..along_x()
    });
    let long = world.cast_ray_with_loose(&RayQuery {
        max_distance: 3.5,
        ..along_x()
    });

    assert_eq!(short, None, "the can is beyond max_distance");
    assert_eq!(long.map(|hit| hit.target), Some(RayTarget::Loose(can)));
}

#[test]
fn untagged_colliders_do_not_stop_a_ray_with_loose() {
    let (mut world, can) = can_and_wall(5.0);
    world.add_character(Vec3::new(1.0, 0.0, 0.0));
    world.add_dynamic_sphere(Vec3::new(2.0, 0.0, 0.0), 0.3);
    world.step(DT);

    let hit = world.cast_ray_with_loose(&along_x());

    assert_eq!(hit.map(|hit| hit.target), Some(RayTarget::Loose(can)));
}

/// A weightless world holding one 1 kg box at the origin.
fn weightless_box() -> (PhysicsWorld, LooseId) {
    let mut world = PhysicsWorld::new();
    world.set_gravity(0.0);
    let id = world.spawn_loose(&box_at(Vec3::ZERO));
    (world, id)
}

fn state(world: &PhysicsWorld, id: LooseId) -> LooseState {
    world.loose(id).expect("the object is alive")
}

#[test]
fn an_off_centre_push_moves_along_it_and_spins() {
    let (mut world, id) = weightless_box();

    world
        .push_loose(id, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 0.05, 0.0))
        .expect("the object is alive");
    let at_once = state(&world, id);
    world.step(DT);
    let after = state(&world, id);

    assert_near(at_once.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
    assert_near(after.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
    // Torque r x J = (0, 0.05, 0) x (2, 0, 0) = (0, 0, -0.1); a 1 kg cube of 0.4 m side has
    // inertia 0.4^2 / 6 kg m^2 about each axis, so the spin is -0.1 / 0.0267 = -3.75 rad/s.
    assert!(
        (after.angular_velocity.z + 3.75).abs() < 0.2,
        "spin {:?}",
        after.angular_velocity
    );
    assert!(
        after.angular_velocity.x.abs() < 0.05 && after.angular_velocity.y.abs() < 0.05,
        "spin {:?}",
        after.angular_velocity
    );
    assert!(after.position.x > 0.0, "moved to {:?}", after.position);
}

#[test]
fn a_central_push_does_not_spin() {
    let mut world = PhysicsWorld::new();
    world.set_gravity(0.0);
    let centre = Vec3::new(0.0, 1.0, 0.0);
    let id = world.spawn_loose(&box_at(centre));

    world
        .push_loose(id, Vec3::new(2.0, 0.0, 0.0), centre)
        .expect("the object is alive");
    world.step(DT);
    let after = state(&world, id);

    assert_near(after.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
    assert!(
        after.angular_velocity.length() < 1e-4,
        "spin {:?}",
        after.angular_velocity
    );
}

#[test]
fn a_push_goes_only_to_the_named_object() {
    let mut world = PhysicsWorld::new();
    world.set_gravity(0.0);
    let pushed = world.spawn_loose(&box_at(Vec3::ZERO));
    let bystander_spawn = box_at(Vec3::new(3.0, 0.0, 0.0));
    let bystander = world.spawn_loose(&bystander_spawn);

    world
        .push_loose(pushed, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 0.05, 0.0))
        .expect("the object is alive");
    world.step(DT);
    let moved = state(&world, pushed);
    let untouched = state(&world, bystander);

    assert_near(moved.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
    assert_eq!(untouched.linear_velocity, Vec3::ZERO);
    assert_eq!(untouched.angular_velocity, Vec3::ZERO);
    assert_eq!(untouched.position, bystander_spawn.position);
}

#[test]
fn a_push_wakes_a_sleeper() {
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(1), &ground(), WALL_TAG);
    let can = world.spawn_loose(&LooseSpawn {
        position: Vec3::new(0.0, 0.16, 0.0),
        ..can_at(0.0)
    });
    for _ in 0..1200 {
        if state(&world, can).asleep {
            break;
        }
        world.step(DT);
    }
    assert!(state(&world, can).asleep, "the can settles and sleeps");

    world
        .push_loose(can, Vec3::new(0.4, 0.0, 0.0), Vec3::new(0.0, 0.16, 0.0))
        .expect("the can is alive");
    world.step(DT);

    assert!(!state(&world, can).asleep, "the push woke the can");
}

#[test]
fn pushes_in_a_tick_add_up() {
    let point = Vec3::new(0.0, 0.05, 0.0);
    let (mut twice, id_twice) = weightless_box();
    let (mut once, id_once) = weightless_box();

    for _ in 0..2 {
        twice
            .push_loose(id_twice, Vec3::new(1.0, 0.0, 0.0), point)
            .expect("the object is alive");
    }
    once.push_loose(id_once, Vec3::new(2.0, 0.0, 0.0), point)
        .expect("the object is alive");
    twice.step(DT);
    once.step(DT);
    let (twice, once) = (state(&twice, id_twice), state(&once, id_once));

    assert_near(twice.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
    assert_near(twice.linear_velocity, once.linear_velocity);
    assert_near(twice.angular_velocity, once.angular_velocity);
    assert!(twice.angular_velocity.length() > 0.5, "the pushes spin it");
    assert_near(twice.position, once.position);
}

#[test]
fn pushing_an_unknown_or_removed_object_is_refused() {
    let (mut world, id) = weightless_box();
    let (_other_world, stranger) = {
        let mut other = PhysicsWorld::new();
        let first = other.spawn_loose(&box_at(Vec3::ZERO));
        let second = other.spawn_loose(&box_at(Vec3::ZERO));
        (other, second.max(first))
    };
    world.remove_loose(id).expect("the object is alive");

    let removed = world.push_loose(id, Vec3::X, Vec3::ZERO);
    let unknown = world.push_loose(stranger, Vec3::X, Vec3::ZERO);

    assert_eq!(removed, Err(UnknownLoose));
    assert_eq!(unknown, Err(UnknownLoose));
}

#[test]
#[should_panic(expected = "finite")]
fn a_non_finite_push_panics() {
    let (mut world, id) = weightless_box();

    let _ = world.push_loose(id, Vec3::new(f32::NAN, 0.0, 0.0), Vec3::ZERO);
}

#[test]
#[should_panic(expected = "finite")]
fn a_non_finite_push_point_panics() {
    let (mut world, id) = weightless_box();

    let _ = world.push_loose(id, Vec3::X, Vec3::new(0.0, f32::INFINITY, 0.0));
}

#[test]
fn a_push_survives_a_save_before_the_step() {
    let (mut world, id) = weightless_box();
    world
        .push_loose(id, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 0.05, 0.0))
        .expect("the object is alive");
    let records = world.loose_records();
    let mut restored = PhysicsWorld::new();
    restored.set_gravity(0.0);
    restored
        .restore_loose(&records)
        .expect("the records are valid");

    let pushed = state(&world, id);
    let before_step = state(&restored, id);
    world.step(DT);
    restored.step(DT);

    assert_near(pushed.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
    assert_eq!(before_step.linear_velocity, pushed.linear_velocity);
    assert_eq!(before_step.angular_velocity, pushed.angular_velocity);
    assert!(
        before_step.angular_velocity.z < -3.0,
        "spin {:?}",
        before_step.angular_velocity
    );
    assert_eq!(state(&restored, id), state(&world, id));
}

const TICKS: usize = 300;

/// Runs the scripted spawns and, when `pushed`, the scripted pushes; one state list per tick.
fn run_script(pushed: bool) -> Vec<Vec<(LooseId, LooseState)>> {
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(1), &ground(), WALL_TAG);
    let mut ids: Vec<LooseId> = Vec::new();
    let mut history = Vec::new();
    for tick in 0..TICKS {
        match tick {
            0 => {
                ids.push(world.spawn_loose(&box_at(Vec3::new(0.0, 0.3, 0.0))));
                ids.push(world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(2.0, 0.16, 0.0),
                    ..can_at(2.0)
                }));
            }
            60 => ids.push(world.spawn_loose(&box_at(Vec3::new(1.0, 1.0, 0.5)))),
            _ => {}
        }
        if pushed {
            let pushes: &[(usize, Vec3, Vec3)] = match tick {
                30 => &[(0, Vec3::new(3.0, 0.0, 1.0), Vec3::new(0.1, 0.35, 0.0))],
                100 => &[
                    (1, Vec3::new(-1.0, 2.0, 0.0), Vec3::new(2.0, 0.2, 0.05)),
                    (2, Vec3::new(0.0, 1.0, -2.0), Vec3::new(1.0, 1.1, 0.5)),
                ],
                200 => &[
                    (0, Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.0, 0.3, 0.0)),
                    (0, Vec3::new(0.0, 0.0, 0.7), Vec3::new(0.1, 0.3, 0.0)),
                ],
                _ => &[],
            };
            for &(which, impulse, point) in pushes {
                world
                    .push_loose(ids[which], impulse, point)
                    .expect("the object is alive");
            }
        }
        world.step(DT);
        history.push(world.loose_states().collect());
    }
    history
}

#[test]
fn pushes_replay_identically() {
    let first = run_script(true);
    let second = run_script(true);
    let unpushed = run_script(false);

    for (tick, (a, b)) in first.iter().zip(&second).enumerate() {
        assert_eq!(a, b, "tick {tick}");
    }
    assert_ne!(first, unpushed, "the pushes change the run");
    assert_ne!(
        first.last(),
        unpushed.last(),
        "the pushes change where the run ends"
    );
}

#[test]
fn a_ray_from_inside_a_can_reports_that_can_at_distance_zero() {
    let (world, can) = can_and_wall(5.0);

    let hit = world
        .cast_ray_with_loose(&RayQuery {
            origin: Vec3::new(3.0, 0.0, 0.0),
            ..along_x()
        })
        .expect("the ray starts inside the can");

    assert_eq!(hit.target, RayTarget::Loose(can));
    assert_eq!(hit.distance, 0.0);
    assert!(hit.point.is_finite(), "point {:?}", hit.point);
    assert!(hit.normal.is_finite(), "normal {:?}", hit.normal);
}

#[test]
fn a_far_off_push_point_keeps_the_state_finite() {
    let (mut world, id) = weightless_box();

    world
        .push_loose(id, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 1000.0, 0.0))
        .expect("the object is alive");
    world.step(DT);
    let after = state(&world, id);

    assert!(after.linear_velocity.is_finite(), "{after:?}");
    assert!(after.angular_velocity.is_finite(), "{after:?}");
    assert!(after.position.is_finite(), "{after:?}");
    assert!(after.rotation.is_finite(), "{after:?}");
    assert_near(after.linear_velocity, Vec3::new(2.0, 0.0, 0.0));
}

#[test]
fn a_push_along_a_hits_own_normal_moves_the_can_away_without_spin() {
    let (mut world, can) = can_and_wall(5.0);
    let hit = world
        .cast_ray_with_loose(&along_x())
        .expect("the can is in range");

    world
        .push_loose(can, -hit.normal * 2.0, hit.point)
        .expect("the can is alive");
    world.step(DT);
    let after = state(&world, can);

    assert_eq!(hit.target, RayTarget::Loose(can));
    assert!(after.linear_velocity.x > 1.0, "{after:?}");
    assert!(
        after.angular_velocity.length() < 0.01,
        "spin {:?}",
        after.angular_velocity
    );
}
