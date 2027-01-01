use std::num::NonZeroU8;
use std::time::Duration;

use proptest::prelude::*;

use super::*;

mod named;

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn limit(count: u8) -> NonZeroU8 {
    NonZeroU8::new(count).expect("the test limits are above zero")
}

fn showing(toasts: &Toasts) -> Vec<&str> {
    toasts.showing().collect()
}

/// How long `toasts` keep showing something from now: the first whole millisecond at which
/// nothing shows, found by running the time on a millisecond at a time. `None` past ten seconds.
fn time_until_gone(toasts: &mut Toasts) -> Option<u64> {
    for elapsed in 0..10_000 {
        if toasts.showing().next().is_none() {
            return Some(elapsed);
        }
        toasts.advance(ms(1));
    }
    None
}

#[test]
fn the_defaults_are_three_seconds_two_toasts_at_the_top_centre() {
    let settings = ToastSettings::default();

    assert_eq!(settings.show_for, Duration::from_secs(3));
    assert_eq!(settings.limit, limit(2));
    assert_eq!(settings.anchor, Anchor::Top);
    assert_eq!(settings.offset, [0, 24]);
}

#[test]
fn a_toast_shows_for_its_time_then_fades_and_is_gone() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");

    let at_once = showing(&toasts).len();
    toasts.advance(ms(2999));
    let just_before = showing(&toasts).len();
    toasts.advance(ms(1));
    let fade_starts = showing(&toasts).len();
    toasts.advance(ms(299));
    let fade_ends = showing(&toasts).len();
    toasts.advance(ms(1));
    let after = showing(&toasts).len();

    assert_eq!(at_once, 1);
    assert_eq!(just_before, 1, "2999 ms in, the toast shows");
    assert_eq!(
        fade_starts, 1,
        "3000 ms in, it is fading and still on screen"
    );
    assert_eq!(fade_ends, 1, "3299 ms in, it is still fading");
    assert_eq!(after, 0, "3300 ms in, it is gone");
}

#[test]
fn time_adds_up_over_many_small_steps() {
    let mut stepped = Toasts::default();
    stepped.send("Magazine full");

    for _ in 0..32 {
        stepped.advance(ms(100));
    }
    let at_3200 = showing(&stepped).len();
    stepped.advance(ms(100));

    assert_eq!(at_3200, 1, "3200 ms in, the toast is fading");
    assert_eq!(showing(&stepped).len(), 0, "3300 ms in, it is gone");
}

#[test]
fn the_newest_is_on_top_and_one_past_the_limit_drops_the_oldest() {
    let mut toasts = Toasts::default();

    toasts.send("Magazine full");
    let first = showing(&toasts).len();
    toasts.send("Wrong caliber");
    let both: Vec<String> = toasts.showing().map(str::to_owned).collect();
    toasts.send("No free slot");

    assert_eq!(first, 1);
    assert_eq!(both, ["Wrong caliber", "Magazine full"]);
    assert_eq!(showing(&toasts), ["No free slot", "Wrong caliber"]);
}

#[test]
fn a_fading_toast_counts_towards_the_limit_and_leaves_with_no_fade_when_pushed_out() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.advance(ms(3100));

    toasts.send("Wrong caliber");
    let with_the_fading_one: Vec<String> = toasts.showing().map(str::to_owned).collect();
    toasts.send("No free slot");

    assert_eq!(with_the_fading_one, ["Wrong caliber", "Magazine full"]);
    assert_eq!(showing(&toasts), ["No free slot", "Wrong caliber"]);
}

#[test]
fn a_held_toast_counts_towards_the_limit() {
    let mut toasts = Toasts::default();
    toasts.set_held(true);

    toasts.send("Magazine full");
    toasts.send("Wrong caliber");
    toasts.send("No free slot");
    toasts.set_held(false);

    assert_eq!(showing(&toasts), ["No free slot", "Wrong caliber"]);
}

