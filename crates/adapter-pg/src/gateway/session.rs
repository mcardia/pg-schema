//! `PgSession`: the `DbSession` implementation `open_session` (task 16)
//! hands back on success -- holds the live `tokio_postgres::Client` plus
//! drives the connection's own background task for as long as the session
//! stays open.
//!
//! ## Ownership and threading
//!
//! [`PgSession::establish`] spawns exactly one background task, via a bare
//! `tokio::spawn` on whatever runtime is already driving its caller
//! (`gateway.rs`'s `open_session` runs its connect work on
//! `TokioPostgresDbGateway`'s own `BackgroundRuntime`, so this task lands
//! there too, per `runtime.rs`'s "Callback delivery thread" section). That
//! one task both *drives* the connection -- the actual socket I/O
//! `tokio_postgres` needs a task polling it to make any progress at all --
//! and *detects* when that driving ends. [`PgSession`] itself is a thin,
//! `Send` handle around an `Arc<Mutex<Inner>>` that this task and the
//! session's own `Drop` both reach into; no code outside this module ever
//! needs to touch the async runtime again once `establish` returns --
//! `on_unsolicited_disconnect` and `Drop` are both plain, synchronous,
//! non-blocking operations against that shared mutex (never `block_on`,
//! per `runtime.rs`'s own hazard note), so the sync Qt thread -- this
//! port's real caller (`db_gateway.rs`'s own module doc) -- can use either
//! one safely.
//!
//! ## Unsolicited-disconnect detection
//!
//! The one task this module spawns awaits the raw
//! `tokio_postgres::Connection` future to its own completion -- the same
//! future that must be polled by *something* for the connection to work at
//! all. That future resolves (`Ok(())` or `Err(_)`) exactly when the
//! connection ends, for whatever reason: the `Client`'s own request
//! channel closing (every sender dropped) or a genuine socket-level error
//! (the server closing the connection out from under an otherwise-idle
//! session -- the spec's "a connection dropped mid-session" case). Both
//! look identical from this task's own vantage point once the `Connection`
//! future actually resolves, so what tells them apart is not that future's
//! own `Result`, but `Inner::client` itself:
//!
//! - [`PgSession`]'s `Drop` clears `client` -- unconditionally, on every
//!   drop, whether that drop happens via an explicit `DbGateway::disconnect`
//!   (which merely drops the boxed session it was handed -- `gateway.rs`'s
//!   own `disconnect`), or via a cancelled `open_session` discarding a
//!   session nobody will ever receive (`db_gateway.rs`'s cancellation
//!   contract: "the implementation closes that connection itself" -- the
//!   post-cancel self-close case).
//! - The driver releases the client when the connection completes and retains
//!   unsolicited completion until a listener is registered. A notification
//!   wakes the original driver task, so registration never invokes callbacks
//!   synchronously. Explicit close wakes and cancels any pending delivery.
//!   The callback is taken under the mutex and invoked outside it exactly once.

use std::sync::{Arc, Mutex};

use pg_schema_core::ports::{DbSession, DisconnectNotice};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tokio_postgres::{Client, Connection, Socket};

/// The state [`PgSession`]'s `Drop` and its own background driver task
/// both reach into -- see the module doc's "Unsolicited-disconnect
/// detection" section. `closed` distinguishes explicit teardown from a
/// disconnected session awaiting listener registration.
///
/// `Arc<Client>`, not a bare `Client` -- [`PgSession::client_handle`]
/// needs to hand a `'static`, independently-owned copy of the query
/// surface out to a caller (reverse-engineering task 10's
/// `crate::gateway::recover_client`) that runs it on a wholly different
/// async task/runtime than this one, well after the synchronous call that
/// obtained it has returned; `tokio_postgres::Client` itself is not
/// `Clone` (its query methods take `&self`, so a shared `Arc` is the only
/// way to hand out an owned, cheaply-cloneable reference to it). Wrapping
/// it here, once, is simpler than the alternative of holding this
/// `Mutex`'s guard across an `.await` in every future caller, which would
/// be both a lock-across-await hazard and impossible in practice for a
/// `std::sync::Mutex` guard inside a `Send` future in the first place.
struct Inner {
    client: Option<Arc<Client>>,
    listener: Option<DisconnectNotice>,
    closed: bool,
    delivered: bool,
}

