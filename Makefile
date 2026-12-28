# VERSION is the single source of truth for the project version
VERSION := $(shell cat VERSION 2>/dev/null || echo "0.0.0")

.PHONY: all ci fmt clippy test build clean sweep quality quality-gates version version-check version-propagate harness context skills doctor bootstrap release-patch release-minor

all: ci

ci: version-check fmt clippy test build

fmt:
	cargo fmt --all -- --check

clippy:
	cargo clippy --workspace --all-targets --all-features -- -D warnings

test:
	cargo test --workspace

build:
	cargo build --workspace

# Full reset: remove all build artifacts. Use `./scripts/sweep-target.sh`
# (or `make sweep`) for routine trimming.
clean:
	cargo clean

# Trim target/ to 6 GiB and drop incremental caches not used in 14 days.
sweep:
	@bash scripts/sweep-target.sh

# Full quality gate (xtask engine, checks from config/xtask.json)
quality quality-gates:
	@bash scripts/quality-gates.sh

harness:
	@bash scripts/harness-check.sh all

# Regenerate llms.txt and llms-full.txt
context:
	@bash scripts/generate-llms-txt.sh

# Regenerate .agents/SKILLS.md
skills:
	@bash scripts/generate-skills-md.sh

doctor:
	@bash scripts/doctor.sh

bootstrap:
	@bash scripts/bootstrap.sh

version: ## Show the current project version
	@echo $(VERSION)

version-check: ## Verify that the VERSION file matches the workspace Cargo.toml version
	@bash scripts/propagate-version.sh --check

version-propagate: ## Propagate the version from the VERSION file to the workspace Cargo.toml
	@bash scripts/propagate-version.sh

## Cut a patch release (bumps all workspace members)
release-patch:
	cargo release --workspace patch

## Cut a minor release
release-minor:
	cargo release --workspace minor
