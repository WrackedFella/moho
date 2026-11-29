#!/usr/bin/env bash
# Fetches the pinned searchlight art and prints the launch option that points the game at it.
#
#   assets-fetch.sh fetch     [--lock FILE] [--dest DIR] [--require-token]
#   assets-fetch.sh play-args [--lock FILE] [--dest DIR]
#   assets-fetch.sh --self-test
#
# The self-test builds a local bare repo fixture (file://, no network, no LFS objects) and
# drives the script against a temp lock and destination, so the gate never touches the art.
set -u

SELF=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")

ROOT=$(cd "$(dirname "$0")/.." && pwd)
LOCK=$ROOT/searchlight/assets.lock
DEST=$ROOT/assets/searchlight
SHOWN_DEST=assets/searchlight
# Inside .git, so it is never a local change. It holds the commit of the last fetch that
# finished; without it a clone may be half made and is never reported as up to date.
MARKER=assets-fetch-complete
REQUIRE_TOKEN=0
ERRF=""

die() {
    echo "assets-fetch: $1" >&2
    exit 1
}

parse_options() {
    while [ $# -gt 0 ]; do
        case "$1" in
            --lock) [ $# -ge 2 ] || die "--lock needs a file"; LOCK=$2; shift 2 ;;
            --dest) [ $# -ge 2 ] || die "--dest needs a folder"; DEST=$2; SHOWN_DEST=$2; shift 2 ;;
            --require-token) REQUIRE_TOKEN=1; shift ;;
            *) die "unknown option $1" ;;
        esac
    done
}

# lock_value KEY: the quoted value of a `key = "value"` line in the lock.
lock_value() {
    [ -f "$LOCK" ] || die "no lock file at $LOCK"
    value=$(sed -n "s/^$1 *= *\"\(.*\)\"[[:space:]]*\$/\1/p" "$LOCK" | head -n 1)
    [ -n "$value" ] || die "$LOCK has no $1"
    printf '%s' "$value"
}

load_lock() {
    REPO=$(lock_value repo) || exit 1
    TAG=$(lock_value tag) || exit 1
    COMMIT=$(lock_value commit) || exit 1
}

# Passes the token to git and git-lfs as an HTTPS header through git's environment config, so
# it is never in a URL, a command line, .git/config or the output.
setup_credentials() {
    token=${SEARCHLIGHT_ASSETS_TOKEN:-}
    if [ -z "$token" ] && { [ -n "${CI:-}" ] || [ "$REQUIRE_TOKEN" -eq 1 ]; }; then
        die "SEARCHLIGHT_ASSETS_TOKEN is not set; the asset repo is private"
    fi
    export GIT_TERMINAL_PROMPT=0
    if [ -n "$token" ]; then
        encoded=$(printf 'x-access-token:%s' "$token" | base64 | tr -d '\n')
        # The empty first value resets any extraheader already configured (actions/checkout
        # leaves its GITHUB_TOKEN one), so github.com never sees two Authorization headers.
        export GIT_CONFIG_COUNT=2
        export GIT_CONFIG_KEY_0=http.https://github.com/.extraheader
        export GIT_CONFIG_VALUE_0=
        export GIT_CONFIG_KEY_1=http.https://github.com/.extraheader
        export GIT_CONFIG_VALUE_1="AUTHORIZATION: basic $encoded"
    fi
}

# net_failure: explains the failed git call whose stderr is in $ERRF, then exits 1.
net_failure() {
    detail=$(cat "$ERRF")
    if printf '%s' "$detail" | grep -E -q 'error: (401|403)|returned error: 40[13]|Authentication failed|terminal prompts disabled'; then
        if [ -n "${SEARCHLIGHT_ASSETS_TOKEN:-}" ]; then
            die "the asset repo refused the credential; if SEARCHLIGHT_ASSETS_TOKEN is set it may have expired (renew it under Settings, Developer settings, Fine-grained tokens, then update the Actions secret): $detail"
        fi
        die "the asset repo refused the credential; sign in to git or set SEARCHLIGHT_ASSETS_TOKEN: $detail"
    fi
    die "could not reach the asset repo $REPO: $detail"
}

