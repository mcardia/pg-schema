//! Process entry and composition root: wires the UI, domain core, and
//! adapters together and owns the background tokio runtime (ADR-006).
//!
//! Full wiring lands in later connection-management tasks; this scaffold
//! wires the `tracing` subscriber and panic hook (task 2) and otherwise
//! only proves the binary crate builds, runs, and its test harness works.

mod telemetry;

fn main() -> anyhow::Result<()> {
    let _tracing_guard = telemetry::init()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
