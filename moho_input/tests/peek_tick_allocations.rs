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
