use super::*;

const CHECK: &str = "rifle_check";

/// The tick the test config's check looks on.
const LOOK: usize = crate::test_support::TEST_CHECK_LOOK_TICK as usize;

fn level_of(rounds: u32) -> Feedback {
    Feedback::MagazineCheck(MagazineReading::of(Some(&mag(30, rounds)), true))
}

fn any_check_reported(shown: &[Shown]) -> bool {
    shown.iter().any(|tick| {
        tick.feedback
            .iter()
            .any(|fb| matches!(fb, Feedback::MagazineCheck(_)))
    })
}

#[test]
fn the_check_clip_plays_over_the_configured_check_ticks() {
    for ticks in [crate::test_support::TEST_CHECK_TICKS, 9] {
        let mut config = test_config(rifle_with(10), vec![]);
        config.check_ticks = ticks;
        let (mut sim, model) = staged_sim(config, (4, 6, 3));

        let shown = show(&mut sim, &model, &[check(), idle()]);

        let playback = |tick: &Shown| tick.action.as_ref().map(|(_, player)| player.playback());
        assert_eq!(shown[0].clip(), Some(CHECK));
        assert_eq!(playback(&shown[0]), Some(ticked(ticks)), "on the press");
        assert_eq!(playback(&shown[1]), Some(ticked(ticks)), "and after it");
    }
}

#[test]
fn the_check_view_counts_from_zero_over_the_configured_check_ticks() {
    for ticks in [crate::test_support::TEST_CHECK_TICKS, 9] {
        let mut config = test_config(rifle_with(10), vec![]);
        config.check_ticks = ticks;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut views = Vec::new();

        for command in [check(), idle(), idle()] {
            sim.tick(&command, DT);
            views.push(sim.check_view());
        }

        let view = |elapsed| Some(crate::fp_body::CheckView { elapsed, ticks });
        assert_eq!(views, [view(0), view(1), view(2)]);
    }
}

#[test]
fn a_check_reports_the_level_on_the_look_tick_not_the_press() {
    let mut sim = arena_sim(rifle_with(10), vec![]);
    let mut script = vec![check()];
    script.extend([idle(); 8]);

    let ticks = run(&mut sim, &script);

    assert!(
        ticks[..LOOK].iter().all(Vec::is_empty),
        "nothing is read before the look: {ticks:?}"
    );
    assert_eq!(ticks[LOOK], [level_of(9)]);
    assert!(
        ticks[LOOK + 1..].iter().all(Vec::is_empty),
        "the level is reported once: {ticks:?}"
    );
}

