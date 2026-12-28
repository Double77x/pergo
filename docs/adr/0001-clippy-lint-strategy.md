# ADR 0001: Clippy Lint Strategy

**Date:** 2026-12-25
**Status:** Accepted

## Context

pergo is developed with help from AI agents. Under Clippy pressure, agents tend
to silence lints instead of fixing the code. pergo also calls Win32 APIs
directly, so `unsafe` cannot be forbidden crate-wide.

## Decision

1. `unwrap_used` and `expect_used` are `"deny"` in `[workspace.lints.clippy]`
   in the root `Cargo.toml`. Binary code uses `?`, `match`, or explicit error
   handling. Tests must not hide panics behind a crate-wide allow.
2. `all` and `pedantic` are `"warn"` workspace-wide; the quality gate passes
   `-D warnings` to Clippy.
3. Cast lints that are always in range in Windows/GPUI code
   (`cast_possible_wrap`, `cast_precision_loss`, `cast_possible_truncation`,
   `cast_sign_loss`) and style lints (`struct_excessive_bools`, `too_many_lines`,
   `unnecessary_wraps`, `wildcard_imports`) are allowed workspace-wide.
4. `unsafe_code = "warn"` in `[workspace.lints.rust]`. `unsafe` lives in small
   blocks marked `#[allow(unsafe_code)]` (Win32 calls, elevated helper, DWM
   backdrop, raw window handles). Do not add `#![forbid(unsafe_code)]`.
5. Clippy's pedantic and nursery categories are the reference bar. The
   template's `allow_attributes = "deny"` rule was not adopted yet because the
   existing pergo code uses targeted `#[allow(...)]` attributes. Remove an
   attribute when the underlying warning is fixed.

## Consequences

- Adding a new crate-level allow needs a review; prefer fixing the lint.
- MSRV is 1.100 (see root `Cargo.toml`): `gpui-macros` calls `str::trim_prefix`, stabilized in Rust 1.100.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings` is the
  local and CI check.
