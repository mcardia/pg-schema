//! Task 16's Docker-backed integration family for
//! `TokioPostgresDbGateway::open_session`/`disconnect`
//! (specs/connection-management/tasks.md:25). Spins up disposable
//! `postgres:14/17` containers via `testcontainers` + `testcontainers-modules`
//! (docs/standards/TESTING.md's sanctioned tool for a "containerized
//! PostgreSQL" integration family), never touching the developer's own `db`
//! container (docs/development-environment.md). Kept in its own file,
//! separate from `postgres_integration.rs` (task 14/15's `test_connection`
//! family), since this file needs its own real, second "control" connection
//! (built directly against `tokio_postgres`, not through the port under
//! test) to observe server-side state via `pg_stat_activity` and to drive
//! `pg_terminate_backend` -- keeping that machinery, and the doc-mandated
//! race scenarios it exists to reproduce, scoped to their own file.
//!
//! Gated behind the `postgres-integration-tests` feature, same as
//! `postgres_integration.rs`:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## Why these tests are plain, synchronous `#[test]`s -- not `#[tokio::test]`
//!
//! Same reason as `postgres_integration.rs`'s own module doc:
//! `TokioPostgresDbGateway` owns a `BackgroundRuntime` whose `Drop` calls
//! the blocking, consuming `Runtime::shutdown_timeout`, which tokio refuses
//! from within any async context. Every test below builds its own small,
//! throwaway `tokio::runtime::Runtime` only to drive the *control*
//! connection's queries via `block_on` (the same dedicated-runtime idiom
//! `src/gateway/error.rs`'s own tests use) -- and always drops both that
//! runtime and the gateway from the test's own plain, non-async thread,
//! never from inside a `block_on` call.
//!
//! ## What each test proves
//!
//! - `open_session_succeeds_and_the_connection_is_visible_server_side`:
//!   liveness. Core's `DbSession` port exposes no query surface at this
//!   feature's scope (`pg_schema_core::ports::db_gateway::DbSession`'s own
//!   doc -- YAGNI, later features extend it), so liveness is proven via
//!   `pg_stat_activity` showing a real, additional backend while the
//!   session is open, across the PRD-mandated 14/17 bookends (`tasks.md`:
//!   "14 and 17 at minimum"; the fuller 14-17 matrix is already proven for
//!   the shared connect pipeline by `postgres_integration.rs`).
//! - `disconnect_closes_the_server_side_connection`: `disconnect` actually
//!   tears down the real, server-side connection (`pg_stat_activity` drops
//!   back to the baseline), not just the local `Client` handle.
//! - `cancelling_open_session_never_leaks_the_connection`: a best-effort,
//!   real-server companion to `src/gateway.rs`'s own deterministic hermetic
//!   proof (`cancelling_after_the_handshake_completes_tears_down_the_detached_driver`)
//!   of the port's cancellation contract's "post-cancel self-close"
//!   guarantee -- whichever side of the connect race cancellation lands on
//!   against a real, fast local container, the server-side connection count
//!   must settle back to zero and the callback must never fire.
//! - `an_unsolicited_disconnect_fires_the_registry_notice_and_leaves_the_session_disconnected`:
//!   `crates/core/src/ports/db_gateway.rs`'s "Unsolicited disconnects"
//!   section and `crates/core/src/session.rs`'s own doc, proven against a
//!   real dying connection (`pg_terminate_backend` from the control
//!   connection) rather than the fake's synchronous `simulate_unsolicited_disconnect`.
//! - `an_unsolicited_disconnect_racing_a_reconnect_never_disturbs_the_fresh_session`:
//!   `crates/core/src/session.rs`'s own doc, "a stale notice from a session
//!   already superseded by a fresh `connect` for the same id" -- explicitly
//!   named there as "a genuine concurrent-adapter concern left to task 16's
//!   integration tests" because the fake `DbGateway` is synchronous and
//!   cannot reproduce it. This test kills the first session's backend and,
//!   without waiting, immediately disconnects and reconnects the same
//!   registry id, tolerating either legitimate outcome of that race (this
//!   thread's explicit disconnect wins, or the adapter's own unsolicited
//!   detection wins first) and asserting the invariant that holds
//!   regardless: the fresh session ends up the one registered, and its own
//!   notice never spuriously fires.

#![cfg(feature = "postgres-integration-tests")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use adapter_pg::TokioPostgresDbGateway;
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionFailure, ConnectionName, DatabaseName, DefinitionId, Host,
    Port, TlsMode, Username,
};
use pg_schema_core::ports::{DbGateway, DbSession, Secret};
use pg_schema_core::session::{SessionRegistry, SessionRegistryError, SessionState};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// Generous bound for a real (if local) Docker container: image pull (if
/// not already cached), container start, and one connection attempt --
/// mirrors `postgres_integration.rs`'s own `TEST_BOUND`.
const TEST_BOUND: Duration = Duration::from_secs(60);

