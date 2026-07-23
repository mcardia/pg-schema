//! The `cxx-qt` bridge for the definitions list model
//! (`specs/connection-management/tasks.md` task 17): a `QAbstractListModel`
//! exposing `DefinitionsCollection` rows to QML, plus the CRUD invokables
//! (add/edit/duplicate/delete). See `crate` (this crate's root doc) for the
//! threading rules and `crate::view_model` for the actual logic — this file
//! is intentionally thin: it converts `QString`/primitive boundary types to
//! and from `crate::view_model::DefinitionsModelState`'s plain-Rust types
//! and sequences the `QAbstractItemModel` row-change calls
//! (`beginInsertRows`/`endInsertRows`, ...) around each mutation; it makes no
//! validation or persistence decision of its own.
//!
//! ## Sequencing row-change calls around a fallible mutation
//!
//! `QAbstractItemModel` requires `beginInsertRows`/`beginRemoveRows` to
//! bracket the *actual* underlying change (called before it, matched by
//! `endInsertRows`/`endRemoveRows` after it) — never after the change has
//! already happened. Since `add`/`duplicate`/`delete` can fail (a duplicate
//! name, an unknown id) and this bridge cannot roll back a `begin*` call
//! once made, each invokable below first asks a **full** read-only
//! pre-check whether the mutation *will* succeed on the collection side,
//! and only calls `begin*` if so:
//!
//! - `add` calls `precheck_add`, which validates every one of the five
//!   newtype-backed fields via `DefinitionsModelState::validate_definition`
//!   (not the name alone) and then the name-collision check
//!   (`name_is_available`) — an earlier revision of this bridge checked
//!   only the name, leaving `Host`/`Port`/`DatabaseName`/`Username`
//!   validation failures reachable *after* `beginInsertRows` already fired
//!   (cascade review finding 1: a phantom insert the model never actually
//!   performs, which permanently desyncs any attached view or proxy model —
//!   `QAbstractItemModel`'s contract violation, not a cosmetic bug).
//! - `duplicate` calls `precheck_duplicate`, which checks the source id
//!   still exists (`index_of`) before the name-collision check — an
//!   earlier revision checked only the new name, leaving a stale/deleted
//!   source id reachable after `beginInsertRows` fired, since
//!   `DefinitionsCollection::duplicate` itself only discovers a missing
//!   source id *internally*, on the mutation that follows (cascade review
//!   finding 2).
//! - `remove_definition` already guarded correctly: its own `index_of`
//!   pre-check (mirrored by `precheck_duplicate` above) runs before
//!   `beginRemoveRows`.
//!
//! Because each pre-check calls the exact same validation/lookup the real
//! mutation performs, the mutation that follows a passing pre-check is
//! guaranteed to succeed: `CredentialLifecycle::{save,duplicate}` return
//! `Err` only from the pre-checkable collection invariants (duplicate name,
//! not found) — every other failure mode (a secret-store or
//! `DefinitionStore::save` problem) folds into `Ok` with a degraded
//! [`crate::view_model::MutationOutcome`], never an `Err` reaching this
//! bridge after `begin*` has already fired. Nothing else mutates this
//! collection concurrently (every invokable here runs on the Qt thread, per
//! `crate`'s own threading section), so no race exists between a pre-check
//! and the mutation that follows it in practice. `edit` needs no
//! `begin*`/`end*` pair at all — it does not change the row count, so an
//! in-place `dataChanged` signal is the correct, and simpler, notification.
//!
//! Verifying the resulting signal sequence against a live
//! `QAbstractItemModelTester` (or an actual `ListView`) needs a running Qt
//! event loop this crate's own tests do not have — deferred to the Qt Quick
//! Test harness, tasks 18/19 (docs/standards/TESTING.md: "QML smoke tests
//! ... minimal by design").
//!
//! ## Configuring before use
//!
//! `DefinitionsModel` is `Default`-constructible (a `cxx-qt` requirement for
//! a `#[qml_element]` type QML can instantiate) but starts unconfigured — no
//! [`crate::view_model::DefinitionsModelState`] exists until
//! [`qobject::DefinitionsModel::configure`] runs. `configure` is a plain
//! Rust method, never a `#[qinvokable]`: QML never sees or calls it. The
//! composition root (task 20) constructs the real `SecretStore`/
//! `DefinitionStore` adapters and the `Arc<Mutex<DefinitionsCollection>>`
//! shared with the sibling `ConnectionManagerBridge`, calls `configure`
//! once right after constructing this object and before `engine.load()`
//! runs, then calls [`qobject::DefinitionsModel::load`] to seed the initial
//! rows. Every other invokable below panics if called first — a
//! programming error caught immediately in development, never a state a
//! correctly wired app reaches (docs/standards/logging-errors.md's
//! `expect`-for-true-invariants exception) — **except**
//! [`qobject::DefinitionsModel::has_recovery_warning`], which is safe to
//! call unconditionally; see that invokable's own doc for why it needs to
//! be.

