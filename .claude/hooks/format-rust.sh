#!/usr/bin/env bash
# PostToolUse hook: rustfmt the edited Rust file so diffs stay formatted.
# Formats with the owning crate's edition, as `cargo fmt` does: the style edition
# (import order among others) follows it, so a fixed edition disagrees with the gate.
set -uo pipefail
file="$(jq -r '.tool_input.file_path // empty')"
[[ "$file" == *.rs && -f "$file" ]] || exit 0

# Nearest Cargo.toml up from the file that states an edition; `edition.workspace = true`
# keeps walking to the workspace's `[workspace.package]` edition.
edition=2024
dir="$(cd "$(dirname "$file")" && pwd)"
while [[ -n "$dir" ]]; do
    manifest="$dir/Cargo.toml"
    if [[ -f "$manifest" ]]; then
        found="$(sed -nE 's/^[[:space:]]*edition[[:space:]]*=[[:space:]]*"([0-9]{4})".*/\1/p' "$manifest" | head -n 1)"
        if [[ -n "$found" ]]; then edition="$found"; break; fi
    fi
    [[ "$dir" == / ]] && break
    dir="$(dirname "$dir")"
done

rustfmt --edition "$edition" "$file" || { echo "rustfmt failed on $file (syntax error?)" >&2; exit 2; }
