//! `TokioPostgresDbGateway`: the `tokio-postgres` + `rustls`
//! implementation of the `DbGateway` port's `test_connection` operation
//! (ADR-006; `pg_schema_core::ports::db_gateway`).
//!
//! ## Why only `test_connection` exists yet
//!
//! `DbGateway` declares three methods -- `test_connection`,
//! `open_session`, `disconnect` -- but this task (connection-management
//! task 14) owns only the first; `open_session`/`disconnect` are task 16's.
//! Rather than implementing the trait now with placeholder bodies for the
//! other two, [`TokioPostgresDbGateway`] exposes `test_connection` as an
//! inherent method carrying the exact signature the trait requires, and
//! the `impl DbGateway for TokioPostgresDbGateway` block itself lands with
//! task 16, once `open_session`/`disconnect` have a real implementation to
//! pair it with.
//!
//! The alternative -- implementing the trait now with stub bodies for the
//! other two methods -- was rejected: `ConnectionFailure` is a fixed,
//! four-category enum (task 5) with no "not implemented yet" variant, so
//! any `Result` a stub returned would misreport an operational failure
//! (network/auth/TLS/version) that never actually happened. The port's own
//! cancellation contract does permit a callback that legitimately never
//! fires, so a stub *could* return a handle and silently never invoke
//! `on_complete` without breaking the contract -- but that reads, to any
//! caller, as a connection attempt that hangs forever, which is a worse
//! caller experience than simply not offering the trait implementation
//! until it is genuinely complete. Splitting the impl this way keeps the
//! workspace honestly compiling: nothing here claims to implement a port
//! it only partially satisfies.
//!
//! ## Flow
//!
//! `test_connection` builds a `tokio_postgres::Config` from the
//! definition's fields plus the caller-resolved credential (`config`),
//! resolves the TLS posture from `definition.tls_mode()` (`tls`), then
//! submits the actual connect-plus-query work onto its own
//! [`BackgroundRuntime`] (task 13), wrapped in [`panic_safe::panic_safe`]
//! so a panic inside the job still resolves `on_complete` with a
//! documented outcome instead of silently vanishing (`panic_safe`'s own
//! module doc). Connecting, gating the server's reported version
//! (`version`, task 15), querying `SELECT version()`, and closing the
//! transient connection all happen inside [`run`]/[`finish`]; every
//! `tokio_postgres::Error` this produces is categorized by
//! [`error::map_connect_error`], and a server whose major version is
//! below `pg_schema_core::connection::MIN_SUPPORTED_MAJOR_VERSION` is
//! rejected by [`version::reject_if_unsupported`] before the query ever
//! runs -- see the `version` module's own doc for the gate itself, and
//! why it reads the `server_version` connection parameter rather than
//! `SELECT version()`'s own return value or `server_version_num`.
//!
//! `test_connection` never keeps the connection open on success
//! (`db_gateway`'s own doc) -- [`finish`] always drops the client and
//! aborts its background connection-driver task before returning,
//! regardless of the query's outcome. Cancellation needs no extra code
//! here beyond [`panic_safe`]'s own abort-on-drop guard: `BackgroundRuntime::submit`
//! already drops the whole job future in place on `cancel()`
//! (`runtime.rs`'s "Cancellation policy"), which tears down whatever
//! half-open socket the job was holding via its own, ordinary `Drop` --
//! the same lever `runtime.rs`'s own doc names for `DbSession` (task 16).

mod config;
mod error;
mod panic_safe;
mod tls;
mod version;

#[cfg(test)]
mod test_support;

use pg_schema_core::connection::{ConnectionDefinition, ConnectionFailure, TestOutcome, TlsMode};
use pg_schema_core::ports::{CancellationHandle, Secret, TestOutcomeCallback};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::{Client, Connection, NoTls, Socket};

use crate::runtime::BackgroundRuntime;

/// The `tokio-postgres` + `rustls` `DbGateway` implementation (ADR-006).
/// Owns its own [`BackgroundRuntime`] (task 13) -- `test_connection` spawns
/// its work there and returns immediately with a cancellation handle, per
/// the port's fire-and-forget contract. See this module's doc for why the
/// `DbGateway` trait itself is not implemented yet.
pub struct TokioPostgresDbGateway {
    runtime: BackgroundRuntime,
}

