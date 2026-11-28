#!/usr/bin/env bash
# Installs the pinned actionlint and shellcheck into the directory given, or for
# CI into $RUNNER_TEMP/linters, which it adds to $GITHUB_PATH. taiki-e/install-action
# has no actionlint. The checksums come from actionlint_<version>_checksums.txt
# and from the digests GitHub lists for the shellcheck release assets.
set -euo pipefail

actionlint=1.7.12
shellcheck=0.11.0
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)
        actionlint_platform=linux_amd64
        actionlint_sha=8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8
        shellcheck_platform=linux.x86_64
        shellcheck_sha=b7af85e41cc99489dcc21d66c6d5f3685138f06d34651e6d34b42ec6d54fe6f6 ;;
    Darwin-arm64)
        actionlint_platform=darwin_arm64
        actionlint_sha=aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f
        shellcheck_platform=darwin.aarch64
        shellcheck_sha=339b930feb1ea764467013cc1f72d09cd6b869ebf1013296ba9055ab2ffbd26f ;;
    *) echo "no pinned linter builds for $(uname -sm)" >&2; exit 1 ;;
esac

bin=${1:-$RUNNER_TEMP/linters}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Downloads <url> as <archive> and checks it against <sha256>.
fetch() {
    curl -fsSL -o "$work/$2" "$1"
    (cd "$work" && echo "$3  $2" | shasum -a 256 -c -)
}

archive=actionlint_${actionlint}_${actionlint_platform}.tar.gz
fetch "https://github.com/rhysd/actionlint/releases/download/v$actionlint/$archive" "$archive" "$actionlint_sha"
tar -xzf "$work/$archive" -C "$work" actionlint

archive=shellcheck-v$shellcheck.$shellcheck_platform.tar.gz
fetch "https://github.com/koalaman/shellcheck/releases/download/v$shellcheck/$archive" "$archive" "$shellcheck_sha"
tar -xzf "$work/$archive" -C "$work" "shellcheck-v$shellcheck/shellcheck"

mkdir -p "$bin"
install -m 0755 "$work/actionlint" "$work/shellcheck-v$shellcheck/shellcheck" "$bin/"
if [ $# -eq 0 ]; then
    echo "$bin" >> "$GITHUB_PATH"
fi