#[test]
fn a_check_while_walking_keeps_the_legs_on_the_walk_clip() {
    let (mut checking, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    let (mut control, _) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    hold(&mut checking, &walk_forward(), 40);
    hold(&mut control, &walk_forward(), 40);
    checking.drain_feedback();
    let check_walking = SearchlightCommand {
        check: true,
        ..walk_forward()
    };

    let walk = walk_forward();
    let mut arms_differ = false;
    let mut readings = Vec::new();
    for tick in 0..6 {
        let command = if tick == 0 { &check_walking } else { &walk };
        checking.tick(command, DT);
        control.tick(&walk, DT);
        readings.push(checking.drain_feedback());

        assert_eq!(
            base_clip(&checking, &model),
            base_clip(&control, &model),
            "tick {tick}: the legs keep the control's clip"
        );
        let (a, b) = (
            checking.player_pose().expect("a body"),
            control.player_pose().expect("a body"),
        );
        assert_eq!(leg_nodes(&model, &a), leg_nodes(&model, &b), "tick {tick}");
        arms_differ |= a != b;
        assert_eq!(
            action_of(&checking, &model)
                .map(|(name, _)| name)
                .as_deref(),
            Some(CHECK),
            "tick {tick}: the arms play the check"
        );
    }

    assert!(arms_differ, "the arms played the check");
    assert_eq!(readings[LOOK], [level_of(9)], "the walk does not cancel it");
}

#[test]
fn a_pull_during_a_check_cancels_it_and_fires_the_chambered_round() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    let mut script = vec![check(), idle(), pull()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(shown[1].clip(), Some(CHECK), "the check was playing");
    assert_eq!(shown[2].feedback, [Feedback::Fired]);
    assert_eq!(shown[2].action, None, "the check's clip is dropped");
    assert!(!any_check_reported(&shown), "no readout: {:?}", shown.len());
    assert_eq!(sim_rounds(&sim), (true, 8), "one round was spent");
}

#[test]
fn a_pull_on_an_empty_chamber_during_a_check_cancels_it_and_dry_fires() {
    let (mut sim, model) = staged_key_sim(rifle_with(1), vec![], (4, 6, 3));
    let mut script = vec![pull(), idle(), idle(), check(), idle(), pull()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(shown[0].feedback, [Feedback::Fired]);
    assert_eq!(shown[4].clip(), Some(CHECK), "the check was playing");
    assert_eq!(shown[5].feedback, [Feedback::Dry]);
    assert_eq!(shown[5].action, None, "the check's clip is dropped");
    assert!(!any_check_reported(&shown), "no readout");
    assert_eq!(sim_rounds(&sim), (false, 0), "nothing more was spent");
}

#[test]
fn sprinting_before_the_look_cancels_the_check_with_no_readout() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    let mut script = vec![check(), idle(), sprinting_now()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(shown[1].clip(), Some(CHECK), "the check was playing");
    assert_eq!(shown[2].action, None, "the sprint drops the check's clip");
    assert!(!any_check_reported(&shown), "the look never came");
}

#[test]
fn a_sprint_on_the_look_tick_keeps_the_reading() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    let mut script = vec![check(), idle(), idle(), sprinting_now()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(
        shown[LOOK].feedback,
        [level_of(9)],
        "the sprint's tick is the look"
    );
    assert_eq!(checks_reported(&shown), 1, "reported once");
    assert_eq!(sim.check_view(), None, "the sprint ends the check");
}

#[test]
fn a_sprint_on_the_tick_before_the_look_gives_no_reading() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    let mut script = vec![check(), idle(), sprinting_now()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert!(!any_check_reported(&shown), "the look never came");
    assert_eq!(sim.check_view(), None, "the sprint ends the check");
}

#[test]
fn a_reload_with_nothing_to_reload_keeps_a_check_running() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
    let mut script = vec![check(), idle(), reload()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(checks_reported(&shown), 1, "the check still reads its look");
    assert_eq!(shown[LOOK].clip(), Some(CHECK), "the check's clip plays on");
    assert_eq!(sim.check_view(), None, "the check ends on its own");
}

#[test]
fn a_reload_during_a_check_cancels_it_and_starts_the_reload() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
    let mut script = vec![check(), idle(), reload()];
    script.extend([idle(); 12]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(shown[1].clip(), Some(CHECK), "the check was playing");
    assert_eq!(shown[2].clip(), Some(OUT), "the reload starts on the press");
    assert!(!any_check_reported(&shown), "no readout");
    assert_eq!(
        feedback_ticks(&shown, &Feedback::ReloadDone),
        [12],
        "the reload takes its own ticks from the press"
    );
    assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
}

#[test]
fn switching_weapon_during_a_check_cancels_it_with_no_readout() {
    let mut sim = armed_sim(pistol_worn(vec![]));
    let mut script = vec![check(), idle(), switching(WeaponSlot::Sidearm)];
    script.extend([idle(); 10]);

    let ticks = run(&mut sim, &script);

    assert!(
        ticks
            .iter()
            .flatten()
            .all(|fb| !matches!(fb, Feedback::MagazineCheck(_))),
        "no readout: {ticks:?}"
    );
    assert!(
        ticks.iter().flatten().any(|fb| *fb == Feedback::Drawn),
        "the pistol was drawn: {ticks:?}"
    );
}

#[test]
fn a_check_with_no_magazine_reports_none_at_once_and_plays_nothing() {
    let mut rifle = rifle_with(10);
    rifle.remove_magazine();
    let (mut sim, model) = staged_key_sim(rifle, vec![], (4, 6, 3));
    let mut script = vec![check()];
    script.extend([idle(); 8]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(
        shown[0].feedback,
        [Feedback::MagazineCheck(MagazineReading::of(None, true))],
        "on the press tick"
    );
    assert!(
        shown.iter().all(|tick| tick.action.is_none()),
        "no clip plays"
    );
    assert!(
        shown[1..].iter().all(|tick| tick.feedback.is_empty()),
        "no look follows"
    );
}

#[test]
fn a_check_pressed_during_a_reload_starts_nothing() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
    let mut script = vec![reload(), idle(), check()];
    script.extend([idle(); 12]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(shown[2].clip(), Some(OUT), "the reload's clip plays on");
    assert!(!any_check_reported(&shown), "no readout");
    assert!(
        shown.iter().all(|tick| tick.clip() != Some(CHECK)),
        "no check clip plays"
    );
    assert_eq!(
        feedback_ticks(&shown, &Feedback::ReloadDone),
        [10],
        "the reload ran its course"
    );
}

#[test]
fn a_check_pressed_while_cooling_down_or_sprinting_starts_nothing() {
    let sprinting_check = SearchlightCommand {
        check: true,
        ..sprinting_now()
    };
    let cases = [
        ("cooling down", vec![pull(), check()]),
        ("sprinting", vec![sprinting_now(), sprinting_check]),
    ];
    for (what, mut script) in cases {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
        script.extend([idle(); 8]);

        let shown = show(&mut sim, &model, &script);

        assert!(!any_check_reported(&shown), "{what}: no readout");
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHECK)),
            "{what}: no check clip plays"
        );
    }
}

