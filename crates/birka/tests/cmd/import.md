# Import a JSON snapshot, scratch directory or GitHub repository

```console
$ birka init Demo
Project Demo

$ birka import --from github owner/repo --json
? 12
{[..]"code":"source_unavailable"[..]"hint":"[..]gh auth status[..]}

$ birka import --from github owner --json
? 2
{[..]"code":"usage"[..]"hint":"Use birka import --from github OWNER/REPO."[..]}

$ sh -c 'printf "%s" "$1" | birka --json import -' sh '{"version":1,"source":"tracker","labels":[],"issues":[],"extra":true}'
? 7
{[..]"code":"invalid"[..]unknown field [..]extra[..]}

$ sh -c 'printf "%s" "$1" > issues.json' sh '{"version":1,"source":"tracker","labels":[],"issues":[{"ref":"one","number":1,"title":"One","body":"","state":"open","created_at":"2018-01-01T00:00:00Z","author":"writer","labels":[],"blocked_by":[],"comments":[],"refs":[{"system":"tracker","key":"one"}]}]}'

$ birka import issues.json --dry-run
Would create #1  one

$ birka --json import issues.json --dry-run
{"created":[{"ref":"one","number":1}],"skipped":[],"labels":[],"warnings":[]}

$ birka create --title Local
#1 Local [open]

$ birka import --json issues.json
? 13
{[..]"code":"import_conflict"[..]"numbers":[1][..]}

$ birka --project Absent --json import issues.json
? 3
{[..]"code":"project_not_found"[..]}

$ sh -c 'cd ../home && birka init Other'
Project Other

$ sh -c 'birka --project Other import --json - < issues.json'
{"created":[{"ref":"one","number":1}],"skipped":[],"labels":[],"warnings":[],"mapping":{"one":1}}

$ birka import --project Other issues.json
Skipped #1  one

$ birka --json import missing.json
? 7
{[..]"code":"invalid"[..]missing.json[..]}

$ sh -c 'printf "%s" "$1" | birka import -' sh '{"version":1,"source":"tracker","labels":[],"issues":[]}'
No changes.

$ sh -c 'printf "%s" "$1" | birka import -' sh '{"version":1,"source":"tracker","labels":[{"name":"Docs"}],"issues":[]}'
Created Label Docs

$ sh -c '/bin/mkdir -p .scratch/demo && printf "# Demo\n" > .scratch/demo/map.md && : > .scratch/demo/notes.md'

$ birka import --from scratch .scratch --dry-run
Would create Label wayfinder:map
Would create #2  .scratch/demo/map.md
Warning: Skipped Markdown file: .scratch/demo/notes.md

```
