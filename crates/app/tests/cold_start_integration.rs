//! Task 23's cold-start measurement (`specs/reverse-engineering/tasks.md:32`:
//! "cold-start measurement: launch → pre-import empty state in under 2 s
//! (PRD target, owned here)") -- proves docs/prd.md:272's "Application
//! cold start under 2 s (hypothesis)" against the real, fully-wired
//! production composition, not a synthetic stand-in.
//!
//! ## Timer-window discipline -- what is, and is not, measured
//!
//! The clock starts immediately before calling [`app::bootstrap::bootstrap`]
//! and stops the instant it returns `Ok` -- exactly the span
//! `app::bootstrap`'s own module doc names as "every step `crate::main`'s
//! own former inline body ran, from `telemetry::init` through the guarded
//! `QQmlApplicationEngine::load()`": tracing/panic-hook setup, every
//! adapter `composition::assemble` builds (including each adapter's own
//! background-runtime construction -- this file's own "the BackgroundRuntime
//! question" section below has the live measurement of that specific
//! sub-cost), every `#[qml_element]` QObject's construction and
//! `configure()` call, and the real `main.qml` document's own load and
//! full property-graph construction. Mirrors
//! `crates/adapter-pg/tests/performance_integration.rs`'s own precedent for
//! a hard-threshold timed assertion in this workspace (TESTING.md's closing
//! line gives each feature's own plan.md test-strategy table authority over
//! "what proves what" -- this file is reverse-engineering's own performance
//! row for the *other* PRD target that plan.md's table does not separately
//! enumerate, spec.md never having owned an acceptance criterion of its own
//! for it; the task line above is this row's authority instead).
//!
//! What this window deliberately does **not** include, so the reported
//! number is not overstated as "the whole cold start": OS process creation
//! and dynamic-linker load time (both already elapsed before `main()` --
//! by extension, before this test's own `#[test]` function -- ever gets a
//! turn to call `Instant::now()`), and any GPU/compositor first-frame paint
//! (the `offscreen` QPA platform this test runs under, like every other QML
//! test in this workspace, never drives a real compositor at all -- Qt's
//! declarative property graph is fully constructed and evaluated by the
//! time `objectCreated` fires synchronously, per `app::bootstrap`'s own
//! module doc, but no pixel is ever actually composited). A packaged
//! release binary's real, end-user-visible cold start is these two
//! additions on top of the number this file reports -- both are
//! environment/packaging concerns `specs/packaging` (AGENTS.md's
//! documentation queue) will own, not something a `cargo nextest`-driven
//! test process can honestly measure today.
//!
//! ## The observable "pre-import empty state is visible" signal
//!
//! `crates/ui/qml/main.qml`'s own `WorkspaceEmptyState`/`SchemaWorkspace`
//! switch is a plain, declarative `visible: !workspaceModel.hasModel` /
//! `visible: workspaceModel.hasModel` pair (that file's own module doc,
//! "Empty-state-versus-loaded-workspace switch") -- already proven end to
//! end against the real, shipped document by
//! `crates/ui/tests/workspace_shell_qml.rs`'s own `schema-workspace-visible`
//! assertion (starts `"false"` against a fresh, unpopulated
//! `WorkspaceModel`, the exact same starting condition `bootstrap()` always
//! produces here, since nothing has imported anything yet). QML property
//! bindings are evaluated synchronously as part of object construction, not
//! deferred to a later event-loop turn -- so by the time
//! `app::bootstrap::bootstrap()` returns `Ok` (which only happens once
//! `objectCreated` has already fired, per its own module doc), that binding
//! has already run against the real, live `hasModel` value. Reading
//! `bootstrap.workspace_model.has_model()` directly off the real Rust
//! bridge `bootstrap()` itself constructed -- rather than adding a new,
//! test-only QML alias/probe purely to re-observe a fact this crate's own
//! test suite already proved the binding correctly reacts to -- is the
//! "existing bridge property" option task 23's own brief names explicitly;
//! introducing a second, redundant observation path would not make this
//! assertion any more honest, only more code (YAGNI).
//!
//! ## Live investigation: does the second `BackgroundRuntime` worker-thread
//! pool matter to cold start?
//!
//! `crates/adapter-pg/src/introspection.rs`'s own module doc (search "task
//! 23") deferred exactly this question to this task: `PgIntrospector` owns
//! its own `BackgroundRuntime` (a `tokio::runtime::Builder::new_multi_thread`
//! instance), separate from `TokioPostgresDbGateway`'s own -- both built
//! during `composition::assemble`, inside this file's own measured window.
//! Measured directly on this development machine (24 logical CPUs -- a
//! `new_multi_thread` runtime with no explicit `.worker_threads(n)` spawns
//! one worker thread per CPU by default, so each `BackgroundRuntime`
//! instance here spins up 24 OS threads, two instances spinning up 48):
//!
//! ```text
//! iter 0: one_runtime=2.078646ms second_runtime=1.69071ms total_two=3.769614ms
//! iter 1: one_runtime=865.33µs  second_runtime=892.547µs total_two=1.758077ms
//! iter 2: one_runtime=1.047164ms second_runtime=1.14733ms total_two=2.194784ms
//! iter 3: one_runtime=992.679µs second_runtime=1.156442ms total_two=2.149394ms
//! iter 4: one_runtime=982.307µs second_runtime=1.074943ms total_two=2.057565ms
//! ```
//!
//! Two full `BackgroundRuntime` constructions cost on the order of 2-4 ms
//! total, against this file's own 2 s (2000 ms) budget -- roughly 0.1-0.2%
//! of it. That is negligible: sharing a single instance via an
//! `Arc<BackgroundRuntime>` threaded into both `PgIntrospector` and
//! `TokioPostgresDbGateway` (the "legitimate future refactor" that same
//! module doc names) would shave, at most, roughly a millisecond off a
//! multi-hundred-millisecond-or-more real run -- not a measurable dent in
//! the 2 s target, and not worth the constructor-signature/lifetime churn
//! across two adapters for a YAGNI concern that never materialized.
//! **Decision: the two-runtime design stays exactly as `introspection.rs`
//! already documents it.** This is a live-data conclusion, not a
//! speculative one -- no `Arc<BackgroundRuntime>`-sharing refactor was
//! performed as part of this task.
//!
//! ## Environment isolation -- this test never touches the real developer/CI
//! user's XDG directories
//!
//! `bootstrap()` calls three real-environment convenience wrappers that
//! read (and, on specific paths, mutate) files outside this process's
//! control unless overridden:
//!
//! - `crate::telemetry::init`'s own `log_dir()` resolves `$XDG_STATE_HOME`
//!   (falling back to `$HOME/.local/state`) and appends to a real,
//!   daily-rotating log file under it (`crates/app/src/telemetry.rs`).
//! - `adapter_config::JsonDefinitionStore::xdg`/`JsonLanguageOverrideStore::xdg`
//!   both resolve `$XDG_CONFIG_HOME` (falling back to `$HOME/.config`) via
//!   the shared, `pub(crate)` `adapter_config::connections::resolve_config_dir`
//!   -- and a corrupt `connections.json` found there is not merely read but
//!   *renamed* (`JsonDefinitionStore`'s own `recover_from_corrupt_file`
//!   calls `fs::rename` on it).
//! - `ui::i18n::catalog::CatalogRegistry::discover_from_xdg` resolves
//!   `$XDG_DATA_HOME` (falling back to `$HOME/.local/share`) and scans
//!   `catalogdir` for drop-in translation catalogs -- read-only, but still
//!   a real, uncontrolled directory this test would otherwise silently
//!   depend on.
//!
//! Before the timed window starts, this test points all three at fresh
//! subdirectories of one `tempfile::tempdir()` by overriding
//! `XDG_STATE_HOME`/`XDG_CONFIG_HOME`/`XDG_DATA_HOME`. `bootstrap()` itself
//! has no injectable seam for any of the three -- unlike
//! `composition::assemble`, which does take an injected `DefinitionStore`,
//! `bootstrap()` deliberately hardcodes `JsonDefinitionStore::xdg()`/
//! `JsonLanguageOverrideStore::xdg()`/`telemetry::init()`, since reproducing
//! the real production composition end to end (this file's own "What is,
//! and is not, measured" section above) is the whole point. An env-var
//! override ahead of the call is therefore the only available seam, short
//! of adding test-only constructor parameters that production would never
//! use. `$HOME` itself is left untouched -- unnecessary, since all three
//! `$XDG_*_HOME` variables above take priority over it whenever set.
//!
//! Mutating a process-wide environment variable is `unsafe` (Rust 2024
//! edition) specifically because it races with reads from other threads in
//! the same process -- `adapter_config::connections::resolve_config_dir`'s
//! own doc names exactly this "unsafe to do under a parallel test runner"
//! hazard. It does not apply here, under either test runner this project
//! supports: `cargo nextest run` and plain `cargo test` both compile every
//! file under `crates/app/tests/` to its own standalone test binary -- a
//! separate OS process with its own, unshared environment-variable table --
//! the process-per-file boundary is a property of how `rustc`/`cargo` lay
//! out integration tests, not of which runner drives the resulting
//! binaries afterward. This file declares exactly one `#[test]`, so within
//! *that* one process there is no sibling test thread to race the
//! mutation, under either runner -- the same reasoning every other
//! `unsafe { std::env::set_var(..) }` call in this workspace already
//! relies on (e.g. `crates/adapter-secrets/tests/keyring_connect_timeout.rs`'s
//! own, identically-worded safety comment).

