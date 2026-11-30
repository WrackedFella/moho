#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# which the replay and netcode work relies on for bit-identical physics across platforms.
# Cargo unifies features across the graph, so a dependency that pulls either crate in without
# the feature is caught here only through the resolved set. Prints the name of each failing
# crate. If MOHO_PHYSICS_METADATA names a file, `cargo metadata --format-version 1` output is
# read from it instead of running cargo (the self-tests point it at fixtures).
set -euo pipefail

feature="enhanced-determinism"

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(<"$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1)"
fi

failing=""
for crate in rapier3d parry3d; do
    ok="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        [.resolve.nodes[]
         | select(.id | test("#" + $crate + "@") or startswith($crate + " "))
         | select(.features | index($feature))]
        | length > 0' <<<"$metadata")"
    if [[ "$ok" != "true" ]]; then
        failing+="$crate "
    fi
done

if [[ -n "$failing" ]]; then
    for crate in $failing; do
        echo "physics-features: $crate lacks $feature" >&2
    done
    exit 1
fi
echo "physics-features: OK"
