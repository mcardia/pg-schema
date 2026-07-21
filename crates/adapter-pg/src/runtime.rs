//! `BackgroundRuntime`: the dedicated tokio runtime and job-submission
//! bridge this crate's future `DbGateway` implementation (tasks 14-16)
//! spawns its `tokio-postgres` work on (ADR-006's "background tokio
//! runtime"; plan.md: "the db adapter wraps `tokio-postgres`... on the
//! dedicated background tokio runtime").
//!
//! This module owns no PostgreSQL-specific code at all: no
//! `tokio-postgres`, no `ConnectionFailure`, no `DbGateway` impl. It is
//! exactly the runtime bootstrap and channel-bridge *skeleton* task 13
//! scopes — a place to spawn an arbitrary `Future` and get back a
//! [`CancellationHandle`] plus a later callback invocation, generic over
//! the future's output type. Tasks 14-16 build `test_connection`,
//! `open_session`, and `disconnect` on top of [`BackgroundRuntime::submit`]
//! by supplying the actual `tokio-postgres` futures and the domain
//! `Result<TestOutcome, ConnectionFailure>` / `Result<Box<dyn DbSession>,
//! ConnectionFailure>` output types the port's callback aliases already fix
//! (`pg_schema_core::ports::db_gateway`).
//!
//! ## Why a multi-thread runtime, not a current-thread one
//!
//! `adapter-secrets`'s `Oo7SecretStore` (task 12) owns a *current-thread*
//! runtime, because that adapter only ever bridges one synchronous port
//! call to one `await`-ed `oo7` future at a time — a single worker thread
//! is exactly enough concurrency, and the extra threads a multi-thread
//! runtime provides would sit idle (see `adapter_secrets::secret_store`'s
//! module doc, "Sync-over-async").
//!
//! `DbGateway` is the opposite shape: every operation is fire-and-forget
//! (`db_gateway`'s own module doc), so several `test_connection`/
//! `open_session` attempts, and any live session's own background work, are
//! all in flight on this runtime *at once* by design. ADR-006 names this
//! explicitly as a decision driver — "concurrent multi-connection work
//! (parallel introspection queries) is natural" — and its Consequences
//! section counts it as a positive: "parallel introspection queries speed
//! up reverse engineering of large databases." A current-thread runtime
//! would serialize exactly the work ADR-006 chose `tokio-postgres` to
//! parallelize, so [`BackgroundRuntime`] uses
//! `tokio::runtime::Builder::new_multi_thread`, confined entirely to its own
//! worker thread pool per ADR-006's "the tokio runtime lives in a dedicated
//! worker thread pool" consequence. `new_multi_thread` is also the simpler
//! construction here (KISS): no manual thread-plus-current-thread-runtime
//! plumbing is needed, since the multi-thread flavor already *is* "a
//! runtime confined to background threads," built in one call.
//!
//! ## Shutdown semantics: bounded, then forced
//!
//! Dropping a `tokio::runtime::Runtime` directly (its own ordinary `Drop`
//! impl) blocks the dropping thread until every spawned task and blocking
//! operation finishes on its own — with no bound, a task that never
//! completes (a wedged network read, a cancelled-but-not-yet-aborted job)
//! hangs that drop forever. That is unacceptable for a type embedded in a
//! desktop app's composition root, and doubly so in this crate's own test
//! suite (TESTING.md determinism: no test hang).
//!
//! [`BackgroundRuntime`] instead stores its `Runtime` in an `Option` so its
//! own `Drop` impl can `take` it and call the *consuming*
//! `Runtime::shutdown_timeout` rather than letting the inner `Runtime`'s own
//! destructor run: every task still running is given up to
//! `shutdown_timeout` (a field, defaulted by [`BackgroundRuntime::new`] to
//! [`DEFAULT_SHUTDOWN_TIMEOUT`], overridable via
//! [`BackgroundRuntime::with_shutdown_timeout`] for tests that want a
//! tighter bound) to finish gracefully; whatever has not finished by then is
//! forcibly aborted so the call returns regardless. No worker thread is ever
//! left detached: `shutdown_timeout` blocks until every worker thread has
//! actually joined, one way or the other.
//!
//! ## Callback delivery thread — and the `block_on` hazard
//!
//! A job's `on_complete` callback runs *inside the spawned task itself*,
//! i.e. on whichever of this runtime's own worker threads happens to be
//! polling that task to completion — never on the thread that called
//! [`BackgroundRuntime::submit`]. ADR-006's "two event loops must never
//! entangle" rule means this is never the Qt thread either way (task 17
//! marshals across via cxx-qt queued signals before anything here touches
//! QML); this doc fixes the *specific* thread only so later tasks can reason
//! about it precisely rather than guessing.
//!
//! This has one sharp edge future callers must respect: the callback runs
//! from *inside a live tokio runtime context* (this runtime's own).
//! `adapter-secrets`'s `Oo7SecretStore` bridges its own port synchronously
//! via `Runtime::block_on`, and `block_on` panics ("Cannot start a runtime
//! from within a runtime") if the calling thread is already inside any
//! tokio runtime's context — including this one. So no `on_complete`
//! callback built on top of this bridge (tasks 14-17) may call
//! `Oo7SecretStore` (or anything else that blocks on its own runtime) from
//! inside the callback body. `db_gateway`'s own "Credential channel" section
//! already forbids `DbGateway` from calling into `SecretStore` at all, for
//! an unrelated reason (no adapter-to-adapter dependency); this note records
//! the *mechanical* reason such a call would additionally panic, for
//! whoever eventually wires task 17's UI bridge callbacks.
//!
//! A related hazard runs the other direction: dropping this
//! [`BackgroundRuntime`] itself — running its `Drop` impl below, which calls
//! the blocking, consuming `Runtime::shutdown_timeout` — from a thread that
//! is, at that moment, executing inside this very runtime's own async
//! context (a job or an `on_complete` callback that happens to hold, and
//! release, the last owning reference to whatever embeds this runtime) also
//! panics: tokio refuses to drop/shut down a runtime from within its own
//! async context ("Cannot drop a runtime in a context where blocking is not
//! allowed"). This crate's own tests never do this (each test owns and
//! drops its `BackgroundRuntime` from the test's plain, non-async, calling
//! thread); the intended production ownership — a `BackgroundRuntime`
//! embedded in the `DbGateway` implementation, held by a QObject living on
//! the Qt thread (tasks 17/20) — drops it from the Qt thread as well, never
//! from one of its own worker threads. Keep it that way: a job or callback
//! built on this bridge must never end up being the one that drops the
//! last reference to whatever owns this runtime.
//!
//! ## Cancellation policy
//!
//! [`BackgroundRuntime::submit`] returns a [`CancellationHandle`] backed by
//! an `Arc<AtomicBool>` flag plus the spawned task's own
//! `tokio::task::AbortHandle`. `cancel()` does both: it sets the flag
//! (idempotent — setting an already-`true` `AtomicBool` is a no-op by
//! construction) and calls `AbortHandle::abort()`, which tokio guarantees is
//! *also* a no-op once the task has already finished (`CancellationHandle`'s
//! own doc: "cancelling an operation that has already completed... is a
//! no-op"). Aborting a still-running task drops its future in place at its
//! next scheduling point — including one simply awaiting a channel or
//! `pending()` with no active timer — which is what makes cancellation real
//! here rather than advisory: whatever the future was holding (a drop-probe,
//! a future connection, an in-progress query) is released exactly when a
//! normal drop would release it.
//!
//! `abort()` alone is not sufficient, though: it can only interrupt a task
//! that is genuinely suspended at a yield point, never a task whose current
//! poll is already synchronously running — including the ordinary,
//! no-further-`.await` stretch from `job` resolving to `on_complete` being
//! invoked. So, right before invoking `on_complete`, the spawned task checks
//! the same flag one last time and skips the callback entirely if it is
//! set. That single, plain `AtomicBool` check is enough on its own to
//! satisfy [`CancellationHandle::cancel`]'s own documented boundary — no
//! lock, tri-state, or other mutual-exclusion primitive is needed, and an
//! earlier revision of this doc that reached for one was based on a
//! mistaken reading of where the check sits relative to the job's own
//! completion (below states the argument in full so it is not re-litigated
//! by a future reader).
//!
//! The check happens *after* `job` has already resolved, with nothing
//! between the two but this one comparison — no further `.await`, no
//! further yield point either side could land in. That positioning is what
//! makes the argument work: an observed `false` does not merely mean
//! "`cancel()` had not stored `true` *yet*" in some vague sense — it means
//! the job's own completion (the moment `job.await` resolved, which is
//! strictly *before* this check runs) also happened before `cancel()`'s
//! store, since the check and the store are the two operations actually
//! being ordered. `SeqCst` gives every pair of operations on the same
//! atomic a definite total order, and only two exist here:
//!
//! - The job's load is ordered before `cancel()`'s store. The load observes
//!   `false`. Because the load happens immediately after — and only after —
//!   the job resolved, this ordering places the job's *completion* before
//!   the moment the adapter noticed the cancellation flag — `SeqCst` orders
//!   these two operations against each other, not against wall-clock time,
//!   so that is the precise claim it supports, exactly the boundary
//!   `db_gateway.rs:48-51` itself states ("the operation had already
//!   reached its outcome before the adapter noticed the cancellation
//!   flag"), not a claim about when the caller's `cancel()` call itself ran
//!   in real time. This is exactly [`CancellationHandle::cancel`]'s own
//!   documented **Case A** ("cancelling an operation that has already
//!   completed... is a no-op") — delivering the result here is correct,
//!   not a leak.
//! - `cancel()`'s store is ordered before the job's load. The load observes
//!   `true` and suppresses the callback. This is **Case B** — `cancel()`
//!   was called (and may already have returned) before the job resolved,
//!   and the port's own contract ("with no race excusing it") requires
//!   suppression here, which this ordering delivers.
//!
//! There is no third ordering `SeqCst` could produce between these two
//! operations, so every possible run lands in Case A or Case B, never in
//! neither — the plain flag, positioned exactly where it already is,
//! already satisfies the mandatory half of the port's cancellation
//! contract with no further mechanism required. `runtime.rs`'s own
//! `cancel_that_returns_before_the_job_resolves_still_suppresses_delivery`
//! pins Case B specifically, deterministically, by forcing that ordering
//! rather than racing for it (its own doc has the construction) — it is a
//! guarantee-pinning test against future refactors of this bridge, not a
//! regression test against a bug that was ever actually present here.
//!
//! This suppression only ever discards the callback invocation — it does
//! not, by itself, release anything `O` might own beyond what dropping `O`
//! already does. `db_gateway`'s contract additionally requires that a
//! cancelled `open_session` whose connection completes anyway must still be
//! *closed*, not merely left leaking a live server-side connection. This
//! bridge offers exactly one lever for that, and it is a real one: dropping
//! `outcome` (hence dropping `O`) the instant cancellation is observed, so
//! whatever `O`'s own `Drop` impl does runs right there. `gateway::session::PgSession`
//! (task 16) is exactly this: its `Drop` tears down its underlying
//! `tokio-postgres` client and satisfies the port's contract through
//! exactly this path — no further code is needed in this bridge for that
//! to work, since closing a `tokio-postgres` connection is already an
//! ordinary, synchronous `Drop` operation, not something requiring a
//! further `await`.
//!
//! `submit`'s signature is deliberately **not** reshaped to give `job` a way
//! to observe `cancelled` from inside its own body before returning (e.g. by
//! threading a cancellation token into a `job: impl FnOnce(Token) -> F`
//! closure instead of a plain `F`): `cancelled`/`cancelled_in_job` are minted
//! *inside* `submit`, strictly after the caller has already constructed
//! `job`, so today's `job` genuinely has no such lever, only the `Drop`-based
//! one above. Cascade stage 2 (task 13 review) confirmed the port's contract
//! is already satisfiable through `DbSession::Drop` alone, so reshaping
//! `submit` now would be speculative API surface ahead of any demonstrated
//! need (YAGNI). Revisit only if task 16 discovers that dropping `O` is
//! genuinely insufficient — e.g. a close that must itself run as a further
//! `await` this bridge's `Drop`-only path cannot express.
//!
//! ## Panic policy
//!
//! If `job` (or `on_complete` itself) panics while being polled, tokio's own
//! per-task `catch_unwind` contains the unwind to that one spawned task: the
//! panic never propagates to, or poisons, the runtime or any other job — an
//! unrelated job submitted right after still completes normally. But the
//! spawned task's own tail code — the cancellation check and the
//! `on_complete` call — never runs once the poll has unwound, so a
//! panicking job's completion callback simply never fires; this bridge does
//! not, and cannot, synthesize a placeholder or error outcome to hand it
//! instead, since `submit` is generic over `O` and has no way to construct
//! a meaningful value of a type it does not otherwise know how to build.
//!
//! The panic itself is not lost, though: `crates/app`'s
//! `telemetry::install_panic_hook` (`crates/app/src/telemetry.rs`) installs
//! a process-wide panic hook that logs every panic (location and message)
//! via `tracing::error!` before delegating to the previously installed
//! hook — and it does this regardless of whether the panic is subsequently
//! caught by a `catch_unwind` somewhere else in the process, which is
//! exactly how tokio contains a task's panic into a `JoinError` internally.
//! So in the wired application, a panicking job is captured in the
//! structured log at `ERROR`, even though this bridge performs no logging
//! of its own for that case and the caller-visible operation still hangs
//! with no completion. Mapping a panic to a proper domain-error callback
//! outcome (so `on_complete` still fires, with an `Err(...)`) is deliberately
//! left to tasks 14-16, which own the concrete `Result<_, ConnectionFailure>`
//! output types this generic bridge cannot construct on their behalf.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pg_schema_core::ports::CancellationHandle;
use tracing::Instrument;

