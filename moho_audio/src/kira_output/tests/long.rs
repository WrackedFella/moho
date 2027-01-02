use super::*;
use crate::output::{Heard, LongLayer, LongPlayback};
use crate::reverb::Reverb;
use crate::test_support::{tone_wav_bytes, wav_from_samples};

const AMPLITUDE: i16 = 16_384;
const BOTH_EARS: StereoGain = StereoGain {
    left: 1.0,
    right: 1.0,
};
/// Long enough for the 50 ms (2 205 frame) glide of any change to be well past.
const GLIDE_SETTLED: usize = 4_000;
/// A whole number of periods of every tone used here.
const LEVEL_WINDOW: usize = 4_410;
const SECOND: usize = 44_100;
/// Frames either side of a position in a ramp that still count as that position.
const POSITION_SLACK: f32 = 441.0;
const TONE_HZ: f32 = 200.0;
const HIGH_HZ: f32 = 3_200.0;
const BLOCKED_HZ: f32 = 800.0;

fn heard(volume: f32, gain: StereoGain, low_pass_hz: Option<f32>) -> Heard {
    Heard {
        volume,
        gain,
        low_pass_hz,
    }
}

fn open() -> Heard {
    heard(1.0, BOTH_EARS, None)
}

fn layer(bytes: Vec<u8>, volume: f32) -> LongLayer {
    LongLayer {
        path: "layer.wav".to_owned(),
        bytes,
        volume,
    }
}

fn long(layers: Vec<LongLayer>, looped: bool, heard: Option<Heard>) -> LongPlayback {
    LongPlayback {
        layers,
        looped,
        heard,
    }
}

fn one_file(bytes: Vec<u8>, looped: bool, heard: Option<Heard>) -> LongPlayback {
    long(vec![layer(bytes, 1.0)], looped, heard)
}

fn capture(room: &mut Room, frames: usize) -> Vec<Frame> {
    (0..frames).map(|_| room.next_frame()).collect()
}

fn rms_left(frames: &[Frame]) -> f32 {
    let energy: f32 = frames.iter().map(|frame| frame.left * frame.left).sum();
    (energy / frames.len() as f32).sqrt()
}

/// The largest difference between two neighbouring samples in either ear.
fn largest_step(frames: &[Frame]) -> f32 {
    frames
        .windows(2)
        .map(|pair| {
            (pair[1].left - pair[0].left)
                .abs()
                .max((pair[1].right - pair[0].right).abs())
        })
        .fold(0.0, f32::max)
}

/// A level of the left ear once `request` has settled.
fn settled_level(request: LongPlayback) -> f32 {
    let mut room = Room::new();
    let voice = room.output.start_long(request);
    assert!(voice.is_ok(), "{:?}", voice.err());
    room.skip(SETTLE_FRAMES);
    rms_left(&capture(&mut room, LEVEL_WINDOW))
}

fn tunnel() -> Reverb {
    Reverb::new(3.1)
        .and_then(|reverb| reverb.with_damping(0.1))
        .and_then(|reverb| reverb.with_level(0.5))
        .expect("a place in range")
}

#[test]
fn a_new_side_is_heard_in_that_ear() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(one_file(
            wav_bytes(40_000, 16_384),
            false,
            Some(heard(
                1.0,
                StereoGain {
                    left: 0.8,
                    right: 0.2,
                },
                None,
            )),
        ))
        .expect("start");
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.4, 0.1);

    room.output
        .set_heard(
            &mut voice,
            Some(heard(
                1.0,
                StereoGain {
                    left: 0.2,
                    right: 0.8,
                },
                None,
            )),
        )
        .expect("the side changes");

    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.1, 0.4);
}

