//! `DiagramCanvas.qml`'s own pan/zoom/drag interaction smoke test
//! (`specs/diagram-layout/tasks.md` task 20, "pan/zoom/drag interaction with
//! live re-route"). Drives the real, shipped `crates/ui/qml/DiagramCanvas.qml`
//! through a real, offscreen `QQmlApplicationEngine`, bound to a real
//! `DiagramTableModel`/`DiagramConnectorModel`/`DiagramLayoutController`
//! triple — mirrors `crates/ui/tests/diagram_canvas_qml.rs`'s own precedent
//! (task 19) of loading the real, shipped component directly, extended here
//! to the *interactive* surface that file's own module doc explicitly scoped
//! out ("Deliberately no pan/zoom/drag").
//!
//! ## What this proves that `crate::diagram_canvas_state`'s own unit tests
//! ## cannot
//!
//! `crates/ui/src/diagram_canvas_state.rs`'s own test suite already proves
//! `compute_drag_reroute`'s placement/routing correctness exhaustively, in
//! isolation, against plain Rust values, and `crates/app/src/composition.rs`'s
//! own wiring proof already proves the real `LayoutJobRunner` genuinely
//! delivers a real drag-reroute outcome through `submit_drag_reroute_job`.
//! What only a real Qt event loop, loading the real QML, can prove:
//!
//! - `contentArea`'s own `scale`/`x` genuinely transform the *rendered*
//!   table delegates — i.e. tables/connectors are truly nested inside the
//!   pan/zoom wrapper, not siblings that would silently ignore it.
//! - `DiagramLayoutController::dragTable`/`commitTableDrag` — called here
//!   exactly as `DiagramCanvas.qml`'s own per-table `DragHandler`/
//!   `dragThrottle` `Timer` would call them (`crates/ui/tests/
//!   import_wizard_qml.rs`'s own "the real component's own functions... not
//!   synthetic clicks" precedent, applied to this controller's own public
//!   invokables rather than to a raw, synthesized pointer-drag gesture) —
//!   genuinely reach the real controller, reroute through the real engine,
//!   and land back on the real `DiagramTableModel`/`DiagramConnectorModel`
//!   `crates/ui/qml/DiagramCanvas.qml`'s real `Repeater`s are bound to.
//! - The documented split between the two invokables actually holds at
//!   runtime: a live `dragTable` tick updates *only* the rendered
//!   connectors, never the table model (`crate::diagram_layout_controller`'s
//!   own "What gets persisted back onto `self`, and when" section); a
//!   `commitTableDrag` updates *both*.
//!
//! ## Why a synchronous fake `LayoutJobSubmitter`, not the real `LayoutJobRunner`
//!
//! `crates/app/src/composition.rs`'s own wiring proof already exercises the
//! real, asynchronous `LayoutJobRunner` for both `submit_layout_job` and
//! `submit_drag_reroute_job`; this file's own job is proving the QML/bridge
//! hand-off, not re-proving the background runtime. A synchronous fake
//! (`on_complete(compute())`, inline) — the identical fixture
//! `crate::diagram_canvas_state`'s own tests already use — still exercises
//! every real `CxxQtThread::queue(...)` marshal this task's own code adds
//! (queuing still only *posts* an event regardless of which thread the
//! `queue` call itself runs on; nothing dispatches it until the real Qt
//! event loop this test drives via `app.exec()` actually runs an iteration
//! — `crates/ui/tests/import_wizard_qml.rs`'s own "Why `app.exec()`..."
//! section), without this file needing its own background runtime.
//!
//! ## Why `app.exec()` + `Qt.quit()`, and three sequential timers
//!
//! Same reasoning as every sibling QML test file in this crate (`cxx-qt-lib`
//! 0.9.1 exposes no `QCoreApplication::processEvents` equivalent). Three
//! timers, not one, because each of `load_graph`/`dragTable`/`commitTableDrag`
//! posts its own `CxxQtThread::queue(...)` closures that need a *further*
//! event-loop turn to actually land — `initialSnapshotTimer` reads the
//! settled result of the initial `load_graph` (called directly from Rust,
//! before the engine even starts, module doc's own "Why a synchronous fake"
//! section) and then calls `dragTable`; `afterDragTimer` reads the
//! settled result of that live tick and then calls `commitTableDrag`;
//! `afterCommitTimer` reads the final, committed result and quits.
//!
//! ## The second `#[test]`: a commit still in flight when a different
//! ## table's drag starts must still reach the models
//!
//! `crate::diagram_layout_controller`'s own module doc, "Throttling and
//! coalescing", documents a cross-gesture race its two-field
//! `live_tick_job`/`commit_job` split (rather than one shared field) exists
//! to fix: a `commitTableDrag` job still in flight when the user immediately
//! starts dragging a *different* table must not be silently cancelled by
//! that new drag's own first `dragTable` live tick. [`synchronous_submitter`]
//! cannot exercise this at all — it delivers every job the instant it is
//! submitted, so there is never a window in which a second job could be
//! submitted while a first is still pending. [`deferred_submitter`] below is
//! this file's second fake: it parks every submission in a shared queue
//! (returning a real, working [`CancellationHandle`] that a subsequent
//! `cancel()` call actually marks) and only ever calls a job's `compute`/
//! `on_complete` when the test itself calls [`deliver_next`] — the
//! deterministic-gate shape `crates/app/src/layout_jobs.rs`'s own
//! `cancelling_a_job_suppresses_the_callback_but_the_computation_still_completes`
//! test already established for forcing an ordering rather than racing for
//! it, applied here at this crate's own bridge layer instead of that
//! module's background-runtime layer.
//!
//! `a_commit_job_still_in_flight_when_a_different_table_starts_dragging_still_reaches_the_models`,
//! below, drives the whole sequence (commit table A, live-tick table B
//! before A's commit delivers, then deliver A's commit) from plain Rust
//! `CxxQtThread::queue(...)` hops chained directly on the real controller —
//! `drag_table`/`commit_table_drag` are ordinary `pub fn`s on
//! `qobject::DiagramLayoutController`, callable directly the same way this
//! file's first test already calls `load_graph` directly, without needing
//! QML to invoke them. QML's only remaining job in that second test is
//! reading back the real, rendered `DiagramCanvas` table delegate once
//! everything above has settled, and quitting — this file's own established
//! `app.exec()` + `Qt.quit()` pattern, just with the drag/commit sequencing
//! itself moved onto the Rust side of the boundary since only Rust can run
//! [`deliver_next`].
//!
//! ## The third `#[test]`: F1 (cascade-review amendment) — a large-schema
//! ## drag/commit cycle must never collapse an already-settled reveal window
//!
//! `crate::diagram_canvas_state`'s own "Task 21 amendment" module-doc
//! section already proves the underlying fix at the pure Rust
//! `TableNodeModelState`/`ConnectorModelState` layer, in isolation.
//! [`a_large_schema_drag_and_commit_cycle_never_collapses_the_already_settled_reveal_window`],
//! below, is the QML-level counterpart: it loads a real schema above
//! `crate::diagram_canvas_state::REVEAL_BATCH_SIZE` rows (mirroring
//! `crates/ui/tests/diagram_canvas_progressive_rendering_qml.rs`'s own
//! large-row-count fixtures), waits for the real `revealTimer` to settle it
//! fully — exactly `crate::diagram_layout_controller`'s real `load_graph`
//! path, not a synthesized model row set — then drives the same
//! `dragTable`/`commitTableDrag` sequence this file's first test already
//! proves reaches the real models, and asserts the real, rendered
//! `Repeater`s never report fewer rows than the schema's own full row count
//! at any point after either call. Before the fix, both calls' own
//! `set_rows` unconditionally collapsed the reveal window back to
//! `REVEAL_BATCH_SIZE`, which this test would catch immediately: the
//! post-drag/post-commit counts would read `REVEAL_BATCH_SIZE`, not the
//! real, full row count.
//!
//! **Why the post-drag/post-commit reads are driven by each model's own
//! `onModelReset` signal, not a fixed-delay `Timer` like every other
//! sequencing step in this file.** At this test's own row count
//! (`REVEAL_BATCH_SIZE + 10`), a collapsed reveal window self-heals after
//! exactly *one* real `revealTimer` catch-up tick (`DiagramCanvas.qml`'s own
//! 24 ms cadence) — so any `Timer`-based read with an interval generous
//! enough to reliably let the drag/commit's own queued
//! `CxxQtThread::queue(...)` reset land (this file's other sequencing
//! `Timer`s all use 60 ms) would, just as reliably, also let that one
//! catch-up tick land first, silently masking the very regression this test
//! exists to catch — proven the hard way while authoring this test: an
//! earlier, `Timer`-based version of this exact test passed even against
//! the unfixed, pre-amendment `set_rows`. `LARGE_DRAG_WRAPPER_QML`'s own
//! `Connections.onModelReset` handlers instead capture the real, rendered
//! `Repeater` count *synchronously* — in the same call stack as the model's
//! own reset signal, a direct, same-thread Qt connection — which is
//! strictly before the event loop can process any later, separately
//! scheduled `revealTimer` tick, closing that window entirely rather than
//! trying to out-time it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::layout::{LayoutGraph, LayoutNode, NodeKind};
use pg_schema_core::model::EntityId;
use pg_schema_core::ports::CancellationHandle;

