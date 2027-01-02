use super::KiraOutput;
use crate::error::AudioError;
use crate::output::{AudioOutput, Playback};
use crate::spatial::StereoGain;
use crate::test_support::{flac_bytes, stereo_wav_bytes, wav_bytes};
use kira::backend::mock::{MockBackend, MockBackendSettings};
use kira::effect::Effect;
use kira::info::Info;
use kira::sound::static_sound::StaticSoundData;
use kira::track::MainTrackBuilder;
use kira::{AudioManager, AudioManagerSettings, Frame};
use proptest::prelude::*;
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Frames to consume so Kira's 10 ms (441 frame) fades are well past.
const SETTLE_FRAMES: usize = 4_000;
/// Amplitude 16384 / 32768.
const FILE_LEVEL: f32 = 0.5;
const TOLERANCE: f32 = 0.01;
/// How long a streamed sound may take to be decoded before the test gives up.
const DEADLINE: Duration = Duration::from_secs(10);
/// Frames in a row that must be silent for a sound to count as gone.
const SILENT_WINDOW: usize = 2_000;

/// Hands every frame that reaches the main track to the test.
struct Tap(Arc<Mutex<VecDeque<Frame>>>);

impl Effect for Tap {
    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        self.0
            .lock()
            .expect("the test holds the tap only between renders")
            .extend(input.iter().copied());
    }
}

/// An output on Kira's mock backend, and the ear of a listener at its main track.
struct Room {
    output: KiraOutput<MockBackend>,
    heard: Arc<Mutex<VecDeque<Frame>>>,
}

impl Room {
    fn new() -> Self {
        Self::with_capacity(128)
    }

    fn with_capacity(sounds: usize) -> Self {
        let heard = Arc::new(Mutex::new(VecDeque::new()));
        let main_track_builder = MainTrackBuilder::new()
            .sound_capacity(sounds)
            .with_built_effect(Box::new(Tap(Arc::clone(&heard))));
        let manager = AudioManager::<MockBackend>::new(AudioManagerSettings {
            main_track_builder,
            backend_settings: MockBackendSettings {
                sample_rate: 44_100,
            },
            ..Default::default()
        })
        .expect("the mock backend always starts");
        Self {
            output: KiraOutput::with_manager(manager),
            heard,
        }
    }

    fn render_block(&mut self) {
        let backend = self.output.manager.backend_mut();
        backend.on_start_processing();
        backend.process();
    }

    fn next_frame(&mut self) -> Frame {
        loop {
            let frame = self
                .heard
                .lock()
                .expect("the tap is not held while rendering is paused")
                .pop_front();
            match frame {
                Some(frame) => return frame,
                None => self.render_block(),
            }
        }
    }

    fn skip(&mut self, frames: usize) {
        for _ in 0..frames {
            self.next_frame();
        }
    }

    /// Frames until one is accepted, waiting for a streamed sound's decoder thread.
    #[track_caller]
    fn await_frame(&mut self, what: &str, accept: impl Fn(Frame) -> bool) -> Frame {
        let by = Instant::now() + DEADLINE;
        loop {
            let frame = self.next_frame();
            if accept(frame) {
                return frame;
            }
            assert!(Instant::now() < by, "never heard {what}");
            sleep(Duration::from_micros(50));
        }
    }

    #[track_caller]
    fn await_level(&mut self, left: f32, right: f32) {
        self.await_frame(&format!("frame ({left}, {right})"), |frame| {
            near(frame, left, right, TOLERANCE)
        });
    }

    /// Renders until `count` audible frames have passed, so a streamed sound that is still
    /// decoding does not count as time played.
    #[track_caller]
    fn hear_audible_frames(&mut self, count: usize) {
        let mut heard = 0;
        while heard < count {
            self.await_frame("a sound that plays on", audible);
            heard += 1;
        }
    }

    #[track_caller]
    fn assert_frame(&mut self, left: f32, right: f32) {
        let frame = self.next_frame();
        assert!(
            near(frame, left, right, TOLERANCE),
            "frame ({}, {}) != expected ({left}, {right})",
            frame.left,
            frame.right
        );
    }

    #[track_caller]
    fn assert_silent(&mut self) {
        for index in 0..SILENT_WINDOW {
            let frame = self.next_frame();
            assert!(
                near(frame, 0.0, 0.0, TOLERANCE),
                "frame {index} of the window is ({}, {}), not silent",
                frame.left,
                frame.right
            );
        }
    }
}

fn audible(frame: Frame) -> bool {
    frame.left.abs() > TOLERANCE || frame.right.abs() > TOLERANCE
}

fn near(frame: Frame, left: f32, right: f32, tolerance: f32) -> bool {
    (frame.left - left).abs() < tolerance && (frame.right - right).abs() < tolerance
}