fn definition(host: &str, port: u16, tls_mode: TlsMode) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("open-session-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        tls_mode,
    )
}

/// Drives one `open_session` call to completion via a plain, blocking
/// `std::sync::mpsc` channel, bounded by [`TEST_BOUND`] -- mirrors
/// `postgres_integration.rs`'s own `test_connection` helper.
fn open_session(
    gateway: &TokioPostgresDbGateway,
    connection_definition: &ConnectionDefinition,
    credential: Option<Secret>,
) -> Result<Box<dyn DbSession>, ConnectionFailure> {
    let (tx, rx) = mpsc::channel();
    let _handle = gateway.open_session(
        connection_definition,
        credential,
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("open_session must report an outcome within the test bound")
}

/// A small, throwaway tokio runtime plus a raw `tokio_postgres::Client`
/// connected directly (not through the port under test) -- the "control
/// connection" every test below uses to observe `pg_stat_activity` and to
/// drive `pg_terminate_backend`, mirroring `src/gateway/error.rs`'s own
/// dedicated-runtime idiom for driving real `tokio_postgres` calls outside
/// this crate's own sync port surface.
struct Control {
    runtime: tokio::runtime::Runtime,
    client: tokio_postgres::Client,
}

impl Control {
    fn connect(host: &str, port: u16) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build the control connection's own throwaway runtime");
        let client = runtime.block_on(async {
            let (client, connection) = tokio_postgres::Config::new()
                .host(host)
                .port(port)
                .user("postgres")
                .password("postgres")
                .dbname("postgres")
                .connect(tokio_postgres::NoTls)
                .await
                .expect("connect the control connection");
            tokio::spawn(connection);
            client
        });
        Self { runtime, client }
    }

    /// The number of *other* client backends currently visible in
    /// `pg_stat_activity` -- i.e. every session opened through the
    /// gateway under test, excluding this control connection itself and
    /// any non-client background process.
    fn other_client_backend_count(&self) -> i64 {
        self.runtime.block_on(async {
            self.client
                .query_one(
                    "SELECT count(*)::bigint FROM pg_stat_activity \
                     WHERE pid <> pg_backend_pid() AND backend_type = 'client backend'",
                    &[],
                )
                .await
                .expect("query pg_stat_activity")
                .get(0)
        })
    }

    /// Terminates every *other* client backend -- used to simulate a
    /// server-initiated ("unsolicited") disconnect of whichever session the
    /// gateway under test currently has open, without needing to first
    /// discover its specific backend pid.
    fn terminate_other_backends(&self) {
        self.runtime.block_on(async {
            self.client
                .execute(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
                     WHERE pid <> pg_backend_pid() AND backend_type = 'client backend'",
                    &[],
                )
                .await
                .expect("terminate the other backend(s)");
        });
    }

    /// Polls [`Self::other_client_backend_count`] until it matches
    /// `expected` or [`TEST_BOUND`] elapses -- closing a real connection is
    /// asynchronous from the caller's own point of view (`disconnect`'s own
    /// port doc: "hands the close off to its background runtime"; an
    /// unsolicited disconnect is detected by a background task too), so
    /// server-side state settles on its own timeline, not the calling
    /// thread's.
    fn wait_for_other_client_backend_count(&self, expected: i64) {
        let deadline = Instant::now() + TEST_BOUND;
        loop {
            let actual = self.other_client_backend_count();
            if actual == expected {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "pg_stat_activity never settled to {expected} other client backend(s); last saw \
                 {actual}"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn open_session_succeeds_and_the_connection_is_visible_server_side() {
    for tag in ["14", "17"] {
        let container = Postgres::default()
            .with_tag(tag)
            .start()
            .expect("start the disposable postgres container");
        let host = container.get_host().unwrap().to_string();
        let port = container.get_host_port_ipv4(5432).unwrap();
        let control = Control::connect(&host, port);
        assert_eq!(control.other_client_backend_count(), 0);

        let gateway = TokioPostgresDbGateway::new().unwrap();
        let connection_definition = definition(&host, port, TlsMode::Disable);

        let session = open_session(
            &gateway,
            &connection_definition,
            Some(Secret::new("postgres")),
        )
        .expect("a supported server must yield a live session");

        assert_eq!(
            control.other_client_backend_count(),
            1,
            "the opened session must be visible as a live server-side connection (pg major {tag})"
        );

        gateway.disconnect(session);
        control.wait_for_other_client_backend_count(0);
    }
}

#[test]
fn disconnect_closes_the_server_side_connection() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let connection_definition = definition(&host, port, TlsMode::Disable);
    let session = open_session(
        &gateway,
        &connection_definition,
        Some(Secret::new("postgres")),
    )
    .unwrap();
    control.wait_for_other_client_backend_count(1);

    gateway.disconnect(session);

    control.wait_for_other_client_backend_count(0);
}

#[test]
fn cancelling_open_session_never_leaks_the_connection() {
    // A best-effort, real-server companion to `src/gateway.rs`'s own
    // deterministic hermetic proof of the same guarantee
    // (`cancelling_after_the_handshake_completes_tears_down_the_detached_driver`):
    // against a real, fast local container there is no hang point to force
    // "cancel after connect resolves" deterministically, so this simply
    // cancels immediately and tolerates either side of that race -- what
    // must hold regardless is the port's own contract (`db_gateway.rs`:
    // "cancelling must never leak a live PostgreSQL connection"), proven
    // here as the server-side connection count settling back to zero and
    // the callback never firing.
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let connection_definition = definition(&host, port, TlsMode::Disable);
    let (tx, rx) = mpsc::channel();

    let handle = gateway.open_session(
        &connection_definition,
        Some(Secret::new("postgres")),
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );
    handle.cancel();

    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "a cancelled open_session must never invoke its callback"
    );
    control.wait_for_other_client_backend_count(0);
}

#[test]
fn an_unsolicited_disconnect_fires_the_registry_notice_and_leaves_the_session_disconnected() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);

    let gateway = Arc::new(TokioPostgresDbGateway::new().unwrap());
    let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
    let id = DefinitionId::new(1);
    let connection_definition = definition(&host, port, TlsMode::Disable);

    let session = open_session(
        &gateway,
        &connection_definition,
        Some(Secret::new("postgres")),
    )
    .unwrap();
    let fired = Arc::new(AtomicBool::new(false));
    let fired_flag = Arc::clone(&fired);
    registry
        .connect(
            id,
            session,
            Box::new(move || {
                fired_flag.store(true, Ordering::SeqCst);
            }),
        )
        .unwrap();

    control.terminate_other_backends();

    let deadline = Instant::now() + TEST_BOUND;
    while !fired.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "the unsolicited-disconnect notice never fired"
        );
        thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(registry.state(id), SessionState::Disconnected);
    assert_eq!(
        registry.disconnect(id),
        Err(SessionRegistryError::NotConnected(id)),
        "nothing must be left registered for the registry to route through \
         DbGateway::disconnect a second time -- the adapter already released the connection's \
         own resources before firing the notice"
    );
}

