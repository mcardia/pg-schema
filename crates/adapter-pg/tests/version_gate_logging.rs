//! Hermetic (no Docker) proof that `TokioPostgresDbGateway::test_connection`
//! emits its `"test_connection failed"` event, carrying the
//! `UnsupportedVersion` category, for a version-gate rejection
//! (connection-management task 15). `run`'s own failure-logging match
//! (`src/gateway.rs`) is generic over every `ConnectionFailure` variant --
//! `Err(failure) => tracing::warn!(failure = ?failure, ...)` never
//! branches on which variant `failure` is -- so this is a behavioral
//! regression guard against a *future* change accidentally special-casing
//! the version gate with an early return that (like cascade finding 2,
//! `tests/logging.rs`'s own module doc) skips that match, not proof of any
//! new branching logic this task added.
//!
//! Lives in its own file/binary, and duplicates a small wire-protocol
//! fixture rather than reusing `src/gateway/test_support.rs`, for the
//! exact reason `tests/logging.rs` duplicates `refused_port` instead of
//! exposing it from the crate: `tracing::subscriber::set_global_default`
//! only ever succeeds once per process, so proving a *second*, distinct
//! failure category's logging needs its own separate test binary, and
//! `test_support` is `pub(crate)`, invisible from an external `tests/`
//! file. See `tests/logging.rs`'s own module doc for the fuller
//! rationale (including why these must be plain `#[test]`s, not
//! `#[tokio::test]`s).

use std::io;
use std::io::{Read, Write};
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

/// An in-process `Write`r a subscriber under test can be asserted against
/// without touching the filesystem or stdio -- mirrors `tests/logging.rs`'s
/// own `SharedBuffer`.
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

/// Spawns a background thread completing a full, successful, passwordless
/// startup handshake that reports `server_version` as `"13.4"` -- a
/// duplicate, in this file only, of
/// `src/gateway/test_support.rs::spawn_server_reporting_version` (this
/// file's own module doc explains why it cannot simply reuse that
/// `pub(crate)` fixture). See that function's own doc for the full wire-
/// format rationale; not repeated here.
fn spawn_server_reporting_a_below_minimum_version() -> (u16, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();

    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");

        let mut length_bytes = [0u8; 4];
        stream
            .read_exact(&mut length_bytes)
            .expect("read the StartupMessage's 4-byte length prefix");
        let total_length = u32::from_be_bytes(length_bytes) as usize;
        let mut rest = vec![0u8; total_length - length_bytes.len()];
        stream
            .read_exact(&mut rest)
            .expect("read (and discard) the remainder of the StartupMessage");

        let mut auth_ok = Vec::with_capacity(9);
        auth_ok.push(b'R');
        auth_ok.extend_from_slice(&8i32.to_be_bytes());
        auth_ok.extend_from_slice(&0i32.to_be_bytes());
        stream.write_all(&auth_ok).expect("send AuthenticationOk");

        let mut parameter_body = Vec::new();
        parameter_body.extend_from_slice(b"server_version");
        parameter_body.push(0);
        parameter_body.extend_from_slice(b"13.4");
        parameter_body.push(0);
        let mut parameter_status = Vec::with_capacity(5 + parameter_body.len());
        parameter_status.push(b'S');
        parameter_status.extend_from_slice(&(4 + parameter_body.len() as i32).to_be_bytes());
        parameter_status.extend_from_slice(&parameter_body);
        stream
            .write_all(&parameter_status)
            .expect("send ParameterStatus(server_version)");

        stream
            .write_all(&[b'Z', 0, 0, 0, 5, b'I'])
            .expect("send ReadyForQuery");

        let mut probe = [0u8; 1];
        let _ = stream.read(&mut probe);
    });

    (port, handle)
}

#[test]
fn a_version_gate_rejection_emits_its_own_categorized_event() {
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

    let (port, server) = spawn_server_reporting_a_below_minimum_version();
    let gateway =
        TokioPostgresDbGateway::new().expect("build the gateway's own background runtime");
    let definition = ConnectionDefinition::new(
        ConnectionName::new("version-gate-logging-test").unwrap(),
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
        Err(ConnectionFailure::UnsupportedVersion("13.4".to_string())),
        "sanity check: this must actually be the version-gate rejection path this test exists to \
         prove logging for"
    );

    drop(gateway);
    server.join().unwrap();

    let contents = buf.contents();
    assert!(
        contents.contains("test_connection failed"),
        "a version-gate rejection must emit the categorized failure event through the same path \
         every other category uses: {contents}"
    );
    assert!(
        contents.contains("UnsupportedVersion") && contents.contains("13.4"),
        "the failure event must carry its category and the reported version, with no special-\
         casing that drops either: {contents}"
    );
}
