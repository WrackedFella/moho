# 0017 — The UI shell and debug values are engine seams

**Status:** Accepted (2026-10-16; extends [0012](0012-engine-crate-map-for-m2.md)). Amended 2026-12-29 (Justin): toasts, messages a game sends and the shell keeps and times, are part of seam 9

**Applies to:** `moho_ui_shell/src/console/**`, `moho_ui_shell/src/host.rs`, `moho_ui_shell/src/layers.rs`, `moho_core/src/prefs/**`

## Context

[ADR-0012](0012-engine-crate-map-for-m2.md) lists the engine's public seams and makes adding
one an ADR-level change. ENG-F18 adds two that games build on: the console
([#403](https://github.com/WrackedFella/moho/issues/403), #404) with screen text (#407), and a
game's debug values in prefs (#405). [ADR-0013](0013-ui-reaches-the-renderer-as-paint-data.md)
says no engine crate depends on egui; ADR-0012 puts egui integration in `moho_ui_shell`.

## Decision

- Seam 9, **the UI shell** (`moho_ui_shell`): console command registration, engine commands
  returned as values, the console binding, UI layers, screen text. Games register commands as
  data plus a pure parse function; names are unique across engine and game,
  case-insensitively, and a taken name is refused. Game commands reach the game as its own
  values and enter the simulation only through its tick command
  ([ADR-0011](0011-simulation-stays-network-ready.md)).
- Seam 10, **debug values** (`moho_core::prefs`): a game stores named string values for its
  hidden debug commands, which the engine saves and returns unread in that game's own prefs
  file. Console commands are hidden: never shown in a Settings screen.
- `console` is a reserved name in every game's `[bindings]` section.
- `moho_ui_shell` is the engine's UI crate in ADR-0013's sense; no other engine crate depends
  on egui.

## Consequences

- ENG-F5's "no engine API change" check includes seams 9 and 10.
- Strategy (#406) moves onto seam 9; its own console code is deleted there.
- The renderer still takes one UI source; several sources compose through `UiLayers`.
- An egui upgrade touches `moho_ui_shell` and `flagstone_ui`.
- *Amended 2026-12-29:* seam 9 includes **toasts** ([#1714](https://github.com/WrackedFella/moho/issues/1714)). Unlike
  screen text, which a game sets every frame, a toast is sent once and the shell keeps it: it stacks,
  times, fades and removes it. Toasts are presentation state, never saved and never read by the
  simulation, and they run on the frame time the game passes in, as effects do
  ([ADR-0031](0031-effects-are-engine-presentation-state-placed-by-handle.md)).
- *Amended 2026-12-29:* the game decides what earns a toast, when toasts wait and when they are
  cleared. The shell never works these out from an open screen or a paused game, because only
  the game knows what its screens and events mean.
- *Amended 2026-12-29:* a toast draws above every screen and below the console, and never takes
  input. Anything else a game draws itself stays under an open screen. Later additions to toasts
  (an icon, a kind, a time per message) follow these rules without another amendment.
