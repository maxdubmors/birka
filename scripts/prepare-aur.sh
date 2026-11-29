#!/usr/bin/env bash
# Pin makepkg sources to the same files that passed the release checks.
set -euo pipefail
version=${1:?usage: prepare-aur.sh VERSION}
checksum() {
    shasum -a 256 "$1" | cut -d ' ' -f 1
}
crate=$(checksum "target/package/birka-$version.crate")
x64=$(checksum target/distrib/birka-x86_64-unknown-linux-musl.tar.xz)
arm=$(checksum target/distrib/birka-aarch64-unknown-linux-musl.tar.xz)
for name in birka birka-bin; do
    mkdir -p "target/aur/$name"
    sed -e "s/@VERSION@/$version/g" -e "s/@CRATE_SHA256@/$crate/g" \
        -e "s/@X86_64_SHA256@/$x64/g" -e "s/@AARCH64_SHA256@/$arm/g" \
        "packaging/aur/$name/PKGBUILD.in" > "target/aur/$name/PKGBUILD"
    bash -n "target/aur/$name/PKGBUILD"
done
