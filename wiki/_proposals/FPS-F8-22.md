## wiki/searchlight/architecture.md
Section: 12. Held body, step 1 (the numbered item beginning "`launch::load_held_models`")
1. `launch::load_held_models` loads the three models once at start, runs `body::check` on the body and `HeldModels::check` for the points the rifle is placed and held by (body `hold_r` and `hold_l`, rifle `grip_r`, `grip_l` and `magazine`, magazine `attach`), and refuses the start naming the file. `main` hands the body to the mode (`ArenaMode::with_player_body`, then `SearchlightSim::with_player_body`) and the models to the game (`SearchlightGame::with_held_body`). A sim without a body has no pose and a game without models draws none.

## wiki/searchlight/architecture.md
Section: after 12. Held body, step 4 (the `bob_check` item)
5. `fp_body::bore_check` plays the rifle clips of the body through their loops at level pitch and reports a `BoreFault`. On `rifle_idle`, `rifle_walk` and the gait clips the body has (`rifle_jog_slow`, `rifle_jog`, `rifle_run`) it checks that the bore stays within `BORE_TOLERANCE_DEGREES` of the view (`OffView`) and the muzzle moves no more than `MUZZLE_SWAY` within a clip. On those clips and the crouch clips the body has (`rifle_crouch_idle`, `rifle_crouch_walk`) it also checks that the left hand's `hold_l` stays within `GRIP_TOLERANCE` of the rifle's `grip_l` (`HandOffGrip`). `rifle_idle` and `rifle_walk` are required; the other clips are checked only when present. Low-ready, raise and lower are not checked.

## wiki/searchlight/architecture.md
Section: 12.1 Enemy bodies (the sentence "`HeldModels::check` also requires `hold_r` on the full body.")
`HeldModels::check` also requires `hold_r` and `hold_l` on the full body.
