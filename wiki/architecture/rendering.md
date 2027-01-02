# Rendering

**Source:** `moho_render_api/src/` (`world_geometry.rs`, `texture.rs`, `reflective_plane.rs`, `surface_look.rs`), `moho_renderer/src/` (`scene.rs`, `surface_looks.rs`, `sky.rs`,
`world_meshes.rs`, `effects.rs`, `detail.rs`, `reflective_planes.rs`, `planar/`, `render_ops/planar_pass_ops.rs`, `skinning.rs`, `textures.rs`, `markers.rs`, `renderer.rs`, `render_ops/`, `shadow.rs`, `shadow/`, `ssao.rs`, `tone_map.rs`, `exposure.rs`, `exposure_pass.rs`, `ui_pass/`), `moho_render_api/src/ui_paint.rs`, `moho_render_api/src/marker.rs`, `flagstone/src/app/world_geometry.rs`, `flagstone/src/app/cut_caps.rs`, `flagstone/src/app/view_level.rs`, `flagstone_voxel/src/mesh/cap.rs`,
`shaders/`, `moho_level/src/`.
**Decisions:** [ADR-0001](../../_todo/adr/0001-render-api-boundary.md),
[ADR-0013](../../_todo/adr/0013-ui-reaches-the-renderer-as-paint-data.md),
[ADR-0030](../../_todo/adr/0030-skinned-meshes-are-skinned-once-per-frame.md),
[ADR-0031](../../_todo/adr/0031-effects-are-engine-presentation-state-placed-by-handle.md),
[ADR-0032](../../_todo/adr/0032-level-switch-is-a-pinned-command.md),
[ADR-0020](../../_todo/adr/0020-reflective-planes-are-an-engine-seam.md).

## 1 Boundary

The renderer never names a game type. Game types implement `Renderable` and
`RenderMaterial` from `moho_render_api`, and the renderer only sees `InstanceGpu` and
`MaterialGpu`.

```mermaid
flowchart LR
    subgraph game["flagstone_game (flagstone line)"]
        sph["Sphere, Cube"]
    end
    subgraph api["moho_render_api (engine)"]
        R["trait Renderable<br/>to_instance_with_material"]
        M["trait RenderMaterial<br/>to_gpu, dedup_key"]
        IG["InstanceGpu (80 B)"]
        MG["MaterialGpu (32 B)"]
    end
    subgraph rend["moho_renderer (engine)"]
        Sc["Scene::render&lt;S, C&gt;"]
        MT["MaterialTable<br/>dedup by bit pattern"]
        BE["dyn RendererBackend"]
    end
    sph -. implements .-> R & M
    R --> IG
    M --> MG
    Sc --> MT --> MG
    Sc --> BE
    IG --> BE
```

`Scene::render` is generic over the actor types, so `moho_renderer` compiles without
`flagstone_game`.

## 2 World geometry

World geometry reaches the renderer as meshes ([ADR-0010](../../_todo/adr/0010-world-geometry-is-a-mesh-contract.md)),
not as voxel types. `moho_render_api::WorldMesh` is an owned indexed mesh with one
`Vec` per vertex channel (position, normal, ao, light rgb, sky exposure, surface);
`WorldMesh::new` refuses mismatched channel lengths, out-of-range indices and partial
triangles (`WorldMeshError`). A `WorldMeshId` is the game-chosen stable key. An optional
per-vertex `materials` channel (`with_materials`, one material-table index per vertex,
one material per triangle) lets a single mesh draw in several materials; without it
every vertex takes the `upsert` material. An optional `uvs` channel (`with_uvs`, one `[u, v]` per
vertex) carries base-colour texture coordinates (2.5). The renderer uploads the channel as `Vertex::material`,
and `shaders/vertex.wgsl` uses it unless it is `u32::MAX`, which defers to the instance's
material ([GPU ABI](../reference/gpu-abi.md)).

`moho_renderer::WorldMeshes` (reached via `Scene::world_meshes_mut`) queues
`upsert(id, mesh, material_idx)` and `remove(id)`. `Scene::render` calls `flush`
first: replaced or removed meshes are unregistered from the backend, new ones are
registered, and an empty mesh counts as a remove. A static mesh draws once at the
identity, one draw per mesh in id order.

A mesh that moves is uploaded once with `upsert_movable(id, mesh)` and drawn only where
the game places it ([ADR-0025](../../_todo/adr/0025-world-meshes-are-placed-per-frame.md)).
`place(id, Affine3A, material)` adds one copy for the current frame, any number per id and
on static meshes too; the mesh needs no `materials` channel, so the placement's material
applies. Placements on an id that is not live are skipped. `Scene::render` groups the
placements of a mesh into one instanced draw and clears them before `begin_frame`, so a
frame skipped for a lost surface consumes them too. Placed meshes cast and receive shadows
and take part in SSAO like static ones, and never touch physics. Normals use the cofactor
of the placement's upper 3x3 (`normal_to_world`, 2.2), so non-uniform scale lights correctly.

`WorldMeshes::place_shadow_only(id, transform)` adds a copy that casts a shadow and is not
drawn in view (material 0, no texture). `Scene::render` groups these per mesh and hands them to
`RendererBackend::enqueue_shadow_only_draw`, whose default draws nothing. Each queued draw's
`DrawKey` carries a `Passes` value (`Both`, `MainOnly`, `ShadowOnly`, `HiddenInMainView`); each
pass asks `Passes::drawn_in(DrawPass)`, which has no catch-all, so a new pass must say what it
leaves out.

`WorldMeshes::place_hidden_in_main_view(id, transform, material, texture)` adds a copy drawn
everywhere but in the main view: mirrors, water and shadows draw it
([ADR-0052](../../_todo/adr/0052-a-placed-mesh-can-be-left-out-of-one-view.md)). It lasts one
frame like other placements and is never a property of a mesh or character. `Scene::render` groups
the draws per mesh and texture for `RendererBackend::enqueue_hidden_in_main_view_draw`, whose
default draws nothing.

A rigged mesh carries a skin: `WorldMesh::with_skin` adds four joint indices and weights per
vertex (`skin()` reads them back). `WorldMeshes::place_skinned(id, transform, material,
texture, palette)` adds a placement for the frame posed by a model-space palette, one
`Affine3A` per joint (`Model::joint_palette`). On `flush` a palette shorter than the mesh's
highest joint plus one drops the placement with a warning. `Scene::render` hands each one to
`RendererBackend::enqueue_skinned_draw` as three-row joint matrices (`joint_rows`); the default
implementation draws the bind pose. See 5.2 for how the renderer skins
([ADR-0030](../../_todo/adr/0030-skinned-meshes-are-skinned-once-per-frame.md)).

The binary adapts voxel chunks in `flagstone/src/app/world_geometry.rs`: `chunk_mesh_id` packs
the chunk position at 21 bits per signed axis, `chunk_world_mesh` converts a
`VoxelChunk`, and `insert_chunk` / `remove_chunk` keep the `ChunkStore`, the
renderer and the physics colliders in step, along with the chunk's [cut-face cap](#3-cut-face-caps). The same `WorldMesh` and `WorldMeshId` go to
`PhysicsWorld::set_world_mesh` / `remove_world_mesh` (`moho_physics/src/world.rs`), which
holds one static trimesh collider per id; an empty mesh holds none. A refused mesh is
logged and the chunk is neither drawn nor solid. When a chunk carries per-vertex voxel
materials, `TerrainPalette` (same file) maps each voxel material id to its material-table
index and `apply` writes the result into the mesh's `materials` channel.

Each registration carries a `HitTag`, the game's own meaning for the surface (material,
team, body part), which the engine stores and never interprets. `PhysicsWorld::cast_ray`
(`moho_physics/src/world/query.rs`) takes a `RayQuery` and returns the nearest tagged
surface as a `RayHit` (point, normal facing back against the ray, distance, tag). Untagged
colliders, such as movement capsules and props, never stop a ray; `RayQuery::ignore` skips
one character. It reads the world as the last `step` left it. `PhysicsWorld::collider_tag`
turns a `ColliderId` (`moho_physics/src/ids.rs`), such as the one a movement `Impact` reports, into its tag. The adapter tags chunks with
`TERRAIN_TAG` in `world_geometry.rs`.

`PhysicsWorld::set_hit_volumes` (`moho_physics/src/world/character.rs`) replaces a
character's tagged `HitVolume` boxes, each posed (offset and rotation) and sized in the
character's body frame, for per-body-part hits. Volumes are sensors parented to the character's body: they follow its position and yaw
(never pitch) on `step`, are removed with the character, never block movement or props,
and only rays see them. A ray ignoring a character skips its volumes too. New or changed volumes are seen by rays as soon as `set_hit_volumes` returns, placed at the body's pose as it stands then; the next `step` carries them with the body.

