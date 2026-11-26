# Inspecting the Actor before writing to a Project

```console
$ birka --actor Alice whoami --json
{"actor":"Alice","source":"flag","candidates":[{"actor":"test-actor","source":"env"},{"actor":"test-user","source":"user"}]}

$ sh -c 'BIRKA_ACTOR= CODEX_THREAD_ID=019ab123-4567-7890-abcd-0123456789ab birka whoami'
codex:456789ab (builtin:codex)
Other candidates:
  test-user (user)

$ sh -c 'BIRKA_TEST_NO_ANCESTORS=1 BIRKA_ACTOR= CODEX_THREAD_ID=inner OPENCODE_SESSION_ID=outer birka whoami'
codex:inner (builtin:codex)
Other candidates:
  opencode:outer (builtin:opencode)
  test-user (user)
Warning: could not distinguish multiple harness sessions by ancestry. Using builtin:codex by priority.

$ sh -c 'printf "actor.fallback = \"team:Christopher\"\n[[actor.session]]\nenv = \"THREAD\"\nprefix = \"t3:\"\n" > "$BIRKA_CONFIG_DIR/config.toml"'

$ sh -c 'BIRKA_ACTOR= THREAD=orchestrator-1234567890 CODEX_THREAD_ID=thread-0987654321 birka whoami --json'
{"actor":"t3:orchestrator-1234567890","source":"config:[..]/config/config.toml","candidates":[{"actor":"codex:thread-0987654321","source":"builtin:codex"},{"actor":"team:Christopher","source":"fallback:[..]/config/config.toml"},{"actor":"test-user","source":"user"}]}

$ sh -c 'BIRKA_ACTOR= birka whoami'
team:Christopher (fallback:[..]/config/config.toml)
Other candidates:
  test-user (user)

```

## Reading a session's signature after the configuration changes

```console
$ sh -c 'printf "[[actor.session]]\nenv = \"THREAD\"\nprefix = \"worker/\"\n" > "$BIRKA_CONFIG_DIR/config.toml"'

$ birka init Demo
Project Demo

$ sh -c 'BIRKA_ACTOR= THREAD=thread-0123456789 birka create --title Review --json'
{[..]"author":"worker/thread-0123456789"[..]}

$ sh -c 'BIRKA_ACTOR= THREAD=thread-0123456789 birka comment 1 --body Ready'
#1 Review [open]

worker/23456789 ([..])
Ready

$ sh -c ': > "$BIRKA_CONFIG_DIR/config.toml"'

$ birka store rebuild
Events replayed: 3

$ birka view 1
#1 Review [open]

worker/23456789 ([..])
Ready

$ birka view 1 --json
{[..]"comments":[{[..]"author":"worker/thread-0123456789"[..]}][..]}

```