/// How long [`BackgroundRuntime::new`]'s default configuration waits, on
/// drop, for in-flight jobs to finish gracefully before forcing them to
/// abort (module doc: "Shutdown semantics"). Generous enough that an
/// ordinary in-flight query or connect attempt finishes on its own; far
/// short of "hangs the app on quit".
const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// The dedicated background tokio runtime plus job-submission bridge. See
/// the module doc for the runtime-flavor, shutdown, callback-thread, and
/// cancellation decisions.
pub struct BackgroundRuntime {
    /// `Option` so `Drop` can `take` it and call the consuming
    /// `shutdown_timeout` instead of letting `Runtime`'s own unbounded
    /// `Drop` run (module doc: "Shutdown semantics").
    runtime: Option<tokio::runtime::Runtime>,
    shutdown_timeout: Duration,
}

impl BackgroundRuntime {
    /// Builds and starts the background runtime with
    /// [`DEFAULT_SHUTDOWN_TIMEOUT`]. Fails only if the OS refuses the
    /// worker threads the runtime needs (resource exhaustion) — the same
    /// failure mode `tokio::runtime::Builder::build` itself reports.
    pub fn new() -> std::io::Result<Self> {
        Self::with_shutdown_timeout(DEFAULT_SHUTDOWN_TIMEOUT)
    }