use ui::diagram_canvas_state::{DiagramLayoutOutcome, LayoutJobSubmitter, REVEAL_BATCH_SIZE};
use ui::diagram_connector_model::qobject::DiagramConnectorModel;
use ui::diagram_layout_controller::qobject::DiagramLayoutController;
use ui::diagram_table_model::qobject::DiagramTableModel;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;

/// `DiagramCanvas.qml`'s own `translationBridge` property (task 22) is a
/// `required property` — this supplies a real, working one to every wrapper
/// below, mirroring `crates/ui/tests/workspace_model_qml.rs`'s own
/// identically-shaped fixture; this file has nothing of its own to prove
/// about translation.
struct NoopPersister;
impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

fn configured_translation_bridge() -> cxx::UniquePtr<TranslationBridge> {
    let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = Arc::new(Resolver::new());
    let persister: Arc<dyn LanguageOverridePersister> = Arc::new(NoopPersister);

    let mut bridge = TranslationBridge::new();
    bridge.pin_mut().configure(
        registry,
        resolver,
        LanguageOverride::Specific("en".to_string()),
        None,
        persister,
    );
    bridge
}

/// See `crate::diagram_canvas_state::tests::submit_layout_job_tests`'s own
/// identically-shaped, identically-justified fixture — module doc's own
/// "Why a synchronous fake" section.
struct NoopHandle;
impl CancellationHandle for NoopHandle {
    fn cancel(&self) {}
    fn is_cancelled(&self) -> bool {
        false
    }
}

