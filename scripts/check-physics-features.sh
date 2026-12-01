#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# so the physics step keeps off the platform math library. cargo deny bans features but
# cannot require them, hence this script. If MOHO_PHYSICS_METADATA names a file, the
# `cargo metadata --format-version 1` JSON is read from it instead of running cargo (the
# self-test points it at a fixture).
set -euo pipefail

feature="enhanced-determinism"
crates=(rapier3d parry3d)

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(<"$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1 --locked)"
fi

failed=0
for crate in "${crates[@]}"; do
    # True only when the crate resolves at least once and every resolved version has the
    # feature, matched as a whole array element.
    ok="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        (.packages | map({key: .id, value: .name}) | from_entries) as $names
        | [.resolve.nodes[] | select($names[.id] == $crate)]
        | length > 0 and all(.[]; .features | index($feature) != null)' <<<"$metadata")"
    if [[ "$ok" != "true" ]]; then
        echo "check-physics-features: $crate lacks $feature" >&2
        failed=1
    fi
done

if [[ "$failed" -ne 0 ]]; then
    exit 1
fi
echo "physics features: OK"
