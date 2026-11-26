# birka issue tracker

Use `birka project current --json` to identify the Project. Read an Issue with
`birka view N --json`. To create one, pass its title with `--title` and send its
Markdown body on standard input to `birka create --json --body-file - --title TITLE`.

If birka returns `config_invalid` or `project_not_found`, stop and pass the
error's hint to the user. The user can run `birka config` to see the files,
values and locations that need attention.