    /// Builds and starts the background runtime with an explicit
    /// `shutdown_timeout`, for callers (tests, mainly) that want a tighter
    /// bound than [`DEFAULT_SHUTDOWN_TIMEOUT`] on how long `Drop` may block.
    pub fn with_shutdown_timeout(shutdown_timeout: Duration) -> std::io::Result<Self> {
        // `enable_all()` turns on the IO and time drivers task 14's
        // `tokio-postgres` + `rustls` gateway needs (TCP dial, connect
        // timeout, TLS negotiation reads) -- task 13 needed only the
        // scheduler itself (this module's own "Why a multi-thread runtime,
        // not a current-thread one" section), so it built the runtime
        // without either driver running.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        tracing::info!("background runtime started");
        Ok(Self {
            runtime: Some(runtime),
            shutdown_timeout,
        })
    }

    /// Spawns `job` on this runtime and returns immediately with a handle to
    /// cancel it. Unless cancellation suppresses it (module doc:
    /// "Cancellation policy"), `on_complete` is invoked with the job's
    /// output from inside the spawned task itself once `job` resolves
    /// (module doc: "Callback delivery thread").
    ///
    /// The span this `#[tracing::instrument]` creates for this call is
    /// carried onto the spawned job itself (via [`tracing::Instrument`]),
    /// not just entered for this synchronous call's own duration: the span
    /// stays open for as long as the spawned task holds its own clone, so
    /// its completion/cancellation `tracing::debug!` events land nested
    /// inside it, and the span only closes (recording the full
    /// submit-to-completion duration) once that job finishes — per
    /// `docs/standards/logging-errors.md`'s "every background job runs
    /// inside a span... span close records duration" rule.
    #[tracing::instrument(name = "runtime.submit", skip(self, job, on_complete))]
    pub fn submit<F, O>(
        &self,
        job: F,
        on_complete: Box<dyn FnOnce(O) + Send>,
    ) -> Box<dyn CancellationHandle>
    where
        F: Future<Output = O> + Send + 'static,
        O: Send + 'static,
    {
        let runtime = self.runtime.as_ref().expect(
            "submit is only ever reachable through a live &self borrow, which cannot coexist \
             with the &mut self borrow Drop needs in order to take the runtime out",
        );

        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_in_job = Arc::clone(&cancelled);

        // Carries this call's own "runtime.submit" span onto the spawned
        // job (see this method's doc): the clone kept alive inside the
        // instrumented future is what keeps the span open past `submit`'s
        // own return, so the events below are nested inside it and its
        // eventual close reflects the job's full run, not just this call.
        let job_span = tracing::Span::current();
        let join_handle = runtime.spawn(
            async move {
                let outcome = job.await;
                if cancelled_in_job.load(Ordering::SeqCst) {
                    tracing::debug!(
                        "background job resolved after cancellation; callback suppressed"
                    );
                    return;
                }
                tracing::debug!("background job completed; invoking callback");
                on_complete(outcome);
            }
            .instrument(job_span),
        );

        Box::new(RuntimeCancellationHandle {
            cancelled,
            abort_handle: join_handle.abort_handle(),
        })
    }
}

