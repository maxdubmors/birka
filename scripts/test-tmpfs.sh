#!/usr/bin/env bash
# Keep the limit and all writes private to this test, including on a dev machine.
set -euo pipefail
mountpoint=$(mktemp -d)
trap 'rmdir "$mountpoint"' EXIT
sudo mount -t tmpfs -o "size=4M,uid=$(id -u),gid=$(id -g),mode=0700" tmpfs "$mountpoint"
trap 'sudo umount "$mountpoint" && rmdir "$mountpoint"' EXIT
BIRKA_TEST_TMPFS="$mountpoint" cargo nextest run --locked -p birka --features nightly-tests \
    --test issue_changes --no-tests=fail -E 'test(/^nightly::/)'
