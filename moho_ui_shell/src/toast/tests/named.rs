use super::*;

fn top_opacity(toasts: &Toasts) -> f32 {
    toasts.visible().next().expect("a toast shows").opacity
}

fn pulses(toasts: &Toasts) -> Vec<f32> {
    toasts.visible().map(|shown| shown.pulse).collect()
}

#[test]
fn a_named_toast_takes_the_new_text_on_top_pulses_once_and_shows_for_the_full_time() {
    // Showing, with 2 seconds left.
    let mut showing_one = Toasts::default();
    showing_one.send_named("9mm", "Picked up 20");
    showing_one.advance(ms(1000));
    // Fading out.
    let mut fading = Toasts::default();
    fading.send_named("9mm", "Picked up 20");
    fading.advance(ms(3100));
    // Showing under another, which was sent after it.
    let mut under_another = Toasts::default();
    under_another.send_named("9mm", "Picked up 20");
    under_another.send("Wrong caliber");
    under_another.advance(ms(1000));

    for toasts in [&mut showing_one, &mut fading, &mut under_another] {
        toasts.send_named("9mm", "Picked up 40");
    }

    assert_eq!(showing(&showing_one), ["Picked up 40"]);
    assert_eq!(showing(&fading), ["Picked up 40"]);
    assert_eq!(showing(&under_another), ["Picked up 40", "Wrong caliber"]);
    for (name, toasts) in [
        ("showing", &mut showing_one),
        ("fading", &mut fading),
        ("under another", &mut under_another),
    ] {
        assert_eq!(top_pulse(toasts), 1.0, "{name}: the pulse starts full");
        toasts.advance(ms(300));
        assert_eq!(top_pulse(toasts), 0.0, "{name}: 300 ms on it is over");
        toasts.advance(ms(2399));
        assert_eq!(
            top_opacity(toasts),
            1.0,
            "{name}: 2699 ms after the update it still shows whole"
        );
        toasts.advance(ms(300));
        assert_eq!(
            top_opacity(toasts),
            1.0,
            "{name}: 2999 ms after the update it still shows whole"
        );
        toasts.advance(ms(2));
        assert!(
            top_opacity(toasts) < 1.0,
            "{name}: 3001 ms after the update it fades"
        );
        toasts.advance(ms(299));
        assert_eq!(
            showing(toasts).first(),
            None,
            "{name}: 3300 ms after the update the named toast is gone"
        );
    }
}

#[test]
fn toasts_with_different_names_stack_even_with_equal_text() {
    let mut toasts = Toasts::default();
    toasts.send_named("9mm", "Picked up");

    toasts.send_named("5.56", "Picked up");

    assert_eq!(showing(&toasts), ["Picked up", "Picked up"]);
    assert!(toasts.is_up("9mm"));
    assert!(toasts.is_up("5.56"));
}

#[test]
fn a_named_toast_is_up_while_it_shows_fades_or_is_held() {
    let mut showing_one = Toasts::default();
    showing_one.send_named("9mm", "Picked up 20");
    showing_one.advance(ms(1000));
    let mut fading = Toasts::default();
    fading.send_named("9mm", "Picked up 20");
    fading.advance(ms(3100));
    let mut held = Toasts::default();
    held.send_named("9mm", "Picked up 20");
    held.set_held(true);

    assert!(showing_one.is_up("9mm"), "showing");
    assert!(fading.is_up("9mm"), "fading out");
    assert_eq!(showing(&held).len(), 0, "a held toast does not show");
    assert!(held.is_up("9mm"), "held by the pause menu");
    assert!(!showing_one.is_up("5.56"), "another name is not up");
}

#[test]
fn a_named_toast_is_not_up_once_gone_pushed_out_or_cleared() {
    let mut gone = Toasts::default();
    gone.send_named("9mm", "Picked up 20");
    let gone_before = gone.is_up("9mm");
    gone.advance(ms(3299));
    let gone_at_3299 = gone.is_up("9mm");
    gone.advance(ms(1));
    let mut pushed_out = Toasts::default();
    pushed_out.send_named("9mm", "Picked up 20");
    let pushed_before = pushed_out.is_up("9mm");
    pushed_out.send("Magazine full");
    pushed_out.send("Wrong caliber");
    let mut cleared = Toasts::default();
    cleared.send_named("9mm", "Picked up 20");
    let cleared_before = cleared.is_up("9mm");
    cleared.clear();

    assert!(gone_before && gone_at_3299, "up until it is gone");
    assert!(!gone.is_up("9mm"), "gone");
    assert!(pushed_before, "up before the newer toasts");
    assert!(!pushed_out.is_up("9mm"), "pushed out by the limit of 2");
    assert!(cleared_before, "up before the clear");
    assert!(!cleared.is_up("9mm"), "cleared");
}

