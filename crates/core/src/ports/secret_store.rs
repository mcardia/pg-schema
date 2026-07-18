//! The `SecretStore` port: store, retrieve, and delete the password for a
//! saved connection definition, keyed by its `DefinitionId` (plan.md:
//! "SecretStore (store/retrieve/delete a secret keyed by definition id)").
//!
//! Adapters (task 12) implement this over `oo7` (Freedesktop Secret Service
//! / Flatpak Secret portal, ADR-004). The port itself carries no D-Bus or
//! keyring types — only the domain-level operations and the two failure
//! modes a keyring can report: no persistent store running at all
//! (`Unavailable`, driving the ADR-004 degradation notice) and the user
//! declining to grant access (`AccessDenied`). Credential *lifecycle* rules
//! (what happens on save/edit/duplicate/delete, the degradation state) are
//! task 7's concern; this port only fixes the operations' shape.

use super::secret::Secret;
use crate::connection::DefinitionId;
use thiserror::Error;

/// Failure modes a `SecretStore` operation can report. Both are
/// domain-visible: `Unavailable` drives the ADR-004 "no persistent secret
/// store" degradation notice; `AccessDenied` is the spec's credential
/// exception ("Keyring access denied by the user — save proceeds without
/// the password").
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecretStoreError {
    /// No persistent secret store is reachable (no Secret Service daemon,
    /// no Secret portal) — credentials must be held session-only.
    #[error("no persistent secret store is available")]
    Unavailable,
    /// The store is reachable but refused this operation (the user
    /// declined the access prompt).
    #[error("secret store access was denied")]
    AccessDenied,
}

/// Stores, retrieves, and deletes a connection's password, keyed by the
/// definition's collection-assigned identity. Never exposes the password
/// through any other channel (ADR-004: no plain text ever hits disk).
pub trait SecretStore: Send + Sync {
    /// Whether a persistent store is currently reachable. Callers (task 7's
    /// credential lifecycle rules) use this to decide whether to show the
    /// ADR-004 degradation notice before even attempting an operation.
    fn is_available(&self) -> bool;

    /// Stores (or overwrites) the password for `id`.
    fn store(&self, id: DefinitionId, password: Secret) -> Result<(), SecretStoreError>;

    /// Retrieves the password for `id`, or `Ok(None)` if none is stored —
    /// distinct from an operation failure.
    fn retrieve(&self, id: DefinitionId) -> Result<Option<Secret>, SecretStoreError>;

    /// Deletes the password for `id`, if any. Deleting an id with no
    /// stored password is not an error.
    fn delete(&self, id: DefinitionId) -> Result<(), SecretStoreError>;
}
