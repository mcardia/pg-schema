//! Process entry and composition root: wires the UI, domain core, and
//! adapters together and owns the background tokio runtime (ADR-006).
//!
//! Wiring lands in later connection-management tasks; this scaffold only
//! proves the binary crate builds, runs, and its test harness works.

fn main() {}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
