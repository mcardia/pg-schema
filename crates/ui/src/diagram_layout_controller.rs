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
//!   **Accepted, narrower latent limitation this same race leaves in
//!   `LayoutHistory` (task 23 cascade review, not fixed here).** The race
//!   above is about *rendered* state (`self.arrangement`/the table model)
//!   catching up late; task 23's own `commit_table_drag` additionally reads
//!   `self.arrangement` *synchronously*, up front, to build its own
//!   pre-drag `LayoutHistory` entry (`full_snapshot_for_reset`). If a
//!   *second* `commitTableDrag`, for a *different* table, is issued after
//!   the first commit's own reroute job was cancelled here but before that
//!   second gesture's own full press-move-release completes — the same
//!   narrow window the paragraph above already names, since nothing on
//!   `drag_table`'s own live-tick path ever cancels a still-running
//!   `commit_job`, only `commit_table_drag` does, at its own next call —
//!   that second drag's own pre-drag entry can be built from the same
//!   stale, not-yet-refreshed `self.arrangement` the paragraph above
//!   describes. This is accepted rather than fixed: the window requires an
//!   entire second drag gesture to complete while the first's own reroute
//!   job is still in flight (tens of milliseconds), and — critically — in
//!   the racing case the visibly rendered result and the `LayoutHistory`
//!   entry built alongside it stay mutually consistent with each other
//!   (both read the identical stale `self.arrangement`), so this is the
//!   *same*, already-accepted "a rapid second drag can lose the first
//!   drag's just-applied reroute" characteristic surfacing into
//!   `LayoutHistory` too, not an independent new class of corruption a
//!   `LayoutHistory` consumer could observe on its own. A future task
//!   should revisit this if this feature's actual usage pattern (once
//!   `DiagramCanvas.qml` is mounted into a real, running schema tab — this
//!   file's own "Known limitation, not fixed by task 23" section, below)
//!   shows rapid, overlapping drags across different tables happen often
//!   enough in practice for the loss to matter.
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
//! ### Known limitation, not fixed by task 23: the per-drag-tick cost is
//! ### real and still unmeasured
//!
//! Two real costs sit on this file's own drag-tick path, on top of the
//! throttling/coalescing already described above. Neither is fixed or
//! optimized here: the underlying engine debt named below is pre-existing
//! and already accepted at the layer that owns it. `specs/diagram-layout/
//! tasks.md` task 23 does wire this controller into the real,
//! composition-root-assembled `app::layout_jobs::LayoutJobRunner` and drive
//! a real `commitTableDrag` through it end to end
//! (`crates/app/tests/diagram_layout_end_to_end_smoke_integration.rs`) —
//! but the shipped, running app's own workspace shell still does not mount
//! `DiagramCanvas.qml` into a live schema tab (`SchemaWorkspace.qml`'s own
//! module doc: its tab content is still a documented placeholder, pending
//! that separate UI-composition work), so no real end user's own drag
//! gesture reaches this path yet either. Recording both costs here is so
//! neither is silently forgotten before that mounting work lands and a
//! real user is on the other end of every tick.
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
//! Recommendation for whoever mounts `DiagramCanvas.qml` into a real,
//! running schema tab (or wherever this project's own convention next
//! revisits performance debt): land a `compute_drag_reroute` benchmark at
//! the ~200-table fixture scale (`crates/core/src/layout/calibration.rs`'s
//! own `large_graph` fixture — the same one `performance.rs` already uses)
//! alongside that mounting work, before this interaction path reaches a
//! real user — so an actual measured number, not a guess, decides whether
//! the visibility-graph rebuild and/or the per-tick clone above need to
//! move off this file's own critical path.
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
use std::sync::Arc;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use pg_schema_core::layout::{
    LayoutGraph, LayoutHistory, LayoutMode, LayoutSnapshot, LayoutStore, NodePosition, Position,
};
use pg_schema_core::model::EntityId;
use pg_schema_core::ports::CancellationHandle;