has_clone() {
    [ -e "$DEST/.git" ]
}

# clone_head: the clone's HEAD commit, or nothing when there is no clone.
clone_head() {
    has_clone || return 0
    git -C "$DEST" rev-parse HEAD 2>/dev/null || true
}

cmd_fetch() {
    parse_options "$@"
    setup_credentials
    load_lock
    if ! git lfs version >/dev/null 2>&1; then
        die "Git LFS is not installed; install it (https://git-lfs.com) and run again"
    fi
    ERRF=$(mktemp "${TMPDIR:-/tmp}/assets-fetch-err.XXXXXX") || exit 1
    trap 'rm -f "$ERRF"' EXIT

    if has_clone; then
        head=$(clone_head)
        changes=$(git -C "$DEST" status --porcelain --untracked-files=all 2>"$ERRF") \
            || die "git status failed in $DEST: $(cat "$ERRF")"
        complete=0
        if [ -n "$head" ] && [ "$(cat "$DEST/.git/$MARKER" 2>/dev/null)" = "$head" ]; then
            complete=1
        fi
        if [ "$complete" -eq 0 ]; then
            # A fetch that never finished may have left no index, so every file reads as deleted.
            changes=$(printf '%s\n' "$changes" | grep -v -E '^( D|D |DD) ' || true)
        fi
        if [ -n "$changes" ]; then
            echo "assets-fetch: $DEST has local changes; not touching them:" >&2
            printf '%s\n' "$changes" >&2
            exit 1
        fi
        if [ "$complete" -eq 1 ] && [ "$head" = "$COMMIT" ]; then
            echo "art is up to date at $TAG"
            exit 0
        fi
    fi

    if ! has_clone && [ -e "$DEST" ]; then
        if [ ! -d "$DEST" ] || [ -n "$(ls -A "$DEST")" ]; then
            die "$DEST exists and is not a clone of the asset repo; move it away or choose another folder"
        fi
    fi

    refs=$(git ls-remote "$REPO" "refs/tags/$TAG" "refs/tags/$TAG^{}" 2>"$ERRF") || net_failure
    remote_commit=$(printf '%s\n' "$refs" | grep -F "refs/tags/$TAG^{}" | cut -f 1)
    if [ -z "$remote_commit" ]; then
        remote_commit=$(printf '%s\n' "$refs" | grep -F "refs/tags/$TAG" | cut -f 1)
    fi
    [ -n "$remote_commit" ] || die "tag $TAG not found in the asset repo $REPO"
    if [ "$remote_commit" != "$COMMIT" ]; then
        die "tag $TAG moved: lock says $COMMIT, repo says $remote_commit"
    fi

    if ! has_clone; then
        mkdir -p "$(dirname "$DEST")"
        GIT_LFS_SKIP_SMUDGE=1 git clone -q --filter=blob:none --no-checkout --sparse "$REPO" "$DEST" 2>"$ERRF" || net_failure
    fi
    if ! git -C "$DEST" cat-file -e "$COMMIT^{commit}" 2>/dev/null; then
        git -C "$DEST" fetch -q origin tag "$TAG" 2>"$ERRF" || net_failure
    fi
    rm -f "$DEST/.git/$MARKER"
    git -C "$DEST" lfs install --local >/dev/null 2>"$ERRF" || die "git lfs install failed: $(cat "$ERRF")"
    git -C "$DEST" sparse-checkout set export 2>"$ERRF" || die "sparse checkout failed: $(cat "$ERRF")"
    GIT_LFS_SKIP_SMUDGE=1 git -C "$DEST" checkout -q "$COMMIT" 2>"$ERRF" || net_failure
    git -C "$DEST" lfs pull --include "export/**" >/dev/null 2>"$ERRF" || net_failure
    printf '%s\n' "$COMMIT" >"$DEST/.git/$MARKER"
    echo "art fetched at $TAG ($COMMIT) into $DEST"
}

