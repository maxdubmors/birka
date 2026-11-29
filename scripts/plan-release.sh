#!/usr/bin/env bash
set -euo pipefail
plan=$(dist plan -o json)
version=$(jq -er '.releases[] | select(.app_name == "birka") | .app_version' <<< "$plan")
# The archive job consumes one target per native runner. Refuse a partial plan
# before it can turn a missing platform into a successful release.
matrix=$(jq -ce '.ci.github.artifacts_matrix | select(
    ([.include[].targets] | sort) == [
        ["aarch64-apple-darwin"], ["aarch64-unknown-linux-musl"], ["x86_64-unknown-linux-musl"]
    ])' <<< "$plan") || { echo "Expected three native archive targets in the dist plan" >&2; exit 1; }
printf 'version=%s\nmatrix=%s\n' "$version" "$matrix"
if [[ $GITHUB_REF == refs/tags/v* ]]; then
    [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $GITHUB_REF == "refs/tags/v$version" ]] || {
        echo "Tag $GITHUB_REF does not match stable workspace version $version" >&2
        exit 1
    }
    echo "publish=true"
fi
