use super::*;
use crate::blockage::Blockage;
use crate::long_sound::{Layer, SoundId};
use crate::output::Heard;
use crate::reach::Reach;
use crate::spatial::StereoGain;

const HUM: &str = "sounds/hum.wav";
const RATTLE: &str = "sounds/rattle.wav";
const FULLY_BLOCKED_HZ: f32 = 800.0;

type Long = (AudioSystem<RecordingOutput>, RecordingOutput);

fn reach(metres: f32) -> Reach {
    Reach::new(metres).expect("a finite reach above zero")
}

fn long_system(settings: AudioSettings) -> Long {
    let cache = AudioCache::seeded(
        &[
            (HUM, wav_bytes(100, 1000)),
            (RATTLE, wav_bytes(200, 2000)),
            (SOUND, wav_bytes(100, 1000)),
        ],
        &[],
    );
    let output = RecordingOutput::default();
    let mut system = AudioSystem::with_output(output.clone(), cache, None);
    system.set_settings(settings);
    (system, output)
}

/// A looping sound at `position`, reaching 30 m.
fn radio(position: [f32; 3]) -> AudioSource {
    AudioSource::new(HUM)
        .with_looping(true)
        .with_position(position)
        .with_reach(reach(30.0))
}

/// 5 m to the left of the default listener.
const LEFT: [f32; 3] = [-5.0, 0.0, 0.0];

/// What a sound 5 m away at a reach of 30 m keeps of its volume.
fn five_metres_of_thirty() -> f32 {
    reach(30.0).gain(5.0).expect("5 m is within 30 m")
}

#[track_caller]
fn heard(output: &RecordingOutput, index: usize) -> Heard {
    output.longs()[index]
        .heard
        .unwrap_or_else(|| panic!("sound {index} is unheard"))
}

#[track_caller]
fn assert_gain(gain: StereoGain, left: f32, right: f32) {
    assert!(
        (gain.left - left).abs() < 1e-4 && (gain.right - right).abs() < 1e-4,
        "{gain:?}, want ({left}, {right})"
    );
}

fn start(system: &mut AudioSystem<RecordingOutput>, source: &AudioSource) -> SoundId {
    system
        .start_long_sound(source, &[])
        .expect("a placed source starts")
}

#[test]
fn turning_round_swaps_the_louder_ear() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    start(&mut system, &radio(LEFT));
    let before = heard(&output, 0);
    assert_gain(before.gain, 1.0, 0.0);

    system.set_listener(Listener {
        orientation: Quat::from_rotation_y(std::f32::consts::PI),
        ..Listener::default()
    });

    let after = heard(&output, 0);
    assert_gain(after.gain, 0.0, 1.0);
    assert!(after.gain.right > after.gain.left, "{after:?}");
    assert_volume_eq(after.volume, before.volume);
    assert_volume_eq(after.volume, five_metres_of_thirty());
}

#[test]
fn walking_away_lowers_it_to_nothing_at_its_reach() {
    let (mut system, output) = long_system(full_volume());
    let at_origin = radio([0.0, 0.0, 0.0]);
    system.set_listener(listener_at(Vec3::new(5.0, 0.0, 0.0)));
    let id = start(&mut system, &at_origin);
    let mut previous = heard(&output, 0).volume;
    assert_volume_eq(previous, reach(30.0).gain(5.0).unwrap());

    for metres in 6..=25u8 {
        let distance = f32::from(metres);
        system.set_listener(listener_at(Vec3::new(distance, 0.0, 0.0)));

        let now = heard(&output, 0).volume;

        assert!(
            now < previous,
            "{distance} m: {now} is not under {previous}"
        );
        assert_volume_eq(now, reach(30.0).gain(distance).unwrap());
        previous = now;
    }
    assert!(previous > 0.0, "25 m is still heard: {previous}");
    for (distance, audible) in [(29.9, true), (30.0, false), (31.0, false), (60.0, false)] {
        system.set_listener(listener_at(Vec3::new(distance, 0.0, 0.0)));

        let now = output.longs()[0].heard;

        assert_eq!(now.is_some(), audible, "{distance} m: {now:?}");
        assert!(
            system.is_playing(id),
            "{distance} m: out of reach is still playing"
        );
    }
}

