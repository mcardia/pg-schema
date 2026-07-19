//! Task 12's "real Secret Service round-trip" integration test
//! (specs/connection-management/plan.md's test-strategy table:
//! "adapter-secrets | Integration (D-Bus session with test keyring;
//! CI-optional) | Real Secret Service round-trip"). Exercises
//! `Oo7SecretStore` against whichever Secret Service the developer's own
//! session D-Bus bus actually has (GNOME Keyring, KWallet, ...) — there is
//! no portable way to spin up a throwaway *Secret Service provider* from
//! this crate's own tests (unlike a throwaway D-Bus *bus*, which
//! `keyring_absent_service.rs` does use, a throwaway provider is a whole
//! keyring daemon, not something this crate can start); the attribute
//! scheme (`xdg:schema` + `application` = `"pg-schema"`, secret_store.rs's
//! module doc) keeps this test's item from ever being confused with a real
//! saved connection, and [`Cleanup`] deletes it unconditionally, including
//! on assertion failure, so nothing outlives the test either way.
//!
//! Gated behind the `keyring-integration-tests` feature; skips at runtime
//! (rather than failing) when no persistent store is reachable, since that
//! is a legitimate, already-tested-elsewhere outcome
//! (`keyring_absent_service.rs`) rather than this test's own concern.
#![cfg(feature = "keyring-integration-tests")]

use adapter_secrets::Oo7SecretStore;
use pg_schema_core::connection::DefinitionId;
use pg_schema_core::ports::{Secret, SecretStore};

/// A large, fixed id distinguishing this test's item from any real saved
/// connection — belt-and-braces alongside the attribute scheme's own
/// `xdg:schema`/`application` namespacing.
const TEST_DEFINITION_ID: u64 = 999_000_001;

/// Deletes the test item on drop, including when the test panics on a
/// failed assertion partway through — so a failing run never leaves an
/// item behind in the developer's real keyring.
struct Cleanup<'a> {
    store: &'a Oo7SecretStore,
    id: DefinitionId,
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let _ = self.store.delete(self.id);
    }
}

#[test]
fn round_trips_store_retrieve_and_delete_against_the_real_secret_service() {
    let store = Oo7SecretStore::new().expect("building the adapter must not require a live bus");
    if !store.is_available() {
        eprintln!(
            "skipping round_trips_store_retrieve_and_delete_against_the_real_secret_service: \
             no persistent secret store is reachable on this session bus"
        );
        return;
    }

    let id = DefinitionId::new(TEST_DEFINITION_ID);
    let _cleanup = Cleanup { store: &store, id };

    store
        .store(id, Secret::new("pg-schema-integration-test-secret"))
        .expect("store must succeed against a reachable Secret Service");

    assert_eq!(
        store.retrieve(id).unwrap(),
        Some(Secret::new("pg-schema-integration-test-secret")),
        "retrieve must round-trip exactly what was stored"
    );

    store.delete(id).expect("delete must succeed");

    assert_eq!(
        store.retrieve(id).unwrap(),
        None,
        "a deleted item must no longer be retrievable"
    );
}
