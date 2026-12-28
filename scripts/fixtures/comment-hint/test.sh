#!/usr/bin/env bash
# Runs comment-hint.sh against a stubbed `gh`: which comments get a reply, and what it names.
set -euo pipefail

script=$(cd "$(dirname "$0")/../.." && pwd)/comment-hint.sh
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cat >"$tmp/gh" <<'STUB'
#!/usr/bin/env bash
case "$2" in
    */comments) printf '%s\n' "${4#body=}" >"$STUB/posted" ;;
    */reviews*) cat "$STUB/reviews" ;;
    */pulls\?*) cat "$STUB/open" ;;
    */pulls/*) echo abc ;;
esac
STUB
chmod +x "$tmp/gh"
export STUB=$tmp PATH="$tmp:$PATH" GITHUB_EVENT_PATH=$tmp/event.json GITHUB_REPOSITORY=o/r

# expect <name> <body> <on pr> <labels> <open pr> <review id> <text the reply holds, or none>
expect() {
    jq -n --arg body "$2" --argjson on_pr "$3" --argjson labels "$4" '{
        comment: {body: $body},
        issue: {number: 7, state: "open", labels: [$labels[] | {name: .}],
                pull_request: (if $on_pr then {} else null end)}}' >"$GITHUB_EVENT_PATH"
    printf '%s' "$5" >"$tmp/open"
    printf '%s' "$6" >"$tmp/reviews"
    rm -f "$tmp/posted"
    "$script" reply >/dev/null
    local posted
    posted=$(cat "$tmp/posted" 2>/dev/null || echo none)
    [[ $posted == *"$7"* ]] || { echo "comment-hint [$1]: expected '$7', got '$posted'" >&2; exit 1; }
}

expect "resume on a paused issue" Resume false '["agent-paused"]' "" "" none
expect "resume with an open PR" "resume. go" false '[]' 12 "" 'start the comment with `Decision`, then run `just review 12`'
expect "resume needing code" Resume false '[]' 12 "" 'starts with `Decision`, includes `@claude`'
expect "resume with no PR" '**Resume**' false '[]' "" "" 'remove the `agent-ready` label'
expect "resume on a PR" Resume true '[]' "" "" 'then run `just review 7`'
expect "decision on a reviewed head" "Decision: keep it" false '[]' 12 99 'run `just review 12`'
expect "decision on a reviewed PR" Decision true '[]' "" 99 'run `just review 7`'
expect "decision needing code" Decision false '[]' 12 99 'comment on #12 with `@claude`'
expect "decision before any review" Decision false '[]' 12 "" none
expect "decision with no PR" Decision false '["agent-paused"]' "" "" none

echo "comment-hint: OK"
