use super::*;
use crate::test_support::{left_tone_wav_bytes, tone_wav_bytes};

const LOW_HZ: f32 = 200.0;
const HIGH_HZ: f32 = 3_200.0;
const FULLY_BLOCKED_HZ: f32 = 800.0;
const HALF_BLOCKED_HZ: f32 = 4_000.0;
const AMPLITUDE: i16 = 16_384;
/// Frames measured: whole periods of every tone used here are not needed at this length.
const WINDOW: usize = 4_410;
const FILE_FRAMES: u32 = 40_000;

fn tone(hz: f32, low_pass_hz: Option<f32>) -> Playback {
    Playback {
        bytes: tone_wav_bytes(FILE_FRAMES, hz, AMPLITUDE),
        low_pass_hz,
        ..playback(0, 1.0, false)
    }
}

/// The RMS level of each ear over the next `frames` frames.
fn level(room: &mut Room, frames: usize) -> (f32, f32) {
    let (mut left, mut right) = (0.0f32, 0.0f32);
    for _ in 0..frames {
        let frame = room.next_frame();
        left += frame.left * frame.left;
        right += frame.right * frame.right;
    }
    let count = frames as f32;
    ((left / count).sqrt(), (right / count).sqrt())
}

/// The level of each ear once the sound has settled.
#[track_caller]
fn heard(request: Playback) -> (f32, f32) {
    let mut room = Room::new();
    let voice = room.output.start(request);
    assert!(voice.is_ok(), "{:?}", voice.err());
    room.skip(SETTLE_FRAMES);
    level(&mut room, WINDOW)
}

#[test]
fn a_fully_blocked_sound_keeps_low_tones_and_loses_high_ones() {
    let (open_low, _) = heard(tone(LOW_HZ, None));
    let (open_high, _) = heard(tone(HIGH_HZ, None));

    let (blocked_low, _) = heard(tone(LOW_HZ, Some(FULLY_BLOCKED_HZ)));
    let (blocked_high, _) = heard(tone(HIGH_HZ, Some(FULLY_BLOCKED_HZ)));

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
fn a_lower_cutoff_takes_more_of_a_high_tone() {
    let (open, _) = heard(tone(HIGH_HZ, None));

    let (half, _) = heard(tone(HIGH_HZ, Some(HALF_BLOCKED_HZ)));
    let (full, _) = heard(tone(HIGH_HZ, Some(FULLY_BLOCKED_HZ)));

    assert!(half < 0.9 * open, "half blocked kept {}", half / open);
    assert!(
        full < 0.5 * half,
        "fully blocked {full} is not well under half blocked {half}"
    );
}

#[test]
fn a_blocked_two_channel_sound_loses_its_high_tones_too() {
    let two_channel = |hz: f32, low_pass_hz: Option<f32>, pan: Option<StereoGain>| Playback {
        bytes: left_tone_wav_bytes(FILE_FRAMES, hz, AMPLITUDE),
        low_pass_hz,
        pan,
        ..playback(0, 1.0, false)
    };
    let both_ears = Some(StereoGain {
        left: 1.0,
        right: 1.0,
    });

    for (kind, pan) in [("unplaced", None), ("placed", both_ears)] {
        let (open_low, _) = heard(two_channel(LOW_HZ, None, pan));
        let (open_high, _) = heard(two_channel(HIGH_HZ, None, pan));

        let (blocked_low, low_other_ear) = heard(two_channel(LOW_HZ, Some(FULLY_BLOCKED_HZ), pan));
        let (blocked_high, high_other_ear) =
            heard(two_channel(HIGH_HZ, Some(FULLY_BLOCKED_HZ), pan));

        assert!(open_low > 0.05 && open_high > 0.05, "{kind}");
        assert!(
            blocked_low > 0.9 * open_low,
            "{kind}: 200 Hz kept {}",
            blocked_low / open_low
        );
        assert!(
            blocked_high < 0.1 * open_high,
            "{kind}: 3.2 kHz kept {}",
            blocked_high / open_high
        );
        if pan.is_none() {
            assert!(
                low_other_ear < 1e-3 && high_other_ear < 1e-3,
                "the silent channel stayed silent: {low_other_ear} {high_other_ear}"
            );
        }
    }
}

#[test]
fn a_blocked_sound_is_heard_until_its_file_ends() {
    const LENGTH: u32 = 20_000;
    let mut room = Room::new();
    let voice = room
        .output
        .start(Playback {
            bytes: tone_wav_bytes(LENGTH, HIGH_HZ, AMPLITUDE),
            ..tone(HIGH_HZ, Some(FULLY_BLOCKED_HZ))
        })
        .expect("start");
    let (open, _) = heard(tone(HIGH_HZ, None));

    room.output.detach(voice);

    room.skip(SETTLE_FRAMES);
    let (middle, _) = level(&mut room, WINDOW);
    let played = SETTLE_FRAMES + WINDOW;
    room.skip(LENGTH as usize - 200 - WINDOW - played);
    let (near_the_end, _) = level(&mut room, WINDOW);
    assert!(
        middle > 0.01 * open && middle < 0.1 * open,
        "the middle of the file: {middle} against {open} in the open"
    );
    assert!(
        near_the_end > 0.01 * open && near_the_end < 0.1 * open,
        "just before the end: {near_the_end} against {open} in the open"
    );
    room.skip(WINDOW);
    room.assert_silent();
}