cmd_play_args() {
    parse_options "$@"
    load_lock
    if [ ! -d "$DEST/export" ]; then
        echo "no art fetched, playing on placeholders; run \`just assets-fetch\`" >&2
        exit 0
    fi
    head=$(clone_head)
    if [ "$head" != "$COMMIT" ]; then
        echo "art in $DEST is not at the pinned commit (has ${head:-unknown}, lock says $COMMIT); run \`just assets-fetch\`" >&2
    fi
    echo "--assets $SHOWN_DEST/export"
}

ST_FAILS=0
ST_CASE=""
ST_CASE_FAILED=0

st_begin() {
    ST_CASE=$1
    ST_CASE_FAILED=0
}

st_fail() {
    echo "FAIL $ST_CASE: $1"
    ST_CASE_FAILED=1
}

st_end() {
    if [ "$ST_CASE_FAILED" -eq 0 ]; then
        echo "ok   $ST_CASE"
    else
        ST_FAILS=$((ST_FAILS + 1))
    fi
}

# st_run args...: runs this script; sets RC, and OUT/ERR to the captured files.
st_run() {
    "$SELF" "$@" >"$T/stdout" 2>"$T/stderr"
    RC=$?
    OUT=$T/stdout
    ERR=$T/stderr
}

st_expect_rc() {
    if [ "$RC" -ne "$1" ]; then
        st_fail "expected exit $1, got $RC (stderr: $(head -c 300 "$ERR"))"
    fi
}

# st_expect_in_output NEEDLE: the needle must appear in stdout or stderr of the last run.
st_expect_in_output() {
    needle=$1
    if ! cat "$OUT" "$ERR" | grep -F -q -- "$needle"; then
        st_fail "output lacks '$needle' (stdout: $(head -c 200 "$OUT") stderr: $(head -c 300 "$ERR"))"
    fi
}

st_expect_head() {
    got=$(git -C "$1" rev-parse HEAD 2>/dev/null)
    if [ "$got" != "$2" ]; then
        st_fail "HEAD of $1 is '$got', expected $2"
    fi
}

# st_lock FILE REPO TAG COMMIT
st_lock() {
    {
        printf 'repo = "%s"\n' "$2"
        printf 'tag = "%s"\n' "$3"
        printf 'commit = "%s"\n' "$4"
    } >"$1"
}

# st_workdir NAME: a fresh case directory holding LOCK and DEST paths.
st_workdir() {
    D=$T/case-$1
    rm -rf "$D"
    mkdir -p "$D"
    LOCK=$D/assets.lock
    DEST=$D/art
}

# st_plain_clone DEST COMMIT: a checkout made without the script, for play-args cases.
st_plain_clone() {
    git clone -q "file://$R" "$1" 2>/dev/null
    git -C "$1" checkout -q "$2" 2>/dev/null
}

# st_shim_logging DIR LOG: a git on PATH that records each call, then runs the real git.
st_shim_logging() {
    mkdir -p "$1"
    cat >"$1/git" <<EOF
#!/bin/bash
printf '%s\n' "\$*" >> "$2.args"
printf '%s|%s|[%s]|%s|%s|%s\n' "\${GIT_CONFIG_COUNT:-}" "\${GIT_CONFIG_KEY_0:-}" "\${GIT_CONFIG_VALUE_0:-}" "\${GIT_CONFIG_KEY_1:-}" "\${GIT_CONFIG_VALUE_1:-}" "\${GIT_TERMINAL_PROMPT:-}" >> "$2.env"
printf '%s\n' "\$*" >> "$2.calls"
exec "$REAL_GIT" "\$@"
EOF
    chmod +x "$1/git"
}

# st_shim_rejecting DIR: a git on PATH whose network commands fail like a refused credential.
st_shim_rejecting() {
    mkdir -p "$1"
    cat >"$1/git" <<EOF
#!/bin/bash
if [ "\${1:-}" = "lfs" ]; then
    exec "$REAL_GIT" "\$@"
fi
echo "fatal: unable to access 'https://github.com/x/y.git/': The requested URL returned error: 403" >&2
exit 128
EOF
    chmod +x "$1/git"
}

