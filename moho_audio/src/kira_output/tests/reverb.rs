use super::*;
use crate::reverb::Reverb;
use crate::test_support::tone_wav_bytes;

const SAMPLE_RATE: usize = 44_100;
/// Frames to consume after naming a place, so the 0.5 s glide to it is well past.
const PRE_ROLL: usize = 30_000;
const BURST_FRAMES: u32 = 2_000;
/// The first frame after a burst's own sound, with a block of slack for where it started.
const AFTER_BURST: usize = BURST_FRAMES as usize + 512;
/// 10 ms: the window a level is measured over.
const WINDOW: usize = 441;
const AMPLITUDE: i16 = 16_384;
const HIGH_HZ: f32 = 3_200.0;
const LOW_HZ: f32 = 200.0;
const BLOCKED_HZ: f32 = 800.0;
/// A sample-for-sample match, far under anything an echo adds.
const SAME: f32 = 1e-9;

fn place(tail_seconds: f32, damping: f32, level: f32) -> Reverb {
    Reverb::new(tail_seconds)
        .and_then(|reverb| reverb.with_damping(damping))
        .and_then(|reverb| reverb.with_level(level))
        .expect("a place in range")
}

fn tunnel() -> Reverb {
    place(3.1, 0.1, 0.5)
}

/// A short click that echoes.
fn burst() -> Playback {
    Playback {
        echoes: true,
        ..playback(BURST_FRAMES, 1.0, false)
    }
}

fn dry(request: Playback) -> Playback {
    Playback {
        echoes: false,
        ..request
    }
}

/// A room whose listener is in `reverb`, with the glide to it finished.
fn room_in(reverb: Option<Reverb>) -> Room {
    let mut room = Room::new();
    room.output.set_reverb(reverb);
    room.skip(PRE_ROLL);
    room
}

fn capture(room: &mut Room, frames: usize) -> Vec<Frame> {
    (0..frames).map(|_| room.next_frame()).collect()
}

/// What `request` sounds like from the start, in a room whose listener is in `reverb`.
fn played_in(reverb: Option<Reverb>, request: Playback, frames: usize) -> Vec<Frame> {
    let mut room = room_in(reverb);
    let voice = room.output.start(request);
    assert!(voice.is_ok(), "{:?}", voice.err());
    capture(&mut room, frames)
}

/// The RMS over both ears.
fn rms(frames: &[Frame]) -> f32 {
    let energy: f32 = frames
        .iter()
        .map(|frame| (frame.left * frame.left + frame.right * frame.right) / 2.0)
        .sum();
    (energy / frames.len() as f32).sqrt()
}

fn rms_of(samples: &[f32]) -> f32 {
    let energy: f32 = samples.iter().map(|sample| sample * sample).sum();
    (energy / samples.len() as f32).sqrt()
}

fn seconds(count: f32) -> usize {
    (count * SAMPLE_RATE as f32) as usize
}

fn max_step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

/// The left ear of `with` over the next `frames` frames, and how far it is from `without`
/// (the same sound with no echo): the echo alone.
fn lockstep(with: &mut Room, without: &mut Room, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut heard, mut echo) = (Vec::new(), Vec::new());
    for _ in 0..frames {
        let (a, b) = (with.next_frame(), without.next_frame());
        heard.push(a.left);
        echo.push(a.left - b.left);
    }
    (heard, echo)
}

/// Seconds the level of what follows a burst takes to fall from its peak to a thousandth of
/// it, and that peak.
fn ring(tail: f32) -> (f32, f32) {
    let heard = played_in(
        Some(place(tail, 0.0, 1.0)),
        burst(),
        seconds(tail * 1.5 + 1.0),
    );
    let levels: Vec<f32> = heard[AFTER_BURST..]
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .map(|window| rms(window))
        .collect();
    let peak = levels.iter().copied().fold(0.0, f32::max);
    let peak_at = levels
        .iter()
        .position(|level| *level == peak)
        .expect("there are windows");
    let last = levels
        .iter()
        .rposition(|level| *level >= peak / 1_000.0)
        .expect("there are windows");
    (
        peak,
        (last + 1 - peak_at) as f32 * WINDOW as f32 / SAMPLE_RATE as f32,
    )
}

