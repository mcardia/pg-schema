//! The `cxx-qt` bridge for the diagram canvas's table-node list model
//! (`specs/diagram-layout/tasks.md` task 19): a `QAbstractListModel`
//! exposing one row per placed table/view/materialized-view node
//! (`crate::diagram_canvas_state::TableNodeRow`) — `crates/ui/qml/
//! DiagramCanvas.qml`'s own `Repeater` binds to this model to render one
//! `Rectangle` per node at its computed `x`/`y`. Mirrors
//! `crate::definitions_model`'s established `QAbstractListModel` bridge
//! pattern and its "Sequencing row-change calls" doc exactly — this file is
//! intentionally thin: it converts boundary types and sequences
//! `QAbstractItemModel` row-change calls around
//! [`qobject::DiagramTableModel::set_rows`]'s wholesale content
//! replacement, delegating every real decision to
//! [`crate::diagram_canvas_state::TableNodeModelState`].
//!
//! ## `QAbstractListModel` base reused, not redeclared
//!
//! `type QAbstractListModel = crate::definitions_model::qobject::QAbstractListModel;`
//! below reuses the exact same base-class binding `crate::workspace_model`
//! already established for the identical reason: a second, independent
//! `#[qobject] type QAbstractListModel;` declaration in a second
//! `#[cxx_qt::bridge]` module generates identically-named FFI glue symbols
//! for the same C++ class, producing a real linker failure (`mold: error:
//! duplicate symbol: cxx_qt_ffi_QAbstractListModel_upcastPtr`) —
//! `crate::workspace_model`'s own module doc has the full, live-confirmed
//! investigation; this file applies the same fix rather than rediscovering
//! it.
//!
//! ## No `configure()` step
//!
//! Like `crate::workspace_model::qobject::WorkspaceModel`, this model needs
//! no adapter/port injected at all: [`crate::diagram_canvas_state::TableNodeModelState`]
//! starts with no rows and no dependency on any driven adapter.
//! `DiagramTableModelRust` derives `Default` and is immediately safe to use
//! the moment `new()` returns.
//!
//! ## The hand-off: how a computed layout's real rows reach this bridge
//!
//! [`qobject::DiagramTableModel::set_rows`] is a plain Rust method, never a
//! `#[qinvokable]` — `Vec<TableNodeRow>` is not a QML-representable type,
//! mirroring `crate::workspace_model::qobject::WorkspaceModel::set_model`'s
//! identical shape. The one real caller is
//! `crate::diagram_layout_controller::qobject::DiagramLayoutController::load_graph`'s
//! own `on_outcome` closure, reaching this bridge through its own
//! `CxxQtThread<DiagramTableModel>` handle obtained at configure-time — see
//! that module's own doc for the full hand-off mechanism, which mirrors
//! `crate::import_wizard`'s "The hand-off" section applied to a second
//! sibling model.
//!
//! ## Task 21: progressive reveal
//!
//! [`set_rows`](qobject::DiagramTableModel::set_rows) no longer exposes
//! every row it is handed immediately — `crate::diagram_canvas_state`'s own
//! "Task 21" module-doc section has the full design and investigation.
//! [`qobject::DiagramTableModel::reveal_more`] (QML: `revealMore()`), a
//! genuine `#[qinvokable]` this time (unlike `set_rows`, which stays a
//! plain Rust method for the same "`Vec<TableNodeRow>` is not
//! QML-representable" reason as before), grows the exposed window one
//! batch at a time through a real `beginInsertRows`/`endInsertRows` pair —
//! never a second reset — so already-instantiated delegates are never torn
//! down and rebuilt.

