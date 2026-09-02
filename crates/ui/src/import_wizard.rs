//! The `cxx-qt` bridge for the import wizard controller
//! (`specs/reverse-engineering/tasks.md` task 21): schema discovery and
//! import orchestration over `pg_schema_core::reverse_engineering`'s
//! `Introspector`/`ImportOrchestrator` ports, plus their cancellation. See
//! `crate::import_wizard_state` (this file's own logic layer) for the full
//! design rationale — this file only converts boundary types and marshals
//! results onto the Qt thread, exactly like
//! `crate::connection_manager::qobject::ConnectionManagerBridge`'s own
//! module doc describes for its own operations. Read that file's "Thread
//! marshaling" section first; it applies here unchanged:
//! `discoverSchemas`/`startImport` are fire-and-forget, so every completion
//! closure below is built around a `CxxQtThread` obtained *before* the
//! fire-and-forget call is made, and does nothing off the Qt thread but
//! `qt_thread.queue(...)` — no property mutation, no signal emission
//! happens directly on whatever thread a closure itself runs on.
//! `startImport`'s `on_progress`/`on_warning` additionally follow the exact
//! same discipline for every one of their (potentially many) calls, not
//! just the final one.
//!
//! ## The genuine gap this task (22) closes: retaining a successful
//! import's real model
//!
//! Before task 22, `start_import`'s `on_complete` closure extracted only
//! three summary counts (`schema_count`/`external_reference_notice_count`/
//! `warning_count`) from the assembled
//! `pg_schema_core::reverse_engineering::ImportOutcome` and let `outcome`
//! itself — including its real `Vec<pg_schema_core::model::SchemaModel>` —
//! drop, with nothing anywhere retaining an imported model past the
//! wizard's own result screen. `configure` now additionally takes a
//! `CxxQtThread<crate::workspace_model::qobject::WorkspaceModel>` (obtained
//! once, at composition-root construction time, from that sibling bridge's
//! own `qt_thread()`), stored on [`ImportWizardBridgeRust`] as
//! `workspace_model_thread`. On a successful outcome only, `on_complete`
//! `queue(...)`s a call into that bridge's own
//! [`crate::workspace_model::qobject::WorkspaceModel::set_model`] with the
//! outcome's real `schemas` — see that method's own module doc for why this
//! is the ordinary, safe `cxx-qt` mechanism for one `#[qobject]`'s own code
//! to reach a different `#[qobject]` instance, and
//! `crate::workspace_model_state`'s own module doc for the tabs/tree
//! data-shape this hand-off ultimately feeds. A failed or cancelled import
//! never calls `set_model` — spec.md's "any pre-existing model is left
//! untouched" — so the workspace's retained model only ever changes on a
//! genuine success.
//!
//! ## Session lookup: "no live session" is a synchronous rejection, not an
//! async result
//!
//! [`crate::import_wizard_state::SessionLookupError::NoLiveSession`] is
//! discovered synchronously, on the Qt thread, inside the invokable itself
//! (before any fire-and-forget call is even made) — so, unlike a real
//! `IntrospectionFailure`, it is reported by calling
//! `schemaDiscoveryFailed`/`importFailed` directly, with no
//! `qt_thread.queue(...)` needed (mirrors
//! `ConnectionManagerBridge::connect_session`'s own synchronous
//! `ConnectRequestError::NotFound` rejection). It reuses
//! `pg_schema_core::session::SessionRegistryError::NotConnected`'s own
//! catalog key (`error-session-not-connected`) through
//! `crate::i18n::error_mapping::session_registry_message_key` — the same
//! "reuse the existing key rather than mint a parallel one" call
//! `ConnectionManagerBridge::connect_session`'s own doc already makes for
//! `DefinitionsError::NotFound`.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/core/qlist/qlist_QString.h");
        type QList_QString = cxx_qt_lib::QList<QString>;
    }

    extern "RustQt" {
        /// The import wizard controller: schema discovery and import
        /// orchestration, plus their cancellation. See the module doc for
        /// the full contract.
        #[qobject]
        #[qml_element]
        #[qproperty(bool, import_in_progress, cxx_name = "importInProgress")]
        type ImportWizardBridge = super::ImportWizardBridgeRust;

        /// Lists every non-system schema visible through the live session
        /// registered for `connection_id` (spec: "list all non-system
        /// schemas ... all pre-selected"). The outcome arrives later via
        /// `schemasDiscovered`, `schemasBlocked` (spec's zero-visible-
        /// schemas exception), or `schemaDiscoveryFailed` — never as this
        /// call's return value. Returns `false` immediately, emitting
        /// `schemaDiscoveryFailed` with no fire-and-forget call ever made,
        /// if `connection_id` has no live session registered right now
        /// (module doc's "Session lookup" section).
        #[cxx_name = "discoverSchemas"]
        #[qinvokable]
        fn discover_schemas(self: Pin<&mut ImportWizardBridge>, connection_id: i64) -> bool;

        /// Cancels the most recently started `discoverSchemas`, if it has
        /// not already completed — best-effort, per
        /// `pg_schema_core::ports::db_gateway`'s cancellation contract (the
        /// result signal may still fire, unless suppressed by this
        /// bridge's own per-attempt token —
        /// `crate::import_wizard_state`'s own doc).
        #[cxx_name = "cancelDiscoverSchemas"]
        #[qinvokable]
        fn cancel_discover_schemas(self: Pin<&mut ImportWizardBridge>);

        /// Runs the import for `schemas` (each a schema name from a prior
        /// `schemasDiscovered` signal) over the live session registered for
        /// `connection_id`. Progress streams via `importPhaseStarted`/
        /// `importPhaseCompleted`; the final outcome arrives via
        /// `importSucceeded` or `importFailed`, never as this call's return
        /// value. Returns `false` immediately — with no fire-and-forget
        /// call ever made — if `connection_id` has no live session
        /// registered right now, or if `schemas` is empty.
        #[cxx_name = "startImport"]
        #[qinvokable]
        fn start_import(
            self: Pin<&mut ImportWizardBridge>,
            connection_id: i64,
            schemas: &QList_QString,
        ) -> bool;

        /// Cancels the most recently started `startImport`, if it has not
        /// already completed (same best-effort contract as
        /// `cancelDiscoverSchemas`).
        #[cxx_name = "cancelImport"]
        #[qinvokable]
        fn cancel_import(self: Pin<&mut ImportWizardBridge>);
    }

    unsafe extern "RustQt" {
        /// `discoverSchemas` succeeded with at least one visible schema.
        #[qsignal]
        #[cxx_name = "schemasDiscovered"]
        fn schemas_discovered(self: Pin<&mut ImportWizardBridge>, schemas: &QList_QString);

        /// `discoverSchemas` succeeded but found zero visible schemas —
        /// spec's "insufficient privileges: clear message, import blocked"
        /// exception.
        #[qsignal]
        #[cxx_name = "schemasBlocked"]
        fn schemas_blocked(self: Pin<&mut ImportWizardBridge>);

        /// `discoverSchemas` failed outright (connection lost, or a
        /// required privilege was revoked — see
        /// `crate::i18n::error_mapping`'s own "What is mapped" section for
        /// why one key covers both), or could not even start because no
        /// live session was registered for the requested connection.
        /// `message_key` is the i18n catalog key to resolve via
        /// `translationBridge.tr(...)`; `detail` stays a log-only
        /// description, never shown verbatim to the user
        /// (docs/standards/logging-errors.md).
        #[qsignal]
        #[cxx_name = "schemaDiscoveryFailed"]
        fn schema_discovery_failed(
            self: Pin<&mut ImportWizardBridge>,
            message_key: &QString,
            detail: &QString,
        );

        /// One extraction phase's catalog query has started;
        /// `phase_key` is `crate::import_wizard_state::extraction_phase_message_key`'s
        /// own output for it, ready to resolve via
        /// `translationBridge.tr(...)`.
        #[qsignal]
        #[cxx_name = "importPhaseStarted"]
        fn import_phase_started(self: Pin<&mut ImportWizardBridge>, phase_key: &QString);

        /// One extraction phase's catalog query returned; `object_count` is
        /// how many objects of that kind were found.
        #[qsignal]
        #[cxx_name = "importPhaseCompleted"]
        fn import_phase_completed(
            self: Pin<&mut ImportWizardBridge>,
            phase_key: &QString,
            object_count: i32,
        );

        /// `startImport` completed successfully: `schema_count` schemas
        /// were assembled, `external_reference_notice_count` references
        /// point outside the imported selection (informational, spec's
        /// Entity extraction exception), and `warning_count` objects were
        /// reported via the port's own `on_warning` callback
        /// (`crate::import_wizard_state`'s own doc: real, wired, and — per
        /// this codebase's own live-verified finding — never actually
        /// nonzero against any `Introspector` this crate ships today).
        #[qsignal]
        #[cxx_name = "importSucceeded"]
        fn import_succeeded(
            self: Pin<&mut ImportWizardBridge>,
            schema_count: i32,
            external_reference_notice_count: i32,
            warning_count: i32,
        );

        /// `startImport` failed outright, or could not even start — same
        /// `message_key`/`detail` shape as `schemaDiscoveryFailed`.
        #[qsignal]
        #[cxx_name = "importFailed"]
        fn import_failed(
            self: Pin<&mut ImportWizardBridge>,
            message_key: &QString,
            detail: &QString,
        );
    }

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` — see the
    // module doc's "Thread marshaling" section.
    impl cxx_qt::Threading for ImportWizardBridge {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new, unconfigured `ImportWizardBridge` on the heap
        /// — see `crate::definitions_model`'s identical
        /// `definitions_model_new` for the full rationale.
        #[cxx_name = "make_unique"]
        fn import_wizard_bridge_new() -> UniquePtr<ImportWizardBridge>;
    }
}

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;

use pg_schema_core::connection::DefinitionId;
use pg_schema_core::model::ObjectName;
use pg_schema_core::ports::CancellationHandle;
use pg_schema_core::reverse_engineering::{ExtractionProgress, ImportOutcome, Introspector};
use pg_schema_core::session::{SessionRegistry, SessionRegistryError};

use crate::i18n::error_mapping::{introspection_failure_message_key, session_registry_message_key};
use crate::import_wizard_state::{
    DiscoverSchemasOutcome, ImportWizardState, SessionLookupError, extraction_phase_message_key,
};
use crate::project_ops::ImportedProjectSink;
use crate::workspace_model::qobject::WorkspaceModel;

/// The backing Rust struct for [`qobject::ImportWizardBridge`]. `state` is
/// `None` until [`qobject::ImportWizardBridge::configure`] runs — mirrors
/// `crate::connection_manager::ConnectionManagerBridgeRust`'s identical
/// pattern. The two handles let `cancelDiscoverSchemas`/`cancelImport`
/// reach the most recently started attempt of each kind. `workspace_model_thread`
/// is `None` under the same "unconfigured" precondition as `state` — module
/// doc's "The genuine gap this task (22) closes" section has the full
/// hand-off rationale. Boxed, unlike every other field here: a bare
/// `CxxQtThread<WorkspaceModel>` field would make this whole struct `!Unpin`
/// (`cxx-qt`'s generated QObject wrapper types are deliberately `!Unpin` by
/// construction — the entire reason every mutation everywhere in this crate
/// goes through `Pin<&mut Self>` in the first place — and that
/// non-`Unpin`-ness propagates through `PhantomData<WorkspaceModel>` inside
/// `CxxQtThread` itself, confirmed live by the compiler's own error when
/// this field was first added unboxed), which would break every other
/// direct field mutation in this file (`rust_mut().state = ...`, `..
/// .discover_handle = ...`, etc. — all of which require
/// `ImportWizardBridgeRust: Unpin` for `Pin<&mut Self>`'s `DerefMut`).
/// `Box<T>` is unconditionally `Unpin` regardless of `T` (the box's own
/// pointer is what actually lives inline; moving a `Box` never moves its
/// pointee), so boxing this one field is the minimal fix.
#[derive(Default)]
pub struct ImportWizardBridgeRust {
    state: Option<ImportWizardState>,
    discover_handle: Option<Box<dyn CancellationHandle>>,
    import_handle: Option<Box<dyn CancellationHandle>>,
    workspace_model_thread: Option<Box<CxxQtThread<WorkspaceModel>>>,
    imported_project_sink: Option<ImportedProjectSink>,
    import_in_progress: bool,
}