/// The `tokio-postgres` `DbSession` implementation `open_session` hands
/// back on success. See the module doc for its ownership/threading design.
pub(crate) struct PgSession {
    inner: Arc<Mutex<Inner>>,
    notification: Arc<Notify>,
}

impl PgSession {
    /// Takes ownership of an already-connected, already version-gated
    /// `client`/`connection` pair (the caller, `gateway.rs`'s
    /// `establish_session`, has already resolved TLS and checked the
    /// version gate) and spawns the one background task that both drives
    /// the connection and detects an eventual unsolicited disconnect
    /// (module doc). Must be called from inside a live tokio context
    /// (`open_session`'s own job, already running on
    /// `TokioPostgresDbGateway`'s `BackgroundRuntime`) -- `tokio::spawn`
    /// panics otherwise.
    pub(crate) fn establish<S>(
        client: Client,
        connection: Connection<Socket, S>,
    ) -> Box<dyn DbSession>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let inner = Arc::new(Mutex::new(Inner {
            client: Some(Arc::new(client)),
            listener: None,
            closed: false,
            delivered: false,
        }));
        let inner_for_task = Arc::clone(&inner);

        let notification = Arc::new(Notify::new());
        tokio::spawn(drive(connection, inner_for_task, Arc::clone(&notification)));

        Box::new(PgSession {
            inner,
            notification,
        })
    }
}

/// The background task body: drives `connection` to its own completion,
/// then waits for notification registration or explicit teardown.
async fn drive<S>(
    connection: Connection<Socket, S>,
    inner: Arc<Mutex<Inner>>,
    notification: Arc<Notify>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if let Err(source) = connection.await {
        tracing::debug!(%source, "session's connection driver ended with an error");
    }

    {
        let mut guard = inner.lock().unwrap();
        if guard.closed {
            return;
        }
        guard.client = None;
    }
    tracing::warn!("session's connection dropped unexpectedly");
    loop {
        let notified = notification.notified();
        let listener = {
            let mut guard = inner.lock().unwrap();
            if guard.closed {
                return;
            }
            let listener = guard.listener.take();
            if listener.is_some() {
                guard.delivered = true;
            }
            listener
        };
        if let Some(listener) = listener {
            listener();
            return;
        }
        notified.await;
    }
}

impl PgSession {
    /// Returns a cheap, independently-owned clone of the live query
    /// handle -- `None` once this session has already closed, by any of
    /// the three paths that clear `Inner::client` (`Drop`, an explicit
    /// `DbGateway::disconnect`, or an unsolicited
    /// disconnect). `crate::gateway::recover_client` is this method's one
    /// caller -- see that function's own doc for why this is `pub(crate)`
    /// rather than exposed through the `DbSession` port itself.
    ///
    /// Locks only long enough to clone the `Arc` and immediately releases
    /// -- the query a caller goes on to run with the returned handle
    /// happens entirely outside this lock, on whatever async task the
    /// caller itself is running on, never while this session's own
    /// `Mutex` is held.
    pub(crate) fn client_handle(&self) -> Option<Arc<Client>> {
        self.inner.lock().unwrap().client.clone()
    }
}

impl DbSession for PgSession {
    fn on_unsolicited_disconnect(&self, listener: DisconnectNotice) {
        let mut guard = self.inner.lock().unwrap();
        if guard.closed || guard.delivered {
            return;
        }
        guard.listener = Some(listener);
        drop(guard);
        self.notification.notify_one();
    }
}

