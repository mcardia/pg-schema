//! PostgreSQL adapter: `tokio-postgres` + `rustls` on a dedicated background
//! runtime (ADR-006). Implements `pg_schema_core::ports::DbGateway` — test-connection,
//! open-session, disconnect, cancellation — plus catalog introspection, DDL
//! apply, and data browsing for later features.
//!
//! Task 13 lands the background runtime bootstrap and channel-bridge
//! skeleton (`runtime`) the `DbGateway` implementation (tasks 14-16) spawns
//! its work on. Task 14 lands `test_connection`; task 16 lands
//! `open_session`/`disconnect` and the full `impl DbGateway for
//! TokioPostgresDbGateway` tying all three together — see the `gateway`
//! module's own doc for the connect pipeline both `test_connection` and
//! `open_session` share, and `gateway::session` for the live-session
//! ownership and unsolicited-disconnect design.

mod gateway;
mod runtime;

pub use gateway::TokioPostgresDbGateway;
pub use runtime::BackgroundRuntime;
