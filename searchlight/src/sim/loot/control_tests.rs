use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, run_until_hit, run_until_settled};

#[test]
fn a_control_in_view_and_reach_is_found() {
    let mut sim = control_sim(&[], &[post_behind(), post_at(1.0)]);

    sim.tick(&idle(), DT);

    assert_eq!(sim.control_in_reach(), Some(1));
}

#[test]
fn a_control_out_of_view_is_not_found() {
    let mut sim = control_sim(&[], &[post_at(1.0)]);
    let mut looking_up = control_sim(&[], &[post_at(1.0)]);
    sim.tick(&idle(), DT);
    let in_view = sim.control_in_reach();

    sim.tick(&turning(std::f32::consts::PI, 0.0), DT);
    looking_up.tick(&turning(0.0, 1.0), DT);

    assert_eq!(in_view, Some(0));
    assert_eq!(sim.control_in_reach(), None, "facing away");
    assert_eq!(looking_up.control_in_reach(), None, "looking over it");
}

#[test]
fn a_control_beyond_reach_is_not_found() {
    let mut near = control_sim(&[], &[post_at(1.9)]);
    let mut far = control_sim(&[], &[post_at(2.1)]);

    near.tick(&idle(), DT);
    far.tick(&idle(), DT);

    assert_eq!(near.control_in_reach(), Some(0));
    assert_eq!(far.control_in_reach(), None);
}

#[test]
fn a_control_behind_a_wall_is_not_found() {
    let wall = (Vec3::new(-2.0, 0.0, 0.8), Vec3::new(2.0, 4.0, 0.9));
    let mut open = control_sim(&[], &[post_at(1.2)]);
    let mut walled = control_sim(&[wall], &[post_at(1.2)]);

    open.tick(&idle(), DT);
    walled.tick(&idle(), DT);

    assert_eq!(open.control_in_reach(), Some(0));
    assert_eq!(walled.control_in_reach(), None);
}

#[test]
fn a_body_in_front_of_a_control_blocks_it() {
    let mut open = control_sim(&[], &[post_at(1.6)]);
    let mut blocked = control_sim_with_dummy(&[post_at(1.6)], Vec3::new(0.0, 0.0, 1.0));
    open.tick(&idle(), DT);
    blocked.tick(&idle(), DT);

    assert_eq!(open.control_in_reach(), Some(0));
    assert_eq!(blocked.control_in_reach(), None);
}

#[test]
fn a_dead_player_finds_no_control() {
    let mut sim = control_sim(&[], &[post_at(1.0)]);
    sim.tick(&idle(), DT);
    let alive = sim.control_in_reach();

    sim.kill_player();
    sim.tick(&idle(), DT);

    assert_eq!(alive, Some(0));
    assert_eq!(sim.control_in_reach(), None);
}

#[test]
fn a_shot_at_a_control_damages_nothing() {
    let behind_the_post = Vec3::new(0.0, 0.0, 4.0);
    let mut open = control_sim_with_dummy(&[], behind_the_post);
    let mut shielded = control_sim_with_dummy(&[post_at(1.0)], behind_the_post);
    let health = shielded.dummy_body(0).expect("a dummy stands").health();
    let player_health = shielded.player_body().health();

    let open_feedback = run_until_hit(&mut open, &pull());
    let shielded_feedback = run_until_settled(&mut shielded, &pull());

    let is_hit = |feedback: &Feedback| matches!(feedback, Feedback::Hit { .. });
    assert!(
        open_feedback.iter().any(is_hit),
        "the dummy is shootable without the post: {open_feedback:?}"
    );
    assert!(shielded_feedback.contains(&Feedback::Fired));
    assert!(
        !shielded_feedback.iter().any(is_hit),
        "{shielded_feedback:?}"
    );
    assert_eq!(
        shielded.dummy_body(0).expect("a dummy stands").health(),
        health
    );
    assert_eq!(shielded.player_body().health(), player_health);
    assert_eq!(shielded.kills(), 0);
}