use crate::diagram_canvas_state::{
    DiagramLayoutArrangement, DiagramLayoutOutcome, LayoutJobSubmitter, arrangement_from_outcome,
    full_snapshot_for_reset, snapshot_after_model_edit, snapshot_after_reset,
    submit_drag_reroute_job, submit_layout_job, submit_outcome_for_snapshot_job,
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
        ///
        /// `isAutomaticLayoutMode`/`canUndoLayout` are genuine `#[qproperty]`s,
        /// not plain invokables — module doc's "Task 22 amendment: making the
        /// mode surface genuinely reactive" section has the full rationale:
        /// both are re-derived and re-set (through
        /// [`Self::sync_layout_properties`]) after every path that can change
        /// either, so a QML binding over `DiagramCanvas.qml`'s own
        /// `modeSwitch.checked` stays live through a setter call, a reset, or
        /// an undo — never a one-shot read frozen at component-creation
        /// time. `canUndoLayout` has no QML consumer left after that
        /// amendment (the diagram canvas's own undo control was removed;
        /// undo now runs only through the Edit-menu/Ctrl+Z surface), but it
        /// stays a `#[qproperty]` and stays synced, since
        /// `crates/app/tests/diagram_layout_end_to_end_smoke_integration.rs`
        /// exercises it directly through `can_undo_layout()`.
        #[qobject]
        #[qml_element]
        #[qproperty(bool, is_automatic_layout_mode, cxx_name = "isAutomaticLayoutMode")]
        #[qproperty(bool, can_undo_layout, cxx_name = "canUndoLayout")]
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
        /// commits the move to `LayoutHistory` (task 23 — spec.md's Undo
        /// integration criterion: "a table move or a reset ... undo[es] ...
        /// the previous arrangement"), recomputes the routes one last time,
        /// and applies the result to both sibling models. Called exactly
        /// once per drag gesture.
        #[cxx_name = "commitTableDrag"]
        #[qinvokable]
        fn commit_table_drag(
            self: Pin<&mut DiagramLayoutController>,
            node_id: &QString,
            x: f64,
            y: f64,
        );

        /// Task 22: switches the persisted layout-mode flag alone. Per
        /// spec.md's own exception, this never moves a node by itself — see
        /// this file's own module doc, "Task 22" section.
        #[cxx_name = "setAutomaticLayoutMode"]
        #[qinvokable]
        fn set_automatic_layout_mode(self: Pin<&mut DiagramLayoutController>, automatic: bool);

        /// Task 22: whether an on-demand reset needs the user's
        /// confirmation before proceeding — `crate::diagram_canvas_state::
        /// reset_needs_confirmation`.
        #[cxx_name = "resetNeedsConfirmation"]
        #[qinvokable]
        fn reset_needs_confirmation(self: &DiagramLayoutController) -> bool;

        /// Task 22: performs the on-demand full re-layout unconditionally —
        /// QML calls this directly when `resetNeedsConfirmation()` is
        /// `false`, or from a confirmation dialog's own `accepted` handler
        /// otherwise. This file's own module doc, "Task 22" section, has
        /// the full `LayoutHistory` design.
        #[cxx_name = "resetLayout"]
        #[qinvokable]
        fn reset_layout(self: Pin<&mut DiagramLayoutController>);

        /// Task 22: restores the previous `LayoutHistory` arrangement, if
        /// any, and re-applies it to both sibling models. A no-op with
        /// nothing to undo, or no graph loaded yet.
        #[cxx_name = "undoLayout"]
        #[qinvokable]
        fn undo_layout(self: Pin<&mut DiagramLayoutController>);

        /// Task 22: returns, and clears, the most recent layout-data
        /// missing-or-corrupt recovery warning — mirrors
        /// `crate::definitions_model::qobject::DefinitionsModel::takeRecoveryWarning`
        /// exactly (this file's own module doc, "Task 22" section).
        #[cxx_name = "takeRecoveryWarning"]
        #[qinvokable]
        fn take_recovery_warning(self: Pin<&mut DiagramLayoutController>) -> QString;

        /// Task 22: non-consuming peek at whether `takeRecoveryWarning`
        /// would currently return a pending warning — mirrors
        /// `crate::definitions_model::qobject::DefinitionsModel::hasRecoveryWarning`
        /// exactly, including being safe to call on a controller with no
        /// `LayoutStore` configured (returns `false`).
        #[cxx_name = "hasRecoveryWarning"]
        #[qinvokable]
        fn has_recovery_warning(self: &DiagramLayoutController) -> bool;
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
///
/// Task 22 adds four more (`crate::diagram_canvas_state`'s own "Task 22"
/// module-doc section has the full design): `history` is this diagram's own
/// `LayoutHistory` — `reset_layout` commits the pre- and post-reset
/// snapshots to it, `commit_table_drag` commits the pre- and post-drag
/// snapshots to it too (task 23), `undo_layout` walks it back regardless of
/// which of the two produced the entry it restores; `store` is an optional
/// `LayoutStore` this controller was wired to via
/// `Self::configure_layout_store`, backing `take_recovery_warning`/
/// `has_recovery_warning`. `store` stays `None` — and both of those return
/// their safe defaults — until a real caller wires one in; see
/// `Self::configure_layout_store`'s own doc for why no real caller exists
/// in this codebase yet. `is_automatic_layout_mode`/`can_undo_layout` back
/// the two `#[qproperty]`s declared on [`qobject::DiagramLayoutController`]
/// above — plain, ordinary stored fields (not computed getters), kept in
/// sync with `layout_snapshot`'s own mode and `history`'s own cursor by
/// [`Self::sync_layout_properties`] rather than derived on every read; both
/// default to `false`, matching a fresh `layout_snapshot`
/// ([`LayoutMode::Preserve`]) and a fresh, empty `history`
/// (`can_undo() == false`) exactly, so `#[derive(Default)]` alone already
/// leaves them correct with no explicit sync needed at construction.
#[derive(Default)]
pub struct DiagramLayoutControllerRust {
    confirmed_workspace: Option<crate::confirmed_workspace::ConfirmedWorkspace>,
    schema_id: Option<EntityId>,
    last_job_guard: Option<crate::confirmed_workspace::WorkspaceGuard>,
    workspace_generation: u64,
    submit: Option<LayoutJobSubmitter>,
    table_thread: Option<Box<CxxQtThread<DiagramTableModel>>>,
    connector_thread: Option<Box<CxxQtThread<DiagramConnectorModel>>>,
    current_job: Option<Box<dyn CancellationHandle>>,
    graph: Option<LayoutGraph>,
    arrangement: Option<DiagramLayoutArrangement>,
    layout_snapshot: LayoutSnapshot,
    live_tick_job: Option<Box<dyn CancellationHandle>>,
    commit_job: Option<Box<dyn CancellationHandle>>,
    history: LayoutHistory,
    store: Option<Arc<dyn LayoutStore>>,
    is_automatic_layout_mode: bool,
    can_undo_layout: bool,
}

impl qobject::DiagramLayoutController {
    fn workspace_guard(mut self: Pin<&mut Self>) -> crate::confirmed_workspace::WorkspaceGuard {
        let guard = self
            .confirmed_workspace
            .as_ref()
            .map(|workspace| {
                self.schema_id
                    .as_ref()
                    .map_or_else(|| workspace.guard(), |id| workspace.schema_guard(id))
            })
            .unwrap_or_default();
        self.as_mut().rust_mut().last_job_guard = Some(guard.clone());
        guard
    }

    pub(crate) fn has_stale_confirmed_job(&self) -> bool {
        self.last_job_guard
            .as_ref()
            .is_some_and(|guard| !guard.is_current())
    }

    fn workspace_is_current(&self) -> bool {
        self.confirmed_workspace
            .as_ref()
            .is_none_or(|workspace| workspace.generation() == self.workspace_generation)
    }

    fn schema_snapshot(&self, snapshot: &LayoutSnapshot) -> LayoutSnapshot {
        let mut own = LayoutSnapshot::new();
        own.set_layout_mode(snapshot.layout_mode());
        if let Some(graph) = &self.graph {
            for node in graph.nodes() {
                if let Some(position) = snapshot.position_of(node.id()) {
                    own.set_position(position.clone());
                }
            }
        }
        own
    }

    pub fn configure_confirmed_workspace(
        mut self: Pin<&mut Self>,
        workspace: crate::confirmed_workspace::ConfirmedWorkspace,
        schema_id: EntityId,
    ) {
        self.as_mut().rust_mut().schema_id = Some(schema_id);
        self.as_mut().rust_mut().workspace_generation = workspace.generation();
        self.as_mut().rust_mut().confirmed_workspace = Some(workspace);
    }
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

        let guard = self.as_mut().workspace_guard();
        let handle = submit_layout_job(
            &submit,
            graph,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let table_guard = guard.clone();
                let connector_guard = guard.clone();
                let arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    if table_guard.is_current() {
                        model.as_mut().set_rows(tables);
                    }
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(connectors);
                        }
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        if !guard.is_current() {
                            return;
                        }
                        let initial =
                            full_snapshot_for_reset(&arrangement, &controller.layout_snapshot);
                        if let Some(workspace) = &controller.confirmed_workspace {
                            workspace.initialize_layout(&initial);
                        }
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
        if !self.workspace_is_current() {
            return;
        }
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

        let guard = self.as_mut().workspace_guard();
        let handle = submit_drag_reroute_job(
            &submit,
            graph,
            arrangement,
            dragged,
            position,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let connector_guard = guard.clone();
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(outcome.connectors);
                        }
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
    ///
    /// Task 23: also commits a pre-drag and a post-drag `LayoutSnapshot` to
    /// `LayoutHistory`, both synchronously, right after the early-return
    /// guards above and before the position update below — see this
    /// function's own inline comment for the full design, and
    /// `crate::diagram_canvas_state`'s own "Where `LayoutHistory` itself is
    /// wired in" module-doc section for how this compares with
    /// `reset_layout`'s own before/after commit pair.
    pub fn commit_table_drag(mut self: Pin<&mut Self>, node_id: &QString, x: f64, y: f64) {
        if !self.workspace_is_current() {
            return;
        }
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

        // Task 23: commit both the pre-drag and post-drag LayoutSnapshot to
        // LayoutHistory, synchronously, before ever submitting the
        // drag-reroute job -- mirrors reset_layout's own before/after
        // commit pair (that method's own doc, and `crate::diagram_canvas_state`'s
        // own "Task 22" module-doc section), simplified: a reset's own
        // "after" entry must wait for its async recompute job to know the
        // freshly placed positions, but a move's own final position is
        // already known synchronously (this method's own pre-existing doc:
        // "already-known data needing no engine computation"), so both
        // entries can be built and committed back to back, with no async
        // gap between them. `before` is built the same way reset_layout's
        // own pre-reset entry is -- through `full_snapshot_for_reset`, not
        // `layout_snapshot` cloned bare -- for the identical reason: a node
        // no prior drag has ever touched has no entry in `layout_snapshot`
        // at all (module doc's own "in-memory-only persistence scope"
        // section), so a bare clone would silently drop it from history,
        // and undo would just as silently fail to restore it.
        //
        // The `before` entry is committed through `commit_if_changed`, not
        // `commit`: from the second drag of a session onward,
        // `full_snapshot_for_reset(&arrangement, &self.layout_snapshot)`
        // reconstructs the *previous* call's own `after` entry byte-for-byte
        // (both `self.arrangement` and `self.layout_snapshot` are, by the
        // end of that previous call, exactly what produced it), so a plain
        // `commit` here would push a redundant duplicate on every drag past
        // the first -- `pg_schema_core::layout::snapshot_history::
        // LayoutHistory::commit_if_changed`'s own doc has the full defect
        // this closes. The `after` entry is always genuinely new (the
        // freshly dragged position), so it keeps the unconditional
        // `commit`.
        let before = full_snapshot_for_reset(&arrangement, &self.layout_snapshot);
        let mut after = before.clone();
        after.set_position(NodePosition::new(dragged.clone(), position, true));
        if self.confirmed_workspace.is_none() {
            self.as_mut().rust_mut().history.commit_if_changed(before);
            self.as_mut().rust_mut().history.commit(after.clone());
        }
        if let Some(workspace) = &self.confirmed_workspace {
            workspace.commit_layout(self.schema_snapshot(&after));
        }
        self.as_mut().sync_layout_properties();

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

        let guard = self.as_mut().workspace_guard();
        let handle = submit_drag_reroute_job(
            &submit,
            graph,
            arrangement,
            dragged,
            position,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let table_guard = guard.clone();
                let connector_guard = guard.clone();
                let new_arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    if table_guard.is_current() {
                        model.as_mut().set_rows(tables);
                    }
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(connectors);
                        }
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        if !guard.is_current() {
                            return;
                        }
                        let mut rust_mut = controller.as_mut().rust_mut();
                        rust_mut.arrangement = Some(new_arrangement);
                        rust_mut.commit_job = None;
                    },
                );
            }),
        );

        self.as_mut().rust_mut().commit_job = Some(handle);
    }

    // --- Task 22: layout-mode toggle, reset-to-automatic, LayoutHistory
    // undo, corrupt-layout warning (`crate::diagram_canvas_state`'s own
    // "Task 22" module-doc section has the full pure-logic design) --------

    /// Task 22: read-only access to this controller's own current
    /// `LayoutSnapshot` — no `#[qinvokable]` exposes the raw snapshot to
    /// QML (every real QML-facing decision derived from it already has its
    /// own narrower invokable above); this plain `pub fn` exists so a
    /// caller that already holds the real Rust type — today, only
    /// `crates/ui/tests/diagram_canvas_layout_mode_qml.rs`'s own proof that
    /// the mode flag genuinely feeds `pg_schema_core::layout::apply_layout_mode`
    /// on "the next model change" — can read it directly, the same way
    /// `crate::diagram_canvas_state::DiagramLayoutArrangement::placement`/
    /// `routes` are already plain, non-qinvokable accessors for the
    /// identical reason.
    pub fn layout_snapshot(&self) -> &LayoutSnapshot {
        &self.layout_snapshot
    }

    /// Task 22: switches the flag alone. Touches nothing else on `self` —
    /// no model, no `arrangement`, no `graph` — so this can never itself
    /// move a node (spec.md's own exception): the method body itself is the
    /// proof, and this crate's own test suite additionally proves it by
    /// observation, not merely by inspection. Syncs the `isAutomaticLayoutMode`
    /// `#[qproperty]` (module doc's "Task 22 amendment" section) so a QML
    /// binding over it reflects this call immediately.
    pub fn set_automatic_layout_mode(mut self: Pin<&mut Self>, automatic: bool) {
        if !self.workspace_is_current() {
            return;
        }
        let mode = if automatic {
            LayoutMode::Automatic
        } else {
            LayoutMode::Preserve
        };
        self.as_mut()
            .rust_mut()
            .layout_snapshot
            .set_layout_mode(mode);
        if let Some(workspace) = &self.confirmed_workspace {
            workspace.commit_layout_mode(mode);
        }
        self.as_mut().sync_layout_properties();
    }

    /// Task 22: see `crate::diagram_canvas_state::reset_needs_confirmation`
    /// — a pure, non-mutating read of `layout_snapshot`.
    pub fn reset_needs_confirmation(&self) -> bool {
        crate::diagram_canvas_state::reset_needs_confirmation(&self.layout_snapshot)
    }

    /// Task 22: the on-demand full re-layout. Silent no-op with no graph
    /// loaded yet — the same "cannot happen through a real caller,
    /// defensive only" stance [`Self::drag_table`] already documents for
    /// the identical condition.
    ///
    /// Cancels `current_job`, `live_tick_job`, and `commit_job` first —
    /// mirrors `load_graph`'s own identical triple-cancel (this file's own
    /// "Fix 3" — a reset moots any still-in-flight drag-reroute job of
    /// either kind exactly as a fresh load would; without this, a
    /// still-in-flight `commit_job` from a just-released drag could
    /// otherwise deliver its stale `set_rows` *after* this reset's own
    /// fresher rows have already landed, silently reverting it outside
    /// `LayoutHistory`).
    ///
    /// Commits the pre-reset arrangement to `LayoutHistory` before
    /// submitting the recompute, and the post-reset arrangement once it
    /// completes — spec.md's own "the result is undoable"
    /// (`crate::diagram_canvas_state`'s own "Task 22" module-doc section
    /// has the full `LayoutHistory` design). The pre-reset entry is built
    /// through [`full_snapshot_for_reset`], not `layout_snapshot` cloned
    /// bare — `crate::diagram_canvas_state`'s own "Why the pre-reset
    /// history entry cannot simply be `layout_snapshot` cloned bare"
    /// section has the full defect this closes. `self.arrangement` is
    /// `None` only in the narrow, real-caller-unreachable window before
    /// `load_graph`'s very first completion has landed (module doc's own
    /// "Supersede semantics" section covers the identical
    /// documented-but-untested window elsewhere in this file); falling
    /// back to `layout_snapshot` cloned bare there is strictly no worse
    /// than this method's own prior behavior in every case, and there is
    /// nothing rendered yet for a fuller snapshot to even describe.
    ///
    /// The pre-reset entry is committed through
    /// [`LayoutHistory::commit_if_changed`], not [`LayoutHistory::commit`]
    /// — the identical `commit_table_drag` amendment applied here too
    /// (task 23 cascade review): two resets fired back to back with no
    /// intervening drag would otherwise rebuild the exact same
    /// [`full_snapshot_for_reset`] value the first reset's own completion
    /// already committed as its `after` entry, pushing a redundant
    /// duplicate.
    pub fn reset_layout(mut self: Pin<&mut Self>) {
        if !self.workspace_is_current() {
            return;
        }
        let Some(graph) = self.graph.clone() else {
            return;
        };
        if let Some(previous) = self.as_mut().rust_mut().current_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().commit_job.take() {
            previous.cancel();
        }

        let before = match self.arrangement.as_ref() {
            Some(arrangement) => full_snapshot_for_reset(arrangement, &self.layout_snapshot),
            None => self.layout_snapshot.clone(),
        };
        if self.confirmed_workspace.is_none() {
            self.as_mut().rust_mut().history.commit_if_changed(before);
        }
        self.as_mut().sync_layout_properties();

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
        let current_mode = self.layout_snapshot.layout_mode();

        let guard = self.as_mut().workspace_guard();
        let handle = submit_layout_job(
            &submit,
            graph,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let table_guard = guard.clone();
                let connector_guard = guard.clone();
                let arrangement = arrangement_from_outcome(&outcome);
                let after = snapshot_after_reset(current_mode, &outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    if table_guard.is_current() {
                        model.as_mut().set_rows(tables);
                    }
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(connectors);
                        }
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        if !guard.is_current() {
                            return;
                        }
                        let mut rust_mut = controller.as_mut().rust_mut();
                        rust_mut.arrangement = Some(arrangement);
                        if rust_mut.confirmed_workspace.is_none() {
                            rust_mut.history.commit(after.clone());
                        }
                        rust_mut.layout_snapshot = after;
                        if let Some(workspace) = &rust_mut.confirmed_workspace {
                            workspace.commit_layout(rust_mut.layout_snapshot.clone());
                        }
                        controller.as_mut().sync_layout_properties();
                    },
                );
            }),
        );

        self.as_mut().rust_mut().current_job = Some(handle);
    }

    /// Task 22: restores the previous `LayoutHistory` arrangement (if any)
    /// and re-applies it to both sibling models —
    /// `crate::diagram_canvas_state::submit_outcome_for_snapshot_job`. A
    /// no-op — no job submitted, nothing changed — when there is nothing to
    /// undo, or no graph loaded yet.
    ///
    /// Cancels `current_job`, `live_tick_job`, and `commit_job` — the same
    /// triple-cancel [`Self::reset_layout`] now performs, and for the
    /// identical reason (this file's own "Fix 3"): a still-in-flight
    /// drag-reroute job of either kind must never be allowed to deliver its
    /// stale rows after this undo's own restored arrangement has already
    /// landed.
    pub fn undo_layout(mut self: Pin<&mut Self>) {
        if !self.workspace_is_current() {
            return;
        }
        if let Some(workspace) = &self.confirmed_workspace {
            workspace.undo();
            return;
        }
        let Some(graph) = self.graph.clone() else {
            return;
        };
        let Some(restored) = self.as_mut().rust_mut().history.undo().cloned() else {
            return;
        };
        self.as_mut().sync_layout_properties();

        if let Some(previous) = self.as_mut().rust_mut().current_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().commit_job.take() {
            previous.cancel();
        }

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
        let snapshot_for_apply = restored.clone();

        let guard = self.as_mut().workspace_guard();
        let handle = submit_outcome_for_snapshot_job(
            &submit,
            graph,
            restored,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let table_guard = guard.clone();
                let connector_guard = guard.clone();
                let arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    if table_guard.is_current() {
                        model.as_mut().set_rows(tables);
                    }
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(connectors);
                        }
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        if !guard.is_current() {
                            return;
                        }
                        let mut rust_mut = controller.as_mut().rust_mut();
                        rust_mut.arrangement = Some(arrangement);
                        rust_mut.layout_snapshot = snapshot_for_apply;
                        controller.as_mut().sync_layout_properties();
                    },
                );
            }),
        );

        self.as_mut().rust_mut().current_job = Some(handle);
    }

    /// Applies a persisted [`LayoutSnapshot`] onto this controller after
    /// [`Self::load_graph`]: cancels the automatic placement that
    /// `load_graph` just submitted and restores the saved positions
    /// through [`submit_outcome_for_snapshot_job`] — the same path
    /// [`Self::undo_layout`] uses. Seeds `layout_snapshot` immediately
    /// so a save that races the restore job still writes the saved
    /// positions, not an empty snapshot.
    pub fn restore_saved_layout(mut self: Pin<&mut Self>, snapshot: LayoutSnapshot) {
        let Some(graph) = self.graph.clone() else {
            return;
        };
        if snapshot.node_count() == 0 {
            return;
        }

        self.as_mut().rust_mut().layout_snapshot = snapshot.clone();
        self.as_mut().sync_layout_properties();

        if let Some(previous) = self.as_mut().rust_mut().current_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().commit_job.take() {
            previous.cancel();
        }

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
        let snapshot_for_apply = snapshot.clone();

        let guard = self.as_mut().workspace_guard();
        let handle = submit_outcome_for_snapshot_job(
            &submit,
            graph,
            snapshot,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let table_guard = guard.clone();
                let connector_guard = guard.clone();
                let arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    if table_guard.is_current() {
                        model.as_mut().set_rows(tables);
                    }
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(connectors);
                        }
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        if !guard.is_current() {
                            return;
                        }
                        let mut rust_mut = controller.as_mut().rust_mut();
                        rust_mut.arrangement = Some(arrangement);
                        rust_mut.layout_snapshot = snapshot_for_apply;
                        controller.as_mut().sync_layout_properties();
                    },
                );
            }),
        );

        self.as_mut().rust_mut().current_job = Some(handle);
    }

    /// FR-003 new-node handoff (`specs/model-editing/tasks.md` task 22):
    /// replaces this controller's graph with `graph` (the schema after the
    /// confirmed edit) and applies [`snapshot_after_model_edit`] under the
    /// current layout mode. Seeds `layout_snapshot` synchronously so a
    /// subsequent save or test can observe the new node without waiting
    /// for the routing job; then submits the same
    /// [`submit_outcome_for_snapshot_job`] path [`Self::restore_saved_layout`]
    /// uses so the canvas rows catch up. Unconfigured controllers (no
    /// `submit`) still update `graph`/`layout_snapshot` and return.
    pub fn apply_incremental_placement(
        mut self: Pin<&mut Self>,
        graph: LayoutGraph,
        added_ids: &[EntityId],
    ) {
        let baseline = match &self.arrangement {
            Some(arrangement) => full_snapshot_for_reset(arrangement, &self.layout_snapshot),
            None => self.layout_snapshot.clone(),
        };
        let next = snapshot_after_model_edit(&graph, &baseline, added_ids);
        self.as_mut().rust_mut().graph = Some(graph.clone());
        self.as_mut().rust_mut().layout_snapshot = next.clone();
        self.as_mut().sync_layout_properties();

        let Some(submit) = self.submit.clone() else {
            return;
        };
        let Some(table_thread) = self.table_thread.as_deref().cloned() else {
            return;
        };
        let Some(connector_thread) = self.connector_thread.as_deref().cloned() else {
            return;
        };

        if let Some(previous) = self.as_mut().rust_mut().current_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().live_tick_job.take() {
            previous.cancel();
        }
        if let Some(previous) = self.as_mut().rust_mut().commit_job.take() {
            previous.cancel();
        }

        let controller_thread = self.as_mut().qt_thread();
        let snapshot_for_apply = next.clone();

        let guard = self.as_mut().workspace_guard();
        let handle = submit_outcome_for_snapshot_job(
            &submit,
            graph,
            next,
            Box::new(move |outcome: DiagramLayoutOutcome| {
                if !guard.is_current() {
                    return;
                }
                let table_guard = guard.clone();
                let connector_guard = guard.clone();
                let arrangement = arrangement_from_outcome(&outcome);
                let DiagramLayoutOutcome { tables, connectors } = outcome;
                let _ = table_thread.queue(move |mut model: Pin<&mut DiagramTableModel>| {
                    if table_guard.is_current() {
                        model.as_mut().set_rows(tables);
                    }
                });
                let _ =
                    connector_thread.queue(move |mut model: Pin<&mut DiagramConnectorModel>| {
                        if connector_guard.is_current() {
                            model.as_mut().set_rows(connectors);
                        }
                    });
                let _ = controller_thread.queue(
                    move |mut controller: Pin<&mut qobject::DiagramLayoutController>| {
                        if !guard.is_current() {
                            return;
                        }
                        let mut rust_mut = controller.as_mut().rust_mut();
                        rust_mut.arrangement = Some(arrangement);
                        rust_mut.layout_snapshot = snapshot_for_apply;
                        controller.as_mut().sync_layout_properties();
                    },
                );
            }),
        );

        self.as_mut().rust_mut().current_job = Some(handle);
    }

    /// Task 22 (Fix 2 amendment): re-derives `isAutomaticLayoutMode`/
    /// `canUndoLayout` from `layout_snapshot`/`history` and hands them,
    /// unconditionally, to the generated `set_is_automatic_layout_mode`/
    /// `set_can_undo_layout` setters — mirrors
    /// `crate::undo_bridge::qobject::UndoHistoryBridge::sync_availability`'s
    /// own identical "re-read and re-set every time; the generated setter's
    /// own equality guard suppresses a no-op notify" idiom (that module's
    /// own doc has the full rationale, unchanged here — no manual equality
    /// guard is needed in this function either).
    ///
    /// Called after every path that can change either value:
    /// [`Self::set_automatic_layout_mode`], [`Self::configure_layout_store`],
    /// [`Self::reset_layout`] (both its own synchronous pre-reset
    /// `history.commit` and its async post-reset completion), and
    /// [`Self::undo_layout`] (both its own synchronous `history.undo` and
    /// its async completion). `undo_layout`'s own completion is the one
    /// path where `isAutomaticLayoutMode` can genuinely flip, not just
    /// `canUndoLayout`: a `LayoutSnapshot` committed to `LayoutHistory`
    /// under one mode, restored after the user has since switched to the
    /// other via [`Self::set_automatic_layout_mode`] (which never itself
    /// touches `history`), carries its own recorded
    /// [`LayoutSnapshot::layout_mode`] back with it — a real, reachable
    /// sequence, not a hypothetical one: reset under Preserve (before/after
    /// both record Preserve) → switch to Automatic (touches
    /// `layout_snapshot` alone) → reset again under Automatic (before/after
    /// both record Automatic) → undo twice lands back on the *first*
    /// reset's own Preserve-mode entry, flipping the effective mode back
    /// without [`Self::set_automatic_layout_mode`] ever having been called
    /// again.
    fn sync_layout_properties(mut self: Pin<&mut Self>) {
        let automatic = self.layout_snapshot.layout_mode() == LayoutMode::Automatic;
        let can_undo = self
            .confirmed_workspace
            .as_ref()
            .map_or_else(|| self.history.can_undo(), |workspace| workspace.can_undo());
        self.as_mut().set_is_automatic_layout_mode(automatic);
        self.as_mut().set_can_undo_layout(can_undo);
    }

    /// Task 22: wires this controller to a `LayoutStore` (a future
    /// project-save-load adapter — no real implementation exists in this
    /// codebase yet, `pg_schema_core::layout::store`'s own module doc) and
    /// immediately attempts to load its persisted snapshot as this
    /// controller's own starting `layout_snapshot` baseline. A genuine
    /// `LayoutStoreError` — distinct from the missing-or-corrupt-data
    /// recovery `LayoutStore::load` already folds into `Ok` internally —
    /// degrades to an empty snapshot rather than panicking or propagating
    /// (spec.md's own exception: "Missing or corrupt layout data:
    /// automatic layout with a warning — never a crash"), logged as a
    /// `WARN` (this file's own "Fix 4" — a genuine `LayoutStore::load`
    /// failure that this method silently degrades from is exactly
    /// `docs/standards/logging-errors.md`'s "degraded paths are WARN, not
    /// ERROR: the app keeps working and says why", the same `tracing::warn!(
    /// %error, "...")` shape `crate::import_wizard::qobject::
    /// ImportWizardBridge::start_import`'s own "dropping a schema name that
    /// failed validation" WARN already establishes in this crate for an
    /// identical "log the swallowed error, then proceed on the degraded
    /// path" case). Plain Rust method, never `#[qinvokable]` — `Arc<dyn
    /// LayoutStore>` is not a QML-representable type, mirroring
    /// [`Self::configure`]'s identical shape; a future composition root
    /// calls this once, alongside `configure`, once a real adapter exists
    /// (`specs/project-save-load/`, not yet built — this is the same
    /// "documented, not yet wired to a live caller" posture this file's own
    /// module doc already establishes for `load_graph`'s cancel-on-supersede
    /// path). Syncs `isAutomaticLayoutMode` afterward (module doc's "Task 22
    /// amendment" section): the loaded snapshot may carry either mode.
    pub fn configure_layout_store(mut self: Pin<&mut Self>, store: Arc<dyn LayoutStore>) {
        let loaded = store.load().unwrap_or_else(|error| {
            tracing::warn!(
                %error,
                "configureLayoutStore: LayoutStore::load failed; falling back to an empty \
                 layout snapshot",
            );
            LayoutSnapshot::default()
        });
        let mut rust_mut = self.as_mut().rust_mut();
        rust_mut.layout_snapshot = loaded;
        rust_mut.store = Some(store);
        self.as_mut().sync_layout_properties();
    }

    /// Task 22: see
    /// `crate::definitions_model::qobject::DefinitionsModel::take_recovery_warning`
    /// — the identical one-shot drain, delegated to whatever `LayoutStore`
    /// [`Self::configure_layout_store`] was given. An empty string on a
    /// controller with no store configured, matching that method's own
    /// "safe to call unconditionally" contract.
    pub fn take_recovery_warning(mut self: Pin<&mut Self>) -> QString {
        let warning = self
            .as_mut()
            .rust_mut()
            .store
            .as_ref()
            .and_then(|store| store.take_recovery_warning());
        match warning {
            Some(warning) => QString::from(&warning),
            None => QString::default(),
        }
    }

    /// Task 22: non-consuming peek — see
    /// `crate::definitions_model::qobject::DefinitionsModel::has_recovery_warning`'s
    /// identical contract, applied here.
    pub fn has_recovery_warning(&self) -> bool {
        self.store
            .as_ref()
            .is_some_and(|store| store.has_recovery_warning())
    }
}

