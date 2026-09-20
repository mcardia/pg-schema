//! The `cxx-qt` bridge for the schema tabs + entity tree
//! (`specs/reverse-engineering/tasks.md` task 22): the workspace's retained
//! "current model" — spec.md's Model handoff FR, "presented as one tab per
//! schema with the single entity tree on the left" — and its own
//! `QAbstractListModel`-shaped flattened tree rows. See
//! `crate::workspace_model_state` (this file's own logic layer) for the
//! full data-shape rationale (why a flattened list, not a genuine
//! `QAbstractItemModel` tree) and the retained-model rationale; this file
//! only converts boundary types and sequences the `QAbstractItemModel`
//! row-change calls around each structural change, mirroring
//! `crate::definitions_model`'s own thin-bridge-over-a-pure-state-layer
//! shape and its "Sequencing row-change calls" doc almost exactly — the one
//! difference is every structural change here (`set_model`/`toggle_schema`)
//! is a wholesale content replacement, never a stable insert/remove at a
//! known position, so this bridge always uses `beginResetModel`/
//! `endResetModel` (matching `DefinitionsModel::load`'s own "wholesale
//! collection replacement" case) rather than `begin/endInsertRows`.
//!
//! ## No `configure()` step for the tree/tab surface itself
//!
//! Unlike every other bridge in this crate (`DefinitionsModel`,
//! `ConnectionManagerBridge`, `ImportWizardBridge`), the schema tabs +
//! entity tree half of this bridge needs no adapter/port injected at all —
//! `WorkspaceModelState` starts with no model and no dependency on any
//! driven adapter, exactly the same shape `crate::undo_bridge::UndoHistoryBridge`'s
//! own "No `configure()` step" section already documents for the identical
//! reason. `WorkspaceModelRust` derives `Default` and is immediately safe
//! to use the moment `new()` returns — no `state()`-style `.expect(...)`
//! panic guard exists anywhere in this file, because there is no
//! unconfigured state to guard against. [`qobject::WorkspaceModel::configure_diagram_layout`]
//! (module doc's own "Task 24" section, below) is the one, later-added
//! exception: an *optional* configure step for the diagram half only —
//! never calling it does not panic or otherwise break the tree/tab surface
//! this section describes, it simply means no schema ever gets a real
//! diagram tab built for it (that method's own doc has the full "harmless
//! degraded mode" contract).
//!
//! ## The hand-off: how a successful import's real model reaches this
//! bridge
//!
//! [`qobject::WorkspaceModel::set_model`] is a plain Rust method, never a
//! `#[qinvokable]` — QML never calls it directly, mirroring
//! `crate::undo_bridge::UndoHistoryBridge::commit`'s identical shape and
//! its own doc's "must run on the Qt thread" rule. `crate::import_wizard`'s
//! own `ImportWizardBridge::start_import` is the one real caller: its
//! `on_complete` closure already runs on the Qt thread (marshaled there via
//! its own `qt_thread.queue(...)`, `crate::import_wizard`'s own module doc),
//! and — only on a successful outcome — reaches this bridge's *own*
//! `CxxQtThread<WorkspaceModel>` handle (obtained once, at composition-root
//! construction time, and stored on `ImportWizardBridgeRust`) to `queue(...)`
//! a call into `set_model`. This is the ordinary `cxx-qt` mechanism for one
//! `#[qobject]`'s own code to reach a *different* `#[qobject]` instance
//! safely — no new "workspace registration" mechanism was invented for it,
//! matching this crate's own established KISS bias
//! (`crates/ui/qml/main.qml`'s own module doc makes the identical call for
//! menu composition). Every prior successful import's model is fully
//! replaced by [`crate::workspace_model_state::WorkspaceModelState::set_model`]
//! — see that method's own doc for why a re-import's identity-preserving
//! merge (already implemented at the domain layer,
//! `pg_schema_core::reverse_engineering::merge`) is not wired in here.
//!
//! ## Task 24: one real `DiagramLayoutController` triple per schema, built
//! ## eagerly, right here
//!
//! `specs/diagram-layout/tasks.md` task 24 closes the last real gap named
//! by both `crates/app/tests/diagram_layout_end_to_end_smoke_integration.rs`'s
//! own module doc ("no such converter exists anywhere in this codebase...
//! `WorkspaceModelRust` never exposes the `Vec<SchemaModel>` its own
//! `set_model` receives back out through any plain Rust accessor") and
//! `qml/DiagramCanvas.qml`'s own module doc ("mount this behind
//! `SchemaWorkspace.qml`'s per-tab lazy content area"): `set_model` now
//! additionally builds one real, `configure`d, `load_graph`-loaded
//! `DiagramLayoutController`/`DiagramTableModel`/`DiagramConnectorModel`
//! triple per retained schema (`DiagramTabResources`, below), from that
//! same schema's own `pg_schema_core::layout::LayoutGraph::from_schema_model`
//! conversion — and does so **eagerly, for every schema, whether or not the
//! user ever visits that schema's own tab** — not lazily, on first tab
//! visit. This is a deliberate design choice, not an oversight, for two
//! reasons investigated directly against this codebase's own real
//! constraints (`specs/diagram-layout/tasks.md` task 24's own brief:
//! "choose and justify your design directly from the real code's own
//! constraints, don't assume"):
//!
//! - **Undo history must survive a tab switch.** `crate::diagram_layout_controller`'s
//!   own `LayoutHistory`/`layout_snapshot` fields are genuinely per-instance,
//!   in-memory Rust state (that file's own "in-memory-only persistence
//!   scope" section) — destroying and recreating a schema's own controller
//!   every time its tab is revisited would silently discard that schema's
//!   own undo stack, a real regression against spec.md's own undo-integration
//!   acceptance criterion for whichever schema tab is not currently focused.
//!   Constructing every schema's own controller once, here, and retaining it
//!   (in this struct's own `diagram_tabs` field) for as long as this
//!   `WorkspaceModel` instance lives (the whole session, until the next
//!   import replaces it wholesale) sidesteps the problem entirely: a tab's
//!   own QML `DiagramCanvas.qml` surface may still mount lazily
//!   (`qml/SchemaWorkspace.qml`'s own per-tab `Loader`), but the real
//!   controller behind it — and its own `LayoutHistory` — is never destroyed
//!   by that Loader's own activity.
//! - **A pending corrupt-layout-data recovery warning must not depend on
//!   whether the user ever opens that tab.** spec.md's own persistence
//!   exception is unconditional: "Missing or corrupt layout data: automatic
//!   layout with a warning — never a crash" — not "a warning, if the user
//!   happens to open that schema's own tab." A `LayoutStore::load` failure
//!   surfaces at `configure_layout_store` time (`crate::diagram_layout_controller`'s
//!   own doc); if the controller triple itself were only ever constructed
//!   lazily, on first tab visit, a schema the user never opens would never
//!   even *attempt* that load, let alone surface its warning — the identical
//!   "might never actually mount" race `ConnectionManager.qml`'s own
//!   `main.qml` fix (commit `99b6b99`) already solved once for the
//!   connection-management surface, but with no way to detect it at all
//!   this time, since nothing would have run yet to detect. Building every
//!   schema's own controller here, unconditionally, the moment a real
//!   import lands, is what makes `qml/SchemaWorkspace.qml`'s own
//!   peek-then-mount fix (that file's own module doc) possible at all:
//!   `diagramLayoutControllerHasRecoveryWarning` below has something real to
//!   peek at for every schema, regardless of which tab, if any, the user has
//!   actually visited. (No real `LayoutStore` adapter exists in this
//!   codebase yet — `specs/project-save-load/` is 0/14 — so
//!   `configure_layout_store` is not wired into this file's own production
//!   `rebuild_diagram_tabs` today; this section documents the design this
//!   task deliberately keeps ready for when it is.)
//!
//! Only the diagram's own rendering surface — `qml/DiagramCanvas.qml`,
//! genuinely expensive to keep instantiated for a schema nobody is looking
//! at (a `Repeater` of `Rectangle`/`Shape` items per table/connector) — stays
//! lazy, behind `qml/SchemaWorkspace.qml`'s own per-tab `Loader`; the engine
//! computation and its own retained state do not.
//!
//! `diagramLayoutControllerFor`/`diagramTableModelFor`/`diagramConnectorModelFor`
//! are how `qml/SchemaWorkspace.qml`'s own per-tab `Loader` reaches a given
//! schema's own already-built triple *after* the engine has already loaded
//! — `QQmlApplicationEngine::set_initial_properties` (`crates/app/src/
//! bootstrap.rs`'s own mechanism) only ever satisfies the *root* document's
//! own required properties, once, before `load()`; it has no equivalent for
//! a value QML discovers dynamically, later, at a schema count only known
//! after a real import. Each invokable wraps the real object in a `QVariant`
//! via `crate::qobject_variant::qobject_to_qvariant_cpp_owned` — **not**
//! the plain `qobject_to_qvariant` `crates/app/src/bootstrap.rs` uses for
//! the five QObjects it hands `main.qml` at startup: `qobject_variant.rs`'s
//! own module doc has the full, live-confirmed rationale (a real
//! double-free, root-caused via `gdb`) for why a `Q_INVOKABLE` method's own
//! return value needs an explicit `QQmlEngine::CppOwnership` this file's
//! own controller/model objects — parent-less, Rust-`UniquePtr`-owned —
//! would not otherwise receive.

