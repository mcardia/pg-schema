//! UI: `cxx-qt` bridge and Qt Quick/QML presentation (ADR-002/005). Exposes
//! Rust domain types as QML properties and invokables; all logic stays in
//! Rust, QML stays declarative (docs/standards/QT-QML.md).
//!
//! ## Layout
//!
//! - [`view_model`] — pure Rust, no `cxx-qt`/Qt dependency: row mapping, CRUD
//!   validation flow, and connection-operation orchestration. Fully unit
//!   tested (docs/standards/TESTING.md); read this module first.
//! - `definitions_model` — the `cxx-qt` bridge exposing
//!   `qobject::DefinitionsModel` (a `QAbstractListModel`) with the CRUD
//!   invokables, thinly delegating to [`view_model::DefinitionsModelState`].
//! - `connection_manager` — the `cxx-qt` bridge exposing
//!   `qobject::ConnectionManagerBridge` with the test-connection/connect/
//!   disconnect invokables and their async result signals, thinly delegating
//!   to [`view_model::ConnectionOpsState`].
//!
//! ## Threading (ADR-006, docs/standards/CXX-QT.md)
//!
//! Every `#[qinvokable]` on both bridge QObjects runs on the Qt thread —
//! `cxx-qt`'s own rule ("A QObject is touched only from the Qt thread. No
//! exceptions."). `DbGateway` operations are fire-and-forget: the
//! completion callback may run on whichever background/runtime thread the
//! real `adapter-pg` gateway (task 20) drives its work on, so both bridge
//! files marshal it back onto the Qt thread with `self.qt_thread()` /
//! `CxxQtThread::queue(...)` (the `Threading` trait) before touching any
//! `QObject` property or signal — the only channel from a worker thread into
//! the UI CXX-QT.md sanctions. `SecretStore`/`DefinitionStore` operations,
//! by contrast, are plain, synchronous, blocking calls
//! (`CredentialLifecycle`/`DefinitionsModelState`'s own doc), invoked
//! directly inside a CRUD invokable's call stack — never spawned onto a
//! background thread, never queued. This is exactly what
//! `adapter-secrets::Oo7SecretStore`'s rustdoc requires of *any* caller: its
//! "never call from inside a tokio runtime" precondition holds here because
//! the Qt thread this crate's invokables run on is a plain OS thread that
//! this crate never wraps in — or calls out from — a `tokio::runtime::Runtime`.
//! Nothing in `crates/ui` links `tokio` at all (see `Cargo.toml`); the only
//! tokio runtimes in the process are the ones `adapter-pg` and
//! `adapter-secrets` each own privately (ADR-006's "two event loops must
//! never entangle" rule, generalized to the third, independent runtime
//! `adapter-secrets` owns) — this crate's bridge invokables call into
//! `SecretStore`/`DefinitionStore` from the Qt thread, which is never inside
//! either of those runtimes' contexts.

pub mod connection_manager;
pub mod definitions_model;
#[cfg(test)]
mod test_support;
pub mod view_model;
