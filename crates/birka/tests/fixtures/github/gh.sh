#!/bin/sh
# Replay only the requested connection, node and cursor. Unexpected requests fail.
set -eu
[ "$1 $2" = "api graphql" ]
shift 2
while [ "$#" -gt 0 ]; do
    [ "$1" = "-f" ]
    case "$2" in
        query=*) query=${2#query=} ;;
        owner=*) owner=${2#owner=} ;;
        repo=*) repo=${2#repo=} ;;
        id=*) id=${2#id=} ;;
        cursor=*) cursor=${2#cursor=} ;;
        *) exit 2 ;;
    esac
    shift 2
done
case "$query" in
    *'repository(owner:'*) reply="$owner-$repo" ;;
    *'node(id: $id)'*'page: '*'after: $cursor'*)
        connection=${query#*'page: '}
        reply="$id-${connection%%(*}-$cursor" ;;
    *'query ImportDuplicate('*) reply="$id-duplicate" ;;
    *) exit 2 ;;
esac
fixture="${0%/*}/$reply"
if [ -f "$fixture.graphql" ]; then
    # Small recorded pages exercise real continuation cursors with few Issues.
    normalize() { /usr/bin/tr -d '[:space:]' | /usr/bin/sed -E 's/first:[0-9]+/first:N/g'; }
    if [ "$(printf '%s' "$query" | normalize)" != "$(normalize < "$fixture.graphql")" ]; then
        printf 'Unexpected GraphQL selection for %s\n%s\n' "$reply" "$query" >&2
        exit 2
    fi
fi
exec /bin/cat "$fixture.json"
