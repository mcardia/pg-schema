//! Cascade fold-in (Finding 3): the one branch of `secret_store.rs`'s
//! `connect()` no other test reaches — `tokio::time::timeout` actually
//! elapsing, rather than the wrapped `oo7::Keyring::new()` call failing
//! outright. `keyring_absent_service.rs` points at a session-bus address
//! nothing is *listening* on, which fails immediately (ENOENT) and so only
//! exercises `connect`'s `Ok(Err(error))` arm. This test instead points at a
//! throwaway Unix listener that accepts the connection but never completes
//! the D-Bus SASL handshake — a stand-in for a daemon that is running but
//! wedged — which leaves `oo7`/`zbus` waiting on a response that never
//! arrives until `CONNECT_TIMEOUT` (5s) elapses.
//!
//! This intentionally takes several seconds to run (it must actually wait
//! out the timeout); acceptable since it only runs opt-in, behind
//! `keyring-integration-tests`, never in the default fast loop.
#![cfg(feature = "keyring-integration-tests")]

use adapter_secrets::Oo7SecretStore;
use pg_schema_core::ports::SecretStore;
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

/// Mutates `DBUS_SESSION_BUS_ADDRESS`; safe for the same reason
/// `keyring_absent_service.rs` gives — this file compiles to its own
/// single-test binary, so there is no sibling test in the same process to
/// race the mutated variable.
#[test]
fn connect_times_out_against_a_bus_that_accepts_but_never_responds() {
    let socket_path = std::env::temp_dir().join(format!(
        "pg-schema-keyring-integration-test-silent-bus-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&socket_path);
    let listener =
        UnixListener::bind(&socket_path).expect("bind the throwaway silent-bus listener");

    // Accept every connection but never read or write anything on it: the
    // D-Bus SASL handshake `oo7`/`zbus` performs immediately after
    // connecting then waits forever for a response that never comes.
    // `mem::forget` keeps each accepted stream open rather than letting it
    // close (which could unblock the client early with a clean EOF instead
    // of the intended silent hang); the listener thread and its leaked
    // streams end with the test process either way.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            std::mem::forget(stream);
        }
    });

    // SAFETY: see the module doc — this file declares exactly one `#[test]`
    // and compiles to its own binary/process, so there is no sibling test
    // to race the mutated environment variable.
    unsafe {
        std::env::set_var(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", socket_path.display()),
        );
    }

    let store = Oo7SecretStore::new().expect("building the adapter must not require a live bus");

    let start = Instant::now();
    let available = store.is_available();
    let elapsed = start.elapsed();

    let _ = std::fs::remove_file(&socket_path);

    assert!(
        !available,
        "a bus that never completes the handshake must be treated as unavailable"
    );
    assert!(
        elapsed >= Duration::from_secs(4),
        "expected connect() to actually wait out CONNECT_TIMEOUT (5s) rather than fail \
         immediately, took {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(20),
        "the timeout must still bound the wait to a small multiple of CONNECT_TIMEOUT, \
         took {elapsed:?}"
    );
}