#[test]
fn an_unsolicited_disconnect_racing_a_reconnect_never_disturbs_the_fresh_session() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);

    let gateway = Arc::new(TokioPostgresDbGateway::new().unwrap());
    let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
    let id = DefinitionId::new(1);
    let connection_definition = definition(&host, port, TlsMode::Disable);

    let session_a = open_session(
        &gateway,
        &connection_definition,
        Some(Secret::new("postgres")),
    )
    .unwrap();
    let notice_a_fired = Arc::new(AtomicBool::new(false));
    let notice_a_fired_flag = Arc::clone(&notice_a_fired);
    registry
        .connect(
            id,
            session_a,
            Box::new(move || {
                notice_a_fired_flag.store(true, Ordering::SeqCst);
            }),
        )
        .unwrap();

    // Kill A's backend, then -- without waiting for this thread to learn
    // about it -- race an explicit disconnect+reconnect for the same
    // registry id against the adapter's own background detection of that
    // drop. `crates/core/src/session.rs`'s own doc names this exact race
    // ("a stale notice from a session already superseded by a fresh
    // `connect` for the same id") as a genuine concurrent-adapter concern
    // the synchronous fake cannot reproduce; this is that reproduction.
    control.terminate_other_backends();

    let disconnect_result = registry.disconnect(id);
    assert!(
        matches!(
            disconnect_result,
            Ok(()) | Err(SessionRegistryError::NotConnected(_))
        ),
        "either this thread's explicit disconnect wins the race (Ok), or A's own unsolicited \
         path already won and unregistered it first (NotConnected) -- anything else is a bug: \
         {disconnect_result:?}"
    );
    if disconnect_result.is_err() {
        assert!(
            notice_a_fired.load(Ordering::SeqCst),
            "if the explicit disconnect found nothing registered, A's own unsolicited path must \
             be the one that removed it, and so must also have fired A's notice"
        );
    }

    let session_b = open_session(
        &gateway,
        &connection_definition,
        Some(Secret::new("postgres")),
    )
    .unwrap();
    let notice_b_fired = Arc::new(AtomicBool::new(false));
    let notice_b_fired_flag = Arc::clone(&notice_b_fired);
    registry
        .connect(
            id,
            session_b,
            Box::new(move || {
                notice_b_fired_flag.store(true, Ordering::SeqCst);
            }),
        )
        .unwrap();

    // Give any still in-flight stale notice from A a bounded window to
    // arrive (or not) before asserting the final, settled state.
    thread::sleep(Duration::from_millis(500));

    assert_eq!(
        registry.state(id),
        SessionState::Connected,
        "the fresh session B must remain registered even if A's stale unsolicited notice \
         arrives after B has already superseded it"
    );
    assert!(
        !notice_b_fired.load(Ordering::SeqCst),
        "B's own notice must never fire merely because A's connection died earlier"
    );

    registry.disconnect(id).unwrap();
}
