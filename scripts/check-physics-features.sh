#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# so the physics step never calls the platform math library. `cargo deny` bans features
# but cannot require them. If MOHO_PHYSICS_METADATA names a file, the `cargo metadata`
# JSON is read from it instead of running cargo (the self-tests point it at fixtures).
set -euo pipefail

feature="enhanced-determinism"
crates=(rapier3d parry3d)

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(cat "$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1 --all-features)"
fi

status=0
for crate in "${crates[@]}"; do
    has="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        [.packages[] | select(.name == $crate) | .id] as $ids
        | [.resolve.nodes[] | select(.id as $id | $ids | index($id)) | .features[]]
        | index($feature) != null' <<<"$metadata")"
    if [[ "$has" != "true" ]]; then
        echo "check-physics-features: $crate does not enable $feature" >&2
        status=1
    fi
done

[[ $status -eq 0 ]] && echo "physics-features: OK"
exit "$status"
