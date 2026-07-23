//! Pure-Rust view-model logic behind the `cxx-qt` bridge (task 17,
//! `specs/connection-management/tasks.md`): row mapping for the definitions
//! list model, CRUD validation flow, and connection-operation orchestration
//! (test-connection, connect, disconnect). Nothing in this module depends on
//! `cxx-qt`, `cxx`, or any Qt type — it is unit-testable exactly like
//! `crates/core` itself, against the fakes in this module's own `tests`
//! submodule, with no QML engine and no `QGuiApplication` (docs/standards/
//! TESTING.md: "logic lives in Rust view-models per CXX-QT.md").
//!
//! The `#[cxx_qt::bridge]` modules (`crate::definitions_model`,
//! `crate::connection_manager`) are thin by design: they convert boundary
//! types (`QString`, primitive ints, ...) to and from the plain types
//! declared here and delegate every decision — validation, duplicate-name
//! rejection, credential propagation, cancellation, connect/disconnect state
//! — to [`DefinitionsModelState`] and [`ConnectionOpsState`].
//!
//! ## Shared state between the two bridge QObjects
//!
//! Both states share one `Arc<Mutex<DefinitionsCollection>>`: the
//! definitions list model owns it for reads and mutations (rows, CRUD); the
//! connection-manager bridge only reads it, to resolve a
//! [`ConnectionDefinition`] by id before handing it to `DbGateway`. The
//! composition root (task 20) constructs this collection once (seeded via
//! `DefinitionStore::load`) and clones the `Arc` into both states — nothing
//! here ever constructs a second, independent collection. This keeps
//! `QAbstractListModel`'s own row-mutation machinery (`beginInsertRows`,
//! `endInsertRows`, ...), which only the model QObject may safely call on
//! itself, entirely inside the model's own bridge file: the connection
//! manager never needs to mutate rows, only look one up by id.
//!
//! **Locking posture, on the record.** Every access goes through
//! `.lock().unwrap()` (the same idiom already established throughout
//! `crates/core`, e.g. `SessionRegistry`'s own `entries` map) — a poisoned
//! lock (only reachable if a prior access panicked while holding it) is
//! treated as the unrecoverable state it is, not specially recovered from;
//! this is not a "true invariant" `expect` exception under
//! docs/standards/logging-errors.md so much as it is the ordinary,
//! project-wide `Mutex` idiom applied here too, for consistency. Every
//! CRUD mutation (`DefinitionsModelState::add`/`edit`/`duplicate`/`delete`)
//! holds this lock across both the `CredentialLifecycle` call and the
//! following `DefinitionStore::save` — i.e. across two synchronous adapter
//! calls, not just the in-memory `DefinitionsCollection` mutation. This is
//! deliberate, not an oversight: every invokable that can reach this lock
//! runs on the Qt thread only (`crate`'s own threading section), one at a
//! time, on a single-user desktop application with no second writer ever
//! contending for it — holding the lock slightly longer than the bare
//! minimum costs nothing real here, and splitting the critical section
//! would only add complexity in exchange for contention this process never
//! has.
//!
//! ## The ownership decision this task settles
//!
//! [`DefinitionsModelState`] holds a [`CredentialLifecycle`] and
//! [`ConnectionOpsState`] holds a [`SessionRegistry`] — both now built over
//! `Arc<dyn Port>`, not the borrowed `&dyn Port` either type held through
//! tasks 7/8. See `pg_schema_core::credentials`'s and
//! `pg_schema_core::session`'s own module docs for the full rationale: a
//! `cxx-qt` QObject's backing struct is heap-owned by the generated C++
//! object, with no stack frame of its own for a borrow to point into, and
//! the same adapter instance the composition root constructs once must
//! reach every QObject that needs it — `Arc` is what makes that possible
//! without unsafe lifetime laundering.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionDefinitionError, ConnectionFailure, ConnectionName,
    DatabaseName, DefinitionId, DefinitionsCollection, DefinitionsError, Host, Port, TestOutcome,
    TlsMode, Username,
};
use pg_schema_core::credentials::{CredentialLifecycle, CredentialOutcome, StoreAvailability};
use pg_schema_core::ports::{
    CancellationHandle, DbGateway, DefinitionStore, DefinitionStoreError, Secret, SecretStore,
};
use pg_schema_core::session::{SessionRegistry, SessionRegistryError, SessionState};

/// One row of the definitions list model: a display-ready snapshot of a
/// [`ConnectionDefinition`] paired with its collection-assigned
/// [`DefinitionId`]. Owned, plain-Rust strings — no lifetime tied to the
/// collection's own lock, since `DefinitionsModel::data()` (the bridge file)
/// must be able to return this after releasing the lock it read it under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionRow {
    pub id: DefinitionId,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub tls_mode: TlsMode,
}

impl DefinitionRow {
    fn from_definition(id: DefinitionId, definition: &ConnectionDefinition) -> Self {
        Self {
            id,
            name: definition.name().as_str().to_string(),
            host: definition.host().as_str().to_string(),
            port: definition.port().value(),
            database: definition.database().as_str().to_string(),
            user: definition.user().as_str().to_string(),
            tls_mode: definition.tls_mode(),
        }
    }
}

/// The raw, pre-validation fields a CRUD invokable collects from QML —
/// the bridge file's only job before handing these to
/// [`DefinitionsModelState`] is converting `QString`/`i32` boundary types
/// into this plain struct.
#[derive(Debug, Clone)]
pub struct DefinitionFields {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub tls_mode: TlsMode,
}

/// Validates `fields` into a [`ConnectionDefinition`], via the same newtypes
/// `crate::core::connection::definition` already enforces — this function
/// adds no validation rule of its own.
fn build_definition(
    fields: &DefinitionFields,
) -> Result<ConnectionDefinition, ConnectionDefinitionError> {
    Ok(ConnectionDefinition::new(
        ConnectionName::new(&fields.name)?,
        Host::new(&fields.host)?,
        Port::new(fields.port)?,
        DatabaseName::new(&fields.database)?,
        Username::new(&fields.user)?,
        fields.tls_mode,
    ))
}

/// Why a CRUD mutation was rejected before it ever reached the secret
/// store: either a single field failed its own newtype validation, or the
/// collection-level invariant (duplicate name, unknown id) rejected it —
/// the two error sources `crate::view_model::build_definition` and
/// `DefinitionsCollection`/`CredentialLifecycle` can each produce. Surfaced
/// to QML as a signal/property per the spec's "duplicate names are
/// rejected with a message" exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionMutationError {
    InvalidField(ConnectionDefinitionError),
    Collection(DefinitionsError),
}

/// The result of a CRUD mutation that *did* reach the collection: the
/// [`CredentialOutcome`] `CredentialLifecycle` reported, plus whether
/// persisting the mutated collection via `DefinitionStore::save` itself
/// failed. A `save_error` never undoes the in-memory mutation — mirroring
/// `CredentialLifecycle`'s own "never rolls back" rule, applied here to the
/// definitions-file side rather than the keyring side: the spec's
/// "the list reflects the change immediately" holds even if this particular
/// persist attempt did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationOutcome {
    pub credential: CredentialOutcome,
    pub save_error: Option<DefinitionStoreError>,
}

/// Backs the definitions list model QObject
/// (`crate::definitions_model::qobject::DefinitionsModel`): owns the shared
/// collection (for both rows and CRUD), the credential lifecycle, and the
/// `DefinitionStore` port used to persist every successful mutation
/// immediately (spec: "the list reflects the change immediately").
pub struct DefinitionsModelState {
    lifecycle: CredentialLifecycle,
    store: Arc<dyn DefinitionStore>,
    collection: Arc<Mutex<DefinitionsCollection>>,
}