// `add`/`edit` take one argument per connection-definition field; a cxx-qt
// bridge invokable's parameter list must be individually cxx-representable
// (QString/i32/...), so bundling them into a single struct argument would
// need a shared cxx-qt struct type — a reasonable refinement left to task
// 18, once the actual QML editor form settles the exact field set this
// bridges to.
#![allow(clippy::too_many_arguments)]

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++Qt" {
        include!(<QtCore/QAbstractListModel>);
        /// Base class for the definitions list model.
        #[qobject]
        type QAbstractListModel;
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qhash.h");
        /// `QHash<i32, QByteArray>` from `cxx-qt-lib`.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;

        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;

        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;

        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/qvector.h");
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
    }

    extern "RustQt" {
        /// The definitions list model: rows are the app's saved
        /// `ConnectionDefinition`s (`crate::view_model::DefinitionRow`);
        /// `lastError` carries the most recent CRUD rejection message, for
        /// the editor form to display (spec: "duplicate names are rejected
        /// with a message").
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, last_error, cxx_name = "lastError")]
        type DefinitionsModel = super::DefinitionsModelRust;

        /// Adds a new connection definition. Returns `false` and sets
        /// `lastError` on a validation or duplicate-name rejection; an
        /// empty `password` means no password was supplied.
        #[qinvokable]
        fn add(
            self: Pin<&mut DefinitionsModel>,
            name: &QString,
            host: &QString,
            port: i32,
            database: &QString,
            user: &QString,
            password: &QString,
            tls_mode: i32,
        ) -> bool;

        /// Replaces the definition at `id`. `password` empty leaves the
        /// stored secret (if any) untouched — retyping an unchanged
        /// password is never required.
        #[qinvokable]
        fn edit(
            self: Pin<&mut DefinitionsModel>,
            id: i64,
            name: &QString,
            host: &QString,
            port: i32,
            database: &QString,
            user: &QString,
            password: &QString,
            tls_mode: i32,
        ) -> bool;

        /// Duplicates the definition at `id` under `new_name`, copying its
        /// stored secret if any.
        #[qinvokable]
        fn duplicate(self: Pin<&mut DefinitionsModel>, id: i64, new_name: &QString) -> bool;

        /// Removes the definition at `id`, and its stored secret if any.
        #[cxx_name = "removeDefinition"]
        #[qinvokable]
        fn remove_definition(self: Pin<&mut DefinitionsModel>, id: i64) -> bool;

        /// Whether a persistent secret store is currently reachable
        /// (ADR-004 degradation state) — `false` drives the "why
        /// persistence is off" notice (task 19's QML surface).
        #[cxx_name = "isSecretStorePersistent"]
        #[qinvokable]
        fn is_secret_store_persistent(self: &DefinitionsModel) -> bool;

        /// Returns, and clears, the most recent `connections.json`
        /// corrupt-file recovery warning (docs/reference/app-config.md's
        /// recovery rule; spec.md's persistence exception: "a corrupt
        /// definitions file starts the app with an empty list plus a
        /// warning"). An empty string means no warning is pending. The
        /// composition root (task 20) calls `load` once at startup, then
        /// the QML surface calls this once (e.g. `Component.onCompleted`)
        /// to read whatever `load` found — never a poll, since a recovery
        /// can only happen during that one `load` call.
        #[cxx_name = "takeRecoveryWarning"]
        #[qinvokable]
        fn take_recovery_warning(self: Pin<&mut DefinitionsModel>) -> QString;

        /// Non-consuming peek at whether a `takeRecoveryWarning` call would
        /// currently return a pending warning — never drains it. Backs the
        /// cross-feature fix for the regression `specs/reverse-engineering/
        /// tasks.md` task 20 introduced: re-hosting `ConnectionManager.qml`
        /// (and its `Component.onCompleted`/`takeRecoveryWarning` read)
        /// behind a lazily-instantiated `ConnectionsDialog` meant a corrupt-
        /// file warning was only ever shown if the user happened to open
        /// Database > Connections. `main.qml`'s own top level calls this
        /// once, at startup, to decide whether to auto-open that dialog so
        /// the warning still reaches the user without a manual click —
        /// `ConnectionManager.qml`'s own `takeRecoveryWarning` read remains
        /// the sole, one-shot drain-and-display site, completely unchanged.
        ///
        /// Safe to call on an unconfigured `DefinitionsModel` — unlike
        /// every other invokable here, which panics via `state()`'s own
        /// `.expect(...)` ("Configuring before use", this module's own
        /// doc). `main.qml`'s `Component.onCompleted` runs unconditionally,
        /// including in `crates/ui/tests/workspace_shell_qml.rs`'s own
        /// deliberately unconfigured `DefinitionsModel` (that file's own
        /// module doc explains why it stays unconfigured): an unconfigured
        /// model has nothing pending, so this returns `false` rather than
        /// panicking.
        #[cxx_name = "hasRecoveryWarning"]
        #[qinvokable]
        fn has_recovery_warning(self: &DefinitionsModel) -> bool;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new, unconfigured `DefinitionsModel` on the heap —
        /// the composition root (task 20) is the one caller outside this
        /// crate's own QML that needs an instance to hand to
        /// `QQmlApplicationEngine::set_initial_properties` before
        /// `engine.load()` runs (a plain QML-declared `DefinitionsModel {
        /// }` cannot be `configure`d from Rust afterwards). The generic
        /// `rust::cxxqtlib1::make_unique<T>()` template
        /// (`cxx-qt-lib/common.h`) this calls is the KDAB book's
        /// "Instantiating in Rust" pattern, applied to this crate's own
        /// `#[qobject]` type rather than a `cxx-qt-lib`-builtin one.
        #[cxx_name = "make_unique"]
        fn definitions_model_new() -> UniquePtr<DefinitionsModel>;
    }

    unsafe extern "RustQt" {
        /// Inherited from `QAbstractListModel` — see the module doc's
        /// "Sequencing row-change calls" section for why every call site
        /// below issues these before, not after, the underlying change.
        ///
        /// # Safety
        ///
        /// Every `beginInsertRows` call here is matched by exactly one
        /// `endInsertRows` before the invokable returns.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut DefinitionsModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        /// # Safety
        ///
        /// Only called after a matching `begin_insert_rows`.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut DefinitionsModel>);

        /// # Safety
        ///
        /// Every `beginRemoveRows` call here is matched by exactly one
        /// `endRemoveRows` before the invokable returns.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut DefinitionsModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        /// # Safety
        ///
        /// Only called after a matching `begin_remove_rows`.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut DefinitionsModel>);

        /// # Safety
        ///
        /// Only called around `load`'s wholesale collection replacement.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut DefinitionsModel>);
        /// # Safety
        ///
        /// Only called after a matching `begin_reset_model`.
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut DefinitionsModel>);
    }

    unsafe extern "RustQt" {
        /// Inherited `dataChanged` signal — emitted after a successful
        /// `edit` (which changes no row count, so no `begin*`/`end*` pair
        /// applies).
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut DefinitionsModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );

        /// Inherited from the base class — builds the `QModelIndex`
        /// `data_changed` needs for the row `edit` just updated.
        #[inherit]
        fn index(
            self: &DefinitionsModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
    }

    extern "RustQt" {
        /// `QAbstractListModel` override: maps role ints to the
        /// QML-visible role names delegates bind to
        /// (`model.name`, `model.host`, ...).
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &DefinitionsModel) -> QHash_i32_QByteArray;

        /// `QAbstractListModel` override: the row count.
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &DefinitionsModel, parent: &QModelIndex) -> i32;

        /// `QAbstractListModel` override: the value for `index`'s row under
        /// `role`.
        #[qinvokable]
        #[cxx_override]
        fn data(self: &DefinitionsModel, index: &QModelIndex, role: i32) -> QVariant;
    }
}

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::CxxQtType;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QByteArray, QHash, QModelIndex, QString, QVariant};

