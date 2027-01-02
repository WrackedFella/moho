//! Shared builders for the crate's tests: small hand-made worlds and tuning values.
//!
//! Each system's fixtures live in its own module, re-exported here whole so every
//! `crate::test_support::name` path resolves. A helper used across systems stays in this file.

mod arena;
mod assets;
mod baked;
mod config;
mod flight;
mod gear;
mod world;

use std::io::Write;
use std::sync::{Arc, Mutex};

use moho_input::Action;
use moho_input::action_map::ActionMap;
use moho_input::bindings::Input;
use searchlight_rules::prelude::Ballistics;

use crate::input::SearchlightAction;

pub(crate) use arena::*;
pub(crate) use assets::*;
pub(crate) use baked::*;
pub(crate) use config::*;
pub(crate) use flight::*;
pub(crate) use gear::*;
pub(crate) use world::*;

pub(crate) const DT: f32 = 1.0 / 60.0;

/// What `test_round` flies with: the shipped 5.56 mm ball.
pub(crate) const TEST_BALLISTICS: Ballistics = Ballistics {
    muzzle_velocity: 940.0,
    drag: 1.0,
};

/// Collects what `tracing` writes while `run` executes.
pub(crate) fn logged(run: impl FnOnce()) -> String {
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log sink").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let buffer = Arc::new(Mutex::new(Vec::new()));
    let writer = Arc::clone(&buffer);
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || Sink(Arc::clone(&writer)))
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, run);
    let bytes = buffer.lock().expect("log sink").clone();
    String::from_utf8(bytes).expect("log output is utf-8")
}

/// Presses the first default binding of `action` on `map`.
pub(crate) fn press(map: &mut ActionMap<SearchlightAction>, action: SearchlightAction) {
    match action.default_bindings()[0].input {
        Input::Key(key) => map.key(key, true),
        Input::Mouse(button) => map.mouse_button(button, true),
        Input::Pad(_) => panic!("the first default binding of {action:?} is a pad input"),
    }
}