impl DefinitionsModelState {
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        store: Arc<dyn DefinitionStore>,
        collection: Arc<Mutex<DefinitionsCollection>>,
    ) -> Self {
        Self {
            lifecycle: CredentialLifecycle::new(secrets),
            store,
            collection,
        }
    }

    /// Replaces the in-memory collection with whatever `DefinitionStore`
    /// currently holds — the composition root (task 20) calls this once at
    /// startup, after seeding the shared collection this state and its
    /// sibling [`ConnectionOpsState`] both hold a clone of.
    pub fn load(&mut self) -> Result<(), DefinitionStoreError> {
        let loaded = self.store.load()?;
        *self.collection.lock().unwrap() = loaded;
        Ok(())
    }

    /// Returns, and clears, the most recent corrupt-file recovery warning
    /// `DefinitionStore::load` reported — see
    /// `pg_schema_core::ports::DefinitionStore::take_recovery_warning`.
    pub fn take_recovery_warning(&self) -> Option<String> {
        self.store.take_recovery_warning()
    }

    /// Non-consuming peek at whether a corrupt-file recovery warning is
    /// currently pending — never drains it, unlike
    /// [`Self::take_recovery_warning`]. Backs `DefinitionsModel::
    /// hasRecoveryWarning`, which `main.qml`'s own top level calls at
    /// startup to decide whether to auto-open the re-hosted Connections
    /// dialog so the corrupt-file warning reaches the user without a
    /// manual "open Connections" click — `ConnectionManager.qml`'s own
    /// `Component.onCompleted` remains the sole, one-shot
    /// `take_recovery_warning` reader, unchanged; this method exists so
    /// deciding *whether* to open that dialog never has to be the moment
    /// the warning is consumed.
    pub fn has_recovery_warning(&self) -> bool {
        self.store.has_recovery_warning()
    }

    /// The ADR-004 degradation state — `StoreAvailability::SessionOnly`
    /// drives the UI's "why persistence is off" notice (deferred to task
    /// 19's QML surface; this is the Rust-side signal it reads).
    pub fn store_availability(&self) -> StoreAvailability {
        self.lifecycle.store_availability()
    }

    /// The number of rows currently in the collection.
    pub fn row_count(&self) -> usize {
        self.collection.lock().unwrap().list().len()
    }

    /// The row at `index` in the collection's insertion order, or `None` if
    /// out of range.
    pub fn row(&self, index: usize) -> Option<DefinitionRow> {
        let collection = self.collection.lock().unwrap();
        collection
            .list()
            .get(index)
            .map(|(id, def)| DefinitionRow::from_definition(*id, def))
    }

    /// The [`DefinitionId`] backing the row at `index`, or `None` if out of
    /// range — what a delegate hands back to a mutating invokable
    /// (`edit`/`duplicate`/`delete`) instead of a re-usable index, which a
    /// concurrent mutation could invalidate.
    pub fn id_at(&self, index: usize) -> Option<DefinitionId> {
        let collection = self.collection.lock().unwrap();
        collection.list().get(index).map(|(id, _)| *id)
    }

    /// The current position of `id` in the collection's insertion order, or
    /// `None` if no entry exists for it — the inverse of [`Self::id_at`].
    /// The bridge file (`crate::definitions_model`) uses this to compute the
    /// `first`/`last` row indices `beginRemoveRows` needs *before* `delete`
    /// actually removes the entry.
    pub fn index_of(&self, id: DefinitionId) -> Option<usize> {
        let collection = self.collection.lock().unwrap();
        collection
            .list()
            .iter()
            .position(|(entry_id, _)| *entry_id == id)
    }

    /// Whether `name` is free to use for a new entry (`excluding: None`) or a
    /// rename of `excluding`'s own entry — mirrors
    /// `DefinitionsCollection`'s own duplicate-name predicate exactly,
    /// including its `excluding` semantics. A read-only pre-check: the
    /// bridge file uses this to decide, *before* attempting a mutation,
    /// whether it is safe to call `beginInsertRows` (for `add`/`duplicate`)
    /// around the mutation that follows — `QAbstractItemModel`'s own
    /// contract requires that call to bracket the actual data change, not
    /// follow it, so the bridge must know the outcome before the change
    /// happens, not just after.
    pub fn name_is_available(
        &self,
        name: &ConnectionName,
        excluding: Option<DefinitionId>,
    ) -> bool {
        let collection = self.collection.lock().unwrap();
        !collection
            .list()
            .iter()
            .any(|(id, def)| Some(*id) != excluding && def.name() == name)
    }

    /// Fully validates `fields` into a [`ConnectionDefinition`] — every one
    /// of the five newtype-backed fields, not just the name — without
    /// touching the collection. A read-only pre-check, alongside
    /// [`Self::name_is_available`] and [`Self::index_of`]: the bridge file's
    /// `add` calls this (and then `name_is_available`) *before*
    /// `beginInsertRows`, so a `Host`/`Port`/`DatabaseName`/`Username`
    /// validation failure (not just an empty/duplicate name) is caught
    /// before any row-change call announces a row that will not exist —
    /// `QAbstractItemModel`'s contract requires that call to bracket an
    /// *actual* change, and a phantom insert permanently desyncs any
    /// attached view or proxy model (cascade review finding 1). Delegates
    /// to `build_definition`, the exact function
    /// [`Self::add`]/[`Self::edit`] call internally, so this pre-check can
    /// never diverge from what the real mutation would accept or reject.
    pub fn validate_definition(
        &self,
        fields: &DefinitionFields,
    ) -> Result<ConnectionDefinition, ConnectionDefinitionError> {
        build_definition(fields)
    }

    /// Adds a new definition — field validation, then the collection's
    /// duplicate-name check, then (if a password was supplied) the secret
    /// store, then persistence. See [`MutationOutcome`] for what a
    /// downstream persist failure does and does not affect.
    ///
    /// Logged per docs/standards/logging-errors.md's "user-action
    /// milestones at INFO" obligation for this crate: the connection's
    /// user-chosen `name` (not a secret) is the only field-level detail
    /// this span carries — `host`/`port` mirror `adapter-pg::gateway`'s own
    /// precedent of logging non-secret connection metadata, but are
    /// omitted here since the *definition* (not yet a live connection) is
    /// the subject; `password` is always `skip`ped, matching every adapter
    /// in this codebase's "never log secrets" rule.
    #[tracing::instrument(name = "ui.add", skip(self, fields, password), fields(name = %fields.name))]
    pub fn add(
        &mut self,
        fields: DefinitionFields,
        password: Option<Secret>,
    ) -> Result<(DefinitionId, MutationOutcome), DefinitionMutationError> {
        let definition = build_definition(&fields).map_err(|error| {
            tracing::warn!(%error, "add rejected: invalid field");
            DefinitionMutationError::InvalidField(error)
        })?;
        let mut collection = self.collection.lock().unwrap();
        let (id, credential) = self
            .lifecycle
            .save(&mut collection, definition, password)
            .map_err(|error| {
                tracing::warn!(%error, "add rejected: collection invariant");
                DefinitionMutationError::Collection(error)
            })?;
        let save_error = self.store.save(&collection).err();
        if let Some(error) = &save_error {
            tracing::warn!(
                definition_id = id.value(),
                %error,
                "connection definitions failed to persist after add"
            );
        }
        tracing::info!(definition_id = id.value(), "connection definition added");
        Ok((
            id,
            MutationOutcome {
                credential,
                save_error,
            },
        ))
    }

    /// Replaces the definition at `id`. `password: None` leaves whatever
    /// secret is already stored untouched (`CredentialLifecycle::edit`'s own
    /// contract). See [`Self::add`]'s doc for this crate's logging
    /// obligation and payload-hygiene choices, applied identically here.
    #[tracing::instrument(
        name = "ui.edit",
        skip(self, fields, password),
        fields(definition_id = id.value())
    )]
    pub fn edit(
        &mut self,
        id: DefinitionId,
        fields: DefinitionFields,
        password: Option<Secret>,
    ) -> Result<MutationOutcome, DefinitionMutationError> {
        let definition = build_definition(&fields).map_err(|error| {
            tracing::warn!(%error, "edit rejected: invalid field");
            DefinitionMutationError::InvalidField(error)
        })?;
        let mut collection = self.collection.lock().unwrap();
        let credential = self
            .lifecycle
            .edit(&mut collection, id, definition, password)
            .map_err(|error| {
                tracing::warn!(%error, "edit rejected: collection invariant");
                DefinitionMutationError::Collection(error)
            })?;
        let save_error = self.store.save(&collection).err();
        if let Some(error) = &save_error {
            tracing::warn!(
                definition_id = id.value(),
                %error,
                "connection definitions failed to persist after edit"
            );
        }
        tracing::info!(definition_id = id.value(), "connection definition edited");
        Ok(MutationOutcome {
            credential,
            save_error,
        })
    }

    /// Duplicates the definition at `id` under `new_name`, copying its
    /// stored secret (if any) to the freshly minted id. See [`Self::add`]'s
    /// doc for this crate's logging obligation and payload-hygiene choices.
    #[tracing::instrument(name = "ui.duplicate", skip(self, new_name), fields(source_id = id.value()))]
    pub fn duplicate(
        &mut self,
        id: DefinitionId,
        new_name: String,
    ) -> Result<(DefinitionId, MutationOutcome), DefinitionMutationError> {
        let name = ConnectionName::new(new_name).map_err(|error| {
            tracing::warn!(%error, "duplicate rejected: invalid name");
            DefinitionMutationError::InvalidField(error)
        })?;
        let mut collection = self.collection.lock().unwrap();
        let (new_id, credential) = self
            .lifecycle
            .duplicate(&mut collection, id, name)
            .map_err(|error| {
                tracing::warn!(%error, "duplicate rejected: collection invariant");
                DefinitionMutationError::Collection(error)
            })?;
        let save_error = self.store.save(&collection).err();
        if let Some(error) = &save_error {
            tracing::warn!(
                definition_id = new_id.value(),
                %error,
                "connection definitions failed to persist after duplicate"
            );
        }
        tracing::info!(
            source_id = id.value(),
            new_id = new_id.value(),
            "connection definition duplicated"
        );
        Ok((
            new_id,
            MutationOutcome {
                credential,
                save_error,
            },
        ))
    }

    /// Removes the definition at `id`, and its stored secret if any. See
    /// [`Self::add`]'s doc for this crate's logging obligation.
    #[tracing::instrument(name = "ui.delete", skip(self), fields(definition_id = id.value()))]
    pub fn delete(&mut self, id: DefinitionId) -> Result<MutationOutcome, DefinitionMutationError> {
        let mut collection = self.collection.lock().unwrap();
        let (_removed, credential) =
            self.lifecycle
                .delete(&mut collection, id)
                .map_err(|error| {
                    tracing::warn!(%error, "delete rejected: collection invariant");
                    DefinitionMutationError::Collection(error)
                })?;
        let save_error = self.store.save(&collection).err();
        if let Some(error) = &save_error {
            tracing::warn!(
                definition_id = id.value(),
                %error,
                "connection definitions failed to persist after delete"
            );
        }
        tracing::info!(definition_id = id.value(), "connection definition deleted");
        Ok(MutationOutcome {
            credential,
            save_error,
        })
    }
}

/// Looking up a [`ConnectionDefinition`] by id, for a connection operation,
/// found nothing — the id the bridge was called with no longer names a row
/// (e.g. deleted concurrently). Not a spec-named failure category (it is
/// not a [`ConnectionFailure`]): it never reaches `DbGateway` at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupError {
    NotFound(DefinitionId),
}

