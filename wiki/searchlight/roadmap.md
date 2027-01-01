# Searchlight roadmap

The FPS line's milestones, in order. The phases and their questions are in the [GDD](game-design-document.md) §7; this page adds each milestone's entry gate, exit goal and cut lines. Engine items are numbered as in the [engine roadmap](../engine/roadmap.md); dependencies on other lines are in the [roadmap](../roadmap.md). Item status lives on the [project board](https://github.com/users/WrackedFella/projects/1); this page holds order, not status.

**Rule from the GDD:** each phase becomes a feature only after the previous one is approved. So this plan fixes milestones and exit goals; cards live in the feature issues listed in [section 2](#2-features).

Milestone names follow ISO 2145: FPS-M*n* delivers GDD Phase *n*; FPS-M1.1, FPS-M1.2 and FPS-M1.3 are bridges.

## 1 Overview

| Milestone | GDD phase | Question it answers | Engine gate |
|---|---|---|---|
| FPS-M1 Arena baseline | 1 | Does the gunplay feel weighty? | none hard; stopgaps in use |
| FPS-M1.1 Menus (FPS-F3) | 1 to 2 bridge | Can a player start, pause and tune the game without the console? | engine request #444, answered by ENG-F18-11 #695, -12 #696, -17 #697 |
| FPS-M1.2 Stance and body (FPS-F4) | 1.2 | Does posture change where I stand and when I peek? | #544 with ENG-F33 #492; #543 for the rig; all by FPS-M2 |
| FPS-M1.3 Bullets fly (FPS-F15) | 1.3 | Does a round in flight make distance a decision? | none; ENG-F40 #636 tracer following a game-owned position for presentation |
| FPS-M2 Items and loadout | 2 | Does one item model carry everything? | ENG-F18-09 #407, ENG-F18-18 #698 item lists (base for the inventory and search screens), ENG-F19 #231, ENG-F26 #359; #600 loose objects (FPS-F9); #543 for reload animation (FPS-F8) |
| FPS-M3 Wear, repair, ledger | 3 | Does wear drive scavenging? | none new |
| FPS-M3.1 Attachments | 3.1 | Can a weapon be rebuilt in the field without special cases? | sockets, zoom and reticle, beam and dot (engine requests) |
| FPS-M4 Wounds and healing | 4 | Does limb damage create good downtime? | none new |
| FPS-M4.1 Grenades (mocked) | 4.1 | Does a throwable fit the item model? | none beyond runtime spawn and positional audio |
| FPS-M5 Time, survival, rest | 5 | Do survival stats add pressure, not chores? | game clock scaling; save and load |
| FPS-M6 Hub and missions | 6 | Does profit-as-score change behavior? | level switching; save and load |
| FPS-M7 Director | 7 | Does the world feel alive on little machinery? | headless sim; navigation |
| Later: generated maps | Later | Does assembly add variety the hand-made pool lacks? | assemble a level from pieces (GDD §10 item 13) |

Order is the GDD's: systems arrive in the order they create costs, so the ledger has something to measure. Enemy AI lands in slices alongside the phases (GDD §7).

**Prototype gate:** FPS-M1 through FPS-M5 with FPS-M1.2, FPS-M1.3, FPS-M3.1 and FPS-M4.1, group tactics, placeholder art and animation, and test levels with scripted states ([section 13](#13-prototype-gate)). The systems are the deliverable; attachment and grenade items are mocked.

## 1.1 Sprints (work order)

Work runs in loose sprints (Justin, 2026-12-19). A sprint is capped twice: at about 15 to 20 points (S/U/T rubric in `_todo/_STANDARDS.md`, PR #1421), and by a playtest that ends it. The playtest's agenda is the play-check queue: the sprint's own cards plus any merged work still waiting on a feel check. It has to fit one session, because Justin is the only tester. Only the next sprint is planned to card level. Later sprints stay at goal level until the one before has been playtested. Cards stay under about 400 changed lines. Each card's gate class follows its footprint: a footprint on a domain-logic path (`CLAUDE.md`) makes the card domain. Two cards run at once until sprint 2, so each sprint names its pairs, and the cards in a pair keep disjoint footprints. From sprint 2, three run at once, once the splits and the re-mapped footprints have landed and devflow's chain also holds items against running work. Each sprint then names triples with disjoint footprints and at most one domain card per triple. Open questions are settled while planning, not mid-build. Order follows Justin's priorities of 2026-12-21 (GDD §7): (1) the player model to **acceptable**, meaning it clearly communicates state such as the stage of a reload, carried low or raised, and stance; (2) UI polish and inventory management; (3) core features (repair and healing, enemy spawns and squads), tested on free maps or generated test terrain. Polishing the player model and animation set waits for a tangential track ([section 11.4](#114-tangential-player-model-polish-and-doll-hands)). This replaces the 2026-11-29 order (player model, camera and controls first; inventory, search and basic UI second; the rest after) only by narrowing priority 1 to "acceptable" and naming priority 3.

**Sprint 0: clear the decks and split the hot files** (11 points of splits; refactors are checked by the behaviour guard and add nothing to playtest 1). The next wave starts only once this is done. Approved by Justin, 2026-12-19.
1. The devflow process changes land: glue auto-queue, the 400-line size, two runs at once, and the Business Analyst skill update. No refinement or filing happens before this.
2. The docs merge: #1412 wiki fold, #1421 process, #1423 roadmap.
3. #1392 (FPS-F4-15, rifle under the eye) merges, then #1403 (FPS-F8-03, magazine to hand) once its rebase is done.
4. Four splits run in parallel, because their footprints are disjoint:
   - FPS-F28-02 #1230 sim modules: PR #1391 is re-cut from a fresh `dev`, not merged up (3).
   - FPS-F28-03 #1350 game modules (5). Its PR opens before #1391 merges.
   - FPS-F28-07 fp_body tests by behaviour (2, drafted, not filed).
   - FPS-F28-08 tuning constants by system (1, drafted, not filed).

   Merge order: #1391, then #1350, then FPS-F28-07 and FPS-F28-08 in either order. With all four running, up to three items wait on Justin's sign-off at once (#1391, #1350, FPS-F28-07).
5. Open cards whose Footprint names `sim.rs`, `game.rs`, `tuning.rs` or `fp_body.rs` are re-mapped to the new module paths. There are 37 of them on `dev` 98b20a2, and #1186 goes first because it is already queued. The chain matches paths literally, so a path to a file that no longer exists stops holding anything. Cards in the current sprint, and `agent-queued` ones, are re-mapped in the same planning pass. The rest are re-mapped when they are next touched.
6. The Tech Lead passes for sprint 1 are done (2026-12-20); their Footprints use the new module paths.

**Sprint 1: the hands say what is happening** (20 points)

| Card | Gate | Pts | Runs |
|---|---|---|---|
| #1410 FPS-F24-11 weapon debug panel (true weapon type, reload stage) | glue | 3 | wave 1, with #1186 |
| #1186 FPS-F24-09 the rifle's carry rule (pure rule, no wiring) | domain | 3 | wave 1, with #1410 |
| #1437 FPS-F24-13 B lowers the rifle (hold or toggle, rebindable) | glue | 2 | wave 2, after #1186, with #1418 |
| #1418 FPS-F8-23 hands with no authored pose close to a fist | glue | 3 | wave 2 |
| #1438 FPS-F24-14 firing at low-ready or while sprinting waits for the raise | glue | 3 | wave 3, after #1437 |
| #1439 FPS-F24-15 the rifle is drawn lowered at low-ready | glue | 3 | wave 4, after #1438 and #1418 |
| #1419 FPS-F12-16 stock pistol, turn and use clips on the body (art repo, Justin's machine) | glue | 3 | any time; unblocks sprint 2 |

#1186 was re-cut on 2026-12-20 from one card of about 1,000 changed lines into the rule, #1437, #1438 and #1439, so no PR needs a person's sign-off for size. #1147 FPS-F8-05 (the sprint pose, now glue) moved to sprint 2 to keep this sprint at the cap (Justin, 2026-12-20). Each card's blocked-by links hold it behind the file splits it overlaps (#1230, #1350, #1433, #1434); the chain starts it when they close.

**Playtest 1** ([FPS-S1 #1422](https://github.com/WrackedFella/moho/issues/1422); one session): (1) the panel shows and hides, and names the weapon and the reload stage; (2) fists on the rifle's support hand and through a reload; (3) B lowers the rifle (hold and toggle modes, rebinding in Controls), a tap of fire only raises it, and holding fire raises it and then fires; (4) fire does nothing while sprinting, and stopping takes the raise before the first round; (5) queue: legs keep pace at walk, jog and sprint (PR 1388); (6) queue: the magazine moves from weapon to hand and back (#1403); (7) queue: the rifle stays under the eye crouched and prone (#1392). Each check is accepted or becomes a follow-up card.

**Sprint 2: the bag is framed, keyed and loads by drag** (25 points: inventory 19, body 6). Inventory: #1207 FPS-F6-08 drag an ammo box onto a magazine (3), #1251 FPS-F19-10 key bar with Close and the selected item's action (5), #1267 FPS-F19-11 items remember condition and uses (5), #1581 FPS-F19-19 the inventory screens sit in a centred frame (3), #1625 FPS-F6-13 a body opens at once, with no search time (3; added past the cap by Justin, 2026-12-27, so the playtest runs without the wait). Body: #1572 FPS-F8-25 reload timing (3), #1573 FPS-F24-17 the weapon panel after a cut reload (3). The inventory cards run one after another because they share the inventory and loadout files; the body cards run beside them. #1592 FPS-F8-27, the rifle anchored to the view, also starts now, beside this sprint, and counts in sprint 3 (Justin, 2026-12-27). The inventory cards start after the engine's list headers (#1542) and grid look (#1543), which edit the same files. Cut line: the frame moves to sprint 3 if the lane runs late. The playtest also covers the merged loading and walk-toggle work.

**Order from sprint 3 (Justin, 2026-12-27; replaces the order of 2026-12-26):** (1) body, control and feel; (2) UI and UX; (3) looting and containers; (4) behavioural systems such as repair and healing. The body goes first because Justin wants it tightened soon. The cost is that item stacks and the details cards wait three to four sprints. Body cards run one at a time because they share the body code, which limits the pace more than points do.

| Sprint | Goal | Body, control and feel | UI beside it | Points |
|---|---|---|---|---|
| 3 | The body holds up in every stance | #1592 FPS-F8-27 rifle anchored to the view (5); #1593 FPS-F24-18 low-ready in view (5); [#1156](https://github.com/WrackedFella/moho/issues/1156) FPS-F4-14 crouched body (5); [#1362](https://github.com/WrackedFella/moho/issues/1362) FPS-F4-16 prone body (3) | None | 18 |
| 4 | Arms and rifle look natural | [#1607](https://github.com/WrackedFella/moho/issues/1607) FPS-F12-17 stock stays in the shoulder (5); [#1632](https://github.com/WrackedFella/moho/issues/1632) FPS-F8-28 elbows hang down and rest on the ground (5), then [#1638](https://github.com/WrackedFella/moho/issues/1638) FPS-F8-29 hands turn with the forearms (3); #1147 FPS-F8-05 sprint pose (3); [#1670](https://github.com/WrackedFella/moho/issues/1670) FPS-F8-30 a reload or magazine check raises the rifle into view (5); #1586 FPS-F24-19 the control layout's weapon keys (3) | None | 24, over the cap; #1638 slips first |
| 5 | Movement and aiming feel right | #1594 FPS-F29-01 gait spike (5); [#1749](https://github.com/WrackedFella/moho/issues/1749) FPS-F35-01 the player climbs a ladder (5), then [#1784](https://github.com/WrackedFella/moho/issues/1784) FPS-F35-09 the rifle goes away on it, and pushing off and dying (3); [#1639](https://github.com/WrackedFella/moho/issues/1639) FPS-F24-22 open sights come up to the eye (5), then [#1640](https://github.com/WrackedFella/moho/issues/1640) FPS-F24-23 the scope view behind a black wipe (3) | None | 21 |
| 6 | The body reacts to the world | #1239 FPS-F8-16 weapon gives way at walls, with #1238 folded in (5); the first part of the finished legs (about 5), if Justin keeps the spike; [#1608](https://github.com/WrackedFella/moho/issues/1608) FPS-F12-18 barrel sway (3) | #1214 FPS-F19-02 stacks (5), then #1215 FPS-F19-03 condition, uses and rounds in the corner (5) | about 23, over the cap; #1608 is cut first |
| 7 | The player gets over things | [#1750](https://github.com/WrackedFella/moho/issues/1750) FPS-F35-02 vault what is chest-high or lower (5), then [#1751](https://github.com/WrackedFella/moho/issues/1751) FPS-F35-03 climb onto a lip (5) and [#1752](https://github.com/WrackedFella/moho/issues/1752) FPS-F35-04 vault at a sprint (3); [#1753](https://github.com/WrackedFella/moho/issues/1753) FPS-F35-05 slide (5), first to cut | None | 18 |
| 8 | UI and UX | The rest of the legs, if kept (up to about 10) | First [FPS-F34](https://github.com/WrackedFella/moho/issues/1708) toasts say why an action was refused (about 5, not carded yet); #1219 FPS-F19-07 the short card, docked in the frame (5); #1549 FPS-F19-14 More (5), then #1618 FPS-F19-20 the setting that hides the key hints (2); #1218 FPS-F19-06 arranging and Sort (5) | cut to 20 when planned |

- **Sprint 4 needs the engine:** #1632 waits for ENG-F56-06 [#1635](https://github.com/WrackedFella/moho/issues/1635), which way an elbow points (accepted from #1631). If that is late, #1632 moves to sprint 5, and #1638, which waits for it, moves too.
- **Beside sprint 4,** outside the body code, from the sprint 2 playtest: [#1731](https://github.com/WrackedFella/moho/issues/1731) looking at any part of a fallen body searches it and [#1733](https://github.com/WrackedFella/moho/issues/1733) "In hand" shown in full (both faults, no points), [#1742](https://github.com/WrackedFella/moho/issues/1742) FPS-F19-24 the weight bar's colours (2).
- **Aiming (Justin, 2026-12-27)** took the place of stacks (#1214) and barrel sway (#1608) in sprint 5, because control and feel come first. The short card (#1219) moved to sprint 8 to make room for them in sprint 6.
- **Toasts lead sprint 8's UI cards** (FPS-F34 #1708; Justin, 2026-12-28), because later looting cards need a place to say why something was refused. They wait for ENG-F18-50 [#1714](https://github.com/WrackedFella/moho/issues/1714), toasts run by the engine (accepted from #1709). To stay under the cap, #1218 moves to sprint 9 if the legs are dropped, and #1549, #1618 and #1218 move if the legs stay.
- **Getting over things (Justin, 2027-01-01):** FPS-F35 [#1748](https://github.com/WrackedFella/moho/issues/1748) adds sprint 7, because control and feel come before UI, and moves the UI sprint to 8. The ladder (#1749) comes first, in sprint 5, because it needs none of the other moves; it took the place of #1212. Its tech spec outgrew one card, so it is two (Justin, 2027-01-01), and sprint 5 runs one point over the usual 20. Sprint 7 follows the weapon giving way at walls (#1239), which a vault starts next to. The engine carries the body along a path the game sets ([ADR-0051](../../_todo/adr/0051-a-game-carries-a-character-one-tick-at-a-time.md)): #1750 and #1751 wait for [#1779](https://github.com/WrackedFella/moho/issues/1779) and [#1768](https://github.com/WrackedFella/moho/issues/1768), #1752 for #1779. The ladder and the slide wait for neither. Hands and legs on the lip ([#1754](https://github.com/WrackedFella/moho/issues/1754), 5) and on the rungs ([#1755](https://github.com/WrackedFella/moho/issues/1755), 5) join the rest of the legs. Steps up a wall into a climb ([#1756](https://github.com/WrackedFella/moho/issues/1756), 3) are optional and the first FPS-F35 card to cut.
- **After the toasts in sprint 8,** from the sprint 2 playtest: [#1741](https://github.com/WrackedFella/moho/issues/1741) FPS-F19-23 taking off worn gear (5) and [#1745](https://github.com/WrackedFella/moho/issues/1745) FPS-F20-03 the ammo check below the crosshair (2), cut to the cap when the sprint is planned.
- **#1618 follows More** (#1549), because the setting also hides More's prompt.
- **Before sprint 6:** the Tech Lead settles what #1239 still needs from #1238 and #1271, which block it today.

**After sprint 8,** each sprint cut to 15 to 20 points when it is planned:
- **UI:** #1550 effect icons (5) and #1567 their colours (5), #1217 the equipment panel (5), #1226, #1227 comparing items, #1551, #1216, #1158 the screen queue, #1408 the observer view's clip index, [#1743](https://github.com/WrackedFella/moho/issues/1743) FPS-F19-25 what Load can use (3, needs the engine's #1738), [#1747](https://github.com/WrackedFella/moho/issues/1747) FPS-F17-06 pending settings (2, needs the engine's #1739).
- **Looting and containers:** dropping and trashing, which open five cards at once: #1123, #626, #628, #1041, #632, #1157, then [#1744](https://github.com/WrackedFella/moho/issues/1744) FPS-F9-07 dropping from a body (2, after #626), with #1626 Take all (5) beside them once Justin's rules for it are in the card; the remaining loading cards #1527 #1348 #1536, then (after #1527 and #1549) #1287 FPS-F19-13, a movement key closes the inventory and moves the player; #1627 Load on the key bar (3, needs the engine's #1622); #1532 the press check; the containers of FPS-F32 #1519.
- **Behavioural systems:** the core features below, with [#1212](https://github.com/WrackedFella/moho/issues/1212) FPS-F24-10 enemies at low-ready (5), moved out of sprint 5, and [#1732](https://github.com/WrackedFella/moho/issues/1732) an enemy leaving cover that no longer hides it.
- **Not placed yet:** the pistol (#1150 hold with #1149 weapon draw folded in, 5; then #1420 reload stages, 3) and arm bump (not sized), which fit in after the gait spike; [#1746](https://github.com/WrackedFella/moho/issues/1746) FPS-F4-18 autorun (3).

**Then core features** (priority 4): first the weapon and ammunition stats pass (FPS-F33, proposed, not filed; GDD §4.12), inside the prototype gate and ahead of FPS-M3 wear and FPS-M3.1 attachments, which modify those stats; then the rest of the FPS-M2 exit, repair and healing (FPS-M3 and FPS-M4), enemy spawns and squads (FPS-F11 group tactics, damage chain #756 and #757, and enemies that reload [#1609](https://github.com/WrackedFella/moho/issues/1609), after #1244). Each runs on a test level that is either a free pre-made map or generated test terrain, named per level when its card is written (GDD §5). They no longer wait for the first large map or for FPS-F16 Blender map authoring, which stays the route for mission maps. Generated test terrain is a development tool and is not the later phase of [section 11.1](#111-later-generated-maps). Before #756 (enemy rounds) lands, a follow-up marks rounds as the player's so enemy tracers keep their own start (from PR 1389; held, not filed, Justin 2026-12-19).

**Physical body moves (Justin, 2026-12-21; GDD §3.4):** (1) weapon obstruction that blocks firing, generalising #1239 (weapon backs off walls), and arm bump that moves hit volumes move **into** the prototype gate, as core behaviour, in sprint 3 or later; they were in FPS-F29 after the gate. Reason: Justin wants the gate to include the behaviourally significant parts. (2) Feet on slopes and stairs, step smoothing, hip and eye easing and the rest of FPS-F29 stay after the gate. Reason: they polish, they don't change what the player can do. (3) #1238 (sim muzzle from the pose, deferred 2026-12-19) blocks #1239 and comes off the deferred list when #1239 is planned. TL: also settle whether the first slice limits the weapon's swing or only refuses fire (cut line: refuse fire, free view). Enemies stay simplified: pose table, muzzle from pose with a wall check (#1240), cosmetic foot plant, no arm bump, no moving hit volumes.

**Animation lane (Justin, 2026-12-26; GDD §3.4):** the player's body is procedural first. The cards run one at a time because they share the body code. First #1572 reload timing (3) and #1573 the weapon panel after a cut reload (3), in sprint 2, then the body column of the table above, in its order. The crouched and prone bodies hold a pose that glides until the gait spike is judged. #1147 is re-cut to a pose with no clips. #1607 comes before the spike because the spike is judged in the observer view. #1608 is cut if #1607 already looks loose enough. The pistol moves behind the anchor because its hold and sprint would otherwise be built from clips the anchor replaces. On hold until the gait spike is decided: #1189 and #1272.

**After the prototype gate, or as a tangential track once the first pass is done:** the player model polish ([section 11.4](#114-tangential-player-model-polish-and-doll-hands)); FPS-F29 #1417 ([section 11.3](#113-later-bodies-respond-to-the-world)); the work left for a contracted artist (#1343 hand grip, #1238 and #1240 muzzle from the pose, a use clip per item kind); handedness #1087; a colour per weapon type, drafted in the animation rescope and filed once two weapon types share one model.

## 2 Features

| # | Feature | Engine items it needs |
|---|---|---|
| P.1 | [FPS-F1](../../_todo/searchlight/FPS-F1-game-design-document/_feature.md) [GDD](game-design-document.md) v0.3 | none |
| P.2 | [FPS-F2](https://github.com/WrackedFella/moho/issues/297) arena baseline (GDD §7 Phase 1), with the rules crate `searchlight_rules` ([ADR-0015](../../_todo/adr/0015-fps-rules-are-a-platform-free-crate.md)) | none; stopgaps: non-positional sound, a rectangle HUD, a local seeded generator. Navigation (ENG-F17-01 and -02) has landed for chase and patrol |
| P.3 | [FPS-F3](https://github.com/WrackedFella/moho/issues/457) menus (FPS-M1.1); [FPS-F14](https://github.com/WrackedFella/moho/issues/718) key rebinding (FPS-M1.1); [FPS-F17](https://github.com/WrackedFella/moho/issues/810) menu polish (beside FPS-M2) | ENG-F18 menu screens, settings controls and rebinding |
| P.4 | [FPS-F4](https://github.com/WrackedFella/moho/issues/602) stance and body (FPS-M1.2); [FPS-F18](https://github.com/WrackedFella/moho/issues/877) settled shots (beside FPS-M1.2) | ENG-F43 crouch, prone and lean (done); ENG-F39 rig; #917 shadow-only mesh |
| P.5 | [FPS-F15](https://github.com/WrackedFella/moho/issues/745) bullets fly (FPS-M1.3) | ENG-F40 tracer (done) |
| P.6 | [FPS-F5](https://github.com/WrackedFella/moho/issues/584) enemy grades (AI slice 1, beside FPS-M2) | none |
| P.7 | FPS-M2: [FPS-F6](https://github.com/WrackedFella/moho/issues/590) scavenging, [FPS-F7](https://github.com/WrackedFella/moho/issues/591) gear and load, [FPS-F24](https://github.com/WrackedFella/moho/issues/1066) weapons and handling ([section 6.1](#61-inventory-and-equipment-map)), [FPS-F9](https://github.com/WrackedFella/moho/issues/616) world objects, [FPS-F10](https://github.com/WrackedFella/moho/issues/617) test levels, [FPS-F13](https://github.com/WrackedFella/moho/issues/673) enemies on moving meshes, [FPS-F20](https://github.com/WrackedFella/moho/issues/921) ammo readout (beside, not an exit item), [FPS-F8](https://github.com/WrackedFella/moho/issues/965) hands and reload animation | 2.11.3 on-screen text, 2.12 layered content, 2.14 tap and hold keys, ENG-F18-18 and -22 item lists and row actions, ENG-F38, ENG-F48, ENG-F39 |
| P.8 | [FPS-F16](https://github.com/WrackedFella/moho/issues/790) Blender map authoring (by the FPS-M3 entry gate) | none |
| P.9 | [FPS-F11](https://github.com/WrackedFella/moho/issues/630) group tactics (AI slice 2, before FPS-M3); [FPS-F12](https://github.com/WrackedFella/moho/issues/631) placeholder art and animation (FPS-M2 to FPS-M4) | ENG-F16 positional audio (done), ENG-F42 hidden routes and cover; ENG-F39 |
| P.10 | [FPS-F19](https://github.com/WrackedFella/moho/issues/930) grid inventory (after the FPS-M2 list playtest) | ENG-F18-23 #935, -24 #936 (row 3.4g) |
| P.11 | FPS-F21 difficulty page and presets (draft; after the prototype gate, [section 12.1](#121-difficulty-settings-gdd-415)) | none |
| P.12 | [FPS-F23](https://github.com/WrackedFella/moho/issues/1036) loot pips, look-at panel and hold-to-use (beside FPS-M3); hold-to-equip moved to FPS-F7 as FPS-F7-11 #1041 | ENG-F55 [#1047](https://github.com/WrackedFella/moho/issues/1047) world-anchored HUD shapes (row 3.4m, not fast-tracked): -01 #1048, -02 #1049 |
| P.13 | [FPS-F29](https://github.com/WrackedFella/moho/issues/1417) bodies respond to the world (later: after the prototype gate, [section 11.3](#113-later-bodies-respond-to-the-world); absorbs FPS-F26 grounded feet, whose slice may move beside FPS-M3 if the first large map needs it; not a gate item) | ENG-F56-04 [#1203](https://github.com/WrackedFella/moho/issues/1203), ENG-F54 [#988](https://github.com/WrackedFella/moho/issues/988); possible requests for the surface under a foot and a fading push on a posed bone |
| P.14 | [FPS-F27](https://github.com/WrackedFella/moho/issues/1220) art-skinned UI (later: after the basic layout of FPS-F19 and FPS-F25 is playtested; not a gate item; [section 11.2](#112-later-art-skinned-ui)) | engine requests to be filed: skin roles, 9-slice frames, fonts, images in cells, keycaps, bars (none yet) |
| P.15 | [FPS-F30](https://github.com/WrackedFella/moho/issues/1453) player model polish (tangential track; the doll body with ball hands is built, #1596; [section 11.4](#114-tangential-player-model-polish-and-doll-hands); not a gate item) | none yet; ENG-F56-04 [#1203](https://github.com/WrackedFella/moho/issues/1203) grips are the likely seam |
| P.16 | FPS-F32 bags and cases hold what the player carries (one inventory grid and case grids with weight limits, stashes, quick-slot drop; after FPS-F19's grid basics, priority 3; not a gate item) | none expected; the item screens showing several grids side by side may need one |
| P.17 | FPS-F33 (proposed, not filed) weapon and ammunition stats pass (first in priority 4, GDD §4.12; a gate item) | none expected |
| P.18 | [FPS-F31](https://github.com/WrackedFella/moho/issues/1531) the weapon tells the player whether it will fire (GDD v0.39 §4.2): slice A, the press check #1532, beside #969 in priority 3; slice B, stoppages cleared by one charge (about 7 pts), carded with FPS-M3 | none expected |
| P.19 | [FPS-F34](https://github.com/WrackedFella/moho/issues/1708) the player reads on screen why an action was refused (sprint 8, about 5 points; not a gate item) | ENG-F18-50 [#1714](https://github.com/WrackedFella/moho/issues/1714) toasts run by the engine (accepted from #1709) |
| P.20 | [FPS-F35](https://github.com/WrackedFella/moho/issues/1748) the player vaults, climbs and slides past what is in the way, and climbs ladders (ladder in sprint 5, the rest in sprint 7; 39 points, 3 of them optional; not a gate item) | a character moved over, onto, under and up things: [#1757](https://github.com/WrackedFella/moho/issues/1757) (accepted: [#1779](https://github.com/WrackedFella/moho/issues/1779), [#1768](https://github.com/WrackedFella/moho/issues/1768)) |

Beside every milestone, not a gate item: [FPS-F22](https://github.com/WrackedFella/moho/issues/1021) sim math, moving the Searchlight sim's call sites onto the engine's deterministic math one file per card (#1024 shot spread, #1025 enemy brain, #1026 sim, #1027 lean), so co-op prediction and scripted runs match on every OS. Engine side ENG-F45-04 [#1028](https://github.com/WrackedFella/moho/issues/1028) (`sim_math::tan`), which #1024 waits on.

## 3 FPS-M1 Arena baseline (FPS-F2 #297)

- **Exit goal:** a player fights escalating waves in the baked arena, dies and restarts, with weighty rifle feel and per-body-part damage. Justin playtests and approves; that opens FPS-M2, enemy grades slice 1 and FPS-M1.2 slice 1.
- **Cut lines:** per-enemy routes, wave banners, pauses, high scores, crouch, physics projectiles (now FPS-M1.3).
- **Known gaps accepted:** non-positional sound (ENG-F16 #228), title-bar HUD instead of text (#315 / ENG-F18-09 #407), local seeded RNG instead of #316 / ENG-F6-01 #335.
- **TL risk:** the title-bar HUD stops being enough once FPS-M2 needs inventory. That gates FPS-M2, not FPS-M1.

## 4 FPS-M1.1 Menus (FPS-F3 #457)

- **Outcome:** main menu at launch, pause menu on Escape, settings screen (mouse, volume, graphics, window). Cards #458 main menu, #459 pause, #460 settings with Apply; build in that order.
- **Entry gate:** feature approved; engine request #444 answered. Specs can run in parallel with FPS-M1; building waits for it (shared game loop).
- **Engine answer (ENG-F18):** #695 -11 menu screens and their stack replace the game-side `Menu` rows; #696 -12 settings controls cover every row of #460 except head bob, so #460 is expected to close when -12 merges; #697 -17 adds the game slider row and `[game]` storage, then #609 builds the head-bob setting and its row on them. Build order -11, -12, -17, then #609.
- **Defaults:** pause stops the sim; no return to main menu; no save or continue. Settings are staged, Apply persists, Back discards.
- **Key rebinding ([FPS-F14](https://github.com/WrackedFella/moho/issues/718)):** a Controls page in Settings, after #696. Primary and secondary input per action, a confirm dialog on conflict, clear and reset; a per-action expander sets hold, double press or a Ctrl/Shift/Alt modifier per slot; held actions get a hold/toggle checkbox. Cards #719 to #722 first; #723 hold and chord, #724 double press and #725 hold/toggle are the cut line (their engine parts, #747 to #749, have landed). It is the consumer the engine's keybind capture waits for; ENG-F26 #359 supplies key actions, and double press is a new engine request.
- **Cut lines:** return to main menu (FPS-M6), save and continue (FPS-M5), settings-wide reset and apply-all buttons (Controls has its own reset), gamepad (also out of FPS-F14), key hints in prompts.
- **Menu polish ([FPS-F17](https://github.com/WrackedFella/moho/issues/810)):** a medium-priority follow-up beside FPS-M2; it doesn't gate FPS-M2 or the prototype gate, except #812, whose Game page FPS-M2's reload setting (#924) and FPS-F20's readout row (#922) need. #811 menus readable over any scene (engine request #808); #812 settings on six category pages (Controls, Mouse, Audio, Graphics, Display, Game) with field of view, crosshair and master volume (engine request #809), after FPS-F14-01 #719; #813 the main menu shows the launch level through cycling camera views, from `menu_camera_NN` markers. Deferred, and not needed to close the feature: #814 level pick from the main menu (waits for more levels and #741), #815 save and load stub buttons. New settings arrive with the feature they tune (settings catalog linked from #810).

## 5 FPS-M1.2 Stance and body (FPS-F4)

Runs in slices parallel to FPS-M2; needs no items or UI beyond one slider in the FPS-F3 settings screen.

| Slice | Content | Needs from the engine |
|---|---|---|
| 1 Lean and head bob | Lean with clearance, hit volumes follow the lean, head-bob camera and slider | nothing new |
| 2 Crouch and prone | Both stances with timed transitions and speed rules; prone's oriented hull; hit volumes and enemy aim follow the stance | ENG-F33 #492 and #544 (ENG-M3) |
| 3 Visible body | Rigged first-person body and shadow; enemies on the same rigs; hit volumes ride the bones | #543 skinned characters, needed by FPS-M2 |

- **All three slices land by FPS-M2's exit** (Justin, 2026-10-23). That asks the engine lane to schedule #492's crouch and clearance slices, #544 and #543 earlier than their current slots (ENG-M3, ENG-M3 and ENG-M5+).
- **Placeholder body before the rig:** a console toggle draws every character's hit volumes ([FPS-F4-04](https://github.com/WrackedFella/moho/issues/611)). A segmented player body (one box per body part, as the enemies have) that casts a shadow but is not drawn in the player's own view waits on [#946](https://github.com/WrackedFella/moho/issues/946) (engine request #917, accepted 2026-11-25), and is carded next; slice 3 replaces it with the rig.
- **Slice 1 follow-ups:** [FPS-F4-12 #1019](https://github.com/WrackedFella/moho/issues/1019) a shot at a leaning player's hips never passes through them, and [FPS-F4-13 #1020](https://github.com/WrackedFella/moho/issues/1020) leaning never pushes the body through thin cover. Both fix edges of lean exposure (#607); they run beside slice 2 and are not exit items.
- **Exit:** in the arena a player crouched behind the 1.4 m crates is hit only when leaning, on head or arm; a prone player behind the same crate is not seen at all. The shadow follows the lean (slice 1, on #946); looking down shows the legs (slice 3). Slice 2's engine side (ENG-F43) has landed; its cards are next to draft.
- **Cut lines:** weapon collision against the ground, prone dive, enemies going prone, variable crouch height, side-step, blind fire. Mantle, slide and vault are now [FPS-F35](https://github.com/WrackedFella/moho/issues/1748). If #543 can't give the sim deterministic bone poses, hit volumes follow a per-stance pose table instead of the bones and the rig only shows things; cover behaves the same.
- **Settled shots ([FPS-F18](https://github.com/WrackedFella/moho/issues/877)):** movement and rapid fire widen the player's spread, the crosshair's gap shows it, and settling closes it; the crosshair is always the shot centre. Runs beside FPS-F4 and needs no engine work. Every weapon gains a resting spread, the cone left when settled ([FPS-F18-04 #999](https://github.com/WrackedFella/moho/issues/999), after #882, #984 and FPS-F7-03 #606), and steadiness arrives with stance as its first source, so crouch and prone tighten the whole cone; arm wounds (FPS-M4) and barrel wear (FPS-M3) widen it later.
- **Held actions:** hold or toggle per keybinding lands with ENG-F26 and its checkbox with FPS-F14-07 (#725); until then lean is hold and crouch is toggle.

## 5.1 FPS-M1.3 Bullets fly (FPS-F15)

Ballistics is a core feature (Justin, 2026-10-26; GDD §4.14, §9 Q7). This milestone is its floor, tier 1; the higher tiers ride later milestones. Research report: [Searchlight Ballistics](https://claude.ai/artifact/8HSFWzmixNjzK6us87AM9J).

- **Outcome:** a fired round takes time to arrive, falls over distance, bounces off a hard surface at a shallow angle, and hits for less the further it has flown. Enemies fire the same rounds and lead a moving player by grade. Hitscan stays as the Simple toggle for A/B playtests, and a gravity scale lets drop be read in the arena.
- **Entry gate:** FPS-M1 approved (passed 2026-10-22). Runs beside FPS-M2 and must land before FPS-M2 fixes its round data files, since rounds gain muzzle velocity, drag and penetration fields. Needs no items, UI or engine work.
- **Exit goal:** a player leads a running enemy and bounces a round off a wall; a far target takes less damage than a near one; a replay with the same seed and commands matches every impact.
- **Cut lines:** materials and penetration (tier 2, FPS-M3), wind and zeroing (tier 3, FPS-M3.1), breath and heart rate (tier 4, FPS-M5), more than one ricochet, ricochet off bodies, visible bullet meshes, bullets moving loose objects, audio beyond a ricochet sound, rewinding shots for co-op.
- **Engine:** nothing blocking. The tracer should follow a position the game owns (ENG-F40 #636 slice 1 spawns fixed-lifetime effects); state it on #636 before that slice is built. Until then rounds fly undrawn or with the stopgap effect.
- **Scale:** cost grows with rounds in flight, not map area, so the larger hand-made maps (GDD §4.13) are no burden; they are where drop and wind become real.
- **Next step:** `/devflow:business-analyst FPS-F15` (Justin starts it).

## 6 FPS-M2 Items and loadout (GDD Phase 2)

- **Outcome:** the player wears armor, which is the rig (magazine slots), and a backpack, both adding carry capacity to one inventory; enemies drop loot through their bodies, and three weapons in two calibers come from one data-driven item model. Magazines are items holding an ordered stack of rounds, mixed types allowed.
- **Scope notes (GDD §4.1, §4.2, §4.12):** item size in the first data file, with a list view; one inventory with the magazine slots as their own row, gear only adds to or scales carry capacity, and load is the only limit; three item classes; reloads draw only from the armor's magazine slots, a normal reload stows the spent magazine and a quick reload (opt-in, unbound by default) drops it; the stat layer is born here with carry capacity, movement speed and stamina; a weight readout. Armor protection and wear wait for FPS-M3.
- **Features:** [FPS-F6](https://github.com/WrackedFella/moho/issues/590) scavenging loop (looting for rounds), then [FPS-F7](https://github.com/WrackedFella/moho/issues/591) gear and load and [FPS-F24](https://github.com/WrackedFella/moho/issues/1066) weapons and handling (split from FPS-F7 on 2026-11-26; who owns what is in [section 6.1](#61-inventory-and-equipment-map)), beside [FPS-F9](https://github.com/WrackedFella/moho/issues/616) world objects and interactables and [FPS-F10](https://github.com/WrackedFella/moho/issues/617) test levels and a proving ground, and [FPS-F13](https://github.com/WrackedFella/moho/issues/673) enemies drawn through ENG-F38 and proven at fifty (#674); its CI slowdown guard #929 moves to FPS-M3 (Justin, 2026-11-25). Beside them, not exit items: [FPS-F17](https://github.com/WrackedFella/moho/issues/810) menu polish and [FPS-F20](https://github.com/WrackedFella/moho/issues/921) ammo readout (its default, pips, is judged in the FPS-M2 playtest). [FPS-F8](https://github.com/WrackedFella/moho/issues/965) (hands and reload animation) lands in this milestone too, after FPS-F4 slice 3, on #943 to #945 and #954.
- **World objects (FPS-F9):** dropped items, and the old magazine from FPS-F7's quick reload (FPS-F7-06, GDD §4.2), are loose objects in the world, picked up by looking at them; a magazine keeps its rounds. FPS-F9-03 (#626) drops them as loose physics objects from the start, on engine request [#600](https://github.com/WrackedFella/moho/issues/600) (ENG-F48 #777 to #780, merged): a dropped item falls to what is below it and lies there. FPS-F9-04 (#628) adds the toss, the cap and the replay checks. Ragdoll bodies (FPS-F9-05, engine request [#615](https://github.com/WrackedFella/moho/issues/615), answered as ENG-F54 [#988](https://github.com/WrackedFella/moho/issues/988)) are deferred past FPS-M2.
- **Map authoring ([FPS-F16](https://github.com/WrackedFella/moho/issues/790)):** the map editor is Blender with a Searchlight add-on (GDD §5 Authoring). First slice: the add-on places today's map components (player and enemy spawns, waypoints, cover with its direction, dummies), exports the level, and launches the game on it. Second slice: a check lists the problems the game would find in the open map, inside Blender. The components are defined once and read by both the add-on and the game. From then on, **every feature that adds a map component adds it to the add-on** (loot points and building slots in FPS-M6, safe spots in FPS-M5, anomalies later). Independent of the other FPS-M2 features; it has to be done by the FPS-M3 entry gate.
  - **Cut lines:** kit pieces (until GDD §9 Q31 fixes the metrics), custom gizmos beyond Blender's empties and arrows, game behaviour inside Blender, more than one Blender version (one LTS), packaging for modders (§9 Q34), an in-game editor, an in-game marker overlay and live reload (add to taste after the first map is built).
  - **TL:** ADR-0007 bans copyleft, and Blender add-ons that use its Python API are GPL. The add-on ships nothing into the game; amend the ADR to exempt tools outside the shipped build before the first card is built. Also: the format and home of the shared component definition; whether the proving ground moves from its generator script to a Blender file.
- **Proving ground (FPS-F10):** a test level with distance targets and cover heights, and spawn and reset controls, so stance, weapons and world objects are tested outside the waves.
- **Reload animation ([FPS-F8](https://github.com/WrackedFella/moho/issues/965)):** one headless full-body rig in true first person, shared with FPS-F4 slice 3 and the enemies (the sim places the camera, the body is posed under it). Clips for idle, walk, tactical, empty and quick reloads and the magazine check, stretched to the time the sim decides. The magazine moves from weapon to hand and, on a quick reload, leaves the hand as the dropped magazine. Sprint or fire cancels a reload until the new magazine seats (GDD §4.2). Cards in order: FPS-F8-01 body holds the rifle (#966, on #655, #954 aim pitch and FPS-F12-09 #977, the rigged mannequin), -02 reload clips and cancel (#967, on #943, #944 and #632), -03 magazine bone to bone and release (#968, on #945), -04 magazine check (#969, first to cut). The rough clips come from a Claude session in Blender, and Justin sources the real art. Until ENG-F56 [#1199](https://github.com/WrackedFella/moho/issues/1199) ([ADR-0046](../../_todo/adr/0046-a-characters-view-is-read-from-its-posed-body.md); its #1203 grips plus Searchlight's pull-back) the hands can poke through a wall the player hugs, and until 3.4b there are no speed or direction blends. Until FPS-F8 lands, reloads stay invisible. Scoped to communicate, not polish (GDD §7, v0.36; Justin, 2026-12-19): the pinned rifle clips frozen, the pistol on stock clips used unmodified, one held pose per stage where no clip exists, and fists where no hand pose is authored.
- **Multiplayer fit:** loose objects are host-simulated and pick-ups host-resolved, like hits; hit volumes come from sim state, never a client's animation.
- **Entry gate:** FPS-M1 approved. Engine: on-screen text (#407), layered content (#231), tap and hold keys (#359); #600 for FPS-F9-04; #543 (#943 to #945) and #954 for FPS-F8.
- **Exit goal:** one item model carries a weapon, a magazine, rounds, a pack and a consumable with no special-case code; a data file adds an item without code. The player reloads only from the armor's magazine slots: a normal reload stows the spent magazine in the inventory, and a quick reload drops it where it lands, settles and can be picked up with its rounds; the player's hands show both. What the player carries, against the capacity their gear gives, slows them and caps sprint. Justin playtests the list inventory and the default ammo check.
- **Cut lines:** the grid view ([FPS-F19](https://github.com/WrackedFella/moho/issues/930), after the list is played, GDD §9 Q17), stashes and packs that hold items (FPS-F32, after FPS-F19), deliberate placement (GDD §9 Q41), a dedicated mixing UI, rarity or affixes. Loose objects: no pushing or kicking them (ENG-F34 #493), no shooting them, no impact sounds until contact events exist; the arena caps their number and removes the oldest. Animation: no IK, ragdolls, procedural recoil, root motion, retargeting or facial animation; enemies reload invisibly to start. If #543 or the reload art lags despite the fast-track, FPS-F8 is the first thing to move to FPS-M3.
- **Art risk:** CC0 placeholder rigs and locomotion clips exist (ADR-0007: Quaternius, Kenney, Khronos samples); CC0 first-person reload clips mostly don't. Expect to hand-key two or three crude clips; that is authoring work, not engine work.
- **Risk:** the largest scope jump. It is split across FPS-F6 (items and looting), FPS-F7 (gear and load) and FPS-F24 (weapons and handling), each with its own exit question ([section 6.1](#61-inventory-and-equipment-map)); the Tech Lead can split a card set further.

## 6.1 Inventory and equipment map

Which feature owns each inventory, rig and equipment concern (Justin, 2026-11-26). A new card on these concerns goes to its owner; a concern with no row is raised before it is carded. The issues hold the cards and their blockers.

| Concern | Owner | Milestone |
|---|---|---|
| Item model in data; rounds, magazines and loading; searching bodies; loot | [FPS-F6](https://github.com/WrackedFella/moho/issues/590) items and looting | FPS-M2 |
| Gear slots (armor, which is the rig; backpack; helmet), carry capacity, weight, load, stamina; equipping from the world by holding interact (#1041) | [FPS-F7](https://github.com/WrackedFella/moho/issues/591) gear and load | FPS-M2 |
| Weapon slots, carrying and switching weapons, magazine slot kinds, fire modes, normal, hand and quick reloads | [FPS-F24](https://github.com/WrackedFella/moho/issues/1066) weapons and handling | FPS-M2 |
| Containers that hold items (the inventory grid, cases), weight limits, pick-up routing, stashes and the quick-slot drop | FPS-F32 bags and cases | after FPS-F19 |
| Dropped items as world objects | [FPS-F9](https://github.com/WrackedFella/moho/issues/616) world objects | FPS-M2 |
| An ammo type's ballistics (velocity, drag, damage; barrel factor) | [FPS-F15](https://github.com/WrackedFella/moho/issues/745) bullets fly; FPS-F6 reads the profile | FPS-M1.3 |
| Inventory views and HUD: grid, ammo readout, loot pips and look-at panel | [FPS-F19](https://github.com/WrackedFella/moho/issues/930), [FPS-F20](https://github.com/WrackedFella/moho/issues/921), [FPS-F23](https://github.com/WrackedFella/moho/issues/1036) | beside FPS-M2 and FPS-M3 |
| Hands showing reloads and the magazine | [FPS-F8](https://github.com/WrackedFella/moho/issues/965) | FPS-M2 |
| Armor protection and wear, a clothing layer (GDD §9 Q27), tool slots (§9 Q23) | the FPS-M3 armor feature (not drafted) | FPS-M3 |

- **Weapon slots (Justin, 2026-11-26):** melee, sidearm, primary, secondary. FPS-M2 builds primary, secondary and sidearm and does not enforce the limit: a spare weapon is carried in the inventory as weight. The limit, and the melee slot with the first melee weapon, are later FPS-F24 cards.
- **Fire modes (Justin, 2026-11-26):** semi-auto, 3-round burst, full-auto. FPS-M2 builds semi and full-auto (FPS-F24-03 #1062); burst, with 3 as the default and a per-weapon count later, is a later FPS-F24 card.
- **Default reload setting:** the quick reload's setting (FPS-F24-05 #632) and the ammo readout row (#922) wait on engine request [#1060](https://github.com/WrackedFella/moho/issues/1060), a game setting with named choices.

## 7 FPS-M3 Wear, repair, ledger (Phase 3)

- **Outcome:** wear on weapons and armor only (magazine wear is a later option, GDD §4.15): four components per weapon with condition (averaged into the weapon's; below 60 % a component counts double), jams, repair parts, a workbench, dismantling, limited-use cleaning kits, armor items with wear, the toolkit, and an end-of-round ledger valuing rounds and wear.
- **Stoppages and clearing ([FPS-F31](https://github.com/WrackedFella/moho/issues/1531) slice B, GDD §4.2):** with Jams on, failures to feed and mid-cycle jams (slide locked back), each cleared by one charge from R with no inspection first, and the press check reading jammed. FPS-F31-02 to -04, about 7 points, carded when this milestone is planned; the jam chance comes from this milestone's formula.
- **Entry gate:** FPS-M2 approved. Needs the first large map: a second baked level on the modular kit, larger than the arena, with 300 m plus sightlines and a range with targets at known distances (GDD §5). Authoring, not engine: built in Blender with the FPS-F16 add-on, which is done before this map starts; it fixes the kit's metrics (GDD §9 Q31) and replaces the arena as the home map, the arena staying as a test level.
- **Scatter and detail levels for the large map:** the first large map depends on engine scatter ENG-F52 [#962](https://github.com/WrackedFella/moho/issues/962) (row 3.4j; the game supplies rules as data, the engine places) and detail levels ENG-F53 [#963](https://github.com/WrackedFella/moho/issues/963) (row 3.4k; `<name>_lod0/1/2` sibling nodes), both ready by this milestone's entry. Read the engine's answer on [#955](https://github.com/WrackedFella/moho/issues/955#issuecomment-7174563844) before designing the map; a painted density mask needs FPS-F16 to export a density channel.
- **Exit goal:** after a fight the ledger shows a cost, and a player chooses to scavenge for parts because of it.
- **Added to scope (2026-10-23):** armor protection and wear on the armor that is already the rig (its magazine slots and pockets land in FPS-M2; Q27 answered 2026-11-25), and heavier armor slows the player further (GDD §4.1, §4.6); a tube-fed shotgun, so the line shows several reload styles (GDD §4.2); surface materials and round penetration through cover and armor by penetration against resistance and condition (ballistics tier 2, GDD §4.14); weapon components are items that swap by fit rules.
- **Cut lines:** more than four components, per-weapon unique parts, ammo crafting (GDD "Later"). Attachments move to FPS-M3.1.
- **Fifty-enemy slowdown guard (FPS-F13-02 #929):** a CI test that fails when the fifty-enemy fight gets slower; arrives with the first large map, on ENG-F46-01's headless frame measure (row 3.4i).
- **Grid inventory ([FPS-F19](https://github.com/WrackedFella/moho/issues/930)):** the grid view over FPS-M2's list (one grid, unbounded, sorted on demand, coloured status per cell) lands after the FPS-M2 list playtest, beside this milestone; engine side ENG-F18-23 #935 and -24 #936 (row 3.4g).
- **Loot pips and the look-at panel ([FPS-F23](https://github.com/WrackedFella/moho/issues/1036), GDD §4.1):** a soft dot over loot in sight and in range, and a cut-corner panel for the thing looked at that names it and slides open its details, one condition pip per weapon part; hold interact uses meds and food. Beside this milestone, not an exit item: it comes after the FPS-M2 list playtest and the grid's cell overlays (#936), whose reading the panel reuses, and needs ENG-F55 [#1047](https://github.com/WrackedFella/moho/issues/1047) (row 3.4m): #1037 waits on ENG-F55-01 #1048, #1038 on ENG-F55-02 #1049. The engine gives parts (projection with a verdict, alpha, a soft-rim circle, a convex polygon with inset border, a clip rectangle, text width); Searchlight builds the pip and panel and owns all their timing. Component pips (#1040) wait for this milestone's weapon components; hold-to-use (#1042) waits for FPS-M4 meds. Hold-to-equip is FPS-F7-11 #1041 under [FPS-F7](https://github.com/WrackedFella/moho/issues/591), not part of this feature, and can land beside FPS-M2 once #606 and #626 are in. Why here: it is a convenience over loot, inventory and parts, so it is built once they are settled. Cut first: Shift+F toggle, Far range, Simple and Complex modes.
- **Grounded feet (FPS-F26, now FPS-F29 slice 1):** moved after the prototype gate ([section 11.3](#113-later-bodies-respond-to-the-world), Justin, 2026-12-19). It returns beside this milestone only if the first large map's slopes make floating feet confusing in playtest. Standing, walking and crouching bodies, the player's and enemies', plant each foot on the surface under it: the hips lower to the lower foot, each leg bends so its sole meets the ground, and the foot tilts to the slope. It fades out at a run and is off in prone, crawl and death. Beside this milestone, not an exit item, after FPS-F12-02 (enemies). Why here: the first large map brings slopes and stairs; the arena and test levels are flat enough that the stance clip reads. Needs engine request [#1130](https://github.com/WrackedFella/moho/issues/1130); bodies carry `sole_l`/`sole_r` points from FPS-F12-09 [#977](https://github.com/WrackedFella/moho/issues/977) (Justin, 2026-11-28). Presentation only: the sim stays a capsule. Cut lines: hands on surfaces, slopes changing walk speed or stride, prone bodies following the ground, feet on moving objects.
- **Enemy AI slice 2** (group alerts, leader lift, fire and maneuver, suppressive fire) lands before this milestone. It is [FPS-F11](https://github.com/WrackedFella/moho/issues/630); engine needs are ENG-F16 #228 (done) and ENG-F42 #638 hidden routes and cover.
  - Cards in order: FPS-F11-08 #1072 squad AI research spike (blocks #1053 to #1057), -01 #1052 positional enemy gunfire, -02 #1053 groups that wake together (walking skeleton), -03 #1054 leader lift, -04 #1055 push, hold or fall back, -05 #1056 bound and suppress, -06 #1057 flank (waits on ENG-F42 #638), -07 #1058 enemy crouch (after #980 and #984). A research spike on squad decisions and alert spread (#1072 FPS-F11-08) comes before the Tech Lead passes for #1053 to #1057. The prototype spawns groups from wave data or spawn points.

## 7.1 FPS-M3.1 Attachments (GDD Phase 3.1)

- **Outcome:** the attachment system: slots and mount types in data, fit rules, swap a scope and/or a laser sight at run time. The items are mocked, one scope and one laser. Weapon components swap by the same rules. Wind and scope zeroing (ballistics tier 3) arrive with the scope.
- **Entry gate:** FPS-M3 approved (components are items).
- **Exit goal:** a player swaps the scope or laser on a weapon, and the sight picture or beam changes; a new attachment is a data file.
- **Cut lines:** conversion kits, caliber swaps, rail variety past the first mount types, weapon-mounted light, magnified second view.
- **Engine requests:** weapon assembled from sockets, field of view and reticle, beam and dot (running list kept with the project).

## 8 FPS-M4 Wounds and healing (Phase 4)

- **Outcome:** the §4.7 first cut: damage-scaled penalties, leg compounding, bleeding with bandages, first and secondary aid, splint, perishable meds, recovery timers on a minimal game clock, an inspect screen.
- **Exit goal:** a leg or arm wound changes what the player does next, and treating it costs time and items.
- **To taste, in order:** enemy debuffs, painkiller masking, tourniquet, temporary head statuses, arm compounding and left or right arms, surgical kit and med crafting.
- **Added by GDD v0.40 (Justin, 2026-12-25), placed in the first cut or the to-taste list when FPS-M4 is carded:** walking (not sprinting) while using an item, with sprint cancelling only before the use's gate; light and heavy bleeds; fractures as their own status; surgery with a lowered maximum until sleep; a larger Player HP share for hits on a Broken limb; the HP-over-time buff from higher-grade meds and prepared food; med debuffs proportional to the item. Doctors wait for NPCs other than enemies.
- **Using items from the inventory (Justin, 2026-12-27):** the first meds card gives a usable item its action on the inventory screens: Use for meds, with Eat and Drink following for food and drink in FPS-M5. It is the item's first action, so the key bar (#1251), the right-click menu and the double click all offer it. The use plays after the screen closes (#1158, #1148).
- **Cut lines:** radiation; disease and wasting injuries until the core proves out.
- **Screen and audio effects** driven by wound state (vignette, blur, sway, muffling, a limp in the head bob: the wounded leg's loop shortens and the sideways swing narrows, GDD §4.7) and a ground clip for a leg-broken character (forced prone, §4.7) are part of the milestone.

## 8.1 FPS-M4.1 Grenades, mocked (GDD Phase 4.1)

- **Outcome:** a grenade is an item; throwing it spawns an object on the ground where the player looks, plays a sound cue and despawns it.
- **Exit goal:** a throwable goes through the same item, use and host-resolved command path as everything else, with no special case.
- **Cut lines:** area damage, thrown-body physics, AI grenades. First thing to cut if time presses.
- **Engine:** none beyond runtime spawn and positional audio (#228).

## 9 FPS-M5 Time, survival, rest (Phase 5)

- **Outcome:** game clock scaling and skipping, hunger, thirst, fatigue, sleep at a safe room with healing timers advancing. Heart rate and breath sway the aim (ballistics tier 4).
- **Entry gate:** game clock scaled over the tick (GDD §10 item 8; pause and speed #334). Save and load for world state (§10 item 9; ENG-F25 #346) is not needed for the prototype gate, which has no continue; it gates FPS-M6.
- **Decisions due:** Q2 (co-op timing) and Q32 (breath and heart rate). Q8 (difficulty) is settled by GDD §4.15.
- **Cut lines:** temperature, disease, spoilage.

## 10 FPS-M6 Hub and missions (Phase 6)

- **Outcome:** trader hub, job board offering missions with their conditions shown, currency, full per-job ledger, each mission rated by Threat (GDD §4.13); the arena becomes the job site and waves and score retire from the default experience. Missions play on hand-made maps built on the modular kit, with random starts, exits, spawns and building slots, and loot by the GDD §4.13 rule (the place decides the pool, difficulty decides amount and ceiling).
- **Entry gate:** level switching carrying player state (§10 item 10), save and load. Needs a hub and two mission maps, blocked out by hand on the kit in Blender, with their loot points and building slots added to the FPS-F16 add-on; the kit's metrics are fixed with the first map (GDD §9 Q31).
- **Decisions due:** GDD §9 Q1 (setting), Q3 (pivot point), Q15 (starting backgrounds), Q28 (mission persistence), Q29 (failed mission cost), Q30 (hub upgrades).
- **Cut lines:** generated geometry (the later phase below), free parameter sliders, hub upgrades that raise stats, bespoke art.
- **Earliest playable game:** the first milestone that is a game rather than a prototype; the cross-line v1 gate in the [roadmap](../roadmap.md#milestone-gates-that-span-lines) uses it.

## 11 FPS-M7 Director (Phase 7)

- **Outcome:** zone graph, factions, offline dice sim, daily planning, live handover; groups as the Director's unit.
- **Entry gate:** headless sim (§10 item 11, ENG-F6 #233 related), navigation for live actors.
- **Cut lines:** dialogue and diplomacy, emergent quests, more than about five zones. Highest pivot risk, so last.

## 11.1 Later: generated maps

- **Outcome:** mission maps assembled at load from kit modules cut from the hand-made maps (GDD §4.13, §5).
- **Entry gate:** FPS-M6 played with the hand-made pool. Before cards, a spike assembles a few hundred metres of modules, builds navigation, times the load and lists seam failures.
- **Engine:** assemble a level from pieces (GDD §10 item 13), filed as an engine request when this is drafted.
- **Cut lines:** generated terrain, free-form layout outside the kit's connection points.

## 11.2 Later: art-skinned UI

- **Outcome:** inventory, loot, equipment and tooltip screens draw from artist-made art (framed panels, item icons, stat bars, keycaps, fonts) in `searchlight-assets`; a missing skin file falls back to the flat look (FPS-F27 [#1220](https://github.com/WrackedFella/moho/issues/1220), Justin, 2026-11-29).
- **Entry gate:** the basic UI layout (FPS-F19 #930, FPS-F25 #1124) built and playtested flat. Until then the paper-doll, tooltip and key-bar engine requests draw by role and colour token, not literals.
- **Engine:** skin roles and tokens, 9-slice frames, fonts from assets, images in cells, keycaps, bars and pips, a skin check; filed as engine requests when this is drafted.
- **Art:** skin first, then icons (rendered from the glb models where one exists, drawn otherwise); the artist spec sheet and `ui/` conventions can be written any time.
- **Cut lines:** gamepad glyphs, animated UI, HUD and menu reskin until the inventory skin is proven.

## 11.3 Later: bodies respond to the world

- **Scope note (2026-12-21):** weapon obstruction that blocks firing (#1239 generalised) and arm bump that moves hit volumes are inside the prototype gate (GDD §3.4) and are no longer part of this later feature. What stays here is the polish. The doll of [section 11.4](#114-tangential-player-model-polish-and-doll-hands) is the body these systems solve to, and the two tracks share the pose and anchor data.
- **Outcome:** feet rest on the ground and react to what it is, the first-person feet stay put under a steady eye, legs step to catch the aim, the weapon backs off walls, hits move the struck part, and a dying enemy can squeeze off its last rounds ([FPS-F29](https://github.com/WrackedFella/moho/issues/1417); absorbs FPS-F26 #1183; cards #1190, #1271, #1239, #1241 and the step half of #1189 and #1272). These are procedural systems the game owns, not art (Justin, 2026-12-19).
- **Gait spike ([#1594](https://github.com/WrackedFella/moho/issues/1594), Justin, 2026-12-26):** before the prototype gate, 5 points, off by default. The player's body walks, jogs and sprints on flat ground in every direction with the stock clips corrected by the game (hips toward the movement, stride and cadence fitted to the speed, planted feet held still), and a console command switches between that and today's legs. Justin plays both and picks one: finish it (roughly 13 to 16 points, spread over later sprints), give it one more pass, or ask for more clips or a generated gait. The decision covers the crouch walk and the crawl too. Slopes and stairs follow a kept gait, still after the gate.
- **Entry gate:** the prototype gate played with the animation scope of GDD §7 (existing clips as they are, held poses per stage). Built beside or after a contracted artist's first clips, which these systems drive.
- **Size:** about 38 points over seven slices, scored with the S/U/T rubric (feet on uneven ground 5, feet by ground type 5, body on the capsule 8, legs step 5, weapon off walls 5, hit flinch 5, dying squeeze 5).
- **Engine:** ENG-F56-04 [#1203](https://github.com/WrackedFella/moho/issues/1203) (hands follow grip points), ENG-F54 [#988](https://github.com/WrackedFella/moho/issues/988) (limp fall). Requests for the kind of surface under a foot and a fading push on a posed bone get filed when the feature is drafted.
- **Cut lines:** hands on surfaces, prone bodies following the ground, feet on moving objects, slope changing stride, a ragdoll getting back up, cloth and gear physics.

## 11.4 Tangential: player model polish and doll hands

- **Built (2026-12-27):** the doll body with ball hands, for the player and enemies ([#1596](https://github.com/WrackedFella/moho/issues/1596)). It replaced the Quaternius base body on the same skeleton and did not wait for the prototype gate.
- **Outcome:** the animation set is smoothed once and for all on the doll ([FPS-F30](https://github.com/WrackedFella/moho/issues/1453); Justin, 2026-12-21). Posing a part is easier than posing fingers, which is why this is the long-term system. Finger placement is ignored.
- **When:** the polish left here is not on the critical path. It can be picked up at any point after the first pass of the player model (sprints 1 to 3) is done, beside the UI, inventory and core-feature sprints, and it never blocks them. It is a track, not a milestone.
- **Folds in:** removing the fist of FPS-F8-23 #1418, its finger content and the finger boxes on the mannequin, which the doll no longer uses (to card). Also candidates: the smoothing moved out of sprint 3 (#1189, #1272), and the per-kind clips left for an artist. #1212 went back to the animation lane (Justin, 2026-12-27).
- **Cut lines:** finger poses, gloves and hand art, facial animation, a second body for enemies.

## 12 Engine requests from this line

The engine lane designs the answers.

| Request | Engine item | Needed by |
|---|---|---|
| #444 menus and settings controls | ENG-F18 settings screen (2.11.6) | FPS-M1.1 build |
| #315 on-screen text | ENG-F18-09 #407 | FPS-M2 entry |
| #316 seeded replayable RNG | ENG-F6-01 #335 | before FPS-M2 if it matters |
| ENG-F16 #228 positional audio | ENG-F16 | enemy AI slice 2 (gunshots alert groups) |
| ENG-F17 #229 navigation and cover queries | ENG-F17 navigation done; #229 is closed. Hidden routes and cover candidates are ENG-F42 [#638](https://github.com/WrackedFella/moho/issues/638) | enemy AI slice 2: FPS-F11-03 |
| ENG-F19 #231 layered content | ENG-F19 | FPS-M2 entry |
| ENG-F26 #359 key actions | ENG-F26 | FPS-M2; held-action toggles |
| #543 skinned animated characters, bone attachments, sim-timed and layered clips | ENG-F39 [#635](https://github.com/WrackedFella/moho/issues/635): slices 1 to 3 (models with named nodes and textured materials, sockets, rig and clips, sim-readable bone poses #655) for FPS-M2; fast-tracked into ENG-M2 wave 5 (row 2.22.1, 2026-11-25): sim-timed and cancellable clip [#943](https://github.com/WrackedFella/moho/issues/943), upper-body layer [#944](https://github.com/WrackedFella/moho/issues/944), part moves bone to bone or leaves into the world [#945](https://github.com/WrackedFella/moho/issues/945). Speed and direction blends and a generic additive clip layer stay in ENG-M3 row 3.4b; the first-person view (FOV, no head, no wall poke) is ENG-F56 [#1199](https://github.com/WrackedFella/moho/issues/1199) (row 2.22.2, ADR-0046), and there is no engine lean layer: Searchlight's lean stays its roll on the sim pose, with additive lean clips authored once 3.4b lands | FPS-M2: FPS-M1.2 slice 3, FPS-F8, FPS-F12 |
| Meshes that move without re-upload (runtime spawn) | ENG-F38 [#634](https://github.com/WrackedFella/moho/issues/634), first in the ENG-M2 wave | FPS-M2: enemies, loose objects, models |
| Muzzle flash, tracer and impact marks; later beam and dot, particles | ENG-F40 [#636](https://github.com/WrackedFella/moho/issues/636) | FPS-M2 gunplay feel; FPS-M3.1 laser |
| A tracer that follows a game-owned round position each tick (GDD §10 item 14); not yet raised | ENG-F40 [#636](https://github.com/WrackedFella/moho/issues/636) | FPS-M1.3 presentation |
| Ray entry and exit through a surface, for penetration (GDD §10 item 14); optional, a reverse ray works | not filed | FPS-M3 |
| Screen and sound follow game values (vignette, blur, handles, low-pass) | ENG-F41 [#637](https://github.com/WrackedFella/moho/issues/637) | FPS-M4 |
| Markers carry their size, for volumes | ENG-F14-03 [#639](https://github.com/WrackedFella/moho/issues/639) | FPS-F10 test levels, FPS-M5 safe rooms |
| Levels load whole and switch with a loading screen and a load budget; a level carries a readable boundary (GDD §5, §10 item 10) | 2.27 ENG-F14-04 #750, -05 #752 (unload and switch); 3.4i ENG-F46 #746 (budget, loading screen); ENG-F14-06 #751 (boundary) | FPS-M2 first level switch; FPS-M3 first large map (one load); FPS-M6 carries state across a switch |
| List widgets with icons and counts, two panes, tooltips | comment on #444; drag grid is a later card | FPS-M2 list screens |
| #544 lean and stance transitions, prone hull | #544 with ENG-F33 #492 (crouch and clearance) | FPS-M2: FPS-M1.2 slice 2 |
| #600 loose objects fall, settle and are picked up | ENG-F48 [#773](https://github.com/WrackedFella/moho/issues/773), queued #777 settle, then #778 look-to-identify and remove by id, then #779 smooth drawing (ENG-F34 #493 is related) | FPS-M2: FPS-F9-03 #626 and FPS-F7-06 #632 on #778; FPS-F9-04 #628 on #779; FPS-F10-08 #926 on #777 |
| [#615](https://github.com/WrackedFella/moho/issues/615) ragdoll bodies | ENG-F54 [#988](https://github.com/WrackedFella/moho/issues/988), ENG-M3 row 3.4l after ENG-F48 (accepted 2026-11-25, not fast-tracked); segmented ENG-F54-02, skinned ENG-F54-04 | after FPS-M2: FPS-F9-05 (deferred on the #596 fallback; blocks on ENG-F54-02 or -04 when carded) |
| [#954](https://github.com/WrackedFella/moho/issues/954) a character's upper body and weapon follow aim pitch while the legs keep their clip | ENG-F39-10 [#964](https://github.com/WrackedFella/moho/issues/964) (PR #1050) | FPS-M2: FPS-F8-01 #966 |
| [#917](https://github.com/WrackedFella/moho/issues/917) a mesh that casts a shadow but is not drawn in the camera | ENG-F38-02 [#946](https://github.com/WrackedFella/moho/issues/946) (accepted 2026-11-25) | FPS-M1.2 slice 1: the placeholder body's shadow (card not yet drafted; blocked by #946) |
| #893 an action on an item in a list | ENG-F18-22 #898 (done) | FPS-M2 inventory rows |
| [#1022](https://github.com/WrackedFella/moho/issues/1022) a tangent and a 2D distance the same on every OS | ENG-F45-04 [#1028](https://github.com/WrackedFella/moho/issues/1028) `sim_math::tan`; 2D distance uses `Vec2` length (ADR-0043 rule 1) | FPS-F22 #1024 |
| [#1060](https://github.com/WrackedFella/moho/issues/1060) a game setting with named choices | not yet answered | FPS-M2: FPS-F24-05 #632 Default reload; FPS-F20-01 #922 |
| [#955](https://github.com/WrackedFella/moho/issues/955) ground scatter by surface and detail levels for distant models | ENG-F52 [#962](https://github.com/WrackedFella/moho/issues/962) scatter (row 3.4j), ENG-F53 [#963](https://github.com/WrackedFella/moho/issues/963) detail levels (row 3.4k), ENG-M3, ready by FPS-M3 entry (accepted 2026-11-25) | FPS-M3 first large map; a painted density mask needs an FPS-F16 density-channel export |
| [#1035](https://github.com/WrackedFella/moho/issues/1035) HUD elements tied to world points; translucent panels with cut corners, fades and slides | ENG-F55 [#1047](https://github.com/WrackedFella/moho/issues/1047), ENG-M3 row 3.4m (accepted and reshaped 2026-11-26: parts, not a panel widget; deferred: edge arrows, concave or rounded shapes) | FPS-F23 (beside FPS-M3); not fast-tracked |
| [#1130](https://github.com/WrackedFella/moho/issues/1130) a character's feet meet uneven ground after its clip poses it | ENG-F39-12 [#1132](https://github.com/WrackedFella/moho/issues/1132) (row 3.4n, PR #1178, merged) | FPS-M3: FPS-F26 grounded feet [#1183](https://github.com/WrackedFella/moho/issues/1183), first card FPS-F26-01 [#1190](https://github.com/WrackedFella/moho/issues/1190) (beside the milestone); not fast-tracked |
| [#1182](https://github.com/WrackedFella/moho/issues/1182) a character's upper body turns toward its aim while its legs keep their own facing | ENG-F39-13 [#1191](https://github.com/WrackedFella/moho/issues/1191), ENG-M2 row 2.22.1 (accepted and fast-tracked 2026-11-29): the aim chain takes a second angle, an aim yaw from the legs' facing, stacking with #964 pitch, #944 clips and #1132 feet | FPS-F8-14 [#1189](https://github.com/WrackedFella/moho/issues/1189) (blocked until #1191 merges) |
| [#1589](https://github.com/WrackedFella/moho/issues/1589) ground painted with a brush: one layer decides look, growth and thickness | not yet answered | after FPS-M3's first large map; FPS-F16 [#790](https://github.com/WrackedFella/moho/issues/790), after FPS-F16-04 [#1564](https://github.com/WrackedFella/moho/issues/1564); not fast-tracked |

New requests come from FPS-M3 onward (workbench interaction, save kinds, level switching). File them when a milestone's feature is drafted.

## 12.1 Difficulty settings (GDD §4.15)

Difficulty is a set of per-system complexity settings (FPS-F21, not yet filed). It is not a block of work: the prototype builds Hard, and each system's feature carries the pluggable shapes of GDD §4.15 as Tech Lead notes, because they are cheap now and costly to retrofit.

| Milestone | Carries now (Hard) | After the prototype gate |
|---|---|---|
| FPS-M2 items | Run settings read from one place (every run Hard); loot tables per setting; reload asks one source for its feed; a magazine may carry a condition | Ammunition Pooled (the dearest setting) |
| FPS-M2 follow-up | The wheel that picks among filled magazines (Medium and Hard) | — |
| FPS-M1.3 ballistics | Hitscan already a toggle | The ballistics row |
| FPS-M3 wear | Condition asked per effect; one jam formula over named inputs; broken and missing components; magazine wear and armor parts stubbed | Jams Off and Forgiving, repair None and Simple, magazine wear On |
| FPS-M4 wounds | Hits resolve in two steps; meds as aid roles; med crafting stubbed | Damage Health bar and Limbs |
| FPS-M6 hub | Run settings in the save; missions rated by Threat | — |
| FPS-M5 survival | — | The survival stats row (Full, Light, Off) |
| FPS-F21 | — | The Difficulty page (also the New Game screen, opening on Hard since GDD v0.40), presets in data, HUD preset row, permadeath toggle, the opt-in tier above Hard (rows added as their systems are built, magazine wear first) |

## 13 Prototype gate

- **Scope:** FPS-M1 to FPS-M5, plus FPS-M1.2, FPS-M1.3, FPS-M3.1 and FPS-M4.1; enemy grades and group tactics; placeholder art and animation (weapons, magazines, gear, player and enemy models; stand, crouch, prone, walk, run, crawl, lean, a ground clip for the injured) from free or generated assets; test levels with scripted states (FPS-F9, FPS-F10, plus a debug action per milestone: set a limb, set a survival meter, advance the clock).
- **Difficulty:** the prototype builds the Hard line of GDD §4.15 only; Easy, Medium and the FPS-F21 page come after the gate ([section 12.1](#121-difficulty-settings-gdd-415)).
- **Beside the milestones, not gate items:** FPS-F22 sim math, FPS-F17 menu polish (except #812), FPS-F20 ammo readout, FPS-F19 grid inventory, FPS-F23 loot pips and look-at panel, and the FPS-F14 cut line (#723 to #725).
- **Engine blockers are fast-tracked** (Justin, 2026-11-25): when a feature on the way to the gate meets an engine requirement, the Engine lane raises unblocking it in its own roadmap. This lane says so on the request and in a relay note.
- **At the gate:** playtest, promote `dev` to `main`, and take the split to the Engine project. The plan is to split at FPS-M5 completion; the Engine project agreed (2026-10-23): the last two FPS features before the split are FPS-M4.1 and FPS-M5, and the split is the later of FPS-M5 completion and the engine's own ENG-M3 gate ([roadmap](../roadmap.md#milestone-gates-that-span-lines)). Every engine item the prototype uses lands by FPS-M4, and level unload for FPS-M6 lands before the split.
- **Cut order if time presses:** grenades (FPS-M4.1), then attachments (FPS-M3.1), then the fifth archetype.
- **Critical path:** the engine wave for FPS-M2: ENG-F38 first, then #600 and ENG-F39 slices 1 to 3 in parallel, plus #544 and #492's crouch and clearance slices, pulled into ENG-M2.
- **Settled in the lane triage:** marker values, the look-at ray, console commands (a slot-0 command under ENG-F37), scope zoom and reticle, and tagged volumes need no engine request; they are line work or already exist.
