//! `TokioPostgresDbGateway`: the `tokio-postgres` + `rustls`
//! implementation of the `DbGateway` port (ADR-006;
//! `pg_schema_core::ports::db_gateway`) -- `test_connection` (task 14),
//! `open_session`/`disconnect` (task 16), and the `impl DbGateway`
//! itself, which task 14 deliberately deferred until all three methods
//! had a real implementation to pair together (see git history for that
//! interim split; nothing here still depends on it).
//!
//! ## Flow
//!
//! `test_connection` and `open_session` both build a
//! `tokio_postgres::Config` from the definition's fields plus the
//! caller-resolved credential (`config`), resolve the TLS posture from
//! `definition.tls_mode()` (`tls`), then submit the actual connect work
//! onto the gateway's own [`BackgroundRuntime`] (task 13), wrapped in
//! [`panic_safe::panic_safe`] so a panic inside the job still resolves
//! `on_complete` with a documented outcome instead of silently vanishing
//! (`panic_safe`'s own module doc). Both share the same connect pipeline
//! -- connecting, categorizing every `tokio_postgres::Error` via
//! [`error::map_connect_error`], and gating the server's reported version
//! via [`version::reject_if_unsupported`] before either one keeps the
//! connection around any further -- and diverge only in what happens
//! once a connection is established and gated: `test_connection`'s
//! [`finish`] always queries `SELECT version()` and then closes the
//! connection regardless of the outcome; `open_session`'s
//! [`establish_session`] runs no query and instead hands the connection to
//! [`session::PgSession::establish`], which keeps it open for as long as
//! the returned session lives. See the `version` module's own doc for the
//! gate itself -- including its documented "fails open" caveat on an
//! unparseable `server_version` string, which applies identically at both
//! call sites: this gate exists to give the user an actionable message
//! for a real, known-unsupported server, not as an airtight security
//! boundary.
//!
//! ## Ownership and threading (task 16)
//!
//! `open_session`'s returned [`session::PgSession`] is owned entirely by
//! its caller (ultimately task 8's `SessionRegistry`, itself called from
//! the sync Qt thread) -- this gateway keeps no reference to it once
//! delivered. Every method a caller can invoke on it
//! (`on_unsolicited_disconnect`, `Drop`) is a plain, synchronous,
//! non-blocking operation (`session`'s own module doc), so the Qt thread
//! never needs to reach back into any async context to use it, honoring
//! the same "never `block_on` from inside an async context" hazard
//! `runtime.rs`'s own doc names. `disconnect` (below) is the one place a
//! caller hands a session back to this gateway; it routes the actual
//! close through this gateway's own `BackgroundRuntime` rather than
//! dropping the session synchronously on the calling thread, per the
//! port's own doc ("the implementation hands the close off to its
//! background runtime").
//!
//! ## Cancellation and teardown (task 16)
//!
//! Cancelling `test_connection` needs no extra code beyond
//! [`panic_safe`]'s own abort-on-drop guard: `BackgroundRuntime::submit`
//! already drops the whole job future in place on `cancel()`
//! (`runtime.rs`'s "Cancellation policy"), which tears down whatever
//! half-open socket the job was holding via its own, ordinary `Drop`.
//! Cancelling `open_session` is satisfied by the exact same lever, just
//! with a different `Drop` impl doing the work: if cancellation lands
//! *before* the connect attempt resolves, the whole in-flight future
//! (config, half-open socket, everything) drops in place, same as
//! `test_connection`. If cancellation instead lands *after* a connection
//! has already been established and gated -- `establish_session` has
//! already handed it to `session::PgSession::establish`, which has already
//! spawned its own, detached background task to drive it -- the outcome
//! depends on which of two cases [`CancellationHandle::cancel`]'s own doc
//! draws the line between:
//!
//! - **Case A -- the connection completes before `cancel()` is ever
//!   called.** That doc: "cancelling an operation that has already
//!   completed... is a no-op." The job has already, irrevocably produced
//!   `Ok(session)` and handed it to the caller through the ordinary
//!   success path; nothing about a later `cancel()` call changes that --
//!   the caller now owns the session exactly as it would from an
//!   uncancelled `open_session`, and closes it the same way,
//!   `DbGateway::disconnect`.
//! - **Case B -- `cancel()` is called (and may already have returned)
//!   before the connection completes.** That doc: an `open_session` whose
//!   underlying connection completes *after this call* "must be closed by
//!   the implementation itself" -- with no race excusing it
//!   (`db_gateway.rs`'s cancellation contract, bullet 3). This is what
//!   `BackgroundRuntime::submit`'s own plain cancellation flag already
//!   guarantees, with no further mechanism required (`runtime.rs`'s
//!   "Cancellation policy" has the full `SeqCst`-ordering argument for
//!   why): the still-local `Box<dyn DbSession>` is dropped right there
//!   instead of ever being delivered, running `PgSession`'s own `Drop`.
//!
//! Either way, once the connection is going to be closed at all,
//! `PgSession`'s `Drop` clears its own `client` field, which closes the
//! connection's request channel and lets its *detached* driver task --
//! spawned independently via a bare `tokio::spawn`, not scoped as a child
//! of the aborted job future -- notice on its own and complete, dropping
//! the underlying socket in turn (`session`'s own module doc has the full
//! detection design). `runtime.rs`'s own
//! `cancel_that_returns_before_the_job_resolves_still_suppresses_delivery`
//! is where Case B itself is proven deterministically, forcing the exact
//! ordering rather than racing for it. `gateway.rs`'s own hermetic test
//! (`cancelling_after_the_handshake_completes_tears_down_the_detached_driver`)
//! cannot pin which of the two cases a given run lands in -- its fixture's
//! "ready" signal only proves the *server* wrote the handshake's last
//! byte, not that the *client* has already resolved `connect()` -- so it
//! tolerates either outcome and asserts only the invariant both cases
//! share: the server-side connection always closes, whether by the
//! caller's own `disconnect` (Case A) or by this module's self-close lever
//! (Case B).

