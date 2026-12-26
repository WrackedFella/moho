use super::test_fixtures::{held_models, held_with_body, model_from, moved, node};
use super::*;
use crate::assets_root;

const REMOVE_CLIP: &str = "rifle_mag_out";
const SEAT_CLIP: &str = "rifle_mag_in";
const CHARGE_CLIP: &str = "rifle_charge";
/// Ticks the test stages take: fine enough that a tick is under a tenth of a percent of a clip.
const STAGE_TICKS: u32 = 1000;
/// How far, in metres, a placement may differ and still be the same place.
const SAME_PLACE: f32 = 5e-3;

/// The body in `clip` at `fraction` of it, standing somewhere and turned, so a placement that
/// ignores the root is caught.
fn clip_pose(held: &HeldModels, clip: &str, fraction: f32) -> FramePose {
    let index = held
        .body
        .clip(clip)
        .unwrap_or_else(|| panic!("the body has the clip {clip}"));
    let time = held.body.clips()[index].duration() * fraction;
    let root =
        Affine3A::from_rotation_translation(Quat::from_rotation_y(0.6), Vec3::new(2.0, 0.1, -1.0));
    FramePose::standing(root, &held.body.pose(index, time))
}

fn rifle_root(held: &HeldModels, pose: &FramePose) -> Affine3A {
    rifle_transform(&held.body, pose, &held.rifle).expect("the rifle has grip_r")
}

fn off_hand(held: &HeldModels, pose: &FramePose) -> Affine3A {
    pose.world(node(&held.body, "hand_l"))
}

/// Where the rifle's well holds the magazine in `pose`.
fn well(held: &HeldModels, pose: &FramePose) -> Affine3A {
    magazine_transform(rifle_root(held, pose), &held.rifle, &held.magazine)
        .expect("both points exist")
}

/// The fraction of a stage that `elapsed` ticks of it are.
fn fraction(elapsed: u32) -> f32 {
    elapsed as f32 / STAGE_TICKS as f32
}

fn view(stage: Stage, elapsed: u32) -> Option<ReloadView> {
    Some(ReloadView {
        stage,
        elapsed,
        ticks: STAGE_TICKS,
    })
}

/// The tick of the remove stage the grab mark falls on.
fn grab_elapsed() -> u32 {
    let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
    (mark * STAGE_TICKS as f32).round() as u32
}

/// What `magazine_place` answers for `pose` in `reload`, the rifle holding a magazine or not.
fn placed(
    held: &HeldModels,
    pose: &FramePose,
    reload: Option<ReloadView>,
    rifle_holds_magazine: bool,
) -> Option<Affine3A> {
    let grab = GrabOffset::load(held).expect("the models have their points");
    magazine_place(
        held,
        &grab,
        pose,
        reload,
        rifle_holds_magazine,
        rifle_root(held, pose),
    )
    .expect("the models have their points")
}

/// Where a magazine the off hand took at the grab mark is drawn in `pose`: the hand's
/// transform times the hand-to-well offset the remove clip had at its mark.
fn in_the_hand(held: &HeldModels, pose: &FramePose) -> Affine3A {
    let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
    let at_mark = clip_pose(held, REMOVE_CLIP, mark);
    let offset = off_hand(held, &at_mark).inverse() * well(held, &at_mark);
    off_hand(held, pose) * offset
}

/// `pose` with the node `name` moved 0.3 m up, 0.2 m back and 0.1 m aside in the body's frame,
/// the nodes below it following: the shipped clips are placeholders that hold the hands still,
/// so a test that needs the hand or the rifle to move moves it itself.
fn with_moved(held: &HeldModels, pose: &FramePose, name: &str) -> FramePose {
    let target = node(&held.body, name);
    let shift = Affine3A::from_translation(Vec3::new(0.1, 0.3, -0.2));
    let nodes = pose
        .nodes()
        .iter()
        .enumerate()
        .map(|(index, node)| {
            if is_under(&held.body, index, target) {
                shift * *node
            } else {
                *node
            }
        })
        .collect();
    FramePose::from_nodes(pose.root(), nodes)
}

