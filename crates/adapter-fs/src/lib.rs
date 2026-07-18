//! Project storage adapter: canonical, schema-validated read/write of the
//! JSON project directory with atomic saves (ADR-007).
//!
//! Wiring lands in the project-save-load feature; this scaffold only proves
//! the crate builds and its test harness runs.

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