#[test]
fn a_check_pressed_while_drawing_starts_nothing() {
    let model = held_model();
    let mut drawing = armed_sim(pistol_worn(vec![])).with_player_body(
        Arc::clone(&model),
        crate::test_support::measured_gaits(&model),
    );
    let mut script = vec![switching(WeaponSlot::Sidearm), check()];
    script.extend([idle(); 10]);

    let shown = show(&mut drawing, &model, &script);

    assert!(
        feedback_ticks(&shown, &Feedback::Drawn).len() == 1,
        "the pistol was drawn"
    );
    assert!(!any_check_reported(&shown), "no readout");
    assert!(
        shown.iter().all(|tick| tick.clip() != Some(CHECK)),
        "the check clip never plays"
    );
}

/// A check of `ticks` ticks looking `look_at` of the way, pressed alone on a rifle of 10 rounds:
/// what each tick reported through `ticks + 3` ticks.
fn check_run(ticks: u32, look_at: f32) -> Vec<Vec<Feedback>> {
    let mut config = test_config(rifle_with(10), vec![]);
    config.check_ticks = ticks;
    config.check_look_at = CheckLookAt::try_from(look_at).expect("a fraction");
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let mut script = vec![check()];
    script.extend(std::iter::repeat_n(idle(), ticks as usize + 2));
    run(&mut sim, &script)
}

#[test]
fn a_check_that_looks_at_its_very_end_reports_once_on_its_last_tick() {
    let ticks = check_run(6, 1.0);

    assert!(ticks[..6].iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(ticks[6], [level_of(9)]);
    assert!(ticks[7..].iter().all(Vec::is_empty), "{ticks:?}");
}

#[test]
fn a_check_of_one_tick_reports_once_on_that_tick() {
    let ticks = check_run(1, 0.5);

    assert!(ticks[0].is_empty(), "nothing on the press: {ticks:?}");
    assert_eq!(ticks[1], [level_of(9)]);
    assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
}

#[test]
fn a_check_of_no_ticks_reports_the_level_once_and_is_over() {
    let ticks = check_run(0, 0.5);

    assert!(ticks[0].is_empty(), "nothing on the press: {ticks:?}");
    assert_eq!(ticks[1], [level_of(9)], "the first step looks and ends");
    assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
}

fn checks_reported(shown: &[Shown]) -> usize {
    shown
        .iter()
        .flat_map(|tick| &tick.feedback)
        .filter(|fb| matches!(fb, Feedback::MagazineCheck(_)))
        .count()
}

#[test]
fn a_reload_pressed_on_the_look_tick_keeps_the_reading_and_starts_the_reload() {
    let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
    let mut script = vec![check(), idle(), idle(), reload()];
    script.extend([idle(); 12]);

    let shown = show(&mut sim, &model, &script);

    assert_eq!(
        shown[LOOK].feedback,
        [level_of(9)],
        "the look tick's reading"
    );
    assert_eq!(checks_reported(&shown), 1, "reported once");
    assert_eq!(
        shown[LOOK].clip(),
        Some(OUT),
        "the reload starts on that tick"
    );
    assert!(
        shown[LOOK..].iter().all(|tick| tick.clip() != Some(CHECK)),
        "no check clip plays after"
    );
    assert_eq!(sim.check_view(), None);
    assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)), "the reload ran");
}

#[test]
fn a_hand_reload_during_a_check_stops_it_with_no_readout() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 30))],
        (4, 0),
    );
    let mut script = vec![check(), idle(), hand_reloading(Source::Inventory(0))];
    script.extend([idle(); 10]);

    let mut views = Vec::new();
    let mut feedback = Vec::new();
    for command in &script {
        sim.tick(command, DT);
        views.push(sim.check_view());
        feedback.extend(sim.drain_feedback());
    }

    assert!(views[0].is_some(), "the check ran");
    assert!(
        views[2..].iter().all(Option::is_none),
        "the check stopped and never came back: {views:?}"
    );
    assert!(
        !feedback
            .iter()
            .any(|fb| matches!(fb, Feedback::MagazineCheck(_))),
        "no readout: {feedback:?}"
    );
    assert!(feedback.contains(&Feedback::ReloadDone), "the reload ran");
}

