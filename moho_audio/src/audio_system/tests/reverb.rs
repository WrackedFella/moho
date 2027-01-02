use super::*;
use crate::reverb::Reverb;

fn place(tail_seconds: f32, level: f32) -> Reverb {
    Reverb::new(tail_seconds)
        .and_then(|reverb| reverb.with_level(level))
        .expect("a place in range")
}

#[test]
fn only_sound_effects_and_voices_echo() {
    let near = [0.0, 0.0, -2.0];
    let rows = [
        (AudioCategory::SoundEffect, SOUND, true),
        (AudioCategory::Voice, SOUND, true),
        (AudioCategory::UserInterface, CLICK, false),
        (AudioCategory::Music, MENU_MUSIC, false),
    ];

    for (category, path, echoes) in rows {
        for position in [None, Some(near)] {
            let (mut system, output) = system(full_volume().with_voice_volume(1.0));
            system.set_listener(Listener::default());
            let source = AudioSource::new(path).with_category(category.clone());
            let source = match position {
                Some(position) => source.with_position(position),
                None => source,
            };

            let result = system.play_audio_source(&source);

            assert!(result.is_ok(), "{category:?} {position:?}: {result:?}");
            let voices = output.voices();
            assert_eq!(voices.len(), 1, "{category:?} {position:?}");
            assert_eq!(voices[0].echoes, echoes, "{category:?} {position:?}");
        }
    }
}

#[test]
fn only_a_change_of_place_reaches_the_output() {
    let (mut system, output) = system(full_volume());
    let tunnel = place(3.1, 0.5);
    let louder_tunnel = place(3.1, 0.9);
    let room = place(0.7, 0.5);

    system.set_reverb(Some(tunnel));
    system.set_reverb(Some(tunnel));
    system.set_reverb(Some(tunnel));
    system.set_reverb(Some(louder_tunnel));
    system.set_reverb(Some(room));
    system.set_reverb(Some(room));
    system.set_reverb(None);
    system.set_reverb(None);
    system.set_reverb(Some(tunnel));

    assert_eq!(
        output.places(),
        vec![
            Some(tunnel),
            Some(louder_tunnel),
            Some(room),
            None,
            Some(tunnel)
        ]
    );
}

#[test]
fn going_back_to_a_place_after_none_is_forwarded_and_a_repeat_is_not() {
    let (mut system, output) = system(full_volume());
    let tunnel = place(3.1, 0.5);

    system.set_reverb(Some(tunnel));
    system.set_reverb(None);
    system.set_reverb(Some(tunnel));
    system.set_reverb(Some(tunnel));

    assert_eq!(output.places(), vec![Some(tunnel), None, Some(tunnel)]);
}

#[test]
fn the_same_place_at_another_level_is_forwarded() {
    let (mut system, output) = system(full_volume());
    let quiet = place(3.1, 0.5);
    let loud = place(3.1, 0.6);

    system.set_reverb(Some(quiet));
    system.set_reverb(Some(loud));

    assert_eq!(output.places(), vec![Some(quiet), Some(loud)]);
}
