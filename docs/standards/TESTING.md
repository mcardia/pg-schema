# TESTING.md — Testing standard

How tests are written and run in this project. Development is TDD-first (PRD): every task in a `specs/*/tasks.md` is one red-green-refactor cycle. All tooling below is free and open-source, per the tooling policy.

## Stack

| Need | Tool | Notes |
|---|---|---|
| Unit + integration harness | built-in `cargo test` (libtest) | The TDD loop; no framework dependency |
| Test runner | `cargo-nextest` | **Required for any full crate/workspace run** (CI, pre-push, `cargo nextest run --workspace`): its one-process-per-test isolation is load-bearing, not a speed nicety — several Qt-backed test binaries construct `QGuiApplication`, which crashes (SIGSEGV/SIGABRT) or flakes when more than one test shares `cargo test`'s default multi-threaded, single-process harness. Plain `cargo test` stays valid only for a single filtered test (`cargo test -p <crate> <test_name>`); never for a full suite |
| Temporary-directory fixtures | `tempfile` | Isolated, auto-cleaned tempdirs for tests that touch the filesystem (log files, config files, project directories) |
| Property-based tests | `proptest` | Invariants over generated inputs (edit sequences, layout, ordering); shrinking on failure |
| Golden-file / snapshot tests | `insta` | DDL emitter output and other exact-text assertions; review with `cargo insta review` |
| Containerized PostgreSQL | `testcontainers-rs` + community `postgres` module | Programmatic PG 14/15/16/17 containers for integration families; never test against a developer's live database |
| Port mocking | `mockall` | Trait-based ports (DbGateway, SecretStore, …); hand-written fakes acceptable where simpler |
| Parameterized tests / fixtures | `rstest` | PG-version matrices as `#[case]`s; shared fixtures |
| Exploratory benchmarks | `criterion` | One-off/periodic measurements that inform a design decision, not a gated pass/fail check; run via `cargo bench`, never swept into `cargo nextest run` (e.g. `crates/core/benches/clone_vs_im.rs`, ADR-011's clone-vs-`im` threshold check) |
| Gated performance-regression checks | plain `#[test]` timed with `std::time::Instant` | Numeric-target assertions that must run — and fail loudly — on every `cargo nextest run`/CI/pre-push invocation, since `cargo bench` is never part of that gate (`docs/standards/CI.md`); precedent: `crates/adapter-pg/tests/performance_integration.rs`, `crates/core/src/layout/{calibration,regression_harness,performance}.rs` |
| Coverage | `cargo-llvm-cov` | LLVM source-based; composes with nextest |
| QML smoke tests | Qt Quick Test | Minimal by design — logic lives in Rust view-models per CXX-QT.md |

## Layout and placement

- Unit tests live in `#[cfg(test)]` modules colocated with the code under test.
- Integration tests live in `tests/` of the owning crate.
- The test-type-to-layer mapping for each feature is fixed in its `plan.md` test-strategy table; tasks implement exactly that mapping.

## Standing rules

- **Pure-core guard:** `crates/core` compiles and passes its tests with zero Qt and zero tokio dependencies. A test build proving this runs in CI — it is the architecture regression guard for ADR-003.
- **Fast loop stays fast:** container-backed tests are gated (cargo feature or `#[ignore]` + explicit filter) so the default `cargo nextest run --workspace` loop stays sub-second. CI always runs the full set.
- **Version matrix:** the ADR-009 round-trip and idempotence families, and every integration family the plans mark "containerized PG 14–17", run against all four supported majors in CI.
- **Snapshots are reviewed, never blindly accepted:** `insta` updates go through `cargo insta review`; a snapshot diff in a PR is a reviewed artifact.
- **Destructive scenarios only on disposable databases:** sync/rollback tests run exclusively against scratch containers (PRD validation strategy) — never against the local `db` container or any real database.
- **Determinism:** tests seed their generators (`proptest` persisted failure seeds are committed) and never depend on wall-clock time, network beyond the test container, or test-execution order.
- **One task, one cycle:** the task's tests are written first and fail (red), the implementation makes them pass (green), refactor follows — all within the task's single commit.

## What proves what

Each spec's acceptance criteria map to test families in its `plan.md` test-strategy table; that table is the authority. This standard only fixes the tools and the rules above.
