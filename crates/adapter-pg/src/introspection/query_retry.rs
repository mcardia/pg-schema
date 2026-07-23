//! A shared single-retry wrapper around `Client::query`, used at every
//! catalog-query call site across this crate's introspection modules
//! (task 15, `specs/reverse-engineering/tasks.md:24`'s own "single retry
//! on transient errors" line) -- see `super`'s own module doc ("Degraded
//! paths") for how this fits alongside the privilege-denial finding this
//! same task investigated.
//!
//! ## Why one shared helper, not eleven duplicated retry loops
//!
//! Before this task, every `discover` in this crate matched
//! `client.query(...).await` directly, mapping any `Err` straight to
//! `IntrospectionFailure::ConnectionLost` (`super`'s own module doc,
//! "Degraded paths": "every discover... reports connection failures on
//! any query... uniformly as ConnectionLost"). [`query_with_retry`]
//! replaces that direct `client.query` call at every one of this crate's
//! ~26 query call sites (`introspection.rs`'s own two, plus every
//! entity-kind query module) with a drop-in function of the identical
//! `Result<Vec<Row>, tokio_postgres::Error>` shape -- every existing
//! `match ... { Ok(rows) => ..., Err(source) => ... }` arm downstream of
//! the call needed no change at all, only the one line invoking the
//! query itself.
//!
//! ## Classifying "transient": grounded in real PostgreSQL SQLSTATE
//! classes, live-verified
//!
//! [`is_transient_sqlstate`] treats exactly these SQLSTATE codes as worth
//! a single retry -- every one a documented PostgreSQL condition that can
//! resolve on its own between one attempt and the next, for a
//! *read-only*, single-statement `pg_catalog` query (no multi-statement
//! transaction, no writes, so even a "completion unknown" outcome is
//! always safe to just re-run):
//!
//! | Class | Codes | Why transient |
//! |---|---|---|
//! | `40` Transaction Rollback | `T_R_SERIALIZATION_FAILURE` (40001), `T_R_DEADLOCK_DETECTED` (40P01), `T_R_STATEMENT_COMPLETION_UNKNOWN` (40003) | PostgreSQL's own documented retry guidance for these codes; safe to re-run since this crate issues no writes |
//! | `53` Insufficient Resources | `INSUFFICIENT_RESOURCES`, `DISK_FULL`, `OUT_OF_MEMORY`, `TOO_MANY_CONNECTIONS`, `CONFIGURATION_LIMIT_EXCEEDED` | Momentary server-side resource pressure |
//! | `55P03` `LOCK_NOT_AVAILABLE` | -- | A `lock_timeout`-bounded wait that expired; live-checked below to *not* actually apply to this crate's own queries, kept anyway as defense in depth |
//! | `57014` `QUERY_CANCELED` | -- | `statement_timeout` expiry -- the class this task live-verified directly (below) |
//! | `57P03` `CANNOT_CONNECT_NOW` | -- | Server temporarily refusing new work (startup/hot standby); kept defensively even though it realistically fires at connection time, not mid-query on an already-open session |
//!
//! Every other SQLSTATE -- notably `42501` `INSUFFICIENT_PRIVILEGE` and
//! any Class `08` connection-exception code (`CONNECTION_EXCEPTION`,
//! `CONNECTION_FAILURE`, ...), `ADMIN_SHUTDOWN` (57P01), `CRASH_SHUTDOWN`
//! (57P02) -- is **not** retried: a privilege lockout, a shutting-down
//! server, or a genuinely severed connection cannot be fixed by asking
//! the same query again. [`is_transient`] additionally short-circuits on
//! [`tokio_postgres::Error::is_closed`] before even consulting the
//! SQLSTATE, for the same reason -- a closed connection sometimes carries
//! no SQLSTATE at all (an I/O-level failure, not a server `ErrorResponse`).
//! Either way, a non-transient (or exhausted-after-retry) failure falls
//! straight through to the caller's existing whole-operation-abort path
//! (`super`'s own module doc, "Degraded paths").
//!
//! ## Live verification
//!
//! Against the `db` container's own `acme` database (this task's own
//! probe, `docker exec`, writes only inside rolled-back transactions or
//! on throwaway roles/schemas that were dropped again afterward, per this
//! task's own brief):
//!
//! - `SET statement_timeout = '1ms'` before running this crate's own
//!   `CONSTRAINTS_QUERY` (`constraints_and_indexes.rs`) against all four
//!   `acme` schemas reliably (15/15 runs) failed with `ERROR: canceling
//!   statement due to statement timeout`, SQLSTATE `57014` --
//!   `tests/degraded_paths_integration.rs` reuses exactly this technique
//!   against a disposable container.
//! - `REVOKE SELECT ON pg_catalog.pg_proc FROM PUBLIC` (probed, then
//!   rolled back -- never left applied to `acme`) made a role with only
//!   schema `USAGE` and zero other grants fail with `ERROR: permission
//!   denied for table pg_proc`, SQLSTATE `42501` -- confirming
//!   `INSUFFICIENT_PRIVILEGE` is real and reachable, but only at
//!   *whole-relation* granularity, never per individual selected row
//!   (`super`'s own module doc has the full finding this feeds).
//! - A conflicting `ACCESS EXCLUSIVE` lock held by a concurrent session on
//!   `sales.customers` does **not** block this crate's own
//!   `pg_get_constraintdef` call for that table's own constraints --
//!   confirmed live (a lock-holding session held the lock for 8s via
//!   `pg_sleep` while a second, `lock_timeout`-bounded session ran
//!   `pg_get_constraintdef` immediately and successfully). This crate's
//!   `pg_get_*` deparser calls read `pg_catalog` metadata only and never
//!   open the described relation itself, so `LOCK_NOT_AVAILABLE`/deadlock
//!   are not realistic failure sources for this crate's specific query
//!   set today, even though both stay in the transient set above as
//!   defense in depth for whatever this crate's query surface grows into
//!   later.
//!
//! ## Recovering succeeds silently; exhaustion is indistinguishable from
//! any other query failure
//!
//! A retry that succeeds returns `Ok(rows)` exactly as if the first
//! attempt had never failed -- no warning, no distinguishable trace
//! beyond the `tracing::warn!` emitted at the moment of the first failure
//! (`docs/standards/logging-errors.md`: "Degraded paths are WARN, not
//! ERROR"). A retry that also fails returns that second attempt's own
//! `Error` unchanged, to be mapped by the caller exactly the way every
//! other query failure already is -- `IntrospectionFailure::ConnectionLost`,
//! aborting the whole operation. This is a deliberate choice, not an
//! oversight: see `super`'s own module doc for why this crate's actual
//! query shape (one query, every selected schema at once, ADR-008's "few
//! set-based queries") makes a genuine per-object skip-with-warning
//! impossible to construct honestly for *any* of this crate's real
//! failure modes, transient or privilege-denied alike -- both degrade at
//! whole-query granularity, and spec.md's Degraded-path handling
//! exception explicitly sanctions "skip or abort" as the outcome for a
//! retry-exhausted transient error; this crate chooses abort, uniformly,
//! matching its own established single-`IntrospectionFailure`-variant
//! discipline instead of inventing a query-granularity warning shape
//! `ImportWarning` was never designed to carry.
//!
//! ## Testing split: SQLSTATE classification and retry control flow are
//! both hermetic; only the real query call needs Docker
//!
//! `tokio_postgres::Error` has no public constructor, so no test in this
//! crate could ever build one to drive [`query_with_retry`] through a
//! "fails once, recovers on the retry" path directly. Rather than leaving
//! that path proven only by inspection, [`retry_once_if`] pulls the
//! retry *decision logic itself* out from under `tokio_postgres`
//! entirely (generic over any `T`/`E`, not `Row`/`Error` specifically) --
//! `#[cfg(test)] mod tests` below drives it with a small `FakeError` enum
//! and a call-counting closure, hermetically proving all four branches a
//! real transient failure could take: succeeds first try (never
//! retried), fails non-retryably (never retried), fails once then
//! recovers (retried exactly once, reported as a plain success), and
//! fails twice (retried exactly once, reported as that second failure).
//! [`is_transient_sqlstate`] is exhaustively unit-tested the same way,
//! via [`SqlState::from_code`]. What remains genuinely undemonstrable
//! without a real server is only the thin `tokio_postgres`-specific glue
//! ([`is_transient`]'s `is_closed()` check, and [`query_with_retry`]
//! itself actually calling `Client::query`) -- covered by
//! `tests/degraded_paths_integration.rs`'s own transient-error test.

