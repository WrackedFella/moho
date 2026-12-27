#!/usr/bin/env bash
# Installs cargo-mutants with its built-in skip of methods named `new` removed, so that
# constructor logic is mutated. Upstream has no option for this, hence a source build.
# Fails when the skip is no longer where the patch expects it. Idempotent.
set -euo pipefail

version=27.1.0
cksum=07072e7bcdeb425d5e5fdbfd9f15a2c749e23cb2edf5ef40aee5876760ae1cf9
skip='|| i.sig.ident == "new"'

bin="${CARGO_HOME:-$HOME/.cargo}/bin"
# The installed binary's checksum: a stock cargo-mutants of the same version doesn't match.
marker="$bin/cargo-mutants-$version.patched"
if [[ -f $marker ]] && sha256sum --check --status "$marker"; then
    exit 0
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

curl -fsSL --retry 3 -o "$tmp/crate.tar.gz" \
    "https://static.crates.io/crates/cargo-mutants/cargo-mutants-$version.crate"
echo "$cksum  $tmp/crate.tar.gz" | sha256sum --check --quiet
tar -xzf "$tmp/crate.tar.gz" -C "$tmp"
src="$tmp/cargo-mutants-$version"

# One occurrence for `impl` methods, one for trait methods.
found="$(grep -cF "$skip" "$src/src/visit.rs" || true)"
if [[ $found != 2 ]]; then
    echo "install-cargo-mutants: expected the \`new\` skip twice in src/visit.rs, found $found" >&2
    exit 1
fi
sed -i.orig 's/|| i\.sig\.ident == "new"//' "$src/src/visit.rs"

cargo install --locked --force --path "$src"
sha256sum "$bin/cargo-mutants" > "$marker"
