#!/usr/bin/env bash
set -euo pipefail
cd "${1:?usage: publish-homebrew.sh TAP_CHECKOUT}"
mkdir -p Formula
gh release download "$GITHUB_REF_NAME" --repo "$GITHUB_REPOSITORY" --pattern birka.rb --dir Formula --clobber
git add Formula/birka.rb
if ! git diff --cached --quiet; then
    git -c user.name=github-actions -c user.email=github-actions@users.noreply.github.com commit -m "birka $GITHUB_REF_NAME"
    git push
fi