mod config;
mod error;
// `pub(crate)`, not `mod`: task 10's amendment (cascade finding F2)
// reuses this exact wrapper from `crate::introspection`, a sibling module
// of `gateway`, not a descendant of it -- a plain private `mod` here is
// visible only within `gateway` and its own descendants, so
// `introspection::PgIntrospector::discover_schemas` could not otherwise
// reach `panic_safe::panic_safe` at all. The function itself was already
// `pub(crate)`; only the module declaration needed widening.
pub(crate) mod panic_safe;
mod session;
mod tls;
mod version;

#[cfg(test)]
mod test_support;

use std::any::Any;
use std::sync::Arc;

use pg_schema_core::connection::{ConnectionDefinition, ConnectionFailure, TestOutcome, TlsMode};
use pg_schema_core::ports::{
    CancellationHandle, DbGateway, DbSession, Secret, SessionOutcomeCallback, TestOutcomeCallback,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::{Client, Connection, NoTls, Socket};

use crate::runtime::BackgroundRuntime;

/// The `tokio-postgres` + `rustls` `DbGateway` implementation (ADR-006).
/// Owns its own [`BackgroundRuntime`] (task 13) -- every operation spawns
/// its work there and returns immediately with a cancellation handle, per
/// the port's fire-and-forget contract.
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
    ///
    /// An inherent method (not just the `DbGateway` trait method below) so
    /// every existing caller written against it before task 16 added the
    /// full trait impl keeps compiling unchanged -- Rust's method
    /// resolution favors an applicable inherent method over a trait method
    /// of the same name, so `impl DbGateway`'s own `test_connection` below
    /// delegates here rather than recursing.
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

impl DbGateway for TokioPostgresDbGateway {
    fn test_connection(
        &self,
        definition: &ConnectionDefinition,
        credential: Option<Secret>,
        on_complete: TestOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        self.test_connection(definition, credential, on_complete)
    }

    /// Opens a live session from `definition`, keeping the connection open
    /// on success -- see
    /// `pg_schema_core::ports::db_gateway::DbGateway::open_session` for the
    /// full port contract this satisfies (credential channel, cancellation
    /// including the post-cancel self-close guarantee, the version gate's
    /// "fails open on unparseable versions" caveat carried over unchanged
    /// from `test_connection`'s reuse of the same gate). Shares
    /// `test_connection`'s exact connect pipeline via [`open`]; the only
    /// divergence is what happens once a connection is established and
    /// gated -- see this module's own doc, "Ownership and threading" and
    /// "Cancellation and teardown".
    #[tracing::instrument(
        name = "pg.open_session",
        skip(self, definition, credential, on_complete),
        fields(host = definition.host().as_str(), port = definition.port().value())
    )]
    fn open_session(
        &self,
        definition: &ConnectionDefinition,
        credential: Option<Secret>,
        on_complete: SessionOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        let pg_config = config::build(definition, credential.as_ref());
        let tls_mode = definition.tls_mode();

        self.runtime.submit(
            panic_safe::panic_safe(async move { open(pg_config, tls_mode).await }, || {
                tracing::error!(
                    "open_session job panicked; reporting NetworkUnreachable as the documented \
                     fallback (see gateway::panic_safe's module doc)"
                );
                Err(ConnectionFailure::NetworkUnreachable)
            }),
            on_complete,
        )
    }

    /// Closes a previously opened session -- see
    /// `pg_schema_core::ports::db_gateway::DbGateway::disconnect` for the
    /// full port contract. Hands the close off to this gateway's own
    /// `BackgroundRuntime` rather than dropping `session` synchronously on
    /// the calling thread (the port's own doc: "the implementation hands
    /// the close off to its background runtime"); dropping `session` there
    /// runs `session::PgSession`'s own `Drop`, which is what actually
    /// tears the connection down (`session`'s own module doc).
    ///
    /// Deferring the drop this way opens one narrow, accepted race
    /// (cascade finding 2): if the connection dies on its own (a genuine
    /// server-side/network death) in the window between this call
    /// returning and the submitted job actually running `drop(session)`,
    /// `session::PgSession`'s driver task still finds `client` `Some` and
    /// logs its `"connection dropped unexpectedly"` WARN as if this were a
    /// genuine unsolicited disconnect -- log noise only, not a functional
    /// bug: the session registry's generation/removal guard
    /// (`pg_schema_core::session::SessionRegistry`) has already removed
    /// this id's entry by the time that listener would fire, so no
    /// spurious notice ever reaches a caller. Verified end-to-end by
    /// `tests/open_session_integration.rs`'s
    /// `an_unsolicited_disconnect_racing_a_reconnect_never_disturbs_the_fresh_session`.
    #[tracing::instrument(name = "pg.disconnect", skip(self, session))]
    fn disconnect(&self, session: Box<dyn DbSession>) {
        let _handle = self.runtime.submit(
            async move {
                drop(session);
                tracing::info!("session closed");
            },
            Box::new(|()| {}),
        );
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

/// Connects per `tls_mode`, applies the version gate, and on success hands
/// the connection to [`session::PgSession::establish`] to keep it open --
/// the `open_session` counterpart to [`run`]/[`finish`] above, sharing the
/// exact same connect pipeline and reusing the exact same
/// [`error::map_connect_error`]/[`version::reject_if_unsupported`] logic
/// (this module's own doc has the full flow). Logs the categorized result
/// exactly once, for every outcome, mirroring [`run`]'s own shape (and its
/// own reasoning for scoping `?` to an inner `async` block rather than
/// this function's own body, so a connect-time failure still reaches the
/// logging match below).
async fn open(
    pg_config: tokio_postgres::Config,
    tls_mode: TlsMode,
) -> Result<Box<dyn DbSession>, ConnectionFailure> {
    let result: Result<Box<dyn DbSession>, ConnectionFailure> = async {
        match tls_mode {
            TlsMode::Disable => {
                let (client, connection) = pg_config
                    .connect(NoTls)
                    .await
                    .map_err(|source| error::map_connect_error(&source, &pg_config))?;
                establish_session(client, connection)
            }
            TlsMode::Require => {
                let connector = tls::danger_accepting_connector();
                let (client, connection) = pg_config
                    .connect(connector)
                    .await
                    .map_err(|source| error::map_connect_error(&source, &pg_config))?;
                establish_session(client, connection)
            }
            TlsMode::VerifyFull => {
                let connector = tls::native_roots_connector()?;
                let (client, connection) = pg_config
                    .connect(connector)
                    .await
                    .map_err(|source| error::map_connect_error(&source, &pg_config))?;
                establish_session(client, connection)
            }
        }
    }
    .await;

    match &result {
        Ok(_) => tracing::info!("open_session succeeded"),
        Err(failure) => tracing::warn!(failure = ?failure, "open_session failed"),
    }

    result
}

/// Applies the version gate (`gateway::version`, reused verbatim from
/// `test_connection`'s own [`finish`] -- see that module's own doc for the
/// gate's exact "fails open on an unparseable `server_version`" caveat,
/// which applies at this call site completely unchanged: it is a UX aid
/// for a real, known-unsupported server, never an airtight boundary) to a
/// freshly connected `client`/`connection` pair. A supported server is
/// handed to [`session::PgSession::establish`], which spawns the
/// connection's persistent driver task and keeps it open; a rejected one
/// is closed immediately, the same as any other rejected `open_session`
/// attempt -- there is no session to leak since one was never handed
/// anywhere. Unlike `test_connection`'s `finish`, this runs no query at
/// all: core's `DbSession` port exposes no query surface at this feature's
/// scope (`pg_schema_core::ports::db_gateway::DbSession`'s own doc --
/// later features extend it), so there is nothing here for one to prove
/// beyond the version gate itself.
fn establish_session<S>(
    client: Client,
    connection: Connection<Socket, S>,
) -> Result<Box<dyn DbSession>, ConnectionFailure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let server_version = connection.parameter("server_version").map(str::to_owned);

    if let Some(failure) = server_version
        .as_deref()
        .and_then(version::reject_if_unsupported)
    {
        drop(client);
        drop(connection);
        return Err(failure);
    }

    Ok(session::PgSession::establish(client, connection))
}

