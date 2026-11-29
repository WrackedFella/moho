#!/usr/bin/env bash
# Deletes the branches orchestrate-eval.yml leaves behind, for branch-sweep.yml.
#
#   sweep-eval-branches.sh select <days> <now>   reads JSON {branches:[{name,date}],
#                                                open:[head names]} on stdin, prints the
#                                                branches to delete, one per line
#   sweep-eval-branches.sh run <days> [--apply]  lists the repo's branches and open PRs
#                                                (needs gh, GH_REPO), prints the selection
#                                                and deletes it only with --apply
#
# A replay branch `eval/<label>/<ID>-r<n>` goes once its last commit is older than <days>
# and no open PR has it as head. A base branch `eval-base/<ID>` is dated by the commit it
# starts from, not by when the replay ran, so it goes when no replay branch for <ID>
# remains. `select` is pure, so the rules are tested against fixtures
# (`just eval-sweep-test`).
set -euo pipefail

select_branches() {
    local days=$1 now=$2
    jq -r --argjson days "$days" --argjson now "$now" '
        (.open | map({(.): true}) | add // {}) as $open
        | [.branches[] | select(.name | startswith("eval/"))
            | select($open[.name] | not)
            | select(($now - (.date | fromdateiso8601)) > $days * 86400) | .name] as $old
        | [.branches[] | select(.name | startswith("eval/"))
            | select(.name as $n | $old | index($n) | not) | .name
            | capture("^eval/[^/]+/(?<id>.+)-r[0-9]+$").id] as $live
        | $old[], (.branches[].name | select(startswith("eval-base/"))
            | select(ltrimstr("eval-base/") as $id | $live | index($id) | not))' |
        sort
}

run() {
    local days=$1 apply=${2:-} branches open sel b
    branches=$(gh api --paginate "repos/$GH_REPO/branches?per_page=100" --jq '.[] | {name, sha: .commit.sha}' |
        jq -c 'select(.name | test("^eval(-base)?/"))' |
        while read -r row; do
            sha=$(jq -r .sha <<<"$row")
            date=$(gh api "repos/$GH_REPO/commits/$sha" --jq .commit.committer.date)
            jq -c --arg d "$date" '{name, date: $d}' <<<"$row"
        done | jq -sc .)
    open=$(gh api --paginate "repos/$GH_REPO/pulls?state=open&per_page=100" --jq '.[].head.ref' | jq -Rsc 'split("\n") | map(select(. != ""))')
    sel=$(jq -c -n --argjson b "$branches" --argjson o "$open" '{branches: $b, open: $o}' |
        select_branches "$days" "$(date -u +%s)")
    [[ -n $sel ]] || { echo "Nothing to delete."; return 0; }
    while read -r b; do
        if [[ $apply == --apply ]]; then
            gh api -X DELETE "repos/$GH_REPO/git/refs/heads/$b" && echo "Deleted $b"
        else
            echo "Would delete $b"
        fi
    done <<<"$sel"
}

case ${1:-} in
    select) select_branches "${2:?days}" "${3:?now}" ;;
    run) run "${2:?days}" "${3:-}" ;;
    *) echo "usage: sweep-eval-branches.sh select <days> <now> | run <days> [--apply]" >&2; exit 2 ;;
esac
