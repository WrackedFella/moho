## wiki/searchlight/architecture.md
Section: module table, row `menu` (Game page sentence)

Game carries `Crosshair opacity`, 0 to 100 %, `Head bob` and `Load time per round` (`load_time_row`, 250 to 2000 ms in steps of 50)

## wiki/searchlight/architecture.md
Section: module table, row `debug_settings`

`DebugSettings`: the loaded `Prefs` and its path; reads and saves the game's `[debug]` values (`god_mode`, `simple`, `zoom`; an absent or invalid `zoom` reads as 10) and the `[game]` rows as `GameRows` (`game_rows`, `set_game_rows`: `fov` default 75, `crosshair_opacity` default 100, `head_bob` and `load_time` default 750 ms, also read and saved alone by `load_time`, `set_load_time`; an absent or unparsable value reads as its default, an out-of-range one is clamped, and an off-grid head bob snaps to the nearest step); `set_engine_settings` writes the applied `EngineSettings` rows into the prefs and saves, keeping every other value; `set_bindings` writes the game's `[bindings]` and saves, keeping the reserved `console` and `fullscreen` entries

## wiki/searchlight/architecture.md
Section: §10 looting, the sentence saying a round loads "each `load_ticks` ticks"; module table, row `tuning`

A round loads each `load_ticks` ticks, taken from the command's `load_ticks` (the player's load time) and from `config().load_ticks` (`tuning::LOAD_TICKS`, 45) only when the command carries zero; `LOAD_TICKS` is the fallback and equals the setting's 750 ms default.

## wiki/searchlight/architecture.md
Section: module table, after row `head_bob`

| `load_time` | `LoadTime`: the load time per round in whole milliseconds (250 to 2000, 750 by default, stored under `[game]` as `load_time`); `ticks(tick_hz)` rounds it to the nearest tick. `SearchlightGame` sends it on every command as the host level `SearchlightCommand::load_ticks`; zero (no setting loaded or applied) leaves the sim's `config().load_ticks` in force. The sim reads the command's value each tick, so a change applies to a load in progress from its next round |