st_build_fixture() {
    W=$T/work
    R=$T/remote.git
    git init -q "$W" || return 1
    git -C "$W" checkout -q -b main 2>/dev/null
    mkdir -p "$W/export" "$W/source"
    printf 'arena one\n' >"$W/export/arena.glb"
    printf 'blend one\n' >"$W/source/arena.blend"
    printf 'version = 1\n' >"$W/manifest.toml"
    git -C "$W" add -A
    git -C "$W" commit -q -m one
    SHA1=$(git -C "$W" rev-parse HEAD)
    git -C "$W" tag -a v0.1.0 -m v0.1.0
    printf 'arena two\n' >"$W/export/arena.glb"
    printf 'rifle\n' >"$W/export/rifle.glb"
    git -C "$W" add -A
    git -C "$W" commit -q -m two
    SHA2=$(git -C "$W" rev-parse HEAD)
    git -C "$W" tag -a v0.2.0 -m v0.2.0
    git init -q --bare "$R" || return 1
    git -C "$R" config uploadpack.allowFilter true
    git -C "$R" config uploadpack.allowAnySHA1InWant true
    git -C "$W" push -q "$R" HEAD:refs/heads/main --tags
}

case_fetch_clones_the_pinned_tag() {
    st_begin fetch_clones_the_pinned_tag
    st_workdir fetch_clones
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    st_expect_head "$DEST" "$SHA1"
    [ -f "$DEST/export/arena.glb" ] || st_fail "export/arena.glb missing"
    [ -f "$DEST/manifest.toml" ] || st_fail "root manifest.toml missing"
    st_end
}

case_bumped_pin_moves_to_the_new_tag() {
    st_begin bumped_pin_moves_to_the_new_tag
    st_workdir bumped
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_run fetch --lock "$LOCK" --dest "$DEST"
    st_expect_rc 0
    st_lock "$LOCK" "file://$R" v0.2.0 "$SHA2"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    st_expect_head "$DEST" "$SHA2"
    [ -f "$DEST/export/rifle.glb" ] || st_fail "export/rifle.glb from v0.2.0 missing"
    if [ "$(cat "$DEST/export/arena.glb" 2>/dev/null)" != "arena two" ]; then
        st_fail "export/arena.glb is not the v0.2.0 content"
    fi
    st_end
}

case_up_to_date_copy_makes_no_network_call() {
    st_begin up_to_date_copy_makes_no_network_call
    st_workdir up_to_date
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_run fetch --lock "$LOCK" --dest "$DEST"
    st_expect_rc 0
    mv "$R" "$R.gone"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    mv "$R.gone" "$R"
    st_expect_rc 0
    st_expect_in_output "art is up to date at v0.1.0"
    st_expect_head "$DEST" "$SHA1"
    st_end
}

case_changed_file_stops_and_names_it() {
    st_begin changed_file_stops_and_names_it
    st_workdir changed
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_run fetch --lock "$LOCK" --dest "$DEST"
    st_expect_rc 0
    printf 'my edit\n' >"$DEST/export/arena.glb"
    st_lock "$LOCK" "file://$R" v0.2.0 "$SHA2"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "export/arena.glb"
    st_expect_head "$DEST" "$SHA1"
    if [ "$(cat "$DEST/export/arena.glb" 2>/dev/null)" != "my edit" ]; then
        st_fail "the changed file was overwritten"
    fi
    st_end
}

case_deleted_file_stops_and_names_it() {
    st_begin deleted_file_stops_and_names_it
    st_workdir deleted
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_run fetch --lock "$LOCK" --dest "$DEST"
    st_expect_rc 0
    rm -f "$DEST/export/arena.glb"
    st_lock "$LOCK" "file://$R" v0.2.0 "$SHA2"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "export/arena.glb"
    st_expect_head "$DEST" "$SHA1"
    st_end
}

case_untracked_file_stops_and_names_it() {
    st_begin untracked_file_stops_and_names_it
    st_workdir untracked
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_run fetch --lock "$LOCK" --dest "$DEST"
    st_expect_rc 0
    printf 'mine\n' >"$DEST/export/my-notes.txt"
    st_lock "$LOCK" "file://$R" v0.2.0 "$SHA2"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "export/my-notes.txt"
    st_expect_head "$DEST" "$SHA1"
    [ -f "$DEST/export/my-notes.txt" ] || st_fail "the untracked file was removed"
    st_end
}