impl Drop for BackgroundRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            tracing::info!(
                timeout_secs = self.shutdown_timeout.as_secs_f64(),
                "shutting down background runtime"
            );
            runtime.shutdown_timeout(self.shutdown_timeout);
            tracing::info!("background runtime shut down");
        }
    }
}

/// The [`CancellationHandle`] [`BackgroundRuntime::submit`] returns. See the
/// module doc's "Cancellation policy" section.
struct RuntimeCancellationHandle {
    cancelled: Arc<AtomicBool>,
    abort_handle: tokio::task::AbortHandle,
}

impl CancellationHandle for RuntimeCancellationHandle {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.abort_handle.abort();
        tracing::debug!("background job cancellation requested");
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::mpsc;

    use tracing_subscriber::prelude::*;

    /// A guard whose `Drop` reports through `tx` — the "drop probe" that
    /// turns "the cancelled future was actually dropped" into an observed
    /// fact rather than an assumption.
    struct DropProbe(mpsc::Sender<()>);

    impl Drop for DropProbe {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    /// Generous but bounded wait used throughout: long enough that a
    /// non-flaky CI run never times out spuriously, short enough that a
    /// genuine hang fails the test instead of the test suite itself hanging
    /// (TESTING.md determinism: no test hang).
    const TEST_BOUND: Duration = Duration::from_secs(5);

