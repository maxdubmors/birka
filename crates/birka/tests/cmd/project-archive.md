# Archiving and restoring a bound Project

```console
$ birka init Demo
Project Demo

$ birka --json project archive
? 2
{[..]"code":"usage"[..]}

$ birka --json project unarchive
? 2
{[..]"code":"usage"[..]}

$ birka project archive Demo --json
{"id":"[..]","name":"Demo","archived":true}

$ birka project archive demo --json
{"id":"[..]","name":"Demo","archived":true}

$ birka project list --json
[]

$ birka project list --all --json
[{"id":"[..]","name":"Demo","archived":true,"bindings":[[..]]}]

$ birka project current
Project Demo (binding) (archived)
  [..]

$ birka store rebuild
Events replayed: 2

$ birka project current --json
{"id":"[..]","name":"Demo","archived":true,"source":"binding","binding":{[..]}}

$ birka create --title Blocked --json
? 15
{[..]"code":"project_archived"[..]"hint":"[..]birka project unarchive Demo[..]"[..]}

$ birka init DEMO --json
? 7
{[..]"code":"invalid"[..]"hint":"[..]birka project unarchive Demo[..]"[..]}

$ birka project unarchive Demo --json
{"id":"[..]","name":"Demo","archived":false}

$ birka project unarchive demo --json
{"id":"[..]","name":"Demo","archived":false}

$ birka history --since 1 --json
[{"seq":2,"at":"[..]","actor":"test-actor","project":"[..]","kind":"project_archived","issue":null},{"seq":3,"at":"[..]","actor":"test-actor","project":"[..]","kind":"project_unarchived","issue":null}]

$ birka project list --json
[{"id":"[..]","name":"Demo","archived":false,"bindings":[[..]]}]

$ birka project archive missing --json
? 3
{[..]"code":"project_not_found"[..]}

$ birka project unarchive missing --json
? 3
{[..]"code":"project_not_found"[..]}

$ birka create --title Restored
#1 Restored [open]

$ sh -c '/bin/mkdir -p "$HOME/.codex" && printf "%s" "$1" > "$HOME/.codex/session_index.jsonl"' sh '{"id":"archive-session","thread_name":"Archive session"}'

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=archive-session birka project archive Demo'
Project Demo (archived)

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=archive-session birka view 1'
#1 Restored [open]

$ birka history --since 4 --json
[{"seq":5,"at":"[..]","actor":"codex:archive-session","project":"[..]","kind":"project_archived","issue":null}]

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=archive-session birka project unarchive Demo'
Project Demo

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=archive-session birka whoami --json'
{[..]"display_name":"Archive session","display_name_source":"harness:codex"[..]}

$ birka project unbind
Unbound [..]

$ birka init -- -work
Project -work

$ birka project archive -- -work
Project -work (archived)

$ birka --json create --title Blocked
? 15
{[..]"code":"project_archived"[..]"hint":"[..]birka project unarchive -- -work[..]"[..]}

$ birka project unarchive -- -work
Project -work

```
