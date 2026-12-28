#!/usr/bin/env bash
# sweep-target.sh - Trim target/ without a full cargo clean.
# Uses cargo-sweep to remove the oldest build files until target/ fits the
# size budget (default 6 GiB). Also drops incremental caches (the extra build
# data Cargo saves for faster rebuilds) not used in 14 days.
# Fresh build data stays, so the next build is fast.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT" || exit 1

MAX_SIZE="${SWEEP_MAXSIZE:-6GiB}"
INCREMENTAL_DAYS="${SWEEP_INCREMENTAL_DAYS:-14}"

info() { printf '==> %s\n' "$*"; }
warn() { printf '  ! %s\n' "$*"; }

if ! command -v cargo-sweep >/dev/null 2>&1; then
  warn "cargo-sweep is not installed. Install it with: cargo install --locked cargo-sweep"
  exit 1
fi

if [[ ! -d target ]]; then
  info "No target/ folder. Nothing to sweep."
  exit 0
fi

# Incremental cache layout: target/<profile>/incremental/<crate>/<session>.
# cargo-sweep does not remove these, so drop sessions not used in N days.
DROPPED=0
while IFS= read -r -d '' inc; do
  while IFS= read -r -d '' old; do
    if rm -rf "$old" 2>/dev/null; then
      DROPPED=$((DROPPED + 1))
    fi
  done < <(find "$inc" -mindepth 2 -maxdepth 2 -type d -mtime +"$INCREMENTAL_DAYS" -print0 2>/dev/null)
done < <(find target -type d -name incremental -prune -print0 2>/dev/null)
info "Dropped $DROPPED incremental cache session(s) not used in $INCREMENTAL_DAYS days."

info "Sweeping target/ down to $MAX_SIZE..."
cargo sweep --maxsize "$MAX_SIZE"

SIZE=$(du -sh target 2>/dev/null | cut -f1)
info "target/ is now ${SIZE:-unknown}."
