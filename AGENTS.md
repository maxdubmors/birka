# AGENTS.md

birka is a local Issue tracker for parallel agent sessions: a Rust workspace (CLI over an SQLite event-log Store) with an embedded Vue web UI built by Bun and Vite.

## Project map

- `crates/birka/` - CLI, `birka serve`, GitHub import; embeds `web-dist/`. CLI scenarios in `tests/cmd/*.md`
- `crates/birka-core/` - Store and Issue model, state machine tests
- `crates/birka-testkit/` - `Sandbox` for isolated multi-process tests
- `xtask/` - `cargo xtask` checks and generators
- `web/` - Vue UI, Playwright and `bun test` suites
- `docs/adr/` - decisions; `docs/contract/` - JSON schemas of `--json` output; `docs/agents/` - agent guides
- `GLOSSARY.md` - domain vocabulary; `CODING_STANDARDS.md` - review rules
- `scripts/` - release, nightly and tool-install scripts

<important if="you need to run commands to build, test, lint, or work with the tracker">

Every `cargo xtask` run ends with `xtask <command>: ok` or `xtask <command>: failed: <reason>`. Details for each command are in `docs/agents/testing.md`.

| Command | What it does |
|---|---|
| `cargo xtask check` | Format, Clippy and tests of changed crates and their dependents; run after every edit |
| `cargo xtask ci` | Full PR checks for Linux and macOS; tools via `bash scripts/install-tools.sh` |
| `cargo xtask deslop [--update]` | Architecture lint against `.deslop-please.allow` |
| `cargo xtask visibility [base]` | Report widened Rust visibility since `base` (default `origin/main`) |
| `cargo xtask linux-check` | Check `cfg(target_os = "linux")` code on macOS |
| `cargo xtask mutants [base]` | Mutate changed `birka-core` lines; not concurrently with `ci` |
| `cargo xtask base-bin [base]` | Build `birka` at the merge base, for `BIRKA_TEST_BIN` |
| `cargo xtask schema` | Regenerate `docs/contract/` after adding a `--json` field |
| `cargo xtask record-github` | Re-record GitHub import fixtures with the real `gh` |
| `cargo xtask install-hooks` | Enable the pre-commit format hook, once per clone |
| `bun run build` / `dev` / `ci` / `fmt` (in `web/`) | Build the UI bundle / dev server / web checks / format |
| `birka view N --json` | Read Issue N |
| `birka adapter` | Instructions for every other tracker operation |
</important>

<important if="you are reading, creating, updating, or closing an Issue, or referring to one in a commit, PR, doc, or code">

- Issues live in the local birka Project `birka`, not GitHub ([ADR 0016](docs/adr/0016-birka-tracks-itself.md)).
- Outside birka write `birka#N`: a bare `#N` on GitHub links to a PR.
- Close the Issue in birka after its PR is merged, attaching the PR with `--add-ref github:maxdubmors/birka#<PR>`. Work without a PR closes the Issue when it is done.
</important>

<important if="you are handling a GitHub Issue">
GitHub Issues only receive reports from other people and CI (`nightly red`). Before working on one, move it into birka with an external reference `github:maxdubmors/birka#N`.
</important>

<important if="you are triaging an Issue or applying triage labels">
Labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. They match the role names used by the skills one to one.
</important>

<important if="you are exploring an unfamiliar area, naming a domain concept, or making a design decision">
Read `GLOSSARY.md` and the ADRs in `docs/adr/` that touch the area, and use the glossary's terms. If your output contradicts an ADR, say so explicitly. See `docs/agents/domain.md`.
</important>

<important if="you are writing or changing tests, or deciding which tests a change needs">
Follow `docs/agents/testing.md`: the lowest test level that reproduces the bug, and the table of required tests by change type (write operation, error code, Store schema, view-model, `fix:`).
</important>

<important if="you are reviewing, refactoring, or cleaning up code">
Follow `CODING_STANDARDS.md`.
</important>

<important if="you are changing files under web/">
Read the `Web UI` sections of both `docs/agents/testing.md` (build loop, screenshots) and `CODING_STANDARDS.md` (review rules).
</important>

<important if="you are writing a commit message">

- Use Conventional Commits: release-plz reads subjects and breaking-change markers to choose versions and write the changelog.
- In the body, list each non-obvious decision as "decision — why": deviations from the Issue or ADRs, behaviour a review demanded, rejected trade-offs. The next agent sees the commit, not your thread.
- Reference the Issue with a `Refs: birka#N` trailer, not `Closes #N`: GitHub cannot close a birka Issue.
</important>

<important if="you are fixing findings from a review">
Before the final commit, get a new review of the diff from the reviewed commit (`git diff <reviewed commit>`).
A finding marked «вне Issue» becomes a new birka Issue, not a change in this diff.
</important>
