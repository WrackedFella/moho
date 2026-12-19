#!/usr/bin/env bash
# Fails unless rapier3d and parry3d both resolve with the enhanced-determinism feature,
# which keeps their float math bit-identical across platforms (replays and lockstep depend
# on it). Reads `cargo metadata --format-version 1`; if MOHO_PHYSICS_METADATA names a file,
# reads that JSON instead (the self-tests point it at fixtures). Prints each failing crate
# name to stderr.
set -euo pipefail

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    meta="$(<"$MOHO_PHYSICS_METADATA")"
else
    meta="$(cargo metadata --format-version 1)"
fi

missing="$(jq -r '
    . as $m
    | ["rapier3d", "parry3d"][] as $crate
    | select(
        [ $m.packages[] | select(.name == $crate) | .id ] as $ids
        | [ $m.resolve.nodes[]
            | select(.id as $id | $ids | index($id))
            | .features | index("enhanced-determinism") != null ]
        | (length == 0) or (all | not))
    | $crate' <<<"$meta")"

if [[ -n "$missing" ]]; then
    while IFS= read -r crate; do
        echo "physics-features: $crate lacks enhanced-determinism" >&2
    done <<<"$missing"
    exit 1
fi

echo "physics-features: OK"