use std::pin::Pin;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        /// Base class for the schema tabs + entity tree model — reused
        /// directly from `crate::definitions_model`'s own bridge module
        /// (the standard `cxx`/`cxx-qt` "shared type" mechanism, the same
        /// one this crate already uses for `cxx_qt_lib`-owned types like
        /// `QModelIndex` below) rather than re-declared here as a second,
        /// fresh `unsafe extern "C++Qt" { #[qobject] type
        /// QAbstractListModel; }` binding. Confirmed live: an earlier
        /// revision of this file *did* redeclare it fresh — that compiled
        /// this file in isolation, but the whole crate then failed to
        /// link, `mold: error: duplicate symbol:
        /// cxx_qt_ffi_QAbstractListModel_upcastPtr` (and `downcastPtr`)
        /// against `crate::definitions_model`'s own identical declaration:
        /// two independent `#[cxx_qt::bridge]` modules each freshly
        /// declaring `#[qobject] type QAbstractListModel;` for the exact
        /// same C++ class generate identically-named FFI glue symbols in
        /// both modules' own generated C++ translation units. Renaming the
        /// second declaration's own Rust-side identifier (tried next) does
        /// avoid that particular collision, but breaks a different,
        /// unrelated codegen path instead: `#[inherit]`'s own generated
        /// `Base::method(args...)` C++ call (below, for
        /// `begin_reset_model`/`end_reset_model`) emits the *Rust* type
        /// name verbatim as a C++ identifier, not the `#[cxx_name]`-mapped
        /// one, so a renamed local binding fails to compile there instead
        /// ("`QAbstractListModelBase` has not been declared"). Reusing the
        /// *same* Rust type `crate::definitions_model::qobject` already
        /// bridges sidesteps both problems at once: no second FFI
        /// declaration exists to collide, and `#[inherit]`'s codegen sees
        /// the same, correctly-mapped C++ name it already works with
        /// there.
        type QAbstractListModel = crate::definitions_model::qobject::QAbstractListModel;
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

        include!("cxx-qt-lib/core/qlist/qlist_QString.h");
        type QList_QString = cxx_qt_lib::QList<QString>;
    }

    extern "RustQt" {
        /// The schema tabs + flattened entity tree: rows are
        /// `crate::workspace_model_state::TreeRow`s; `hasModel` drives
        /// `qml/main.qml`'s pre-import-empty-state-versus-loaded-workspace
        /// switch; `schemaNames` is the tabs list's own data source
        /// (`qml/SchemaWorkspace.qml`'s `TabBar`). See the module doc for
        /// the full rationale, including why tabs are an auxiliary
        /// qproperty rather than a second `QAbstractListModel` bridge (a
        /// `#[qproperty]` alongside row data is exactly
        /// `crate::definitions_model::DefinitionsModel`'s own established
        /// shape for `lastError`, applied here to a second, small,
        /// bounded-size list instead of a single scalar).
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(bool, has_model, cxx_name = "hasModel")]
        #[qproperty(QList_QString, schema_names, cxx_name = "schemaNames")]
        #[qproperty(bool, editing_locked, cxx_name = "editingLocked")]
        type WorkspaceModel = super::WorkspaceModelRust;

        /// Toggles the expanded/collapsed state of the schema at
        /// `schema_index` (`crate::workspace_model_state`'s own row
        /// numbering) — spec.md's "collapsible per schema". A no-op for an
        /// out-of-range index.
        #[cxx_name = "toggleSchema"]
        #[qinvokable]
        fn toggle_schema(self: Pin<&mut WorkspaceModel>, schema_index: i32);

        /// Task 24: the schema at `schema_index`'s own already-`configure`d,
        /// already-`load_graph`-loaded `DiagramLayoutController`, wrapped as
        /// a `QVariant` — module doc's own "Task 24" section. An invalid
        /// (default) `QVariant` for an out-of-range `schema_index` or a
        /// `WorkspaceModel` never `configureDiagramLayout`d.
        #[cxx_name = "diagramLayoutControllerFor"]
        #[qinvokable]
        fn diagram_layout_controller_for(
            self: Pin<&mut WorkspaceModel>,
            schema_index: i32,
        ) -> QVariant;

        /// Task 24: the same schema's own sibling `DiagramTableModel` —
        /// mirrors [`Self::diagram_layout_controller_for`] exactly.
        #[cxx_name = "diagramTableModelFor"]
        #[qinvokable]
        fn diagram_table_model_for(self: Pin<&mut WorkspaceModel>, schema_index: i32) -> QVariant;

        /// Task 24: the same schema's own sibling `DiagramConnectorModel` —
        /// mirrors [`Self::diagram_layout_controller_for`] exactly.
        #[cxx_name = "diagramConnectorModelFor"]
        #[qinvokable]
        fn diagram_connector_model_for(
            self: Pin<&mut WorkspaceModel>,
            schema_index: i32,
        ) -> QVariant;

        /// Task 24: non-consuming peek at whether the schema at
        /// `schema_index`'s own `DiagramLayoutController` currently has a
        /// pending corrupt-layout-data recovery warning — module doc's own
        /// "Task 24" section, and `qml/SchemaWorkspace.qml`'s own module
        /// doc, explain why this exists at this granularity (one peek per
        /// schema, not one shared boolean): mirrors `crate::diagram_layout_controller::
        /// qobject::DiagramLayoutController::has_recovery_warning`'s own
        /// contract exactly, including returning `false` for an
        /// out-of-range `schema_index` or a controller with no `LayoutStore`
        /// configured.
        #[cxx_name = "diagramLayoutControllerHasRecoveryWarning"]
        #[qinvokable]
        fn diagram_layout_controller_has_recovery_warning(
            self: &WorkspaceModel,
            schema_index: i32,
        ) -> bool;

        /// Task 24: whether a real diagram tab was actually built for the
        /// schema at `schema_index` — `false` for an out-of-range index, or
        /// for *any* index at all on a `WorkspaceModel` never
        /// `configureDiagramLayout`d (module doc's own "Task 24" section:
        /// the harmless degraded mode `configureDiagramLayout`'s own doc
        /// names). `qml/SchemaWorkspace.qml`'s own per-tab `Loader` guards
        /// its own `active` binding on this call, so `DiagramCanvas.qml` is
        /// never instantiated with an invalid `layoutController`/
        /// `tableModel`/`connectorModel` — every existing shell/tree QML
        /// test in this crate mounts `SchemaWorkspace.qml` over a
        /// `WorkspaceModel` that is never wired to a real diagram, and must
        /// keep working exactly as before this task.
        #[cxx_name = "hasDiagramTab"]
        #[qinvokable]
        fn has_diagram_tab(self: &WorkspaceModel, schema_index: i32) -> bool;

        /// Merges every diagram tab's live `layout_snapshot` into the
        /// shared cell [`Self::configure_layout_cell`] installed. A no-op
        /// when that cell was never configured (shell/tree QML tests).
        #[cxx_name = "captureLayoutSnapshot"]
        #[qinvokable]
        fn capture_layout_snapshot(self: Pin<&mut WorkspaceModel>);

        /// Nested table-scoped names (constraint, index, trigger,
        /// rlsPolicy, partition) for context-menu edit/delete.
        #[cxx_name = "nestedEntityNames"]
        #[qinvokable]
        fn nested_entity_names(
            self: &WorkspaceModel,
            schema: &QString,
            table: &QString,
            kind: &QString,
        ) -> QList_QString;

        /// Database-scoped extension names for context-menu edit/delete.
        #[cxx_name = "extensionNames"]
        #[qinvokable]
        fn extension_names(self: &WorkspaceModel) -> QList_QString;
    }

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` — the module
    // doc's "The hand-off" section: `crate::import_wizard`'s own
    // `ImportWizardBridge` reaches this bridge through exactly this trait.
    impl cxx_qt::Threading for WorkspaceModel {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new instance on the heap — see
        /// `crate::definitions_model`'s identical `definitions_model_new`
        /// for the full rationale. Unlike that type, the result is
        /// immediately safe to use with no further `configure` step (module
        /// doc's "No `configure()` step" section).
        #[cxx_name = "make_unique"]
        fn workspace_model_new() -> UniquePtr<WorkspaceModel>;
    }

    unsafe extern "RustQt" {
        /// Inherited from `QAbstractListModel` — every structural change
        /// this bridge makes is a wholesale content replacement (module
        /// doc above), so only the reset pair is ever used here, never
        /// `begin/endInsertRows`/`begin/endRemoveRows`.
        ///
        /// # Safety
        ///
        /// Every `beginResetModel` call here is matched by exactly one
        /// `endResetModel` before the invokable/method returns.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut WorkspaceModel>);
        /// # Safety
        ///
        /// Only called after a matching `begin_reset_model`.
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut WorkspaceModel>);
    }

    extern "RustQt" {
        /// `QAbstractListModel` override: maps role ints to the
        /// QML-visible role names the tree delegate binds to
        /// (`model.rowKind`, `model.displayText`, ...).
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &WorkspaceModel) -> QHash_i32_QByteArray;

        /// `QAbstractListModel` override: the flattened row count.
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &WorkspaceModel, parent: &QModelIndex) -> i32;

        /// `QAbstractListModel` override: the value for `index`'s row under
        /// `role`.
        #[qinvokable]
        #[cxx_override]
        fn data(self: &WorkspaceModel, index: &QModelIndex, role: i32) -> QVariant;
    }
}

use cxx_qt::CxxQtType;
use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QByteArray, QHash, QModelIndex, QString, QVariant};

use std::sync::{Arc, Mutex};

use pg_schema_core::layout::{LayoutGraph, LayoutSnapshot};
use pg_schema_core::model::{EntityId, Extension, SchemaModel};

use crate::diagram_canvas_state::LayoutJobSubmitter;
use crate::diagram_connector_model::qobject::DiagramConnectorModel;
use crate::diagram_layout_controller::qobject::DiagramLayoutController;
use crate::diagram_table_model::qobject::DiagramTableModel;
use crate::qobject_variant;
use crate::workspace_model_state::WorkspaceModelState;

/// Called from [`qobject::WorkspaceModel::set_model`] so the edit-session
/// bridge can bind the same schemas the workspace just retained — a
/// callback rather than a direct `EditSessionBridge` dependency, to keep
/// this module from forming a crate-internal cycle with
/// `crate::edit_session_bridge` (that file holds a `CxxQtThread` back
/// here for the FR-003 placement handoff).
pub type EditSessionBinder = Arc<dyn Fn(Vec<SchemaModel>, Vec<Extension>) + Send + Sync>;

// `WorkspaceModel`'s declared `#[base = QAbstractListModel]` only gets
// cxx-qt-gen's auto-generated `Upcast<QAbstractListModel>` — reaching the
// universal `cxx_qt::QObject` root needs one more hop, exactly
// `crate::definitions_model`'s own identical comment on
// `impl_transitive_cast!` explains in full. `crates/app`'s composition root
// needs `Upcast<QObject>` to hand a configured `WorkspaceModel` instance to
// `QQmlApplicationEngine::set_initial_properties`.
cxx_qt::impl_transitive_cast!(
    qobject::WorkspaceModel,
    qobject::QAbstractListModel,
    cxx_qt::QObject
);

/// Role ints this model exposes, starting at `Qt::UserRole` (256) — mirrors
/// `crate::definitions_model`'s own `role` module and its identical
/// rationale.
mod role {
    pub(super) const ROW_KIND: i32 = 256;
    pub(super) const DEPTH: i32 = 257;
    pub(super) const DISPLAY_TEXT: i32 = 258;
    pub(super) const GROUP_KEY: i32 = 259;
    pub(super) const ENTITY_COUNT: i32 = 260;
    pub(super) const EXPANDED: i32 = 261;
    pub(super) const SCHEMA_INDEX: i32 = 262;
    pub(super) const ENTITY_KIND: i32 = 263;
}

/// One schema tab's own real diagram resources — module doc's own "Task 24"
/// section. Constructed, `configure`d, and `load_graph`-loaded once, eagerly,
/// by [`qobject::WorkspaceModel::rebuild_diagram_tabs`], for every schema a
/// fresh import produces; never re-created on a tab switch, only ever on the
/// next `set_model` (a fresh or re-import) — see
/// [`WorkspaceModelRust::diagram_tabs_graveyard`]'s own doc for why a
/// superseded generation is *retired*, not dropped, unlike the flattened
/// tree rows' own "wholesale content replacement" policy this file's module
/// doc otherwise establishes.
struct DiagramTabResources {
    schema_id: EntityId,
    controller: cxx::UniquePtr<DiagramLayoutController>,
    table_model: cxx::UniquePtr<DiagramTableModel>,
    connector_model: cxx::UniquePtr<DiagramConnectorModel>,
}