#[test]
fn a_new_reach_levels_the_sound_again() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(listener_at(Vec3::new(20.0, 0.0, 0.0)));
    let id = start(&mut system, &radio([0.0, 0.0, 0.0]));
    assert_volume_eq(heard(&output, 0).volume, reach(30.0).gain(20.0).unwrap());

    system.set_sound_reach(id, reach(10.0));
    assert_eq!(
        output.longs()[0].heard,
        None,
        "20 m is past a reach of 10 m"
    );
    system.set_sound_reach(id, reach(40.0));

    assert_volume_eq(heard(&output, 0).volume, reach(40.0).gain(20.0).unwrap());
}

#[test]
fn a_moved_sound_is_heard_from_its_new_place() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let id = start(&mut system, &radio(LEFT));
    assert_gain(heard(&output, 0).gain, 1.0, 0.0);

    system.move_sound(id, [5.0, 0.0, 0.0]);

    let to_the_right = heard(&output, 0);
    assert_gain(to_the_right.gain, 0.0, 1.0);
    assert_volume_eq(to_the_right.volume, five_metres_of_thirty());
    system.move_sound(id, [0.0, 0.0, -20.0]);
    let ahead = heard(&output, 0);
    assert_gain(
        ahead.gain,
        std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    );
    assert_volume_eq(ahead.volume, reach(30.0).gain(20.0).unwrap());
    system.move_sound(id, [0.0, 0.0, -40.0]);
    assert_eq!(output.longs()[0].heard, None, "40 m is past the reach");
    system.move_sound(id, LEFT);
    assert_gain(heard(&output, 0).gain, 1.0, 0.0);
    assert!(system.is_playing(id));
}

#[test]
fn changing_and_stopping_one_leaves_the_other() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let quieter = start(&mut system, &radio(LEFT));
    let stopped = start(&mut system, &radio(LEFT));
    let untouched_before = heard(&output, 1);

    system.set_sound_volume(quieter, 0.5);

    assert_volume_eq(heard(&output, 0).volume, 0.5 * five_metres_of_thirty());
    assert_eq!(
        heard(&output, 1),
        untouched_before,
        "the other is as it was"
    );
    let quieter_before = heard(&output, 0);

    system.stop_sound(stopped);

    assert_eq!(output.longs()[1].heard, None, "fading out");
    assert!(output.longs()[1].dropped, "and let go");
    assert!(!system.is_playing(stopped));
    assert!(system.is_playing(quieter));
    assert_eq!(heard(&output, 0), quieter_before, "the first is as it was");
    assert!(!output.longs()[0].dropped);
    system.set_sound_volume(stopped, 1.0);
    assert_eq!(
        output.longs()[1].heard,
        None,
        "a stopped sound stays stopped"
    );
}

#[test]
fn a_layer_past_the_last_is_refused() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let id = system
        .start_long_sound(&radio(LEFT), &[Layer::new(RATTLE, 0.3)])
        .expect("starts");
    let record = &output.longs()[0];
    assert_eq!(record.layers.len(), 2);
    assert_eq!(record.layers[0].path, HUM);
    assert_volume_eq(record.layers[0].volume, 1.0);
    assert_eq!(record.layers[1].path, RATTLE);
    assert_eq!(record.layers[1].bytes, wav_bytes(200, 2000));
    assert_volume_eq(record.layers[1].volume, 0.3);

    let raised = system.set_layer_volume(id, 1, 0.9);
    let first = system.set_layer_volume(id, 0, 0.5);
    let past_the_last = system.set_layer_volume(id, 2, 0.5);

    assert!(raised.is_ok(), "{raised:?}");
    assert!(first.is_ok(), "{first:?}");
    assert!(
        matches!(past_the_last, Err(AudioError::NoSuchLayer(2))),
        "{past_the_last:?}"
    );
    let record = &output.longs()[0];
    assert_volume_eq(record.layers[0].volume, 0.5);
    assert_volume_eq(record.layers[1].volume, 0.9);
}

#[test]
fn a_layer_volume_is_held_between_nothing_and_full() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());

    system
        .start_long_sound(
            &radio(LEFT),
            &[Layer::new(RATTLE, 1.5), Layer::new(RATTLE, -0.5)],
        )
        .expect("starts");

    let layers = &output.longs()[0].layers;
    assert_volume_eq(layers[1].volume, 1.0);
    assert_volume_eq(layers[2].volume, 0.0);
}

