# Machine configuration shared by two checkouts

```console
$ sh -c 'printf "[[root]]\nmarker = \".mono\"\nrepo = \"mono\"\n" > "$BIRKA_CONFIG_DIR/config.toml"'

$ birka config
Directory: [..]/config (env)
Files:
  [..]/config/config.toml
serve.port = 8080 (default)
actor.fallback = <unset> (default)
[[root]]
  marker = .mono ([..]/config/config.toml:2)
  repo = mono ([..]/config/config.toml:3)

$ sh -c ': > .mono && /bin/mkdir ../home/.mono'

$ birka init Tools
Project Tools

$ sh -c 'cd ../home && birka create --title Shared'
#1 Shared [open]

$ birka view 1
#1 Shared [open]

$ sh -c 'cd ../home && birka close 1'
#1 Shared [closed: completed]
...

$ birka project current
Project Tools (binding)
  mono:.

$ sh -c 'printf "[serve]\nporrt = 80\n" >> "$BIRKA_CONFIG_DIR/config.toml"'

$ birka config --json
? 10
{[..]"code":"config_invalid"[..]"key":"serve.porrt"[..]}

$ birka view 1 --json
? 10
{[..]"code":"config_invalid"[..]"key":"serve.porrt"[..]}

$ birka adapter
# birka issue tracker
...

$ birka adapter --pointer
If this repository has no `docs/agents/issue-tracker.md` and `birka project current --json` finds a Project, run `birka adapter` and follow its instructions.

```
