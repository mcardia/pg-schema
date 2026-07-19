//! PostgreSQL adapter: `tokio-postgres` + `rustls` on a dedicated background
//! runtime (ADR-006). Implements `pg_schema_core::ports::DbGateway` — test-connection,
//! open-session, cancellation — plus catalog introspection, DDL apply, and
//! data browsing for later features.
//!
//! Task 13 lands the background runtime bootstrap and channel-bridge
//! skeleton (`runtime`) the `DbGateway` implementation (tasks 14-16) spawns
//! its work on. Task 14 lands `test_connection` itself
//! ([`TokioPostgresDbGateway`], the `gateway` module) — as an inherent
//! method only, not yet the full `impl DbGateway`; see that module's own
//! doc for why `open_session`/`disconnect` (and the trait impl tying all
//! three together) wait for task 16.

mod gateway;
mod runtime;

pub use gateway::TokioPostgresDbGateway;
pub use runtime::BackgroundRuntime;
