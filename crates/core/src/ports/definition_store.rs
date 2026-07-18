//! The `DefinitionStore` port: load and save the entire definitions
//! collection to app-level, durable storage (plan.md: "DefinitionStore
//! (load/save the definitions collection)").
//!
//! The adapter-config implementation (task 10) persists canonical JSON in
//! the XDG config directory and owns corrupt-file recovery (task 11); this
//! port fixes only the operations' shape. `load`'s contract already
//! reflects the spec's corruption exception: a corrupt file is the
//! adapter's problem to recover from (backup, then start with an empty
//! list plus a logged warning) — never surfaced here as an error, so
//! `DefinitionStoreError` covers only failures the adapter cannot itself
//! recover from (e.g. the config directory is unwritable).

use crate::connection::DefinitionsCollection;
use thiserror::Error;

/// Failure modes a `DefinitionStore` operation can report. Deliberately
/// carries no `std::io::Error`/`serde_json::Error` payload — those are
/// adapter types that must not leak into the pure core (docs/standards/
/// TESTING.md pure-core guard); the `String` detail is adapter-supplied,
/// log-only context.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DefinitionStoreError {
    /// The collection could not be loaded (beyond a recoverable corrupt
    /// file, which the adapter handles internally per the spec's
    /// exception).
    #[error("failed to load connection definitions: {0}")]
    LoadFailed(String),
    /// The collection could not be saved.
    #[error("failed to save connection definitions: {0}")]
    SaveFailed(String),
}

/// Loads and saves the definitions collection to durable, app-level
/// storage — never inside a project directory (ADR-007 boundary).
pub trait DefinitionStore: Send + Sync {
    /// Loads the persisted collection. An empty collection (no error) is
    /// the correct result the first time the app runs, and also what the
    /// adapter returns after recovering from a corrupt file.
    fn load(&self) -> Result<DefinitionsCollection, DefinitionStoreError>;

    /// Persists `collection`, replacing whatever was previously saved.
    fn save(&self, collection: &DefinitionsCollection) -> Result<(), DefinitionStoreError>;
}
