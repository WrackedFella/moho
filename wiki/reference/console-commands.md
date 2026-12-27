# Console commands

**Source:** `flagstone_ui/src/console_commands.rs` (strategy), `moho_ui_shell/src/console/registry.rs` (engine).
The in-game `help` command is the authority; this page mirrors it.
Open the console with `` ` `` (rebindable: the `console` entry of `[bindings]`). Flow: [console](../architecture/console.md).

Commands are case-insensitive on the first token; arguments are whitespace-separated.

| Command | Args | Effect |
|---|---|---|
| `help` | | List commands |
| `clear` | | Clear console output |
| `quit` | | Auto-save and exit |
| `noclip` | | Toggle noclip |
| `sun` | `<yaw> <pitch>` | Sun direction in degrees |
| `time` | `<0-24>` | Time of day in hours: 0 midnight, 6 dawn, 12 noon, 18 dusk |
| `r_debug_view` | `<mode>` | 0 None, 1 Normals, 2 Bias, 3 Shadows, 4 LightLevel, 5 PointLights, 6 SkyAmbient, 7 SkyReflection, 8 Cascades; other values are rejected with a message |
| `r_shadow_quality` | `<0-4>` | Off, Low, Med, High, Ultra |
| `r_ssao_quality` | `<0-4>` | Off, Low, Med, High, Ultra |
| `r_bloom` | `<0-2>` | Off, Low, High; saved to `[graphics] bloom` in flagstone, session-only in searchlight; other values are rejected |
| `r_reflections` | `<0-2>` | Screen-space reflections: Off, Low (half resolution), High (full); saved to `[graphics] reflections` in flagstone, session-only in searchlight; other values are rejected |
| `r_mirror_quality` | `<0-2>` | Mirror detail: Off, Half, Full; saved to `[graphics] mirror_quality` in flagstone, session-only in searchlight; other values are rejected |
| `r_auto_exposure` | `<0-1>` | Auto-exposure off or on; saved to `[graphics] auto_exposure` in flagstone, session-only in searchlight; other values are rejected |
| `r_tonemap` | `<0\|1>` | Tone-map curve off or on for this session (not saved); other values are rejected |
| `spawn` | `<type> [args]` | `crystal`, `light` (args `r g b`), `cube`, `sphere`; placed by raycast from the camera |
| `audio_cue` | `<path> <x> <y> <z> [volume]` | Play a sound at a world position in metres (volume defaults to 1.0); non-finite numbers are rejected |
| `marker` | `<id> <x> <y> <z> [size] [fill\|outline]` | Box from the corner `x y z` to `+size` (default 1) on each axis, in metres, drawn translucent (`fill`, default) or as edges only (`outline`); the same id replaces the marker; id is a non-negative integer, size must be finite and above zero |
| `marker_clear` | `[id]` | Remove one marker, or all |
| `r_view_height` | `<metres\|off>` | Draw nothing in the world above a world-y height (markers and shadows included); `off` clears; non-finite numbers are rejected |

Out-of-range quality values are rejected with a message. Unknown commands print a hint.

```text
> time 6              # dawn
> sun 45 60
> r_shadow_quality 4
> spawn light 1 0.5 0
> marker 1 10 4 -3 2    # 2 m box
> marker 2 10 4 -3 2 outline
> marker_clear 1
> audio_cue searchlight/assets/rifle_shot.wav 1 0 -5 0.8
```

## Engine console (`moho_ui_shell`)

**Source:** `moho_ui_shell/src/console/registry.rs`, `moho_ui_shell/src/apply.rs`. Shared by both games; strategy's commands above are registered on it.

| Command | Args | Effect |
|---|---|---|
| `help`, `clear`, `quit` | | As above |
| `r_debug_view` | `<0-7>` | Debug view, same modes as above; overrides the game's lighting value in every later lighting update (`Renderer::set_debug_view`) |
| `r_shadow_quality` | `<0-4>` | As above |
| `r_ssao_quality` | `<0-4>` | As above |
| `r_bloom` | `<0-2>` | As above |
| `r_reflections` | `<0-2>` | As above |
| `r_mirror_quality` | `<0-2>` | As above |
| `r_auto_exposure` | `<0-1>` | As above |
| `r_tonemap` | `<0\|1>` | As above |
| `audio_cue` | `<path> <x> <y> <z> [volume]` | Play a sound at a world position in metres (volume defaults to 1.0); non-finite numbers are rejected |

## Searchlight console (`searchlight`)

**Source:** `searchlight/src/console_commands.rs`. Adds to the engine commands above.

| Command | Args | Effect |
|---|---|---|
| `tgm` | `[0\|1]` | God mode: no argument toggles, `1` on, `0` off. Enemy hits stop damaging the player. Stored as `god_mode` under `[debug]` in the game's prefs file, so it persists across runs |
| `fullscreen` | none | Flips between windowed and borderless fullscreen and prints the new mode. Saved like the F11 and Alt+Enter flips |
| `grade` | `<rookie\|novice\|experienced\|veteran\|professional\|off>` | Forces the grade of enemies spawned from then on; `off` clears the force. Not saved; applies to later waves and restarts, not to enemies already alive |
| `head_bob` | `[percent]` | Head bob, 0 to 100 in steps of 5. No argument prints the current value. Stored as `head_bob` under `[game]` in the prefs file, the value the Settings slider edits |
| `zoom` | `<factor>` | Magnification while Aim is held, 1 to 12 (default 10). Stored as `zoom` under `[debug]` in the prefs file, so it persists across runs |
| `hitvolumes` | none | Shows or hides wireframe outlines of every character's hit volumes: the player's (green), each living enemy's (red) and each dummy's (yellow), where the sim has them, leaned volumes included. Not saved; off at every launch |
| `weaponpanel` | none | Test tool: shows or hides a panel at the right edge, centred on the screen's height, with the held weapon's live state, one row each for weapon and slot, reload stage, progress bar, the three reload stages (a stage done or not needed is white, one still owed is grey; at rest a weapon with a magazine in and a round chambered owes nothing, otherwise the stage line reads "idle, next: <stage>" and the stages the next reload still runs are grey), magazine, rounds, chamber and next round. An empty hand shows nothing. Shown only while playing; not saved; off at every launch |
| `observer` | none | Test tool: toggles a camera that orbits 3 m behind the player's own body (never nearer than 0.5 m, 0.2 m off a wall) and draws the full body with its head instead of the first-person body. Mouse look, movement, shots and the sim are unchanged. Against a wall closer than 0.5 m that frame draws in first person. Not in menus, not saved; off at every launch |
| `r_scatter` | `<0\|1>` | Test tool: draws the level's scatter pieces (`1`, the default) or none (`0`), for timing a frame with and without. Not saved; on at every launch |
