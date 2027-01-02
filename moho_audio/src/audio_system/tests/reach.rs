use super::*;
use crate::reach::Reach;

fn reach(metres: f32) -> Reach {
    Reach::new(metres).expect("a finite reach above zero")
}

/// A sound `distance` metres straight ahead of the default listener.
fn ahead(distance: f32, metres: f32) -> AudioSource {
    AudioSource::new(SOUND)
        .with_position([0.0, 0.0, -distance])
        .with_reach(reach(metres))
}

#[test]
fn a_sound_is_heard_up_to_its_reach_and_not_past_it() {
    let rows = [
        (8.0, 6.0, true),
        (8.0, 9.0, false),
        (300.0, 250.0, true),
        (300.0, 301.0, false),
    ];

    for (metres, distance, heard) in rows {
        let (mut system, output) = system(full_volume());
        system.set_listener(Listener::default());

        let result = system.play_audio_source(&ahead(distance, metres));

        assert!(result.is_ok(), "reach {metres} at {distance} m: {result:?}");
        let voices = output.voices();
        assert_eq!(
            voices.len(),
            usize::from(heard),
            "reach {metres} at {distance} m, heard: {heard}"
        );
        if heard {
            assert!(voices[0].volume > 0.0, "reach {metres} at {distance} m");
        }
    }
}

#[test]
fn volume_category_and_rear_cue_apply_within_a_reach() {
    // 6 m into a reach of 8 m keeps 1/21 of the volume.
    let fade = 1.0 / 21.0;
    let settings = full_volume()
        .with_sound_effects_volume(0.5)
        .with_voice_volume(0.25);

    let (mut system, output) = system(settings.clone());
    system.set_listener(Listener::default());
    system
        .play_audio_source(&ahead(6.0, 8.0).with_volume(0.8))
        .unwrap();
    let behind = AudioSource::new(SOUND)
        .with_position([0.0, 0.0, 6.0])
        .with_reach(reach(8.0));
    system.play_audio_source(&behind).unwrap();
    let voice = ahead(6.0, 8.0).with_category(AudioCategory::Voice);
    system.play_audio_source(&voice).unwrap();

    let voices = output.voices();
    assert_eq!(voices.len(), 3);
    assert_volume_eq(voices[0].volume, 0.8 * 0.5 * fade);
    assert_volume_eq(voices[1].volume, 0.5 * crate::spatial::REAR_GAIN * fade);
    assert_volume_eq(voices[2].volume, 0.25 * fade);
    assert!(
        voices[0].pan.is_some(),
        "a sound within its reach is panned"
    );
    let (mut muted, muted_output) = self::system(settings.set_muted(true));
    muted.set_listener(Listener::default());
    let result = muted.play_audio_source(&ahead(6.0, 8.0));
    assert!(result.is_ok(), "{result:?}");
    assert!(muted_output.voices().is_empty());
}

#[test]
fn a_reach_without_a_position_changes_nothing() {
    let far = listener_at(Vec3::new(100.0, 0.0, 0.0));
    let with_reach = AudioSource::new(SOUND)
        .with_volume(0.8)
        .with_reach(reach(8.0));
    let music = AudioSource::background_music(MENU_MUSIC, 0.8)
        .with_position([500.0, 0.0, 0.0])
        .with_reach(reach(8.0));

    assert_eq!(with_reach.reach(), Some(reach(8.0)), "the reach is kept");
    for (name, source) in [("sound", with_reach), ("music", music)] {
        let (mut system, output) = system(full_volume());
        system.set_listener(far);

        system.play_audio_source(&source).unwrap();

        let voices = output.voices();
        assert_eq!(voices.len(), 1, "{name}");
        assert_volume_eq(voices[0].volume, 0.8);
        assert_eq!(voices[0].pan, None, "{name}");
    }
}
