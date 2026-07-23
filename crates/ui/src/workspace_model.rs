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
//! ## No `configure()` step
//!
//! Unlike every other bridge in this crate (`DefinitionsModel`,
//! `ConnectionManagerBridge`, `ImportWizardBridge`), this one needs no
//! adapter/port injected at all — `WorkspaceModelState` starts with no
//! model and no dependency on any driven adapter, exactly the same shape
//! `crate::undo_bridge::UndoHistoryBridge`'s own "No `configure()` step"
//! section already documents for the identical reason. `WorkspaceModelRust`
//! derives `Default` and is immediately safe to use the moment `new()`
//! returns — no `state()`-style `.expect(...)` panic guard exists anywhere
//! in this file, because there is no unconfigured state to guard against.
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
        type WorkspaceModel = super::WorkspaceModelRust;

        /// Toggles the expanded/collapsed state of the schema at
        /// `schema_index` (`crate::workspace_model_state`'s own row
        /// numbering) — spec.md's "collapsible per schema". A no-op for an
        /// out-of-range index.
        #[cxx_name = "toggleSchema"]
        #[qinvokable]
        fn toggle_schema(self: Pin<&mut WorkspaceModel>, schema_index: i32);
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
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QByteArray, QHash, QModelIndex, QString, QVariant};

use pg_schema_core::model::SchemaModel;

use crate::workspace_model_state::WorkspaceModelState;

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
}

/// The backing Rust struct for [`qobject::WorkspaceModel`]. See the module
/// doc's "No `configure()` step" section for why this is unconditionally
/// `Default`-constructible and immediately usable.
#[derive(Default)]
pub struct WorkspaceModelRust {
    state: WorkspaceModelState,
    has_model: bool,
    schema_names: qobject::QList_QString,
}

impl qobject::WorkspaceModel {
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
            _ => QVariant::default(),
        }
    }
}