### 2.1 Level files

`moho_level::load(path)` reads a `.gltf` or `.glb` file into a `Level`: one `LevelMesh`
(a `WorldMesh` plus the glTF material name) per triangle primitive reachable from the
default scene, plus a `LevelMarker` per named node without a mesh
(`moho_level/src/lib.rs`, `moho_level/src/marker.rs`). Rules:

- node transforms are baked into positions and normals; a mirroring transform flips
  triangle winding;
- positions and normals are required; ao, light, sky exposure and surface take neutral
  values (1, 0, 1, 0);
- buffers come from the GLB blob or a relative file URI beside the level; absolute
  paths and URL schemes are refused;
- non-triangle primitives are skipped with a warning; a node reached twice is an error;
- markers (spawns, loot points and the like) carry name, world position, world rotation,
  world scale (absolute value, so a mirrored node still reports a size; the game decides
  what a unit means) and `properties`, the node's `extras` object flattened to strings
  (non-string values become compact JSON; non-object or invalid extras are ignored with
  a warning). They arrive in scene-walk order; the loader gives them no meaning, game
  code interprets them;
- every failure is a `LevelError` naming the file, with a `LevelErrorKind`; no `gltf`
  type appears in the API.

`load` does not register meshes: the caller assigns `WorldMeshId`s and sends each
mesh to `WorldMeshes` and `PhysicsWorld` as above.

`LoadedLevel` (`moho_level/src/loaded.rs`) is the handle for that registration. It wraps a
`Level` with a `WorldMeshRange` (`moho_render_api/src/world_geometry.rs`): mesh `i` gets id
`first + i`, and `LoadedLevel::new` refuses a range that would pass `u64::MAX`. It also
keeps the `NavMesh` once `build_nav` has run. `LoadedLevel::open(path, pin, first)` loads and
registers in one step and records the file's path and `LevelHash` (`path()`, `hash()`; both
`None` for a handle made with `new`). `LoadedLevel::unload` drops the level,
markers and nav reference and returns the range. The caller removes that range from every
store it registered in: `WorldMeshes::remove_range` (freed on the next `flush`) and
`PhysicsWorld::remove_world_meshes`. `WorldMeshes::live_len` counts meshes registered as
of the last `flush`.

`LevelHash` (`moho_level/src/hash.rs`) is the content identity of a level file, which a
replayed level switch is pinned to ([ADR-0032](../../_todo/adr/0032-level-switch-is-a-pinned-command.md)):
SHA-256 over the main file, then each URI buffer in index order, then, if it exists, the
`<level>.scatter.bake` sidecar, each preceded by its length as 8 bytes little-endian. The path
is excluded; a GLB's embedded blob is part of the file; images are not hashed. A level with no
bake hashes exactly as it did before bakes existed. `geometry_hash(path)` is the same hash
without the sidecar, and is what a bake's stamp records. The layout is a stored contract.
`level_hash(path)` hashes without building meshes; `load_pinned(path, &hash)` and `LoadedLevel::open` with a pin fail with
`LevelErrorKind::HashMismatch` (expected and found) before any mesh is built.

### 2.2 Model files

`moho_level::load_model(path)` reads the same glTF dialect into a `Model`
(`moho_level/src/model.rs`; [ADR-0024](../../_todo/adr/0024-models-are-gltf-data-placed-by-node.md)).
It shares the buffer rules and `LevelError` of 2.1, but keeps node structure instead of baking it:

- `Model` is immutable data: `ModelNode`s in walk order (name, parent index always lower than
  the node's own, `local` and `rest` transforms), `ModelMesh`es (a `WorldMesh` in node space, node
  index, optional material index), `ModelMaterial`s (name, linear base colour, optional image index; 2.5)
  and `ModelImage`s. No GPU handles,
  no per-instance state;
- the game uploads each mesh once as movable and, each frame, places it at the transform
  `Model::placements(root)` yields (`root * rest`); posing feeds placement and never mutates the
  model;
- `ModelMaterial` implements `RenderMaterial` under `MODEL_MATERIAL_VARIANT`; the game owns mesh
  ids and material indices;
- detail levels: sibling nodes named `<base>_lod0`, `<base>_lod1`, ... (no leading zeros, level 7
  at most, one group per model, all under one parent, no gaps from 0) hold one level's meshes each,
  finest first. `Model::detail_levels` lists a `DetailLevel` per level; its `switch_size` is `None`
  on level 0 and otherwise `Some` of the projected size below which the level replaces the finer
  one (so `filter_map(|l| l.switch_size)` is the `n - 1` switches `pick_level` takes), read from
  the level node's `moho_switch` extra (a number above 0, strictly below the finer level's) or else
  `0.10 * 0.4^(N-1)` (0.4 times the finer level's when an explicit finer value leaves the default
  not below it). Level 0 takes no `moho_switch` (any such extra is refused). A sibling of the level
  nodes whose name starts with `<base>_lod` in any letter case but is not `<base>_lod0` to
  `<base>_lod7` is refused too, unless it ends in `_collider`. Posed and assembly placements also
  draw level 0 only. A malformed group fails the load as `LevelErrorKind::DetailLevels`. Meshes
  outside the group belong to every level. `Model::placements_at(root, level)` yields one level's
  meshes plus the shared ones (a level past the coarsest is the coarsest; `placements` is level 0),
  and `Model::bounds` is the level-0 bounding sphere (`ModelBounds`) the size is measured on.
  The renderer's `moho_renderer::detail` picks the level: `projected_size(radius, distance, fov)`
  is the sphere's height as a fraction of the viewport (infinite for a distance or field of view
  that gives no size, so such a copy draws finest), and `pick_level(size, switches, previous)`
  holds the previous level until the size passes a switch by `MARGIN` (15%) so a copy at the edge
  does not flicker;
- a glTF mesh shared by several nodes is converted once per node;
- the vertex shader transforms normals by the cofactor of the instance's upper 3x3 (`normal_to_world`
  in `shaders/vertex.wgsl`), so non-uniform scale lights correctly. A mirrored root draws
  inside-out under back-face culling, so games place with positive-determinant roots.

The game glue, once per model and once per frame:

```rust
// Load time: one id per model mesh, each uploaded once; each material registered once.
for (mesh, &id) in model.meshes().iter().zip(&ids) {
    world_meshes.upsert_movable(id, mesh.mesh.clone());
}
let mats: Vec<u32> = model
    .meshes()
    .iter()
    .map(|m| materials.find_or_push(model.material_of(m)))
    .collect();

// Each frame: no mesh data moves, only transforms.
for (i, t) in model.placements(root) {
    world_meshes.place(ids[i], t, mats[i]);
}
```

### 2.3 Sockets

`Assembly<K>` (`moho_level/src/socket.rs`) is one drawn copy of a model, keyed by the game's
model key `K`, with other assemblies attached at its named nodes, nested. Each copy holds its own
parts, so two rifles from one model can carry different scopes; the shared `Model` never changes.

- Every method takes a `K -> &Model` lookup, so the assembly holds no models. The lookup must
  return the same model for a key for the assembly's whole life: sockets resolve to node indices
  at attach time.
- `attach` puts a part at the first node of that name in walk order, with an offset in the node's
  space. A node holds one part: attaching again replaces it in place (same position in attach
  order) and returns the old part. `detach` removes and returns it; `part_mut` reaches it to
  attach to it in turn. An unknown name is `SocketError::UnknownSocket` and leaves the assembly
  unchanged.
- `placements(models, root)` yields `(model key, mesh index, transform)`: this copy's meshes
  first, then each part in attach order, depth-first, the part's root being
  `root * socket_node.rest * offset`.
- `posed_placements(models, root, &pose)` poses this copy's own model: its meshes at
  `root * pose[mesh.node]` and each part rooted at `root * pose[socket_node] * offset`, so a part
  follows an animated bone. Parts keep their own rest transforms. `pose` must be of this copy's
  model.
- A part at depth is addressed by a path of socket names from this assembly down
  (`&["hand_r", "magazine"]`). `part_transform(models, path, root, &pose)` is that part's root
  transform; only this copy's own model is posed, nested parts keep their rest.
- `move_part(models, from, to, &pose)` re-seats a part on another node with the offset that
  keeps its `part_transform` unchanged at that pose, then it follows the new node. It returns the
  part displaced at `to`. Checks run first, so an error leaves the assembly unchanged;
  `SocketError::EmptySocket` is a step holding no part, `SocketError::IntoItself` a `to` under
  `from`.
