//! Previewing every drawn frame must not allocate once the storage is warm. Its own
//! integration binary keeps other tests' allocations out of the count.

use allocation_counter::measure;
use moho_input::action_map::{ActionFrame, ActionMap, TickPreview};
use moho_input::bindings::{Action, ActionBindings, Binding};
use moho_input::key::Key;
use std::collections::BTreeMap;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum Shooter {
    Check,
    Fire,
    Inspect,
    Reload,
}

impl Action for Shooter {
    type State = ();

    const ALL: &'static [Self] = &[
        Shooter::Check,
        Shooter::Fire,
        Shooter::Inspect,
        Shooter::Reload,
    ];

    const HOLD_TICKS: u32 = 6;
    const DOUBLE_TICKS: u32 = 5;

    fn name(self) -> &'static str {
        match self {
            Shooter::Check => "check",
            Shooter::Fire => "fire",
            Shooter::Inspect => "inspect",
            Shooter::Reload => "reload",
        }
    }

    fn default_bindings(self) -> &'static [Binding] {
        match self {
            Shooter::Check => const { &[Binding::key(Key::R).held()] },
            Shooter::Fire => const { &[Binding::key(Key::R)] },
            Shooter::Inspect => const { &[Binding::key(Key::Y).doubled()] },
            Shooter::Reload => const { &[Binding::key(Key::Y)] },
        }
    }
}

#[test]
fn a_preview_after_the_map_outgrew_its_storage_equals_the_tick_and_then_allocates_nothing() {
    let (bindings, _) = ActionBindings::<Shooter>::load(&BTreeMap::new());
    let mut map = ActionMap::new(bindings, 1.0);
    let mut storage = TickPreview::default();
    map.key(Key::W, true);
    map.peek_tick(&mut storage);
    for key in [
        Key::A,
        Key::B,
        Key::C,
        Key::D,
        Key::E,
        Key::F,
        Key::G,
        Key::H,
        Key::I,
        Key::J,
        Key::K,
        Key::L,
        Key::M,
        Key::N,
        Key::O,
        Key::P,
        Key::Q,
        Key::R,
        Key::S,
        Key::T,
    ] {
        map.key(key, true);
    }

    let grown = map.peek_tick(&mut storage);
    let rewarmed = map.peek_tick(&mut storage);
    let mut previews = Vec::with_capacity(4);
    let allocations = measure(|| {
        for _ in 0..4 {
            previews.push(map.peek_tick(&mut storage));
        }
    })
    .count_total;
    let tick = map.end_tick();

    assert_eq!(grown, tick);
    assert_eq!(rewarmed, tick);
    assert_eq!(previews, vec![tick; 4]);
    assert_eq!(allocations, 0, "previews allocated after re-warming");
}

#[test]
fn steady_state_preview_allocates_nothing() {
    let (bindings, _) = ActionBindings::<Shooter>::load(&BTreeMap::new());
    let mut map = ActionMap::new(bindings, 1.0);
    let mut storage = TickPreview::default();
    map.key(Key::Y, true);
    map.key(Key::Y, false);
    map.key(Key::R, true);
    let warm = map.peek_tick(&mut storage);
    let ticks = Shooter::HOLD_TICKS.max(Shooter::DOUBLE_TICKS) + 3;
    let mut allocations = 0;
    let mut hold_matured = false;
    let mut window_closed = false;

    for _ in 0..ticks {
        let mut previews: Option<ActionFrame<Shooter>> = None;
        allocations += measure(|| {
            for _ in 0..3 {
                previews = Some(map.peek_tick(&mut storage));
            }
        })
        .count_total;
        let mut frame = None;
        allocations += measure(|| frame = Some(map.end_tick())).count_total;
        let frame = frame.expect("end_tick ran");
        hold_matured |= frame.pressed(Shooter::Check);
        window_closed |= frame.released(Shooter::Reload);
        assert_eq!(previews, Some(frame), "the preview is the tick it previews");
    }

    assert!(
        !warm.held(Shooter::Check),
        "the hold had not matured when warmed"
    );
    assert!(hold_matured, "a hold matured while measuring");
    assert!(window_closed, "a double window closed while measuring");
    assert_eq!(allocations, 0, "previews and ticks allocated");
}
