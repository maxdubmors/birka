# One Project in the main checkout and both linked worktrees

```console
$ birka init Mono
Project Mono

$ sh -c 'cd ../left && birka create --title Shared'
#1 Shared [open]

$ sh -c 'cd ../right && birka view 1'
#1 Shared [open]

$ sh -c 'cd ../left/service && birka init API'
Project API

$ sh -c 'cd ../right/service && birka create --title Endpoint'
#1 Endpoint [open]

$ sh -c 'cd service && birka project current'
Project API (binding)
  [..]/.git:service

$ birka project unbind ../right/service
Unbound [..]/.git:service

$ sh -c 'cd ../left/service && birka view 1'
#1 Shared [open]

$ sh -c 'cd service && birka project unbind'
Unbound [..]/.git:service

$ sh -c 'cd service && birka view 1'
#1 Shared [open]

$ birka project bind api service
Project API

$ birka project rename api Backend
Project Backend

$ birka project list
Project Backend
  [..]/.git:service
Project Mono
  [..]/.git:.

$ sh -c 'cd ../right/service && BIRKA_PROJECT=mono birka project current'
Project Mono (env BIRKA_PROJECT)

$ sh -c 'cd ../right && BIRKA_PROJECT=mono birka project current --project backend'
Project Backend (flag --project)

```
