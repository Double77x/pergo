#!/usr/bin/env bash
# scripts/validate-workflows.sh
# Validates GitHub Actions workflows for syntax, SHA pinning, permissions, and
# static required status-check job names. Adapted from rust-2026-template.
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT" || exit 1

if [[ -t 1 ]] && [[ "${FORCE_COLOR:-}" != "0" ]]; then
  RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; BLUE='\033[0;34m'; NC='\033[0m'
else
  RED=''; GREEN=''; YELLOW=''; BLUE=''; NC=''
fi

pass() { echo -e "${GREEN}[PASS]${NC} $1"; }
fail() { echo -e "${RED}[FAIL]${NC} $1"; FAILED=1; }
warn() { echo -e "${YELLOW}[WARN]${NC} $1"; }
info() { echo -e "${BLUE}[INFO]${NC} $1"; }

FAILED=0
WORKFLOWS_DIR="${WORKFLOWS_DIR:-.github/workflows}"

if [[ ! -d "$WORKFLOWS_DIR" ]]; then
  echo -e "${RED}[ERROR]${NC} Workflows directory not found: $WORKFLOWS_DIR"
  exit 1
fi

FOUND_WORKFLOWS=0
for f in "$WORKFLOWS_DIR"/*.yml "$WORKFLOWS_DIR"/*.yaml; do
  [[ -f "$f" ]] && FOUND_WORKFLOWS=$((FOUND_WORKFLOWS + 1))
done

if [[ $FOUND_WORKFLOWS -eq 0 ]]; then
  echo -e "${RED}[ERROR]${NC} No workflow files (.yml/.yaml) found in $WORKFLOWS_DIR"
  exit 1
fi

info "Validating GitHub Actions workflows..."
echo ""

# 1. YAML syntax (optional — skipped when no parser is available)
info "Checking YAML syntax..."
YAML_SKIPPED=false
if command -v python3 &>/dev/null && python3 -c "import yaml" 2>/dev/null; then
  for f in "$WORKFLOWS_DIR"/*.yml "$WORKFLOWS_DIR"/*.yaml; do
    [[ -f "$f" ]] || continue
    python3 -c "import yaml,sys; yaml.safe_load(open(sys.argv[1]))" "$f" 2>/dev/null \
      || fail "YAML syntax error: $f"
  done
  pass "YAML syntax: checked"
else
  warn "PyYAML not installed — skipping YAML syntax check (optional: pip install pyyaml)"
  YAML_SKIPPED=true
fi
$YAML_SKIPPED || pass "YAML syntax: all valid"
echo ""

# 2. SHA pinning
info "Checking action SHA pinning..."
PINNING_ISSUES=0
for f in "$WORKFLOWS_DIR"/*.yml "$WORKFLOWS_DIR"/*.yaml; do
  [[ -f "$f" ]] || continue
  while IFS= read -r line; do
    if echo "$line" | grep -qE 'uses:\s*\./'; then
      continue
    fi
    if echo "$line" | grep -qE 'uses:\s*[a-zA-Z0-9_-]+/[a-zA-Z0-9_/-]+@'; then
      ref=$(echo "$line" | sed -n 's/.*uses:[[:space:]]*[^@]*@\([^ #]*\).*/\1/p' | tr -d ' ')
      if ! echo "$ref" | grep -qE '^[a-f0-9]{40}$'; then
        fail "Tag-based ref in $(basename "$f"): $ref (SHA pinning required)"
        PINNING_ISSUES=$((PINNING_ISSUES + 1))
      fi
    fi
  done < <(grep 'uses:' "$f" 2>/dev/null || true)
done
[[ $PINNING_ISSUES -eq 0 ]] && pass "SHA pinning: all actions pinned"
echo ""

# 3. Required fields
info "Checking workflow structure..."
STRUCTURE_OK=true
for f in "$WORKFLOWS_DIR"/*.yml "$WORKFLOWS_DIR"/*.yaml; do
  [[ -f "$f" ]] || continue
  fname=$(basename "$f")
  grep -q '^name:' "$f" || { fail "$fname: missing 'name' field"; STRUCTURE_OK=false; }
  if ! grep -q '^on:' "$f" && ! grep -q '^"on":' "$f"; then
    fail "$fname: missing 'on' trigger"
    STRUCTURE_OK=false
  fi
  grep -q '^jobs:' "$f" || { fail "$fname: missing 'jobs' section"; STRUCTURE_OK=false; }
done
$STRUCTURE_OK && pass "Workflow structure: all valid"
echo ""

# 3b. Static required-check job names
info "Checking required status check job names are static..."
REQUIRED_CONTEXT_JOBS="${REQUIRED_CONTEXT_JOBS:-ci.yml:quality-gate}"
STATIC_NAME_ISSUES=0
for required_context in ${REQUIRED_CONTEXT_JOBS}; do
  IFS=':' read -r REQ_WORKFLOW REQ_JOB <<<"${required_context}"
  REQ_WORKFLOW_FILE="${WORKFLOWS_DIR}/${REQ_WORKFLOW}"
  if [[ ! -f "${REQ_WORKFLOW_FILE}" ]]; then
    warn "Static job name check skipped for ${required_context} (workflow missing)"
    continue
  fi
  JOB_NAME=$(awk -v job="  ${REQ_JOB}:" '
    $0 == job { found=1; next }
    found && /^  [a-zA-Z0-9_-]+:/ { exit }
    found && /^    name:/ { sub(/^    name:[[:space:]]*/, ""); print; exit }
  ' "${REQ_WORKFLOW_FILE}")
  if [[ -z "$JOB_NAME" ]] || echo "$JOB_NAME" | grep -q '\${{'; then
    fail "${REQ_WORKFLOW}: job '${REQ_JOB}' must use a static name (no \${{ }} expression)"
    STATIC_NAME_ISSUES=$((STATIC_NAME_ISSUES + 1))
  fi
done
[[ $STATIC_NAME_ISSUES -eq 0 ]] && pass "Required job names: static"
echo ""

# 4. Explicit permissions
info "Checking top-level permissions..."
PERM_ISSUES=0
for f in "$WORKFLOWS_DIR"/*.yml "$WORKFLOWS_DIR"/*.yaml; do
  [[ -f "$f" ]] || continue
  if ! grep -q '^permissions:' "$f"; then
    fail "$(basename "$f"): missing top-level 'permissions:' block"
    PERM_ISSUES=$((PERM_ISSUES + 1))
  fi
done
[[ $PERM_ISSUES -eq 0 ]] && pass "Permissions: all workflows declare top-level permissions"
echo ""

if [[ $FAILED -ne 0 ]]; then
  echo -e "${RED}Workflow validation FAILED${NC}"
  exit 1
fi
echo -e "${GREEN}Workflow validation passed${NC}"
