//! UI: `cxx-qt` bridge and Qt Quick/QML presentation (ADR-002/005). Exposes
//! Rust domain types as QML properties and invokables; all logic stays in
//! Rust, QML stays declarative.
//!
//! The cxx-qt bridge lands in later connection-management tasks; this
//! scaffold only proves the crate builds and its test harness runs.

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
