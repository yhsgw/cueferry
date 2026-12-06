#!/usr/bin/env bash
# Apply the recommended GitHub settings to this repository once it is public (maintainers only).
#
#   scripts/github-settings.sh                    dry run: print what would be sent; change nothing (the default)
#   scripts/github-settings.sh --apply            send the changes (needs `gh` logged in as an admin of the repository)
#   scripts/github-settings.sh --no-admin-bypass  no one may bypass the branch ruleset (use it when there is a second maintainer)
#   scripts/github-settings.sh --repo OWNER/REPO  another repository (default: the one of the current directory)
# Rulesets, secret scanning and the Actions policies need a public repository (or a paid plan): --apply refuses a private one.
# Safe to run again: existing rulesets of the same name are updated, not duplicated.
set -eu

usage() {
  sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
}

apply=0 repo="" admin_bypass=1
while [ $# -gt 0 ]; do
  case $1 in
    --apply) apply=1 ;;
    --no-admin-bypass) admin_bypass=0 ;;
    --repo) [ $# -ge 2 ] || { echo "error: --repo needs a value" >&2; exit 2; }; repo=$2; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

for tool in gh jq; do
  command -v "$tool" >/dev/null 2>&1 || { echo "error: $tool is required" >&2; exit 1; }
done
gh auth status >/dev/null 2>&1 || { echo "error: gh is not logged in (run: gh auth login)" >&2; exit 1; }
[ -n "$repo" ] || repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)

visibility=$(gh api "repos/$repo" | jq -r .visibility)
if [ "$visibility" != public ]; then
  if [ "$apply" -eq 1 ]; then
    echo "error: $repo is $visibility. These settings need a public repository; make it public first." >&2
    exit 1
  fi
  echo "note: $repo is $visibility. A real run needs it to be public." >&2
fi
[ "$apply" -eq 1 ] && echo "Applying to $repo" || echo "Dry run for $repo (nothing is sent; add --apply to send)"

failed=0
# call METHOD PATH [JSON]: print the call, and send it with --apply. A failure is counted, not fatal,
# so that one setting that a plan or an API version does not allow does not stop the rest.
call() {
  local method=$1 path=$2 body=${3-} out
  if [ -n "$body" ]; then echo "+ $method $path $(jq -c . <<<"$body")"; else echo "+ $method $path"; fi
  [ "$apply" -eq 1 ] || return 0
  if [ -n "$body" ]; then
    out=$(jq -c . <<<"$body" | gh api -X "$method" "$path" --input - 2>&1) || {
      echo "  FAILED: $(printf %s "$out" | head -c 300)"; failed=$((failed + 1)); }
  else
    out=$(gh api -X "$method" "$path" 2>&1) || {
      echo "  FAILED: $(printf %s "$out" | head -c 300)"; failed=$((failed + 1)); }
  fi
}

# upsert_ruleset NAME JSON: update the ruleset of that name if there is one, otherwise create it.
upsert_ruleset() {
  local name=$1 body=$2 id
  id=$(gh api "repos/$repo/rulesets" 2>/dev/null |
    jq -r --arg n "$name" 'if type=="array" then .[] | select(.name==$n) | .id else empty end' | head -1)
  if [ -n "$id" ]; then call PUT "repos/$repo/rulesets/$id" "$body"; else call POST "repos/$repo/rulesets" "$body"; fi
}

echo "== Repository: merge settings, features, description"
call PATCH "repos/$repo" '{
  "description": "Unofficial terminal client for Spotify on Linux: a playback daemon with a CLI and a TUI",
  "has_wiki": false, "has_projects": false, "has_discussions": true,
  "allow_squash_merge": true, "allow_merge_commit": false, "allow_rebase_merge": false,
  "allow_auto_merge": false, "allow_update_branch": true, "delete_branch_on_merge": true,
  "squash_merge_commit_title": "PR_TITLE", "squash_merge_commit_message": "PR_BODY"
}'
call PUT "repos/$repo/topics" '{"names": ["spotify", "cli", "tui", "rust", "linux", "mpris"]}'

echo "== Security: reports, alerts, secret scanning"
call PUT "repos/$repo/private-vulnerability-reporting"
call PUT "repos/$repo/vulnerability-alerts"
call PUT "repos/$repo/automated-security-fixes"
call PATCH "repos/$repo" '{"security_and_analysis": {
  "secret_scanning": {"status": "enabled"},
  "secret_scanning_push_protection": {"status": "enabled"}
}}'

echo "== Actions: GitHub's own actions only, approval for outside contributors, read-only token"
call PUT "repos/$repo/actions/permissions" '{"enabled": true, "allowed_actions": "selected"}'
call PUT "repos/$repo/actions/permissions/selected-actions" \
  '{"github_owned_allowed": true, "verified_allowed": false, "patterns_allowed": []}'
call PUT "repos/$repo/actions/permissions/fork-pr-contributor-approval" '{"approval_policy": "all_external_contributors"}'
call PUT "repos/$repo/actions/permissions/workflow" \
  '{"default_workflow_permissions": "read", "can_approve_pull_request_reviews": false}'

echo "== Rulesets: the default branch and release tags"
# The required checks are the job names of .github/workflows/ci.yml. `audit` runs too, but is not required: it is slow, and a new advisory would block unrelated changes.
# actor_id 5 is the repository role "admin". With the bypass, a maintainer can still push to main directly.
if [ "$admin_bypass" -eq 1 ]; then
  bypass='[{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]'
else
  bypass='[]'
fi
upsert_ruleset main "$(jq -n --argjson bypass "$bypass" '{
  name: "main", target: "branch", enforcement: "active", bypass_actors: $bypass,
  conditions: {ref_name: {include: ["~DEFAULT_BRANCH"], exclude: []}},
  rules: [
    {type: "deletion"},
    {type: "non_fast_forward"},
    {type: "required_linear_history"},
    {type: "pull_request", parameters: {
      required_approving_review_count: 0, dismiss_stale_reviews_on_push: true,
      require_code_owner_review: false, require_last_push_approval: false,
      required_review_thread_resolution: true, allowed_merge_methods: ["squash"]}},
    {type: "required_status_checks", parameters: {
      strict_required_status_checks_policy: false,
      required_status_checks: [{context: "test"}, {context: "secrets"}]}}
  ]}')"
upsert_ruleset "release tags" '{
  "name": "release tags", "target": "tag", "enforcement": "active", "bypass_actors": [],
  "conditions": {"ref_name": {"include": ["refs/tags/v*"], "exclude": []}},
  "rules": [{"type": "deletion"}, {"type": "non_fast_forward"}, {"type": "update"}]
}'

echo "== Labels"
# A label that already exists makes this call fail with 422; it is counted as a failure but harmless.
call POST "repos/$repo/labels" '{"name": "translation", "color": "0e8a16", "description": "Messages and translations"}'

echo
if [ "$apply" -eq 1 ]; then
  if [ "$failed" -gt 0 ]; then
    echo "$failed call(s) failed (see FAILED above). Fix them in Settings, or run this again after adjusting."
    exit 1
  fi
  echo "Done."
else
  echo "Dry run only. Run again with --apply to send these."
fi
cat <<'NOTE'

Not done here (do these in the web UI):
- Settings > Code security: check the result; CodeQL "default setup" is optional.
- Your account: two-factor authentication on; collaborators get the lowest role that works (Triage first).
- Once a second maintainer joins: run with --no-admin-bypass and raise the required approvals above 0.
NOTE