fn synchronous_submitter() -> LayoutJobSubmitter {
    std::sync::Arc::new(|compute, on_complete| {
        on_complete(compute());
        Box::new(NoopHandle)
    })
}

// --- Deferred-delivery fake: reproduces the cross-gesture commit-vs-live-
// tick cancellation race (module doc's own "The second `#[test]`" section,
// `crate::diagram_layout_controller`'s own "Throttling and coalescing"
// section for the production-side fix this proves) --------------------------

/// One submitted-but-not-yet-delivered job: `compute`/`on_complete` exactly
/// as a real [`LayoutJobSubmitter`] call hands them over, plus the
/// [`DeferredHandle`] this submission returned its own shared `cancelled`
/// flag — checked at delivery time in [`deliver_next`], mirroring
/// `crates/app/src/layout_jobs.rs`'s own "Cancellation policy": `cancel()`
/// suppresses delivery. This fake has no real background thread for
/// `compute` to keep running on regardless of cancellation the way that
/// module's real, `spawn_blocking`-backed jobs do — there is nothing further
/// to prove about that half here, only about which handle a given
/// controller call cancels.
type PendingJob = (
    Box<dyn FnOnce() -> DiagramLayoutOutcome + Send>,
    Box<dyn FnOnce(DiagramLayoutOutcome) + Send>,
    Arc<AtomicBool>,
);

/// Jobs submitted through [`deferred_submitter`], oldest first — parked here
/// until the test explicitly calls [`deliver_next`].
type PendingQueue = Arc<Mutex<VecDeque<PendingJob>>>;

/// Unlike [`NoopHandle`], `cancel()` here does something real: it flips the
/// shared flag [`deliver_next`] checks before ever invoking a parked job's
/// `on_complete`.
struct DeferredHandle {
    cancelled: Arc<AtomicBool>,
}