fn playback(samples: u32, volume: f32, looped: bool) -> Playback {
    Playback {
        path: "tone.wav".to_owned(),
        bytes: wav_bytes(samples, 16_384),
        volume,
        looped,
        pan: None,
        low_pass_hz: None,
        echoes: false,
    }
}

/// A sound that is decoded in full (it does not loop) and one that is streamed (it loops
/// and is not placed), both long enough to outlast a test.
fn decoded_and_streamed() -> [(&'static str, Playback); 2] {
    [
        ("decoded", playback(40_000, 1.0, false)),
        ("streamed", playback(10_000, 1.0, true)),
    ]
}

mod blockage;
mod long;
mod reverb;

#[test]
fn flac_fixture_decodes_to_its_constant_level() {
    let data = StaticSoundData::from_cursor(Cursor::new(flac_bytes(10_000, 16_384)))
        .expect("the fixture is a valid FLAC");

    assert_eq!(data.num_frames(), 10_000);
    assert_eq!(data.sample_rate, 44_100);
    assert!(
        data.frames
            .iter()
            .all(|frame| near(*frame, FILE_LEVEL, FILE_LEVEL, 1e-4))
    );
}

#[test]
fn room_hears_a_sound_played_on_its_manager() {
    let mut room = Room::new();
    let data = StaticSoundData::from_cursor(Cursor::new(wav_bytes(40_000, 16_384)))
        .expect("the fixture is a valid WAV");

    let handle = room.output.manager.play(data);

    assert!(handle.is_ok());
    room.skip(SETTLE_FRAMES);
    room.assert_frame(FILE_LEVEL, FILE_LEVEL);
}

#[test]
fn started_voice_is_heard_at_its_volume() {
    let mut room = Room::new();

    let voice = room.output.start(playback(40_000, 0.5, false));

    assert!(voice.is_ok());
    room.skip(SETTLE_FRAMES);
    room.assert_frame(FILE_LEVEL * 0.5, FILE_LEVEL * 0.5);
}

#[test]
fn detached_voice_keeps_playing() {
    let mut room = Room::new();
    let voice = room
        .output
        .start(playback(40_000, 1.0, false))
        .expect("start");

    room.output.detach(voice);

    room.skip(SETTLE_FRAMES);
    room.assert_frame(FILE_LEVEL, FILE_LEVEL);
}

#[test]
fn unlooped_voice_falls_silent_when_its_file_ends() {
    let mut room = Room::new();
    let voice = room
        .output
        .start(playback(10_000, 1.0, false))
        .expect("start");
    room.skip(SETTLE_FRAMES);
    room.assert_frame(FILE_LEVEL, FILE_LEVEL);

    room.skip(10_000);

    room.assert_silent();
    drop(voice);
}

#[test]
fn looped_voice_plays_past_its_length() {
    let placed = StereoGain {
        left: 1.0,
        right: 1.0,
    };
    let rows = [
        ("streamed wav", playback(10_000, 1.0, true)),
        (
            "flac",
            Playback {
                path: "tone.flac".to_owned(),
                bytes: flac_bytes(10_000, 16_384),
                ..playback(0, 1.0, true)
            },
        ),
        (
            "placed",
            Playback {
                pan: Some(placed),
                ..playback(10_000, 1.0, true)
            },
        ),
    ];

    for (kind, request) in rows {
        let mut room = Room::new();
        let voice = room.output.start(request);
        assert!(voice.is_ok(), "{kind}: {:?}", voice.err());

        room.hear_audible_frames(25_000);

        room.await_level(FILE_LEVEL, FILE_LEVEL);
    }
}

proptest! {
    #[test]
    fn each_ear_gets_the_volume_times_its_gain(
        volume in 0.01f32..=1.0,
        left in 0.0f32..=1.0,
        right in 0.0f32..=1.0,
    ) {
        let mut room = Room::new();
        let request = Playback {
            pan: Some(StereoGain { left, right }),
            ..playback(40_000, volume, false)
        };

        let voice = room.output.start(request);

        prop_assert!(voice.is_ok());
        room.skip(SETTLE_FRAMES);
        let frame = room.next_frame();
        let expected_left = FILE_LEVEL * volume * left;
        let expected_right = FILE_LEVEL * volume * right;
        prop_assert!(
            near(frame, expected_left, expected_right, 1e-3),
            "frame ({}, {}) != expected ({expected_left}, {expected_right})",
            frame.left,
            frame.right
        );
    }
}

#[test]
fn panned_voice_is_louder_in_its_ear() {
    let rows = [
        (
            "east",
            StereoGain {
                left: 0.2,
                right: 0.8,
            },
            0.1,
            0.4,
        ),
        (
            "west",
            StereoGain {
                left: 0.8,
                right: 0.2,
            },
            0.4,
            0.1,
        ),
    ];

    for (side, pan, left, right) in rows {
        let mut room = Room::new();
        let request = Playback {
            pan: Some(pan),
            ..playback(40_000, 1.0, false)
        };

        let voice = room.output.start(request);

        assert!(voice.is_ok(), "{side}");
        room.skip(SETTLE_FRAMES);
        let frame = room.next_frame();
        assert!(
            near(frame, left, right, TOLERANCE),
            "{side}: frame ({}, {}) != expected ({left}, {right})",
            frame.left,
            frame.right
        );
    }
}

#[test]
fn panned_stereo_voice_is_averaged_before_panning() {
    let mut room = Room::new();
    let request = Playback {
        bytes: stereo_wav_bytes(40_000, 16_384, 0),
        pan: Some(StereoGain {
            left: 1.0,
            right: 0.5,
        }),
        ..playback(0, 1.0, false)
    };

    let voice = room.output.start(request);

    assert!(voice.is_ok());
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.25, 0.125);
}

