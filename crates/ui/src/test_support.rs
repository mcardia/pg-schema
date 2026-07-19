//! Shared `#[cfg(test)]`-only test doubles for the `SecretStore`/
//! `DefinitionStore` ports, reused by more than one module's own test suite
//! (`crate::view_model`, `crate::definitions_model`) — colocated per
//! docs/standards/TESTING.md, kept in its own file only because more than
//! one sibling module needs the same fakes (an ordinary `#[cfg(test)] mod
//! tests` cannot be `use`d from a different module). `crates/core`'s own
//! `ports::fakes` cannot be reused directly: it is `pub(crate)` to that
//! crate and compiled only under its own `#[cfg(test)]`.
//!
//! `FakeDbGateway` is deliberately not here: only `crate::view_model`'s own
//! tests need it (`crate::definitions_model`'s tests never touch
//! `DbGateway`), so it stays local to that module's test submodule (YAGNI).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use pg_schema_core::connection::{DefinitionId, DefinitionsCollection};
use pg_schema_core::ports::{
    DefinitionStore, DefinitionStoreError, Secret, SecretStore, SecretStoreError,
};

pub(crate) struct FakeSecretStore {
    pub(crate) available: Mutex<bool>,
}

impl FakeSecretStore {
    pub(crate) fn new() -> Self {
        Self {
            available: Mutex::new(true),
        }
    }
}

impl SecretStore for FakeSecretStore {
    fn is_available(&self) -> bool {
        *self.available.lock().unwrap()
    }

    fn store(&self, _id: DefinitionId, _password: Secret) -> Result<(), SecretStoreError> {
        if self.is_available() {
            Ok(())
        } else {
            Err(SecretStoreError::Unavailable)
        }
    }

    fn retrieve(&self, _id: DefinitionId) -> Result<Option<Secret>, SecretStoreError> {
        Ok(None)
    }

    fn delete(&self, _id: DefinitionId) -> Result<(), SecretStoreError> {
        Ok(())
    }
}

pub(crate) struct FakeDefinitionStore {
    fail_save: AtomicBool,
    save_calls: AtomicU32,
}

impl FakeDefinitionStore {
    pub(crate) fn new() -> Self {
        Self {
            fail_save: AtomicBool::new(false),
            save_calls: AtomicU32::new(0),
        }
    }

    pub(crate) fn set_fail_save(&self, fail: bool) {
        self.fail_save.store(fail, Ordering::SeqCst);
    }

    pub(crate) fn save_call_count(&self) -> u32 {
        self.save_calls.load(Ordering::SeqCst)
    }
}

impl DefinitionStore for FakeDefinitionStore {
    fn load(&self) -> Result<DefinitionsCollection, DefinitionStoreError> {
        Ok(DefinitionsCollection::new())
    }

    fn save(&self, _collection: &DefinitionsCollection) -> Result<(), DefinitionStoreError> {
        self.save_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_save.load(Ordering::SeqCst) {
            Err(DefinitionStoreError::SaveFailed("simulated".to_string()))
        } else {
            Ok(())
        }
    }
}
