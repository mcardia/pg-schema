//! PostgreSQL adapter: `tokio-postgres` + `rustls` on a dedicated background
//! runtime (ADR-006). Implements `pg_schema_core::ports::DbGateway` — test-connection,
//! open-session, cancellation — plus catalog introspection, DDL apply, and
//! data browsing for later features.
//!
//! Wiring lands in later connection-management tasks; this scaffold only
//! proves the crate builds and its test harness runs.

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
