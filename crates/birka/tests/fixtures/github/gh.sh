#!/bin/sh
# Replays GitHub GraphQL from the directory of this script. A request must match
# the selection of a *.graphql there (page sizes aside), so a field the code drops
# fails here. A query with a .vars file is a recording: the same variables, sorted
# by name, get its .json. Other requests get <owner>-<repo>.json or
# <id>-<connection>-<cursor>.json written by the test. Record: cargo xtask record-github.
set -eu
[ "$1 $2" = "api graphql" ]
shift 2
cursor='' id='' owner='' repo=''
while [ "$#" -gt 0 ]; do
    [ "$1" = "-f" ]
    case "$2" in
        query=*) query=${2#query=} ;;
        cursor=*) cursor=${2#cursor=} ;;
        id=*) id=${2#id=} ;;
        owner=*) owner=${2#owner=} ;;
        repo=*) repo=${2#repo=} ;;
        *) exit 2 ;;
    esac
    shift 2
done
dir=${0%/*}
normalize() { /usr/bin/tr -d '[:space:]' | /usr/bin/sed -E 's/first:[0-9]+/first:N/g'; }
selection=$(printf '%s' "$query" | normalize)
variables=$(
    for pair in "cursor=$cursor" "id=$id" "owner=$owner" "repo=$repo"; do
        [ "${pair#*=}" = '' ] || printf '%s\n' "$pair"
    done
)
known=''
for fixture in "$dir"/*.graphql; do
    [ "$(normalize < "$fixture")" = "$selection" ] || continue
    known=1
    recording=${fixture%.graphql}
    if [ -f "$recording.vars" ] && [ "$(/bin/cat "$recording.vars")" = "$variables" ]; then
        exec /bin/cat "$recording.json"
    fi
done
if [ "$known" = '' ]; then
    printf 'Unexpected GraphQL selection\n%s\n' "$query" >&2
    exit 2
fi
case "$query" in
    *'repository(owner:'*) reply="$owner-$repo" ;;
    *'page: '*)
        connection=${query#*'page: '}
        reply="$id-${connection%%(*}-$cursor" ;;
    *) exit 2 ;;
esac
exec /bin/cat "$dir/$reply.json"
