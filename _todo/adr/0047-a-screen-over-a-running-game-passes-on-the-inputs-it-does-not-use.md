# 0047 — A screen over a running game passes on the inputs it does not use

**Status:** Accepted (Justin, 2026-12-21); built by ENG-F18-37 [#1291](https://github.com/WrackedFella/moho/issues/1291); amends [0026](0026-menus-and-settings-controls-are-ui-shell-seams.md): a screen takes every key and button unless its game marks it to pass on what it does not use. Amended 2026-12-27 (Justin): the keys of a screen's prompts and header tabs count with its key bar's. Amended 2027-01-01 (Justin): Space is no longer one of a screen's own keys

**Applies to:** `moho_ui_shell/src/menu.rs`, `moho_ui_shell/src/menu/**`, `moho_ui_shell/src/key_bar.rs`, `searchlight/src/game/inventory_screens.rs`

## Context

[ADR-0026](0026-menus-and-settings-controls-are-ui-shell-seams.md) made menu screens part of
seam 9 and ruled: "While a screen is open the shell takes every key and button, as an open
console does." Engine request [#1286](https://github.com/WrackedFella/moho/issues/1286) asks
for play to carry on under a screen (FPS-F19-13: walk with the inventory open). The screen's
keys win over the same key's gameplay action; a pause or main menu still takes everything.
Only the shell knows which inputs a screen uses, so a game cannot split the input itself
without copying the shell's matching, and ADR-0012 makes changing a seam an ADR-level change.
[#1277](https://github.com/WrackedFella/moho/issues/1277) (ENG-F26-05) already lets a game give
one key a different action in each game state, so the game has a place to send what it is
passed.

## Decision

- A screen carries an **input mode** that its game sets as data: it takes every input (the
  default, ADR-0026's rule) or passes on the inputs it does not use. The shell never changes
  the mode. The mode belongs to the screen, so a screen pushed over it applies its own mode,
  and popping back restores the one below.
- A passing screen's inputs are fixed by its data, never by focus or by what is greyed now, so
  a key's destination never changes under the player's hands. They are the screen's own keys
  (the arrows, Enter, Escape, Space), every mouse button, the wheel, every input its key bar
  binds (shown, hidden or greyed, whatever the trigger), and a modifier only when a bar chord
  needs it. Every other key and button goes to the game.
- **A release goes where its press went.** The shell remembers which held inputs went to the
  game, so a key held as a passing screen opens is released to the game.
- What sits above a screen is unchanged: the console key and an open console come first, and a
  screen that is capturing a binding takes every input.
- A passed input is routed `Routing::Game`, which already means "the game gets it". There is
  no new routing value.
- The engine reports and the game acts. What a passed input does, and whether the game counts
  as "running", is the game's, through its action map and states. The shell knows only the
  screen's mode.
- Further modes join seam 9 as additions to the mode type when a game card needs them, without
  a new ADR: the mode on menu screens, gamepad input, and a screen that gives part of its own
  set (a mouse button, say) back to play. The rules above hold for each.

## Consequences

- ADR-0026's status gains "amended by 0047". Its other rulings stand: menus as data, the shell's
  stack and focus, the closed item kinds, the settings rows and staging, the `[game]` section.
- With a screen open, a game can now get `Routing::Game` for a key or button, but only on a
  screen it marked. No game changes behaviour until it marks one. A game that marks a screen
  handles passed inputs in that state itself (searchlight drops `Game` input outside play
  today).
- A key a passing screen uses never reaches play while that screen is open, even when its
  entry is greyed: a greyed "Loot all" on R does not reload. A game that wants R to reload
  there binds no bar entry to R.
- *Amended 2026-12-27:* "every input its key bar binds" covers every binding in the screen's data,
  wherever the screen shows it: its key bar's, its prompts' ([#1545](https://github.com/WrackedFella/moho/issues/1545))
  and its headers' tab keys ([#1547](https://github.com/WrackedFella/moho/issues/1547)). The rules
  above hold for each: shown, hidden or greyed, in focus or not, whatever the trigger, and a
  modifier only when a chord needs it. A binding for a part the screen does not have is not
  counted. A game gives a key back to play by taking its binding out of the data. Bindings that
  later cards add to a screen follow this rule without another amendment.
- *Amended 2027-01-01:* Space is no longer one of the screen's own keys; those are the arrows,
  Enter and Escape. The game opens an item's action list itself, from any key it binds
  ([#1790](https://github.com/WrackedFella/moho/issues/1790)). Space then follows the rule for
  every other key: the screen's if its data binds it, else the game's.
- A key that closes the screen arrives as `Game` unless the bar binds it. A game binds it to a
  hidden bar entry ([#1275](https://github.com/WrackedFella/moho/issues/1275)) or handles it
  where it handles passed input.
- Routing is host-side presentation. Passed inputs become commands through the game's action
  map like any play input ([ADR-0011](0011-simulation-stays-network-ready.md)), so the
  simulation, saves and replays do not change.
- ENG-F5's "no engine API change" check covers the mode type.
- Strategy is unaffected until it marks a screen.
- First built by ENG-F18-37 ([#1291](https://github.com/WrackedFella/moho/issues/1291)) on lists
  screens. The routing table in `wiki/architecture/console.md` and the menu line in
  `wiki/searchlight/architecture.md` change with it.
