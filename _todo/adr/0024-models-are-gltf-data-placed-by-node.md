# 0024 — Models are glTF data the game places node by node

**Status:** Accepted on merge of #651; amended by #654; extended by [0048](0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md) (detail levels and impostors). Amended 2026-12-21 (Justin): detail-level node names, impostor files and the collision node of a piece model. Amended 2026-12-27 (Justin): default switch sizes and which detail-level nodes are refused. Amended 2027-01-02 (Justin): the soft shapes of a piece model

**Applies to:** `moho_level/src/model.rs`, `moho_level/src/rig.rs`, `moho_level/src/socket.rs`, `moho_level/src/buffers.rs`

## Context

ENG-F39 ([#635](https://github.com/WrackedFella/moho/issues/635)) brings models, sockets and
skeletal animation. [ADR-0010](0010-world-geometry-is-a-mesh-contract.md) keeps the engine
agnostic of where geometry comes from; [ADR-0025](0025-world-meshes-are-placed-per-frame.md)
places world meshes per frame at final transforms the game composes.

## Decision

1. Model import lives in `moho_level` with level import: one glTF reader, one buffer rule set,
   one `LevelError` naming the file.
2. A `Model` is immutable plain data: meshes in node space, a node tree with names, local and
   rest transforms, and materials. It holds no GPU handles and no per-instance state.
3. The game owns mesh ids and material indices: it uploads each model mesh once as movable and
   places them each frame from `Model::placements`. The engine keeps no model instances.
4. Posing is an input to placement, never a mutation of the model: sockets (#653) and skins and
   clips (#654) produce transforms from the same `Model`, so a pose the sim computes (#655) is
   plain data.
5. Normals transform by the cofactor of the model matrix, so any affine placement lights
   correctly.
6. Committed models are CC0 or made for the repo, with source and licence recorded
   ([ADR-0007](0007-third-party-licence-policy.md)); other art is for local checks only.

## Consequences

- Each game repeats the upload-and-place glue until a third copy argues for a helper.
- A glTF mesh shared by several nodes is converted once per node.
- `ModelMaterial` reserves a `MaterialKey` variant.
- A mirrored root transform draws inside-out (back-face culling), so games place with
  positive-determinant roots.
- *Amended 2026-12-21:* a model's detail levels are sibling nodes `<base>_lod0` to `_lod7` under
  one parent, with no gaps and at most one group per model. Meshes outside the group belong to
  every level. Optional extras `moho_switch` set a level's switch size. A malformed group is a load
  error. `placements` yields level 0, and `placements_at` yields a chosen level
  ([ENG-F53-01, #1467](https://github.com/WrackedFella/moho/issues/1467); selection per
  [0048](0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md) decision 6).
- *Amended 2026-12-27:* switch sizes strictly decrease from level 1 on. A level without
  `moho_switch` takes the engine's default for that level, or 0.4 times the finer level's switch
  when that default would not be below it. A size the file sets is never adjusted: one not below
  the finer level's switch is a load error. Level 0 has no switch, so any `moho_switch` on it is a
  load error. So is a sibling of the levels whose name starts with `<base>_lod` in any letter case
  but is not `<base>_lod0` to `<base>_lod7`, unless the name ends in `_collider`
  ([ENG-F53-01, #1467](https://github.com/WrackedFella/moho/issues/1467)).
- *Amended 2026-12-21:* a model's octahedral impostor is three files beside `<stem>.glb`:
  `<stem>.impostor.toml` (version, layout, views, cell, bounds), `<stem>.impostor.png` (albedo,
  coverage) and `<stem>.impostor_nd.png` (normal, depth, coverage). It is baked on the CPU by
  `just bake-impostor`, and an unknown version is refused
  ([ENG-F53-02, #1468](https://github.com/WrackedFella/moho/issues/1468)).
- *Amended 2026-12-21:* a piece model's collision shape is the meshes under a node named
  `collider` (or `<anything>_collider`), else the box of level 0's bounds. Baked solid, soft and
  loose pieces use it ([#1472](https://github.com/WrackedFella/moho/issues/1472),
  [#1475](https://github.com/WrackedFella/moho/issues/1475),
  [#1476](https://github.com/WrackedFella/moho/issues/1476)). The asset repo's CONVENTIONS.md
  follows these three.
- *Amended 2027-01-02:* a piece model names a soft shape, such as part of a tree's crown, with a node
  called `soft_collider` or ending in `_soft_collider`. Each such node is one shape, the convex hull
  of the meshes at or under it, and it is never drawn. Solid and soft pieces use them, and they are
  not part of the collision shape above
  ([ENG-F52-19, #1967](https://github.com/WrackedFella/moho/issues/1967)). The asset repo's
  CONVENTIONS.md follows.
