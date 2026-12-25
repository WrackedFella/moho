#!/usr/bin/env bash
# Keeps `needs-human` on an approved PR that waits for a person (`Sign-off: human`), so the
# queue of PRs that need a person is the label. `pr-post` labels only `Route: human`, and an
# approve carries `Route: none`.
#
#   sign-off-label.sh decide <verdict> <sign-off> <previous-sign-off> <labelled>
#       print add, remove or none. `previous-sign-off` is the sign-off of the reviewer's
#       approve before this one (empty when it had none); `labelled` is true or false.
#   sign-off-label.sh apply <pr> <verdict> <sign-off>
#       read the previous approve from the PR's reviews and change the label to match.
#
# The label is added on an approve with `Sign-off: human`. It is removed only when the
# reviewer's previous approve was `Sign-off: human` and this one is `Sign-off: agent` (the
# trigger cleared), never for a label that a reject, a stall, a fix cap or a conflict put on.
# Reads GH_REPO and REVIEWERS (JSON array of reviewer logins); posts as GH_TOKEN.
set -euo pipefail

decide() {
    local verdict=$1 signoff=$2 previous=$3 labelled=$4
    if [[ $verdict == approve && $signoff == human && $labelled == false ]]; then
        echo add
    elif [[ $verdict == approve && $signoff == agent && $previous == human && $labelled == true ]]; then
        echo remove
    else
        echo none
    fi
}

apply() {
    local pr=$1 verdict=$2 signoff=$3 labelled previous
    labelled=$(gh api "repos/$GH_REPO/issues/$pr/labels" --jq 'any(.[]; .name == "needs-human")')
    # The reviews, oldest first; the last verdict-bearing one is the review just posted.
    previous=$(gh api "repos/$GH_REPO/pulls/$pr/reviews?per_page=100" --paginate \
        --jq ".[] | select(.user.login as \$u | ${REVIEWERS:?} | index(\$u)) | select(.body | startswith(\"Verdict:\")) | {submitted_at, body}" |
        jq -sr 'sort_by(.submitted_at) | .[:-1] | map(select(.body | split("\n")[:4] | any(test("^Verdict: *approve")))) | last
                | .body // "" | split("\n")[:4][] | capture("^Sign-off: *(?<s>[a-z]+)").s' 2>/dev/null || true)
    case $(decide "$verdict" "$signoff" "${previous:-}" "$labelled") in
        add)
            gh label create needs-human --color B60205 --description "PR review routed this PR to a person" 2>/dev/null || true
            gh pr edit "$pr" --add-label needs-human
            echo "PR #$pr is approved and waits for a person's sign-off; labelled needs-human." ;;
        remove)
            gh pr edit "$pr" --remove-label needs-human
            echo "PR #$pr no longer needs a person's sign-off; removed needs-human." ;;
    esac
}

case ${1:-} in
    decide) shift; decide "$@" ;;
    apply) shift; apply "$@" ;;
    *) echo "usage: $0 decide <verdict> <sign-off> <previous> <labelled> | apply <pr> <verdict> <sign-off>" >&2; exit 2 ;;
esac
