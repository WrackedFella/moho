# Architecture Decision Records

One file per decision that constrains future work: `NNNN-<slug>.md`, numbered
in order. Record the decision and its consequences, not the deliberation.
An accepted ADR's Decision is never reworded. How a later change is recorded
depends on what it does to the decision:

- **No change in meaning** (a typo, a broken link, a renamed path, the Status
  line): edit in place.
- **The decision stands and needs more said** (a clarification, an added
  consequence, an API detail it implies): a dated amendment in place. The Status
  line gains `Amended YYYY-MM-DD (approver): <what>` and the added text is marked
  with the same date; no Decision bullet is reworded (0033, 0042).
- **One rule of the decision changes** (it gains an exception or is replaced)
  and the rest stands: a new ADR that amends it. The old one's status gains
  `amended by NNNN` and the new one's says `amends NNNN` (0013 and 0036, 0028
  and 0037).
- **The decision is reversed or replaced as a whole:** a new ADR that supersedes
  it, and the old one's status becomes `Superseded by NNNN` (0014 and 0022).

An amendment is approved like a new ADR. A numbered ADR is never deleted or
renumbered.

Format: **Status** (Proposed | Accepted, with any amendment notes | Superseded by
NNNN), **Applies to**, **Context**, **Decision**, **Consequences**.