#[test]
fn every_change_glides() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(one_file(
            tone_wav_bytes(SECOND as u32, TONE_HZ, AMPLITUDE),
            true,
            Some(open()),
        ))
        .expect("start");
    room.skip(SETTLE_FRAMES);
    let steady = capture(&mut room, 2_000);
    let steady_step = largest_step(&steady);
    assert!(steady_step > 0.01, "the tone is heard: {steady_step}");
    let off_centre = StereoGain {
        left: 0.4,
        right: 0.9,
    };
    let changes = [
        ("a move", Some(heard(1.0, off_centre, None))),
        ("a wall", Some(heard(1.0, off_centre, Some(BLOCKED_HZ)))),
        (
            "a level change",
            Some(heard(0.5, off_centre, Some(BLOCKED_HZ))),
        ),
        ("leaving", None),
        ("returning", Some(heard(0.5, off_centre, Some(BLOCKED_HZ)))),
    ];
    let mut last = steady[steady.len() - 1];

    for (name, change) in changes {
        room.output
            .set_heard(&mut voice, change)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut frames = vec![last];
        frames.extend(capture(&mut room, 6_000));
        last = frames[frames.len() - 1];

        let step = largest_step(&frames);
        assert!(
            step <= 1.2 * steady_step,
            "{name}: a step of {step} against {steady_step} while it played"
        );
    }

    room.output
        .set_heard(&mut voice, None)
        .expect("stopping is None");
    drop(voice);
    let mut frames = vec![last];
    frames.extend(capture(&mut room, 6_000));
    let step = largest_step(&frames);
    assert!(
        step <= 1.2 * steady_step,
        "stopping: a step of {step} against {steady_step} while it played"
    );
    assert!(
        near(frames[frames.len() - 1], 0.0, 0.0, STRICT),
        "it is gone after it is stopped"
    );
}

#[test]
fn a_returning_sound_is_further_on() {
    // (name, looped, frames in the ramp, left at, returned at, read at, where it should be)
    let rows = [
        (
            "unlooped",
            false,
            30_000usize,
            5_000usize,
            15_000usize,
            18_000usize,
            18_000.0f32,
        ),
        (
            "looped past its end",
            true,
            20_000,
            5_000,
            35_000,
            38_000,
            18_000.0,
        ),
    ];

    for (name, looped, length, left_at, returned_at, read_at, expected) in rows {
        let ramp: Vec<i16> = (0..length).map(|n| n as i16).collect();
        let position = |frame: Frame| frame.left * 32_768.0;
        let mut room = Room::new();
        let mut voice = room
            .output
            .start_long(one_file(wav_from_samples(&ramp), looped, Some(open())))
            .expect("start");
        room.skip(left_at);
        let before = room.next_frame();
        assert!(
            (position(before) - left_at as f32).abs() <= POSITION_SLACK,
            "{name}: before leaving it is at {}",
            position(before)
        );
        let mut consumed = left_at + 1;

        room.output
            .set_heard(&mut voice, None)
            .expect("leaving is None");
        room.skip(GLIDE_SETTLED);
        consumed += GLIDE_SETTLED;
        assert!(
            (0..1_000).all(|_| near(room.next_frame(), 0.0, 0.0, STRICT)),
            "{name}: it is silent out of reach"
        );
        consumed += 1_000;
        room.skip(returned_at - consumed);
        room.output
            .set_heard(&mut voice, Some(open()))
            .unwrap_or_else(|e| panic!("{name}: it could not return: {e}"));
        room.skip(read_at - returned_at);
        let after = room.next_frame();

        assert!(
            (position(after) - expected).abs() <= POSITION_SLACK,
            "{name}: it returned at {} and should be at {expected}",
            position(after)
        );
        assert!(
            (after.left - after.right).abs() < 1e-6,
            "{name}: both ears agree"
        );
    }
}

#[test]
fn layers_start_and_return_on_the_same_sample() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(long(
            vec![
                layer(wav_bytes(100_000, 16_384), 1.0),
                layer(wav_bytes(100_000, -16_384), 1.0),
            ],
            false,
            Some(open()),
        ))
        .expect("start");
    let quietest = |frames: &[Frame]| {
        frames
            .iter()
            .map(|frame| frame.left.abs().max(frame.right.abs()))
            .fold(0.0, f32::max)
    };

    let at_the_start = quietest(&capture(&mut room, 6_000));

    assert!(
        at_the_start < 1e-6,
        "out of step at the start: {at_the_start}"
    );
    room.output.set_heard(&mut voice, None).expect("leave");
    room.skip(5_000);
    room.output
        .set_heard(&mut voice, Some(open()))
        .expect("return");
    let after_the_return = quietest(&capture(&mut room, 6_000));
    assert!(
        after_the_return < 1e-6,
        "out of step after the return: {after_the_return}"
    );
    room.output.set_layer_volume(&mut voice, 1, 0.0);
    room.skip(GLIDE_SETTLED);
    room.assert_frame(FILE_LEVEL, FILE_LEVEL);
}

