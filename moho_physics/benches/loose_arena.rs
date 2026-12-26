use criterion::{criterion_group, criterion_main, Criterion};
use moho_physics::PhysicsWorld;
use std::hint::black_box;

const DT: f32 = 1.0 / 60.0;
const TIMED_TICKS: u32 = 600;
const SETTLE_TICKS: u32 = 900;
const SETTLED_OBJECTS: usize = 50;

/// An arena that has run long enough for every object to sleep.
fn settled(objects: usize) -> PhysicsWorld {
    let (mut world, _) = PhysicsWorld::loose_arena(objects);
    for _ in 0..SETTLE_TICKS {
        world.step(DT);
    }
    world
}

fn bench_case(c: &mut Criterion, name: &str, objects: usize) {
    let mut world = settled(objects);
    c.bench_function(name, |b| {
        b.iter(|| {
            for _ in 0..TIMED_TICKS {
                world.step(black_box(DT));
            }
            black_box(world.loose_count())
        });
    });
}

fn bench_loose_arena(c: &mut Criterion) {
    bench_case(c, "empty_arena_600_ticks", 0);
    bench_case(c, "settled_fifty_600_ticks", SETTLED_OBJECTS);
}

criterion_group!(benches, bench_loose_arena);
criterion_main!(benches);
