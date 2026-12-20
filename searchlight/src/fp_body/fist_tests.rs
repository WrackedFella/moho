use std::num::NonZeroU32;

use moho_core::content::ContentRoots;

use super::test_fixtures::{
    busy, drawn, held, held_models, lean_tuning, load, model_from, moved, node,
};
use super::*;
use crate::{assets_root, content_root};

/// Seconds a tick lasts.
const DT: f32 = 1.0 / 60.0;
/// How far a transform may differ and still be the same one.
const SAME: f32 = 1e-4;
/// The ticks a stage's action runs in these tests.
const STAGE_TICKS: u32 = 30;
/// The longest clip these tests walk through: the 2 s idle loop.
const IDLE_TICKS: u32 = 120;

const FILE_HEAD: &str = "[fist]\naxis = [1.0, 0.0, 0.0]\ntrusted = []\n";

/// One finger bone of a body as the mannequin names it: `digit_<finger>_<depth>_<side>`.
struct Finger {
    thumb: bool,
    /// 1 for the joint at the hand, up to 3.
    depth: usize,
}

fn finger_of(name: Option<&str>) -> Option<Finger> {
    let parts: Vec<&str> = name?.split('_').collect();
    let [digit, finger, depth, _side] = parts.as_slice() else {
        return None;
    };
    (*digit == "digit").then(|| Finger {
        thumb: *finger == "thumb",
        depth: depth.parse().expect("a joint depth"),
    })
}

fn shipped_fist() -> Fist {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    Fist::load(&roots).expect("the shipped fist loads")
}

/// The nodes `animator` poses `model` in, with `fist` laid over them.
fn nodes_with(model: &Model, animator: &Animator, drawn: &Drawn, fist: &Fist) -> Vec<Affine3A> {
    frame_pose_with(model, animator, drawn, &held(), &lean_tuning(), fist)
        .nodes()
        .to_vec()
}

/// What `off`, a pose with no fist, becomes under `fist`, worked out from the data alone: every
/// finger joint is its parent's new transform times its rest-local one turned by its depth's curl
/// about the axis; no other node moves. Also the finger nodes.
fn fisted(model: &Model, off: &[Affine3A], fist: &Fist) -> (Vec<Affine3A>, Vec<usize>) {
    let mut nodes = off.to_vec();
    let mut fingers = Vec::new();
    for (index, bone) in model.nodes().iter().enumerate() {
        let Some(finger) = finger_of(bone.name.as_deref()) else {
            continue;
        };
        let parent = bone.parent.expect("a finger hangs from the hand");
        let curls = if finger.thumb {
            fist.thumb_curl
        } else {
            fist.curl
        };
        let turn = Quat::from_axis_angle(fist.axis, curls[finger.depth - 1].to_radians());
        nodes[index] = nodes[parent] * bone.local * Affine3A::from_quat(turn);
        fingers.push(index);
    }
    (nodes, fingers)
}

fn assert_same_nodes(actual: &[Affine3A], expected: &[Affine3A], model: &Model, when: &str) {
    assert_eq!(actual.len(), expected.len(), "{when}");
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            actual.abs_diff_eq(*expected, SAME),
            "{when}: node {index} ({:?}) is {actual:?}, not {expected:?}",
            model.nodes()[index].name
        );
    }
}

fn assert_curled(off: &[Affine3A], with: &[Affine3A], fingers: &[usize], when: &str) {
    assert!(!fingers.is_empty(), "{when}: the body has finger bones");
    for &finger in fingers {
        assert!(
            moved(off[finger], with[finger]),
            "{when}: finger node {finger} was left as the clip poses it"
        );
    }
}

/// The finger nodes of the hand called `hand` (`hand_l` or `hand_r`).
fn fingers_of_hand(model: &Model, hand: &str) -> Vec<usize> {
    let hand = node(model, hand);
    (0..model.nodes().len())
        .filter(|&index| {
            finger_of(model.nodes()[index].name.as_deref()).is_some()
                && is_under(model, index, hand)
        })
        .collect()
}

