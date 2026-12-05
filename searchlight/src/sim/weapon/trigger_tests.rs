use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{
    DT, flat_floor, foreign_mag, mag, rifle_from, run_until_hit, run_until_settled, test_config,
};

#[test]
fn trigger_pulls_spend_rounds_and_report_dry() {
    let mut sim = arena_sim(rifle_with(3), vec![]);
    let spaced = [pull(), idle(), idle()];
    let script: Vec<SearchlightCommand> = spaced.iter().cycle().take(10).copied().collect();

    let ticks = run(&mut sim, &script);

    let flat: Vec<Feedback> = ticks.into_iter().flatten().collect();
    assert_eq!(
        &flat[..4],
        [
            Feedback::Fired,
            Feedback::Fired,
            Feedback::Fired,
            Feedback::Dry
        ]
    );
    assert_eq!(flat.len(), 4);
    assert!(!sim.rifle().is_chambered());
    assert_eq!(sim.rifle().magazine().rounds(), 0);
}

#[test]
fn a_dry_pull_does_not_delay_the_next_one() {
    let mut sim = arena_sim(rifle_with(0), vec![]);

    let ticks = run(&mut sim, &[pull(), pull()]);

    assert_eq!(ticks, [vec![Feedback::Dry], vec![Feedback::Dry]]);
}

#[test]
fn the_cooldown_blocks_a_pull_until_its_ticks_pass() {
    let mut sim = arena_sim(rifle_with(30), vec![]);

    let ticks = run(&mut sim, &[pull(), pull(), pull(), pull(), pull()]);

    assert_eq!(fired_on(&ticks), [0, 3]);
    assert_eq!(sim.rifle().magazine().rounds(), 27);
}

#[test]
fn a_blocked_pull_is_neither_fired_nor_dry() {
    let mut sim = arena_sim(rifle_with(30), vec![]);

    let ticks = run(&mut sim, &[pull(), pull()]);

    assert_eq!(ticks[1], []);
}

#[test]
fn checking_the_magazine_reports_its_level() {
    let mut rifle = rifle_from(mag(30, 1));
    rifle.reload(mag(30, 30)).expect("the test magazine fits");
    let mut sim = arena_sim(rifle, vec![]);

    let full = run(&mut sim, &[check()]);
    let after_shot = run(&mut sim, &[pull(), idle(), idle(), check()]);

    assert_eq!(
        full,
        [vec![Feedback::MagazineCheck(MagazineReading::of(
            Some(&mag(30, 30)),
            true
        ))]]
    );
    assert_eq!(
        after_shot.last().expect("four ticks ran"),
        &[Feedback::MagazineCheck(MagazineReading::of(
            Some(&mag(30, 29)),
            true
        ))]
    );
}

#[test]
fn checking_an_empty_magazine_reports_empty_without_spending_anything() {
    let mut sim = arena_sim(rifle_with(1), vec![]);

    let ticks = run(&mut sim, &[check()]);

    assert_eq!(
        ticks,
        [vec![Feedback::MagazineCheck(MagazineReading::of(
            Some(&mag(30, 0)),
            true
        ))]]
    );
    assert!(sim.rifle().is_chambered());
}

#[test]
fn checking_a_magazine_fired_dry_reports_an_empty_chamber() {
    let mut sim = arena_sim(rifle_with(1), vec![]);

    let ticks = run(&mut sim, &[pull(), idle(), check()]);

    assert!(!sim.rifle().is_chambered());
    assert_eq!(
        ticks.last().expect("three ticks ran"),
        &[Feedback::MagazineCheck(MagazineReading::of(
            Some(&mag(30, 0)),
            false
        ))]
    );
}

fn charging_sim(
    rifle: Firearm,
    spares: Vec<Magazine>,
    reload_ticks: u32,
    charge_ticks: u32,
) -> SearchlightSim {
    let mut config = test_config(rifle, spares);
    config.reload_ticks = reload_ticks;
    config.charge_ticks = charge_ticks;
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

fn reload_wait_pull(idles: usize) -> Vec<SearchlightCommand> {
    let mut script = vec![reload()];
    script.extend(std::iter::repeat_n(idle(), idles));
    script.push(pull());
    script
}

#[test]
fn the_rifle_cannot_fire_while_reloading() {
    let cases = [
        (rifle_with(10), 10, 30, mag(30, 9)),
        (rifle_with(0), 14, 29, mag(30, 0)),
    ];
    for (rifle, duration, rounds, ejected) in cases {
        let chambered = rifle.is_chambered();
        let mut sim = charging_sim(rifle, vec![mag(30, 30)], 10, 4);
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(pull(), duration - 1));
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert!(
            fired_on(&ticks).is_empty(),
            "chambered {chambered}: fired during the reload"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "chambered {chambered}: dry feedback during the reload"
        );
        assert_eq!(
            ticks[duration],
            [Feedback::ReloadDone],
            "chambered {chambered}"
        );
        assert_eq!(
            sim.rifle().magazine().rounds(),
            rounds,
            "chambered {chambered}"
        );
        assert_eq!(sim.rig().slots(), [None], "chambered {chambered}");
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(ejected)],
            "chambered {chambered}"
        );
        assert!(sim.rifle().is_chambered());
    }
}

