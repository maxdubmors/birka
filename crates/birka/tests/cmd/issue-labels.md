# Labels on Issues

```console
$ birka init Demo
Project Demo

$ birka label create Bug
Bug

$ birka label create Urgent
Urgent

$ birka --json create --title Typo --label Bug --label Urgnet
? 7
{[..]"code":"invalid"[..]"suggestions":["Urgent"][..]}

$ birka create --title First --label BUG --label Bug
#1 First [open]
Labels: Bug

$ birka create --title Second --label bug
#2 Second [open]
Labels: Bug

$ birka edit 1 --add-label urgent --if-revision 1
#1 First [open]
Labels: Bug, Urgent

$ birka edit 1 --add-label URGENT
#1 First [open]
Labels: Bug, Urgent

$ birka --json edit 1 --title Oops --remove-label Bug --remove-label Urgnet
? 7
{[..]"code":"invalid"[..]"suggestions":["Urgent"][..]}

$ birka label edit Bug --name Defect
Defect

$ birka view 1
#1 First [open]
Labels: Defect, Urgent

$ birka view 2
#2 Second [open]
Labels: Defect

$ birka edit 1 --remove-label urgent --if-revision 1
#1 First [open]
Labels: Defect

$ birka edit 1 --remove-label Urgent
#1 First [open]
Labels: Defect

$ birka history 1
[..]  test-actor  #1 created: First
Labels: Bug
[..]  test-actor  #1 edited
Added labels: Urgent
[..]  test-actor  #1 edited
Removed labels: Urgent

$ birka label delete defect --yes
Deleted label defect

$ birka store rebuild
Events replayed: 9

$ birka view 1
#1 First [open]

$ birka view 2
#2 Second [open]

```