fn hand_away(held: &HeldModels, pose: &FramePose) -> FramePose {
    with_moved(held, pose, "hand_l")
}

fn rifle_away(held: &HeldModels, pose: &FramePose) -> FramePose {
    with_moved(held, pose, "hand_r")
}

#[track_caller]
fn assert_same_place(place: Option<Affine3A>, expected: Affine3A, what: &str) {
    let place = place.unwrap_or_else(|| panic!("{what}: no magazine is drawn"));
    assert!(
        place.abs_diff_eq(expected, SAME_PLACE),
        "{what}: drawn at {place:?}, expected {expected:?}"
    );
}

#[test]
fn at_the_grab_mark_the_magazine_in_hand_sits_where_the_well_held_it() {
    let held = held_models();
    let at_mark = grab_elapsed();
    let before = at_mark / 2;
    let after = (at_mark + STAGE_TICKS) / 2;

    let seen_before = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(before)));
    let seen_at = clip_pose(&held, REMOVE_CLIP, fraction(at_mark));
    let seen_after = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(after)));

    assert_same_place(
        placed(&held, &seen_before, view(Stage::Remove, before), true),
        well(&held, &seen_before),
        "before the grab the magazine stays in the well",
    );
    assert_same_place(
        placed(&held, &seen_at, view(Stage::Remove, at_mark), true),
        well(&held, &seen_at),
        "at the grab mark it has not jumped",
    );
    assert_same_place(
        placed(&held, &seen_after, view(Stage::Remove, after), true),
        in_the_hand(&held, &seen_after),
        "after the grab it follows the hand",
    );
    assert!(
        moved(in_the_hand(&held, &seen_after), well(&held, &seen_after)),
        "the hand is away from the well, so the two places differ"
    );
}

#[test]
fn after_the_remove_stage_no_magazine_is_in_the_hand() {
    let held = held_models();
    let last_tick = STAGE_TICKS - 1;

    let last = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(last_tick)));
    let ended = clip_pose(&held, REMOVE_CLIP, 1.0);

    assert_same_place(
        placed(&held, &last, view(Stage::Remove, last_tick), true),
        in_the_hand(&held, &last),
        "until the clip's end the old magazine is in the hand",
    );
    assert_eq!(
        placed(&held, &ended, view(Stage::Remove, STAGE_TICKS), false),
        None,
        "at the clip's end the old magazine is put away"
    );
}

#[test]
fn from_the_seat_tick_the_magazine_follows_the_rifle() {
    let held = held_models();
    let starting = hand_away(&held, &clip_pose(&held, SEAT_CLIP, 0.0));
    let seating = hand_away(&held, &clip_pose(&held, CHARGE_CLIP, 0.0));
    let later = rifle_away(&held, &seating);

    assert_same_place(
        placed(&held, &starting, view(Stage::Seat, 0), false),
        in_the_hand(&held, &starting),
        "the new magazine is in the hand from the seat stage's start",
    );
    assert_same_place(
        placed(&held, &seating, view(Stage::Charge, 0), true),
        well(&held, &seating),
        "on the tick the seat ends, a charge following",
    );
    assert_same_place(
        placed(&held, &later, None, true),
        well(&held, &later),
        "after the reload, the rifle moving on",
    );
    assert!(
        moved(well(&held, &seating), well(&held, &later)),
        "the rifle moved between the two"
    );
}

#[test]
fn a_rifle_with_no_magazine_and_no_seat_draws_no_magazine() {
    let held = held_models();
    let pose = clip_pose(&held, REMOVE_CLIP, 1.0);

    let interrupted = placed(&held, &pose, None, false);

    assert_eq!(interrupted, None);
}

#[test]
fn during_the_charge_the_magazine_sits_in_the_well() {
    let held = held_models();

    for elapsed in [0, STAGE_TICKS / 2, STAGE_TICKS - 1] {
        let pose = hand_away(&held, &clip_pose(&held, CHARGE_CLIP, fraction(elapsed)));

        assert_same_place(
            placed(&held, &pose, view(Stage::Charge, elapsed), true),
            well(&held, &pose),
            &format!("charge tick {elapsed}"),
        );
        assert!(
            moved(well(&held, &pose), in_the_hand(&held, &pose)),
            "the hand is away from the well, so the two places differ"
        );
    }
}