#[test]
fn a_longer_tail_rings_longer() {
    let late = |reverb: Reverb| {
        let heard = played_in(Some(reverb), burst(), seconds(1.7));
        rms(&heard[seconds(1.5)..])
    };

    let in_a_tunnel = late(place(3.1, 0.1, 1.0));
    let in_a_small_room = late(place(0.7, 0.5, 1.0));

    assert!(
        in_a_tunnel > 1e-4,
        "the tunnel is still ringing: {in_a_tunnel}"
    );
    assert!(
        in_a_tunnel > 10.0 * in_a_small_room,
        "1.5 s on, the tunnel is at {in_a_tunnel} and the small room at {in_a_small_room}"
    );
}

#[test]
fn reverb_dies_out_in_about_its_tail() {
    for tail in [0.7, 1.3, 3.1] {
        let (peak, died_after) = ring(tail);

        assert!(peak > 1e-3, "a {tail} s tail rings at all: {peak}");
        assert!(
            (died_after - tail).abs() <= 0.2 * tail,
            "a {tail} s tail died out after {died_after} s"
        );
    }
}

#[test]
fn without_a_place_a_sound_is_the_same_sample_for_sample() {
    let same = |with: &[Frame], without: &[Frame], when: &str| {
        assert_eq!(with.len(), without.len(), "{when}");
        for (index, (a, b)) in with.iter().zip(without).enumerate() {
            assert!(
                (a.left - b.left).abs() < SAME && (a.right - b.right).abs() < SAME,
                "{when}: frame {index} is ({}, {}) against ({}, {})",
                a.left,
                a.right,
                b.left,
                b.right
            );
        }
    };
    let mut echoing = Room::new();
    let mut plain = Room::new();
    echoing.output.start(burst()).expect("start");
    plain.output.start(dry(burst())).expect("start");
    let never_named = (
        capture(&mut echoing, seconds(0.5)),
        capture(&mut plain, seconds(0.5)),
    );
    echoing.output.set_reverb(Some(tunnel()));
    echoing.skip(PRE_ROLL);
    plain.skip(PRE_ROLL);
    echoing.output.start(burst()).expect("start");
    plain.output.start(dry(burst())).expect("start");
    let in_a_tunnel = (
        capture(&mut echoing, seconds(0.5)),
        capture(&mut plain, seconds(0.5)),
    );
    echoing.output.set_reverb(None);
    echoing.skip(PRE_ROLL);
    plain.skip(PRE_ROLL);
    echoing.output.start(burst()).expect("start");
    plain.output.start(dry(burst())).expect("start");

    let outdoors_again = (
        capture(&mut echoing, seconds(0.5)),
        capture(&mut plain, seconds(0.5)),
    );

    same(&never_named.0, &never_named.1, "no place named");
    let echo_in_the_tunnel = in_a_tunnel
        .0
        .iter()
        .zip(&in_a_tunnel.1)
        .map(|(a, b)| (a.left - b.left).abs())
        .fold(0.0, f32::max);
    assert!(
        echo_in_the_tunnel > 1e-3,
        "the tunnel is heard at all: {echo_in_the_tunnel}"
    );
    same(
        &outdoors_again.0,
        &outdoors_again.1,
        "after leaving a tunnel",
    );
}

