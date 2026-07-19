//! Credential lifecycle rules: how a `DefinitionsCollection` mutation
//! (save/edit/duplicate/delete) is coordinated with the matching
//! `SecretStore` propagation the spec's credential-handling FR requires —
//! "on save, the password goes to the Secret Service ... on edit it is
//! updated, on duplicate copied, on delete removed" — plus the ADR-004
//! degradation state a caller (the UI, later tasks) needs when no
//! persistent store is reachable.
//!
//! [`CredentialLifecycle`] holds the `SecretStore` port as its one
//! constructor dependency (ADR-003's hexagonal shape: the port is injected,
//! never looked up); the [`DefinitionsCollection`] is passed per call, since
//! it is already owned by the caller (session state — later tasks), not by
//! this service. Each lifecycle method delegates the definition mutation to
//! the collection unchanged (task 4's `add`/`edit`/`duplicate`/`delete`
//! signatures are not touched here) and only then attempts the matching
//! `SecretStore` side effect — never the other way around, so a rejected
//! definition mutation (duplicate name, unknown id) never touches the
//! secret store at all.
//!
//! A secret-store failure never rolls back the definition mutation: the
//! spec is explicit that "the connection metadata saves" even when the
//! keyring is unavailable or denies access — only the *password* ends up
//! session-only (ADR-004) or absent, reported back as [`CredentialOutcome`]
//! rather than as an error the caller must handle specially.

use std::sync::Arc;

use crate::connection::{
    ConnectionDefinition, ConnectionName, DefinitionId, DefinitionsCollection, DefinitionsError,
};
use crate::ports::{Secret, SecretStore, SecretStoreError};

/// Outcome of a credential-lifecycle operation's attempt to touch the
/// `SecretStore`, alongside the definition mutation it accompanies.
/// Distinguishes "there was nothing to do" from "the secret-store side
/// effect happened" from "it did not, and here is why" — the spec's two
/// degradation exceptions ("no keyring available" vs "access denied by the
/// user") read as different UI messages, so the wrapped [`SecretStoreError`]
/// is kept intact rather than collapsed into a single bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialOutcome {
    /// No password was supplied for this operation (or, for `duplicate`,
    /// the source definition had none stored) — nothing to store, update,
    /// copy, or remove. The accompanying definition mutation is unaffected
    /// either way.
    NoPassword,
    /// The secret-store side effect (store, update, copy, or remove)
    /// completed.
    Applied,
    /// The secret-store side effect did not happen; the definition
    /// mutation itself still succeeded regardless (spec: "the connection
    /// metadata saves"). Carries which of the two ADR-004 exceptions
    /// applied.
    Degraded(SecretStoreError),
}

/// The ADR-004 degradation state: whether a persistent secret store is
/// currently reachable at all. Independent of any one operation's outcome
/// — a caller (the UI, later tasks) queries this at any time to show or
/// hide the "why persistence is off" notice, not only right after a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreAvailability {
    /// A persistent secret store is reachable; passwords saved now will
    /// survive a restart.
    Persistent,
    /// No persistent secret store is reachable; passwords are held for
    /// the current session only (spec: "the UI states why persistence is
    /// off").
    SessionOnly,
}

/// Coordinates a [`DefinitionsCollection`] mutation with the matching
/// `SecretStore` propagation. See the module documentation for the
/// dependency-injection and never-rolls-back rationale.
///
/// Holds `secrets` as an `Arc<dyn SecretStore>`, not a borrowed `&dyn
/// SecretStore` (this type's original shape, through task 7) — settled at
/// task 17, driven by where this service ends up living: the `cxx-qt`
/// bridge's backing struct, itself heap-owned by the generated QObject with
/// no stack frame of its own to borrow from ("QObject embedding lifetimes",
/// per `specs/connection-management/tasks.md` task 17). A borrowed port
/// would tie this service's lifetime to whatever stack frame constructed the
/// concrete adapter, which the bridge does not have — the composition root
/// (task 20) constructs each adapter once and must be able to hand a clone of
/// the same shared instance to every QObject that needs it (this service, a
/// sibling `SessionRegistry`, and — for `DbGateway` specifically — the bridge
/// invokables that call it directly for `test_connection`). `Arc` is the
/// natural fit: every port (`SecretStore`, `DefinitionStore`, `DbGateway`) is
/// already declared `Send + Sync` (`crate::ports`), so `Arc<dyn Port>` is
/// `Send + Sync` too and freely cloneable across however many owners the
/// bridge needs, with no unsafe lifetime laundering.
pub struct CredentialLifecycle {
    secrets: Arc<dyn SecretStore>,
}

