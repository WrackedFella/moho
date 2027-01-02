# 0049 — Painted ground is weight maps in the level file, read one way for looks and growth

**Status:** Accepted (Justin, 2026-12-27; ENG-F57 [#1602](https://github.com/WrackedFella/moho/issues/1602)); extends [0012](0012-engine-crate-map-for-m2.md) (scene import carries paint; seam 14, ground looks) and [0048](0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md) (scatter rules match painted grounds). Amended 2027-01-02 (Justin): looks also cover unpainted level surfaces that stay still ([ENG-F58](https://github.com/WrackedFella/moho/issues/1856))

**Applies to:** `moho_level/src/image.rs`, `moho_level/src/mesh.rs`, `moho_level/src/scatter/**`, `moho_level/src/loaded.rs`

## Context

One material per face gives ground hard edges and a single scatter density per ground
([#1589](https://github.com/WrackedFella/moho/issues/1589)). A designer needs to paint where each
ground is, and the picture, the scatter and the baked cover must agree on the result. Drawing runs
on the GPU and growth on the CPU, so without one stated rule they drift apart. The paint comes out
of Blender's stock glTF exporter, and it decides where baked pieces stand, so it is level content
that the level hash has to pin. ADR-0012 makes a new or changed seam an ADR-level change.

## Decision

1. **The paint is in the level's glTF material.** A material whose extras hold `moho_grounds`, a list
   of 1 to 8 different names, is paint, and its images are weights and never colours.
   `baseColorTexture` holds grounds 1 to 4 in R, G, B and A, and `emissiveTexture` holds grounds 5
   to 8. Both use `TEXCOORD_1` and are PNGs with 8 bits per channel, embedded in the level. The
   reader ignores colour factors, texture wrap modes, channels no ground is named for, and an
   emissive image when 4 or fewer grounds are named.
2. **One read rule.** At a point: interpolate the paint UV, hold it at the image's border, blend the
   raw channel values between the four nearest pixel centres, then share them out. If the named
   channels add up to more than 1, each is divided by the sum. If they add up to less, the
   **first ground** takes the rest, so it is the base coat under every stroke. The weights always add
   up to 1, and the strongest ground is the first listed among equals.
3. **`moho_level` holds the reference.** Growth and ground-at-a-point call it. The shader follows the
   same rule, and may read smaller versions of the maps at a distance. Anything that shapes the edge
   further, such as ground heights, happens after the read, in drawing only, and never moves a piece.
4. **Broken paint refuses the level; lost paint is reported.** Paint the engine can't read is a load
   error naming the material. A material with no list whose base-colour image uses `TEXCOORD_1` loads
   unpainted and is reported to the game as possibly lost, because an ordinary texture can look the
   same. The game decides whether that is an error.
5. **Seam 14, ground looks.** The game says what each ground name looks like: a colour and, optionally,
   a repeating texture with its size in metres and a height map with its edge sharpness. The engine
   blends them by weight. A ground without a look shows a placeholder colour and is logged. Looks are
   presentation and never reach the sim.
6. **Scatter rules match ground names on painted meshes.** There, a rule's `material` is compared with
   the mesh's grounds instead of its material name, and the ground's weight scales the rule's density.
   Unpainted meshes match by material name, as before.
7. **Paint is fixed level content.** Nothing paints at run time.

## Consequences

- The FPS export writes this format. A change of meaning takes a new extras key, so exported levels keep
  the meaning they were painted with.
- ENG-F5's "no engine API change" check includes seam 14 and the level's paint types.
- Repainting changes the level hash and makes a bake stale. A weight map in a separate file would escape
  the hash, so it is refused.
- Paint may be read by the sim, because every peer holds the same level file. The read uses basic
  arithmetic only, so it needs nothing from `sim_math` (0043).
- Changing the read rule moves scatter and calls for re-bakes, so it takes a new ADR.
- Levels without paint load, draw, place, bake and hash as before.
- A weight map stays in memory at 4 bytes a pixel: 64 MiB at 4,096 px a side, 256 MiB at 8,192. A large
  map keeps detail by splitting its ground into several painted meshes.
- More than 8 grounds on one mesh needs a new image slot, and so a new ADR.
- *Amended 2027-01-02:* a look belongs to a surface name, painted or not, so level ground, walls and
  rock use the same looks as paint. The engine lays a look's texture from world position, so looks are
  for surfaces that stay still. An unpainted surface whose name has no look draws with its own material
  and is not reported. A look may gain optional settings, each off by default, without amending this
  ADR.