#[test]
fn leaving_a_tunnel_fades_its_echo_without_a_step() {
    let long = |echoes: bool| Playback {
        bytes: tone_wav_bytes(250_000, 440.0, AMPLITUDE),
        echoes,
        ..playback(0, 1.0, false)
    };
    let rows = [
        ("outdoors", None, 0.0, 1e-3),
        ("a small room", Some(place(0.7, 0.5, 0.5)), 1e-3, f32::MAX),
    ];

    for (name, target, least_at_0_6, most_at_0_6) in rows {
        let mut with = room_in(Some(tunnel()));
        let mut without = room_in(None);
        with.output.start(long(true)).expect("start");
        without.output.start(long(false)).expect("start");
        lockstep(&mut with, &mut without, 40_000);
        let (steady, steady_echo) = lockstep(&mut with, &mut without, 20_000);
        // Once the echo is gone the sound itself is all that is left, so its own largest step
        // counts as a step the sound makes too.
        let dry: Vec<f32> = steady
            .iter()
            .zip(&steady_echo)
            .map(|(a, e)| a - e)
            .collect();
        let steady_step = max_step(&steady).max(max_step(&dry));
        let steady_echo = rms_of(&steady_echo);
        assert!(
            steady_echo > 1e-2,
            "{name}: the tunnel echoes: {steady_echo}"
        );

        with.output.set_reverb(target);
        let (heard, echo) = lockstep(&mut with, &mut without, 30_000);

        assert!(
            max_step(&heard) <= 1.1 * steady_step,
            "{name}: the largest step is {} against {steady_step} while it played",
            max_step(&heard)
        );
        let at_0_1 = rms_of(&echo[4_410..4_410 + WINDOW]);
        assert!(
            at_0_1 > 0.3 * steady_echo,
            "{name}: at 0.1 s the echo is {at_0_1} of {steady_echo}"
        );
        let at_0_6 = rms_of(&echo[26_460..26_460 + WINDOW]);
        assert!(
            at_0_6 >= least_at_0_6 && at_0_6 < most_at_0_6,
            "{name}: at 0.6 s the echo is {at_0_6}"
        );
    }
}

#[test]
fn a_sound_that_does_not_echo_has_no_tail_in_a_tunnel() {
    let frames = seconds(1.0);

    let plain = played_in(Some(tunnel()), dry(burst()), frames);
    let echoing = played_in(Some(tunnel()), burst(), frames);

    let echo = rms(&echoing[AFTER_BURST..]);
    assert!(echo > 1e-3, "the same sound echoes in the tunnel: {echo}");
    let tail = rms(&plain[AFTER_BURST..]);
    assert!(tail < 1e-6, "no tail after the sound: {tail}");
}

#[test]
fn a_blocked_sound_has_a_dull_echo() {
    let echo_of = |hz: f32, low_pass_hz: Option<f32>| {
        let request = Playback {
            bytes: tone_wav_bytes(4_000, hz, AMPLITUDE),
            low_pass_hz,
            echoes: true,
            ..playback(0, 1.0, false)
        };
        let heard = played_in(Some(place(3.1, 0.1, 1.0)), request, 25_000);
        rms(&heard[6_000..6_000 + 17_640])
    };

    let open_high = echo_of(HIGH_HZ, None);
    let open_low = echo_of(LOW_HZ, None);
    let blocked_high = echo_of(HIGH_HZ, Some(BLOCKED_HZ));
    let blocked_low = echo_of(LOW_HZ, Some(BLOCKED_HZ));

    assert!(
        open_high > 1e-3 && open_low > 1e-3,
        "{open_high} {open_low}"
    );
    assert!(
        blocked_low > 0.5 * open_low,
        "a blocked sound still echoes: {blocked_low} against {open_low}"
    );
    assert!(
        blocked_high < 0.2 * open_high,
        "the echo of a blocked 3.2 kHz tone kept {} of its level",
        blocked_high / open_high
    );
}

#[test]
fn a_streamed_sound_echoes_too() {
    let tail_after_stop = |echoes: bool| {
        let mut room = room_in(Some(tunnel()));
        let voice = room
            .output
            .start(Playback {
                echoes,
                ..playback(10_000, 1.0, true)
            })
            .expect("start");
        assert!(matches!(voice, super::super::KiraVoice::Streamed(_)));
        room.await_frame("the streamed sound", audible);
        room.skip(PRE_ROLL);

        room.output.stop(voice);

        room.skip(SETTLE_FRAMES);
        rms(&capture(&mut room, 17_640))
    };

    let echoing = tail_after_stop(true);
    let plain = tail_after_stop(false);

    assert!(
        echoing > 1e-3,
        "the streamed sound leaves a tail: {echoing}"
    );
    assert!(plain < 1e-6, "without the echo it is gone: {plain}");
}

