#!/usr/bin/env bash
# Tests for scripts/github-settings.sh. A fake `gh` records every call; GitHub is never touched.
set -u
cd "$(dirname "$0")/.." || exit 2

fail=0
check() { # check <name> <command that expresses the condition...>
  local name=$1; shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; fail=1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
log="$tmp/calls.log"

# The fake: `gh auth status` succeeds; a GET of the repository returns FAKE_VIS; a GET of the rulesets
# returns FAKE_RULESETS; every other call is logged as "METHOD path" followed by "BODY <compact json>".
cat > "$tmp/bin/gh" <<'FAKE'
#!/usr/bin/env bash
if [ "$1" = auth ]; then exit 0; fi
[ "$1" = api ] || exit 9
shift
method=GET path="" input=0
while [ $# -gt 0 ]; do
  case $1 in
    -X) method=$2; shift ;;
    --input) input=1; shift ;;
    -*) ;;
    *) path=$1 ;;
  esac
  shift
done
body=""
[ "$input" -eq 1 ] && body=$(jq -c . 2>/dev/null)
if [ "$method" = GET ]; then
  case $path in
    repos/o/r) printf '{"visibility":"%s","default_branch":"main"}' "${FAKE_VIS:-public}" ;;
    repos/o/r/rulesets) printf '%s' "${FAKE_RULESETS:-[]}" ;;
    *) printf '{}' ;;
  esac
  exit 0
fi
echo "$method $path" >> "$FAKE_LOG"
[ -n "$body" ] && echo "BODY $body" >> "$FAKE_LOG"
printf '{}'
FAKE
chmod +x "$tmp/bin/gh"
export PATH="$tmp/bin:$PATH" FAKE_LOG="$log"

# jq_ok <name> <json> <filter>: the jq filter is true for the json (the output of jq itself is not shown).
jq_ok() { check "$1" bash -c 'jq -e "$1" <<<"$2" >/dev/null' _ "$3" "$2"; }

run() { : > "$log"; scripts/github-settings.sh "$@"; }
# body_of <METHOD path>: the body that followed the first call to that endpoint.
body_of() { grep -A1 -x -F "$1" "$log" | sed -n 's/^BODY //p' | head -1; }

# 1. help, and unknown arguments
check "help: exit 0" scripts/github-settings.sh --help >/dev/null 2>&1
scripts/github-settings.sh --bogus >/dev/null 2>&1
check "unknown argument is rejected" [ "$?" -ne 0 ]

# 2. The default is a dry run: it prints the plan and changes nothing.
out=$(run --repo o/r 2>&1); code=$?
check "dry run: exit 0" [ "$code" -eq 0 ]
check "dry run: sends no change" bash -c '! grep -qE "^(PUT|POST|PATCH|DELETE) " "$0"' "$log"
check "dry run: shows the ruleset" grep -q 'POST repos/o/r/rulesets' <<<"$out"
check "dry run: says it is a dry run" grep -qi 'dry run' <<<"$out"

# 3. --apply on a public repository sends the changes.
out=$(run --repo o/r --apply 2>&1); code=$?
check "apply: exit 0" [ "$code" -eq 0 ]
for call in "PATCH repos/o/r" "PUT repos/o/r/topics" \
  "PUT repos/o/r/private-vulnerability-reporting" "PUT repos/o/r/vulnerability-alerts" \
  "PUT repos/o/r/automated-security-fixes" "PUT repos/o/r/actions/permissions" \
  "PUT repos/o/r/actions/permissions/selected-actions" \
  "PUT repos/o/r/actions/permissions/fork-pr-contributor-approval" \
  "PUT repos/o/r/actions/permissions/workflow" "POST repos/o/r/rulesets" "POST repos/o/r/labels"; do
  check "apply: $call" grep -qx -F "$call" "$log"
done

