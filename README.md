<img src="assets/icon.svg" width="64" height="64" alt="">

# birka

Created in [T3 Code](https://t3.codes).

The Store needs a local filesystem. Set `BIRKA_DATA_DIR` to a local directory if your home is on a network mount or birka cannot identify a FUSE mount as local.

To add a command as an executable on `PATH`, see the [Plugin author guide](docs/plugins.md).

## Live Issue list

Run `birka serve` in a bound Project and open the URL it prints. The list updates as other CLI processes write to the Store. Leave the command running while you browse. Set `[serve] port` in your config or pass `--port` to override the default of 8080.

To embed the UI in a local build, run `bun install --frozen-lockfile` and `bun run build` from `web/`, then `cargo build -p birka`. Building from a checkout without the compiled bundle embeds a placeholder page.

For frontend development, run `bun run dev` from `web/` after installing the dependencies. It starts Vite and a loopback server on a temporary Store populated through the CLI.

## For packagers

birka requires SQLite 3.51.3 or newer at runtime. This minimum includes the fix for a WAL reset race that can corrupt a Store when one process writes while another checkpoints. See [SQLite's description of the WAL-reset bug](https://sqlite.org/wal.html#the_wal_reset_bug).

Run `birka version --json` on the packaged binary to check the loaded SQLite version. Commands that open a Store exit with `sqlite_unsupported` (11) when the loaded library is too old.
