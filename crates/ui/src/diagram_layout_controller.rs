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
//!
//! ## Task 20: per-table drag with live re-route
//!
//! `specs/diagram-layout/tasks.md` task 20 ("pan/zoom/drag interaction with
//! live re-route") adds two more invokables on top of the `load_graph` hand-
//! off above: [`qobject::DiagramLayoutController::drag_table`] (`dragTable`
//! in QML) — called repeatedly while the user drags a table, live — and
//! [`qobject::DiagramLayoutController::commit_table_drag`] (`commitTableDrag`)
//! — called exactly once, on release, with the drag's own final position.
//! Both are genuine `#[qinvokable]`s (unlike `load_graph`/`configure`, which
//! take a `LayoutGraph` — not QML-representable): `crates/ui/qml/
//! DiagramCanvas.qml`'s own per-table `DragHandler` calls them directly, per
//! `docs/standards/QT-QML.md`'s "QML... calls invokables" rule — this file
//! is where every bit of drag *decision-making* lives; the QML side is pure
//! view-state (its own module doc has the pan/zoom/drag-wiring half of this
//! design).
//!
//! ### Why pan and zoom need no invokable at all
//!
//! Panning and zooming move the *viewport* over already-rendered content —
//! no engine recomputation, no new position for any node, nothing this
//! bridge or `pg_schema_core::layout` needs to know about at all. They are
//! pure Qt Quick view state (`DiagramCanvas.qml`'s own `contentArea` wrapper
//! `Item`, scaled/translated by a background `DragHandler`/`PinchHandler`/
//! `WheelHandler`) — spec.md's "the canvas stays fluid" criterion applies to
//! them by construction, since nothing on this Rust side of the boundary is
//! ever involved.
//!
//! ### The drag-to-reroute pipeline
//!
//! Both invokables share the same shape: parse `node_id` back to an
//! [`EntityId`] (a silent no-op on failure — see below), then hand `dragged`
//! /`new_position` to `crate::diagram_canvas_state::compute_drag_reroute`
//! (via [`submit_drag_reroute_job`], the exact incremental counterpart of
//! `load_graph`'s own [`submit_layout_job`]) against this controller's own
//! retained [`LayoutGraph`]/[`DiagramLayoutArrangement`] baseline — set once
//! by `load_graph`'s own completion, and refreshed by
//! [`Self::commit_table_drag`]'s own completion (not by every live tick — see
//! "What gets persisted back onto `self`" below). The dragged table's own
//! *visual* position during the drag is never this bridge's concern either:
//! `DiagramCanvas.qml`'s own per-table `DragHandler` writes the delegate's
//! `x`/`y` directly, the instant the pointer moves — this invokable only
//! ever recomputes *connector* geometry to catch up with wherever the table
//! visually already is. This is deliberate: the table must never wait for a
//! Rust round-trip before it visually follows the cursor (spec.md's "the
//! canvas stays fluid" criterion), so nothing here is on that path.
//!
//! ### Throttling and coalescing — why cancel-on-supersede plus a QML-side
//! ### cadence, not a fresh job on every pointer-move event
//!
//! A raw pointer-move stream can carry hundreds of events across one drag
//! gesture; naively calling `dragTable` on every one of them would submit
//! that many jobs to `LayoutJobRunner`. Two, deliberately different,
//! mechanisms address the two different costs that would create
//! (`crates/app/src/layout_jobs.rs`'s own "Cancellation policy" section is
//! the key fact both of these read against: cancelling a handle suppresses
//! *delivery* only — the underlying `compute` keeps running to completion on
//! its own blocking-pool thread regardless):
//!
//! - **Submission *volume* — bounded on the QML side, not here.**
//!   `DiagramCanvas.qml`'s own per-table delegate calls `dragTable` from a
//!   fixed-interval `Timer` while the drag is active (its own module doc has
//!   the exact cadence and reasoning), not from every raw pointer-move
//!   signal. This bounds how many jobs a fast drag can ever submit per
//!   second to a small, constant number, independent of the input device's
//!   own raw event rate — the actual fix for "flooding `LayoutJobRunner`
//!   with redundant work" (cancellation alone cannot fix this half: a
//!   cancelled job's `compute` still burns a blocking-pool thread until it
//!   finishes, so bounding *how often a job is submitted in the first place*
//!   is the only lever that bounds real CPU cost).
//! - **Result *staleness* — bounded here, by two *separate* cancellation-
//!   handle fields, one per job kind.**
//!   [`live_tick_job`](DiagramLayoutControllerRust::live_tick_job) tracks the
//!   single most recent in-flight *live-tick* drag-reroute job;
//!   [`commit_job`](DiagramLayoutControllerRust::commit_job) tracks the
//!   single most recent in-flight *commit* drag-reroute job — deliberately
//!   not the same field. [`Self::drag_table`] cancels and replaces only
//!   `live_tick_job`, and never touches `commit_job`.
//!   [`Self::commit_table_drag`] cancels and replaces `commit_job` (a second
//!   commit superseding an earlier one, not expected in practice but handled
//!   the same defensive way `load_graph`'s own `current_job` field already
//!   is), and additionally cancels — without replacing — this same drag
//!   gesture's own still-pending `live_tick_job`, since finalizing a drag
//!   makes its own in-flight live-tick preview redundant and stale. Even
//!   though the throttle above already keeps jobs from *usually*
//!   overlapping, a slow reroute (thread contention, a pathological schema)
//!   could still be running when the next tick's timer fires, or a commit
//!   could still be in flight when the *next* drag gesture already starts —
//!   this two-field split is the backstop that guarantees only the *latest*
//!   submitted position of *each kind* is ever applied, exactly the module
//!   doc's own "Supersede semantics" guarantee applied per job kind.
//!
//!   This split is not merely tidiness: an earlier, single-shared-field
//!   design (both job kinds cancelling and overwriting one common handle)
//!   had a genuine cross-gesture data-loss race. `commit_table_drag` marks
//!   the dragged node user-owned in `layout_snapshot` *synchronously*, but
//!   only refreshes `self.arrangement`/the table model once its own
//!   background job actually delivers (below, "What gets persisted back
//!   onto `self`") — a real, observable delay (reroute jobs can genuinely
//!   take tens of milliseconds). If the user immediately started dragging a
//!   *different* table before that commit delivered, the new drag's own
//!   first `drag_table` live tick would cancel the shared field — which, at
//!   that moment, still held the *previous* gesture's own commit handle —
//!   suppressing its delivery for good (`crates/app/src/layout_jobs.rs`'s
//!   own "Cancellation policy" section: cancellation reliably suppresses
//!   `on_complete`). The first table's committed position would then never
//!   reach `self.arrangement` or the table model, even though
//!   `layout_snapshot` already, incorrectly, believed it had. The two-field
//!   split above restores the invariant this file's behavior is actually
//!   supposed to guarantee: **a committed drag's final position always
//!   reaches the rendered models, even if a new drag starts immediately
//!   afterward** — no gesture's own live ticks can ever cancel a
//!   *different* gesture's commit, only its own.
//!   `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s own
//!   `a_commit_job_still_in_flight_when_a_different_table_starts_dragging_still_reaches_the_models`
//!   test proves this directly, with a deferred-delivery fake
//!   `LayoutJobSubmitter` that parks a job until the test explicitly
//!   releases it — exactly the scenario above, forced deterministically
//!   rather than raced for.
//!
//! A more elaborate "coalesce while busy, auto-resubmit the latest pending
//! position once the in-flight job completes" state machine was considered
//! and rejected: once the QML-side timer already bounds submission volume to
//! a small, fixed cadence, the *only* remaining job of the Rust side is
//! deciding which result wins — cancel-on-supersede, scoped per job kind,
//! already does that with two fields, reusing a pattern this file already
//! carries (`current_job`) rather than inventing a third mechanism for
//! marginal benefit.
//!
//! ### What gets persisted back onto `self`, and when
//!
//! [`Self::drag_table`]'s own completion touches *only* the connector model
//! — never `self`, never the table model. This is deliberate: a live tick's
//! own [`crate::diagram_canvas_state::compute_drag_reroute`] call always
//! starts from the *same* frozen `arrangement` baseline (whatever `load_graph`
//! or the last *commit* produced), swapping in the live position for
//! whichever tick is currently running — each tick is independently correct
//! against that fixed baseline (`reroute_incremental`'s own geometric
//! re-validation, `crates/core/src/layout/invalidation.rs`, always checks a
//! reused route against the *current*, freshly rebuilt visibility graph, not
//! against how stale `previous` is), so nothing is lost by never updating
//! the baseline mid-drag, and this sidesteps ever mutating `self` from a
//! live tick's own completion closure at all.
//!
//! [`Self::commit_table_drag`]'s own completion is different: it *does*
//! refresh [`DiagramLayoutControllerRust::arrangement`] with the freshly
//! computed baseline (via `crate::diagram_canvas_state::arrangement_from_outcome`),
//! and *does* reset the table model too (not just connectors) — both are
//! safe now, since the drag has ended and no delegate/`DragHandler` grab is
//! at risk of being torn out from under an active gesture (unlike a live
//! tick, whose own completion deliberately never resets the table model —
//! module doc, "The drag-to-reroute pipeline"). Refreshing the baseline only
//! at commit time, not on every live tick, is a deliberate, bounded
//! reuse-quality trade-off, not a correctness one: without this refresh, a
//! connector improved by an *earlier* drag could — geometrically, still
//! validly — get compared against its *older*, pre-improvement baseline
//! route on a *later*, unrelated drag and "revert" to that older path if it
//! still happens to clear the new obstacle. Refreshing the baseline once per
//! commit (a low-frequency event, at most once per drag gesture) closes that
//! gap without needing to touch `self` on every live tick.
//!
//! Requires `cxx_qt::Threading` on this QObject itself (declared below,
//! alongside the sibling models' own identical `impl`) — the first
//! `self`-reentrant use in this file: [`Self::commit_table_drag`]'s own
//! `self.qt_thread()` is how its completion closure, running off the Qt
//! thread, reaches back into `self` at all.
//!
//! ### The in-memory-only persistence scope, explicitly
//!
//! [`Self::commit_table_drag`] marks the dragged node user-owned
//! (`pg_schema_core::layout::NodePosition::user_owned`, spec.md's own
//! "those positions become user-owned" wording) by writing into
//! [`DiagramLayoutControllerRust::layout_snapshot`] — an ordinary, in-memory
//! [`pg_schema_core::layout::LayoutSnapshot`] field on this struct, nothing
//! more. No `LayoutStore` is consulted, constructed, or even reachable from
//! this file: durable persistence of that snapshot (a real `LayoutStore`
//! adapter, a `save()` call, a project directory to write it into) is
//! `project-save-load`'s own, much later feature — this task's own scope
//! stops at "the running app remembers, for as long as it keeps running,
//! that the user dragged this node," matching `crates/core/src/layout/
//! store.rs`'s own explicit "Not snapshot/undo integration... Not the file
//! envelope" scope carve-outs applied one layer up, at the bridge. Nothing
//! in [`DiagramLayoutControllerRust::layout_snapshot`] is ever read back out
//! by this file today — no consumer exists yet (the layout-mode toggle,
//! task 22, is the first one), matching this project's own precedent for
//! carrying state a real, later caller will read (`crates/app/src/
//! layout_jobs.rs`'s own `LayoutJobRunner`, accepted with no production
//! caller at task 18 on the identical basis).
//!
//! ### Known limitation, deferred to task 23: the per-drag-tick cost is
//! ### real and currently unmeasured
//!
//! Two real costs sit on this file's own drag-tick path, on top of the
//! throttling/coalescing already described above. Neither is fixed or
//! optimized by this task: the underlying engine debt named below is
//! pre-existing and already accepted at the layer that owns it, and this
//! whole interaction path is not wired into a running app yet
//! (`specs/diagram-layout/tasks.md` task 23 does that — no live schema tab
//! calls `dragTable`/`commitTableDrag` today). Recording both costs here is
//! so neither is silently forgotten before that wiring lands and a real user
//! is on the other end of every tick.
//!
//! - **`compute_drag_reroute` rebuilds the visibility graph from scratch on
//!   every tick.** `crate::diagram_canvas_state::compute_drag_reroute` — the
//!   function [`submit_drag_reroute_job`] wraps for both
//!   [`Self::drag_table`] and [`Self::commit_table_drag`] — unconditionally
//!   calls `pg_schema_core::layout::build_visibility_graph`.
//!   `crates/core/src/layout/visibility.rs`'s own "Construction cost —
//!   known design debt" section already documents that construction as
//!   roughly `O(n³)` in the node/obstacle count, accepted there as fine for
//!   that task's own correctness-only scope, to "revisit... if
//!   \[performance\] measurements at real schema sizes... show it matters."
//!   This file is exactly the caller that now pays that cost repeatedly:
//!   once per `dragTable` live tick (`DiagramCanvas.qml`'s own ~80 ms
//!   throttle — roughly 12 times a second for as long as a drag lasts) and
//!   once more on `commitTableDrag`. `crates/core/src/layout/performance.rs`'s
//!   own module doc — this project's own precedent for stating a
//!   benchmark's scope precisely rather than leaving it implicit — is
//!   explicit that its own drag-scenario benchmark treats an
//!   already-current visibility-graph rebuild as part of the scenario's
//!   *setup*, deliberately excluded from what it times: "that rebuild is
//!   therefore part of this scenario's *setup*, not part of what either
//!   benchmark below times." Nothing in this codebase today measures or
//!   bounds the real, *repeated* per-tick rebuild cost `compute_drag_reroute`
//!   itself pays, at this feature's own ~100-200-table target scale.
//! - **[`Self::drag_table`] clones the whole retained graph/arrangement on
//!   the Qt/GUI thread, every tick.** `self.graph.clone()` and
//!   `self.arrangement.clone()` run synchronously, on whichever thread calls
//!   `dragTable` — the real Qt/GUI thread, since `DiagramCanvas.qml`'s own
//!   `DragHandler`-driven `Timer` calls it directly — before the actual
//!   recomputation is ever handed off to the background job. This is real
//!   allocation cost paid on the exact thread spec.md's own "the canvas
//!   stays fluid" criterion protects, once per tick, for as long as a drag
//!   lasts.
//!
//! Recommendation for whoever wires this path into a real, running app
//! (task 23, or wherever this project's own convention next revisits
//! performance debt): land a `compute_drag_reroute` benchmark at the
//! ~200-table fixture scale (`crates/core/src/layout/calibration.rs`'s own
//! `large_graph` fixture — the same one `performance.rs` already uses)
//! alongside that wiring, before this interaction path reaches a real user —
//! so an actual measured number, not a guess, decides whether the
//! visibility-graph rebuild and/or the per-tick clone above need to move off
//! this file's own critical path.
//!
//! ### Why a QML-supplied `node_id` failing to parse is a silent no-op, but
//! ### a missing `graph`/`arrangement`/`submit` still panics
//!
//! [`EntityId::new`] failing on `node_id` (module doc's own established
//! "fail-safe, not fail-closed" stance, `crate::diagram_canvas_state::
//! outcome_from`'s identical doc) is treated as external, QML-boundary
//! input, even though in practice it always comes from a real
//! `model.nodeId` role this same controller's own last completed job
//! produced — a silent no-op costs nothing and never happens through the
//! real UI. A missing `graph`/`arrangement`/`submit`, by contrast, can only
//! mean `load_graph` has never completed even once — since `drag_table`/
//! `commit_table_drag` are only ever reachable from a real `DragHandler` on
//! a real table delegate, which cannot exist before `load_graph`'s own
//! completion first populated the table model's rows (`crates/ui/qml/
//! DiagramCanvas.qml`'s own `Repeater`) — so this is treated the same way
//! `load_graph`'s own `.expect("DiagramLayoutController::configure must be
//! called before use")` already treats "configure was never called": a
//! programming-error invariant this crate catches immediately in
//! development, not a state a real drag gesture can ever actually reach.