impl TokioPostgresDbGateway {
    /// Builds the gateway, starting its own dedicated background runtime.
    /// Fails only if the runtime itself cannot be built (OS resource
    /// exhaustion) -- the same failure mode `BackgroundRuntime::new` itself
    /// reports.
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            runtime: BackgroundRuntime::new()?,
        })
    }

    /// Attempts a real connection plus `SELECT version()`, without keeping
    /// the connection open -- see
    /// `pg_schema_core::ports::db_gateway::DbGateway::test_connection` for
    /// the full port contract this satisfies (credential channel,
    /// cancellation, non-persistence of the transient connection). TLS
    /// posture and root-of-trust handling are resolved from
    /// `definition.tls_mode()` -- see the `tls` submodule for exactly what
    /// each mode does and does not verify.
    #[tracing::instrument(
        name = "pg.test_connection",
        skip(self, definition, credential, on_complete),
        fields(host = definition.host().as_str(), port = definition.port().value())
    )]
    pub fn test_connection(
        &self,
        definition: &ConnectionDefinition,
        credential: Option<Secret>,
        on_complete: TestOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        let pg_config = config::build(definition, credential.as_ref());
        let tls_mode = definition.tls_mode();

        self.runtime.submit(
            panic_safe::panic_safe(async move { run(pg_config, tls_mode).await }, || {
                tracing::error!(
                    "test_connection job panicked; reporting NetworkUnreachable as the \
                     documented fallback (see gateway::panic_safe's module doc)"
                );
                Err(ConnectionFailure::NetworkUnreachable)
            }),
            on_complete,
        )
    }
}

/// Connects per `tls_mode` and runs `SELECT version()`, logging the
/// categorized result (success's server version, or the failure category)
/// exactly once, for every outcome -- never `host`/`port`/`user` in the
/// event itself: `host`/`port` live on the enclosing `pg.test_connection`
/// span instead, and `user` is never logged anywhere in this module
/// (docs/standards/logging-errors.md).
///
/// The connect-plus-query attempt is deliberately wrapped in its own inner
/// `async` block rather than using `?` directly in this function's own
/// body: `?` unwinds to its *immediately enclosing* function boundary, and
/// an earlier revision of this function let that boundary be `run` itself
/// -- so a connect-time failure (network-unreachable, TLS-failed,
/// auth-failed) returned before ever reaching the logging block below,
/// leaving every one of those categories completely unlogged (a real
/// `docs/standards/logging-errors.md` "errors are logged once, where they
/// are handled" violation, caught by cascade review). Scoping `?` to the
/// inner block instead means its own boundary absorbs the early return, so
/// `result` -- success or any failure -- always reaches the `match` below.
async fn run(
    pg_config: tokio_postgres::Config,
    tls_mode: TlsMode,
) -> Result<TestOutcome, ConnectionFailure> {
    let result: Result<TestOutcome, ConnectionFailure> = async {
        match tls_mode {
            TlsMode::Disable => {
                let (client, connection) = pg_config
                    .connect(NoTls)
                    .await
                    .map_err(|source| error::map_connect_error(&source, &pg_config))?;
                finish(client, connection, &pg_config).await
            }
            TlsMode::Require => {
                let connector = tls::danger_accepting_connector();
                let (client, connection) = pg_config
                    .connect(connector)
                    .await
                    .map_err(|source| error::map_connect_error(&source, &pg_config))?;
                finish(client, connection, &pg_config).await
            }
            TlsMode::VerifyFull => {
                let connector = tls::native_roots_connector()?;
                let (client, connection) = pg_config
                    .connect(connector)
                    .await
                    .map_err(|source| error::map_connect_error(&source, &pg_config))?;
                finish(client, connection, &pg_config).await
            }
        }
    }
    .await;

    match &result {
        Ok(outcome) => {
            tracing::info!(server_version = %outcome.server_version(), "test_connection succeeded");
        }
        Err(failure) => {
            tracing::warn!(failure = ?failure, "test_connection failed");
        }
    }

    result
}

