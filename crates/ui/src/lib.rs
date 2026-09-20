//! UI: `cxx-qt` bridge and Qt Quick/QML presentation (ADR-002/005). Exposes
//! Rust domain types as QML properties and invokables; all logic stays in
//! Rust, QML stays declarative (docs/standards/QT-QML.md).
//!
//! ## Layout
//!
//! - [`view_model`] — pure Rust, no `cxx-qt`/Qt dependency: row mapping, CRUD
//!   validation flow, and connection-operation orchestration. Fully unit
//!   tested (docs/standards/TESTING.md); read this module first.
//! - [`i18n`] — internationalization (ADR-012: key-based Fluent catalogs
//!   resolved in Rust). Pure Rust, no `cxx-qt`/Qt dependency, exactly like
//!   [`view_model`] above — see that module's own doc tree for the
//!   catalog registry (task 2 of `specs/i18n/tasks.md`) and the tasks
//!   still to come on top of it.
//! - `i18n_bridge` / `i18n_system_locale` — the i18n translation-bridge
//!   singleton's `cxx-qt` bridge (task 6 of `specs/i18n/tasks.md`) and its
//!   real `QLocale::system` detection seam. Sit flat here, at this crate's
//!   root, rather than nested inside [`i18n`]: `cxx-qt-build`'s `QmlModule`
//!   requires every `.rs` file it registers to live in one directory (a
//!   documented limitation working around a Qt bug,
//!   <https://bugreports.qt.io/browse/QTBUG-93443>), the same one
//!   `definitions_model`/`connection_manager` already occupy — see
//!   `i18n_bridge`'s own module doc for the full rationale.
//! - `definitions_model` — the `cxx-qt` bridge exposing
//!   `qobject::DefinitionsModel` (a `QAbstractListModel`) with the CRUD
//!   invokables, thinly delegating to [`view_model::DefinitionsModelState`].
//! - `connection_manager` — the `cxx-qt` bridge exposing
//!   `qobject::ConnectionManagerBridge` with the test-connection/connect/
//!   disconnect invokables and their async result signals, thinly delegating
//!   to [`view_model::ConnectionOpsState`].
//! - [`undo_state`] — pure Rust, no `cxx-qt`/Qt dependency: wraps
//!   `pg_schema_core::history::History<WorkspaceState>` and decides when an
//!   undo/redo move needs a stamp-diff change-emission (ADR-011,
//!   `specs/undo-history/tasks.md` task 5). Read this module first, exactly
//!   like [`view_model`] above.
//! - `undo_bridge` — the `cxx-qt` bridge exposing
//!   `qobject::UndoHistoryBridge`: `canUndo`/`canRedo` properties,
//!   `undo`/`redo`/`resetToBaseline` invokables, and the `restored`
//!   stamp-diff signal, thinly delegating to [`undo_state::UndoHistoryState`].
//!   Sits flat here, at this crate's root, for the same `cxx-qt-build`
//!   `QmlModule` single-directory reason as `i18n_bridge`/`i18n_system_locale`
//!   above (see that module's own doc for the full rationale).
//! - `edit_session_bridge` — the `cxx-qt` bridge exposing
//!   `qobject::EditSessionBridge`: loads an entity or a create draft into
//!   QML properties, exposes `confirm` / `confirmDelete` invokables that
//!   call `pg_schema_core::editing::EditOperationService::apply`
//!   synchronously, and surfaces per-field diagnostics. Thinly delegates to
//!   [`edit_session_state::EditSessionState`]. Sits flat here for the
//!   same `cxx-qt-build` `QmlModule` single-directory reason as
//!   `undo_bridge` above.
//! - [`edit_session_state`] — pure Rust, no `cxx-qt`/Qt dependency: the
//!   edit-session load / confirm / per-field diagnostic surface and the
//!   table/column draft + delete-impact analyze/confirm path
//!   (`specs/model-editing/tasks.md` tasks 17 and 18) and the constraint/
//!   index draft path (task 19). Read this module first, exactly like
//!   [`undo_state`] above.
//! - `qml/` — the `PgSchema.ConnectionManagement` QML module's `.qml` sources
//!   (registered in `build.rs`'s `QmlModule`, compiled into the binary via
//!   the Qt Resource System, never loaded loose from disk per
//!   docs/standards/QT-QML.md): `ConnectionManager.qml` (the connection-
//!   manager surface, task 18 of `specs/connection-management/tasks.md`),
//!   `ConnectionList.qml` and `ConnectionEditorForm.qml` (its two halves),
//!   and `DuplicateConnectionDialog.qml` (the "Duplicate" action's name
//!   prompt), plus the model-editing shared field components
//!   (`IdentifierField.qml`, `TypePicker.qml`, `ColumnPicker.qml`,
//!   `SqlBodyEditor.qml`; `specs/model-editing/tasks.md` task 17) and the
//!   table/column editors plus delete-impact dialog (`TableEditor.qml`,
//!   `ColumnEditor.qml`, `DeleteImpactDialog.qml`; task 18) and the
//!   constraint/index editors (`ConstraintEditor.qml`, `IndexEditor.qml`,
//!   `IndexElementEditor.qml`; task 19) and the view, materialized-view,
//!   function, procedure, and trigger editors (`ViewEditor.qml`,
//!   `ViewColumnEditor.qml`, `MaterializedViewEditor.qml`,
//!   `MatViewIndexEditor.qml`, `FunctionEditor.qml`, `ProcedureEditor.qml`,
//!   `ArgumentEditor.qml`, `TriggerEditor.qml`; task 20) and the schema,
//!   sequence, enum, domain, composite, extension, partition, and
//!   RLS-policy editors (`SchemaEditor.qml`, `SequenceEditor.qml`,
//!   `EnumEditor.qml`, `DomainEditor.qml`, `DomainCheckEditor.qml`,
//!   `CompositeEditor.qml`, `CompositeAttributeEditor.qml`,
//!   `ExtensionEditor.qml`, `PartitionEditor.qml`, `RlsPolicyEditor.qml`;
//!   task 21) and the workspace host that mounts them from entity-tree
//!   and diagram context menus (`EntityEditorHost.qml`; task 22).
//!   Declarative only, per-field validation feedback presentational
//!   only (`ConnectionEditorForm.qml`'s own module doc states the boundary);
//!   `DefinitionsModel` remains the sole source of truth for every CRUD
//!   decision. Task 19 adds the test-connection/connect/disconnect surface
//!   over `ConnectionManagerBridge` to this same module.
//! - `qml_smoke_probe` / `qml_test_qobject_variant` — test-only
//!   `#[qml_element]` probe and its `QObject`-to-`QVariant` FFI helper
//!   (task 11 of `specs/i18n/tasks.md`'s QML smoke-test harness,
//!   `crates/ui/tests/i18n_qml_smoke.rs`); flat here for the same
//!   `cxx-qt-build`/`QmlModule` single-directory reason as `i18n_bridge`/
//!   `i18n_system_locale` above, never referenced by production QML. Gated
//!   behind the `test-support` Cargo feature (cascade finding F1,
//!   `Cargo.toml`'s own `[features]` doc has the full rationale) — absent
//!   from both this crate's own default build and from `crates/app`'s
//!   normal, feature-less dependency on it. `qml_test_qobject_variant` also
//!   carries task 6's (`specs/undo-history/tasks.md`) real key-injection
//!   helpers (`show_window_for_key_injection`/`send_undo_shortcut`/
//!   `send_redo_shortcut`, built on the public `QTest::keyClick`, linked
//!   only for this same `test-support` build) backing
//!   `crates/ui/tests/undo_redo_shortcuts_qml.rs` — see that file's own
//!   module doc for the full rationale.
//! - [`workspace_model_state`] — pure Rust, no `cxx-qt`/Qt dependency: the
//!   retained "current workspace model" (`specs/reverse-engineering/tasks.md`
//!   task 22) and its flattened entity-tree row shape. Read this module
//!   first, exactly like [`view_model`]/[`undo_state`] above.
//! - `workspace_model` — the `cxx-qt` bridge exposing
//!   `qobject::WorkspaceModel` (a `QAbstractListModel`): the schema tabs'
//!   `schemaNames`/`hasModel` qproperties and the flattened entity tree's
//!   row data, thinly delegating to
//!   [`workspace_model_state::WorkspaceModelState`]. `crate::import_wizard`'s
//!   own `on_complete` hand-off is this bridge's one real writer — see its
//!   module doc's "The hand-off" section.
//! - [`diagram_canvas_state`] — pure Rust, no `cxx-qt`/Qt dependency: the
//!   diagram canvas's row shapes (`specs/diagram-layout/tasks.md` task 19)
//!   and the off-thread compute path
//!   (`crate::layout_jobs::LayoutJobRunner`'s own first real consumer,
//!   `crates/app/src/layout_jobs.rs`). Read this module first, exactly
//!   like [`view_model`]/[`undo_state`]/[`workspace_model_state`] above.
//! - `diagram_table_model` / `diagram_connector_model` — the `cxx-qt`
//!   bridges exposing `qobject::DiagramTableModel`/`qobject::DiagramConnectorModel`
//!   (two `QAbstractListModel`s), thinly delegating to
//!   [`diagram_canvas_state::TableNodeModelState`]/
//!   [`diagram_canvas_state::ConnectorModelState`].
//!   `crates/ui/qml/DiagramCanvas.qml` renders both — table boxes via a
//!   plain `Repeater`, connectors as Qt Quick `Shape`s per
//!   docs/standards/QT-QML.md's own mandate.
//! - `diagram_layout_controller` — the `cxx-qt` bridge exposing
//!   `qobject::DiagramLayoutController`: given a `LayoutGraph`, wires
//!   [`diagram_canvas_state::submit_layout_job`] into the two models above
//!   via `CxxQtThread::queue(...)`. See its own module doc for the full
//!   hand-off and the crate-boundary reasoning behind
//!   [`diagram_canvas_state::LayoutJobSubmitter`].
//! - [`project_ops`] / `project_bridge` — crate-boundary save/load + recents
//!   ports and the `cxx-qt` `ProjectBridge` (`specs/project-save-load/
//!   tasks.md` task 14). `crates/app` wraps its `ProjectService` /
//!   `RecentProjects` into those ports; this crate never names `app`.
//!
//! ## Threading (ADR-006, docs/standards/CXX-QT.md)
//!
//! Every `#[qinvokable]` on both bridge QObjects runs on the Qt thread —
//! `cxx-qt`'s own rule ("A QObject is touched only from the Qt thread. No
//! exceptions."). `DbGateway` operations are fire-and-forget: the
//! completion callback may run on whichever background/runtime thread the
//! real `adapter-pg` gateway (task 20) drives its work on, so both bridge
//! files marshal it back onto the Qt thread with `self.qt_thread()` /
//! `CxxQtThread::queue(...)` (the `Threading` trait) before touching any
//! `QObject` property or signal — the only channel from a worker thread into
//! the UI CXX-QT.md sanctions. `SecretStore`/`DefinitionStore` operations,
//! by contrast, are plain, synchronous, blocking calls
//! (`CredentialLifecycle`/`DefinitionsModelState`'s own doc), invoked
//! directly inside a CRUD invokable's call stack — never spawned onto a
//! background thread, never queued. This is exactly what
//! `adapter-secrets::Oo7SecretStore`'s rustdoc requires of *any* caller: its
//! "never call from inside a tokio runtime" precondition holds here because
//! the Qt thread this crate's invokables run on is a plain OS thread that
//! this crate never wraps in — or calls out from — a `tokio::runtime::Runtime`.
//! Nothing in `crates/ui` links `tokio` at all (see `Cargo.toml`); the only
//! tokio runtimes in the process are the ones `adapter-pg` and
//! `adapter-secrets` each own privately (ADR-006's "two event loops must
//! never entangle" rule, generalized to the third, independent runtime
//! `adapter-secrets` owns) — this crate's bridge invokables call into
//! `SecretStore`/`DefinitionStore` from the Qt thread, which is never inside
//! either of those runtimes' contexts.

pub mod confirmed_workspace;
pub mod connection_manager;
pub mod definitions_model;
pub mod diagram_canvas_state;
pub mod diagram_connector_model;
pub mod diagram_layout_controller;
pub mod diagram_table_model;
pub mod edit_session_bridge;
pub mod edit_session_state;
pub mod i18n;
pub mod i18n_bridge;
pub mod i18n_system_locale;
pub mod import_wizard;
pub mod import_wizard_state;
pub mod project_bridge;
pub mod project_ops;
#[cfg(feature = "test-support")]
pub mod qml_smoke_probe;
#[cfg(feature = "test-support")]
pub mod qml_test_qobject_variant;
pub mod qobject_variant;
#[cfg(test)]
mod test_support;
pub mod undo_bridge;
pub mod undo_state;
pub mod view_model;
pub mod workspace_model;
pub mod workspace_model_state;
