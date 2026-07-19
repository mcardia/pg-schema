//! Task 14's Docker-backed integration family for
//! `TokioPostgresDbGateway::test_connection`
//! (specs/connection-management/plan.md: "adapter-pg | Integration
//! (containerized PG 14-17) | Test/connect/version-gate/TLS success and
//! each failure category; cancellation mid-attempt"). Spins up disposable
//! `postgres:14/15/16/17` containers via `testcontainers` +
//! `testcontainers-modules` (docs/standards/TESTING.md's sanctioned tool
//! for a "containerized PostgreSQL" integration family), never touching
//! the developer's own `db` container
//! (docs/development-environment.md).
//!
//! Gated behind the `postgres-integration-tests` feature (task-12 naming
//! precedent: adapter-secrets' `keyring-integration-tests`) -- off by
//! default, so `cargo nextest run --workspace` never needs Docker. Run
//! explicitly with:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## Version matrix
//!
//! `succeeds_and_reports_the_server_version` covers all four PRD-supported
//! majors (14/15/16/17), matching `docs/standards/TESTING.md`'s "every
//! integration family the plans mark 'containerized PG 14-17' run against
//! all four supported majors" rule and `plan.md:62`'s exact "Integration
//! (containerized PG 14-17)" label for this row -- the task line itself
//! (`tasks.md:23`) only requires "14 and 17 at minimum," which this
//! satisfies too; the other two majors were added once confirmed present
//! locally (`docker images`), rather than pulled fresh, per the
//! coordinating session's own reconciling guidance.
//!
//! ## What lives here vs. hermetically
//!
//! `NetworkUnreachable`, `TlsFailed` against a *fake* declining server, and
//! cancellation mid-connect are already covered by the hermetic,
//! Docker-free tests in `src/gateway.rs` and `src/gateway/error.rs`
//! (loopback sockets only, no external process) -- this file covers what
//! only a real PostgreSQL server can prove: a genuine `SELECT version()`
//! round trip, a genuine SCRAM/MD5 authentication rejection, a genuine
//! client-side "no password supplied but one is required" refusal
//! (cascade review finding 1 -- also hermetically covered in
//! `src/gateway.rs`/`src/gateway/error.rs` via a fixture server that
//! demands one; repeated here against a real server for end-to-end
//! confidence), and a genuine passwordless (`trust`) success (missed item
//! M1: the port's `credential: None` explicitly covers "passwordless
//! authentication (`trust`/`peer`)", `db_gateway.rs`'s "Credential
//! channel" section -- until this test, only the *failure* half of that
//! contract had any coverage). `TlsFailed` is also repeated here against
//! the real container, since it is cheap (the default image never
//! configures TLS) and confirms the hermetic fake server's behavior
//! matches a real server's -- deliberately not standing up a
//! TLS-*terminating* container (self-signed certificate, custom
//! `postgresql.conf`) for the deeper certificate-verification path.
//!
//! ## Task 15 additions: version gate and TLS certificate verification
//!
//! The version gate (`gateway::version`, task 15) needs no *new* test in
//! this file: `succeeds_and_reports_the_server_version`'s existing
//! 14/15/16/17 matrix already proves the gate does not falsely reject any
//! PRD-supported server (each real container's reported major version
//! passes `version::reject_if_unsupported` and the query still runs) --
//! adding a fifth, below-minimum case here would need a `postgres:13`
//! container, which is not part of this project's sanctioned image matrix
//! (`docs/development-environment.md` pre-pulls only 14-17); that shape is
//! covered hermetically instead, by
//! `src/gateway.rs::tests::rejects_a_server_reporting_a_version_below_the_minimum`
//! against `test_support::spawn_server_reporting_version`, a fixture that
//! completes a full, real startup handshake reporting an arbitrary
//! `server_version` without needing any actual PostgreSQL binary at all.
//!
//! The certificate-verification-failure shape under `TlsMode::VerifyFull`
//! (self-signed certificate, hostname mismatch) is likewise covered
//! hermetically rather than with a TLS-terminating container here:
//! `test_support::spawn_self_signed_tls_server` drives a genuine
//! `rustls::ServerConnection` (not a hand-rolled fake), which reproduces
//! the real certificate-verification failure a TLS-terminating container
//! would, without the extra complexity of building and mounting a custom
//! `postgresql.conf` plus a certificate/key pair into a container image
//! solely for this. `src/gateway.rs`'s and `src/gateway/error.rs`'s own
//! test modules use it; see `src/gateway/error.rs`'s "TLS-shape
//! completeness" doc section for why this one fixture is a complete proof
//! for every TLS-phase failure shape, not only the one it directly
//! constructs.
//!
//! ## Why these tests are plain, synchronous `#[test]`s -- not `#[tokio::test]`
//!
//! `TokioPostgresDbGateway` owns a `BackgroundRuntime` (task 13), whose
//! `Drop` calls the *blocking*, consuming `Runtime::shutdown_timeout`
//! (`runtime.rs`'s own "Shutdown semantics" section). Tokio refuses this
//! from within any async task, on any runtime, not only its own: "Cannot
//! drop a runtime in a context where blocking is not allowed. This happens
//! when a runtime is dropped from within an asynchronous context." An
//! earlier revision of this file used `#[tokio::test]` (needed for
//! `testcontainers`'s `AsyncRunner`) and let `gateway` -- and the
//! `BackgroundRuntime` it owns -- go out of scope at the end of that
//! `async fn`'s own body, which is itself a task running on the
//! `#[tokio::test]` runtime; dropping the gateway there panicked on every
//! single test, exactly this hazard.
//!
//! The fix is not a workaround bolted onto the test: it is the test
//! becoming an honest sync consumer of a genuinely sync port.
//! `DbGateway::test_connection` is a plain, synchronous `fn` by design
//! (`pg_schema_core::ports::db_gateway`'s own module doc: the domain core
//! stays sync so the real caller -- the Qt UI thread, itself an ordinary
//! OS thread, never a tokio task -- can call it without ever entering an
//! async context). `testcontainers`'s `SyncRunner` (this crate's
//! `blocking` feature) mirrors that shape exactly: it owns its own
//! internal tokio runtime and blocks on it internally, so `Container<I>`'s
//! own methods (`start`, `get_host`, `get_host_port_ipv4`, `Drop`) are
//! already plain synchronous calls, never requiring the *caller* to be
//! inside any async context either. Every test below builds the container,
//! builds and uses the gateway, and lets both drop -- all on one plain OS
//! thread, exactly mirroring the real, sync-Qt-thread call site these
//! tests exist to validate. The hermetic tests in `src/gateway.rs` already
//! used plain `#[test]` for the same underlying reason, which is why they
//! never hit this hazard in the first place.

