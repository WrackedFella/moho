# 0048 — Scatter is placed by the engine from rules the game supplies: cosmetic at run time, gameplay pieces baked into the level

**Status:** Accepted (Justin, 2026-12-21; ENG-F52 [#962](https://github.com/WrackedFella/moho/issues/962) and ENG-F53 [#963](https://github.com/WrackedFella/moho/issues/963)); extends [0012](0012-engine-crate-map-for-m2.md) and [0024](0024-models-are-gltf-data-placed-by-node.md); amends [0025](0025-world-meshes-are-placed-per-frame.md): scatter and baked pieces are retained, not placed per frame; extended by [0049](0049-painted-ground-is-weight-maps-in-the-level-read-one-way.md) (rules match painted grounds). Amended 2026-12-21 (Justin): changes to baked pieces in play are scoped to the loaded area. Amended 2026-12-26 (Justin): one piece is placed or kept out by hand with marker nodes in the level. Amended 2026-12-26 (Justin): cosmetic scatter keeps full density through a zoomed view. Amended 2027-01-02 (Justin): cosmetic pieces are left out where the level's solid geometry would cut them. Amended 2027-01-02 (Justin): cosmetic pieces cast shadows at every shadow quality but Off. Amended 2027-01-02 (Justin): a solid piece may have soft parts, and baked pieces cast shadows at every shadow quality but Off.

**Applies to:** `moho_level/src/scatter.rs`, `moho_level/src/scatter/**`, `moho_renderer/src/scatter.rs`, `moho_renderer/src/scatter/**`, `searchlight/content/scatter.toml`

## Context

ENG-F52 covers level surfaces in small repeated pieces for both games. Justin (2026-12-21): in the
FPS, most pieces must block or otherwise interact with the player, and scatter should be visible
at long range, through scopes and ideally anywhere in a bounded level. Strategy keeps cosmetic
scatter. A piece that changes what a player can do is sim state (ADR-0011), so the host, every
client, AI and replays must agree on it, across builds too (ADR-0040). Shipped games bake
gameplay foliage into the map. Games that draw only near grass and let it hide players show those
players wrongly at range (spike: `spike-long-range.md`). ADR-0012 makes a new seam an ADR-level change.
ADR-0025 rejects retained instances, which does not fit tens of thousands of static copies.

## Decision

1. **Seam 13, scatter rules** (`moho_level::ScatterRule`): content, one table per rule id in the
   game's `scatter.toml`, loaded through `moho_core::content`. A rule names a surface material, its
   pieces (model paths), copies per m² at the default detail, and an **interaction**:
   `none` (cosmetic), `solid` (blocks movement, shots and sight), `soft` (slows movement and blocks
   sight, but shots pass) or `loose` (a physical prop that falls, rests and is knocked about: cans,
   boxes, bricks). ENG-F52-03 adds weights, size range and slope limit as optional fields.
2. **One sampler, two uses.** `ScatterField` places a rule's pieces from surfaces, rules and a `u64`
   seed, per cell of a fixed ground grid, as a pure function of (seed, rule id, surface, triangle,
   cell). Same inputs, same pieces on a build.
3. **Cosmetic pieces are presentation.** `none` rules are placed at run time near the camera. They
   never reach the sim, the save or the replay hash, and they may fade.
4. **Gameplay pieces are baked level content.** `solid`, `soft` and `loose` rules are never placed at
   run time. A bake step runs the sampler once and writes the pieces into the level as placed
   instances. From then on they are level data like any mesh: the level hash pins them, the sim
   builds their colliders and navmesh from them, and a designer can move or delete one. Run-time
   placement skips non-`none` rules and warns when a level holds no bake for them.
   **Loose pieces become ENG-F48 loose objects.** At level load each baked `loose` piece is spawned,
   in bake order, as a `moho_physics` loose body (`LooseSpawn`: shape from the piece's collider, mass
   and surface from the rule). From then on it is ordinary sim state: a stable `LooseId`, in the
   replay hash and the save (`loose_records`), asleep until something wakes it. Scatter only says
   where it starts. It is drawn by per-frame placements (0025, interpolated as ENG-F48-04 does), not
   from retained sets, because it moves.
5. **What hides a player is drawn wherever the player can be seen.** `soft`, `solid` and `loose` pieces are
   drawn at every distance inside the level: near as meshes, far through detail levels and
   impostors (ENG-F53). They never fade out. Cosmetic pieces may fade, because they hide nobody.
6. **Detail is chosen by projected size, not distance.** One selection rule picks the near mesh, a
   detail level, an impostor or nothing from a piece's size on screen. A narrower field of view
   (scope, binoculars) then shows detail farther at about the same cost. Scatter and models share the rule.
7. **Retained sets** (amends 0025). Scatter cells and baked pieces are uploaded once and kept; each
   frame only chooses what to draw. Cosmetic cells near the camera are culled on the CPU per cell.
   The whole-level baked set is culled on the GPU (compute pass, indirect draws) when the device has
   indirect-count draws, otherwise on the CPU per cell block. Every other world mesh keeps 0025.
8. **Fade is dithered** in the opaque pass. Scatter casts no shadow and is not reflected
   (an exception to 0020) until a quality tier adds it.

## Consequences

- ENG-F5's "no engine API change" check includes seam 13 (`ScatterRule`, `ScatterField`, the bake
  format, `Scene::scatter_mut`).
- New rule fields are optional with defaults; renaming one changes every game's content.
- Changing the sampler moves cosmetic pieces only (allowed between builds, named in the PR). Baked
  pieces move only when a designer re-bakes, so replays and saves survive engine updates.
- The level file grows by about 32 bytes per baked piece. The map check (FPS-F16-03) can warn on a
  stale bake.
- Strategy's generated terrain cannot bake ahead, so it gets cosmetic scatter only. If Strategy asks,
  a sim-safe run-time path for gameplay rules can be added behind the same format.
- Knocking a loose piece is ENG-F48's: a shot or blast pushes a body through an impulse the sim
  applies in its tick, and a walker shoving it is ENG-F34 (#493). Damage, sounds and breakage stay
  game rules.
- Loose pieces cost sim time only while awake; a level's count is bounded by a sleeping-body
  budget measured on the i5-7500 (ENG-F48-06 #781 measures fifty).
- If the floor misses the budget, the answer is a cheaper far representation or GPU culling,
  not a lower default density.
- *Amended 2026-12-21:* changes to baked gameplay pieces in play (moved props, and any later marks
  on soft pieces) are sim state of the loaded area. A save taken in the area holds them
  ([0040](0040-a-loaded-save-plays-on-as-if-never-saved.md), unchanged). The engine never carries
  them across an unload, and loading an area starts from its bake. A line that wants them kept
  stores their records in its own root
  ([ENG-F52-10, #1476](https://github.com/WrackedFella/moho/issues/1476)).
- *Amended 2026-12-26:* decision 4's "a designer can move or delete one" is done with empty marker
  nodes in the level's glb, never by editing the bake file. A place marker (`moho_scatter`,
  `moho_piece` extras) adds one piece of a gameplay rule; a clear marker (`moho_scatter_clear`)
  keeps generated pieces out of its box. The bake reads both, so a re-bake keeps them and the level
  hash already pins them. Hand pieces follow the generated ones in the bake, in marker order
  ([ENG-F52-13, #1566](https://github.com/WrackedFella/moho/issues/1566)).
- *Amended 2026-12-26:* cosmetic scatter keeps full density through a zoomed view, so its cost grows
  with the zoom (about four times the pieces at 4x). Looks come first here; thinning or GPU culling is
  a later optimisation ([ENG-F52-02, #1458](https://github.com/WrackedFella/moho/issues/1458)).
- *Amended 2027-01-02:* a cosmetic piece is left out where solid level geometry lies above its ground
  and lower than the piece is tall. The level's geometry is then an input to decision 2's sampler for
  `none` rules. It only removes pieces and moves none, and the same level still gives the same pieces.
  Baked pieces ignore it: they change cover, so a designer clears them by hand
  ([#1566](https://github.com/WrackedFella/moho/issues/1566), [ENG-F52-18, #1932](https://github.com/WrackedFella/moho/issues/1932)).
- *Amended 2027-01-02:* cosmetic pieces cast sun and moon shadows at every shadow quality but Off, as far
  as they are drawn. A shadow sways and fades with its piece, and there is no separate setting. The cost
  grows with scatter detail and zoom. If that is too much, a shorter reach comes first, then a darkened
  ground. Scatter is still not reflected, so a mirror shows the ground with grass shadows and without the
  grass ([ENG-F52-16, #1766](https://github.com/WrackedFella/moho/issues/1766)).
- *Amended 2027-01-02:* a `solid` piece's model may also name soft shapes. They slow sight by the rule's
  cover strength and let bodies and shots through, so a tree is one piece with a trunk and a crown. It
  counts once against the piece budget. A model with soft shapes and no collision shape is refused
  ([ENG-F52-19, #1967](https://github.com/WrackedFella/moho/issues/1967)).
- *Amended 2027-01-02:* baked `solid` and `soft` pieces cast sun and moon shadows at every shadow quality
  but Off, out to the distance all shadows end. The shadow may use a simpler detail level than the piece
  drawn. There is no separate setting. Baked pieces are still not reflected
  ([ENG-F52-20, #1968](https://github.com/WrackedFella/moho/issues/1968)).