case_unreachable_repo_says_so() {
    st_begin unreachable_repo_says_so
    st_workdir unreachable
    st_lock "$LOCK" "file://$T/missing.git" v0.1.0 "$SHA1"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "could not reach the asset repo"
    st_expect_in_output "file://$T/missing.git"
    [ ! -e "$DEST/export" ] || st_fail "an art folder appeared for an unreachable repo"
    st_end
}

case_moved_tag_is_refused() {
    st_begin moved_tag_is_refused
    st_workdir moved
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA2"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "tag v0.1.0 moved: lock says $SHA2, repo says $SHA1"
    [ ! -e "$DEST/export" ] || st_fail "art was checked out despite the moved tag"
    st_end
}

case_fetch_checks_out_export_only() {
    st_begin fetch_checks_out_export_only
    st_workdir export_only
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    [ -f "$DEST/export/arena.glb" ] || st_fail "export/ missing"
    [ ! -e "$DEST/source" ] || st_fail "source/ was checked out"
    st_end
}

case_token_is_not_in_config_args_or_output() {
    st_begin token_is_not_in_config_args_or_output
    st_workdir token_secret
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    TOKEN=fake-token-s3cr3t-value
    B64=$(printf 'x-access-token:%s' "$TOKEN" | base64 | tr -d '\n')
    st_shim_logging "$D/shim" "$D/log"

    PATH="$D/shim:$PATH" SEARCHLIGHT_ASSETS_TOKEN=$TOKEN st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    [ -s "$D/log.args" ] || st_fail "the git shim was never called"
    for secret in "$TOKEN" "$B64"; do
        if grep -F -q -- "$secret" "$DEST/.git/config" 2>/dev/null; then
            st_fail ".git/config holds the credential"
        fi
        if grep -F -q -- "$secret" "$D/log.args" 2>/dev/null; then
            st_fail "a git command line holds the credential"
        fi
        if cat "$OUT" "$ERR" | grep -F -q -- "$secret"; then
            st_fail "the output holds the credential"
        fi
    done
    st_end
}

case_ci_without_token_refuses_before_any_git_call() {
    st_begin ci_without_token_refuses_before_any_git_call
    st_workdir ci_no_token
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_shim_logging "$D/shim" "$D/log"

    PATH="$D/shim:$PATH" CI=true SEARCHLIGHT_ASSETS_TOKEN= st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "SEARCHLIGHT_ASSETS_TOKEN is not set; the asset repo is private"
    [ ! -s "$D/log.calls" ] || st_fail "git was called: $(head -c 200 "$D/log.calls")"
    [ ! -e "$DEST" ] || st_fail "a destination was created"
    st_end
}

case_require_token_flag_without_token_refuses() {
    st_begin require_token_flag_without_token_refuses
    st_workdir require_token
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_shim_logging "$D/shim" "$D/log"

    PATH="$D/shim:$PATH" st_run fetch --lock "$LOCK" --dest "$DEST" --require-token

    st_expect_rc 1
    st_expect_in_output "SEARCHLIGHT_ASSETS_TOKEN is not set; the asset repo is private"
    [ ! -s "$D/log.calls" ] || st_fail "git was called: $(head -c 200 "$D/log.calls")"
    [ ! -e "$DEST" ] || st_fail "a destination was created"
    st_end
}

case_rejected_credential_says_the_token_may_have_expired() {
    st_begin rejected_credential_says_the_token_may_have_expired
    st_workdir rejected
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_shim_rejecting "$D/shim"

    PATH="$D/shim:$PATH" SEARCHLIGHT_ASSETS_TOKEN=fake-token-rejected st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "the asset repo refused the credential"
    st_expect_in_output "it may have expired"
    if cat "$OUT" "$ERR" | grep -F -q -- "fake-token-rejected"; then
        st_fail "the output holds the credential"
    fi

    PATH="$D/shim:$PATH" st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "the asset repo refused the credential"
    st_expect_in_output "sign in to git or set SEARCHLIGHT_ASSETS_TOKEN"
    st_end
}

