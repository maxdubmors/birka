#!/usr/bin/env bash
# Opens the nightly red Issue for a failed Nightly run or comments on the open one.
# NIGHTLY_RED_DRY_RUN=1 prints the report instead of writing it. Green nights and
# PRs run that mode, so the lookup meets the real gh before a red night needs it.
# Reads GH_REPO, GITHUB_SERVER_URL, GITHUB_RUN_ID, GITHUB_SHA and the optional FAILED_SEED.
set -euo pipefail

body=$(mktemp)
trap 'rm -f "$body"' EXIT
cat > "$body" <<EOF
Failed [nightly run]($GITHUB_SERVER_URL/$GH_REPO/actions/runs/$GITHUB_RUN_ID) at \`$GITHUB_SHA\`.
A rerun keeps the run ID, so it replays the same commit and seeds:

\`\`\`sh
gh run rerun $GITHUB_RUN_ID --repo $GH_REPO
\`\`\`

The state machine replays locally:

\`\`\`sh
PROPTEST_RNG_SEED=$GITHUB_RUN_ID PROPTEST_CASES=1024 cargo test --locked -p birka-core --lib
\`\`\`
EOF
if [[ -n ${FAILED_SEED:-} ]]; then
    cat >> "$body" <<EOF

The writer history failed with seed \`$FAILED_SEED\`:

\`\`\`sh
BIRKA_STRESS_SEED=$FAILED_SEED cargo test --locked -p birka --features nightly-tests --test issue_changes stress::long_writer_history -- --exact
\`\`\`
EOF
fi

# Search hides pull requests; the filter drops titles that only contain the phrase.
issue=$(gh issue list --state open --search 'in:title "nightly red"' --json number,title \
    --jq 'map(select(.title == "nightly red"))[0].number // empty')

if [[ ${NIGHTLY_RED_DRY_RUN:-} == 1 ]]; then
    echo "Dry run: a red night would ${issue:+comment on #$issue}${issue:-open nightly red} with:"
    cat "$body"
elif [[ -n $issue ]]; then
    gh issue comment "$issue" --body-file "$body"
else
    gh issue create --title "nightly red" --body-file "$body"
fi
