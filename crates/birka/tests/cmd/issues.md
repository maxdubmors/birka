# Working with an Issue in a directory

```console
$ birka view 1
? 3
No Project is bound to this directory.
Run birka init or select a Project with --project.

$ birka init Demo
Project Demo

$ birka create --title "First Issue" --body "Keep the Markdown."
#1 First Issue [open]
Keep the Markdown.

$ birka view 'Demo#1'
#1 First Issue [open]
Keep the Markdown.

$ birka view 2
? 4
Issue not found.

$ birka create --title ''
? 7
An Issue title must be a nonempty, single line without control characters.

```

## Checking the installed versions

```console
$ birka version
birka [..]
SQLite [..]
Update through the original installation channel. Run brew upgrade birka or cargo binstall birka, update the AUR package, or rerun the installer.

```