#[test]
fn a_repeat_goes_on_top_pulses_once_and_shows_for_the_full_time() {
    // Showing, with 2 seconds left.
    let mut showing_one = Toasts::default();
    showing_one.send("Magazine full");
    showing_one.advance(ms(1000));
    // Fading out.
    let mut fading = Toasts::default();
    fading.send("Magazine full");
    fading.advance(ms(3100));
    // Showing under another, which was sent after it.
    let mut under_another = Toasts::default();
    under_another.send("Magazine full");
    under_another.send("Wrong caliber");
    under_another.advance(ms(1000));

    for toasts in [&mut showing_one, &mut fading, &mut under_another] {
        toasts.send("Magazine full");
    }

    assert_eq!(showing(&showing_one), ["Magazine full"]);
    assert_eq!(showing(&fading), ["Magazine full"]);
    assert_eq!(showing(&under_another), ["Magazine full", "Wrong caliber"]);
    for (name, toasts) in [
        ("showing", &mut showing_one),
        ("fading", &mut fading),
        ("under another", &mut under_another),
    ] {
        toasts.advance(ms(3299));
        assert_eq!(
            showing(toasts).first(),
            Some(&"Magazine full"),
            "{name}: 3299 ms after the repeat it still shows, on top"
        );
        toasts.advance(ms(1));
        assert!(
            !showing(toasts).contains(&"Magazine full"),
            "{name}: 3300 ms after the repeat it is gone"
        );
    }
}

#[test]
fn a_repeat_of_the_top_toast_keeps_the_one_below_it_and_does_not_add_a_toast() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.send("Wrong caliber");

    toasts.send("Wrong caliber");

    assert_eq!(showing(&toasts), ["Wrong caliber", "Magazine full"]);
}

#[test]
fn a_repeat_moves_to_the_top_so_the_next_message_pushes_out_the_older_one() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.send("Wrong caliber");

    toasts.send("Magazine full");
    toasts.send("No free slot");

    assert_eq!(showing(&toasts), ["No free slot", "Magazine full"]);
}

#[test]
fn two_messages_are_the_same_only_when_their_text_is_equal() {
    let mut toasts = Toasts::default();

    toasts.send("Magazine full");
    toasts.send("magazine full");

    assert_eq!(showing(&toasts), ["magazine full", "Magazine full"]);
}

#[test]
fn held_toasts_hide_and_keep_their_time() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.advance(ms(1000));

    toasts.set_held(true);
    let during = showing(&toasts).len();
    toasts.advance(ms(10_000));
    let still_during = showing(&toasts).len();
    toasts.set_held(false);

    assert_eq!(during, 0, "no toast shows while held");
    assert_eq!(still_during, 0);
    assert_eq!(showing(&toasts), ["Magazine full"]);
    assert_eq!(
        time_until_gone(&mut toasts),
        Some(2300),
        "its last 2 seconds, then the fade"
    );
}

#[test]
fn a_fading_toast_keeps_its_fade_through_a_hold() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.advance(ms(3100));

    toasts.set_held(true);
    toasts.advance(ms(10_000));
    toasts.set_held(false);

    assert_eq!(showing(&toasts), ["Magazine full"]);
    assert_eq!(time_until_gone(&mut toasts), Some(200));
}

#[test]
fn holding_twice_or_resuming_without_a_hold_changes_nothing() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");

    toasts.set_held(false);
    toasts.set_held(true);
    toasts.set_held(true);
    toasts.set_held(false);
    toasts.set_held(false);

    assert_eq!(showing(&toasts), ["Magazine full"]);
    assert_eq!(time_until_gone(&mut toasts), Some(3300));
}

#[test]
fn a_toast_sent_during_a_hold_shows_for_the_full_time_after_it() {
    let mut toasts = Toasts::default();
    toasts.set_held(true);

    toasts.send("Checkpoint saved");
    let during = showing(&toasts).len();
    toasts.advance(ms(5000));
    toasts.set_held(false);

    assert_eq!(during, 0);
    assert_eq!(showing(&toasts), ["Checkpoint saved"]);
    assert_eq!(
        time_until_gone(&mut toasts),
        Some(3300),
        "3 seconds from the resume, then the fade"
    );
}

