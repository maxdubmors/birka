#!/usr/bin/env bash
# Only the newest stable release advances Homebrew, AUR and releases/latest.
set -euo pipefail
bash "$(dirname "$0")/nightly-red.sh" --check
released=$(gh api --paginate 'repos/{owner}/{repo}/releases?per_page=100' \
    --jq '.[] | select(.draft == false and .prerelease == false) | .tag_name')
newest=$(printf '%s\n' "$GITHUB_REF_NAME" "$released" | awk '/^v[0-9]+\.[0-9]+\.[0-9]+$/' | sort -V | tail -1)
if [[ $GITHUB_REF_NAME == "$newest" ]]; then
    echo "latest=true"
else
    echo "latest=false"
fi