#[test]
fn the_shipped_seat_ends_where_the_remove_took_the_magazine() {
    let held = held_models();
    let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
    let taken = clip_pose(&held, REMOVE_CLIP, mark);
    let seated = clip_pose(&held, SEAT_CLIP, 1.0);

    let offset_taken = (off_hand(&held, &taken).inverse() * well(&held, &taken)).translation;
    let offset_seated = (off_hand(&held, &seated).inverse() * well(&held, &seated)).translation;

    let apart = offset_taken.distance(offset_seated);
    assert!(
        apart <= 0.01,
        "the hand's offset to the well is {offset_taken:?} at the grab and {offset_seated:?} \
         at the seat's end: {apart} m apart"
    );
}

#[test]
fn the_magazine_leaves_the_well_for_the_hand_on_exactly_the_grab_tick() {
    let held = held_models();
    let ticks = 10;
    let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
    let grab_tick = (mark * ticks as f32).round() as u32;
    let before = hand_away(
        &held,
        &clip_pose(&held, REMOVE_CLIP, (grab_tick as f32 - 1.0) / ticks as f32),
    );
    let at = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, mark));
    let remove = |elapsed| {
        Some(ReloadView {
            stage: Stage::Remove,
            elapsed,
            ticks,
        })
    };

    let one_tick_early = placed(&held, &before, remove(grab_tick - 1), true);
    let on_the_tick = placed(&held, &at, remove(grab_tick), true);

    assert_same_place(
        one_tick_early,
        well(&held, &before),
        "one tick before the mark",
    );
    assert_same_place(on_the_tick, in_the_hand(&held, &at), "on the mark's tick");
    assert!(
        moved(well(&held, &at), in_the_hand(&held, &at)),
        "the hand is away from the well, so the two places differ"
    );
}

