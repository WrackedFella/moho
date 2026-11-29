## wiki/searchlight/architecture.md

Section: 8 Posture

## 8 Posture

Lean and stance are the postures; stance has [its own section](#14-stance), and a lean works in every stance. `searchlight_rules::posture` owns the lean rules: `LeanSide`, `LeanTuning`
(`shift` metres and `roll` radians of a full lean standing or crouched, `prone_shift` and `prone_roll` of a full lean prone, `blend_seconds`, `speed_factor`; set in `tuning::tuning`), `LeanReach`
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
   samples a grid of points across the outer face (the lean side) of the posed head, torso and arm
   volumes (the body as its stance and leg pose it now, `posed_volumes`; the upright set while standing), no more than `SAMPLE_SPACING` (4 cm) apart in height and depth with the face's edges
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
   the lean's shift in the stance the body is in. The player's shots leave from it, after the lean has stepped that tick.
4. The hit volumes follow the lean. `leaned_parts` returns one `PartOffset` per part in `BodyPart::ALL`
   order: head, torso and arms roll rigidly by the lean's roll about the hip pivot, then slide sideways so the
   head centre sits the lean's shift to the player's right (`BODY_RIGHT`, `-X` in the body frame, which faces
   +Z at yaw 0); the legs stay. The sim keeps the upright volumes and a leaned copy, and when the lean
   changes lays the offsets over the upright set (`lean_volumes`) and replaces the player's hit volumes in
   the physics world, so shots from enemies hit the leaned body. While the lean is not upright, or the
   body is posed (crouched or mid-leg, [§14](#14-stance) item 7), a seventh
   volume (`hip_piece`), tagged torso, spans the hip band that the shifted torso and arms leave open above
   the legs, so a shot cannot pass through the gap.
5. Enemy aim and sight use the leaned body: the aim point is the centre of the configured aim part
   (`leaned_centre`), and an enemy sees the player when a ray from its eye toward the player's leaned eye,
   leaned head centre or leaned torso centre first strikes the player.

Stance sets the lean's numbers. Crouched, a lean is a standing lean: the same shift and roll, laid
over the crouched volumes. Prone, a full lean slides head, torso and arms
`prone_shift` (0.2 m) sideways without rolling the volumes, and rolls the drawn view and the drawn
rifle by `prone_roll` (6 degrees). `LeanTuning::view_in` and `body_in` give the shift and roll for the view
and for the volumes, blended by the leg fraction through a stance leg (`SearchlightSim::lean_view_tuning`
and `lean_body_tuning`), so a lean held through a crouch or prone leg changes smoothly. The eye, the
body-room samples, the muzzle roll and the leaned volumes read these in the sim, and the game draws the eye, the
view roll and the held rifle from `lean_view_tuning`, so the drawn view, the shots and the hit volumes agree. Body room
samples the posed volumes with the pivot `lean_volumes` rolls about, so a thin post or plank is measured against the
parts of the body as it lies or crouches, not the standing ones.

The lean is blended between the last two ticks at draw time like the player's position, and so is the view tuning's
shift and roll (`SearchlightGame::frame_view` keeps the tuning of the tick before): the frame
shifts the eye with `lean_offset` and rolls the view by the lean's roll in the drawn stance through `rolled_view_matrix`. A restart
resets the previous lean and tuning so the first frame is upright.

Section: 12 Held body

## 12 Held body

The player sees a rigged, headless humanoid (`body::PLAYER_BODY`) holding the rifle (`body::RIFLE`) with its magazine (`body::MAGAZINE`). Which clip plays and how far the body pitches are rules in `searchlight_rules::held_body`: `held_clip` (walk at or above `HeldBodyTuning::walk_from` m/s of horizontal speed, else idle), `body_pitch` (the view pitch clamped to `up_limit` and `down_limit`) and `pin_offset` (the horizontal move that puts the head bone under the eye, never vertical). The numbers are `tuning::SHIPPED_HELD_BODY`, carried as `SimConfig::held_body`.

1. `launch::load_held_models` loads the three models once at start, runs `body::check` on the body and `HeldModels::check` for the points the rifle is placed by (body `hold_r`, rifle `grip_r` and `magazine`, magazine `attach`), and refuses the start naming the file. `main` hands the body to the mode (`ArenaMode::with_player_body`, then `SearchlightSim::with_player_body`) and the models to the game (`SearchlightGame::with_held_body`). A sim without a body has no pose and a game without models draws none.
2. The clip playback (`Animator`) is simulation state ([ADR-0039](../../_todo/adr/0039-clip-playback-is-simulation-state.md)). Each tick the sim advances it before the commands, then `pose_player_body` plays the clip for the moved player's ground speed (`fp_body::play_for_speed`, `rifle_idle` or `rifle_walk`, switching only on a change) and sets the aim pitch, shared over the spine bones the body has (`fp_body::aim_chain`). A restart keeps the body and starts it idle.
3. A frame never writes back: `fp_body::frame_pose` poses a clone of the sim's animator at the drawn pitch through the body's limit, lays the drawn lean over the upper body ([posture](#8-posture)), rolling and sliding it as the view does (the hit volumes of a prone body slide without rolling; the drawn rifle follows the view), with the view's shift and roll of the stance the player is in (`SearchlightSim::lean_view_tuning`), so the rifle in the hand rolls with the view, and pins the body so its head bone sits `HeldBodyTuning::eye_ahead` back from the drawn eye along the view's level part (`head_spot`; the eye is ahead of the skull, which keeps the shoulders out of the view) (`Drawn`: yaw, pitch, eye, feet, lean). `SearchlightGame` uploads the models under mesh ids from `HELD_MESH_BASE`, and each frame places the skinned body with its joint palette and the rifle in the hand with the magazine in it.
4. `fp_body::bob_check` runs a body through a scripted walk, lean and head bob and reports a `BobFault` when drawn skin the widest view (90 degrees vertical at 21:9, rolled like the drawn view) can see comes nearer the eye than `fp_body::SKIN_CLEARANCE` (a little past the near plane, so the view never cuts the body open; a triangle counts by a vertex on screen or by crossing that depth on screen), a bone stretches from its rest length to its parent (`spine_01`, the seam the lean slides off the pelvis, may open by at most the lean's shift), or the head leaves its spot just behind the eye.