use pg_schema_core::connection::{
    ConnectionName, DefinitionId, DefinitionsCollection, DefinitionsError, TlsMode,
};
use pg_schema_core::credentials::StoreAvailability;
use pg_schema_core::ports::{DefinitionStore, Secret, SecretStore};

use crate::i18n::error_mapping;
use crate::view_model::{DefinitionFields, DefinitionMutationError, DefinitionsModelState};

// `DefinitionsModel`'s declared `#[base = QAbstractListModel]` only gets
// cxx-qt-gen's auto-generated `Upcast<QAbstractListModel>` — reaching the
// universal `cxx_qt::QObject` root needs one more hop
// (`QAbstractListModel`'s own auto-generated `Upcast<QObject>`, since it is
// itself declared with no explicit base, i.e. implicitly QObject-derived),
// which `impl_transitive_cast!` bridges (`cxx_qt::casting`'s own doc: "A ->
// B -> C exist, `impl_transitive_cast!(A, B, C)` implements A -> C"). The
// composition root (task 20) needs `Upcast<QObject>` to hand a configured
// `DefinitionsModel` instance to `QQmlApplicationEngine::
// set_initial_properties` (`crates/app/src/qobject_variant.rs`).
cxx_qt::impl_transitive_cast!(
    qobject::DefinitionsModel,
    qobject::QAbstractListModel,
    cxx_qt::QObject
);

