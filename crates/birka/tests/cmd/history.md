# Reading an Issue's history

```console
$ birka init Demo
Project Demo

$ birka create --title First --body Draft
#1 First [open]
Draft

$ birka create --title Second
#2 Second [open]

$ birka history 'Demo#1' --json
[{"seq":2,"at":"[..]","actor":"test-actor","project":"[..]","kind":"issue_created","issue":{"id":"[..]","number":1},"title":"First","body":"Draft"}]

```

## Polling after the last processed sequence number

```console
$ birka project unbind
Unbound [..]

$ birka --json history --since 2 --all-projects
[{"seq":3,"at":"[..]","actor":"test-actor","project":"[..]","kind":"issue_created","issue":{"id":"[..]","number":2},"title":"Second","body":""}]

$ birka init Other
Project Other

$ birka history --since 2 --json
[{"seq":4,"at":"[..]","actor":"test-actor","project":"[..]","kind":"project_created","issue":null,"name":"Other"}]

$ birka --project Demo history --since 3 --json
[]

```

## A person can read who changed which fields

```console
$ birka --actor writer edit 'Demo#1' --title Revised --body Published
#1 Revised [open]
Published

$ birka --actor writer edit 'Demo#1' --title Final
#1 Final [open]
Published

$ birka --actor reviewer close 'Demo#1' --reason not_planned --comment Superseded
#1 Final [closed: not_planned]
Published

reviewer ([..])
Superseded

$ birka reopen 'Demo#1'
#1 Final [open]
Published

reviewer ([..])
Superseded

$ birka history 'Demo#1'
[..]  test-actor  #1 created: First
Draft
[..]  writer  #1 edited
Title: Revised
Body: Published
[..]  writer  #1 edited
Title: Final
[..]  reviewer  #1 closed (not_planned)
[..]  reviewer  #1 commented
Superseded
[..]  test-actor  #1 reopened

```

## An Issue reference and a feed cursor select different histories

```console
$ birka history 9 --json
? 4
{[..]"code":"not_found"[..]}

$ birka history nope
? 2
Use an Issue number, #number, Project#number or full UUID.
Replace the Issue reference in your command with a value such as 1 or 'Demo#1'.

$ birka history --json
? 2
{[..]"code":"usage"[..]}

$ birka history 1 --since 0 --json
? 2
{[..]"code":"usage"[..]}

$ birka history 1 --all-projects --json
? 2
{[..]"code":"usage"[..]}

$ birka history --since=-1 --json
? 2
{[..]"code":"usage"[..]}

$ birka history --since 9223372036854775808 --json
? 2
{[..]"code":"usage"[..]"hint":"Pass --since 0 to start, or use the seq of the last processed event.","message":"The event cursor must be an integer from 0 to 9223372036854775807."}}

$ birka history --since 0
? 2
The event feed requires JSON output.
Pass --json with birka history --since <seq>.

```
