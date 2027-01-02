//! Player input: the action set, its default bindings and the per-tick command.

use std::collections::BTreeMap;

use moho_core::prefs::Prefs;
use moho_input::action_map::{ActionFrame, ActionMap, source_look_per_count};
use moho_input::bindings::{ActionBindings, ActionMode, Binding, Modifiers};
use moho_input::key::{Key, MouseButton};
use moho_input::{Action, ActionState, LookSettings};
use moho_physics::CharacterCommand;
use searchlight_rules::prelude::*;

/// Everything the player can ask of the prototype.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SearchlightAction {
    MoveForward,
    MoveBack,
    MoveLeft,
    MoveRight,
    Jump,
    Fire,
    Reload,
    CheckMagazine,
    Restart,
    LeanLeft,
    LeanRight,
    Use,
    Inventory,
    /// Sends the selected item to the other container.
    QuickMove,
    Character,
    Sprint,
    Walk,
    Crouch,
    Prone,
    Aim,
    /// Takes the primary weapon in hand.
    Primary,
    /// Takes the secondary weapon in hand.
    Secondary,
    /// Takes the sidearm in hand.
    Sidearm,
    /// Lowers or raises the rifle.
    LowReady,
}

/// The states the prototype's actions act in; one is live at a time.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SearchlightState {
    /// The world is being played.
    Playing,
    /// A container's contents are on screen.
    Container,
}

impl ActionState for SearchlightState {
    const ALL: &'static [Self] = &[Self::Playing, Self::Container];
}

impl Action for SearchlightAction {
    type State = SearchlightState;

    const ALL: &'static [Self] = &[
        SearchlightAction::MoveForward,
        SearchlightAction::MoveBack,
        SearchlightAction::MoveLeft,
        SearchlightAction::MoveRight,
        SearchlightAction::Jump,
        SearchlightAction::Fire,
        SearchlightAction::Reload,
        SearchlightAction::CheckMagazine,
        SearchlightAction::Restart,
        SearchlightAction::LeanLeft,
        SearchlightAction::LeanRight,
        SearchlightAction::Use,
        SearchlightAction::Inventory,
        SearchlightAction::QuickMove,
        SearchlightAction::Character,
        SearchlightAction::Sprint,
        SearchlightAction::Walk,
        SearchlightAction::Crouch,
        SearchlightAction::Prone,
        SearchlightAction::Aim,
        SearchlightAction::Primary,
        SearchlightAction::Secondary,
        SearchlightAction::Sidearm,
        SearchlightAction::LowReady,
    ];

    fn states(self) -> &'static [SearchlightState] {
        match self {
            // Inventory closes the screen it opened. Use runs the selected item's action there,
            // and the low-ready key is one action with the inventory screens' contextual keys,
            // so they live in both states and the Controls page asks before a clash with an
            // inventory-only action such as Quick move.
            SearchlightAction::Use | SearchlightAction::Inventory | SearchlightAction::LowReady => {
                &[SearchlightState::Playing, SearchlightState::Container]
            }
            SearchlightAction::QuickMove => &[SearchlightState::Container],
            _ => &[SearchlightState::Playing],
        }
    }

    fn name(self) -> &'static str {
        match self {
            SearchlightAction::MoveForward => "move_forward",
            SearchlightAction::MoveBack => "move_back",
            SearchlightAction::MoveLeft => "move_left",
            SearchlightAction::MoveRight => "move_right",
            SearchlightAction::Jump => "jump",
            SearchlightAction::Fire => "fire",
            SearchlightAction::Reload => "reload",
            SearchlightAction::CheckMagazine => "check_magazine",
            SearchlightAction::Restart => "restart",
            SearchlightAction::LeanLeft => "lean_left",
            SearchlightAction::LeanRight => "lean_right",
            SearchlightAction::Use => "use",
            SearchlightAction::Inventory => "inventory",
            SearchlightAction::QuickMove => "quick_move",
            SearchlightAction::Character => "character",
            SearchlightAction::Sprint => "sprint",
            SearchlightAction::Walk => "walk",
            SearchlightAction::Crouch => "crouch",
            SearchlightAction::Prone => "prone",
            SearchlightAction::Aim => "aim",
            SearchlightAction::Primary => "primary",
            SearchlightAction::Secondary => "secondary",
            SearchlightAction::Sidearm => "sidearm",
            SearchlightAction::LowReady => "low_ready",
        }
    }

    fn default_bindings(self) -> &'static [Binding] {
        match self {
            SearchlightAction::MoveForward => const { &[Binding::key(Key::W)] },
            SearchlightAction::MoveBack => const { &[Binding::key(Key::S)] },
            SearchlightAction::MoveLeft => const { &[Binding::key(Key::A)] },
            SearchlightAction::MoveRight => const { &[Binding::key(Key::D)] },
            SearchlightAction::Jump => const { &[Binding::key(Key::Space)] },
            SearchlightAction::Fire => const { &[Binding::mouse(MouseButton::Left)] },
            SearchlightAction::Reload => const { &[Binding::key(Key::R)] },
            SearchlightAction::CheckMagazine => const { &[Binding::key(Key::R).held()] },
            SearchlightAction::Restart => const { &[Binding::key(Key::F8)] },
            SearchlightAction::LeanLeft => const { &[Binding::key(Key::Q)] },
            SearchlightAction::LeanRight => const { &[Binding::key(Key::E)] },
            SearchlightAction::Use => const { &[Binding::key(Key::F)] },
            SearchlightAction::Inventory => {
                const { &[Binding::key(Key::Tab), Binding::key(Key::I)] }
            }
            SearchlightAction::QuickMove => {
                const { &[Binding::key(Key::X).with(Modifiers::SHIFT)] }
            }
            SearchlightAction::Character => const { &[Binding::key(Key::K)] },
            SearchlightAction::Sprint => const { &[Binding::key(Key::Shift)] },
            SearchlightAction::Walk => const { &[Binding::key(Key::Slash)] },
            SearchlightAction::Crouch => const { &[Binding::key(Key::C)] },
            SearchlightAction::Prone => const { &[Binding::key(Key::Z)] },
            SearchlightAction::Aim => const { &[Binding::mouse(MouseButton::Right)] },
            SearchlightAction::Primary => const { &[Binding::key(Key::Digit3)] },
            SearchlightAction::Secondary => const { &[Binding::key(Key::Digit4)] },
            SearchlightAction::Sidearm => const { &[Binding::key(Key::Digit2)] },
            SearchlightAction::LowReady => const { &[Binding::key(Key::Alt)] },
        }
    }

    fn toggleable(self) -> bool {
        matches!(
            self,
            SearchlightAction::LeanLeft
                | SearchlightAction::LeanRight
                | SearchlightAction::Walk
                | SearchlightAction::LowReady
        )
    }
}

/// Look settings from `prefs`. A sensitivity not above zero would freeze or reverse the
/// view, so it falls back to the preferences default; smoothing and invert Y are unaffected.
pub fn look_settings(prefs: &Prefs) -> LookSettings {
    look_from(
        prefs.mouse_sensitivity(),
        prefs.mouse_smoothing(),
        prefs.invert_mouse_y(),
    )
}

/// Look settings from the three values `look_settings` reads, with the same fallback for a
/// sensitivity not above zero.
pub fn look_from(saved: f32, smoothing: bool, invert_y: bool) -> LookSettings {
    let sensitivity = if saved > 0.0 {
        saved
    } else {
        tracing::warn!(
            saved,
            "Mouse sensitivity must be above zero; using the default"
        );
        Prefs::default().mouse_sensitivity()
    };
    LookSettings {
        look_per_count: source_look_per_count(sensitivity),
        smoothing,
        invert_y,
        acceleration: 0.0,
    }
}

/// The mode `action` starts in.
pub fn default_mode(action: SearchlightAction) -> ActionMode {
    match action {
        SearchlightAction::LowReady | SearchlightAction::Walk => ActionMode::Toggle,
        _ => ActionMode::Hold,
    }
}

