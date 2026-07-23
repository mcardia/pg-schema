//! The `DefinitionStore` port: load and save the entire definitions
//! collection to app-level, durable storage (plan.md: "DefinitionStore
//! (load/save the definitions collection)").
//!
//! The adapter-config implementation (task 10) persists canonical JSON in
//! the XDG config directory; task 11 adds corrupt-file recovery on top.
//! This port fixes only the operations' shape. `load`'s contract already
//! reflects the spec's corruption exception: a corrupt file is the
//! adapter's problem to recover from (backup, then start with an empty
//! list plus a logged warning) — never surfaced here as an error, so
//! `DefinitionStoreError` covers only failures the adapter cannot itself
//! recover from (e.g. the config directory is unwritable).
//!
//! [`DefinitionStore::take_recovery_warning`] (task 11) is the additive
//! port-level channel for that logged warning: `load` itself cannot carry
//! it without turning a successful recovery into something that looks like
//! a failure, so the warning is a separate, pull-based signal a caller
//! reads after calling `load`.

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

    /// Returns, and clears, a description of the most recent corrupt-file
    /// recovery this store performed during `load` — `None` if no recovery
    /// has happened since the last time this was read (or ever).
    ///
    /// docs/reference/app-config.md's corrupt-file recovery rule requires
    /// the app to state why a concern was reset to its empty/default
    /// state; this is the port-level half of that (task 11), alongside the
    /// `tracing` `WARN` event the adapter also emits at the moment of
    /// recovery (docs/standards/logging-errors.md: "corrupt-file
    /// recoveries" are named explicitly as a `WARN`-level example). A
    /// missing file is never a recovery — only a file that failed to
    /// parse, failed schema validation, or declared an unrecognized
    /// `formatVersion` is.
    ///
    /// Defaults to always returning `None`, so implementations (and fakes)
    /// that never need to recover — because they hold no on-disk
    /// representation that can go corrupt — need not override it.
    fn take_recovery_warning(&self) -> Option<String> {
        None
    }

    /// Non-consuming peek at whether a corrupt-file recovery warning is
    /// currently pending — never drains it, unlike
    /// [`Self::take_recovery_warning`]. Exists for a caller that needs to
    /// *decide whether to react* to a pending warning (e.g. auto-surfacing
    /// the UI that will display it) without itself becoming the warning's
    /// one-shot reader: the actual drain-and-display still happens wherever
    /// [`Self::take_recovery_warning`] was already the designated first
    /// caller. A caller that peeks true and then never triggers the real
    /// reader would still silently lose the warning — this method only
    /// answers "is one pending", it does not discharge the obligation to
    /// eventually call [`Self::take_recovery_warning`] somewhere.
    ///
    /// Defaults to `false`, matching [`Self::take_recovery_warning`]'s own
    /// default of `None` for implementations that never recover from a
    /// corrupt file.
    fn has_recovery_warning(&self) -> bool {
        false
    }
}
