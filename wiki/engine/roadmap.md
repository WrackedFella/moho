# Engine roadmap

The order in which engine work is tackled, as milestones with gates. Milestones are named `ENG-M<n>`. Gates and
dependencies that span lines are in the [cross-line roadmap](../roadmap.md). [`_todo/README.md`](../../_todo/README.md)
indexes what exists; this file sequences it. Item status is not tracked here; it lives on the
[project board](https://github.com/users/WrackedFella/projects/1).

ENG-M0 and ENG-M1 are done. ENG-M2 is open, in waves, and is the only milestone planned to card level (rolling wave,
[`_STANDARDS.md`](../../_todo/_STANDARDS.md#5-milestones)).

## ENG-M0 — Foundation (done)

**Intent:** Feature work can start safely.
**Gate:** [ENG-F8](https://github.com/WrackedFella/moho/issues/61) criteria (verified).

Exit: all four [ENG-F8](https://github.com/WrackedFella/moho/issues/61) criteria verified. Order matters: the crate table comes
first, so later moves land in the right crates. [ENG-F7-01](https://github.com/WrackedFella/moho/issues/65) has no dependency
and can run alongside 0.2–0.3.

| # | Item | Criterion | Depends on |
|---|---|---|---|
| 0.1 | Accept [ADR-0005](../../_todo/adr/0005-crate-lines-and-dependency-direction.md) (crate lines) and [ENG-F8](https://github.com/WrackedFella/moho/issues/61) | G2 | — |
| 0.2 | [ENG-F8-01](https://github.com/WrackedFella/moho/issues/63): `moho_sim` merged into the game crate (now `flagstone_game`) | G2 | 0.1 |
| 0.3 | [ENG-F8-02](https://github.com/WrackedFella/moho/issues/64): layering check in `just check`; `moho_core` drops `winit` | G2 | 0.2 |
| 0.4 | [ENG-F7-01](https://github.com/WrackedFella/moho/issues/65): typed chunk and actor stores (domain: tests reviewed first) | G1 | 0.1 |
| 0.5 | [ENG-F7-02](https://github.com/WrackedFella/moho/issues/66): legion removed; deny ignores name their owning cards | G1, G3 | 0.4 |
| 0.6 | [ENG-F2-01](https://github.com/WrackedFella/moho/issues/94) rewritten to [ADR-0006](../../_todo/adr/0006-save-format-contract.md) (decision only) | G4 | — |


## ENG-M1 — Both game lines can start (done)

**Intent:** Each game line builds on the engine on its own, without forking it: the
strategy game on the shared loop, and the FPS as a prototype arena shooter
([GDD](../searchlight/game-design-document.md) §7 Phase 1).
**Gate (all must hold):**
- [ENG-F10](https://github.com/WrackedFella/moho/issues/80), [ENG-F11](https://github.com/WrackedFella/moho/issues/81) and [ENG-F12](https://github.com/WrackedFella/moho/issues/82) done.
- [ENG-F14](https://github.com/WrackedFella/moho/issues/226) (a level loads from a file), [ENG-F15](https://github.com/WrackedFella/moho/issues/227) (ray queries and hit volumes) and [ENG-F21](https://github.com/WrackedFella/moho/issues/123) (character controller and camera) done: what the arena prototype can't start without and would otherwise copy.
- [ENG-F13](https://github.com/WrackedFella/moho/issues/83) verdicts recorded.
- [ADR-0011](../../_todo/adr/0011-simulation-stays-network-ready.md) accepted.
- [ADR-0012](../../_todo/adr/0012-engine-crate-map-for-m2.md) (engine crate map) accepted.
- 1.2 and 1.6 done.

Grouped by trigger: "now" items are cheap and independent; the rest land
just before the work that needs them, not sooner.

| # | Item | When |
|---|---|---|
| 1.6 | [ENG-F3-03](https://github.com/WrackedFella/moho/issues/208): delete the unsound `FrameCallback` path | now (soundness) |
| 1.2 | [ENG-F2-03](https://github.com/WrackedFella/moho/issues/96): winit/egui-winit default features off; unused deps removed ([ADR-0008](../../_todo/adr/0008-keep-winit-for-windowing-and-input.md)) | now |
| 1.7 | Amend [ENG-F5](https://github.com/WrackedFella/moho/issues/232)'s gate (boundary readiness, FPS as second consumer) | now |
| 1.11 | [ENG-F13](https://github.com/WrackedFella/moho/issues/83): dependency audit | now, before ENG-F12 or any new dependency |
| 1.8 | [ENG-F10](https://github.com/WrackedFella/moho/issues/80): world geometry from any source; voxels move to the strategy line ([ADR-0010](../../_todo/adr/0010-world-geometry-is-a-mesh-contract.md)) | before FPS-F2; contract and renderer first; voxel move ([ENG-F10-03](https://github.com/WrackedFella/moho/issues/140)) after [ENG-F22-02](https://github.com/WrackedFella/moho/issues/169), then [ENG-F22-06](https://github.com/WrackedFella/moho/issues/173) and [ENG-F22-07](https://github.com/WrackedFella/moho/issues/174) |
| 1.9 | [ENG-F11](https://github.com/WrackedFella/moho/issues/81): shared app loop, headless tick, engine `GameClock` | before FPS-F2 |
| 1.10 | [ENG-F12](https://github.com/WrackedFella/moho/issues/82): game-defined input actions; replaces the former 1.5 | before FPS-F2; after 1.11 |
| 1.12 | [ADR-0011](../../_todo/adr/0011-simulation-stays-network-ready.md): simulation stays network-ready | now (session B) |
| 1.1 | Save-format migration to [ADR-0006](../../_todo/adr/0006-save-format-contract.md) ([ENG-F2-01](https://github.com/WrackedFella/moho/issues/94)), envelope in the engine | done; SG-F4's mark persistence is the first new persisted type |
| 1.13 | [ENG-F20](https://github.com/WrackedFella/moho/issues/104): a wgpu or egui upgrade touches one crate | after 1.9; before 1.16 and [ENG-F18](https://github.com/WrackedFella/moho/issues/230) |
| 1.14 | [ADR-0012](../../_todo/adr/0012-engine-crate-map-for-m2.md): engine crate map, modules first; names the seam list | before ENG-F11 is specced |
| 1.3 | [ENG-F9](https://github.com/WrackedFella/moho/issues/234): domain tests catch behaviour changes | carried to ENG-M2 (2.11) |
| 1.15 | [ENG-F22](https://github.com/WrackedFella/moho/issues/167): every test can fail and earns its place (part of 1.3) | waves 1–4 done in ENG-M1; the rest carried to ENG-M2 (2.12) |
| 1.16 | [ENG-F2-02](https://github.com/WrackedFella/moho/issues/95) then [ENG-F2-08](https://github.com/WrackedFella/moho/issues/101): egui's current entry points, then wgpu and egui upgraded | at ENG-M1 close (once-per-milestone upgrade); ENG-F2-08 doesn't compile before ENG-F2-02 |
| 1.17 | [ENG-F2-10](https://github.com/WrackedFella/moho/issues/105): terrain noise in-house; `noise` leaves | after 1.8 |
| 1.18 | [ENG-F14](https://github.com/WrackedFella/moho/issues/226): a game loads a static level from a file | after 1.8, 1.11 |
| 1.19 | [ENG-F15](https://github.com/WrackedFella/moho/issues/227): a ray finds the surface or body part it hits | after 1.11; alongside 1.18 |
| 1.20 | [ENG-F21](https://github.com/WrackedFella/moho/issues/123): a game gets a character controller and camera from the engine | after 1.9, 1.10, 1.19 |

1.1 and 1.3 are triggered by later work, not gate items. 1.13 and 1.15–1.17 are not gate
items either: they unblock neither line and run alongside. 1.13 lands before
[ENG-F18](https://github.com/WrackedFella/moho/issues/230) and before 1.16's wgpu upgrade,
which is its proof.

### 1.15 ENG-F22 card order

Waves follow the files each card's tech spec touches: cards in one wave share no
files and can run together; a later wave waits on the cards named in its row.

| Wave | Cards | Order inside the wave / why |
|---|---|---|
| 1 | [ENG-F22-14](https://github.com/WrackedFella/moho/issues/181), [ENG-F22-15](https://github.com/WrackedFella/moho/issues/182), [ENG-F22-16](https://github.com/WrackedFella/moho/issues/183), [ENG-F22-17](https://github.com/WrackedFella/moho/issues/184), [ENG-F22-18](https://github.com/WrackedFella/moho/issues/185) | The confirmed defects, plus the voxel deletion that shrinks ENG-F22-02 and ENG-F10-03 |
| 2 | [ENG-F22-02](https://github.com/WrackedFella/moho/issues/169), [ENG-F22-01](https://github.com/WrackedFella/moho/issues/168), [ENG-F22-03](https://github.com/WrackedFella/moho/issues/170), [ENG-F22-13](https://github.com/WrackedFella/moho/issues/180) | Removals first: each later card in its area builds on them. ENG-F22-02 drops whatever ENG-F22-18 already removed |
| 3 | [ENG-F22-06](https://github.com/WrackedFella/moho/issues/173), [ENG-F22-07](https://github.com/WrackedFella/moho/issues/174) | After ENG-F22-02 (same voxel and lighting files); ENG-F22-06 also after ENG-F22-16, which moved the blocky vertices it pins. Both before ENG-F10-03 branches |
| 4 | [ENG-F22-05](https://github.com/WrackedFella/moho/issues/172), [ENG-F22-08](https://github.com/WrackedFella/moho/issues/175), [ENG-F22-04](https://github.com/WrackedFella/moho/issues/171), [ENG-F22-09](https://github.com/WrackedFella/moho/issues/176), [ENG-F22-10](https://github.com/WrackedFella/moho/issues/177), [ENG-F22-11](https://github.com/WrackedFella/moho/issues/178) | 05 and 08 after 01; 04 after 13; 09, 10 and 11 after 03. 09 before ENG-F21 moves the controller |
| 5 | [ENG-F22-12](https://github.com/WrackedFella/moho/issues/179), [ENG-F22-20](https://github.com/WrackedFella/moho/issues/187), [ENG-F22-21](https://github.com/WrackedFella/moho/issues/245), [ENG-F22-22](https://github.com/WrackedFella/moho/issues/261), [ENG-F22-24](https://github.com/WrackedFella/moho/issues/263) | 12 after 04 and 14; 20 after 09 and 10; 21 after 10 (same physics test module as 20); 22 and 24 have no dependency |
| 6 | [ENG-F22-19](https://github.com/WrackedFella/moho/issues/186) | After 13 and 04; no file shared with 12 or 23, so 12, 19 and 23 run in parallel |
| 7 | [ENG-F22-23](https://github.com/WrackedFella/moho/issues/262) | No dependency (disjoint files from 12 and 19) |

### 1.18 Card order (1.18–1.20)

Two lanes run side by side, and alongside [ENG-F20](https://github.com/WrackedFella/moho/issues/104).
Cards in one lane share files, so each waits on the one before it.

| Lane | Cards in order | Why |
|---|---|---|
| Level | [ENG-F14-01](https://github.com/WrackedFella/moho/issues/266) level meshes load and collide → [ENG-F14-02](https://github.com/WrackedFella/moho/issues/267) named markers | One importer; touches no physics, renderer or binary code |
| Physics and controller | [ENG-F15-01](https://github.com/WrackedFella/moho/issues/268) characters by handle → [ENG-F21-01](https://github.com/WrackedFella/moho/issues/271) walking from commands → [ENG-F15-02](https://github.com/WrackedFella/moho/issues/269) ray first hit → [ENG-F15-03](https://github.com/WrackedFella/moho/issues/270) hit volumes → [ENG-F21-02](https://github.com/WrackedFella/moho/issues/272) first-person camera | 01 changes the character API everything else builds on; the controller goes next so the strategy game's walking moves once. [ENG-F21-02](https://github.com/WrackedFella/moho/issues/272) changes the binary's camera wiring, so it also waits on [ENG-F20-02](https://github.com/WrackedFella/moho/issues/156) if their footprints meet |

## ENG-M2 — Engine MVP

**Intent:** The engine carries both games' current scopes, ranked by what the game
lines ask for.
**Gate:** the engine meets what the games need for a V1 release (cross-line gate:
[roadmap](../roadmap.md#milestone-gates-that-span-lines)). ENG-M2 runs in waves; each wave is planned from the
open engine requests (label `engine-request`) when the one before it nears its end.
Engine requests answered here: #302, #304–#307, #315, #316, #402, #425 (answered by #428), #435. #303 (routing over
changing terrain) is strategy-line work, not an engine item.

**Gate items, all must hold:**
- [ENG-F16](https://github.com/WrackedFella/moho/issues/228),
  [ENG-F17](https://github.com/WrackedFella/moho/issues/229),
  [ENG-F18](https://github.com/WrackedFella/moho/issues/230) and
  [ENG-F19](https://github.com/WrackedFella/moho/issues/231) done.
- **Save:** saves use the [ADR-0006](../../_todo/adr/0006-save-format-contract.md) envelope
  ([ENG-F2-01](https://github.com/WrackedFella/moho/issues/94), done); each game line adds its own save kinds
  ([ADR-0016](../../_todo/adr/0016-game-lines-own-their-save-kinds.md)).

Not gate items, but in ENG-M2: [ENG-F25](https://github.com/WrackedFella/moho/issues/346) (before SG-F4's marks-persist card), ENG-F23, ENG-F24, [ENG-F9](https://github.com/WrackedFella/moho/issues/234),
[ENG-F6](https://github.com/WrackedFella/moho/issues/233) seeded RNG, pause and speed, the bug cards, and the engine's own goals
(graphics and physics are goals in their own right): ENG-F28, ENG-F29, ENG-F31, ENG-F47 and
[ENG-F32](https://github.com/WrackedFella/moho/issues/491) movement momentum and footing. Perf criteria are measured on the lowest target GPU, a GTX 1080.

### Engine waves

Items in one wave touch disjoint crates and run in parallel. A later wave starts as
its consumers near, not when the earlier wave fully closes.

| # | Item | Requests | Consumer | Wave | Depends on |
|---|---|---|---|---|---|
| 2.1 | [ENG-F21-03](https://github.com/WrackedFella/moho/issues/330): a character that leaves the ground keeps its momentum (`moho_physics`, reproduce first) | #302 | possession, FPS movement | 1 | — |
| 2.2 | [ENG-F18-01](https://github.com/WrackedFella/moho/issues/331): saved settings survive a later console command (binary, `flagstone_ui`) | #179 comment | strategy settings; FPS via ENG-F18 | 1 | — |
| 2.3 | [ENG-F18-02](https://github.com/WrackedFella/moho/issues/332): menu music plays from `assets/` (`flagstone_ui`) | #186 check | strategy start menu | 1 | — |
| 2.3.1 | [ENG-F18-03](https://github.com/WrackedFella/moho/issues/333): Escape pauses the game in place instead of reloading the world (binary, `flagstone_ui`) | Justin | strategy play; FPS via ENG-F18 | 1 | — |
| 2.4 | [ENG-F16](https://github.com/WrackedFella/moho/issues/228) positional audio, with the `moho_audio` system tests deferred from ENG-F22 (priority) | — | FPS GDD §10; strategy cues | 1 | — |
| 2.5 | [ENG-F6](https://github.com/WrackedFella/moho/issues/233) seeded RNG (reopened): [ENG-F6-01](https://github.com/WrackedFella/moho/issues/335) | #316 | FPS-F2-02 (#299); strategy world gen | 1 | — |
| 2.5.1 | [ENG-F25](https://github.com/WrackedFella/moho/issues/346) a game line adds save files without changing the engine ([ADR-0016](../../_todo/adr/0016-game-lines-own-their-save-kinds.md)): [ENG-F25-01](https://github.com/WrackedFella/moho/issues/347) (priority) | — | SG-F4 marks persist; FPS saves | 1 | before SG-F4's marks-persist card |
| 2.6 | [ENG-F23](https://github.com/WrackedFella/moho/issues/327): the game knows what is under the pointer (new) | #304 | SG-F5 select; SG-F4 mark; SG-F3 place | 2 | — |
| 2.7 | [ENG-F24](https://github.com/WrackedFella/moho/issues/328): the game marks places in the world (new): markers first | #305 | SG-F5, SG-F4, SG-F3 | 2 | — |
| 2.8 | [ENG-F9](https://github.com/WrackedFella/moho/issues/234) domain tests catch behaviour changes (from ENG-M1's 1.3); done (#478) | — | SG-F4 | 2–3 | before SG-F4 |
| 2.9 | [ENG-F11-04](https://github.com/WrackedFella/moho/issues/334): the simulation pauses and runs at 1x, 2x or 3x (`moho_app`) | #307 | SG-F4 follow-up; FPS pause | 3 | SG-F4's skeleton |
| 2.10 | [ENG-F24-03](https://github.com/WrackedFella/moho/issues/329): the game hides the world above a chosen height (renderer) | #306 | SG-F4 underground marks | 3 | ENG-F24's first card |
| 2.11 | [ENG-F18](https://github.com/WrackedFella/moho/issues/230) console (priority): [ENG-F18-05](https://github.com/WrackedFella/moho/issues/403) the FPS opens a console and runs its own commands, then [ENG-F18-06](https://github.com/WrackedFella/moho/issues/404) renderer and sound commands | #402 | FPS-F2-06; FPS feature testing | 2 | #403 after #401 (FPS-F2-03, shares searchlight's game module) |
| 2.11.1 | [ENG-F18-07](https://github.com/WrackedFella/moho/issues/405): a game's own setting survives a relaunch (priority) | #402 | FPS-F2-06 `tgm` | 2 | #354; before #377 and #379 (shared prefs) |
| 2.11.2 | [ENG-F18-08](https://github.com/WrackedFella/moho/issues/406): strategy on the shared console | — | strategy console | 4 | #403, #404 |
| 2.11.3 | [ENG-F18-09](https://github.com/WrackedFella/moho/issues/407): a game draws text on screen from its own crates (pulled forward) | #315 | FPS Phase 2 HUD | 2 | #403; after #376; rebases on #406 if that lands first (`moho_ui_shell` host) |
| 2.11.4 | [ENG-F18-10](https://github.com/WrackedFella/moho/issues/428): a game prints a line in its console after it acts on a command | #425 | FPS-F2-06 `tgm` | 2 | #403 |
| 2.11.5 | [ENG-F18-16](https://github.com/WrackedFella/moho/issues/447): the player sets how often the world autosaves | #435 | SG-F2-03 (#343) | 1–2 gaps | flagstone's read after #343 |
| 2.11.6 | [ENG-F18](https://github.com/WrackedFella/moho/issues/230) menu screens and their stack ([ENG-F18-11](https://github.com/WrackedFella/moho/issues/695)), engine settings controls ([-12](https://github.com/WrackedFella/moho/issues/696)), a game's own settings rows ([-17](https://github.com/WrackedFella/moho/issues/697)), named-choice rows ([-25](https://github.com/WrackedFella/moho/issues/1073), answering [#1060](https://github.com/WrackedFella/moho/issues/1060), fast-tracked), item lists ([-18](https://github.com/WrackedFella/moho/issues/698)) and actions on a row ([-22](https://github.com/WrackedFella/moho/issues/898), answering [#893](https://github.com/WrackedFella/moho/issues/893)), the Controls page ([-13](https://github.com/WrackedFella/moho/issues/747), details [-14](https://github.com/WrackedFella/moho/issues/749), answering [#728](https://github.com/WrackedFella/moho/issues/728)), readable menus ([-19](https://github.com/WrackedFella/moho/issues/820)) and master volume ([-20](https://github.com/WrackedFella/moho/issues/821)), answering [#808](https://github.com/WrackedFella/moho/issues/808) and [#809](https://github.com/WrackedFella/moho/issues/809); specified by [#444](https://github.com/WrackedFella/moho/issues/444) and [FPS-F3](https://github.com/WrackedFella/moho/issues/457) | #444, #728, #808, #809, #893, #1060 | FPS-F3-03 [#460](https://github.com/WrackedFella/moho/issues/460); -17 FPS-F4-03 [#609](https://github.com/WrackedFella/moho/issues/609); -18 FPS-M2 inventory; -22 FPS-F6-03 [#597](https://github.com/WrackedFella/moho/issues/597); -13, -14 FPS-F14 [#718](https://github.com/WrackedFella/moho/issues/718) (-14 is its cut line); -19 FPS-F17-01 [#811](https://github.com/WrackedFella/moho/issues/811); -20 FPS-F17-02 [#812](https://github.com/WrackedFella/moho/issues/812); -25 FPS-F7-06 [#632](https://github.com/WrackedFella/moho/issues/632), FPS-F20-01 [#922](https://github.com/WrackedFella/moho/issues/922) | 4, beside 5 | #695 → #696 → #697 → #609 (#609 adds the head-bob row on -17's game slider and `[game]` storage); #698 after #695 and -19 #820 (shared `menu.rs`; not beside -14 or -20); -22 after #698 (extends its lists screen; not beside -14 or -20); -13 after #696, then -14 (-14's kind picker offers double press once 2.14's -04 lands); -19 and -20 after #696, in either order; -25 after #697 (done), not beside another `menu.rs` PR |
| 2.12 | [ENG-F19](https://github.com/WrackedFella/moho/issues/231) layered content; then a game lists every definition of a kind, in ascending id order ([#1395](https://github.com/WrackedFella/moho/issues/1395) ENG-F19-03, answering [#1394](https://github.com/WrackedFella/moho/issues/1394); fast-tracked 2026-12-04) | #1394 | FPS Phase 2; FPS-F10-11 [#1344](https://github.com/WrackedFella/moho/issues/1344) armoury launch check | 4; -03 now | — |
| 2.13 | [ENG-F17](https://github.com/WrackedFella/moho/issues/229) navigation over static levels (done; cover, exposure and hidden-route queries move to ENG-F42, row 2.13.1) | — | FPS enemy chase and patrol | 4 | — |
| 2.13.1 | [ENG-F42](https://github.com/WrackedFella/moho/issues/638) a route the game's cost rule shapes: costly area avoided, ruled-out area never crossed ([ENG-F42-01](https://github.com/WrackedFella/moho/issues/1070) spike, then [-02](https://github.com/WrackedFella/moho/issues/1071); extends seam 11; fast-tracked from ENG-M3 3.4c; cover stays the level's authored markers) | FPS-F11 comment on #638 | FPS-F11-06 [#1057](https://github.com/WrackedFella/moho/issues/1057) flank | 5 | ENG-F17 (done); -01 now, -02 after it once FPS-F11-05 [#1056](https://github.com/WrackedFella/moho/issues/1056) is underway (`moho_level` only, so it runs beside wave 5) |
| 2.14 | [ENG-F26](https://github.com/WrackedFella/moho/issues/359): one key carries tap, hold, modifier and toggle actions (new; `moho_input`, settings display); [ENG-F26-04](https://github.com/WrackedFella/moho/issues/748) adds a double press (answers [#729](https://github.com/WrackedFella/moho/issues/729)) | Justin; #729 | strategy sprint toggle; FPS reload, check mag, unjam; FPS-F14-06 [#724](https://github.com/WrackedFella/moho/issues/724) | 4 | before ENG-F18's keybind card |
| 2.15 | [ENG-F27](https://github.com/WrackedFella/moho/issues/361): the game lines are called flagstone and searchlight; one card per line ([#362](https://github.com/WrackedFella/moho/issues/362) FPS, [#363](https://github.com/WrackedFella/moho/issues/363) strategy) | Justin | ENG-F5 split (ENG-M3) | 1–2 gaps | cards done; #362 after #358; #363 after #355, before #331 |
| 2.16 | [ENG-F28](https://github.com/WrackedFella/moho/issues/373): mouse look feels like a Source game (raw, per-frame look; sensitivity, smoothing, acceleration and vsync settings) | Justin | FPS prototype feel; strategy first-person camera | 2 | prefs and settings cards after #331, #333, #354, #405 |
| 2.17 | [ENG-F29](https://github.com/WrackedFella/moho/issues/479): light reads true in caves, at night and under open sky (light composition; not a gate item) | — | SG-F7-05 and #474 checks; searchlight arena ambient | 2 | -01 lands with SG-F7-05; -02 after #469; -03 and -04 follow; -04 then [-05 bloom](https://github.com/WrackedFella/moho/issues/503) by the end of ENG-M2; [-06 auto-exposure](https://github.com/WrackedFella/moho/issues/504) opens ENG-M3, tuned once beside ENG-F30 |
| 2.17.1 | [ENG-F47](https://github.com/WrackedFella/moho/issues/759): sun shadows are crisp and stable (cascades with a normal-offset bias, a stable filter with Video tab rows, world-unit PCSS on High and Ultra; not a gate item) | Justin | both games' outdoor scenes; ENG-F31 mirrors and ENG-F30 GI reuse its maps | 5 | [-01](https://github.com/WrackedFella/moho/issues/760) → [-02](https://github.com/WrackedFella/moho/issues/761) → [-03](https://github.com/WrackedFella/moho/issues/762); -01 after [#701](https://github.com/WrackedFella/moho/issues/701) merges (shared shadow-pass files); before [ENG-F31-01](https://github.com/WrackedFella/moho/issues/486) |
| 2.18 | [ENG-F31](https://github.com/WrackedFella/moho/issues/481): mirrors and water reflect the world (mirrors, SSR, water; not a gate item) | Justin (must-have) | searchlight arena mirror and pool | 4 | after ENG-F29-04; its plane declaration is a new seam (ADR), settled before the ENG-F5 split gate; [ENG-F31-04](https://github.com/WrackedFella/moho/issues/1436) (the arena's mirror is always declared, and only valid planes reach the renderer; fix from the #486 review) after [#487](https://github.com/WrackedFella/moho/issues/487), before [#488](https://github.com/WrackedFella/moho/issues/488); [ENG-F31-06](https://github.com/WrackedFella/moho/issues/1764) (the player's own head is hidden from their own view only; mirrors, water, shadows and other players' views draw it; answers [#1736](https://github.com/WrackedFella/moho/issues/1736)) any time |
| 2.19 | [ENG-F32](https://github.com/WrackedFella/moho/issues/491): movement keeps its momentum and its footing (Source `accelerate`, half-step gravity, shape-cast ground and stick-to-floor, crease clip, queued effects with the ADR superseding [ADR-0014](../../_todo/adr/0014-characters-move-by-velocity.md), jump re-press, one gravity, hull as game data, replay determinism test; not a gate item) | Justin | searchlight feel; flagstone possession; ENG-F33, ENG-F34 and the ENG-M3 ADR-0011 proof build on it | 2–3 | [#494](https://github.com/WrackedFella/moho/issues/494), [#495](https://github.com/WrackedFella/moho/issues/495), [#496](https://github.com/WrackedFella/moho/issues/496) first (one TL thread, shared `movement.rs`), then [#497](https://github.com/WrackedFella/moho/issues/497), then the rest; `moho_physics` only, so it runs beside every renderer and UI item |
| 2.20 | [ENG-F38](https://github.com/WrackedFella/moho/issues/634): meshes move without being uploaded again (transform per mesh handle, instances; amends seam 2); [ENG-F38-02](https://github.com/WrackedFella/moho/issues/946) a placed mesh casts a shadow without being drawn in view (answers [#917](https://github.com/WrackedFella/moho/issues/917), FPS-F4 slice 1 shadow body) | Searchlight list 2.4; #917 | enemies, loose objects, models, effects | 5 | first in wave 5; #946 not beside [ENG-F47-03](https://github.com/WrackedFella/moho/issues/762) (shared shadow pass) |
| 2.21 | [ENG-F48](https://github.com/WrackedFella/moho/issues/773): loose objects fall, tumble, settle and are picked up (primitive shapes, thin-floor safety, stable ids, ray pick and remove, state in the replay hash; characters ignore them; answers [#600](https://github.com/WrackedFella/moho/issues/600)) | #600 | FPS-F9-04 | 5 | 2.20; fast-tracked (FPS-F9, FPS-F7-06): [#777](https://github.com/WrackedFella/moho/issues/777) → [#778](https://github.com/WrackedFella/moho/issues/778) → [#779](https://github.com/WrackedFella/moho/issues/779) and ENG-F50-02 [#891](https://github.com/WrackedFella/moho/issues/891) → [#780](https://github.com/WrackedFella/moho/issues/780) → [#781](https://github.com/WrackedFella/moho/issues/781) |
| 2.22 | [ENG-F39](https://github.com/WrackedFella/moho/issues/635) slices 1 to 3: models with named nodes and textured materials, sockets, rig and clips with sim-readable bone poses | [#543](https://github.com/WrackedFella/moho/issues/543); list 2.6, 2.12, 2.13 | FPS-F12-01, FPS-F4 slice 3, FPS-F12-02 | 5 | 2.20; beside 2.21 |
| 2.22.1 | [ENG-F39](https://github.com/WrackedFella/moho/issues/635) slice 4's sim-timed, cancellable and upper-body parts and slice 5 for FPS-F8 (fast-tracked from 3.4b): [ENG-F39-07](https://github.com/WrackedFella/moho/issues/943) a clip lasts as long as the sim says and stops on cancel, [-08](https://github.com/WrackedFella/moho/issues/944) a clip plays on the upper body over the legs' clip, [-09](https://github.com/WrackedFella/moho/issues/945) a held part moves to another bone or leaves into the world at a sim tick, [-10](https://github.com/WrackedFella/moho/issues/964) the upper body follows the aim pitch the sim sets, [-13](https://github.com/WrackedFella/moho/issues/1191) the upper body turns toward the aim yaw the sim sets, legs keep their facing | [#543](https://github.com/WrackedFella/moho/issues/543), [#954](https://github.com/WrackedFella/moho/issues/954), [#1182](https://github.com/WrackedFella/moho/issues/1182) | FPS-F8 reload, FPS-F8-01 body holds the rifle, FPS-F11/FPS-F12 enemies aiming, FPS-F8-14 [#1189](https://github.com/WrackedFella/moho/issues/1189) upper body follows the aim, FPS-F7-06 [#632](https://github.com/WrackedFella/moho/issues/632) | 5 | [ENG-F39-05 #655](https://github.com/WrackedFella/moho/issues/655) (ADR-0039 lands with it); #943 → #944 → #964; #945 after #655, beside #943; #1191 after [#1132](https://github.com/WrackedFella/moho/issues/1132) (row 3.4n; same files) |
| 2.22.2 | [ENG-F56](https://github.com/WrackedFella/moho/issues/1199): a character's view is read from its posed body, in first or third person ([ADR-0046](../../_todo/adr/0046-a-characters-view-is-read-from-its-posed-body.md); [-01](https://github.com/WrackedFella/moho/issues/1200) eye from the pose, looking down moves it over the chest, [-02](https://github.com/WrackedFella/moho/issues/1201) head bob share with 0 as none, [-03](https://github.com/WrackedFella/moho/issues/1202) third-person orbit view clear of walls, [-04](https://github.com/WrackedFella/moho/issues/1203) hands follow a held item's grip points, [-05](https://github.com/WrackedFella/moho/issues/1204) renderer-owned reversed-Z projection, [-06](https://github.com/WrackedFella/moho/issues/1635) the game says which way each elbow points, answering [#1631](https://github.com/WrackedFella/moho/issues/1631), [-07](https://github.com/WrackedFella/moho/issues/1654) a moved hand or foot keeps its elbow or knee bending the clip's way) | Justin (first-person body spike, 2026-11-29) | Searchlight first-person body and FPS-F10-10 [#1185](https://github.com/WrackedFella/moho/issues/1185); Flagstone possession and its third-person swap | 5 | Prioritised (see Wave 5): -01 after 2.22.1's ENG-F39-13 [#1191](https://github.com/WrackedFella/moho/issues/1191) (same pose code); #1191 → -01 → -02 → -04 (same `moho_level::anim` files); -03 (`moho_physics` only) and -05 (renderer and projection sites) beside the chain; -06 after -04, before FPS sprint 4 ([#1632](https://github.com/WrackedFella/moho/issues/1632)); -07 after -06 (same files), before FPS-F26-01 [#1190](https://github.com/WrackedFella/moho/issues/1190) |
| 2.23 | [ENG-F40](https://github.com/WrackedFella/moho/issues/636) slice 1: [#763](https://github.com/WrackedFella/moho/issues/763) tracer followed by handle (FPS-M1.3, first), then [#764](https://github.com/WrackedFella/moho/issues/764) muzzle flash and impact marks and [#765](https://github.com/WrackedFella/moho/issues/765) effects setting | list 2.9, 2.18 | FPS-M1.3 bullets fly; FPS-M2 gunplay feel | 5 | 2.20 |
| 2.24 | [ENG-F14-03](https://github.com/WrackedFella/moho/issues/639): markers carry their size | list 2.2 | FPS-F10 test levels, FPS-M5 safe rooms | 5 | — |
| 2.25 | [ENG-F43](https://github.com/WrackedFella/moho/issues/642): characters crouch, go prone and lean, with clearance (hit volumes the game poses, crouch with a clearance query, prone through crouch, lean; answers [#544](https://github.com/WrackedFella/moho/issues/544) and takes crouch from [ENG-F33](https://github.com/WrackedFella/moho/issues/492)); [ENG-F43-05](https://github.com/WrackedFella/moho/issues/1279) a grounded character's feet and eye sit on the ground in every stance (the engine owns centre-above-feet, skin included; answers [#1274](https://github.com/WrackedFella/moho/issues/1274)) | #544, #1274 | FPS-M1.2 slice 2; #1279: Searchlight eye and hit volumes, ENG-F56-01 [#1200](https://github.com/WrackedFella/moho/issues/1200) eye root | 5 | ENG-F32 through [#501](https://github.com/WrackedFella/moho/issues/501) and [#502](https://github.com/WrackedFella/moho/issues/502); one chain with ENG-F32's last cards: #497 → #498 → #499 → #500 → #643 → #501 → #502 → #644 → #645 → #646; #1279 (P2, not fast-tracked) after the 2.22.2 ENG-F56 chain |
| 2.27 | [ENG-F14-04](https://github.com/WrackedFella/moho/issues/750) a game unloads a level completely, then [-05](https://github.com/WrackedFella/moho/issues/752) switching levels is a replayable step (name and file hash recorded; pulled forward from 3.4f; answers [#739](https://github.com/WrackedFella/moho/issues/739)) | #739 | FPS-F10 test levels, FPS-M2 first level | 5 | -04 after 2.20 (releases its placements); -05 after -04 |
| 2.26 | [ENG-F45](https://github.com/WrackedFella/moho/issues/714): the replay is measured across operating systems, and engine sim math stops depending on the OS (R.2 quick wins: three-OS replay-hash report, rapier `enhanced-determinism`, `libm` in movement with a lint; not a gate item, picks neither lockstep nor snapshot) | — | Netcode ADR (ENG-M5+); two-sim proof (3.5) reuses the state hash | 5 | — (`moho_physics`, CI and Cargo features only, so it runs beside wave 5) |
| 2.28 | [ENG-F49](https://github.com/WrackedFella/moho/issues/836): agents check menus by role and label without a window (`egui_kittest` on `moho_ui_shell`, in `just check`), after a spike that also measures whether offscreen frames repeat on a software adapter in CI; frame checks only if it does, in an opt-in acceptance command (answers [#835](https://github.com/WrackedFella/moho/issues/835); scripted gameplay checks need no engine work: `HeadlessLoop`; not a gate item) | #835 | devflow acceptance review (ACC-F1) on both lines | 5 | — (tests, dev-dependencies and CI only, so it runs beside wave 5) |
| 2.29 | [ENG-F50](https://github.com/WrackedFella/moho/issues/887): a saved world's engine state comes back exactly (character, loose-object and loop records with a restore, per [ADR-0040](../../_todo/adr/0040-a-loaded-save-plays-on-as-if-never-saved.md); answers [#884](https://github.com/WrackedFella/moho/issues/884); dynamic bodies exact only at the load tick; not a gate item) | #884 | SG-F4-06 [#440](https://github.com/WrackedFella/moho/issues/440) (STRAT-M3); FPS first mid-play save | 5 | — (`moho_physics` and `moho_app` only, so it runs beside wave 5) |
| 2.30 | [ENG-F51](https://github.com/WrackedFella/moho/issues/951): a built game finds the files it ships with (a folder named at launch overrides assets per file, placeholders fill the rest, tests see placeholders only; a build runs outside the checkout; fast-tracked 2026-11-25; answers [#948](https://github.com/WrackedFella/moho/issues/948); not a gate item) | #948 | FPS-F12-01 [#631](https://github.com/WrackedFella/moho/issues/631) (first art from the searchlight-assets repo); ENG-F5 exit 3 | 5 | — ([-01](https://github.com/WrackedFella/moho/issues/952) first, then [-02](https://github.com/WrackedFella/moho/issues/996), then [-03](https://github.com/WrackedFella/moho/issues/997)) |
| 2.31 | [ENG-F44](https://github.com/WrackedFella/moho/issues/661) slice 3: a game holds physics bodies and colliders by engine ids, and no rapier type is in `moho_physics`' public API ([ENG-F44-03](https://github.com/WrackedFella/moho/issues/712), which commits ADR-0038; slices 1 and 2, the renderer's, are done; not a gate item) | — | flagstone (props, terrain colliders); the once-per-milestone rapier upgrade; ENG-F5 split (3.6) | 5 | [#779](https://github.com/WrackedFella/moho/issues/779); not beside [ENG-F48-06 #781](https://github.com/WrackedFella/moho/issues/781) (both edit `loose.rs` and `moho_physics/Cargo.toml`); lands while few callers hold rapier handles, before ENG-F34 (3.4) and ENG-F54 (3.4l) add more |
| 2.32 | [ENG-F18](https://github.com/WrackedFella/moho/issues/230) item screens for FPS-F19 (UI, priority 2): [#1248](https://github.com/WrackedFella/moho/issues/1248) ENG-F18-27 slots placed where the game says, then [#1249](https://github.com/WrackedFella/moho/issues/1249) -28 captions over slots (answering [#1222](https://github.com/WrackedFella/moho/issues/1222)); [#1245](https://github.com/WrackedFella/moho/issues/1245) -29 tooltip parts: stat bars with marked spans by role, a values row, a condition bar, and [#1246](https://github.com/WrackedFella/moho/issues/1246) -30 a compared tooltip with the game's caption (answering [#1223](https://github.com/WrackedFella/moho/issues/1223)); a key bar on any shell screen, with the game's entries and their bound keys, chosen by key or click, the focused row named on lists screens: [#1247](https://github.com/WrackedFella/moho/issues/1247) -33 (answering [#1224](https://github.com/WrackedFella/moho/issues/1224)). Then a click selects a row, cell or slot and the game is told (selection apart from focus; click selects, drag moves, double click runs the first action; the bar names the selected row): [#1275](https://github.com/WrackedFella/moho/issues/1275) -34 (answering [#1266](https://github.com/WrackedFella/moho/issues/1266)); the game pins a tooltip at a row, hides the focused one and asks which popup shows: [#1281](https://github.com/WrackedFella/moho/issues/1281) -35, and a press on empty space reaches the game naming its list or none: [#1282](https://github.com/WrackedFella/moho/issues/1282) -36 (answering [#1268](https://github.com/WrackedFella/moho/issues/1268)); a screen over a running game passes the inputs it does not use back to the game, so play keeps what the screen leaves (the shell layer over ENG-F26-05 [#1277](https://github.com/WrackedFella/moho/issues/1277)): [#1291](https://github.com/WrackedFella/moho/issues/1291) -37 (answering [#1286](https://github.com/WrackedFella/moho/issues/1286)). After -30, the shell's hotspot files split by concern, behaviour-preserving with no API change, so later cards that share no concern file can run side by side: [#1356](https://github.com/WrackedFella/moho/issues/1356) -38 (answering [#1354](https://github.com/WrackedFella/moho/issues/1354)). Each widget draws by named paint role (FPS-F27 [#1220](https://github.com/WrackedFella/moho/issues/1220)); not a gate item | #1222, #1223, #1224, #1266, #1268, #1286, #1354 | FPS-F19-13 walking with the inventory open; FPS-F19-08 [#1226](https://github.com/WrackedFella/moho/issues/1226) paper-doll; FPS-F19-09 [#1227](https://github.com/WrackedFella/moho/issues/1227) compare, FPS-F25 [#1124](https://github.com/WrackedFella/moho/issues/1124) later; FPS-F19-06 [#1218](https://github.com/WrackedFella/moho/issues/1218) Sort, FPS-F19-07 [#1219](https://github.com/WrackedFella/moho/issues/1219) Details; FPS-F19-04 [#1216](https://github.com/WrackedFella/moho/issues/1216) stack breakdown; FPS-F19-12 [#1270](https://github.com/WrackedFella/moho/issues/1270) Details pin and dismiss | 5 (late) | 2.11.6 and 3.4g (done); after the ENG-F56 chain is queued (see Wave 5). One at a time until -38 lands (all edit `moho_ui_shell` `lists.rs` and `menu.rs`); after it, cards that share no concern file may run side by side: #1247 → #1248 → #1246 → #1356 → #1249 → #1245 → #1275 → #1281 → #1282 → #1291; -28 after -27; -29 also after ENG-F55-02 [#1049](https://github.com/WrackedFella/moho/issues/1049) (text width, 3.4m). The first to land adds the shell's paint roles, the rest add theirs |
| 2.33 | [ENG-F26](https://github.com/WrackedFella/moho/issues/359) a game sees the frame the next input tick will report without consuming it ([#1298](https://github.com/WrackedFella/moho/issues/1298) ENG-F26-06, answering [#1297](https://github.com/WrackedFella/moho/issues/1297); fast-tracked: FPS-F4-11 [#990](https://github.com/WrackedFella/moho/issues/990) waits on it), then one key does a different action in each game state: actions name the game's states, only the live state's actions fire and resolve, and the engine answers whether two actions can be live together ([#1277](https://github.com/WrackedFella/moho/issues/1277) ENG-F26-05, answering [#1269](https://github.com/WrackedFella/moho/issues/1269); not a gate item) | #1297, #1269 | FPS-F4-11 #990 prone turn preview; FPS-F19 key bars (R = Loot all in a container); FPS-F14 [#718](https://github.com/WrackedFella/moho/issues/718) conflict check | 5 (late) | 2.14 (done); `moho_input` only, so it runs beside 2.32. #1298 before #1277 (both edit `action_map.rs`) |
| 2.34 | [ENG-F18](https://github.com/WrackedFella/moho/issues/230) framed item screens for FPS-F19 (UI, priority 2): [#1553](https://github.com/WrackedFella/moho/issues/1553) ENG-F18-46 each list laid out in an area of its own (no visible change), [#1541](https://github.com/WrackedFella/moho/issues/1541) -39 a centred frame with its lists in columns and wells, [#1542](https://github.com/WrackedFella/moho/issues/1542) -40 header lines with text and a bar, [#1543](https://github.com/WrackedFella/moho/issues/1543) -41 true grids with empty rows and a scrollbar, [#1562](https://github.com/WrackedFella/moho/issues/1562) -48 a UI that keeps its layout at every window size and only scales (Justin, 2026-12-26), [#1544](https://github.com/WrackedFella/moho/issues/1544) -42 a Details card docked in a column that stacks lists, [#1554](https://github.com/WrackedFella/moho/issues/1554) -47 a pinned tooltip that expands over that column, and [#1547](https://github.com/WrackedFella/moho/issues/1547) -45 tabs (answering [#1539](https://github.com/WrackedFella/moho/issues/1539)); [#1545](https://github.com/WrackedFella/moho/issues/1545) -43 a prompt on a focused card or list, and [#1546](https://github.com/WrackedFella/moho/issues/1546) -44 an overlay of an icon and words on a cell (answering [#1540](https://github.com/WrackedFella/moho/issues/1540): the game holds what is expanded); then the game can start a row's action for the player, so a key bar entry can ask for a second row: [#1622](https://github.com/WrackedFella/moho/issues/1622) -49 (answering [#1619](https://github.com/WrackedFella/moho/issues/1619)). A screen without a frame is unchanged; each part draws by named paint role; not a gate item | #1539, #1540, #1619 | FPS-F19 [#1217](https://github.com/WrackedFella/moho/issues/1217), [#1226](https://github.com/WrackedFella/moho/issues/1226), [#1219](https://github.com/WrackedFella/moho/issues/1219), [#1216](https://github.com/WrackedFella/moho/issues/1216), [#1549](https://github.com/WrackedFella/moho/issues/1549) More, [#1550](https://github.com/WrackedFella/moho/issues/1550) effect icons, [#1551](https://github.com/WrackedFella/moho/issues/1551) tabs; FPS-F32 [#1521](https://github.com/WrackedFella/moho/issues/1521); FPS-F25 [#1124](https://github.com/WrackedFella/moho/issues/1124); FPS-F27 [#1220](https://github.com/WrackedFella/moho/issues/1220) roles | 5 (late) | 2.32 (done). One at a time, since all but -48 edit `moho_ui_shell` `lists/`: -46 → -39 → -40 → -41 → -42 → -47 → -43 → -44 → -45 → -49; -48 after -41, beside -42 |
| 2.35 | [ENG-F18](https://github.com/WrackedFella/moho/issues/230) toasts (UI, priority 2): [#1714](https://github.com/WrackedFella/moho/issues/1714) ENG-F18-50 a game sends a short message and the engine shows, stacks, times and fades it over any open screen, taking no input (answering [#1709](https://github.com/WrackedFella/moho/issues/1709)); not a gate item | #1709 | FPS-F34 [#1708](https://github.com/WrackedFella/moho/issues/1708), Searchlight sprint 7 | 5 (late) | [#1546](https://github.com/WrackedFella/moho/issues/1546); can run beside [#1547](https://github.com/WrackedFella/moho/issues/1547) and [#1622](https://github.com/WrackedFella/moho/issues/1622) |
| 2.36 | [ENG-F18](https://github.com/WrackedFella/moho/issues/230) playtest fixes to toasts, item screens and settings (UI, priority 2): [#1759](https://github.com/WrackedFella/moho/issues/1759) ENG-F18-51 a new toast updates one that is showing (answering [#1737](https://github.com/WrackedFella/moho/issues/1737)); [#1760](https://github.com/WrackedFella/moho/issues/1760) -52 a drag outlines its target whole and the drop names it ([#1734](https://github.com/WrackedFella/moho/issues/1734)); [#1761](https://github.com/WrackedFella/moho/issues/1761) -53 a waiting pick shows which items fit ([#1738](https://github.com/WrackedFella/moho/issues/1738)); [#1762](https://github.com/WrackedFella/moho/issues/1762) -54 a settings page marks unapplied changes ([#1739](https://github.com/WrackedFella/moho/issues/1739)); [#1763](https://github.com/WrackedFella/moho/issues/1763) -55 the resolution row tells the truth in every window mode ([#1735](https://github.com/WrackedFella/moho/issues/1735)); then the game can carry an item for the player and is told when a carry starts and ends ([#1777](https://github.com/WrackedFella/moho/issues/1777) -56), and a key bar entry can be bound to Shift, Ctrl or Alt and a click on an item ([#1778](https://github.com/WrackedFella/moho/issues/1778) -57) (answering [#1769](https://github.com/WrackedFella/moho/issues/1769)); then a key bar entry can act on a hold while a tap of the same key does something else ([#1789](https://github.com/WrackedFella/moho/issues/1789) -58), and the game opens an item's action list itself, in place of Space ([#1790](https://github.com/WrackedFella/moho/issues/1790) -59) (answering [#1782](https://github.com/WrackedFella/moho/issues/1782)); then a list on an item screen has its own actions, opened by a right-click on empty space ([#1825](https://github.com/WrackedFella/moho/issues/1825) -60, answering [#1823](https://github.com/WrackedFella/moho/issues/1823)), and the game can ask which row action waits for its second item ([#1826](https://github.com/WrackedFella/moho/issues/1826) -61, answering [#1822](https://github.com/WrackedFella/moho/issues/1822)); not a gate item | #1734, #1735, #1737, #1738, #1739, #1769, #1782, #1822, #1823 | FPS-F34 [#1708](https://github.com/WrackedFella/moho/issues/1708), FPS-F19 [#930](https://github.com/WrackedFella/moho/issues/930), FPS-F17 [#810](https://github.com/WrackedFella/moho/issues/810) | 5 (late) | -51 first; [#1622](https://github.com/WrackedFella/moho/issues/1622) → -52 → -53 → -56 → -57 → -58 → -59 → -54 → -55 → -60 → -61, one at a time, since they edit the same files |
| 2.37 | [ENG-F33](https://github.com/WrackedFella/moho/issues/492) first slices, moved up from ENG-M3: a game asks whether a character would fit somewhere ([#1768](https://github.com/WrackedFella/moho/issues/1768) ENG-F33-01), and a game carries a character along a path of its own ([#1779](https://github.com/WrackedFella/moho/issues/1779) ENG-F33-02, ADR-0051); answers [#1757](https://github.com/WrackedFella/moho/issues/1757); not a gate item | #1757 | FPS-F35 [#1748](https://github.com/WrackedFella/moho/issues/1748) vault, climb and slide, Searchlight sprint 7 | 5 (late) | -02 first, then -01 (both edit `moho_physics`); beside UI and renderer work |

- **Wave 1:** the bugs, ENG-F16, ENG-F6 and ENG-F25. They need no other ENG-M2 work.
- **Wave 2, before SG-F5 and SG-F4:** ENG-F23 and ENG-F24 unblock SG-F5; ENG-F9 comes before SG-F4.
  ENG-F28 (mouse feel) runs alongside; its settings cards queue behind the wave-1 prefs cards and ENG-F18-07.
  The ENG-F18 console (2.11, 2.11.1, 2.11.4) is pulled into wave 2 so the FPS can test features with it,
  and on-screen text (2.11.3) so the FPS HUD doesn't wait for the rest of ENG-F18.
- **Wave 3, SG-F4 follow-ups:** pause and speed, then the height slice, once SG-F4's walking skeleton exists.
  ENG-F32 (2.19) spans waves 2 and 3 in `moho_physics`, which nothing else in ENG-M2 touches; its API cards
  (#494–#497) go first because every later physics card would otherwise add callers.
- **Wave 4, before FPS Phase 2:** the rest of ENG-F18 (2.11.2 and 2.11.6), ENG-F19, ENG-F17 and ENG-F26.
  2.11.6 runs beside wave 5: its prerequisites are done and it touches `moho_ui_shell` and `searchlight`,
  not the physics or renderer crates wave 5 is in. It includes the inventory list, two panes and tooltips
  from #444's 2026-10-23 comment; the Controls page (-13, -14) comes with FPS-F14.
- **Wave 5, during FPS Phase 2:** what FPS-M2 needs after its entry (FPS Phase 2 is in ENG-M2's cross-line gate).
  ENG-F38 goes first, since loose objects, models and effects draw through it; then #600 and ENG-F39 in parallel.
  #543 moves here from ENG-M5+, and #544 with ENG-F33's crouch as ENG-F43, as the FPS line asked (2026-10-23).
  Level unload and switch (2.27) joins it from ENG-M3 for FPS-M2's first test level.
  Fast-tracked for blocked FPS cards (2026-11-25): FPS-F8's clips (2.22.1, from 3.4b), ENG-F48's
  cards (2.21) and the shadow-only placement (2.20) run ahead of wave-5 items no game waits on.
  Fast-tracked for a blocked FPS card (2026-12-04): ENG-F19-03 (2.12) runs ahead of every open ENG-M2 row, the
  ENG-F56 chain included; it touches only `moho_core/src/content.rs`, so it runs beside them.
  **Prioritised (Justin, 2026-11-29):** 2.22.1's ENG-F39-13 aim yaw ([#1191](https://github.com/WrackedFella/moho/issues/1191)) and
  2.22.2's ENG-F56 ([#1199](https://github.com/WrackedFella/moho/issues/1199), the first- and third-person view and body) run ahead of every other open
  ENG-M2 row (among them 2.11.6, 2.13.1, 2.19, 2.20, 2.21, 2.23, 2.25 and 2.27 to 2.30). Their cards are specced and queued as
  their specs land; a card of another row already queued or running keeps its place, and the rest follow once the
  ENG-F56 chain is queued. The rows keep their numbers and milestone.
  **Late wave 5 (Justin, 2026-11-29):** 2.32, the FPS-F19 item screens (slots, tooltip parts, key bar), is UI priority 2: it
  follows once the ENG-F56 chain is queued and runs beside it, since it touches only `moho_ui_shell`.
  2.33, state-scoped bindings (UI priority 2), runs beside 2.32: it touches only `moho_input`.
  2.34 (Justin, 2026-12-25), the framed item screens, follows 2.32 and touches only `moho_ui_shell`. Its layout cards
  (-46, -39 to -42 and -47) are fast-tracked, because FPS-F19 is being built.
  2.35 (Justin, 2026-12-29), toasts, waits only for ENG-F18-44 (#1546), which edits the same files. Nothing being
  built needs it yet, so it is not fast-tracked.
  2.36 (Justin, 2027-01-01), the fixes from the FPS sprint 2 playtest, starts with the toast card, which FPS-F34 uses
  in Searchlight's sprint 7. None blocks a card in progress, so none is fast-tracked.

### Out of ENG-M2

| Idea | Why it waits | Revisit when |
|---|---|---|
| A wall impact every tick (damage needs a threshold) | No consumer | The first impact-damage rule |
| Gamepad limits and turn speed (#151) | Closed, no request | A gamepad request |
| Shared A* between strategy routes and ENG-F17 | Neither exists yet | Both exist |
| Source-style baked FPS lighting tier | A second pipeline for one line | A measured FPS interior quality gap, or a target GPU that can't afford the dynamic path |
| DDGI-style probes | Leaks and blur aren't measured yet | ENG-F30 shows unacceptable leaks or blur |
| Box-projected room probes; Hi-Z, stochastic and temporal SSR | SSR cost, noise and indoor misses not measured | SSR exists and misses or noise look wrong |
| The player picks a UI size: Small (default), Medium or Large, for accessibility and play on a TV ([ENG-F18](https://github.com/WrackedFella/moho/issues/230)) | A future feature (Justin, 2026-12-26); it is one more factor in ENG-F18-48's scale | A game's playtest on a TV, or a settings pass before v1; more steps only if players ask |
| One global Low/Medium/High graphics preset | Too few Video rows yet | Four or more renderer quality rows (after ENG-F30) |
| Auto-exposure ([ENG-F29-06](https://github.com/WrackedFella/moho/issues/504)) | Tuned against the scene's energy, which ENG-F30 changes; doing it first means tuning twice | Start of ENG-M3, beside the ENG-F30 skeleton |
| Movement rules as data: modes, braking split, jump assists, air control, surface friction ([ENG-F33](https://github.com/WrackedFella/moho/issues/492); crouch and the clearance query are [ENG-F43](https://github.com/WrackedFella/moho/issues/642), wave 5, row 2.25) | Builds on ENG-F32's step order; a feature on its own | ENG-M3 |
| Characters and bodies move each other: push, weight, moving ground, char-vs-char, lookahead, contact events, CCD, per-collider material, and pushing ENG-F48's loose objects with impact reports on landing ([ENG-F34](https://github.com/WrackedFella/moho/issues/493)) | The biggest physics effort; needs ENG-F32's ground collider and effects | ENG-M3 |
| Loose objects take the shapes of models: convex hull colliders ([ENG-F48](https://github.com/WrackedFella/moho/issues/773) deferral) | The shape source is ENG-F39 models | The first model a game drops as a loose object |
| Non-vertical gravity and gravity volumes for bodies and characters ([ENG-F48](https://github.com/WrackedFella/moho/issues/773) deferral; gravity stays an input) | Not ruled out; no consumer asks yet | A game or sci-fi anomaly design asks |
| Fire-time fraction (Q1) and sub-tick jump (Q2, last, only if Q1 proves useful) | Q2 changes the step's shape; neither is needed for feel at one fixed rate | ENG-M5+ |
| Netcode ADR and a co-op session (includes applying a host snapshot of ENG-F48's loose objects to a client world) | Co-op for up to 4 players on both lines; ADR-0011, ENG-F32-04 and -09 and the per-slot tick input (ENG-F37, 3.4a) keep it open at near-zero cost | ENG-M5+, pulled by the first co-op GDD |
| Engine perception (sight, hearing, factions) | One consumer | Strategy pawns fight |
| AI and nav debug draw | No request | First AI or nav debugging pain on either line |
| Per-tick AI budget | Not measured | Cost at 50 pawns or Director handover |

## ENG-M3 — Seams land, then v1.0 and split

**Intent:** The engine's remaining seams land, then the boundary is settled and versioned.
A seam added after the split crosses three repos, so the features that add one come first
(sweeping changes first).
**Gate (all must hold):**
- The [ENG-F5](https://github.com/WrackedFella/moho/issues/232) gate: licences and the third-party
  notices file; the seam list named in [ADR-0012](../../_todo/adr/0012-engine-crate-map-for-m2.md) is unchanged by the last two
  FPS features; the `v1.0` tag.
- The seam list includes the ENG-F31 plane declaration, the ENG-F30 volume feed, the ENG-F35
  light-model seam and ENG-F34's collision policy and contact events.
- [ADR-0011](../../_todo/adr/0011-simulation-stays-network-ready.md) holds: two headless simulations fed the same recorded command and
  effect stream stay bit-equal over a session (ENG-F32-09 grown by one test; no transport).

Carded when ENG-M2 closes, in this order of dependency; none is a gate item on its own:

| # | Item | After | Note |
|---|---|---|---|
| 3.1 | [ENG-F29-06](https://github.com/WrackedFella/moho/issues/504) exposure adapts to the scene | #485 | Opens ENG-M3 so it is tuned once against the final energy |
| 3.2 | [ENG-F30](https://github.com/WrackedFella/moho/issues/480) light bounces off what's around it: skeleton on strategy terrain, then sun, emissive, FPS voxelisation | #485; GPU named (GTX 1080, 2 ms at 1080p) | Researched when carded; adds the volume-feed seam |
| 3.2.1 | [ENG-F35](https://github.com/WrackedFella/moho/issues/509) the sim knows how lit a place is (FPS stealth; direct light from sim data through rays, ADR-0011) | — (slice 4, a coarse bounce grid fed by static lights so a bounce-lit room reads as lit, after ENG-F30's FPS voxelisation slice) | Adds the light-model seam (own ADR in its first card); carded with ENG-M3 |
| 3.3 | [ENG-F33](https://github.com/WrackedFella/moho/issues/492) movement rules are game data | ENG-F32 | Modes, unstick, braking split, jump assists, air control, surface friction (crouch is ENG-F43, row 2.25; first slices in row 2.37) |
| 3.4 | [ENG-F34](https://github.com/WrackedFella/moho/issues/493) characters and bodies move each other | ENG-F32-03, -04 | Absorbs ENG-F21's deferred props row; adds the collision-policy and contact-event seams |
| 3.4a | [ENG-F37](https://github.com/WrackedFella/moho/issues/592) the tick takes one command per player slot (`moho_app::Game`, seam 1 in ADR-0012) | — | Changes an existing seam, so it lands before the split; games keep reading slot 0 |
| 3.4b | [ENG-F39](https://github.com/WrackedFella/moho/issues/635) slice 4's rest: clips blend by speed and direction, and an additive clip layer plays over them (the sim-set aim pitch and yaw are 2.22.1; lean is the game's roll on the sim pose, [ADR-0046](../../_todo/adr/0046-a-characters-view-is-read-from-its-posed-body.md)). Slice 6, the first-person view, is done by ENG-F56 (row 2.22.2) | 2.22, 2.22.1 | FPS-M4 writhe and blended locomotion |
| 3.4d | [ENG-F40](https://github.com/WrackedFella/moho/issues/636) slices 2 and 3: beam and dot, then particles | 2.23; R.8a for slice 3 | FPS-M3.1 laser; smoke and bursts |
| 3.4e | [ENG-F41](https://github.com/WrackedFella/moho/issues/637) screen and sound follow game values | R.3 | Before FPS-M4 |
| 3.4g | #444 item lists shown as grids beside rows: [#935](https://github.com/WrackedFella/moho/issues/935) ENG-F18-23 cells and placing, then [#1126](https://github.com/WrackedFella/moho/issues/1126) -26 mouse drag and double-click default action, then [#936](https://github.com/WrackedFella/moho/issues/936) -24 coloured cell corner texts (FPS-F19 [#930](https://github.com/WrackedFella/moho/issues/930)) | 2.11.6 | After the FPS list view is playtested; rows stay supported (Strategy uses them) |
| 3.4h | Strategy's Video, Audio and mouse settings rows on the shell's controls (ENG-F18 Deferred) | 2.11.6 (-12) | One implementation of the engine's own settings before the split; strategy keeps its own screens and HUDs |
| 3.4i | [ENG-F46](https://github.com/WrackedFella/moho/issues/746) a large level loads inside a stated budget behind a loading screen (10 s on a GTX 1080 and Core i5-7500 class machine with an SSD, no loading-screen frame over 100 ms; answers [#740](https://github.com/WrackedFella/moho/issues/740)), with [ENG-F14-06](https://github.com/WrackedFella/moho/issues/751) the level's authored boundary | 2.24 (boundary); 2.27 | FPS-M3 first large map; carded when ENG-M3 opens; before FPS-M3 starts |
| 3.4j | [ENG-F52](https://github.com/WrackedFella/moho/issues/962) cosmetic scatter: a level is covered in pieces that cost little and fade with distance, farther through a zoomed view (engine places from game rules, seeded, presentation only, not saved; [ADR-0048](../../_todo/adr/0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md); answers [#955](https://github.com/WrackedFella/moho/issues/955) scatter) | 2.20 | FPS-M3 first large map; before FPS-M3 starts; Strategy terrain may reuse it; cards [-01](https://github.com/WrackedFella/moho/issues/1457) → [-02](https://github.com/WrackedFella/moho/issues/1458) and [-03](https://github.com/WrackedFella/moho/issues/1459) in parallel → [-04](https://github.com/WrackedFella/moho/issues/1460) after -02; wind sway [-11](https://github.com/WrackedFella/moho/issues/1481) after -02, then [-15](https://github.com/WrackedFella/moho/issues/1765) pieces draw with their model's texture, then [-16](https://github.com/WrackedFella/moho/issues/1766) they cast sun shadows near the player (both answering [#1740](https://github.com/WrackedFella/moho/issues/1740)); grass that gives way and stays down [-12](https://github.com/WrackedFella/moho/issues/1482) is deferred to ENG-M5+, pulled by an FPS request; grass that hides players is 3.4o's soft pieces; the gameplay path is 3.4o |
| 3.4k | [ENG-F53](https://github.com/WrackedFella/moho/issues/963) a distant model draws a simpler detail level, then an impostor (`<name>_lodN` sibling nodes; selection by projected size and zoom, shared with scatter, ADR-0048; answers [#955](https://github.com/WrackedFella/moho/issues/955) detail levels) | 2.20; 2.22; 3.4j -02 | FPS-M3 300 m sightlines; cards [-01](https://github.com/WrackedFella/moho/issues/1467) levels by size and zoom (after 3.4j -02) and [-02](https://github.com/WrackedFella/moho/issues/1468) impostor bake → [-03](https://github.com/WrackedFella/moho/issues/1469) impostor tier; [-04](https://github.com/WrackedFella/moho/issues/1470) follows the detail row |
| 3.4l | [ENG-F54](https://github.com/WrackedFella/moho/issues/988) a dead character falls limp (ragdoll: [ENG-F48](https://github.com/WrackedFella/moho/issues/773) loose objects joined by game-described joints with limits, released from the current pose with a push at a point; skinned bones follow the parts in its last slice, with an ADR on ADR-0039; answers [#615](https://github.com/WrackedFella/moho/issues/615)) | 2.21; [#655](https://github.com/WrackedFella/moho/issues/655) | FPS-F9-05; ENG-F34 (3.4) pushes resting bodies; Strategy pawns may reuse it |
| 3.4m | [ENG-F55](https://github.com/WrackedFella/moho/issues/1047) a game draws HUD shapes placed at points in the world (projection with an on-screen, off-screen or behind verdict, soft dot, convex panel with inset border, alpha, clip, text width; [-01](https://github.com/WrackedFella/moho/issues/1048) then [-02](https://github.com/WrackedFella/moho/issues/1049); answers [#1035](https://github.com/WrackedFella/moho/issues/1035)) | 2.11.3 | FPS-F23 loot pips and look-at panel (beside FPS-M3); carded when FPS-F23 is next, after the FPS-M2 list playtest; independent of 3.4g |
| 3.4n | [ENG-F39-12](https://github.com/WrackedFella/moho/issues/1132) a character's feet stand on the ground the sim gives them (tick-set foot targets and weight, like the aim pitch, so the drawn pose, bone riders and hit volumes agree; answers [#1130](https://github.com/WrackedFella/moho/issues/1130)) | 2.22.1 | FPS-F26 grounded feet, FPS-M3 first large map; before FPS-M3 starts; independent of 3.4b (lean before feet in the pose order); Strategy pawns may reuse it |
| 3.4o | Gameplay scatter (ENG-F52 second path, ADR-0048): first the prop pushes, [ENG-F48](https://github.com/WrackedFella/moho/issues/773) [-08](https://github.com/WrackedFella/moho/issues/1465) (rays report loose objects, a push at a point) and [ENG-F34](https://github.com/WrackedFella/moho/issues/493) [-01](https://github.com/WrackedFella/moho/issues/1466) (walking into a loose prop shoves it, the first ENG-F34 slice, carded ahead of the rest of 3.4); then the bake [ENG-F52-05](https://github.com/WrackedFella/moho/issues/1471) → one piece placed or cleared by hand [-13](https://github.com/WrackedFella/moho/issues/1566) → solids that block movement, shots and sight [-06](https://github.com/WrackedFella/moho/issues/1472) → props that spawn as loose objects [-10](https://github.com/WrackedFella/moho/issues/1476); baked pieces drawn anywhere in the level [-07](https://github.com/WrackedFella/moho/issues/1473) after ENG-F53's impostors; cosmetic far tier [-08](https://github.com/WrackedFella/moho/issues/1474); soft pieces [-09](https://github.com/WrackedFella/moho/issues/1475) | 3.4j; 3.4k; 2.21 (#781) | After FPS-M3 entry; seam 13's bake format lands before the split (3.6); budgets provisional until 3.4j -02's GTX 1080 measurement |
| 3.4p | [ENG-F57](https://github.com/WrackedFella/moho/issues/1602) painted ground (answering [#1589](https://github.com/WrackedFella/moho/issues/1589)): one painted layer, weight maps embedded in the level glb, decides how the ground looks, what grows on it and how thickly, baked soft cover included. Cards: [-01](https://github.com/WrackedFella/moho/issues/1603) the level reads the paint → [-02](https://github.com/WrackedFella/moho/issues/1604) painted grounds blend on screen → [-03](https://github.com/WrackedFella/moho/issues/1605) edges follow each ground's height; [-04](https://github.com/WrackedFella/moho/issues/1606) scatter grows by paint, after -01 and the bake, independent of -02 and -03 | 3.4j (ENG-F52-01 placement); 3.4o (ENG-F52-05 bake, [#1471](https://github.com/WrackedFella/moho/issues/1471)) | For FPS-M3's first large map; blocks no card, and the split (3.6) does not wait for it. A level with no paint works as it does now |
| 3.5 | ADR-0011 two-sim proof | ENG-F32-09, 3.4a | One test that records per-slot commands; before any netcode ADR |
| 3.6 | [ENG-F5](https://github.com/WrackedFella/moho/issues/232) split | 3.2–3.5 (with 3.4a, 3.4b, 3.4d, 3.4e and 3.4g to 3.4o), ENG-F35; FPS-M5 complete | Gate; the later of this row's items and FPS-M5 completion ([roadmap](../roadmap.md#milestone-gates-that-span-lines)) |

The global graphics preset (Out of ENG-M2) is revisited once 3.2 lands and four or more Video rows exist.

## ENG-M4 — Production-ready

**Intent:** A build could ship to players.
**Gate:** defined when ENG-M3 closes. Likely: per-platform perf budgets (measured on the
lowest target GPU, a GTX 1080), crash reporting, packaging and installers, a
save-compatibility promise, all-OS CI on every PR, one global graphics preset.

## ENG-M5+ — Engine depth

**Intent:** Features found in mature engines, each pulled by a named consumer.
**Gate:** each is its own feature, in no set order: in-engine editor,
rendering options (forward+/deferred, quality tiers), skeletal animation
tooling, scripted-mods ADR, netcode ADR and a co-op session (transport, trusted host,
join-in-progress from the save envelope; co-op for up to 4 players, pulled by the first co-op GDD),
fire-time fraction then sub-tick jump timing (Q1, Q2; Q2 last and only if Q1 proves
useful), further movement modes (swim, wall-run) as a game
writes them, and the triggered graphics items in the Out of ENG-M2 table (DDGI probes,
baked FPS tier, Hi-Z and temporal SSR, rough reflections from the GI volume, waves).

Guardrail until then: don't close the door. Scenes stay data (an editor
edits data); ADR-0011's rules cover netcode, and after ENG-F32-04 every change to a
character's state is a recorded command or effect. Voxel ids that still come from
process-wide counters (ADR-0011 rule 3) are fixed where SG-F4 and SG-F7 rework that code.

### Research queue

Each topic is researched before it is carded, in this order (R.8a, split from R.8, runs after R.3). A topic ends in findings and, where it changes a seam, an
ADR; none is a gate item. The lowest target GPU (a GTX 1080) is a floor, never a filter: an option it cannot run is
recorded as an optional high-end tier instead of being dropped.

| # | Topic | Question | Lands in |
|---|---|---|---|
| R.1 | Netcode for host-authoritative co-op | Which model fits ADR-0011: host runs AI, actors replicate behaviour to clients | Netcode ADR, ENG-M5+ |
| R.2 | Determinism | What bit-equality costs across platforms (rapier `enhanced-determinism`, float order) beyond the ENG-M3 two-sim proof | Feeds R.1; researched, quick wins in [ENG-F45](https://github.com/WrackedFella/moho/issues/714) (2.26) |
| R.3 | Audio | Whether rodio carries occlusion, reverb, spatial mixing, per-sound handles and a filtered mix bus, or a mixer sits above it | Before ENG-F41 |
| R.8a | Particles and decals | CPU or GPU particles, decal method, cost on a GTX 1080 | Before ENG-F40 slice 3 |
| R.4 | Mod scripting | WASM, Lua or data-only extension; sandbox and API surface | Scripted-mods ADR, ENG-M5+ |
| R.5 | Asset pipeline and streaming | Import, bake, hot reload, async load at level scale (where shipped files resolve, and their fallback order, is [ENG-F51](https://github.com/WrackedFella/moho/issues/951), row 2.30) | Before ENG-M4 packaging |
| R.6 | Strategy-scale pathfinding | Flow fields and hierarchical A* for many pawns; shared with ENG-F17 or separate | When the shared-A* idea row fires |
| R.7 | Voxel terrain at scale | Transvoxel-style seams and LOD beyond the current chunk set | Flagstone line request |
| R.8 | Post-processing | Temporal anti-aliasing, upscaling, shadows beyond cascades, volumetrics | ENG-M4 |

### Optional high-end tier

Hardware ray tracing (for example Bevy Solari) is an optional tier above the dynamic GI path, never a requirement. The
GTX 1080 floor keeps the software path (ENG-F30) as the default; the tier is carded after ENG-M2 and sized as ENG-M3 or
ENG-M4 work once ENG-F30 shows what the software path leaves on the table.

## Backlog (opportunistic, when touching the area)

[ENG-F1-01](../../_todo/engine/ENG-F1-engine-hygiene/ENG-F1-01-constructor-size-cleanup.md)/[02](../../_todo/engine/ENG-F1-engine-hygiene/ENG-F1-02-error-handling-backlog.md)/[03](../../_todo/engine/ENG-F1-engine-hygiene/ENG-F1-03-god-module-splits.md)/[05](../../_todo/engine/ENG-F1-engine-hygiene/ENG-F1-05-material-model-revisit.md)/[07](../../_todo/engine/ENG-F1-engine-hygiene/ENG-F1-07-lint-ratchet.md), [ENG-F3-01](../../_todo/engine/ENG-F3-renderer-pipeline-cleanup/ENG-F3-01-bind-group-split.md)/[02](../../_todo/engine/ENG-F3-renderer-pipeline-cleanup/ENG-F3-02-frustum-culling-sorting.md), [ENG-F4](../../_todo/engine/ENG-F4-terrain-rendering-debt/_feature.md)-*,
[ENG-F1-08](../../_todo/engine/ENG-F1-engine-hygiene/ENG-F1-08-headless-app-tests.md) (headless app wiring tests),
[ENG-F1-10](https://github.com/WrackedFella/moho/issues/246) (key capture stops listening on a conflict; pair with [#392](https://github.com/WrackedFella/moho/issues/392), which collapses the keybind test tiers, ex ENG-F1-04).

## Engine rules

Standing rules that order the work above. Each links its record.

**Structure and dependencies**
- Crates belong to one line; dependencies point game to engine; `just check` enforces it ([ADR-0005](../../_todo/adr/0005-crate-lines-and-dependency-direction.md)).
- Entities live in typed stores; `hecs` arrives when a consumer needs an ECS ([ADR-0004](../../_todo/adr/0004-entity-storage-without-a-general-ecs.md)).
- The engine crate map is decided in an ADR, modules first ([ADR-0012](../../_todo/adr/0012-engine-crate-map-for-m2.md)). The shared app loop is an engine crate ([ENG-F11](https://github.com/WrackedFella/moho/issues/81)); input is game-defined actions ([ENG-F12](https://github.com/WrackedFella/moho/issues/82)), with modifier chords returning through [ENG-F26](https://github.com/WrackedFella/moho/issues/359), where hold timing counts ticks.
- The engine sees world geometry as meshes; voxels live in a strategy-line crate ([ADR-0010](../../_todo/adr/0010-world-geometry-is-a-mesh-contract.md), which supersedes ADR-0002 and narrows ADR-0003 to engine-wide events).
- Map format is glTF 2.0; the importer is an engine feature and the map loader belongs to the line ([ENG-F14](https://github.com/WrackedFella/moho/issues/226)).
- A generic character controller and camera are an engine feature ([ENG-F21](https://github.com/WrackedFella/moho/issues/123)).
- The lines are named flagstone and searchlight inside the monorepo; engine crates keep `moho_`, and SG-/FPS- IDs stay ([ENG-F27](https://github.com/WrackedFella/moho/issues/361)).
- The repo split gate (ENG-M3) requires an agnostic engine and a settled second consumer ([ENG-F5](https://github.com/WrackedFella/moho/issues/232)).

**Simulation, saves and multiplayer**
- Simulation time comes from one fixed 1/60 s tick, with no separate clock ([ADR-0009](../../_todo/adr/0009-simulation-time-is-one-fixed-tick.md)); the tick criterion belongs to ENG-F11, and [ENG-F6](https://github.com/WrackedFella/moho/issues/233) holds seeded RNG.
- The simulation stays network-ready ([ADR-0011](../../_todo/adr/0011-simulation-stays-network-ready.md)). Multiplayer is co-op on both lines for up to 4 players, with a trusted host that runs the AI; a casual competitive mode on private servers stays possible and nothing is built for it. No design may close either. The tick takes one command per player slot before the split (ENG-F37, 3.4a). Its enablers are ENG-F32-04 and -09, the per-slot tick input and the ENG-M3 two-simulation proof; the netcode ADR and a co-op session are ENG-M5+.
- Saves use a postcard envelope; old saves break and no compatibility is promised before v1.0 ([ADR-0006](../../_todo/adr/0006-save-format-contract.md)). Game lines own their save kinds; the engine keeps only the envelope framing ([ADR-0016](../../_todo/adr/0016-game-lines-own-their-save-kinds.md)).
- Look turns every frame ahead of the tick that consumes it, raw by default, with its settings in the same feature ([ENG-F28](https://github.com/WrackedFella/moho/issues/373)).

**Dependencies and licences**
- Third-party licences allow closed-source commercial sale ([ADR-0007](../../_todo/adr/0007-third-party-licence-policy.md)). winit stays, with the Wayland title bar dropped to clear `ttf-parser` ([ADR-0008](../../_todo/adr/0008-keep-winit-for-windowing-and-input.md)).
- No dependency is assumed. The audit gives a keep, replace, fork, homebrew or drop verdict per crate and large well-maintained crates are green-lit; follow-ups go under ENG-F2 or the feature reworking that code ([ENG-F13](https://github.com/WrackedFella/moho/issues/83)). `noise`, `crossbeam-channel`, `pollster`, `phf` and `log`/`env_logger` leave; `ini` stays; ENG-F16 uses `rodio` with its own gain and pan ([audit](../../_todo/engine/ENG-F13-dependency-audit/audit.md)).
- Fast-moving stacks (wgpu/egui, rapier/glam) upgrade once per milestone close, behind the containment in [ENG-F20](https://github.com/WrackedFella/moho/issues/104). The `paste` ignore sits with ENG-F2-04 ([ENG-F8](https://github.com/WrackedFella/moho/issues/61), G3).

**Content, console and UI**
- Mods are data-only (layered roots, override by stable id); scripted mods get their own ADR later ([ENG-F19](https://github.com/WrackedFella/moho/issues/231)). Saves record the active root list once a game both saves and loads content.
- A game inherits the engine's console commands and adds its own; a taken name is refused. Game settings persist in each game's own prefs file ([ENG-F18](https://github.com/WrackedFella/moho/issues/230)). A game describes its menu screens; the engine draws and stacks them and supplies its own settings as ready-made controls ([#444](https://github.com/WrackedFella/moho/issues/444)). The Controls page is a shell item kind.

**Graphics and physics**
- Lowest target GPU is a GTX 1080; every renderer perf criterion is measured on it at 1080p. It is a floor, never a filter.
- Lighting is one dynamic engine path; baked lightmaps exist only as a line-specific tier on a measured gap. Every effect has a player-facing on/off and detail setting in the Video tab ([ENG-F29](https://github.com/WrackedFella/moho/issues/479), [ENG-F30](https://github.com/WrackedFella/moho/issues/480), [ENG-F31](https://github.com/WrackedFella/moho/issues/481)).
- Game AI stays in the lines; the engine offers queries (navigation, rays, gameplay light). Gameplay light reaches the simulation through ENG-F35.
- Movement follows Source `accelerate` (reversing #271 deviation 1) with overbounce 1.0; queued effects supersede [ADR-0014](../../_todo/adr/0014-characters-move-by-velocity.md) in one card ([ENG-F32](https://github.com/WrackedFella/moho/issues/491)). Movement rules as data ([ENG-F33](https://github.com/WrackedFella/moho/issues/492)) and characters and bodies ([ENG-F34](https://github.com/WrackedFella/moho/issues/493)) are ENG-M3.

**Planning**
- Milestones carry gates and only the next one is carded ([`_STANDARDS.md`](../../_todo/_STANDARDS.md#5-milestones)).
