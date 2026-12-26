//! The weapon panel as the game shows it: the console word, the rows on screen, the cut reload,
//! the weapon swap, the layout and that showing it changes no play.

use moho_app::GameClock;
use moho_input::bindings::ActionBindings;
use searchlight_rules::Stage;

use super::hud_draw::{
    AMMO_OFFSET, AMMO_SIZE, LOAD_ICON_OFFSET, PROMPT_OFFSET_Y, PROMPT_SIZE, STANCE_MARKER_OFFSET,
    STRIP_OFFSET_Y, STRIP_SIZE,
};
use super::test_fixtures::*;
use super::*;
use crate::fp_body::ReloadView;
use crate::sim::{SimConfig, WeaponReadout};
use crate::test_support::{arena_with, mag, named, rifle_from, test_config, wave_tuning, weighing};
use crate::weapon_panel::{GREY, WHITE};

const FULL_HD: [f32; 2] = [1920.0, 1080.0];

const ROW_PREFIXES: [&str; 7] = [
    "Weapon: ",
    "Stage: ",
    "Progress: ",
    "Magazine: ",
    "Rounds: ",
    "Chamber: ",
    "Next: ",
];

#[derive(Clone, Debug)]
struct Shown {
    text: String,
    color: [u8; 4],
    rect: egui::Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    White,
    Grey,
    Other,
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

fn tone(color: [u8; 4]) -> Tone {
    if close(color, WHITE) {
        Tone::White
    } else if close(color, GREY) {
        Tone::Grey
    } else {
        Tone::Other
    }
}

fn collect_shown(shape: &egui::Shape, out: &mut Vec<Shown>) {
    match shape {
        egui::Shape::Text(text) => out.push(Shown {
            text: text.galley.job.text.clone(),
            color: text.galley.job.sections[0]
                .format
                .color
                .to_srgba_unmultiplied(),
            rect: text.galley.rect.translate(text.pos.to_vec2()),
        }),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_shown(shape, out)),
        _ => {}
    }
}

/// Draws a frame of `game` and paints its shell on a window `size` points across; every text on it.
fn paint_at(game: &mut SearchlightGame, size: [f32; 2]) -> Vec<Shown> {
    draw_frame(game, &mut SettingsRenderer::default());
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        )),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| game.stage.shell().paint(ui.ctx()));
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        collect_shown(&clipped.shape, &mut texts);
    }
    output.textures_delta.clear();
    texts
}

fn is_panel_row(text: &str) -> bool {
    ROW_PREFIXES.iter().any(|prefix| text.starts_with(prefix))
        || matches!(text.as_bytes(), [b'1'..=b'3', b' ', ..])
}

/// The panel's rows among `texts`, top to bottom.
fn panel_of(texts: Vec<Shown>) -> Vec<Shown> {
    let mut panel: Vec<Shown> = texts
        .into_iter()
        .filter(|shown| is_panel_row(&shown.text))
        .collect();
    panel.sort_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y));
    panel
}

/// The panel's rows after a frame at 1920x1080: text and colour, top to bottom.
fn rows_of(game: &mut SearchlightGame) -> Vec<(String, [u8; 4])> {
    panel_of(paint_at(game, FULL_HD))
        .into_iter()
        .map(|shown| (shown.text, shown.color))
        .collect()
}

fn texts_of(rows: &[(String, [u8; 4])]) -> Vec<&str> {
    rows.iter().map(|(text, _)| text.as_str()).collect()
}

fn stage_tones(rows: &[(String, [u8; 4])]) -> Vec<Tone> {
    rows[3..6].iter().map(|(_, color)| tone(*color)).collect()
}

fn console_lines(game: &SearchlightGame) -> Vec<String> {
    game.stage
        .shell()
        .console_mut()
        .output()
        .lines()
        .iter()
        .cloned()
        .collect()
}

