//! Secret storage adapter: stores and reads connection credentials via the
//! Secret Service D-Bus API or the Flatpak Secret portal, selected
//! transparently by `oo7` (ADR-004). Implements `pg_schema_core::ports::SecretStore`.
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