- `release(models, path, now, before, dt)` takes a part off and returns `Released`: the part, its
  root transform at `now` with scale dropped, and world-frame linear (m/s) and angular (rad/s,
  scaled axis, shortest arc) velocity from the backward difference to `before`, a `Posed` (root and
  pose) one tick `dt` earlier. Take `before` from a clone of the `ClipPlayer` made before advancing
  it. The game builds the loose object from the result.
- `moho_level::humanoid` (`moho_level/src/humanoid.rs`) is the bone naming both game lines key
  off: `Bone` lists the 16 required bones by Unreal mannequin node name (`pelvis`, `spine_01`,
  `neck_01`, `head`, `upperarm_*`, `lowerarm_*`, `hand_*`, `thigh_*`, `calf_*`, `foot_*`).
  `Humanoid::of(model)` resolves each to the first node of that name or fails with `MissingBones`
  listing every absent one; `load_humanoid(path)` loads and resolves in one step
  (`LevelErrorKind::NotHumanoid`). `Humanoid::node(bone)` is a node index and `Humanoid::bone(&pose,
  bone)` the bone's model-space transform in a pose.

The game glue keeps one `Assembly` per drawn copy and the per-model ids and materials of 2.2,
indexed by key. A swap shows on the next frame drawn:

```rust
for (k, i, t) in copy.placements(&|k| &models[k], root) {
    world_meshes.place(ids[k][i], t, mats[k][i]);
}
```

### 2.4 Rigs and clips

Skins and clips are more immutable data on the `Model` (`moho_level/src/rig.rs` imports them,
`moho_level/src/anim.rs` samples them, with no glTF type). A pose is a value computed from the
model, a clip and a time; it never changes the model.

- `Model::skins()`: per skin, its joints (indices into `nodes()`) and inverse binds (identity
  when the file has none). A skinned `ModelMesh` carries a `MeshSkin`: four joints and four
  weights per vertex from `JOINTS_0`/`WEIGHTS_0`, weights renormalised to sum to 1; further sets
  are ignored with a warning.
- `Model::clips()` and `clip(name)` (first match): each clip has a name and a duration (its
  latest key). Channels target a node's translation, rotation or scale with step, linear (slerp
  for rotation) or cubic-spline keys (tangents scaled by the key interval; a cubic rotation is
  renormalised); before the first key a channel holds the first value, after the last the last.
  Morph-target weight channels are skipped with a warning.
- Bad rigs fail the load: `BadSkin` (a joint outside the default scene, inverse-bind count),
  `BadAnimation` (key and value counts, key times not strictly increasing, a target outside the
  default scene), `BadMesh` (a vertex joint past its skin, all-zero weights).
- `Model::pose(clip, time)` and `rest_pose()` give a `Pose`: every node's model-space transform
  in walk order. Untargeted nodes keep their `local` exactly; globals compose parent-first. The
  same model, clip and times give bit-identical poses on the same build.
- `ClipPlayer` is the game's per-character clock: `new` or `play` a clip by name (`Loop`, `Once`
  or `Ticks(n)`; an unknown name is `ClipError::UnknownClip` and changes nothing), `set_speed`
  (negative plays backwards), `advance(dt)`, `pose`. `Loop` wraps into `[0, duration)`, `Once`
  clamps to `[0, duration]`, `Ticks(n)` ignores `dt` and speed and reaches exactly the duration
  on the n-th `advance` (counted, so it does not drift). `is_finished(model)` is true once a
  `Ticks` or `Once` clip is at its end; `Loop` never finishes.
- `Model::layered_pose(base, action, from)` takes the nodes at and below `from` from the
  action clip and time and every other node from the base, then composes parent-first. The
  layered nodes ride the base's ancestors (the pelvis) and the rest keep the base's pose;
  `from` set to the only root of a single-root model equals the action's own pose; on a model
  with several roots, the trees outside `from` stay on the base.
- `Animator` (`moho_level/src/anim.rs`) is one character's playback: a base `ClipPlayer`
  (locomotion) and an optional action player (a reload). `play_action` takes a `Region`:
  `Whole` poses the whole body from the action, `From(node)` plays it on that node's subtree
  (the upper body) over the base. It replaces any action and restarts it at 0 (unknown clip:
  `UnknownClip`; a `Region::From` at or past the model's node count: `NodeOutOfRange { node,
  count }`; either way nothing changes); `cancel_action` drops it. The base keeps advancing under an
  action. Call `advance` once per tick before that tick's commands: an action finished before
  the call is dropped, so its last pose is read on the tick it is reached and the base returns
  on the next. `pose` is the base's with no action, the action's for `Whole`, else the layered
  pose, then the aim pitch, look pitch and aim yaw applied.
- Aim pitch, look pitch and yaw: `set_aim_chain` takes `AimLink`s (node index, `pitch_share`,
  `yaw_share`, `look_share`), `set_aim_pitch` holds the pitch, `set_look_pitch` the look pitch
  and `set_aim_yaw` the yaw, all in radians. Positive pitch
  raises the front (bodies face +Z with +Y up); positive yaw turns the front toward +X, and is
  the angle of the aim from the legs' facing in the model frame. `advance` leaves the chain and
  the angles alone, so the sim sets them each tick. The look pitch is the neck and head's pitch
  past the spine's: give those links a `look_share` and the spine none. `pose` turns each
  link's node by `pitch_share x pitch + look_share x look` about the model's X axis, pivoting on the node's own origin, and the
  turn carries to its whole subtree; the body above the chain turns by
  `pitch x sum(pitch_share) + look x sum(look_share)`. With any non-zero `yaw_share` the chain turns by cumulative
  angles instead: the clip's twist about +Y at the chain's last node is taken out first, then
  the pitch is applied about the legs' side axis, then the yaw, so yaw shares summing to 1 make
  the chest hold the aim whatever the clip does to the hips. An empty chain, zero angles or zero
  shares give the unturned pose bit for bit, and with every `yaw_share` 0 the pose equals the
  pitch-only one; a zero `look_share` or look pitch gives the pose without a look pitch bit for bit. A link naming a node outside the model panics in `pose`: with a non-zero
  `yaw_share` set, every link; otherwise a link whose pitch turn is not exactly 0.
- Grounded feet (`moho_level/src/anim/feet.rs`): `set_feet` takes `Feet` (the pelvis node,
  a `Leg` per side with thigh, calf, foot and sole node indices, and `max_drop` in metres),
  `set_foot_targets` holds a `FootTarget` (sole point and surface up, in the model's frame) per
  foot, and `set_foot_weight` holds a weight in `[0, 1]`. Like the aim pitch, `advance` leaves
  them alone and the sim sets them each tick, so the drawn pose, bone riders and hit volumes
  read the same targets. The pose order is clip, upper-body layer, aim pitch, look pitch and yaw, feet, then hands. The
  pelvis and everything below it drop by `weight x` the lowest target's offset below its clip
  sole (at most `max_drop`, never up); each targeted sole goes to the clip sole blended toward
  its target by the weight and tilts to the target up; a two-bone solve bends the knee in the
  clip's thigh and calf plane and straightens an out-of-reach leg without stretching. No legs,
  no target or weight 0 give the unplanted pose bit for bit. The two-bone solve and its
  helpers are shared with the hands (`moho_level/src/anim/limb.rs`).
- Hands on a held item (`moho_level/src/anim/hands.rs`): `set_arms` takes `Arms` (an `Arm` per
  side with shoulder, elbow, wrist and grip node indices), `set_hand_targets` holds a
  `HandTarget` (an anchor node and a rigid offset in its frame) per hand, and `set_hand_weight`
  holds a weight in `[0, 1]`. They are set each tick like the feet. Hands pose last, after the
  feet, so a target anchored on a posed node (the rifle's grip on the aimed, dropped torso)
  carries the aim and the pelvis drop. Both target globals resolve before either arm moves.
  Each grip goes to the clip grip blended toward the target point by the weight and turns
  toward the target's rotation by the same blend; the elbow bends in the clip's upper-arm and
  forearm plane and an out-of-reach arm straightens without stretching. No arms, no target or
  hand weight 0 give the unheld pose bit for bit. `set_elbow_directions` optionally holds an
  elbow direction per arm (in the model's frame, any length): the arm turns about its
  shoulder-to-hand line, the hand staying on its target, until the elbow lies on that side of
  the line, by the hand weight of the way from the clip's side. A direction nearly parallel to
  the line gives no side and the elbow keeps the clip's. One solver serves arms and legs, with
  or without a direction: without one the joint's side is the clip's, measured against the
  clip's own root-to-end line and turned by the shortest arc to the new line (a straight clip
  limb falls back to down then back for an elbow, forward then sideways for a knee), and each
  bone turns by the rotation that carries its direction and the joint's hinge axis from the
  clip's to the new ones, so a nearly straight limb never flips its bend. A straight clip limb has no hinge axis, so its
  bones turn by the shortest arcs, with or without a direction.
- `Eye` (`moho_level/src/anim/eye.rs`) places a character's eye: a pivot node (the head bone
  origin) and an offset in the view's frame. `Eye::point(nodes, root, view)` is the pivot's
  posed origin placed by `root` plus the offset turned by `view`; only the pivot's translation
  is read, so clip roll or pitch noise on the pivot does not reach the view.
- Steady eye: `Animator::steady_pose(model)` is `pose` with a looping base clip replaced by
  its average over one loop (`Model::steady_locals`, `Clip::mean_locals`), so an eye read from
  it has none of the clip's head motion (a walk's bob). It still follows what is not bob: a
  `Once` or `Ticks` base clip plays as sampled, a running action keeps its motion in its
  region, the aim, look and yaw turn the body as in `pose`, and the feet's pelvis drop applies,
  measured on the steady pose's own averaged soles so it carries no bob (the legs are not
  planted, so it is not a pose to draw or to ride hit volumes on). The sim
  reads its eye from the steady pose. `Eye::bobbed(steady, posed, share)` is the drawn eye:
  `steady` plus `share` of the way to the eye read from `pose`, `share` clamped to `[0, 1]`
  and exact at both ends. The share is a per-player presentation setting the sim never reads.
- `posed_placements(root, &pose)` is `placements` with posed nodes, so a rigid mesh on an
  animated node (a magazine) draws through 2.2's path; it lists skinned meshes too, which the
  game places with `place_skinned` instead (section 2, 5.2). `joint_palette(skin, &pose)` is
  `pose[joint] * inverse_bind` per joint in model space, the palette a skinned placement takes.

The game glue, one player per character. The fixed tick advances the player (ADR-0039); the
frame only poses it, so the drawn pose is the one the sim read:

```rust
// Load time: a skinned mesh uploads once with its skin.
for (mesh, &id) in model.meshes().iter().zip(&ids) {
    let upload = match &mesh.skin {
        Some(s) => mesh.mesh.clone().with_skin(s.joints.clone(), s.weights.clone())?,
        None => mesh.mesh.clone(),
    };
    world_meshes.upsert_movable(id, upload);
}