    #[test]
    fn runtime_starts_and_a_submitted_job_completes_with_its_result() {
        let runtime = BackgroundRuntime::new().unwrap();
        let (tx, rx) = mpsc::channel();

        let _handle = runtime.submit(
            async { 40 + 2 },
            Box::new(move |value| {
                let _ = tx.send(value);
            }),
        );

        assert_eq!(rx.recv_timeout(TEST_BOUND).unwrap(), 42);
    }

    #[test]
    fn cancel_before_completion_drops_the_future_and_suppresses_the_callback() {
        let runtime = BackgroundRuntime::new().unwrap();
        let (drop_tx, drop_rx) = mpsc::channel();
        let (called_tx, called_rx) = mpsc::channel::<()>();
        let probe = DropProbe(drop_tx);

        let handle = runtime.submit(
            async move {
                // Moves `probe` in; never resolves on its own, so the only
                // way this future goes away is cancellation dropping it.
                let _probe = probe;
                std::future::pending::<()>().await;
            },
            Box::new(move |()| {
                let _ = called_tx.send(());
            }),
        );

        handle.cancel();

        drop_rx
            .recv_timeout(TEST_BOUND)
            .expect("cancelling must drop the in-flight future promptly");
        assert!(handle.is_cancelled());
        assert!(
            called_rx.try_recv().is_err(),
            "a cancelled job must never invoke its callback"
        );
    }