#[test]
fn raising_one_layer_leaves_the_other() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(long(
            vec![
                layer(wav_bytes(100_000, 16_384), 0.6),
                layer(wav_bytes(100_000, 8_192), 0.2),
            ],
            false,
            Some(heard(0.5, BOTH_EARS, None)),
        ))
        .expect("start");
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.175, 0.175);

    room.output.set_layer_volume(&mut voice, 1, 1.0);

    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.275, 0.275);
    room.output.set_layer_volume(&mut voice, 1, 0.0);
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.15, 0.15);
}

#[test]
fn a_blocked_long_sound_loses_its_high_tones() {
    let tone = |hz: f32, low_pass_hz: Option<f32>| {
        one_file(
            tone_wav_bytes(40_000, hz, AMPLITUDE),
            false,
            Some(heard(1.0, BOTH_EARS, low_pass_hz)),
        )
    };
    let open_low = settled_level(tone(TONE_HZ, None));
    let open_high = settled_level(tone(HIGH_HZ, None));

    let blocked_low = settled_level(tone(TONE_HZ, Some(BLOCKED_HZ)));
    let blocked_high = settled_level(tone(HIGH_HZ, Some(BLOCKED_HZ)));

    assert!(open_low > 0.1 && open_high > 0.1, "{open_low} {open_high}");
    assert!(
        blocked_low > 0.9 * open_low,
        "200 Hz kept {} of its level",
        blocked_low / open_low
    );
    assert!(
        blocked_high < 0.1 * open_high,
        "3.2 kHz kept {} of its level",
        blocked_high / open_high
    );
}

#[test]
fn a_wall_that_comes_and_goes_dulls_and_restores_a_playing_sound() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(one_file(
            tone_wav_bytes(SECOND as u32, HIGH_HZ, AMPLITUDE),
            true,
            Some(open()),
        ))
        .expect("start");
    room.skip(SETTLE_FRAMES);
    let in_the_open = rms_left(&capture(&mut room, LEVEL_WINDOW));

    room.output
        .set_heard(&mut voice, Some(heard(1.0, BOTH_EARS, Some(BLOCKED_HZ))))
        .expect("a wall");
    room.skip(SETTLE_FRAMES);
    let behind_the_wall = rms_left(&capture(&mut room, LEVEL_WINDOW));
    room.output
        .set_heard(&mut voice, Some(open()))
        .expect("the wall goes");
    room.skip(SETTLE_FRAMES);
    let cleared = rms_left(&capture(&mut room, LEVEL_WINDOW));

    assert!(in_the_open > 0.1, "{in_the_open}");
    assert!(
        behind_the_wall < 0.1 * in_the_open,
        "behind the wall it kept {}",
        behind_the_wall / in_the_open
    );
    assert!(
        cleared > 0.9 * in_the_open,
        "with the wall gone it kept {}",
        cleared / in_the_open
    );
}

#[test]
fn a_sound_out_of_reach_holds_no_track() {
    let heard_in = Arc::new(Mutex::new(VecDeque::new()));
    let manager = AudioManager::<MockBackend>::new(AudioManagerSettings {
        main_track_builder: MainTrackBuilder::new()
            .with_built_effect(Box::new(Tap(Arc::clone(&heard_in)))),
        capacities: kira::Capacities {
            sub_track_capacity: 1,
            ..Default::default()
        },
        backend_settings: MockBackendSettings {
            sample_rate: 44_100,
        },
        ..Default::default()
    })
    .expect("the mock backend always starts");
    let mut room = Room {
        output: KiraOutput::with_manager(manager),
        heard: heard_in,
    };
    let sound = |path: &str, heard: Option<Heard>| LongPlayback {
        layers: vec![LongLayer {
            path: path.to_owned(),
            bytes: wav_bytes(100_000, 16_384),
            volume: 1.0,
        }],
        looped: false,
        heard,
    };
    let mut first = room
        .output
        .start_long(sound("first.wav", Some(open())))
        .expect("the first sound has the only track");
    let crowded = room.output.start_long(sound("second.wav", Some(open())));
    match crowded.err() {
        Some(AudioError::PlaybackFailed(message)) => {
            assert!(message.contains("second.wav"), "{message}");
        }
        other => panic!("expected PlaybackFailed while the track is held, got {other:?}"),
    }

    room.output.set_heard(&mut first, None).expect("leave");
    room.skip(GLIDE_SETTLED);
    let unheard: Vec<_> = (0..30)
        .map(|_| room.output.start_long(sound("far.wav", None)))
        .collect();
    let second = room.output.start_long(sound("second.wav", Some(open())));

    assert!(
        unheard.iter().all(Result::is_ok),
        "sounds out of reach start"
    );
    assert!(second.is_ok(), "{:?}", second.err());
    room.skip(SETTLE_FRAMES);
    room.assert_frame(FILE_LEVEL, FILE_LEVEL);
}