// Each fixed tick (the sim owns the player; rules read bones from this pose):
player.advance(&model, TICK);

// Each frame:
let pose = player.pose(&model);
// Rigid meshes on their posed nodes; skinned meshes at the root with their palette.
for (i, t) in model.posed_placements(root, &pose) {
    let mesh = &model.meshes()[i];
    match &mesh.skin {
        None => world_meshes.place(ids[i], t, mats[i]),
        Some(s) => {
            let palette = model.joint_palette(s.skin, &pose);
            world_meshes.place_skinned(ids[i], root, mats[i], texture_of(mesh), &palette);
        }
    }
}
```

### 2.5 Base-colour textures

A placed mesh can draw with a base-colour image (`moho_render_api/src/texture.rs`,
`moho_renderer/src/textures.rs`):

- `Rgba8Image` is straight-alpha sRGB RGBA8, row-major from the top-left; `Rgba8Image::new`
  refuses a zero dimension, a pixel count that is not `width * height`, or a side over
  `Rgba8Image::MAX_SIDE` (8192, wgpu's default texture limit) (`ImageSizeError`).
  `TextureId` is the game-chosen key.
- `WorldMeshes::upsert_texture(id, image)` / `remove_texture(id)` queue changes that `flush`
  applies through `RendererBackend::register_texture` (returns a handle; full mip chain) and
  `unregister_texture`. `place_textured(id, transform, material, texture)` is `place` with a
  texture; a texture id that is not live draws white. Placed meshes draw opaque: the texel's alpha
  is ignored.
- The backend's `register_world_mesh` uploads a mesh's `uvs` (`[0, 0]` when absent), and
  `enqueue_textured_draw` binds the texture for a draw. Handle 0 is a 1x1 white texture,
  the default for every other draw and for backends that do not texture.
- The main pass binds the texture at group 2 ([GPU ABI](../reference/gpu-abi.md)). The fragment
  shader multiplies the lit albedo (terrain voxel albedo included) by the texel's rgb.
- `moho_level::load_image(path)` decodes a PNG or JPEG (by content) to `Rgba8Image`;
  `load_model` also decodes each base-colour image a material uses into `Model::images()`
  (`ModelImage`: name, canonical source path or `None` when embedded, pixels), referenced by
  `ModelMaterial::base_colour_image`. Images come from a buffer view or a relative file beside
  the model; a missing file is `LevelErrorKind::MissingImage`, an unsupported or undecodable one
  `BadImage`. A textured primitive without `TEXCOORD_0` is a `BadMesh` error; other texcoord
  sets are read as set 0 with a warning.

The game glue extends 2.2's: each image is uploaded once, keyed by its source file so models
sharing a file share the texture (an embedded image is keyed by model and index), and a mesh whose
material has an image is placed with it:

```rust
// Load time: one TextureId per image; `texture_key` maps a source path (or model and index) to it.
let textures: Vec<TextureId> = model
    .images()
    .iter()
    .enumerate()
    .map(|(i, img)| {
        let id = texture_key(img.source.as_deref(), model_id, i);
        world_meshes.upsert_texture(id, img.image.clone());
        id
    })
    .collect();

