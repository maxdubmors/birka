#!/usr/bin/env bash
set -euo pipefail
target=${1:?usage: test-release-archive.sh TARGET VERSION}
version=${2:?missing release version}
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
tar -xf "target/distrib/birka-$target.tar.xz" -C "$stage"
export BIRKA_TEST_BIN="$stage/birka-$target/birka"
test "$("$BIRKA_TEST_BIN" --version)" = "birka $version"
cargo nextest run --locked -p birka --test transcript --no-tests=fail -E 'test(=wayfinder)'