/// Calls `each` with the tick and `animator` as it stands at that tick, advancing it between.
fn per_tick(
    model: &Model,
    mut animator: Animator,
    ticks: u32,
    mut each: impl FnMut(u32, &Animator),
) {
    for tick in 0..ticks {
        each(tick, &animator);
        animator.advance(model, DT);
    }
}

fn stage_ticks() -> NonZeroU32 {
    NonZeroU32::new(STAGE_TICKS).expect("a stage runs for ticks")
}

#[test]
fn the_rifle_support_hand_fingers_sit_in_the_fist_pose_on_every_tick_of_rifle_idle() {
    let body = load(PLAYER_BODY);
    let fist = shipped_fist();
    let left = fingers_of_hand(&body, "hand_l");
    assert_eq!(left.len(), 15, "four fingers and a thumb of three joints");

    per_tick(&body, animator(&body), IDLE_TICKS, |tick, animator| {
        let when = format!("tick {tick}");
        let off = nodes_with(&body, animator, &busy(), &Fist::off());
        let (expected, _) = fisted(&body, &off, &fist);

        let actual = nodes_with(&body, animator, &busy(), &fist);

        assert_curled(&off, &actual, &left, &when);
        assert_same_nodes(&actual, &expected, &body, &when);
    });
}

fn animator(model: &Model) -> Animator {
    super::test_fixtures::animator(model)
}

#[test]
fn both_hands_are_fists_through_every_reload_stage() {
    let body = load(PLAYER_BODY);
    let fist = shipped_fist();
    let hands = [
        fingers_of_hand(&body, "hand_l"),
        fingers_of_hand(&body, "hand_r"),
    ];

    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let clip = reload_clip(stage);
        let mut reloading = animator(&body);
        play_upper_body_action(&body, &mut reloading, clip, stage_ticks());

        per_tick(&body, reloading, STAGE_TICKS, |tick, animator| {
            let when = format!("{clip} tick {tick}");
            assert!(animator.action().is_some(), "{when}: the action runs");
            let off = nodes_with(&body, animator, &busy(), &Fist::off());
            let (expected, _) = fisted(&body, &off, &fist);

            let actual = nodes_with(&body, animator, &busy(), &fist);

            for hand in &hands {
                assert_curled(&off, &actual, hand, &when);
            }
            assert_same_nodes(&actual, &expected, &body, &when);
        });
    }
}

#[test]
fn a_clip_on_the_trusted_list_keeps_its_own_finger_motion() {
    let body = load(PLAYER_BODY);
    let curled = shipped_fist();
    let trusting_idle = Fist {
        trusted: vec!["rifle_idle".to_owned()],
        ..shipped_fist()
    };
    let trusting_remove = Fist {
        trusted: vec![reload_clip(Stage::Remove).to_owned()],
        ..shipped_fist()
    };
    let fingers = [
        fingers_of_hand(&body, "hand_l"),
        fingers_of_hand(&body, "hand_r"),
    ]
    .concat();

    // The base clip is trusted: both hands keep what the clip poses, on every tick.
    per_tick(&body, animator(&body), IDLE_TICKS, |tick, animator| {
        let when = format!("trusted idle, tick {tick}");
        let off = nodes_with(&body, animator, &busy(), &Fist::off());
        let (fisted_pose, _) = fisted(&body, &off, &curled);

        let actual = nodes_with(&body, animator, &busy(), &trusting_idle);

        assert_same_nodes(&actual, &off, &body, &when);
        assert_curled(&actual, &fisted_pose, &fingers, &when);
    });

    // The same trusted list does not spare a clip that is not on it.
    let mut walking = animator(&body);
    walking
        .base_mut()
        .play(&body, "rifle_walk", Playback::Loop)
        .expect("the body walks");
    per_tick(&body, walking, 42, |tick, animator| {
        let when = format!("untrusted walk, tick {tick}");
        let off = nodes_with(&body, animator, &busy(), &Fist::off());
        let (expected, _) = fisted(&body, &off, &trusting_idle);

        let actual = nodes_with(&body, animator, &busy(), &trusting_idle);

        assert_curled(&off, &actual, &fingers, &when);
        assert_same_nodes(&actual, &expected, &body, &when);
    });

    // A trusted action clip keeps the fingers for as long as it plays; the base is not trusted.
    let mut removing = animator(&body);
    play_upper_body_action(
        &body,
        &mut removing,
        reload_clip(Stage::Remove),
        stage_ticks(),
    );
    per_tick(&body, removing, STAGE_TICKS, |tick, animator| {
        let when = format!("trusted action, tick {tick}");
        let off = nodes_with(&body, animator, &busy(), &Fist::off());

        let actual = nodes_with(&body, animator, &busy(), &trusting_remove);

        assert_same_nodes(&actual, &off, &body, &when);
    });
    let mut charging = animator(&body);
    play_upper_body_action(
        &body,
        &mut charging,
        reload_clip(Stage::Charge),
        stage_ticks(),
    );
    let off = nodes_with(&body, &charging, &busy(), &Fist::off());
    let actual = nodes_with(&body, &charging, &busy(), &trusting_remove);
    assert_curled(&off, &actual, &fingers, "an action not on the list");
}