#[test]
fn unpanned_voice_keeps_its_channels() {
    let mut room = Room::new();
    let request = Playback {
        bytes: stereo_wav_bytes(40_000, 16_384, 8_192),
        ..playback(0, 1.0, false)
    };

    let voice = room.output.start(request);

    assert!(voice.is_ok());
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.5, 0.25);
}

#[test]
fn set_volume_relevels_a_playing_voice() {
    for (kind, request) in decoded_and_streamed() {
        let mut room = Room::new();
        let mut voice = room.output.start(request).expect("start");
        room.await_level(FILE_LEVEL, FILE_LEVEL);

        room.output.set_volume(&mut voice, 0.25);

        room.skip(SETTLE_FRAMES);
        room.await_frame(&format!("{kind}: the quieter level"), |frame| {
            near(frame, FILE_LEVEL * 0.25, FILE_LEVEL * 0.25, TOLERANCE)
        });
    }
}

#[test]
fn stopped_voice_falls_silent() {
    for (kind, request) in decoded_and_streamed() {
        let mut room = Room::new();
        let voice = room.output.start(request).expect("start");
        room.await_level(FILE_LEVEL, FILE_LEVEL);

        room.output.stop(voice);

        room.skip(SETTLE_FRAMES);
        assert!(
            (0..SILENT_WINDOW).all(|_| near(room.next_frame(), 0.0, 0.0, TOLERANCE)),
            "{kind}: still audible after stop"
        );
    }
}

#[test]
fn undecodable_bytes_fail_to_load() {
    for looped in [false, true] {
        let mut room = Room::new();
        let request = Playback {
            path: "noise.wav".to_owned(),
            bytes: vec![0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4],
            volume: 1.0,
            looped,
            pan: None,
            low_pass_hz: None,
            echoes: false,
        };

        let result = room.output.start(request);

        match result.err() {
            Some(AudioError::LoadFailed(message)) => {
                assert!(message.contains("noise.wav"), "looped={looped}: {message}");
            }
            other => panic!("looped={looped}: expected LoadFailed, got {other:?}"),
        }
    }
}

#[test]
fn a_sound_past_the_limit_is_an_error_and_the_rest_play_on() {
    let mut room = Room::with_capacity(2);
    let first = room.output.start(playback(40_000, 0.5, false));
    let second = room.output.start(playback(40_000, 0.5, false));

    let third = room.output.start(playback(40_000, 0.5, false));

    assert!(first.is_ok() && second.is_ok());
    match third.err() {
        Some(AudioError::PlaybackFailed(_)) => {}
        other => panic!("expected PlaybackFailed, got {other:?}"),
    }
    room.skip(SETTLE_FRAMES);
    room.assert_frame(FILE_LEVEL * 0.5 * 2.0, FILE_LEVEL * 0.5 * 2.0);
}

/// Volumes at or under the floor, where Kira's own tolerance would hide a sound that is
/// still faintly audible.
const FLOOR_AND_BELOW: [f32; 4] = [0.001, 1e-6, 0.0, -1.0];
const STRICT: f32 = 1e-6;

#[test]
fn a_volume_at_or_under_the_floor_starts_silent() {
    for volume in FLOOR_AND_BELOW {
        for (kind, request) in decoded_and_streamed() {
            let mut room = Room::new();
            let request = Playback { volume, ..request };

            let voice = room.output.start(request);

            assert!(voice.is_ok(), "{kind} at {volume}");
            room.skip(SETTLE_FRAMES);
            assert!(
                (0..SILENT_WINDOW).all(|_| near(room.next_frame(), 0.0, 0.0, STRICT)),
                "{kind} at {volume} is audible"
            );
        }
    }
}

