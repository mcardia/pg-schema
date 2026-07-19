//! The panic->domain-error mapping policy `runtime.rs`'s own "Panic policy"
//! section deliberately leaves to tasks 14-16: a `BackgroundRuntime` job
//! that panics never invokes its `on_complete` callback at all (tokio's
//! per-task `catch_unwind` contains the unwind, but nothing downstream of
//! it can construct a meaningful `Result<_, ConnectionFailure>` on the
//! job's behalf -- `submit` is generic over the job's output type). This
//! module makes `on_complete` fire anyway, with a documented fallback
//! outcome, by containing a panic *before* it ever reaches
//! `BackgroundRuntime::submit`'s own job-execution code.
//!
//! [`panic_safe`] runs `job` on its own nested task (`tokio::spawn`), whose
//! `JoinHandle` tokio itself already reports a panic through as
//! `Err(JoinError)` rather than an unwind -- exactly the
//! "`JoinError`-observing wrapper" the task's own module doc calls for.
//! The nested task is wrapped in [`AbortOnDrop`] so that cancelling the
//! *outer* `BackgroundRuntime` job (which drops this future in place, per
//! `runtime.rs`'s own cancellation policy) aborts the inner task too,
//! rather than leaving it running, detached, to its own natural
//! completion -- this wrapper does not weaken cancellation's promptness
//! (`runtime.rs`'s "Cancellation policy" section; `gateway.rs`'s own
//! cancellation tests exercise this end to end).

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::task::{JoinError, JoinHandle};

/// Aborts the wrapped task when dropped -- see this module's doc for why
/// that keeps cancellation's promptness intact even though `job` now runs
/// on its own, separately spawned task.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T> Future for AbortOnDrop<T> {
    type Output = Result<T, JoinError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx)
    }
}

/// Runs `job` so that a panic inside it still resolves this future -- with
/// `fallback()`'s value -- instead of unwinding past the point where
/// `BackgroundRuntime::submit` would otherwise have invoked `on_complete`.
/// `fallback` is only ever called on the panic path, never eagerly.
///
/// The `Err(JoinError)` arm below is only ever reached by a genuine panic
/// in `job`, never by this future's own cancellation: the only thing that
/// ever aborts the nested task is [`AbortOnDrop`]'s own `Drop`, which by
/// construction cannot run while this `match ... .await` is still being
/// polled toward a normal `Ready` value -- a caller that drops the
/// `panic_safe(...)` future before it resolves never reaches this match at
/// all (module doc).
pub(crate) async fn panic_safe<O, F>(job: F, fallback: impl FnOnce() -> O) -> O
where
    F: Future<Output = O> + Send + 'static,
    O: Send + 'static,
{
    match AbortOnDrop(tokio::spawn(job)).await {
        Ok(outcome) => outcome,
        Err(join_error) => {
            tracing::error!(
                error = %join_error,
                "gateway job panicked; delivering the documented fallback outcome instead of a \
                 silently suppressed callback"
            );
            fallback()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::sync::mpsc;
    use std::task::Poll;
    use std::time::Duration;

    use super::panic_safe;

    /// A guard whose `Drop` reports through `tx` -- mirrors
    /// `runtime.rs`'s own `DropProbe` test pattern, here proving the nested
    /// task is actually torn down, not merely detached, when this future is
    /// dropped early.
    struct DropProbe(mpsc::Sender<()>);

    impl Drop for DropProbe {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    const TEST_BOUND: Duration = Duration::from_secs(5);

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn a_job_that_completes_normally_returns_its_own_output() {
        let rt = runtime();

        let outcome = rt.block_on(panic_safe(async { 42 }, || 0));

        assert_eq!(outcome, 42);
    }

    #[test]
    fn a_job_that_panics_returns_the_fallback_instead_of_propagating() {
        let rt = runtime();

        let outcome = rt.block_on(panic_safe(
            async {
                panic!("deliberate panic exercising the fallback path");
                #[allow(unreachable_code)]
                0
            },
            || -1,
        ));

        assert_eq!(
            outcome, -1,
            "a panicking job must report the fallback value"
        );
    }

    #[test]
    fn dropping_the_wrapper_before_it_resolves_aborts_the_nested_task() {
        let rt = runtime();
        let (tx, rx) = mpsc::channel();
        let probe = DropProbe(tx);

        rt.block_on(async {
            let wrapped = panic_safe(
                async move {
                    // Moves `probe` in; never resolves on its own, so the
                    // only way it goes away is this future being dropped.
                    let _probe = probe;
                    std::future::pending::<()>().await
                },
                || (),
            );
            // Poll it once so the nested task actually gets spawned, then
            // drop it immediately -- proving the abort-on-drop path, not
            // just "never started".
            tokio::pin!(wrapped);
            std::future::poll_fn(|cx| {
                let _ = wrapped.as_mut().poll(cx);
                Poll::Ready(())
            })
            .await;
        });

        rx.recv_timeout(TEST_BOUND)
            .expect("dropping the wrapper must abort, and thus drop, the nested job promptly");
    }
}
