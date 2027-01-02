#!/usr/bin/env bash
# Reports the `Review gate` commit status on a PR's head, so a branch ruleset can require the
# automated review before a merge. The status is `pending` until the head has a verdict,
# `success` for an approve or a reason no review is due, and `failure` for a reject.
#
#   review-gate.sh decide <facts.json>   print `<state><TAB><description>` (nothing for a closed PR)
#   review-gate.sh report <pr>           gather the facts, decide, post the status on the head
#   review-gate.sh non-code-regex        print the regex of paths that need no review
#   review-gate.sh field <name>          a review body on stdin -> Verdict, Route or Sign-off from
#                                        its first 4 lines, Tier or Round from its `Head:` line
#                                        (lower case and digits, or nothing)
#
# Facts: {state, draft, head_sha, enabled, labels[], body, files[], reviewers[], reviews[]}.
# `reviews` carry user.login, commit_id, state, submitted_at, body, author_association.
#
# A status is exempt, never missing, wherever pr-review.yml starts no review: the review is
# off, the PR links no work item, or it changes only docs, agent, CI or gate config. Reviews
# are matched to the head by commit id, so a push makes the earlier verdict stale and the
# status `pending` again. Only a verdict from `reviewers` (the identities pr-review.yml posts
# with) counts, as in pr-review.yml: the repository is public. A person overrides with the
# `review-waived` label or an approving review from an owner, member or collaborator on the
# head. A bot verdict that a person dismisses still counts; those two are the overrides.
#
# When pr-review.yml ends a run without a verdict (the skill skipped or waited), it passes the
# reason in GATE_NOTE, and the pending description says so instead of "Waiting for a review".
#
# When the review finished but the forge refused to post it (GATE_POST_FAILED=true), the status is
# `failure` and says so: the verdict exists only as a workflow artifact, and `pr-post` posts it.
#
# `report` reads GH_REPO, GATE_NOTE, GATE_POST_FAILED, REVIEWERS (JSON array, default the three bots pr-review.yml posts
# with) and PR_REVIEW_ENABLED, and posts as GH_TOKEN (needs `statuses: write`).
set -euo pipefail

CONTEXT="Review gate"
# Keep in step with NON_CODE in pr-review.yml (`just review-gate-test` checks it).
NON_CODE='\.md$|^wiki/|^_todo/|^\.github/|^\.claude/|^\.vscode/|^\.mcp\.json$|^\.gitignore$|^scripts/|^justfile$'

# The verdict lines open the body; the `Head:` line follows them, after a blank line or not.
# Nothing below it is read, since blocker text can quote these names.
field() {
    local name=$1 lines
    case $name in
        Tier | Round) lines=$(awk '/^Head:/ { print; exit }') ;;
        *) lines=$(head -n4) ;;
    esac
    # BSD sed, on the macOS gate, has no `\b`.
    sed -nE "s/^(.*[^[:alnum:]_])?$name: *([a-z0-9]+).*/\\2/p" <<<"$lines" | head -n1
}

decide() {
    jq -r --arg non_code "$NON_CODE" '
        . as $f
        | ($f.head_sha[0:7]) as $short
        | ([$f.reviews[]
              | select(.user.login as $u | $f.reviewers | index($u))
              | select(.commit_id == $f.head_sha and (.body | startswith("Verdict:")))]
            | sort_by(.submitted_at) | last) as $verdict
        | ($verdict.body // "" | split("\n")[0]) as $line
        | def out($s; $d): "\($s)\t\($d)";
        if $f.state != "open" then empty
        elif ($f.enabled | not) then out("success"; "Automated review is off")
        elif ($f.labels | index("review-waived")) then out("success"; "Review waived by a person")
        elif ($f.body | test("(?i)\\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?) #[0-9]+") | not) then
            out("success"; "No linked work item; a person reviews")
        elif ($f.files | all(test($non_code))) then
            out("success"; "Docs, agent, CI or gate config only; a person reviews")
        elif ([$f.reviews[] | select(.state == "APPROVED" and .commit_id == $f.head_sha
              and (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR")))] | length) > 0 then
            out("success"; "Approved by a person on \($short)")
        elif $f.draft then out("pending"; "Draft; review starts when it is ready")
        elif $verdict == null and ($f.post_failed // false) then
            out("failure"; "Review of \($short) not posted (forge error); the run keeps it as an artifact")
        elif $verdict == null and ($f.note // "") != "" then out("pending"; "No review of \($short): \($f.note[0:90])")
        elif $verdict == null then out("pending"; "Waiting for a review of \($short)")
        elif ($line | test("^Verdict: *approve\\b")) then out("success"; "Review approved \($short)")
        else out("failure"; "Review rejected \($short): \($line[0:100])")
        end' "$1"
}

gather() {
    local pr=$1
    local pull reviews files default_reviewers='["github-actions[bot]","claude[bot]","moho-reviewer[bot]"]'
    pull=$(gh api "repos/$GH_REPO/pulls/$pr")
    reviews=$(gh api "repos/$GH_REPO/pulls/$pr/reviews" --paginate \
        --jq '.[] | {user: {login: .user.login}, commit_id, state, submitted_at, body: (.body // ""), author_association}' | jq -sc .)
    files=$(gh api "repos/$GH_REPO/pulls/$pr/files" --paginate --jq '.[].filename' | jq -R . | jq -sc .)
    jq -n --argjson pull "$pull" --argjson reviews "$reviews" --argjson files "$files" \
        --argjson reviewers "${REVIEWERS:-$default_reviewers}" \
        --arg enabled "${PR_REVIEW_ENABLED:-}" --arg note "${GATE_NOTE:-}" --arg post_failed "${GATE_POST_FAILED:-}" '{
            state: $pull.state, draft: $pull.draft, head_sha: $pull.head.sha,
            enabled: ($enabled == "true"), labels: [$pull.labels[].name], body: ($pull.body // ""),
            files: $files, reviewers: $reviewers, reviews: $reviews, note: $note, post_failed: ($post_failed == "true")}'
}

report() {
    local pr=$1 facts line state desc sha
    facts=$(gather "$pr")
    line=$(decide <(printf '%s' "$facts"))
    [[ -n $line ]] || { echo "PR #$pr is closed; no status."; return 0; }
    IFS=$'\t' read -r state desc <<<"$line"
    sha=$(jq -r .head_sha <<<"$facts")
    gh api -X POST "repos/$GH_REPO/statuses/$sha" -f state="$state" -f context="$CONTEXT" \
        -f description="$desc" ${RUN_URL:+-f target_url="$RUN_URL"} >/dev/null
    echo "$CONTEXT on $sha: $state ($desc)"
}

case ${1:-} in
    decide) decide "${2:?facts file}" ;;
    report) report "${2:?pr number}" ;;
    non-code-regex) printf '%s\n' "$NON_CODE" ;;
    field) field "${2:?field name}" ;;
    *) echo "usage: review-gate.sh decide <facts.json> | report <pr> | non-code-regex | field <name>" >&2; exit 2 ;;
esac
