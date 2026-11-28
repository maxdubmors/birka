#!/usr/bin/env bash
set -euo pipefail
version=${1:?usage: build-release-installers.sh VERSION}
dist build --artifacts=global --no-local-paths -o json > target/manifest.json
scripts="$PWD/scripts"
cd target/distrib
mv ../manifest.json dist-manifest.json
bash "$scripts/check-release-files.sh"

# dist writes an updater receipt by default, even when no updater is shipped.
{ head -n 1 birka-installer.sh; echo 'BIRKA_DISABLE_UPDATE=1'; tail -n +2 birka-installer.sh; } > installer.tmp
mv installer.tmp birka-installer.sh
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
env -i HOME="$stage" PATH="$PATH" BIRKA_DOWNLOAD_URL="file://$PWD" sh birka-installer.sh
test "$("$stage/.local/bin/birka" --version)" = "birka $version"
test ! -e "$stage/.config/birka/birka-receipt.json"
