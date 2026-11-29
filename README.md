<img src="assets/icon.svg" width="64" height="64" alt="">

# birka

birka is a local Issue tracker for people working with parallel agent sessions.

Created in [T3 Code](https://t3.codes).

## Install

Choose one command for your platform. The release archives support Apple Silicon macOS and x86-64 or ARM64 Linux.

| Channel | Command |
| --- | --- |
| Shell installer | `curl --proto '=https' --tlsv1.2 -LsSf https://github.com/maxdubmors/birka/releases/latest/download/birka-installer.sh \| sh` |
| Homebrew | `brew install maxdubmors/tap/birka` |
| Cargo binstall | `cargo binstall birka` |
| Arch (release binary) | `paru -S birka-bin` |
| Arch (build from source) | `paru -S birka` |
| Cargo (build from source) | `cargo install --locked birka` |

The shell installer defaults to `~/.local/bin`. Set `BIRKA_INSTALL_DIR` to choose the destination. Run `birka --version` to check the installation and use the same channel for updates.

The Store needs a local filesystem. Set `BIRKA_DATA_DIR` to a local directory if your home is on a network mount or birka cannot identify a FUSE mount as local.

To add a command as an executable on `PATH`, see the [Plugin author guide](docs/plugins.md).

## Live Issue list

Run `birka serve` in a bound Project and open the URL it prints. The list updates as other CLI processes write to the Store. Leave the command running while you browse. Set `[serve] port` in your config or pass `--port` to override the default of 8080.

To embed the UI in a local build, run `bun install --frozen-lockfile` and `bun run build` from `web/`, then `cargo build -p birka`. Building from a checkout without the compiled bundle embeds a placeholder page.

The published `.crate` includes the compiled UI, so Cargo and AUR source installs need only the Rust build tools. For an installation from Git with the UI, build the bundle in the checkout first, then run `cargo install --locked --path crates/birka`.

For frontend development, run `bun run dev` from `web/` after installing the dependencies. It starts Vite and a loopback server on a temporary Store populated through the CLI.

## For packagers

birka requires SQLite 3.51.3 or newer at runtime. This minimum includes the fix for a WAL reset race that can corrupt a Store when one process writes while another checkpoints. See [SQLite's description of the WAL-reset bug](https://sqlite.org/wal.html#the_wal_reset_bug).

Run `birka version --json` on the packaged binary to check the loaded SQLite version. Commands that open a Store exit with `sqlite_unsupported` (11) when the loaded library is too old.

Official binaries bundle SQLite. Packagers linking the system library can set `LIBSQLITE3_SYS_USE_PKG_CONFIG=1`. GitHub Releases include a combined `sha256.sum` for the archives.

See the [release guide](docs/release.md) to configure the distribution channels or rehearse a release.

## License

birka is available under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
