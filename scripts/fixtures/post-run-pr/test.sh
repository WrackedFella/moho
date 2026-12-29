#!/usr/bin/env bash
# Runs gh-shim.sh, post-run-pr.sh and post-run-pause.sh against stubbed `gh`, `curl` and step-check in a
# scratch repository. Each case changes one fact of a run that should open its pull request.
set -euo pipefail

scripts=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
die() { echo "post-run-pr: $*" >&2; exit 1; }

mkdir -p "$tmp/shim" "$tmp/bin"
cp "$scripts/gh-shim.sh" "$tmp/shim/gh"
cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
expired() { [[ ${GH_TOKEN-} == expired ]] && { echo "HTTP 401: Bad credentials" >&2; exit 1; }; }
case "$1 $2" in
    "issue view") expired; echo "body of $3" ;;
    "issue comment") expired; cat "${@: -1}" >"$STUB/commented" ;;
    "issue edit") echo "$*" >"$STUB/edited" ;;
    "pr create")
        printf '%s\n' "$@" >"$STUB/created"
        [[ ${GH_TOKEN-} == fresh ]] || { echo "HTTP 401: Bad credentials" >&2; exit 1; }
        echo https://example.test/pull/1
        ;;
    "api repos/o/r/issues/7") cat "$STUB/labels" ;;
    api\ *) cat "$STUB/open" ;;
esac
STUB
cat >"$tmp/bin/curl" <<'STUB'
#!/usr/bin/env bash
case "$*" in
    *audience=*) echo '{"value":"oidc"}' ;;
    *token-exchange*) echo '{"token":"fresh"}' ;;
esac
STUB
cat >"$tmp/bin/step-check" <<'STUB'
#!/usr/bin/env bash
cat "$STUB/report"
STUB
chmod +x "$tmp/shim/gh" "$tmp/bin/"*

git init -q --bare "$tmp/origin.git"
git init -q "$tmp/work"
cd "$tmp/work"
git config user.email test@example.test
git config user.name test
git commit -q --allow-empty -m one
git checkout -q -b feat/x
git remote add origin "$tmp/origin.git"
git push -q -u origin feat/x

export STUB=$tmp GH_SPOOL=$tmp/spool PATH="$tmp/shim:$tmp/bin:$PATH"
export ISSUE=7 GITHUB_REPOSITORY=o/r STEP_CHECK=$tmp/bin/step-check CLAUDE_MD=/dev/null
export ACTIONS_ID_TOKEN_REQUEST_URL="https://example.test/oidc?v=1" ACTIONS_ID_TOKEN_REQUEST_TOKEN=req

# The wrapper: a failure is recorded with its status, from each way of passing a description.
rc=0
GH_TOKEN=expired gh pr create --base dev --title "feat: x" --body $'Summary\n\nCloses #7' 2>/dev/null || rc=$?
[[ $rc == 1 ]] || die "the wrapper changed gh's exit status to $rc"
[[ $(<"$GH_SPOOL/title") == "feat: x" && $(<"$GH_SPOOL/head") == feat/x ]] || die "title or head not recorded"
grep -q "Closes #7" "$GH_SPOOL/body" || die "--body not recorded"
printf 'from stdin\n\nCloses #7\n' | GH_TOKEN=expired gh pr create -t "feat: x" -F - -d 2>/dev/null || true
grep -q "from stdin" "$GH_SPOOL/body" || die "stdin body not recorded"
[[ $(<"$GH_SPOOL/draft") == true ]] || die "--draft not recorded"
GH_TOKEN=fresh gh pr create --title=ok --body=ok >/dev/null
[[ ! -e $GH_SPOOL/title ]] || die "a successful create left a record"

printf 'Summary\n\nCloses #7\n' >"$tmp/body.md"
record() { GH_TOKEN=expired gh pr create --base=dev --title "feat: x" --body-file "$tmp/body.md" 2>/dev/null || true; }
reset() {
    rm -rf "$GH_SPOOL" "$tmp/created"
    record
    rm -f "$tmp/created"
    echo '{"paused":false,"missing":[]}' >"$tmp/report"
    echo '[{"type":"result","subtype":"success","is_error":false}]' >"$tmp/execution.json"
    : >"$tmp/labels"
    : >"$tmp/open"
}
run() { GH_TOKEN=job "$scripts/post-run-pr.sh" "$tmp/execution.json"; }

reset
out=$(run)
[[ $out == *"opened https://example.test/pull/1"* ]] || die "a finished run opened nothing: $out"
grep -qx feat/x "$tmp/created" || die "wrong head"

refused() {
    local name=$1 out
    out=$(run)
    [[ $out != *"opened https"* && ! -e $tmp/created ]] || die "$name: opened a pull request"
}
reset; rm -rf "$GH_SPOOL"; refused "never tried gh pr create"
reset; echo '{"paused":false,"missing":["review"]}' >"$tmp/report"; refused "missing step"
reset; echo '{"paused":true,"missing":[]}' >"$tmp/report"; refused "paused run"
reset; : >"$tmp/report"; refused "no report"
reset; echo '[{"type":"result","subtype":"error_max_turns","is_error":true}]' >"$tmp/execution.json"; refused "cut-off run"
reset; echo agent-paused >"$tmp/labels"; refused "paused item"
reset; echo 12 >"$tmp/open"; refused "open pull request"
reset; echo "Closes #70" >"$GH_SPOOL/body"; refused "closes another item"
reset; printf dev >"$GH_SPOOL/head"; refused "base branch"
reset; git commit -q --allow-empty -m unpushed; refused "unpushed commit"

# A work item read before the token expired is served again; one never read still fails.
[[ $(GH_TOKEN=fresh gh issue view 7 --json body) == "body of 7" ]] || die "view not passed through"
[[ $(GH_TOKEN=expired gh issue view 7 --json body 2>/dev/null) == "body of 7" ]] || die "no kept copy"
! GH_TOKEN=expired gh issue view 8 --json body >/dev/null 2>&1 || die "served an item never read"

# Only the first failed pause is kept and posted, and only for the run's own item.
printf 'Paused: needs a human answer\n\n1. which?\n' >"$tmp/pause.md"
printf 'Paused: needs a human answer\n\ngeneric\n' >"$tmp/generic.md"
printf 'progress note\n' >"$tmp/note.md"
rm -rf "$GH_SPOOL"
GH_TOKEN=expired gh issue comment 7 --body-file "$tmp/note.md" 2>/dev/null || true
[[ ! -e $GH_SPOOL/pause-7 ]] || die "recorded a comment that is no pause"
rc=0
GH_TOKEN=expired gh issue comment 7 --body-file "$tmp/pause.md" 2>/dev/null || rc=$?
[[ $rc == 1 ]] || die "the stand-in changed gh's exit status to $rc"
GH_TOKEN=expired gh issue comment 7 --body-file "$tmp/generic.md" 2>/dev/null || true
ISSUE=8 GH_TOKEN=job "$scripts/post-run-pause.sh"
[[ ! -e $tmp/commented ]] || die "posted another item's pause"
GH_TOKEN=job "$scripts/post-run-pause.sh" >/dev/null
grep -q "which?" "$tmp/commented" || die "pause question not posted"
grep -q agent-paused "$tmp/edited" || die "item not labelled"

echo "post-run-pr: OK"
