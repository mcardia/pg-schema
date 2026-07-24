//! The `cxx-qt` bridge for the diagram canvas's layout controller
//! (`specs/diagram-layout/tasks.md` task 19): the one real consumer of
//! `crate::diagram_canvas_state::submit_layout_job` — given a
//! [`LayoutGraph`], submits it for off-thread computation and, once the
//! result is ready, marshals it onto the Qt thread to populate the sibling
//! `crate::diagram_table_model::qobject::DiagramTableModel`/
//! `crate::diagram_connector_model::qobject::DiagramConnectorModel`
//! bridges. Mirrors `crate::import_wizard`'s own "Thread marshaling"
//! discipline verbatim: every completion closure below is built around a
//! `CxxQtThread` obtained ahead of time, and does nothing off the Qt thread
//! but `queue(...)` — no property mutation, no signal emission on whatever
//! thread a closure itself runs on.
//!
//! This QObject owns no row data itself (no `#[base = QAbstractListModel]`,
//! no qproperties) — it is pure orchestration, the same shape
//! `crate::import_wizard::qobject::ImportWizardBridge` already establishes
//! for "a controller that reaches a *different*, sibling data-model
//! QObject" (there, `crate::workspace_model::qobject::WorkspaceModel`; here,
//! two sibling list models at once).
//!
//! ## Why this bridge exists at all, rather than folding `load_graph` into
//! ## one of the two list-model bridges
//!
//! A single layout computation must populate *both* sibling models
//! together (one set of table rows, one set of connector rows, from the
//! same [`LayoutGraph`]) — putting `load_graph` on either
//! `DiagramTableModel` or `DiagramConnectorModel` directly would make that
//! model responsible for reaching its sibling, an asymmetry with no
//! principled way to pick which one owns it. A small, dedicated controller
//! with no data of its own avoids that asymmetry, and gives task 20/21/22 a
//! natural home for whatever further layout-triggering invokables they add
//! (a live-drag re-route, a viewport query, a layout-mode toggle) without
//! overloading either list model's own, narrower `QAbstractListModel`
//! contract.
//!
//! ## Crate-boundary wiring — see `crate::diagram_canvas_state`'s own doc
//!
//! [`configure`](qobject::DiagramLayoutController::configure) takes a
//! [`LayoutJobSubmitter`] rather than naming
//! `crate::layout_jobs::LayoutJobRunner` (an `app`-crate type this crate
//! cannot depend on without a Cargo cycle) — see
//! `crate::diagram_canvas_state`'s own module doc, "Wiring `LayoutJobRunner`
//! in", for the full crate-boundary design fork. `crates/app`'s own
//! composition-root code is the real caller: it wraps its
//! `Arc<crate::layout_jobs::LayoutJobRunner>` into this exact closure shape
//! and hands it here, alongside this bridge's two sibling models' own
//! `CxxQtThread` handles (`some_model.pin_mut().qt_thread()`,
//! `crate::definitions_model`'s own precedent for obtaining one ahead of a
//! fire-and-forget call).
//!
//! ## Supersede semantics — a later `load_graph` cancels an earlier one
//!
//! Mirrors the *structure* of `crate::import_wizard::ImportWizardBridgeRust`'s
//! own `discover_handle`/`import_handle` fields — an `Option<Box<dyn
//! CancellationHandle>>` tracking the most recent in-flight attempt — not
//! its exact behavior: `import_wizard.rs`'s own `discover_schemas`/
//! `start_import` overwrite their handle field wholesale on a second call,
//! without invoking `.cancel()` on the outgoing handle first (stale-result
//! suppression there comes from a separate mechanism,
//! `ImportWizardState::invalidate_discover_attempt`'s token invalidation).
//! [`load_graph`](qobject::DiagramLayoutController::load_graph) below is
//! stricter: it explicitly calls `previous.cancel()` on the outgoing job
//! before submitting the new one. At most one layout job's result is ever
//! wanted at a time — `crates/app/src/layout_jobs.rs`'s own "Cancellation
//! policy" section already documents that cancelling a handle this way
//! suppresses *delivery* of the stale result (never applying a superseded
//! `DiagramLayoutOutcome` over a newer one), even though the stale
//! computation itself may keep running to completion on its own
//! blocking-pool thread. This specific cancel-on-supersede path has no
//! dedicated test of its own yet: `load_graph` has no live caller until
//! `specs/diagram-layout/tasks.md` tasks 22/23 wire one up, matching this
//! project's own precedent for deferring a test until a real caller exists
//! (`crates/app/src/layout_jobs.rs`'s own `LayoutJobRunner`, accepted
//! untested at task 18 on the same basis) — this section documents the
//! *intended* behavior this code implements, not a behavior already proven
//! end-to-end today.

use std::pin::Pin;

use cxx_qt::{CxxQtThread, CxxQtType};
use pg_schema_core::layout::LayoutGraph;
use pg_schema_core::ports::CancellationHandle;

