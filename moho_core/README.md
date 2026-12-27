# moho_core

Core engine types and foundational systems for the Moho game engine. This crate provides the fundamental building blocks used across the engine.

## 1 Core Systems

### 1.1 Event Bus

Thread-safe, type-safe publish/subscribe system for decoupled communication between engine systems.

**Key Features:**
- Priority-based handler execution
- Optional event history for debugging
- 11.4M events/second throughput
- <1% frame budget at 60 FPS

**Quick Example:**
```rust
use moho_core::events::{EventBus, UiEvent};
use std::sync::Arc;

let bus = Arc::new(EventBus::new());

// Subscribe to events
bus.subscribe(|event: &UiEvent| {
    println!("Received: {:?}", event);
});

// Publish events
bus.publish(UiEvent::MenuShown { name: "main".to_string() });
```

**Event Types:**
- `SystemEvent` - Lifecycle, frames, errors
- `UiEvent` - Menus, overlays, settings, scene and window requests
- `AudioEvent` - Sound effects, music
- `InputEvent` - Keyboard, mouse
- `GraphicsEvent` - Lighting, time of day, graphics settings, render modes
- `DebugEvent` - Console commands, cheats, quality settings, markers

Events that belong to one game line live in that line's crates, for example `flagstone_game::events::GameEvent`.

**Priority System:**
```rust
// High priority (-10) runs first
bus.subscribe_with_priority(|event: &InputEvent| {
    // UI input capture
}, -10);

// Normal priority (0) - default
bus.subscribe(|event: &InputEvent| {
    // Game input handling
});

// Low priority (10) runs last
bus.subscribe_with_priority(|event: &InputEvent| {
    // Logging/analytics
}, 10);
```

**Important Limitation:** Publishing from within a handler causes RwLock deadlock. Use channels to defer cascading events:

```rust
use moho_core::events::AudioEvent;
use std::sync::mpsc;

let (tx, rx) = mpsc::channel();

bus.subscribe(move |event: &UiEvent| {
    if matches!(event, UiEvent::ResumeRequested) {
        tx.send(AudioEvent::ButtonClick).ok();
    }
});

// In frame loop:
for audio_event in rx.try_iter() {
    bus.publish(audio_event);
}
```

See `../wiki/reference/event-bus-best-practices.md` for detailed usage patterns.

### 1.2 Game Clock

The day/night clock is not part of this crate. It is [`moho_app::GameClock`](../moho_app/src/clock.rs).

## 2 Testing

```bash
# All tests
cargo test --package moho_core

# Event bus only
cargo test --package moho_core events::tests

# Performance benchmarks
cargo bench --bench event_bus_bench
```

## 3 Performance Characteristics

- **Event Bus**: <0.01% frame time (60 FPS target)

## 4 Thread Safety

- **EventBus**: `Send + Sync` (Arc<RwLock<_>>)
