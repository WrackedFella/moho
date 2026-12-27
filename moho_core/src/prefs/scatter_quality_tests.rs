use super::*;

fn saved_and_loaded(prefs: &Prefs) -> (Prefs, Vec<PrefsWarning>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config").join("prefs.ini");
    prefs.save_to(&path).unwrap();
    Prefs::load_from(&path)
}

fn parsed(text: &str) -> Prefs {
    Prefs::parse(text).0
}

#[test]
fn scatter_quality_round_trips_through_the_file() {
    for quality in 1..=4 {
        let mut prefs = Prefs::default();
        prefs.set_scatter_quality(quality);

        let (loaded, warnings) = saved_and_loaded(&prefs);

        assert_eq!(warnings, vec![], "scatter_quality {quality}");
        assert_eq!(loaded.scatter_quality(), quality);
        assert_eq!(loaded, prefs);
    }
}

#[test]
fn scatter_quality_is_written_in_the_graphics_section() {
    let mut prefs = Prefs::default();
    prefs.set_scatter_quality(4);

    let text = prefs.to_ini_string();

    let graphics = text
        .split("[graphics]\n")
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .expect("a [graphics] section");
    assert!(graphics.contains("scatter_quality=4\n"), "{text}");
}

#[test]
fn scatter_quality_defaults_to_high_when_missing_or_absent() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.ini");
    let absent = dir.path().join("absent.ini");
    fs::write(&absent, "[graphics]\nssao_quality=1\n").unwrap();

    let default = Prefs::default().scatter_quality();
    let from_missing_file = Prefs::load_from(&missing).0.scatter_quality();
    let from_absent_key = Prefs::load_from(&absent).0.scatter_quality();

    assert_eq!(default, 3);
    assert_eq!(from_missing_file, 3);
    assert_eq!(from_absent_key, 3);
}

#[test]
fn zero_or_above_four_clamps_to_low_or_ultra() {
    let mut prefs = Prefs::default();

    prefs.set_scatter_quality(0);
    let zero = prefs.scatter_quality();
    prefs.set_scatter_quality(5);
    let five = prefs.scatter_quality();
    prefs.set_scatter_quality(u32::MAX);
    let max = prefs.scatter_quality();

    assert_eq!(zero, 1, "there is no Off level");
    assert_eq!(five, 4);
    assert_eq!(max, 4);
}

#[test]
fn a_scatter_quality_outside_one_to_four_in_the_file_is_clamped_on_load() {
    let zero = parsed("[graphics]\nscatter_quality=0\n");
    let nine = parsed("[graphics]\nscatter_quality=9\n");

    assert_eq!(zero.scatter_quality(), 1);
    assert_eq!(nine.scatter_quality(), 4);
}

#[test]
fn a_malformed_scatter_quality_warns_and_stays_high() {
    let (prefs, issues) = Prefs::parse("[graphics]\nscatter_quality=high\n");

    assert_eq!(
        issues,
        vec![PrefsIssue::Malformed {
            section: "graphics".to_owned(),
            key: "scatter_quality".to_owned(),
            value: Some("high".to_owned()),
        }]
    );
    assert_eq!(prefs.scatter_quality(), 3);
}

#[test]
fn an_unreadable_scatter_quality_warns_and_stays_high() {
    for raw in ["999999999999", "-3", "abc", ""] {
        let (prefs, issues) = Prefs::parse(&format!("[graphics]\nscatter_quality={raw}\n"));

        assert_eq!(
            issues,
            vec![PrefsIssue::Malformed {
                section: "graphics".to_owned(),
                key: "scatter_quality".to_owned(),
                value: Some(raw.to_owned()),
            }],
            "{raw:?}"
        );
        assert_eq!(prefs.scatter_quality(), 3, "{raw:?}");
    }
}

#[test]
fn scatter_quality_leaves_the_other_graphics_values_alone() {
    let mut prefs = Prefs::default();
    prefs.set_effects_quality(2);
    prefs.set_shadow_quality(1);
    prefs.set_ssao_quality(2);
    prefs.set_bloom(1);
    prefs.set_reflections(1);
    prefs.set_mirror_quality(1);

    prefs.set_scatter_quality(4);
    let (loaded, warnings) = saved_and_loaded(&prefs);

    assert_eq!(warnings, vec![]);
    assert_eq!(loaded.scatter_quality(), 4);
    assert_eq!(loaded.effects_quality(), 2);
    assert_eq!(loaded.shadow_quality(), 1);
    assert_eq!(loaded.ssao_quality(), 2);
    assert_eq!(loaded.bloom(), 1);
    assert_eq!(loaded.reflections(), 1);
    assert_eq!(loaded.mirror_quality(), 1);
}