#[test]
fn a_tactical_reload_ends_on_exactly_the_reload_tick() {
    let mut early = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);
    let mut on_time = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);

    let before = run(&mut early, &reload_wait_pull(8));
    let after = run(&mut on_time, &reload_wait_pull(9));

    assert!(fired_on(&before).is_empty());
    assert_eq!(before[8], []);
    assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
    assert_eq!(sim_rounds(&on_time), (true, 29));
}

#[test]
fn an_empty_chamber_reload_ends_after_reload_plus_charge_ticks() {
    let mut early = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);
    let mut on_time = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);

    let before = run(&mut early, &reload_wait_pull(12));
    let after = run(&mut on_time, &reload_wait_pull(13));

    assert!(before.iter().flatten().next().is_none(), "{before:?}");
    assert_eq!(after[..14], vec![vec![]; 14][..]);
    assert_eq!(after[14], [Feedback::ReloadDone, Feedback::Fired]);
    assert_eq!(sim_rounds(&on_time), (true, 28));
}

#[test]
fn a_chambered_round_with_an_empty_magazine_reloads_tactically() {
    let mut early = charging_sim(rifle_with(1), vec![mag(30, 30)], 10, 4);
    let mut on_time = charging_sim(rifle_with(1), vec![mag(30, 30)], 10, 4);
    assert_eq!(sim_rounds(&early), (true, 0));

    let before = run(&mut early, &reload_wait_pull(8));
    let after = run(&mut on_time, &reload_wait_pull(9));

    assert!(fired_on(&before).is_empty());
    assert_eq!(before[8], []);
    assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
}

#[test]
fn an_empty_chamber_pays_the_charge_even_with_an_empty_spare() {
    let mut sim = charging_sim(rifle_with(0), vec![mag(30, 0)], 10, 4);
    let mut script = vec![reload()];
    script.extend([idle(); 14]);

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks[..14], vec![vec![]; 14][..]);
    assert_eq!(ticks[14], [Feedback::ReloadDone]);
    assert_eq!(sim_rounds(&sim), (false, 0));
}

#[test]
fn an_instant_reload_still_charges_on_an_empty_chamber() {
    let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], 0, 4);
    let mut script = vec![reload()];
    script.extend([idle(); 3]);
    script.push(pull());

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks[..4], vec![vec![]; 4][..]);
    assert_eq!(ticks[4], [Feedback::ReloadDone, Feedback::Fired]);
}

#[test]
fn an_overlong_reload_plus_charge_saturates_instead_of_wrapping() {
    let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], u32::MAX, 1);

    let ticks = run(&mut sim, &[reload(), idle(), pull()]);

    assert!(ticks.iter().all(Vec::is_empty), "{ticks:?}");
}

#[test]
fn an_instant_reload_completes_at_once_on_a_chambered_round() {
    let mut sim = charging_sim(rifle_with(10), vec![mag(30, 30)], 0, 4);

    let ticks = run(&mut sim, &[reload()]);

    assert_eq!(ticks, [vec![Feedback::ReloadDone]]);
}

#[test]
fn the_reload_ends_on_exactly_the_configured_tick() {
    let mut early = arena_sim(rifle_with(10), vec![mag(30, 30)]);
    let mut on_time = arena_sim(rifle_with(10), vec![mag(30, 30)]);
    let wait = |ticks| {
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(idle(), ticks));
        script.push(pull());
        script
    };

    let before = run(&mut early, &wait(8));
    let after = run(&mut on_time, &wait(9));

    assert!(fired_on(&before).is_empty());
    assert_eq!(before[8], []);
    assert_eq!(fired_on(&after), [10]);
    assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
}

#[test]
fn reloading_with_an_empty_rig_starts_no_reload() {
    let cases = [
        (rifle_with(10), Feedback::Fired, (true, 8)),
        (rifle_with(0), Feedback::Dry, (false, 0)),
    ];
    for (rifle, pulled, rounds) in cases {
        for free_slots in [0, 3] {
            let chambered = rifle.is_chambered();
            let mut config = test_config(rifle.clone(), vec![]);
            config.reload_ticks = 10;
            config.charge_ticks = 4;
            config.loadout = Loadout::new(rifle.clone(), empty_rig(free_slots));
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
            let mut script = vec![reload(), pull()];
            script.extend([idle(); 14]);

            let ticks = run(&mut sim, &script);

            let label = format!("chambered {chambered}, {free_slots} free slots");
            assert_eq!(ticks[0], [], "{label}");
            assert_eq!(ticks[1], std::slice::from_ref(&pulled), "{label}");
            assert!(ticks[2..].iter().all(Vec::is_empty), "{label}: {ticks:?}");
            assert_eq!(sim_rounds(&sim), rounds, "{label}");
            assert_eq!(sim.rig().magazines().count(), 0, "{label}");
        }
    }
}