/// The backing Rust struct for [`qobject::WorkspaceModel`]. See the module
/// doc's "No `configure()` step" section for why this is unconditionally
/// `Default`-constructible and immediately usable. `diagram_layout_submit`/
/// `diagram_tabs`/`diagram_tabs_graveyard` back module doc's own "Task 24"
/// section: the first is set once, by [`qobject::WorkspaceModel::configure_diagram_layout`]
/// (`crates/app/src/bootstrap.rs`'s own composition-root call, mirroring
/// `crate::import_wizard::qobject::ImportWizardBridge::configure`'s
/// identical "wire a port in ahead of any real caller" shape); `diagram_tabs`
/// is rebuilt by every [`qobject::WorkspaceModel::set_model`] call, and
/// `diagram_tabs_graveyard` is what makes that rebuild memory-safe.
///
/// ## Why a superseded generation is retired, not dropped —
/// ## `diagram_tabs_graveyard`
///
/// `qml/SchemaWorkspace.qml`'s own per-tab `Loader` hands each `DiagramCanvas.qml`
/// instance a *direct*, persistent reference to one schema's own real
/// `DiagramLayoutController`/`DiagramTableModel`/`DiagramConnectorModel` —
/// bound once, at that `Loader`'s own activation, and never re-evaluated
/// (module doc's own "Task 24" section: this is deliberate, so the
/// underlying controller — and its own `LayoutHistory` — survives a tab
/// switch). A real user *can* trigger a second import while an earlier
/// one's own diagram tabs are already mounted and visible (`qml/main.qml`'s
/// own "Import…" menu entry carries no guard against this); dropping
/// `diagram_tabs` outright on that second `set_model` call would destroy
/// the underlying C++ `QObject`s an already-mounted `DiagramCanvas.qml`
/// instance may still hold a live, bound reference to — a genuine
/// use-after-free, not merely stale data. `WorkspaceModelState::set_model`'s
/// own doc already accepts, for the entity tree, that "a second successful
/// import ... simply replaces whatever was retained before" with no special
/// care for what was previously displayed — but the tree's own exposure
/// (`QAbstractListModel::data()`, re-queried on demand, invalidated via
/// `beginResetModel`/`endResetModel`) never hands a raw, retained object
/// pointer to QML the way this bridge's own diagram-tab getters do, so that
/// policy's own "no special care needed" reasoning does not carry over
/// unchanged. Rather than build new, untested QML-side reactive machinery to
/// force every `Loader` inactive *before* the Rust side destroys anything
/// (a real fix, but one this task's own brief never names as in scope, and
/// one this task does not have a dedicated test for) — this bridge instead
/// keeps every superseded `Vec<DiagramTabResources>` alive here, in
/// `diagram_tabs_graveyard`, for the remainder of the process's life. This
/// trades a bounded, rare-event memory retention (one prior generation's
/// worth of `DiagramLayoutController`/model triples per re-import — a real
/// but infrequent, user-initiated action, never a hot path) for eliminating
/// the crash-class risk entirely: an already-mounted `DiagramCanvas.qml`
/// instance that outlives a re-import keeps pointing at real, live,
/// never-freed objects — merely the *previous* import's own stale diagram,
/// a cosmetic gap consistent with (not worse than) the entity tree's own
/// already-accepted "re-import is a wholesale replacement" policy, rather
/// than a memory-safety one. Nothing in this bridge ever reads
/// `diagram_tabs_graveyard` back out; it exists solely for its own `Drop`
/// impl to run once, at process exit, alongside every other field this
/// struct retains.
#[derive(Default)]
pub struct WorkspaceModelRust {
    confirmed_workspace: Option<crate::confirmed_workspace::ConfirmedWorkspace>,
    state: WorkspaceModelState,
    has_model: bool,
    editing_locked: bool,
    schema_names: qobject::QList_QString,
    diagram_layout_submit: Option<LayoutJobSubmitter>,
    diagram_tabs: Vec<DiagramTabResources>,
    diagram_tabs_graveyard: Vec<Vec<DiagramTabResources>>,
    pending_layout: Option<LayoutSnapshot>,
    layout_cell: Option<Arc<Mutex<LayoutSnapshot>>>,
    edit_session_binder: Option<EditSessionBinder>,
    extensions: Vec<Extension>,
}

/// Shared bounds-checked lookup for the three `diagramLayoutControllerFor`/
/// `diagramTableModelFor`/`diagramConnectorModelFor` invokables below — a
/// negative or out-of-range `schema_index` (including one presented before
/// any `set_model` has ever run, leaving `diagram_tabs` empty) returns
/// `None` uniformly, rather than each call site re-deriving the identical
/// `i32`-to-`usize` conversion and bounds check three times over. Takes the
/// already-`rust_mut()`-projected backing struct directly (not `Pin<&mut
/// qobject::WorkspaceModel>`) so every call site still does its own
/// `self.as_mut().rust_mut()` reborrow inline, matching this file's own
/// established idiom elsewhere.
fn diagram_tab_at(
    rust: &mut WorkspaceModelRust,
    schema_index: i32,
) -> Option<&mut DiagramTabResources> {
    let schema_index = usize::try_from(schema_index).ok()?;
    rust.diagram_tabs.get_mut(schema_index)
}

/// Installs `new_tabs` as `rust.diagram_tabs`, retiring whatever generation
/// was there before into `rust.diagram_tabs_graveyard` rather than dropping
/// it outright — [`WorkspaceModelRust::diagram_tabs_graveyard`]'s own doc
/// has the full memory-safety rationale (a re-import must never destroy a
/// `DiagramLayoutController`/model an already-mounted `qml/DiagramCanvas.qml`
/// instance may still hold a live, bound reference to).
fn retire_diagram_tabs(rust: &mut WorkspaceModelRust, new_tabs: Vec<DiagramTabResources>) {
    let previous = std::mem::replace(&mut rust.diagram_tabs, new_tabs);
    rust.diagram_tabs_graveyard.push(previous);
}

impl qobject::WorkspaceModel {
    pub fn configure_confirmed_workspace(
        mut self: Pin<&mut Self>,
        workspace: crate::confirmed_workspace::ConfirmedWorkspace,
    ) {
        self.as_mut().rust_mut().confirmed_workspace = Some(workspace);
    }

