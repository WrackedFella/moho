#!/usr/bin/env bash
# Self-test for check-lint-exemptions.sh, run against throwaway repositories.
set -euo pipefail

check="$(cd "$(dirname "$0")" && pwd)/check-lint-exemptions.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
failures=0

exempt='#[expect(clippy::too_many_lines, reason = "existing debt")]'

# A repository whose base commit has one exemption and the lint enabled.
fresh() {
    cd "$tmp"
    rm -rf "$tmp/repo"
    git init -q "$tmp/repo"
    cd "$tmp/repo"
    printf '[workspace]\n' >Cargo.toml
    printf '%s\nfn a() {}\n' "$exempt" >lib.rs
    git add -A
    git commit -qm base
    git branch base
}

case_is() { # name, expected exit status
    local status=0
    bash "$check" base >/dev/null 2>&1 || status=$?
    if [[ "$status" == "$2" ]]; then
        echo "ok   $1"
    else
        echo "FAIL $1: exit $status, expected $2"
        failures=1
    fi
}

fresh; case_is unchanged_passes 0
fresh; printf 'fn a() {}\n' >lib.rs; case_is removed_exemption_passes 0
fresh; mv lib.rs moved.rs; case_is moved_exemption_passes 0
fresh; printf '%s\nfn b() {}\n' "$exempt" >>lib.rs; case_is added_exemption_fails 1
fresh; printf '%s\nfn b() {}\n' "$exempt" >new.rs; case_is untracked_file_counts 1
fresh; printf '#[expect(\n    clippy::too_many_lines,\n    reason = "x"\n)]\nfn b() {}\n' >>lib.rs
case_is multiline_exemption_counts 1
fresh; printf '#[allow(clippy::too_many_lines)]\nfn a() {}\n' >lib.rs; case_is item_allow_fails 1
fresh; printf '#![allow(clippy::too_many_lines)]\n' >lib.rs; case_is module_allow_fails 1
fresh; printf '#![expect(clippy::too_many_lines)]\n' >lib.rs; case_is inner_expect_fails 1
fresh; printf '#[allow(clippy::pedantic)]\nfn a() {}\n' >lib.rs; case_is group_allow_fails 1
fresh; printf '[lints.clippy]\ntoo_many_lines = "allow"\n' >>Cargo.toml; case_is manifest_allow_fails 1
fresh; printf 'too-many-lines-threshold = 500\n' >clippy.toml; case_is raised_threshold_fails 1
fresh
printf 'too_many_lines = "allow"\n' >>Cargo.toml
git commit -qam allowed
git branch -f base
printf '[workspace]\n' >Cargo.toml
printf '%s\nfn b() {}\n' "$exempt" >>lib.rs
case_is enabling_the_lint_passes 0

exit "$failures"
