#!/usr/bin/env bash
# Installs on a dev machine every tool `cargo xtask ci` and `cargo xtask mutants`
# require, at the versions CI pins. The binaries go to cargo's bin directory,
# which cargo puts first on PATH for xtask even when the shell lacks it.
set -euo pipefail
cd "$(dirname "$0")/.."

rustup component add clippy rustfmt rust-analyzer rust-src
# The crates CI installs with taiki-e/install-action, as `name@version`.
for crate in $(sed -n 's/^ *tool: //p' .github/workflows/ci.yml | tr ',' ' '); do
    cargo install --locked "$crate"
done
bash scripts/install-linters.sh "${CARGO_HOME:-$HOME/.cargo}/bin"
