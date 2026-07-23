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
//!
//! ## `FakeSecretStore` actually stores (task 19)
//!
//! Through task 18, `store`/`retrieve`/`delete` below were dumb stubs
//! (`retrieve` always returned `Ok(None)`, `store`/`delete` touched nothing)
//! — good enough while no test needed a real round trip. Task 19's
//! `ConnectionOpsState::connect` (`crate::view_model`) now resolves a
//! definition's stored secret via `SecretStore::retrieve` before deciding
//! whether to signal "needs password", so its tests need this fake to
//! actually remember what `store` was called with — mirroring
//! `pg_schema_core::ports::fakes::FakeSecretStore`'s own in-memory
//! `HashMap`-backed implementation exactly, just without that fake's
//! `deny_access` toggle (nothing in this crate's tests needs to distinguish
//! `SecretStoreError::AccessDenied` from `Unavailable` — both collapse to
//! "prompt for a password" identically at the `ConnectionOpsState` layer, so
//! the existing `available` toggle alone is enough to exercise the
//! error-returning branch).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use pg_schema_core::connection::{DefinitionId, DefinitionsCollection};
use pg_schema_core::ports::{
    DefinitionStore, DefinitionStoreError, Secret, SecretStore, SecretStoreError,
};

pub(crate) struct FakeSecretStore {
    pub(crate) available: Mutex<bool>,
    secrets: Mutex<HashMap<DefinitionId, Secret>>,
}

impl FakeSecretStore {
    pub(crate) fn new() -> Self {
        Self {
            available: Mutex::new(true),
            secrets: Mutex::new(HashMap::new()),
        }
    }
}

impl SecretStore for FakeSecretStore {
    fn is_available(&self) -> bool {
        *self.available.lock().unwrap()
    }

    fn store(&self, id: DefinitionId, password: Secret) -> Result<(), SecretStoreError> {
        if !self.is_available() {
            return Err(SecretStoreError::Unavailable);
        }
        self.secrets.lock().unwrap().insert(id, password);
        Ok(())
    }

    fn retrieve(&self, id: DefinitionId) -> Result<Option<Secret>, SecretStoreError> {
        if !self.is_available() {
            return Err(SecretStoreError::Unavailable);
        }
        Ok(self.secrets.lock().unwrap().get(&id).cloned())
    }

    fn delete(&self, id: DefinitionId) -> Result<(), SecretStoreError> {
        if !self.is_available() {
            return Err(SecretStoreError::Unavailable);
        }
        self.secrets.lock().unwrap().remove(&id);
        Ok(())
    }
}

pub(crate) struct FakeDefinitionStore {
    fail_save: AtomicBool,
    save_calls: AtomicU32,
    /// Mirrors `pg_schema_core::ports::fakes::FakeDefinitionStore`'s own
    /// `recovery_warning` field (task 20): lets
    /// `DefinitionsModelState::take_recovery_warning`'s pass-through be
    /// exercised without a real `adapter-config` file on disk.
    recovery_warning: Mutex<Option<String>>,
}

impl FakeDefinitionStore {
    pub(crate) fn new() -> Self {
        Self {
            fail_save: AtomicBool::new(false),
            save_calls: AtomicU32::new(0),
            recovery_warning: Mutex::new(None),
        }
    }

    pub(crate) fn set_fail_save(&self, fail: bool) {
        self.fail_save.store(fail, Ordering::SeqCst);
    }

    pub(crate) fn save_call_count(&self) -> u32 {
        self.save_calls.load(Ordering::SeqCst)
    }

    /// Scripts a recovery warning for the next `take_recovery_warning` call
    /// to return — see `pg_schema_core::ports::fakes`'s identically-named
    /// method for the same rationale, applied here.
    pub(crate) fn simulate_recovery_warning(&self, reason: &str) {
        *self.recovery_warning.lock().unwrap() = Some(reason.to_string());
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

    fn take_recovery_warning(&self) -> Option<String> {
        self.recovery_warning.lock().unwrap().take()
    }

    /// Mirrors `pg_schema_core::ports::fakes::FakeDefinitionStore`'s own
    /// `has_recovery_warning`: peeks the same slot `take_recovery_warning`
    /// drains, without draining it — backs `DefinitionsModelState::
    /// has_recovery_warning`'s own delegation test.
    fn has_recovery_warning(&self) -> bool {
        self.recovery_warning.lock().unwrap().is_some()
    }
}