    #[test]
    fn cancel_that_returns_before_the_job_resolves_still_suppresses_delivery() {
        // A guarantee-pinning test, not a regression test: it does not
        // demonstrate a fix for a bug this bridge ever actually had (the
        // plain `AtomicBool` check in `submit`, positioned immediately
        // after `job` resolves with no further yield point in between,
        // already satisfies this deterministically -- module doc,
        // "Cancellation policy", has the full ordering argument). What it
        // pins down is `db_gateway.rs`'s cancellation-contract bullet 3
        // ("with no race excusing it... no caller will ever receive that
        // session to close it directly") against a future refactor of
        // this bridge, at this bridge's own layer, deterministically --
        // rather than through a gateway-level fixture that can never pin
        // which side of the race a given run lands on.
        //
        // The job below blocks on a *plain* `std::sync::mpsc::recv()` --
        // deliberately not a `.await` -- so it is genuinely, provably not
        // suspended at any tokio-visible yield point while it waits:
        // `AbortHandle::abort()` can only take effect the next time a
        // task's poll *returns* (module doc: "Cancellation policy" -- "at
        // its next scheduling point"), and a task blocked inside a
        // synchronous call never returns from its current poll until that
        // call does. So `cancel()`, called while the job is parked here,
        // cannot rely on `abort()` to prevent delivery at all: this test
        // is specifically constructed to make the flag/state check the
        // *only* possible defense, closing off the "abort() happened to
        // catch it" escape hatch that would otherwise leave this
        // ambiguous.
        //
        // That guarantee only holds once the job is actually *inside* the
        // blocking recv -- `submit`'s own task is spawned onto the runtime
        // and does not necessarily get its first poll before this test
        // thread reaches `handle.cancel()`; if `cancel()`'s `abort()` lands
        // while the task is merely *queued*, tokio drops it before it is
        // ever polled at all, satisfying this test's assertions without
        // the flag check running even once -- passing through the exact
        // escape hatch the paragraph above claims is closed, for the wrong
        // reason (mutation-confirmed: see the test's own doc note below).
        // A start-gate closes it: the job signals `started_tx` as its
        // first statement, and this test waits for that signal before
        // calling `cancel()` -- by the time it does, the job is
        // provably inside the blocking recv, not merely queued, so
        // `abort()` provably cannot take effect and the flag really is
        // the only defense.
        //
        // Ordering is forced, not raced: this thread waits for `started`,
        // calls `cancel()`, *then* unblocks the job. `cancel()` returning
        // before the job ever resolves is exactly bullet 3's Case B
        // (`CancellationHandle::cancel`'s own doc: "an operation that...
        // completes *after this call* must be closed by the
        // implementation itself") -- as opposed to Case A ("cancelling an
        // operation that has already completed... is a no-op"), which
        // this test does not exercise.
        //
        // The blocking recv also pins one of this `BackgroundRuntime`'s
        // worker threads for as long as the job waits on it -- harmless
        // here (nothing else this test needs runs on the runtime before
        // `release_tx.send` unblocks it, and drop order is unaffected on
        // any panicking path), but not a pattern to copy into a test that
        // submits more than one job: a second job could starve behind
        // this one on a runtime with few enough worker threads.
        let runtime = BackgroundRuntime::new().unwrap();
        let (drop_tx, drop_rx) = mpsc::channel();
        let (called_tx, called_rx) = mpsc::channel::<()>();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let probe = DropProbe(drop_tx);

        let handle = runtime.submit(
            async move {
                // Signals that this job is now inside the poll that will
                // block on `release_rx` -- see this test's own doc above.
                let _ = started_tx.send(());
                // Blocking, not `.await` -- see this test's own doc above.
                release_rx.recv().expect("the test still holds the sender");
                probe
            },
            Box::new(move |_probe| {
                let _ = called_tx.send(());
            }),
        );

        started_rx
            .recv_timeout(TEST_BOUND)
            .expect("the job was polled and reached its blocking wait");
        handle.cancel();
        assert!(handle.is_cancelled());

        // Only now does the job's blocking call return, letting it run to
        // completion -- strictly after `cancel()` already returned.
        release_tx
            .send(())
            .expect("the job is still blocked on this channel's receiver");

        drop_rx.recv_timeout(TEST_BOUND).expect(
            "the adapter itself must drop the outcome once cancel() had already returned before \
             the job resolved -- bullet 3's self-close guarantee",
        );
        assert!(
            called_rx.try_recv().is_err(),
            "the callback must never fire once cancel() had already returned before the job \
             resolved"
        );
    }

    #[test]
    fn cancel_is_idempotent() {
        let runtime = BackgroundRuntime::new().unwrap();
        let (drop_tx, drop_rx) = mpsc::channel();
        let probe = DropProbe(drop_tx);

        let handle = runtime.submit(
            async move {
                let _probe = probe;
                std::future::pending::<()>().await;
            },
            Box::new(|()| {}),
        );

        handle.cancel();
        handle.cancel();

        drop_rx.recv_timeout(TEST_BOUND).unwrap();
        assert!(handle.is_cancelled());
    }

