//! PostgreSQL adapter: `tokio-postgres` + `rustls` on a dedicated background
//! runtime (ADR-006). Implements `pg_schema_core::ports::DbGateway` — test-connection,
//! open-session, cancellation — plus catalog introspection, DDL apply, and
//! data browsing for later features.
//!
//! Task 13 lands the background runtime bootstrap and channel-bridge
//! skeleton (`runtime`) the `DbGateway` implementation (tasks 14-16) spawns
//! its work on; the port implementation itself lands with those tasks.

mod runtime;

pub use runtime::BackgroundRuntime;
