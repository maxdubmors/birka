# Project label vocabulary

```console
$ birka init Demo
Project Demo

$ birka label create Bug --color '#d22' --description 'Needs a fix'
Bug (#d22) — Needs a fix

$ birka --json label list
[{"name":"Bug","color":"#d22","description":"Needs a fix"}]

$ birka --json label create BUG
? 7
{[..]"code":"invalid"[..]}

$ birka --json label create ' bug '
? 7
{[..]"code":"invalid"[..]}

$ birka --json label edit bug
? 2
{[..]"code":"usage"[..]}

$ birka label edit bug --color '#d22'
Bug (#d22) — Needs a fix

$ birka --json label edit Bgu --color '#d22'
? 7
{[..]"code":"invalid"[..]"suggestions":["Bug"][..]}

$ birka label edit BUG --name Defect --color '#f00'
Defect (#f00) — Needs a fix

$ birka label edit BUG --name Defect --color '#f00'
Defect (#f00) — Needs a fix

$ birka --json label edit Defct --description Typo
? 7
{[..]"code":"invalid"[..]"suggestions":["Defect"][..]}

$ birka --json label delete Defect
? 2
{[..]"code":"usage"[..]--yes[..]}

$ birka label list
Defect (#f00) — Needs a fix

$ birka label delete DEFECT --yes
Deleted label DEFECT

$ birka label delete DEFECT --yes
Deleted label DEFECT

$ birka --json history --since 2
[{"seq":3,[..]"kind":"label_edited","issue":null,"old_name":"Bug","label":{"name":"Defect","color":"#f00","description":"Needs a fix"}},{"seq":4,[..]"kind":"label_deleted","issue":null,"name":"Defect"}]

$ birka store rebuild
Events replayed: 4

$ birka --json label list
[]

```
