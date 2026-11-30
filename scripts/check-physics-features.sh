#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# so the physics step never calls the platform math library. cargo-deny bans features but
# cannot require them. Prints each failing crate. MOHO_PHYSICS_METADATA, if set, names a
# file of `cargo metadata --format-version 1` output read instead of running cargo (the
# self-tests use fixtures).
set -euo pipefail

feature="enhanced-determinism"

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(<"$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1)"
fi

status=0
for crate in rapier3d parry3d; do
    if ! jq -e --arg crate "$crate" --arg feature "$feature" '
        any(.resolve.nodes[];
            (.id | contains("#" + $crate + "@") or startswith($crate + " "))
            and (.features | index($feature) != null))' <<<"$metadata" >/dev/null; then
        echo "physics-features: $crate lacks $feature" >&2
        status=1
    fi
done

[[ "$status" -eq 0 ]] && echo "physics-features: OK"
exit "$status"
