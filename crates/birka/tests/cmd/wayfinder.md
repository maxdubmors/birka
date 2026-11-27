# Two sessions work through a wayfinder map

The map starts at revision 1. The second ticket needs the first decision.

```console
$ birka init Export --json
{[..]"name":"Export"[..]}

$ birka label create wayfinder:map --json
{[..]"name":"wayfinder:map"[..]}

$ birka label create wayfinder:research --json
{[..]"name":"wayfinder:research"[..]}

$ sh -c 'printf "## Decisions so far\n" | birka create --title Export --label wayfinder:map --body-file - --json'
{[..]"number":1,"title":"Export",[..]"body":"## Decisions so far[..]"[..]"revision":1,[..]}

$ sh -c 'printf "Which format?" | birka create --title Format --parent 1 --label wayfinder:research --body-file - --json'
{[..]"number":2,"title":"Format"[..]"position":1,[..]}

$ sh -c 'printf "Which reader?" | birka create --title Reader --parent 1 --label wayfinder:research --blocked-by 2 --body-file - --json'
{[..]"number":3,"title":"Reader"[..]"position":2,"blocked_by":[{[..]"number":2,"state":"open"}],"open_blockers":1,[..]}

```

Both processes ask for the next ticket. Only one can take Format. Keep the
Actors of the winning and waiting sessions for their subsequent writes.

```console
$ sh -c 'claim() { if BIRKA_ACTOR=$1 birka claim --next 1 --json >/dev/null; then echo "$1" >owner; else test "$?" = 9 && echo "$1" >waiting; fi; }; claim alice & pid=$!; claim bob && wait "$pid"'
{[..]"code":"frontier_empty"[..]}

$ sh -c 'read -r actor <owner && birka list --parent 1 --assignee "$actor" --json'
[{[..]"number":2,"title":"Format"[..]}]

$ birka list --parent 1 --state open --json
[{[..]"number":2,"title":"Format"[..]"assignee":"[..]"[..]"open_blockers":0,[..]},{[..]"number":3,"title":"Reader"[..]"assignee":null,[..]"blocked_by":[{[..]"number":2,"state":"open"}],"open_blockers":1,[..]}]

$ sh -c 'read -r actor <owner && printf "Both readers accept JSON." | BIRKA_ACTOR="$actor" birka comment 2 --body-file - --json'
{[..]"number":2,[..]"comments":[{[..]"body":"Both readers accept JSON."}][..]}

$ sh -c 'read -r actor <owner && BIRKA_ACTOR="$actor" birka close 2 --json'
{[..]"number":2,[..]"state":"closed",[..]"close_reason":"completed"[..]"body":"Both readers accept JSON."[..]}

$ sh -c 'read -r actor <waiting && BIRKA_ACTOR="$actor" birka claim --next 1 --json'
{[..]"number":3,"title":"Reader"[..]"assignee":"[..]"[..]"blocked_by":[{[..]"number":2,"state":"closed"}],"open_blockers":0,[..]}

$ sh -c 'read -r actor <waiting && printf "Use the built-in reader." | BIRKA_ACTOR="$actor" birka comment 3 --body-file - --json'
{[..]"number":3,[..]"body":"Use the built-in reader."[..]}

$ sh -c 'read -r actor <waiting && BIRKA_ACTOR="$actor" birka close 3 --json'
{[..]"number":3,[..]"state":"closed",[..]"close_reason":"completed"[..]}

```

Two sessions have read map revision 1. The first posts its decision. The
second must read the new body and preserve that entry when adding its own.

```console
$ birka view 1 --json
{[..]"body":"## Decisions so far[..]"[..]"revision":1,[..]}

$ sh -c 'read -r actor <owner && printf "## Decisions so far\n- **Format** (#2) — JSON.\n" | BIRKA_ACTOR="$actor" birka edit 1 --if-revision 1 --body-file - --json'
{[..]"body":"## Decisions so far[..]- **Format** (#2) — JSON.[..]"[..]"revision":2,[..]}

$ sh -c 'read -r actor <waiting && printf "## Decisions so far\n- **Reader** (#3) — Built-in.\n" | BIRKA_ACTOR="$actor" birka edit 1 --if-revision 1 --body-file - --json'
? 6
{[..]"code":"revision_conflict"[..]"revision":2[..]}

$ birka view 1 --json
{[..]"body":"## Decisions so far[..]- **Format** (#2) — JSON.[..]"[..]"revision":2,[..]}

$ sh -c 'read -r actor <waiting && printf "## Decisions so far\n- **Format** (#2) — JSON.\n- **Reader** (#3) — Built-in.\n" | BIRKA_ACTOR="$actor" birka edit 1 --if-revision 2 --body-file - --json'
{[..]"body":"## Decisions so far[..]- **Format** (#2) — JSON.[..]- **Reader** (#3) — Built-in.[..]"[..]"revision":3,[..]}

$ birka view 1
#1 Export [open]
Labels: wayfinder:map
## Decisions so far
- **Format** (#2) — JSON.
- **Reader** (#3) — Built-in.

Children:
  #2 Format [closed]
  #3 Reader [closed]

$ birka claim --next 1 --json
? 9
{[..]"code":"frontier_empty"[..]}

$ birka list --parent 1 --state open --json
[]

```