#![cfg(feature = "postgres-integration-tests")]

use std::sync::mpsc;
use std::time::Duration;

use adapter_pg::TokioPostgresDbGateway;
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionFailure, ConnectionName, DatabaseName, Host, Port, TestOutcome,
    TlsMode, Username,
};
use pg_schema_core::ports::Secret;
use rstest::rstest;
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// Generous bound for a real (if local) Docker container: image pull (if
/// not already cached), container start, and one connection attempt.
const TEST_BOUND: Duration = Duration::from_secs(60);

fn definition(host: &str, port: u16, tls_mode: TlsMode) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        tls_mode,
    )
}

/// Drives one `test_connection` call to completion via a plain, blocking
/// `std::sync::mpsc` channel, bounded by [`TEST_BOUND`] -- the same shape
/// `src/gateway.rs`'s own hermetic tests use, and the shape the real
/// (sync) caller of this port actually has available (this module's own
/// doc).
fn test_connection(
    gateway: &TokioPostgresDbGateway,
    connection_definition: &ConnectionDefinition,
    credential: Option<Secret>,
) -> Result<TestOutcome, ConnectionFailure> {
    let (tx, rx) = mpsc::channel();
    let _handle = gateway.test_connection(
        connection_definition,
        credential,
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("test_connection must report an outcome within the test bound")
}

#[rstest]
#[case::pg14("14", "14")]
#[case::pg15("15", "15")]
#[case::pg16("16", "16")]
#[case::pg17("17", "17")]
fn succeeds_and_reports_the_server_version(#[case] tag: &str, #[case] expected_major: &str) {
    let container = Postgres::default()
        .with_tag(tag)
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();

    let gateway =
        TokioPostgresDbGateway::new().expect("build the gateway's own background runtime");
    let connection_definition = definition(&host, port, TlsMode::Disable);

    let outcome = test_connection(
        &gateway,
        &connection_definition,
        Some(Secret::new("postgres")),
    )
    .expect("a correctly configured connection attempt must succeed");

    assert!(
        outcome.server_version().contains(expected_major),
        "expected the reported version {:?} to mention major version {expected_major}",
        outcome.server_version()
    );
}

#[test]
fn succeeds_with_no_credential_against_a_passwordless_server() {
    // `credential: None` explicitly covers passwordless authentication
    // (`trust`/`peer`), not only "not yet prompted" (`db_gateway.rs`'s
    // "Credential channel" section) -- `with_host_auth()` sets
    // `POSTGRES_HOST_AUTH_METHOD=trust` on the container so this is a
    // genuine trust-auth success, not merely "no password was checked".
    let container = Postgres::default()
        .with_host_auth()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let connection_definition = definition(&host, port, TlsMode::Disable);

    let outcome = test_connection(&gateway, &connection_definition, None)
        .expect("trust auth must succeed with no credential supplied at all");

    assert!(
        outcome.server_version().contains("17"),
        "expected the reported version {:?} to mention major version 17",
        outcome.server_version()
    );
}

#[test]
fn reports_auth_failed_for_a_wrong_password() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let connection_definition = definition(&host, port, TlsMode::Disable);

    let outcome = test_connection(
        &gateway,
        &connection_definition,
        Some(Secret::new("definitely-the-wrong-password")),
    );

    assert_eq!(outcome, Err(ConnectionFailure::AuthFailed));
}

#[test]
fn reports_auth_failed_when_no_credential_is_supplied_for_a_password_requiring_server() {
    // Cascade review finding 1: a server that demands a password, given
    // `credential: None`, used to be miscategorized as `NetworkUnreachable`
    // (the client-side "password missing" refusal shares no distinguishing
    // `Display` text with a genuine network failure) -- codifies the live
    // repro stage 1 used to find this against a real, default (SASL-auth,
    // `POSTGRES_PASSWORD` set) `postgres:17` container.
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let connection_definition = definition(&host, port, TlsMode::Disable);

    let outcome = test_connection(&gateway, &connection_definition, None);

    assert_eq!(
        outcome,
        Err(ConnectionFailure::AuthFailed),
        "a password-requiring server given no credential must report AuthFailed, not \
         NetworkUnreachable"
    );
}

#[test]
fn reports_tls_failed_when_the_real_server_has_no_tls_configured() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let connection_definition = definition(&host, port, TlsMode::Require);

    let outcome = test_connection(
        &gateway,
        &connection_definition,
        Some(Secret::new("postgres")),
    );

    assert_eq!(outcome, Err(ConnectionFailure::TlsFailed));
}
