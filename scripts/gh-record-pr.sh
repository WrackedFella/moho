#!/usr/bin/env bash
# Stands in for `gh` on an orchestrate run's PATH and records a `gh pr create` that failed, so
# `post-run-pr.sh` can open the same pull request once the run has ended. The action's token
# expires an hour into a run, after which the call can't succeed. Every call is passed to the
# real `gh` unchanged and keeps its exit status.
#
# claude.yml installs it as `gh`. PR_SPOOL names the directory the record is written to; a
# later successful `gh pr create` removes it.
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

[[ ${1-} == pr && ${2-} == create && -n ${PR_SPOOL-} ]] || exec "$real" "$@"

args=("$@")
title="" body="" body_file="" base="" head="" draft=false
for ((i = 2; i < ${#args[@]}; i++)); do
    flag=${args[i]} value=""
    case $flag in
        --*=*) value=${flag#*=} flag=${flag%%=*} ;;
        --title | --body | --body-file | --base | --head | -t | -b | -F | -B | -H)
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
    esac
done

# Standard input can be read once, so it is kept in a file and handed to `gh` from there.
stdin_copy=""
if [[ $body_file == - ]]; then
    stdin_copy=$(mktemp)
    cat >"$stdin_copy"
    body_file=$stdin_copy
    "$real" "$@" <"$stdin_copy"
else
    "$real" "$@"
fi
status=$?

if [[ $status -eq 0 ]]; then
    rm -f "$PR_SPOOL/title" "$PR_SPOOL/body" "$PR_SPOOL/base" "$PR_SPOOL/head" "$PR_SPOOL/draft"
elif [[ -n $title ]] && mkdir -p "$PR_SPOOL"; then
    printf '%s' "$title" >"$PR_SPOOL/title"
    if [[ -n $body_file ]]; then cat "$body_file" >"$PR_SPOOL/body"; else printf '%s' "$body" >"$PR_SPOOL/body"; fi
    printf '%s' "$base" >"$PR_SPOOL/base"
    printf '%s' "${head:-$(git symbolic-ref --short -q HEAD)}" >"$PR_SPOOL/head"
    printf '%s' "$draft" >"$PR_SPOOL/draft"
fi
[[ -z $stdin_copy ]] || rm -f "$stdin_copy"
exit "$status"
