//! The in-memory definitions collection: owns identity for saved
//! [`ConnectionDefinition`]s and enforces name-uniqueness across them.
//!
//! [`ConnectionDefinition`] itself carries no identity (task 3 deliberately
//! left it out): equality/value semantics belong to the aggregate, but
//! *which saved entry this is* — the key the `SecretStore`, the session
//! registry, and definitions-file persistence (later tasks) all key on — is
//! a concern of the collection that manages entries, not of the aggregate.
//! This module introduces [`DefinitionId`] to carry that identity.

use super::{ConnectionDefinition, ConnectionName};
use thiserror::Error;

/// Opaque, collection-minted identity for a saved [`ConnectionDefinition`].
/// Stable across [`DefinitionsCollection::edit`] (rename-via-edit keeps the
/// same id) so later tasks (secret storage, session registry, definitions
/// persistence) can key on it durably across the entry's lifetime.
///
/// Minted as a monotonically increasing counter local to one
/// `DefinitionsCollection` — deliberately not a UUID: nothing in this
/// feature's spec or plan requires global uniqueness across machines or
/// processes (the collection is a single app instance's in-memory model of
/// its own definitions file), so a dependency-free scheme is preferred over
/// pulling in a `uuid` crate. `new`/`value` are exposed because a later
/// task (`DefinitionStore::load`, task 10) must reconstruct entries with
/// their previously persisted ids rather than minting fresh ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefinitionId(u64);

impl DefinitionId {
    pub fn new(value: u64) -> Self {
        Self(value)
    }

    pub fn value(&self) -> u64 {
        self.0
    }
}

/// Errors from operating on a [`DefinitionsCollection`]: the collection-level
/// invariants that individual field validation ([`ConnectionDefinitionError`]
/// (crate::connection::ConnectionDefinitionError)) cannot express.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DefinitionsError {
    /// Another entry in the collection already uses this name. Carries the
    /// rejected name so the UI can map it to an i18n message key
    /// (docs/standards/logging-errors.md); the `Display` text is for logs
    /// only.
    #[error("a connection definition named {0:?} already exists")]
    DuplicateName(ConnectionName),
    /// No entry exists for this id — it was never added, or has since been
    /// deleted.
    #[error("no connection definition exists for id {0:?}")]
    NotFound(DefinitionId),
    /// Two entries passed to [`DefinitionsCollection::restore`] claim the
    /// same id — the persisted state being restored from (task 10's
    /// `DefinitionStore::load`) already violates the collection's own
    /// identity invariant.
    #[error("more than one connection definition claims id {0:?}")]
    DuplicateId(DefinitionId),
}

/// The in-memory collection of saved connection definitions. Backed by an
/// insertion-ordered `Vec` (not a `HashMap`): the collection is small
/// (a handful of connections, not a performance-sensitive structure) and a
/// deterministic, stable list order is exactly what "the list shows all
/// saved definitions" (spec FR) and "the list reflects the change
/// immediately" (acceptance criterion) call for.
#[derive(Debug, Clone)]
pub struct DefinitionsCollection {
    entries: Vec<(DefinitionId, ConnectionDefinition)>,
    next_id: u64,
}

impl Default for DefinitionsCollection {
    /// Delegates to [`DefinitionsCollection::new`] so `::default()` honors
    /// the ids-start-at-1 invariant instead of a derived, all-zero layout.
    fn default() -> Self {
        Self::new()
    }
}

