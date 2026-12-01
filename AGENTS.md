## Agent skills

### Issue tracker

Issues live in the local birka Project `birka`. Read an Issue with `birka view N --json`; for any other tracker operation, run `birka adapter` and follow its instructions. Outside birka (commits, PRs, docs, code) refer to an Issue as `birka#N`: a bare `#N` on GitHub links to a PR. GitHub Issues only receive reports from other people and CI (`nightly red`); move one into birka with an external reference `github:maxdubmors/birka#N` before you work on it. See [ADR 0016](docs/adr/0016-birka-tracks-itself.md).

### Triage labels

Default five-role vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` + `docs/adr/` at the repo root. See `docs/agents/domain.md`.

For test levels, required coverage by change, and local checks, see [Testing](docs/agents/testing.md).

For review, refactoring or cleanup, follow [CODING_STANDARDS.md](CODING_STANDARDS.md).

For `web/` changes, read the `Web UI` sections of both files: build loop and screenshots in Testing, review rules in CODING_STANDARDS.md.

### Commits

Use Conventional Commits. Release-plz reads the commit subjects and breaking-change markers to choose versions and write the changelog.

The commit body lists each non-obvious decision as "decision — why": deviations from the issue or ADRs, behaviour a review demanded, trade-offs you rejected. The next agent sees the commit, not your thread.

Reference the Issue with a `Refs: birka#N` trailer instead of `Closes #N`: GitHub cannot close a birka Issue. Close the Issue in birka after its PR is merged and attach the PR with `--add-ref github:maxdubmors/birka#<PR>`. Work without a PR closes the Issue when it is done.

Fixes made after a review get their own review on the diff from the reviewed commit (`git diff <reviewed commit>`) before the final commit.
