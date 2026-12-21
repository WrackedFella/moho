use super::test_fixtures::{animator, held, load, node};
use super::*;
use crate::TICK_HZ;

#[test]
fn clip_names_are_the_art_contract() {
    assert_eq!(clip_name(HeldClip::Idle), "rifle_idle");
    assert_eq!(clip_name(HeldClip::Walk), "rifle_walk");
    assert_eq!(clip_name(HeldClip::JogSlow), "rifle_jog_slow");
    assert_eq!(clip_name(HeldClip::Jog), "rifle_jog");
    assert_eq!(clip_name(HeldClip::Run), "rifle_run");
}

/// How far the planted foot may move over the floor during one stance, in metres.
const SLIDE_TOLERANCE: f32 = 0.08;

/// A foot is planted while it is this near the lowest the lower foot reaches, in metres.
const CONTACT_HEIGHT: f32 = 0.03;

/// What `play_for_speed` did for a body that moved forward at a steady speed.
struct Walked {
    /// The clip the base played at the end.
    clip: String,
    /// The rate it played at at the end.
    rate: f32,
    /// How far the planted foot moved over the floor in each whole stance, in metres.
    slides: Vec<f32>,
    /// How far either foot moved in the body's own frame over the run, along its length.
    foot_travel: f32,
}

/// Plays `model` as the sim does, at `speed` m/s forward for six seconds, and measures every
/// whole stance of the lower foot (the first and last, cut by the run's ends, are left out): the
/// foot's travel in the body's frame plus how far the body moved over the same time.
fn walk_at(model: &Model, speed: f32) -> Walked {
    let gaits = crate::body::gaits(model).expect("the body's strides are measured");
    let feet = [node(model, "foot_l"), node(model, "foot_r")];
    let dt = 1.0 / TICK_HZ as f32;
    let mut animator = animator(model);
    let mut lower = Vec::new();
    let mut travel = [(f32::MAX, f32::MIN); 2];
    for tick in 0..360 {
        animator.advance(model, dt);
        play_for_speed(model, &mut animator, speed, &gaits, &held());
        if tick < 60 {
            continue;
        }
        let pose = animator.pose(model);
        let spots = feet.map(|foot| pose.nodes()[foot].translation);
        for (range, spot) in travel.iter_mut().zip(spots) {
            *range = (range.0.min(spot.z), range.1.max(spot.z));
        }
        let foot = usize::from(spots[1].y < spots[0].y);
        lower.push((foot, spots[foot].y, spots[foot].z, tick as f32 * dt));
    }
    let floor = lower.iter().map(|step| step.1).fold(f32::MAX, f32::min);
    let mut stances: Vec<Vec<(usize, f32, f32, f32)>> = Vec::new();
    let mut previous = None;
    for &step in &lower {
        let planted = step.1 <= floor + CONTACT_HEIGHT;
        if planted && previous == Some(step.0) {
            stances.last_mut().expect("a stance began").push(step);
        } else if planted {
            stances.push(vec![step]);
        }
        previous = planted.then_some(step.0);
    }
    let whole = stances.len().saturating_sub(2);
    let slides = stances
        .iter()
        .skip(1)
        .take(whole)
        .filter(|stance| stance.len() >= 3)
        .map(|stance| {
            let (first, last) = (stance[0], stance[stance.len() - 1]);
            ((last.2 - first.2) + speed * (last.3 - first.3)).abs()
        })
        .collect();
    let clip = model.clips()[animator.base().clip()]
        .name()
        .expect("the clip is named")
        .to_owned();
    Walked {
        clip,
        rate: animator.base().speed(),
        slides,
        foot_travel: travel
            .iter()
            .map(|range| range.1 - range.0)
            .fold(0.0, f32::max),
    }
}

fn assert_planted_foot_holds(walked: &Walked, speed: f32) {
    assert!(
        walked.slides.len() >= 2,
        "{speed} m/s: the {} clip planted a foot for {} whole stances, no sliding check",
        walked.clip,
        walked.slides.len()
    );
    for slide in &walked.slides {
        assert!(
            *slide < SLIDE_TOLERANCE,
            "{speed} m/s, {} at rate {}: the planted foot slid {slide} m (limit {SLIDE_TOLERANCE}), stances {:?}",
            walked.clip,
            walked.rate,
            walked.slides
        );
    }
}

#[test]
fn the_mannequins_planted_foot_slides_under_tolerance_at_each_example_speed() {
    let model = load(PLAYER_BODY);
    let rows = [
        (1.9, "rifle_walk"),
        (3.0, "rifle_jog_slow"),
        (crate::tuning::SHIPPED_JOG_SPEED, "rifle_jog"),
        (crate::tuning::SHIPPED_SPRINT_SPEED, "rifle_run"),
    ];

    for (speed, clip) in rows {
        let walked = walk_at(&model, speed);

        assert_eq!(walked.clip, clip, "{speed} m/s");
        assert_planted_foot_holds(&walked, speed);
    }
}

