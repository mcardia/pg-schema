# CI gates

The mandatory verification gates for pg-schema. The CI **runner/platform choice is deferred** to the packaging/CI toolchain ADR (AGENTS.md deferred list); the gates below are runner-agnostic and bind from the first implementation commit regardless of where they execute. All tooling is free and OSS (Dev Tooling Policy).

## Gates (every push to main and every PR)

1. **Full test set** — `cargo nextest run` including the container-backed families the default local loop gates out (TESTING.md). Integration families the plans mark "containerized PG 14–17" run against all four majors (postgres:14/15/16/17 images).
2. **Pure-core guard** — the `crates/core` no-Qt/no-tokio test build from TESTING.md; the ADR-003 architecture regression guard.
3. **Formatting and lints** — `cargo fmt --check` and `cargo clippy` per `docs/standards/RUST.md`; `qmllint` and `qmlformat` (the shipped 6.x line has no `--check` flag — checked by diffing each file against its own reformatted output) over all QML per `docs/standards/QT-QML.md`.
4. **i18n completeness gate** — the key-extraction test from the i18n spec (every key referenced in QML/Rust UI code exists in the English catalog). Active from the moment the i18n feature lands.
5. **Dependency currency** — `scripts/check-deps-currency.sh` per the global dependency-management policy (fails on any security advisory ≥ moderate, any available patch bump, or any minor/major older than 30 days unapplied).
5a. **Docs lint** — `scripts/check-docs.sh --full`: dead cross-references, stale markers, canonical crate names, the Wayland-only policy, ADR range, traceability coverage, diagram fence/structure checks, and (in `--full` mode) PlantUML deep-syntax validation. Active now (documentation phase included).
6. **Coverage report** — `cargo llvm-cov` published as a build artifact (informational; thresholds, if any, are set by TESTING.md, not here).

## Local pre-push mirror

A `pre-push` git hook runs gates 2, 3, 5, and 5a (in `--full` mode) plus the fast (non-container) test loop locally, so pushes rarely discover CI failures. (During the documentation phase, only gate 5a is runnable — run `scripts/check-docs.sh --full` directly before any docs commit.) The container matrix (gate 1) and the full artifact set stay CI-only. The hook is committed in the repository and installed by the workspace scaffold task (connection-management task 1).

`scripts/check-docs.sh` defaults to a fast mode that skips the PlantUML deep-syntax check (JVM startup cost); `-f`/`--full` opts into it. The convention: every per-task and per-stage `check-docs.sh` invocation during a feature's implementation uses the default (fast) mode; run `--full` explicitly once after a feature's last `tasks.md` task, before considering that spec/feature closed out. The `pre-push` hook and CI gate 5a always run `--full`, so PlantUML syntax errors are never missed at the point code would leave the machine.

## Out of scope

Packaging artifacts (.deb/.rpm/Flatpak build and smoke tests, PRD packaging criterion) belong to the future packaging spec in the AGENTS.md documentation queue, and their pipeline lands with the packaging/CI toolchain ADR.
