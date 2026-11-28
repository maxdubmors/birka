#!/usr/bin/env bash
# Exercise cargo install before either crate is available in the registry.
set -euo pipefail
version=${1:?usage: test-release-crate.sh VERSION}
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
for crate in birka-core birka; do
    tar -xzf "target/package/$crate-$version.crate" -C "$stage"
done
cli="$stage/birka-$version"
test ! -e "$cli/web-placeholder"
grep -Eq '<script [^>]*src="/assets/[^"]+\.js"' "$cli/web-dist/index.html"
diff -r crates/birka/web-dist "$cli/web-dist"
(cd "$cli/web-dist" && shasum -a 256 --check ../web-ui.sha256)

# Use just the Rust toolchain and OS tools, even on runners that preinstall Bun.
cargo=$(command -v cargo)
rust_bin=$(dirname "$(rustup which cargo)")
export PATH="$rust_bin:/usr/bin:/bin"
if command -v bun >/dev/null; then
    echo "The crate installation test requires a PATH without Bun" >&2
    exit 1
fi
core_sum=$(shasum -a 256 "target/package/birka-core-$version.crate" | cut -d ' ' -f 1)
cd "$cli"
patch="patch.crates-io.birka-core.path='$stage/birka-core-$version'"
# A path dependency differs from its registry entry by exactly these two
# lockfile fields. Check the original checksum and preserve every other pin.
python3 - "$version" "$core_sum" <<'PY'
from pathlib import Path
import sys

lock = Path("Cargo.lock")
contents = lock.read_text()
local = f'[[package]]\nname = "birka-core"\nversion = "{sys.argv[1]}"\n'
registry = local + 'source = "registry+https://github.com/rust-lang/crates.io-index"\n' + f'checksum = "{sys.argv[2]}"\n'
if contents.count(registry) != 1:
    sys.exit("Packaged Cargo.lock does not pin the staged birka-core crate")
lock.write_text(contents.replace(registry, local))
PY
"$cargo" install --locked --config "$patch" --path . --root "$stage/install"
test "$("$stage/install/bin/birka" --version)" = "birka $version"