/// The bindings the `[bindings]` section and the `[action_modes]` section describe, each unusable
/// line logged as a warning and left at its default.
pub fn load_bindings(
    bindings: &BTreeMap<String, String>,
    modes: &BTreeMap<String, String>,
) -> ActionBindings<SearchlightAction> {
    let (mut loaded, warnings) = ActionBindings::load(bindings);
    for warning in warnings {
        tracing::warn!(?warning, "bindings");
    }
    for &action in SearchlightAction::ALL {
        let saved = modes.get(action.name()).and_then(|v| ActionMode::parse(v));
        if saved.is_none() {
            loaded.set_mode(action, default_mode(action));
        }
    }
    for warning in loaded.load_modes(modes) {
        tracing::warn!(?warning, "action mode");
    }
    loaded
}

/// The action map for `bindings`, with mouse look following `prefs`.
pub fn build_action_map(
    bindings: ActionBindings<SearchlightAction>,
    prefs: &Prefs,
) -> ActionMap<SearchlightAction> {
    let look = look_settings(prefs);
    let mut map = ActionMap::new(bindings, look.look_per_count);
    map.set_look(look);
    map
}

/// What the inventory screen asks of the sim for one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventoryCommand {
    /// Moves one item between the body, the inventory and the magazine slots.
    Move { from: Source, to: Place },
    /// Wears the rig or backpack at index `from` of the inventory.
    Wear { from: usize },
    /// Loads the magazine at `magazine` (the inventory or a rig slot) from the ammo box at
    /// index `from` of the inventory, one round per load time, until the magazine is full, the
    /// box is empty or another command ends it.
    Load { magazine: Source, from: usize },
    /// Reloads the held rifle with the magazine at `from` (only an inventory source is
    /// accepted), in the normal reload time.
    HandReload { from: Source },
    /// Puts the weapon at `from` (the inventory or the open body's carried items) in its free
    /// slot.
    Equip { from: Source },
    /// Ends the looting and closes the screen.
    Close,
}

/// One tick of player intent: movement plus the weapon edges that began this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SearchlightCommand {
    pub movement: CharacterCommand,
    /// The fire input went down this tick (a semi-auto weapon fires on this alone).
    pub fire: bool,
    /// The fire input is down this tick, pressed or held: a level a full-auto weapon repeats on.
    pub fire_held: bool,
    /// Reload was pressed this tick; on a key that also carries a hold, that is a tap's release.
    pub reload: bool,
    /// Check magazine was pressed this tick; on a key that also carries a hold, that is a tap's release.
    pub check: bool,
    /// The restart input went down this tick.
    pub restart: bool,
    /// God mode is on: a level, carried on every tick like a pause.
    pub god_mode: bool,
    /// The grade every enemy spawned this tick gets, or `None` for the normal grade: a level,
    /// carried on every tick. A host action like `god_mode`: once commands are per player
    /// slot, only slot 0's is read.
    pub forced_grade: Option<Grade>,
    /// Simple is on: shots are hitscan, not rounds in flight. A host level like `god_mode`.
    pub simple: bool,
    /// How hard gravity pulls on rounds, as a multiple of standard gravity. A host level like
    /// `god_mode`.
    pub round_gravity: GravityScale,
    /// Ticks one round takes to load, from the load-time setting. A host level like
    /// `round_gravity`. `None` means none is set and the sim's config applies.
    pub load_ticks: Option<u32>,
    /// The side the player holds a lean toward, after key resolution.
    pub lean: Option<LeanSide>,
    /// The sprint input is held: a level, read every tick, not a press edge.
    pub sprint: bool,
    /// Walk is on, after its key's mode: a level, read every tick, that holds any move to the
    /// walk speed and masks sprint.
    pub walk: bool,
    /// The crouch input went down this tick: a press edge, which the sim turns into the stance
    /// the player wants.
    pub crouch: bool,
    /// The prone input went down this tick: a press edge, like `crouch`.
    pub prone: bool,
    /// The use input went down this tick.
    pub use_pressed: bool,
    /// What the inventory screen asks of the sim this tick, at most one.
    pub inventory: Option<InventoryCommand>,
    /// The weapon slot a key pressed this tick asks to take in hand.
    pub switch: Option<WeaponSlot>,
    /// The carry request the low-ready key made this tick, after its mode.
    pub low_ready: Option<CarryRequest>,
    /// The player holds aim down sights: a level, read every tick.
    pub aiming: bool,
}

/// The lean side held this tick: a side pressed this tick wins (right on a same-tick tie),
/// otherwise `previous` while it is still held, otherwise whichever side is held.
pub fn resolve_lean(
    frame: &ActionFrame<SearchlightAction>,
    previous: Option<LeanSide>,
) -> Option<LeanSide> {
    let action = |side| match side {
        LeanSide::Left => SearchlightAction::LeanLeft,
        LeanSide::Right => SearchlightAction::LeanRight,
    };
    let pressed = |side: &LeanSide| frame.pressed(action(*side));
    let held = |side: &LeanSide| {
        let action = action(*side);
        frame.held(action) || frame.pressed(action)
    };
    let sides = [LeanSide::Right, LeanSide::Left];
    sides
        .into_iter()
        .find(pressed)
        .or(previous.filter(held))
        .or_else(|| sides.into_iter().find(held))
}

/// `look` scaled by `scale`, the one place aim's look scale is applied so the command and the
/// camera cannot drift apart.
pub fn scale_look((look_x, look_y): (f32, f32), scale: f32) -> (f32, f32) {
    (look_x * scale, look_y * scale)
}

/// Yaw and pitch deltas for a look. Mouse motion is right- and down-positive; positive yaw
/// turns left and positive pitch looks up.
///
/// The one mapping, shared by the command and the camera so a tick lands where the frame drew.
pub fn look_to_turn((look_x, look_y): (f32, f32)) -> (f32, f32) {
    (-look_x, -look_y)
}

impl SearchlightCommand {
    /// The command for the tick `frame` describes.
    pub fn from_frame(frame: &ActionFrame<SearchlightAction>) -> Self {
        let axis = |positive, negative| {
            f32::from(u8::from(frame.held(positive))) - f32::from(u8::from(frame.held(negative)))
        };
        let (yaw_delta, pitch_delta) = look_to_turn(frame.look());
        Self {
            movement: CharacterCommand {
                forward: axis(SearchlightAction::MoveForward, SearchlightAction::MoveBack),
                right: axis(SearchlightAction::MoveRight, SearchlightAction::MoveLeft),
                yaw_delta,
                pitch_delta,
                // A tap shorter than one tick still jumps.
                jump: frame.held(SearchlightAction::Jump) || frame.pressed(SearchlightAction::Jump),
                ..CharacterCommand::default()
            },
            fire: frame.pressed(SearchlightAction::Fire),
            // A tap shorter than one tick still fires.
            fire_held: frame.held(SearchlightAction::Fire)
                || frame.pressed(SearchlightAction::Fire),
            reload: frame.pressed(SearchlightAction::Reload),
            check: frame.pressed(SearchlightAction::CheckMagazine),
            restart: frame.pressed(SearchlightAction::Restart),
            god_mode: false,
            forced_grade: None,
            simple: false,
            round_gravity: GravityScale::default(),
            load_ticks: None,
            lean: None,
            sprint: frame.held(SearchlightAction::Sprint),
            walk: false,
            crouch: frame.pressed(SearchlightAction::Crouch),
            prone: frame.pressed(SearchlightAction::Prone),
            use_pressed: frame.pressed(SearchlightAction::Use),
            inventory: None,
            switch: WeaponSlot::ALL
                .into_iter()
                .find(|slot| frame.pressed(switch_action(*slot))),
            low_ready: None,
            aiming: false,
        }
    }
}