    /// Reconciles this bridge's retained model/diagram tabs with
    /// [`crate::confirmed_workspace::ConfirmedWorkspace::current`] —
    /// `crate::project_wiring::wire_confirmed_workspace`'s own observer
    /// queues this onto this bridge's own Qt thread whenever the shared
    /// workspace restores (undo/redo, or — via
    /// [`crate::confirmed_workspace::ConfirmedWorkspace::commit_model`] — a
    /// confirmed edit), always with an empty `added_ids`
    /// ([`Self::apply_model`]'s only production call site: see its own
    /// doc). Per tab, `model_changed` compares the pre-call retained
    /// schema against the post-call one *by value*: a deletion, an
    /// addition, a rename, or any other structural change all make it
    /// `true`, and a `true` `model_changed` alone already forces
    /// `load_graph` — a full graph replacement, so a deleted node/
    /// connector is simply absent from the graph handed to it. This is
    /// the mechanism that actually delivers F11
    /// (`plans/plan-readiness-fixes-code-quality.md` step 3: "Deleted
    /// tables and connectors disappear; undo restores them") for the
    /// shipped binary — see this file's own test module for its
    /// regression coverage.
    pub fn restore_confirmed_workspace(mut self: Pin<&mut Self>) {
        let Some(snapshot) = self
            .confirmed_workspace
            .as_ref()
            .and_then(|workspace| workspace.current())
        else {
            return;
        };
        let previous = self.state.schemas().to_vec();
        if previous != snapshot.schemas || self.extensions != snapshot.extensions {
            self.as_mut()
                .apply_model(snapshot.schemas.clone(), snapshot.extensions, &[]);
        }
        let shared = self
            .confirmed_workspace
            .clone()
            .expect("confirmed_workspace is Some: the early return above already required it");
        for (tab, schema) in self
            .as_mut()
            .rust_mut()
            .diagram_tabs
            .iter_mut()
            .zip(&snapshot.schemas)
        {
            tab.controller
                .pin_mut()
                .configure_confirmed_workspace(shared.clone(), schema.id().clone());
            let model_changed = previous.iter().find(|old| old.id() == schema.id()) != Some(schema);
            let own_layout = crate::confirmed_workspace::schema_layout(schema, &snapshot.layout);
            let layout_changed =
                crate::confirmed_workspace::schema_layout(schema, tab.controller.layout_snapshot())
                    != own_layout;
            let stale = tab.controller.has_stale_confirmed_job();
            if model_changed || (stale && own_layout.node_count() == 0) {
                tab.controller
                    .pin_mut()
                    .load_graph(layout_graph_for_schema(schema));
            }
            if model_changed || layout_changed || stale {
                tab.controller.pin_mut().restore_saved_layout(own_layout);
            }
        }
    }
    /// Constructs a new instance on the heap — see the module doc's "No
    /// `configure()` step" section.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::workspace_model_new()
    }

    /// Replaces the retained model with `schemas` and refreshes every
    /// Qt-visible surface derived from it (`hasModel`, `schemaNames`, and
    /// every row) — module doc's own "The hand-off" section: the one real
    /// caller is `crate::import_wizard::ImportWizardBridge`'s own
    /// `on_complete` closure, already running on the Qt thread by the time
    /// it reaches here. Plain Rust method, never `#[qinvokable]` — QML
    /// never calls this directly.
    pub fn set_model(mut self: Pin<&mut Self>, schemas: Vec<SchemaModel>) {
        if let Some(workspace) = self.confirmed_workspace.clone() {
            let same = workspace.current().is_some_and(|snapshot| {
                snapshot.schemas == schemas && snapshot.extensions == self.extensions
            });
            if !same {
                workspace.install(
                    schemas.clone(),
                    self.extensions.clone(),
                    self.pending_layout.clone().unwrap_or_default(),
                );
            }
            self.as_mut().rust_mut().pending_layout =
                workspace.current().map(|snapshot| snapshot.layout);
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.set_model(schemas);
        let names: qobject::QList_QString = self
            .as_ref()
            .state
            .schema_names()
            .map(QString::from)
            .collect();
        self.as_mut().set_schema_names(names);
        self.as_mut().set_has_model(true);
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().rebuild_diagram_tabs();
        if let Some(workspace) = self.confirmed_workspace.clone() {
            for tab in &mut self.as_mut().rust_mut().diagram_tabs {
                tab.controller
                    .pin_mut()
                    .configure_confirmed_workspace(workspace.clone(), tab.schema_id.clone());
            }
        }
        self.as_mut().rust_mut().pending_layout = None;
        if let Some(binder) = self.edit_session_binder.clone() {
            binder(self.state.schemas().to_vec(), self.extensions.clone());
        }
    }

    /// Retains database-scoped extensions so the edit-session binder can
    /// reconstruct [`pg_schema_core::editing::EditOperationService`] with
    /// the imported list, not an empty `Vec`.
    pub fn set_extensions(mut self: Pin<&mut Self>, extensions: Vec<Extension>) {
        self.as_mut().rust_mut().extensions = extensions;
    }

    /// Load path: [`Self::set_model`] plus a saved [`LayoutSnapshot`]
    /// applied onto each rebuilt diagram tab (cancels the automatic
    /// placement `load_graph` submits). Import keeps calling
    /// [`Self::set_model`] so a fresh import still gets automatic layout.
    pub fn set_model_with_layout(
        mut self: Pin<&mut Self>,
        schemas: Vec<SchemaModel>,
        layout: LayoutSnapshot,
    ) {
        self.as_mut().rust_mut().pending_layout = Some(layout);
        self.set_model(schemas);
    }

    /// Close project: drops the retained model and every diagram tab,
    /// flipping `hasModel` back to `false` so `main.qml` redisplays the
    /// pre-import empty state. Plain Rust method — QML never calls it;
    /// [`crate::project_bridge`] queues this from the Qt thread after
    /// the close prompt has already resolved.
    pub fn clear_model(mut self: Pin<&mut Self>) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.clear();
        self.as_mut()
            .set_schema_names(qobject::QList_QString::default());
        self.as_mut().set_has_model(false);
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().rebuild_diagram_tabs();
        self.as_mut().rust_mut().pending_layout = None;
        self.as_mut().rust_mut().extensions.clear();
    }

    /// Shared cell [`crate::project_bridge`] reads at save time. Plain
    /// Rust method — QML never calls it.
    pub fn configure_layout_cell(mut self: Pin<&mut Self>, cell: Arc<Mutex<LayoutSnapshot>>) {
        self.as_mut().rust_mut().layout_cell = Some(cell);
    }

    /// Wires this bridge to `submit` — module doc's own "Task 24" section.
    /// Plain Rust method, never exposed to QML: [`LayoutJobSubmitter`] is
    /// not a QML-representable type, mirroring `crate::diagram_layout_controller::
    /// qobject::DiagramLayoutController::configure`'s identical stance.
    /// Safe to call before or after any `set_model`: [`Self::rebuild_diagram_tabs`]
    /// always reads `diagram_layout_submit` fresh. A `WorkspaceModel` this
    /// is never called on (every existing shell/tree QML test in this
    /// crate, none of which needs a real diagram) simply builds no diagram
    /// tabs at all on import — a real, but harmless, degraded mode, never a
    /// panic.
    pub fn configure_diagram_layout(mut self: Pin<&mut Self>, submit: LayoutJobSubmitter) {
        self.as_mut().rust_mut().diagram_layout_submit = Some(submit);
    }

    /// Wires the edit-session bind callback invoked from [`Self::set_model`].
    /// Plain Rust method — the composition root supplies a closure that
    /// queues `EditSessionBridge::bind_service` onto the Qt thread.
    pub fn configure_edit_session_binder(mut self: Pin<&mut Self>, binder: EditSessionBinder) {
        self.as_mut().rust_mut().edit_session_binder = Some(binder);
    }

    pub fn nested_entity_names(
        &self,
        schema: &QString,
        table: &QString,
        kind: &QString,
    ) -> qobject::QList_QString {
        qlist_from_strs(&nested_names(
            self.state.schemas(),
            &schema.to_string(),
            &table.to_string(),
            &kind.to_string(),
        ))
    }

    pub fn extension_names(&self) -> qobject::QList_QString {
        qlist_from_strs(
            &self
                .extensions
                .iter()
                .map(|extension| extension.name().as_str().to_string())
                .collect::<Vec<_>>(),
        )
    }

    /// FR-003 new-node handoff: for each `schemas` entry that already has
    /// a diagram tab (matched by schema name) **and** whose rebuilt graph
    /// contains at least one of `added_ids`, rebuilds that tab's graph
    /// and applies incremental placement. Tabs whose graphs do not
    /// contain the new ids are left alone so in-flight layout on
    /// unrelated schemas is not cancelled. A newly created schema has no
    /// tab yet — task 23 owns that refresh.
    pub fn place_new_nodes(
        mut self: Pin<&mut Self>,
        schemas: &[SchemaModel],
        added_ids: &[EntityId],
    ) {
        if added_ids.is_empty() {
            return;
        }
        let names: Vec<String> = self.state.schema_names().map(ToString::to_string).collect();
        for schema in schemas {
            let Some(index) = names.iter().position(|name| name == schema.name().as_str()) else {
                continue;
            };
            let Ok(index_i32) = i32::try_from(index) else {
                continue;
            };
            let graph = LayoutGraph::from_schema_model(schema).unwrap_or_else(|error| {
                tracing::warn!(
                    %error,
                    schema = %schema.name().as_str(),
                    "place_new_nodes: LayoutGraph::from_schema_model failed"
                );
                LayoutGraph::new()
            });
            if added_ids.iter().all(|id| graph.node(id).is_none()) {
                continue;
            }
            if let Some(tab) = diagram_tab_at(self.as_mut().rust_mut().get_mut(), index_i32) {
                tab.controller
                    .pin_mut()
                    .apply_incremental_placement(graph, added_ids);
            }
        }
    }

    /// (Re)builds `diagram_tabs` from scratch, one real, `configure`d,
    /// `load_graph`-loaded triple per schema `state` now retains — module
    /// doc's own "Task 24" section has the full design and its rationale.
    /// Builds nothing (an empty `diagram_tabs`) when [`Self::configure_diagram_layout`]
    /// was never called — the harmless degraded mode that method's own doc
    /// names.
    fn rebuild_diagram_tabs(mut self: Pin<&mut Self>) {
        let Some(submit) = self.diagram_layout_submit.clone() else {
            retire_diagram_tabs(self.as_mut().rust_mut().get_mut(), Vec::new());
            return;
        };

        let pending_layout = self.pending_layout.clone();
        let mut tabs = Vec::new();
        for schema in self.state.schemas() {
            tabs.push(build_diagram_tab(
                schema,
                submit.clone(),
                pending_layout.clone(),
                self.confirmed_workspace.clone(),
            ));
        }

        retire_diagram_tabs(self.as_mut().rust_mut().get_mut(), tabs);
    }

    /// Incremental model-change refresh (task 23): updates the retained
    /// schemas, tree, `schemaNames`, and extensions without wholesale
    /// `rebuild_diagram_tabs`. Existing diagram tabs keep their
    /// controllers (and in-memory `LayoutHistory`); new schema names get
    /// a tab built the same way [`Self::rebuild_diagram_tabs`] builds one
    /// schema; deleted schemas' tabs are retired. Does **not** rebind the
    /// edit session — the session is the source of these schemas.
    ///
    /// [`Self::sync_diagram_tabs_after_edit`] only ever re-places a
    /// surviving tab whose graph *gained* one of `added_ids` — it never
    /// tries to detect a diagram node a deletion *removed*. This is not a
    /// gap: this method's own one production caller,
    /// [`Self::restore_confirmed_workspace`], already forces every changed
    /// schema's own tab through a full `load_graph` (see that method's own
    /// doc), a deletion included, immediately after this method returns.
    /// An earlier revision (F11, `plans/plan-readiness-fixes-code-quality.md`
    /// step 3) duplicated that detection here too, threading a
    /// `previous_schemas` snapshot through this method solely to compare
    /// it against the post-edit schema — a stage-2 review proved that
    /// branch dead in the shipped binary: `restore_confirmed_workspace`'s
    /// own `model_changed` check compares the exact same pre-/post-edit
    /// schema pair, is necessarily `true` whenever a deletion would have
    /// made the branch here true, and its own `load_graph` call —
    /// cancelling any job this method's own tab may have just submitted
    /// (`DiagramLayoutController::load_graph`'s own "Cancels a still-
    /// running previous load_graph job ... first") — runs immediately
    /// afterward. The real regression coverage for a deleted node/
    /// connector leaving the diagram now lives on
    /// `restore_confirmed_workspace` itself (this file's own test module).
    pub fn apply_model(
        mut self: Pin<&mut Self>,
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        added_ids: &[EntityId],
    ) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().extensions = extensions;
        self.as_mut().rust_mut().state.set_model(schemas);
        let names: qobject::QList_QString = self
            .as_ref()
            .state
            .schema_names()
            .map(QString::from)
            .collect();
        self.as_mut().set_schema_names(names);
        self.as_mut().set_has_model(true);
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_diagram_tabs_after_edit(added_ids);
    }

    /// Refreshes each existing diagram tab whose own schema gained one of
    /// `added_ids` — [`Self::apply_model`]'s own doc explains why no
    /// removal-detection branch lives here: this method's own one
    /// production caller, [`Self::restore_confirmed_workspace`], already
    /// re-`load_graph`s every changed tab (deletions included) right after
    /// this method returns.
    fn sync_diagram_tabs_after_edit(mut self: Pin<&mut Self>, added_ids: &[EntityId]) {
        let Some(submit) = self.diagram_layout_submit.clone() else {
            return;
        };
        let schemas: Vec<SchemaModel> = self.state.schemas().to_vec();
        let rust = self.as_mut().rust_mut().get_mut();
        let mut previous = std::mem::take(&mut rust.diagram_tabs);
        let mut next_tabs = Vec::with_capacity(schemas.len());
        for schema in &schemas {
            if let Some(index) = previous
                .iter()
                .position(|tab| tab.schema_id == *schema.id())
            {
                let mut tab = previous.remove(index);
                let graph = layout_graph_for_schema(schema);
                let gained = added_ids.iter().any(|id| graph.node(id).is_some());
                if gained {
                    tab.controller
                        .pin_mut()
                        .apply_incremental_placement(graph, added_ids);
                }
                next_tabs.push(tab);
            } else {
                next_tabs.push(build_diagram_tab(
                    schema,
                    submit.clone(),
                    None,
                    rust.confirmed_workspace.clone(),
                ));
            }
        }
        if !previous.is_empty() {
            rust.diagram_tabs_graveyard.push(previous);
        }
        rust.diagram_tabs = next_tabs;
    }

    /// Task 24: see the bridge's own `diagramLayoutControllerFor` doc.
    pub fn diagram_layout_controller_for(mut self: Pin<&mut Self>, schema_index: i32) -> QVariant {
        let Some(resources) = diagram_tab_at(self.as_mut().rust_mut().get_mut(), schema_index)
        else {
            return QVariant::default();
        };
        qobject_variant::qobject_to_qvariant_cpp_owned(resources.controller.pin_mut().upcast_pin())
    }

    /// Task 24: see the bridge's own `diagramTableModelFor` doc.
    pub fn diagram_table_model_for(mut self: Pin<&mut Self>, schema_index: i32) -> QVariant {
        let Some(resources) = diagram_tab_at(self.as_mut().rust_mut().get_mut(), schema_index)
        else {
            return QVariant::default();
        };
        qobject_variant::qobject_to_qvariant_cpp_owned(resources.table_model.pin_mut().upcast_pin())
    }

    /// Task 24: see the bridge's own `diagramConnectorModelFor` doc.
    pub fn diagram_connector_model_for(mut self: Pin<&mut Self>, schema_index: i32) -> QVariant {
        let Some(resources) = diagram_tab_at(self.as_mut().rust_mut().get_mut(), schema_index)
        else {
            return QVariant::default();
        };
        qobject_variant::qobject_to_qvariant_cpp_owned(
            resources.connector_model.pin_mut().upcast_pin(),
        )
    }

    /// Task 24: see the bridge's own `diagramLayoutControllerHasRecoveryWarning`
    /// doc.
    pub fn diagram_layout_controller_has_recovery_warning(&self, schema_index: i32) -> bool {
        let Ok(schema_index) = usize::try_from(schema_index) else {
            return false;
        };
        self.diagram_tabs
            .get(schema_index)
            .is_some_and(|resources| resources.controller.has_recovery_warning())
    }

    /// Task 24: see the bridge's own `hasDiagramTab` doc.
    pub fn has_diagram_tab(&self, schema_index: i32) -> bool {
        let Ok(schema_index) = usize::try_from(schema_index) else {
            return false;
        };
        self.diagram_tabs.get(schema_index).is_some()
    }

    pub fn capture_layout_snapshot(self: Pin<&mut Self>) {
        let Some(cell) = self.layout_cell.clone() else {
            return;
        };
        let mut merged = LayoutSnapshot::new();
        let mut mode = None;
        for tab in &self.diagram_tabs {
            let snapshot = tab.controller.layout_snapshot();
            if mode.is_none() {
                mode = Some(snapshot.layout_mode());
            }
            for position in snapshot.positions() {
                merged.set_position(position.clone());
            }
        }
        if let Some(mode) = mode {
            merged.set_layout_mode(mode);
        }
        if let Ok(mut guard) = cell.lock() {
            *guard = merged;
        }
    }

    /// Task 24: mutable, Rust-typed access to one schema tab's own real
    /// `DiagramLayoutController` — not `#[qinvokable]` (QML never needs raw
    /// Rust-typed access; `diagramLayoutControllerFor` above already hands
    /// it the real object, `QVariant`-wrapped). Exists so a caller that
    /// already holds the real Rust type — this crate's own QML integration
    /// tests, wiring a `FakeLayoutStore` onto one schema's own controller
    /// via its real `configure_layout_store` before ever mounting any QML —
    /// can reach it, mirroring `crate::diagram_layout_controller::qobject::
    /// DiagramLayoutController::layout_snapshot`'s own identical "plain
    /// `pub fn` for a caller that already holds the real Rust type"
    /// rationale.
    pub fn diagram_layout_controller_mut(
        self: Pin<&mut Self>,
        schema_index: usize,
    ) -> Option<Pin<&mut DiagramLayoutController>> {
        let Ok(schema_index) = i32::try_from(schema_index) else {
            return None;
        };
        // Moves `self` directly (the sole use in this function) rather than
        // reborrowing via `.as_mut()`: this method's own return type must
        // carry `self`'s *external* lifetime all the way out, which a
        // `.as_mut()` reborrow (bounded by the local `self` binding's own
        // scope) cannot provide — unlike `diagram_layout_controller_for`/
        // `diagram_table_model_for`/`diagram_connector_model_for` above,
        // which reborrow freely because their own return type (`QVariant`)
        // is owned, carrying no borrowed lifetime out at all.
        diagram_tab_at(self.rust_mut().get_mut(), schema_index)
            .map(|resources| resources.controller.pin_mut())
    }

    /// Toggles the schema at `schema_index`'s expanded/collapsed state and
    /// notifies every attached view (`beginResetModel`/`endResetModel`) —
    /// but only when [`WorkspaceModelState::toggle_schema`] actually
    /// rebuilt the flattened rows. That state method's own doc already
    /// states the contract this method honors: it "returns `false` (no-op,
    /// nothing rebuilt) for an out-of-range index." A positive
    /// `schema_index` that is nonetheless `>=` the retained schema count
    /// (with a model present, so the `has_model()` guard above does not
    /// catch it) reaches that call, gets `false` back, and returns here
    /// without ever firing a reset — nothing rebuilt, so nothing to notify;
    /// firing one anyway would invalidate every `QModelIndex` a connected
    /// `ListView` holds for a call that changed nothing.
    pub fn toggle_schema(mut self: Pin<&mut Self>, schema_index: i32) {
        let Ok(schema_index) = usize::try_from(schema_index) else {
            return;
        };
        if !self.state.has_model() {
            return;
        }
        let changed = self.as_mut().rust_mut().state.toggle_schema(schema_index);
        if !changed {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        unsafe {
            self.as_mut().end_reset_model();
        }
    }

    pub fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut roles = QHash::<cxx_qt_lib::QHashPair_i32_QByteArray>::default();
        roles.insert(role::ROW_KIND, QByteArray::from("rowKind"));
        roles.insert(role::DEPTH, QByteArray::from("depth"));
        roles.insert(role::DISPLAY_TEXT, QByteArray::from("displayText"));
        roles.insert(role::GROUP_KEY, QByteArray::from("groupKey"));
        roles.insert(role::ENTITY_COUNT, QByteArray::from("entityCount"));
        roles.insert(role::EXPANDED, QByteArray::from("expanded"));
        roles.insert(role::SCHEMA_INDEX, QByteArray::from("schemaIndex"));
        roles.insert(role::ENTITY_KIND, QByteArray::from("entityKind"));
        roles
    }

    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        self.state.row_count() as i32
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = self.state.row(index.row() as usize) else {
            return QVariant::default();
        };
        match role {
            role::ROW_KIND => QVariant::from(&(row.kind as i32)),
            role::DEPTH => QVariant::from(&row.depth),
            role::DISPLAY_TEXT => QVariant::from(&QString::from(&row.text)),
            role::GROUP_KEY => QVariant::from(&QString::from(row.group_key)),
            role::ENTITY_COUNT => QVariant::from(&row.count),
            role::EXPANDED => QVariant::from(&row.expanded),
            role::SCHEMA_INDEX => QVariant::from(&row.schema_index),
            role::ENTITY_KIND => QVariant::from(&QString::from(row.entity_kind)),
            _ => QVariant::default(),
        }
    }
}

