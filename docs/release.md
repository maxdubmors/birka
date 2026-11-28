# Releasing birka

Release-plz opens a PR on `main` with the shared version of `birka` and `birka-core` and a changelog from Conventional Commits. Merge the PR to cut the release. Release-plz tags the candidate and dispatches `release.yml` at that tag. The dispatch lets GitHub's built-in token start the workflow for a tag it created.

The web build records the shipped files in `crates/birka/web-ui.sha256`. Include its changes when committing a UI change so release-plz sees the change in the CLI package. The release workflow builds the web UI once, packages both crates, verifies the archived UI and installs the unpacked CLI with Bun absent from `PATH`. It checks the core archive against the checksum in the CLI lockfile before using it as a Cargo path patch. Each native runner embeds the UI from the verified crate, extracts its dist archive and runs the version check and the wayfinder transcript against that executable.

After all three archives pass, dist writes the shell installer, Homebrew formula and checksums. An open Issue titled `nightly red` blocks publication. The workflow publishes the two crates and the GitHub Release, then updates the tap and both AUR packages.

## Channel setup

- Allow GitHub Actions to create pull requests in the repository settings.
- Create and initialize `maxdubmors/homebrew-tap` and set `HOMEBREW_TAP_TOKEN` to a token with Contents write access to that repository.
- Register the AUR maintainer's public SSH key and set `AUR_SSH_PRIVATE_KEY` to the corresponding private key with access to `birka` and `birka-bin`.
- For the initial publication of new crate names, set a short-lived crates.io token with permission to publish both as `CARGO_BOOTSTRAP_TOKEN`. After the first release, register `maxdubmors/birka` and workflow `release.yml` as the trusted publisher on both crates, then remove the bootstrap secret. Subsequent releases obtain a token through GitHub OIDC.

## Rehearse and retry

Run `gh workflow run release.yml --ref <branch>` or push a `release-test-*` tag to exercise packaging, installation and the three native archives. Validation runs also keep the rendered PKGBUILDs and release files as workflow artifacts. Only an exact `vMAJOR.MINOR.PATCH` tag matching the workspace version publishes.

After resolving a blocker, rerun the failed jobs of the original run with `gh run rerun <run-id> --failed` to keep the verified artifacts. Publishing can resume an incomplete draft or a partially published pair of crates.

Stable releases share a queue. On a retry, each publisher checks for an open `nightly red` Issue again. Only the newest stable version updates Homebrew, AUR and GitHub’s latest release.
