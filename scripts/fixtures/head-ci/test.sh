#!/usr/bin/env bash
# Runs head-ci.sh against a stubbed `gh` that serves one runs listing per call.
set -euo pipefail

scripts=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
die() { echo "head-ci: $*" >&2; exit 1; }

mkdir -p "$tmp/bin"
cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
n=$(($(cat "$STUB/calls" 2>/dev/null || echo 0) + 1))
echo "$n" >"$STUB/calls"
[[ -f $STUB/$n ]] || n=last
[[ -f $STUB/$n ]] || exit 1
cat "$STUB/$n"
STUB
chmod +x "$tmp/bin/gh"
export STUB=$tmp PATH="$tmp/bin:$PATH" GH_REPO=o/r HEAD_CI_POLL=0

# `event status conclusion` per run, oldest first.
runs() {
    local id=0 out='[]' r event status conclusion
    for r in "$@"; do
        read -r event status conclusion <<<"$r"
        id=$((id + 1))
        out=$(jq -c --argjson id "$id" --arg e "$event" --arg s "$status" --arg c "$conclusion" \
            '. + [{id: $id, event: $e, status: $s, conclusion: (if $c == "" then null else $c end), html_url: "run/\($id)"}]' <<<"$out")
    done
    jq -c '{workflow_runs: reverse}' <<<"$out"
}
judge() { runs "$@" >"$tmp/facts"; "$scripts/head-ci.sh" judge "$tmp/facts"; }
passes() { local out; out=$(judge "$@") || die "[$*] held: $out"; }
holds() {
    local want=$1 out
    shift
    ! out=$(judge "$@") || die "[$*] passed"
    [[ $out == *"$want"* ]] || die "[$*] wrong reason: $out"
}

passes
passes "pull_request completed success" "workflow_dispatch completed success"
holds "run/2 is unfinished" "pull_request completed success" "workflow_dispatch in_progress"
holds "run/1 is unfinished" "workflow_dispatch queued"
holds "run/2 ended failure" "pull_request completed success" "workflow_dispatch completed failure"
holds "run/1 ended timed_out" "workflow_dispatch completed timed_out" "pull_request completed success"
holds "run/1 ended startup_failure" "pull_request completed startup_failure"
passes "workflow_dispatch completed failure" "workflow_dispatch completed success"
passes "pull_request completed success" "pull_request completed cancelled"
passes "workflow_dispatch completed cancelled"
passes "pull_request completed skipped"
holds "run/1 ended failure" "pull_request completed failure" "pull_request completed cancelled"

# `wait` polls until the run finishes, and gives up at the deadline.
serve() { rm -f "$tmp"/[0-9]* "$tmp/last" "$tmp/calls"; }
serve
runs "workflow_dispatch in_progress" >"$tmp/1"
runs "workflow_dispatch completed success" >"$tmp/last"
HEAD_CI_TIMEOUT=30 "$scripts/head-ci.sh" wait abc >/dev/null || die "a run that passed was held"
[[ $(<"$tmp/calls") == 2 ]] || die "did not poll again"
serve
runs "workflow_dispatch in_progress" >"$tmp/last"
! out=$(HEAD_CI_TIMEOUT=0 "$scripts/head-ci.sh" wait abc) || die "an unfinished run passed at the deadline"
[[ $out == *unfinished* ]] || die "deadline gave no reason: $out"
serve
runs "workflow_dispatch completed failure" "pull_request in_progress" >"$tmp/last"
! HEAD_CI_TIMEOUT=30 "$scripts/head-ci.sh" wait abc >/dev/null || die "a failed run passed"
[[ $(<"$tmp/calls") == 1 ]] || die "waited on a head that already failed"
serve
! out=$(HEAD_CI_TIMEOUT=0 "$scripts/head-ci.sh" wait abc) || die "unreadable runs passed"
[[ $out == *"could not read"* ]] || die "no reason for unreadable runs: $out"

echo "head-ci: OK"