/// Builds the "no live session" rejection's `(message_key, detail)` pair —
/// shared by `discover_schemas`/`start_import` (module doc's "Session
/// lookup" section).
fn no_live_session_message(connection_id: DefinitionId) -> (QString, QString) {
    let key = QString::from(session_registry_message_key(
        &SessionRegistryError::NotConnected(connection_id),
    ));
    let detail = QString::from("no live session is currently registered for this connection id");
    (key, detail)
}

impl qobject::ImportWizardBridge {
    /// Constructs a new, unconfigured instance on the heap — see
    /// `crate::definitions_model::qobject::DefinitionsModel::new`'s
    /// identical doc for the full rationale.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::import_wizard_bridge_new()
    }

    /// Wires this controller to `introspector` (schema discovery, and the
    /// `ImportOrchestrator` `crate::import_wizard_state::ImportWizardState::new`
    /// builds around it for `startImport`), `sessions` — the *same*
    /// [`SessionRegistry`] instance
    /// `crate::connection_manager::qobject::ConnectionManagerBridge::session_registry`
    /// exposes, never a second, independent one (that accessor's own doc;
    /// `crate::import_wizard_state`'s own module doc has the full
    /// rationale) — and `workspace_model_thread`, the sibling
    /// `crate::workspace_model::qobject::WorkspaceModel` bridge's own
    /// `CxxQtThread` handle (module doc's "The genuine gap this task (22)
    /// closes" section: `start_import`'s `on_complete` uses this to hand a
    /// successful outcome's real model over). Plain Rust method, never
    /// exposed to QML — see `crate::definitions_model`'s "Configuring
    /// before use" section; the same rationale applies here.
    pub fn configure(
        self: Pin<&mut Self>,
        introspector: Arc<dyn Introspector>,
        sessions: Arc<SessionRegistry>,
        workspace_model_thread: CxxQtThread<WorkspaceModel>,
    ) {
        let mut rust_mut = self.rust_mut();
        rust_mut.state = Some(ImportWizardState::new(introspector, sessions));
        rust_mut.workspace_model_thread = Some(Box::new(workspace_model_thread));
    }

    /// Optional: after a successful import, also hand the assembled
    /// schemas/extensions to the project-save service so the first Save
    /// is save-as rather than `NoWorkingProject`. Safe to skip — the
    /// wizard itself does not require it.
    pub fn configure_imported_project_sink(self: Pin<&mut Self>, sink: ImportedProjectSink) {
        self.rust_mut().imported_project_sink = Some(sink);
    }

    fn state(&self) -> &ImportWizardState {
        self.state
            .as_ref()
            .expect("ImportWizardBridge::configure must be called before use")
    }

    pub fn discover_schemas(mut self: Pin<&mut Self>, connection_id: i64) -> bool {
        let definition_id = DefinitionId::new(connection_id as u64);
        let qt_thread = self.as_mut().qt_thread();

        let outcome = self
            .as_ref()
            .state()
            .discover_schemas(definition_id, move |result| {
                let _ =
                    qt_thread.queue(move |mut bridge: Pin<&mut qobject::ImportWizardBridge>| {
                        bridge.as_mut().rust_mut().discover_handle = None;
                        match result {
                            Ok(DiscoverSchemasOutcome::Discovered(schemas)) => {
                                let list: qobject::QList_QString = schemas
                                    .iter()
                                    .map(|schema| QString::from(schema.as_str()))
                                    .collect();
                                bridge.as_mut().schemas_discovered(&list);
                            }
                            Ok(DiscoverSchemasOutcome::Blocked) => {
                                bridge.as_mut().schemas_blocked();
                            }
                            Err(failure) => {
                                let key =
                                    QString::from(introspection_failure_message_key(&failure));
                                let detail = QString::from(&failure.to_string());
                                bridge.as_mut().schema_discovery_failed(&key, &detail);
                            }
                        }
                    });
            });

        match outcome {
            Ok(handle) => {
                self.as_mut().rust_mut().discover_handle = Some(handle);
                true
            }
            Err(SessionLookupError::NoLiveSession) => {
                let (key, detail) = no_live_session_message(definition_id);
                self.as_mut().schema_discovery_failed(&key, &detail);
                false
            }
        }
    }

    pub fn cancel_discover_schemas(mut self: Pin<&mut Self>) {
        // See `ConnectionManagerBridge::cancel_test_connection`'s identical
        // rationale: the token invalidation is what actually guarantees a
        // late result never overwrites state this cancel just asked for;
        // the handle's `cancel()` is a courtesy to the adapter.
        self.as_ref().state().invalidate_discover_attempt();
        if let Some(handle) = self.as_mut().rust_mut().discover_handle.take() {
            handle.cancel();
        }
    }

    fn publish_import_lock(mut self: Pin<&mut Self>, locked: bool) {
        self.as_mut().set_import_in_progress(locked);
        if let Some(thread) = self.workspace_model_thread.clone() {
            let _ = thread.queue(move |mut workspace: Pin<&mut WorkspaceModel>| {
                workspace.as_mut().set_editing_locked(locked);
            });
        }
    }

    pub fn start_import(
        mut self: Pin<&mut Self>,
        connection_id: i64,
        schemas: &qobject::QList_QString,
    ) -> bool {
        let definition_id = DefinitionId::new(connection_id as u64);
        let schema_names: Vec<ObjectName> = schemas
            .iter()
            .filter_map(|schema| match ObjectName::new(schema.to_string()) {
                Ok(name) => Some(name),
                Err(error) => {
                    tracing::warn!(%error, "startImport: dropping a schema name that failed validation");
                    None
                }
            })
            .collect();
        if schema_names.is_empty() {
            return false;
        }

        // Cloned out now, moved into `on_complete` below — module doc's
        // "The genuine gap this task (22) closes" section: this is what
        // lets a successful outcome's real model reach the sibling
        // `WorkspaceModel` bridge, regardless of how many imports this
        // `ImportWizardBridge` instance ends up running over its lifetime
        // (a `.take()` here would only work for the first one).
        let workspace_model_thread = self.workspace_model_thread.clone();
        let imported_project_sink = self.imported_project_sink.clone();

        let warning_count = Arc::new(AtomicI32::new(0));
        let warning_count_for_warning = Arc::clone(&warning_count);
        let warning_count_for_complete = Arc::clone(&warning_count);

        let qt_thread_progress = self.as_mut().qt_thread();
        let qt_thread_complete = self.as_mut().qt_thread();

        let on_progress = move |progress: ExtractionProgress| {
            let _ = qt_thread_progress.queue(
                move |mut bridge: Pin<&mut qobject::ImportWizardBridge>| match progress {
                    ExtractionProgress::PhaseStarted(phase) => {
                        let key = QString::from(extraction_phase_message_key(phase));
                        bridge.as_mut().import_phase_started(&key);
                    }
                    ExtractionProgress::PhaseCompleted {
                        phase,
                        object_count,
                    } => {
                        let key = QString::from(extraction_phase_message_key(phase));
                        bridge
                            .as_mut()
                            .import_phase_completed(&key, object_count as i32);
                    }
                },
            );
        };

        let on_warning = move |_warning| {
            warning_count_for_warning.fetch_add(1, Ordering::SeqCst);
        };

        let on_complete = move |result: Result<ImportOutcome, _>| {
            let _ = qt_thread_complete.queue(
                move |mut bridge: Pin<&mut qobject::ImportWizardBridge>| {
                    bridge.as_mut().rust_mut().import_handle = None;
                    match result {
                        Ok(outcome) => {
                            let schema_count = outcome.schemas().len() as i32;
                            let notice_count = outcome.external_reference_notices().len() as i32;
                            let warnings = warning_count_for_complete.load(Ordering::SeqCst);
                            // Unlock the workspace only after `set_model` so
                            // editing cannot run against the pre-import
                            // model. The wizard's own in-progress flag
                            // clears here; `set_editing_locked(false)` is
                            // inside the workspace queue below.
                            bridge.as_mut().set_import_in_progress(false);
                            if let Some(sink) = &imported_project_sink {
                                sink(outcome.schemas().to_vec(), outcome.extensions().to_vec());
                            }
                            if let Some(thread) = &workspace_model_thread {
                                let schemas = outcome.schemas().to_vec();
                                let extensions = outcome.extensions().to_vec();
                                let _ =
                                    thread.queue(move |mut workspace: Pin<&mut WorkspaceModel>| {
                                        workspace.as_mut().set_extensions(extensions);
                                        workspace.as_mut().set_model(schemas);
                                        workspace.as_mut().set_editing_locked(false);
                                    });
                            } else {
                                bridge.as_mut().publish_import_lock(false);
                            }
                            bridge
                                .as_mut()
                                .import_succeeded(schema_count, notice_count, warnings);
                        }
                        Err(failure) => {
                            bridge.as_mut().publish_import_lock(false);
                            let key = QString::from(introspection_failure_message_key(&failure));
                            let detail = QString::from(&failure.to_string());
                            bridge.as_mut().import_failed(&key, &detail);
                        }
                    }
                },
            );
        };

        let outcome = self.as_ref().state().start_import(
            definition_id,
            schema_names,
            on_progress,
            on_warning,
            on_complete,
        );

        match outcome {
            Ok(handle) => {
                self.as_mut().rust_mut().import_handle = Some(handle);
                let locked = self.as_ref().state().is_import_in_progress();
                self.as_mut().publish_import_lock(locked);
                true
            }
            Err(SessionLookupError::NoLiveSession) => {
                let (key, detail) = no_live_session_message(definition_id);
                self.as_mut().import_failed(&key, &detail);
                false
            }
        }
    }

    pub fn cancel_import(mut self: Pin<&mut Self>) {
        // See `cancel_discover_schemas`'s identical rationale.
        self.as_ref().state().invalidate_import_attempt();
        if let Some(handle) = self.as_mut().rust_mut().import_handle.take() {
            handle.cancel();
        }
        self.as_mut().publish_import_lock(false);
    }
}
