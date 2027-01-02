#!/usr/bin/env bash
# Fails when the `too_many_lines` limit is bypassed: more `#[expect]` exemptions than at
# the merge base with BASE, a form wider than one item (`allow`, an inner attribute, the
# pedantic or all group), a manifest lint entry, or a raised threshold.
set -euo pipefail

base="${1:-origin/dev}"
if ! git rev-parse --verify --quiet "$base" >/dev/null; then
    echo "check-lint-exemptions: base '$base' not found; fetch it (CI needs fetch-depth: 0)" >&2
    exit 1
fi
merge_base="$(git merge-base "$base" HEAD)"
cd "$(git rev-parse --show-toplevel)"

# A base that still allows the lint workspace-wide has no exemption count to hold to.
if git show "$merge_base:Cargo.toml" 2>/dev/null | grep -qE '^too_many_lines *= *"allow"'; then
    exit 0
fi

lint='clippy::too_many_lines\b'

# Exemptions in the Rust source on stdin; attributes may span lines.
count() {
    perl -0777 -ne '$n += () = /\bexpect\s*\([^\]]*?'"$lint"'/g; END { print $n + 0 }'
}
before="$({ git grep -l too_many_lines "$merge_base" -- '*.rs' || true; } |
    while IFS= read -r object; do git show "$object"; echo; done | count)"
after="$({ git grep --untracked -l too_many_lines -- '*.rs' || true; } |
    while IFS= read -r file; do cat "$file"; echo; done | count)"

# The prefilter has no `\b`: git grep on macOS does not match it. Perl below checks the whole name.
wide="$({ git grep --untracked -lE 'clippy::(too_many_lines|pedantic|all)' -- '*.rs' || true; } |
    while IFS= read -r file; do
        FILE="$file" perl -0777 -ne '
            while (/\ballow\s*\([^\]]*?clippy::(?:too_many_lines|pedantic|all)\b
                    |\#!\s*\[[^\]]*?\bexpect\s*\([^\]]*?clippy::(?:too_many_lines|pedantic|all)\b/gx) {
                print "$ENV{FILE}:", 1 + (substr($_, 0, $-[0]) =~ tr/\n//), "\n";
            }' "$file"
    done)"

config="$(git grep --untracked -nE \
    -e '^[[:space:]]*too_many_lines[[:space:]]*=' \
    -e '^[[:space:]]*(all|pedantic)[[:space:]]*=.*"allow"' \
    -e '^[[:space:]]*too-many-lines-threshold' \
    -- 'Cargo.toml' '*/Cargo.toml' 'clippy.toml' '*/clippy.toml' '.clippy.toml' || true)"

failed=0
if ((after > before)); then
    echo "too_many_lines exemptions rose from $before to $after; split the new function instead." >&2
    failed=1
fi
if [[ -n "$wide$config" ]]; then
    echo "too_many_lines may only be exempted per item with #[expect]:" >&2
    printf '%s\n' "$wide" "$config" | grep . >&2
    failed=1
fi
exit "$failed"
