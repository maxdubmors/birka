# Reserved CLI errors

These operations have no CLI trigger yet. The test fixture passes each error to the same reporter used by birka. Replace the corresponding step with a birka invocation when its operation lands.

```console
$ contract-error claim_conflict
? 5
{[..]"code":"claim_conflict"[..]}

$ contract-error revision_conflict
? 6
{[..]"code":"revision_conflict"[..]}

$ contract-error frontier_empty
? 9
{[..]"code":"frontier_empty"[..]}

$ contract-error config_invalid
? 10
{[..]"code":"config_invalid"[..]}

$ contract-error sqlite_unsupported
? 11
{[..]"code":"sqlite_unsupported"[..]}

$ contract-error source_unavailable
? 12
{[..]"code":"source_unavailable"[..]}

$ contract-error import_conflict
? 13
{[..]"code":"import_conflict"[..]}

```