#[test]
fn clearing_removes_every_toast_with_no_fade_held_or_not() {
    let mut showing_two = Toasts::default();
    showing_two.send("Magazine full");
    showing_two.send("Wrong caliber");
    let mut fading = Toasts::default();
    fading.send("Magazine full");
    fading.advance(ms(3100));
    let mut held = Toasts::default();
    held.send("Magazine full");
    held.set_held(true);

    let before = [&showing_two, &fading].map(|toasts| toasts.showing().count());

    for toasts in [&mut showing_two, &mut fading, &mut held] {
        toasts.clear();
    }

    assert_eq!(before, [2, 1], "there was something to clear");
    assert_eq!(showing_two.showing().count(), 0);
    assert_eq!(
        fading.showing().count(),
        0,
        "a fading toast goes at once too"
    );
    held.set_held(false);
    assert_eq!(held.showing().count(), 0, "a held toast is cleared too");
}

#[test]
fn clearing_leaves_the_hold_as_it_is_and_the_next_toast_shows_normally() {
    let mut held = Toasts::default();
    held.set_held(true);
    held.send("Magazine full");

    held.clear();
    held.send("Wrong caliber");
    let still_held = held.showing().count();
    held.set_held(false);

    assert_eq!(still_held, 0, "the hold outlives the clear");
    assert_eq!(showing(&held), ["Wrong caliber"]);
    let mut free = Toasts::default();
    free.send("Magazine full");
    free.clear();
    free.send("Wrong caliber");
    assert_eq!(showing(&free), ["Wrong caliber"]);
    assert_eq!(time_until_gone(&mut free), Some(3300));
}

proptest! {
    #[test]
    fn the_stack_is_the_last_different_messages_newest_first(
        sent in proptest::collection::vec(0u8..6, 0..40),
        room in 1u8..=4,
    ) {
        let mut toasts = Toasts::default();
        toasts.set_settings(ToastSettings {
            limit: limit(room),
            ..ToastSettings::default()
        });
        let mut expected: Vec<String> = Vec::new();
        for message in sent.iter().rev() {
            let text = format!("message {message}");
            if !expected.contains(&text) {
                expected.push(text);
            }
        }
        expected.truncate(usize::from(room));

        for message in &sent {
            toasts.send(format!("message {message}"));
        }

        let shown: Vec<String> = toasts.showing().map(str::to_owned).collect();
        prop_assert_eq!(shown, expected);
    }
}

#[test]
fn new_settings_set_the_time_and_limit_of_the_next_message() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.send("Wrong caliber");

    toasts.set_settings(ToastSettings {
        show_for: Duration::from_secs(5),
        limit: limit(1),
        ..ToastSettings::default()
    });
    let kept: Vec<String> = toasts.showing().map(str::to_owned).collect();
    toasts.send("No free slot");

    assert_eq!(
        kept,
        ["Wrong caliber", "Magazine full"],
        "toasts already showing stay as they are"
    );
    assert_eq!(showing(&toasts), ["No free slot"], "the new limit is one");
    assert_eq!(
        time_until_gone(&mut toasts),
        Some(5300),
        "the new time is five seconds, then the fade"
    );
}

#[test]
fn a_new_time_leaves_the_toasts_already_showing_on_their_old_time() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");

    toasts.set_settings(ToastSettings {
        show_for: Duration::from_secs(10),
        ..ToastSettings::default()
    });

    assert_eq!(time_until_gone(&mut toasts), Some(3300));
}

#[test]
fn a_raised_limit_lets_more_toasts_show() {
    let mut toasts = Toasts::default();
    toasts.set_settings(ToastSettings {
        limit: limit(3),
        ..ToastSettings::default()
    });

    toasts.send("Magazine full");
    toasts.send("Wrong caliber");
    toasts.send("No free slot");
    let three = showing(&toasts).len();
    toasts.send("Checkpoint saved");

    assert_eq!(three, 3);
    assert_eq!(
        showing(&toasts),
        ["Checkpoint saved", "No free slot", "Wrong caliber"]
    );
}

