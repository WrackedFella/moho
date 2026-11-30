#!/usr/bin/env bash
# Fails unless rapier3d and parry3d resolve with the enhanced-determinism feature, which
# keeps the physics step off the platform math library. cargo-deny bans features but cannot
# require them, hence this script. If MOHO_PHYSICS_METADATA names a file, it is read as
# `cargo metadata --format-version 1` output instead of running cargo (the self-test
# points it at a fixture).
set -euo pipefail

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(cat "$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1 --locked)"
fi

failed=0
for crate in rapier3d parry3d; do
    if ! jq -e --arg crate "$crate" '
        [.packages[] | select(.name == $crate) | .id] as $ids
        | [.resolve.nodes[] | select(.id as $id | $ids | index($id))]
        | length > 0 and all(.[]; .features | index("enhanced-determinism"))
    ' <<<"$metadata" >/dev/null; then
        echo "check-physics-features: $crate lacks enhanced-determinism" >&2
        failed=1
    fi
done

if [[ "$failed" -ne 0 ]]; then
    exit 1
fi
echo "physics features: OK"