// Each frame: textured meshes name their texture, the rest place as before.
for (i, t) in model.placements(root) {
    let mesh = &model.meshes()[i];
    match model.material_of(mesh).base_colour_image {
        Some(img) => world_meshes.place_textured(ids[i], t, mats[i], textures[img]),
        None => world_meshes.place(ids[i], t, mats[i]),
    }
}
```

### 2.6 Surface looks

A static mesh can draw with the look its surface name has, instead of its material
(`moho_render_api/src/surface_look.rs`, `moho_renderer/src/surface_looks.rs`):

- `SurfaceLook` is a linear RGB colour and an optional `SurfaceTexture` (an `Rgba8Image` and the
  metres of ground one repeat covers). `SurfaceLooks::new` validates a name-keyed set and refuses
  the whole set on a bad colour, bad metres (not finite, not above 0, or a reciprocal that
  overflows), a texture that is not a power-of-two square, textures of different sizes, or more than
  `MAX_LOOKS` (256, one array layer each) looks (`SurfaceLookError`). `index_of(name)` is the
  index in name order.
- `WorldMeshes::set_surface_looks(looks)` queues a replacement applied at `flush` through
  `RendererBackend::set_surface_looks`; `upsert_surface(id, mesh, surface, material_idx)` is
  `upsert` with a surface name. At draw time a static mesh whose name has a look goes to
  `enqueue_surface_draw(mesh, look, instances)`; one without (or with no name) keeps the
  `material_idx` path of 2. The default `enqueue_surface_draw` draws as `enqueue_draw`.
- The renderer carries the look index in the instance's `object_type` from bit 16 up
  (`object_type_with_look`, `LOOK_SHIFT`) and marks the draw `Shading::SurfaceLook` in its
  `DrawKey`. The main and planar passes select `fs_surface` / `fs_surface_planar`
  (`shaders/surface_look.wgsl`) for those draws, the same `shade` as every other fragment with a
  matte material.
- The texture lays on by world position alone, triplanar: the normal weights the x, y and z
  projections (faces within 30 degrees of an axis read one, between 30 and 60 two), so neighbouring
  meshes line up and no UVs are read. A look without a texture is its colour.
- Bindings: group 3 of the surface pipelines ([GPU ABI](../reference/gpu-abi.md)). `LookTable`
  rebuilds the rows and the whole texture array on each set; an empty set binds one blank row and a
  1x1 layer. When the GPU has no memory for the set's textures, the set applies with its colours
  only (an error is logged).

## 3 Cut-face caps

The strategy HUD's view-height slider (`RtsHud`, `ViewHeightHud`) chooses the cut as a block
layer. `flagstone/src/app/view_level.rs` (`ViewLevel`, `LayerExtent`) holds the pick: the
extent is the layer span of the loaded chunks (`floor + 1 ..= top`), the top means no cut, and
the cut sits `CUT_ABOVE_LAYER` over the layer boundary. `Game::frame` takes the pick from
`EguiAdapter::take_hud_intents` and calls `view_level::update`, which sends a changed cut to
the caps (`set_cut`) and the renderer (`RenderRequest::ViewHeight`). In first person the
renderer gets no cut. `update_hud_data` feeds the current level back to the slider.

The view-height cut discards geometry above the plane and leaves the ground hollow.
The binary closes it with flat caps built from the voxels, not by the renderer.
`flagstone/src/app/cut_caps.rs` (`CutCaps`) follows the cut: `view_level::update` and
`SetViewHeight` set it (`set_cut`), chunk insert and upsert mark the chunk dirty, remove drops its cap at once, and
`FrameProcessor::update_cut_caps` runs `refresh` each frame before lighting and render.
`refresh` rebuilds caps only for dirty chunks, plus, when the cut moved, every chunk in
`cap_chunk_layers` and every chunk already capped. A cap is an ordinary world mesh queued
under `cap_mesh_id` (the chunk's id with bit 63 set) with the cut-face material
(`register_cut_face_material`: terrain dirt on both faces) as its default; each cap triangle
carries the face material of the ground it cuts, picked by the same nearest-solid-block
rule as the walls (`nearest_solid_corner`), so cap and wall edges line up. Caps get no collider and are
removed with their chunk or when the cut clears.

`flagstone_voxel::cut_cap_mesh` (`mesh/cap.rs`) builds the `+Y` face at `y = cut` over
the cells the chunk's own mesher drew, at the chunk's LOD, so the cap meets the walls and
neighbouring caps tile. Solidity is sampled at `cut + CAP_PROBE`. A marker whose top sits
on the cut keeps its lid: `shaders/marker.wgsl` discards above the cut plus the
`marker_inflate` pipeline constant, set from `MARKER_INFLATE`.

## 4 Submission

`Scene::render` (called from the redraw handler) does CPU-side collection, then calls
the backend in a fixed sequence:

```mermaid
sequenceDiagram
    participant S as Scene::render
    participant B as RendererBackend
    S->>S: place effects, flush world meshes
    S->>B: scatter update: free retired and far sets, build near cells<br/>(register_instances), set_scatter_fade, choose this frame's draws
    S->>S: prepare: collect instances, dedup materials,<br/>split opaque / transparent
    S->>S: group placements per mesh (shadowed, unshadowed,<br/>shadow-only and hidden in the main view), clear placements
    S->>B: begin_frame(camera)<br/>upload camera, update shadow matrices,<br/>acquire surface
    S->>B: enqueue_draw(cubes, spheres, each world mesh<br/>with all its instances)
    S->>B: enqueue_unshadowed_draw(effects)
    S->>B: enqueue_shadow_only_draw(shadow-only placements)
    S->>B: enqueue_hidden_in_main_view_draw(placements hidden in the main view)
    S->>B: enqueue_retained_draw(scatter parts), after the opaque draws<br/>and before the transparent ones
    S->>B: enqueue_draw(transparent, sorted back-to-front)
    S->>B: enqueue_reflective_planes(planes)
    S->>B: enqueue_markers(fills, outlines, each sorted far to near)
    S->>B: submit_frame()<br/>prepare mirrors, cull lights against the main and mirrored views
```

`begin_frame` returns `FrameError` if the surface can't be acquired; the frame is
skipped with a warning.

Scatter (`ScatterLayer`, `moho_renderer/src/scatter.rs`) updates right after the world
meshes flush, because its parts name uploaded world meshes. Each built cell's instances
live in a retained set (`register_instances`, freed with `unregister_instances`), uploaded
once. `enqueue_retained_draw(mesh, set, range)` queues a range of a set; the backend
refuses an unregistered set or a range past the set's count with an error log. The backend
keeps, with each retained draw, how many ordinary draws were queued before it, and the
main pass records it at that point: after the opaque draws and before the transparent
ones, since the main pipeline blends and writes depth. The shadow and planar reflection
passes skip retained draws, so scatter casts no shadow and is not mirrored.

The camera is a `ViewCamera` (`moho_render_api/src/view.rs`): the view matrix, the eye and a
`Lens` (vertical field of view and near plane). A game never builds a projection; the renderer
builds it each frame from the lens and its own surface aspect (`Lens::projection`), so a resize
needs no game-side step. The projection is infinite and reversed-Z: no far plane, depth 1 at the
near plane and 0 at infinity. The depth buffer clears to 0 and depth tests use greater, and
passes that read depth (SSAO, skybox) follow the same convention. Tools outside the renderer
(`moho_core::pointer`) take the lens projection too. `Lens::try_projection` returns `None` for an
unusable lens or aspect.

## 5 Pass order

`submit_frame` flattens all pending draws into one instance buffer, then records one
command encoder:

```mermaid
flowchart LR
    A["flatten instances<br/>upload to instance buffer"] --> S["skinning compute<br/>skipped when none (5.2)"]
    S --> B["shadow passes<br/>shadow_ops"]
    B --> PL["planar reflection passes<br/>skipped when no mirror is selected (11)"]
    PL --> C["main pass into HDR target<br/>and surface attachments<br/>skybox, then opaque draws, retained (scatter) draws,<br/>transparent draws<br/>main_pass_ops"]
    C --> R["screen-space reflections<br/>trace, then composite<br/>skipped when Off (5.3)"]
    R --> MS["mirror surfaces<br/>over the main colour and depth (11)"]
    MS --> WA["scene copy, then water surfaces<br/>skipped when no water is visible (11)"]
    WA --> H["luminance histogram compute<br/>skipped when auto-exposure or tone map is off"]
    H --> L["bloom chain<br/>prefilter, downsample, upsample<br/>skipped when Off"]
    L --> T["tone-map pass<br/>HDR target + bloom to swapchain"]
    T --> K["marker pass<br/>marker_pass_ops<br/>only when markers exist"]
    K --> D["SSAO compute<br/>from depth"]
    D --> U["UI pass<br/>draw_ui"]
    U --> E["finish_frame<br/>submit, present"]