#[test]
fn a_held_full_auto_trigger_cancels_a_check_and_fires() {
    let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
    let mut script = vec![check(), idle(), trigger(false)];
    script.extend([idle(); 8]);

    let ticks = run(&mut sim, &script);

    assert!(ticks[2].contains(&Feedback::Fired), "{ticks:?}");
    assert!(
        !ticks
            .iter()
            .flatten()
            .any(|fb| matches!(fb, Feedback::MagazineCheck(_))),
        "no readout: {ticks:?}"
    );
    assert_eq!(sim.check_view(), None);
}

#[test]
fn a_held_empty_full_auto_trigger_lets_a_check_read() {
    let mut sim = armed_sim(smg_in_hand(1, FireBehaviour::FullAuto, vec![]));
    let mut script = vec![trigger(true)];
    script.extend([trigger(false); 10]);
    script.push(SearchlightCommand {
        check: true,
        ..trigger(false)
    });
    script.extend([trigger(false); 10]);

    let ticks = run(&mut sim, &script);

    assert!(
        ticks
            .iter()
            .flatten()
            .any(|fb| matches!(fb, Feedback::MagazineCheck(_))),
        "a held empty trigger must not cancel the check: {ticks:?}"
    );
}

#[test]
fn dying_during_a_check_reports_nothing_and_a_restart_checks_afresh() {
    let mut sim = arena_sim(rifle_with(10), vec![]);
    run(&mut sim, &[check(), idle()]);
    assert!(sim.check_view().is_some(), "the check was running");
    sim.kill_player();

    let dead = run(&mut sim, &[idle(); 8]);
    let restarted = run(
        &mut sim,
        &[SearchlightCommand {
            restart: true,
            ..idle()
        }],
    );
    let after_restart = sim.check_view();
    let fresh = run(&mut sim, &looked_at_check());

    assert!(
        dead.iter()
            .flatten()
            .all(|fb| !matches!(fb, Feedback::MagazineCheck(_))),
        "no readout while dead: {dead:?}"
    );
    assert_eq!(after_restart, None, "the dead check did not survive");
    assert_eq!(restarted.iter().flatten().count(), 0);
    assert!(
        fresh[..LOOK].iter().all(Vec::is_empty),
        "a fresh check takes its time: {fresh:?}"
    );
    assert_eq!(fresh[LOOK], [level_of(9)]);
}

#[test]
fn a_check_pressed_with_a_switch_starts_only_when_the_new_weapon_is_drawn_at_once() {
    let both = |slot| SearchlightCommand {
        check: true,
        ..switching(slot)
    };
    let mut drawing = armed_sim(pistol_worn(vec![]));
    let mut script = vec![both(WeaponSlot::Sidearm)];
    script.extend([idle(); 12]);

    let blocked = run(&mut drawing, &script);

    assert!(
        blocked
            .iter()
            .flatten()
            .all(|fb| !matches!(fb, Feedback::MagazineCheck(_))),
        "a draw blocks the check: {blocked:?}"
    );
    assert_eq!(drawing.check_view(), None);

    let mut config = pistol_worn(vec![]);
    let pistol = config
        .weapons
        .get_mut(&ItemId::new("test_pistol"))
        .expect("the pistol is defined");
    pistol.draw_ticks = 0;
    pistol.check_ticks = 4;
    let mut instant = armed_sim(config);
    let mut script = vec![both(WeaponSlot::Sidearm)];
    script.extend([idle(); 8]);

    let first = run(&mut instant, &script[..1]);
    let view = instant.check_view();
    let expected = Feedback::MagazineCheck(instant.magazine_reading());
    let rest = run(&mut instant, &script[1..]);

    assert_eq!(first[0], [Feedback::Drawn]);
    assert_eq!(
        view.map(|view| view.ticks),
        Some(4),
        "the new weapon's own check ticks"
    );
    assert!(rest[0].is_empty(), "{rest:?}");
    assert_eq!(rest[1], [expected], "its look tick is 2");
    assert!(rest[2..].iter().all(Vec::is_empty), "{rest:?}");
}

#[test]
fn cancelling_after_the_look_keeps_the_reported_level() {
    for (cancel, name) in [(pull(), "a pull"), (sprinting_now(), "a sprint")] {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
        let mut script = vec![check(), idle(), idle(), idle(), cancel];
        script.extend([idle(); 8]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[LOOK].feedback, [level_of(9)], "{name}: the look");
        assert_eq!(shown[LOOK + 1].action, None, "{name}: the clip is dropped");
        let readings: usize = shown
            .iter()
            .map(|tick| {
                tick.feedback
                    .iter()
                    .filter(|fb| matches!(fb, Feedback::MagazineCheck(_)))
                    .count()
            })
            .sum();
        assert_eq!(readings, 1, "{name}: the level is not reported again");
    }
}
