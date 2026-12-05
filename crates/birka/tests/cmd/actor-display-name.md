# Showing a current Display name on earlier Issue activity

```console
$ birka init Named
Project Named

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=thread-0123456789 birka create --title Review'
#1 Review [open]

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=thread-0123456789 birka claim 1'
#1 Review [open]
Assignee: codex:23456789 (since [..])

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=thread-0123456789 birka comment 1 --body Ready'
#1 Review [open]
Assignee: codex:23456789 (since [..])

codex:23456789 ([..])
Ready

$ birka --actor codex:thread-0123456789 whoami --display-name "Parser review" --json
{[..]"display_name":"Parser review","display_name_source":"explicit"[..]}

$ birka view 1
#1 Review [open]
Assignee: Parser review (codex:23456789) (since [..])

Parser review (codex:23456789) ([..])
Ready

$ birka history 1
[..]  Parser review (codex:23456789)  #1 created: Review
[..]  Parser review (codex:23456789)  #1 claimed
[..]  Parser review (codex:23456789)  #1 commented
Ready

```
