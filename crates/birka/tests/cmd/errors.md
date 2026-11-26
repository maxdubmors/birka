# CLI failures in JSON mode

A file in place of the Store directory prevents the Store from opening.

```console
$ BIRKA_DATA_DIR=/dev/null birka --json init
? 1
{[..]"code":"internal"[..]}

$ birka --json create
? 2
{[..]"code":"usage"[..]}

$ birka --json view 1
? 3
{[..]"code":"project_not_found"[..]}

$ birka init Demo
Project Demo

$ birka --json view 1
? 4
{[..]"code":"not_found"[..]}

$ birka --json create --title ''
? 7
{[..]"code":"invalid"[..]}

```