fn game_of(config: SimConfig) -> SearchlightGame {
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

/// A pistol of item `test_pistol` with a magazine of 9 rounds of 15: one is chambered.
fn a_pistol() -> Firearm {
    let spec = MagazineSpec {
        well: MagazineWell::new("pistol"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 15,
    };
    let magazine = Magazine::filled(
        ItemId::new("pistol_mag"),
        &spec,
        &ItemId::new("test_round"),
        9,
    )
    .expect("the rounds fit the magazine");
    Firearm::loaded(MagazineWell::new("pistol"), magazine)
        .expect("the magazine is of the gun's well")
        .with_item(ItemId::new("test_pistol"))
}

/// `config` knowing the item `test_pistol` as a sidearm that takes three ticks to draw.
fn knowing_the_pistol(mut config: SimConfig) -> SimConfig {
    let def = FirearmDef {
        slot: WeaponSlotKind::Sidearm,
        draw_ticks: 3,
        one_handed: true,
        well: MagazineWell::new("pistol"),
        fire: FireBehaviour::SemiAuto,
        cooldown_ticks: 2,
        remove_ticks: 3,
        seat_ticks: 5,
        charge_ticks: 0,
        check_ticks: crate::test_support::TEST_CHECK_TICKS,
        check_look_at: crate::test_support::test_look_at(),
        muzzle_velocity_factor: VelocityFactor::default(),
        muzzle: MuzzleOffset::new(0.0, 0.0, 0.5).expect("a muzzle in range"),
    };
    let item = ItemDef {
        class: ItemClass::Weapon,
        kind: ItemKind::Weapon(def.clone()),
        ..named("Pistol", weighing(0.0))
    };
    config.carry.items.insert(ItemId::new("test_pistol"), item);
    config.carry.items.insert(
        ItemId::new("pistol_mag"),
        named("Pistol magazine", weighing(0.0)),
    );
    config.weapons.insert(ItemId::new("test_pistol"), def);
    config
}

/// A rifle in the primary slot, a submachine gun in the secondary and a pistol in the sidearm
/// slot, with a charge stage of three ticks.
fn armed_config(rifle: Firearm, spares: Vec<Magazine>) -> SimConfig {
    let mut config = knowing_the_pistol(knowing_the_submachine_gun(test_config(rifle, spares)));
    config.charge_ticks = 3;
    config.loadout = config
        .loadout
        .clone()
        .with_secondary(a_submachine_gun())
        .with_sidearm(a_pistol());
    config
}

fn panel_on(game: &mut SearchlightGame) {
    type_into_console(game, "weaponpanel");
    game.command();
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn reload() -> SearchlightCommand {
    SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    }
}

fn fire() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    }
}