/// Runs `SELECT version()` on a freshly connected `client`, then closes the
/// transient connection regardless of the outcome (`test_connection` never
/// keeps a connection open on success -- `db_gateway`'s own doc). Before
/// ever issuing that query, the server's own reported `server_version` --
/// read off `connection` before it moves into the spawned driver task
/// below, since `Connection::parameter` only exists on the value itself
/// (`gateway::version`'s module doc has the full source-selection
/// rationale) -- is checked against `MIN_SUPPORTED_MAJOR_VERSION` (task
/// 15): a server below the floor is rejected with
/// `ConnectionFailure::UnsupportedVersion` without ever running the query
/// at all -- there is nothing useful to report for a server this app does
/// not support. `pg_config` is the same config the connect attempt just
/// used -- threaded through only so a query-phase failure can still be
/// categorized by `error::map_connect_error` on equal footing with a
/// connect-phase one (in practice a query-phase failure is never the
/// missing-password shape that config informs, since authentication
/// already succeeded by the time `finish` is ever called).
async fn finish<S>(
    client: Client,
    connection: Connection<Socket, S>,
    pg_config: &tokio_postgres::Config,
) -> Result<TestOutcome, ConnectionFailure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let server_version = connection.parameter("server_version").map(str::to_owned);

    let connection_task = tokio::spawn(async move {
        if let Err(source) = connection.await {
            tracing::debug!(%source, "test-connection's transient connection ended with an error");
        }
    });

    let outcome = match server_version
        .as_deref()
        .and_then(version::reject_if_unsupported)
    {
        Some(failure) => Err(failure),
        None => client
            .query_one("SELECT version()", &[])
            .await
            .map(|row| TestOutcome::new(row.get::<_, String>(0)))
            .map_err(|source| error::map_connect_error(&source, pg_config)),
    };

    drop(client);
    connection_task.abort();

    outcome
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionFailure, ConnectionName, DatabaseName, Host, Port, TlsMode,
        Username,
    };
    use pg_schema_core::ports::Secret;

    use super::{TokioPostgresDbGateway, test_support};

    const TEST_BOUND: Duration = Duration::from_secs(5);

    fn definition_at(port: u16, tls_mode: TlsMode) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new("hermetic-test").unwrap(),
            Host::new("127.0.0.1").unwrap(),
            Port::new(port).unwrap(),
            DatabaseName::new("probe").unwrap(),
            Username::new("probe").unwrap(),
            tls_mode,
        )
    }

    #[test]
    fn reports_network_unreachable_when_nothing_is_listening() {
        let port = test_support::refused_port();
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::Disable);
        let (tx, rx) = mpsc::channel();

        let _handle = gateway.test_connection(
            &definition,
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            Err(ConnectionFailure::NetworkUnreachable)
        );
    }

    #[test]
    fn a_supplied_credential_does_not_change_the_network_unreachable_outcome() {
        let port = test_support::refused_port();
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::Disable);
        let (tx, rx) = mpsc::channel();

        let _handle = gateway.test_connection(
            &definition,
            Some(Secret::new("whatever")),
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            Err(ConnectionFailure::NetworkUnreachable)
        );
    }

    #[test]
    fn reports_auth_failed_when_the_server_demands_a_password_that_was_never_supplied() {
        let (port, server) = test_support::spawn_password_required_server();
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::Disable);
        let (tx, rx) = mpsc::channel();

        let _handle = gateway.test_connection(
            &definition,
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            Err(ConnectionFailure::AuthFailed)
        );
        server.join().unwrap();
    }

    #[test]
    fn reports_tls_failed_when_the_server_declines_tls() {
        let (port, server) = test_support::spawn_tls_declining_server();
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::Require);
        let (tx, rx) = mpsc::channel();

        let _handle = gateway.test_connection(
            &definition,
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            Err(ConnectionFailure::TlsFailed)
        );
        server.join().unwrap();
    }

    #[test]
    fn rejects_a_server_reporting_a_version_below_the_minimum() {
        let (port, server) = test_support::spawn_server_reporting_version("13.4");
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::Disable);
        let (tx, rx) = mpsc::channel();

        let _handle = gateway.test_connection(
            &definition,
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            Err(ConnectionFailure::UnsupportedVersion("13.4".to_string()))
        );
        server.join().unwrap();
    }

    #[test]
    fn reports_tls_failed_when_the_server_presents_a_self_signed_certificate_under_verify_full() {
        let (port, server) = test_support::spawn_self_signed_tls_server();
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::VerifyFull);
        let (tx, rx) = mpsc::channel();

        let _handle = gateway.test_connection(
            &definition,
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(TEST_BOUND).unwrap(),
            Err(ConnectionFailure::TlsFailed)
        );
        server.join().unwrap();
    }

    #[test]
    fn cancelling_mid_connect_never_invokes_the_callback_and_releases_the_socket() {
        let (port, ready_rx, closed_rx, server) = test_support::spawn_hanging_server();
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let definition = definition_at(port, TlsMode::Require);
        let (tx, rx) = mpsc::channel();

        let handle = gateway.test_connection(
            &definition,
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        ready_rx
            .recv_timeout(TEST_BOUND)
            .expect("the job should reach the hanging TLS negotiation read before cancelling");
        handle.cancel();

        closed_rx.recv_timeout(TEST_BOUND).expect(
            "cancelling must promptly close the half-open socket, observed from the server side",
        );
        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "a cancelled test_connection must never invoke its callback"
        );

        server.join().unwrap();
    }
}