// --- Task 22: view-model tests over the real #[qobject], constructed
// directly with no QGuiApplication (mirrors `crate::undo_bridge`'s own
// identically-shaped, identically-justified precedent: plain QObject
// construction, property/field reads, and invokable calls need no running
// Qt application or event loop, *as long as none of them route through
// `CxxQtThread::queue(...)`* — every method exercised below
// (`is_automatic_layout_mode`/`set_automatic_layout_mode`/
// `reset_needs_confirmation`/`configure_layout_store`/
// `take_recovery_warning`/`has_recovery_warning`) is purely synchronous, so
// this restriction never bites here. `load_graph`/`reset_layout`/
// `undo_layout`/`drag_table`/`commit_table_drag`, by contrast, all marshal
// their real result through `CxxQtThread::queue(...)`, which only ever
// *posts* an event — nothing dispatches it without a real, running Qt event
// loop (this file's own module doc, "Task 20" section) — so the full,
// event-loop-driven round trip for those (including the "mode-switch on a
// real, populated diagram never moves it" and "confirm/cancel the reset"
// proofs) lives in `crates/ui/tests/diagram_canvas_layout_mode_qml.rs`
// instead, mirroring `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s
// own established QGuiApplication-based pattern. ---------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::layout::LayoutStoreError;
    use std::sync::Mutex;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    /// A `LayoutStore` test double mirroring
    /// `pg_schema_core::layout::store::FakeLayoutStore`'s own shape (that
    /// type is `pub(crate)` to `pg_schema_core` and so cannot be reused
    /// directly from this crate — this file's own local equivalent, the
    /// same "cannot be reused directly … stays local" precedent
    /// `crate::test_support`'s own module doc already documents for
    /// `FakeDbGateway`).
    struct FakeLayoutStore {
        snapshot: LayoutSnapshot,
        fail: bool,
        recovery_warning: Mutex<Option<String>>,
    }

    impl FakeLayoutStore {
        fn ok(snapshot: LayoutSnapshot) -> Self {
            Self {
                snapshot,
                fail: false,
                recovery_warning: Mutex::new(None),
            }
        }

        /// The recovered-corrupt-data case: `LayoutStore::load` still
        /// succeeds (`store.rs`'s own doc — a corrupt file is never
        /// surfaced as a `load` error), but a recovery warning is now
        /// pending, exactly as the real, future adapter would leave it.
        fn ok_with_recovery_warning(snapshot: LayoutSnapshot, reason: &str) -> Self {
            Self {
                snapshot,
                fail: false,
                recovery_warning: Mutex::new(Some(reason.to_string())),
            }
        }

        /// A genuine, unrecoverable failure — distinct from the recovered-
        /// corrupt-data case above (`store.rs`'s own doc: neither
        /// `LayoutStoreError` variant covers a merely missing or corrupt
        /// file).
        fn failing() -> Self {
            Self {
                snapshot: LayoutSnapshot::new(),
                fail: true,
                recovery_warning: Mutex::new(None),
            }
        }
    }

    impl LayoutStore for FakeLayoutStore {
        fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError> {
            if self.fail {
                return Err(LayoutStoreError::LoadFailed("simulated".to_string()));
            }
            Ok(self.snapshot.clone())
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

    // --- Mode toggle: basic plumbing, no event loop needed ------------------

    #[test]
    fn a_fresh_controller_defaults_to_preserve_mode() {
        let controller = qobject::DiagramLayoutController::new();
        assert!(!controller.is_automatic_layout_mode());
    }

    #[test]
    fn set_automatic_layout_mode_flips_the_read_and_touches_nothing_else() {
        let mut controller = qobject::DiagramLayoutController::new();

        controller.pin_mut().set_automatic_layout_mode(true);
        assert!(controller.is_automatic_layout_mode());
        assert!(
            controller.rust().graph.is_none(),
            "switching the mode flag alone must never touch the retained graph"
        );
        assert!(
            controller.rust().arrangement.is_none(),
            "switching the mode flag alone must never touch the retained arrangement"
        );

        controller.pin_mut().set_automatic_layout_mode(false);
        assert!(!controller.is_automatic_layout_mode());
    }

    // --- Reset confirmation: pure-plumbing proof -----------------------------

    #[test]
    fn reset_needs_confirmation_reflects_the_underlying_layout_snapshot() {
        let controller = qobject::DiagramLayoutController::new();
        assert!(
            !controller.reset_needs_confirmation(),
            "a fresh controller has no positions at all, let alone a user-owned one"
        );
    }

    // --- Corrupt-layout warning: the adapter-facing take/has surface --------

    #[test]
    fn a_controller_with_no_store_configured_never_has_a_pending_warning() {
        let mut controller = qobject::DiagramLayoutController::new();

        assert!(!controller.has_recovery_warning());
        assert_eq!(controller.pin_mut().take_recovery_warning().to_string(), "");
    }

    #[test]
    fn configure_layout_store_seeds_layout_snapshot_from_a_healthy_store() {
        let mut seeded = LayoutSnapshot::new();
        seeded.set_position(NodePosition::new(id("a"), Position::new(3.0, 4.0), true));
        let store: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::ok(seeded.clone()));

        let mut controller = qobject::DiagramLayoutController::new();
        controller.pin_mut().configure_layout_store(store);

        assert_eq!(controller.rust().layout_snapshot, seeded);
        assert!(!controller.has_recovery_warning());
    }

    #[test]
    fn a_recovered_corrupt_layout_surfaces_the_warning_through_take_and_has() {
        let store: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::ok_with_recovery_warning(
            LayoutSnapshot::new(),
            "layout.json was corrupt",
        ));

        let mut controller = qobject::DiagramLayoutController::new();
        controller.pin_mut().configure_layout_store(store);

        assert!(controller.has_recovery_warning());
        assert!(
            controller.has_recovery_warning(),
            "peeking must be repeatable — it must never drain the warning"
        );
        assert_eq!(
            controller.pin_mut().take_recovery_warning().to_string(),
            "layout.json was corrupt"
        );
        assert!(
            !controller.has_recovery_warning(),
            "once taken, the peek must reflect that nothing is pending anymore"
        );
    }

    #[test]
    fn a_genuine_store_failure_never_panics_and_falls_back_to_an_empty_snapshot() {
        let store: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::failing());

        let mut controller = qobject::DiagramLayoutController::new();
        // Must not panic — spec.md's own exception: "never a crash".
        controller.pin_mut().configure_layout_store(store);

        assert_eq!(controller.rust().layout_snapshot, LayoutSnapshot::new());
        assert!(
            !controller.has_recovery_warning(),
            "a genuine, unrecoverable store failure is distinct from a recovered corrupt file — \
             LayoutStore::load's own contract folds only the latter into a recovery warning"
        );
    }
}