/// Role ints this model exposes, starting at `Qt::UserRole` (256) per Qt's
/// own convention for custom list-model roles, so they never collide with a
/// view's default roles (`Qt::DisplayRole` and friends).
mod role {
    pub(super) const ID: i32 = 256;
    pub(super) const NAME: i32 = 257;
    pub(super) const HOST: i32 = 258;
    pub(super) const PORT: i32 = 259;
    pub(super) const DATABASE: i32 = 260;
    pub(super) const USER: i32 = 261;
    pub(super) const TLS_MODE: i32 = 262;
}

/// Maps [`TlsMode`] to the plain `i32` this bridge exposes at the QML
/// boundary — `Disable = 0`, `Require = 1`, `VerifyFull = 2`, matching the
/// core enum's own declaration order. QML surfacing of named constants (if
/// any) is a task 18/19 concern; this crate only needs a stable, documented
/// mapping.
fn tls_mode_to_i32(mode: TlsMode) -> i32 {
    match mode {
        TlsMode::Disable => 0,
        TlsMode::Require => 1,
        TlsMode::VerifyFull => 2,
    }
}

/// The inverse of [`tls_mode_to_i32`]; defaults to `TlsMode::VerifyFull`
/// (the safest posture) for any value outside `0..=2` rather than
/// rejecting it — a QML call site passing a bad enum int is a defect this
/// crate cannot itself localize a message for, so it fails safe rather than
/// failing closed.
fn tls_mode_from_i32(value: i32) -> TlsMode {
    match value {
        0 => TlsMode::Disable,
        1 => TlsMode::Require,
        _ => TlsMode::VerifyFull,
    }
}

/// Empty `QString`/no text means "no password supplied" — the spec's
/// password fields are optional on every CRUD operation (save without one,
/// edit without changing it).
fn optional_secret(password: &QString) -> Option<Secret> {
    if password.is_empty() {
        None
    } else {
        Some(Secret::new(password.to_string()))
    }
}

/// `pub(crate)`: `crate::connection_manager`'s `testConnectionWithValues`
/// reuses this exact QString/i32-to-`DefinitionFields` boundary conversion
/// (task 20 cascade review) rather than duplicating it — the same field
/// set, the same boundary types, no reason for two copies.
pub(crate) fn fields_from_boundary(
    name: &QString,
    host: &QString,
    port: i32,
    database: &QString,
    user: &QString,
    tls_mode: i32,
) -> DefinitionFields {
    DefinitionFields {
        name: name.to_string(),
        host: host.to_string(),
        port: port.clamp(0, i32::from(u16::MAX)) as u16,
        database: database.to_string(),
        user: user.to_string(),
        tls_mode: tls_mode_from_i32(tls_mode),
    }
}

/// The catalog key `lastError` carries for a rejected mutation (i18n task
/// 10, `specs/i18n/tasks.md`): routes through the same error mapper
/// (`crate::i18n::error_mapping`) every core-error surface uses, rather
/// than a Rust-rendered `Display` string — `lastError` is a stable message
/// *key*, never already-resolved text; `ConnectionEditorForm.qml`'s
/// `errorLabel` resolves it through `translationBridge.tr(...)`, which is
/// also what makes it re-render correctly on a live language switch. See
/// `docs/reference/translations.md`'s "error-" reserved-namespace rule:
/// every key here is one the mapper's own exhaustive `match` already
/// covers, so no ad hoc `connection-*` key duplicates an `error-*` one.
fn mutation_error_key(error: &DefinitionMutationError) -> &'static str {
    match error {
        DefinitionMutationError::InvalidField(error) => {
            error_mapping::connection_definition_message_key(error)
        }
        DefinitionMutationError::Collection(error) => error_mapping::definitions_message_key(error),
    }
}