#[test]
fn an_unlooped_sound_ends_with_its_longest_layer() {
    let rows = [("heard", Some(open())), ("out of reach", None)];

    for (name, hearing) in rows {
        let mut room = Room::new();
        let voice = room
            .output
            .start_long(long(
                vec![
                    layer(wav_bytes(10_000, 16_384), 1.0),
                    layer(wav_bytes(20_000, 8_192), 1.0),
                ],
                false,
                hearing,
            ))
            .expect("start");
        room.skip(5_000);
        if hearing.is_some() {
            room.assert_frame(0.75, 0.75);
        }
        assert!(!room.output.has_ended(&voice), "{name}: both layers play");

        room.skip(10_000);

        if hearing.is_some() {
            room.assert_frame(0.25, 0.25);
        }
        assert!(
            !room.output.has_ended(&voice),
            "{name}: the shorter layer ended but the longer plays on"
        );
        room.skip(10_000);
        assert!(
            room.output.has_ended(&voice),
            "{name}: both layers have ended"
        );
        if hearing.is_some() {
            room.assert_silent();
        }
    }
}

#[test]
fn a_looped_sound_never_ends() {
    for (name, hearing) in [("heard", Some(open())), ("out of reach", None)] {
        let mut room = Room::new();
        let voice = room
            .output
            .start_long(one_file(wav_bytes(5_000, 16_384), true, hearing))
            .expect("start");

        room.skip(30_000);

        assert!(!room.output.has_ended(&voice), "{name}");
    }
}

#[test]
fn a_file_without_sound_is_refused() {
    let rows = [
        ("empty", wav_from_samples(&[])),
        ("undecodable", vec![0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4]),
    ];

    for (kind, bytes) in rows {
        for looped in [false, true] {
            for (which, bad_layer) in [("first", 0usize), ("second", 1)] {
                let mut room = Room::new();
                let bad = LongLayer {
                    path: "bad.wav".to_owned(),
                    bytes: bytes.clone(),
                    volume: 1.0,
                };
                let good = layer(wav_bytes(40_000, 16_384), 1.0);
                let layers = if bad_layer == 0 {
                    vec![bad, good]
                } else {
                    vec![good, bad]
                };

                let result = room.output.start_long(long(layers, looped, Some(open())));

                match result.err() {
                    Some(AudioError::LoadFailed(message)) => {
                        assert!(
                            message.contains("bad.wav"),
                            "{kind}, {which} layer, looped={looped}: {message}"
                        );
                    }
                    other => panic!(
                        "{kind}, {which} layer, looped={looped}: expected LoadFailed, got {other:?}"
                    ),
                }
                room.skip(SETTLE_FRAMES);
                room.assert_silent();
            }
        }
    }
}

#[test]
fn silence_in_a_long_sound_never_turns_subnormal() {
    const BURST: usize = 2_000;
    let mut samples: Vec<i16> = (0..BURST)
        .map(|n| {
            let phase = std::f32::consts::TAU * TONE_HZ * n as f32 / SECOND as f32;
            (phase.sin() * f32::from(AMPLITUDE)).round() as i16
        })
        .collect();
    samples.extend(std::iter::repeat_n(0, 3 * SECOND));
    let bytes = wav_from_samples(&samples);

    for (name, low_pass_hz) in [("in the open", None), ("behind a wall", Some(BLOCKED_HZ))] {
        let mut room = Room::new();
        let voice = room
            .output
            .start_long(one_file(
                bytes.clone(),
                false,
                Some(heard(1.0, BOTH_EARS, low_pass_hz)),
            ))
            .expect("start");

        let frames = capture(&mut room, BURST + 5 * SECOND / 2);

        let early = rms_left(&frames[..BURST]);
        assert!(early > 0.05, "{name}: the burst is heard: {early}");
        let stuck = frames[BURST + 3 * SECOND / 2..]
            .iter()
            .position(|frame| frame.left.is_subnormal() || frame.right.is_subnormal());
        assert_eq!(stuck, None, "{name}: a subnormal sample in the silence");
        drop(voice);
    }
}