/// The rifle's place and the magazine's on `body` for `pose`, in a reload stage or not.
fn placements(
    held_models: &HeldModels,
    grab: &GrabOffset,
    pose: &FramePose,
    reload: Option<ReloadView>,
) -> (Affine3A, Option<Affine3A>) {
    let rifle_root = rifle_transform(&held_models.body, pose, &held_models.rifle)
        .expect("the models have their points");
    let place = magazine_place(held_models, grab, pose, reload, true, rifle_root)
        .expect("the models have their points");
    (rifle_root, place)
}

#[test]
fn the_rifle_and_the_magazine_sit_in_the_same_place_with_and_without_the_fist() {
    let models = held_models();
    let body = &*models.body;
    let fist = shipped_fist();
    let grab = GrabOffset::load(&models).expect("the models have their points");
    let fingers = [
        fingers_of_hand(body, "hand_l"),
        fingers_of_hand(body, "hand_r"),
    ]
    .concat();
    let compare = |animator: &Animator, drawn: &Drawn, reload: Option<ReloadView>, when: &str| {
        let off = frame_pose_with(body, animator, drawn, &held(), &lean_tuning(), &Fist::off());
        let with = frame_pose_with(body, animator, drawn, &held(), &lean_tuning(), &fist);

        let (rifle_off, magazine_off) = placements(&models, &grab, &off, reload);
        let (rifle_with, magazine_with) = placements(&models, &grab, &with, reload);

        assert_curled(off.nodes(), with.nodes(), &fingers, when);
        assert!(
            rifle_off.abs_diff_eq(rifle_with, SAME),
            "{when}: the rifle moved"
        );
        match (magazine_off, magazine_with) {
            (Some(off), Some(with)) => {
                assert!(off.abs_diff_eq(with, SAME), "{when}: the magazine moved");
            }
            (off, with) => assert_eq!(off.is_some(), with.is_some(), "{when}: the magazine"),
        }
    };

    per_tick(body, animator(body), IDLE_TICKS, |tick, animator| {
        let pitch = 0.4 * (tick as f32 * 0.1).sin();
        compare(
            animator,
            &drawn(pitch, Lean::default()),
            None,
            &format!("aim, tick {tick}"),
        );
    });
    for gait in ["rifle_walk", "rifle_jog", "rifle_run"] {
        let mut walking = animator(body);
        walking
            .base_mut()
            .play(body, gait, Playback::Loop)
            .expect("the body has its gaits");
        per_tick(body, walking, 40, |tick, animator| {
            compare(animator, &busy(), None, &format!("{gait}, tick {tick}"));
        });
    }
    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let mut reloading = animator(body);
        play_upper_body_action(body, &mut reloading, reload_clip(stage), stage_ticks());
        per_tick(body, reloading, STAGE_TICKS, |tick, animator| {
            let view = ReloadView {
                stage,
                elapsed: tick,
                ticks: STAGE_TICKS,
            };
            compare(
                animator,
                &busy(),
                Some(view),
                &format!("{stage:?}, tick {tick}"),
            );
        });
    }
}