/// Whether `fields` would successfully add a new row: full field
/// validation (`DefinitionsModelState::validate_definition` — every one of
/// the five newtype-backed fields, not just the name) plus the
/// name-collision check, entirely read-only and entirely before any
/// row-change call. `add` calls this first and only proceeds to
/// `beginInsertRows` if it returns `Ok` — `QAbstractItemModel` requires
/// that call to bracket a change that will actually happen (module doc's
/// "Sequencing row-change calls" section; cascade review finding 1: an
/// empty host/database/user or an out-of-range port, none of which the
/// original name-only pre-check caught, must never reach `beginInsertRows`
/// on its way to failing). Returns the same [`DefinitionMutationError`]
/// value the real mutation would produce for the same failure — routed
/// through [`mutation_error_key`] the same way, so a rejection here and a
/// (should-never-happen, since this pre-check mirrors the real mutation's
/// only failure modes exactly) rejection from the real mutation read
/// identically in `lastError`.
fn precheck_add(
    state: &DefinitionsModelState,
    fields: &DefinitionFields,
) -> Result<(), DefinitionMutationError> {
    let definition = state
        .validate_definition(fields)
        .map_err(DefinitionMutationError::InvalidField)?;
    if !state.name_is_available(definition.name(), None) {
        return Err(DefinitionMutationError::Collection(
            DefinitionsError::DuplicateName(definition.name().clone()),
        ));
    }
    Ok(())
}

/// Whether `duplicate(source_id, new_name)` would successfully create a new
/// row: `source_id` must still name an entry, and `new_name` must be valid
/// and free — entirely read-only and entirely before any row-change call.
/// `DefinitionsCollection::duplicate` itself checks `source_id`'s existence
/// internally, but only *after* `duplicate`'s own `beginInsertRows` would
/// already have fired without this pre-check (cascade review finding 2: a
/// stale/deleted source id reaching `duplicate` was the gap —
/// `remove_definition`, just below, already guards its own `begin_remove_rows`
/// with the identical `index_of` pre-check; this mirrors it for the insert
/// side).
fn precheck_duplicate(
    state: &DefinitionsModelState,
    source_id: DefinitionId,
    new_name: &str,
) -> Result<(), DefinitionMutationError> {
    if state.index_of(source_id).is_none() {
        return Err(DefinitionMutationError::Collection(
            DefinitionsError::NotFound(source_id),
        ));
    }
    let candidate_name =
        ConnectionName::new(new_name).map_err(DefinitionMutationError::InvalidField)?;
    if !state.name_is_available(&candidate_name, None) {
        return Err(DefinitionMutationError::Collection(
            DefinitionsError::DuplicateName(candidate_name),
        ));
    }
    Ok(())
}

/// The backing Rust struct for [`qobject::DefinitionsModel`]. `state` is
/// `None` until [`qobject::DefinitionsModel::configure`] runs — see the
/// module doc's "Configuring before use".
#[derive(Default)]
pub struct DefinitionsModelRust {
    state: Option<DefinitionsModelState>,
    last_error: QString,
}