    #[test]
    fn cancel_after_completion_is_a_no_op() {
        let runtime = BackgroundRuntime::new().unwrap();
        let (tx, rx) = mpsc::channel();

        let handle = runtime.submit(
            async { 7 },
            Box::new(move |value| {
                let _ = tx.send(value);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            7,
            "the callback must have already delivered its result before cancel is attempted"
        );

        // Must not panic, and must not retract the already-delivered result.
        handle.cancel();
        assert!(handle.is_cancelled());
    }

    #[test]
    fn many_concurrent_jobs_all_complete() {
        let runtime = BackgroundRuntime::new().unwrap();
        let (tx, rx) = mpsc::channel();
        let job_count = 64;

        let _handles: Vec<_> = (0..job_count)
            .map(|i| {
                let tx = tx.clone();
                runtime.submit(
                    async move { i },
                    Box::new(move |value| {
                        let _ = tx.send(value);
                    }),
                )
            })
            .collect();
        drop(tx);

        let mut results: Vec<i32> = (0..job_count)
            .map(|_| rx.recv_timeout(TEST_BOUND).unwrap())
            .collect();
        results.sort_unstable();

        assert_eq!(results, (0..job_count).collect::<Vec<_>>());
    }

    #[test]
    fn drop_with_a_job_in_flight_shuts_down_within_the_bound() {
        let tight_bound = Duration::from_millis(200);
        let runtime = BackgroundRuntime::with_shutdown_timeout(tight_bound).unwrap();
        let (drop_tx, drop_rx) = mpsc::channel();
        let probe = DropProbe(drop_tx);

        let _handle = runtime.submit(
            async move {
                // Never resolves on its own: only the bounded shutdown (not
                // cancellation, which is deliberately never called here)
                // reclaims this future.
                let _probe = probe;
                std::future::pending::<()>().await;
            },
            Box::new(|()| {}),
        );

        let started = std::time::Instant::now();
        drop(runtime);
        let elapsed = started.elapsed();

        assert!(
            elapsed < TEST_BOUND,
            "drop must not hang waiting on an in-flight job: took {elapsed:?}",
        );
        assert!(
            drop_rx.try_recv().is_ok(),
            "the forced shutdown must have dropped the in-flight future"
        );
    }

    /// An in-process `Write`r so a subscriber under test can be asserted
    /// against without touching the filesystem or stdio — mirrors
    /// `crates/app/src/telemetry.rs`'s own test-only `SharedBuffer`.
    /// Cloning shares the same backing buffer, which is what `MakeWriter`'s
    /// blanket impl over `Fn() -> W` needs.
    #[derive(Clone, Default)]
    struct SharedBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn contents(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl io::Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn submitted_job_runs_inside_the_submit_span_and_its_close_records_a_duration() {
        // This is the one test in this crate's test binary allowed to
        // install a process-global `tracing` subscriber
        // (`set_global_default` only ever succeeds once per process) —
        // mirrors `crates/app/src/telemetry.rs`'s own "only one test calls
        // the real global-install path" constraint. A *thread-local*
        // `tracing::subscriber::with_default` would not prove anything
        // here: the job below is polled on one of `BackgroundRuntime`'s own
        // worker threads, which never entered that thread-local scope, so
        // only a process-global default is visible there too — exactly the
        // cross-thread propagation this test exists to verify.
        let buf = SharedBuffer::default();
        let layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE)
            .with_writer({
                let buf = buf.clone();
                move || buf.clone()
            });
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::set_global_default(subscriber)
            .expect("this must be the only test in this binary installing a global subscriber");

        let runtime = BackgroundRuntime::new().unwrap();
        let (tx, rx) = mpsc::channel();

        let _handle = runtime.submit(
            async { 42 },
            Box::new(move |value| {
                let _ = tx.send(value);
            }),
        );

        assert_eq!(rx.recv_timeout(TEST_BOUND).unwrap(), 42);

        // Drops this test's own clone of the job span (held by the spawned
        // task, which has already finished by the `recv_timeout` above);
        // once every clone is gone the span closes and its duration is
        // recorded.
        drop(runtime);

        let contents = buf.contents();
        assert!(
            contents.contains("runtime.submit"),
            "the job's own events must be nested inside the submit span: {contents}"
        );
        assert!(
            contents.contains("background job completed"),
            "the completion event must be present: {contents}"
        );
        assert!(
            contents.contains("close"),
            "the span must eventually close and record a duration: {contents}"
        );
    }
}
