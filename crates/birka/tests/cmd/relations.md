# Children in a Project

```console
$ birka init Demo
Project Demo

$ birka create --title Map
#1 Map [open]

$ birka create --title First --parent 1
#2 First [open]
Parent: #1 (position 1)

$ birka create --title Second --parent 'demo#1'
#3 Second [open]
Parent: #1 (position 2)

$ birka view 1
#1 Map [open]
Children:
  #2 First [open]
  #3 Second [open]

$ birka move 3 --before 2
#3 Second [open]
Parent: #1 (position 1)

$ birka edit 3 --parent 1
#3 Second [open]
Parent: #1 (position 1)

$ birka view 1
#1 Map [open]
Children:
  #3 Second [open]
  #2 First [open]

$ birka move 3 --after 2
#3 Second [open]
Parent: #1 (position 2)

$ birka move 3 --first
#3 Second [open]
Parent: #1 (position 1)

$ birka move 3 --last
#3 Second [open]
Parent: #1 (position 2)

$ birka edit 2 --parent 3
#2 First [open]
Parent: #3 (position 1)

$ birka --json edit 1 --parent 2
? 7
{[..]"code":"invalid"[..]}

$ birka view 3
#3 Second [open]
Parent: #1 (position 1)
Children:
  #2 First [open]

$ birka edit 2 --no-parent
#2 First [open]

$ birka --json move 2 --first
? 7
{[..]"code":"invalid"[..]}

$ birka --json move 3
? 2
{[..]"code":"usage"[..]}

$ birka --json move 3 --first --before 2
? 2
{[..]"code":"usage"[..]}

$ birka --json edit 3 --parent 1 --no-parent
? 2
{[..]"code":"usage"[..]}

```

## Blockers

```console
$ birka create --title Ship --parent 1 --blocked-by 2 --blocked-by 3
#4 Ship [open]
Parent: #1 (position 2)
Blocked by: #2 [open], #3 [open]

$ birka edit 2 --add-blocked-by 3
#2 First [open]
Blocked by: #3 [open]

$ birka --json edit 3 --title Lost --add-blocked-by 4
? 7
{[..]"code":"invalid"[..]}

$ birka close 3
#3 Second [closed: completed]
Parent: #1 (position 1)

$ birka view 4
#4 Ship [open]
Parent: #1 (position 2)
Blocked by: #2 [open], #3 [closed]

$ birka edit 4 --remove-blocked-by 3 --add-blocked-by 2
#4 Ship [open]
Parent: #1 (position 2)
Blocked by: #2 [open]

$ birka close 1
#1 Map [closed: completed]
Children:
  #3 Second [closed]
  #4 Ship [open]

$ birka close 4
#4 Ship [closed: completed]
Parent: #1 (position 2)
Blocked by: #2 [open]

```