impl qobject::DefinitionsModel {
    /// Constructs a new, unconfigured instance on the heap — see the
    /// module doc's "Configuring before use" section: the composition
    /// root (task 20) calls `configure` then `load` on the result
    /// immediately, before it is ever handed to QML. Mirrors
    /// `cxx_qt_lib::QGuiApplication::new`/`QQmlApplicationEngine::new`'s
    /// own inherent-`new`-over-a-bridge-free-function convention.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::definitions_model_new()
    }

    /// Wires this model to the ports and the collection it shares with the
    /// sibling `ConnectionManagerBridge`. Plain Rust method — never exposed
    /// to QML; see the module doc's "Configuring before use".
    pub fn configure(
        self: Pin<&mut Self>,
        secrets: Arc<dyn SecretStore>,
        store: Arc<dyn DefinitionStore>,
        collection: Arc<Mutex<DefinitionsCollection>>,
    ) {
        self.rust_mut().state = Some(DefinitionsModelState::new(secrets, store, collection));
    }

    /// Loads the persisted collection and resets the model — the
    /// composition root calls this once, right after `configure`.
    pub fn load(mut self: Pin<&mut Self>) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        let outcome = self.as_mut().rust_mut().state_mut().load();
        unsafe {
            self.as_mut().end_reset_model();
        }
        if let Err(error) = outcome {
            self.as_mut().set_last_error(QString::from(
                error_mapping::definition_store_message_key(&error),
            ));
        }
    }

    pub fn take_recovery_warning(self: Pin<&mut Self>) -> QString {
        match self.state().take_recovery_warning() {
            Some(reason) => QString::from(&reason),
            None => QString::default(),
        }
    }

    /// Deliberately does **not** call [`Self::state`]: that helper panics
    /// on an unconfigured instance by design, but this invokable must stay
    /// safe to call unconditionally (this module's own doc, on
    /// `has_recovery_warning`, explains why). Reads the `Option` directly
    /// instead — `None` (unconfigured) folds to `false`, exactly like a
    /// configured instance with nothing pending.
    pub fn has_recovery_warning(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(DefinitionsModelState::has_recovery_warning)
    }

    fn state(&self) -> &DefinitionsModelState {
        self.state
            .as_ref()
            .expect("DefinitionsModel::configure must be called before use")
    }

    pub fn add(
        mut self: Pin<&mut Self>,
        name: &QString,
        host: &QString,
        port: i32,
        database: &QString,
        user: &QString,
        password: &QString,
        tls_mode: i32,
    ) -> bool {
        let fields = fields_from_boundary(name, host, port, database, user, tls_mode);
        if let Err(error) = precheck_add(self.as_ref().state(), &fields) {
            self.as_mut()
                .set_last_error(QString::from(mutation_error_key(&error)));
            return false;
        }

        let insert_at = self.as_ref().state().row_count() as i32;
        unsafe {
            self.as_mut()
                .begin_insert_rows(&QModelIndex::default(), insert_at, insert_at);
        }
        let password = optional_secret(password);
        let result = self.as_mut().rust_mut().state_mut().add(fields, password);
        unsafe {
            self.as_mut().end_insert_rows();
        }

        match result {
            Ok(_) => {
                self.as_mut().set_last_error(QString::default());
                true
            }
            Err(error) => {
                self.as_mut()
                    .set_last_error(QString::from(mutation_error_key(&error)));
                false
            }
        }
    }

    /// `id` not found is handled uniformly with every other rejection
    /// below: `DefinitionsModelState::edit` already returns
    /// `DefinitionMutationError::Collection(DefinitionsError::NotFound(id))`
    /// for a stale id (`DefinitionsCollection::edit`'s own `index_of(id)?`
    /// propagates it), so no separate ad hoc pre-check is needed here — the
    /// row index this method needs for `dataChanged` is only computed
    /// *after* a successful edit, when the id is by construction still
    /// present (i18n task 10: this also removes the last ad hoc,
    /// non-catalog "no connection definition exists for id" string this
    /// bridge used to build by hand).
    pub fn edit(
        mut self: Pin<&mut Self>,
        id: i64,
        name: &QString,
        host: &QString,
        port: i32,
        database: &QString,
        user: &QString,
        password: &QString,
        tls_mode: i32,
    ) -> bool {
        let id = DefinitionId::new(id as u64);
        let fields = fields_from_boundary(name, host, port, database, user, tls_mode);
        let password = optional_secret(password);

        let result = self
            .as_mut()
            .rust_mut()
            .state_mut()
            .edit(id, fields, password);
        match result {
            Ok(_) => {
                self.as_mut().set_last_error(QString::default());
                let row_index = self
                    .as_ref()
                    .state()
                    .index_of(id)
                    .expect("a definition just edited must still be found in the collection");
                let model_index = self
                    .as_ref()
                    .index(row_index as i32, 0, &QModelIndex::default());
                let mut roles = cxx_qt_lib::QVector::<i32>::default();
                for role in [
                    role::NAME,
                    role::HOST,
                    role::PORT,
                    role::DATABASE,
                    role::USER,
                    role::TLS_MODE,
                ] {
                    roles.append(role);
                }
                self.as_mut()
                    .data_changed(&model_index, &model_index, &roles);
                true
            }
            Err(error) => {
                self.as_mut()
                    .set_last_error(QString::from(mutation_error_key(&error)));
                false
            }
        }
    }

    pub fn duplicate(mut self: Pin<&mut Self>, id: i64, new_name: &QString) -> bool {
        let id = DefinitionId::new(id as u64);
        let new_name = new_name.to_string();
        if let Err(error) = precheck_duplicate(self.as_ref().state(), id, &new_name) {
            self.as_mut()
                .set_last_error(QString::from(mutation_error_key(&error)));
            return false;
        }

        let insert_at = self.as_ref().state().row_count() as i32;
        unsafe {
            self.as_mut()
                .begin_insert_rows(&QModelIndex::default(), insert_at, insert_at);
        }
        let result = self.as_mut().rust_mut().state_mut().duplicate(id, new_name);
        unsafe {
            self.as_mut().end_insert_rows();
        }

        match result {
            Ok(_) => {
                self.as_mut().set_last_error(QString::default());
                true
            }
            Err(error) => {
                self.as_mut()
                    .set_last_error(QString::from(mutation_error_key(&error)));
                false
            }
        }
    }

    /// `begin_remove_rows` needs the row index *before* `delete` actually
    /// removes the entry (module doc's "Sequencing row-change calls"
    /// section), so — unlike `edit` above — this pre-check cannot be
    /// deferred past the mutation; it still routes its own rejection
    /// through [`mutation_error_key`] via the same [`DefinitionMutationError`]
    /// value the real `delete` call would produce for the identical id
    /// (`DefinitionsCollection::delete`'s own `index_of(id)?`), rather than
    /// an ad hoc string.
    pub fn remove_definition(mut self: Pin<&mut Self>, id: i64) -> bool {
        let id = DefinitionId::new(id as u64);
        let Some(row_index) = self.as_ref().state().index_of(id) else {
            let error = DefinitionMutationError::Collection(DefinitionsError::NotFound(id));
            self.as_mut()
                .set_last_error(QString::from(mutation_error_key(&error)));
            return false;
        };

        let row_index = row_index as i32;
        unsafe {
            self.as_mut()
                .begin_remove_rows(&QModelIndex::default(), row_index, row_index);
        }
        let result = self.as_mut().rust_mut().state_mut().delete(id);
        unsafe {
            self.as_mut().end_remove_rows();
        }

        match result {
            Ok(_) => {
                self.as_mut().set_last_error(QString::default());
                true
            }
            Err(error) => {
                self.as_mut()
                    .set_last_error(QString::from(mutation_error_key(&error)));
                false
            }
        }
    }

    pub fn is_secret_store_persistent(&self) -> bool {
        matches!(
            self.state().store_availability(),
            StoreAvailability::Persistent
        )
    }

    pub fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut roles = QHash::<cxx_qt_lib::QHashPair_i32_QByteArray>::default();
        roles.insert(role::ID, QByteArray::from("id"));
        roles.insert(role::NAME, QByteArray::from("name"));
        roles.insert(role::HOST, QByteArray::from("host"));
        roles.insert(role::PORT, QByteArray::from("port"));
        roles.insert(role::DATABASE, QByteArray::from("database"));
        roles.insert(role::USER, QByteArray::from("user"));
        roles.insert(role::TLS_MODE, QByteArray::from("tlsMode"));
        roles
    }

    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        self.state().row_count() as i32
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = self.state().row(index.row() as usize) else {
            return QVariant::default();
        };
        match role {
            role::ID => QVariant::from(&(row.id.value() as i64)),
            role::NAME => QVariant::from(&QString::from(&row.name)),
            role::HOST => QVariant::from(&QString::from(&row.host)),
            role::PORT => QVariant::from(&i32::from(row.port)),
            role::DATABASE => QVariant::from(&QString::from(&row.database)),
            role::USER => QVariant::from(&QString::from(&row.user)),
            role::TLS_MODE => QVariant::from(&tls_mode_to_i32(row.tls_mode)),
            _ => QVariant::default(),
        }
    }
}

