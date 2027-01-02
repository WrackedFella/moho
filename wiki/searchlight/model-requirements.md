# Model requirements

What a sourced or commissioned model must satisfy for Searchlight to use it, and why. This is the
brief to hand a 3D artist. File mechanics are the art repo's
[`CONVENTIONS.md`](https://github.com/WrackedFella/searchlight-assets/blob/main/CONVENTIONS.md):
units, folders, names, named points, collision nodes, budgets, licences and the manifest. This
page adds the requirements that come from how the game uses a model.

Source: `searchlight/src/body.rs` (`check`), `searchlight/src/weapon_model.rs` (`check`), and the
cards named in each row. A row marked *planned* names the card that will enforce it. When a card
finds a new requirement, it adds a row here in the same PR.

The list of assets themselves is the art repo's
[`ASSETS.md`](https://github.com/WrackedFella/searchlight-assets/blob/main/ASSETS.md): every model, clip,
texture, sound and icon the game has or plans, including what this repo makes in code. A card that adds an
asset, or an approval that plans one, gets its entry in the art repo's `manifest.toml` (rules in
CONVENTIONS, Manifest). The art repo's weekly check names any asset file, painted ground or held pose here
that has no entry.

## Every model

| Requirement | Why | Checked by |
|---|---|---|
| glTF binary, metres, +Y up, front along +Z, transforms applied | The engine reads glTF as is, with no import step | CONVENTIONS |
| No negative scale on any node | A mirrored node draws inside out. Left-handed play never mirrors a model; it moves it | `check_weapons` (weapons); CONVENTIONS |
| Base colour texture only, within the category budget | The engine reads no other map yet | CONVENTIONS |
| Licence `Commissioned`, `CC0-1.0`, `CC-BY-3.0`, `CC-BY-4.0` or `OFL-1.1`, with attribution where it's needed. No Valve assets | The repos ship, and any licence outside the list would need its own review | `check_manifest.py` |
| Same path and named points as the placeholder it replaces | Replacing art needs no code change | `check_body`, `check_weapons` |

## Characters

The player's body, enemies and co-op players share one rig.

| Requirement | Why | Checked by |
|---|---|---|
| The 16 bone names the engine requires (Unreal mannequin names). Extra bones are fine. **Finger bones are not needed**: a body may have none, and its hands may be plain shapes such as balls. A plain hand is centred on its hold point (`hold_l`, `hold_r`), so what it holds runs through it, and is joined to the wrist by the mesh | The engine poses humanoids by these names ([ADR-0039](../../_todo/adr/0039-clip-playback-is-simulation-state.md)). Posing whole parts is enough to show what the body is doing, and fingers would need a pose authored for every grip | `check_body` |
| Three files: the full body, a headless first-person body with no mesh on `head` or `neck_01`, and the head as one rigid mesh with an `attach` point | The camera sits where the head would be. The head is drawn for the shadow only | `check_body` |
| Standing head bone within 0.05 m of the eye height, 1.63 m | The body is pinned under the camera; a taller or shorter body stretches the view | `check_body` |
| The clips `idle`, `walk`, `run`, `crouch_idle`, `crouch_walk`, `prone_idle`, `crawl`, `rifle_idle`, `rifle_walk`, `death`, and the reload and check clips `rifle_mag_out`, `rifle_mag_in`, `rifle_charge` and `rifle_check`, on both bodies. The gait clips `rifle_jog_slow`, `rifle_jog` and `rifle_run` are optional: the game plays one when the body has it and measures its stride speed (the ground speed its planted foot covers) from the clip. Author gait clips in place, facing +Z, at a natural pace with a clean planted foot: the planted foot's bone stays at or under 0.12 m above the floor (y = 0 in the body's space) and moves back at 0.05 m/s or more. The game refuses a body whose `rifle_walk` has no such stride, and treats an optional gait clip without one as missing. The carry clips `rifle_lower`, `rifle_lowready` and `rifle_raise` are no longer played or checked: low-ready is a pose the game holds as data (`held_pose::HeldPose`), so a body needs none of them and the ones in the art stay unused | The sim picks clips by name; each reload stage plays its own clip on the upper body, stretched to the stage time; the rifle's low-ready is not a clip: the game eases the rifle and both hands to the low-ready pose over the carry tuning's lower and raise ticks | `check_body` |
| `rifle_mag_out` carries a `grab` mark at 0.30 of the clip (set in `fp_body::grab_mark`): the left hand is on the magazine in the well and takes it. `rifle_check` carries a `draw` mark at 0.20 (the hand takes the magazine) and a `reseat` mark at 0.80 (it is back in the well), set in `fp_body::check_marks`. In `rifle_mag_in`'s last pose the hand is back where it was at the grab mark, relative to the well, within 1 cm (`fp_body::seat_check`, run at launch and by `check_body`) | The old magazine stays in the well until the mark and then moves with `hold_l` (the left hold point, which does not take the hand's turn to fit the rifle), kept at the offset it had there, until the clip's end; the new one is in the hand from the start of `rifle_mag_in` and is in the well when the stage ends, so the hand must end where it took the old one | `fp_body` test `the_shipped_seat_ends_where_the_remove_took_the_magazine` |
| Facing +Z | Aim pitch turns the spine about X; a rig facing -Z pitches upside down | — |
| `hold_r` and `hold_l` points under the hands, `sole_l` and `sole_r` under the feet. In the rest pose each hold point lies straight ahead of its wrist, on the line of the forearm | An empty hand then hangs straight, and a wrist's bend is measured from this pose. A held weapon's `grip_r` goes on `hold_r`; `hold_l` is the left hand's point on the handguard, where the rifle's `grip_l` sits (on the doll, 7 cm from the wrist, at the centre of the ball hand; on the box mannequin the game falls back to, about 0.2 m ahead of the wrist, because its arm cannot reach `grip_l` itself); foot placement reads the soles | CONVENTIONS |
| **Left-right symmetric.** Every `_l` bone has an `_r` twin. Each pair's rest pose and bind mirror each other across the centre plane within 2 mm and 1°, centre bones sit on that plane, and the mesh is its own mirror image. Named points are exempt | Left-handed play draws the right-handed body mirrored at runtime ([#1087](https://github.com/WrackedFella/moho/issues/1087)). A pouch or strap that belongs on one side goes on a gear model, not the body | *planned*, `check_body` (#1087) |
| No bone within 0.12 m of the eye in the scripted head-bob run (walk, lean, look up and down) | The near plane is 0.05 m; a bone closer than this puts skin in the view | *planned*, `check_body` (FPS-F8-01 [#966](https://github.com/WrackedFella/moho/issues/966)) |

## First-person clips

| Requirement | Why |
|---|---|
| Author right-handed only. Never author a left-hand variant | Left-handed play is the right-handed result mirrored (#1087) |
| **Hands touch only the gun's centre-line features**: pistol grip, handguard, magazine well, top rail, sights, a centred charging handle. A clip that has to touch a side feature (a jam clear at the ejection port) is raised before it's authored | A mirrored hand reaches the mirror of what it touched, so a side feature would be missed by twice its offset |
| Pistol empty reload uses an overhand rack, not the slide-release lever | The rack is symmetric. The lever sits on one side ([#1150](https://github.com/WrackedFella/moho/issues/1150)) |
| Action clips (reload, magazine check, item use, draw, sprint carry) pose the upper body. The legs come from the locomotion clip underneath | The game layers actions over walking ([#967](https://github.com/WrackedFella/moho/issues/967)) |
| Author at natural speed, and note where the key moments fall (magazine out, magazine seated, item spent) | The sim stretches each clip to its own time (#943). How the key moments reach the game is open on #967 |
| Rifle hold: the base rifle clips (`rifle_idle`, `rifle_walk`, and `rifle_jog_slow`, `rifle_jog` and `rifle_run` when the body has them) are the shouldered, aimed pose, butt in the right shoulder, sight about 5 cm under the eye line. With the body at level pitch the bore (the muzzle's +Z) stays within 2° of the view through the whole loop, and the muzzle moves no more than 2 cm in it. The left hand's `hold_l` stays within 2 cm of the rifle's `grip_l` through the whole loop of those clips and of `rifle_crouch_idle` and `rifle_crouch_walk` when the body has them. `rifle_idle` and `rifle_walk` are required; the gait and crouch clips are checked only when present. The game refuses to start on a body that breaks any of these, naming the clip and the time. The check measures the distance between two points only: it cannot see which way the hand faces, so how the hold looks is signed off by screenshot. Low-ready is a pose the game lays over these clips (the rifle and both hands moved about the right hand's grip), so it is not checked; the rifle is back on the shouldered pose, exactly, on the tick the first round can leave | Rounds leave the sim's one fixed muzzle offset, so a rifle drawn pointing elsewhere or swaying away from it fires from thin air ([#1225](https://github.com/WrackedFella/moho/issues/1225)). The shipped offset is the art's measured muzzle: 0.04 m right, 0.10 m below and 0.657 m ahead of the eye |
| Item use: one clip per item kind (bandage, pills, medkit, food, drink), over a lowered weapon, with the item riding the hand | Each kind has its own clip, and a kind without one falls back to a generic pose ([#1148](https://github.com/WrackedFella/moho/issues/1148)) |
| Long-gun and pistol hold styles only. The SMG uses the rifle's | Clips multiply by hold style, not by weapon ([#1150](https://github.com/WrackedFella/moho/issues/1150)) |

## Weapons

| Requirement | Why | Checked by |
|---|---|---|
| Files `weapons/<name>/<name>.glb` and `weapons/<name>/magazine.glb`: one model for world and first person, with the magazine in its own file | One asset per weapon; the magazine moves between gun, hand and floor | `check_weapons` |
| Origin at `grip_r`, barrel along +Z, top +Y. Gun points `grip_r`, `grip_l`, `muzzle` (+Z down the bore), `sight`, `magazine`; the magazine's point is `attach`. Every point sits on the centre plane, \|x\| ≤ 5 mm | The body holds the gun at `grip_r`, rounds leave `muzzle`, and the magazine's `attach` seats at `magazine`. Centred points mirror onto themselves for left-handed play (#1087) | `check_weapons` (points present); centre plane by review (#1139) |
| `muzzle` ahead of `grip_r`, pointing within 10° of +Z, at the barrel's end | Shots start at the muzzle (#1086), so a muzzle inside the barrel shows rounds leaving from the wrong place | `check_weapons` |
| Real-world length; the check's bands are gun 0.1 to 2 m and magazine 0.02 to 0.6 m. Each file has exactly one `col_*` node and the root extras `mass_kg` and `surface` | Weapons lie on the floor as loose objects | `check_weapons` |
| 10,000 triangles, and one 1024 px base-colour texture or flat colours | The first-person budget (CONVENTIONS) | review |
| **Never mirrored, one gun for both hands.** The ejection port stays on the gun's right | Decided 2026-11-28 (#1138). Left-handed players hold the same gun | `check_weapons` (no mirrored node) |
| **Every part a hand touches sits on the centre line**, \|x\| ≤ 5 mm: pistol grip, handguard, magazine well, and on long guns the **`charging_handle`, its own node at the rear top (AR style)**, modelled if the source lacks one. One-sided details no hand touches (ejection port, selector) may stay off-centre | Left-handed play mirrors the hands (#1087). A side charging handle leaves the mirrored charge about 9 cm off ([#1139](https://github.com/WrackedFella/moho/issues/1139)) | review (#1139) |
| SMG `grip_r` to `grip_l` the same as the rifle's: `grip_l` 0.275 m ahead of `grip_r` and 0.057 m up in the art repository's guns. The point sits a little under the handguard, so a ball hand sinks about a quarter into it | The SMG shares the long-gun clips (#1150), and moving `grip_l` means re-keying them | *planned*, tolerance open on #1150 |
| Pistol: two-handed grip, a slide graspable at the rear, and no `charging_handle` | Two-handed only, and the empty reload racks overhand on the slide (#1150) | — |

Run `cargo run -p searchlight --example check_weapons -- <export folder>` before handing a weapon over.

## Gear and loose objects

| Requirement | Why | Checked by |
|---|---|---|
| Worn gear attaches at a bone through `attach` (helmet at `head`, plate carrier at `spine_01`) | Gear follows the body's pose | CONVENTIONS |
| Gear may be asymmetric | Gear is moved with the body, never mirrored, so a left-handed player wears the same kit | — |
| Loose objects: one `col_*` node, `mass_kg` and `surface` | The engine's loose objects use primitive shapes | CONVENTIONS |

## Level pieces

| Requirement | Why | Checked by |
|---|---|---|
| Every ladder a player can climb has two side rails with their middles 0.6 m apart, a rung every 0.3 m from the floor, and is 1.5 m tall or more. The rails end level with the platform | One size reads at a glance and one slide pose fits it. A taller rail stops a player stepping off the top | planned: a warning at level load, [#1911](https://github.com/WrackedFella/moho/issues/1911) |
| A ladder that can't be climbed doesn't look like one | The player learns to trust the shape | — |

## Open

- Skin, not just bones, near the eye. On the v0.1.1 body the left clavicle sits about 0.1 m
  from the eye, and whether a skin-to-near-plane check is needed is undecided (#966).
- The SMG hold-point tolerance (#1150).
- Levels of detail: the names are reserved in CONVENTIONS, but the engine draws `lod0` only.