use std::pin::Pin;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use pg_schema_core::layout::{LayoutGraph, LayoutSnapshot, NodePosition, Position};
use pg_schema_core::model::EntityId;
use pg_schema_core::ports::CancellationHandle;

use crate::diagram_canvas_state::{
    DiagramLayoutArrangement, DiagramLayoutOutcome, LayoutJobSubmitter, arrangement_from_outcome,
    submit_drag_reroute_job, submit_layout_job,
};
use crate::diagram_connector_model::qobject::DiagramConnectorModel;
use crate::diagram_table_model::qobject::DiagramTableModel;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// The diagram canvas's layout controller: given a `LayoutGraph`,
        /// submits it for off-thread placement + routing and applies the
        /// real, computed result to the sibling table/connector models when
        /// ready. See the module doc for the full contract, including task
        /// 20's `dragTable`/`commitTableDrag` invokables below.
        #[qobject]
        #[qml_element]
        type DiagramLayoutController = super::DiagramLayoutControllerRust;
    }

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` — module doc's
    // "Task 20" section, "What gets persisted back onto `self`, and when":
    // `commit_table_drag`'s own completion is this file's first
    // self-reentrant use.
    impl cxx_qt::Threading for DiagramLayoutController {}

    extern "RustQt" {
        /// Live drag tick (module doc's "Task 20" section): recomputes and
        /// applies only the connector routes around `nodeId`'s live
        /// `(x, y)`, without moving the table model at all. Called
        /// repeatedly, at a bounded cadence, while the user drags.
        #[cxx_name = "dragTable"]
        #[qinvokable]
        fn drag_table(self: Pin<&mut DiagramLayoutController>, node_id: &QString, x: f64, y: f64);

        /// Drag release (module doc's "Task 20" section): marks `nodeId`
        /// user-owned at its final `(x, y)` (in-memory only — see the
        /// module doc's "in-memory-only persistence scope" section),
        /// recomputes the routes one last time, and applies the result to
        /// both sibling models. Called exactly once per drag gesture.
        #[cxx_name = "commitTableDrag"]
        #[qinvokable]
        fn commit_table_drag(
            self: Pin<&mut DiagramLayoutController>,
            node_id: &QString,
            x: f64,
            y: f64,
        );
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
///
/// Task 20 adds five fields (module doc's own "Task 20" section has the
/// full design): `graph`/`arrangement` are this controller's own retained
/// "current diagram" — set by `load_graph`'s own completion, refreshed by
/// `commit_table_drag`'s own completion, read by every drag tick as its own
/// starting baseline; `layout_snapshot` is the in-memory-only user-owned
/// bookkeeping ("The in-memory-only persistence scope, explicitly");
/// `live_tick_job`/`commit_job` are two *separate* in-flight drag-reroute
/// jobs' own cancellation handles — one for live ticks, one for the commit —
/// deliberately not sharing one field ("Throttling and coalescing" has the
/// full rationale for the split, including the cross-gesture data-loss race
/// a single shared field once allowed).
#[derive(Default)]
pub struct DiagramLayoutControllerRust {
    submit: Option<LayoutJobSubmitter>,
    table_thread: Option<Box<CxxQtThread<DiagramTableModel>>>,
    connector_thread: Option<Box<CxxQtThread<DiagramConnectorModel>>>,
    current_job: Option<Box<dyn CancellationHandle>>,
    graph: Option<LayoutGraph>,
    arrangement: Option<DiagramLayoutArrangement>,
    layout_snapshot: LayoutSnapshot,
    live_tick_job: Option<Box<dyn CancellationHandle>>,
    commit_job: Option<Box<dyn CancellationHandle>>,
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
    /// (module doc's own top section), and onto this controller's own
    /// [`DiagramLayoutArrangement`] baseline (module doc's "Task 20"
    /// section — every drag's own starting point). Cancels a still-running
    /// previous `load_graph` job, and any still-running drag-reroute job of
    /// *either* kind — live tick or commit (a brand new graph makes both
    /// moot regardless of which table they were for) — first (module doc's
    /// "Supersede semantics" / "Throttling and coalescing" sections). Plain
    /// Rust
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
        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().commit_job.take() {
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
        let controller_thread = self.as_mut().qt_thread();

        self.as_mut().rust_mut().graph = Some(graph.clone());

        let handle = submit_layout_job(
            &submit,
            graph,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                let arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    model.as_mut().set_rows(tables);
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        model.as_mut().set_rows(connectors);
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        controller.as_mut().rust_mut().arrangement = Some(arrangement);
                    },
                );
            }),
        );

        self.as_mut().rust_mut().current_job = Some(handle);
    }

    /// Live drag tick (module doc's "Task 20" section, "The drag-to-reroute
    /// pipeline"): recomputes and applies only the connector routes around
    /// `node_id`'s live `(x, y)`. Never touches the table model or this
    /// controller's own retained `arrangement`/`graph` — see the module
    /// doc's "What gets persisted back onto `self`, and when" section for
    /// why that is deliberate, not an oversight. Cancels and replaces a
    /// still-running previous *live-tick* job first — and only a live-tick
    /// job: this must never cancel `commit_job`, even for a different
    /// table's still in-flight commit (module doc's "Throttling and
    /// coalescing" section has the full rationale, including the
    /// cross-gesture data-loss race this split fixes). A `node_id` that
    /// fails to parse as an [`EntityId`], or a controller with no graph
    /// loaded yet, is a silent no-op — module doc's own "Why a QML-supplied
    /// `node_id`..." section has the full reasoning for treating those two
    /// cases differently.
    pub fn drag_table(mut self: Pin<&mut Self>, node_id: &QString, x: f64, y: f64) {
        let Ok(dragged) = EntityId::new(node_id.to_string()) else {
            return;
        };
        let position = Position::new(x, y);

        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }

        let (Some(graph), Some(arrangement)) = (self.graph.clone(), self.arrangement.clone())
        else {
            // No `load_graph` has ever completed yet -- cannot happen
            // through a real DragHandler (module doc's own "Why a
            // QML-supplied `node_id`..." section), so this is a defensive
            // no-op rather than a panic, unlike the `.expect(...)` calls
            // below for `configure`'s own fields.
            return;
        };
        let submit = self
            .submit
            .as_ref()
            .expect("DiagramLayoutController::configure must be called before use")
            .clone();
        let connector_thread = self
            .connector_thread
            .as_deref()
            .expect("DiagramLayoutController::configure must be called before use")
            .clone();

        let handle = submit_drag_reroute_job(
            &submit,
            graph,
            arrangement,
            dragged,
            position,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        model.as_mut().set_rows(outcome.connectors);
                    });
            }),
        );

        self.as_mut().rust_mut().live_tick_job = Some(handle);
    }

    /// Drag release (module doc's "Task 20" section, "What gets persisted
    /// back onto `self`, and when"): marks `node_id` user-owned at its
    /// final `(x, y)` in this controller's own in-memory `layout_snapshot`
    /// (module doc's "in-memory-only persistence scope" section) —
    /// synchronously, since that is already-known data needing no engine
    /// computation — then recomputes the routes one last time and applies
    /// the result to *both* sibling models, refreshing this controller's
    /// own retained `arrangement` baseline for the next drag. Cancels this
    /// same gesture's own still-pending `live_tick_job`, if any — finalizing
    /// a drag makes its own in-flight live-tick preview redundant and stale
    /// — and cancels/replaces a still-running *previous commit's* own
    /// `commit_job`. Deliberately does **not** touch a *different* table's
    /// `live_tick_job` — module doc's "Throttling and coalescing" section
    /// has the full rationale, including the cross-gesture data-loss race
    /// this two-field split fixes. Same no-op/panic split as
    /// [`Self::drag_table`] for a bad `node_id` or a controller with no
    /// graph loaded yet.
    pub fn commit_table_drag(mut self: Pin<&mut Self>, node_id: &QString, x: f64, y: f64) {
        let Ok(dragged) = EntityId::new(node_id.to_string()) else {
            return;
        };
        let position = Position::new(x, y);

        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().commit_job.take() {
            previous.cancel();
        }

        let (Some(graph), Some(arrangement)) = (self.graph.clone(), self.arrangement.clone())
        else {
            return;
        };

        self.as_mut()
            .rust_mut()
            .layout_snapshot
            .set_position(NodePosition::new(dragged.clone(), position, true));

        let submit = self
            .submit
            .as_ref()
            .expect("DiagramLayoutController::configure must be called before use")
            .clone();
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
        let controller_thread = self.as_mut().qt_thread();

        let handle = submit_drag_reroute_job(
            &submit,
            graph,
            arrangement,
            dragged,
            position,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                let new_arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    model.as_mut().set_rows(tables);
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        model.as_mut().set_rows(connectors);
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        let mut rust_mut = controller.as_mut().rust_mut();
                        rust_mut.arrangement = Some(new_arrangement);
                        rust_mut.commit_job = None;
                    },
                );
            }),
        );

        self.as_mut().rust_mut().commit_job = Some(handle);
    }
}
