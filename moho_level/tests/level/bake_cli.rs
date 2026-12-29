use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::support::{Scene, floor_prim, write_glb};
use moho_level::bake::run;
use moho_level::{ScatterBake, level_hash, load};
use tempfile::TempDir;

const TWO_RULES: &str = r#"
[bushes]
material = "stone"
density = 0.1
interaction = "soft"
pieces = [{ model = "bush.glb" }]

[boulders]
material = "stone"
density = 0.25
size = [0.8, 1.2]
interaction = "solid"
pieces = [{ model = "boulder_a.glb" }, { model = "boulder_b.glb", weight = 2.0 }]

[grass]
material = "stone"
density = 1.0
pieces = [{ model = "grass.glb" }]
"#;

const COSMETIC_ONLY: &str = r#"
[grass]
material = "stone"
density = 1.0
pieces = [{ model = "grass.glb" }]
"#;

struct Outcome {
    code: ExitCode,
    out: String,
    err: String,
}

struct Setup {
    _level_dir: TempDir,
    content: TempDir,
    level: PathBuf,
}

impl Setup {
    fn new(rules: &str) -> Self {
        let mut prim = floor_prim(0.0);
        prim.material = Some(0);
        let mut scene = Scene::with_meshes(vec![vec![prim]]);
        scene.materials = vec![Some("stone".into())];
        let (level_dir, level) = write_glb(&scene);
        let content = tempfile::tempdir().expect("temp dir");
        let setup = Self {
            _level_dir: level_dir,
            content,
            level,
        };
        setup.set_rules(rules);
        setup
    }

    fn set_rules(&self, rules: &str) {
        fs::write(self.content.path().join("scatter.toml"), rules).expect("write rules");
    }

    fn bake_file(&self) -> PathBuf {
        self.level.with_file_name("level.scatter.bake")
    }

    fn run(&self, extra: &[&str]) -> Outcome {
        let mut parts = vec![path_str(&self.level), path_str(self.content.path())];
        parts.extend(extra.iter().map(|part| (*part).to_owned()));
        invoke(&parts)
    }
}

fn path_str(path: &Path) -> String {
    path.to_str().expect("utf-8 temp path").to_owned()
}

fn invoke(args: &[String]) -> Outcome {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(args, &mut out, &mut err);
    Outcome {
        code,
        out: String::from_utf8(out).expect("utf-8 stdout"),
        err: String::from_utf8(err).expect("utf-8 stderr"),
    }
}

fn invoke_with(args: &[&str]) -> Outcome {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    invoke(&owned)
}

fn assert_exit(outcome: &Outcome, expected: u8) {
    assert_eq!(
        outcome.code,
        ExitCode::from(expected),
        "stdout: {:?} stderr: {:?}",
        outcome.out,
        outcome.err
    );
}

/// Exactly one `bake_scatter: ...` line, newline-terminated, and nothing on stdout.
fn assert_one_line_failure(outcome: &Outcome) {
    assert_eq!(outcome.err.lines().count(), 1, "stderr: {:?}", outcome.err);
    assert!(outcome.err.ends_with('\n'), "stderr: {:?}", outcome.err);
    assert!(
        outcome.err.starts_with("bake_scatter: "),
        "stderr: {:?}",
        outcome.err
    );
    assert!(outcome.out.is_empty(), "stdout: {:?}", outcome.out);
}

#[test]
fn reports_pieces_per_rule_then_total() {
    let setup = Setup::new(TWO_RULES);

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
    let baked = load(&setup.level)
        .expect("loads")
        .scatter
        .expect("the program wrote the bake");
    let count = |rule: u16| baked.pieces.iter().filter(|p| p.rule == rule).count();
    assert_eq!(baked.rules.len(), 2);
    assert!(count(0) > 0 && count(1) > 0, "both rules place pieces");
    assert_eq!(
        outcome.out,
        format!(
            "rule boulders {}\nrule bushes {}\ntotal {}\n",
            count(0),
            count(1),
            baked.pieces.len()
        )
    );
}