/// Free helper (not `#[qinvokable]`, not on the QObject impl block) so
/// `state_mut` can hand back `&mut DefinitionsModelState` without repeating
/// the "configure must run first" panic message at every call site above.
impl DefinitionsModelRust {
    fn state_mut(&mut self) -> &mut DefinitionsModelState {
        self.state
            .as_mut()
            .expect("DefinitionsModel::configure must be called before use")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use pg_schema_core::connection::{DatabaseName, Host, Port, TlsMode, Username};
    use pg_schema_core::ports::{DefinitionStore, SecretStore};

    use crate::test_support::{FakeDefinitionStore, FakeSecretStore};

    /// A `DefinitionsModelState` over an empty, fresh in-memory collection —
    /// no QObject involved: `precheck_add`/`precheck_duplicate` are plain
    /// functions of `&DefinitionsModelState`, so this is enough to exercise
    /// exactly the read-only pre-checks the bridge invokables call before
    /// `beginInsertRows`, without a running Qt event loop
    /// (docs/standards/TESTING.md).
    fn state_with(collection: DefinitionsCollection) -> DefinitionsModelState {
        let secrets: Arc<dyn SecretStore> = Arc::new(FakeSecretStore::new());
        let store: Arc<dyn DefinitionStore> = Arc::new(FakeDefinitionStore::new());
        DefinitionsModelState::new(secrets, store, Arc::new(Mutex::new(collection)))
    }

    fn valid_fields(name: &str) -> DefinitionFields {
        DefinitionFields {
            name: name.to_string(),
            host: "db.example.com".to_string(),
            port: 5432,
            database: "app".to_string(),
            user: "alice".to_string(),
            tls_mode: TlsMode::VerifyFull,
        }
    }

    fn existing_definition(name: &str) -> pg_schema_core::connection::ConnectionDefinition {
        pg_schema_core::connection::ConnectionDefinition::new(
            ConnectionName::new(name).unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5432).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            TlsMode::VerifyFull,
        )
    }

    mod precheck_add_tests {
        use super::*;

        #[test]
        fn accepts_a_valid_unique_definition() {
            let state = state_with(DefinitionsCollection::new());

            assert!(precheck_add(&state, &valid_fields("prod")).is_ok());
        }

