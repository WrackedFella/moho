# Scatter bake

**Source:** `moho_level/src/scatter/bake.rs`, `moho_level/src/bin/bake_scatter.rs`,
`moho_level/src/scatter/hand.rs`, `moho_level/src/hash.rs`, the `bake-scatter` recipe in the `justfile`.
**Decisions:** [ADR-0048](../../_todo/adr/0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md).

Gameplay scatter (the `solid`, `soft` and `loose` rules of `scatter.toml`) is placed once, ahead of
time, and stored beside its level. Cosmetic rules are not baked; they are placed at run time. The
code is `moho_level/src/scatter/bake.rs`; the decision is ADR-0048.

## 1 What a bake is

`<level>.scatter.bake` sits next to `<level>.glb`, in postcard. It holds the format version, a stamp
(a SHA-256 of the baked rules, and the level's `geometry_hash`), the seed, the baked rules in id
order and the baked pieces by cell, rule, piece. `moho_level::load` reads it into `Level::scatter`;
a bake that is unreadable, of an unknown version or malformed is a `LevelErrorKind::ScatterBake`.

`level_hash` covers the glTF file, its URI buffers and then the bake's bytes, so a replay pinned to
a level pins its gameplay pieces too. `geometry_hash` is the same hash without the bake; the stamp
holds it so a stale bake (changed geometry, or a changed rule) is detectable.

## 1.1 Hand markers

Marker nodes in the level adjust the bake (`moho_level/src/scatter/hand.rs`, `HandMarkers`;
`ScatterBake::bake` applies them). Markers without these extras are ignored.

| Marker | Extras | Effect |
|---|---|---|
| Place | `moho_scatter` = rule id; optional `moho_piece` = piece index (default 0) | Adds one piece at the node's position, with its yaw about Y and its largest scale axis |
| Clear | `moho_scatter_clear` = `true` | The unit box, placed by the node's whole transform (a stretched parent slants it), keeps generated pieces out; its faces count as inside |

A piece always stands upright: tipping a marker never tips the piece, and its heading is the
marker's once stood upright by the shortest turn (the twist about +Y; a marker within about 0.1° of
upside down gets heading 0). A rock on its side needs its own piece model.

Hand pieces follow the generated ones in the bake, in marker order, and a clear never removes one.
Only `solid`, `soft` and `loose` rules can be placed. A marker is refused, naming it, when it has
both extras, names an unknown or cosmetic rule, has a `moho_piece` that is not a whole number up to
65 535 or is past the rule's pieces, has a non-finite or non-positive scale (or a non-finite
position or rotation), is a clear box its parents flatten, lies outside ±8 192 m on X or Z, or has a
`moho_scatter_clear` other than `true`. The markers are checked even when `scatter.toml` has no gameplay rule left.

## 1.2 Solid collision

Baked `solid` pieces block movement, shots, sight and the navmesh (`moho_level/src/scatter/solids.rs`).
`piece_collision` gives one piece model's shape in model space: the meshes under a node named
`collider` or ending in `_collider`, else the 12-triangle outward-facing box of the model's bounds. A
model with no vertices gives an empty shape.
Collision nodes under several `_lodN` nodes all count and merge, so give a model one set of them.

`solid_cells` merges the shapes of a cell's solid pieces, each scaled, turned about +Y and moved as
its placement says, into one `WorldMesh` per cell, in ascending cell order. `soft` and `loose` pieces
add none. The game resolves and loads the piece models, so an unresolvable model is its error
(`searchlight::arena::baked_solids`, `ArenaError::BakedPiece`). The arena feeds the cell meshes to the
navmesh build and registers them with the physics world as world geometry, each under
`baked_mesh_id(index)`.

Loading a level refuses a bake with a piece whose rule or model index is out of range, naming the
piece, so a damaged file cannot lose a rock unnoticed.

## 2 Bake program

The `bake_scatter` program writes the bake. This is **CLI contract v1**; the Blender add-on lane and
any other tool that calls it depend on exactly this.

**Invocation**

```
bake_scatter <level.glb> <content-root> [--seed <u64>]
bake_scatter --help | --version
```

Build and run it from the repository root:

```
just bake-scatter <level> [content root] [--seed N]
```

The content root defaults to `searchlight/content`, but `--seed` needs it given first. The recipe
runs `cargo run --release --quiet -p moho_level --bin bake_scatter -- <args>`. The seed defaults
to `0` and is stored in the bake, so the same inputs and seed write the same file.

**Inputs.** The program reads the level and `<content-root>/scatter.toml` and bakes the `solid`,
`soft` and `loose` rules over the level's surfaces. A level can hold at most 65 536 gameplay rules. A rule id is non-empty and holds no whitespace or control character; the
program exits 1 on any other id.

**Exit codes**

| Code | Meaning |
|---|---|
| `0` | Baked, or an existing bake removed, or nothing to do; also `--help` and `--version` |
| `1` | A bake error: unreadable level or rules file, malformed rules, more than 65 536 gameplay rules, a refused hand marker (section 1.1), a write failure |
| `2` | A usage error: a missing or unknown argument, a bad seed |

**stderr.** On failure it holds exactly one line, newline-terminated and nothing else:
`bake_scatter: <path>: <reason>`. Line breaks in the path or the reason are replaced with spaces.
Stdout is empty on failure.

**stdout.** On success, one line `rule <id> <count>` per baked rule in id order, then
`total <count>`. When no gameplay rule is left in `scatter.toml`, an existing bake is deleted and
stdout is `removed <file>`; with no bake to delete it is `total 0`. A missing `scatter.toml` is an
error (exit 1) and deletes nothing.

**`--help` and `--version`.** `--help` documents the invocation and this contract and exits 0.
`--version` prints `bake_scatter contract 1` and exits 0.

**Bump rule.** Any change to the invocation, exit codes, the stderr line, the stdout lines or the
`--version` string bumps the contract number (`CONTRACT` in `bake.rs`, the `--help` text and this
page together). The bake file's own `version` is separate: it changes when the postcard layout does.
