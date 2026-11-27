# birka issue tracker

## Conventions

Run tracker commands in the selected Project with `--json`. Read successful
responses from stdout and `error.code`, `error.hint` and `error.data` from
stderr on failure. birka resolves the session Actor.

```sh
birka project current --json
```

Pass bare Issue numbers to commands. In prose, refer to an Issue by title and
number, for example **Choose a format** (#2). The examples below start in an
empty Project. Use the `number` from each creation response in your Project.
Pipe Markdown bodies and comments to `--body-file -`. For every body edit,
read the Issue first and pass its `revision` with `--if-revision`.

**PRs as a request surface: no.**

## When a skill says "publish to the issue tracker"

Create an Issue with the skill's title and Markdown body. For a wayfinder
map, attach the `wayfinder:map` Label. Check the Project's vocabulary and
create any required Label that is missing.

```sh
birka label list --json
birka label create wayfinder:map --json
birka create --title 'Portable export' --label wayfinder:map --body-file - --json <<'MD'
## Destination
Choose an export format for notes.

## Decisions so far
MD
```

## When a skill says "fetch the relevant ticket"

Read the Issue by number. The response includes its body, revision, Labels,
comments, children and blockers.

```sh
birka view 1 --json
```

## Wayfinding operations

Find the map by Label. Each ticket is a direct child of the map with a
`wayfinder:research`, `wayfinder:prototype`, `wayfinder:grilling` or
`wayfinder:task` Label. Use `--parent` when creating or attaching a child.
Put `--add-blocked-by` on the ticket that must wait, or use `--blocked-by`
at creation if the blocker's number is already known.

```sh
birka list --label wayfinder:map --json
birka label create wayfinder:research --json
birka label create wayfinder:prototype --json
printf '%s\n' 'Which format can both readers open?' | birka create --title 'Choose a format' --label wayfinder:research --parent 1 --body-file - --json
printf '%s\n' 'Can we round-trip a note?' | birka create --title 'Try the reader' --label wayfinder:prototype --parent 1 --body-file - --json
birka edit 3 --add-blocked-by 2 --json
```

Inspect the Frontier to see open, unassigned children with no open blockers
in map order. To start work, select and claim the next ticket in **one**
operation. Make the Claim your first write and work on the Issue it returns.

```sh
birka frontier 1 --json
birka claim --next 1 --json
```

Resolve by posting the answer as a Markdown comment, then closing the ticket.
For research, this comment replaces the `research/<name>` branch and holds
the findings and sources. Read the map again and append a one-line decision
with the ticket's title and number to **Decisions so far**. Send the entire
updated body, preserving the other entries and sections, with the `revision`
you just read. Here the map is still at revision 1.

```sh
printf '%s\n' 'Both readers accept JSON.' | birka comment 2 --body-file - --json
birka close 2 --json
birka view 1 --json
birka edit 1 --if-revision 1 --body-file - --json <<'MD'
## Destination
Choose an export format for notes.

## Decisions so far
- **Choose a format** (#2) — Both readers accept JSON.
MD
```

If the human named a ticket, claim that number directly. Keep prototype
artifacts on their branch or outside the working copy and attach an external
reference to the ticket.

```sh
birka claim 3 --json
birka edit 3 --add-ref branch:export-reader --json
```

## Default triage labels

Use the role mapping in `docs/agents/triage-labels.md` when the repository
provides one. Otherwise use these five Labels.

| Role | Meaning |
| --- | --- |
| `needs-triage` | A maintainer needs to assess the Issue. |
| `needs-info` | The reporter needs to supply more information. |
| `ready-for-agent` | An agent can implement the Issue independently. |
| `ready-for-human` | A human needs to implement the Issue. |
| `wontfix` | The maintainer has declined the request. |

Find unlabeled Issues and filter by a triage Label. When the role changes,
remove the old Label and add the new one in a single edit.

```sh
birka label create needs-triage --json
birka label create ready-for-agent --json
printf '%s\n' 'Document the format and a sample note.' | birka create --title 'Document export' --body-file - --json
birka list --no-label --json
birka edit 4 --add-label needs-triage --json
birka list --label needs-triage --comments --json
birka edit 4 --remove-label needs-triage --add-label ready-for-agent --json
```

For triage's `.out-of-scope/` records, keep one Issue per rejected concept.
Look up prior decisions across all states. Link matching requests to the
existing record. For a new concept, record the rationale and related Issue
numbers, attach `out-of-scope` and close it as `not_planned`.

```sh
birka label create out-of-scope --json
birka list --label out-of-scope --state all --json
printf '%s\n' 'Export is for local files. Accounts and hosting are outside its scope.' | birka create --title 'Hosted export' --label out-of-scope --body-file - --json
birka close 5 --reason not_planned --json
```

Keep the glossary, ADRs, handoffs and edits to `CLAUDE.md` or `AGENTS.md` in
the repository.

## Error handling

| `error.code` | Action |
| --- | --- |
| `project_not_found` | Stop and give the human the hint. Leave Project initialization to them. |
| `config_invalid` | Stop and give the human the hint. Leave the configuration files for them to fix. |
| `sqlite_unsupported` | Stop and give the human the hint. |
| `claim_conflict` | Report `assignee` and `claimed_at` from `error.data`. Leave the Claim with its owner. |
| `revision_conflict` | Re-read the Issue, reapply your change to its latest body and retry with the new revision. Stop after three retries. |
| `busy` | Pause and retry the same command up to three times. If it still fails, stop and report the error. |
| `frontier_empty` | List the map's open children as below. Show each assignee and the open blockers from `blocked_by`, then stop. |
| `invalid` for a missing Label named by the skill | Create the exact requested Label and retry the operation. Confirm any suggested alternative spelling with the human before using it. |
| Any other error | Stop and report the code, message and hint. |

```sh
birka list --parent 1 --state open --json
```
