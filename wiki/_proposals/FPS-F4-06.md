## wiki/searchlight/architecture.md

Section: Searchlight

# Searchlight

**Source:** `searchlight/src/`, `searchlight_rules/src/posture.rs`, `searchlight_rules/src/stamina.rs`, `searchlight_rules/src/accuracy.rs`, `searchlight_rules/src/stats.rs`, `searchlight_rules/src/load.rs`, `searchlight_rules/src/held_body.rs`, `searchlight_rules/src/group.rs`, `searchlight_rules/src/carried.rs`, `moho_level/src/nav.rs`, `searchlight/assets/`, `searchlight/content/`, `moho_ui_shell/src/`.
**Decisions:** [ADR-0015](../../_todo/adr/0015-fps-rules-are-a-platform-free-crate.md),
[ADR-0017](../../_todo/adr/0017-ui-shell-and-debug-values-are-engine-seams.md),
[ADR-0019](../../_todo/adr/0019-navigation-is-an-engine-seam.md).

`searchlight` is the FPS line's engine adapter: a library and the `searchlight` binary. Rules
(`Rifle`, `Magazine`, `Rig`, `Loadout`, `Item`, `Remains`, `Body`, `BodyProfile`, `Grade`, `Lean`, `LeanTuning`, `PartOffset`, `Accuracy`, `AccuracyTuning`, `Stat`, `PlayerDef`, `LoadState`) and item and kit definitions come from `searchlight_rules` (which takes only `moho_core::sim_math` from the engine, [ADR-0045](../../_todo/adr/0045-fps-rules-take-transcendentals-from-sim-math.md)); windowing, loop,
physics, level loading, input, audio and rendering come from engine crates. It depends on no
strategy crate ([overview](../architecture/overview.md#2-lines-and-rules)).

Section: 1 Layers

## 1 Layers

```mermaid
flowchart LR
    main["main.rs<br/>content load, wiring"] --> tuning["tuning.rs<br/>SimConfig"]
    main --> game["game.rs<br/>SearchlightGame: Game impl"]
    game --> mode["mode.rs<br/>ArenaMode"]
    mode --> wave["wave.rs<br/>WaveTuning, WaveState"]
    mode --> sim["sim.rs<br/>SearchlightSim"]
    mode --> control["control.rs<br/>ControlAction"]
    game --> input["input.rs<br/>SearchlightAction, SearchlightCommand"]
    game --> lean["lean.rs<br/>eye offset, rolled view"]
    game --> bob["head_bob.rs<br/>HeadBobLevel, Bob"]
    game --> aim["aim.rs<br/>Magnification, aimed_fov_y"]
    game --> hud["hud.rs<br/>status wording"]
    game --> menu["menu.rs<br/>Menu, MenuAction"]
    game --> controls["controls.rs<br/>ControlsDraft"]
    game --> inventory["inventory.rs<br/>screen lists"]
    game --> feed["menu_feed.rs<br/>MenuFeed, MenuCamera"]
    sim --> brain["brain.rs<br/>enemy Brain"]
    sim --> cover["cover.rs<br/>cover choice"]
    sim --> shot["shot.rs<br/>resolve_shot"]
    shot --> tag["tag.rs<br/>SurfaceTag"]
    main --> arena["arena.rs<br/>markers, Arena"]
    sim --> arena
```

| Module | Role |
|---|---|
| `levels` | `LEVELS`, the shipped levels by launch name (`arena`, the default, `proving_ground` and `parkour`); `choose` maps the launch argument to a `LevelChoice` (a name, or a `.glb`/`.gltf` path) and fails with `UnknownLevel` listing the names; `load_notices` gives the console lines a loaded level earns (no walkable area) |
| `arena` | Loads a level file (`assets/arena.glb` by default) through `moho_level`; `ArenaMarkers` sorts named markers by kind and orders waypoints into the patrol route; `Arena` is the loaded level the sim starts from (meshes and their glTF material names, spawns, route, cover points, controls, `nav`) and builds the world colliders; `Arena::from_level` also builds the `NavMesh` for `nav_profile` (the player-sized capsule plus clearance) from the level meshes and the control posts, and fails with `ArenaError::Nav` when that fails; it also drops waypoints no enemy spawn has a navmesh path to (logged as a warning) and fails with `ArenaError::NoReachableWaypoint` when none is left. A level with no enemy spawn skips both failures: a navmesh error leaves an empty `NavMesh` and sets `nav_fallback`, and the route check does not run. `control_NN` markers become `ArenaControl`s (action plus a post mesh), and a marker with a missing or unlisted `action` fails with `ArenaError::BadControl`; optional `menu_camera_NN` markers become `Arena::menu_cameras` (`MenuCamera`: the marker's position as the eye, its rotation of +Z as the view direction, roll ignored), in numeric order of `NN`, and a non-numeric or repeated `NN` fails with `ArenaError::BadMenuCamera` |
| `control` | `ControlAction` (`NextWave`): what a placed control does when used. `parse` maps a marker's `action` value to one; `honored_from(slot)` allows a host action only from slot 0 |
| `kit` | `kit::load(roots, START_KIT_ID)`: loads `items` and `kits` through the content roots and resolves the `start` kit into a `searchlight_rules::Kit` (weapon numbers plus a ready `Loadout`, with its backpack and carried items); `kit::load_enemy(roots, ENEMY_KIT_ID)` resolves the `enemy` kit into the `Remains` an enemy leaves and the ballistics of its rounds; `kit::load_enemy_for_grade` and `EnemyKits::resolve_for_grade` pick the kit `enemy_<grade>` (the grade's lower-case name) when the kits define one, else `enemy`; `EnemyKits` loads `items` and `kits` once for any number of resolutions; `KitLoadError` separates content errors from an invalid kit |
| `tuning` | `shipped` and `shipped_with_enemy`: build the `SimConfig` from the content roots, taking the rifle's numbers from the kit's weapon, the rounds' ballistics and damage from the kit, the player's `Loadout` from the kit, and `CarryConfig` (the `PlayerDef` from `player.toml`, the catalogue's definitions of every item the start and enemy kits carry, the rifle's item id); `shipped_with_enemy` adds the enemy kit's `Remains` as `enemy_remains`, and for each grade whose kit resolves to different remains a `SimConfig::grade_remains` entry, joining every kit's rounds' ballistics to the sim's so a looted round still flies. Tests build configs with `tuning(Kit)` and `with_enemy_kit`, which fill weightless placeholder definitions. The search numbers (`SEARCH_TICKS`, `SEARCH_REACH`, `BODY_RADIUS`) are set here ([looting](#10-looting)) |
| `input` | `SearchlightAction` set and default bindings; `build_action_map` builds the `ActionMap` at startup, with mouse look (`look_settings`: sensitivity, smoothing, invert Y) taken from `Prefs`, and a sensitivity not above zero falling back to the default 3.0; `SearchlightCommand::from_frame` builds the per-tick command from an `ActionFrame` (fire, reload, check magazine, restart on F8); `CheckMagazine` defaults to hold R only; `Crouch` (default C) sets `SearchlightCommand::crouch` on the tick it goes down, and the sim toggles stand and crouch on it ([stance](#14-stance)); `Use` (default F) sets `SearchlightCommand::use_pressed` on the tick it goes down; `Character` (default K) opens and closes the character screen ([load and stats](#11-load-and-stats)); `Inventory` (default Tab or I) opens and closes the inventory screen, and `SearchlightCommand::inventory` carries the screen's one `InventoryCommand` (`Move { from, to }`, `Wear { from }` or `Close`) per tick; `LeanLeft` and `LeanRight` are the toggleable actions (`SearchlightAction::toggleable`): in `ActionMode::Toggle` one press holds the lean and the next ends it; `resolve_lean` turns the held `LeanLeft` and `LeanRight` actions (Q, E) into one `LeanSide`; `Aim` (right mouse by default) is held for the zoomed view, and `scale_look` divides a look by the zoom factor so the turn matches the drawn view |
| `lean` | `lean_offset` (horizontal eye shift for a lean at a yaw) and `rolled_view_matrix` (view with up tipped about forward); pure maths the game and sim share, with `lean_offset` taking its trig from `moho_core::sim_math` ([posture](#8-posture)) |
| `player` | `player::load(roots)`: the `player` table of `content/player.toml` as a `searchlight_rules::PlayerDef` |
| `character` | `character_lists(sim)`: the character screen as `moho_ui_shell::ItemLists`, one list per `Stat` led by its resolved value, then one row per contribution in resolution order; it shows what the stat layer resolved and never recomputes a stat |
| `tag` | `SurfaceTag` (`World`, `Part { target, part }`, `Player(part)` or `Control(index)`) and its lossless round trip through the engine's opaque `moho_physics::HitTag` |
| `round` | `RoundInFlight` and `step_round`: one step of a player's round, cast as a segment through `resolve_shot` |
| `shot` | `resolve_shot`: first tagged surface along a `ShotRay` in the `PhysicsWorld`; `passes_within`: whether a shot segment comes within a radius of a point |
| `brain` | `Brain`: the enemy state machine (`Patrol`, `Engage`, `Cover`, `Chase`), pure over `glam` types; `Percept` and a `steer` function in, `Intent` out; `EnemyTuning` holds its numbers; `EnemyTuning::graded` scales reaction, cooldown and aim error by a `Grade` ([enemies](#5-enemies)) |
| `cover` | `pick` and `offer`: choose the nearest free cover point an enemy under fire should run to, using world-only rays (level geometry and placed controls count as world) against the player (`Threat`) |
| `body` | `check(assets, eye_height)`: validates the three character files (`BODY`, `PLAYER_BODY`, `HEAD` under `characters/mannequin/`), returning a `BodyReport` or a `BodyError` naming the file. Each full body must load as a humanoid (all `Bone::ALL` joints, every clip in `CLIPS`, finite poses, no mesh on no bone); the player body carries no mesh on `head` or `neck_01`; the head model has an `attach` node; the full body's standing head sits within 0.05 m of `eye_height`. Run it with `cargo run -p searchlight --example check_body -- <art folder>` (no folder checks the shipped placeholders), which then runs the head bob check on the player body ([held body](#12-held-body)); the files come from `just assets` ([assets README](../../searchlight/assets/README.md)) |
| `fp_body` | The body the player sees ([held body](#12-held-body)): `HeldModels` (body, rifle, magazine), `frame_pose`, `play_for_speed`, `aim_chain`, the head bob check |
| `weapon_model` | `check(assets)`: validates the gun and magazine of each of the three `WEAPONS` (rifle, smg, pistol under `weapons/<name>/`), returning a `WeaponReport` or a `WeaponModelError` naming the file. A gun has the points `grip_r`, `grip_l`, `muzzle`, `sight`, `magazine`, a muzzle ahead of the grip within 10 degrees of +Z, a longest side of 0.1 to 2 m (magazine 0.02 to 0.6 m), one collision node and no mirrored node; a magazine has `attach`. The report shows each file's source, the points, the length and where the magazine seats. Run it with `cargo run -p searchlight --example check_weapons -- <art folder>` (no folder checks the placeholders); the files come from `just assets` |
| `sim` | `SearchlightSim`: player character and body, `Loadout` (rifle, `Rig` of spare magazines, backpack and inventory), dummies and enemies; a dead enemy leaves a body holding `SimConfig::remains_for` its grade, which the player searches and loots ([looting](#10-looting)); emits `Feedback`; counts player kills |
| `wave` | `WaveTuning` (first wave size, growth per wave, points per kill, grade mix; zero size or growth is refused) and `WaveState` (running wave, groups handed out, the wave's grades, score) as plain numbers, no physics; `step` scores and returns how many enemies to spawn, whole groups only ([groups](#51-groups)), `call_next` begins the next wave |
| `mode` | `ArenaMode`: the wave layer over a loaded level. Owns a `SearchlightSim` started empty; on a level that places an enemy spawn it scores kills, applies the use of a control and spawns each wave's groups, graded by the wave's mix, one group to a free enemy marker; on any other level (`ArenaMode::without_waves`) it has no waves, a use does nothing and `tally()` is `None`. `ArenaMode::for_level` picks by whether the arena has enemy spawns; `has_waves` reports which |
| `hud` | Text for rifle state, hits, health, death and the wave and score line (omitted without a `Tally`), the use prompt (`use_prompt`) and the body prompt (`search_prompt`: `Search`, or `Searching` with a five-step `[###--]` readout while under way; `search_steps` maps elapsed over total ticks onto the steps); the rig strip (`rig_strip`: one `SlotMark`, `Present` or `Empty`, per rig slot and never a round count; shown for `tuning::STRIP_FADE_TICKS` after a finished reload); the hit-edge direction; the death overlay |
| `menu` | The main (Play, Settings, Quit), pause (Resume, Settings, Quit) settings categories (`settings_categories_screen`: a button for each `SettingsPage` (Controls, Mouse, Audio, Graphics, Display, Game), then Back), settings pages (`settings_page(page, EngineSettings, &GameRows)`: the engine rows `page_of` places on the page, then its game rows, Apply, Back; `page_of` has no wildcard arm, so a new engine row must be given a page; Display carries the `Field of view` slider, 50 to 90 degrees; Game carries `Crosshair opacity`, 0 to 100 %, and `Head bob`) and Controls (`controls_screen`: one `MenuItem::Control` row per action with its two slots, Apply, Reset, Back) screens as `moho_ui_shell::MenuScreen` values (`main_screen`, `pause_screen`, `settings_page`); `conflict_screen(input_label, by_label)` is the dialog pushed over Controls when a captured input is in use ("<input> is used by <action>", Replace and Cancel, Escape is Cancel); `MenuAction` is what choosing an item asks the game to do (`MenuAction::Item(id)` names a row of the item lists; `MenuAction::Replace` and `MenuAction::Cancel` answer the conflict dialog). Focus, hit-testing and drawing belong to the shell's `MenuStack` |
| `controls` | `ControlsDraft`: the bindings the Controls page edits, as two positional slots per action plus any beyond them, seeded from the live `ActionBindings`. `capture` puts an input in the requested slot, built with the kind and modifiers a picker last gave that slot (a plain press if none did; a modifier key under its own modifier is `Capture::Reserved`) (`Slot::Primary` or `Slot::Secondary`) of an action, refusing a protected input (`Capture::Reserved`) and reporting `Capture::Unchanged` when the action already holds the input in any position; an input another action holds gives `Capture::Conflict { by, slot }` and stays pending, changing nothing, until `replace` (the capturing action takes it in the requested slot and the input leaves every other position, in both actions) or `cancel`, and any later capture drops it; `clear` empties one slot of an action, leaving the other slot and any bindings beyond two; `mode` and `set_mode` read and stage an action's hold/toggle choice (a non-toggleable action stays `Hold`); `details` and `pick` read and stage the `Trigger` and `Modifiers` of an action's slot (an empty slot only remembers them, and `capture` builds its next binding from them; a bound slot is re-checked like a capture, so a conflict stays pending); `reset` puts one action back on its defaults and `Hold`, `reset_all` every action; `is_unbound` tells an action with every slot empty; `bindings` folds the draft back into `ActionBindings`, keeping toggle modes; `label` is an action's player-facing name |
| `aim` | `Magnification` (a finite factor 1 to 12, 10 by default; `new` and `parse` refuse anything else), `aimed_fov_y` (the vertical field of view showing objects `m` times larger: the tangent of the half angle divides by `m`) and `look_scale` (`1 / m`, so a count of mouse look turns the same on-screen distance at the crosshair as unzoomed). View-only: the sim, aim ray and hit volumes do not change |
| `head_bob` | `HeadBobLevel` (the setting: 0 to 100 % on a grid of 5, 50 % by default, stored under `[game]` as `head_bob`) and `Bob`, the view-only footstep state: the phase advances by distance walked (`STEP_LENGTH`), each footstep swings the eye to its own side (`SWAY`) and rises then falls (`RISE`), tracing a figure-8 per stride, scaled by walking speed (capped at `MAX_AMPLITUDE`) and the level. The game steps it after the sim, so it never moves the aim ray or the player's hit volumes |
| `menu_feed` | `MenuFeed`: the level's `MenuCamera` views the main menu cuts between, advancing by frame time (the sim is paused) and wrapping after the last every `CUT_INTERVAL` (5 s); `view()` gives the view matrix and eye of the camera showing, `None` without cameras. A vertical camera takes any horizontal up axis |
| `inventory` | The inventory screen's data as `moho_ui_shell::ItemLists`: `gear_lists(loadout, weapon, lookup)` builds the gear screen (Equipment, Magazine slots titled with the worn rig and its slot count, Inventory), where an Inventory row that `Worn::of` says is a rig or backpack offers a `Wear` row action; `loot_lists(loadout, container, grade, weapon, lookup)` builds the loot screen (one container's flat rows, today a dead body's, headed by its grade capitalised or "Body" without one, then the player's Inventory; the shape later containers reuse), whose rows offer no `Wear`; every row reads its item's display name (`ItemDef::name`) through `lookup` (`label_of`), never the id, and a missing definition is a broken invariant; the id constants are `EQUIPMENT`, `MAGAZINE_SLOTS`, `INVENTORY`, `BODY`; `source_of` maps a row to the `Source` of a move, `place_of` maps a drop target to a `Place`. The screen only shows and asks; the sim owns the items and applies every move. `ItemAction` has the one variant `Wear` |
| `console_commands` | Builds the FPS `Console` from the game's `[bindings]`; the game's own commands register here (`tgm`, `fullscreen`, `grade`, `head_bob`, `zoom`, `hitvolumes`, `simple` and `round_gravity`, parsed into `ConsoleCommand`); `console_for` takes whether the level has waves, and without them `grade` replies "No waves on this level" |
| `debug_settings` | `DebugSettings`: the loaded `Prefs` and its path; reads and saves the game's `[debug]` values (`god_mode`, `simple`, `zoom`; an absent or invalid `zoom` reads as 10) and the `[game]` rows as `GameRows` (`game_rows`, `set_game_rows`: `fov` default 75, `crosshair_opacity` default 100, and `head_bob`; an absent or unparsable value reads as its default, an out-of-range one is clamped, and an off-grid head bob snaps to the nearest step); `set_engine_settings` writes the applied `EngineSettings` rows into the prefs and saves, keeping every other value; `set_bindings` writes the game's `[bindings]` and saves, keeping the reserved `console` and `fullscreen` entries |
| `game` | `SearchlightGame`, the `moho_app::Game` implementation: samples look every frame while focused, playing and the console is closed (the camera draws the sim turned by the pending look, and `input::look_to_turn` is the one look mapping for command and camera), samples input, while `Aim` is held draws the play view at `aimed_fov_y` of the configured field of view and scales look by `look_scale` (the held state is read from each tick's frame and drops when input is not sampled), ticks the `ArenaMode`, turns `Feedback` into sound (the player's shot plays from no position; `Feedback::EnemyFired { from, .. }` plays from the enemy's eye, panned and attenuated against the `moho_audio::Listener` that each frame sets from the view it draws), title status line, hit flash, damage-direction edge, death tint and crosshair; while the `hitvolumes` toggle is on (session state), places one scene marker outline per hit volume of the player (`SearchlightSim::player_hit_volumes`) and of each living enemy and dummy, as the axis-aligned bounds of the oriented box; asks the loop to pause while the shell captures input (console open) or a menu shows (main, pause or settings), so the sim freezes instead of ticking with an ignored command; while it does, `command()` still applies console commands but does not end the action-map tick, so the look already shown stays pending and is not lost. `Screen::Inventory` takes input like a menu but does not pause the loop: the world keeps moving behind it, and `command()` sends only the host levels and the queued inventory command |

`SearchlightSim` holds no renderer, audio or UI handle, so it runs under `moho_app::HeadlessLoop`.
`Feedback` is the only output: `SearchlightSim::tick` queues it, the game drains it
(`drain_feedback`) and reacts. `TICK_HZ` is 60. The rifle's numbers (cooldown, reload, charge, magazine size) and its rounds' muzzle velocity, drag and damage, and the barrel's muzzle velocity factor (scaling the rounds' speed at launch), load from
`content/items.toml` and the `start` kit in `content/kits.toml`, then the mods listed in prefs (`mods/<name>/…`), at start ([content format](../reference/content-format.md)); a load failure
exits the binary. `tuning::tuning` combines them with the numbers still set in code (speeds, body
profile, `EnemyTuning`, the player part enemies aim at) as a `SimConfig`.

Section: 3 Tick

## 3 Tick

`SearchlightSim::tick(command, dt)` advances the player body's clips ([held body](#12-held-body)), lets the enemies perceive and move, moves the player character
(slower while a lean is held or crouched, faster while sprinting; [stance](#14-stance), [sprint](#13-sprint)), steps the physics world, gives the player body the clip and pitch of the moved player, blends the player's lean ([posture](#8-posture)),
steps the player's rounds in flight ([shot path](#6-shot-path)), applies weapon actions (a pull adds a round that first steps next
tick), then resolves the shots the enemies decided on and removes enemies that died. The rifle is in one state at a time (ready, cooling down
after a shot, reloading); cooldown and reload are tick counts. A reload takes `reload_ticks`, plus
`charge_ticks` when the chamber is empty. It swaps in the next fitting magazine from the `Rig`
(scanning from a cursor, wrapping); the ejected magazine takes the freed slot.

`SearchlightSim::start(arena, config)` builds the full sim: targets are numbered dummies first, then
enemies. `SearchlightSim::new` builds one with dummies only. A sim started from an arena keeps the
`Arena` and `SimConfig`; once the player is dead, `tick` reads only `SearchlightCommand::restart` and
rebuilds the sim from them.

Section: 8 Posture

## 8 Posture

Lean and stance are the postures. Stance has [its own section](#14-stance). `searchlight_rules::posture` owns the lean rules: `LeanSide`, `LeanTuning`
(`shift` metres, `roll` radians, `blend_seconds`, `speed_factor`; set in `tuning::tuning`), `LeanReach`
(room for a full lean on each side, each in `[0, 1]`) and `Lean`, the signed amount in `[-1, 1]` (negative
left). `Lean::step` blends the amount toward the wanted side by `dt / blend_seconds`, held within the reach;
a `blend_seconds` not above zero snaps.

Flow per tick:

1. `SearchlightGame::command` resolves the held side with `input::resolve_lean`: a side pressed this tick wins
   (right on a same-tick tie), else the previous side while still held, else whichever side is held. It is
   carried as `SearchlightCommand::lean`, `None` while the console or a menu captures input.
2. `SearchlightSim::tick` scales walking speed by the resolved `MovementSpeed`, where a held `lean` is a
   `Stance` scale of `speed_factor` in the stat layer ([load and stats](#11-load-and-stats)), then `step_lean`
   blends `player_lean`. Reach comes from one level ray per side from the upright eye, so a wall beside
   the player stops the lean short; with no lean wanted and none held it is `LeanReach::FULL`.
3. The player's eye (`SearchlightSim::player_eye`) is the upright eye shifted along the player's right by
   `lean * shift`. The player's shots leave from it, after the lean has stepped that tick.
4. The hit volumes follow the lean. `leaned_parts` returns one `PartOffset` per part in `BodyPart::ALL`
   order: head, torso and arms roll rigidly by `lean * roll` about the hip pivot, then slide sideways so the
   head centre sits `lean * shift` to the player's right (`BODY_RIGHT`, `-X` in the body frame, which faces
   +Z at yaw 0); the legs stay. The sim keeps the upright volumes and a leaned copy, and when the lean
   changes lays the offsets over the upright set (`lean_volumes`) and replaces the player's hit volumes in
   the physics world, so shots from enemies hit the leaned body. While the lean is not upright, or the
   body is posed (crouched or mid-leg, [§14](#14-stance) item 7), a seventh
   volume (`hip_piece`), tagged torso, spans the hip band that the shifted torso and arms leave open above
   the legs, so a shot cannot pass through the gap.
5. Enemy aim and sight use the leaned body: the aim point is the centre of the configured aim part
   (`leaned_centre`), and an enemy sees the player when a ray from its eye toward the player's leaned eye,
   leaned head centre or leaned torso centre first strikes the player.

The lean is blended between the last two ticks at draw time like the player's position; `SearchlightGame::frame`
shifts the eye with `lean_offset` and rolls the view by `lean * roll` through `rolled_view_matrix`. A restart
resets the previous lean so the first frame is upright.

Section: 11 Load and stats

## 11 Load and stats

`searchlight_rules` resolves the player's capability through one stat layer (`stats.rs`); `searchlight` only supplies the data and shows the result.

1. A `Stat` (`CarryCapacity`, `MovementSpeed`, `Stamina`) starts from `PlayerDef::baseline` (`content/player.toml`: capacity is `strength` times `carry_capacity_per_strength`).
2. Sources declare `Contribution`s (`SourceLabel` and `Verb`: `Add`, `Scale` or `Cap`): `equipment_contributions` from the `stats` of the worn rig and backpack, `load_contributions` from the `LoadState`, and a `Stance` scale while a lean is held or the player is crouched (`SearchlightSim::carry_sheet`).
3. `resolve` applies every add, then every scale, then the lowest cap, then the floor; input order never changes the result. `explain` lists one stat's contributions in that order; the character screen shows them.
4. `load` sums the `weight` of everything carried (rifle, chambered round, magazines and their rounds, rig, backpack, inventory), walked once by `loadout_items` and `remains_items` (`carried.rs`) and summed by `weigh`, which also gives an open body's weight (`SearchlightSim::looted_weight`). `load_state` compares it with the resolved capacity against `LoadThresholds` (fractions of capacity, reached at exactly that load): `Slowed` scales movement speed by `slowed_scale`, `NoSprint` also caps stamina at 0, `CannotMove` also caps movement speed at 0.
5. `SearchlightSim::carry_sheet` returns a `CarrySheet` (load, capacity, state, contributions) from the loadout and `SimConfig::carry` (`CarryConfig`: the `PlayerDef`, the item definitions by id, the rifle's item id). The sim scales its walking speed by the resolved `MovementSpeed` each tick.
6. `tuning::shipped` and `shipped_with_enemy` build the `SimConfig` from the content roots with the catalogue's real definitions; `tuning::tuning` (test-only) builds a config with weightless placeholder definitions (load 0) and `SHIPPED_PLAYER`.
7. The game shows the state as the HUD load icon (`hud::load_icon`, colour per `LoadState`, drawn in play while the player is alive, white at 0 kg), a load line with the threshold marks (`inventory::load_header`) under the player's list on the inventory screen and on the character screen (`Screen::Character`, `SearchlightAction::Character`, `K` by default). Like the inventory, the character screen takes input and leaves the world running.

Item and player files: [content format](../reference/content-format.md).

Section: 13 Sprint

## 13 Sprint

The sprint rule is in `searchlight_rules::stamina`; the sim feeds it the command and applies the result.

1. `SearchlightAction::Sprint` (`sprint`, plain `Shift`) is read as a level: `SearchlightCommand::sprint` is whether it is held this tick.
2. `SearchlightSim::sprint_permitted` builds a `SprintIntent` (held, forward and right input, whether a lean is held or still blending out, and whether the player wants to stand and is settled standing) and asks `Stamina::may_sprint`, the one predicate over every sprint condition: key held, straight forward (no strafe), standing and not leaning, a resolved `Stat::Stamina` pool above 0 (load at `NoSprint` caps it to 0, [load and stats](#11-load-and-stats)) and `Stamina::can_sprint`.
3. A sprinting tick walks at `SimConfig::sprint_speed` (`tuning::SHIPPED_SPRINT_SPEED`) instead of `MoveSettings::max_speed`; the resolved `MovementSpeed` scales either.
4. `Stamina::step` drains one second of pool per second sprinting and recovers `PlayerDef::recovery_per_second` per second otherwise, held within 0 and the pool. Reaching 0 sets a winded latch that clears once the pool is at or above `restart_fraction` of the pool, so sprint stays refused until then. `PlayerDef::stamina_tuning` carries both numbers as `StaminaTuning`.
5. `Stamina` is sim state (`SearchlightSim::stamina`), not derived like the carry sheet.

Section: after 13 Sprint

## 14 Stance

Stance is standing or crouched; `Stance::Prone` exists in the rules but no key asks for it. The rules are in `searchlight_rules::posture`; the engine's legs and statures are in `moho_physics` ([`CharacterBody`](../../moho_physics/src/)).

1. `SearchlightAction::Crouch` (`crouch`, `C`) is a press edge: `SearchlightCommand::crouch` is true only on the tick the key goes down. Sprint is a held level ([sprint](#13-sprint)).
2. `StanceIntent` is the stance the player wants, sim state (`SearchlightSim::stance_input`). `StanceIntent::press` turns a `StanceKey` into a new intent: crouch toggles between standing and crouched, and jump or the sprint press edge (held this tick, not the last) stand the player up. The table reads from the stance wanted, so a key pressed mid-leg heads for its new target from where the body is.
3. A jump from a crouch is withheld and stands the player up instead; it stays withheld until the key is released, so a jump held through a stand-up does not fire once standing.
4. `StanceInput::command` hands the engine `CharacterCommand::stance`. A leg the engine does not start (no headroom to stand) leaves the intent at the stance the body is in (`refused`), so the refusal is not retried every tick. A crouch pressed in the air is a crouch-jump: the engine keeps the head where it is and tucks the feet up by the difference between the hulls.
5. Leg lengths are `MoveSettings::crouch_ticks` and `prone_ticks`, derived from `StanceTuning` seconds by `tuning::leg_ticks`; the eye and hull blend over the leg. `SimConfig::character_body` carries the standing and crouched `Stature`; a body without a crouched stature stands in both.
6. Crouched walking scales `Stat::MovementSpeed` by `StanceTuning::crouch_speed_factor` (a `Stance` contribution in `carry_sheet`). Sprint is refused unless the player is settled standing (`SearchlightSim::is_standing`) and wants to be: `SprintIntent::standing`, which `Stamina::may_sprint` checks.
7. The hit volumes follow the body: `posture::pose` gives the six part boxes per stance and `blended_pose` interpolates by the leg fraction (`SearchlightSim::posed_volumes`); the lean is laid over the posed set (`lean_volumes`). The physics world holds the hip piece while the body is posed or leaned. `apply_player_volumes` runs before the world steps, so enemy shots and sight meet the body as it is this tick.
8. The first-person body is drawn only while `is_standing`: the crouched body is not drawn, and the standing mesh would show its inside. The rifle and magazine are drawn throughout, from the standing hold, which `frame_pose` pins to the eye.
