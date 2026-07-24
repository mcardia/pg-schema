//! [`LayoutJobRunner`]: `crates/app`'s own composition-root plumbing for
//! `specs/diagram-layout/tasks.md` task 18 — submitting a diagram-layout
//! computation (`pg_schema_core::layout`'s pure, synchronous, CPU-bound
//! `place_packed`/`apply_layout_mode`/`reroute_incremental`, tasks 3-10 of
//! the same spec) off the calling thread and delivering its result via a
//! callback once it genuinely finishes — spec.md's Canvas interaction FR:
//! "the UI thread never blocks on layout computation (engine runs
//! off-thread, results applied when ready)."
//!
//! ## Which background runtime this reuses, and why
//!
//! plan.md's own wording is deliberate and singular: "Both \[engines\] run
//! off the UI thread as jobs on **the existing background runtime**" — not
//! "a new one". The only runtime already living in this codebase that
//! fits that description is [`adapter_pg::BackgroundRuntime`]
//! (`specs/connection-management/tasks.md` task 13, ADR-006). Its own
//! module doc states plainly that it "owns no PostgreSQL-specific code at
//! all" and is "exactly the runtime bootstrap and channel-bridge
//! *skeleton*... generic over the future's output type" — built as a
//! reusable primitive from day one, just physically hosted in
//! `adapter-pg` because that was the first crate that needed it. Reading
//! its full source (`crates/adapter-pg/src/runtime.rs`) confirms this: no
//! `tokio-postgres` import, no `ConnectionFailure`, nothing PostgreSQL-
//! specific anywhere in the file — `submit<F, O>` is already exactly the
//! shape this task needs (arbitrary `Future`, a `CancellationHandle` back,
//! a later `on_complete(O)`).
//!
//! This weighs against the real, opposing concern that `adapter-pg`'s own
//! `AGENTS.md`-documented scope is "PostgreSQL: introspection, DDL apply,
//! browsing" — CPU-bound layout computation has nothing to do with that.
//! Two considered alternatives, both rejected:
//!
//! - **Build a second, from-scratch background runtime inside `app`.**
//!   Rejected: it would duplicate a large, already-reviewed surface of
//!   subtle concurrency code this crate's own module doc devotes hundreds
//!   of lines to getting right — bounded shutdown, the `block_on`/`Drop`
//!   reentrancy hazards, the `SeqCst`-ordered cancellation-suppression
//!   argument, per-task panic containment. None of that is layout-
//!   specific; re-deriving it here would be pure duplication (DRY) for no
//!   behavioral gain, and it would also stop being "the existing
//!   background runtime" plan.md names — a second runtime would
//!   contradict the plan's own wording, not satisfy it.
//! - **Relocate `BackgroundRuntime` to a neutral crate** (a new
//!   `crates/adapter-runtime`, or into `core`/`app` directly) **first.**
//!   Rejected for *this* task: modifying `runtime.rs` is out of this task's
//!   own scope, and a crate-boundary relocation is a larger,
//!   separate architectural change (new crate, workspace member, Cargo.toml
//!   churn across every current consumer) than one task-sized commit
//!   should absorb speculatively — YAGNI, mirroring `runtime.rs`'s own
//!   "`submit`'s signature is deliberately not reshaped... speculative API
//!   surface ahead of any demonstrated need" precedent. Two consumers
//!   (`adapter-pg`'s own `DbGateway`/`Introspector` and now this module)
//!   do not yet force the issue; a third, unrelated one might.
//!
//! So this module imports `adapter_pg::BackgroundRuntime` (already
//! `pub use`d from that crate's own `lib.rs`, and `app` already depends on
//! `adapter-pg` as a Cargo dependency for its other composition needs —
//! `crates/app/src/composition.rs`) and wraps it in a **second, separate,
//! dedicated instance** — never sharing the one `DbGateway`/`Introspector`
//! already own. A shared instance would let a slow layout computation and
//! in-flight PostgreSQL I/O compete for the same worker-thread pool, and
//! `runtime.rs`'s own "Why a multi-thread runtime" reasoning for why
//! `adapter-secrets` owns *its* own dedicated runtime rather than sharing
//! `adapter-pg`'s (different workload shape) applies identically here:
//! layout computation and PostgreSQL access are unrelated workloads with
//! unrelated failure/latency profiles, so this crate gives them unrelated
//! runtimes. This is a documented, deliberate scope wrinkle, not an
//! oversight: if a third, similarly generic consumer ever needs this same
//! primitive, that is the point to actually relocate `BackgroundRuntime`
//! out of `adapter-pg` under its own follow-up task — not before.
//!
//! ## Why `tokio::task::spawn_blocking`
//!
//! `BackgroundRuntime::submit` takes an arbitrary `Future`; `place_packed`,
//! `apply_layout_mode`, and `reroute_incremental` are plain, synchronous,
//! CPU-bound Rust functions — not futures. A bare `async move { compute() }`
//! would compile (any synchronous block is a valid, if trivial, future),
//! but it would be wrong on `BackgroundRuntime`'s own multi-thread tokio
//! runtime: a `Future` polled to completion synchronously, without ever
//! yielding, monopolizes whichever worker thread is polling it for the
//! entire duration of `compute()` — on a runtime that also drives real
//! `tokio-postgres` I/O for `DbGateway`/`Introspector` (had this reused
//! their runtime) or, even confined to its own dedicated instance here,
//! blocks that worker thread from picking up any other concurrently
//! submitted layout job for as long as the computation runs.
//! `crates/core/src/layout/performance.rs`'s own module doc shows
//! placement/routing over a 200+-table schema is fast but not
//! instantaneous — long enough that a second job (a live drag's next
//! re-route while an initial full placement is still running) queuing
//! behind it on a starved worker thread is a real, observable stall, not
//! a theoretical one.
//!
//! [`tokio::task::spawn_blocking`] is exactly tokio's own documented
//! answer to this: it moves `compute` onto a runtime's dedicated blocking-
//! task thread pool (separate from the async worker pool `submit`'s outer
//! future is itself polled on), so the async worker thread is free to keep
//! polling other work — including a second, concurrently submitted layout
//! job — for the whole time `compute()` runs. [`LayoutJobRunner::submit`]
//! below does exactly this: the `Future` it hands to
//! `BackgroundRuntime::submit` does nothing but `.await` the
//! `spawn_blocking` handle.
//!
//! ## Cancellation policy — callback suppression only, not the computation
//!
//! [`LayoutJobRunner::submit`] returns whatever [`CancellationHandle`]
//! `BackgroundRuntime::submit` itself builds, for the *outer* task
//! `BackgroundRuntime::submit` spawns — the `async move { ... }` block below
//! that does nothing but `.await` the `spawn_blocking` handle. Calling
//! `cancel()` on it genuinely honors `CancellationHandle`'s own contract for
//! that outer task exactly as `runtime.rs`'s own "Cancellation policy"
//! section describes: `abort()`-ing it while it is parked at that `.await`
//! drops it in place, and the flag that same section describes suppresses
//! `on_complete` even in the narrow window where the outer task's poll had
//! already resumed before the abort landed. Both of `runtime.rs`'s own Case
//! A / Case B orderings apply here unchanged, and this is the sense in
//! which cancellation genuinely *is* inherited unchanged: whether
//! `cancel()` is called before or after the outer task observes `compute`'s
//! result, `on_complete` reliably never fires once cancellation has been
//! requested (proven below,
//! `cancelling_a_job_suppresses_the_callback_but_the_computation_still_completes`).
//!
//! What is **not** inherited unchanged — and is specific to this module's
//! own `spawn_blocking` wrapping, not a property of `BackgroundRuntime`
//! itself — is what happens to `compute`. `abort()` only ever drops the
//! *outer* task's future; the [`tokio::task::JoinHandle`] that future is
//! `.await`-ing belongs to a *separate*, already-spawned `spawn_blocking`
//! task already running on its own blocking-pool thread, and dropping a
//! `JoinHandle` — all that aborting the outer task's `.await` actually does
//! — detaches that inner task rather than stopping it. This is tokio's own
//! documented behavior for `spawn_blocking`, not a gap in this module's use
//! of it: a blocking closure, once started, has no cooperative yield point
//! for tokio to interrupt at, unlike an ordinary `.await`-ing future. So
//! `compute` keeps running to completion on its own blocking-pool thread
//! regardless of `cancel()`; only its result is discarded — silently
//! dropped instead of ever reaching `on_complete` — once it finally
//! finishes.
//!
//! This matters for exactly the scenario this module's own design already
//! anticipates (below, "What 'apply-when-ready' means at this task's own
//! scope"): a live drag that submits a new re-route job superseding a
//! still-running one. Calling `cancel()` on the stale job's handle frees up
//! *delivery* immediately — a future UI-layer caller (task 19+) built on
//! this module never receives a stale result to apply over a newer one —
//! but the stale computation itself keeps occupying a blocking-pool thread
//! until it finishes on its own. Cooperative cancellation of `compute`
//! itself would require threading a cancellation token into
//! `pg_schema_core::layout`'s pure, synchronous functions and having them
//! poll it periodically — deliberately out of this task's own scope, and it
//! would violate ADR-003's pure-core boundary (those functions take plain
//! data in and return plain data out, with no knowledge of *how*, or
//! *whether*, they are being run as a cancellable background job).
//!
//! ## Panic policy — deliberately unchanged from `BackgroundRuntime`'s own
//!
//! `spawn_blocking(compute).await` yields `Result<T, JoinError>`, not `T`
//! directly — tokio turns a panic inside `compute` into `Err(JoinError)`
//! rather than propagating an unwind through the `.await` point.
//! [`LayoutJobRunner::submit`] resolves that back into a genuine unwind
//! (`std::panic::resume_unwind`) rather than absorbing it into some
//! placeholder value: `submit<T, F>` is generic over `T` with no
//! constructor for it to fall back on, exactly the same position
//! `BackgroundRuntime::submit` itself is already in (its own "Panic
//! policy" section: "this bridge does not, and cannot, synthesize a
//! placeholder or error outcome to hand it instead, since `submit` is
//! generic over `O`"). Re-raising the panic here, right where
//! `BackgroundRuntime`'s own job future is being polled, means the exact
//! behavior that module doc already documents applies unchanged: tokio's
//! per-task `catch_unwind` contains it to this one spawned task (an
//! unrelated job submitted right after still completes normally — proven
//! below), `on_complete` simply never fires for the panicking job, and
//! `crates/app`'s process-wide panic hook
//! (`crate::telemetry::install_panic_hook`) still logs it via
//! `tracing::error!` regardless, exactly as `runtime.rs`'s own doc
//! describes. `gateway::panic_safe` (`crates/adapter-pg/src/gateway/
//! panic_safe.rs`) instead maps a panic to a *documented fallback value*
//! — that is possible there only because each of its call sites already
//! knows its own concrete `Result<_, ConnectionFailure>` output type
//! ahead of time and supplies a fallback constructor; this module has no
//! such concrete type to fall back on, so it does not attempt to. A
//! future, concrete call site (task 19+, once it knows its own result
//! type) can layer that same `panic_safe`-style pattern over its own call
//! into [`LayoutJobRunner::submit`] if it ever needs one — this module
//! does not build it speculatively (YAGNI).
//!
//! The one branch this reasoning leaves unreached in practice —
//! `JoinError::try_into_panic` returning `Err` (a *cancelled*, not
//! panicked, blocking task) — cannot actually happen through this code
//! path: nothing here ever calls `.abort()` on the specific `JoinHandle`
//! `spawn_blocking` returns (the only handle whose abort could produce
//! that outcome). It is guarded with a descriptive `unreachable!` rather
//! than silently mishandled, so a future change that *did* introduce such
//! a call would fail loudly here instead of silently misbehaving.
//!
//! ## What "apply-when-ready" means at this task's own scope
//!
//! [`LayoutJobRunner::submit`] returning is, by construction, the whole of
//! "the current arrangement stays interactive" (spec.md's exception
//! clause): it is a synchronous method that itself performs no `.await`
//! and no blocking wait — it constructs a future and hands it to
//! `BackgroundRuntime::submit`, which itself only calls
//! `tokio::runtime::Runtime::spawn` (a non-blocking enqueue) before
//! returning a handle. The caller regains control immediately, before the
//! submitted computation has even necessarily started running, let alone
//! finished — proven below
//! (`submission_does_not_block_the_calling_thread_while_the_job_is_still_running`).
//! "Results applied when ready" — actually mutating a view-model/QObject
//! once the callback fires — is deliberately **out of this task's own
//! scope**: that is task 19+'s job (`specs/diagram-layout/tasks.md`), the
//! same way `crates/ui/src/import_wizard.rs`'s own `CxxQtThread::queue(...)`
//! marshaling is what turns a background-thread `DbGateway`/`Introspector`
//! completion into an actual QML-visible update. This module's
//! `on_complete: Box<dyn FnOnce(T) + Send>` callback contract is shaped
//! specifically so a future `ui`-layer caller can build exactly that kind
//! of closure — capturing a `CxxQtThread<SomeBridge>` obtained ahead of
//! time and doing nothing inside the callback but `qt_thread.queue(...)`,
//! mirroring `import_wizard.rs`'s own "Thread marshaling" discipline
//! verbatim — without this module needing to know anything about Qt,
//! QObjects, or which bridge eventually consumes a given job's result.
//!
//! ## Two hazards inherited from `BackgroundRuntime`'s callback thread
//!
//! [`LayoutJobRunner`]'s `on_complete` callback runs on exactly the thread
//! `runtime.rs`'s own module doc names for `BackgroundRuntime`'s callbacks
//! in general (its own "Callback delivery thread — and the `block_on`
//! hazard" section) — inside a live tokio runtime context, on this
//! runner's own dedicated background runtime's worker thread, never on the
//! calling thread. That section names two "sharp edges future callers must
//! respect", and both apply to this module's own `on_complete` callback
//! unchanged; they are worth restating here, in this module's own terms,
//! for whoever wires task 19+'s real `CxxQtThread::queue(...)` marshal
//! inside it, per the section above:
//!
//! - The callback must never call `Runtime::block_on`, or anything else
//!   that blocks on its own tokio runtime — `adapter_secrets::Oo7SecretStore`'s
//!   sync-over-async bridge is the concrete example `runtime.rs` itself
//!   names. Doing so panics ("Cannot start a runtime from within a
//!   runtime"), since the callback is already running inside this runner's
//!   own runtime context.
//! - A job or its `on_complete` callback must never end up dropping the
//!   last owning reference to this [`LayoutJobRunner`] (or whatever embeds
//!   it, e.g. `crate::composition::Composition::layout_jobs`). Doing so
//!   panics as well ("Cannot drop a runtime in a context where blocking is
//!   not allowed"), since that drop would run `BackgroundRuntime`'s own
//!   consuming `shutdown_timeout` from inside its own async context.
//!
//! ## Composition
//!
//! [`crate::composition::assemble`] constructs one [`LayoutJobRunner`] and
//! carries it on [`crate::composition::Composition::layout_jobs`],
//! following the exact pattern already established there for
//! `BackgroundRuntime`-backed adapters (`composition.gateway`,
//! `composition.introspector`): built once, at composition-root time,
//! wrapped in `Arc`. Task 19 (`ui::diagram_layout_controller`) is this
//! runner's real first consumer, but — unlike `composition.introspector`,
//! which `ImportWizardBridge::configure` receives as `Arc<dyn Introspector>`
//! (a `pg_schema_core::ports` trait object `ui` can name directly) — `ui`
//! cannot clone `Arc<LayoutJobRunner>` itself into a `configure(...)` call:
//! `LayoutJobRunner` is a concrete `crates/app` type, and `ui` cannot depend
//! on `crates/app` (`crates/app` already depends on `ui`; the reverse would
//! be a Cargo cycle). `ui::diagram_canvas_state::LayoutJobSubmitter` is the
//! closure-shaped seam task 19 introduces to resolve this — see that
//! module's own doc, "Wiring `LayoutJobRunner` in", for the full
//! crate-boundary design fork, and
//! `composition::tests::layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`
//! for the proof that the real runner, wrapped in that exact closure shape,
//! genuinely delivers. Nothing in `crate::bootstrap::bootstrap` needs to
//! change for this: it already carries the whole `Composition` value
//! forward inside `Bootstrap` without unpacking every field individually,
//! so `layout_jobs` reaches the same place `gateway`/`introspector` do with
//! no further wiring. No *production* code calls `Composition::layout_jobs`
//! yet (only the two wiring-proof tests above do) — constructing a real
//! `DiagramLayoutController`, registering it, and wrapping `layout_jobs`
//! into the closure `configure` expects is deferred to the task that wires
//! a real imported model's `LayoutGraph` into a live schema tab
//! (`specs/diagram-layout/tasks.md` task 22/23), mirroring exactly how task
//! 20 of `specs/reverse-engineering/tasks.md` wired `UndoHistoryBridge` into
//! `Bootstrap` ahead of any caller of its `commit`/`reset_to_baseline`
//! methods (`crate::bootstrap`'s own module doc, "Still open").

