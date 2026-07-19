//! Cascade fold-in (Finding 4): the ADR-004 degradation `WARN`
//! (`secret_store.rs`'s `warn_unavailable_once`) must fire once per standing
//! unavailable period, not once per call — otherwise a system with no
//! keyring at all would fill its log with an identical line on every single
//! `SecretStore` call for the whole session
//! (docs/standards/logging-errors.md's "once per key" precedent, applied
//! here per adapter instance). Exercised the same way
//! `keyring_absent_service.rs` manufactures an "absent service" condition
//! (a session-bus address nothing listens on) — no live keyring needed, so
//! this test's only reason for living behind the `keyring-integration-tests`
//! feature (rather than being a default unit test) is consistency with the
//! other env-mutating tests in this crate, all of which use the same
//! one-test-per-file isolation technique for the same reason.
#![cfg(feature = "keyring-integration-tests")]

use adapter_secrets::Oo7SecretStore;
use pg_schema_core::ports::SecretStore;
use std::io;
use std::sync::{Arc, Mutex};

/// In-process capture writer for `tracing_subscriber`, the same pattern
/// `crates/adapter-config/src/connections.rs`'s own tests use.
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

fn capturing_subscriber(buf: SharedBuffer) -> impl tracing::Subscriber + Send + Sync {
    use tracing_subscriber::prelude::*;

    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(move || buf.clone());
    tracing_subscriber::registry().with(layer)
}

/// Mutates `DBUS_SESSION_BUS_ADDRESS`; safe for the same reason
/// `keyring_absent_service.rs` gives — this file compiles to its own
/// single-test binary, so there is no sibling test in the same process to
/// race the mutated variable.
#[test]
fn degradation_warning_fires_once_across_repeated_failed_calls() {
    // SAFETY: see the module/function doc — the only test in this process.
    unsafe {
        std::env::set_var(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/tmp/pg-schema-keyring-integration-test-warn-dedup-bus",
        );
    }

    let store = Oo7SecretStore::new().expect("building the adapter must not require a live bus");
    let buf = SharedBuffer::default();
    let subscriber = capturing_subscriber(buf.clone());

    tracing::subscriber::with_default(subscriber, || {
        assert!(
            !store.is_available(),
            "the bogus bus address is unreachable"
        );
        assert!(
            !store.is_available(),
            "still unreachable on the second call"
        );
        assert!(!store.is_available(), "still unreachable on the third call");
    });

    let contents = buf.contents();
    let occurrences = contents
        .matches("no persistent secret store is reachable")
        .count();
    assert_eq!(
        occurrences, 1,
        "expected exactly one degradation WARN across three failed calls, got: {contents}"
    );
}