#[test]
fn bore_and_grip_checks_give_the_same_results_with_the_fist_rule() {
    let models = held_models();
    let body = &*models.body;
    let fist = shipped_fist();
    let muzzle = models
        .rifle
        .node("muzzle")
        .expect("the rifle has a muzzle")
        .rest;
    let grip_l = models
        .rifle
        .node("grip_l")
        .expect("the rifle has grip_l")
        .rest;
    let hold_l = node(body, "hold_l");
    let fingers = fingers_of_hand(body, "hand_l");
    let measure = |pose: &FramePose| {
        let placed = rifle_transform(body, pose, &models.rifle).expect("the rifle is placed");
        let bore = (placed * muzzle).transform_vector3(Vec3::Z);
        let muzzle_at = Vec3::from((placed * muzzle).translation);
        let off_grip = Vec3::from(pose.world(hold_l).translation)
            .distance(Vec3::from((placed * grip_l).translation));
        (bore, muzzle_at, off_grip)
    };

    assert_eq!(bore_check(&models, &BobRun::shipped()), Ok(()));

    for clip in ["rifle_idle", "rifle_walk"] {
        let index = body.clip(clip).expect("the body has the clip");
        let ticks = (body.clips()[index].duration() / DT).ceil() as u32;
        let mut playing = animator(body);
        playing
            .base_mut()
            .play(body, clip, Playback::Loop)
            .expect("the body has the clip");
        per_tick(body, playing, ticks, |tick, animator| {
            let when = format!("{clip}, tick {tick}");
            let level = drawn(0.0, Lean::default());
            let off = frame_pose_with(
                body,
                animator,
                &level,
                &held(),
                &lean_tuning(),
                &Fist::off(),
            );
            let with = frame_pose_with(body, animator, &level, &held(), &lean_tuning(), &fist);

            let (bore_off, muzzle_off, grip_off) = measure(&off);
            let (bore_with, muzzle_with, grip_with) = measure(&with);

            assert_curled(off.nodes(), with.nodes(), &fingers, &when);
            assert!(
                bore_off.abs_diff_eq(bore_with, SAME),
                "{when}: the bore turned"
            );
            assert!(
                muzzle_off.abs_diff_eq(muzzle_with, SAME),
                "{when}: the muzzle moved"
            );
            assert!(
                (grip_off - grip_with).abs() < SAME,
                "{when}: the grip moved"
            );
            assert!(
                grip_with <= GRIP_TOLERANCE,
                "{when}: the left hand is off its grip"
            );
        });
    }
}

/// `bytes` of a body with each finger node renamed to a named point of the same length, so it has
/// no finger bones and every other byte is as it was.
fn without_finger_names(bytes: &[u8]) -> Vec<u8> {
    const FROM: &[u8] = b"digit_";
    const TO: &[u8] = b"hold__";
    let mut out = bytes.to_vec();
    let mut at = 0;
    while at + FROM.len() <= out.len() {
        if out[at..at + FROM.len()] == *FROM {
            out[at..at + FROM.len()].copy_from_slice(TO);
            at += FROM.len();
        } else {
            at += 1;
        }
    }
    out
}

#[test]
fn a_body_with_no_finger_bones_is_posed_as_before_and_the_report_says_so() {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the player body file");
    let bare_bytes = without_finger_names(&bytes);
    assert_ne!(bytes, bare_bytes, "the body names finger bones");
    let bare = model_from(&bare_bytes, "bare_body.glb");
    let fingered = load(PLAYER_BODY);
    let fist = shipped_fist();

    let bare_report = finger_bones(&bare).to_string();
    let fingered_report = finger_bones(&fingered).to_string();

    assert!(bare_report.contains("no finger bones"), "{bare_report}");
    assert!(
        !fingered_report.contains("no finger bones"),
        "{fingered_report}"
    );
    per_tick(&bare, animator(&bare), IDLE_TICKS, |tick, animator| {
        let off = nodes_with(&bare, animator, &busy(), &Fist::off());

        let with = nodes_with(&bare, animator, &busy(), &fist);

        assert_same_nodes(&with, &off, &bare, &format!("tick {tick}"));
    });
}

