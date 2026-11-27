#!/usr/bin/env bash
# taiki-e/install-action has no actionlint, so CI installs the pinned release here.
# The checksums come from the release's actionlint_<version>_checksums.txt.
set -euo pipefail

version=1.7.12
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) platform=linux_amd64 sha=8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8 ;;
    Darwin-arm64) platform=darwin_arm64 sha=aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f ;;
    *) echo "no pinned actionlint build for $(uname -sm)" >&2; exit 1 ;;
esac

archive=actionlint_${version}_${platform}.tar.gz
bin="$RUNNER_TEMP/actionlint"
mkdir -p "$bin"
curl -fsSL -o "$bin/$archive" "https://github.com/rhysd/actionlint/releases/download/v$version/$archive"
(cd "$bin" && echo "$sha  $archive" | shasum -a 256 -c -)
tar -xzf "$bin/$archive" -C "$bin" actionlint
echo "$bin" >> "$GITHUB_PATH"
