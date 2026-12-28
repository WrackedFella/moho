#!/usr/bin/env bash
# What to tell a person whose `Resume` or `Decision` comment starts nothing by itself:
# `Resume` restarts only a paused issue, and a reviewed head is reviewed again only when
# someone runs `just review <pr>`. A decision that needs code changed goes in an `@claude`
# comment instead. comment-hint.yml decides who gets a reply.
#
#   comment-hint.sh decide <facts.json>   print the reply, or nothing
#   comment-hint.sh reply                 gather the facts for the event and post the reply
#
# Facts: {word: "resume"|"decision", number, on_pr, labels[], pr, reviewed}. `number` is the
# commented issue or PR, `pr` the open PR it is or that closes it (null when none), `reviewed`
# whether that PR's head has a verdict. `reply` reads GITHUB_EVENT_PATH, GITHUB_REPOSITORY and
# GH_TOKEN.
set -euo pipefail

decide() {
    jq -r '
        def change: "post one comment there that starts with `Decision`, includes `@claude` and says what to change";
        def answer($pr): "comment on #\($pr). If no code has to change, start the comment with `Decision`, then run `just review \($pr)`. If code has to change, \(change): the review of the new commit reads it.";
        if .word == "decision" then
            if .reviewed then "This `Decision` starts no review by itself. If no code has to change, run `just review \(.pr)`. If code has to change, comment on #\(.pr) with `@claude` and what to change." else empty end
        elif .on_pr then
            "Nothing started: `Resume` restarts a paused run from its issue, not from a pull request. To answer this pull request'\''s review, \(answer(.number))"
        elif (.labels | index("agent-paused")) then empty
        elif .pr then
            "Nothing started: #\(.number) isn'\''t paused, so `Resume` starts no run. To answer the review, \(answer(.pr))"
        else
            "Nothing started: #\(.number) isn'\''t paused, so `Resume` starts no run. A run already going continues; to start a new one, remove the `agent-ready` label and add it again."
        end' "$1"
}

reply() {
    local event=${GITHUB_EVENT_PATH:?} repo=${GITHUB_REPOSITORY:?}
    local number on_pr word pr="" reviewed=false head facts message
    number=$(jq -r '.issue.number' "$event")
    on_pr=$(jq -r '.issue.pull_request != null' "$event")
    word=$(jq -r 'if .comment.body | test("^(\\*\\*)?resume"; "i") then "resume" else "decision" end' "$event")
    if [[ $on_pr == true ]]; then
        [[ $(jq -r '.issue.state' "$event") != open ]] || pr=$number
    else
        pr=$(gh api "repos/$repo/pulls?state=open&per_page=100" --paginate \
            --jq ".[] | select((.body // \"\") | test(\"Closes #$number([^0-9]|\$)\")) | .number")
        pr=${pr%%$'\n'*}
    fi
    if [[ $word == decision && -n $pr ]]; then
        head=$(gh api "repos/$repo/pulls/$pr" --jq .head.sha)
        # The identities pr-review.yml posts verdicts with, as in review-gate.sh.
        reviewed=$(gh api "repos/$repo/pulls/$pr/reviews?per_page=100" --paginate \
            --jq ".[] | select(.commit_id == \"$head\" and ((.body // \"\") | startswith(\"Verdict:\"))
                and (.user.login | IN(\"github-actions[bot]\", \"claude[bot]\", \"moho-reviewer[bot]\"))) | .id")
        [[ -z $reviewed ]] && reviewed=false || reviewed=true
    fi
    facts=$(mktemp)
    jq --arg word "$word" --arg pr "$pr" --argjson reviewed "$reviewed" '{
        word: $word, number: .issue.number, on_pr: (.issue.pull_request != null),
        labels: [.issue.labels[].name], pr: (if $pr == "" then null else ($pr | tonumber) end),
        reviewed: $reviewed}' "$event" >"$facts"
    message=$(decide "$facts")
    rm -f "$facts"
    [[ -n $message ]] || { echo "comment-hint: nothing to say"; return 0; }
    gh api "repos/$repo/issues/$number/comments" -f body="$message" --silent
    echo "comment-hint: replied on #$number"
}

case ${1-} in
    decide) decide "${2:?facts file}" ;;
    reply) reply ;;
    *) echo "usage: comment-hint.sh decide <facts.json> | reply" >&2; exit 2 ;;
esac