#[test]
fn a_dying_tail_never_turns_subnormal() {
    let heard = played_in(
        Some(place(0.1, 0.3, 0.5)),
        burst(),
        AFTER_BURST + seconds(2.0) + seconds(0.2),
    );

    let early = rms(&heard[AFTER_BURST..AFTER_BURST + 2_205]);
    assert!(early > 1e-3, "the tail rings at first: {early}");
    let stuck = heard[AFTER_BURST + seconds(2.0)..]
        .iter()
        .position(|frame| frame.left.is_subnormal() || frame.right.is_subnormal());
    assert_eq!(stuck, None, "a subnormal sample 2 s after the sound");
}

#[test]
fn a_fully_damped_echo_dies_out() {
    let heard = played_in(Some(place(1.0, 1.0, 1.0)), burst(), seconds(5.0));

    let early = rms(&heard[AFTER_BURST..AFTER_BURST + seconds(0.2)]);
    assert!(early > 1e-3, "the echo rings at first: {early}");
    let loudest_late = heard[seconds(4.0)..]
        .iter()
        .map(|frame| frame.left.abs().max(frame.right.abs()))
        .fold(0.0, f32::max);
    assert!(
        loudest_late < 1e-6,
        "4 s on, a faint constant is left: {loudest_late}"
    );
}

#[test]
fn a_place_with_no_level_is_the_dry_sound_sample_for_sample() {
    let silent_place = Reverb::new(3.0)
        .and_then(|reverb| reverb.with_level(0.0))
        .expect("a place in range");
    let mut echoing = room_in(Some(silent_place));
    let mut plain = room_in(None);
    echoing.output.start(burst()).expect("start");
    plain.output.start(dry(burst())).expect("start");

    let with = capture(&mut echoing, seconds(0.5));
    let without = capture(&mut plain, seconds(0.5));

    assert_eq!(with.len(), without.len());
    for (index, (a, b)) in with.iter().zip(&without).enumerate() {
        assert!(
            (a.left - b.left).abs() < SAME && (a.right - b.right).abs() < SAME,
            "frame {index} is ({}, {}) against ({}, {})",
            a.left,
            a.right,
            b.left,
            b.right
        );
    }
}

#[test]
fn the_shortest_tail_gives_a_feedback_that_is_finite_and_under_one() {
    let shortest = Reverb::new(f32::MIN_POSITIVE).expect("a tail above zero");

    let feedback = super::super::feedback(shortest.tail_seconds());

    assert!(
        feedback.is_finite() && (0.0..1.0).contains(&feedback),
        "{feedback}"
    );
}

#[test]
fn the_shortest_tail_rings_out_to_silence_without_a_bad_sample() {
    let shortest = Reverb::new(f32::MIN_POSITIVE)
        .and_then(|reverb| reverb.with_level(1.0))
        .expect("a place in range");

    let heard = played_in(Some(shortest), burst(), seconds(0.5));

    assert!(
        heard
            .iter()
            .all(|frame| frame.left.is_finite() && frame.right.is_finite()),
        "a sample is NaN or infinite"
    );
    // Kira's fixed all-pass stages ring on briefly whatever the feedback, so the tail is
    // judged as falling away, not as exactly gone.
    let early = rms(&heard[AFTER_BURST..AFTER_BURST + seconds(0.1)]);
    let late = rms(&heard[seconds(0.3)..]);
    assert!(early > 1e-3, "it rings at first: {early}");
    assert!(
        late < early / 100.0,
        "the tail is still ringing: {late} against {early}"
    );
}

#[test]
fn a_sound_already_playing_gets_the_echo_when_the_place_is_set() {
    let mut room = Room::new();
    let voice = room
        .output
        .start(Playback {
            echoes: true,
            ..playback(10_000, 1.0, true)
        })
        .expect("start");
    assert!(matches!(voice, super::super::KiraVoice::Streamed(_)));
    room.await_frame("the streamed sound", audible);
    room.skip(PRE_ROLL);

    room.output.set_reverb(Some(tunnel()));
    room.skip(PRE_ROLL);
    room.output.stop(voice);

    room.skip(SETTLE_FRAMES);
    let tail = rms(&capture(&mut room, 17_640));
    assert!(
        tail > 1e-3,
        "the place reached a sound already playing: {tail}"
    );
}