impl CancellationHandle for DeferredHandle {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// A [`LayoutJobSubmitter`] fake that never delivers inline (unlike
/// [`synchronous_submitter`]): every submission is parked in `queue`,
/// letting the test control exactly when — and in what order — each job's
/// `on_complete` fires. That control is the whole point: reproducing
/// `DiagramLayoutController`'s cross-gesture cancellation race needs a real
/// window in which a commit job is still pending when a second, unrelated
/// job gets submitted, and [`synchronous_submitter`] never has one.
fn deferred_submitter(queue: PendingQueue) -> LayoutJobSubmitter {
    Arc::new(move |compute, on_complete| {
        let cancelled = Arc::new(AtomicBool::new(false));
        queue
            .lock()
            .expect("test-only mutex, never poisoned")
            .push_back((compute, on_complete, Arc::clone(&cancelled)));
        Box::new(DeferredHandle { cancelled })
    })
}

/// Pops and runs the oldest still-pending job — honoring cancellation
/// exactly like the real runner: a job whose handle was cancelled before
/// this call never invokes its `on_complete` (mirrors
/// `crates/app/src/layout_jobs.rs`'s own "Cancellation policy").
fn deliver_next(queue: &PendingQueue) {
    let job = queue
        .lock()
        .expect("test-only mutex, never poisoned")
        .pop_front();
    if let Some((compute, on_complete, cancelled)) = job
        && !cancelled.load(Ordering::SeqCst)
    {
        on_complete(compute());
    }
}

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

/// A small, real two-table, one-edge diagram — enough for a real placement
/// and a real routed connector to exist.
fn sample_graph() -> LayoutGraph {
    let mut graph = LayoutGraph::new();
    graph
        .add_node(LayoutNode::new(
            id("tbl_orders"),
            "sales.orders",
            NodeKind::Table,
        ))
        .unwrap();
    graph
        .add_node(LayoutNode::new(
            id("tbl_customers"),
            "sales.customers",
            NodeKind::Table,
        ))
        .unwrap();
    graph
        .add_edge(id("tbl_orders"), id("tbl_customers"))
        .unwrap();
    graph
}

/// A chain graph of `n` nodes (`c0`, `c1`, ..., `c{n-1}`) with `n - 1`
/// sequential edges — this file's own module doc, "The third `#[test]`"
/// section: large enough, at `n = REVEAL_BATCH_SIZE + 10`, to need two
/// progressive-reveal batches for both the table model (`n` rows) and the
/// connector model (`n - 1` rows), while staying small enough for a real
/// `compute_layout`/`compute_drag_reroute` pass to run fast and
/// deterministically inside a unit test.
fn large_chain_graph(n: usize) -> LayoutGraph {
    let mut graph = LayoutGraph::new();
    for i in 0..n {
        graph
            .add_node(LayoutNode::new(
                id(&format!("c{i}")),
                format!("s.c{i}"),
                NodeKind::Table,
            ))
            .unwrap();
    }
    for i in 0..n - 1 {
        graph
            .add_edge(id(&format!("c{i}")), id(&format!("c{}", i + 1)))
            .unwrap();
    }
    graph
}

const WRAPPER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property DiagramTableModel tableModel
    required property DiagramConnectorModel connectorModel
    required property DiagramLayoutController layoutController
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    DiagramCanvas {
        id: canvas
        tableModel: root.tableModel
        connectorModel: root.connectorModel
        layoutController: root.layoutController
        translationBridge: root.translationBridge
    }

    // Finds the "tbl_orders" delegate by its own real `nodeId` role, rather
    // than assuming a row index/ordering the placement engine does not
    // promise.
    function findOrdersDelegate() {
        for (let i = 0; i < canvas.tableRepeater.count; i++) {
            const item = canvas.tableRepeater.itemAt(i);
            if (item && item.model.nodeId === "tbl_orders") {
                return item;
            }
        }
        return null;
    }

    function recordConnectorFirstPoint(key) {
        for (let i = 0; i < canvas.connectorRepeater.count; i++) {
            const shape = canvas.connectorRepeater.itemAt(i);
            if (!shape) {
                continue;
            }
            const polyline = shape.data[0].pathElements[0];
            root.probe.record(key + "-point-count", polyline.path.length.toString());
            root.probe.record(key + "-point-0-x", polyline.path[0].x.toString());
            root.probe.record(key + "-point-0-y", polyline.path[0].y.toString());
        }
    }