use std::time::{Duration, Instant};

/// docs/prd.md:272's own target, verbatim.
const COLD_START_TARGET: Duration = Duration::from_secs(2);

#[test]
fn cold_start_from_bootstrap_to_the_pre_import_empty_state_is_under_two_seconds() {
    // A fresh tempdir this test alone owns; `xdg_state_dir`/`xdg_config_dir`/
    // `xdg_data_dir` below all live under it, so nothing `bootstrap()` does
    // can read or mutate the real developer/CI user's `$HOME`-rooted XDG
    // directories (module doc's own "Environment isolation" section).
    // Built and pointed at *before* the timed window starts, so the
    // tempdir's own filesystem cost is never counted toward the 2s budget
    // below -- kept alive for the whole function (dropped last, after
    // `bootstrap` itself, per ordinary reverse-declaration-order local
    // drop) so no in-flight write (e.g. the log file's background writer
    // thread, flushed by `bootstrap.tracing_guard`'s own `Drop`) ever
    // targets an already-removed directory.
    let xdg_root = tempfile::tempdir().expect("create a fresh tempdir for XDG isolation");
    let xdg_state_dir = xdg_root.path().join("state");
    let xdg_config_dir = xdg_root.path().join("config");
    let xdg_data_dir = xdg_root.path().join("data");

    // SAFETY: this is the only `#[test]` in this file, compiled to its own
    // standalone test binary/process under both `cargo-nextest` and plain
    // `cargo test` alike -- module doc's own "Environment isolation"
    // section -- so there is no sibling test in this process to race any
    // of these mutations.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        std::env::set_var("XDG_STATE_HOME", &xdg_state_dir);
        std::env::set_var("XDG_CONFIG_HOME", &xdg_config_dir);
        std::env::set_var("XDG_DATA_HOME", &xdg_data_dir);
    }

    let started = Instant::now();
    let bootstrap = app::bootstrap::bootstrap().expect(
        "the real production composition must bootstrap cleanly under the offscreen platform",
    );
    let elapsed = started.elapsed();

    // Purely informational (mirrors `performance_integration.rs`'s own "report
    // the measured elapsed time, not just pass/fail" convention): visible via
    // `cargo nextest run --no-capture` or on failure output.
    eprintln!(
        "cold_start_integration: bootstrap() (telemetry init -> composition assemble -> every \
         QObject constructed/configured -> main.qml loaded) took {:.3}s (target: {:.0}s)",
        elapsed.as_secs_f64(),
        COLD_START_TARGET.as_secs_f64(),
    );

    // Sanity check first, mirroring `performance_integration.rs`'s own
    // ordering: a pathologically fast-but-wrong result (e.g. `bootstrap()`
    // somehow returning before `main.qml`'s real property graph settled)
    // must not be able to pass the timing assertion alone.
    assert!(
        !bootstrap.workspace_model.has_model(),
        "a freshly bootstrapped process must start in the pre-import empty state -- \
         WorkspaceModel::has_model() must be false until a real import succeeds"
    );

    assert!(
        elapsed < COLD_START_TARGET,
        "bootstrap() took {:.3}s, exceeding docs/prd.md:272's 2s cold-start target",
        elapsed.as_secs_f64(),
    );
}