fn sprint() -> SearchlightCommand {
    SearchlightCommand {
        sprint: true,
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

fn switch(slot: WeaponSlot) -> SearchlightCommand {
    SearchlightCommand {
        switch: Some(slot),
        ..SearchlightCommand::default()
    }
}

fn run_until_stage(game: &mut SearchlightGame, clock: &mut GameClock, stage: Stage) {
    for _ in 0..200 {
        if game.sim().reload_view().map(|view| view.stage) == Some(stage) {
            return;
        }
        tick_with(game, clock, &idle());
    }
    panic!("the reload never reached {stage:?}");
}

#[test]
fn the_panel_shows_after_the_word_and_hides_after_the_second() {
    let mut game = game_of(armed_config(rifle_from(mag(30, 10)), vec![mag(30, 30)]));
    let before = rows_of(&mut game);

    panel_on(&mut game);
    let shown = rows_of(&mut game);
    let after_on = console_lines(&game);
    panel_on(&mut game);
    let hidden = rows_of(&mut game);
    let after_off = console_lines(&game);

    assert_eq!(before, vec![], "the panel starts hidden");
    assert_eq!(
        texts_of(&shown),
        [
            "Weapon: test_rifle (primary)",
            "Stage: idle",
            "Progress: -",
            "1 remove",
            "2 seat",
            "3 charge",
            "Magazine: test_mag",
            "Rounds: 9 of 30",
            "Chamber: loaded (test_round)",
            "Next: test_round",
        ]
    );
    assert_eq!(hidden, vec![], "the second word hides it");
    assert_eq!(
        after_on.last().map(String::as_str),
        Some("Weapon panel: on")
    );
    assert_eq!(
        after_off.last().map(String::as_str),
        Some("Weapon panel: off")
    );
}

#[test]
fn a_new_game_starts_with_the_panel_hidden() {
    let config = || armed_config(rifle_from(mag(30, 10)), vec![mag(30, 30)]);
    let mut earlier = game_of(config());
    panel_on(&mut earlier);
    let earlier_rows = rows_of(&mut earlier);

    let mut fresh = game_of(config());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    tick_with(&mut fresh, &mut clock, &idle());
    let fresh_rows = rows_of(&mut fresh);

    assert_eq!(earlier_rows.len(), 10, "the earlier session showed it");
    assert_eq!(fresh_rows, vec![]);
}

/// The rows of the rifle in the primary slot at rest, with the given stage, magazine, chamber and
/// next-round lines.
fn rifle_rows(stage_line: &str, magazine: [&str; 2], chamber: &str, next: &str) -> Vec<String> {
    vec![
        "Weapon: test_rifle (primary)".to_owned(),
        stage_line.to_owned(),
        "Progress: -".to_owned(),
        "1 remove".to_owned(),
        "2 seat".to_owned(),
        "3 charge".to_owned(),
        magazine[0].to_owned(),
        magazine[1].to_owned(),
        chamber.to_owned(),
        next.to_owned(),
    ]
}

/// A game whose reload is cut by the interrupt of `case`, with the panel's rows just before and
/// just after the cut. The rifle's own state after the cut is checked here, from the sim.
struct Cut {
    game: SearchlightGame,
    clock: GameClock,
    running: Stage,
    before: Vec<(String, [u8; 4])>,
    after: Vec<(String, [u8; 4])>,
}

fn cut_reload(case: &str) -> Cut {
    let loaded = case != "charge, switch";
    let rifle = rifle_from(mag(30, if loaded { 10 } else { 0 }));
    let mut game = game_of(armed_config(rifle, vec![mag(30, 30)]));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    panel_on(&mut game);
    tick_with(&mut game, &mut clock, &reload());
    let (running, cut) = match case {
        "remove, sprint" => (Stage::Remove, sprint()),
        "seat, fire" => (Stage::Seat, fire()),
        _ => (Stage::Charge, switch(WeaponSlot::Secondary)),
    };
    run_until_stage(&mut game, &mut clock, running);
    let before = rows_of(&mut game);

    tick_with(&mut game, &mut clock, &cut);
    let after = rows_of(&mut game);

    assert!(!game.sim().is_reloading(), "{case}: the reload was not cut");
    let primary = game
        .sim()
        .loadout()
        .weapon(WeaponSlot::Primary)
        .expect("the rifle is worn");
    let state = (
        primary.magazine().map(Magazine::rounds),
        primary.chamber().cloned(),
    );
    let expected_state = match case {
        "remove, sprint" => (Some(9), Some(ItemId::new("test_round"))),
        "seat, fire" => (None, None),
        _ => (Some(30), None),
    };
    assert_eq!(state, expected_state, "{case}: the rifle after the cut");
    Cut {
        game,
        clock,
        running,
        before,
        after,
    }
}

#[test]
fn a_cut_reload_shows_idle_and_the_true_magazine_and_chamber() {
    let cases = ["remove, sprint", "seat, fire", "charge, switch"];
    let cuts = cases.map(cut_reload);
    for (case, cut) in cases.into_iter().zip(cuts) {
        let Cut {
            mut game,
            mut clock,
            running,
            before,
            after,
        } = cut;
        let stage_name = format!("{running:?}").to_lowercase();
        assert_eq!(before.len(), 10, "{case}: the panel before the cut");
        assert_eq!(after.len(), 10, "{case}: the panel after the cut");
        assert_eq!(before[1].0, format!("Stage: {stage_name}"), "{case}");
        let (after_stage, after_tones) = match case {
            "seat, fire" => (
                "Stage: idle, next: seat",
                [Tone::White, Tone::Grey, Tone::Grey],
            ),
            _ => ("Stage: idle", [Tone::White, Tone::White, Tone::White]),
        };
        assert_eq!(after[1].0, after_stage, "{case}");
        assert_eq!(after[2].0, "Progress: -", "{case}");
        assert_eq!(stage_tones(&after), after_tones, "{case}");
        let expected: Vec<String> = match case {
            "remove, sprint" => rifle_rows(
                "Stage: idle",
                ["Magazine: test_mag", "Rounds: 9 of 30"],
                "Chamber: loaded (test_round)",
                "Next: test_round",
            ),
            "seat, fire" => rifle_rows(
                "Stage: idle, next: seat",
                ["Magazine: none", "Rounds: -"],
                "Chamber: empty",
                "Next: none",
            ),
            _ => vec![
                "Weapon: Submachine gun (secondary)".to_owned(),
                "Stage: idle".to_owned(),
                "Progress: -".to_owned(),
                "1 remove".to_owned(),
                "2 seat".to_owned(),
                "3 charge".to_owned(),
                "Magazine: smg_mag".to_owned(),
                "Rounds: 29 of 30".to_owned(),
                "Chamber: loaded (test_round)".to_owned(),
                "Next: test_round".to_owned(),
            ],
        };
        let after_texts: Vec<String> = after.iter().map(|(text, _)| text.clone()).collect();
        assert_eq!(after_texts, expected, "{case}");
        if case == "charge, switch" {
            idle_ticks(&mut game, &mut clock, 6);
            tick_with(&mut game, &mut clock, &switch(WeaponSlot::Primary));
            let back = rows_of(&mut game);
            let back_texts: Vec<String> = back.iter().map(|(text, _)| text.clone()).collect();
            assert_eq!(
                back_texts,
                rifle_rows(
                    "Stage: idle, next: charge",
                    ["Magazine: test_mag", "Rounds: 30 of 30"],
                    "Chamber: empty",
                    "Next: test_round",
                ),
                "the cut left the seated magazine and the empty chamber"
            );
            assert_eq!(
                stage_tones(&back),
                [Tone::White, Tone::White, Tone::Grey],
                "only the charge is still owed"
            );
        }
    }
}

#[test]
fn swapping_to_the_pistol_shows_its_name_slot_and_rounds() {
    let mut game = game_of(armed_config(rifle_from(mag(30, 10)), vec![mag(30, 30)]));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    panel_on(&mut game);
    let rifle = rows_of(&mut game);

    tick_with(&mut game, &mut clock, &switch(WeaponSlot::Sidearm));
    let drawing = rows_of(&mut game);
    idle_ticks(&mut game, &mut clock, 4);
    let drawn = rows_of(&mut game);

    let held = game.sim().loadout().held_weapon();
    assert_eq!(game.sim().loadout().held_slot(), WeaponSlot::Sidearm);
    assert_eq!(held.magazine().map(Magazine::rounds), Some(8));
    assert_eq!(rifle.len(), 10, "the panel shows the rifle first");
    assert_eq!(
        drawing.len(),
        10,
        "the panel shows the pistol while it draws"
    );
    assert_eq!(rifle[0].0, "Weapon: test_rifle (primary)");
    assert_eq!(
        drawing[0].0, "Weapon: Pistol (sidearm)",
        "nothing of the rifle stays while the pistol draws"
    );
    assert_eq!(
        texts_of(&drawn),
        [
            "Weapon: Pistol (sidearm)",
            "Stage: idle",
            "Progress: -",
            "1 remove",
            "2 seat",
            "3 charge",
            "Magazine: pistol_mag",
            "Rounds: 8 of 15",
            "Chamber: loaded (test_round)",
            "Next: test_round",
        ]
    );
}

/// What the sim shows of a tick, to compare two runs by.
#[derive(Debug, PartialEq)]
struct Observed {
    reload: Option<ReloadView>,
    rifle: Firearm,
    reading: MagazineReading,
    feedback: Vec<Feedback>,
    position: Vec3,
    readout: WeaponReadout,
}

fn observe(game: &SearchlightGame) -> Observed {
    let sim = game.sim();
    Observed {
        reload: sim.reload_view(),
        rifle: sim.rifle().clone(),
        reading: sim.magazine_reading(),
        feedback: sim.pending_feedback().to_vec(),
        position: sim.player().position,
        readout: sim.weapon_readout(),
    }
}

fn scripted_play() -> Vec<SearchlightCommand> {
    let mut script = Vec::new();
    let rest = |script: &mut Vec<SearchlightCommand>, ticks: usize| {
        script.extend(std::iter::repeat_n(idle(), ticks));
    };
    rest(&mut script, 2);
    for _ in 0..4 {
        script.push(fire());
        rest(&mut script, 4);
    }
    script.push(reload());
    rest(&mut script, 25);
    script.push(fire());
    rest(&mut script, 4);
    script.push(reload());
    rest(&mut script, 2);
    script.push(fire());
    rest(&mut script, 3);
    script.push(reload());
    rest(&mut script, 20);
    script.push(sprint());
    rest(&mut script, 3);
    script
}

#[test]
fn two_scripted_runs_match_every_tick_with_the_panel_on_and_off() {
    let config = || armed_config(rifle_from(mag(30, 4)), vec![mag(30, 30), mag(30, 30)]);
    let mut shown = game_of(config());
    let mut hidden = game_of(config());
    panel_on(&mut shown);
    let mut clock_shown = GameClock::new(0.0, 1.0, 1.0);
    let mut clock_hidden = GameClock::new(0.0, 1.0, 1.0);
    let mut stages_seen = Vec::new();

    for (tick, command) in scripted_play().iter().enumerate() {
        tick_with(&mut shown, &mut clock_shown, command);
        tick_with(&mut hidden, &mut clock_hidden, command);

        assert_eq!(observe(&shown), observe(&hidden), "tick {tick}");
        let on = rows_of(&mut shown);
        let off = rows_of(&mut hidden);
        assert_eq!(off, vec![], "tick {tick}: the hidden run shows no panel");
        stages_seen.push(on.get(1).map(|(text, _)| text.clone()));
    }

    for stage in [
        "Stage: remove",
        "Stage: seat",
        "Stage: charge",
        "Stage: idle",
    ] {
        assert!(
            stages_seen.contains(&Some(stage.to_owned())),
            "the panel never read {stage}: {stages_seen:?}"
        );
    }
}

#[test]
fn a_panel_switched_on_mid_reload_shows_that_reloads_plan_not_a_stale_one() {
    let spares = vec![mag(30, 2), mag(30, 2), mag(30, 2)];
    let mut game = game_of(armed_config(rifle_from(mag(30, 2)), spares));
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    panel_on(&mut game);
    tick_with(&mut game, &mut clock, &reload());
    idle_ticks(&mut game, &mut clock, 2);
    let first = rows_of(&mut game);
    panel_on(&mut game);
    for _ in 0..100 {
        if !game.sim().is_reloading() {
            break;
        }
        tick_with(&mut game, &mut clock, &idle());
    }
    for _ in 0..3 {
        tick_with(&mut game, &mut clock, &fire());
        idle_ticks(&mut game, &mut clock, 4);
    }
    let rifle = game.sim().rifle();
    let emptied = (
        rifle.magazine().map(Magazine::rounds),
        rifle.chamber().cloned(),
    );
    tick_with(&mut game, &mut clock, &reload());

    panel_on(&mut game);
    let second = rows_of(&mut game);

    assert_eq!(first[5].0, "3 -", "the first reload skips charge");
    assert_eq!(emptied, (Some(0), None), "the rifle is empty");
    assert!(game.sim().is_reloading());
    assert_eq!(second[1].0, "Stage: remove");
    assert_eq!(
        texts_of(&second)[3..6],
        ["1 remove", "2 seat", "3 charge"],
        "the plan of the first reload was kept"
    );
}

#[test]
fn a_panel_switched_on_mid_reload_names_the_stages_already_run() {
    let cases = [
        (
            "chambered, seating",
            10,
            Stage::Seat,
            ["1 remove", "2 seat", "3 -"],
            [Tone::White, Tone::Grey, Tone::Grey],
        ),
        (
            "empty chamber, seating",
            0,
            Stage::Seat,
            ["1 remove", "2 seat", "3 charge"],
            [Tone::White, Tone::Grey, Tone::Grey],
        ),
        (
            "empty chamber, charging",
            0,
            Stage::Charge,
            ["1 remove", "2 seat", "3 charge"],
            [Tone::White, Tone::White, Tone::Grey],
        ),
    ];

    for (case, rounds, running, list, tones) in cases {
        let mut game = game_of(armed_config(rifle_from(mag(30, rounds)), vec![mag(30, 30)]));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        tick_with(&mut game, &mut clock, &reload());
        run_until_stage(&mut game, &mut clock, running);

        panel_on(&mut game);
        let shown = rows_of(&mut game);

        assert_eq!(shown.len(), 10, "{case}");
        assert_eq!(texts_of(&shown)[3..6], list, "{case}");
        assert_eq!(stage_tones(&shown), tones, "{case}");
    }
}

#[test]
fn the_stage_list_reads_right_when_the_panel_saw_the_reload_start_without_a_frame() {
    let cases = [
        (
            "a seat-only reload",
            true,
            Stage::Seat,
            ["1 remove", "2 seat", "3 -"],
        ),
        (
            "a tactical reload at seat",
            false,
            Stage::Seat,
            ["1 remove", "2 seat", "3 -"],
        ),
        (
            "an empty-chamber reload at charge",
            false,
            Stage::Charge,
            ["1 remove", "2 seat", "3 charge"],
        ),
    ];

    for (case, magazine_out, running, list) in cases {
        let mut rifle = rifle_from(mag(30, if running == Stage::Charge { 0 } else { 10 }));
        if magazine_out {
            rifle.remove_magazine();
        }
        let mut game = game_of(armed_config(rifle, vec![mag(30, 30)]));
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        panel_on(&mut game);
        idle_ticks(&mut game, &mut clock, 1);
        tick_with(&mut game, &mut clock, &reload());
        run_until_stage(&mut game, &mut clock, running);

        let shown = rows_of(&mut game);

        assert_eq!(shown.len(), 10, "{case}");
        assert_eq!(texts_of(&shown)[3..6], list, "{case}");
    }
}

#[test]
fn the_panel_does_not_overlap_the_ammo_check_pips() {
    for size in [[1280.0, 720.0], [1920.0, 1080.0]] {
        let mut game = game_reading_with(15, hud::AmmoReadout::CheckPips, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        panel_on(&mut game);
        check_the_magazine(&mut game, &mut clock);

        let texts = paint_at(&mut game, size);

        let pips = texts
            .iter()
            .find(|shown| shown.text == "•••○○○ +")
            .unwrap_or_else(|| panic!("{size:?}: the pips are not on screen"));
        let panel = panel_of(texts.clone());
        assert_eq!(panel.len(), 10, "{size:?}");
        for row in &panel {
            assert!(
                !row.rect.intersects(pips.rect),
                "{size:?}: {:?} at {:?} overlaps the pips at {:?}",
                row.text,
                row.rect,
                pips.rect
            );
        }
    }
}

#[test]
fn on_hard_the_hud_has_no_count_and_the_panel_has_it() {
    let mut game = game_reading_with(15, hud::AmmoReadout::None, true);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    panel_on(&mut game);
    check_the_magazine(&mut game, &mut clock);

    let texts = paint_at(&mut game, FULL_HD);

    assert_eq!(game.ammo_text(), None, "the HUD shows no count");
    let in_the_ammo_corner = texts
        .iter()
        .filter(|shown| shown.rect.center().x > FULL_HD[0] * 0.7)
        .filter(|shown| shown.rect.center().y > FULL_HD[1] * 0.85)
        .map(|shown| shown.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(in_the_ammo_corner, Vec::<&str>::new());
    let rows = panel_of(texts);
    let lines: Vec<&str> = rows.iter().map(|shown| shown.text.as_str()).collect();
    assert!(lines.contains(&"Rounds: 14 of 30"), "{lines:?}");
    assert!(lines.contains(&"Chamber: loaded (test_round)"), "{lines:?}");
}

#[test]
fn the_panel_clears_the_crosshair_and_hud_at_1280x720_and_1920x1080() {
    for size in [[1280.0, 720.0], [1920.0, 1080.0]] {
        let [w, h] = size;
        let mut game = game_reading_with(15, hud::AmmoReadout::Counter, true);
        panel_on(&mut game);
        let texts = paint_at(&mut game, size);
        let panel = panel_of(texts.clone());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
        let reach = Crosshair::gap(0.05, FOV_DEGREES.to_radians(), h) + Crosshair::LENGTH;
        let centre = egui::pos2(w / 2.0, h / 2.0);
        let boxes = [
            (
                "crosshair at full spread",
                egui::Rect::from_center_size(centre, egui::vec2(2.0 * reach, 2.0 * reach)),
            ),
            (
                "prompt",
                egui::Rect::from_min_max(
                    egui::pos2(w / 2.0 - 320.0, h / 2.0 + PROMPT_OFFSET_Y - PROMPT_SIZE),
                    egui::pos2(w / 2.0 + 320.0, h / 2.0 + PROMPT_OFFSET_Y + PROMPT_SIZE),
                ),
            ),
            (
                "ammo line",
                egui::Rect::from_min_max(
                    egui::pos2(
                        w + AMMO_OFFSET[0] - 260.0,
                        h + AMMO_OFFSET[1] - 1.5 * AMMO_SIZE,
                    ),
                    egui::pos2(w + AMMO_OFFSET[0], h + AMMO_OFFSET[1]),
                ),
            ),
            (
                "load icon and stance marker",
                egui::Rect::from_min_max(
                    egui::pos2(
                        LOAD_ICON_OFFSET[0],
                        h + LOAD_ICON_OFFSET[1] - 1.5 * STRIP_SIZE,
                    ),
                    egui::pos2(STANCE_MARKER_OFFSET[0] + 200.0, h + STANCE_MARKER_OFFSET[1]),
                ),
            ),
            (
                "rig strip",
                egui::Rect::from_min_max(
                    egui::pos2(w / 2.0 - 200.0, h + STRIP_OFFSET_Y - 1.5 * STRIP_SIZE),
                    egui::pos2(w / 2.0 + 200.0, h + STRIP_OFFSET_Y + STRIP_SIZE),
                ),
            ),
        ];
        let painted_hud: Vec<&Shown> = texts
            .iter()
            .filter(|shown| !is_panel_row(&shown.text))
            .collect();

        assert_eq!(panel.len(), 10, "{size:?}");
        assert!(
            painted_hud.iter().any(|shown| shown.text == "14 + 1"),
            "{size:?}: the ammo line is not on screen"
        );
        assert!(
            painted_hud.iter().any(|shown| shown.text == "LOAD"),
            "{size:?}: the load icon is not on screen"
        );
        for row in &panel {
            assert!(
                screen.contains_rect(row.rect),
                "{size:?}: {:?} leaves the screen: {:?}",
                row.text,
                row.rect
            );
            assert!(
                row.rect.min.x > w / 2.0,
                "{size:?}: {:?} is not on the right: {:?}",
                row.text,
                row.rect
            );
            for (what, area) in &boxes {
                assert!(
                    !row.rect.intersects(*area),
                    "{size:?}: {:?} at {:?} overlaps the {what}",
                    row.text,
                    row.rect
                );
            }
            for hud_text in &painted_hud {
                assert!(
                    !row.rect.intersects(hud_text.rect),
                    "{size:?}: {:?} overlaps the HUD text {:?}",
                    row.text,
                    hud_text.text
                );
            }
        }
    }
}
