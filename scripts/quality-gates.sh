#!/usr/bin/env bash
# scripts/quality-gates.sh
# Thin wrapper that delegates to cargo xtask quality run.
# target/ is kept after the run so rebuilds stay fast. Use
# `./scripts/sweep-target.sh` to trim old build data, or `cargo clean` for a
# full reset.

set -uo pipefail

# Find repository root
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT" || exit 1

# Use sccache when installed (see scripts/bootstrap.sh). It is only a
# compiler wrapper for this run, so builds without it are unaffected.
if command -v sccache >/dev/null 2>&1; then
  export RUSTC_WRAPPER="${RUSTC_WRAPPER:-sccache}"
fi

# Forward arguments to cargo xtask quality run
exec cargo run --locked -p xtask --bin xtask -- quality run "$@"