#[test]
fn a_wall_sets_and_clears_the_cutoff() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let id = start(&mut system, &radio(LEFT));
    let open = heard(&output, 0);
    assert_eq!(open.low_pass_hz, None);

    system.set_sound_blockage(id, Blockage::FULL);

    let blocked = heard(&output, 0);
    let cutoff = blocked.low_pass_hz.expect("a wall gives a cutoff");
    assert!((cutoff - FULLY_BLOCKED_HZ).abs() < 0.5, "{cutoff} Hz");
    assert_volume_eq(blocked.volume, open.volume);
    assert_eq!(blocked.gain, open.gain, "the side and level are the same");
    system.set_sound_blockage(id, Blockage::NONE);
    assert_eq!(heard(&output, 0), open, "the wall is gone");
}

#[test]
fn a_source_already_blocked_starts_with_its_cutoff() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());

    start(&mut system, &radio(LEFT).with_blockage(Blockage::FULL));

    let cutoff = heard(&output, 0).low_pass_hz.expect("blocked");
    assert!((cutoff - FULLY_BLOCKED_HZ).abs() < 0.5, "{cutoff} Hz");
}

#[test]
fn a_short_sound_keeps_its_gain_when_the_listener_moves() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let short = AudioSource::new(SOUND).with_position(LEFT);
    system.play_audio_source(&short).unwrap();
    start(&mut system, &radio(LEFT));
    let before = output.voices()[0].clone();
    assert_volume_eq(before.volume, 0.4);
    assert_volume_eq(heard(&output, 0).volume, five_metres_of_thirty());

    system.set_listener(listener_at(Vec3::new(-5.0, 0.0, 0.0)));

    assert_eq!(
        output.voices(),
        vec![before],
        "the short sound is as it was"
    );
    assert_volume_eq(heard(&output, 0).volume, 1.0);
}

#[test]
fn a_short_sound_is_one_call_and_keeps_nothing() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());

    system
        .play_audio_source(&AudioSource::new(SOUND).with_position(LEFT))
        .unwrap();

    assert_eq!(output.voices().len(), 1);
    assert!(output.voices()[0].detached);
    assert!(output.longs().is_empty());
}

#[test]
fn a_sound_started_unheard_is_heard_on_arrival() {
    type Arrive = fn(&mut AudioSystem<RecordingOutput>, SoundId);
    let far = listener_at(Vec3::new(100.0, 0.0, 0.0));
    let rows: [(&str, AudioSource, AudioSettings, Listener, Arrive); 3] = [
        (
            "out of reach",
            radio(LEFT),
            full_volume(),
            far,
            |system, _| system.set_listener(Listener::default()),
        ),
        (
            "muted",
            radio(LEFT),
            full_volume().set_muted(true),
            Listener::default(),
            |system, _| system.set_settings(full_volume()),
        ),
        (
            "volume 0",
            radio(LEFT).with_volume(0.0),
            full_volume(),
            Listener::default(),
            |system, id| system.set_sound_volume(id, 1.0),
        ),
    ];

    for (name, source, settings, listener, arrive) in rows {
        let (mut system, output) = long_system(settings);
        system.set_listener(listener);
        let short = system.play_audio_source(&source);
        assert!(short.is_ok(), "{name}: {short:?}");
        assert!(
            output.voices().is_empty(),
            "{name}: a short sound is skipped"
        );

        let id = system
            .start_long_sound(&source, &[])
            .unwrap_or_else(|e| panic!("{name}: {e}"));

        assert_eq!(output.longs().len(), 1, "{name}: it is started");
        assert_eq!(output.longs()[0].heard, None, "{name}: unheard");
        assert!(system.is_playing(id), "{name}: its time runs");
        arrive(&mut system, id);
        let now = output.longs()[0].heard;
        assert!(now.is_some_and(|h| h.volume > 0.0), "{name}: {now:?}");
    }
}

