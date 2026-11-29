## wiki/searchlight/architecture.md

Section: 8 Posture

## 8 Posture

Lean is the one posture so far. `searchlight_rules::posture` owns the rules: `LeanSide`, `LeanTuning`
(`shift` metres, `roll` radians, `blend_seconds`, `speed_factor`; set in `tuning::tuning`), `LeanReach`
(room for a full lean on each side, each in `[0, 1]`) and `Lean`, the signed amount in `[-1, 1]` (negative
left). `Lean::step` blends the amount toward the wanted side by `dt / blend_seconds`, held within the reach;
a `blend_seconds` not above zero snaps.

Flow per tick:

1. `SearchlightGame::command` resolves the held side with `input::resolve_lean`: a side pressed this tick wins
   (right on a same-tick tie), else the previous side while still held, else whichever side is held. It is
   carried as `SearchlightCommand::lean`, `None` while the console or a menu captures input.
2. `SearchlightSim::tick` scales walking speed by the resolved `MovementSpeed`, where a held `lean` is a
   `Stance` scale of `speed_factor` in the stat layer ([load and stats](#11-load-and-stats)), then `step_lean`
   blends `player_lean`. Reach is the lesser of two limits per side. The first is one level ray per side from
   the upright eye. The second is body room, computed only for the side wanted or held (the other side is
   `1.0`; with no lean wanted and none held the reach is `LeanReach::FULL`): `SearchlightSim::body_room`
   samples a grid of points across the outer face (the lean side) of the upright head, torso and arm
   volumes, no more than `SAMPLE_SPACING` (4 cm) apart in height and depth with the face's edges
   included, about 150 points in all. For each it casts a ray from the player's centre line toward the
   lean side at the point's fully leaned height and depth, as far as the point travels plus
   `PART_CLEARANCE` (`sample_limit`). It passes them as `RoomCorner`s to `lean_room`, which returns the
   largest amount at which no point has crossed its limit. A point's limit is the near face of the wall
   that ray strikes (less `PART_CLEARANCE`), but only when the wall is thin: a second ray, cast back
   out of the wall square to the struck face from `THIN_WALL_MAX` (0.3 m) behind the strike point,
   meets the wall's far face. Square to the face, so a wall met at an angle reads its own thickness. The
   test is made from the near face, so a point whose full-lean position would end inside a thin wall is
   still held short; a thicker wall is left to the eye ray. So a thin wall or a post narrower than a
   body part holds the lean short and no part of the leaned body pokes through it, and the lean grows
   back when the player steps away.
3. The player's eye (`SearchlightSim::player_eye`) is the upright eye shifted along the player's right by
   `lean * shift`. The player's shots leave from it, after the lean has stepped that tick.
4. The hit volumes follow the lean. `leaned_parts` returns one `PartOffset` per part in `BodyPart::ALL`
   order: head, torso and arms roll rigidly by `lean * roll` about the hip pivot, then slide sideways so the
   head centre sits `lean * shift` to the player's right (`BODY_RIGHT`, `-X` in the body frame, which faces
   +Z at yaw 0); the legs stay. The sim keeps the upright volumes and a leaned copy, and when the lean
   changes lays the offsets over the upright set (`lean_volumes`) and replaces the player's hit volumes in
   the physics world, so shots from enemies hit the leaned body. While the lean is not upright a seventh
   volume (`hip_piece`), tagged torso, spans the hip band that the shifted torso and arms leave open above
   the legs, so a shot cannot pass through the gap.
5. Enemy aim and sight use the leaned body: the aim point is the centre of the configured aim part
   (`leaned_centre`), and an enemy sees the player when a ray from its eye toward the player's leaned eye,
   leaned head centre or leaned torso centre first strikes the player.

The lean is blended between the last two ticks at draw time like the player's position; `SearchlightGame::frame`
shifts the eye with `lean_offset` and rolls the view by `lean * roll` through `rolled_view_matrix`. A restart
resets the previous lean so the first frame is upright.