/// Recovers a queryable [`tokio_postgres::Client`] handle from an opaque
/// `&dyn DbSession` -- the seam `pg_schema_core::reverse_engineering`'s
/// own module doc anticipated ("How a concrete `Introspector`
/// implementation recovers a queryable connection from that opaque
/// reference ... is left to whichever adapter-pg task first implements
/// this port"; `pg_schema_core::ports::db_gateway`'s own "Recovering a
/// concrete session" section has the full mechanism rationale).
///
/// `DbSession: Send + std::any::Any` makes `session as &dyn Any` a plain,
/// stable trait-upcasting coercion, so this is nothing more than an
/// ordinary `downcast_ref` plus [`session::PgSession::client_handle`]'s
/// own brief lock-and-clone. `None` covers two different cases, neither
/// of which this function distinguishes for its caller (task 10's
/// `introspection` module maps both to
/// `IntrospectionFailure::ConnectionLost` uniformly -- see that module's
/// own doc for why one failure variant is enough):
///
/// - `session` is not actually a [`session::PgSession`] at all. Never
///   true in production -- this crate's `open_session` is the only place
///   in the whole application that ever constructs a `Box<dyn DbSession>`
///   trait object, and it always constructs a `PgSession` -- so this
///   shape can only be reached by a test double standing in for a
///   `DbSession`, which is a caller/test-setup mistake, not a domain
///   failure worth a panic here.
/// - `session` *is* a `PgSession`, but its connection has already closed
///   (`PgSession::client_handle`'s own doc has the three ways that
///   happens) -- a genuine, in-production "nothing left to query"
///   outcome.
pub(crate) fn recover_client(session: &dyn DbSession) -> Option<Arc<Client>> {
    (session as &dyn Any)
        .downcast_ref::<session::PgSession>()
        .and_then(session::PgSession::client_handle)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionFailure, ConnectionName, DatabaseName, Host, Port, TlsMode,
        Username,
    };
    use pg_schema_core::ports::{DbGateway, DbSession, DisconnectNotice, Secret};

    use super::{TokioPostgresDbGateway, recover_client, test_support};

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

    mod open_session {
        use super::*;

        #[test]
        fn succeeds_against_a_supported_server() {
            let (port, ready_rx, closed_rx, server) =
                test_support::spawn_server_hanging_after_handshake("17.5");
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let definition = definition_at(port, TlsMode::Disable);
            let (tx, rx) = mpsc::channel();

            let _handle = gateway.open_session(
                &definition,
                None,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            ready_rx
                .recv_timeout(TEST_BOUND)
                .expect("the fixture completes the handshake");
            let session = rx
                .recv_timeout(TEST_BOUND)
                .unwrap()
                .expect("a supported server must yield a live session");

            gateway.disconnect(session);

            // Bounded, same as every other join in this file that depends
            // on the code under test actually closing a socket: a
            // regression in `disconnect`/`PgSession::Drop` must fail this
            // test with a diagnostic, never hang the suite (TESTING.md
            // determinism; cascade finding 1).
            closed_rx.recv_timeout(TEST_BOUND).expect(
                "disconnect must promptly close the connection, observed from the server side",
            );
            server.join().unwrap();
        }

        #[test]
        fn reports_network_unreachable_when_nothing_is_listening() {
            // The categorization logic itself (`error::map_connect_error`) is
            // already exhaustively proven by `test_connection`'s own suite
            // and by `gateway::error`'s dedicated tests, against the exact
            // same function this shares -- this is a wiring proof (does
            // `open_session` actually reach that same mapping), not a repeat
            // of every failure category.
            let port = test_support::refused_port();
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let definition = definition_at(port, TlsMode::Disable);
            let (tx, rx) = mpsc::channel();

            let _handle = gateway.open_session(
                &definition,
                None,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            assert_eq!(
                rx.recv_timeout(TEST_BOUND).unwrap().err(),
                Some(ConnectionFailure::NetworkUnreachable)
            );
        }

        #[test]
        fn rejects_a_server_reporting_a_version_below_the_minimum() {
            let (port, server) = test_support::spawn_server_reporting_version("13.4");
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let definition = definition_at(port, TlsMode::Disable);
            let (tx, rx) = mpsc::channel();

            let _handle = gateway.open_session(
                &definition,
                None,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            assert_eq!(
                rx.recv_timeout(TEST_BOUND).unwrap().err(),
                Some(ConnectionFailure::UnsupportedVersion("13.4".to_string()))
            );
            server.join().unwrap();
        }

        #[test]
        fn cancelling_mid_connect_never_invokes_the_callback_and_releases_the_socket() {
            let (port, ready_rx, closed_rx, server) = test_support::spawn_hanging_server();
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let definition = definition_at(port, TlsMode::Require);
            let (tx, rx) = mpsc::channel();

            let handle = gateway.open_session(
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
                "cancelling must promptly close the half-open socket, observed from the server \
                 side",
            );
            assert!(
                rx.recv_timeout(Duration::from_millis(200)).is_err(),
                "a cancelled open_session must never invoke its callback"
            );

            server.join().unwrap();
        }

        #[test]
        fn cancelling_after_the_handshake_completes_tears_down_the_detached_driver() {
            // Connection-management task 16's "post-connect-phase cancel"
            // scenario: unlike the mid-connect test above (which cancels
            // before the server ever finishes the handshake, so `connect()`
            // itself never resolves), this fixture lets the handshake
            // complete fully -- proving that even once a connection exists
            // and `session::PgSession::establish` has already spawned its
            // own, detached background driver task, cancelling still tears
            // it down rather than leaking it.
            //
            // This test cannot pin *which* of `CancellationHandle::cancel`'s
            // two documented cases (this module's own doc, "Cancellation
            // and teardown") a given run lands in: `ready_rx` only proves
            // the *server* has written the handshake's last byte onto the
            // wire, not that the *client* has already resolved `connect()`
            // and reached `BackgroundRuntime::submit`'s own cancellation
            // check by the time this test calls `cancel()` a moment later
            // -- that ordering is what `runtime.rs`'s own
            // `cancel_that_returns_before_the_job_resolves_still_suppresses_delivery`
            // forces deterministically, which is the test that actually
            // pins bullet 3 (`db_gateway.rs`'s cancellation contract) at
            // this bridge's own layer. Here, both of the following are
            // legitimate, in-contract outcomes, not a symptom of anything
            // unenforced:
            //   - Case A: the connection completed before `cancel()` was
            //     even called -- `CancellationHandle::cancel`'s own doc,
            //     "cancelling an operation that has already completed...
            //     is a no-op". The callback fires normally and this test
            //     is the session's owner, exactly like any other
            //     successful, uncancelled `open_session` caller.
            //   - Case B: `cancel()` was called before the connection
            //     completed. The callback never fires, and
            //     `BackgroundRuntime::submit`'s own plain cancellation flag
            //     is what closes the connection here (self-close).
            // So this test asserts only the one invariant that holds on
            // both sides of that split: the connection is never leaked.
            //
            // That is a deliberate narrowing, accepted with eyes open: this
            // test alone can no longer detect a broken suppression
            // mechanism (a regression here would still pass, since a
            // permanently-delivered callback just takes the Case A branch
            // and self-closes via `gateway.disconnect` every time) --
            // `runtime.rs`'s own deterministic test is now the sole
            // detector for that regression, which is exactly why it exists.
            // The suppression path is not *untested* here, only no longer
            // *asserted*: instrumenting an unmutated build shows Case B
            // still lands on close to every run (measured 29/30 Case B, 1/30
            // Case A), so the path this test's own assertion no longer
            // pins is still exercised on nearly every run, just not on every
            // one, and never authoritatively.
            //
            // One further, deliberately unclosed residual: if a Case A run
            // occurs but the callback's delivery is delayed past the 200ms
            // probe window below (worker-thread starvation on a loaded
            // runner), the `match` wrongly assumes Case B, skips
            // `disconnect`, and the session arrives later with nothing left
            // to read or close it -- reproducing the original symptom
            // through a much narrower window. Real, low-probability, not
            // fixed here (widening the 200ms would only narrow the window
            // further, not close it) -- tracked as a follow-up, not
            // silently accepted as absent.
            let (port, ready_rx, closed_rx, server) =
                test_support::spawn_server_hanging_after_handshake("17.5");
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let definition = definition_at(port, TlsMode::Disable);
            let (tx, rx) = mpsc::channel();

            let handle = gateway.open_session(
                &definition,
                None,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            ready_rx
                .recv_timeout(TEST_BOUND)
                .expect("the server completed the handshake");
            handle.cancel();

            // A short, generous wait settles which case this run landed
            // in, without slowing the far more common ("Case B", callback
            // suppressed) path down to this test's full bound.
            match rx.recv_timeout(Duration::from_millis(200)) {
                Err(_) => {
                    // Case B: `on_complete` never fired.
                    // `BackgroundRuntime::submit`'s own plain cancellation
                    // flag is what closes the connection here (this
                    // module's own doc, "Cancellation and teardown").
                }
                Ok(outcome) => {
                    // Case A: the operation had already completed before
                    // `cancel()` was called -- in-contract, per
                    // `CancellationHandle::cancel`'s own doc. This test is
                    // now the session's owner, exactly like any other
                    // successful, uncancelled `open_session` caller, and
                    // closes it the same way.
                    let session =
                        outcome.expect("a supported server must still yield a live session");
                    gateway.disconnect(session);
                }
            }

            closed_rx.recv_timeout(TEST_BOUND).expect(
                "cancelling after the handshake completed must never leak the connection, on \
                 either side of the Case A / Case B split -- observed as the server side seeing \
                 the socket close",
            );

            server.join().unwrap();
        }
    }

    mod recover_client_tests {
        // Task 10's own downcast mechanism (`recover_client`,
        // `pg_schema_core::ports::db_gateway`'s "Recovering a concrete
        // session" section has the full rationale) proven at the
        // fastest layer that can prove it -- no Docker container
        // needed, since this is purely about the `&dyn DbSession` ->
        // `&dyn Any` -> `PgSession` recovery path, not about catalog
        // query correctness (the Docker-backed
        // `tests/discover_schemas_integration.rs` covers that).
        use super::*;

        #[test]
        fn returns_a_working_handle_for_a_live_pg_session() {
            let (port, ready_rx, closed_rx, server) =
                test_support::spawn_server_hanging_after_handshake("17.5");
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let definition = definition_at(port, TlsMode::Disable);
            let (tx, rx) = mpsc::channel();

            let _handle = gateway.open_session(
                &definition,
                None,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            ready_rx
                .recv_timeout(TEST_BOUND)
                .expect("the fixture completes the handshake");
            let session = rx
                .recv_timeout(TEST_BOUND)
                .unwrap()
                .expect("a supported server must yield a live session");

            assert!(
                recover_client(session.as_ref()).is_some(),
                "a live PgSession must recover a working client handle"
            );

            gateway.disconnect(session);
            closed_rx
                .recv_timeout(TEST_BOUND)
                .expect("disconnect must promptly close the connection");
            server.join().unwrap();
        }

        #[test]
        fn returns_none_for_a_session_that_is_not_a_pg_session() {
            // A minimal `DbSession` double that is deliberately *not* a
            // `PgSession` -- the "test/caller mistake, not a domain
            // failure" shape `recover_client`'s own doc names.
            struct NotAPgSession;
            impl DbSession for NotAPgSession {
                fn on_unsolicited_disconnect(&self, _listener: DisconnectNotice) {}
            }

            assert!(recover_client(&NotAPgSession).is_none());
        }
    }
}
