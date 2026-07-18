//! Domain core: pure Rust, no I/O. Owns the `ConnectionDefinition` aggregate,
//! the port traits (`SecretStore`, `DefinitionStore`, `DbGateway`), and the
//! session registry. Zero Qt and zero tokio dependencies — the ADR-003
//! pure-core guard (docs/standards/TESTING.md) fails the build otherwise.
//!
//! Domain types land in later connection-management tasks; this scaffold
//! only proves the crate builds and its test harness runs.

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