#[test]
fn the_default_seed_is_0_and_a_given_seed_is_stored() {
    let setup = Setup::new(TWO_RULES);
    let stored_seed = |setup: &Setup| -> u64 {
        let bytes = fs::read(setup.bake_file()).expect("bake written");
        let bake: ScatterBake = postcard::from_bytes(&bytes).expect("decodes");
        bake.seed
    };

    assert_exit(&setup.run(&[]), 0);
    let default = stored_seed(&setup);
    let default_bytes = fs::read(setup.bake_file()).expect("bake");
    assert_exit(&setup.run(&["--seed", "42"]), 0);
    let seeded = stored_seed(&setup);
    let seeded_bytes = fs::read(setup.bake_file()).expect("bake");

    assert_eq!((default, seeded), (0, 42));
    assert_ne!(default_bytes, seeded_bytes);
}

#[test]
fn running_twice_writes_the_same_file() {
    let setup = Setup::new(TWO_RULES);
    assert_exit(&setup.run(&["--seed", "5"]), 0);
    let first = fs::read(setup.bake_file()).expect("bake");

    let again = setup.run(&["--seed", "5"]);

    assert_exit(&again, 0);
    assert_eq!(fs::read(setup.bake_file()).expect("bake"), first);
}

#[test]
fn no_gameplay_rule_removes_the_bake() {
    let setup = Setup::new(TWO_RULES);
    let unbaked = level_hash(&setup.level).expect("hashes");
    assert_exit(&setup.run(&[]), 0);
    assert!(setup.bake_file().exists(), "the first run wrote the bake");
    setup.set_rules(COSMETIC_ONLY);

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert!(!setup.bake_file().exists(), "the stale bake is deleted");
    assert_eq!(outcome.out.lines().count(), 1, "stdout: {:?}", outcome.out);
    assert!(outcome.out.starts_with("removed "), "{:?}", outcome.out);
    assert!(
        outcome.out.contains("level.scatter.bake"),
        "{:?}",
        outcome.out
    );
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
    assert_eq!(level_hash(&setup.level).expect("hashes"), unbaked);
    assert!(load(&setup.level).expect("loads").scatter.is_none());
}

#[test]
fn no_gameplay_rule_and_no_bake_reports_total_0() {
    let setup = Setup::new(COSMETIC_ONLY);

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert_eq!(outcome.out, "total 0\n");
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
    assert!(!setup.bake_file().exists());
}