use std::future::Future;

use tokio_postgres::error::SqlState;
use tokio_postgres::types::ToSql;
use tokio_postgres::{Client, Error, Row};

/// Every SQLSTATE this module treats as worth a single retry -- see this
/// module's own doc for the full derivation and live evidence behind
/// each one.
const TRANSIENT_SQLSTATES: &[SqlState] = &[
    SqlState::T_R_SERIALIZATION_FAILURE,
    SqlState::T_R_DEADLOCK_DETECTED,
    SqlState::T_R_STATEMENT_COMPLETION_UNKNOWN,
    SqlState::INSUFFICIENT_RESOURCES,
    SqlState::DISK_FULL,
    SqlState::OUT_OF_MEMORY,
    SqlState::TOO_MANY_CONNECTIONS,
    SqlState::CONFIGURATION_LIMIT_EXCEEDED,
    SqlState::LOCK_NOT_AVAILABLE,
    SqlState::QUERY_CANCELED,
    SqlState::CANNOT_CONNECT_NOW,
];

/// The pure classification step: is `code` one of [`TRANSIENT_SQLSTATES`]?
/// Deliberately decoupled from [`Error`] itself (which has no public
/// constructor, so cannot be built in a hermetic unit test) -- this
/// function is what `#[cfg(test)] mod tests` below actually exercises,
/// via [`SqlState::from_code`].
fn is_transient_sqlstate(code: &SqlState) -> bool {
    TRANSIENT_SQLSTATES.contains(code)
}