/// Why [`ConnectionOpsState::connect`] did not even reach `DbGateway` —
/// [`LookupError`]'s connect-specific counterpart, widened with the one
/// additional precondition connecting (unlike testing) enforces: a
/// resolvable credential. `NotFound` mirrors `LookupError` exactly (task
/// 17's original, unconditional lookup failure); `NeedsPassword` is task
/// 19's addition — see [`ConnectionOpsState::connect`]'s own doc for
/// exactly when it fires and how a caller is expected to recover from it
/// (task 19's QML modal prompt, per the spec's connect/disconnect FR:
/// "Connecting without a stored password prompts for it, with an option to
/// save it to the keyring").
///
/// Kept as its own type rather than adding a variant to `LookupError`:
/// `test_connection` (task 17) deliberately keeps its original,
/// unconditional-credential contract unchanged at this task (see that
/// method's own doc for why) and still returns `LookupError` — a shared
/// enum would carry a `NeedsPassword` arm `test_connection`'s own callers
/// could never actually construct, which is more confusing than a second,
/// narrowly-scoped type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectRequestError {
    /// No definition exists for the requested id (mirrors `LookupError::NotFound`).
    NotFound(DefinitionId),
    /// No password was supplied, none is stored for this definition (or the
    /// secret store could not be reached to check) — the caller must
    /// obtain one from the user and retry.
    NeedsPassword,
}

/// The outcome `ConnectionOpsState::connect`'s `on_result` callback
/// receives: a successful open plus registry registration, a categorized
/// connection failure, or the registry's own rejection of a redundant
/// connect for an id that already has a live session (`connect` is only
/// ever called by the bridge in response to a user action, but nothing
/// prevents a rapid double-click racing two invocations).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectResult {
    Connected,
    Failed(ConnectionFailure),
    AlreadyConnected,
}

/// Backs the connection-manager bridge QObject
/// (`crate::connection_manager::qobject::ConnectionManagerBridge`):
/// test-connection, connect, disconnect, and connected-state queries, over
/// the shared, read-only view of the same collection
/// [`DefinitionsModelState`] owns and mutates.
///
/// Holds `secrets: Arc<dyn SecretStore>` since task 19: [`Self::connect`]
/// resolves a definition's stored password itself (retrieving it silently
/// when the caller supplied none, rather than the port's own "not yet
/// supplied" `None` reaching `DbGateway` unauthenticated) — see that
/// method's doc for the full credential-resolution rule this drives. This
/// is a distinct `Arc` from whatever [`DefinitionsModelState`] holds inside
/// its own `CredentialLifecycle` (both ultimately wrap the same concrete
/// adapter instance the composition root, task 20, constructs once and
/// clones into every consumer — mirroring how both states already share
/// one `Arc<Mutex<DefinitionsCollection>>` without being the same value).
///
/// ## Per-attempt result tokens (cascade review, task 19, finding 2)
///
/// `test_attempt`/`connect_attempt` are monotonic counters, each shared
/// (`Arc`) with the completion closure [`Self::test_connection`]/
/// [`Self::connect`] builds for the in-flight attempt they were called for.
/// The port's own cancellation contract puts the caller on notice that a
/// completion callback "may still fire" after `cancel()` returns
/// (`pg_schema_core::ports::db_gateway`'s own doc) — nothing on the adapter
/// side can be relied on to suppress a late result, so this state must do
/// it itself: every call captures the counter's value *after* incrementing
/// it as its own attempt's token, and the completion closure only forwards
/// the outcome to `on_result` if the counter still reads that same value
/// when the outcome actually arrives. [`Self::invalidate_test_attempt`]/
/// [`Self::invalidate_connect_attempt`] (called by the bridge's
/// `cancelTestConnection`/`cancelConnectSession`, alongside the existing
/// `CancellationHandle::cancel()` call) bump the counter again, so a result
/// that arrives after an explicit cancel is dropped regardless of whether
/// the underlying handle's own best-effort cancellation actually stopped
/// anything. Starting a *new* attempt of the same kind has the identical
/// effect on whatever attempt it supersedes, since incrementing the shared
/// counter invalidates every token captured before that point — a rapid
/// double click (or a row switch that starts a fresh attempt without an
/// explicit cancel first) cannot let a stale result overwrite a newer one.
///
/// For `test_connection` a dropped result is simply dropped: the operation
/// keeps no session open on success in the first place (that method's own
/// doc). For `connect`, dropping is scoped to the *notification* only —
/// the session-registry bookkeeping (registering a newly opened session, or
/// routing a redundant one through `DbGateway::disconnect`) still runs
/// unconditionally even when the token is stale, so a late-but-genuine
/// `Ok(session)` is never silently leaked; only the caller-visible
/// `on_result` call is suppressed (see that method's own doc).
pub struct ConnectionOpsState {
    gateway: Arc<dyn DbGateway>,
    secrets: Arc<dyn SecretStore>,
    registry: Arc<SessionRegistry>,
    definitions: Arc<Mutex<DefinitionsCollection>>,
    test_attempt: Arc<AtomicU64>,
    connect_attempt: Arc<AtomicU64>,
}