impl CredentialLifecycle {
    /// Builds a lifecycle service over `secrets`.
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self { secrets }
    }

    /// Adds `definition` to `collection`; if that succeeds and `password`
    /// is `Some`, stores it under the freshly minted id. Propagates
    /// `collection.add`'s own error (a duplicate name) unchanged, without
    /// ever touching the secret store.
    pub fn save(
        &self,
        collection: &mut DefinitionsCollection,
        definition: ConnectionDefinition,
        password: Option<Secret>,
    ) -> Result<(DefinitionId, CredentialOutcome), DefinitionsError> {
        let id = collection.add(definition)?;
        Ok((id, self.propagate_password(id, password)))
    }

    /// Replaces the definition at `id` with `updated`; if that succeeds
    /// and `password` is `Some`, updates the stored secret. `password:
    /// None` deliberately leaves whatever is already stored untouched —
    /// an edit that only changes, say, the host must not require the user
    /// to retype an unchanged password, and must not erase it either.
    pub fn edit(
        &self,
        collection: &mut DefinitionsCollection,
        id: DefinitionId,
        updated: ConnectionDefinition,
        password: Option<Secret>,
    ) -> Result<CredentialOutcome, DefinitionsError> {
        collection.edit(id, updated)?;
        Ok(self.propagate_password(id, password))
    }

    /// Duplicates the definition at `id` under `new_name`; if that
    /// succeeds, copies whatever secret is stored for `id` (if any) to the
    /// freshly minted id. A retrieval failure (store unavailable or access
    /// denied) is reported as `Degraded` — the duplicated definition still
    /// exists either way.
    pub fn duplicate(
        &self,
        collection: &mut DefinitionsCollection,
        id: DefinitionId,
        new_name: ConnectionName,
    ) -> Result<(DefinitionId, CredentialOutcome), DefinitionsError> {
        let new_id = collection.duplicate(id, new_name)?;
        let outcome = match self.secrets.retrieve(id) {
            Ok(Some(secret)) => self.propagate_password(new_id, Some(secret)),
            Ok(None) => CredentialOutcome::NoPassword,
            Err(error) => CredentialOutcome::Degraded(error),
        };
        Ok((new_id, outcome))
    }

    /// Removes the definition at `id`; regardless of that outcome's
    /// degradation, the definition is always removed from `collection` —
    /// only the keyring side effect can degrade (spec exception: "Deleting
    /// a definition also removes its keyring entry"; deleting an id with
    /// nothing stored is not an error either, so a bare `Ok(())` from the
    /// store always reports `Applied`, not `NoPassword`).
    pub fn delete(
        &self,
        collection: &mut DefinitionsCollection,
        id: DefinitionId,
    ) -> Result<(ConnectionDefinition, CredentialOutcome), DefinitionsError> {
        let removed = collection.delete(id)?;
        let outcome = match self.secrets.delete(id) {
            Ok(()) => CredentialOutcome::Applied,
            Err(error) => CredentialOutcome::Degraded(error),
        };
        Ok((removed, outcome))
    }

    /// The current ADR-004 degradation state, independent of any one
    /// operation's outcome.
    pub fn store_availability(&self) -> StoreAvailability {
        if self.secrets.is_available() {
            StoreAvailability::Persistent
        } else {
            StoreAvailability::SessionOnly
        }
    }

    /// Shared by `save` and `edit`: stores `password` under `id` if one was
    /// supplied, reporting the result as a [`CredentialOutcome`].
    fn propagate_password(&self, id: DefinitionId, password: Option<Secret>) -> CredentialOutcome {
        match password {
            None => CredentialOutcome::NoPassword,
            Some(secret) => match self.secrets.store(id, secret) {
                Ok(()) => CredentialOutcome::Applied,
                Err(error) => CredentialOutcome::Degraded(error),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{DatabaseName, Host, Port, TlsMode, Username};
    use crate::ports::fakes::FakeSecretStore;

    fn definition(name: &str) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new(name).unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5432).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            TlsMode::VerifyFull,
        )
    }

    mod save {
        use super::*;

        #[test]
        fn with_a_password_stores_it_under_the_minted_id() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();

            let (id, outcome) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();

            assert_eq!(outcome, CredentialOutcome::Applied);
            assert_eq!(store.retrieve(id).unwrap(), Some(Secret::new("s3cret")));
        }

        #[test]
        fn without_a_password_does_not_touch_the_secret_store() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();

            let (id, outcome) = lifecycle
                .save(&mut collection, definition("prod"), None)
                .unwrap();

            assert_eq!(outcome, CredentialOutcome::NoPassword);
            assert_eq!(store.retrieve(id).unwrap(), None);
        }

        #[test]
        fn propagates_a_duplicate_name_rejection_without_touching_the_secret_store() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_deny_access(true);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            collection.add(definition("prod")).unwrap();

            let result = lifecycle.save(
                &mut collection,
                definition("prod"),
                Some(Secret::new("s3cret")),
            );

            assert_eq!(
                result.unwrap_err(),
                DefinitionsError::DuplicateName(ConnectionName::new("prod").unwrap())
            );
        }

        #[test]
        fn reports_degraded_when_the_secret_store_is_unavailable_but_still_saves_metadata() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_available(false);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();

            let (id, outcome) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();

            assert_eq!(
                outcome,
                CredentialOutcome::Degraded(SecretStoreError::Unavailable)
            );
            assert!(
                collection.get(id).is_some(),
                "metadata must save regardless"
            );
        }

        #[test]
        fn reports_degraded_when_access_is_denied_but_still_saves_metadata() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_deny_access(true);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();

            let (id, outcome) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();

            assert_eq!(
                outcome,
                CredentialOutcome::Degraded(SecretStoreError::AccessDenied)
            );
            assert!(
                collection.get(id).is_some(),
                "metadata must save regardless"
            );
        }
    }

    mod edit {
        use super::*;

        #[test]
        fn with_a_new_password_updates_the_stored_secret() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("old")),
                )
                .unwrap();

            let outcome = lifecycle
                .edit(
                    &mut collection,
                    id,
                    definition("prod"),
                    Some(Secret::new("new")),
                )
                .unwrap();

            assert_eq!(outcome, CredentialOutcome::Applied);
            assert_eq!(store.retrieve(id).unwrap(), Some(Secret::new("new")));
        }

        #[test]
        fn without_a_password_leaves_the_existing_secret_untouched() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("old")),
                )
                .unwrap();

            let outcome = lifecycle
                .edit(&mut collection, id, definition("prod-renamed"), None)
                .unwrap();

            assert_eq!(outcome, CredentialOutcome::NoPassword);
            assert_eq!(store.retrieve(id).unwrap(), Some(Secret::new("old")));
            assert_eq!(collection.get(id).unwrap().name().as_str(), "prod-renamed");
        }

        #[test]
        fn propagates_not_found_without_touching_the_secret_store() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_deny_access(true);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let unknown_id = DefinitionId::new(999);

            let result = lifecycle.edit(
                &mut collection,
                unknown_id,
                definition("prod"),
                Some(Secret::new("s3cret")),
            );

            assert_eq!(result.unwrap_err(), DefinitionsError::NotFound(unknown_id));
        }

        #[test]
        fn reports_degraded_when_the_secret_store_is_unavailable_but_still_saves_metadata() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(&mut collection, definition("prod"), None)
                .unwrap();
            store.set_available(false);

            let outcome = lifecycle
                .edit(
                    &mut collection,
                    id,
                    definition("prod-renamed"),
                    Some(Secret::new("new")),
                )
                .unwrap();

            assert_eq!(
                outcome,
                CredentialOutcome::Degraded(SecretStoreError::Unavailable)
            );
            assert_eq!(collection.get(id).unwrap().name().as_str(), "prod-renamed");
        }
    }

    mod duplicate {
        use super::*;

        #[test]
        fn copies_the_source_secret_to_the_new_id() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();

            let (new_id, outcome) = lifecycle
                .duplicate(
                    &mut collection,
                    id,
                    ConnectionName::new("prod-copy").unwrap(),
                )
                .unwrap();

            assert_eq!(outcome, CredentialOutcome::Applied);
            assert_ne!(new_id, id);
            assert_eq!(store.retrieve(new_id).unwrap(), Some(Secret::new("s3cret")));
            // The source's own secret must be unaffected by the copy.
            assert_eq!(store.retrieve(id).unwrap(), Some(Secret::new("s3cret")));
        }

        #[test]
        fn of_a_definition_with_no_stored_secret_copies_nothing() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(&mut collection, definition("prod"), None)
                .unwrap();

            let (new_id, outcome) = lifecycle
                .duplicate(
                    &mut collection,
                    id,
                    ConnectionName::new("prod-copy").unwrap(),
                )
                .unwrap();

            assert_eq!(outcome, CredentialOutcome::NoPassword);
            assert_eq!(store.retrieve(new_id).unwrap(), None);
        }

        #[test]
        fn propagates_a_duplicate_name_rejection_without_touching_the_secret_store() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();
            collection.add(definition("staging")).unwrap();
            store.set_deny_access(true);

            let result =
                lifecycle.duplicate(&mut collection, id, ConnectionName::new("staging").unwrap());

            assert_eq!(
                result.unwrap_err(),
                DefinitionsError::DuplicateName(ConnectionName::new("staging").unwrap())
            );
        }

        #[test]
        fn reports_degraded_when_retrieving_the_source_secret_is_denied() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();
            store.set_deny_access(true);

            let (new_id, outcome) = lifecycle
                .duplicate(
                    &mut collection,
                    id,
                    ConnectionName::new("prod-copy").unwrap(),
                )
                .unwrap();

            assert_eq!(
                outcome,
                CredentialOutcome::Degraded(SecretStoreError::AccessDenied)
            );
            assert!(
                collection.get(new_id).is_some(),
                "metadata must save regardless"
            );
        }
    }

    mod delete {
        use super::*;

        #[test]
        fn removes_the_stored_secret() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();

            let (removed, outcome) = lifecycle.delete(&mut collection, id).unwrap();

            assert_eq!(outcome, CredentialOutcome::Applied);
            assert_eq!(removed.name().as_str(), "prod");
            assert_eq!(store.retrieve(id).unwrap(), None);
            assert!(collection.get(id).is_none());
        }

        #[test]
        fn of_a_definition_with_no_stored_secret_is_not_an_error() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(&mut collection, definition("prod"), None)
                .unwrap();

            let (_, outcome) = lifecycle.delete(&mut collection, id).unwrap();

            assert_eq!(outcome, CredentialOutcome::Applied);
        }

        #[test]
        fn propagates_not_found_without_touching_the_secret_store() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_deny_access(true);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let unknown_id = DefinitionId::new(999);

            let result = lifecycle.delete(&mut collection, unknown_id);

            assert_eq!(result.unwrap_err(), DefinitionsError::NotFound(unknown_id));
        }

        #[test]
        fn reports_degraded_but_still_removes_the_definition_when_the_store_is_unavailable() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);
            let mut collection = DefinitionsCollection::new();
            let (id, _) = lifecycle
                .save(
                    &mut collection,
                    definition("prod"),
                    Some(Secret::new("s3cret")),
                )
                .unwrap();
            store.set_available(false);

            let (removed, outcome) = lifecycle.delete(&mut collection, id).unwrap();

            assert_eq!(
                outcome,
                CredentialOutcome::Degraded(SecretStoreError::Unavailable)
            );
            assert_eq!(removed.name().as_str(), "prod");
            assert!(
                collection.get(id).is_none(),
                "definition must be removed regardless"
            );
        }
    }

    mod store_availability {
        use super::*;

        #[test]
        fn is_persistent_by_default() {
            let store = Arc::new(FakeSecretStore::new());
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);

            assert_eq!(
                lifecycle.store_availability(),
                StoreAvailability::Persistent
            );
        }

        #[test]
        fn is_session_only_when_the_store_is_unavailable() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_available(false);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);

            assert_eq!(
                lifecycle.store_availability(),
                StoreAvailability::SessionOnly
            );
        }

        #[test]
        fn is_unaffected_by_access_denial() {
            let store = Arc::new(FakeSecretStore::new());
            store.set_deny_access(true);
            let lifecycle = CredentialLifecycle::new(Arc::clone(&store) as Arc<dyn SecretStore>);

            assert_eq!(
                lifecycle.store_availability(),
                StoreAvailability::Persistent,
                "access denial is a separate exception from the store being unreachable"
            );
        }
    }
}
