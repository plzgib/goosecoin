#!/usr/bin/env bash
# Apply the GOOSECOIN repo settings to a repo. Prints what it would do; changes nothing without --apply.
# --apply changes branch protection: g must say yes first.
# Usage: repo-setup.sh owner/repo [--apply] ["Required check 1" "Required check 2" ...]
set -euo pipefail
PY=$(command -v python3 || command -v python)
REPO="${1:?usage: repo-setup.sh owner/repo [--apply] [checks...]}"; shift
APPLY=0; [[ "${1:-}" == "--apply" ]] && { APPLY=1; shift; }
CHECKS=("$@")
HERE="$(cd "$(dirname "$0")" && pwd)"
run() { if ((APPLY)); then echo "+ $*"; "$@"; else echo "would run: $*"; fi; }

echo "== $REPO  (apply=$APPLY)"

# 1. Merge settings: squash only, PR title becomes the commit, branches deleted on merge, auto-merge off.
run gh api -X PATCH "repos/$REPO" \
  -F allow_squash_merge=true -F allow_merge_commit=false -F allow_rebase_merge=false \
  -f squash_merge_commit_title=PR_TITLE -f squash_merge_commit_message=PR_BODY \
  -F delete_branch_on_merge=true -F allow_auto_merge=false -F allow_update_branch=true \
  -F has_wiki=false -F has_projects=false

# 2. Security alerts.
run gh api -X PUT "repos/$REPO/vulnerability-alerts"
run gh api -X PUT "repos/$REPO/automated-security-fixes"
run gh api -X PATCH "repos/$REPO" -f "security_and_analysis[secret_scanning][status]=enabled" \
  -f "security_and_analysis[secret_scanning_push_protection][status]=enabled"

# 3. Labels (create or update).
"$PY" -c "import json,sys;[print(l['name']+'\t'+l['color']+'\t'+l['description']) for l in json.load(open(sys.argv[1]))]" \
  "$HERE/templates/labels.json" | while IFS=$'\t' read -r n c d; do
  run gh label create "$n" -R "$REPO" --color "$c" --description "$d" --force
done

# 4. Ruleset on main: no deletion, no force push, PR required, squash only, linear history, required checks.
CHECKS_JSON=$("$PY" -c "import json,sys;print(json.dumps([{'context':c} for c in sys.argv[1:]]))" "${CHECKS[@]+"${CHECKS[@]}"}")
RULESET=$(cat <<JSON
{"name":"main","target":"branch","enforcement":"active",
 "conditions":{"ref_name":{"include":["~DEFAULT_BRANCH"],"exclude":[]}},
 "rules":[{"type":"deletion"},{"type":"non_fast_forward"},{"type":"required_linear_history"},
  {"type":"pull_request","parameters":{"required_approving_review_count":0,"dismiss_stale_reviews_on_push":true,
    "require_code_owner_review":false,"require_last_push_approval":false,"required_review_thread_resolution":true,
    "allowed_merge_methods":["squash"]}},
  {"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true,
    "required_status_checks":$CHECKS_JSON}}]}
JSON
)
# A re-run updates the existing "main" ruleset instead of adding a second one.
RID=$(gh api "repos/$REPO/rulesets" --jq '.[] | select(.name=="main") | .id' 2>/dev/null | head -1)
if [[ -n "$RID" ]]; then METHOD=PUT; URL="repos/$REPO/rulesets/$RID"; else METHOD=POST; URL="repos/$REPO/rulesets"; fi
if ((APPLY)); then echo "$RULESET" | gh api -X "$METHOD" "$URL" --input -; else echo "would $METHOD $URL:"; echo "$RULESET"; fi

echo "== done. Next (normal PR): copy templates/pull_request_template.md and templates/ISSUE_TEMPLATE/ into .github/"