/// The full per-attempt classification: a closed connection is never
/// retried regardless of SQLSTATE (module doc above); otherwise defers to
/// [`is_transient_sqlstate`]. Exercised only via the Docker-backed
/// integration family (`tests/degraded_paths_integration.rs`) -- a real
/// `tokio_postgres::Error` can only come from a real query.
fn is_transient(error: &Error) -> bool {
    if error.is_closed() {
        return false;
    }
    error.code().is_some_and(is_transient_sqlstate)
}

/// The generic single-retry control flow, decoupled from `tokio_postgres`
/// entirely: runs `attempt` once, and again -- exactly once more -- if the
/// first `Err`'s payload satisfies `is_retryable`, calling `on_retry` with
/// that first error just before the second attempt. [`query_with_retry`]
/// below is the thin, `tokio_postgres`-specific instantiation every
/// catalog-query call site in this crate actually uses; this core exists
/// so the retry *decision logic itself* -- not merely the SQLSTATE
/// classification table -- has a hermetic, fully unit-testable home:
/// `tokio_postgres::Error` has no public constructor, so no test in this
/// crate could otherwise drive `query_with_retry` through a "fails once,
/// recovers on retry" path without a real server.
async fn retry_once_if<T, E, F, Fut>(
    is_retryable: impl Fn(&E) -> bool,
    on_retry: impl FnOnce(&E),
    mut attempt: F,
) -> Result<T, E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    match attempt().await {
        Ok(value) => Ok(value),
        Err(first_error) => {
            if is_retryable(&first_error) {
                on_retry(&first_error);
                attempt().await
            } else {
                Err(first_error)
            }
        }
    }
}