impl ConnectionOpsState {
    pub fn new(
        gateway: Arc<dyn DbGateway>,
        definitions: Arc<Mutex<DefinitionsCollection>>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let registry = Arc::new(SessionRegistry::new(Arc::clone(&gateway)));
        Self {
            gateway,
            secrets,
            registry,
            definitions,
            test_attempt: Arc::new(AtomicU64::new(0)),
            connect_attempt: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Invalidates the current in-flight `test_connection` attempt's result
    /// token: a completion result that arrives after this call is dropped
    /// rather than reaching `on_result`, whatever the underlying
    /// `CancellationHandle` itself did or didn't manage to stop (see this
    /// type's own "Per-attempt result tokens" doc). The bridge's
    /// `cancelTestConnection` calls this alongside the handle's own
    /// `cancel()`; harmless to call with nothing in flight.
    pub fn invalidate_test_attempt(&self) {
        self.test_attempt.fetch_add(1, Ordering::SeqCst);
    }

    /// The `connect` counterpart of [`Self::invalidate_test_attempt`] —
    /// see that method's doc.
    pub fn invalidate_connect_attempt(&self) {
        self.connect_attempt.fetch_add(1, Ordering::SeqCst);
    }

    fn definition_for(&self, id: DefinitionId) -> Result<ConnectionDefinition, LookupError> {
        self.definitions
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or(LookupError::NotFound(id))
    }

    /// Attempts a real connection plus `SELECT version()`, without keeping
    /// it open, using the *current form's field values* rather than a saved
    /// definition looked up by id. spec.md's Test connection FR names no
    /// saved-definition precondition ("on demand, attempts a real
    /// connection"); requiring a save first (this method's task-17
    /// predecessor, `test_connection(id, ...)`, since removed — nothing
    /// else called it once `ConnectionEditorForm.qml` switched to this
    /// method) was an implementation constraint, not a spec one.
    ///
    /// `fields` goes through the exact same newtype validation `add`/`edit`
    /// already enforce ([`build_definition`]) — an invalid field (e.g. a
    /// blank host) is rejected here, presentationally, before ever reaching
    /// `DbGateway`, mirroring how `DefinitionsModelState::add`'s own
    /// pre-check never lets an invalid definition start a mutation. Unlike
    /// `add`/`edit`/`duplicate`, this never checks name *uniqueness* — that
    /// is a collection-level invariant (`DefinitionsCollection::
    /// reject_duplicate_name`) this method never touches the collection to
    /// enforce; testing two rows that happen to share a name (or share a
    /// name with nothing saved at all) is fine. A blank name is still
    /// rejected, but only because `ConnectionName::new` treats blank as
    /// invalid for every caller, not because of a test-specific rule.
    ///
    /// ## Credential resolution
    ///
    /// - `password: Some(_)` — the typed password always wins, whatever
    ///   `existing_id` is.
    /// - `password: None`, `existing_id: Some(id)` — the field was left
    ///   blank while editing an already-saved definition: falls back to
    ///   that definition's stored secret, matching the password field's
    ///   documented "blank means keep the stored one" semantics
    ///   (`ConnectionEditorForm.qml`'s own label, "leave blank to keep the
    ///   current one"). A retrieval failure or a miss is treated as "no
    ///   credential", not an error — this method keeps its predecessor's
    ///   unconditional contract (no `NeedsPassword`-style gate: unlike
    ///   `connect`, this is only ever called from the editor form, which
    ///   already shows a password field the user can retype into directly,
    ///   so the gateway's own resulting `AuthFailed`/whatever category is
    ///   the only feedback needed).
    /// - `password: None`, `existing_id: None` — a brand-new, unsaved
    ///   definition has no stored secret to fall back to: `None` reaches
    ///   `DbGateway` directly.
    ///
    /// `on_result` is the fire-and-forget completion callback
    /// (`pg_schema_core::ports::db_gateway`'s cancellation contract governs
    /// whether/when it fires); the bridge file wraps it in
    /// `qt_thread.queue(...)` before it ever touches a `QObject` property or
    /// signal, since it may run on a background thread (ADR-006). Shares
    /// this type's single `test_attempt` counter (see "Per-attempt result
    /// tokens" above) — this is the sole entry point into that one
    /// in-flight test-connection attempt.
    ///
    /// Logged per docs/standards/logging-errors.md's "user-action
    /// milestones at INFO" obligation, mirroring the predecessor method's
    /// own choices: `credential`/`fields` are never logged (`skip`); a
    /// categorized failure is WARN, not an application fault.
    #[tracing::instrument(
        name = "ui.test_connection_with_values",
        skip(self, fields, password, on_result),
        fields(name = %fields.name)
    )]
    pub fn test_connection_with_values(
        &self,
        fields: &DefinitionFields,
        password: Option<Secret>,
        existing_id: Option<DefinitionId>,
        on_result: impl FnOnce(Result<TestOutcome, ConnectionFailure>) + Send + 'static,
    ) -> Result<Box<dyn CancellationHandle>, ConnectionDefinitionError> {
        let definition = build_definition(fields).inspect_err(|error| {
            tracing::warn!(%error, "test-connection (form values) rejected: invalid field");
        })?;

        let credential = if password.is_some() {
            password
        } else if let Some(id) = existing_id {
            // A blank password while editing falls back to the stored
            // secret (this method's own doc). A retrieve *failure*
            // (keyring unreachable, access denied) and a genuine *miss*
            // (nothing ever stored) both still proceed with `None` — Test
            // keeps its unconditional contract, no `NeedsPassword`-style
            // gate (spec.md scopes prompting to connect only) — but unlike
            // a miss, a failure is a degraded path
            // (docs/standards/logging-errors.md: "Degraded paths are WARN,
            // not ERROR (e.g., keyring unavailable) ... the app keeps
            // working and says why") and must not be silently
            // indistinguishable from one, mirroring `connect`'s identical
            // `Err` handling of this same port call below.
            match self.secrets.retrieve(id) {
                Ok(secret) => secret,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "test-connection (form values): the stored password could not be retrieved, proceeding without one"
                    );
                    None
                }
            }
        } else {
            None
        };

        tracing::info!("test-connection (form values) requested");
        // See this type's "Per-attempt result tokens" doc: incrementing
        // first and capturing the post-increment value both mints this
        // attempt's own token and invalidates whatever earlier attempt (if
        // any) was still in flight.
        let attempt_token = Arc::clone(&self.test_attempt);
        let my_attempt = attempt_token.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(self.gateway.test_connection(
            &definition,
            credential,
            Box::new(move |result| {
                match &result {
                    Ok(outcome) => tracing::info!(
                        server_version = outcome.server_version(),
                        "test-connection (form values) succeeded"
                    ),
                    Err(failure) => tracing::warn!(
                        %failure,
                        "test-connection (form values) failed"
                    ),
                }
                if attempt_token.load(Ordering::SeqCst) != my_attempt {
                    tracing::info!(
                        "dropping a stale test-connection result superseded by cancel or a newer attempt"
                    );
                    return;
                }
                on_result(result);
            }),
        ))
    }

    /// Opens a live session from the definition at `id` and, on success,
    /// registers it with the session registry — `on_result` reports the
    /// combined outcome as a single [`ConnectResult`]. `on_unsolicited_disconnect`
    /// is wired to the registry exactly once the session is registered (see
    /// `pg_schema_core::session`'s own "Surfacing unsolicited mid-session
    /// disconnects" section); like `on_result`, the bridge file must queue
    /// it onto the Qt thread before touching the QObject, since it can fire
    /// from whatever thread the adapter's background runtime notices the
    /// drop on.
    ///
    /// ## Credential resolution (task 19)
    ///
    /// The spec's connect/disconnect FR: "Connecting without a stored
    /// password prompts for it, with an option to save it to the keyring."
    /// `password`/`password_confirmed` together encode the three states a
    /// caller (the QML bridge) can be in:
    ///
    /// - `password: Some(_)` — an explicitly typed credential always wins,
    ///   whatever `password_confirmed` says; this covers both a first
    ///   attempt with a freshly typed password and a retry after the
    ///   password prompt this method's own `NeedsPassword` triggered.
    /// - `password: None, password_confirmed: false` — nothing was typed and
    ///   the caller has not yet asked the user: this method itself checks
    ///   `SecretStore::retrieve` for `id` first. A hit is used silently (no
    ///   prompt needed — the common "just click Connect" path for an
    ///   already-saved password); a miss, or a retrieval error (store
    ///   unreachable or access denied — both mean no credential is actually
    ///   available), returns [`ConnectRequestError::NeedsPassword`] without
    ///   ever reaching `DbGateway`. The caller must show the password prompt
    ///   and retry.
    /// - `password: None, password_confirmed: true` — the caller already
    ///   asked (the user submitted the prompt with the field left blank):
    ///   this is an explicit passwordless attempt, not "not yet asked"
    ///   again, so no `SecretStore` lookup or `NeedsPassword` happens here —
    ///   `None` reaches `DbGateway` exactly as `test_connection`'s own
    ///   `credential` parameter always has.
    ///
    /// `test_connection` (above) deliberately keeps its original,
    /// unconditional contract: it is only ever called from the editor form,
    /// which already shows a password field the user can retype into
    /// directly, so there is no separate modal to gate — only `connect`
    /// (invoked from a saved definition with no such field in view) needs
    /// this resolution. Scoped to the spec's own wording, which states the
    /// prompt-on-connect exception only for this FR, not for "Test
    /// connection".
    ///
    /// `save_password`, when `true` together with a resolved credential
    /// (typed or explicit-passwordless-not-applicable — saving `None` is a
    /// no-op), stores it via `SecretStore::store` before the connection
    /// attempt starts. A save failure is logged at `WARN` and never blocks
    /// or fails the connect attempt itself (mirrors
    /// `CredentialLifecycle`'s own "never rolls back" rule, applied here
    /// without going through that service directly: there is no
    /// accompanying `DefinitionsCollection` mutation to coordinate with, so
    /// a raw `SecretStore::store` call is all this needs) — the standing
    /// keyring-degradation notice (`DefinitionsModelState::store_availability`,
    /// task 19's QML surface) is what tells the user such a save may not
    /// persist, not a dedicated signal from this call.
    ///
    /// See [`Self::test_connection`]'s doc for this crate's logging
    /// obligation and payload-hygiene choices, applied identically here.
    #[tracing::instrument(
        name = "ui.connect",
        skip(self, password, on_result, on_unsolicited_disconnect),
        fields(definition_id = id.value())
    )]
    pub fn connect(
        &self,
        id: DefinitionId,
        password: Option<Secret>,
        password_confirmed: bool,
        save_password: bool,
        on_result: impl FnOnce(ConnectResult) + Send + 'static,
        on_unsolicited_disconnect: impl FnOnce() + Send + 'static,
    ) -> Result<Box<dyn CancellationHandle>, ConnectRequestError> {
        let definition = self.definition_for(id).map_err(|_| {
            tracing::warn!("connect requested for an unknown definition id");
            ConnectRequestError::NotFound(id)
        })?;

        let credential = if password.is_some() {
            password
        } else if password_confirmed {
            None
        } else {
            match self.secrets.retrieve(id) {
                Ok(Some(secret)) => Some(secret),
                Ok(None) => {
                    tracing::info!("connect needs a password: none stored for this definition");
                    return Err(ConnectRequestError::NeedsPassword);
                }
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "connect needs a password: the stored one could not be retrieved"
                    );
                    return Err(ConnectRequestError::NeedsPassword);
                }
            }
        };

        if save_password
            && let Some(secret) = &credential
            && let Err(error) = self.secrets.store(id, secret.clone())
        {
            tracing::warn!(
                %error,
                "failed to save the connect-time password to the secret store"
            );
        }

        tracing::info!("connect requested");
        let registry = Arc::clone(&self.registry);
        // See this type's "Per-attempt result tokens" doc: minted the same
        // way as `test_connection`'s own token, but gates only the
        // caller-visible `on_result` notification below — the session-
        // registry bookkeeping (`registry.connect`/routing a redundant
        // session through disconnect) always runs, token or no token, so a
        // late-but-genuine `Ok(session)` is never silently leaked just
        // because its notification was dropped as stale.
        let attempt_token = Arc::clone(&self.connect_attempt);
        let my_attempt = attempt_token.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(self.gateway.open_session(
            &definition,
            credential,
            Box::new(move |result| {
                let notify = |connect_result: ConnectResult| {
                    if attempt_token.load(Ordering::SeqCst) == my_attempt {
                        on_result(connect_result);
                    } else {
                        tracing::info!(
                            definition_id = id.value(),
                            "dropping a stale connect result superseded by cancel or a newer attempt"
                        );
                    }
                };
                match result {
                    Ok(session) => {
                        // `SessionRegistry::connect`'s only error is
                        // `AlreadyConnected` (its own doc); any `Err` here is
                        // that one case.
                        match registry.connect(id, session, Box::new(on_unsolicited_disconnect)) {
                            Ok(()) => {
                                tracing::info!(definition_id = id.value(), "connect succeeded");
                                notify(ConnectResult::Connected)
                            }
                            Err(SessionRegistryError::AlreadyConnected(_))
                            | Err(SessionRegistryError::NotConnected(_)) => {
                                tracing::warn!(
                                    definition_id = id.value(),
                                    "connect rejected: a session is already registered for this id"
                                );
                                notify(ConnectResult::AlreadyConnected)
                            }
                        }
                    }
                    Err(failure) => {
                        tracing::warn!(definition_id = id.value(), %failure, "connect failed");
                        notify(ConnectResult::Failed(failure));
                    }
                }
            }),
        ))
    }

    /// Closes the live session registered for `id`, if any. Non-blocking
    /// (`SessionRegistry::disconnect`'s own doc) — safe to call directly
    /// from the Qt thread without any `qt_thread.queue(...)` marshaling.
    /// See [`Self::test_connection`]'s doc for this crate's logging
    /// obligation.
    #[tracing::instrument(name = "ui.disconnect", skip(self), fields(definition_id = id.value()))]
    pub fn disconnect(&self, id: DefinitionId) -> Result<(), SessionRegistryError> {
        let result = self.registry.disconnect(id);
        match &result {
            Ok(()) => tracing::info!("disconnect requested"),
            Err(error) => tracing::warn!(%error, "disconnect rejected"),
        }
        result
    }

    /// Whether a live session is currently registered for `id`.
    pub fn state(&self, id: DefinitionId) -> SessionState {
        self.registry.state(id)
    }

    /// How many saved definitions currently have a *live* session
    /// registered — reverse engineering's import wizard step (`specs/
    /// reverse-engineering/tasks.md` task 21) needs this exact count for
    /// its own step-0 fallback affordance: whether anything is actually
    /// selectable right now, not merely how many definitions are saved
    /// (`row_count`/`DefinitionsModel`'s own row count already answers
    /// that). Kept here, alongside [`Self::state`], rather than computed
    /// in QML by walking `DefinitionsModel` row by row: this crate's own
    /// convention keeps such logic in the Rust view-model
    /// (docs/standards/TESTING.md: "logic lives in Rust view-models per
    /// CXX-QT.md"), and `DefinitionsCollection::list` already hands back
    /// every saved id in one call, with no QML-side model-iteration
    /// idiom needed.
    pub fn connected_definition_count(&self) -> usize {
        let definitions = self.definitions.lock().unwrap();
        definitions
            .list()
            .iter()
            .filter(|(id, _)| self.registry.state(*id) == SessionState::Connected)
            .count()
    }

    /// Hands back the exact [`SessionRegistry`] this state connects/
    /// disconnects sessions through — an `Arc` clone, not a fresh registry
    /// (`Self::new` mints exactly one, here, and never again). Reverse
    /// engineering's import wizard (`specs/reverse-engineering/tasks.md`
    /// task 21) needs the very same instance to look up an
    /// already-connected `&dyn DbSession` by definition id
    /// (`SessionRegistry::with_session`) — reusing this accessor, rather
    /// than a second, parallel session-tracking mechanism, is what
    /// guarantees the wizard ever sees a session this state itself
    /// registered. Plain Rust method, never exposed to QML — the
    /// composition root (`crates/app`) is this accessor's one real caller,
    /// reading it off `ConnectionManagerBridge` once at startup to
    /// `configure` the import wizard's own bridge.
    pub fn session_registry(&self) -> Arc<SessionRegistry> {
        Arc::clone(&self.registry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use pg_schema_core::ports::{
        DbSession, DisconnectNotice, SessionOutcomeCallback, TestOutcomeCallback,
    };

    use crate::test_support::{FakeDefinitionStore, FakeSecretStore};

    fn fields(name: &str) -> DefinitionFields {
        DefinitionFields {
            name: name.to_string(),
            host: "db.example.com".to_string(),
            port: 5432,
            database: "app".to_string(),
            user: "alice".to_string(),
            tls_mode: TlsMode::VerifyFull,
        }
    }

    /// How a fake `DbGateway` operation delivers its scripted outcome —
    /// mirrors `pg_schema_core::ports::fakes::Delivery`.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Delivery {
        Immediate,
        Deferred,
    }

    struct PendingTest {
        cancelled: Arc<AtomicBool>,
        outcome: Result<TestOutcome, ConnectionFailure>,
        callback: TestOutcomeCallback,
    }

    struct PendingOpen {
        cancelled: Arc<AtomicBool>,
        outcome: Result<(), ConnectionFailure>,
        callback: Box<dyn FnOnce(Result<(), ConnectionFailure>) + Send>,
    }

    /// One scripted `test_connection` outcome, keyed by definition name.
    type TestScripts = HashMap<String, (Result<TestOutcome, ConnectionFailure>, Delivery)>;
    /// One scripted `open_session` outcome, keyed by definition name.
    type OpenScripts = HashMap<String, (Result<(), ConnectionFailure>, Delivery)>;
    /// The disconnect trigger behind each fake session opened so far, keyed
    /// by definition name — shared (`Arc`) so a `'static` completion closure
    /// can hold its own clone rather than borrowing the gateway.
    type LiveSessions = Arc<Mutex<HashMap<String, Arc<Mutex<Option<DisconnectNotice>>>>>>;

    #[derive(Default)]
    struct FakeDbGateway {
        test_scripts: Mutex<TestScripts>,
        open_scripts: Mutex<OpenScripts>,
        pending_tests: Mutex<Vec<PendingTest>>,
        pending_opens: Mutex<Vec<PendingOpen>>,
        live_sessions: LiveSessions,
        disconnect_calls: AtomicU32,
        // Every credential each operation kind actually received, in call
        // order — cascade review, task 19, finding 1: the production
        // `connect()` resolution logic (typed / stored / passwordless) is
        // this fake's entire reason for existing in this file, but until
        // this was added, neither operation read its `credential` argument
        // at all (`_credential`), so no test could tell a swapped or
        // silently dropped credential from a correct one. An empty vec
        // after a call proves the operation was *never invoked* — the
        // property the `NeedsPassword` tests need (stronger than relying
        // solely on `Scriptable`'s own "panic if unscripted" safety net).
        received_test_credentials: Mutex<Vec<Option<Secret>>>,
        received_open_credentials: Mutex<Vec<Option<Secret>>>,
    }

    impl FakeDbGateway {
        fn new() -> Self {
            Self::default()
        }

        fn script_test(
            &self,
            name: &str,
            outcome: Result<TestOutcome, ConnectionFailure>,
            delivery: Delivery,
        ) {
            self.test_scripts
                .lock()
                .unwrap()
                .insert(name.to_string(), (outcome, delivery));
        }

        fn script_open(
            &self,
            name: &str,
            outcome: Result<(), ConnectionFailure>,
            delivery: Delivery,
        ) {
            self.open_scripts
                .lock()
                .unwrap()
                .insert(name.to_string(), (outcome, delivery));
        }

        fn drain_pending(&self) {
            let due: Vec<PendingTest> = self.pending_tests.lock().unwrap().drain(..).collect();
            for pending in due {
                if !pending.cancelled.load(Ordering::SeqCst) {
                    (pending.callback)(pending.outcome);
                }
            }
            let due: Vec<PendingOpen> = self.pending_opens.lock().unwrap().drain(..).collect();
            for pending in due {
                if !pending.cancelled.load(Ordering::SeqCst) {
                    (pending.callback)(pending.outcome);
                }
            }
        }

        /// Delivers every pending deferred outcome **regardless of whether
        /// its handle was cancelled** — `drain_pending` above only ever
        /// models the well-behaved-adapter case (suppressing a cancelled
        /// callback). The port's own cancellation contract equally allows
        /// the *other* case: "the callback may still fire after `cancel()`
        /// returns... if the operation had already reached its outcome
        /// before the adapter noticed the cancellation flag"
        /// (`pg_schema_core::ports::db_gateway`). This is the opt-in a test
        /// needs to exercise that adversarial race — cascade review, task
        /// 19, finding 2 / missed item 2: without it, `ConnectionOpsState`'s
        /// per-attempt result token could never be proven to matter, since
        /// this fake's own cancellation bookkeeping would always suppress
        /// the late callback on its own first.
        fn drain_pending_ignoring_cancellation(&self) {
            let due: Vec<PendingTest> = self.pending_tests.lock().unwrap().drain(..).collect();
            for pending in due {
                (pending.callback)(pending.outcome);
            }
            let due: Vec<PendingOpen> = self.pending_opens.lock().unwrap().drain(..).collect();
            for pending in due {
                (pending.callback)(pending.outcome);
            }
        }

        /// Every credential `test_connection` has been called with, in call
        /// order (cascade review, task 19, finding 1).
        fn test_credentials(&self) -> Vec<Option<Secret>> {
            self.received_test_credentials.lock().unwrap().clone()
        }

        /// Every credential `open_session` has been called with, in call
        /// order.
        fn open_credentials(&self) -> Vec<Option<Secret>> {
            self.received_open_credentials.lock().unwrap().clone()
        }

        fn simulate_unsolicited_disconnect(&self, name: &str) {
            let trigger = self
                .live_sessions
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .expect("no session ever opened for this name");
            if let Some(listener) = trigger.lock().unwrap().take() {
                listener();
            }
        }

        fn disconnect_call_count(&self) -> u32 {
            self.disconnect_calls.load(Ordering::SeqCst)
        }
    }

    struct FakeSession {
        trigger: Arc<Mutex<Option<DisconnectNotice>>>,
    }

    impl DbSession for FakeSession {
        fn on_unsolicited_disconnect(&self, listener: DisconnectNotice) {
            *self.trigger.lock().unwrap() = Some(listener);
        }
    }

    struct FakeCancellationHandle {
        cancelled: Arc<AtomicBool>,
    }

    impl CancellationHandle for FakeCancellationHandle {
        fn cancel(&self) {
            self.cancelled.store(true, Ordering::SeqCst);
        }

        fn is_cancelled(&self) -> bool {
            self.cancelled.load(Ordering::SeqCst)
        }
    }

    impl DbGateway for FakeDbGateway {
        fn test_connection(
            &self,
            definition: &ConnectionDefinition,
            credential: Option<Secret>,
            on_complete: TestOutcomeCallback,
        ) -> Box<dyn CancellationHandle> {
            self.received_test_credentials
                .lock()
                .unwrap()
                .push(credential.clone());
            let name = definition.name().as_str().to_string();
            let (outcome, delivery) = self
                .test_scripts
                .lock()
                .unwrap()
                .get(&name)
                .cloned()
                .unwrap_or_else(|| panic!("no test_connection outcome scripted for {name:?}"));
            let cancelled = Arc::new(AtomicBool::new(false));
            match delivery {
                Delivery::Immediate => on_complete(outcome),
                Delivery::Deferred => self.pending_tests.lock().unwrap().push(PendingTest {
                    cancelled: Arc::clone(&cancelled),
                    outcome,
                    callback: on_complete,
                }),
            }
            Box::new(FakeCancellationHandle { cancelled })
        }

        fn open_session(
            &self,
            definition: &ConnectionDefinition,
            credential: Option<Secret>,
            on_complete: SessionOutcomeCallback,
        ) -> Box<dyn CancellationHandle> {
            self.received_open_credentials
                .lock()
                .unwrap()
                .push(credential.clone());
            let name = definition.name().as_str().to_string();
            let (outcome, delivery) = self
                .open_scripts
                .lock()
                .unwrap()
                .get(&name)
                .cloned()
                .unwrap_or_else(|| panic!("no open_session outcome scripted for {name:?}"));
            let live_sessions = Arc::clone(&self.live_sessions);
            let name_for_session = name.clone();
            let wrapped: Box<dyn FnOnce(Result<(), ConnectionFailure>) + Send> =
                Box::new(move |result: Result<(), ConnectionFailure>| {
                    on_complete(result.map(|()| {
                        let trigger = Arc::new(Mutex::new(None));
                        live_sessions
                            .lock()
                            .unwrap()
                            .insert(name_for_session, Arc::clone(&trigger));
                        Box::new(FakeSession { trigger }) as Box<dyn DbSession>
                    }))
                });
            let cancelled = Arc::new(AtomicBool::new(false));
            match delivery {
                Delivery::Immediate => wrapped(outcome),
                Delivery::Deferred => self.pending_opens.lock().unwrap().push(PendingOpen {
                    cancelled: Arc::clone(&cancelled),
                    outcome,
                    callback: wrapped,
                }),
            }
            Box::new(FakeCancellationHandle { cancelled })
        }

        fn disconnect(&self, _session: Box<dyn DbSession>) {
            self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    // --- DefinitionsModelState --------------------------------------------

    fn model_state() -> (DefinitionsModelState, Arc<FakeDefinitionStore>) {
        let secrets = Arc::new(FakeSecretStore::new());
        let store = Arc::new(FakeDefinitionStore::new());
        let collection = Arc::new(Mutex::new(DefinitionsCollection::new()));
        let state = DefinitionsModelState::new(
            secrets,
            Arc::clone(&store) as Arc<dyn DefinitionStore>,
            collection,
        );
        (state, store)
    }

    #[test]
    fn take_recovery_warning_delegates_to_the_definition_store() {
        let (state, store) = model_state();
        assert_eq!(
            state.take_recovery_warning(),
            None,
            "a fresh store reports no recovery warning"
        );

        store.simulate_recovery_warning("connections.json was corrupt");

        assert_eq!(
            state.take_recovery_warning(),
            Some("connections.json was corrupt".to_string())
        );
        assert_eq!(
            state.take_recovery_warning(),
            None,
            "take_recovery_warning is one-shot"
        );
    }

    #[test]
    fn has_recovery_warning_delegates_and_never_drains() {
        let (state, store) = model_state();
        assert!(
            !state.has_recovery_warning(),
            "a fresh store reports no recovery warning"
        );

        store.simulate_recovery_warning("connections.json was corrupt");

        assert!(state.has_recovery_warning());
        assert!(
            state.has_recovery_warning(),
            "peeking must be repeatable -- it must never drain the warning"
        );
        assert_eq!(
            state.take_recovery_warning(),
            Some("connections.json was corrupt".to_string()),
            "the real, one-shot reader must still see the warning after any number of peeks"
        );
        assert!(
            !state.has_recovery_warning(),
            "once take_recovery_warning drains it, the peek must reflect that too"
        );
    }

    #[test]
    fn add_appears_as_a_row_and_persists() {
        let (mut state, store) = model_state();

        let (id, outcome) = state.add(fields("prod"), None).unwrap();

        assert_eq!(outcome.credential, CredentialOutcome::NoPassword);
        assert_eq!(outcome.save_error, None);
        assert_eq!(state.row_count(), 1);
        assert_eq!(state.id_at(0), Some(id));
        let row = state.row(0).unwrap();
        assert_eq!(row.name, "prod");
        assert_eq!(row.host, "db.example.com");
        assert_eq!(row.port, 5432);
        assert_eq!(store.save_call_count(), 1);
    }

    #[test]
    fn add_with_a_password_reports_applied() {
        let (mut state, _store) = model_state();

        let (_id, outcome) = state
            .add(fields("prod"), Some(Secret::new("s3cret")))
            .unwrap();

        assert_eq!(outcome.credential, CredentialOutcome::Applied);
    }

    #[test]
    fn add_rejects_a_duplicate_name_without_touching_the_store() {
        let (mut state, store) = model_state();
        state.add(fields("prod"), None).unwrap();

        let result = state.add(fields("prod"), None);

        assert_eq!(
            result.unwrap_err(),
            DefinitionMutationError::Collection(DefinitionsError::DuplicateName(
                ConnectionName::new("prod").unwrap()
            ))
        );
        assert_eq!(state.row_count(), 1);
        assert_eq!(
            store.save_call_count(),
            1,
            "the rejected add must never persist"
        );
    }

    #[test]
    fn add_rejects_an_invalid_field_before_touching_the_collection() {
        let (mut state, store) = model_state();

        let result = state.add(fields(""), None);

        assert_eq!(
            result.unwrap_err(),
            DefinitionMutationError::InvalidField(ConnectionDefinitionError::EmptyName)
        );
        assert_eq!(state.row_count(), 0);
        assert_eq!(store.save_call_count(), 0);
    }

    #[test]
    fn validate_definition_rejects_an_empty_host_without_touching_the_collection() {
        let (state, _store) = model_state();
        let mut invalid = fields("prod");
        invalid.host = String::new();

        let result = state.validate_definition(&invalid);

        assert_eq!(result, Err(ConnectionDefinitionError::EmptyHost));
        assert_eq!(
            state.row_count(),
            0,
            "a read-only pre-check must never mutate the collection"
        );
    }

    #[test]
    fn validate_definition_rejects_port_zero() {
        let (state, _store) = model_state();
        let mut invalid = fields("prod");
        invalid.port = 0;

        assert_eq!(
            state.validate_definition(&invalid),
            Err(ConnectionDefinitionError::InvalidPort(0))
        );
        assert_eq!(state.row_count(), 0);
    }

    #[test]
    fn validate_definition_rejects_an_empty_database() {
        let (state, _store) = model_state();
        let mut invalid = fields("prod");
        invalid.database = String::new();

        assert_eq!(
            state.validate_definition(&invalid),
            Err(ConnectionDefinitionError::EmptyDatabase)
        );
        assert_eq!(state.row_count(), 0);
    }

    #[test]
    fn validate_definition_rejects_an_empty_user() {
        let (state, _store) = model_state();
        let mut invalid = fields("prod");
        invalid.user = String::new();

        assert_eq!(
            state.validate_definition(&invalid),
            Err(ConnectionDefinitionError::EmptyUser)
        );
        assert_eq!(state.row_count(), 0);
    }

    #[test]
    fn validate_definition_accepts_a_fully_valid_set_of_fields() {
        let (state, _store) = model_state();

        let definition = state.validate_definition(&fields("prod")).unwrap();

        assert_eq!(definition.name().as_str(), "prod");
    }

    #[test]
    fn add_reports_a_save_error_but_keeps_the_in_memory_mutation() {
        let (mut state, store) = model_state();
        store.set_fail_save(true);

        let (id, outcome) = state.add(fields("prod"), None).unwrap();

        assert!(outcome.save_error.is_some());
        assert_eq!(
            state.row_count(),
            1,
            "the in-memory mutation must hold even if persisting it failed"
        );
        assert_eq!(state.id_at(0), Some(id));
    }

    #[test]
    fn edit_keeps_the_same_id_and_updates_fields() {
        let (mut state, _store) = model_state();
        let (id, _) = state.add(fields("prod"), None).unwrap();

        let mut updated = fields("prod");
        updated.host = "db2.example.com".to_string();
        state.edit(id, updated, None).unwrap();

        assert_eq!(state.id_at(0), Some(id));
        assert_eq!(state.row(0).unwrap().host, "db2.example.com");
    }

    /// Locks the layer `crate::definitions_model`'s removed ad hoc
    /// not-found precheck (i18n task 10) now relies on entirely:
    /// `DefinitionsCollection::edit`'s own `index_of(id)?` already
    /// propagates `DefinitionsError::NotFound` through
    /// `CredentialLifecycle::edit` up to this state's own `Err`, with no
    /// separate guard needed in the bridge file above this one. Mirrors
    /// `definitions_model::tests::precheck_duplicate_tests`'s identical
    /// stale-id pattern, one layer down.
    #[test]
    fn edit_on_an_unknown_id_is_a_not_found_error() {
        let (mut state, _store) = model_state();
        let unknown = DefinitionId::new(999);

        let result = state.edit(unknown, fields("prod"), None);

        assert_eq!(
            result.unwrap_err(),
            DefinitionMutationError::Collection(DefinitionsError::NotFound(unknown))
        );
    }

    #[test]
    fn duplicate_creates_a_second_row_under_the_new_name() {
        let (mut state, _store) = model_state();
        let (id, _) = state.add(fields("prod"), None).unwrap();

        let (new_id, _) = state.duplicate(id, "prod-copy".to_string()).unwrap();

        assert_ne!(new_id, id);
        assert_eq!(state.row_count(), 2);
    }

    #[test]
    fn delete_removes_the_row() {
        let (mut state, _store) = model_state();
        let (id, _) = state.add(fields("prod"), None).unwrap();

        state.delete(id).unwrap();

        assert_eq!(state.row_count(), 0);
        assert_eq!(state.id_at(0), None);
    }

    #[test]
    fn row_and_id_at_are_none_out_of_range() {
        let (state, _store) = model_state();

        assert_eq!(state.row(0), None);
        assert_eq!(state.id_at(0), None);
    }

    #[test]
    fn index_of_tracks_the_current_position_and_none_after_delete() {
        let (mut state, _store) = model_state();
        let (id, _) = state.add(fields("prod"), None).unwrap();
        state.add(fields("staging"), None).unwrap();

        assert_eq!(state.index_of(id), Some(0));

        state.delete(id).unwrap();

        assert_eq!(state.index_of(id), None);
    }

    #[test]
    fn name_is_available_reports_a_collision_and_excludes_the_editing_entry() {
        let (mut state, _store) = model_state();
        let (id, _) = state.add(fields("prod"), None).unwrap();

        let taken = ConnectionName::new("prod").unwrap();
        assert!(!state.name_is_available(&taken, None));
        assert!(
            state.name_is_available(&taken, Some(id)),
            "renaming an entry to its own current name must not count as a collision"
        );

        let free = ConnectionName::new("staging").unwrap();
        assert!(state.name_is_available(&free, None));
    }

    #[test]
    fn store_availability_reflects_the_secret_store() {
        let secrets = Arc::new(FakeSecretStore::new());
        *secrets.available.lock().unwrap() = false;
        let store: Arc<dyn DefinitionStore> = Arc::new(FakeDefinitionStore::new());
        let collection = Arc::new(Mutex::new(DefinitionsCollection::new()));
        let state = DefinitionsModelState::new(secrets, store, collection);

        assert_eq!(state.store_availability(), StoreAvailability::SessionOnly);
    }

    // --- ConnectionOpsState ------------------------------------------------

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

    fn ops_state() -> (
        ConnectionOpsState,
        Arc<FakeDbGateway>,
        Arc<FakeSecretStore>,
        DefinitionId,
    ) {
        let gateway = Arc::new(FakeDbGateway::new());
        let secrets = Arc::new(FakeSecretStore::new());
        let mut collection = DefinitionsCollection::new();
        let id = collection.add(definition("prod")).unwrap();
        let definitions = Arc::new(Mutex::new(collection));
        let ops = ConnectionOpsState::new(
            Arc::clone(&gateway) as Arc<dyn DbGateway>,
            definitions,
            Arc::clone(&secrets) as Arc<dyn SecretStore>,
        );
        (ops, gateway, secrets, id)
    }

    #[test]
    fn session_registry_returns_the_same_registry_a_prior_connect_populated() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let _handle = ops
            .connect(id, None, true, false, |_result| {}, || {})
            .unwrap();

        let registry = ops.session_registry();

        assert_eq!(
            registry.state(id),
            SessionState::Connected,
            "session_registry() must be the exact same instance connect() populated, not a \
             fresh, empty one"
        );
    }

    #[test]
    fn connected_definition_count_is_zero_for_a_saved_but_disconnected_definition() {
        let (ops, _gateway, _secrets, _id) = ops_state();

        assert_eq!(ops.connected_definition_count(), 0);
    }

    #[test]
    fn connected_definition_count_counts_a_connected_definition() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let _handle = ops.connect(id, None, true, false, |_| {}, || {}).unwrap();

        assert_eq!(ops.connected_definition_count(), 1);
    }

    #[test]
    fn connected_definition_count_drops_back_to_zero_after_disconnect() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let _handle = ops.connect(id, None, true, false, |_| {}, || {}).unwrap();

        ops.disconnect(id).unwrap();

        assert_eq!(ops.connected_definition_count(), 0);
    }

    // --- ConnectionOpsState::test_connection_with_values -------------------
    //
    // Replaces the task-17 id-based `test_connection` (removed — spec.md's
    // Test connection FR names no saved-definition precondition; requiring
    // a save first was an implementation constraint, not a spec one). These
    // tests build a `DefinitionFields` directly rather than adding anything
    // to the collection first — proving this method never consults the
    // collection to build the definition it tests (only `existing_id`, when
    // present, is used, and only to look up a stored secret).

    #[test]
    fn test_connection_with_values_reports_the_scripted_success() {
        let (ops, gateway, _secrets, _id) = ops_state();
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Immediate);
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = ops
            .test_connection_with_values(&fields("prod"), None, None, move |outcome| {
                *slot.lock().unwrap() = Some(outcome);
            })
            .unwrap();

        assert_eq!(*result.lock().unwrap(), Some(Ok(TestOutcome::new("16.2"))));
        assert_eq!(
            gateway.test_credentials(),
            vec![None],
            "no credential was supplied, so none must reach the gateway"
        );
    }

    #[test]
    fn test_connection_with_values_reports_a_categorized_failure() {
        let (ops, gateway, _secrets, _id) = ops_state();
        gateway.script_test(
            "prod",
            Err(ConnectionFailure::AuthFailed),
            Delivery::Immediate,
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = ops
            .test_connection_with_values(&fields("prod"), None, None, move |outcome| {
                *slot.lock().unwrap() = Some(outcome);
            })
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(Err(ConnectionFailure::AuthFailed))
        );
    }

    #[test]
    fn test_connection_with_values_rejects_invalid_fields_without_reaching_the_gateway() {
        let (ops, gateway, _secrets, _id) = ops_state();
        let mut invalid = fields("prod");
        invalid.host = String::new();

        let result = ops.test_connection_with_values(&invalid, None, None, |_| {
            panic!("must never be called: an invalid field must not reach the gateway")
        });

        assert!(result.is_err());
        assert!(
            gateway.test_credentials().is_empty(),
            "an invalid-field rejection must never call DbGateway::test_connection"
        );
    }

    #[test]
    fn test_connection_with_values_uses_the_typed_password_over_a_stored_one() {
        let (ops, gateway, secrets, id) = ops_state();
        secrets.store(id, Secret::new("stored")).unwrap();
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Immediate);

        let _handle = ops
            .test_connection_with_values(
                &fields("prod"),
                Some(Secret::new("typed")),
                Some(id),
                |_| {},
            )
            .unwrap();

        assert_eq!(
            gateway.test_credentials(),
            vec![Some(Secret::new("typed"))],
            "an explicitly typed password always wins over a stored one"
        );
    }

    #[test]
    fn test_connection_with_values_falls_back_to_the_stored_secret_when_editing_and_blank() {
        let (ops, gateway, secrets, id) = ops_state();
        secrets.store(id, Secret::new("stored")).unwrap();
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Immediate);

        let _handle = ops
            .test_connection_with_values(&fields("prod"), None, Some(id), |_| {})
            .unwrap();

        assert_eq!(
            gateway.test_credentials(),
            vec![Some(Secret::new("stored"))],
            "a blank password while editing an existing definition falls back to its stored secret"
        );
    }

    /// Cascade review (task 20b, finding 1): a `SecretStore::retrieve`
    /// failure (keyring unreachable, access denied) while editing and
    /// blank must still let the test proceed with `None` — Test keeps its
    /// unconditional contract, no `NeedsPassword` gate — but must not be
    /// silently indistinguishable from a genuine miss (the WARN log this
    /// exercises is not asserted here; `gateway.test_credentials()` is the
    /// cheap, already-established assertion seam this test module uses
    /// throughout, and is what proves the *behavior* half of the fix).
    #[test]
    fn test_connection_with_values_proceeds_with_no_credential_when_the_store_is_unavailable() {
        let (ops, gateway, secrets, id) = ops_state();
        secrets.store(id, Secret::new("stored")).unwrap();
        *secrets.available.lock().unwrap() = false;
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Immediate);

        let _handle = ops
            .test_connection_with_values(&fields("prod"), None, Some(id), |_| {})
            .unwrap();

        assert_eq!(
            gateway.test_credentials(),
            vec![None],
            "a retrieve failure must still reach the gateway, with no credential, rather than \
             blocking the test attempt"
        );
    }

    #[test]
    fn test_connection_with_values_uses_no_credential_for_a_new_definition_when_blank() {
        let (ops, gateway, _secrets, _id) = ops_state();
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Immediate);

        let _handle = ops
            .test_connection_with_values(&fields("prod"), None, None, |_| {})
            .unwrap();

        assert_eq!(
            gateway.test_credentials(),
            vec![None],
            "a blank password with no existing definition to fall back to must reach the gateway as None"
        );
    }

    #[test]
    fn cancelling_a_deferred_test_connection_with_values_before_drain_prevents_delivery() {
        let (ops, gateway, _secrets, _id) = ops_state();
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Deferred);
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let handle = ops
            .test_connection_with_values(&fields("prod"), None, None, move |outcome| {
                *slot.lock().unwrap() = Some(outcome);
            })
            .unwrap();
        handle.cancel();
        gateway.drain_pending();

        assert_eq!(*result.lock().unwrap(), None);
    }

    #[test]
    fn connect_registers_the_session_and_reports_connected() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = ops
            .connect(
                id,
                None,
                true,
                false,
                move |outcome| *slot.lock().unwrap() = Some(outcome),
                || {},
            )
            .unwrap();

        assert_eq!(*result.lock().unwrap(), Some(ConnectResult::Connected));
        assert_eq!(ops.state(id), SessionState::Connected);
    }

    #[test]
    fn connect_reports_a_categorized_failure_and_never_registers_a_session() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open(
            "prod",
            Err(ConnectionFailure::NetworkUnreachable),
            Delivery::Immediate,
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = ops
            .connect(
                id,
                None,
                true,
                false,
                move |outcome| *slot.lock().unwrap() = Some(outcome),
                || {},
            )
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(ConnectResult::Failed(ConnectionFailure::NetworkUnreachable))
        );
        assert_eq!(ops.state(id), SessionState::Disconnected);
    }

    #[test]
    fn a_second_connect_for_an_already_connected_id_reports_already_connected() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let _handle = ops.connect(id, None, true, false, |_| {}, || {}).unwrap();

        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);
        let _handle = ops
            .connect(
                id,
                None,
                true,
                false,
                move |outcome| *slot.lock().unwrap() = Some(outcome),
                || {},
            )
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(ConnectResult::AlreadyConnected)
        );
        assert_eq!(
            gateway.disconnect_call_count(),
            1,
            "the redundant session must still be routed through the gateway to close it"
        );
    }

    #[test]
    fn connect_on_an_unknown_id_is_a_not_found_error() {
        let (ops, _gateway, _secrets, _id) = ops_state();
        let unknown = DefinitionId::new(999);

        let result = ops.connect(unknown, None, true, false, |_| {}, || {});

        assert_eq!(result.err(), Some(ConnectRequestError::NotFound(unknown)));
    }

    #[test]
    fn disconnect_closes_a_connected_session() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let _handle = ops.connect(id, None, true, false, |_| {}, || {}).unwrap();

        ops.disconnect(id).unwrap();

        assert_eq!(ops.state(id), SessionState::Disconnected);
        assert_eq!(gateway.disconnect_call_count(), 1);
    }

    #[test]
    fn an_unsolicited_disconnect_fires_the_notice_and_flips_state() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let fired = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&fired);

        let _handle = ops
            .connect(
                id,
                None,
                true,
                false,
                |_| {},
                move || flag.store(true, Ordering::SeqCst),
            )
            .unwrap();
        gateway.simulate_unsolicited_disconnect("prod");

        assert!(fired.load(Ordering::SeqCst));
        assert_eq!(ops.state(id), SessionState::Disconnected);
    }

    // --- Credential resolution on connect (task 19) ------------------------

    #[test]
    fn connect_with_no_typed_password_and_none_stored_needs_a_password() {
        let (ops, gateway, _secrets, id) = ops_state();

        // No `script_open` call: if the implementation incorrectly reached
        // the gateway anyway, `FakeDbGateway::open_session` would panic on
        // the missing script — this test's real assertion is that it never
        // gets that far.
        let result = ops.connect(
            id,
            None,
            false,
            false,
            |_| panic!("must not be called: no credential was ever resolved"),
            || {},
        );

        assert_eq!(result.err(), Some(ConnectRequestError::NeedsPassword));
        assert!(
            gateway.open_credentials().is_empty(),
            "open_session must never be called when no credential resolved"
        );
    }

    #[test]
    fn connect_with_no_typed_password_reuses_a_stored_secret_silently() {
        let (ops, gateway, secrets, id) = ops_state();
        secrets.store(id, Secret::new("s3cret")).unwrap();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let outcome = ops.connect(
            id,
            None,
            false,
            false,
            move |r| *slot.lock().unwrap() = Some(r),
            || {},
        );

        assert!(
            outcome.is_ok(),
            "a stored secret must be used without needing a prompt"
        );
        assert_eq!(*result.lock().unwrap(), Some(ConnectResult::Connected));
        assert_eq!(
            gateway.open_credentials(),
            vec![Some(Secret::new("s3cret"))],
            "the stored secret itself — not merely the absence of an error \
             — must be what reaches DbGateway (cascade review finding 1)"
        );
    }

    #[test]
    fn connect_with_password_confirmed_and_no_password_proceeds_passwordless() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);

        let result = ops.connect(id, None, true, false, |_| {}, || {});

        assert!(
            result.is_ok(),
            "an explicitly confirmed empty password must not be treated as needing one"
        );
        assert_eq!(
            gateway.open_credentials(),
            vec![None],
            "an explicit passwordless attempt must reach the gateway as None, \
             not some other resolved value"
        );
    }

    #[test]
    fn connect_when_the_secret_store_cannot_be_reached_also_needs_a_password() {
        let (ops, gateway, secrets, id) = ops_state();
        *secrets.available.lock().unwrap() = false;

        let result = ops.connect(
            id,
            None,
            false,
            false,
            |_| panic!("must not be called: the store could not be reached"),
            || {},
        );

        assert_eq!(result.err(), Some(ConnectRequestError::NeedsPassword));
        assert!(
            gateway.open_credentials().is_empty(),
            "open_session must never be called when the store could not be reached"
        );
    }

    #[test]
    fn connect_with_a_typed_password_overrides_a_different_stored_secret() {
        let (ops, gateway, secrets, id) = ops_state();
        secrets.store(id, Secret::new("old")).unwrap();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);

        let _handle = ops
            .connect(id, Some(Secret::new("new")), true, true, |_| {}, || {})
            .unwrap();

        assert_eq!(secrets.retrieve(id).unwrap(), Some(Secret::new("new")));
        assert_eq!(
            gateway.open_credentials(),
            vec![Some(Secret::new("new"))],
            "the freshly typed password, not the stale stored one, must be \
             what actually reaches DbGateway (cascade review finding 1)"
        );
    }

    #[test]
    fn connect_with_save_password_stores_the_credential_used() {
        let (ops, gateway, secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);

        let _handle = ops
            .connect(id, Some(Secret::new("fresh")), true, true, |_| {}, || {})
            .unwrap();

        assert_eq!(secrets.retrieve(id).unwrap(), Some(Secret::new("fresh")));
        assert_eq!(gateway.open_credentials(), vec![Some(Secret::new("fresh"))]);
    }

    #[test]
    fn connect_without_save_password_leaves_the_secret_store_untouched() {
        let (ops, gateway, secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Immediate);

        let _handle = ops
            .connect(id, Some(Secret::new("fresh")), true, false, |_| {}, || {})
            .unwrap();

        assert_eq!(secrets.retrieve(id).unwrap(), None);
        assert_eq!(gateway.open_credentials(), vec![Some(Secret::new("fresh"))]);
    }

    #[test]
    fn connect_with_save_password_checked_still_stores_the_password_on_a_connect_failure() {
        // F3 (cascade review, downgraded to MINOR): eager save is
        // spec-permitted (spec.md's connect FR states no ordering
        // constraint between "save to the keyring" and the connect
        // outcome), but the failure path was previously untested. This
        // documents, as an asserted behavior rather than a silent gap,
        // that a prompted "save this password" persists even when the
        // connect attempt it accompanies then fails — the user's only
        // recourse to a mistyped-but-saved password is retyping it via the
        // editor form's own Save/Edit path.
        let (ops, gateway, secrets, id) = ops_state();
        gateway.script_open(
            "prod",
            Err(ConnectionFailure::AuthFailed),
            Delivery::Immediate,
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = ops
            .connect(
                id,
                Some(Secret::new("mistyped")),
                true,
                true,
                move |r| *slot.lock().unwrap() = Some(r),
                || {},
            )
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(ConnectResult::Failed(ConnectionFailure::AuthFailed))
        );
        assert_eq!(
            secrets.retrieve(id).unwrap(),
            Some(Secret::new("mistyped")),
            "an unverified, later-rejected password is still persisted — \
             eager save is spec-permitted (spec.md connect/disconnect FR), \
             not a silent side effect"
        );
    }

    // --- Cancellation drops a late result (task 19 cascade review finding 2) --

    #[test]
    fn cancelling_a_test_connection_with_values_drops_a_late_result_even_if_the_adapter_delivers_it_anyway()
     {
        let (ops, gateway, _secrets, _id) = ops_state();
        gateway.script_test("prod", Ok(TestOutcome::new("16.2")), Delivery::Deferred);
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let handle = ops
            .test_connection_with_values(&fields("prod"), None, None, move |outcome| {
                *slot.lock().unwrap() = Some(outcome);
            })
            .unwrap();
        handle.cancel();
        ops.invalidate_test_attempt();
        // Simulates the adversarial race the port's own cancellation
        // contract explicitly allows: the adapter delivers the callback
        // anyway, despite the handle already being cancelled
        // (`drain_pending`, by contrast, would itself suppress this —
        // `drain_pending_ignoring_cancellation` is the opt-in that proves
        // the *token*, not the fake's own bookkeeping, is what stops it).
        gateway.drain_pending_ignoring_cancellation();

        assert_eq!(
            *result.lock().unwrap(),
            None,
            "a late result after cancel must be dropped by the attempt \
             token, not merely by the fake's own cancellation bookkeeping"
        );
    }

    #[test]
    fn cancelling_a_connect_drops_a_late_result_but_still_registers_the_session() {
        let (ops, gateway, _secrets, id) = ops_state();
        gateway.script_open("prod", Ok(()), Delivery::Deferred);
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let handle = ops
            .connect(
                id,
                None,
                true,
                false,
                move |outcome| *slot.lock().unwrap() = Some(outcome),
                || {},
            )
            .unwrap();
        handle.cancel();
        ops.invalidate_connect_attempt();
        gateway.drain_pending_ignoring_cancellation();

        assert_eq!(
            *result.lock().unwrap(),
            None,
            "a late connect result after cancel must be dropped from the \
             caller-visible notification"
        );
        assert_eq!(
            ops.state(id),
            SessionState::Connected,
            "the session-registry bookkeeping must still run even when the \
             notification is dropped as stale — otherwise a late-but-genuine \
             Ok(session) would leak a live connection nothing can close"
        );
    }
}
