# 0052 — A placed mesh can be left out of one view

**Status:** Accepted (Justin, 2027-01-02); amends [0020](0020-reflective-planes-are-an-engine-seam.md): reflections also draw what their view leaves out; amends [0046](0046-a-characters-view-is-read-from-its-posed-body.md) rule 5: the engine gains one per-view choice, made per placement

**Applies to:** `moho_renderer/src/types.rs`, `moho_renderer/src/world_meshes.rs`, `searchlight/src/game/staging.rs`

## Context

In first person the camera sits inside the player's head, so Searchlight draws a body without one. Mirrors, water and shadows draw that same body, so the player's reflection has no head ([#1736](https://github.com/WrackedFella/moho/issues/1736)). Two accepted rules stand in the way:

- [ADR-0020](0020-reflective-planes-are-an-engine-seam.md): a reflection draws what the main view draws.
- [ADR-0046](0046-a-characters-view-is-read-from-its-posed-body.md) rule 5: the engine adds no per-view visibility flags.

Alternatives:

- **A second, whole body for reflections only.** It is skinned and drawn a second time every frame, and it must match the first body exactly.
- **A "hidden" flag on the mesh or the character.** Characters share meshes, so it would hide other players' heads too.

## Decision

1. **A game may leave a placed mesh out of one view.** That view doesn't draw it. The view's own mirrors, water reflections and shadows do, and so does every other view.
2. **The choice belongs to one placement and lasts one frame,** as placements do ([ADR-0025](0025-world-meshes-are-placed-per-frame.md)). It is never a property of a mesh, a model or a character. The game makes it, for any number of meshes; the engine leaves nothing out by itself.
3. **Other players always see the head.** Each machine leaves out only the head its own player is looking out of. It places every other character's head as usual, and its own too when the view is not through that character's eyes.
4. **It is presentation only.** No simulation rule reads it, and it is in no command, save or network message.
5. **There may be more than one view.** A placement is left out of a named view. Today the only one is the main view. A view added later (a second player's half of the screen, a spectator, a camera feed) draws everything that isn't left out of that view by name.

## Consequences

- The player's reflection and shadow get a head for the cost of its few small meshes. A helmet or hair can be placed the same way.
- The rest of ADR-0020 and ADR-0046 stands. Scatter still isn't in reflections ([ADR-0048](0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md)).
- Screen-space reflections, such as a glossy floor, can only repeat what is on the screen, so they never show a mesh the view leaves out. They couldn't show the player's head before either.
- A mirror shows the body as it was placed this frame. In first person that is the body fitted to the eye ([ADR-0050](0050-in-first-person-the-eye-leads-and-the-drawn-body-follows.md) rule 3), not the one partners see.
- The reverse, a mesh drawn in one view and nowhere else (separate first-person arms), is not decided here and still needs its own ADR. Skinned meshes can be added when a game needs them.
- The card that adds a second view also adds the way to name it. Placements made for the main view don't change.
