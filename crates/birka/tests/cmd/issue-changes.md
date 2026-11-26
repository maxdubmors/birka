# Editing an Issue

```console
$ birka init Demo
Project Demo

$ birka create --title Original --body Draft
#1 Original [open]
Draft

$ birka edit 'Demo#1' --title Revised --body Published --if-revision 1
#1 Revised [open]
Published

$ birka --json edit 1 --body Stale --if-revision 1
? 6
{[..]"code":"revision_conflict"[..]"revision":2[..]}

$ birka edit 1 --body Published --if-revision 2
#1 Revised [open]
Published

$ birka store rebuild
Events replayed: 3

$ birka view 1
#1 Revised [open]
Published

```

## Comments and state changes

```console
$ birka --json close 1 --reason abandoned
? 2
{[..]"code":"usage"[..]}

$ birka comment 1 --body " "
? 7
A comment must contain text.
Pass nonblank Markdown text.

$ birka comment 1 --body "Ready to ship."
#1 Revised [open]
Published

test-actor ([..])
Ready to ship.

$ birka close 1 --reason not_planned --comment "Superseded."
#1 Revised [closed: not_planned]
Published

test-actor ([..])
Ready to ship.

test-actor ([..])
Superseded.

$ birka close 1 --comment "Already closed."
#1 Revised [closed: not_planned]
...

$ birka reopen 1 --comment "Needed again."
#1 Revised [open]
...
Needed again.

$ birka reopen 1 --comment "Already open."
#1 Revised [open]
...
Needed again.

$ birka comment 1 --body "Superseded."
#1 Revised [open]
...
Needed again.

test-actor ([..])
Superseded.

$ birka comment 1 --body "Superseded."
#1 Revised [open]
...
Needed again.

test-actor ([..])
Superseded.

$ birka store rebuild
Events replayed: 9

```
