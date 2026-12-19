#!/usr/bin/env bash
# Fails unless rapier3d and parry3d are resolved with `enhanced-determinism`, which keeps
# the physics step off the platform math library. `cargo deny` can ban a feature but not
# require one, so `just deny` runs this. Prints each crate missing the feature. If
# MOHO_PHYSICS_METADATA names a file, it is read as `cargo metadata --format-version 1`
# output instead of running cargo (the self-test points it at fixtures).
set -euo pipefail

feature="enhanced-determinism"
metadata="${MOHO_PHYSICS_METADATA:-}"
if [[ -n "$metadata" ]]; then
    json="$(cat "$metadata")"
else
    json="$(cargo metadata --format-version 1 --locked)"
fi

status=0
for crate in rapier3d parry3d; do
    has="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        [.packages[] | select(.name == $crate) | .id] as $ids
        | [.resolve.nodes[] | select(.id as $id | $ids | index($id)) | .features[]]
        | index($feature) != null' <<<"$json")"
    if [[ "$has" != "true" ]]; then
        echo "check-physics-features: $crate does not enable $feature" >&2
        status=1
    fi
done
[[ $status -eq 0 ]] && echo "check-physics-features: OK"
exit "$status"
