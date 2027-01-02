# 0020 — Reflective planes are an engine seam

**Status:** Accepted (Justin, 2026-11-30; extends [0010](0010-world-geometry-is-a-mesh-contract.md) and [0012](0012-engine-crate-map-for-m2.md)); amended by [0048](0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md): reflection passes skip scatter; amended by [0052](0052-a-placed-mesh-can-be-left-out-of-one-view.md): reflections also draw what their view leaves out. Amended 2026-12-21 (Justin): ENG-F31-03 adds `ReflectiveKind::Water(WaterLook)` and the three seam changes in Consequences; the Decision is unchanged.

**Applies to:** `moho_render_api/src/reflective_plane.rs`, `moho_renderer/src/reflective_planes.rs`, `moho_renderer/src/planar/**`, `shaders/mirror_surface.wgsl`, `shaders/water_surface.wgsl`, `shaders/reflection.wgsl`

## Context

ENG-F31 gives both games mirrors and water. A planar reflection needs the plane, its
extent and its kind, which a mesh does not carry and which detecting from mesh geometry
would make fragile. ADR-0010 makes world geometry a mesh contract keyed by a game-chosen
id; ADR-0012 lists the engine's public seams and makes adding one an ADR-level change,
because ENG-F5's split gate is checked against that list.

## Decision

- Seam 12, **reflective planes** (`moho_render_api::ReflectivePlane`): a game declares a
  flat rectangle (centre, unit normal, unit up, half extents) with a kind (`Mirror`; ENG-F31-03
  adds `Water` with its look) under a game-chosen `ReflectivePlaneId`, with add, replace and remove, through
  `Scene::reflective_planes_mut`. The engine draws the rectangle itself and renders the
  scene reflected in it; the game supplies no mesh for the reflective surface.
- The engine renders at most a fixed number of planes per frame, nearest first; a plane
  the camera is behind or cannot see costs nothing. Detail (off, half, full resolution) is a
  player setting, `[graphics] mirror_quality`, surfaced in the Video tab and `r_mirror_quality`.
- Reflection passes draw what the main pass draws (skybox, world meshes, actors) with this
  frame's shadow maps, honour the view-height cut, and draw no markers, UI or other
  reflective surfaces (one reflection level).
- Water at several heights is not a planar case; it falls to screen-space reflection (ENG-F31-02).

## Consequences

- ENG-F5's "no engine API change" check includes seam 12.
- A game places a mirror slightly in front of the wall it hangs on; the engine applies no bias.
- Non-rectangular reflective surfaces are a seam extension (a polygon in the plane);
  mirrors within mirrors and per-plane resolution are renderer additions behind the same
  declaration. None changes a call site.
- Amended 2026-12-21: `ReflectiveKind::Water(WaterLook)` joins the seam, `WaterLook` carrying
  the tints, clarity, shore fade and ripple values of one surface (`#[non_exhaustive]`, so
  later fields break no game). It opens three one-way doors: `ReflectivePlanes::advance(dt)`,
  which every game that declares water calls once per frame to move the ripple clock;
  `ReflectivePlaneError::BadWaterLook`, a new variant on a `#[non_exhaustive]` error; and
  `ReflectiveKind` losing `Eq` because `WaterLook` holds `f32` (it keeps `PartialEq`, and
  never derived `Hash` or `Ord`).
- Cost: one more contract type, two render-target slots and a mirrored main pipeline in the renderer.
