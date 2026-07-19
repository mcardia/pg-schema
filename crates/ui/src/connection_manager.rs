//! The `cxx-qt` bridge for the connection-manager controller
//! (`specs/connection-management/tasks.md` task 17): test-connection,
//! connect, disconnect, and their async result signals, over the shared,
//! read-only view of the collection `crate::definitions_model` owns and
//! mutates. See `crate` (this crate's root doc) for the threading rules and
//! `crate::view_model` for the actual logic — this file converts boundary
//! types and marshals results onto the Qt thread; it makes no connection
//! decision of its own.
//!
//! ## Thread marshaling (ADR-006, docs/standards/CXX-QT.md)
//!
//! `test_connection`/`connect_session` are fire-and-forget: `DbGateway`
//! returns immediately and delivers its outcome later, from whatever thread
//! the real adapter's background runtime happens to run on (never the Qt
//! thread) — `crate::view_model::ConnectionOpsState`'s own doc. Every
//! completion closure below is therefore built around a `CxxQtThread`
//! obtained from `self.qt_thread()` *before* the fire-and-forget call is
//! made, and does nothing but call `qt_thread.queue(...)` — no property
//! mutation, no signal emission ever happens directly on whatever thread the
//! closure itself runs on. `queue`'s own closure, which *does* touch the
//! `QObject` (emitting the actual result signal), only ever runs once the Qt
//! event loop dispatches it, back on the Qt thread. This is the one and only
//! channel from the adapter's worker/background threads into this QObject,
//! matching `docs/standards/CXX-QT.md`'s "Threading" rule to the letter.
//!
//! `disconnect_session` needs no such marshaling: `SessionRegistry::disconnect`
//! is itself non-blocking and safe to call directly from the Qt thread
//! (`crate::view_model::ConnectionOpsState::disconnect`'s own doc).

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// The connection-manager controller: test-connection, connect,
        /// disconnect, and connected-state queries. `lastError` carries the
        /// most recent rejection not otherwise covered by a result signal
        /// (currently: looking up an id no longer present in the shared
        /// collection).
        #[qobject]
        #[qml_element]
        #[qproperty(QString, last_error, cxx_name = "lastError")]
        type ConnectionManagerBridge = super::ConnectionManagerBridgeRust;

        /// Attempts a real connection plus `SELECT version()`, without
        /// keeping it open. The outcome arrives later via `testSucceeded`
        /// or `testFailed`, never as this call's return value — an empty
        /// `password` means no password was supplied (spec: connecting
        /// without a stored password prompts for it; resolving that secret
        /// is the caller's job, task 19's QML flow). Returns `false`
        /// immediately, without starting anything, if `id` no longer names
        /// a saved definition.
        #[cxx_name = "testConnection"]
        #[qinvokable]
        fn test_connection(
            self: Pin<&mut ConnectionManagerBridge>,
            id: i64,
            password: &QString,
        ) -> bool;

        /// Cancels the most recently started `testConnection`, if it has
        /// not already completed — a best-effort request
        /// (`pg_schema_core::ports::db_gateway`'s cancellation contract: the
        /// result signal may still fire).
        #[cxx_name = "cancelTestConnection"]
        #[qinvokable]
        fn cancel_test_connection(self: Pin<&mut ConnectionManagerBridge>);

        /// Opens a live session from the definition at `id`. The outcome
        /// arrives later via `sessionConnected`, `sessionConnectFailed`, or
        /// `sessionAlreadyConnected`. Returns `false` immediately if `id` no
        /// longer names a saved definition.
        #[cxx_name = "connectSession"]
        #[qinvokable]
        fn connect_session(
            self: Pin<&mut ConnectionManagerBridge>,
            id: i64,
            password: &QString,
        ) -> bool;

        /// Cancels the most recently started `connectSession`, if it has
        /// not already completed (same best-effort contract as
        /// `cancelTestConnection`).
        #[cxx_name = "cancelConnectSession"]
        #[qinvokable]
        fn cancel_connect_session(self: Pin<&mut ConnectionManagerBridge>);

        /// Closes the live session registered for `id`, if any. Non-blocking
        /// (see the module doc); returns whether a session was actually
        /// registered to close.
        #[cxx_name = "disconnectSession"]
        #[qinvokable]
        fn disconnect_session(self: Pin<&mut ConnectionManagerBridge>, id: i64) -> bool;

        /// Whether a live session is currently registered for `id`.
        #[cxx_name = "isConnected"]
        #[qinvokable]
        fn is_connected(self: &ConnectionManagerBridge, id: i64) -> bool;
    }

    unsafe extern "RustQt" {
        /// `testConnection` succeeded; `server_version` is the string the
        /// server reported (spec: "success is reported ... with server
        /// version").
        #[qsignal]
        #[cxx_name = "testSucceeded"]
        fn test_succeeded(
            self: Pin<&mut ConnectionManagerBridge>,
            id: i64,
            server_version: &QString,
        );

        /// `testConnection` failed; `category` is one of the four
        /// `ConnectionFailure` categories (`crate::connection_manager`'s own
        /// `failure_category` mapping), `detail` a log-only description
        /// (never shown verbatim to the user — task 19 maps `category` to
        /// an i18n key, docs/standards/logging-errors.md).
        #[qsignal]
        #[cxx_name = "testFailed"]
        fn test_failed(
            self: Pin<&mut ConnectionManagerBridge>,
            id: i64,
            category: i32,
            detail: &QString,
        );

        /// `connectSession` succeeded and the session is now registered.
        #[qsignal]
        #[cxx_name = "sessionConnected"]
        fn session_connected(self: Pin<&mut ConnectionManagerBridge>, id: i64);

        /// `connectSession` failed with a categorized connection failure
        /// (same `category`/`detail` shape as `testFailed`).
        #[qsignal]
        #[cxx_name = "sessionConnectFailed"]
        fn session_connect_failed(
            self: Pin<&mut ConnectionManagerBridge>,
            id: i64,
            category: i32,
            detail: &QString,
        );

        /// `connectSession` was rejected because a session for `id` is
        /// already registered (a redundant connect, e.g. a double-click
        /// race) — the redundant session was still closed via `DbGateway`,
        /// never leaked.
        #[qsignal]
        #[cxx_name = "sessionAlreadyConnected"]
        fn session_already_connected(self: Pin<&mut ConnectionManagerBridge>, id: i64);

        /// A live session for `id` transitioned to disconnected —
        /// `unsolicited` distinguishes an explicit `disconnectSession` call
        /// (`false`) from the server or network dropping the connection out
        /// from under an otherwise-idle session (`true`; spec: "a
        /// connection dropped mid-session changes state to disconnected
        /// with a notice").
        #[qsignal]
        #[cxx_name = "sessionDisconnected"]
        fn session_disconnected(
            self: Pin<&mut ConnectionManagerBridge>,
            id: i64,
            unsolicited: bool,
        );
    }

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` — the module
    // doc's "Thread marshaling" section is the only place this crate calls
    // it, and only to reach the Qt thread from a `DbGateway` completion
    // callback running on some other thread.
    impl cxx_qt::Threading for ConnectionManagerBridge {}
}

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;

use pg_schema_core::connection::{ConnectionFailure, DefinitionId, DefinitionsCollection};
use pg_schema_core::ports::{CancellationHandle, DbGateway, Secret};
use pg_schema_core::session::SessionState;

use crate::view_model::{ConnectResult, ConnectionOpsState, LookupError};

fn optional_secret(password: &QString) -> Option<Secret> {
    if password.is_empty() {
        None
    } else {
        Some(Secret::new(password.to_string()))
    }
}

/// Maps a [`ConnectionFailure`] to the `(category, detail)` pair
/// `testFailed`/`sessionConnectFailed` carry. `category` is a stable,
/// small int (0..=3, in the enum's own declaration order) rather than the
/// variant name itself, so QML/i18n (task 19) can switch on it without any
/// string matching; `detail` is `ConnectionFailure`'s own `Display` text —
/// log-only, per that type's own doc.
fn failure_category(failure: &ConnectionFailure) -> i32 {
    match failure {
        ConnectionFailure::NetworkUnreachable => 0,
        ConnectionFailure::AuthFailed => 1,
        ConnectionFailure::TlsFailed => 2,
        ConnectionFailure::UnsupportedVersion(_) => 3,
    }
}

/// The backing Rust struct for [`qobject::ConnectionManagerBridge`]. `state`
/// is `None` until [`qobject::ConnectionManagerBridge::configure`] runs
/// (mirrors `crate::definitions_model`'s identical pattern — see that
/// module's "Configuring before use" section, which applies here
/// unchanged). The two handles let `cancelTestConnection`/
/// `cancelConnectSession` reach the most recently started attempt of each
/// kind.
#[derive(Default)]
pub struct ConnectionManagerBridgeRust {
    state: Option<ConnectionOpsState>,
    last_error: QString,
    test_handle: Option<Box<dyn CancellationHandle>>,
    connect_handle: Option<Box<dyn CancellationHandle>>,
}

impl qobject::ConnectionManagerBridge {
    /// Wires this controller to `DbGateway` and the collection it shares
    /// (read-only) with the sibling `DefinitionsModel`. Plain Rust method,
    /// never exposed to QML — see `crate::definitions_model`'s "Configuring
    /// before use" section; the same rationale applies here.
    pub fn configure(
        self: Pin<&mut Self>,
        gateway: Arc<dyn DbGateway>,
        definitions: Arc<Mutex<DefinitionsCollection>>,
    ) {
        self.rust_mut().state = Some(ConnectionOpsState::new(gateway, definitions));
    }

    fn state(&self) -> &ConnectionOpsState {
        self.state
            .as_ref()
            .expect("ConnectionManagerBridge::configure must be called before use")
    }

    pub fn test_connection(mut self: Pin<&mut Self>, id: i64, password: &QString) -> bool {
        let definition_id = DefinitionId::new(id as u64);
        let credential = optional_secret(password);
        let qt_thread = self.as_mut().qt_thread();

        let outcome =
            self.as_ref()
                .state()
                .test_connection(definition_id, credential, move |result| {
                    let _ = qt_thread.queue(
                        move |mut bridge: Pin<&mut qobject::ConnectionManagerBridge>| {
                            bridge.as_mut().rust_mut().test_handle = None;
                            match result {
                                Ok(outcome) => {
                                    let server_version = QString::from(outcome.server_version());
                                    bridge.as_mut().test_succeeded(id, &server_version);
                                }
                                Err(failure) => {
                                    let category = failure_category(&failure);
                                    let detail = QString::from(&failure.to_string());
                                    bridge.as_mut().test_failed(id, category, &detail);
                                }
                            }
                        },
                    );
                });

        match outcome {
            Ok(handle) => {
                // Clears whatever `lastError` a previous lookup failure left
                // behind — mirrors `DefinitionsModel`'s CRUD invokables,
                // which all clear `lastError` on success; otherwise a stale
                // "no connection definition exists for id N" message would
                // outlive a subsequent, successful `testConnection` call
                // against a valid id (cascade review finding 4). This
                // property only ever reports the synchronous lookup
                // outcome — the async test result itself arrives via
                // `testSucceeded`/`testFailed`, not `lastError`.
                self.as_mut().set_last_error(QString::default());
                self.as_mut().rust_mut().test_handle = Some(handle);
                true
            }
            Err(LookupError::NotFound(missing)) => {
                self.as_mut().set_last_error(QString::from(&format!(
                    "no connection definition exists for id {}",
                    missing.value()
                )));
                false
            }
        }
    }

    pub fn cancel_test_connection(self: Pin<&mut Self>) {
        if let Some(handle) = self.rust_mut().test_handle.take() {
            handle.cancel();
        }
    }

    pub fn connect_session(mut self: Pin<&mut Self>, id: i64, password: &QString) -> bool {
        let definition_id = DefinitionId::new(id as u64);
        let credential = optional_secret(password);
        let qt_thread_for_result = self.as_mut().qt_thread();
        let qt_thread_for_disconnect = self.as_mut().qt_thread();

        let outcome = self.as_ref().state().connect(
            definition_id,
            credential,
            move |result| {
                let _ = qt_thread_for_result.queue(
                    move |mut bridge: Pin<&mut qobject::ConnectionManagerBridge>| {
                        bridge.as_mut().rust_mut().connect_handle = None;
                        match result {
                            ConnectResult::Connected => {
                                bridge.as_mut().session_connected(id);
                            }
                            ConnectResult::Failed(failure) => {
                                let category = failure_category(&failure);
                                let detail = QString::from(&failure.to_string());
                                bridge
                                    .as_mut()
                                    .session_connect_failed(id, category, &detail);
                            }
                            ConnectResult::AlreadyConnected => {
                                bridge.as_mut().session_already_connected(id);
                            }
                        }
                    },
                );
            },
            move || {
                let _ = qt_thread_for_disconnect.queue(
                    move |mut bridge: Pin<&mut qobject::ConnectionManagerBridge>| {
                        bridge.as_mut().session_disconnected(id, true);
                    },
                );
            },
        );

        match outcome {
            Ok(handle) => {
                // See `test_connection`'s identical clear for why (cascade
                // review finding 4).
                self.as_mut().set_last_error(QString::default());
                self.as_mut().rust_mut().connect_handle = Some(handle);
                true
            }
            Err(LookupError::NotFound(missing)) => {
                self.as_mut().set_last_error(QString::from(&format!(
                    "no connection definition exists for id {}",
                    missing.value()
                )));
                false
            }
        }
    }

    pub fn cancel_connect_session(self: Pin<&mut Self>) {
        if let Some(handle) = self.rust_mut().connect_handle.take() {
            handle.cancel();
        }
    }

    pub fn disconnect_session(mut self: Pin<&mut Self>, id: i64) -> bool {
        let definition_id = DefinitionId::new(id as u64);
        let result = self.as_ref().state().disconnect(definition_id);
        if result.is_ok() {
            self.as_mut().session_disconnected(id, false);
        }
        result.is_ok()
    }

    pub fn is_connected(&self, id: i64) -> bool {
        let definition_id = DefinitionId::new(id as u64);
        self.state().state(definition_id) == SessionState::Connected
    }
}