#[test]
fn hold_points_are_not_curled() {
    let body = load(PLAYER_BODY);
    let fist = shipped_fist();
    let holds = [node(&body, "hold_l"), node(&body, "hold_r")];
    let fingers = [
        fingers_of_hand(&body, "hand_l"),
        fingers_of_hand(&body, "hand_r"),
    ]
    .concat();
    for hold in holds {
        assert!(!fingers.contains(&hold), "a hold point is no finger");
    }

    per_tick(&body, animator(&body), IDLE_TICKS, |tick, animator| {
        let when = format!("tick {tick}");
        let off = nodes_with(&body, animator, &busy(), &Fist::off());

        let with = nodes_with(&body, animator, &busy(), &fist);

        assert_curled(&off, &with, &fingers, &when);
        for hold in holds {
            assert!(
                off[hold].abs_diff_eq(with[hold], SAME),
                "{when}: {:?} moved",
                body.nodes()[hold].name
            );
        }
    });
}

fn roots_with(text: &str) -> (tempfile::TempDir, ContentRoots) {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("fist.toml"), text).expect("temp fist.toml");
    let roots = ContentRoots::base(dir.path()).expect("the temp folder is a root");
    (dir, roots)
}

#[test]
fn a_fist_file_with_a_missing_joint_depth_is_refused_naming_it() {
    let whole = format!("{FILE_HEAD}curl = [70.0, 80.0, 50.0]\nthumb_curl = [30.0, 35.0, 30.0]\n");
    let short_curl = format!("{FILE_HEAD}curl = [70.0, 80.0]\nthumb_curl = [30.0, 35.0, 30.0]\n");
    let short_thumb = format!("{FILE_HEAD}curl = [70.0, 80.0, 50.0]\nthumb_curl = [30.0, 35.0]\n");
    let (_whole_dir, whole_roots) = roots_with(&whole);
    let (_curl_dir, curl_roots) = roots_with(&short_curl);
    let (_thumb_dir, thumb_roots) = roots_with(&short_thumb);

    let loaded = Fist::load(&whole_roots).expect("a whole file loads");
    let curl_error = Fist::load(&curl_roots).expect_err("two joint depths are refused");
    let thumb_error = Fist::load(&thumb_roots).expect_err("two thumb depths are refused");

    assert_eq!(loaded.curl, [70.0, 80.0, 50.0]);
    assert_eq!(loaded.thumb_curl, [30.0, 35.0, 30.0]);
    assert_eq!(loaded.axis, Vec3::X);
    assert!(loaded.trusted.is_empty());
    assert!(curl_error.to_string().contains("curl"), "{curl_error}");
    assert!(
        !curl_error.to_string().contains("thumb_curl"),
        "the curl error names the thumb: {curl_error}"
    );
    assert!(
        thumb_error.to_string().contains("thumb_curl"),
        "{thumb_error}"
    );
    assert!(
        curl_error.to_string().contains("fist.toml"),
        "the error names the file: {curl_error}"
    );
}

#[test]
fn the_launch_loads_the_shipped_fist_and_refuses_a_content_folder_without_one() {
    let empty = tempfile::tempdir().expect("temp folder");

    let loaded = crate::launch::load_fist(&content_root(), &[]).expect("the shipped fist loads");
    let refused = crate::launch::load_fist(empty.path(), &[]).expect_err("no fist.toml");

    assert_eq!(loaded, shipped_fist());
    assert_ne!(loaded, Fist::off());
    assert!(refused.to_string().contains("fist.toml"), "{refused}");
}
