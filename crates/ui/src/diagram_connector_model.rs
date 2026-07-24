//! The `cxx-qt` bridge for the diagram canvas's connector-route list model
//! (`specs/diagram-layout/tasks.md` task 19): a `QAbstractListModel`
//! exposing one row per routed FK connector
//! (`crate::diagram_canvas_state::ConnectorRow`) — `crates/ui/qml/
//! DiagramCanvas.qml`'s own `Repeater` binds to this model to render one Qt
//! Quick `Shape`/`ShapePath`/`PathPolyline` per connector, per
//! `docs/standards/QT-QML.md`'s own component-palette mandate: "Qt Quick
//! Shapes for vector geometry (relationship edges in the diagram,
//! FR-003/FR-004)". Mirrors `crate::diagram_table_model`'s own bridge shape
//! and rationale exactly (see that file's own module doc for the
//! `QAbstractListModel`-base-reuse and "No `configure()` step"/"The
//! hand-off" sections, which apply here unchanged) — this file's own
//! addition is [`role::POINTS`]'s encoding, documented below.
//!
//! ## Encoding a connector's polyline for `PathPolyline.path`
//!
//! `crate::diagram_canvas_state::ConnectorRow::points` is a plain
//! `Vec<(f64, f64)>` (this crate's own UI-local row shape, decoupled from
//! `pg_schema_core::layout::Point` the same way every other row type in
//! this crate re-shapes its own core data — `crate::workspace_model_state::
//! TreeRow` never reuses `pg_schema_core::model::Table` fields verbatim
//! either). Qt Quick's `PathPolyline.path` property is declared `list<point>`
//! in QML; the boundary type that reaches it here is a `QVariant` wrapping a
//! `QList<QVariant>`, each element itself a `QVariant` built from a
//! `cxx_qt_lib::QPointF` (`cxx-qt-lib` 0.9.1 has no direct `QVariant::from(&QList<QPointF>)`
//! conversion — only `QPointF` and `QList<QVariant>`/`QVariantList` each
//! convert to `QVariant` individually, confirmed against `cxx-qt-lib`'s own
//! `impl_qvariant_value!` call list, `src/core/qvariant/mod.rs`) — QML's own
//! meta-type machinery unwraps a `QVariantList` role value into a plain JS
//! array, and each `QPointF`-backed element into a `point` value, so
//! `PathPolyline { path: model.points }` (`crates/ui/qml/DiagramCanvas.qml`)
//! binds directly, with no JavaScript construction on the QML side —
//! keeping the geometry-shaping work in Rust, per
//! `docs/standards/QT-QML.md`'s "declarative bindings over imperative
//! JavaScript" rule, rather than building the point array with a `for`
//! loop in QML.
//!
//! ## Task 21: progressive reveal
//!
//! Mirrors `crate::diagram_table_model`'s own "Task 21" section exactly —
//! [`qobject::DiagramConnectorModel::reveal_more`] (QML: `revealMore()`)
//! grows the exposed row window one batch at a time through a real
//! `beginInsertRows`/`endInsertRows` pair, never a second reset. See
//! `crate::diagram_canvas_state`'s own "Task 21" module-doc section for the
//! full design and investigation, including why connector delegates get
//! this progressive-*reveal* treatment but not the sibling table model's
//! own viewport-*culling* one.