        #[test]
        fn rejects_an_empty_host_without_ever_calling_the_mutation() {
            let state = state_with(DefinitionsCollection::new());
            let mut invalid = valid_fields("prod");
            invalid.host = String::new();

            let result = precheck_add(&state, &invalid);

            assert_eq!(
                mutation_error_key(&result.unwrap_err()),
                "error-empty-host",
                "i18n task 10: the pre-check must route through the same catalog key the real \
                 mutation would, not an ad hoc string"
            );
            assert_eq!(
                state.row_count(),
                0,
                "a rejected pre-check must never touch the collection — this is what keeps \
                 `add`'s beginInsertRows/endInsertRows call safe to skip on this path"
            );
        }

        #[test]
        fn rejects_port_zero() {
            let state = state_with(DefinitionsCollection::new());
            let mut invalid = valid_fields("prod");
            invalid.port = 0;

            assert!(precheck_add(&state, &invalid).is_err());
            assert_eq!(state.row_count(), 0);
        }

        #[test]
        fn rejects_an_empty_database() {
            let state = state_with(DefinitionsCollection::new());
            let mut invalid = valid_fields("prod");
            invalid.database = String::new();

            assert!(precheck_add(&state, &invalid).is_err());
            assert_eq!(state.row_count(), 0);
        }

        #[test]
        fn rejects_an_empty_user() {
            let state = state_with(DefinitionsCollection::new());
            let mut invalid = valid_fields("prod");
            invalid.user = String::new();

            assert!(precheck_add(&state, &invalid).is_err());
            assert_eq!(state.row_count(), 0);
        }

        #[test]
        fn rejects_a_duplicate_name() {
            let mut collection = DefinitionsCollection::new();
            collection.add(existing_definition("prod")).unwrap();
            let state = state_with(collection);

            let result = precheck_add(&state, &valid_fields("prod"));

            assert_eq!(
                mutation_error_key(&result.unwrap_err()),
                "error-duplicate-name",
                "i18n task 10: routed through the error mapper's own DuplicateName key, not a \
                 hand-built \"already exists\" string"
            );
            assert_eq!(state.row_count(), 1, "no second row must appear");
        }
    }

    mod precheck_duplicate_tests {
        use super::*;

        #[test]
        fn rejects_a_stale_source_id_without_ever_calling_the_mutation() {
            let state = state_with(DefinitionsCollection::new());
            let stale_id = DefinitionId::new(999);

            let result = precheck_duplicate(&state, stale_id, "copy");

            assert_eq!(
                mutation_error_key(&result.unwrap_err()),
                "error-definition-not-found",
                "i18n task 10: routed through the error mapper's own NotFound key, not an ad \
                 hoc \"no connection definition exists for id\" string"
            );
            assert_eq!(
                state.row_count(),
                0,
                "a rejected pre-check must never touch the collection — this is what keeps \
                 `duplicate`'s beginInsertRows/endInsertRows call safe to skip on this path"
            );
        }

        #[test]
        fn accepts_an_existing_source_id_and_a_free_name() {
            let mut collection = DefinitionsCollection::new();
            let id = collection.add(existing_definition("prod")).unwrap();
            let state = state_with(collection);

            assert!(precheck_duplicate(&state, id, "prod-copy").is_ok());
        }

        #[test]
        fn rejects_a_name_already_in_use() {
            let mut collection = DefinitionsCollection::new();
            let id = collection.add(existing_definition("prod")).unwrap();
            collection.add(existing_definition("staging")).unwrap();
            let state = state_with(collection);

            let result = precheck_duplicate(&state, id, "staging");

            assert_eq!(
                mutation_error_key(&result.unwrap_err()),
                "error-duplicate-name"
            );
            assert_eq!(state.row_count(), 2, "no third row must appear");
        }

        #[test]
        fn rejects_an_invalid_new_name() {
            let mut collection = DefinitionsCollection::new();
            let id = collection.add(existing_definition("prod")).unwrap();
            let state = state_with(collection);

            let result = precheck_duplicate(&state, id, "");

            assert_eq!(mutation_error_key(&result.unwrap_err()), "error-empty-name");
            assert_eq!(state.row_count(), 1);
        }
    }

    mod mutation_error_key_tests {
        use super::*;

        #[test]
        fn an_invalid_field_error_routes_through_the_connection_definition_mapper() {
            let error = DefinitionMutationError::InvalidField(
                pg_schema_core::connection::ConnectionDefinitionError::EmptyDatabase,
            );

            assert_eq!(mutation_error_key(&error), "error-empty-database");
        }

        #[test]
        fn a_collection_error_routes_through_the_definitions_mapper() {
            let error = DefinitionMutationError::Collection(DefinitionsError::DuplicateId(
                DefinitionId::new(7),
            ));

            assert_eq!(mutation_error_key(&error), "error-duplicate-id");
        }
    }
}
