#!/usr/bin/env bash
# Self-test of who gets mentioned and when, against a fake `gh`.
set -euo pipefail
cd "$(dirname "$0")/../../.."

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
die() { echo "ask-owner: $*" >&2; exit 1; }

expect() {
    local name=$1 flags=$2 asked=$3 want=$4 got
    jq -n --argjson flags "$flags" --argjson asked "$asked" \
        '{owner: "boss", items: [{number: 7, flags: $flags, asked: $asked}]}' >"$tmp/facts.json"
    got=$(scripts/ask-owner.sh decide "$tmp/facts.json")
    [[ $got == "$want" ]] || die "$name: got '$got', want '$want'"
}

bot='{"at":"2026-01-02T00:00:00Z","actor":"claude[bot]","reason":"paused"}'
later='{"at":"2026-01-04T00:00:00Z","actor":"moho-reviewer[bot]","reason":"decision"}'
own='{"at":"2026-01-02T00:00:00Z","actor":"boss","reason":"decision"}'

expect "a new flag" "[$bot]" '[]' "7 paused"
expect "already mentioned" "[$bot]" '["2026-01-03T00:00:00Z"]' ""
expect "mentioned in the same second" "[$bot]" '["2026-01-02T00:00:00Z"]' ""
expect "flagged again after a mention" "[$bot,$later]" '["2026-01-03T00:00:00Z"]' "7 decision"
expect "the owner raised it" "[$own]" '[]' ""
expect "no flag" '[]' '[]' ""

# The sweep: one PR carrying a waiting label, routed to a person again after its mention.
cat >"$tmp/gh" <<'FAKE'
#!/usr/bin/env bash
path=$2 filter=""
args=("$@")
for i in "${!args[@]}"; do
    case ${args[i]} in
        --jq) filter=${args[i+1]} ;;
        body=*) printf '%s\n' "${args[i]#body=}" >>"$FAKE_POSTED"; exit 0 ;;
    esac
done
bot='{"login":"github-actions[bot]"}'
case $path in
    *labels=needs-human*) json='[{"number":7}]' ;;
    *labels=*) json='[]' ;;
    */events*) json='[{"event":"labeled","created_at":"2026-01-02T00:00:00Z","actor":'$bot',"label":{"name":"needs-human"}}]' ;;
    */reviews*) json='[{"submitted_at":"2026-01-04T00:00:00Z","user":'$bot',"body":"Verdict: reject\nRoute: human"}]' ;;
    */comments*) json='[{"created_at":"2026-01-03T00:00:00Z","user":'$bot',"body":"<!-- ask-owner -->\n@boss"}]' ;;
    */issues/7) json='{"pull_request":{}}' ;;
    *) echo "unexpected: $path" >&2; exit 1 ;;
esac
jq -r "${filter:-.}" <<<"$json"
FAKE
chmod +x "$tmp/gh"
FAKE_POSTED=$tmp/posted PATH="$tmp:$PATH" GH_REPO=o/r OWNER=boss scripts/ask-owner.sh sweep >"$tmp/out"
grep -q 'mentioned boss on #7 (decision)' "$tmp/out" || die "sweep: $(cat "$tmp/out")"
grep -q '@boss agent work stopped' "$tmp/posted" || die "sweep posted: $(cat "$tmp/posted")"

echo "ask-owner: OK"