#[test]
fn set_volume_at_or_under_the_floor_falls_silent() {
    for volume in FLOOR_AND_BELOW {
        for (kind, request) in decoded_and_streamed() {
            let mut room = Room::new();
            let mut voice = room.output.start(request).expect("start");
            room.await_level(FILE_LEVEL, FILE_LEVEL);

            room.output.set_volume(&mut voice, volume);

            room.skip(SETTLE_FRAMES);
            assert!(
                (0..SILENT_WINDOW).all(|_| near(room.next_frame(), 0.0, 0.0, STRICT)),
                "{kind} at {volume} is audible"
            );
        }
    }
}

#[test]
fn a_nan_volume_is_silent_and_does_not_panic() {
    let decibels = super::to_decibels(f32::NAN);

    assert_eq!(decibels.as_amplitude(), 0.0);
}

#[test]
fn an_infinite_volume_gives_a_finite_level() {
    let decibels = super::to_decibels(f32::INFINITY);

    assert!(decibels.0.is_finite(), "{decibels:?}");
}

#[test]
fn a_gain_in_one_ear_pans_hard_to_that_ear() {
    let (_, left_only) = super::ear_levels(
        1.0,
        StereoGain {
            left: 1.0,
            right: 0.0,
        },
    );
    let (_, right_only) = super::ear_levels(
        1.0,
        StereoGain {
            left: 0.0,
            right: 1.0,
        },
    );

    assert_eq!(left_only, kira::Panning::LEFT);
    assert_eq!(right_only, kira::Panning::RIGHT);
}

#[test]
fn gains_of_zero_give_volume_zero() {
    let (volume, _) = super::ear_levels(
        1.0,
        StereoGain {
            left: 0.0,
            right: 0.0,
        },
    );

    assert_eq!(volume, 0.0);
}

#[test]
fn a_placed_looped_voice_muted_and_raised_is_heard_again() {
    let mut room = Room::new();
    let request = Playback {
        pan: Some(StereoGain {
            left: 1.0,
            right: 1.0,
        }),
        ..playback(10_000, 1.0, true)
    };
    let mut voice = room.output.start(request).expect("start");
    room.await_level(FILE_LEVEL, FILE_LEVEL);
    room.output.set_volume(&mut voice, 0.0);
    room.skip(SETTLE_FRAMES);
    assert!((0..SILENT_WINDOW).all(|_| near(room.next_frame(), 0.0, 0.0, STRICT)));

    room.output.set_volume(&mut voice, 0.5);

    room.skip(SETTLE_FRAMES);
    room.await_level(FILE_LEVEL * 0.5, FILE_LEVEL * 0.5);
}

#[test]
fn set_volume_keeps_the_balance_of_a_placed_voice() {
    let mut room = Room::new();
    let request = Playback {
        pan: Some(StereoGain {
            left: 0.2,
            right: 0.8,
        }),
        ..playback(40_000, 1.0, false)
    };
    let mut voice = room.output.start(request).expect("start");
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.1, 0.4);

    room.output.set_volume(&mut voice, 0.5);

    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.05, 0.2);
}

#[test]
fn a_looping_unplaced_wav_is_streamed() {
    let mut room = Room::new();

    let voice = room.output.start(playback(10_000, 1.0, true));

    assert!(matches!(voice, Ok(super::KiraVoice::Streamed(_))));
}

#[test]
fn a_looping_unplaced_flac_is_decoded_in_full() {
    let mut room = Room::new();
    let request = Playback {
        path: "tone.flac".to_owned(),
        bytes: flac_bytes(10_000, 16_384),
        ..playback(0, 1.0, true)
    };

    let voice = room.output.start(request);

    assert!(matches!(voice, Ok(super::KiraVoice::Decoded(_))));
}

#[test]
fn a_placed_looping_wav_and_an_unlooped_wav_are_decoded_in_full() {
    let placed = Playback {
        pan: Some(StereoGain {
            left: 1.0,
            right: 1.0,
        }),
        ..playback(10_000, 1.0, true)
    };
    let mut room = Room::new();

    let placed_voice = room.output.start(placed);
    let unlooped_voice = room.output.start(playback(10_000, 1.0, false));

    assert!(matches!(placed_voice, Ok(super::KiraVoice::Decoded(_))));
    assert!(matches!(unlooped_voice, Ok(super::KiraVoice::Decoded(_))));
}

#[test]
fn volumes_without_a_level_take_the_floor_or_full_level() {
    let silent = [0.0, -1.0, f32::NEG_INFINITY, f32::NAN];

    for volume in silent {
        assert_eq!(
            super::to_decibels(volume),
            kira::Decibels::SILENCE,
            "{volume}"
        );
    }
    assert_eq!(super::to_decibels(f32::INFINITY), kira::Decibels::IDENTITY);
}