/// The action that takes `slot` in hand.
fn switch_action(slot: WeaponSlot) -> SearchlightAction {
    match slot {
        WeaponSlot::Primary => SearchlightAction::Primary,
        WeaponSlot::Secondary => SearchlightAction::Secondary,
        WeaponSlot::Sidearm => SearchlightAction::Sidearm,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use moho_input::action_map::ActionMap;
    use moho_input::bindings::{ActionBindings, ActionMode, Input, Modifiers};

    use super::*;
    use crate::test_support::press;

    const NONE: Modifiers = Modifiers::NONE;

    const FRAME: std::time::Duration = std::time::Duration::from_millis(16);

    fn fresh_map() -> ActionMap<SearchlightAction> {
        let (bindings, warnings) = ActionBindings::load(&BTreeMap::new());
        assert!(warnings.is_empty());
        ActionMap::new(bindings, 1.0)
    }

    fn release(map: &mut ActionMap<SearchlightAction>, action: SearchlightAction) {
        match action.default_bindings()[0].input {
            Input::Key(key) => map.key(key, false),
            Input::Mouse(button) => map.mouse_button(button, false),
            Input::Pad(_) => panic!("pad binding"),
        }
    }

    #[test]
    fn every_action_has_a_distinct_name_and_a_binding() {
        for &action in SearchlightAction::ALL {
            assert!(!action.default_bindings().is_empty(), "{action:?}");
        }
        let mut names: Vec<_> = SearchlightAction::ALL.iter().map(|a| a.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SearchlightAction::ALL.len());
    }

    #[test]
    fn move_keys_become_axes_and_opposites_cancel() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::MoveForward);
        press(&mut map, SearchlightAction::MoveRight);

        let both = SearchlightCommand::from_frame(&map.end_tick());
        press(&mut map, SearchlightAction::MoveBack);
        press(&mut map, SearchlightAction::MoveLeft);
        let opposed = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!((both.movement.forward, both.movement.right), (1.0, 1.0));
        assert_eq!(
            (opposed.movement.forward, opposed.movement.right),
            (0.0, 0.0)
        );
    }

    #[test]
    fn back_and_left_are_negative() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::MoveBack);
        press(&mut map, SearchlightAction::MoveLeft);

        let command = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(
            (command.movement.forward, command.movement.right),
            (-1.0, -1.0)
        );
    }

    #[test]
    fn jump_is_held_not_an_edge() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Jump);
        let _first = map.end_tick();

        let held = SearchlightCommand::from_frame(&map.end_tick());

        assert!(held.movement.jump);
    }

    #[test]
    fn a_held_fire_key_sets_fire_held_every_tick() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Fire);

        let pressed = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        let still_held = SearchlightCommand::from_frame(&map.end_tick());
        release(&mut map, SearchlightAction::Fire);
        let released = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(
            [
                pressed.fire_held,
                held.fire_held,
                still_held.fire_held,
                released.fire_held
            ],
            [true, true, true, false]
        );
    }

    #[test]
    fn a_fire_tap_released_within_one_tick_still_fires_and_sets_fire_held() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Fire);
        release(&mut map, SearchlightAction::Fire);

        let frame = map.end_tick();
        let command = SearchlightCommand::from_frame(&frame);

        assert!(!frame.held(SearchlightAction::Fire), "the key is up again");
        assert!(command.fire, "the press edge is kept");
        assert!(
            command.fire_held,
            "a tap shorter than a tick counts as down"
        );
    }

    #[test]
    fn fire_is_semi_auto_on_the_press_edge() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Fire);

        let pressed = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        release(&mut map, SearchlightAction::Fire);
        let released = SearchlightCommand::from_frame(&map.end_tick());
        press(&mut map, SearchlightAction::Fire);
        let again = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(
            [pressed.fire, held.fire, released.fire, again.fire],
            [true, false, false, true]
        );
    }

    #[test]
    fn tap_r_reloads_on_release() {
        let mut map = fresh_map();
        map.key(Key::R, true);
        let down = SearchlightCommand::from_frame(&map.end_tick());

        map.key(Key::R, false);
        let up = SearchlightCommand::from_frame(&map.end_tick());
        let after = SearchlightCommand::from_frame(&map.end_tick());

        assert!(!down.reload && !down.check, "a press alone fires nothing");
        assert!(up.reload && !up.check, "the tap reloads on release");
        assert!(!after.reload && !after.check);
    }

    #[test]
    fn hold_r_checks_the_magazine_and_never_reloads() {
        let mut map = fresh_map();
        map.key(Key::R, true);

        let frames: Vec<_> = (0..18)
            .map(|_| SearchlightCommand::from_frame(&map.end_tick()))
            .collect();
        map.key(Key::R, false);
        let released = SearchlightCommand::from_frame(&map.end_tick());

        assert!(frames[17].check, "the hold checks in tick 18");
        assert!(frames[..17].iter().all(|f| !f.check));
        assert!(frames.iter().all(|f| !f.reload));
        assert!(!released.reload && !released.check);
    }

    #[test]
    fn c_does_not_check_the_magazine() {
        let mut map = fresh_map();
        map.key(Key::C, true);
        let tap_down = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::C, false);
        let tap_up = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::C, true);
        let frames: Vec<_> = (0..20)
            .map(|_| SearchlightCommand::from_frame(&map.end_tick()))
            .collect();
        map.key(Key::C, false);
        let released = SearchlightCommand::from_frame(&map.end_tick());

        assert!(
            !tap_down.check && !tap_up.check && !tap_up.reload,
            "tapping C does nothing"
        );
        assert!(
            frames.iter().all(|f| !f.check && !f.reload),
            "holding C does nothing"
        );
        assert!(
            !released.check && !released.reload,
            "releasing a held C does nothing"
        );
    }

    #[test]
    fn a_saved_check_gear_line_warns_and_leaves_the_other_bindings_alone() {
        let saved = BTreeMap::from([
            ("check_gear".to_owned(), "hold c".to_owned()),
            ("reload".to_owned(), "T".to_owned()),
        ]);

        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&saved);

        let names: Vec<_> = warnings.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["check_gear"]);
        assert_eq!(
            bindings.get(SearchlightAction::Reload),
            [Binding::key(Key::T)]
        );
        assert_eq!(
            bindings.get(SearchlightAction::CheckMagazine),
            [Binding::key(Key::R).held()]
        );
    }

    #[test]
    fn a_saved_check_magazine_c_still_checks_on_a_tap() {
        let saved = BTreeMap::from([("check_magazine".to_owned(), "C".to_owned())]);
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&saved);
        let mut map = ActionMap::<SearchlightAction>::new(bindings, 1.0);
        map.key(Key::C, true);
        let down = SearchlightCommand::from_frame(&map.end_tick());

        map.key(Key::C, false);
        let up = SearchlightCommand::from_frame(&map.end_tick());

        assert!(warnings.is_empty());
        assert!(
            down.check && !down.reload,
            "with no hold on C the tap checks on the press"
        );
        assert!(!up.check, "and does not check again on release");
    }

    #[test]
    fn only_crouch_binds_c_by_default() {
        for action in SearchlightAction::ALL {
            let binds_c = action
                .default_bindings()
                .iter()
                .any(|b| b.input == Input::Key(Key::C));

            assert_eq!(
                binds_c,
                *action == SearchlightAction::Crouch,
                "{action:?} on C by default"
            );
        }
    }

    #[test]
    fn mouse_motion_turns_and_pitches_with_up_positive() {
        let mut map = fresh_map();
        map.mouse_motion(0.0, 10.0);
        map.sample_frame(FRAME);

        let down = SearchlightCommand::from_frame(&map.end_tick());
        map.mouse_motion(10.0, 0.0);
        map.sample_frame(FRAME);
        let sideways = SearchlightCommand::from_frame(&map.end_tick());

        assert!(down.movement.pitch_delta < 0.0, "{down:?}");
        assert_eq!(down.movement.yaw_delta, 0.0);
        assert!(sideways.movement.yaw_delta != 0.0, "{sideways:?}");
        assert_eq!(sideways.movement.pitch_delta, 0.0);
    }

    #[test]
    fn f8_is_bound_to_restart() {
        let (bindings, warnings) = ActionBindings::load(&BTreeMap::new());
        assert!(warnings.is_empty());
        let mut map = ActionMap::<SearchlightAction>::new(bindings, 1.0);
        map.key(Key::F8, true);

        let pressed = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::F8, false);
        let released = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::F8, true);
        let again = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::F8, false);
        map.key(Key::Enter, true);
        let enter = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(
            SearchlightAction::Restart.default_bindings(),
            [Binding::key(Key::F8)]
        );
        assert!(!enter.restart);
        assert!(SearchlightAction::ALL.contains(&SearchlightAction::Restart));
        assert_eq!(
            [
                pressed.restart,
                held.restart,
                released.restart,
                again.restart
            ],
            [true, false, false, true]
        );
        assert!(!pressed.fire && !pressed.reload && !pressed.check);
    }

    #[test]
    fn use_defaults_to_f_and_sets_use_pressed_on_its_press() {
        let mut map = fresh_map();
        map.key(Key::F, true);

        let pressed = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::F, false);
        let released = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::F, true);
        let again = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::F, false);
        map.key(Key::Q, true);
        map.key(Key::E, true);
        let lean_keys = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(SearchlightAction::Use.name(), "use");
        assert_eq!(
            SearchlightAction::Use.default_bindings(),
            [Binding::key(Key::F)]
        );
        assert!(SearchlightAction::ALL.contains(&SearchlightAction::Use));
        assert_eq!(
            [
                pressed.use_pressed,
                held.use_pressed,
                released.use_pressed,
                again.use_pressed
            ],
            [true, false, false, true]
        );
        assert!(!lean_keys.use_pressed, "Q and E are lean, not use");
        assert!(!pressed.fire && !pressed.reload && !pressed.check && !pressed.restart);
    }

    #[test]
    fn aim_is_named_aim_and_defaults_to_right_mouse() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
        let mut map = fresh_map();
        map.mouse_button(MouseButton::Right, true);

        let down = map.end_tick();
        let held = map.end_tick();
        map.mouse_button(MouseButton::Right, false);
        let up = map.end_tick();

        assert_eq!(SearchlightAction::Aim.name(), "aim");
        assert_eq!(
            SearchlightAction::Aim.default_bindings(),
            [Binding::mouse(MouseButton::Right)]
        );
        assert!(SearchlightAction::ALL.contains(&SearchlightAction::Aim));
        assert_eq!(warnings, vec![]);
        assert_eq!(
            bindings.get(SearchlightAction::Aim),
            [Binding::mouse(MouseButton::Right)]
        );
        assert_eq!(
            [
                down.held(SearchlightAction::Aim),
                held.held(SearchlightAction::Aim),
                up.held(SearchlightAction::Aim)
            ],
            [true, true, false]
        );
        assert!(!SearchlightCommand::from_frame(&down).fire);
    }

    #[test]
    fn the_character_screen_is_named_character_and_defaults_to_k() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());

        assert_eq!(SearchlightAction::Character.name(), "character");
        assert_eq!(
            SearchlightAction::Character.default_bindings(),
            [Binding::key(Key::K)]
        );
        assert!(SearchlightAction::ALL.contains(&SearchlightAction::Character));
        assert_eq!(warnings, vec![]);
        assert_eq!(
            bindings.get(SearchlightAction::Character),
            [Binding::key(Key::K)]
        );
    }

    #[test]
    fn searchlight_default_bindings_name_no_protected_key() {
        let protected = [
            Key::Enter,
            Key::Escape,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ];

        for &action in SearchlightAction::ALL {
            for binding in action.default_bindings() {
                let on_protected_key = protected
                    .iter()
                    .any(|&key| binding.input == Input::Key(key) && binding.modifiers == NONE);
                assert!(!on_protected_key, "{}: {}", action.name(), binding.name());
                assert!(!binding.is_protected(), "{}", action.name());
            }
        }
        let (bindings, _) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
        let (_, warnings) = ActionBindings::<SearchlightAction>::load(&bindings.to_section());
        assert_eq!(warnings, vec![]);
    }

    #[test]
    fn a_command_starts_with_god_mode_off() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Fire);

        let sampled = SearchlightCommand::from_frame(&map.end_tick());

        assert!(!sampled.god_mode);
        assert!(!SearchlightCommand::default().god_mode);
    }

    #[test]
    fn a_command_starts_with_simple_off_and_round_gravity_1() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Fire);

        let sampled = SearchlightCommand::from_frame(&map.end_tick());

        let one = GravityScale::new(1.0).unwrap();
        assert!(!sampled.simple);
        assert_eq!(sampled.round_gravity, one);
        assert!(!SearchlightCommand::default().simple);
        assert_eq!(SearchlightCommand::default().round_gravity, one);
    }

    #[test]
    fn an_idle_tick_is_an_empty_command() {
        let mut map = fresh_map();

        let command = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(command, SearchlightCommand::default());
    }

    /// Ends the tick on `map` and resolves its lean against `previous`.
    fn lean_after(
        map: &mut ActionMap<SearchlightAction>,
        previous: Option<LeanSide>,
    ) -> Option<LeanSide> {
        resolve_lean(&map.end_tick(), previous)
    }

    #[test]
    fn a_lean_key_alone_leans_to_its_side_while_held_and_stops_on_release() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        let down = lean_after(&mut map, None);
        let held = lean_after(&mut map, down);
        release(&mut map, SearchlightAction::LeanLeft);
        let up = lean_after(&mut map, held);
        press(&mut map, SearchlightAction::LeanRight);
        let right = lean_after(&mut map, up);

        assert_eq!(
            [down, held, up, right],
            [
                Some(LeanSide::Left),
                Some(LeanSide::Left),
                None,
                Some(LeanSide::Right)
            ]
        );
    }

    #[test]
    fn no_lean_key_means_no_lean_even_after_a_lean() {
        let mut map = fresh_map();

        let idle = lean_after(&mut map, Some(LeanSide::Left));

        assert_eq!(idle, None);
    }

    #[test]
    fn a_key_already_held_with_no_previous_side_still_leans() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        let _first = map.end_tick();

        let held = lean_after(&mut map, None);

        assert_eq!(held, Some(LeanSide::Left));
    }

    #[test]
    fn pressing_e_while_q_is_held_leans_right() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        let left = lean_after(&mut map, None);
        press(&mut map, SearchlightAction::LeanRight);

        let both = lean_after(&mut map, left);
        let still = lean_after(&mut map, both);

        assert_eq!(left, Some(LeanSide::Left));
        assert_eq!(both, Some(LeanSide::Right));
        assert_eq!(still, Some(LeanSide::Right));
    }

    #[test]
    fn pressing_q_while_e_is_held_leans_left() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanRight);
        let right = lean_after(&mut map, None);
        press(&mut map, SearchlightAction::LeanLeft);

        let both = lean_after(&mut map, right);

        assert_eq!(both, Some(LeanSide::Left));
    }

    #[test]
    fn releasing_e_with_q_still_held_leans_left() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        let left = lean_after(&mut map, None);
        press(&mut map, SearchlightAction::LeanRight);
        let right = lean_after(&mut map, left);
        release(&mut map, SearchlightAction::LeanRight);

        let back = lean_after(&mut map, right);
        let steady = lean_after(&mut map, back);

        assert_eq!(right, Some(LeanSide::Right));
        assert_eq!(back, Some(LeanSide::Left));
        assert_eq!(steady, Some(LeanSide::Left));
    }

    #[test]
    fn a_lean_tap_shorter_than_a_tick_leans_that_tick_only() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        release(&mut map, SearchlightAction::LeanLeft);

        let tapped = lean_after(&mut map, None);
        let next = lean_after(&mut map, tapped);

        assert_eq!(tapped, Some(LeanSide::Left));
        assert_eq!(next, None);
    }

    #[test]
    fn q_and_e_pressed_on_one_tick_lean_right() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        press(&mut map, SearchlightAction::LeanRight);

        let tied = lean_after(&mut map, None);

        assert_eq!(tied, Some(LeanSide::Right));
    }

    #[test]
    fn both_keys_held_with_no_previous_side_lean_right() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::LeanLeft);
        press(&mut map, SearchlightAction::LeanRight);
        let _first = map.end_tick();

        let held = lean_after(&mut map, None);

        assert_eq!(held, Some(LeanSide::Right));
    }

    fn map_with_lean_left(mode: ActionMode) -> ActionMap<SearchlightAction> {
        let (mut bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
        assert!(warnings.is_empty());
        bindings.set_mode(SearchlightAction::LeanLeft, mode);
        ActionMap::new(bindings, 1.0)
    }

    /// The lean after a press, after its release, after a second press and after its release.
    fn lean_over_two_taps(mode: ActionMode) -> [Option<LeanSide>; 4] {
        let mut map = map_with_lean_left(mode);
        press(&mut map, SearchlightAction::LeanLeft);
        let down = lean_after(&mut map, None);
        release(&mut map, SearchlightAction::LeanLeft);
        let up = lean_after(&mut map, down);
        press(&mut map, SearchlightAction::LeanLeft);
        let down_again = lean_after(&mut map, up);
        release(&mut map, SearchlightAction::LeanLeft);
        let up_again = lean_after(&mut map, down_again);
        [down, up, down_again, up_again]
    }

    #[test]
    fn lean_is_held_unless_set_to_toggle() {
        let (fresh, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());

        let held = lean_over_two_taps(ActionMode::Hold);
        let toggled = lean_over_two_taps(ActionMode::Toggle);

        assert!(warnings.is_empty());
        assert_eq!(fresh.mode(SearchlightAction::LeanLeft), ActionMode::Hold);
        assert_eq!(fresh.mode(SearchlightAction::LeanRight), ActionMode::Hold);
        assert_eq!(
            held,
            [Some(LeanSide::Left), None, Some(LeanSide::Left), None],
            "held, the lean ends on every release"
        );
        assert_eq!(
            toggled,
            [Some(LeanSide::Left), Some(LeanSide::Left), None, None],
            "toggled, one press holds the lean and the next ends it"
        );
    }

    #[test]
    fn only_the_leans_are_toggleable() {
        let toggleable: Vec<SearchlightAction> = SearchlightAction::ALL
            .iter()
            .copied()
            .filter(|action| action.toggleable())
            .collect();

        assert_eq!(
            toggleable,
            [
                SearchlightAction::LeanLeft,
                SearchlightAction::LeanRight,
                SearchlightAction::Walk,
                SearchlightAction::LowReady
            ]
        );
    }

    #[test]
    fn sprint_is_named_sprint_and_binds_plain_shift_held_by_default() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());

        assert_eq!(SearchlightAction::Sprint.name(), "sprint");
        assert_eq!(
            SearchlightAction::Sprint.default_bindings(),
            [Binding::key(Key::Shift)],
            "the plain key: a long-press trigger would not be a held level"
        );
        assert!(SearchlightAction::ALL.contains(&SearchlightAction::Sprint));
        assert_eq!(warnings, vec![]);
        assert_eq!(bindings.mode(SearchlightAction::Sprint), ActionMode::Hold);
    }

    #[test]
    fn sprint_is_a_held_level_on_the_command_not_an_edge() {
        let mut map = fresh_map();
        map.key(Key::Shift, true);

        let down = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::Shift, false);
        let up = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!([down.sprint, held.sprint, up.sprint], [true, true, false]);
    }

    #[test]
    fn holding_shift_with_a_move_key_still_moves_forward_and_sprints() {
        let mut map = fresh_map();
        map.key(Key::Shift, true);
        press(&mut map, SearchlightAction::MoveForward);

        let command = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(command.movement.forward, 1.0);
        assert!(command.sprint);
        assert!(!command.fire && !command.reload && !command.check);
    }

    #[test]
    fn c_crouches_by_default() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
        let mut map = fresh_map();
        map.key(Key::C, true);

        let down = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(SearchlightAction::Crouch.name(), "crouch");
        assert_eq!(warnings, vec![]);
        assert_eq!(
            bindings.get(SearchlightAction::Crouch),
            [Binding::key(Key::C)]
        );
        assert!(down.crouch, "pressing C crouches");
        assert!(!down.check && !down.reload, "C does not touch the magazine");
    }

    #[test]
    fn crouch_is_a_press_edge_on_the_command_not_a_level() {
        let mut map = fresh_map();
        map.key(Key::C, true);

        let down = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::C, false);
        let up = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!([down.crouch, held.crouch, up.crouch], [true, false, false]);
    }

    #[test]
    fn z_goes_prone_by_default() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
        let mut map = fresh_map();
        map.key(Key::Z, true);

        let down = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(SearchlightAction::Prone.name(), "prone");
        assert_eq!(warnings, vec![]);
        assert_eq!(
            bindings.get(SearchlightAction::Prone),
            [Binding::key(Key::Z)]
        );
        assert!(down.prone, "pressing Z goes prone");
        assert!(!down.crouch, "Z does not crouch");
    }

    #[test]
    fn only_prone_binds_z_by_default() {
        for action in SearchlightAction::ALL {
            let binds_z = action
                .default_bindings()
                .iter()
                .any(|b| b.input == Input::Key(Key::Z));

            assert_eq!(
                binds_z,
                *action == SearchlightAction::Prone,
                "{action:?} on Z by default"
            );
        }
    }

    #[test]
    fn prone_is_a_press_edge_on_the_command_not_a_level() {
        let mut map = fresh_map();
        map.key(Key::Z, true);

        let down = SearchlightCommand::from_frame(&map.end_tick());
        let held = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::Z, false);
        let up = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!([down.prone, held.prone, up.prone], [true, false, false]);
    }

    const WEAPON_KEYS: [(SearchlightAction, &str, Key, WeaponSlot); 3] = [
        (
            SearchlightAction::Primary,
            "primary",
            Key::Digit3,
            WeaponSlot::Primary,
        ),
        (
            SearchlightAction::Secondary,
            "secondary",
            Key::Digit4,
            WeaponSlot::Secondary,
        ),
        (
            SearchlightAction::Sidearm,
            "sidearm",
            Key::Digit2,
            WeaponSlot::Sidearm,
        ),
    ];

    #[test]
    fn the_weapon_actions_are_named_and_default_to_the_keys_2_3_and_4() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());

        assert_eq!(warnings, vec![]);
        for (action, name, key, _) in WEAPON_KEYS {
            assert_eq!(action.name(), name);
            assert_eq!(action.default_bindings(), [Binding::key(key)], "{name}");
            assert!(SearchlightAction::ALL.contains(&action), "{name} is listed");
            assert_eq!(bindings.get(action), [Binding::key(key)], "{name}");
        }
    }

    #[test]
    fn a_weapon_key_sets_the_switch_on_its_press_only() {
        for (_, name, key, slot) in WEAPON_KEYS {
            let mut map = fresh_map();
            map.key(key, true);

            let down = SearchlightCommand::from_frame(&map.end_tick());
            let held = SearchlightCommand::from_frame(&map.end_tick());
            map.key(key, false);
            let up = SearchlightCommand::from_frame(&map.end_tick());

            assert_eq!(down.switch, Some(slot), "{name} pressed");
            assert_eq!(
                [held.switch, up.switch],
                [None, None],
                "{name} held, released"
            );
            assert!(
                !down.fire && !down.reload && down.inventory.is_none(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_weapon_key_can_be_rebound_and_the_old_key_stops_switching() {
        let saved = BTreeMap::from([("sidearm".to_owned(), "G".to_owned())]);
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&saved);
        let mut map = ActionMap::<SearchlightAction>::new(bindings, 1.0);

        map.key(Key::G, true);
        let on_g = SearchlightCommand::from_frame(&map.end_tick());
        map.key(Key::G, false);
        map.key(Key::Digit2, true);
        let on_two = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(warnings, vec![]);
        assert_eq!(on_g.switch, Some(WeaponSlot::Sidearm));
        assert_eq!(on_two.switch, None);
    }

    #[test]
    fn no_other_default_binding_uses_a_weapon_key() {
        for action in SearchlightAction::ALL {
            let on_a_digit = action.default_bindings().iter().any(|binding| {
                [Key::Digit2, Key::Digit3, Key::Digit4]
                    .iter()
                    .any(|&key| binding.input == Input::Key(key))
            });

            assert_eq!(
                on_a_digit,
                WEAPON_KEYS.iter().any(|(weapon, ..)| weapon == action),
                "{action:?}"
            );
        }
    }

    const PLAYING: &[SearchlightState] = &[SearchlightState::Playing];
    const BOTH: &[SearchlightState] = &[SearchlightState::Playing, SearchlightState::Container];
    const CONTAINER: &[SearchlightState] = &[SearchlightState::Container];

    /// The states each action acts in, written out, not read from `states()`.
    const STATE_TABLE: [(SearchlightAction, &[SearchlightState]); 24] = [
        (SearchlightAction::MoveForward, PLAYING),
        (SearchlightAction::MoveBack, PLAYING),
        (SearchlightAction::MoveLeft, PLAYING),
        (SearchlightAction::MoveRight, PLAYING),
        (SearchlightAction::Jump, PLAYING),
        (SearchlightAction::Fire, PLAYING),
        (SearchlightAction::Reload, PLAYING),
        (SearchlightAction::CheckMagazine, PLAYING),
        (SearchlightAction::Restart, PLAYING),
        (SearchlightAction::LeanLeft, PLAYING),
        (SearchlightAction::LeanRight, PLAYING),
        (SearchlightAction::Use, BOTH),
        (SearchlightAction::Inventory, BOTH),
        (SearchlightAction::QuickMove, CONTAINER),
        (SearchlightAction::Character, PLAYING),
        (SearchlightAction::Sprint, PLAYING),
        (SearchlightAction::Walk, PLAYING),
        (SearchlightAction::Crouch, PLAYING),
        (SearchlightAction::Prone, PLAYING),
        (SearchlightAction::Aim, PLAYING),
        (SearchlightAction::Primary, PLAYING),
        (SearchlightAction::Secondary, PLAYING),
        (SearchlightAction::Sidearm, PLAYING),
        (SearchlightAction::LowReady, BOTH),
    ];

    #[test]
    fn r_reloads_in_playing_and_does_nothing_in_container() {
        let mut playing = fresh_map();
        playing.key(Key::R, true);
        let _down = playing.end_tick();
        playing.key(Key::R, false);
        let tapped = SearchlightCommand::from_frame(&playing.end_tick());
        let mut container = fresh_map();
        container.set_state(SearchlightState::Container);
        container.key(Key::R, true);
        let mut container_frames = vec![SearchlightCommand::from_frame(&container.end_tick())];
        container_frames
            .extend((0..18).map(|_| SearchlightCommand::from_frame(&container.end_tick())));
        container.key(Key::R, false);
        container_frames.push(SearchlightCommand::from_frame(&container.end_tick()));
        let mut tapped_in_container = fresh_map();
        tapped_in_container.set_state(SearchlightState::Container);
        tapped_in_container.key(Key::R, true);
        let _down = tapped_in_container.end_tick();
        tapped_in_container.key(Key::R, false);
        container_frames.push(SearchlightCommand::from_frame(
            &tapped_in_container.end_tick(),
        ));

        assert!(tapped.reload, "R reloads in play");
        assert!(
            container_frames.iter().all(|f| !f.reload && !f.check),
            "R neither reloads nor checks the magazine over a container: {container_frames:?}"
        );
    }

    #[test]
    fn inventory_rebound_opens_in_both_states() {
        let saved = BTreeMap::from([("inventory".to_owned(), "Y".to_owned())]);
        let mut map = build_action_map(load_bindings(&saved, &BTreeMap::new()), &Prefs::default());
        map.key(Key::Y, true);
        let in_playing = map.end_tick();
        map.key(Key::Y, false);
        let _up = map.end_tick();
        map.set_state(SearchlightState::Container);
        map.key(Key::Y, true);
        let in_container = map.end_tick();

        assert!(in_playing.pressed(SearchlightAction::Inventory));
        assert!(in_container.pressed(SearchlightAction::Inventory));
    }

    #[test]
    fn a_bindings_section_saved_before_states_loads_unchanged() {
        let saved: [(&str, &str, &[Key]); 23] = [
            ("move_forward", "A", &[Key::A]),
            ("move_back", "B", &[Key::B]),
            ("move_left", "C", &[Key::C]),
            ("move_right", "D", &[Key::D]),
            ("jump", "E", &[Key::E]),
            ("fire", "F", &[Key::F]),
            ("reload", "G", &[Key::G]),
            ("check_magazine", "H", &[Key::H]),
            ("restart", "I", &[Key::I]),
            ("lean_left", "J", &[Key::J]),
            ("lean_right", "K", &[Key::K]),
            ("use", "L", &[Key::L]),
            ("inventory", "M, N", &[Key::M, Key::N]),
            ("quick_move", "Y", &[Key::Y]),
            ("character", "O", &[Key::O]),
            ("sprint", "P", &[Key::P]),
            ("walk", "W", &[Key::W]),
            ("crouch", "Q", &[Key::Q]),
            ("prone", "R", &[Key::R]),
            ("aim", "S", &[Key::S]),
            ("primary", "T", &[Key::T]),
            ("secondary", "U", &[Key::U]),
            ("sidearm", "V", &[Key::V]),
        ];
        let section: BTreeMap<String, String> = saved
            .iter()
            .map(|(name, text, _)| ((*name).to_owned(), (*text).to_owned()))
            .collect();

        let loaded = load_bindings(&section, &BTreeMap::new());

        for (action, (name, _, keys)) in SearchlightAction::ALL.iter().zip(saved) {
            let expected: Vec<Binding> = keys.iter().map(|&key| Binding::key(key)).collect();
            assert_eq!(action.name(), name);
            assert_eq!(loaded.get(*action), expected, "{name}");
        }
    }

    #[test]
    fn each_action_names_the_states_it_acts_in() {
        for (action, states) in STATE_TABLE {
            assert_eq!(action.states(), states, "{action:?}");
        }
        let two_state: Vec<SearchlightAction> = STATE_TABLE
            .iter()
            .filter(|(_, states)| states.len() == 2)
            .map(|(action, _)| *action)
            .collect();
        assert_eq!(
            two_state,
            [
                SearchlightAction::Use,
                SearchlightAction::Inventory,
                SearchlightAction::LowReady
            ]
        );
        assert_eq!(STATE_TABLE.len(), SearchlightAction::ALL.len());
    }

    #[test]
    fn use_acts_in_a_container_so_its_key_cannot_be_given_to_a_dead_key() {
        let mut map = fresh_map();
        map.set_state(SearchlightState::Container);
        map.key(Key::F, true);

        let frame = map.end_tick();

        assert_eq!(
            SearchlightAction::Use.states(),
            [SearchlightState::Playing, SearchlightState::Container]
        );
        assert!(frame.pressed(SearchlightAction::Use));
    }

    #[test]
    fn quick_move_is_shift_x_and_acts_only_over_a_container() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
        let shift_x = Binding::key(Key::X).with(Modifiers::SHIFT);
        let chord = |state| {
            let mut map = fresh_map();
            map.set_state(state);
            map.key(Key::Shift, true);
            map.key(Key::X, true);
            map.end_tick()
        };
        let mut plain_x = fresh_map();
        plain_x.set_state(SearchlightState::Container);
        plain_x.key(Key::X, true);

        let over_a_container = chord(SearchlightState::Container);
        let in_play = chord(SearchlightState::Playing);
        let plain = plain_x.end_tick();

        assert_eq!(warnings, vec![]);
        assert_eq!(SearchlightAction::QuickMove.name(), "quick_move");
        assert_eq!(SearchlightAction::QuickMove.default_bindings(), [shift_x]);
        assert_eq!(bindings.get(SearchlightAction::QuickMove), [shift_x]);
        assert_eq!(
            SearchlightAction::QuickMove.states(),
            [SearchlightState::Container]
        );
        assert!(over_a_container.pressed(SearchlightAction::QuickMove));
        assert!(
            !in_play.pressed(SearchlightAction::QuickMove),
            "in play the chord does nothing"
        );
        assert!(
            !plain.pressed(SearchlightAction::QuickMove),
            "plain X is not Quick move"
        );
    }

    #[test]
    fn quick_move_is_listed_right_after_inventory_and_binds_no_other_action_to_shift_x() {
        let all = SearchlightAction::ALL;

        let inventory = all.iter().position(|&a| a == SearchlightAction::Inventory);
        let quick_move = all.iter().position(|&a| a == SearchlightAction::QuickMove);

        assert!(quick_move.is_some(), "Quick move is in ALL");
        assert_eq!(quick_move, inventory.map(|at| at + 1));
        for &other in all {
            let on_x = other
                .default_bindings()
                .iter()
                .any(|b| b.input == Input::Key(Key::X));
            assert_eq!(
                on_x,
                other == SearchlightAction::QuickMove,
                "{other:?} on X by default"
            );
        }
    }

    #[test]
    fn saved_controls_without_a_quick_move_line_get_shift_x() {
        let saved = BTreeMap::from([("reload".to_owned(), "T".to_owned())]);

        let loaded = load_bindings(&saved, &BTreeMap::new());

        assert_eq!(
            loaded.get(SearchlightAction::QuickMove),
            [Binding::key(Key::X).with(Modifiers::SHIFT)]
        );
        assert_eq!(
            loaded.get(SearchlightAction::Reload),
            [Binding::key(Key::T)]
        );
        assert_eq!(loaded.mode(SearchlightAction::QuickMove), ActionMode::Hold);
    }

    #[test]
    fn a_saved_quick_move_chord_loads_and_round_trips_under_its_name() {
        let saved = BTreeMap::from([("quick_move".to_owned(), "Ctrl+M".to_owned())]);

        let loaded = load_bindings(&saved, &BTreeMap::new());

        assert_eq!(
            loaded.get(SearchlightAction::QuickMove),
            [Binding::key(Key::M).with(Modifiers::CTRL)]
        );
        assert_eq!(
            loaded.to_section().get("quick_move").map(String::as_str),
            Some("Ctrl+M")
        );
    }

    /// A map in `state` with `binding`'s input pressed, and the frame of the tick that follows.
    fn frame_after_pressing(
        binding: Binding,
        state: SearchlightState,
    ) -> ActionFrame<SearchlightAction> {
        let mut map = fresh_map();
        map.set_state(state);
        match binding.input {
            Input::Key(key) => map.key(key, true),
            Input::Mouse(button) => map.mouse_button(button, true),
            Input::Pad(_) => panic!("pad binding"),
        }
        map.end_tick()
    }

    #[test]
    fn in_container_the_playing_only_default_keys_do_nothing_and_tab_opens_the_inventory() {
        for &action in SearchlightAction::ALL {
            if action.states().contains(&SearchlightState::Container) {
                continue;
            }
            for &binding in action.default_bindings() {
                let over_container = frame_after_pressing(binding, SearchlightState::Container);
                let in_play = frame_after_pressing(binding, SearchlightState::Playing);

                assert!(
                    !over_container.pressed(action) && !over_container.held(action),
                    "{action:?} on {binding:?} fired over a container"
                );
                let input_is_shared = SearchlightAction::ALL.iter().any(|&other| {
                    other != action
                        && other
                            .default_bindings()
                            .iter()
                            .any(|b| b.input == binding.input)
                });
                if !input_is_shared {
                    assert!(
                        in_play.pressed(action),
                        "{action:?} on {binding:?} fires in play"
                    );
                }
            }
        }

        let tab = frame_after_pressing(Binding::key(Key::Tab), SearchlightState::Container);

        assert!(tab.pressed(SearchlightAction::Inventory));
    }

    #[test]
    fn a_new_map_starts_in_playing() {
        let fresh = fresh_map();
        let built = build_action_map(
            load_bindings(&BTreeMap::new(), &BTreeMap::new()),
            &Prefs::default(),
        );

        assert_eq!(fresh.state(), SearchlightState::Playing);
        assert_eq!(built.state(), SearchlightState::Playing);
    }

    #[test]
    fn the_engines_live_together_answer_matches_the_table() {
        for (a, a_states) in STATE_TABLE {
            for (b, b_states) in STATE_TABLE {
                let overlap = a_states.iter().any(|state| b_states.contains(state));

                assert_eq!(moho_input::live_together(a, b), overlap, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn low_ready_is_bound_to_alt_by_default() {
        let (bindings, warnings) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());

        assert_eq!(warnings, vec![]);
        assert_eq!(SearchlightAction::LowReady.name(), "low_ready");
        assert_eq!(
            SearchlightAction::LowReady.default_bindings(),
            [Binding::key(Key::Alt)]
        );
        assert_eq!(
            bindings.get(SearchlightAction::LowReady),
            [Binding::key(Key::Alt)]
        );
        assert!(SearchlightAction::ALL.contains(&SearchlightAction::LowReady));
        assert_eq!(
            SearchlightAction::LowReady.states(),
            [SearchlightState::Playing, SearchlightState::Container]
        );
        for &other in SearchlightAction::ALL {
            let binds_alt = other
                .default_bindings()
                .iter()
                .any(|b| b.input == Input::Key(Key::Alt));
            assert_eq!(
                binds_alt,
                other == SearchlightAction::LowReady,
                "{other:?} on Alt by default"
            );
        }
    }

    #[test]
    fn b_and_1_are_bound_to_nothing_by_default() {
        let (bindings, _) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());

        for &action in SearchlightAction::ALL {
            for freed in [Key::B, Key::Digit1] {
                let on_freed = |held: &[Binding]| held.iter().any(|b| b.input == Input::Key(freed));

                assert!(
                    !on_freed(action.default_bindings()),
                    "{action:?} defaults to {freed:?}"
                );
                assert!(
                    !on_freed(bindings.get(action)),
                    "{action:?} loads on {freed:?}"
                );
            }
        }
        let mut map = fresh_map();
        map.key(Key::B, true);
        map.key(Key::Digit1, true);
        let frame = map.end_tick();
        let command = SearchlightCommand::from_frame(&frame);
        assert!(
            SearchlightAction::ALL
                .iter()
                .all(|&action| !frame.pressed(action) && !frame.held(action)),
            "B and 1 act on nothing"
        );
        assert_eq!((command.switch, command.low_ready), (None, None));
    }

    #[test]
    fn a_saved_low_ready_key_carries_over() {
        let saved = BTreeMap::from([("low_ready".to_owned(), "B".to_owned())]);
        let bindings = load_bindings(&saved, &BTreeMap::new());
        let mut map = build_action_map(bindings.clone(), &Prefs::default());
        map.key(Key::Alt, true);
        let on_alt = map.end_tick();
        map.key(Key::Alt, false);
        let _up = map.end_tick();
        map.key(Key::B, true);
        let on_b = map.end_tick();

        assert_eq!(
            bindings.get(SearchlightAction::LowReady),
            [Binding::key(Key::B)]
        );
        assert!(!on_alt.pressed(SearchlightAction::LowReady));
        assert!(on_b.pressed(SearchlightAction::LowReady));
    }

    #[test]
    fn walk_is_bound_to_slash_and_defaults_to_toggle() {
        let fresh = load_bindings(&BTreeMap::new(), &BTreeMap::new());

        assert_eq!(
            SearchlightAction::Walk.default_bindings(),
            [Binding::key(Key::Slash)],
            "the key alone, with no secondary"
        );
        assert_eq!(default_mode(SearchlightAction::Walk), ActionMode::Toggle);
        assert_eq!(fresh.mode(SearchlightAction::Walk), ActionMode::Toggle);
    }

    #[test]
    fn walk_is_named_walk() {
        assert_eq!(SearchlightAction::Walk.name(), "walk");
    }

    #[test]
    fn a_saved_hold_for_walk_wins_over_the_toggle_default() {
        let saved_hold = BTreeMap::from([("walk".to_owned(), "hold".to_owned())]);

        let held = load_bindings(&BTreeMap::new(), &saved_hold);

        assert_eq!(held.mode(SearchlightAction::Walk), ActionMode::Hold);
    }

    #[test]
    fn walk_is_listed_right_after_sprint() {
        let all = SearchlightAction::ALL;

        let sprint = all.iter().position(|&a| a == SearchlightAction::Sprint);
        let walk = all.iter().position(|&a| a == SearchlightAction::Walk);

        assert!(walk.is_some(), "Walk is in ALL");
        assert_eq!(walk, sprint.map(|at| at + 1));
    }

    #[test]
    fn no_other_action_binds_slash_by_default() {
        for &other in SearchlightAction::ALL {
            let binds_slash = other
                .default_bindings()
                .iter()
                .any(|b| b.input == Input::Key(Key::Slash));
            if other != SearchlightAction::Walk {
                assert!(!binds_slash, "{other:?} on / by default");
            }
        }
    }

    #[test]
    fn low_ready_defaults_to_toggle_and_a_saved_hold_wins() {
        let none = BTreeMap::new();
        let saved_hold = BTreeMap::from([("low_ready".to_owned(), "hold".to_owned())]);
        let saved_toggle = BTreeMap::from([("low_ready".to_owned(), "toggle".to_owned())]);
        let leans_only = BTreeMap::from([("lean_left".to_owned(), "toggle".to_owned())]);

        let fresh = load_bindings(&none, &none);
        let held = load_bindings(&none, &saved_hold);
        let toggled = load_bindings(&none, &saved_toggle);
        let other_modes_saved = load_bindings(&none, &leans_only);

        assert_eq!(
            default_mode(SearchlightAction::LowReady),
            ActionMode::Toggle
        );
        for &other in SearchlightAction::ALL {
            if other != SearchlightAction::LowReady && other != SearchlightAction::Walk {
                assert_eq!(default_mode(other), ActionMode::Hold, "{other:?}");
                assert_eq!(fresh.mode(other), ActionMode::Hold, "{other:?} loaded");
            }
        }
        assert_eq!(fresh.mode(SearchlightAction::LowReady), ActionMode::Toggle);
        assert_eq!(held.mode(SearchlightAction::LowReady), ActionMode::Hold);
        assert_eq!(
            toggled.mode(SearchlightAction::LowReady),
            ActionMode::Toggle
        );
        assert_eq!(
            other_modes_saved.mode(SearchlightAction::LowReady),
            ActionMode::Toggle,
            "a saved mode for another action does not name low-ready"
        );
        assert_eq!(
            other_modes_saved.mode(SearchlightAction::LeanLeft),
            ActionMode::Toggle
        );
    }

    #[test]
    fn a_saved_hold_for_low_ready_loads_as_hold() {
        let first = load_bindings(&BTreeMap::new(), &BTreeMap::new());
        let saved = first.modes_to_section();
        let mut edited = first.clone();
        edited.set_mode(SearchlightAction::LowReady, ActionMode::Hold);
        let saved_hold = edited.modes_to_section();

        let reloaded = load_bindings(&BTreeMap::new(), &saved_hold);
        let reloaded_toggle = load_bindings(&BTreeMap::new(), &saved);

        assert_eq!(
            saved_hold.get("low_ready").map(String::as_str),
            Some("hold"),
            "the choice is written even though it is not a lean"
        );
        assert_eq!(reloaded.mode(SearchlightAction::LowReady), ActionMode::Hold);
        assert_eq!(
            reloaded_toggle.mode(SearchlightAction::LowReady),
            ActionMode::Toggle
        );
    }

    #[test]
    fn an_unparseable_saved_mode_for_low_ready_loads_as_the_default() {
        let bogus = BTreeMap::from([
            ("low_ready".to_owned(), "bogus".to_owned()),
            ("lean_left".to_owned(), "bogus".to_owned()),
        ]);

        let loaded = load_bindings(&BTreeMap::new(), &bogus);

        assert_eq!(loaded.mode(SearchlightAction::LowReady), ActionMode::Toggle);
        assert_eq!(loaded.mode(SearchlightAction::LeanLeft), ActionMode::Hold);
    }

    #[test]
    fn a_command_starts_with_no_low_ready_request_and_not_aiming() {
        let mut map = fresh_map();
        press(&mut map, SearchlightAction::Fire);

        let sampled = SearchlightCommand::from_frame(&map.end_tick());

        assert_eq!(sampled.low_ready, None);
        assert!(!sampled.aiming);
        assert_eq!(SearchlightCommand::default().low_ready, None);
        assert!(!SearchlightCommand::default().aiming);
    }
}

#[cfg(test)]
mod look_direction_tests {
    use std::collections::BTreeMap;

    use moho_input::action_map::ActionMap;
    use moho_input::bindings::ActionBindings;

    use super::*;

    fn yaw_after_mouse_motion(dx: f64) -> f32 {
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        let mut map = ActionMap::<SearchlightAction>::new(bindings, 1.0);
        map.mouse_motion(dx, 0.0);
        map.sample_frame(std::time::Duration::from_millis(16));
        SearchlightCommand::from_frame(&map.end_tick())
            .movement
            .yaw_delta
    }

    #[test]
    fn moving_the_mouse_right_turns_right_and_left_turns_left() {
        let right = yaw_after_mouse_motion(10.0);
        let left = yaw_after_mouse_motion(-10.0);

        assert!(right < 0.0, "{right}");
        assert!(left > 0.0, "{left}");
    }
}

#[cfg(test)]
mod look_settings_tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    fn prefs_with(mutate: impl FnOnce(&mut Prefs)) -> Prefs {
        let mut prefs = Prefs::default();
        mutate(&mut prefs);
        prefs
    }

    fn map_for(prefs: &Prefs) -> ActionMap<SearchlightAction> {
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        build_action_map(bindings, prefs)
    }

    fn look_after_motion(prefs: &Prefs, dx: f64, dy: f64) -> (f32, f32) {
        let mut map = map_for(prefs);
        map.mouse_motion(dx, dy);
        map.sample_frame(FRAME);
        let command = SearchlightCommand::from_frame(&map.end_tick());
        (command.movement.yaw_delta, command.movement.pitch_delta)
    }

    #[test]
    fn default_prefs_give_the_previous_look() {
        assert_eq!(
            look_settings(&Prefs::default()),
            LookSettings::raw(source_look_per_count(3.0))
        );
    }

    #[test]
    fn higher_sensitivity_turns_further() {
        let faster = prefs_with(|p| *p.mouse_sensitivity_mut() = 6.0);

        let settings = look_settings(&faster);
        let (yaw, _) = look_after_motion(&faster, 10.0, 0.0);
        let (default_yaw, _) = look_after_motion(&Prefs::default(), 10.0, 0.0);

        assert_eq!(settings.look_per_count, source_look_per_count(6.0));
        assert!(settings.look_per_count > source_look_per_count(3.0));
        assert!(yaw.abs() > default_yaw.abs(), "{yaw} vs {default_yaw}");
    }

    #[test]
    fn smoothing_and_invert_y_pass_through_independently() {
        let smooth = look_settings(&prefs_with(|p| *p.mouse_smoothing_mut() = true));
        let inverted = look_settings(&prefs_with(|p| *p.invert_mouse_y_mut() = true));

        assert!(smooth.smoothing && !smooth.invert_y);
        assert!(inverted.invert_y && !inverted.smoothing);
    }

    #[test]
    fn invert_y_negates_vertical_look_only() {
        let inverted = prefs_with(|p| *p.invert_mouse_y_mut() = true);

        let (yaw, pitch) = look_after_motion(&Prefs::default(), 7.0, 5.0);
        let (inv_yaw, inv_pitch) = look_after_motion(&inverted, 7.0, 5.0);

        assert!(yaw != 0.0 && pitch != 0.0);
        assert_eq!(inv_yaw, yaw);
        assert_eq!(inv_pitch, -pitch);
    }

    #[test]
    fn smoothing_eases_the_view() {
        let smooth = prefs_with(|p| *p.mouse_smoothing_mut() = true);

        let (_, raw_pitch) = look_after_motion(&Prefs::default(), 0.0, 10.0);
        let (_, eased_pitch) = look_after_motion(&smooth, 0.0, 10.0);

        assert!(eased_pitch != 0.0, "{eased_pitch}");
        assert!(
            eased_pitch.abs() < raw_pitch.abs(),
            "{eased_pitch} vs {raw_pitch}"
        );
    }

    #[test]
    fn non_positive_sensitivity_uses_the_default() {
        for bad in [0.0, -1.0] {
            let prefs = prefs_with(|p| {
                *p.mouse_sensitivity_mut() = bad;
                *p.mouse_smoothing_mut() = true;
                *p.invert_mouse_y_mut() = true;
            });

            assert_eq!(
                look_settings(&prefs),
                LookSettings {
                    look_per_count: source_look_per_count(3.0),
                    smoothing: true,
                    invert_y: true,
                    acceleration: 0.0,
                },
                "sensitivity {bad}"
            );
        }
    }

    #[test]
    fn a_malformed_look_value_keeps_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("searchlight.ini");
        std::fs::write(
            &path,
            "[prefs]\nmouse_sensitivity=fast\ninvert_mouse_y=true\n",
        )
        .unwrap();

        let (prefs, _) = Prefs::load_from(&path);

        let settings = look_settings(&prefs);
        assert_eq!(settings.look_per_count, source_look_per_count(3.0));
        assert!(settings.invert_y);
    }
}