```

The egui UI is drawn by the UI pass from paint data (below); `finish_frame` only submits
and presents. Shader sources are `shaders/*.wgsl` (`common`, `sky`, `vertex`,
`normal`, `skin`, `fragment`, `surface_look`, `reflection`, `octahedral`, `shadow`, `skybox`, `mirror_surface`, `gtao`, `shadow_filter`, `ssao_blur`, `ssr_trace`, `ssr_composite`, `instance`, `ui`, `marker`, `bloom`, `luminance_histogram`, `tonemap`).

The skybox and main pipelines render into an `Rgba16Float` HDR target (`tone_map::HdrTarget`,
recreated on resize), not the swapchain, and into two surface attachments for the reflection
passes ([§5.3](#53-screen-space-reflections)). `bloom::BloomChain` (`shaders/bloom.wgsl`, after
Jimenez 2014) then blurs its bright pixels into an `Rgba16Float` mip chain, one render pass
per step: a 13-tap prefilter with the Karis average and a soft-knee threshold
(`bloom_threshold` 1.0, `bloom_knee` 0.25, pipeline overrides) from the HDR target into
mip 0, 13-tap downsamples down the chain, then 3×3 tent upsamples blended additively back
up it. High starts at half resolution with 6 levels, Low at quarter with 5
(`mip_extents`); the mips are recreated on resize and on a quality change
(`RendererBackend::set_bloom_quality`). A pixel at or below the threshold adds nothing.
`tone_map::ToneMapPass` then resolves the HDR target to the swapchain in
`shaders/tonemap.wgsl`: mip 0 added at `bloom_intensity` (0.5 / level count, so Low and
High are equally strong), exposure multiplier, then a hue-preserving highlight roll-off
(identity below 0.76). Bloom Off skips the chain, sets the intensity to 0 and binds a 1×1
black texture, so the frame matches no bloom exactly. With the curve off the bloomed HDR
scene is copied unchanged. Markers and the UI draw after it, straight onto the swapchain,
so none of them is tone-mapped or bloomed.

Auto-exposure meters on the GPU and adapts on the CPU. `exposure_pass::ExposurePass`
(`shaders/luminance_histogram.wgsl`, `cs_histogram`, 16×16 workgroups) bins each HDR texel's
Rec. 709 luminance by `log2` into a 64-bin histogram: bin 0 below `2^-10` (black
included), bins 1–63 evenly over `[-10, 6]`. The bin count and range are pipeline overrides
(`histogram_bins`, `histogram_min_log2`, `histogram_max_log2`) set from the constants in
`exposure.rs`. The 256-byte result is copied into one of 3 `MAP_READ` staging buffers
mapped with `map_buffer_on_submit`; when all 3 are in flight the copy is skipped
(`ReadbackRing`). `submit_frame` polls the device without waiting
(`PollType::Poll`), takes the newest mapped histogram and meters it (`exposure::meter`: mean
`log2` luminance between the 10th and 90th percentile). `exposure::AutoExposure` moves the EV
toward `log2(target) − metered`, clamped to the game's range, by `1 − exp(−dt / τ)` with
`τ = adaptation_time / 3`; `dt` comes from `Instant` between frames, capped at 250 ms, and the
first observation snaps. The tone-map exposure is rewritten every frame as
`adapted × brightness_exposure(brightness)` while auto is on and `brightness_exposure`
alone while off. Turning auto on starts from 1.0 (the fixed exposure) and adapts gradually.
Games bound and bias it with `RendererBackend::set_exposure_settings(ExposureSettings)`
(defaults: target 0.18, range 0.125–8, 1 s) and switch it with `set_auto_exposure`.

Present mode: the surface starts on `Fifo` and the renderer keeps the present modes the
surface supports. `RendererBackend::set_vsync(on)` picks the mode with
`device::choose_present_mode` and reconfigures the surface, the same path as `resize`.
On gives `Fifo`. Off gives `Immediate`, else `Mailbox`, else `Fifo` with a fallback
reason, which `Renderer::set_vsync` logs at `warn`. `FifoRelaxed` is never chosen. The
trait method is a no-op by default.

### 5.1 Light composition

The last lighting step in `shaders/fragment.wgsl` combines the two per-vertex light
channels:

```wgsl
color = celestial * max(sky_exposed, MIN_SKY_AMBIENT)   // sun and moon
      + ao * point_light_contrib
      + sky_ambient
      + sky_reflected
      + albedo * ao * block_light_rgb * BLOCK_LIGHT_GAIN
```

Sky exposure gates the sun and moon terms (floor `MIN_SKY_AMBIENT` = 0.1). Point lights
are not gated. Sky ambient is separate: an ambient cube over the sky palette (zenith up,
ground down, horizon on the sides) weighted by the normal, scaled by `ambient.w`, sky
exposure and a multibounce AO term. The palette is computed per frame from the time of
day in `moho_renderer/src/sky.rs` and shared by the skybox.

Sky reflection (`sky_reflected`) is the sky gradient mirrored by metals (`fuzz` as roughness),
dielectrics (Fresnel) and glossy world meshes (`MaterialGpu.albedo.w`, roughness `1 - gloss`),
scaled by sky exposure outright, so a covered surface reflects nothing; debug view 7 shows it alone.
`shaders/sky.wgsl` holds `sky_gradient`, concatenated ahead of both the main and skybox shaders
(`main_shader_source`, `skybox_shader_source`), so a mirror shows the sky the player sees.
`sky_reflection`, its weight `reflection_weight` and `sky_ambient_cube` live in
`shaders/reflection.wgsl`, which the main shader and the SSR composite both concatenate, so the
composite subtracts exactly the term the main pass added
([§5.3](#53-screen-space-reflections)).

Block light adds on top, so torches and emissive blocks light caves and night surfaces the sky
leaves dark. A surface with no block light (entity meshes, level files) draws as sky
exposure alone. Block light next to a strong emitter can push a channel past 1;
`BLOCK_LIGHT_GAIN` (1.0) is the tuning knob.

### 5.2 Skinning

`moho_renderer/src/skinning.rs` skins each skinned placement once per frame, so no pipeline
has a skinned variant. `register_skin` uploads a mesh's joints and weights beside its vertex
buffer. `enqueue_skinned_draw` queues the placement's palette and reserves a slice of the
frame vertex arena. `submit_frame` records the compute pass (`shaders/skin.wgsl`, one
dispatch per placement) before the shadow passes; the arena grows to fit and is reset by
`end_frame`. Draws then read their vertices through `DrawKey::source`
(`VertexSource::Mesh` or `VertexSource::Arena`), with the mesh's own index buffer and the
placement's root transform as the instance model, in the shadow and main passes alike.

The shader rewrites position and normal (`normal_to_world` from `shaders/normal.wgsl`, shared
with `vertex.wgsl`) and copies every other vertex word, so a `Vertex` layout change needs no
skinning edit. Four influences per vertex.

### 5.3 Screen-space reflections

Glossy surfaces reflect the lit scene on screen; where the reflected ray leaves the screen or
is hidden the reflection fades to the sky reflection of [§5.1](#51-light-composition).

The main pass writes two colour targets beside the HDR colour, unblended
(`ssr::SurfaceTargets`, recreated on resize):

| Target | Format | Channels |
|---|---|---|
| `surface_a` | `Rgba16Float` | world normal octahedral-encoded (xy, `shaders/octahedral.wgsl`), reflection roughness (z), AO (w) |
| `surface_b` | `Rgba8Unorm` | reflection F0 (rgb), sky exposure (a); F0 = 0 marks a pixel that does not reflect |

These are the inputs of `sky_reflection`. `fragment.wgsl`'s `shade` returns colour and both
surfaces; `fs_main` writes all three and `fs_planar`, the entry point of the planar passes'
mirrored pipeline, only colour. Emissive and debug-view returns write F0 = 0. The skybox draws
in the main pass with the two surface targets write-masked off, so their clear of 0 marks the
sky as not reflecting; the planar passes keep a one-target skybox pipeline.

`ssr::SsrSystem` then records two full-screen passes, after the main pass and before the
mirror surfaces and bloom:

1. **Trace** (`shaders/ssr_trace.wgsl`) into an `Rgba16Float` texture at full size (High) or
   half size, floored to at least 1×1 (Low; `trace_extent`). Per pixel with F0 > 0 it
   reconstructs the world position from depth with `inv_view_proj`, reflects the view ray about
   the normal and marches it in world space, projecting each step with `view_proj`. A step hits
   when it lies behind the depth buffer's surface by less than the thickness, compared as
   distances from the eye (`step_hits` is the CPU reference). A hit is refined by a 4-step
   binary search, then the HDR colour there is read. Output `rgb` is that radiance multiplied by
   `a` (so Low's bilinear sampling stays consistent at a hit's edge) and `a` the confidence: an edge fade over the last 10 % of the screen, a ray-length fade past half the
   max distance, a roughness fade (`1 − smoothstep(0.4, 0.8, roughness)`), and 0 on a miss, on
   sky depth (reversed-Z depth ≤ 0) or when the ray leaves the screen or the near plane.
2. **Composite** (`shaders/ssr_composite.wgsl`) draws into the HDR target with additive
   blending: `K · a · ssr − a · sky_term` (the trace's `rgb` already carries the `a`), where `K` is `reflection_weight` (Fresnel and
   roughness weight times AO) and `sky_term` is `sky_reflection`. Where `a` is 0 the pixel is
   untouched, so off-screen rays fade to the sky reflection with no seam. At Low the half-size
   trace is sampled bilinearly. The negative term relies on float targets not clamping blend
   results.

The uniform is `SsrGpu` ([GPU ABI](../reference/gpu-abi.md)), written in `begin_frame` from the
main camera. The tuning knobs are the constants in `ssr.rs`: 64 steps at High, 32 at Low, 16 m
max distance and 0.5 m thickness. `RendererBackend::set_reflection_quality(u8)` (0 Off, 1 Low,
2 High; others High) recreates the trace texture; Off frees it and skips both passes, so the
image is the main pass's own. The main pass writes the surface attachments at every quality.

SSR does not see mirror quads (drawn after it), markers and UI (drawn after the tone map),
anything above the height cut (not in the depth or colour buffers), or anything off screen or
behind the camera (the sky fallback covers those). There is no SSR inside planar passes.

The trace and composite shaders are concatenated like the main shader: `ssr_trace_shader_source`
joins `octahedral.wgsl` and `ssr_trace.wgsl`; `ssr_composite_shader_source` joins `sky.wgsl`,
`reflection.wgsl`, `octahedral.wgsl` and `ssr_composite.wgsl`. Each shared function exists once.

## 6 Markers

Markers are axis-aligned boxes a game places over the world (selection and mining
marks). `moho_render_api::Marker` holds `min`, `max` (world metres), a linear RGBA colour
with straight alpha and a `MarkerStyle`: `Fill` (translucent solid, the default) or
`Outline` (the twelve edges only). `Marker::new` orders the corners per axis and makes a
fill; `with_style` changes the style. A
`MarkerId` is the game-chosen stable key. Flagstone reserves `MarkerId(u64::MAX)` for the
pawn's selection outline and resyncs it every frame, so it wins over a console marker with
that id. In the strategy view `render_scene` also draws the pawn as one transient cube
appended to the actor cubes (not an actor, never saved). The strategy binary keys the
mining mark on block `[x, y, z]` as bit 63 set, then x, y and z in 20 bits each
(`marker_id` in `flagstone/src/app/designation_markers.rs`), so it never meets the
console's small ids or the selection outline (bits 60 to 62 stay clear).

`moho_renderer::Markers` (reached via `Scene::markers_mut`) holds the live set in id
order: `upsert`, `remove`, `clear`. Markers persist until removed. `Scene::render` turns
them into `MarkerDraws` (`fills` and `outlines` lists of `MarkerGpu` instances; each box
grown by `MARKER_INFLATE` per side so a marker on a block face does not z-fight it, each
list sorted far to near by box centre) and passes both to `RendererBackend::enqueue_markers`.

`submit_frame` draws them in a separate pass after the main pass: colour and depth are
loaded, not cleared, so markers are depth-tested against the world; the pipeline writes no
depth, which keeps them out of the SSAO pass. One unit cube is instanced per marker and
scaled to its box in `shaders/marker.wgsl`. Fills draw first as a triangle list, then
outlines through a second pipeline over the same shader as a line list on the cube's edge
indices. Layout: [GPU ABI](../reference/gpu-abi.md).
The console drives them with `marker` and `marker_clear`
([console](console.md)).

## 7 UI paint data

UI reaches the renderer as plain data ([ADR-0013](../../_todo/adr/0013-ui-reaches-the-renderer-as-paint-data.md)),
not as wgpu or egui types. `moho_render_api::UiFrame` holds `pixels_per_point`, texture
deltas (`UiTextureSet` before drawing, `UiTextureId` frees after) and `UiMesh`es
(clipped, textured triangle lists of `UiVertex`, in points). A game implements
`UiFrameSource` (`flagstone_ui`'s `EguiAdapter` and `moho_ui_shell`'s `UiShell` map egui tessellation through `moho_ui_shell/src/paint_map.rs`)
and registers a `UiSource` with `RendererBackend::set_ui_source`; the
renderer pulls `Option<UiFrame>` once per frame with the surface size. Several sources reach
the one slot through `moho_ui_shell::UiLayers`, which merges them in order, later on top. The adapter
consumes egui's `TexturesDelta`; `textures_set` keeps the order of partial updates
to one texture, so patches apply after the full upload they follow.

`moho_renderer::ui_pass` draws it over the finished scene, before `finish_frame`. The pure
logic (`scissor`, `build_draws`, texture bookkeeping) is separate from the wgpu half
(`ui_pass/gpu.rs`). Meshes with an empty scissor, no indices or an unknown texture are
skipped; a non-finite or non-positive `pixels_per_point` skips the whole frame. The
painter and `shaders/ui.wgsl` are a port of `egui-wgpu` 0.34 (unchanged through 0.36): premultiplied-alpha
blending, sRGB vertex colours, no custom paint callbacks.

## 8 Tunables

| Setting | Where | Notes |
|---|---|---|
| Shadow quality 0–4 | `graphics.shadow_quality`, `r_shadow_quality`, Video tab combo | Off/Low/Med/High/Ultra; picks a `ShadowTier` ([§9](#9-cascaded-shadows)); applied at start and on settings save via `RenderRequest::ShadowQuality` |
| SSAO quality 0–4 | `graphics.ssao_quality`, `r_ssao_quality` | Samples 0/4/8/16/32 |
| Brightness 0.5–2.0 | `graphics.brightness`, Video tab slider | Linear exposure multiplier into the tone-map pass; a bias on the adapted exposure while auto-exposure is on (`RendererBackend::set_brightness`, `brightness_exposure`); clamped, NaN gives 1.0; applied at start by `apply_saved_render_settings` |
| Bloom 0–2 | `graphics.bloom`, `r_bloom <0-2>`, Video tab combo | Off/Low/High; applied at start by `apply_saved_render_settings` |
| Mirror detail 0–2 | `graphics.mirror_quality`, `r_mirror_quality <0-2>`, Video tab combo | Off/Half/Full ([§11](#11-reflective-planes)); `RendererBackend::set_mirror_quality`; flagstone saves it, searchlight applies the saved value at start and treats the console command as session-only |
| Reflections 0–2 | `graphics.reflections`, `r_reflections <0-2>`, Video tab combo | Off/Low/High screen-space reflections ([§5.3](#53-screen-space-reflections)); `RendererBackend::set_reflection_quality` |
| Tone map 0/1 | `r_tonemap <0\|1>` | `RendererBackend::set_tone_map`; session-only, on at start, not saved |
| Auto-exposure on/off | `graphics.auto_exposure`, console `r_auto_exposure <0-1>`, Video tab checkbox (`RendererBackend::set_auto_exposure`) | On at start; adapts exposure to the scene, Brightness biases it ([§5](#5-pass-order)) |
| Debug view | `r_debug_view <mode>` | `Lighting.params.y` |
| Scatter on/off | `r_scatter <0\|1>` (searchlight) | `ScatterLayer::set_enabled`; on at every launch, not saved ([§4](#4-submission)) |
| Scatter detail | `ScatterLayer::set_detail(ScatterDetail)`, from `[graphics] scatter_quality` ([prefs](../reference/prefs-format.md)) | Low, Medium, High (default), Ultra. The game places the field once at `ScatterDetail::PLACED_DENSITY_SCALE`; a level draws the lowest-ranked share of each cell (0.25, 0.375, 0.5, 1.0 of the placed pieces), so a lower level's pieces are a subset of the next one's, and changing level rebuilds nothing. Each level also sets its fade band (Low 20 to 30 m, Medium 30 to 45, High 40 to 60, Ultra 60 to 90), replacing `set_fade` |
| Scatter fade band | `ScatterLayer::set_fade`, `set_reference_fov` | Start and end in metres, default 40 to 60, stretched by the zoom of a narrower field of view; sent each frame through `RendererBackend::set_scatter_fade` into `Lighting.params.zw`, replacing a game's values there |
| View-height cut | `r_view_height <metres\|off>` | `Renderer::set_view_height`; sticky; cuts world, markers and shadows; the binary caps the cut ([below](#3-cut-face-caps)) |
| Cascade map size | 1024 / 2048 / 4096 / 8192 by tier | `ShadowTier::map_size` (`shadow/tier.rs`), clamped to the device's `max_texture_dimension_2d`; per layer, 6 layers |
| Shadow distance | `SHADOW_DISTANCE` = 1000 (maximum and default; `RendererBackend::set_shadow_distance` lowers it, limited to `(0, SHADOW_DISTANCE]`) | `shadow.rs` |

CPU↔GPU struct layouts: [GPU ABI](../reference/gpu-abi.md).

## 9 Cascaded shadows

The sun casts four cascades and the moon two, one layer each of a square depth array
(`CASCADE_LAYERS` = 6, sun layers first) whose side comes from the quality tier. `update_shadow_matrices` (`render_ops/shadow_ops.rs`)
runs each frame in `begin_frame`: it reads the camera shape from the `Lens` and
surface aspect (`CameraFrustum`, `shadow/cascades.rs`), splits `near..shadow distance` with a
log/uniform blend (`practical_splits`, `SPLIT_LAMBDA`), fits an orthographic light view
around each slice's bounding sphere (`fit_cascade`) and uploads one `ShadowGpu` block.
Casters up to `CASTER_REACH` metres toward the light land in a cascade's map. The fragment
shader picks a cascade by view depth along `camera_forward` and blends into the next over
the last `CASCADE_BLEND` fraction of a slice. `r_debug_view 8` tints fragments by cascade.
Acne is prevented by a normal offset, not a large depth bias: the lookup position moves
along the geometric normal by `NORMAL_OFFSET_TEXELS` (2) texels of the cascade looked up,
scaled by sin θ to the light, and the hardware bias stays at slope 1.0 with no clamp (one
clamp per pipeline could not suit cascades whose texels differ 18-fold).
Quality is a `ShadowTier` (`shadow/tier.rs`, no GPU types): level 0 Off, 1 Low, 2 Medium,
3 High, 4 Ultra; an out-of-range level is Medium; the renderer starts on High. The tier sets
the map side (Low 1024, Medium 2048, High 4096, Ultra 8192, clamped to the device limit,
Off 1) and the filter radius in texels (0, 1, 1, 2, 3). `ShadowSystem::set_tier`
recreates the array, its views and the sampling bind group only when the clamped side
changes, so it runs between frames. Off renders no shadow layers and writes shadow
distance 0 to `ShadowGpu.metadata.x`. The cascade fits use the allocated side for texel
snapping.
`shaders/shadow_filter.wgsl` does the lookup: a tent-weighted (2r+1)² grid of hardware
2×2 comparisons at whole-texel offsets, the same pattern for every pixel so edges do not
crawl, with each tap's reference depth moved along the receiver plane's depth gradient to
avoid acne. High and Ultra instead run `shadow_pcss`: a blocker search over a Vogel disc
of the tier's widest penumbra radius (`ShadowTier::pcss_params`: 16 blocker and 32 filter
taps at radius 6 on High, 24 and 48 at 7 on Ultra) finds the mean blocker depth, an
orthographic depth is linear so `ShadowGpu.depth_range` turns the blocker-to-receiver gap
into metres, and the penumbra radius `gap * tan(light angular radius) / texel_world` is
clamped between the tier's fixed radius and its widest. The same Vogel pattern is used for
every pixel. The widest radius plus the bilinear footprint and normal offset must fit
`FILTER_MARGIN_TEXELS`; a test keeps them in step. Low and Medium keep the fixed grid.
A light below `MIN_SHADOW_LIGHT_INTENSITY` skips its cascades. The fits are plain
functions over `glam` types and run without a GPU.

## 10 Effects

Effects are engine-owned presentation state; a streak is started, placed and ended by handle
([ADR-0031](../../_todo/adr/0031-effects-are-engine-presentation-state-placed-by-handle.md)).
`moho_renderer::Effects` (`moho_renderer/src/effects.rs`, reached via `Scene::effects_mut`)
issues an `EffectHandle`, monotonic and never reused; a stale, unknown or inert handle is ignored.
Three kinds share one live store, cap and unshadowed draw: the streak (a tracer, placed by
handle), the flash and the mark (both fire-and-forget).

### 10.1 Streak

- `begin_streak(StreakStyle)` starts it; `place_streak(handle, head, heading)` sets its head
  every frame, already interpolated by the game; `end(handle)` starts the fade.
- A streak not placed in a frame and not ended is skipped that frame. One past
  `StreakStyle::max_age` fades as if ended, so a forgotten `end` does not leak.
- Fade tapers the width linearly over `StreakStyle::fade`; draws are opaque.

### 10.2 Flash and mark

- `flash(at, roll, FlashStyle)` draws a star at a point, turned to the eye each frame and
  shrinking to nothing over `FlashStyle::lifetime`.
- `mark(at, normal, roll, MarkStyle)` lays a quad on a surface, lifted off it by a small
  offset against z-fighting, at full size until the last `MarkStyle::fade` of its lifetime.
- Neither returns a handle; the engine drops them when their lifetime is up. A malformed
  spawn (non-finite point, roll or size, size not positive, zero lifetime, and for a mark a
  zero or non-finite normal) is refused.
- At the cap a spawn drops the oldest flashes and marks to make room; it is refused,
  dropping nothing, when streaks alone fill the cap.

### 10.3 Shared behaviour

- `advance(dt)` ages effects by frame time, not sim time, so pause and time scale do not slow them.
- `set_quality(0..=4)` sets the live cap (0/32/64/128/256); at the cap `begin_streak` returns an
  inert handle, lowering keeps live effects, 0 clears them. A game hands the saved
  `effects_quality` pref to it on start and on apply.

`Scene::render` calls `Effects::draw` first: each effect becomes one placement of a shared
built-in mesh (kite for streaks, star for flashes, quad for marks), uploaded on first use under
`EFFECT_MESH_IDS_FROM` (kite), `+ 1` (star) and `+ 2` (quad) (`u64::MAX - 63` up is reserved; games keep their ids below it). Streaks and
flashes are turned to face the camera eye; a mark keeps its surface orientation. Placements go through
`WorldMeshes::place_unshadowed` and reach the backend via `RendererBackend::enqueue_unshadowed_draw`
(default: `enqueue_draw`). In the renderer the draw key has `passes = Passes::MainOnly`, so
`render_shadow_passes` skips it and the main pass draws it. A second camera sees a streak or flash
turned toward the first eye.

## 11 Reflective planes

A game declares a flat rectangle the engine draws reflecting the scene
([ADR-0020](../../_todo/adr/0020-reflective-planes-are-an-engine-seam.md)).
`moho_render_api::ReflectivePlane` holds a `ReflectiveKind` (`Mirror` or `Water(WaterLook)`), `origin`, unit `normal`
facing the viewer, unit `up` in the plane and `half_extents` (along `up x normal`, then `up`).
The fields are private and read through accessors; `ReflectivePlane::new` is the only way to
build one and refuses non-finite values, non-unit or skewed axes and non-positive
extents, and a water kind whose `WaterLook` fails `WaterLook::validate` (`ReflectivePlaneError`).
`WaterLook` carries the shallow and deep tints (linear RGB, 0 to 1), `clarity` and `shore_fade` (metres,
positive), `ripple_strength` (0 to 1), `ripple_scale` (metres, positive) and `ripple_speed`; its
`Default` is the shipped look. A `ReflectivePlaneId` is the game-chosen key.
`moho_renderer::ReflectivePlanes` (reached via `Scene::reflective_planes_mut`) holds the live set
in id order: `upsert`, `remove`. Planes persist until removed, and the game supplies no mesh for
the surface. The engine applies no bias, so a game places a mirror slightly in front of its wall.

Each frame `Renderer::submit_frame` picks the planes that get a planar pass (`planar/select.rs`,
`select_planes`, `nearest_visible`): the camera must be in front of the plane and the rectangle not
wholly outside one frustum side. The nearest `MAX_PLANAR_PASSES` (2) win, mirrors and water sharing
the cap. Quality Off selects none; a visible mirror or water surface then shows the sky along
the reflected view vector.

Per selected mirror, `PlanarSystem` (`planar/mod.rs`) owns one slot: an `Rgba16Float` colour and a
depth target (half the surface size at Half, full at Full, recreated on resize or quality change),
a mirrored camera and a surface uniform.

- The camera is the main view times the Householder reflection across the plane
  (`planar/math.rs`). The projection takes the plane as an oblique near plane (Lengyel, adapted to
  the infinite reversed-Z projection), so geometry behind the mirror is clipped.
- The pass (`render_ops/planar_pass_ops.rs`) draws the skybox and the frame's pending draws with
  the main pipeline's mirrored variant (clockwise front faces, since reflection flips winding, and
  the colour-only `fs_planar` entry point), the frame's shadow maps and the view-height cut. It
  draws what the main view draws and what it leaves out (`Passes::HiddenInMainView`). It draws no markers, UI or other mirrors, takes no
  screen AO (a 1x1 white texture is bound) and does not recurse.
- After the main pass and the screen-space reflections, `planar/surface.rs` draws each rectangle over the main colour, depth-tested
  and writing the main depth, from `PlaneSurfaceGpu` ([GPU ABI](../reference/gpu-abi.md)); the
  vertex shader expands it to six vertices and `shaders/mirror_surface.wgsl` samples the slot's
  texture at the fragment's screen position.
- Dynamic lights are culled once per frame against the main view and every selected planar view
  together (`lights.rs`), so a light visible only in a reflection is kept.

Water (`planar/water.rs`, `WaterSystem`) draws every visible water plane, at any mirror quality, after
the mirror surfaces. When any is visible the pass first copies the HDR colour and the depth (a frame
without water pays for no copy), then draws each plane as a quad over the colour, depth-tested
against the live depth (read-only, no write) while sampling the copies, from `WaterSurfaceGpu` ([GPU ABI](../reference/gpu-abi.md))
and `shaders/water_surface.wgsl`. The shader bends the bottom through moving ripples, absorbs light
by the thickness of water behind the surface (rebuilt from the depth copy), mixes the planar
reflection (or the sky when the plane got no pass) by Fresnel and fades in over `shore_fade`. There is
one bind group per planar slot, rebuilt on resize or quality change. A game that declares water calls
`ReflectivePlanes::advance(dt)` once per frame beside `effects_mut().advance(dt)`; the store wraps the
clock at `RIPPLE_PERIOD` so it stays precise over long sessions, and `Scene::render` forwards it to the
renderer.

Searchlight declares one mirror per `mirror_NN` level marker and one water surface per `water_NN`
marker (`searchlight/src/arena.rs`; position,
`rotation * Z` as normal, `width` and `height` extras; water takes `WaterLook::default()`) under the marker's index
([Searchlight architecture](../searchlight/architecture.md)).
