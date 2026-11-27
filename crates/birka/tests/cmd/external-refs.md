# External references on Issues

```console
$ birka init Demo
Project Demo

$ birka --json create --title Ship --ref 'github:org/repo#9=https://example.org/pr/9?view=all'
{[..]"external_refs":[{"system":"github","key":"org/repo#9","url":"https://example.org/pr/9?view=all"}][..]}

$ birka edit 1 --add-ref 'github:org/repo#9=another-url' --add-ref '-git-2:proto:новая ветка' --if-revision 1
#1 Ship [open]
Ref: -git-2:proto:новая ветка
Ref: github:org/repo#9=https://example.org/pr/9?view=all

$ birka --json edit 1 --remove-ref 'github:org/repo#9=different' --remove-ref 'github:org/repo#9'
{[..]"revision":1,[..]"external_refs":[{"system":"-git-2","key":"proto:новая ветка","url":null}][..]}

$ birka edit 1 --remove-ref 'github:org/repo#9'
#1 Ship [open]
Ref: -git-2:proto:новая ветка

$ birka --json edit 1 --title Lost --add-ref branch:new --add-ref branch:conflict --remove-ref branch:conflict=other
? 7
{[..]"code":"invalid"[..]}

$ birka --json edit 1 --add-ref branch:stale --if-revision 2
? 6
{[..]"code":"revision_conflict"[..]}

$ birka --json create --title Invalid --ref GitHub:9
? 2
{[..]"code":"usage"[..]"hint":"[..][a-z0-9-]+[..]"[..]}

$ birka --json edit 1
? 2
{[..]"code":"usage"[..]"hint":"[..]--add-ref[..]--remove-ref[..]"[..]}

$ birka history 1
[..]  test-actor  #1 created: Ship
[..]  test-actor  #1 added ref github:org/repo#9=https://example.org/pr/9?view=all
[..]  test-actor  #1 added ref -git-2:proto:новая ветка
[..]  test-actor  #1 removed ref github:org/repo#9=https://example.org/pr/9?view=all

$ birka store rebuild
Events replayed: 5

$ birka view 1
#1 Ship [open]
Ref: -git-2:proto:новая ветка

```

## List by exact system and key

```console
$ birka create --title Review --ref '-git-2:proto:новая ветка' --ref '-git-2:proto:новая ветка=other'
#2 Review [open]
Ref: -git-2:proto:новая ветка

$ birka list --ref '-git-2:proto:новая ветка'
#1 Ship [open]
#2 Review [open]

$ birka --json list --ref '-git-2:proto:новая ветка' --search Review --limit 1
[{[..]"number":2,[..]"external_refs":[{"system":"-git-2","key":"proto:новая ветка","url":null}]}]

$ birka --json list --ref 'github:org/repo#9'
[]

$ birka --json list --ref '-git-2:proto:новая ветка=other'
? 2
{[..]"code":"usage"[..]}

$ birka edit 2 --remove-ref '-git-2:proto:новая ветка'
#2 Review [open]

```
