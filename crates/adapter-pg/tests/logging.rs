//! Hermetic (no Docker) proof that `TokioPostgresDbGateway::test_connection`
//! actually emits a `"test_connection failed"` event, carrying the
//! category, for a connect-time failure -- cascade stage-1/2 finding 2:
//! `gateway.rs`'s `run()` used to build its `Result` via `?` directly in
//! its own body, which unwinds out of `run` itself on any connect-time
//! failure (network-unreachable, TLS-failed, auth-failed) *before*
//! reaching the function's own failure-logging block, leaving the two
//! dominant failure categories completely unlogged
//! (`docs/standards/logging-errors.md`'s "errors are logged once, where
//! they are handled"). `run` now scopes that early return to an inner
//! `async` block instead, so every outcome reaches the logging match; this
//! test proves it end to end, through the real `TokioPostgresDbGateway`
//! (not just the categorization function in isolation).
//!
//! Lives in its own file -- a separate compiled test binary, standard
//! Cargo behavior for anything directly under `tests/` -- rather than
//! adding a second `tracing::subscriber::set_global_default` call to
//! `src/gateway.rs`'s or `src/runtime.rs`'s own unit tests:
//! `set_global_default` only ever succeeds once per process, and
//! `runtime.rs`'s own `submitted_job_runs_inside_the_submit_span_and_its_close_records_a_duration`
//! test already claims that one slot within the crate's lib unit-test
//! binary. `cargo-nextest`'s process-per-test isolation would hide a
//! second call to it there, but plain `cargo test` (still a supported
//! local loop per `docs/standards/TESTING.md`) runs every test in one
//! process, where a second `set_global_default` call would race the
//! first, depending on test execution order -- exactly what this separate
//! binary avoids.

use std::io;
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adapter_pg::TokioPostgresDbGateway;
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionFailure, ConnectionName, DatabaseName, Host, Port, TlsMode,
    Username,
};
use tracing_subscriber::prelude::*;

const TEST_BOUND: Duration = Duration::from_secs(5);

/// Binds an ephemeral loopback port and immediately drops the listener --
/// see `src/gateway/test_support.rs`'s own `refused_port` for the
/// rationale; duplicated here in a few lines rather than exposed publicly
/// from the crate just for this one external test file.
fn refused_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    listener.local_addr().unwrap().port()
}

/// An in-process `Write`r a subscriber under test can be asserted against
/// without touching the filesystem or stdio -- mirrors
/// `src/runtime.rs`'s own test-only `SharedBuffer`.
#[derive(Clone, Default)]
struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl SharedBuffer {
    fn contents(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl io::Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_connect_time_failure_emits_its_own_categorized_event() {
    // This is the one test in this binary allowed to install a
    // process-global `tracing` subscriber (`set_global_default` only ever
    // succeeds once per process) -- see this file's own module doc.
    let buf = SharedBuffer::default();
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer({
            let buf = buf.clone();
            move || buf.clone()
        });
    let subscriber = tracing_subscriber::registry().with(layer);
    tracing::subscriber::set_global_default(subscriber)
        .expect("this must be the only test in this binary installing a global subscriber");

    let port = refused_port();
    let gateway =
        TokioPostgresDbGateway::new().expect("build the gateway's own background runtime");
    let definition = ConnectionDefinition::new(
        ConnectionName::new("logging-test").unwrap(),
        Host::new("127.0.0.1").unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("probe").unwrap(),
        Username::new("probe").unwrap(),
        TlsMode::Disable,
    );
    let (tx, rx) = mpsc::channel();

    let _handle = gateway.test_connection(
        &definition,
        None,
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    assert_eq!(
        rx.recv_timeout(TEST_BOUND).unwrap(),
        Err(ConnectionFailure::NetworkUnreachable),
        "sanity check: this must actually be the connect-time failure path this test exists to \
         prove logging for"
    );

    drop(gateway);

    let contents = buf.contents();
    assert!(
        contents.contains("test_connection failed"),
        "a connect-time failure must emit the categorized failure event, not silently skip it \
         via an early `?` return (cascade finding 2): {contents}"
    );
    assert!(
        contents.contains("NetworkUnreachable"),
        "the failure event must carry its category: {contents}"
    );
}