fn layout_graph_for_schema(schema: &SchemaModel) -> LayoutGraph {
    LayoutGraph::from_schema_model(schema).unwrap_or_else(|error| {
        tracing::warn!(
            %error,
            schema = %schema.name().as_str(),
            "diagram-layout: failed to build a LayoutGraph for a real imported schema; \
             that schema's own diagram tab renders empty",
        );
        LayoutGraph::new()
    })
}

fn build_diagram_tab(
    schema: &SchemaModel,
    submit: LayoutJobSubmitter,
    pending_layout: Option<LayoutSnapshot>,
    confirmed_workspace: Option<crate::confirmed_workspace::ConfirmedWorkspace>,
) -> DiagramTabResources {
    let graph = layout_graph_for_schema(schema);
    let mut controller = DiagramLayoutController::new();
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    controller.pin_mut().configure(
        submit,
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    if let Some(workspace) = confirmed_workspace {
        controller
            .pin_mut()
            .configure_confirmed_workspace(workspace, schema.id().clone());
    }
    controller.pin_mut().load_graph(graph);
    if let Some(snapshot) = pending_layout {
        controller.pin_mut().restore_saved_layout(snapshot);
    }
    DiagramTabResources {
        schema_id: schema.id().clone(),
        controller,
        table_model,
        connector_model,
    }
}

fn qlist_from_strs(names: &[String]) -> qobject::QList_QString {
    names
        .iter()
        .map(|name| QString::from(name.as_str()))
        .collect()
}

fn nested_names(schemas: &[SchemaModel], schema: &str, table: &str, kind: &str) -> Vec<String> {
    let Some(schema_model) = schemas.iter().find(|item| item.name().as_str() == schema) else {
        return Vec::new();
    };
    if kind == "partition" {
        let parent = format!("{schema}.{table}");
        return schema_model
            .tables()
            .iter()
            .filter(|item| {
                item.partition_membership()
                    .is_some_and(|membership| membership.parent().qualified_name() == parent)
            })
            .map(|item| item.name().as_str().to_string())
            .collect();
    }
    let Some(table_model) = schema_model
        .tables()
        .iter()
        .find(|item| item.name().as_str() == table)
    else {
        return Vec::new();
    };
    match kind {
        "constraint" => table_model
            .constraints()
            .iter()
            .map(|item| item.name().as_str().to_string())
            .collect(),
        "index" => table_model
            .indexes()
            .iter()
            .map(|item| item.name().as_str().to_string())
            .collect(),
        "trigger" => table_model
            .triggers()
            .iter()
            .map(|item| item.name().as_str().to_string())
            .collect(),
        "rlsPolicy" => table_model
            .rls_policies()
            .iter()
            .map(|item| item.name().as_str().to_string())
            .collect(),
        _ => Vec::new(),
    }
}

// --- Task 24: diagram-tab construction/wiring tests over the real
// #[qobject], constructed directly with no QGuiApplication — mirrors
// `crate::diagram_layout_controller`'s own identically-shaped, identically-
// justified precedent (that file's own test-module doc: every method
// exercised below is purely synchronous, since none of it routes through
// `CxxQtThread::queue(...)` actually being *dispatched* — `load_graph`
// itself already sets `DiagramLayoutControllerRust::graph` synchronously,
// before ever submitting a job, `crate::diagram_layout_controller::qobject::
// DiagramLayoutController::load_graph`'s own doc). Proving that the *real*
// rows a loaded graph produces actually reach `DiagramTableModel`/
// `DiagramConnectorModel` needs a real, running Qt event loop — that full,
// rendered proof lives in `crates/ui/tests/schema_workspace_diagram_qml.rs`
// instead (this module's own scope is the wiring: how many tabs get built,
// which schema's own triple `diagramLayoutControllerFor`/etc. hand back,
// and the recovery-warning peek's own bounds/gating — not re-proving
// `pg_schema_core::layout::LayoutGraph::from_schema_model`'s own conversion
// correctness, already covered end to end by `crates/core/src/layout/
// graph.rs`'s own tests). ------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use pg_schema_core::layout::{LayoutSnapshot, LayoutStore, LayoutStoreError};
    use pg_schema_core::model::{
        AccessMethod, ColumnOrExpression, Constraint, ConstraintKind, Deferrability, DeleteAction,
        EntityId, Extension, ExtensionVersion, Index, IndexColumn, MatchType, ObjectName,
        PartitionMembership, PolicyCommand, Reference, ReferentialAction, RlsPolicy, RowSecurity,
        SchemaModel, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming,
    };
    use pg_schema_core::ports::CancellationHandle;

    #[test]
    fn delayed_second_schema_restore_survives_first_schema_drag() {
        use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QUrl};
        use pg_schema_core::layout::{NodePosition, Position};
        type Job = Box<dyn FnOnce() + Send>;
        unsafe {
            std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        }
        let mut app = QGuiApplication::new();
        let mut timer = QQmlApplicationEngine::new();
        timer.pin_mut().load_data(&QByteArray::from("import QtQuick\nTimer { interval: 1; running: true; repeat: true; onTriggered: Qt.quit() }"), &QUrl::from("file:///delayed_restore.qml"));
        let jobs: Arc<Mutex<Vec<Job>>> = Arc::default();
        let queued = jobs.clone();
        let schemas = vec![
            schema_model("a", &["first"]),
            schema_model("b", &["second"]),
        ];
        let first = schemas[0].tables()[0].id().clone();
        let second = schemas[1].tables()[0].id().clone();
        let mut layout = LayoutSnapshot::new();
        for id in [&first, &second] {
            layout.set_position(NodePosition::new(
                id.clone(),
                Position::new(50.0, 60.0),
                false,
            ));
        }
        let shared = crate::confirmed_workspace::ConfirmedWorkspace::default();
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_confirmed_workspace(shared.clone());
        model
            .pin_mut()
            .configure_diagram_layout(Arc::new(move |compute, done| {
                queued
                    .lock()
                    .unwrap()
                    .push(Box::new(move || done(compute())));
                Box::new(NoopHandle)
            }));
        model.pin_mut().set_model_with_layout(schemas, layout);
        // Each schema submits initial placement followed by its saved restore.
        let pending = std::mem::take(&mut *jobs.lock().unwrap());
        let mut pending = pending.into_iter();
        pending.next().unwrap()();
        pending.next().unwrap()();
        app.pin_mut().exec();
        model
            .pin_mut()
            .diagram_layout_controller_mut(0)
            .unwrap()
            .commit_table_drag(&QString::from(first.as_str()), 300.0, 400.0);
        for job in pending {
            job();
        }
        app.pin_mut().exec();
        assert_eq!(
            model.diagram_tabs[1]
                .table_model
                .row_count(&cxx_qt_lib::QModelIndex::default()),
            1,
            "schema B's delayed saved rows must still reach the display"
        );
        model
            .pin_mut()
            .diagram_layout_controller_mut(1)
            .unwrap()
            .commit_table_drag(&QString::from(second.as_str()), 700.0, 800.0);
        assert_eq!(
            shared
                .current()
                .unwrap()
                .layout
                .position_of(&second)
                .unwrap()
                .position(),
            Position::new(700.0, 800.0),
            "schema B must retain its restored arrangement for the next drag"
        );
        let old = std::mem::take(&mut *jobs.lock().unwrap());
        assert!(shared.undo());
        assert!(shared.redo());
        model.pin_mut().restore_confirmed_workspace();
        assert_eq!(
            jobs.lock().unwrap().len(),
            1,
            "undo/redo must replace B's stale job without rebuilding unchanged A"
        );
        for job in old {
            job();
        }
        for job in std::mem::take(&mut *jobs.lock().unwrap()) {
            job();
        }
        app.pin_mut().exec();
        model.pin_mut().restore_confirmed_workspace();
        assert!(
            jobs.lock().unwrap().is_empty(),
            "unchanged schema diagrams must not be rebuilt"
        );
    }

    /// F11 (`plans/plan-readiness-fixes-code-quality.md` step 3): a
    /// deleted table's diagram node *and* the connector routed to it must
    /// both disappear immediately, and undo must restore both — unlike
    /// [`schema_model`]'s own deliberately FK-free fixture, this test
    /// needs a real internal foreign key so a real connector exists to
    /// verify removal of. Mirrors `crate::layout::graph`'s own
    /// `foreign_key`/`table_with_constraints` test fixtures (columns
    /// stay empty; the graph builder resolves the edge from the
    /// constraint's own `referenced_table` against the sibling table's
    /// qualified name, never from real `Column`s).
    fn schema_with_fk(schema_name: &str) -> SchemaModel {
        let customers = Table::new(
            EntityId::new(format!("tbl_{schema_name}_customers")).unwrap(),
            ObjectName::new("customers").unwrap(),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let fk = Constraint::new(
            EntityId::new(format!("con_{schema_name}_orders_customer_fk")).unwrap(),
            ObjectName::new("orders_customer_fk").unwrap(),
            ConstraintKind::ForeignKey {
                columns: vec!["customer_id".to_string()],
                referenced_table: Reference::new(format!("{schema_name}.customers"), false)
                    .unwrap(),
                referenced_columns: vec!["id".to_string()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let orders = Table::new(
            EntityId::new(format!("tbl_{schema_name}_orders")).unwrap(),
            ObjectName::new("orders").unwrap(),
            None,
            false,
            vec![],
            vec![fk],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        SchemaModel::new(
            EntityId::new(format!("sch_{schema_name}")).unwrap(),
            ObjectName::new(schema_name).unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![customers, orders],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    /// F11 (`plans/plan-readiness-fixes-code-quality.md` step 3), proved at
    /// the seam that actually ships. [`qobject::WorkspaceModel::apply_model`]'s
    /// own doc has the full evidence trail: its one production caller,
    /// [`qobject::WorkspaceModel::restore_confirmed_workspace`], is always
    /// invoked with an empty `added_ids` — never the synthetic non-empty
    /// call shape a direct `apply_model` call could otherwise exercise (an
    /// earlier revision of this test did exactly that, and a stage-2
    /// review found the call shape unreachable in the shipped binary).
    /// Drives a real deletion through the two real methods production
    /// calls, in the real order: [`crate::confirmed_workspace::
    /// ConfirmedWorkspace::commit_model`] (what `EditSessionBridge::
    /// hand_off_workspace_refresh` calls once a `confirmed_workspace` is
    /// wired — `crates/app/src/project_wiring.rs`'s own
    /// `wire_confirmed_workspace`, unconditional at the composition root)
    /// then `restore_confirmed_workspace` (what its observer queues on
    /// `restore = true`, `wire_confirmed_workspace`'s own doc) — and
    /// proves both the deleted table's own node *and* its connector leave
    /// the real, rendered `DiagramTableModel`/`DiagramConnectorModel`, not
    /// merely a submit-count proxy, then that undoing the confirmed
    /// workspace and restoring again brings both back.
    /// `synchronous_submitter` computes real placement/routing inline;
    /// `app.pin_mut().exec()` after each mutating call lets the resulting
    /// queued `set_rows` calls actually land (`CxxQtThread::queue` needs a
    /// pumped event loop — this file's own
    /// `delayed_second_schema_restore_survives_first_schema_drag`
    /// established the identical technique).
    #[test]
    fn confirmed_deletion_through_restore_confirmed_workspace_removes_the_node_and_connector_and_undo_restores_both()
     {
        use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QUrl};
        unsafe {
            std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        }
        let mut app = QGuiApplication::new();
        let mut pump = QQmlApplicationEngine::new();
        pump.pin_mut().load_data(
            &QByteArray::from(
                "import QtQuick\nTimer { interval: 1; running: true; repeat: true; \
                 onTriggered: Qt.quit() }",
            ),
            &QUrl::from("file:///f11_confirmed_delete_undo_pump.qml"),
        );

        let both = schema_with_fk("hr");
        let without_orders = schema_model("hr", &["customers"]);

        let shared = crate::confirmed_workspace::ConfirmedWorkspace::default();
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model
            .pin_mut()
            .configure_confirmed_workspace(shared.clone());
        model.pin_mut().set_model(vec![both]);
        app.pin_mut().exec();

        let index = cxx_qt_lib::QModelIndex::default();
        assert_eq!(
            model.diagram_tabs[0].table_model.row_count(&index),
            2,
            "precondition: both customers and orders are on the diagram"
        );
        assert_eq!(
            model.diagram_tabs[0].connector_model.row_count(&index),
            1,
            "precondition: the orders -> customers FK is routed as a connector"
        );

        // The real seam: a confirmed edit pushes onto the shared
        // ConfirmedWorkspace, then restore_confirmed_workspace -- never a
        // direct apply_model call with a synthetic id list -- is what
        // actually refreshes the diagram.
        shared.commit_model(vec![without_orders], Vec::new(), &[]);
        model.pin_mut().restore_confirmed_workspace();
        app.pin_mut().exec();

        assert_eq!(
            model.diagram_tabs[0].table_model.row_count(&index),
            1,
            "F11: a confirmed deletion must drop the deleted table's own node from the diagram"
        );
        assert_eq!(
            model.diagram_tabs[0].connector_model.row_count(&index),
            0,
            "F11: the deleted table's own connector must disappear alongside its node"
        );

        assert!(shared.undo());
        model.pin_mut().restore_confirmed_workspace();
        app.pin_mut().exec();

        assert_eq!(
            model.diagram_tabs[0].table_model.row_count(&index),
            2,
            "undo must restore the deleted table's own node"
        );
        assert_eq!(
            model.diagram_tabs[0].connector_model.row_count(&index),
            1,
            "undo must restore the deleted table's own connector"
        );
    }

    /// Plan step 3's other clause: "Preserve other schema tabs and
    /// user-owned layout positions" — no test asserted this for a deletion
    /// until now. Two schema tabs are open: "hr", where the delete
    /// happens, and "sales", which the delete must leave untouched. "hr"'s
    /// own surviving table ("customers") carries a real user drag,
    /// committed through [`crate::diagram_layout_controller::qobject::
    /// DiagramLayoutController::commit_table_drag`] — the same invokable a
    /// live drag on the canvas calls — before the delete. Every assertion
    /// reads a real model row count or a real committed position: the
    /// sibling tab's own `DiagramTableModel::row_count`, and the dragged
    /// table's position both on the shared `ConfirmedWorkspace`'s own
    /// snapshot and on the deleting tab's own rendered
    /// `DiagramLayoutController::layout_snapshot` — never an internal flag
    /// or a job-submission count.
    #[test]
    fn confirmed_deletion_preserves_the_sibling_tab_and_the_deleting_tabs_own_dragged_position() {
        use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QString, QUrl};
        use pg_schema_core::layout::Position;
        unsafe {
            std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        }
        let mut app = QGuiApplication::new();
        let mut pump = QQmlApplicationEngine::new();
        pump.pin_mut().load_data(
            &QByteArray::from(
                "import QtQuick\nTimer { interval: 1; running: true; repeat: true; \
                 onTriggered: Qt.quit() }",
            ),
            &QUrl::from("file:///f11_confirmed_delete_preserves_sibling_pump.qml"),
        );

        let hr = schema_with_fk("hr");
        let customers_id = hr.tables()[0].id().clone();
        let sales = schema_model("sales", &["invoices"]);
        let without_orders = schema_model("hr", &["customers"]);

        let shared = crate::confirmed_workspace::ConfirmedWorkspace::default();
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model
            .pin_mut()
            .configure_confirmed_workspace(shared.clone());
        model.pin_mut().set_model(vec![hr, sales]);
        app.pin_mut().exec();

        model
            .pin_mut()
            .diagram_layout_controller_mut(0)
            .unwrap()
            .commit_table_drag(&QString::from(customers_id.as_str()), 321.0, 654.0);
        app.pin_mut().exec();
        assert_eq!(
            shared
                .current()
                .unwrap()
                .layout
                .position_of(&customers_id)
                .unwrap()
                .position(),
            Position::new(321.0, 654.0),
            "precondition: the drag reached the confirmed workspace"
        );

        let index = cxx_qt_lib::QModelIndex::default();
        assert_eq!(
            model.diagram_tabs[1].table_model.row_count(&index),
            1,
            "precondition: the sibling schema has its own single table"
        );

        shared.commit_model(
            vec![without_orders, schema_model("sales", &["invoices"])],
            Vec::new(),
            &[],
        );
        model.pin_mut().restore_confirmed_workspace();
        app.pin_mut().exec();

        assert_eq!(
            model.diagram_tabs[0].table_model.row_count(&index),
            1,
            "the deleting tab must drop the deleted table's own node"
        );
        assert_eq!(
            model.diagram_tabs[1].table_model.row_count(&index),
            1,
            "a sibling schema tab must be untouched by an unrelated deletion"
        );
        assert_eq!(
            shared
                .current()
                .unwrap()
                .layout
                .position_of(&customers_id)
                .unwrap()
                .position(),
            Position::new(321.0, 654.0),
            "the deleting tab's own surviving table must keep its user-dragged position"
        );
        assert_eq!(
            model.diagram_tabs[0]
                .controller
                .layout_snapshot()
                .position_of(&customers_id)
                .unwrap()
                .position(),
            Position::new(321.0, 654.0),
            "the diagram's own rendered layout must keep the surviving table's dragged \
             position too"
        );

        assert!(shared.undo());
        model.pin_mut().restore_confirmed_workspace();
        app.pin_mut().exec();

        assert_eq!(
            model.diagram_tabs[0].table_model.row_count(&index),
            2,
            "undo must restore the deleted table's own node"
        );
        assert_eq!(
            model.diagram_tabs[1].table_model.row_count(&index),
            1,
            "the sibling schema tab must remain untouched after undo too"
        );
        assert_eq!(
            shared
                .current()
                .unwrap()
                .layout
                .position_of(&customers_id)
                .unwrap()
                .position(),
            Position::new(321.0, 654.0),
            "undo must not disturb the surviving table's own dragged position"
        );
    }

    /// A schema with one table per name in `table_names`, no FKs, no other
    /// entity kinds — this module's own tests care about *how many* diagram
    /// tabs `set_model` builds and which schema each one belongs to, not
    /// about `LayoutGraph::from_schema_model`'s own conversion correctness
    /// (already covered by `crates/core/src/layout/graph.rs`'s own tests),
    /// so a minimal, FK-free fixture is enough.
    fn schema_model(schema_name: &str, table_names: &[&str]) -> SchemaModel {
        let tables = table_names
            .iter()
            .map(|table_name| {
                Table::new(
                    EntityId::new(format!("tbl_{schema_name}_{table_name}")).unwrap(),
                    ObjectName::new(*table_name).unwrap(),
                    None,
                    false,
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    RowSecurity::new(false, false),
                    vec![],
                    None,
                    None,
                )
            })
            .collect();
        SchemaModel::new(
            EntityId::new(format!("sch_{schema_name}")).unwrap(),
            ObjectName::new(schema_name).unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    struct NoopHandle;
    impl CancellationHandle for NoopHandle {
        fn cancel(&self) {}
        fn is_cancelled(&self) -> bool {
            false
        }
    }

    /// A synchronous fake [`LayoutJobSubmitter`]: calls `compute` and
    /// `on_complete` inline, on the calling thread — mirrors
    /// `crate::diagram_canvas_state`'s own identically-shaped, identically-
    /// justified `synchronous_submitter` fixture (that module's own test
    /// module doc: proves the real wiring without needing any real
    /// background runtime or Qt machinery). Local, not reused: `crate::
    /// diagram_canvas_state`'s own copy is `cfg(test)`-private to that
    /// file's own test module, this crate's own established "cannot be
    /// reused directly … stays local" precedent (`crate::test_support`'s
    /// own module doc).
    fn synchronous_submitter() -> LayoutJobSubmitter {
        Arc::new(|compute, on_complete| {
            on_complete(compute());
            Box::new(NoopHandle)
        })
    }

    fn counting_submitter(count: Arc<AtomicUsize>) -> LayoutJobSubmitter {
        Arc::new(move |compute, on_complete| {
            count.fetch_add(1, Ordering::SeqCst);
            on_complete(compute());
            Box::new(NoopHandle)
        })
    }

    /// A `LayoutStore` test double — mirrors `crate::diagram_layout_controller`'s
    /// own local, identically-shaped fixture (that file's own doc: "cannot
    /// be reused directly … stays local").
    struct FakeLayoutStore {
        recovery_warning: Mutex<Option<String>>,
    }

    impl LayoutStore for FakeLayoutStore {
        fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError> {
            Ok(LayoutSnapshot::new())
        }

        fn save(&self, _snapshot: &LayoutSnapshot) -> Result<(), LayoutStoreError> {
            Ok(())
        }

        fn take_recovery_warning(&self) -> Option<String> {
            self.recovery_warning.lock().unwrap().take()
        }

        fn has_recovery_warning(&self) -> bool {
            self.recovery_warning.lock().unwrap().is_some()
        }
    }

    // --- diagram_layout_controller_for / diagram_table_model_for /
    // diagram_connector_model_for -------------------------------------------

    #[test]
    fn a_fresh_workspace_model_hands_out_no_diagram_tabs() {
        let mut model = qobject::WorkspaceModel::new();

        assert!(!model.pin_mut().diagram_layout_controller_for(0).is_valid());
        assert!(!model.pin_mut().diagram_table_model_for(0).is_valid());
        assert!(!model.pin_mut().diagram_connector_model_for(0).is_valid());
    }

    #[test]
    fn set_model_without_configure_diagram_layout_builds_no_diagram_tabs() {
        let mut model = qobject::WorkspaceModel::new();

        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);

        assert!(
            !model.pin_mut().diagram_layout_controller_for(0).is_valid(),
            "a WorkspaceModel never wired to a real LayoutJobSubmitter must degrade harmlessly, \
             not panic"
        );
    }

    #[test]
    fn configure_diagram_layout_then_set_model_builds_one_triple_per_schema() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());

        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);

        assert!(model.pin_mut().diagram_layout_controller_for(0).is_valid());
        assert!(model.pin_mut().diagram_table_model_for(0).is_valid());
        assert!(model.pin_mut().diagram_connector_model_for(0).is_valid());
        assert!(model.pin_mut().diagram_layout_controller_for(1).is_valid());
        assert!(
            !model.pin_mut().diagram_layout_controller_for(2).is_valid(),
            "only two schemas were imported"
        );
    }

    #[test]
    fn a_negative_schema_index_is_treated_the_same_as_out_of_range() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);

        assert!(!model.pin_mut().diagram_layout_controller_for(-1).is_valid());
        assert!(!model.pin_mut().diagram_table_model_for(-1).is_valid());
        assert!(!model.pin_mut().diagram_connector_model_for(-1).is_valid());
    }

    // --- has_diagram_tab ------------------------------------------------

    #[test]
    fn has_diagram_tab_is_false_before_any_configure_diagram_layout_call() {
        let mut model = qobject::WorkspaceModel::new();

        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);

        assert!(
            !model.has_diagram_tab(0),
            "qml/SchemaWorkspace.qml's own per-tab Loader relies on this to never instantiate \
             DiagramCanvas.qml with an invalid controller"
        );
    }

    #[test]
    fn has_diagram_tab_is_true_only_for_in_range_schemas_after_a_real_import() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());

        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);

        assert!(model.has_diagram_tab(0));
        assert!(model.has_diagram_tab(1));
        assert!(!model.has_diagram_tab(2));
        assert!(!model.has_diagram_tab(-1));
    }

    #[test]
    fn diagram_layout_controller_for_is_stable_across_calls_and_distinct_per_schema() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);

        let first_call = model.pin_mut().diagram_layout_controller_for(0);
        let second_call = model.pin_mut().diagram_layout_controller_for(0);
        assert_eq!(
            first_call, second_call,
            "the same schema's own controller must be the identical object on repeat calls -- \
             never re-created, so LayoutHistory/layout_snapshot survive a tab switch"
        );

        let other_schema = model.pin_mut().diagram_layout_controller_for(1);
        assert_ne!(
            first_call, other_schema,
            "different schemas must each get their own distinct controller"
        );
    }

    #[test]
    fn a_re_import_replaces_the_previous_diagram_tabs_wholesale() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);
        assert!(model.pin_mut().diagram_layout_controller_for(1).is_valid());

        model
            .pin_mut()
            .set_model(vec![schema_model("finance", &["invoices"])]);

        assert!(model.pin_mut().diagram_layout_controller_for(0).is_valid());
        assert!(
            !model.pin_mut().diagram_layout_controller_for(1).is_valid(),
            "the re-import only carried one schema"
        );
    }

    #[test]
    fn a_re_import_retires_the_previous_diagram_tabs_generation_instead_of_dropping_it() {
        // `WorkspaceModelRust::diagram_tabs_graveyard`'s own doc has the
        // full memory-safety rationale: a superseded generation is *moved*
        // into the graveyard, never dropped outright, so an already-mounted
        // `qml/DiagramCanvas.qml` instance that still holds a live,
        // `required property`-bound reference to a previous import's own
        // controller/model triple never has it destroyed out from under it
        // (a genuine use-after-free otherwise). This test proves the
        // structural half of that guarantee directly against the retained
        // private field (this test module is a descendant of the same
        // module `WorkspaceModelRust` is declared in, per ordinary Rust
        // privacy rules) — the runtime half (no crash on a real re-import
        // while a real Loader is active) is exactly what a use-after-free
        // would otherwise violate, which a safe-Rust unit test cannot
        // itself force or detect; this assertion is the closest positive,
        // white-box proof available that the mitigation's own mechanism
        // (retire, never drop-in-place) is actually wired in.
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());

        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);
        model
            .pin_mut()
            .set_model(vec![schema_model("finance", &["invoices"])]);

        // Two retired generations: the initial (empty) one `diagram_tabs`
        // started with, replaced by the first real import's own set_model
        // call, and the first import's own one-schema generation, replaced
        // by the second (the "re-import") — neither was ever dropped
        // outright, both are still sitting in the graveyard.
        assert_eq!(model.diagram_tabs_graveyard.len(), 2);
        assert!(model.diagram_tabs_graveyard[0].is_empty());
        assert_eq!(
            model.diagram_tabs_graveyard[1].len(),
            1,
            "the retired generation must still carry its own one schema's own real controller \
             triple, not an emptied stand-in"
        );
        // And the current, live generation is exactly the re-import's own
        // one schema — the graveyard holds the *old* generations
        // additionally, never in place of the current one.
        assert_eq!(model.diagram_tabs.len(), 1);
    }

    // --- diagram_layout_controller_has_recovery_warning ---------------------

    #[test]
    fn diagram_layout_controller_has_recovery_warning_peeks_at_the_right_schemas_own_controller() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);

        let store: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore {
            recovery_warning: Mutex::new(Some("layout.json was corrupt".to_string())),
        });
        model
            .pin_mut()
            .diagram_layout_controller_mut(1)
            .unwrap()
            .configure_layout_store(store);

        assert!(
            !model.diagram_layout_controller_has_recovery_warning(0),
            "schema 0's own controller was never configured with a store at all"
        );
        assert!(model.diagram_layout_controller_has_recovery_warning(1));

        // Non-consuming: a second peek still sees the same pending warning.
        assert!(model.diagram_layout_controller_has_recovery_warning(1));
    }

    #[test]
    fn diagram_layout_controller_has_recovery_warning_is_false_out_of_range() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);

        assert!(!model.diagram_layout_controller_has_recovery_warning(5));
        assert!(!model.diagram_layout_controller_has_recovery_warning(-1));
    }

    fn nested_schema() -> SchemaModel {
        let parent = Table::new(
            EntityId::new("tbl_employees").unwrap(),
            ObjectName::new("employees").unwrap(),
            None,
            false,
            vec![],
            vec![Constraint::new(
                EntityId::new("con_employees_pkey").unwrap(),
                ObjectName::new("employees_pkey").unwrap(),
                ConstraintKind::PrimaryKey {
                    columns: vec!["id".to_string()],
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![Index::new(
                EntityId::new("idx_employees_name").unwrap(),
                ObjectName::new("employees_name_idx").unwrap(),
                false,
                AccessMethod::new("btree").unwrap(),
                vec![IndexColumn::new(
                    ColumnOrExpression::Column("name".to_string()),
                    None,
                    None,
                    None,
                    None,
                )],
                vec![],
                false,
                None,
            )],
            vec![Trigger::new(
                EntityId::new("trg_employees_audit").unwrap(),
                ObjectName::new("employees_audit").unwrap(),
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                TriggerLevel::Row,
                Reference::new("hr.audit_fn", false).unwrap(),
                vec![],
                None,
                None,
                None,
                None,
                true,
                None,
                None,
            )],
            RowSecurity::new(false, false),
            vec![RlsPolicy::new(
                EntityId::new("rls_employees_self").unwrap(),
                ObjectName::new("employees_self").unwrap(),
                true,
                PolicyCommand::Select,
                vec![],
                Some("true".to_string()),
                None,
                None,
            )],
            None,
            None,
        );
        let partition = Table::new(
            EntityId::new("tbl_employees_p0").unwrap(),
            ObjectName::new("employees_p0").unwrap(),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            Some(PartitionMembership::new(
                Reference::new("hr.employees", false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        );
        SchemaModel::new(
            EntityId::new("sch_hr").unwrap(),
            ObjectName::new("hr").unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![parent, partition],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    fn sample_extension() -> Extension {
        Extension::new(
            EntityId::new("ext_pgcrypto").unwrap(),
            ObjectName::new("pgcrypto").unwrap(),
            ExtensionVersion::new("1.3").unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            None,
        )
    }

    #[test]
    fn nested_entity_names_lists_table_scoped_and_partition_occupants() {
        let schema = nested_schema();
        assert_eq!(
            nested_names(
                std::slice::from_ref(&schema),
                "hr",
                "employees",
                "constraint"
            ),
            vec!["employees_pkey".to_string()]
        );
        assert_eq!(
            nested_names(std::slice::from_ref(&schema), "hr", "employees", "index"),
            vec!["employees_name_idx".to_string()]
        );
        assert_eq!(
            nested_names(std::slice::from_ref(&schema), "hr", "employees", "trigger"),
            vec!["employees_audit".to_string()]
        );
        assert_eq!(
            nested_names(
                std::slice::from_ref(&schema),
                "hr",
                "employees",
                "rlsPolicy"
            ),
            vec!["employees_self".to_string()]
        );
        assert_eq!(
            nested_names(
                std::slice::from_ref(&schema),
                "hr",
                "employees",
                "partition"
            ),
            vec!["employees_p0".to_string()]
        );
        assert!(
            nested_names(std::slice::from_ref(&schema), "hr", "missing", "constraint").is_empty()
        );
    }

    #[test]
    fn nested_entity_names_invokable_matches_the_listing_helper() {
        let mut model = qobject::WorkspaceModel::new();
        model.pin_mut().set_model(vec![nested_schema()]);
        let names = model.nested_entity_names(
            &QString::from("hr"),
            &QString::from("employees"),
            &QString::from("constraint"),
        );
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn set_model_passes_retained_extensions_to_the_edit_session_binder() {
        let mut model = qobject::WorkspaceModel::new();
        let captured = Arc::new(Mutex::new(None));
        let captured_for_binder = Arc::clone(&captured);
        model
            .pin_mut()
            .configure_edit_session_binder(Arc::new(move |_schemas, extensions| {
                *captured_for_binder.lock().unwrap() = Some(extensions);
            }));
        model.pin_mut().set_extensions(vec![sample_extension()]);
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);

        let extensions = captured.lock().unwrap().take().expect("binder ran");
        assert_eq!(extensions.len(), 1);
        assert_eq!(extensions[0].name().as_str(), "pgcrypto");
        assert_eq!(model.extension_names().len(), 1);
    }

    #[test]
    fn clear_model_drops_retained_extensions() {
        let mut model = qobject::WorkspaceModel::new();
        model.pin_mut().set_extensions(vec![sample_extension()]);
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);
        model.pin_mut().clear_model();
        assert_eq!(model.extension_names().len(), 0);
    }

    #[test]
    fn place_new_nodes_only_touches_graphs_that_contain_the_added_ids() {
        let submits = Arc::new(AtomicUsize::new(0));
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(counting_submitter(Arc::clone(&submits)));
        let schemas = vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ];
        model.pin_mut().set_model(schemas.clone());
        let after_import = submits.load(Ordering::SeqCst);

        model
            .pin_mut()
            .place_new_nodes(&schemas, &[EntityId::new("tbl_hr_employees").unwrap()]);

        assert_eq!(
            submits.load(Ordering::SeqCst),
            after_import + 1,
            "only the schema whose graph contains the added id must re-place"
        );
    }

    fn tree_entity_texts(model: &qobject::WorkspaceModel) -> Vec<String> {
        (0..model.state.row_count())
            .filter_map(|index| {
                let row = model.state.row(index)?;
                (row.kind == crate::workspace_model_state::RowKind::Entity)
                    .then(|| row.text.clone())
            })
            .collect()
    }

    fn schema_name_strings(model: &qobject::WorkspaceModel) -> Vec<String> {
        model
            .schema_names()
            .iter()
            .map(|name| name.to_string())
            .collect()
    }

    #[test]
    fn apply_model_after_a_new_table_includes_it_in_the_tree() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);
        model.pin_mut().apply_model(
            vec![schema_model("hr", &["employees", "contractors"])],
            Vec::new(),
            &[],
        );

        let entities = tree_entity_texts(&model);
        assert!(
            entities.contains(&"employees".to_string()),
            "pre-edit table must remain, got {entities:?}"
        );
        assert!(
            entities.contains(&"contractors".to_string()),
            "confirmed table must appear in the tree, got {entities:?}"
        );
        assert_eq!(schema_name_strings(&model), vec!["hr".to_string()]);
    }

    #[test]
    fn apply_model_after_a_new_schema_builds_a_diagram_tab() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees"])]);
        assert!(model.has_diagram_tab(0));
        assert!(!model.has_diagram_tab(1));

        model.pin_mut().apply_model(
            vec![
                schema_model("hr", &["employees"]),
                schema_model("analytics", &[]),
            ],
            Vec::new(),
            &[],
        );

        assert_eq!(
            schema_name_strings(&model),
            vec!["hr".to_string(), "analytics".to_string()]
        );
        assert!(
            model.has_diagram_tab(0),
            "existing schema tab must survive apply_model"
        );
        assert!(
            model.has_diagram_tab(1),
            "a newly created schema must get a diagram tab"
        );
    }

    #[test]
    fn apply_model_drops_a_deleted_entity_from_the_tree() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .set_model(vec![schema_model("hr", &["employees", "contractors"])]);
        model
            .pin_mut()
            .apply_model(vec![schema_model("hr", &["employees"])], Vec::new(), &[]);

        let entities = tree_entity_texts(&model);
        assert!(entities.contains(&"employees".to_string()));
        assert!(
            !entities.contains(&"contractors".to_string()),
            "deleted table must leave the tree, got {entities:?}"
        );
    }

    #[test]
    fn editing_locked_is_false_until_set_and_clears() {
        let mut model = qobject::WorkspaceModel::new();
        assert!(!*model.editing_locked(), "editing starts unlocked");
        model.pin_mut().set_editing_locked(true);
        assert!(*model.editing_locked());
        model.pin_mut().set_editing_locked(false);
        assert!(!*model.editing_locked());
    }

    #[test]
    fn apply_model_only_places_graphs_that_contain_the_added_ids() {
        let submits = Arc::new(AtomicUsize::new(0));
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(counting_submitter(Arc::clone(&submits)));
        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);
        let after_import = submits.load(Ordering::SeqCst);

        model.pin_mut().apply_model(
            vec![
                schema_model("hr", &["employees", "contractors"]),
                schema_model("sales", &["orders"]),
            ],
            Vec::new(),
            &[EntityId::new("tbl_hr_contractors").unwrap()],
        );

        assert_eq!(
            submits.load(Ordering::SeqCst),
            after_import + 1,
            "only the schema whose graph contains the added id must re-place"
        );
    }

    #[test]
    fn apply_model_with_no_added_ids_does_not_re_place_existing_tabs() {
        let submits = Arc::new(AtomicUsize::new(0));
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(counting_submitter(Arc::clone(&submits)));
        let schemas = vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ];
        model.pin_mut().set_model(schemas.clone());
        let after_import = submits.load(Ordering::SeqCst);

        model.pin_mut().apply_model(schemas, Vec::new(), &[]);

        assert_eq!(
            submits.load(Ordering::SeqCst),
            after_import,
            "a confirm that adds no diagram nodes must not cancel in-flight layout"
        );
    }

    #[test]
    fn apply_model_retires_a_deleted_schema_tab() {
        let mut model = qobject::WorkspaceModel::new();
        model
            .pin_mut()
            .configure_diagram_layout(synchronous_submitter());
        model.pin_mut().set_model(vec![
            schema_model("hr", &["employees"]),
            schema_model("sales", &["orders"]),
        ]);
        assert!(model.has_diagram_tab(0));
        assert!(model.has_diagram_tab(1));

        model
            .pin_mut()
            .apply_model(vec![schema_model("hr", &["employees"])], Vec::new(), &[]);

        assert!(model.has_diagram_tab(0));
        assert!(
            !model.has_diagram_tab(1),
            "deleted schema must retire its diagram tab"
        );
        assert_eq!(schema_name_strings(&model), vec!["hr".to_string()]);
    }
}
