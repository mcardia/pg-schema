//! App config adapter: persists app-level state (connection metadata, theme
//! override, recent projects) as canonical JSON in the XDG config directory.
//! Implements `pg_schema_core::ports::DefinitionStore` for connection definitions.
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
