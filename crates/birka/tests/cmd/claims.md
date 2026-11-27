# Taking work from the Frontier

```console
$ birka init Demo
Project Demo

$ birka create --title Map
#1 Map [open]

$ birka create --title Build --parent 1
#2 Build [open]
Parent: #1 (position 1)

$ birka create --title Ship --parent 1 --blocked-by 2
#3 Ship [open]
Parent: #1 (position 2)
Blocked by: #2 [open]

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=session-0123456789 birka create --title Review --parent 1'
#4 Review [open]
Parent: #1 (position 3)

$ birka create --title Nested --parent 2
#5 Nested [open]
Parent: #2 (position 1)

$ birka move 4 --first
#4 Review [open]
Parent: #1 (position 1)

$ birka frontier 'demo#1'
#4 Review [open]
#2 Build [open]

$ birka --actor reviewer claim 4
#4 Review [open]
Assignee: reviewer (since [..])
Parent: #1 (position 1)

$ birka --json --actor reviewer claim 4
? 5
{[..]"code":"claim_conflict"[..]"assignee":"reviewer"[..]"state":"open"[..]}

$ birka --json frontier 1
[{[..]"number":2,"title":"Build"[..]}]

$ birka claim --next 1
#2 Build [open]
Assignee: test-actor (since [..])
Parent: #1 (position 2)
Children:
  #5 Nested [open]

$ birka --json frontier 1
[]

$ birka --json claim --next 1
? 9
{[..]"code":"frontier_empty"[..]}

$ birka close 2
#2 Build [closed: completed]
Assignee: test-actor (since [..])
Parent: #1 (position 2)
Children:
  #5 Nested [open]

$ birka claim --next '#1'
#3 Ship [open]
Assignee: test-actor (since [..])
Parent: #1 (position 3)
Blocked by: #2 [closed]

$ birka --json claim 2 --next 1
? 2
{[..]"code":"usage"[..]}

$ birka --json claim
? 2
{[..]"code":"usage"[..]}

```

## Releasing and reassigning work

```console
$ birka edit 4 --assignee maintainer
#4 Review [open]
Assignee: maintainer (since [..])
Parent: #1 (position 1)

$ birka edit 4 --no-assignee
#4 Review [open]
Parent: #1 (position 1)

$ birka --json edit 4 --assignee other --no-assignee
? 2
{[..]"code":"usage"[..]}

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=session-0123456789 birka claim --next 1'
#4 Review [open]
Assignee: codex:23456789 (since [..])
Parent: #1 (position 1)

$ birka view 4 --json
{[..]"assignee":"codex:session-0123456789","claimed_at":"[..]"[..]}

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=session-0123456789 birka edit 4 --body Notes --assignee human --add-blocked-by 3'
#4 Review [open]
Assignee: human (since [..])
Parent: #1 (position 1)
Blocked by: #3 [open]
Notes

$ birka history 4
[..]  codex:23456789  #4 created: Review
[..]  codex:23456789  #4 moved under #1
[..]  test-actor  #4 moved to position 1 under #1
[..]  reviewer  #4 claimed
[..]  test-actor  #4 assigned to maintainer
[..]  test-actor  #4 unassigned
[..]  codex:23456789  #4 claimed
[..]  codex:23456789  #4 edited
Body: Notes
[..]  codex:23456789  #4 assigned to human
[..]  codex:23456789  #4 blocked by #3

```

## Map references stay in the selected Project

```console
$ sh -c 'cd ../home && birka init Other'
Project Other

$ birka --project Other create --title Local
#1 Local [open]

$ birka --json frontier 'Other#1'
? 7
{[..]"code":"invalid"[..]}

$ birka --json claim --next 'Other#1'
? 7
{[..]"code":"invalid"[..]}

$ birka claim 'Other#1'
#1 Local [open]
Assignee: test-actor (since [..])

```
