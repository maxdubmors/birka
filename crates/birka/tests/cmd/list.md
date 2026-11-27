# Listing Issues in the selected Project

```console
$ birka list --help
...
[..]--state <STATE>[..][default: open] [possible values: open, closed, all]
...

$ birka list --parent invalid-reference --json
? 2
{[..]"code":"usage"[..]}

$ birka init Demo
Project Demo

$ birka create --title First
#1 First [open]

$ birka create --title Second
#2 Second [open]

$ birka create --title Third
#3 Third [open]

$ birka close 1
#1 First [closed: completed]

$ birka list
#2 Second [open]
#3 Third [open]

$ birka list --state closed
#1 First [closed: completed]

$ birka list --state all --limit 2
#1 First [closed: completed]
#2 Second [open]

$ birka list --state open --limit 1
#2 Second [open]

$ birka list --limit 0 --json
[]

```

## Combining Labels, parent, assignee and open blockers

```console
$ birka label create Straße
Straße

$ birka label create Review
Review

$ birka edit 2 --parent 1 --add-label Straße --add-blocked-by 1
#2 Second [open]
Labels: Straße
Parent: #1 (position 1)
Blocked by: #1 [closed]

$ birka edit 3 --add-label Review
#3 Third [open]
Labels: Review

$ birka create --title Fourth --parent 1 --label Review --label Straße --blocked-by 3
#4 Fourth [open]
Labels: Review, Straße
Parent: #1 (position 2)
Blocked by: #3 [open]

$ birka create --title Grandchild --parent 2
#5 Grandchild [open]
Parent: #2 (position 1)

$ birka move 4 --first
#4 Fourth [open]
Labels: Review, Straße
Parent: #1 (position 1)
Blocked by: #3 [open]

$ birka list --label ' STRASSE ' --label review --label Straße
#4 Fourth [open]

$ birka list --no-label --state all
#1 First [closed: completed]
#5 Grandchild [open]

$ birka list --parent 'Demo#1'
#4 Fourth [open]
#2 Second [open]

$ birka list --parent '#1' --limit 1
#4 Fourth [open]

$ birka list --parent 1 --label Straße --no-assignee --blocked
#4 Fourth [open]

$ birka list --parent 1 --unblocked
#2 Second [open]

$ birka close 3
#3 Third [closed: completed]
Labels: Review

$ birka list --parent 1 --unblocked
#4 Fourth [open]
#2 Second [open]

$ birka list --assignee test-actor --json
[]

$ birka list --label Reviw --json
? 7
{[..]"code":"invalid"[..]"suggestions":["Review"][..]}

$ birka list --label Review --no-label --json
? 2
{[..]"code":"usage"[..]}

$ birka list --assignee alice --no-assignee --json
? 2
{[..]"code":"usage"[..]}

$ birka list --blocked --unblocked --json
? 2
{[..]"code":"usage"[..]}

```

## Literal substring search in title and body

```console
$ birka create --title 'Straße 50%_done'
#6 Straße 50%_done [open]

$ birka create --title Budget --body 'НА УЛИЦЕ: 50%_DONE'
#7 Budget [open]
НА УЛИЦЕ: 50%_DONE

$ birka create --title '50xxdone'
#8 50xxdone [open]

$ birka comment 6 --body 'улица'
#6 Straße 50%_done [open]

test-actor ([..])
улица

$ birka list --search ASSE
#6 Straße 50%_done [open]

$ birka list --search улиц --limit 1
#7 Budget [open]

$ birka list --search '50%_d'
#6 Straße 50%_done [open]
#7 Budget [open]

$ birka list --search ASSE --comments
#6 Straße 50%_done [open]

test-actor ([..])
улица

$ birka list --state paused --json
? 2
{[..]"code":"usage"[..]}

$ birka list --limit=-1 --json
? 2
{[..]"code":"usage"[..]}

```