# 4. What the settings say.
repo_body=$(body_of "PATCH repos/o/r")
jq_ok "merge: squash only" "$repo_body" '.allow_squash_merge==true and .allow_merge_commit==false and .allow_rebase_merge==false'
jq_ok "merge: delete the branch after merge" "$repo_body" '.delete_branch_on_merge==true'
jq_ok "wiki and projects are off" "$repo_body" '.has_wiki==false and .has_projects==false'
fork_body=$(body_of "PUT repos/o/r/actions/permissions/fork-pr-contributor-approval")
jq_ok "actions: approval for all outside contributors" "$fork_body" '.approval_policy=="all_external_contributors"'
sel=$(body_of "PUT repos/o/r/actions/permissions/selected-actions")
jq_ok "actions: only GitHub's own" "$sel" '.github_owned_allowed==true and .verified_allowed==false and (.patterns_allowed|length)==0'
wf=$(body_of "PUT repos/o/r/actions/permissions/workflow")
jq_ok "actions: read-only token, no PR approval" "$wf" '.default_workflow_permissions=="read" and .can_approve_pull_request_reviews==false'

# 5. The rulesets: the one for the branch, and the one for release tags.
branch=$(grep '^BODY .*"target":"branch"' "$log" | sed 's/^BODY //' | head -1)
tag=$(grep '^BODY .*"target":"tag"' "$log" | sed 's/^BODY //' | head -1)
jq_ok "branch ruleset: active, on the default branch" "$branch" '.enforcement=="active" and .conditions.ref_name.include==["~DEFAULT_BRANCH"]'
jq_ok "branch ruleset: no deletion or force push" "$branch" '[.rules[].type] | index("deletion") and index("non_fast_forward")'
jq_ok "branch ruleset: linear history" "$branch" '[.rules[].type] | index("required_linear_history")'
jq_ok "branch ruleset: pull request, squash only" "$branch" '.rules[] | select(.type=="pull_request") | .parameters.allowed_merge_methods==["squash"] and .parameters.required_review_thread_resolution==true'
jq_ok "branch ruleset: requires test and secrets, not audit" "$branch" '.rules[] | select(.type=="required_status_checks") | [.parameters.required_status_checks[].context]==["test","secrets"]'
jq_ok "branch ruleset: the admin role may bypass by default" "$branch" '.bypass_actors==[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}]'
jq_ok "tag ruleset: protects v* tags" "$tag" '.conditions.ref_name.include==["refs/tags/v*"] and ([.rules[].type] | index("deletion") and index("non_fast_forward"))'

# 6. --no-admin-bypass: nobody may bypass the branch ruleset.
run --repo o/r --apply --no-admin-bypass >/dev/null 2>&1
branch=$(grep '^BODY .*"target":"branch"' "$log" | sed 's/^BODY //' | head -1)
jq_ok "no-admin-bypass: empty bypass list" "$branch" '.bypass_actors==[]'

# 7. An existing ruleset of the same name is updated, not duplicated.
FAKE_RULESETS='[{"id":7,"name":"main"},{"id":8,"name":"release tags"}]' run --repo o/r --apply >/dev/null 2>&1
check "existing: updates ruleset 7" grep -qx 'PUT repos/o/r/rulesets/7' "$log"
check "existing: updates ruleset 8" grep -qx 'PUT repos/o/r/rulesets/8' "$log"
check "existing: does not create another" bash -c '! grep -qx "POST repos/o/r/rulesets" "$0"' "$log"

# 8. A private repository cannot take these settings: --apply refuses and sends nothing.
out=$(FAKE_VIS=private run --repo o/r --apply 2>&1); code=$?
check "private: apply is refused" [ "$code" -ne 0 ]
check "private: says why" grep -qi 'public' <<<"$out"
check "private: sends no change" bash -c '! grep -qE "^(PUT|POST|PATCH|DELETE) " "$0"' "$log"
FAKE_VIS=private run --repo o/r >/dev/null 2>&1
check "private: a dry run still works" [ "$?" -eq 0 ]

[ "$fail" -eq 0 ] && echo "all passed" || { echo "some failed"; exit 1; }