    Timer {
        id: initialSnapshotTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const delegate = root.findOrdersDelegate();
            root.probe.record("initial-table-count", canvas.tableRepeater.count.toString());
            root.probe.record("initial-orders-x", delegate.x.toString());
            root.probe.record("initial-orders-y", delegate.y.toString());

            // Pan/zoom structural proof: contentArea.x/scale were set in
            // Component.onCompleted, below; the mapped position of a real
            // delegate, relative to `canvas` itself (DiagramCanvas's own
            // root Item -- mapToItem needs an Item, not `root`, a Window),
            // must match plain arithmetic through contentArea's own
            // reported x/scale -- proving the delegate is genuinely nested
            // inside, and transformed by, contentArea, not a sibling that
            // would silently ignore it.
            const mapped = delegate.mapToItem(canvas, 0, 0);
            root.probe.record("mapped-orders-x", mapped.x.toString());
            const expected = canvas.contentArea.x + delegate.x * canvas.contentArea.scale;
            root.probe.record("expected-mapped-orders-x", expected.toString());

            root.recordConnectorFirstPoint("initial");

            root.layoutController.dragTable("tbl_orders", 5000, 6000);
            afterDragTimer.running = true;
        }
    }

    Timer {
        id: afterDragTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const delegate = root.findOrdersDelegate();
            root.probe.record("after-drag-orders-x", delegate.x.toString());
            root.probe.record("after-drag-orders-y", delegate.y.toString());
            root.recordConnectorFirstPoint("after-drag");

            root.layoutController.commitTableDrag("tbl_orders", 5000, 6000);
            afterCommitTimer.running = true;
        }
    }

    Timer {
        id: afterCommitTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            // commitTableDrag resets the table model itself, so this is a
            // *fresh* delegate, freshly bound to the model's own current
            // row -- unlike dragTable, whose own live position lives only
            // in the delegate's own directly-assigned x/y (module doc's own
            // "What gets persisted back onto `self`" section).
            const delegate = root.findOrdersDelegate();
            root.probe.record("after-commit-orders-x", delegate.x.toString());
            root.probe.record("after-commit-orders-y", delegate.y.toString());
            root.probe.record("after-commit-model-x", delegate.model.x.toString());
            root.probe.record("after-commit-model-y", delegate.model.y.toString());
            root.recordConnectorFirstPoint("after-commit");
            Qt.quit();
        }
    }

    Component.onCompleted: {
        // Set from the very start, before any model row has even landed --
        // proving the pan/zoom transform is genuinely live the moment the
        // content wrapper exists, not something a later interaction merely
        // happens to also apply.
        canvas.contentArea.x = 137;
        canvas.contentArea.y = 41;
        canvas.contentArea.scale = 2.0;
        initialSnapshotTimer.running = true;
    }
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn pan_zoom_transform_and_the_drag_to_commit_round_trip_reach_the_real_models() {
    // SAFETY: this is the only `#[test]` in this file, so exactly one
    // process runs it under `cargo-nextest` (TESTING.md's primary runner)
    // regardless — mirrors every sibling QML test file's own identical
    // `QT_QPA_PLATFORM` note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );

    // Called directly from Rust, before the engine loads any QML -- module
    // doc's own "Why `app.exec()`..." section: the synchronous fake
    // submitter completes this inline, posting (not yet dispatching) the
    // real `DiagramLayoutOutcome` onto both sibling models plus this
    // controller's own retained arrangement.
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("tableModel"),
        qobject_to_qvariant(table_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectorModel"),
        qobject_to_qvariant(connector_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("layoutController"),
        qobject_to_qvariant(layout_controller.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    engine.as_mut().set_initial_properties(&initial_properties);

    let loaded = std::sync::Arc::new(std::sync::Mutex::new(false));
    let loaded_flag = std::sync::Arc::clone(&loaded);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine.as_mut().load_data(
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///diagram_canvas_interaction_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the full pan/zoom/drag/commit sequence must settle well within the 5 s backstop"
    );

    // --- Initial state: a real placement, two tables, one connector --------
    assert_eq!(recorded(&mut probe, "initial-table-count"), "2");

    // --- Pan/zoom: the delegate's real, mapped on-screen position must
    // match plain arithmetic through contentArea's own reported x/scale ----
    assert_eq!(
        recorded(&mut probe, "mapped-orders-x"),
        recorded(&mut probe, "expected-mapped-orders-x"),
        "a real table delegate's mapped on-screen position must reflect contentArea's own pan/\
         zoom transform -- proving it is genuinely nested inside contentArea, not a sibling that \
         would silently ignore it"
    );

    // --- dragTable (live tick): connectors move, the table model does not -
    assert_eq!(
        recorded(&mut probe, "after-drag-orders-x"),
        recorded(&mut probe, "initial-orders-x"),
        "a live dragTable tick must never move the table model's own delegate position -- only \
         the DragHandler's own direct x/y assignment does that, visually, with no Rust round trip"
    );
    assert_eq!(
        recorded(&mut probe, "after-drag-orders-y"),
        recorded(&mut probe, "initial-orders-y"),
    );
    assert_ne!(
        recorded(&mut probe, "after-drag-point-0-x"),
        recorded(&mut probe, "initial-point-0-x"),
        "a live dragTable tick must recompute and apply the real connector route around the new, \
         live position"
    );

    // --- commitTableDrag: the table model itself now reflects the final,
    // authoritative position ------------------------------------------------
    assert_eq!(
        recorded(&mut probe, "after-commit-model-x"),
        "5000",
        "commitTableDrag must persist the exact final position onto the real table model"
    );
    assert_eq!(recorded(&mut probe, "after-commit-model-y"), "6000");
    assert_eq!(
        recorded(&mut probe, "after-commit-orders-x"),
        recorded(&mut probe, "after-commit-model-x"),
        "once the table model itself is reset (commitTableDrag, unlike dragTable), the real, \
         freshly-bound Repeater delegate must reflect the exact committed position"
    );
    assert_eq!(
        recorded(&mut probe, "after-commit-orders-y"),
        recorded(&mut probe, "after-commit-model-y"),
    );
}

// --- Fix 1: a commit still in flight when a different table starts
// dragging must still reach the models (module doc's own "The second
// `#[test]`" section) ---------------------------------------------------

/// Table A's own committed final position — deliberately far from
/// [`sample_graph`]'s own initial placement, so a delegate that never
/// received it (the pre-fix, shared-field bug) is unambiguously
/// distinguishable from one that did.
const COMMITTED_X: f64 = 4321.0;
const COMMITTED_Y: f64 = 8765.0;

const RACE_WRAPPER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property DiagramTableModel tableModel
    required property DiagramConnectorModel connectorModel
    required property DiagramLayoutController layoutController
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    DiagramCanvas {
        id: canvas
        tableModel: root.tableModel
        connectorModel: root.connectorModel
        layoutController: root.layoutController
        translationBridge: root.translationBridge
    }

    function findDelegate(nodeId) {
        for (let i = 0; i < canvas.tableRepeater.count; i++) {
            const item = canvas.tableRepeater.itemAt(i);
            if (item && item.model.nodeId === nodeId) {
                return item;
            }
        }
        return null;
    }

    // The entire commit/drag race itself is orchestrated from Rust, chained
    // through `CxxQtThread::queue(...)` hops on the real controller (this
    // file's own module doc, "The second `#[test]`" section) -- by the time
    // QML even loads, that chain is already scheduled. This timer's own job
    // is only to let every one of those hops actually settle (a small,
    // fixed number of event-loop turns, each landing in well under a
    // millisecond in practice) and then read the real, rendered result --
    // generous relative to what is actually needed, bounded by
    // `timeoutTimer` above if something genuinely hangs.
    Timer {
        id: settleTimer
        interval: 250
        running: true
        repeat: false
        onTriggered: {
            const delegate = root.findDelegate("tbl_orders");
            root.probe.record("orders-found", delegate ? "true" : "false");
            if (delegate) {
                root.probe.record("orders-model-x", delegate.model.x.toString());
                root.probe.record("orders-model-y", delegate.model.y.toString());
            }
            Qt.quit();
        }
    }
}
"#;

#[test]
fn a_commit_job_still_in_flight_when_a_different_table_starts_dragging_still_reaches_the_models() {
    // SAFETY: `cargo-nextest` (TESTING.md's primary runner) gives every
    // `#[test]` fn its own process regardless of how many live in one file
    // — the sibling test above's identical note applies here too.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();

    let queue: PendingQueue = Arc::new(Mutex::new(VecDeque::new()));
    let controller_thread = layout_controller.pin_mut().qt_thread();

    layout_controller.pin_mut().configure(
        deferred_submitter(Arc::clone(&queue)),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );

    // The initial placement: submitted, then delivered right here on the
    // calling thread, before the engine even starts -- same shape as the
    // sibling test's own direct `load_graph` call. Its own `on_complete`
    // posts three further `.queue(...)` closures (table/connector rows,
    // `self.arrangement`) that still need a real event-loop turn to land.
    layout_controller.pin_mut().load_graph(sample_graph());
    deliver_next(&queue);

    // Schedule the actual race through the *same* `controller_thread`
    // handle `load_graph`'s own completion already posted its own
    // `self.arrangement` assignment through: FIFO delivery on that one
    // target queue guarantees this closure cannot run before
    // `self.arrangement` is populated, which both `commitTableDrag`/
    // `dragTable` require (else a silent no-op,
    // `crate::diagram_layout_controller`'s own doc).
    let queue_for_delivery = Arc::clone(&queue);
    let _ = controller_thread.queue(
        move |mut controller: std::pin::Pin<&mut DiagramLayoutController>| {
            // Table A's drag gesture ends first: `commitTableDrag` marks it
            // user-owned and submits its own finalize job -- deliberately
            // parked in `queue`, not delivered yet, simulating the
            // genuinely plausible window where a reroute job is still
            // computing when the very next gesture already starts
            // (`diagram_layout_controller.rs`'s own module doc, "Task 20").
            controller.as_mut().commit_table_drag(
                &QString::from("tbl_orders"),
                COMMITTED_X,
                COMMITTED_Y,
            );

            // Before that commit has delivered, the user starts dragging a
            // *different* table, B -- one live tick, not a commit. Before
            // this fix, this call would cancel A's still in-flight commit
            // job (the two shared one field); after the fix it must not.
            controller
                .as_mut()
                .drag_table(&QString::from("tbl_customers"), 10.0, 20.0);

            // Deliver A's commit job now, from a further, later turn --
            // after both calls above have already decided which handles to
            // cancel.
            let inner_controller_thread = controller.as_mut().qt_thread();
            let _ = inner_controller_thread.queue(
                move |_controller: std::pin::Pin<&mut DiagramLayoutController>| {
                    deliver_next(&queue_for_delivery);
                },
            );
        },
    );

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("tableModel"),
        qobject_to_qvariant(table_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectorModel"),
        qobject_to_qvariant(connector_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("layoutController"),
        qobject_to_qvariant(layout_controller.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    engine.as_mut().set_initial_properties(&initial_properties);

    let loaded = std::sync::Arc::new(std::sync::Mutex::new(false));
    let loaded_flag = std::sync::Arc::clone(&loaded);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine.as_mut().load_data(
        &QByteArray::from(RACE_WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///diagram_canvas_race_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the drag/commit race must settle well within the 5 s backstop"
    );
    assert_eq!(
        recorded(&mut probe, "orders-found"),
        "true",
        "the committed table must still have a row in the real table model"
    );
    assert_eq!(
        recorded(&mut probe, "orders-model-x"),
        COMMITTED_X.to_string(),
        "a commit job still in flight when a different table starts dragging must still reach \
         the table model once it delivers -- a new drag gesture on a different table must never \
         cancel a still-in-flight commit from an earlier, unrelated one (Fix 1)"
    );
    assert_eq!(
        recorded(&mut probe, "orders-model-y"),
        COMMITTED_Y.to_string()
    );
}

// --- F1 (cascade-review amendment): a large-schema drag/commit cycle must
// never collapse an already-settled reveal window (this file's own module
// doc, "The third `#[test]`" section) ----------------------------------------

// This wrapper deliberately does NOT read the post-drag/post-commit counts
// from a fixed-delay Timer the way this file's other wrappers do: a
// REVEAL_BATCH_SIZE + 10-row schema needs only one more revealTimer catch-up
// tick (DiagramCanvas.qml's own 24 ms cadence) to self-heal a collapsed
// reveal window back to full — a Timer-based read with any interval
// generous enough to let the queued CxxQtThread::queue(...) reset actually
// land would just as reliably let that catch-up tick land too, silently
// masking the very regression this test exists to catch. Instead, each
// `onModelReset` handler below captures the real, rendered Repeater count
// *synchronously*, in the same call stack as the model's own reset signal
// (a direct, same-thread Qt connection) — strictly before the event loop
// can process any later, separately-scheduled revealTimer tick, so there is
// no window in which a collapse could go unobserved. The `watching*` flags
// distinguish which reset this handler is currently listening for (the
// initial load's own reset must not be mistaken for the drag's, and the
// drag's connector reset must not be mistaken for the commit's).
const LARGE_DRAG_WRAPPER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property DiagramTableModel tableModel
    required property DiagramConnectorModel connectorModel
    required property DiagramLayoutController layoutController
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    property bool watchingDragReset: false
    property bool watchingCommitTableReset: false
    property bool watchingCommitConnectorReset: false

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    DiagramCanvas {
        id: canvas
        tableModel: root.tableModel
        connectorModel: root.connectorModel
        layoutController: root.layoutController
        translationBridge: root.translationBridge
    }

    function maybeFinish() {
        if (!root.watchingCommitTableReset && !root.watchingCommitConnectorReset) {
            Qt.quit();
        }
    }

    Connections {
        target: root.connectorModel
        function onModelReset() {
            if (root.watchingDragReset) {
                // The live dragTable tick's own connector-model reset --
                // captured synchronously, the instant it happens (F1).
                root.probe.record("after-drag-connector-count", canvas.connectorRepeater.count.toString());
                root.watchingDragReset = false;

                root.watchingCommitTableReset = true;
                root.watchingCommitConnectorReset = true;
                root.layoutController.commitTableDrag("c1", 5000, 6000);
            } else if (root.watchingCommitConnectorReset) {
                root.probe.record("after-commit-connector-count", canvas.connectorRepeater.count.toString());
                root.watchingCommitConnectorReset = false;
                root.maybeFinish();
            }
        }
    }

    Connections {
        target: root.tableModel
        function onModelReset() {
            if (root.watchingCommitTableReset) {
                root.probe.record("after-commit-table-count", canvas.tableRepeater.count.toString());
                root.watchingCommitTableReset = false;
                root.maybeFinish();
            }
        }
    }

    // Waits for the initial load_graph's own progressive reveal to fully
    // settle before the drag/commit cycle below even starts -- generous
    // relative to what full reveal actually needs at this test's own row
    // count (crates/ui/tests/diagram_canvas_progressive_rendering_qml.rs's
    // own identical 800 ms figure and rationale). This settle wait, unlike
    // the post-drag/post-commit reads above, has no race to avoid: it is
    // deliberately meant to run well after every real revealTimer tick has
    // already finished.
    Timer {
        id: settleTimer
        interval: 800
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("settled-table-count", canvas.tableRepeater.count.toString());
            root.probe.record("settled-connector-count", canvas.connectorRepeater.count.toString());

            // Live drag tick: connector model only (crate::diagram_layout_controller's
            // own "The drag-to-reroute pipeline" section) -- exactly what
            // DiagramCanvas.qml's own per-table dragThrottle Timer calls.
            root.watchingDragReset = true;
            root.layoutController.dragTable("c1", 5000, 6000);
        }
    }
}
"#;

#[test]
fn a_large_schema_drag_and_commit_cycle_never_collapses_the_already_settled_reveal_window() {
    // SAFETY: see the sibling tests' own identical note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );

    // More than one REVEAL_BATCH_SIZE-sized batch for both models (`total`
    // table rows, `total - 1` connector rows) -- this file's own module
    // doc, "The third `#[test]`" section.
    let total = REVEAL_BATCH_SIZE + 10;
    let connector_total = total - 1;
    layout_controller
        .pin_mut()
        .load_graph(large_chain_graph(total));

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("tableModel"),
        qobject_to_qvariant(table_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectorModel"),
        qobject_to_qvariant(connector_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("layoutController"),
        qobject_to_qvariant(layout_controller.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    engine.as_mut().set_initial_properties(&initial_properties);

    let loaded = std::sync::Arc::new(std::sync::Mutex::new(false));
    let loaded_flag = std::sync::Arc::clone(&loaded);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine.as_mut().load_data(
        &QByteArray::from(LARGE_DRAG_WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///diagram_canvas_large_drag_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the initial settle plus the drag/commit cycle must complete well within the 5 s \
         backstop"
    );

    // --- Precondition: the initial large load fully settles before the
    // drag/commit cycle starts -----------------------------------------------
    assert_eq!(
        recorded(&mut probe, "settled-table-count"),
        total.to_string(),
        "precondition: the initial large load must fully settle before the drag/commit cycle \
         starts"
    );
    assert_eq!(
        recorded(&mut probe, "settled-connector-count"),
        connector_total.to_string()
    );

    // --- F1: neither a live dragTable tick nor commitTableDrag may ever
    // collapse the already-settled reveal window back to REVEAL_BATCH_SIZE -
    assert_eq!(
        recorded(&mut probe, "after-drag-connector-count"),
        connector_total.to_string(),
        "F1: a live dragTable tick's own connector-model set_rows call must preserve the \
         already-settled reveal window, not collapse it back to REVEAL_BATCH_SIZE"
    );
    assert_eq!(
        recorded(&mut probe, "after-commit-table-count"),
        total.to_string(),
        "F1: commitTableDrag's own table-model set_rows call must preserve the already-settled \
         reveal window, not collapse it back to REVEAL_BATCH_SIZE"
    );
    assert_eq!(
        recorded(&mut probe, "after-commit-connector-count"),
        connector_total.to_string(),
        "F1: commitTableDrag's own connector-model set_rows call must also preserve the \
         already-settled reveal window"
    );
}
