#!/usr/bin/env bash
# Whether a person answered a PR's latest review, so pr-review.yml reviews an already-reviewed
# head again (claude-skills D0099). Without an answer a head is reviewed once, so a verdict
# cannot be re-rolled.
#
#   review-decision.sh pending <reviews.json> <comments.json>   print true or false
#   review-decision.sh check <pr> <issue>                      reviews on stdin; print true or false
#
# An answer is a comment starting with `Decision` (a leading `**` is allowed) by an owner,
# member or collaborator, not a bot, on the PR (timeline or review thread) or its work item,
# posted after the latest model review. A carried review is not a model review: it never read
# the answer. `reviews` are the review identities' `Verdict:` reviews, as pr-review.yml
# selects them. `check` reads GH_REPO and GH_TOKEN.
set -euo pipefail

pending() {
    jq -rn --slurpfile reviews "$1" --slurpfile comments "$2" '
        ([$reviews[0][] | select(.body | contains("\nCarried from review ") | not) | .submitted_at] | max) as $reviewed
        | $reviewed != null and any($comments[0][];
            .user.type != "Bot"
            and (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))
            and ((.body // "") | test("^\\s*(\\*\\*)?Decision\\b"; "i"))
            and .created_at > $reviewed)'
}

check() {
    local pr=$1 issue=$2 tmp
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' RETURN
    cat >"$tmp/reviews.json"
    for path in "issues/$pr" "pulls/$pr" "issues/$issue"; do
        gh api "repos/$GH_REPO/$path/comments?per_page=100" --paginate --jq '.[]'
    done | jq -s . >"$tmp/comments.json"
    pending "$tmp/reviews.json" "$tmp/comments.json"
}

case ${1:-} in
    pending) pending "${2:?reviews file}" "${3:?comments file}" ;;
    check) check "${2:?pr}" "${3:?issue}" ;;
    *) echo "usage: review-decision.sh pending <reviews.json> <comments.json> | check <pr> <issue>" >&2; exit 2 ;;
esac