case_token_reaches_git_as_extraheader() {
    st_begin token_reaches_git_as_extraheader
    st_workdir token_header
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    TOKEN=fake-token-header-value
    B64=$(printf 'x-access-token:%s' "$TOKEN" | base64 | tr -d '\n')
    st_shim_logging "$D/shim" "$D/log"

    PATH="$D/shim:$PATH" SEARCHLIGHT_ASSETS_TOKEN=$TOKEN st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    want="2|http.https://github.com/.extraheader|[]|http.https://github.com/.extraheader|AUTHORIZATION: basic $B64|0"
    if ! grep -F -q -- "$want" "$D/log.env" 2>/dev/null; then
        st_fail "no git call reset the existing extraheader, then carried ours, with GIT_TERMINAL_PROMPT=0"
    fi
    if ! paste -d '#' "$D/log.args" "$D/log.env" 2>/dev/null | grep -F -- "$want" | grep -q 'clone'; then
        st_fail "the clone call did not carry the extraheader"
    fi
    st_end
}

case_play_args_name_the_export_folder() {
    st_begin play_args_name_the_export_folder
    st_workdir play_export
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_plain_clone "$DEST" "$SHA1"

    st_run play-args --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    if [ "$(cat "$OUT")" != "--assets $DEST/export" ]; then
        st_fail "stdout is '$(cat "$OUT")', expected '--assets $DEST/export'"
    fi
    if grep -F -q -i "pinned commit" "$ERR"; then
        st_fail "warned about a clone that is at the pin"
    fi
    st_end
}

case_play_args_empty_and_say_how_to_fetch() {
    st_begin play_args_empty_and_say_how_to_fetch
    st_workdir play_empty
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"

    st_run play-args --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    [ ! -s "$OUT" ] || st_fail "stdout is not empty: $(head -c 200 "$OUT")"
    st_expect_in_output "no art fetched, playing on placeholders; run \`just assets-fetch\`"
    st_end
}

case_play_args_warn_when_the_clone_is_not_at_the_pin() {
    st_begin play_args_warn_when_the_clone_is_not_at_the_pin
    st_workdir play_stale
    st_lock "$LOCK" "file://$R" v0.2.0 "$SHA2"
    st_plain_clone "$DEST" "$SHA1"

    st_run play-args --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    if [ "$(cat "$OUT")" != "--assets $DEST/export" ]; then
        st_fail "stdout is '$(cat "$OUT")', expected '--assets $DEST/export'"
    fi
    if ! grep -F -q -i "not at the pinned commit" "$ERR"; then
        st_fail "stderr lacks 'not at the pinned commit': $(head -c 300 "$ERR")"
    fi
    st_end
}

case_non_clone_destination_is_refused() {
    st_begin non_clone_destination_is_refused
    st_workdir non_clone
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    mkdir -p "$DEST"
    printf 'mine\n' >"$DEST/notes.txt"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "$DEST"
    st_expect_in_output "not a clone of the asset repo"
    if cat "$OUT" "$ERR" | grep -F -q "could not reach"; then
        st_fail "blamed the network for a non-clone folder"
    fi
    if [ "$(cat "$DEST/notes.txt" 2>/dev/null)" != "mine" ]; then
        st_fail "the developer's file was changed"
    fi
    [ ! -e "$DEST/.git" ] || st_fail "a clone was made inside the non-empty folder"
    st_end
}

case_missing_tag_is_reported() {
    st_begin missing_tag_is_reported
    st_workdir missing_tag
    st_lock "$LOCK" "file://$R" v9.9.9 "$SHA1"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "tag v9.9.9 not found in the asset repo file://$R"
    [ ! -e "$DEST" ] || st_fail "a destination was created"
    st_end
}

case_crlf_lock_is_read() {
    st_begin crlf_lock_is_read
    st_workdir crlf
    {
        printf 'repo = "file://%s"\r\n' "$R"
        printf 'tag = "v0.1.0"\r\n'
        printf 'commit = "%s"\r\n' "$SHA1"
    } >"$LOCK"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    st_expect_head "$DEST" "$SHA1"
    st_end
}

