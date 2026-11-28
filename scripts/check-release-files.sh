#!/usr/bin/env bash
# Run in target/distrib. Every native job must supply the file its formula installs.
set -euo pipefail
targets=$(jq -er '.ci.github.artifacts_matrix.include[].targets[]' dist-manifest.json)
while IFS= read -r target; do
    archive="birka-$target.tar.xz"
    digest=$(shasum -b -a 256 "$archive")
    grep -Fxq "$digest" sha256.sum
    grep -Fxq "$digest" "$archive.sha256"
    if ! grep -F -A1 "/$archive\"" birka.rb | grep -Fq "sha256 \"${digest%% *}\""; then
        echo "Homebrew URL and sha256 do not match $archive" >&2
        exit 1
    fi
done <<< "$targets"