#[test]
fn a_sound_that_ended_is_forgotten_and_calls_on_it_do_nothing() {
    let far = listener_at(Vec3::new(100.0, 0.0, 0.0));
    for (name, listener) in [("near", Listener::default()), ("out of reach", far)] {
        let (mut system, output) = long_system(full_volume());
        system.set_listener(listener);
        let id = system
            .start_long_sound(&radio(LEFT), &[Layer::new(RATTLE, 0.3)])
            .expect("starts");
        let before = output.longs()[0].clone();
        assert!(system.is_playing(id), "{name}");

        output.end_long(0);

        assert!(!system.is_playing(id), "{name}");
        system.move_sound(id, [1.0, 0.0, 0.0]);
        system.set_sound_volume(id, 0.5);
        system.set_sound_reach(id, reach(10.0));
        system.set_sound_blockage(id, Blockage::FULL);
        let layer = system.set_layer_volume(id, 0, 0.5);
        system.stop_sound(id);
        assert!(layer.is_ok(), "{name}: {layer:?}");
        let after = output.longs()[0].clone();
        assert_eq!(after.heard, before.heard, "{name}: nothing was changed");
        assert_eq!(after.layers, before.layers, "{name}");
        system.set_listener(Listener::default());
        assert!(output.longs()[0].dropped, "{name}: the voice is let go");
        assert!(!system.is_playing(id), "{name}");
    }
}

#[test]
fn settings_level_it_and_stop_audio_stops_its_category() {
    let settings = full_volume()
        .with_sound_effects_volume(0.5)
        .with_voice_volume(0.8);
    let (mut system, output) = long_system(settings.clone());
    system.set_listener(Listener::default());
    let effect = start(&mut system, &radio(LEFT));
    let voice = start(
        &mut system,
        &radio(LEFT).with_category(AudioCategory::Voice),
    );
    assert_volume_eq(heard(&output, 0).volume, 0.5 * five_metres_of_thirty());
    assert_volume_eq(heard(&output, 1).volume, 0.8 * five_metres_of_thirty());

    system.set_settings(settings.clone().with_master_volume(0.5));

    assert_volume_eq(heard(&output, 0).volume, 0.25 * five_metres_of_thirty());
    assert_volume_eq(heard(&output, 1).volume, 0.4 * five_metres_of_thirty());
    system.stop_audio(Some(AudioCategory::Voice));
    assert!(!system.is_playing(voice), "the voice is stopped");
    assert_eq!(output.longs()[1].heard, None);
    assert!(output.longs()[1].dropped);
    assert!(system.is_playing(effect), "the sound effect goes on");
    assert!(!output.longs()[0].dropped);
    system.stop_audio(Some(AudioCategory::Music));
    assert!(system.is_playing(effect), "stopping music leaves it");
    system.stop_audio(None);
    assert!(!system.is_playing(effect), "all of them stop");
    assert_eq!(output.longs()[0].heard, None);
    assert!(output.longs()[0].dropped);
}

#[test]
fn stop_all_stops_every_long_sound() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let first = start(&mut system, &radio(LEFT));
    let second = start(
        &mut system,
        &radio(LEFT).with_category(AudioCategory::Voice),
    );

    let result = system.handle_event(AudioEvent::StopAll);

    assert!(result.is_ok(), "{result:?}");
    assert!(!system.is_playing(first) && !system.is_playing(second));
    assert!(
        output
            .longs()
            .iter()
            .all(|long| long.heard.is_none() && long.dropped)
    );
}

#[test]
fn a_source_without_a_place_is_refused() {
    let rows = [
        ("no position", AudioSource::new(HUM)),
        (
            "interface",
            AudioSource::ui_sound(HUM, 1.0).with_position(LEFT),
        ),
        (
            "music",
            AudioSource::background_music(HUM, 1.0).with_position(LEFT),
        ),
    ];

    for (name, source) in rows {
        let (mut system, output) = long_system(full_volume());
        system.set_listener(Listener::default());

        let result = system.start_long_sound(&source, &[]);

        match result {
            Err(AudioError::NoPlace(message)) => {
                assert!(message.contains(HUM), "{name}: {message}");
            }
            other => panic!("{name}: expected NoPlace, got {other:?}"),
        }
        assert!(output.longs().is_empty(), "{name}: nothing started");
    }
}

#[test]
fn a_sound_that_cannot_return_is_over() {
    let far = listener_at(Vec3::new(100.0, 0.0, 0.0));
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let id = start(&mut system, &radio(LEFT));
    system.set_listener(far);
    assert_eq!(output.longs()[0].heard, None);
    assert!(system.is_playing(id), "out of reach is still playing");
    output.refuse_next_hearing();

    system.set_listener(Listener::default());

    assert!(!system.is_playing(id), "it could not return, so it is over");
    assert!(output.longs()[0].dropped);
    system.set_listener(far);
    system.set_listener(Listener::default());
    assert_eq!(output.longs()[0].heard, None, "it is not tried again");
    assert!(!system.is_playing(id));
}