use std::pin::Pin;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        /// Reused from `crate::definitions_model`'s own bridge module — see
        /// this file's own module doc, "`QAbstractListModel` base reused,
        /// not redeclared".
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
    }

    extern "RustQt" {
        /// The diagram canvas's table-node list model: rows are computed
        /// node placements (`crate::diagram_canvas_state::TableNodeRow`).
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        type DiagramTableModel = super::DiagramTableModelRust;
    }

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` —
    // `crate::diagram_layout_controller`'s own `configure` obtains this
    // model's own `CxxQtThread` handle to reach it from off-thread.
    impl cxx_qt::Threading for DiagramTableModel {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new instance on the heap — see
        /// `crate::definitions_model`'s identical `definitions_model_new`
        /// for the full rationale.
        #[cxx_name = "make_unique"]
        fn diagram_table_model_new() -> UniquePtr<DiagramTableModel>;
    }

    unsafe extern "RustQt" {
        /// Inherited from `QAbstractListModel` — [`set_rows`] always
        /// replaces every row wholesale, so only the reset pair is ever
        /// used here, mirroring `crate::workspace_model`'s identical
        /// choice.
        ///
        /// # Safety
        ///
        /// Every `beginResetModel` call here is matched by exactly one
        /// `endResetModel` before the method returns.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut DiagramTableModel>);
        /// # Safety
        ///
        /// Only called after a matching `begin_reset_model`.
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut DiagramTableModel>);

        /// Inherited from `QAbstractListModel` — task 21's own
        /// [`reveal_more`] uses this pair (never a reset) to grow the
        /// exposed row window without disturbing already-instantiated
        /// delegates, per `crate::diagram_canvas_state`'s own "Task 21"
        /// module-doc section.
        ///
        /// # Safety
        ///
        /// Every `beginInsertRows` call here is matched by exactly one
        /// `endInsertRows` before the method returns.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut DiagramTableModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        /// # Safety
        ///
        /// Only called after a matching `begin_insert_rows`.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut DiagramTableModel>);
    }

    extern "RustQt" {
        /// `QAbstractListModel` override: maps role ints to the
        /// QML-visible role names `crates/ui/qml/DiagramCanvas.qml`'s
        /// delegate binds to (`model.nodeId`, `model.label`, ...).
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &DiagramTableModel) -> QHash_i32_QByteArray;

        /// `QAbstractListModel` override: the row count.
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &DiagramTableModel, parent: &QModelIndex) -> i32;

        /// `QAbstractListModel` override: the value for `index`'s row under
        /// `role`.
        #[qinvokable]
        #[cxx_override]
        fn data(self: &DiagramTableModel, index: &QModelIndex, role: i32) -> QVariant;

        /// Task 21's own progressive reveal (`crate::diagram_canvas_state`'s
        /// own "Task 21" module-doc section): reveals the next batch of
        /// already-computed, not-yet-exposed rows, if any remain.
        /// `crates/ui/qml/DiagramCanvas.qml`'s own `revealTimer` calls this
        /// repeatedly, at a bounded cadence, until it returns `false`.
        #[cxx_name = "revealMore"]
        #[qinvokable]
        fn reveal_more(self: Pin<&mut DiagramTableModel>) -> bool;
    }
}

use cxx_qt::CxxQtType;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QByteArray, QHash, QModelIndex, QString, QVariant};

use crate::diagram_canvas_state::{TableNodeModelState, TableNodeRow};

// `DiagramTableModel`'s declared `#[base = QAbstractListModel]` only gets
// cxx-qt-gen's auto-generated `Upcast<QAbstractListModel>` — reaching the
// universal `cxx_qt::QObject` root needs one more hop, exactly
// `crate::definitions_model`'s own identical comment on
// `impl_transitive_cast!` explains in full.
cxx_qt::impl_transitive_cast!(
    qobject::DiagramTableModel,
    qobject::QAbstractListModel,
    cxx_qt::QObject
);

/// Role ints this model exposes, starting at `Qt::UserRole` (256) — mirrors
/// `crate::definitions_model`'s own `role` module and its identical
/// rationale.
mod role {
    pub(super) const NODE_ID: i32 = 256;
    pub(super) const LABEL: i32 = 257;
    pub(super) const X: i32 = 258;
    pub(super) const Y: i32 = 259;
    pub(super) const WIDTH: i32 = 260;
    pub(super) const HEIGHT: i32 = 261;
}

/// The backing Rust struct for [`qobject::DiagramTableModel`]. See the
/// module doc's "No `configure()` step" section for why this is
/// unconditionally `Default`-constructible and immediately usable.
#[derive(Default)]
pub struct DiagramTableModelRust {
    state: TableNodeModelState,
}

impl qobject::DiagramTableModel {
    /// Constructs a new instance on the heap — see the module doc's "No
    /// `configure()` step" section.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::diagram_table_model_new()
    }

    /// Replaces every row wholesale — module doc's "The hand-off" section.
    /// Plain Rust method, never `#[qinvokable]`.
    pub fn set_rows(mut self: Pin<&mut Self>, rows: Vec<TableNodeRow>) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.set_rows(rows);
        unsafe {
            self.as_mut().end_reset_model();
        }
    }

    pub fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut roles = QHash::<cxx_qt_lib::QHashPair_i32_QByteArray>::default();
        roles.insert(role::NODE_ID, QByteArray::from("nodeId"));
        roles.insert(role::LABEL, QByteArray::from("label"));
        roles.insert(role::X, QByteArray::from("x"));
        roles.insert(role::Y, QByteArray::from("y"));
        roles.insert(role::WIDTH, QByteArray::from("width"));
        roles.insert(role::HEIGHT, QByteArray::from("height"));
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
            role::NODE_ID => QVariant::from(&QString::from(&row.node_id)),
            role::LABEL => QVariant::from(&QString::from(&row.label)),
            role::X => QVariant::from(&row.x),
            role::Y => QVariant::from(&row.y),
            role::WIDTH => QVariant::from(&row.width),
            role::HEIGHT => QVariant::from(&row.height),
            _ => QVariant::default(),
        }
    }

    /// Task 21's own progressive reveal — see this file's own module doc,
    /// "Task 21", and `crate::diagram_canvas_state`'s own "Task 21" section
    /// for the full design. `begin_insert_rows` is called *before*
    /// `state.advance_reveal` mutates anything (`QAbstractItemModel`'s own
    /// bracketing contract, `crate::definitions_model`'s own "Sequencing
    /// row-change calls" section — the identical discipline applied here),
    /// using the range [`crate::diagram_canvas_state::TableNodeModelState::next_reveal_range`]
    /// already computed read-only.
    pub fn reveal_more(mut self: Pin<&mut Self>) -> bool {
        let Some((first, last)) = self.state.next_reveal_range() else {
            return false;
        };
        unsafe {
            self.as_mut()
                .begin_insert_rows(&QModelIndex::default(), first as i32, last as i32);
        }
        self.as_mut().rust_mut().state.advance_reveal(last);
        unsafe {
            self.as_mut().end_insert_rows();
        }
        true
    }
}
