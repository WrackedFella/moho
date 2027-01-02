# moho_audio

Cross-platform audio system for the Moho engine. Provides sound effect playback, background music management, and event-driven audio triggers.

## 1 Architecture

The audio system is built around five core components:

- **`AudioSystem`** - Main coordinator for audio playback and asset management
- **`AudioSource`** - Individual audio file representation with category metadata
- **`AudioEvent`** - Event types for triggering UI and game sounds
- **`AudioSettings`** - User-configurable volume controls per category
- **`AudioOutput`** - The port `AudioSystem` plays through: Kira on the default device in game, a recording fake in tests

## 2 Quick Start

```rust
use moho_audio::{AudioSystem, AudioEvent};

// Initialize the audio system (opens default audio device). UI events play the click the
// game names, or nothing when it passes `None`.
let mut audio_system = AudioSystem::new(Some("assets/audio/ui/button_click.mp3".into()))?;

// Play a sound effect at full volume
audio_system.play_sound("assets/sfx/explosion.wav", 1.0)?;

// Handle event-driven audio (automatically uses cached UI sounds)
audio_system.handle_event(AudioEvent::ButtonClick);

// Play background music (loops automatically)
audio_system.play_music("assets/music/menu_theme.ogg")?;
```

### 2.1 How far a placed sound carries

A placed sound fades by distance and is not played past 100 m. A game can give it a reach
instead: the distance in metres at which it has faded to silence. Volume and reach stay two
values, so a game makes a soft step soft with its volume.

```rust
use moho_audio::{AudioSource, Reach};

let step = AudioSource::new("assets/sfx/step.wav")
    .with_volume(0.4)
    .with_position([3.0, 0.0, -2.0])
    .with_reach(Reach::new(8.0)?); // an invalid reach (zero, negative, NaN, infinite) is an error
audio_system.play_audio_source(&step)?;
```

A reach has no effect on a sound without a position.

### 2.2 A sound with something in the way

A game that knows a wall stands between a placed sound and the listener gives a `Blockage`,
from `Blockage::NONE` to `Blockage::FULL`. The engine takes the high tones away to match, so
the sound is dull and not only quiet. Volume, side and reach are unchanged.

```rust
use moho_audio::{AudioSource, Blockage, Reach};

let step = AudioSource::new("assets/sfx/step.wav")
    .with_position([3.0, 0.0, -2.0])
    .with_reach(Reach::new(4.0)?)
    .with_blockage(Blockage::FULL); // an amount outside 0 to 1 is an error from `Blockage::new`
audio_system.play_audio_source(&step)?;
```

A blockage has no effect on a sound without a position.

### 2.3 The place the listener is in

A game names the kind of place the listener is in, such as a tunnel, a hall or outdoors, and
sound effects and voices echo to match, with or without a position. Interface sounds and music
stay dry. `None` is a place without an echo. The game keeps its own names for places; it may
call `set_reverb` every frame, since only a change of place takes effect.

```rust
use moho_audio::Reverb;

// A tail of 3.1 s, high tones dying out early, the echo at half level.
let tunnel = Reverb::new(3.1)?.with_damping(0.1)?.with_level(0.5)?; // out of range is an error
audio_system.set_reverb(Some(tunnel));
audio_system.set_reverb(None); // outdoors
```

Starting values to tune by ear: a small room is 0.7 s with damping 0.5, a hall 1.3 s with 0.3,
a tunnel 3.1 s with 0.1. A change of place glides over half a second.

### 2.4 A sound that plays for as long as the game wants

A radio, a generator or a long line of speech is a long sound. It stays in its place as the
listener walks round it, fades out of reach and is heard again, further on in its programme, on
return. The game describes it with an `AudioSource`, as for a short sound, and keeps the
`SoundId` it gets back. A source without a place (no position, or an interface or music
category) is refused with `AudioError::NoPlace`.

```rust
use moho_audio::{AudioSource, Layer, Reach};

// A generator: a hum and a quieter rattle that start together and stay in step.
let hum = AudioSource::new("assets/sfx/hum.ogg")
    .with_looping(true)
    .with_position([4.0, 0.0, -6.0])
    .with_reach(Reach::new(30.0)?);
let generator = audio_system.start_long_sound(&hum, &[Layer::new("assets/sfx/rattle.ogg", 0.3)])?;

audio_system.set_layer_volume(generator, 1, 0.9)?; // layer 0 is the hum
audio_system.move_sound(generator, [5.0, 0.0, -6.0]);
audio_system.stop_sound(generator);
```

A sound that is over is not an error: a call on it does nothing, and `is_playing` tells
whether it is over. `is_playing` must not decide anything in the simulation. `stop_audio` also
fades out the long sounds of the category it is given, or all of them for `None`.

Every layer of a long sound is decoded in full when it starts, not streamed: a stream cannot
return to a place part-way through. A minute at 44.1 kHz takes about 21 MB, and a sound a few
seconds long starts in milliseconds.

## 3 Event-Driven Audio

Use `AudioEvent` for UI interactions to ensure responsive, low-latency playback:

```rust
use moho_audio::AudioEvent;

// Common UI events (automatically mapped to pre-loaded sounds)
audio_system.handle_event(AudioEvent::ButtonClick);
audio_system.handle_event(AudioEvent::MenuOpen);
audio_system.handle_event(AudioEvent::Error);
```

UI sounds are pre-loaded during initialization to eliminate loading delays.

## 4 Volume Control

Adjust volume per audio category:

```rust
use moho_audio::AudioSettings;

let mut settings = AudioSettings::default();
settings.master_volume = 0.8;      // 80% overall volume
settings.music_volume = 0.5;        // 50% music volume
settings.sfx_volume = 1.0;          // 100% sound effects volume
settings.ui_volume = 0.7;           // 70% UI sound volume

audio_system.update_settings(settings);
```

## 5 Audio Categories

Audio sources are categorized for volume control:

- **Music** - Background music, ambient loops
- **SFX** - In-game sound effects (explosions, footsteps, etc.)
- **UI** - Interface sounds (clicks, menu transitions)
- **Voice** - Dialog and voiceover (future use)

## 6 Supported Formats

- WAV (uncompressed, lowest latency)
- OGG Vorbis (compressed, good quality)
- MP3 (widely supported)
- FLAC (lossless, larger files)

## 7 Performance Characteristics

- **UI Sound Latency**: <5ms (pre-loaded)
- **Other Sound Latency**: 10-50ms (loaded on-demand)
- **Memory Usage**: ~1-5MB for cached UI sounds
- **Background Music**: Streamed, decoded on its own thread while it plays (a looping FLAC is decoded in full, because Kira 0.12.6 cannot return a FLAC stream to its start)
- **Other sounds**: Decoded in full when they start
- **Long sounds**: Every layer decoded in full when it starts (21 MB a minute at 44.1 kHz); about 0.3% of a core while heard, nothing out of reach

## 8 Thread Safety

The main loop owns `AudioSystem`. Other threads reach it through a channel, never by holding it. (Kira's manager and sound handles are themselves `Send + Sync`; this is our rule, not a library limit.)

## 9 Testing

```bash
# Run unit tests
cargo test --package moho_audio

# Test audio playback (requires audio output device)
cargo run --example audio_test
```

## 10 Future Plans

- Audio mixing and dynamic volume adjustment
- Real-time audio effects (reverb, echo)
- Streaming large audio files
- Voice chat integration

