#!/usr/bin/env bash
# Cargo republishes from the checkout. Verify its inputs against the tested
# crates, including when resuming after crates.io accepted only birka-core.
set -euo pipefail
version=${1:?usage: publish-crates.sh VERSION}
tar -xzf "target/candidates/birka-$version.crate" -C crates/birka \
    --strip-components=1 "birka-$version/web-dist"
cargo package --locked --allow-dirty --no-verify -p birka-core -p birka
packages=()
for name in birka-core birka; do
    file="$name-$version.crate"
    cmp "target/candidates/$file" "target/package/$file"
    index="target/$name.index"
    status=$(curl -sS --retry 3 -o "$index" -w '%{http_code}' "https://index.crates.io/bi/rk/$name")
    case "$status" in
        200) published=$(jq -sr --arg v "$version" '.[] | select(.vers == $v) | .cksum' "$index") ;;
        404) published='' ;;
        *) echo "Reading the $name registry index returned HTTP $status" >&2; exit 1 ;;
    esac
    if [[ -n $published ]]; then
        echo "$published  target/candidates/$file" | shasum -a 256 --check
    else
        packages+=(-p "$name")
    fi
done
if (( ${#packages[@]} )); then
    bash scripts/nightly-red.sh --check
    cargo publish --locked --allow-dirty "${packages[@]}"
fi
