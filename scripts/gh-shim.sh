#!/usr/bin/env bash
# Stands in for `gh` on a headless run's PATH and covers what the action's token can no longer
# do once it expires, an hour into a run, or may never do. Every call reaches the real `gh`
# unchanged, except the one held back under CI_LATER.
#
# - `gh issue view`: keeps each successful output, and serves the kept copy of the same call
#   when it fails on the expired token.
# - `gh pr create` that fails: records the pull request for `post-run-pr.sh` to open. A later
#   successful one removes the record.
# - a pause comment (`gh issue comment` whose body starts `Paused:`) that fails on the expired
#   token: records it for `post-run-pause.sh` to post. The first record is kept, so the Stop
#   hook's generic pause doesn't replace the run's own question.
# - `gh workflow run CI --ref <branch>` under CI_LATER: records the branch and sends nothing,
#   because the action's token may not start a workflow. `post-run-ci.sh` starts it.
#
# The workflows install it as `gh`. GH_SPOOL names the directory the records are kept in;
# without it every call passes straight through.
set -uo pipefail

self_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
real=""
while IFS= read -r candidate; do
    if [[ $(cd "$(dirname "$candidate")" && pwd) != "$self_dir" ]]; then
        real=$candidate
        break
    fi
done < <(type -aP gh)
[[ -n $real ]] || { echo "gh: command not found" >&2; exit 127; }

[[ -n ${GH_SPOOL-} ]] || exec "$real" "$@"
if [[ -n ${CI_LATER-} && $# -eq 5 && "$1 $2 $3 $4" == "workflow run CI --ref" ]]; then
    mkdir -p "$GH_SPOOL" && printf '%s' "$5" >"$GH_SPOOL/ci-ref" || exit 1
    echo "gh: the CI run on all three OSes for '$5' is queued, not started: the workflow starts it when this run ends and comments the link on the pull request. Push the branch and report this in the PR."
    exit 0
fi
call="${1-} ${2-}"
case $call in
    "issue view" | "issue comment" | "pr create") ;;
    *) exec "$real" "$@" ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
expired() { grep -qE 'HTTP 401|Bad credentials' "$tmp/err"; }

if [[ $call == "issue view" ]]; then
    key=$GH_SPOOL/cache/$(printf '%s\0' "$@" | cksum | tr ' ' '-')
    "$real" "$@" >"$tmp/out" 2>"$tmp/err"
    status=$?
    if [[ $status -eq 0 ]]; then
        mkdir -p "$GH_SPOOL/cache" && cp "$tmp/out" "$key"
    elif expired && [[ -f $key ]]; then
        echo "gh: the token expired; this is the copy read earlier in the run" >&2
        cat "$key"
        exit 0
    fi
    cat "$tmp/out"
    cat "$tmp/err" >&2
    exit "$status"
fi

args=("$@")
number="" title="" body="" body_file="" base="" head="" draft=false
for ((i = 2; i < ${#args[@]}; i++)); do
    flag=${args[i]} value=""
    case $flag in
        --*=*) value=${flag#*=} flag=${flag%%=*} ;;
        --title | --body | --body-file | --base | --head | --repo | -t | -b | -F | -B | -H | -R)
            value=${args[i + 1]-}
            i=$((i + 1))
            ;;
    esac
    case $flag in
        --title | -t) title=$value ;;
        --body | -b) body=$value ;;
        --body-file | -F) body_file=$value ;;
        --base | -B) base=$value ;;
        --head | -H) head=$value ;;
        --draft | -d) draft=true ;;
        [0-9]*) number=$flag ;;
    esac
done

# Standard input can be read once, so it is kept in a file and handed to `gh` from there.
if [[ $body_file == - ]]; then
    body_file=$tmp/stdin
    cat >"$body_file"
    "$real" "$@" <"$body_file" 2>"$tmp/err"
else
    "$real" "$@" 2>"$tmp/err"
fi
status=$?
cat "$tmp/err" >&2
if [[ -n $body_file ]]; then cat "$body_file" >"$tmp/body"; else printf '%s' "$body" >"$tmp/body"; fi

if [[ $call == "pr create" ]]; then
    if [[ $status -eq 0 ]]; then
        rm -f "$GH_SPOOL/title" "$GH_SPOOL/body" "$GH_SPOOL/base" "$GH_SPOOL/head" "$GH_SPOOL/draft"
    elif [[ -n $title ]] && mkdir -p "$GH_SPOOL"; then
        printf '%s' "$title" >"$GH_SPOOL/title"
        cp "$tmp/body" "$GH_SPOOL/body"
        printf '%s' "$base" >"$GH_SPOOL/base"
        printf '%s' "${head:-$(git symbolic-ref --short -q HEAD)}" >"$GH_SPOOL/head"
        printf '%s' "$draft" >"$GH_SPOOL/draft"
    fi
elif [[ $status -ne 0 && $number =~ ^[0-9]+$ && ! -e $GH_SPOOL/pause-$number ]] &&
    expired && [[ $(head -n1 "$tmp/body") == Paused:* ]]; then
    mkdir -p "$GH_SPOOL" && cp "$tmp/body" "$GH_SPOOL/pause-$number"
fi
exit "$status"