use std::pin::Pin;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        /// Reused from `crate::definitions_model`'s own bridge module —
        /// `crate::diagram_table_model`'s own module doc has the full,
        /// live-confirmed link-failure rationale for why every additional
        /// `QAbstractListModel`-based bridge in this crate must reuse this
        /// one binding rather than redeclaring it.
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

        include!("cxx-qt-lib/qpointf.h");
        type QPointF = cxx_qt_lib::QPointF;

        include!("cxx-qt-lib/core/qlist/qlist_QVariant.h");
        /// `QList<QVariant>` (`QVariantList`) from `cxx-qt-lib` — this
        /// file's own module doc, "Encoding a connector's polyline".
        type QList_QVariant = cxx_qt_lib::QList<QVariant>;
    }

    extern "RustQt" {
        /// The diagram canvas's connector-route list model: rows are
        /// computed connector routes (`crate::diagram_canvas_state::ConnectorRow`).
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        type DiagramConnectorModel = super::DiagramConnectorModelRust;
    }

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` —
    // `crate::diagram_layout_controller`'s own `configure` obtains this
    // model's own `CxxQtThread` handle to reach it from off-thread.
    impl cxx_qt::Threading for DiagramConnectorModel {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new instance on the heap — see
        /// `crate::definitions_model`'s identical `definitions_model_new`
        /// for the full rationale.
        #[cxx_name = "make_unique"]
        fn diagram_connector_model_new() -> UniquePtr<DiagramConnectorModel>;
    }

    unsafe extern "RustQt" {
        /// Inherited from `QAbstractListModel` — [`set_rows`] always
        /// replaces every row wholesale, mirroring
        /// `crate::diagram_table_model`'s identical choice.
        ///
        /// # Safety
        ///
        /// Every `beginResetModel` call here is matched by exactly one
        /// `endResetModel` before the method returns.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut DiagramConnectorModel>);
        /// # Safety
        ///
        /// Only called after a matching `begin_reset_model`.
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut DiagramConnectorModel>);

        /// Inherited from `QAbstractListModel` — task 21's own
        /// [`reveal_more`] uses this pair (never a reset) to grow the
        /// exposed row window without disturbing already-instantiated
        /// delegates, mirroring `crate::diagram_table_model`'s identical
        /// choice.
        ///
        /// # Safety
        ///
        /// Every `beginInsertRows` call here is matched by exactly one
        /// `endInsertRows` before the method returns.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut DiagramConnectorModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        /// # Safety
        ///
        /// Only called after a matching `begin_insert_rows`.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut DiagramConnectorModel>);
    }

    extern "RustQt" {
        /// `QAbstractListModel` override: maps role ints to the
        /// QML-visible role names `crates/ui/qml/DiagramCanvas.qml`'s
        /// delegate binds to (`model.sourceId`, `model.points`, ...).
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &DiagramConnectorModel) -> QHash_i32_QByteArray;

        /// `QAbstractListModel` override: the row count.
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &DiagramConnectorModel, parent: &QModelIndex) -> i32;

        /// `QAbstractListModel` override: the value for `index`'s row under
        /// `role`.
        #[qinvokable]
        #[cxx_override]
        fn data(self: &DiagramConnectorModel, index: &QModelIndex, role: i32) -> QVariant;

        /// Task 21's own progressive reveal — mirrors
        /// `crate::diagram_table_model::qobject::DiagramTableModel::reveal_more`
        /// exactly; see that method's own doc.
        #[cxx_name = "revealMore"]
        #[qinvokable]
        fn reveal_more(self: Pin<&mut DiagramConnectorModel>) -> bool;
    }
}

use cxx_qt::CxxQtType;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QByteArray, QHash, QModelIndex, QPointF, QString, QVariant};

use crate::diagram_canvas_state::{ConnectorModelState, ConnectorRow};

// `DiagramConnectorModel`'s declared `#[base = QAbstractListModel]` only
// gets cxx-qt-gen's auto-generated `Upcast<QAbstractListModel>` — reaching
// the universal `cxx_qt::QObject` root needs one more hop, exactly
// `crate::definitions_model`'s own identical comment on
// `impl_transitive_cast!` explains in full.
cxx_qt::impl_transitive_cast!(
    qobject::DiagramConnectorModel,
    qobject::QAbstractListModel,
    cxx_qt::QObject
);

/// Role ints this model exposes, starting at `Qt::UserRole` (256) — mirrors
/// `crate::definitions_model`'s own `role` module and its identical
/// rationale.
mod role {
    pub(super) const SOURCE_ID: i32 = 256;
    pub(super) const TARGET_ID: i32 = 257;
    pub(super) const POINTS: i32 = 258;
    pub(super) const FALLBACK: i32 = 259;
}

/// Converts one connector's own `(x, y)` polyline into the boundary shape
/// `PathPolyline.path` expects — this file's own module doc, "Encoding a
/// connector's polyline".
fn points_to_qvariant(points: &[(f64, f64)]) -> QVariant {
    let mut list = qobject::QList_QVariant::default();
    for &(x, y) in points {
        list.append(QVariant::from(&QPointF::new(x, y)));
    }
    QVariant::from(&list)
}

/// The backing Rust struct for [`qobject::DiagramConnectorModel`]. See
/// `crate::diagram_table_model`'s own module doc, "No `configure()` step",
/// for why this is unconditionally `Default`-constructible and immediately
/// usable.
#[derive(Default)]
pub struct DiagramConnectorModelRust {
    state: ConnectorModelState,
}

impl qobject::DiagramConnectorModel {
    /// Constructs a new instance on the heap — see
    /// `crate::diagram_table_model`'s own module doc, "No `configure()`
    /// step".
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::diagram_connector_model_new()
    }

    /// Replaces every row wholesale — `crate::diagram_table_model`'s own
    /// "The hand-off" section applies identically here. Plain Rust method,
    /// never `#[qinvokable]`.
    pub fn set_rows(mut self: Pin<&mut Self>, rows: Vec<ConnectorRow>) {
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
        roles.insert(role::SOURCE_ID, QByteArray::from("sourceId"));
        roles.insert(role::TARGET_ID, QByteArray::from("targetId"));
        roles.insert(role::POINTS, QByteArray::from("points"));
        roles.insert(role::FALLBACK, QByteArray::from("fallback"));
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
            role::SOURCE_ID => QVariant::from(&QString::from(&row.source_id)),
            role::TARGET_ID => QVariant::from(&QString::from(&row.target_id)),
            role::POINTS => points_to_qvariant(&row.points),
            role::FALLBACK => QVariant::from(&row.fallback),
            _ => QVariant::default(),
        }
    }

    /// Task 21's own progressive reveal — mirrors
    /// `crate::diagram_table_model::qobject::DiagramTableModel::reveal_more`
    /// exactly; see that method's own doc for the full bracketing
    /// rationale.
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