impl DefinitionsCollection {
    /// An empty collection. Ids are minted starting at 1 and are never
    /// reused, even after a delete — later tasks map external state
    /// (keyring entries, live sessions) to a `DefinitionId`, and reusing an
    /// id after deletion would let a new, unrelated entry inherit another
    /// entry's stale external state.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
        }
    }

    /// Adds a new definition, rejecting it if another entry already uses
    /// its name. Returns the freshly minted id on success.
    pub fn add(
        &mut self,
        definition: ConnectionDefinition,
    ) -> Result<DefinitionId, DefinitionsError> {
        self.reject_duplicate_name(definition.name(), None)?;
        let id = self.mint_id();
        self.entries.push((id, definition));
        Ok(id)
    }

    /// Replaces the definition stored at `id` with `updated`, keeping the
    /// same id — this is how a rename-via-edit keeps the collection's key
    /// stable for the caller. Rejects the edit if `updated`'s name collides
    /// with a *different* entry (renaming to its own current name is not a
    /// collision).
    pub fn edit(
        &mut self,
        id: DefinitionId,
        updated: ConnectionDefinition,
    ) -> Result<(), DefinitionsError> {
        let index = self.index_of(id)?;
        self.reject_duplicate_name(updated.name(), Some(id))?;
        self.entries[index].1 = updated;
        Ok(())
    }

    /// Creates a new entry that copies every field of the definition at
    /// `id` except its name, which the caller supplies as `new_name`. The
    /// new entry gets a freshly minted id, distinct from the source's.
    ///
    /// The new name is a caller-supplied parameter rather than an
    /// auto-generated one (e.g. "name (copy)"): nothing in the spec pins a
    /// suggested-name convention, and synthesizing user-facing naming
    /// policy is a presentation concern that belongs to the UI (task 18),
    /// not to core — core only enforces the uniqueness invariant, uniformly
    /// with `add` and `edit`.
    pub fn duplicate(
        &mut self,
        id: DefinitionId,
        new_name: ConnectionName,
    ) -> Result<DefinitionId, DefinitionsError> {
        let index = self.index_of(id)?;
        self.reject_duplicate_name(&new_name, None)?;
        let source = &self.entries[index].1;
        let copy = ConnectionDefinition::new(
            new_name,
            source.host().clone(),
            source.port(),
            source.database().clone(),
            source.user().clone(),
            source.tls_mode(),
        );
        let new_id = self.mint_id();
        self.entries.push((new_id, copy));
        Ok(new_id)
    }

    /// Removes the entry at `id`, returning the removed definition.
    pub fn delete(&mut self, id: DefinitionId) -> Result<ConnectionDefinition, DefinitionsError> {
        let index = self.index_of(id)?;
        Ok(self.entries.remove(index).1)
    }

    /// Looks up an entry by id without removing it.
    pub fn get(&self, id: DefinitionId) -> Option<&ConnectionDefinition> {
        self.entries
            .iter()
            .find(|(entry_id, _)| *entry_id == id)
            .map(|(_, def)| def)
    }

    /// All entries in insertion order.
    pub fn list(&self) -> Vec<(DefinitionId, &ConnectionDefinition)> {
        self.entries.iter().map(|(id, def)| (*id, def)).collect()
    }

    fn index_of(&self, id: DefinitionId) -> Result<usize, DefinitionsError> {
        self.entries
            .iter()
            .position(|(entry_id, _)| *entry_id == id)
            .ok_or(DefinitionsError::NotFound(id))
    }

    fn reject_duplicate_name(
        &self,
        name: &ConnectionName,
        exclude: Option<DefinitionId>,
    ) -> Result<(), DefinitionsError> {
        let clashes = self
            .entries
            .iter()
            .any(|(entry_id, def)| Some(*entry_id) != exclude && def.name() == name);
        if clashes {
            Err(DefinitionsError::DuplicateName(name.clone()))
        } else {
            Ok(())
        }
    }

    fn mint_id(&mut self) -> DefinitionId {
        let id = DefinitionId::new(self.next_id);
        self.next_id += 1;
        id
    }

    /// Reconstructs a collection from previously persisted entries — each
    /// paired with the [`DefinitionId`] it was saved under — and seeds the
    /// id mint to resume strictly above the highest id among them.
    ///
    /// This is `DefinitionStore::load`'s (task 10) reconstruction path: the
    /// adapter reads `connections.json`, and every restored entry must keep
    /// its own persisted id rather than receive a freshly minted one, while
    /// the collection must still be able to mint fresh, non-colliding ids
    /// for anything added afterward — even across gaps left by deleted
    /// entries whose ids were never reused.
    ///
    /// Entries are kept in the order given: the caller (the adapter reading
    /// the file) is expected to pass them in the file's own array order,
    /// which is the authoritative insertion order
    /// (`docs/reference/app-config.md`).
    ///
    /// Rejects a duplicate id or a duplicate name across the given entries,
    /// mirroring the same invariants `add`/`edit` enforce on a live
    /// collection — a collection can never end up in a state neither method
    /// could have produced.
    pub fn restore(
        entries: Vec<(DefinitionId, ConnectionDefinition)>,
    ) -> Result<Self, DefinitionsError> {
        let mut collection = Self::new();
        for (id, definition) in entries {
            if collection
                .entries
                .iter()
                .any(|(existing, _)| *existing == id)
            {
                return Err(DefinitionsError::DuplicateId(id));
            }
            collection.reject_duplicate_name(definition.name(), None)?;
            collection.entries.push((id, definition));
            collection.next_id = collection.next_id.max(id.value().saturating_add(1));
        }
        Ok(collection)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DatabaseName, Host, Port, TlsMode, Username};
    use super::*;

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

    #[test]
    fn new_collection_is_empty() {
        let collection = DefinitionsCollection::new();
        assert!(collection.list().is_empty());
    }

    #[test]
    fn add_appears_in_list_under_its_returned_id() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();

        let listed = collection.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, id);
        assert_eq!(listed[0].1.name().as_str(), "prod");
    }

    #[test]
    fn add_assigns_distinct_ids_to_successive_definitions() {
        let mut collection = DefinitionsCollection::new();
        let first = collection.add(definition("prod")).unwrap();
        let second = collection.add(definition("staging")).unwrap();

        assert_ne!(first, second);
    }

    #[test]
    fn add_rejects_a_second_definition_with_the_same_name() {
        let mut collection = DefinitionsCollection::new();
        collection.add(definition("prod")).unwrap();

        let result = collection.add(definition("prod"));

        assert_eq!(
            result,
            Err(DefinitionsError::DuplicateName(
                ConnectionName::new("prod").unwrap()
            ))
        );
        assert_eq!(collection.list().len(), 1);
    }

    #[test]
    fn edit_replaces_fields_while_keeping_the_same_id() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();

        collection
            .edit(
                id,
                ConnectionDefinition::new(
                    ConnectionName::new("prod-renamed").unwrap(),
                    Host::new("db2.example.com").unwrap(),
                    Port::new(5433).unwrap(),
                    DatabaseName::new("app2").unwrap(),
                    Username::new("bob").unwrap(),
                    TlsMode::Disable,
                ),
            )
            .unwrap();

        let listed = collection.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, id, "id must stay stable across a rename-edit");
        assert_eq!(listed[0].1.name().as_str(), "prod-renamed");
        assert_eq!(listed[0].1.host().as_str(), "db2.example.com");
    }

    #[test]
    fn edit_allows_renaming_a_definition_to_its_own_current_name() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();

        let result = collection.edit(id, definition("prod"));

        assert!(result.is_ok());
    }

    #[test]
    fn edit_rejects_renaming_into_a_name_used_by_another_entry() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        collection.add(definition("staging")).unwrap();

        let result = collection.edit(id, definition("staging"));

        assert_eq!(
            result,
            Err(DefinitionsError::DuplicateName(
                ConnectionName::new("staging").unwrap()
            ))
        );
        // The original entry must be untouched.
        assert_eq!(collection.get(id).unwrap().name().as_str(), "prod");
    }

    #[test]
    fn edit_returns_not_found_for_an_unknown_id() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        collection.delete(id).unwrap();

        let result = collection.edit(id, definition("prod"));

        assert_eq!(result, Err(DefinitionsError::NotFound(id)));
    }

    #[test]
    fn duplicate_copies_every_field_except_the_supplied_new_name() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();

        let new_id = collection
            .duplicate(id, ConnectionName::new("prod-copy").unwrap())
            .unwrap();

        assert_ne!(new_id, id);
        let copy = collection.get(new_id).unwrap();
        let source = collection.get(id).unwrap();
        assert_eq!(copy.name().as_str(), "prod-copy");
        assert_eq!(copy.host(), source.host());
        assert_eq!(copy.port(), source.port());
        assert_eq!(copy.database(), source.database());
        assert_eq!(copy.user(), source.user());
        assert_eq!(copy.tls_mode(), source.tls_mode());
        assert_eq!(collection.list().len(), 2);
    }

    #[test]
    fn duplicate_rejects_a_new_name_already_used_by_another_entry() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        collection.add(definition("staging")).unwrap();

        let result = collection.duplicate(id, ConnectionName::new("staging").unwrap());

        assert_eq!(
            result,
            Err(DefinitionsError::DuplicateName(
                ConnectionName::new("staging").unwrap()
            ))
        );
        assert_eq!(collection.list().len(), 2);
    }

    #[test]
    fn duplicate_rejects_reusing_the_source_definitions_own_current_name() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();

        let result = collection.duplicate(id, ConnectionName::new("prod").unwrap());

        // Unlike `edit`, `duplicate` always creates a distinct new entry, so
        // reusing the source's own name is a collision, not a no-op rename
        // (`duplicate` excludes nothing when checking for a name clash).
        assert_eq!(
            result,
            Err(DefinitionsError::DuplicateName(
                ConnectionName::new("prod").unwrap()
            ))
        );
        assert_eq!(collection.list().len(), 1);
    }

    #[test]
    fn duplicate_returns_not_found_for_an_unknown_id() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        collection.delete(id).unwrap();

        let result = collection.duplicate(id, ConnectionName::new("prod-copy").unwrap());

        assert_eq!(result, Err(DefinitionsError::NotFound(id)));
    }

    #[test]
    fn delete_removes_the_entry_and_returns_it() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();

        let removed = collection.delete(id).unwrap();

        assert_eq!(removed.name().as_str(), "prod");
        assert!(collection.list().is_empty());
        assert!(collection.get(id).is_none());
    }

    #[test]
    fn delete_returns_not_found_for_an_unknown_id() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        collection.delete(id).unwrap();

        let result = collection.delete(id);

        assert_eq!(result, Err(DefinitionsError::NotFound(id)));
    }

    #[test]
    fn a_name_freed_by_delete_can_be_reused() {
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        collection.delete(id).unwrap();

        let result = collection.add(definition("prod"));

        assert!(result.is_ok());
    }

    #[test]
    fn ids_are_never_reused_after_a_delete() {
        let mut collection = DefinitionsCollection::new();
        let first = collection.add(definition("prod")).unwrap();
        collection.delete(first).unwrap();
        let second = collection.add(definition("prod"));

        let second = second.unwrap();
        assert_ne!(
            second, first,
            "a new entry must never inherit a deleted entry's id"
        );
    }

    #[test]
    fn restore_of_empty_entries_behaves_like_a_new_collection() {
        let mut collection = DefinitionsCollection::restore(Vec::new()).unwrap();

        assert!(collection.list().is_empty());
        assert_eq!(
            collection.add(definition("prod")).unwrap(),
            DefinitionId::new(1)
        );
    }

    #[test]
    fn restore_keeps_each_entrys_persisted_id() {
        let entries = vec![(DefinitionId::new(42), definition("prod"))];

        let collection = DefinitionsCollection::restore(entries).unwrap();

        assert_eq!(collection.list()[0].0, DefinitionId::new(42));
    }

    #[test]
    fn restore_preserves_the_given_entry_order() {
        let entries = vec![
            (DefinitionId::new(5), definition("staging")),
            (DefinitionId::new(1), definition("prod")),
        ];

        let collection = DefinitionsCollection::restore(entries).unwrap();

        let names: Vec<&str> = collection
            .list()
            .iter()
            .map(|(_, def)| def.name().as_str())
            .collect();
        assert_eq!(names, vec!["staging", "prod"]);
    }

    #[test]
    fn restore_seeds_the_id_mint_past_the_highest_restored_id_even_with_gaps() {
        let entries = vec![
            (DefinitionId::new(1), definition("a")),
            (DefinitionId::new(5), definition("b")),
            (DefinitionId::new(3), definition("c")),
        ];
        let mut collection = DefinitionsCollection::restore(entries).unwrap();

        let new_id = collection.add(definition("d")).unwrap();

        assert_eq!(new_id, DefinitionId::new(6));
    }

    #[test]
    fn restore_of_a_single_entry_seeds_the_id_mint_past_it() {
        let entries = vec![(DefinitionId::new(7), definition("prod"))];
        let mut collection = DefinitionsCollection::restore(entries).unwrap();

        let new_id = collection.add(definition("staging")).unwrap();

        assert_eq!(new_id, DefinitionId::new(8));
    }

    #[test]
    fn restore_rejects_a_duplicate_id() {
        let entries = vec![
            (DefinitionId::new(1), definition("a")),
            (DefinitionId::new(1), definition("b")),
        ];

        let result = DefinitionsCollection::restore(entries);

        assert_eq!(
            result.unwrap_err(),
            DefinitionsError::DuplicateId(DefinitionId::new(1))
        );
    }

    #[test]
    fn restore_rejects_a_duplicate_name() {
        let entries = vec![
            (DefinitionId::new(1), definition("prod")),
            (DefinitionId::new(2), definition("prod")),
        ];

        let result = DefinitionsCollection::restore(entries);

        assert_eq!(
            result.unwrap_err(),
            DefinitionsError::DuplicateName(ConnectionName::new("prod").unwrap())
        );
    }

    #[test]
    fn list_reflects_add_edit_duplicate_and_delete_immediately() {
        let mut collection = DefinitionsCollection::new();
        assert!(collection.list().is_empty());

        let id = collection.add(definition("prod")).unwrap();
        assert_eq!(collection.list().len(), 1);

        collection.edit(id, definition("prod-renamed")).unwrap();
        assert_eq!(collection.list()[0].1.name().as_str(), "prod-renamed");

        let duplicate_id = collection
            .duplicate(id, ConnectionName::new("prod-renamed-copy").unwrap())
            .unwrap();
        let names: Vec<&str> = collection
            .list()
            .iter()
            .map(|(_, def)| def.name().as_str())
            .collect();
        assert_eq!(collection.list().len(), 2);
        assert_eq!(names, vec!["prod-renamed", "prod-renamed-copy"]);

        collection.delete(duplicate_id).unwrap();
        assert_eq!(collection.list().len(), 1);

        collection.delete(id).unwrap();
        assert!(collection.list().is_empty());
    }
}