use std::panic;

use adapter_pg::BackgroundRuntime;
use pg_schema_core::ports::CancellationHandle;

/// Submits arbitrary, synchronous, CPU-bound layout computations
/// (`pg_schema_core::layout`'s `place_packed`/`apply_layout_mode`/
/// `reroute_incremental`, or any future entry point of the same shape) to
/// a dedicated background runtime and delivers each result via callback
/// once it genuinely finishes. See the module doc for the full design
/// rationale — which runtime this wraps and why, why
/// `tokio::task::spawn_blocking` is required, the panic policy, and what
/// "apply-when-ready" does and does not cover at this task's own scope.
pub struct LayoutJobRunner {
    runtime: BackgroundRuntime,
}

impl LayoutJobRunner {
    /// Builds the runner, starting its own dedicated background runtime —
    /// deliberately separate from any `DbGateway`/`Introspector`'s own
    /// instance (module doc: "Which background runtime this reuses, and
    /// why"). Fails only if the runtime itself cannot be built (OS
    /// resource exhaustion) — the same failure mode
    /// `BackgroundRuntime::new` itself reports.
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            runtime: BackgroundRuntime::new()?,
        })
    }

    /// Runs `compute` on this runner's own background runtime's blocking-
    /// task thread pool (module doc: "Why `tokio::task::spawn_blocking`"),
    /// returning immediately with a handle to cancel it. Unless
    /// cancellation suppresses it, `on_complete` is invoked with
    /// `compute`'s own result from inside this runner's background
    /// runtime, never on the calling thread (module doc: "What
    /// 'apply-when-ready' means at this task's own scope"). `cancel()`
    /// reliably suppresses callback delivery
    /// (`pg_schema_core::ports::CancellationHandle`'s own contract) but,
    /// for this module's `spawn_blocking`-wrapped `compute` specifically,
    /// does **not** stop the computation itself from running to completion
    /// on its own blocking-pool thread — see the module doc's
    /// "Cancellation policy" section for the full argument.
    ///
    /// If `compute` panics, `on_complete` is never invoked and the panic
    /// is re-raised where `BackgroundRuntime`'s own spawned job future is
    /// being polled, so its own documented "Panic policy" (containment,
    /// the process-wide panic hook still logging it) applies unchanged —
    /// see the module doc's "Panic policy" section for the full argument.
    #[tracing::instrument(name = "layout_jobs.submit", skip(self, compute, on_complete))]
    pub fn submit<T, F>(
        &self,
        compute: F,
        on_complete: Box<dyn FnOnce(T) + Send>,
    ) -> Box<dyn CancellationHandle>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        self.runtime.submit(
            async move {
                match tokio::task::spawn_blocking(compute).await {
                    Ok(value) => value,
                    Err(join_error) => match join_error.try_into_panic() {
                        Ok(panic_payload) => panic::resume_unwind(panic_payload),
                        Err(not_a_panic) => unreachable!(
                            "a layout job's spawn_blocking task can only ever fail via a panic \
                             in this design -- LayoutJobRunner never aborts the specific \
                             JoinHandle spawn_blocking returns (module doc): {not_a_panic}"
                        ),
                    },
                }
            },
            on_complete,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use pg_schema_core::layout::{
        LayoutGraph, LayoutNode, LayoutSnapshot, ModelChange, NodeChange, NodeKind,
        RoutedConnectorSet, apply_layout_mode, build_visibility_graph, place_packed,
        route_connector_or_fallback,
    };
    use pg_schema_core::model::EntityId;

    use super::LayoutJobRunner;

    /// Generous but bounded wait, matching `adapter-pg`'s own test
    /// convention (`runtime.rs`'s own `TEST_BOUND`): long enough that a
    /// non-flaky run never times out spuriously, short enough that a
    /// genuine hang fails the test with a diagnostic instead of hanging
    /// the whole suite (TESTING.md determinism: no test hang).
    const TEST_BOUND: Duration = Duration::from_secs(5);

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn graph_with(node_ids: &[&str], edges: &[(&str, &str)]) -> LayoutGraph {
        let mut graph = LayoutGraph::new();
        for &node_id in node_ids {
            graph
                .add_node(LayoutNode::new(
                    id(node_id),
                    format!("s.{node_id}"),
                    NodeKind::Table,
                ))
                .unwrap();
        }
        for &(from, to) in edges {
            graph.add_edge(id(from), id(to)).unwrap();
        }
        graph
    }

    // --- (a) the job genuinely runs off the calling thread -----------------

    #[test]
    fn a_submitted_job_runs_on_a_different_thread_than_the_caller() {
        let runner = LayoutJobRunner::new().unwrap();
        let calling_thread = std::thread::current().id();
        let (tx, rx) = mpsc::channel();

        let _handle = runner.submit(
            || std::thread::current().id(),
            Box::new(move |job_thread| {
                let _ = tx.send(job_thread);
            }),
        );

        let job_thread = rx.recv_timeout(TEST_BOUND).unwrap();
        assert_ne!(
            job_thread, calling_thread,
            "a layout job must run off the calling thread, not synchronously inline"
        );
    }

    // --- (c) submission itself does not block the calling thread -----------

    #[test]
    fn submission_does_not_block_the_calling_thread_while_the_job_is_still_running() {
        let runner = LayoutJobRunner::new().unwrap();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<u32>();

        // `submit` itself must already have returned control to this test
        // thread by the time execution reaches past it -- the assertions
        // below turn that already-true fact into an observed one: the job
        // is deliberately parked on `release_rx` until this test frees it,
        // so the callback provably cannot have fired yet at the point this
        // test checks for it.
        let _handle = runner.submit(
            move || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                99
            },
            Box::new(move |value| {
                let _ = done_tx.send(value);
            }),
        );

        started_rx
            .recv_timeout(TEST_BOUND)
            .expect("the job must have started running off-thread");
        assert!(
            done_rx.try_recv().is_err(),
            "the result must not be available yet -- the job is still deliberately parked, \
             proving submit() returned without waiting for completion (spec.md: 'the current \
             arrangement stays interactive')"
        );

        release_tx
            .send(())
            .expect("the job is still blocked on this channel's receiver");
        assert_eq!(
            done_rx.recv_timeout(TEST_BOUND).unwrap(),
            99,
            "once released, the real result must still arrive via the callback"
        );
    }

    // --- (b) a genuine, real result is delivered, not a stub ---------------

    #[test]
    fn place_packed_delivers_the_same_real_placement_through_the_runner_as_a_direct_call() {
        let runner = LayoutJobRunner::new().unwrap();
        let graph = graph_with(&["a", "b", "c"], &[("a", "b"), ("b", "c")]);
        let expected = place_packed(&graph);
        let (tx, rx) = mpsc::channel();

        let graph_for_job = graph.clone();
        let _handle = runner.submit(
            move || place_packed(&graph_for_job),
            Box::new(move |placement| {
                let _ = tx.send(placement);
            }),
        );

        let delivered = rx.recv_timeout(TEST_BOUND).unwrap();
        assert_eq!(
            delivered, expected,
            "the runner must deliver the real, correct Placement -- not a stub"
        );
    }

    #[test]
    fn apply_layout_mode_delivers_the_same_real_snapshot_through_the_runner_as_a_direct_call() {
        let runner = LayoutJobRunner::new().unwrap();
        let graph = graph_with(&["a", "b"], &[("a", "b")]);
        let snapshot = LayoutSnapshot::new();
        let changes = vec![ModelChange::Added(id("a")), ModelChange::Added(id("b"))];
        let expected = apply_layout_mode(&graph, &snapshot, &changes);
        let (tx, rx) = mpsc::channel();

        let graph_for_job = graph.clone();
        let snapshot_for_job = snapshot.clone();
        let changes_for_job = changes.clone();
        let _handle = runner.submit(
            move || apply_layout_mode(&graph_for_job, &snapshot_for_job, &changes_for_job),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );

        let delivered = rx.recv_timeout(TEST_BOUND).unwrap();
        assert_eq!(
            delivered, expected,
            "the runner must deliver the real, correct LayoutSnapshot -- not a stub"
        );
    }

    #[test]
    fn reroute_incremental_delivers_the_same_real_routed_set_through_the_runner_as_a_direct_call() {
        let runner = LayoutJobRunner::new().unwrap();
        let graph = graph_with(&["a", "b"], &[("a", "b")]);
        let placement = place_packed(&graph);
        let sizes = std::collections::BTreeMap::from([
            (id("a"), pg_schema_core::layout::NodeSize::new(80.0, 40.0)),
            (id("b"), pg_schema_core::layout::NodeSize::new(80.0, 40.0)),
        ]);
        let visibility_graph = build_visibility_graph(&placement, &sizes);
        let desired = vec![pg_schema_core::layout::ConnectorKey::new(id("a"), id("b"))];
        let previous: RoutedConnectorSet = RoutedConnectorSet::new();
        let changes = vec![NodeChange::Added(id("a")), NodeChange::Added(id("b"))];

        // Sanity precondition, using the real entry point the routing
        // engine itself uses: this fixture actually routes, so the
        // comparison below is over a genuinely non-empty result.
        route_connector_or_fallback(&visibility_graph, &id("a"), &id("b"))
            .expect("the fixture connector must route");

        let expected = pg_schema_core::layout::reroute_incremental(
            &desired,
            &previous,
            &visibility_graph,
            &changes,
        );
        assert!(
            !expected.is_empty(),
            "precondition: the direct call must produce a real, non-empty routed set"
        );
        let (tx, rx) = mpsc::channel();

        let desired_for_job = desired.clone();
        let previous_for_job = previous.clone();
        let graph_for_job = visibility_graph.clone();
        let changes_for_job = changes.clone();
        let _handle = runner.submit(
            move || {
                pg_schema_core::layout::reroute_incremental(
                    &desired_for_job,
                    &previous_for_job,
                    &graph_for_job,
                    &changes_for_job,
                )
            },
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );

        let delivered = rx.recv_timeout(TEST_BOUND).unwrap();
        assert_eq!(
            delivered, expected,
            "the runner must deliver the real, correct RoutedConnectorSet -- not a stub"
        );
    }

    // --- panic policy (module doc: "Panic policy") --------------------------

    #[test]
    fn a_panicking_job_never_invokes_its_callback_and_the_runner_keeps_working() {
        let runner = LayoutJobRunner::new().unwrap();
        let (tx, rx) = mpsc::channel::<()>();

        let _handle = runner.submit(
            || -> u32 { panic!("deliberate test panic exercising LayoutJobRunner's panic path") },
            Box::new(move |_| {
                let _ = tx.send(());
            }),
        );

        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "a panicking job must never invoke its callback"
        );

        // The runner itself must still be usable afterward: tokio's own
        // per-task catch_unwind must have contained the panic to that one
        // spawned task (BackgroundRuntime's own "Panic policy" doc), not
        // poisoned the runtime -- a later, unrelated job still completes
        // normally.
        let (tx2, rx2) = mpsc::channel();
        let _handle2 = runner.submit(
            || 7,
            Box::new(move |value| {
                let _ = tx2.send(value);
            }),
        );
        assert_eq!(rx2.recv_timeout(TEST_BOUND).unwrap(), 7);
    }

    // --- cancellation policy (module doc: "Cancellation policy") -----------

    #[test]
    fn cancelling_a_job_suppresses_the_callback_but_the_computation_still_completes() {
        // Mirrors `submission_does_not_block_the_calling_thread_while_the_
        // job_is_still_running`'s own gate style (deterministic channels,
        // not a timing-based wait): `compute` signals `started_tx` as its
        // first statement, then blocks on a plain `release_rx.recv()` --
        // deliberately synchronous, not `.await`-ed, so it genuinely
        // cannot resolve before this test releases it. `cancel()` is
        // called only after `started_rx` confirms `compute` is already
        // running, which makes what follows fully deterministic rather
        // than a race:
        //
        // - `compute` cannot possibly have finished yet (it is still
        //   parked on `release_rx`), so the cancellation flag
        //   `runtime.rs`'s own "Cancellation policy" describes is
        //   guaranteed to already be set before `compute` ever resolves --
        //   this is exactly that section's own Case B ordering, forced
        //   rather than raced for, the same way
        //   `cancel_that_returns_before_the_job_resolves_still_suppresses_delivery`
        //   forces it in `runtime.rs`'s own test suite.
        // - Once released, `compute` keeps running on its own
        //   blocking-pool thread regardless -- it has no cooperative yield
        //   point cancellation could interrupt (module doc: "Cancellation
        //   policy") -- and signals `computation_finished_tx` right before
        //   returning, proving it ran to completion rather than being cut
        //   short.
        // - Because the flag was already set before `compute` resolved,
        //   `on_complete` is guaranteed to be suppressed regardless of
        //   whether `abort()` additionally dropped the outer task's future
        //   outright (the module doc's likelier path here) or the
        //   post-resolution flag check caught it instead -- both paths are
        //   covered, so this assertion cannot be a false negative from a
        //   lucky scheduling order.
        let runner = LayoutJobRunner::new().unwrap();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (computation_finished_tx, computation_finished_rx) = mpsc::channel::<()>();
        let (callback_tx, callback_rx) = mpsc::channel::<u32>();

        let handle = runner.submit(
            move || {
                started_tx.send(()).unwrap();
                // Blocking, not `.await` -- see this test's own doc above.
                release_rx.recv().expect("the test still holds the sender");
                // Reached only once this test has released the gate below,
                // strictly after cancel() was already called -- proving
                // the computation itself was never interrupted by it.
                computation_finished_tx.send(()).unwrap();
                99
            },
            Box::new(move |value| {
                let _ = callback_tx.send(value);
            }),
        );

        started_rx
            .recv_timeout(TEST_BOUND)
            .expect("the computation must have started running off-thread");
        handle.cancel();
        assert!(
            callback_rx.try_recv().is_err(),
            "the callback must not have fired yet -- the computation is still deliberately \
             parked"
        );

        release_tx
            .send(())
            .expect("the computation is still blocked on this channel's receiver");
        computation_finished_rx.recv_timeout(TEST_BOUND).expect(
            "the underlying spawn_blocking computation must still run to completion even after \
             cancel() -- it has no yield point cancellation can interrupt (module doc, \
             'Cancellation policy')",
        );

        assert!(
            callback_rx.try_recv().is_err(),
            "cancel() must reliably suppress callback delivery even though the computation \
             itself kept running to completion"
        );
    }
}
