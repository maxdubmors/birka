# Calling a Plugin from PATH

The test Plugin is a shell so each call can show exactly what it received. The other test Plugins are scripts, because a multi-call coreutils such as uutils on Ubuntu refuses to run under a name like `birka-where`.

```console
$ sh -c '/bin/ln -s /bin/sh ../birka-probe'

$ birka init Demo
Project Demo

$ birka probe -c 'printf "<%s>\n" "$@"' probe 'two words' '' --actor untouched --help -- --json
<two words>
<>
<--actor>
<untouched>
<--help>
<-->
<--json>

$ sh -c 'printf "#!/bin/sh\npwd\n" > ../birka-where && /bin/chmod +x ../birka-where && : > birka-where'

$ sh -c 'PATH=.:$PATH birka where'
[CWD]

```

## Calling back into birka from another directory

```console
$ BIRKA_DATA_DIR= BIRKA_CONFIG_DIR= birka init Local
Project Local

$ BIRKA_DATA_DIR= BIRKA_CONFIG_DIR= BIRKA_ACTOR= CODEX_THREAD_ID=session-0123456789 BIRKA_BIN=/bin/sh birka probe -c 'set -eu; test "$BIRKA_DATA_DIR" = "$HOME/.local/share/birka"; test "$BIRKA_CONFIG_DIR" = "$HOME/.config/birka"; test "$BIRKA_BIN" -ef "$BIRKA_TEST_BIN"; echo "$BIRKA_ACTOR"; cd "$HOME"; exec "$BIRKA_BIN" project current'
codex:session-0123456789
Project Local (env BIRKA_PROJECT)

$ BIRKA_CONFIG_DIR=../config BIRKA_PROJECT=missing birka --project demo --actor Reviewer probe -c 'cd / && test "$BIRKA_CONFIG_DIR" -ef "$HOME/../config" && printf "%s\n" "$BIRKA_PROJECT" "$BIRKA_ACTOR"'
Demo
Reviewer

$ birka --json --project missing probe -c 'echo unexpected'
? 3
{[..]"code":"project_not_found"[..]}

$ BIRKA_ACTOR= CODEX_THREAD_ID=session-0123456789 birka probe -c 'exec "$BIRKA_BIN" create --title Callback'
#1 Callback [open]

$ birka history 1
[..]  codex:23456789  #1 created: Callback

```

## Built-in commands take precedence, including their usage errors

```console
$ sh -c 'printf "#!/bin/sh\necho \"\$@\"\n" > ../birka-whoami && /bin/chmod +x ../birka-whoami && /bin/ln -s birka-whoami ../birka-project'

$ sh -c 'birka-whoami shadow && birka-project shadow'
shadow
shadow

$ birka whoami --json
{"actor":"test-actor","source":"env","candidates":[{"actor":"test-user","source":"user"}]}

$ birka --json project probe
? 2
{[..]"code":"usage"[..]}

```

## The Plugin controls its output and exit status

```console
$ sh -c 'echo payload | birka probe -c "/bin/cat; echo diagnostic >&2; exit 42" 2>plugin.err; status=$?; echo "stderr=$(/bin/cat plugin.err)"; exit "$status"'
? 42
payload
stderr=diagnostic

$ sh -c 'printf "#!/missing-interpreter\n" > ../birka-broken && /bin/chmod +x ../birka-broken'

$ birka --json broken
? 7
{[..]"code":"invalid"[..]"hint":"Check the Plugin found in PATH at [..]/birka-broken and its interpreter."[..]}

$ sh -c 'printf "unknown = true\n" > "$BIRKA_CONFIG_DIR/config.toml"'

$ birka --json probe -c 'echo unexpected'
? 10
{[..]"code":"config_invalid"[..]}

```