/// The placeholder body whose `rifle_mag_out` is one rotation channel of `rifle_walk` turned
/// onto the left upper arm, its keys rewritten to a steady 2.4 rad swing about X: the left hand moves
/// while the rifle stays, so the hand's offset to the well changes over the clip.
fn body_whose_remove_clip_moves_the_hands() -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let upper_arm = gltf.node("upperarm_l");
    let animations = gltf.json["animations"].as_array_mut().expect("animations");
    let mut walk = animations
        .iter()
        .find(|clip| clip["name"] == "rifle_walk")
        .expect("the body walks with the rifle")
        .clone();
    walk["name"] = serde_json::json!(REMOVE_CLIP);
    let channels = walk["channels"].as_array_mut().expect("channels");
    channels.retain(|channel| channel["target"]["path"] == "rotation");
    channels.truncate(1);
    channels[0]["target"]["node"] = serde_json::json!(upper_arm);
    let sampler = channels[0]["sampler"].as_u64().expect("sampler") as usize;
    let output = walk["samplers"][sampler]["output"]
        .as_u64()
        .expect("output") as usize;
    let at = animations
        .iter()
        .position(|clip| clip["name"] == REMOVE_CLIP)
        .expect("the body has rifle_mag_out");
    animations[at] = walk;
    let accessor = &gltf.json["accessors"][output];
    let count = accessor["count"].as_u64().expect("count") as usize;
    let view = &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    // The swing spans 2.4 rad over the clip whatever its key count, so no sample lands on a
    // whole turn back at the start.
    for key in 0..count {
        let half = key as f32 / (count - 1) as f32 * 2.4 / 2.0;
        let quat = [half.sin(), 0.0, 0.0, half.cos()];
        for (part, value) in quat.iter().enumerate() {
            let at = start + (key * 4 + part) * 4;
            gltf.bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    model_from(&gltf.pack(), "body.glb")
}

#[test]
fn the_grab_offset_is_taken_at_the_grab_mark_of_the_remove_clip() {
    let held = held_with_body(body_whose_remove_clip_moves_the_hands());
    let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
    let offset_in = |fraction: f32| {
        let pose = clip_pose(&held, REMOVE_CLIP, fraction);
        off_hand(&held, &pose).inverse() * well(&held, &pose)
    };
    let (start, taken, end) = (offset_in(0.0), offset_in(mark), offset_in(1.0));

    let loaded = GrabOffset::load(&held).expect("the models have their points");

    assert!(
        start.translation.distance(taken.translation) > 0.02
            && end.translation.distance(taken.translation) > 0.02,
        "the test clip must move the hand relative to the well: {start:?} {taken:?} {end:?}"
    );
    assert!(
        loaded.0.abs_diff_eq(taken, 1e-3),
        "loaded {:?}, the mark's offset is {taken:?}",
        loaded.0
    );
}

const CHECK_CLIP: &str = "rifle_check";

/// The placeholder body whose `clip` is one rotation channel of `rifle_walk` turned onto the
/// left upper arm, as [`body_whose_remove_clip_moves_the_hands`] does for the remove clip:
/// the left hand moves while the rifle stays.
fn body_whose_clip_moves_the_hands(clip: &str) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let upper_arm = gltf.node("upperarm_l");
    let animations = gltf.json["animations"].as_array_mut().expect("animations");
    let mut walk = animations
        .iter()
        .find(|candidate| candidate["name"] == "rifle_walk")
        .expect("the body walks with the rifle")
        .clone();
    walk["name"] = serde_json::json!(clip);
    let channels = walk["channels"].as_array_mut().expect("channels");
    channels.retain(|channel| channel["target"]["path"] == "rotation");
    channels.truncate(1);
    channels[0]["target"]["node"] = serde_json::json!(upper_arm);
    let sampler = channels[0]["sampler"].as_u64().expect("sampler") as usize;
    let output = walk["samplers"][sampler]["output"]
        .as_u64()
        .expect("output") as usize;
    let at = animations
        .iter()
        .position(|candidate| candidate["name"] == clip)
        .expect("the body has the clip");
    animations[at] = walk;
    let accessor = &gltf.json["accessors"][output];
    let count = accessor["count"].as_u64().expect("count") as usize;
    let view = &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    // The swing spans 2.4 rad over the clip whatever its key count, so no sample lands on a
    // whole turn back at the start.
    for key in 0..count {
        let half = key as f32 / (count - 1) as f32 * 2.4 / 2.0;
        let quat = [half.sin(), 0.0, 0.0, half.cos()];
        for (part, value) in quat.iter().enumerate() {
            let at = start + (key * 4 + part) * 4;
            gltf.bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    model_from(&gltf.pack(), "body.glb")
}

/// The hand-to-well offset `clip` has at `fraction` of it.
fn hand_to_well(held: &HeldModels, clip: &str, fraction: f32) -> Affine3A {
    let pose = clip_pose(held, clip, fraction);
    off_hand(held, &pose).inverse() * well(held, &pose)
}

#[test]
fn between_draw_and_reseat_the_check_holds_the_magazine_in_the_off_hand() {
    let held = held_with_body(body_whose_clip_moves_the_hands(CHECK_CLIP));
    let marks = check_marks();
    assert!(
        0.0 < marks.draw && marks.draw < marks.reseat && marks.reseat < 1.0,
        "the magazine is drawn, then reseated, inside the clip: {marks:?}"
    );
    let draw_tick = (marks.draw * STAGE_TICKS as f32).round() as u32;
    let reseat_tick = (marks.reseat * STAGE_TICKS as f32).round() as u32;
    let grab = GrabOffset::load_check(&held).expect("the models have their points");
    let drawn_offset = hand_to_well(&held, CHECK_CLIP, marks.draw);
    assert!(
        grab.0.abs_diff_eq(drawn_offset, 1e-3),
        "the check's grab offset is the clip's at its draw mark: {:?} vs {drawn_offset:?}",
        grab.0
    );
    let seen = |elapsed: u32| {
        let pose = hand_away(&held, &clip_pose(&held, CHECK_CLIP, fraction(elapsed)));
        let view = CheckView {
            elapsed,
            ticks: STAGE_TICKS,
        };
        let place = check_magazine_place(
            &held,
            &grab,
            &pose,
            Some(view),
            true,
            rifle_root(&held, &pose),
        )
        .expect("the models have their points");
        (pose, place)
    };
    let in_the_off_hand = |pose: &FramePose| off_hand(&held, pose) * drawn_offset;
    let middle = (draw_tick + reseat_tick) / 2;

    let (start_pose, at_start) = seen(0);
    let (before_pose, before) = seen(draw_tick / 2);
    let (early_pose, early) = seen(draw_tick + (middle - draw_tick) / 2);
    let (middle_pose, midway) = seen(middle);
    let (late_pose, late) = seen(middle + (reseat_tick - middle) / 2);
    let (after_pose, after) = seen((reseat_tick + STAGE_TICKS) / 2);
    let (end_pose, at_end) = seen(STAGE_TICKS);

    assert_same_place(
        at_start,
        well(&held, &start_pose),
        "at the start the magazine is in the well",
    );
    assert_same_place(
        before,
        well(&held, &before_pose),
        "before the draw the magazine is in the well",
    );
    assert_same_place(
        early,
        in_the_off_hand(&early_pose),
        "after the draw it is in the off hand",
    );
    assert_same_place(
        midway,
        in_the_off_hand(&middle_pose),
        "between draw and reseat it follows the off hand",
    );
    assert_same_place(
        late,
        in_the_off_hand(&late_pose),
        "before the reseat it is still in the off hand",
    );
    assert_same_place(
        after,
        well(&held, &after_pose),
        "after the reseat it is back in the well",
    );
    assert_same_place(
        at_end,
        well(&held, &end_pose),
        "after the check, in the well",
    );
    assert!(
        moved(in_the_off_hand(&middle_pose), well(&held, &middle_pose)),
        "the hand is away from the well, so the two places differ"
    );
}

#[test]
fn the_magazine_leaves_the_well_on_exactly_the_draw_tick_and_returns_on_exactly_the_reseat_tick() {
    let held = held_with_body(body_whose_clip_moves_the_hands(CHECK_CLIP));
    let marks = check_marks();
    let draw_tick = (marks.draw * STAGE_TICKS as f32).round() as u32;
    let reseat_tick = (marks.reseat * STAGE_TICKS as f32).round() as u32;
    let grab = GrabOffset::load_check(&held).expect("the models have their points");
    let seen = |elapsed: u32| {
        let pose = hand_away(&held, &clip_pose(&held, CHECK_CLIP, fraction(elapsed)));
        let view = CheckView {
            elapsed,
            ticks: STAGE_TICKS,
        };
        let place = check_magazine_place(
            &held,
            &grab,
            &pose,
            Some(view),
            true,
            rifle_root(&held, &pose),
        )
        .expect("the models have their points");
        (pose, place)
    };
    let in_the_hand = |pose: &FramePose| off_hand(&held, pose) * grab.0;

    let (early_pose, one_early) = seen(draw_tick - 1);
    let (draw_pose, on_draw) = seen(draw_tick);
    let (last_pose, last_in_hand) = seen(reseat_tick - 1);
    let (reseat_pose, on_reseat) = seen(reseat_tick);

    assert_same_place(
        one_early,
        well(&held, &early_pose),
        "one tick before the draw",
    );
    assert_same_place(on_draw, in_the_hand(&draw_pose), "on the draw tick");
    assert_same_place(
        last_in_hand,
        in_the_hand(&last_pose),
        "one tick before the reseat",
    );
    assert_same_place(on_reseat, well(&held, &reseat_pose), "on the reseat tick");
    assert!(
        moved(in_the_hand(&draw_pose), well(&held, &draw_pose))
            && moved(in_the_hand(&reseat_pose), well(&held, &reseat_pose)),
        "the hand is away from the well, so the two places differ"
    );
}

#[test]
fn a_cancelled_check_draws_the_magazine_in_the_well() {
    let held = held_with_body(body_whose_clip_moves_the_hands(CHECK_CLIP));
    let grab = GrabOffset::load_check(&held).expect("the models have their points");
    let pose = hand_away(&held, &clip_pose(&held, CHECK_CLIP, 0.5));

    let place = check_magazine_place(&held, &grab, &pose, None, true, rifle_root(&held, &pose))
        .expect("the models have their points");

    assert_same_place(
        place,
        well(&held, &pose),
        "no check runs, the magazine seats",
    );
}

#[test]
fn the_shipped_check_clip_reseats_where_it_drew_the_magazine() {
    let held = held_models();
    let marks = check_marks();
    assert!(
        0.0 < marks.draw && marks.draw < marks.reseat && marks.reseat < 1.0,
        "the magazine is drawn, then reseated, inside the clip: {marks:?}"
    );

    let drawn = hand_to_well(&held, CHECK_CLIP, marks.draw).translation;
    let reseated = hand_to_well(&held, CHECK_CLIP, marks.reseat).translation;

    let apart = drawn.distance(reseated);
    assert!(
        apart <= 0.01,
        "the hand's offset to the well is {drawn:?} at the draw and {reseated:?} at the \
         reseat: {apart} m apart"
    );
}

#[test]
fn the_marks_are_the_ones_the_art_closes_the_hand_on() {
    let marks = check_marks();

    assert_eq!(grab_mark(REMOVE_CLIP), Some(0.30));
    assert_eq!(marks.draw, 0.20);
    assert_eq!(marks.reseat, 0.80);
}

#[test]
fn a_clip_with_no_mark_has_no_grab_mark() {
    assert_eq!(grab_mark(SEAT_CLIP), None);
    assert_eq!(grab_mark(CHECK_CLIP), None);
}

#[test]
fn the_old_magazine_is_in_the_well_one_tick_before_the_art_marks_the_grab_and_in_the_hand_on_it() {
    let held = held_models();
    let grab_tick = (0.30 * STAGE_TICKS as f32).round() as u32;
    let before = hand_away(
        &held,
        &clip_pose(&held, REMOVE_CLIP, fraction(grab_tick - 1)),
    );
    let at = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(grab_tick)));

    let one_early = placed(&held, &before, view(Stage::Remove, grab_tick - 1), true);
    let on_the_mark = placed(&held, &at, view(Stage::Remove, grab_tick), true);

    assert_same_place(one_early, well(&held, &before), "one tick before 0.30");
    assert_same_place(on_the_mark, in_the_hand(&held, &at), "at 0.30");
}