#[test]
fn a_blank_message_is_not_shown() {
    let mut toasts = Toasts::default();

    for blank in ["", " ", "   ", "\t", "\n", " \t\n "] {
        toasts.send(blank);
    }
    let after_blanks = showing(&toasts).len();
    toasts.send("Magazine full");
    toasts.send("");
    toasts.send("  ");

    assert_eq!(after_blanks, 0);
    assert_eq!(
        showing(&toasts),
        ["Magazine full"],
        "a blank neither shows nor pushes anything out or aside"
    );
}

#[test]
fn a_blank_message_does_not_refresh_the_toast_below_it() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.advance(ms(1000));

    toasts.send("");

    assert_eq!(time_until_gone(&mut toasts), Some(2300));
}

fn opacities(toasts: &Toasts) -> Vec<f32> {
    toasts.visible().map(|shown| shown.opacity).collect()
}

fn top_pulse(toasts: &Toasts) -> f32 {
    toasts.visible().next().expect("a toast shows").pulse
}

#[test]
fn a_repeat_pulses_from_full_to_none_in_300_ms_in_every_state_and_a_first_message_does_not() {
    let mut showing_one = Toasts::default();
    showing_one.send("Magazine full");
    showing_one.advance(ms(1000));
    let mut fading = Toasts::default();
    fading.send("Magazine full");
    fading.advance(ms(3100));
    let mut under_another = Toasts::default();
    under_another.send("Magazine full");
    under_another.send("Wrong caliber");
    under_another.advance(ms(1000));
    let mut first = Toasts::default();
    first.send("Magazine full");
    let first_pulse = top_pulse(&first);

    for toasts in [&mut showing_one, &mut fading, &mut under_another] {
        toasts.send("Magazine full");
    }

    assert_eq!(first_pulse, 0.0, "a first message does not pulse");
    for (name, toasts) in [
        ("showing", &mut showing_one),
        ("fading", &mut fading),
        ("under another", &mut under_another),
    ] {
        assert_eq!(top_pulse(toasts), 1.0, "{name}: the pulse starts full");
        toasts.advance(ms(150));
        let middle = top_pulse(toasts);
        assert!(
            (middle - 0.5).abs() < 0.01,
            "{name}: halfway it is {middle}"
        );
        toasts.advance(ms(150));
        assert_eq!(top_pulse(toasts), 0.0, "{name}: 300 ms on it is over");
    }
}

#[test]
fn a_toast_that_shows_for_ever_does_not_overflow_its_time() {
    let mut toasts = Toasts::default();
    toasts.set_settings(ToastSettings {
        show_for: Duration::MAX,
        ..ToastSettings::default()
    });
    toasts.send("Magazine full");

    toasts.advance(ms(1000));

    assert_eq!(showing(&toasts), ["Magazine full"]);
    assert_eq!(opacities(&toasts), [1.0]);
}

#[test]
fn advancing_by_the_longest_time_removes_a_showing_toast() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");

    toasts.advance(Duration::MAX);

    assert_eq!(toasts.showing().count(), 0);
}

#[test]
fn a_smaller_limit_leaves_only_the_newest_after_the_next_message() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.send("Wrong caliber");
    toasts.set_settings(ToastSettings {
        limit: limit(1),
        ..ToastSettings::default()
    });

    toasts.send("No free slot");

    assert_eq!(showing(&toasts), ["No free slot"]);
}

#[test]
fn a_repeat_of_a_fading_toast_is_fully_opaque_and_shows_three_more_seconds() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.advance(ms(3100));
    let fading = opacities(&toasts);

    toasts.send("Magazine full");

    assert!(fading[0] < 1.0, "it was fading: {fading:?}");
    assert_eq!(showing(&toasts), ["Magazine full"]);
    assert_eq!(opacities(&toasts), [1.0]);
    toasts.advance(ms(3000));
    assert_eq!(
        opacities(&toasts),
        [1.0],
        "3 s from the repeat it is still whole"
    );
    assert_eq!(time_until_gone(&mut toasts), Some(300));
}

#[test]
fn a_whitespace_only_message_leaves_the_toasts_showing_as_they_were() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.send("Wrong caliber");
    toasts.advance(ms(1000));

    toasts.send("   \n");

    assert_eq!(showing(&toasts), ["Wrong caliber", "Magazine full"]);
    assert_eq!(time_until_gone(&mut toasts), Some(2300));
}
