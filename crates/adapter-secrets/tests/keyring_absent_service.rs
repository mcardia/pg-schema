//! Task 12's "absent-service detection" integration test: `Oo7SecretStore`
//! must report `is_available() == false` (never hang, never panic) when no
//! Secret Service is reachable — pointing the process at a session-bus
//! address nothing listens on is the deterministic way to produce exactly
//! that condition without touching whatever real keyring daemon (if any)
//! the developer's own session bus has.
//!
//! Gated behind the `keyring-integration-tests` feature
//! (docs/standards/TESTING.md: "container-backed [here: keyring-backed]
//! tests are gated ... so the default loop stays fast"); with the feature
//! off, `#![cfg(feature = "keyring-integration-tests")]` below strips this
//! entire file to an empty crate, so it still compiles and contributes zero
//! (trivially passing) tests to a default `cargo nextest run --workspace`.
#![cfg(feature = "keyring-integration-tests")]

use adapter_secrets::Oo7SecretStore;
use pg_schema_core::ports::SecretStore;

/// Mutates the process-wide `DBUS_SESSION_BUS_ADDRESS` environment variable.
/// Safe here specifically because this file compiles to its own single-test
/// binary (one `tests/*.rs` file = one process, for both `cargo test` and
/// `cargo nextest`) with no other test in the same process to race with —
/// the same reasoning that would make this unsound in a multi-test file,
/// where a second test could observe or restore the variable concurrently.
#[test]
fn absent_secret_service_is_detected_without_hanging() {
    // SAFETY: see the function/module doc — this is the only test in this
    // process.
    unsafe {
        std::env::set_var(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/tmp/pg-schema-keyring-integration-test-nonexistent-bus",
        );
    }

    let store = Oo7SecretStore::new().expect("building the adapter must not require a live bus");

    let start = std::time::Instant::now();
    let available = store.is_available();
    let elapsed = start.elapsed();

    assert!(
        !available,
        "no Secret Service is reachable at a bogus bus address"
    );
    assert!(
        elapsed < std::time::Duration::from_secs(10),
        "absence detection must be bounded (task 12: never a hang), took {elapsed:?}"
    );
}
