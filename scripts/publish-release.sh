#!/usr/bin/env bash
# A failed upload can leave a draft. Only drafts may have their assets replaced.
set -euo pipefail
tag=${1:?usage: publish-release.sh TAG LATEST}
latest=${2:?missing latest flag}
if draft=$(gh release view "$tag" --json isDraft --jq .isDraft); then
    if [[ $draft == false ]]; then
        tmp=$(mktemp -d)
        trap 'rm -rf "$tmp"' EXIT
        gh release download "$tag" --dir "$tmp"
        diff -qr target/release-files "$tmp"
        exit 0
    fi
else
    gh release create "$tag" --draft --verify-tag --generate-notes --title "$tag"
fi
gh release upload "$tag" target/release-files/* --clobber
gh release edit "$tag" --draft=false --latest="$latest"
