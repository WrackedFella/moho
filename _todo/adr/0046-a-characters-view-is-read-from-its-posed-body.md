# 0046 — A character's view is read from its posed body

**Status:** Accepted on merge of this ADR's PR (approved by Justin 2026-11-29; applied by ENG-F56 [#1199](https://github.com/WrackedFella/moho/issues/1199)); amended by [0050](0050-in-first-person-the-eye-leads-and-the-drawn-body-follows.md) and [0052](0052-a-placed-mesh-can-be-left-out-of-one-view.md)

**Applies to:** `searchlight/src/fp_body/**`, `searchlight/src/game/staging.rs`, `searchlight/src/held_pose.rs`, `searchlight/src/aim.rs`, `searchlight/src/player.rs`

## Context

Searchlight draws one headless body and moves it so its head bone sits under the camera
(`fp_body::frame_pose`, `head_spot`, `pin_offset`). The camera's eye comes from the capsule
(`player_eye`) and drives the sim: the aim ray, the muzzle, the eye-to-muzzle wall check and
enemy sight all start there. Because the body follows the camera, looking down slides the
body forward until the eye is at the skull's centre, over the chest .

Justin chose a full body with the view taken from it (Tarkov, Arma, DayZ), and a third-person
swap as an engine capability, 2026-11-29. Pose is already sim state ([ADR-0039](0039-clip-playback-is-simulation-state.md)), so the eye
can come from it deterministically. Both lines have a first-person character view
(Searchlight; Flagstone possession), so the rule is engine-wide.

Alternatives: keep body-follows-camera and push the camera forward by pitch in presentation
only (screen and shot disagree by about 1.7° at 5 m, and partners see a head that isn't where
the owner looks from); split rigs with a viewmodel (two animation sets that drift, owner's
arms differ from what partners and the shadow show).

## Decision

1. A character's eye is a function of its tick pose: a named pivot node plus an offset
   turned by the view angles. The body is never moved to meet a camera.
2. The sim's eye (aim origin, muzzle base, sight) is that function on the sim's pose, with no
   per-player view setting applied. Head bob share, FOV and the choice of view change only
   what is drawn.
3. View rotation comes from the view angles the commands carry, plus the sim's lean roll;
   never from a bone's rotation.
4. Every other view (third person, observer, strategy) reads sim state and moves no sim fact.
   Shots still resolve from the sim's eye.
5. Which meshes a view draws is the game's per-frame placement ([ADR-0025](0025-world-meshes-are-placed-per-frame.md)); the engine adds no
   per-view visibility flags.
6. The renderer builds the view projection from FOV, aspect and near; games do not build
   projection matrices.

## Consequences

- Looking down moves the eye forward over the chest, and owner, partners and shadow see one
  body. Clip authoring gains first-person framing rules (the walk clip's head motion is what
  the owner feels), recorded in `wiki/searchlight/model-requirements.md` by the FPS lane. 0 % head bob is no head motion (Justin, 2026-11-29), and Searchlight's procedural bob goes once clips drive the head.
- Each player's body is posed every tick in the sim, not only per frame; at four players this
  is a handful of skeleton evaluations a tick.
- Searchlight retires `head_spot` and `pin_offset`, lays lean onto the sim pose instead of the
  drawn one, and its eye height follows the clip (crouch lowers it). `check_body`'s eye-height
  rule becomes the guard that the rest pose matches the capsule.
- The drawn eye differs from the sim's eye by the head bob only, as today.
- Moving the projection into the renderer touches every game call site once (seven today) and
  lets the depth convention change (reversed-Z) without the games knowing.
- A viewmodel (separate first-person draw with its own FOV) is not ruled out, but needs a new
  ADR, because rule 5 gives the renderer no per-view draw class.
