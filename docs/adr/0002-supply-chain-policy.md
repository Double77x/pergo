# ADR 0002: Supply-Chain Policy (`deny.toml`)

**Date:** 2026-12-25
**Status:** Accepted

## Context

Pergo ships a GUI backed by GPUI, a large dependency tree, and a Win32 binding
crate. A supply-chain policy is needed for advisories, licenses, crate sources,
and duplicate/wildcard dependencies.

## Decision

- `deny.toml` (cargo-deny v2 format) is the policy file. `cargo deny check`
  runs in the local quality gate when the tool is installed and in
  `.github/workflows/security.yml`.
- Advisories are never ignored in the file. Update the crate or remove the
  dependency edge instead of adding an ignore entry.
- Licenses are allow-listed (MIT, Apache-2.0, BSD, ISC, Unicode, Zlib, BSL-1.0,
  OpenSSL, MPL-2.0, CDLA-Permissive-2.0).
- Crate sources are limited to crates.io. Wildcard dependency requirements are
  denied. Multiple versions of the same crate are warnings (GPUI pulls several).
- `cargo audit` runs next to `cargo deny` in CI.
- `Cargo.lock` is committed for reproducible builds.

## Consequences

- A new dependency with a license outside the list fails the security workflow
  until the policy is deliberately updated.
- Local machines without cargo-deny still pass the `pull-request` gate; the
  `protected-branch` and `release` tiers fail closed when tools are missing.