case_failed_lfs_pull_is_not_up_to_date() {
    st_begin failed_lfs_pull_is_not_up_to_date
    st_workdir lfs_pull_fails
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    mkdir -p "$D/shim"
    cat >"$D/shim/git" <<EOF
#!/bin/bash
case "\$*" in
    *"lfs pull"*) echo "error: lfs pull interrupted" >&2; exit 1 ;;
esac
exec "$REAL_GIT" "\$@"
EOF
    chmod +x "$D/shim/git"

    PATH="$D/shim:$PATH" st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    st_expect_in_output "art fetched at v0.1.0"
    if cat "$OUT" "$ERR" | grep -F -q "up to date"; then
        st_fail "an unfinished fetch was reported as up to date"
    fi
    st_expect_head "$DEST" "$SHA1"
    st_end
}

case_half_made_clone_completes_on_next_fetch() {
    st_begin half_made_clone_completes_on_next_fetch
    st_workdir half_made
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    GIT_LFS_SKIP_SMUDGE=1 git clone -q --filter=blob:none --no-checkout --sparse "file://$R" "$DEST" 2>/dev/null

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 0
    st_expect_head "$DEST" "$SHA1"
    [ -f "$DEST/export/arena.glb" ] || st_fail "export/arena.glb missing"
    st_end
}

case_broken_status_is_not_up_to_date() {
    st_begin broken_status_is_not_up_to_date
    st_workdir broken_status
    st_lock "$LOCK" "file://$R" v0.1.0 "$SHA1"
    st_run fetch --lock "$LOCK" --dest "$DEST"
    st_expect_rc 0
    printf 'garbage' >"$DEST/.git/index"

    st_run fetch --lock "$LOCK" --dest "$DEST"

    st_expect_rc 1
    st_expect_in_output "git status failed"
    if cat "$OUT" "$ERR" | grep -F -q "up to date"; then
        st_fail "a clone whose status cannot be read was reported as up to date"
    fi
    st_end
}

self_test() {
    REAL_GIT=$(command -v git)
    T=$(mktemp -d "${TMPDIR:-/tmp}/assets-fetch-test.XXXXXX") || exit 2
    trap 'rm -rf "$T"' EXIT
    unset SEARCHLIGHT_ASSETS_TOKEN CI GIT_CONFIG_COUNT GIT_CONFIG_KEY_0 GIT_CONFIG_VALUE_0 GIT_CONFIG_KEY_1 GIT_CONFIG_VALUE_1
    export GIT_TERMINAL_PROMPT=0
    export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
    export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

    if ! st_build_fixture; then
        echo "self-test: could not build the fixture" >&2
        exit 2
    fi

    case_fetch_clones_the_pinned_tag
    case_bumped_pin_moves_to_the_new_tag
    case_up_to_date_copy_makes_no_network_call
    case_changed_file_stops_and_names_it
    case_deleted_file_stops_and_names_it
    case_untracked_file_stops_and_names_it
    case_unreachable_repo_says_so
    case_moved_tag_is_refused
    case_fetch_checks_out_export_only
    case_token_is_not_in_config_args_or_output
    case_ci_without_token_refuses_before_any_git_call
    case_require_token_flag_without_token_refuses
    case_rejected_credential_says_the_token_may_have_expired
    case_token_reaches_git_as_extraheader
    case_play_args_name_the_export_folder
    case_play_args_empty_and_say_how_to_fetch
    case_play_args_warn_when_the_clone_is_not_at_the_pin
    case_non_clone_destination_is_refused
    case_missing_tag_is_reported
    case_crlf_lock_is_read
    case_failed_lfs_pull_is_not_up_to_date
    case_half_made_clone_completes_on_next_fetch
    case_broken_status_is_not_up_to_date

    if [ "$ST_FAILS" -ne 0 ]; then
        echo "assets-fetch self-test: $ST_FAILS case(s) failed"
        exit 1
    fi
    echo "assets-fetch self-test: all cases passed"
}

case "${1:-}" in
    --self-test) self_test ;;
    fetch) shift; cmd_fetch "$@" ;;
    play-args) shift; cmd_play_args "$@" ;;
    *)
        echo "usage: assets-fetch.sh fetch|play-args [--lock FILE] [--dest DIR] | --self-test" >&2
        exit 2
        ;;
esac