**Applies to** is one line of backticked path globs, comma-separated, naming the code the
decision governs, or `none`. A card whose Footprint overlaps them answers each Decision
rule, one top-level list item each (devflow's `spec-check`). Keep the globs narrow: a rule
a gate already enforces names only the files that enforce it. Correcting the line is not
an amendment.

ADRs written before ENG-F27 (2026-10-15) keep the crate names of their day. Read
`moho_game` as `flagstone_game`, `moho_ui` as `flagstone_ui`, `moho_voxel` as
`flagstone_voxel` and the "strategy line" as flagstone.

| ADR | Decision | Status |
|---|---|---|
| [0001](0001-render-api-boundary.md) | Renderer sees game types only through `moho_render_api` | Accepted |
| [0002](0002-voxel-and-materials-stay-in-core.md) | `voxel/` and `MaterialType` stay in `moho_core` | Superseded by 0010 |
| [0003](0003-core-owns-event-types.md) | `moho_core` owns all event types | Accepted; narrowed by 0010 |
| [0004](0004-entity-storage-without-a-general-ecs.md) | Entities live in typed, domain-owned stores; no ECS until a consumer needs one | Accepted |
| [0005](0005-crate-lines-and-dependency-direction.md) | Every crate belongs to one line; dependencies point game → engine, checked in `just check` | Accepted |
| [0006](0006-save-format-contract.md) | Saves use one versioned envelope around a `postcard`/`serde` payload | Accepted; extended by 0016 |
| [0007](0007-third-party-licence-policy.md) | Third-party licences stay compatible with closed-source commercial sale | Accepted; amended by 0034 |
| [0008](0008-keep-winit-for-windowing-and-input.md) | Keep winit; gamepads via `gilrs` when needed | Accepted |
| [0009](0009-simulation-time-is-one-fixed-tick.md) | Simulation time comes from one fixed tick; no separate clock | Accepted |
| [0010](0010-world-geometry-is-a-mesh-contract.md) | The engine sees world geometry as meshes; voxels belong to the strategy line | Accepted; amended by 0025 |
| [0011](0011-simulation-stays-network-ready.md) | The simulation advances only from per-tick commands over plain data, so replay and later netcode stay possible | Accepted; narrowed by 0018 |
| [0012](0012-engine-crate-map-for-m2.md) | Engine capabilities land as modules first; crate map and seam list for M1–M2 | Accepted; extended by 0048, 0049 and 0053 |
| [0013](0013-ui-reaches-the-renderer-as-paint-data.md) | UI reaches the renderer as plain paint data; the renderer owns UI drawing | Accepted; amended by 0036 |
| [0014](0014-characters-move-by-velocity.md) | Characters move by velocity; a movement step owns the rules and reports impacts, physics only resolves contact | Superseded by 0022 |
| [0015](0015-fps-rules-are-a-platform-free-crate.md) | FPS rules are a platform-free crate; every shot resolves through one path | Accepted; amended by 0033 and 0045 |
| [0016](0016-game-lines-own-their-save-kinds.md) | Game lines own their save kinds and versions; the envelope stays content-blind | Accepted |
| [0017](0017-ui-shell-and-debug-values-are-engine-seams.md) | The UI shell and debug values are engine seams | Accepted; amended by 0026; amended 2026-12-29 |
| [0018](0018-paused-commands-apply-at-the-tick-boundary.md) | While paused, a command applies at the next tick boundary without a tick; pause and speed are loop state | Accepted |
| [0019](0019-navigation-is-an-engine-seam.md) | Navigation over static levels is engine seam 11: a navmesh from world meshes, path queries answered by engine code | Accepted; extended by 0044; amended 2027-01-02 |
| [0020](0020-reflective-planes-are-an-engine-seam.md) | Reflective planes are engine seam 12: a game declares a rectangle and its kind under its own id; the engine draws it and the scene reflected in it, a fixed number per frame nearest first, one reflection level, detail a player setting | Accepted; extends 0010 and 0012; amended by 0048 and 0052; amended 2026-12-21 |
| [0021](0021-game-ai-lives-in-the-lines.md) | Game AI lives in the lines; the engine answers queries, and AI acts through player commands, sim-only perception and seeded randomness | Accepted |
| [0022](0022-character-changes-are-tick-input.md) | Every change to a character from outside the step is a queued effect, plain data applied in order at the start of its next step | Accepted; amended by 0051 |
| [0023](0023-pawn-kinds-share-components.md) | Pawn kinds are component sets driven by one controller; flagstone moves pawns into `hecs` with the second pawn kind | Accepted |
| [0024](0024-models-are-gltf-data-placed-by-node.md) | Models are glTF data the game places node by node: import in `moho_level`, immutable `Model`, game-owned mesh ids, cofactor normals | Accepted on merge of #651; amended by 0030; extended by 0048; amended 2026-12-21, 2026-12-27 and 2027-01-02 |
| [0025](0025-world-meshes-are-placed-per-frame.md) | World meshes are placed per frame: upload once, place at game-set transforms; placements last one frame | Accepted on merge of #648; amended by 0030 and 0048 |
| [0026](0026-menus-and-settings-controls-are-ui-shell-seams.md) | Menu screens and the engine's settings rows are part of UI shell seam 9; a game's player settings join seam 10 as a `[game]` prefs section | Accepted on merge of #695; amended by 0047 |
| [0027](0027-characters-slide-on-our-own-collide-and-slide.md) | Characters slide on moho_physics' own collide-and-slide over parry casts; grounding is our rule; rapier stays the rigid-body and query backend without its character controller | Accepted on merge of #700 |
| [0028](0028-terrain-is-material-plus-density.md) | Terrain is one material and one `u8` density per block, solid at 128; mesher, aiming and cut caps read one surface; water is a per-block fluid layer, never solid | Accepted; amended by 0037 |
| [0029](0029-overworld-is-stored-data-and-the-slice-a-pure-function.md) | The overworld is generated once and stored; a slice is a pure, platform-identical function of the world's one parameter set, the overworld and absolute coordinates | Accepted |
| [0030](0030-skinned-meshes-are-skinned-once-per-frame.md) | Skinned meshes are skinned once per frame by a compute pass into a vertex arena; every geometry pass draws the arena like an ordinary mesh | Accepted on merge of #701 |
| [0031](0031-effects-are-engine-presentation-state-placed-by-handle.md) | Effects are engine presentation state placed by handle: retained, frame-time, drawn unshadowed; the seam list gains `Effects` | Accepted; amends 0012 |
| [0032](0032-level-switch-is-a-pinned-command.md) | A level switch is a command carrying the level name and a SHA-256 content hash; a replay or peer whose file hashes differently refuses | Accepted; amended 2027-01-02 |
| [0033](0033-rounds-fly-as-stepped-segments.md) | A fired round is sim data stepped once a tick as a cast segment: flight maths in the rules without platform maths, first step on the next tick, after movement; round gravity and Simple are host levels; rounds in flight are saved (per 0040) | Accepted; amended 2026-11-24 |
| [0034](0034-authoring-tools-outside-the-build-may-be-copyleft.md) | Copyleft authoring tools (the Blender add-on) are allowed outside the shipped build; they share data with the game, never code | Accepted on merge of #824 |
| [0035](0035-map-components-are-defined-once-as-content.md) | Map components are defined once as content, read by the add-on and the game; exported as named marker nodes with extras; facing is glTF +Z (Blender -Y) | Accepted on merge of #824 |
| [0036](0036-crates-may-test-against-the-gpu-stack.md) | A crate in the `gpu-dev` layering row may reach wgpu, egui-wgpu and naga in dev-dependencies only (tests, examples); runtime GPU reach stays with `moho_renderer` | Accepted on merge of #843; amends 0013 |
| [0037](0037-structure-blocks-stay-out-of-the-terrain-surface.md) | Structure blocks stay out of the terrain surface: the terrain density field holds terrain blocks only, and every chunk meshes and caps by that one rule | Accepted; amends 0028 |
| [0038](0038-engine-apis-own-their-handle-types.md) | A public engine API names no third-party type: backend objects are reached through engine-defined opaque ids, backend stores are private, and cross-crate test access goes through engine-typed `test-support` helpers | Accepted on merge of #712 |
| [0039](0039-clip-playback-is-simulation-state.md) | Clip playback is simulation state advanced only by the tick; a pose is derived, never stored; humanoid rigs use the Unreal mannequin bone names | Accepted on merge of #655 |
| [0040](0040-a-loaded-save-plays-on-as-if-never-saved.md) | A loaded save plays on as if never saved: one state root per line, engine state as engine records, derived state rebuilt, saves at a tick boundary; dynamic bodies resume from saved pose and velocity without a bit-exact promise | Accepted; extends 0011 and 0016 |
| [0041](0041-player-stats-resolve-through-one-modifier-layer.md) | Player stats resolve through one modifier layer in the rules crate: a closed stat set, add then scale (multiplied) then lowest cap then floor; contributions recomputed each tick and never saved; "cannot" is a cap | Accepted |
| [0042](0042-shipped-assets-resolve-per-file-through-named-folders.md) | Shipped assets resolve per file through layered folders the game names (placeholders, launch folder, mods later); placeholders are a folder, not embedded; the engine type never finds folders itself; one engine locator (`Install::locate`) finds the install from paths it is given | Accepted; amended (rule 6); amends 0012 |
| [0043](0043-simulation-transcendentals-come-from-one-libm-source.md) | Simulation transcendentals come from one libm source: sim code calls `moho_core::sim_math`, glam on `libm`, `just check` enforces the files in `scripts/sim-math.txt`, each lane migrates its own sites | Accepted on merge of #1000 |
| [0044](0044-routes-shaped-by-a-game-rule-run-over-grid-cells.md) | Seam 11 answers routes shaped by a game's area rule: the navmesh cut on a world grid the game sizes, each cell judged costly or not walkable, never entered when ruled out, no path instead of a partial route; the engine never sees threats | Accepted on merge of #1091; extends 0019 |
| [0045](0045-fps-rules-take-transcendentals-from-sim-math.md) | The FPS rules crate may depend on `moho_core` (no other engine crate) and takes its transcendentals from `moho_core::sim_math`; `searchlight` stays the only FPS crate that adapts engine results | Accepted on merge of the #1024 PR; amends 0015 |
| [0046](0046-a-characters-view-is-read-from-its-posed-body.md) | A character's eye is a function of its tick pose, the sim's eye has no per-player view setting, view rotation comes from the view angles, other views move no sim fact, games choose what each view draws, and the renderer builds the projection | Accepted on merge of its PR; amended by 0050 and 0052 |
| [0047](0047-a-screen-over-a-running-game-passes-on-the-inputs-it-does-not-use.md) | A screen its game marks passes on the inputs it does not use: it keeps its own keys, every mouse button, the wheel and every key its bar, prompts or header tabs bind; everything else is routed `Game`; a release goes where its press went; the mode is screen data, default take-all | Accepted; amends 0026; amended 2026-12-27, 2027-01-01 |
| [0048](0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md) | Scatter is seam 13: rules are content with an interaction; cosmetic pieces are placed at run time and may fade; solid, soft and loose pieces are baked into the level (loose ones spawn as loose objects); what hides a player is drawn wherever the player can be seen; detail is chosen by projected size and zoom; retained sets | Accepted; amends 0020 and 0025; extends 0012 and 0024; extended by 0049 |
| [0049](0049-painted-ground-is-weight-maps-in-the-level-read-one-way.md) | Painted ground is weight maps in the level's glTF material (`moho_grounds`, second UV set, up to 8 grounds), read by one rule for drawing, growth and ground at a point; the first ground takes what the strokes leave; broken paint refuses the level, lost paint is reported; ground looks are seam 14 and also cover unpainted level surfaces that stay still | Accepted; extends 0012 and 0048 |
| [0050](0050-in-first-person-the-eye-leads-and-the-drawn-body-follows.md) | A game may set a character's eye from simulation state instead of its posed body, one eye for the view and the shots; the body drawn for its own player's first-person view is fitted to that eye, a body drawn for any other view stays on its capsule, and a held item hangs from the eye in first person and from the body in every other view | Accepted; amends 0046 |
| [0051](0051-a-game-carries-a-character-one-tick-at-a-time.md) | A game carries a character through a move (ladder, vault, climb) by putting the tick's velocity in its command: the move and its rules are the game's simulation state, the step still moves the body with collision on, and no spot is reserved | Accepted; amends 0022 |
| [0052](0052-a-placed-mesh-can-be-left-out-of-one-view.md) | A game may leave a placed mesh out of one view: that view does not draw it, its mirrors, water and shadows and every other view do; chosen per placement per frame, never on a mesh, model or character; other players always see the head; presentation only; a view added later draws everything not left out of it by name | Accepted; amends 0020 and 0046 |
| [0053](0053-a-game-moves-solids-and-they-stop-at-bodies.md) | A game moves solids (doors, gates, hatches) by giving each one its next pose every tick; the motion is the game's state and the engine knows no hinges. One pose for rays, characters and the room query; a mover stops short of a character or a heavy loose object and says which, pushes light ones, and lets one named character through | Accepted; extends 0012 |
