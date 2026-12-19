#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include
# enhanced-determinism, which keeps the physics step off the platform math library.
# `cargo deny` bans features but cannot require them, so this check reads
# `cargo metadata`. If MOHO_PHYSICS_METADATA names a file, the metadata is read from
# it instead of from cargo (the self-test points it at a fixture).
set -euo pipefail

feature="enhanced-determinism"
metadata="$(mktemp)"
trap 'rm -f "$metadata"' EXIT

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    cp "$MOHO_PHYSICS_METADATA" "$metadata"
else
    cargo metadata --format-version 1 --locked --all-features >"$metadata"
fi

status=0
for crate in rapier3d parry3d; do
    enabled="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        . as $m
        | [$m.packages[] | select(.name == $crate) | .id] as $ids
        | [$m.resolve.nodes[] | select(.id as $id | $ids | index($id)) | .features[]]
        | index($feature) != null' "$metadata")"
    if [[ "$enabled" != "true" ]]; then
        echo "check-physics-features: $crate does not enable $feature" >&2
        status=1
    fi
done

if [[ "$status" -eq 0 ]]; then
    echo "physics features: OK"
fi
exit "$status"