#[test]
fn a_long_sound_echoes() {
    const BURST: u32 = 2_000;
    let tail_after_the_burst = |reverb: Option<Reverb>| {
        let mut room = Room::new();
        room.output.set_reverb(reverb);
        room.skip(30_000);
        let voice = room
            .output
            .start_long(one_file(
                tone_wav_bytes(BURST, 440.0, AMPLITUDE),
                false,
                Some(open()),
            ))
            .expect("start");
        let frames = capture(&mut room, BURST as usize + 512 + 17_640);
        drop(voice);
        rms_left(&frames[BURST as usize + 512..])
    };

    let in_a_tunnel = tail_after_the_burst(Some(tunnel()));
    let outdoors = tail_after_the_burst(None);

    assert!(in_a_tunnel > 1e-3, "the tunnel rings: {in_a_tunnel}");
    assert!(outdoors < 1e-6, "outdoors nothing follows: {outdoors}");
}

#[test]
fn a_layer_silenced_out_of_reach_is_still_silent_on_return() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(long(
            vec![
                layer(wav_bytes(100_000, 16_384), 1.0),
                layer(wav_bytes(100_000, 8_192), 1.0),
            ],
            false,
            Some(open()),
        ))
        .expect("start");
    room.skip(SETTLE_FRAMES);
    room.assert_frame(0.75, 0.75);
    room.output.set_heard(&mut voice, None).expect("leave");
    room.skip(GLIDE_SETTLED);

    room.output.set_layer_volume(&mut voice, 1, 0.0);
    room.output
        .set_heard(&mut voice, Some(open()))
        .expect("return");

    room.skip(GLIDE_SETTLED);
    room.assert_frame(0.5, 0.5);
}

#[test]
fn each_layer_returns_at_its_own_place_in_its_own_length() {
    // (the layer heard, its length in frames)
    for (heard_layer, length) in [(0usize, 13_230usize), (1, 22_050)] {
        let ramp = |frames: usize| {
            let samples: Vec<i16> = (0..frames).map(|n| n as i16).collect();
            wav_from_samples(&samples)
        };
        let mut room = Room::new();
        let mut voice = room
            .output
            .start_long(long(
                vec![
                    layer(ramp(13_230), if heard_layer == 0 { 1.0 } else { 0.0 }),
                    layer(ramp(22_050), if heard_layer == 1 { 1.0 } else { 0.0 }),
                ],
                true,
                Some(open()),
            ))
            .expect("start");
        room.skip(1_000);
        room.output.set_heard(&mut voice, None).expect("leave");
        // Out of reach for 0.7 s.
        room.skip(30_870);
        room.output
            .set_heard(&mut voice, Some(open()))
            .expect("return");
        room.skip(3_000);
        let frame = room.next_frame();

        let expected = ((1_000 + 30_870 + 3_000) % length) as f32;
        let position = frame.left * 32_768.0;
        assert!(
            (position - expected).abs() <= POSITION_SLACK,
            "layer {heard_layer}: at {position}, should be at {expected}"
        );
    }
}

#[test]
fn changing_an_ended_sound_is_clean() {
    let mut room = Room::new();
    let mut voice = room
        .output
        .start_long(one_file(wav_bytes(5_000, 16_384), false, Some(open())))
        .expect("start");
    room.skip(10_000);
    assert!(room.output.has_ended(&voice));

    let first = room.output.set_heard(&mut voice, None);
    let second = room.output.set_heard(&mut voice, None);
    let back = room.output.set_heard(&mut voice, Some(open()));

    assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
    if let Err(error) = &back {
        assert!(!error.to_string().is_empty());
    }
    assert!(room.output.has_ended(&voice), "it stays over");
    room.skip(SETTLE_FRAMES);
    room.assert_silent();
}