#[test]
fn a_rig_holding_only_magazines_of_another_well_starts_no_reload() {
    let mut sim = charging_sim(rifle_with(10), vec![foreign_mag(30, 30)], 10, 4);
    let mut script = vec![reload(), pull()];
    script.extend([idle(); 14]);

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks[0], []);
    assert_eq!(ticks[1], [Feedback::Fired]);
    assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(sim_rounds(&sim), (true, 8));
    assert_eq!(sim.rig().slots(), [Some(foreign_mag(30, 30))]);
}

#[test]
fn a_finished_reload_puts_the_empty_magazine_in_the_inventory() {
    let mut sim = arena_sim(rifle_with(1), vec![mag(30, 30)]);

    let mid = run(&mut sim, &[reload(), idle(), idle(), idle(), idle()]);
    let held_mid_reload = (sim.rifle().magazine().clone(), sim.rig().slots().to_vec());
    let rest = run(&mut sim, &[idle(); 6]);

    assert!(mid.iter().all(Vec::is_empty), "{mid:?}");
    assert_eq!(held_mid_reload.0, mag(30, 0));
    assert_eq!(held_mid_reload.1, [Some(mag(30, 30))]);
    assert!(rest[..5].iter().all(Vec::is_empty), "{rest:?}");
    assert_eq!(rest[5], [Feedback::ReloadDone]);
    assert_eq!(sim.rifle().magazine(), &mag(30, 30));
    assert_eq!(sim.rig().slots(), [None]);
    assert_eq!(
        sim.loadout().inventory(),
        [Item::Magazine(mag(30, 0))],
        "the empty magazine went to the inventory, not back to its slot"
    );
}

#[test]
fn a_shot_at_a_dummy_part_damages_that_part_and_reports_it() {
    let parts = [
        (BodyPart::Head, Some((100 - 30, 50 - 30, 60, 60))),
        (BodyPart::Torso, Some((100 - 30, 50, 60, 60))),
        (BodyPart::LeftLeg, Some((100 - 30, 50, 60, 60 - 30))),
    ];
    for (part, expected) in parts {
        let tag = SurfaceTag::Part { target: 0, part };
        let volume = dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == tag.into())
            .expect("a volume per part");
        let mut config = test_config(rifle_with(5), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, volume.offset.y);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::new(volume.offset.x, 0.0, 0.0),
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );

        let feedback = run_until_hit(&mut sim, &pull());

        let hit = feedback
            .iter()
            .find_map(|fb| match fb {
                Feedback::Hit {
                    target,
                    part,
                    report,
                    ..
                } => Some((*target, *part, *report)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{part:?}: no hit in {feedback:?}"));
        assert_eq!((hit.0, hit.1), (0, part));
        assert_eq!((hit.2.part, hit.2.damage), (part, 30));
        let body = sim.dummy_body(0).expect("dummy 0 exists");
        let (health, head, left_arm, left_leg) = (
            body.health(),
            body.status(BodyPart::Head),
            body.status(BodyPart::LeftArm),
            body.status(BodyPart::LeftLeg),
        );
        let (eh, ehead, earm, eleg) = expected.expect("listed");
        assert_eq!(health, eh, "{part:?}");
        assert_eq!(head, Some(ehead), "{part:?}");
        assert_eq!(left_arm, Some(earm), "{part:?}");
        assert_eq!(left_leg, Some(eleg), "{part:?}");
        assert_eq!(body.status(BodyPart::Torso), None);
        assert!(feedback.contains(&Feedback::Fired));
    }
}

#[test]
fn a_shot_over_a_dummy_reports_fired_and_no_hit() {
    let torso = SurfaceTag::Part {
        target: 0,
        part: BodyPart::Torso,
    };
    let volume = dummy_hit_volumes(0)
        .into_iter()
        .find(|v| v.tag == torso.into())
        .expect("a torso volume");
    let mut config = test_config(rifle_with(5), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, volume.offset.y + 5.0);
    let mut sim = SearchlightSim::new(
        flat_floor(),
        Vec3::new(volume.offset.x, 0.0, 0.0),
        &[Vec3::new(0.0, 0.0, 8.0)],
        config,
    );

    let feedback = run_until_settled(&mut sim, &pull());

    assert_eq!(feedback, [Feedback::Fired]);
    assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 100);
}

#[test]
fn an_unknown_dummy_has_no_body() {
    let sim = arena_sim(rifle_with(5), vec![]);

    assert!(sim.dummy_body(0).is_none());
}

#[test]
fn drained_feedback_is_not_reported_again() {
    let mut sim = arena_sim(rifle_with(5), vec![]);
    sim.tick(&pull(), DT);

    let pending = sim.pending_feedback().to_vec();
    let drained = sim.drain_feedback();

    assert_eq!(pending, [Feedback::Fired]);
    assert_eq!(drained, pending);
    assert!(sim.pending_feedback().is_empty());
}