/// Every level, gain and layer volume the output was given is finite.
#[track_caller]
fn assert_all_finite(output: &RecordingOutput) {
    for (index, long) in output.longs().iter().enumerate() {
        if let Some(heard) = long.heard {
            assert!(
                heard.volume.is_finite()
                    && heard.gain.left.is_finite()
                    && heard.gain.right.is_finite(),
                "sound {index}: {heard:?}"
            );
        }
        for layer in &long.layers {
            assert!(layer.volume.is_finite(), "sound {index}: {}", layer.volume);
        }
    }
}

#[test]
fn a_volume_that_is_not_a_number_is_silent_and_never_reaches_the_output() {
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());
    let id = system
        .start_long_sound(
            &radio(LEFT),
            &[Layer::new(RATTLE, f32::NAN), Layer::new(RATTLE, 0.5)],
        )
        .expect("starts");
    assert_volume_eq(output.longs()[0].layers[1].volume, 0.0);

    system.set_sound_volume(id, f32::NAN);
    let layer = system.set_layer_volume(id, 2, f32::NAN);

    assert!(layer.is_ok(), "{layer:?}");
    assert_all_finite(&output);
    assert_eq!(
        output.longs()[0].heard,
        None,
        "a sound at volume 0 is unheard"
    );
    assert_volume_eq(output.longs()[0].layers[2].volume, 0.0);
    assert!(system.is_playing(id));
    system.set_sound_volume(id, 1.0);
    assert_volume_eq(heard(&output, 0).volume, five_metres_of_thirty());
}

#[test]
fn a_position_that_is_not_finite_leaves_the_sound_unheard_and_playing() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let (mut system, output) = long_system(full_volume());
        system.set_listener(Listener::default());
        let id = start(&mut system, &radio(LEFT));

        system.move_sound(id, [bad, 0.0, 0.0]);

        assert_eq!(output.longs()[0].heard, None, "{bad}");
        assert!(system.is_playing(id), "{bad}");
        assert_all_finite(&output);
        system.set_listener(listener_at(Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(output.longs()[0].heard, None, "{bad}: still unheard");
        system.move_sound(id, LEFT);
        assert!(output.longs()[0].heard.is_some(), "{bad}: heard again");
        assert_all_finite(&output);
    }
}

#[test]
fn stopping_a_category_stops_only_its_long_sounds() {
    let (mut system, output) = long_system(full_volume().with_voice_volume(1.0));
    system.set_listener(Listener::default());
    let effect = start(&mut system, &radio(LEFT));
    let voice = start(
        &mut system,
        &radio(LEFT).with_category(AudioCategory::Voice),
    );

    system.stop_audio(Some(AudioCategory::Music));

    assert!(system.is_playing(effect) && system.is_playing(voice));
    assert!(output.longs().iter().all(|long| !long.dropped));
    system.stop_audio(Some(AudioCategory::Voice));
    assert!(!system.is_playing(voice), "the voice is stopped");
    assert!(output.longs()[1].dropped);
    assert!(system.is_playing(effect), "the sound effect keeps playing");
    assert!(!output.longs()[0].dropped);
    assert!(output.longs()[0].heard.is_some());
}

#[test]
fn a_missing_layer_file_fails_the_start_and_leaves_nothing_behind() {
    let dir = tempfile::tempdir().expect("create temp dir");
    let missing = dir.path().join("absent.wav");
    let (mut system, output) = long_system(full_volume());
    system.set_listener(Listener::default());

    let result = system.start_long_sound(&radio(LEFT), &[Layer::new(&missing, 0.5)]);

    match result {
        Err(AudioError::FileNotFound(message)) => {
            assert!(message.contains("absent.wav"), "{message}");
        }
        other => panic!("expected FileNotFound, got {other:?}"),
    }
    assert!(output.longs().is_empty(), "nothing was started");
    let first = start(&mut system, &radio(LEFT));
    let second = start(&mut system, &radio(LEFT));
    assert_ne!(first, second);
    assert!(system.is_playing(first) && system.is_playing(second));
    assert_eq!(output.longs().len(), 2);
}
