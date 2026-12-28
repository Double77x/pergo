# Security Policy

## Reporting a vulnerability

Report security issues privately to the maintainer (do not open a public issue for vulnerabilities). Include steps to reproduce, affected versions, and any logs that do not contain secrets.

## Scope

Pergo runs package manager commands on behalf of the user and can start an elevated helper for Chocolatey jobs. Relevant security areas:

- The elevated helper: `pergo.exe --elevated-job <plan.json>` runs only the Chocolatey packages listed in the plan. It must not run arbitrary commands, and it must keep the plan file in a private temporary directory.
- Command construction: package IDs come from manager output and are passed as separate process arguments, never through a visible shell.
- Settings: `pergo.config.json` is plain JSON in the data folder (`%APPDATA%\pergo` by default). It holds preferences only, no secrets. A custom data folder path is saved in `HKCU\Software\Pergo\DataDir`.
- Elevated job folders (`%TEMP%\pergo-job-*`) are deleted by the caller after the job finishes.

## Supported versions

Only the latest release receives security fixes.

## Supply chain

Dependencies are audited with `cargo audit` and `cargo deny check` (see `deny.toml`, `.github/workflows/security.yml`). Secrets are scanned with Secretlint. Commit `.github/workflows/*.yml` changes with SHA-pinned actions only (`scripts/validate-workflows.sh` enforces this).