#[test]
fn a_missing_level_exits_1_with_one_line() {
    let setup = Setup::new(TWO_RULES);
    let missing = setup.level.with_file_name("absent.glb");

    let outcome = invoke(&[path_str(&missing), path_str(setup.content.path())]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert!(outcome.err.contains("absent.glb"), "{:?}", outcome.err);
}

#[test]
fn a_missing_rules_file_exits_1_and_keeps_the_bake() {
    let setup = Setup::new(TWO_RULES);
    assert_exit(&setup.run(&[]), 0);
    let before = fs::read(setup.bake_file()).expect("the first run wrote the bake");
    fs::remove_file(setup.content.path().join("scatter.toml")).expect("remove rules");

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert!(outcome.err.contains("scatter.toml"), "{:?}", outcome.err);
    assert_eq!(fs::read(setup.bake_file()).expect("bake kept"), before);
}

#[test]
fn a_malformed_rules_file_exits_1_with_one_line() {
    let setup = Setup::new("[boulders\nmaterial = ");

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert!(outcome.err.contains("scatter.toml"), "{:?}", outcome.err);
    assert!(!setup.bake_file().exists());
}

#[test]
fn a_bad_argument_exits_2_with_one_line() {
    let setup = Setup::new(TWO_RULES);
    let level = path_str(&setup.level);
    let content = path_str(setup.content.path());
    let cases: [Vec<&str>; 5] = [
        vec![&level, &content, "--bogus"],
        vec![&level],
        vec![],
        vec![&level, &content, "--seed", "not-a-number"],
        vec![&level, &content, "--seed"],
    ];

    for case in cases {
        let outcome = invoke_with(&case);

        assert_exit(&outcome, 2);
        assert_one_line_failure(&outcome);
    }
    assert!(!setup.bake_file().exists());
}

#[test]
fn version_names_contract_1() {
    let outcome = invoke_with(&["--version"]);

    assert_exit(&outcome, 0);
    assert_eq!(outcome.out, "bake_scatter contract 1\n");
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
}

#[test]
fn help_documents_the_invocation_and_exits_0() {
    let outcome = invoke_with(&["--help"]);

    assert_exit(&outcome, 0);
    assert!(outcome.out.contains("--seed"), "{:?}", outcome.out);
    assert!(outcome.out.contains("bake_scatter"), "{:?}", outcome.out);
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
}

fn setup_with_scene(scene: &Scene, rules: &str) -> Setup {
    let (level_dir, level) = write_glb(scene);
    let setup = Setup {
        _level_dir: level_dir,
        content: tempfile::tempdir().expect("temp dir"),
        level,
    };
    setup.set_rules(rules);
    setup
}

const MARBLE_RULE: &str = r#"
[statues]
material = "marble"
density = 1.0
interaction = "solid"
pieces = [{ model = "statue.glb" }]
"#;

#[test]
fn a_newline_in_a_path_still_gives_one_stderr_line() {
    let setup = Setup::new(TWO_RULES);
    let content = path_str(setup.content.path());

    let level = invoke(&["a\nb.glb".to_owned(), content]);
    let root = invoke(&[
        path_str(&setup.level),
        format!("{}/c\nd", setup.content.path().display()),
    ]);

    for outcome in [&level, &root] {
        assert_exit(outcome, 1);
        assert_one_line_failure(outcome);
    }
}

#[test]
fn a_rules_file_with_a_multi_line_syntax_error_gives_one_stderr_line() {
    let setup = Setup::new("[a]\nmaterial = \"stone\"\ndensity = = 3\npieces = [\n  {,\n]\n");

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert!(outcome.err.contains("scatter.toml"), "{:?}", outcome.err);
}

#[test]
fn a_corrupt_or_old_bake_does_not_block_a_rebake() {
    let setup = Setup::new(TWO_RULES);
    assert_exit(&setup.run(&[]), 0);
    let good = fs::read(setup.bake_file()).expect("bake");
    let mut old: ScatterBake = postcard::from_bytes(&good).expect("decodes");
    old.version = 0;
    let old = postcard::to_allocvec(&old).expect("serialises");

    for broken in [b"garbage".to_vec(), old, good[..good.len() / 2].to_vec()] {
        fs::write(setup.bake_file(), &broken).expect("write");

        let outcome = setup.run(&[]);

        assert_exit(&outcome, 0);
        assert_eq!(fs::read(setup.bake_file()).expect("bake"), good);
    }
}

#[test]
fn a_corrupt_bake_does_not_block_its_removal() {
    let setup = Setup::new(COSMETIC_ONLY);
    fs::write(setup.bake_file(), b"garbage").expect("write");

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert!(outcome.out.starts_with("removed "), "{:?}", outcome.out);
    assert!(!setup.bake_file().exists());
}

#[test]
fn a_rule_matching_no_surface_bakes_zero_pieces() {
    let setup = Setup::new(MARBLE_RULE);

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert_eq!(outcome.out, "rule statues 0\ntotal 0\n");
    let baked = load(&setup.level).expect("loads").scatter.expect("bake");
    assert_eq!(baked.rules.len(), 1);
    assert!(baked.pieces.is_empty());
}

#[test]
fn the_largest_seed_is_stored_and_one_more_is_refused() {
    let setup = Setup::new(TWO_RULES);
    let largest = u64::MAX.to_string();

    let outcome = setup.run(&["--seed", &largest]);

    assert_exit(&outcome, 0);
    let bytes = fs::read(setup.bake_file()).expect("bake");
    let baked: ScatterBake = postcard::from_bytes(&bytes).expect("decodes");
    assert_eq!(baked.seed, u64::MAX);
    let too_big = invoke_with(&[
        &path_str(&setup.level),
        &path_str(setup.content.path()),
        "--seed",
        "18446744073709551616",
    ]);
    assert_exit(&too_big, 2);
    assert_one_line_failure(&too_big);
}

#[test]
fn a_level_without_meshes_bakes_nothing_and_exits_0() {
    let setup = setup_with_scene(&Scene::new(), TWO_RULES);

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert_eq!(outcome.out, "rule boulders 0\nrule bushes 0\ntotal 0\n");
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
}

#[test]
fn a_missing_level_with_no_gameplay_rule_exits_1_and_touches_nothing() {
    let setup = Setup::new(COSMETIC_ONLY);
    let missing = setup.level.with_file_name("absent.glb");
    let stray = setup.level.with_file_name("absent.scatter.bake");
    fs::write(&stray, b"left alone").expect("write");

    let outcome = invoke(&[path_str(&missing), path_str(setup.content.path())]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert_eq!(fs::read(&stray).expect("kept"), b"left alone");
}

fn many_gameplay_rules(count: usize) -> String {
    use std::fmt::Write as _;
    let mut rules = String::new();
    for index in 0..count {
        write!(
            rules,
            "[r{index:05}]\nmaterial = \"stone\"\ndensity = 0.0001\ninteraction = \"solid\"\n\
             pieces = [{{ model = \"a.glb\" }}]\n"
        )
        .expect("write to a string");
    }
    rules
}

#[test]
fn more_than_65536_gameplay_rules_exit_1_and_write_no_bake() {
    let setup = Setup::new(&many_gameplay_rules(65_537));

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert_eq!(
        outcome.err,
        format!(
            "bake_scatter: {}: at most 65536 gameplay rules, found 65537\n",
            setup.content.path().join("scatter.toml").display()
        )
    );
    assert!(!setup.bake_file().exists());
}

#[test]
fn exactly_65536_gameplay_rules_bake_and_exit_0() {
    let setup = Setup::new(&many_gameplay_rules(65_536));

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 0);
    assert!(outcome.err.is_empty(), "stderr: {:?}", outcome.err);
    assert!(setup.bake_file().exists());
}

#[test]
fn a_rule_id_with_whitespace_or_a_control_character_exits_1_with_one_line() {
    let cases: [(&str, &str); 5] = [
        ("", ""),
        ("boulders\\nrule forged 999\\ntotal 999", "boulders"),
        ("big rocks", "big"),
        ("big\\trocks", "big"),
        ("bell\\u0007", "bell"),
    ];

    for (escaped_id, visible) in cases {
        let rules = format!(
            "[\"{escaped_id}\"]\nmaterial = \"stone\"\ndensity = 0.25\n\
             interaction = \"solid\"\npieces = [{{ model = \"boulder.glb\" }}]\n"
        );
        let setup = Setup::new(&rules);

        let outcome = setup.run(&[]);

        assert_exit(&outcome, 1);
        assert_one_line_failure(&outcome);
        assert!(outcome.err.contains("scatter.toml"), "{:?}", outcome.err);
        assert!(outcome.err.contains(visible), "{:?}", outcome.err);
        assert!(
            !setup.bake_file().exists(),
            "id {escaped_id:?} wrote a bake"
        );
    }
}

#[test]
fn a_bake_that_cannot_be_removed_exits_1_with_one_line() {
    let setup = Setup::new(COSMETIC_ONLY);
    fs::create_dir(setup.bake_file()).expect("directory in the bake's place");
    fs::write(setup.bake_file().join("inside"), b"x").expect("make it non-empty");

    let outcome = setup.run(&[]);

    assert_exit(&outcome, 1);
    assert_one_line_failure(&outcome);
    assert!(
        outcome.err.contains("level.scatter.bake"),
        "{:?}",
        outcome.err
    );
}