#[test]
fn the_check_takes_the_magazine_at_a_fifth_of_the_clip_and_returns_it_at_four_fifths() {
    let held = held_with_body(body_whose_clip_moves_the_hands(CHECK_CLIP));
    let grab = GrabOffset::load_check(&held).expect("the models have their points");
    let draw_tick = (0.20 * STAGE_TICKS as f32).round() as u32;
    let reseat_tick = (0.80 * STAGE_TICKS as f32).round() as u32;
    let seen = |elapsed: u32| {
        let pose = hand_away(&held, &clip_pose(&held, CHECK_CLIP, fraction(elapsed)));
        let view = CheckView {
            elapsed,
            ticks: STAGE_TICKS,
        };
        let place = check_magazine_place(
            &held,
            &grab,
            &pose,
            Some(view),
            true,
            rifle_root(&held, &pose),
        )
        .expect("the models have their points");
        (pose, place)
    };

    let (early_pose, one_early) = seen(draw_tick - 1);
    let (draw_pose, on_draw) = seen(draw_tick);
    let (last_pose, last_in_hand) = seen(reseat_tick - 1);
    let (reseat_pose, on_reseat) = seen(reseat_tick);

    assert_same_place(one_early, well(&held, &early_pose), "one tick before 0.20");
    assert_same_place(on_draw, off_hand(&held, &draw_pose) * grab.0, "at 0.20");
    assert_same_place(
        last_in_hand,
        off_hand(&held, &last_pose) * grab.0,
        "one tick before 0.80",
    );
    assert_same_place(on_reseat, well(&held, &reseat_pose), "at 0.80");
}