impl Drop for PgSession {
    fn drop(&mut self) {
        let mut guard = self.inner.lock().unwrap();
        guard.client = None;
        guard.closed = true;
        guard.listener = None;
        drop(guard);
        self.notification.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::Duration;

    use tokio_postgres::Config;
    use tokio_postgres::tls::NoTlsStream;

    use super::{DisconnectNotice, PgSession};
    use crate::gateway::test_support;

    const TEST_BOUND: Duration = Duration::from_secs(5);

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Drives one real (hermetic, loopback-only) `tokio_postgres::connect`
    /// attempt against a fixture server to completion, returning the live
    /// `Client`/`Connection` pair `PgSession::establish` needs -- the same
    /// dedicated-runtime idiom `gateway/error.rs`'s own tests use, for the
    /// same reason: nothing outside `tokio_postgres` can fabricate one of
    /// these values directly.
    fn connect(
        rt: &tokio::runtime::Runtime,
        port: u16,
    ) -> (
        tokio_postgres::Client,
        tokio_postgres::Connection<tokio_postgres::Socket, NoTlsStream>,
    ) {
        let mut config = Config::new();
        config
            .host("127.0.0.1")
            .port(port)
            .user("probe")
            .dbname("probe")
            .connect_timeout(Duration::from_secs(2));

        rt.block_on(config.connect(tokio_postgres::NoTls))
            .expect("the hermetic fixture completes a real, successful handshake")
    }

    /// A notice callback plus a shared flag recording whether it fired --
    /// mirrors `core::session`'s own test helper.
    fn notice() -> (Arc<StdMutex<bool>>, DisconnectNotice) {
        let fired = Arc::new(StdMutex::new(false));
        let flag = Arc::clone(&fired);
        let callback: DisconnectNotice = Box::new(move || {
            *flag.lock().unwrap() = true;
        });
        (fired, callback)
    }

    #[test]
    fn disconnect_before_registration_is_delivered_asynchronously() {
        let rt = runtime();
        let (port, disconnect, server) =
            test_support::spawn_server_that_disconnects_after_handshake("17.5");
        let (client, connection) = connect(&rt, port);
        let session = {
            let _guard = rt.enter();
            PgSession::establish(client, connection)
        };
        disconnect.send(()).unwrap();
        let concrete = (&*session as &dyn std::any::Any)
            .downcast_ref::<PgSession>()
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(TEST_BOUND, async {
                while concrete.client_handle().is_some() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("driver must complete before registration");
        });
        let registration_thread = std::thread::current().id();
        let (tx, rx) = mpsc::channel();
        session.on_unsolicited_disconnect(Box::new(move || {
            tx.send(std::thread::current().id()).unwrap();
        }));
        assert_ne!(rx.recv_timeout(TEST_BOUND).unwrap(), registration_thread);
        let (second_tx, second_rx) = mpsc::channel();
        session.on_unsolicited_disconnect(Box::new(move || {
            let _ = second_tx.send(());
        }));
        assert!(second_rx.recv_timeout(Duration::from_millis(100)).is_err());
        drop(session);
        drop(rt);
        server.join().unwrap();
    }

    #[test]
    fn registry_observes_disconnect_before_connect_registration() {
        use pg_schema_core::connection::DefinitionId;
        use pg_schema_core::session::{SessionRegistry, SessionState};

        let rt = runtime();
        let (port, disconnect, server) =
            test_support::spawn_server_that_disconnects_after_handshake("17.5");
        let (client, connection) = connect(&rt, port);
        let session = {
            let _guard = rt.enter();
            PgSession::establish(client, connection)
        };
        disconnect.send(()).unwrap();
        let concrete = (&*session as &dyn std::any::Any)
            .downcast_ref::<PgSession>()
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(TEST_BOUND, async {
                while concrete.client_handle().is_some() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        });
        let gateway = Arc::new(crate::gateway::TokioPostgresDbGateway::new().unwrap());
        let registry = SessionRegistry::new(gateway);
        let id = DefinitionId::new(1);
        let (tx, rx) = mpsc::channel();
        registry
            .connect(id, session, Box::new(move || tx.send(()).unwrap()))
            .unwrap();
        rx.recv_timeout(TEST_BOUND)
            .expect("registry must receive early disconnect");
        assert_eq!(registry.state(id), SessionState::Disconnected);
        drop(registry);
        drop(rt);
        server.join().unwrap();
    }

    #[test]
    fn dropping_after_early_disconnect_releases_pending_driver() {
        let rt = runtime();
        let (port, disconnect, server) =
            test_support::spawn_server_that_disconnects_after_handshake("17.5");
        let (client, connection) = connect(&rt, port);
        let session = {
            let _guard = rt.enter();
            PgSession::establish(client, connection)
        };
        let concrete = (&*session as &dyn std::any::Any)
            .downcast_ref::<PgSession>()
            .unwrap();
        let state = Arc::downgrade(&concrete.inner);
        disconnect.send(()).unwrap();
        rt.block_on(async {
            tokio::time::timeout(TEST_BOUND, async {
                while concrete.client_handle().is_some() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        });
        drop(session);
        rt.block_on(async {
            tokio::time::timeout(TEST_BOUND, async {
                while state.upgrade().is_some() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("explicit drop must release the pending driver");
        });
        drop(rt);
        server.join().unwrap();
    }

    #[test]
    fn establishing_a_session_never_fires_the_listener_on_its_own() {
        let rt = runtime();
        let (port, _ready_rx, _closed_rx, server) =
            test_support::spawn_server_hanging_after_handshake("17.5");
        let (client, connection) = connect(&rt, port);

        let (fired, listener) = notice();
        let session = {
            let _guard = rt.enter();
            let session = PgSession::establish(client, connection);
            session.on_unsolicited_disconnect(listener);
            session
        };

        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !*fired.lock().unwrap(),
            "a healthy, still-open session must never fire the unsolicited notice"
        );

        drop(session);
        drop(rt);
        server.join().unwrap();
    }

    #[test]
    fn dropping_a_session_never_fires_the_unsolicited_listener() {
        let rt = runtime();
        let (port, _ready_rx, _closed_rx, server) =
            test_support::spawn_server_hanging_after_handshake("17.5");
        let (client, connection) = connect(&rt, port);

        let (fired, listener) = notice();
        let session = {
            let _guard = rt.enter();
            let session = PgSession::establish(client, connection);
            session.on_unsolicited_disconnect(listener);
            session
        };

        drop(session);
        std::thread::sleep(Duration::from_millis(100));

        assert!(
            !*fired.lock().unwrap(),
            "an explicitly dropped (closed) session must never fire the unsolicited-disconnect \
             listener -- the port's own contract"
        );

        drop(rt);
        server.join().unwrap();
    }

    #[test]
    fn a_server_initiated_disconnect_fires_the_listener_exactly_once() {
        let rt = runtime();
        let (port, disconnect, server) =
            test_support::spawn_server_that_disconnects_after_handshake("17.5");
        let (client, connection) = connect(&rt, port);

        let (tx, rx) = mpsc::channel();
        let session = {
            let _guard = rt.enter();
            let session = PgSession::establish(client, connection);
            session.on_unsolicited_disconnect(Box::new(move || {
                let _ = tx.send(());
            }));
            session
        };

        // Only now -- after the listener is registered -- tell the fixture
        // it may simulate the server-initiated disconnect. This makes
        // "registration happens-before disconnect" a program-order
        // guarantee instead of a race against `PgSession`'s own driver
        // task (see `test_support::spawn_server_that_disconnects_after_handshake`'s
        // doc comment for the full rationale).
        disconnect
            .send(())
            .expect("the fixture thread is still waiting on this signal");

        rx.recv_timeout(TEST_BOUND)
            .expect("a server-initiated disconnect must fire the unsolicited-disconnect listener");

        drop(session);
        drop(rt);
        server.join().unwrap();
    }
}
