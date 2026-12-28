#!/usr/bin/env bash
# Ranks functions worth refactoring: cognitive complexity times how often the function's
# file changed. Test code is left out. A report only: it files nothing.
#
#   refactor-candidates.sh install <dir>  put the pinned analyzer in <dir> (Linux x86_64)
#   refactor-candidates.sh report         markdown table for the repository in the working directory
#
# RCA names the analyzer binary. It needs full history, and fails when it measures no file,
# or cannot measure one it selected, so that a broken analyzer can't pass as "no candidates".
set -euo pipefail

version=0.0.25
sha=9ec2a217b8ff191e02dab5d5f2eee6158b63fd975c532b2c5d67c2e6c7249894
since=${REFACTOR_SINCE:-90 days ago}
# Above SonarSource's default for cognitive complexity; without a floor a trivial function
# in a busy file outranks a hard one.
min=${REFACTOR_MIN_COGNITIVE:-15}
top=5

die() { echo "refactor-candidates: $*" >&2; exit 1; }

install() {
    mkdir -p "$1"
    curl -fsSL --retry 3 -o "$1/rca.tar.gz" \
        "https://github.com/mozilla/rust-code-analysis/releases/download/v$version/rust-code-analysis-linux-cli-x86_64.tar.gz"
    echo "$sha  $1/rca.tar.gz" | sha256sum --check --quiet
    tar -xzf "$1/rca.tar.gz" -C "$1" rust-code-analysis-cli
}

# Blanks every `#[cfg(test)]` item, keeping line numbers, and appends the name of each
# out-of-line test module to the file named by `mods`. An item ends at the first later line
# with the attribute's indentation that closes it, which rustfmt guarantees. Once the item
# has opened a block only `}` closes it: raw strings inside can sit at any indentation.
strip_tests() {
    awk -v mods="$2" '
        function indent(s) { match(s, /^[ \t]*/); return RLENGTH }
        { sub(/\r$/, "") }
        !skip && /^[ \t]*#\[cfg\((test\)|(any|all)\(test[,)])/ { skip = 1; open = 0; at = indent($0); print ""; next }
        skip {
            print ""
            if (indent($0) != at || $0 ~ /^[ \t]*(#|\/\/)/) next
            code = $0
            sub(/[ \t]+\/\/.*$/, "", code)
            if (code ~ /\{[ \t]*$/) open = 1
            else if (code ~ /^[ \t]*}/ || (!open && code ~ /[;,}][ \t]*$/)) {
                skip = 0
                if (match(code, /mod [A-Za-z0-9_]+;/)) print substr(code, RSTART + 4, RLENGTH - 5) >> mods
            }
            next
        }
        { print }
    ' "$1"
}

report() {
    local rca=${RCA:-rust-code-analysis-cli} tmp file dir base name measured=0
    [[ $(git rev-parse --is-shallow-repository) == false ]] || die "shallow clone: change counts need full history"
    tmp=$(mktemp -d)
    # shellcheck disable=SC2064  # expand now: `tmp` is out of scope at exit
    trap "rm -rf '$tmp'" EXIT

    git ls-files '*.rs' | grep -vE '(^|/)(tests|benches)/' > "$tmp/files" || die "no Rust files"

    : > "$tmp/test-modules"
    while IFS= read -r file; do
        mkdir -p "$tmp/src/$(dirname "$file")"
        : > "$tmp/mods"
        strip_tests "$file" "$tmp/mods" > "$tmp/src/$file"
        dir=$(dirname "$file") base=$(basename "$file" .rs)
        case $base in mod | lib | main) ;; *) dir=$dir/$base ;; esac
        while IFS= read -r name; do echo "$dir/$name" >> "$tmp/test-modules"; done < "$tmp/mods"
    done < "$tmp/files"

    : > "$tmp/functions"
    while IFS= read -r file; do
        # A test module is `<path>.rs` or everything under `<path>/`.
        awk -v f="$file" 'index(f, $0 ".rs") == 1 || index(f, $0 "/") == 1 { found = 1 } END { exit !found }' \
            "$tmp/test-modules" && continue
        grep -qE '^#!\[cfg\(test\)\]' "$file" && continue
        "$rca" -m -O json -p "$tmp/src/$file" > "$tmp/out.json" || die "analyzer failed on $file"
        jq -e '.kind == "unit"' "$tmp/out.json" > /dev/null 2>&1 || die "analyzer measured nothing for $file"
        jq -r --arg file "$file" '
            recurse(.spaces[]?) | select(.kind == "function" and .name != "<anonymous>")
            | [.metrics.cognitive.sum, $file, .start_line, .name] | @tsv' "$tmp/out.json" | tr -d '\r' >> "$tmp/functions"
        measured=$((measured + 1))
    done < "$tmp/files"

    (( measured > 0 )) || die "measured zero files"
    [[ -s $tmp/functions ]] || die "found no functions in $measured files"

    git log --since="$since" --no-merges --format= --name-only -- '*.rs' > "$tmp/changes"

    awk -F'\t' -v min="$min" '
        NR == FNR { changes[$0]++; next }
        $1 > min && changes[$2] { printf "%d\t%d\t%d\t%s\t%d\t%s\n", $1 * changes[$2], $1, changes[$2], $2, $3, $4 }
    ' "$tmp/changes" "$tmp/functions" | LC_ALL=C sort -t$'\t' -k1,1nr -k4,4 -k5,5n > "$tmp/ranked"

    echo "## Refactoring candidates"
    echo
    echo "Functions over $min cognitive complexity, ranked by complexity times commits to their file since $since. Test code is left out. $measured files measured."
    echo
    if [[ -s $tmp/ranked ]]; then
        echo "| Function | Location | Cognitive | Changes |"
        echo "|---|---|--:|--:|"
        awk -F'\t' -v top="$top" 'NR <= top { printf "| `%s` | %s:%d | %d | %d |\n", $6, $4, $5, $2, $3 }' "$tmp/ranked"
    else
        echo "No candidates."
    fi
}

case "${1:-}" in
    install) install "${2:?directory}" ;;
    report) report ;;
    *) sed -n '2,10p' "$0" >&2; exit 2 ;;
esac
