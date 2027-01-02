use super::*;
use crate::blockage::Blockage;
use crate::reach::Reach;

const FULLY_BLOCKED_HZ: f32 = 800.0;

fn reach(metres: f32) -> Reach {
    Reach::new(metres).expect("a finite reach above zero")
}

/// A sound `distance` metres to the left of the default listener, reaching `metres`.
fn to_the_left(distance: f32, metres: f32) -> AudioSource {
    AudioSource::new(SOUND)
        .with_position([-distance, 0.0, 0.0])
        .with_reach(reach(metres))
}

#[test]
fn nothing_in_the_way_sets_no_cutoff() {
    let unset = to_the_left(5.0, 8.0);
    let explicit = to_the_left(5.0, 8.0).with_blockage(Blockage::NONE);

    for (name, source) in [("unset", unset), ("explicit none", explicit)] {
        let (mut system, output) = system(full_volume());
        system.set_listener(Listener::default());

        system.play_audio_source(&source).unwrap();

        let voices = output.voices();
        assert_eq!(voices.len(), 1, "{name}");
        assert_eq!(voices[0].low_pass_hz, None, "{name}");
    }
}

#[test]
fn a_blocked_sound_keeps_its_volume_side_and_reach() {
    let (mut open_system, open_output) = system(full_volume());
    open_system.set_listener(Listener::default());
    open_system
        .play_audio_source(&to_the_left(5.0, 8.0))
        .unwrap();
    let (mut system, output) = self::system(full_volume());
    system.set_listener(Listener::default());

    system
        .play_audio_source(&to_the_left(5.0, 8.0).with_blockage(Blockage::FULL))
        .unwrap();

    let open = open_output.voices();
    let blocked = output.voices();
    assert_eq!(open.len(), 1);
    assert_eq!(blocked.len(), 1);
    assert_volume_eq(blocked[0].volume, open[0].volume);
    assert!(blocked[0].volume > 0.0);
    assert_eq!(blocked[0].pan, open[0].pan, "the side is the same");
    let pan = blocked[0].pan.expect("a placed sound is panned");
    assert!(pan.left > pan.right, "louder in the left ear: {pan:?}");
    let cutoff = blocked[0]
        .low_pass_hz
        .expect("a fully blocked placed sound has a cutoff");
    assert!(
        (cutoff - FULLY_BLOCKED_HZ).abs() < 0.5,
        "cutoff {cutoff} Hz"
    );
    assert_eq!(open[0].low_pass_hz, None);
}

#[test]
fn a_blocked_sound_is_silent_from_its_reach_on() {
    let rows = [(7.0, true), (8.0, false), (9.0, false)];

    for (distance, heard) in rows {
        let (mut system, output) = system(full_volume());
        system.set_listener(Listener::default());
        let source = to_the_left(distance, 8.0).with_blockage(Blockage::FULL);

        let result = system.play_audio_source(&source);

        assert!(result.is_ok(), "{distance} m: {result:?}");
        let voices = output.voices();
        assert_eq!(voices.len(), usize::from(heard), "{distance} m");
        if heard {
            assert_eq!(
                voices[0].low_pass_hz.map(f32::round),
                Some(FULLY_BLOCKED_HZ),
                "{distance} m"
            );
        }
    }
}

#[test]
fn a_blockage_without_a_position_changes_nothing() {
    let far = listener_at(Vec3::new(100.0, 0.0, 0.0));
    let unplaced = AudioSource::new(SOUND)
        .with_volume(0.8)
        .with_blockage(Blockage::FULL);
    let music = AudioSource::background_music(MENU_MUSIC, 0.8)
        .with_position([500.0, 0.0, 0.0])
        .with_blockage(Blockage::FULL);
    let interface = AudioSource::ui_sound(CLICK, 0.8)
        .with_position([500.0, 0.0, 0.0])
        .with_blockage(Blockage::FULL);

    for (name, source) in [
        ("sound", unplaced),
        ("music", music),
        ("interface", interface),
    ] {
        assert_eq!(source.blockage(), Blockage::FULL, "{name}: kept");
        let (mut system, output) = system(full_volume());
        system.set_listener(far);

        system.play_audio_source(&source).unwrap();

        let voices = output.voices();
        assert_eq!(voices.len(), 1, "{name}");
        assert_volume_eq(voices[0].volume, 0.8);
        assert_eq!(voices[0].pan, None, "{name}");
        assert_eq!(voices[0].low_pass_hz, None, "{name}");
    }
}
