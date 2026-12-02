#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# which keeps the physics step off the platform math library. cargo-deny bans features but
# cannot require them, so this runs in `just deny`. If MOHO_PHYSICS_METADATA names a file,
# `cargo metadata` output is read from it instead of running cargo (the self-tests point it
# at fixtures).
set -euo pipefail

feature="enhanced-determinism"
metadata="${MOHO_PHYSICS_METADATA:-}"
if [[ -n "$metadata" ]]; then
    json="$(cat "$metadata")"
else
    json="$(cargo metadata --format-version 1)"
fi

status=0
for crate in rapier3d parry3d; do
    # A package id ends in "#<name>@<version>"; a path source's reads "/<name>#<version>".
    found="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        [.resolve.nodes[]
         | select(.id | test("[#/]" + $crate + "[@ #]|#" + $crate + "$"))
         | select(.features | index($feature))]
        | length' <<<"$json")"
    if [[ "$found" -eq 0 ]]; then
        echo "check-physics-features: $crate does not enable $feature" >&2
        status=1
    fi
done
[[ $status -eq 0 ]] && echo "physics-features: $feature on rapier3d and parry3d"
exit "$status"