#[test]
fn planted_foot_slide_stays_under_tolerance_from_a_stop_to_a_sprint() {
    let model = load(PLAYER_BODY);
    let still = walk_at(&model, 0.0);
    assert_eq!(still.clip, "rifle_idle");
    assert!(still.foot_travel < 0.01, "{}", still.foot_travel);

    // Below 1.2 m/s the walk clip would play slower than its stretch allows: the ramp from a
    // stop, which the check leaves out.
    for step in 0..=27 {
        let speed = 1.25 + 0.25 * step as f32;

        let walked = walk_at(&model, speed);

        assert_planted_foot_holds(&walked, speed);
    }
}

#[test]
fn each_gait_clip_plays_at_the_rate_that_matches_its_stride_to_the_speed() {
    let model = load(PLAYER_BODY);
    let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
    let rows = [
        (1.9, HeldClip::Walk),
        (3.0, HeldClip::JogSlow),
        (6.0, HeldClip::Jog),
        (8.0, HeldClip::Run),
    ];

    for (speed, clip) in rows {
        let mut animator = animator(&model);
        animator.advance(&model, 1.0 / TICK_HZ as f32);

        play_for_speed(&model, &mut animator, speed, &gaits, &held());

        let stride = gaits.stride(clip).expect("the clip is measured");
        assert_eq!(
            model.clips()[animator.base().clip()].name(),
            Some(clip_name(clip)),
            "{speed} m/s"
        );
        assert!(
            (animator.base().speed() - speed / stride).abs() < 1e-3,
            "{speed} m/s plays {} at {}, not {}",
            clip_name(clip),
            animator.base().speed(),
            speed / stride
        );
    }
}

#[test]
fn stopping_after_a_sprint_plays_rifle_idle_at_rate_exactly_one() {
    let model = load(PLAYER_BODY);
    let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
    let mut animator = animator(&model);
    animator.advance(&model, 1.0 / TICK_HZ as f32);
    play_for_speed(&model, &mut animator, 9.0, &gaits, &held());
    assert_eq!(
        animator.base().clip(),
        model.clip("rifle_run").expect("run")
    );
    assert!(animator.base().speed() != 1.0, "the sprint rate is not 1");

    animator.advance(&model, 1.0 / TICK_HZ as f32);
    play_for_speed(&model, &mut animator, 0.0, &gaits, &held());

    assert_eq!(
        animator.base().clip(),
        model.clip("rifle_idle").expect("idle")
    );
    assert_eq!(animator.base().speed(), 1.0);
}

#[test]
fn a_speed_wavering_over_the_jog_edge_keeps_the_clip_the_animator_plays() {
    let model = load(PLAYER_BODY);
    let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
    let stride = |clip| gaits.stride(clip).expect("the clip is measured");
    let edge = (stride(HeldClip::JogSlow) * stride(HeldClip::Jog)).sqrt();
    let mut animator = animator(&model);
    let name_of = |animator: &Animator| {
        model.clips()[animator.base().clip()]
            .name()
            .map(str::to_owned)
    };
    play_for_speed(&model, &mut animator, edge - 0.5, &gaits, &held());
    assert_eq!(name_of(&animator).as_deref(), Some("rifle_jog_slow"));

    animator.advance(&model, 0.1);
    play_for_speed(&model, &mut animator, edge + 0.17, &gaits, &held());
    assert_eq!(name_of(&animator).as_deref(), Some("rifle_jog"));
    animator.advance(&model, 0.1);
    let at = animator.base().time();

    play_for_speed(&model, &mut animator, edge - 0.05, &gaits, &held());

    assert_eq!(name_of(&animator).as_deref(), Some("rifle_jog"));
    assert_eq!(animator.base().time(), at, "the clip is not restarted");
    let wanted = (edge - 0.05) / stride(HeldClip::Jog);
    assert!(
        (animator.base().speed() - wanted).abs() < 1e-3,
        "plays at {}, not {wanted}",
        animator.base().speed()
    );
}

#[test]
fn a_speed_change_inside_a_band_keeps_the_clip_playing_and_changes_only_its_rate() {
    let model = load(PLAYER_BODY);
    let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
    let mut animator = animator(&model);
    play_for_speed(&model, &mut animator, 6.0, &gaits, &held());
    animator.advance(&model, 0.3);
    let at = animator.base().time();

    play_for_speed(&model, &mut animator, 6.3, &gaits, &held());

    assert_eq!(animator.base().time(), at, "the same clip is not restarted");
    let stride = gaits.stride(HeldClip::Jog).expect("the jog is measured");
    assert!(
        (animator.base().speed() - 6.3 / stride).abs() < 1e-3,
        "{}",
        animator.base().speed()
    );
}