/// Runs `sql` against `client`, retrying **exactly once** if the first
/// attempt fails with an error [`is_transient`] classifies as worth
/// retrying (module doc above, via [`retry_once_if`]). Same signature/
/// return shape as `Client::query` itself -- a drop-in replacement at
/// every catalog-query call site in this crate's introspection modules;
/// every existing
/// `match client.query(...).await { Ok(rows) => ..., Err(source) => ... }`
/// arm needs no change beyond the one line invoking the query.
pub(crate) async fn query_with_retry(
    client: &Client,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<Vec<Row>, Error> {
    retry_once_if(
        is_transient,
        |first_error| {
            tracing::warn!(
                error = %first_error,
                "catalog query failed with a transient error; retrying once"
            );
        },
        || client.query(sql, params),
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::future::Future;

    use tokio_postgres::error::SqlState;

    use super::{is_transient_sqlstate, retry_once_if};

    /// Drives `retry_once_if` on a bare `tokio` runtime, mirroring the
    /// idiom every sibling integration file in this crate already uses
    /// for a throwaway control connection (`extract_integration.rs`'s own
    /// `Control::connect`) -- this crate's own `tokio` dependency
    /// deliberately carries no `macros`/`test-util` feature
    /// (`Cargo.toml`'s own comment: "nothing here ever needs
    /// `#[tokio::test]`"), so a plain `#[test]` plus a manually built
    /// `Runtime` is this crate's established way to run an async
    /// function synchronously in a unit test.
    fn block_on<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Runtime::new()
            .expect("build a throwaway runtime for this one test")
            .block_on(future)
    }

    #[test]
    fn treats_every_documented_transient_class_as_retryable() {
        let transient_codes = [
            "40001", // T_R_SERIALIZATION_FAILURE
            "40P01", // T_R_DEADLOCK_DETECTED
            "40003", // T_R_STATEMENT_COMPLETION_UNKNOWN
            "53000", // INSUFFICIENT_RESOURCES
            "53100", // DISK_FULL
            "53200", // OUT_OF_MEMORY
            "53300", // TOO_MANY_CONNECTIONS
            "53400", // CONFIGURATION_LIMIT_EXCEEDED
            "55P03", // LOCK_NOT_AVAILABLE
            "57014", // QUERY_CANCELED -- this task's own live-verified case
            "57P03", // CANNOT_CONNECT_NOW
        ];
        for code in transient_codes {
            assert!(
                is_transient_sqlstate(&SqlState::from_code(code)),
                "{code} must be classified as transient"
            );
        }
    }

    #[test]
    fn does_not_treat_insufficient_privilege_as_transient() {
        // This task's own live-verified case (module doc above): a retry
        // cannot fix a privilege lockout.
        assert!(!is_transient_sqlstate(&SqlState::INSUFFICIENT_PRIVILEGE));
    }

    #[test]
    fn does_not_treat_connection_exception_classes_as_transient() {
        let connection_codes = [
            SqlState::CONNECTION_EXCEPTION,
            SqlState::CONNECTION_DOES_NOT_EXIST,
            SqlState::CONNECTION_FAILURE,
        ];
        for code in connection_codes {
            assert!(
                !is_transient_sqlstate(&code),
                "{code:?} is connection loss, not a retryable transient error"
            );
        }
    }

    #[test]
    fn does_not_treat_server_shutdown_as_transient() {
        assert!(!is_transient_sqlstate(&SqlState::ADMIN_SHUTDOWN));
        assert!(!is_transient_sqlstate(&SqlState::CRASH_SHUTDOWN));
    }

    #[test]
    fn does_not_treat_a_genuine_programming_error_as_transient() {
        assert!(!is_transient_sqlstate(&SqlState::UNDEFINED_TABLE));
        assert!(!is_transient_sqlstate(&SqlState::SYNTAX_ERROR));
    }

    /// A "retryable" marker error type free of any `tokio_postgres`
    /// dependency -- `retry_once_if`'s own generic control flow is what
    /// these tests exercise, decoupled from real SQLSTATEs (already fully
    /// covered above) and from `tokio_postgres::Error` (which has no
    /// public constructor, so could never appear in a hermetic test at
    /// all).
    #[derive(Debug, PartialEq, Eq)]
    enum FakeError {
        Transient,
        Permanent,
    }

    #[test]
    fn a_first_attempt_that_succeeds_is_never_retried() {
        let calls = Cell::new(0_u32);
        let result: Result<&str, FakeError> = block_on(retry_once_if(
            |_: &FakeError| true, // would retry anything -- must never be consulted
            |_| panic!("on_retry must not fire when the first attempt already succeeded"),
            || {
                calls.set(calls.get() + 1);
                async { Ok("first try") }
            },
        ));

        assert_eq!(result, Ok("first try"));
        assert_eq!(
            calls.get(),
            1,
            "a successful first attempt must not be retried"
        );
    }

    #[test]
    fn a_non_retryable_error_is_returned_immediately_without_a_second_attempt() {
        let calls = Cell::new(0_u32);
        let result: Result<&str, FakeError> = block_on(retry_once_if(
            |_: &FakeError| false, // nothing is retryable
            |_| panic!("on_retry must not fire for a non-retryable error"),
            || {
                calls.set(calls.get() + 1);
                async { Err(FakeError::Permanent) }
            },
        ));

        assert_eq!(result, Err(FakeError::Permanent));
        assert_eq!(
            calls.get(),
            1,
            "a non-retryable error must not trigger a second attempt"
        );
    }

    #[test]
    fn a_retryable_error_that_succeeds_on_the_second_attempt_recovers_transparently() {
        let calls = Cell::new(0_u32);
        let on_retry_calls = Cell::new(0_u32);
        let result: Result<&str, FakeError> = block_on(retry_once_if(
            |error: &FakeError| *error == FakeError::Transient,
            |error| {
                assert_eq!(*error, FakeError::Transient);
                on_retry_calls.set(on_retry_calls.get() + 1);
            },
            || {
                let attempt_number = calls.get() + 1;
                calls.set(attempt_number);
                async move {
                    if attempt_number == 1 {
                        Err(FakeError::Transient)
                    } else {
                        Ok("recovered")
                    }
                }
            },
        ));

        assert_eq!(
            result,
            Ok("recovered"),
            "a transient failure that resolves by the second attempt must be reported as a \
             plain success, indistinguishable from a first-try success"
        );
        assert_eq!(calls.get(), 2, "exactly one retry -- two attempts total");
        assert_eq!(on_retry_calls.get(), 1);
    }

    #[test]
    fn a_retryable_error_that_fails_again_is_returned_as_the_second_attempts_own_error() {
        let calls = Cell::new(0_u32);
        let result: Result<&str, FakeError> = block_on(retry_once_if(
            |error: &FakeError| *error == FakeError::Transient,
            |_| {},
            || {
                calls.set(calls.get() + 1);
                async { Err(FakeError::Transient) }
            },
        ));

        assert_eq!(
            result,
            Err(FakeError::Transient),
            "an exhausted retry must surface as an ordinary failure, for the caller to map \
             exactly like any other query failure (this crate's own established \
             single-abort-path discipline)"
        );
        assert_eq!(
            calls.get(),
            2,
            "exactly one retry attempted -- never a second retry"
        );
    }
}
