use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use moho_physics::PhysicsWorld;
use std::hint::black_box;

const DT: f32 = 1.0 / 60.0;
const TICKS: u32 = 600;
const OBJECTS: usize = 50;

/// An arena that has run long enough for every object to sleep.
fn settled(objects: usize) -> PhysicsWorld {
    let (mut world, _) = PhysicsWorld::loose_arena(objects);
    for _ in 0..900 {
        world.step(DT);
    }
    world
}

fn step_600_ticks(world: &mut PhysicsWorld) {
    for _ in 0..TICKS {
        world.step(black_box(DT));
    }
}

fn bench_loose_arena(c: &mut Criterion) {
    c.bench_function("empty_arena_600_ticks", |b| {
        b.iter_batched_ref(
            || settled(0),
            |world| {
                step_600_ticks(world);
                black_box(world.loose_count())
            },
            BatchSize::LargeInput,
        );
    });

    c.bench_function("settled_fifty_600_ticks", |b| {
        b.iter_batched_ref(
            || settled(OBJECTS),
            |world| {
                step_600_ticks(world);
                black_box(world.loose_count())
            },
            BatchSize::LargeInput,
        );
    });
}

criterion_group!(benches, bench_loose_arena);
criterion_main!(benches);
