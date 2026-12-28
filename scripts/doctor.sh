#!/usr/bin/env bash
# doctor.sh - Environment diagnostics for Pergo.
# Checks required/optional tools, git state, hooks, and core files.
STRICT=0
if [[ "${1:-}" == "--strict" ]]; then
  STRICT=1
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT" || exit 1

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'

ISSUES=0

pass() { printf "  ${GREEN}✓${NC} %s\n" "$1"; }
fail() { printf "  ${RED}✗${NC} %s\n" "$1"; ISSUES=$((ISSUES + 1)); }
warn() {
  if [[ $STRICT -eq 1 ]]; then
    printf "  ${RED}✗${NC} %s (strict failure)\n" "$1"
    ISSUES=$((ISSUES + 1))
  else
    printf "  ${YELLOW}!${NC} %s\n" "$1"
  fi
}
echo "=== Environment Diagnostics ==="
echo ""

# --- Required tools ---
echo "Required tools:"
for cmd in git cargo; do
  if command -v "$cmd" &>/dev/null; then
    pass "$cmd: $(command -v "$cmd")"
  else
    fail "$cmd: not found"
  fi
done
echo ""

# --- Optional quality tools ---
echo "Optional quality tools:"
for cmd in cargo-nextest cargo-audit cargo-deny cargo-machete cargo-sweep shellcheck markdownlint-cli2 yamllint actionlint; do
  if command -v "$cmd" &>/dev/null; then
    pass "$cmd: installed"
  else
    warn "$cmd: not installed (run: cargo install $cmd or npm i -g $cmd)"
  fi
done
echo ""

# --- Optional workflow tools ---
echo "Optional workflow tools:"
if command -v gh &>/dev/null; then
  pass "gh CLI: $(command -v gh)"
  if gh extension list 2>/dev/null | grep -qw gh-stack; then
    pass "gh-stack: installed"
  else
    warn "gh-stack: not installed (optional, for stacked PRs: gh extension install github/gh-stack)"
  fi
else
  warn "gh CLI: not installed (optional, needed for PR workflows and stacked PRs)"
fi

if command -v do-harness &>/dev/null; then
  pass "do-harness: $(command -v do-harness)"
else
  warn "do-harness: not installed (optional agent harness workflow tool: run ./scripts/setup-harness.sh)"
fi
echo ""

# --- Linker check ---

# --- Git state ---
echo "Git state:"
BRANCH=$(git branch --show-current 2>/dev/null || echo "detached")
pass "Current branch: $BRANCH"

if git diff --quiet 2>/dev/null && git diff --cached --quiet 2>/dev/null; then
  pass "Working tree clean"
else
  warn "Working tree has uncommitted changes"
fi
echo ""

# --- Git hooks ---
echo "Git hooks:"
HOOKS_PATH=$(git config core.hooksPath 2>/dev/null || echo "")
if [[ "$HOOKS_PATH" == ".githooks" ]]; then
  if [[ -f ".githooks/pre-commit" ]]; then
    pass "pre-commit hook installed"
  else
    warn "core.hooksPath set but .githooks/pre-commit missing"
  fi
else
  warn "core.hooksPath not set to .githooks (run: git config core.hooksPath .githooks)"
fi
echo ""

# --- Core files ---
echo "Core files:"
for file in AGENTS.md CHANGELOG.md Cargo.toml rust-toolchain.toml deny.toml; do
  if [[ -f "$file" ]]; then
    pass "$file"
  else
    fail "$file: missing"
  fi
done
echo ""

# --- Skills ---
echo "Skills:"
if [[ -d ".agents/skills" ]]; then
  SKILL_COUNT=$(find .agents/skills -name "SKILL.md" -type f 2>/dev/null | wc -l)
  pass ".agents/skills: $SKILL_COUNT skills"
else
  fail ".agents/skills: directory missing"
fi
echo ""

# --- Build cache ---
echo "Build cache:"
if [[ -d target ]]; then
  TARGET_KB=$(du -sk target 2>/dev/null | cut -f1)
  TARGET_KB=${TARGET_KB:-0}
  TARGET_MB=$((TARGET_KB / 1024))
  if [[ $TARGET_MB -ge 5120 ]]; then
    warn "target/: ${TARGET_MB} MB (run: ./scripts/sweep-target.sh)"
  else
    pass "target/: ${TARGET_MB} MB"
  fi
else
  pass "target/: not present"
fi
echo ""

# --- Summary ---
if [[ $ISSUES -eq 0 ]]; then
  echo -e "${GREEN}All checks passed.${NC}"
  exit 0
else
  echo -e "${RED}$ISSUES issue(s) found.${NC}"
  exit 1
fi
