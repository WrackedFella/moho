#!/usr/bin/env bash
# Opens the pull request a finished orchestrate run could not open itself, because the action's
# token expired after an hour. It opens one only when all of these hold; otherwise it says why
# and leaves the item to the step that pauses it:
#
# - the run tried `gh pr create` and it failed (`gh-record-pr.sh` recorded it): the run itself
#   declared the work ready;
# - the run ended normally, and devflow's step-check finds no required step missing and no pause;
# - the item is not labelled `agent-paused`, and the description closes it;
# - the recorded branch is checked out, is not a base branch, and is fully pushed;
# - no open pull request closes the item.
#
# The pull request is opened as the Claude app, like any other run's, so CI and the review start
# on it and the reviewer app can approve it. The token comes from the exchange
# anthropics/claude-code-action makes for itself (undocumented; a failure leaves the run paused).
#
#   post-run-pr.sh <execution-file>
#
# Reads ISSUE, GITHUB_REPOSITORY, GH_TOKEN (the job's), PR_SPOOL, STEP_CHECK, CLAUDE_MD and the
# runner's ACTIONS_ID_TOKEN_REQUEST_URL and _TOKEN (needs `id-token: write`). Always exits 0.
set -euo pipefail

skip() { echo "post-run PR: not opened, $*"; exit 0; }
fail() { echo "::warning::post-run PR: $*"; exit 0; }

execution=${1-}
[[ -f $execution ]] || skip "no execution log"
[[ -s ${PR_SPOOL:?}/title ]] || skip "the run made no failed \`gh pr create\`"
: "${ISSUE:?}" "${GITHUB_REPOSITORY:?}" "${STEP_CHECK:?}" "${CLAUDE_MD:?}"

jq -e '[.[] | select(.type == "result")] | last | .subtype == "success" and (.is_error != true)' \
    "$execution" >/dev/null || skip "the run did not end normally"

# step-check exits 1 on a missing step and 3 when it can't tell the log is an orchestrate run;
# the report is what counts.
report=$("$STEP_CHECK" --claude-md "$CLAUDE_MD" "$execution") || true
jq -e '.paused == false' <<<"$report" >/dev/null 2>&1 || skip "the run paused, or step-check gave no report"
missing=$(jq -r '.missing | join(", ")' <<<"$report")
[[ -z $missing ]] || skip "required steps are missing: $missing"

grep -qE "Closes #$ISSUE([^0-9]|\$)" "$PR_SPOOL/body" || skip "the description does not close #$ISSUE"

branch=$(<"$PR_SPOOL/head")
base=$(<"$PR_SPOOL/base")
base=${base:-dev}
case $branch in "" | main | master | dev | "$base") skip "'$branch' is not a work branch" ;; esac
[[ $(git symbolic-ref --short -q HEAD || true) == "$branch" ]] || skip "'$branch' is not checked out"
[[ $(git rev-list --count '@{u}..HEAD' 2>/dev/null || echo unknown) == 0 ]] || skip "'$branch' is not fully pushed"

labels=$(gh api "repos/$GITHUB_REPOSITORY/issues/$ISSUE" --jq '.labels[].name') || fail "could not read #$ISSUE"
! grep -qx agent-paused <<<"$labels" || skip "#$ISSUE is paused"
open=$(gh api "repos/$GITHUB_REPOSITORY/pulls?state=open&per_page=100" --paginate \
    --jq ".[] | select((.body // \"\") | test(\"Closes #$ISSUE([^0-9]|\$)\")) | .number") || fail "could not list pull requests"
[[ -z $open ]] || skip "#$open already closes #$ISSUE"

oidc=$(curl -sSf -H "Authorization: bearer ${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}" \
    "${ACTIONS_ID_TOKEN_REQUEST_URL:?}&audience=claude-code-github-action" | jq -r '.value // empty') || oidc=""
[[ -n $oidc ]] || fail "no OIDC token"
token=$(curl -sSf -X POST -H "Authorization: Bearer $oidc" \
    https://api.anthropic.com/api/github/github-app-token-exchange | jq -r '.token // .app_token // empty') || token=""
[[ -n $token ]] || fail "the Claude app token exchange failed"
echo "::add-mask::$token"
revoke() {
    curl -sS -X DELETE -H "Authorization: Bearer $token" https://api.github.com/installation/token >/dev/null || true
}
trap revoke EXIT

body=$(mktemp)
printf '%s\n\n_Opened after the run ended: its GitHub token had expired._\n' "$(<"$PR_SPOOL/body")" >"$body"
create=(gh pr create --repo "$GITHUB_REPOSITORY" --base "$base" --head "$branch"
    --title "$(<"$PR_SPOOL/title")" --body-file "$body")
[[ $(<"$PR_SPOOL/draft") != true ]] || create+=(--draft)
url=$(GH_TOKEN=$token "${create[@]}") || fail "\`gh pr create\` failed"
echo "post-run PR: opened $url"