#[test]
fn a_named_and_an_unnamed_toast_never_replace_each_other() {
    let mut toasts = Toasts::default();
    toasts.send_named("mag", "Magazine full");

    toasts.send("Magazine full");
    let after_unnamed = showing(&toasts).len();
    toasts.send_named("mag", "Magazine full");

    assert_eq!(after_unnamed, 2, "the unnamed one stacks");
    assert_eq!(showing(&toasts), ["Magazine full", "Magazine full"]);
    assert_eq!(
        pulses(&toasts)[0],
        1.0,
        "the named one moved to the top and pulsed"
    );
    assert_eq!(pulses(&toasts)[1], 0.0, "the unnamed one did not pulse");
    assert!(toasts.is_up("mag"));
}

#[test]
fn an_unnamed_toast_is_not_up_under_its_text() {
    let mut toasts = Toasts::default();
    toasts.send("Magazine full");
    toasts.send_named("9mm", "Picked up 20");

    assert!(toasts.is_up("9mm"), "the named toast is up");
    assert!(!toasts.is_up("Magazine full"), "an unnamed one has no name");
    assert!(!toasts.is_up("Picked up 20"), "a name is not a text");
}

#[test]
fn a_toast_updated_during_a_hold_shows_the_new_text_for_the_full_time_after_it() {
    let mut toasts = Toasts::default();
    toasts.send_named("9mm", "Picked up 20");
    toasts.advance(ms(2000));
    toasts.set_held(true);

    toasts.send_named("9mm", "Picked up 40");
    toasts.advance(ms(10_000));
    let up_in_hold = toasts.is_up("9mm");
    toasts.set_held(false);

    assert!(up_in_hold);
    assert_eq!(showing(&toasts), ["Picked up 40"]);
    assert_eq!(top_pulse(&toasts), 1.0, "the pulse waited for the hold");
    toasts.advance(ms(2999));
    assert_eq!(top_opacity(&toasts), 1.0, "2999 ms after the hold it shows");
    toasts.advance(ms(2));
    assert!(
        top_opacity(&toasts) < 1.0,
        "3001 ms after the hold it fades"
    );
    toasts.advance(ms(299));
    assert_eq!(showing(&toasts).len(), 0);
}

#[test]
fn a_blank_named_message_leaves_the_toast_of_that_name_as_it_was() {
    let mut toasts = Toasts::default();
    toasts.send_named("9mm", "Picked up 20");
    toasts.advance(ms(1000));

    toasts.send_named("9mm", "   ");
    toasts.send_named("5.56", "");

    assert_eq!(
        showing(&toasts),
        ["Picked up 20"],
        "no blank strip, no change"
    );
    assert_eq!(pulses(&toasts), [0.0], "no pulse");
    assert!(!toasts.is_up("5.56"), "a blank message makes no toast");
    toasts.advance(ms(1999));
    assert_eq!(top_opacity(&toasts), 1.0, "its time was not restarted");
    toasts.advance(ms(2));
    assert!(top_opacity(&toasts) < 1.0, "3001 ms after it first arrived");
    toasts.send_named("9mm", "Picked up 40");
    assert_eq!(showing(&toasts), ["Picked up 40"], "the name still works");
}

#[test]
fn at_a_limit_of_one_a_new_name_pushes_the_old_one_out() {
    let mut toasts = Toasts::default();
    toasts.set_settings(ToastSettings {
        limit: limit(1),
        ..ToastSettings::default()
    });

    toasts.send_named("a", "x");
    toasts.send_named("b", "y");

    assert!(!toasts.is_up("a"));
    assert!(toasts.is_up("b"));
    assert_eq!(showing(&toasts), ["y"]);
}

#[test]
fn names_are_case_sensitive_and_exact() {
    let mut toasts = Toasts::default();

    toasts.send_named("9mm", "a");
    toasts.send_named("9MM", "b");

    assert_eq!(showing(&toasts), ["b", "a"]);
    assert!(toasts.is_up("9mm"));
    assert!(toasts.is_up("9MM"));
    assert!(!toasts.is_up("9 mm"));
}

#[test]
fn replacing_the_bottom_of_a_full_stack_pushes_nothing_out() {
    let mut toasts = Toasts::default();
    toasts.send_named("a", "old");
    toasts.send_named("b", "other");

    toasts.send_named("a", "new");

    assert_eq!(showing(&toasts), ["new", "other"]);
    assert!(toasts.is_up("a"));
    assert!(toasts.is_up("b"));
}

#[test]
fn a_blank_named_message_with_no_toast_of_that_name_sends_nothing() {
    let mut toasts = Toasts::default();

    toasts.send_named("9mm", " \t\n");

    assert_eq!(showing(&toasts).len(), 0);
    assert!(!toasts.is_up("9mm"));
}

#[test]
fn a_named_toast_replaced_mid_fade_is_whole_again_and_pulses() {
    let mut toasts = Toasts::default();
    toasts.send_named("9mm", "Picked up 20");
    toasts.advance(ms(3100));
    let fading = top_opacity(&toasts);

    toasts.send_named("9mm", "Picked up 40");

    assert!(fading < 1.0, "it was fading");
    assert_eq!(top_opacity(&toasts), 1.0);
    assert_eq!(top_pulse(&toasts), 1.0);
}