use crate::diagram_canvas_state::{DiagramLayoutOutcome, LayoutJobSubmitter, submit_layout_job};
use crate::diagram_connector_model::qobject::DiagramConnectorModel;
use crate::diagram_table_model::qobject::DiagramTableModel;

#[cxx_qt::bridge]
pub mod qobject {
    extern "RustQt" {
        /// The diagram canvas's layout controller: given a `LayoutGraph`,
        /// submits it for off-thread placement + routing and applies the
        /// real, computed result to the sibling table/connector models when
        /// ready. See the module doc for the full contract.
        #[qobject]
        #[qml_element]
        type DiagramLayoutController = super::DiagramLayoutControllerRust;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new, unconfigured `DiagramLayoutController` on the
        /// heap — see `crate::definitions_model`'s identical
        /// `definitions_model_new` for the full rationale. No `#[base]` is
        /// declared on this type, mirroring
        /// `crate::import_wizard::qobject::ImportWizardBridge`'s identical
        /// shape (a pure controller, not itself a `QAbstractListModel`).
        #[cxx_name = "make_unique"]
        fn diagram_layout_controller_new() -> UniquePtr<DiagramLayoutController>;
    }
}

/// The backing Rust struct for [`qobject::DiagramLayoutController`]. `submit`
/// is `None` until [`qobject::DiagramLayoutController::configure`] runs —
/// mirrors `crate::definitions_model::DefinitionsModelRust`'s identical
/// "Configuring before use" pattern. `table_thread`/`connector_thread` are
/// boxed for the same reason `crate::import_wizard::ImportWizardBridgeRust::workspace_model_thread`
/// is: a bare `CxxQtThread<T>` field makes the whole containing struct
/// `!Unpin` (that file's own doc has the full, live-confirmed rationale),
/// which would break every `Pin<&mut Self>`-based mutation elsewhere in
/// this file's own `impl` block. `current_job` backs the module doc's
/// "Supersede semantics" section.
#[derive(Default)]
pub struct DiagramLayoutControllerRust {
    submit: Option<LayoutJobSubmitter>,
    table_thread: Option<Box<CxxQtThread<DiagramTableModel>>>,
    connector_thread: Option<Box<CxxQtThread<DiagramConnectorModel>>>,
    current_job: Option<Box<dyn CancellationHandle>>,
}

impl qobject::DiagramLayoutController {
    /// Constructs a new, unconfigured instance on the heap — see
    /// `crate::definitions_model::qobject::DefinitionsModel::new`'s
    /// identical doc for the full rationale.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::diagram_layout_controller_new()
    }

    /// Wires this controller to `submit` (module doc's "Crate-boundary
    /// wiring" section) and the two sibling models' own `CxxQtThread`
    /// handles. Plain Rust method, never exposed to QML — see
    /// `crate::definitions_model`'s "Configuring before use" section; the
    /// same rationale applies here.
    pub fn configure(
        self: Pin<&mut Self>,
        submit: LayoutJobSubmitter,
        table_thread: CxxQtThread<DiagramTableModel>,
        connector_thread: CxxQtThread<DiagramConnectorModel>,
    ) {
        let mut rust_mut = self.rust_mut();
        rust_mut.submit = Some(submit);
        rust_mut.table_thread = Some(Box::new(table_thread));
        rust_mut.connector_thread = Some(Box::new(connector_thread));
    }

    /// Submits `graph` for off-thread placement + routing
    /// (`crate::diagram_canvas_state::submit_layout_job`) and, once the
    /// real result is ready, queues it onto both sibling models
    /// (module doc's own top section). Cancels a still-running previous job
    /// first (module doc's "Supersede semantics" section). Plain Rust
    /// method, never `#[qinvokable]` — `LayoutGraph` is not a
    /// QML-representable type, mirroring
    /// `crate::workspace_model::qobject::WorkspaceModel::set_model`'s
    /// identical shape. Panics if [`Self::configure`] has not run yet — the
    /// same "programming error caught immediately in development"
    /// invariant `crate::definitions_model`'s own module doc documents for
    /// its identical `state()` guard.
    pub fn load_graph(mut self: Pin<&mut Self>, graph: LayoutGraph) {
        if let Some(previous) = self.as_mut().rust_mut().current_job.take() {
            previous.cancel();
        }

        let table_thread = self
            .table_thread
            .as_deref()
            .expect("DiagramLayoutController::configure must be called before use")
            .clone();
        let connector_thread = self
            .connector_thread
            .as_deref()
            .expect("DiagramLayoutController::configure must be called before use")
            .clone();
        let submit = self
            .submit
            .as_ref()
            .expect("DiagramLayoutController::configure must be called before use")
            .clone();

        let handle = submit_layout_job(
            &submit,
            graph,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    model.as_mut().set_rows(tables);
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        model.as_mut().set_rows(connectors);
                    });
            }),
        );

        self.as_mut().rust_mut().current_job = Some(handle);
    }
}
