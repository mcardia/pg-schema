//! `DiagramCanvas.qml`'s own layout-mode toggle, reset command +
//! confirmation dialog, and undo control smoke test
//! (`specs/diagram-layout/tasks.md` task 22 — the corrupt-layout warning's
//! own QML-level proof lives in `crates/ui/tests/
//! diagram_canvas_recovery_warning_qml.rs`). Drives the real, shipped
//! `crates/ui/qml/DiagramCanvas.qml` through a real, offscreen
//! `QQmlApplicationEngine`, bound to a real
//! `DiagramTableModel`/`DiagramConnectorModel`/`DiagramLayoutController`
//! triple — mirrors `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s
//! own precedent (task 20) of loading the real, shipped component directly,
//! extended here to task 22's own new surface.
//!
//! ## What this proves that `crate::diagram_layout_controller`'s own
//! ## `#[cfg(test)] mod tests` cannot
//!
//! That file's own test module proves every *synchronous* piece of task
//! 22's logic (the mode flag never touching `graph`/`arrangement`, the
//! corrupt-layout take/has surface) with no event loop at all — deliberate,
//! since none of those methods route through `CxxQtThread::queue(...)`. But
//! `resetLayout`/`undoLayout` (and `load_graph`/`commit_table_drag`, which
//! this file also needs to reach a real, populated, user-owned starting
//! arrangement) all *do* — queuing only ever *posts* an event; nothing
//! dispatches it without a real, running Qt event loop
//! (`crate::diagram_layout_controller`'s own module doc, "Task 20"
//! section). This file is where those get their real, event-loop-driven
//! proof, and where the real `Switch`/`Button`/`Dialog` controls
//! `DiagramCanvas.qml` itself adds get exercised through their own genuine
//! QML API — `Button.clicked()`, `Dialog.accept()`/`reject()`, and
//! (`modeSwitch.checked = true` followed by the real `toggled()` signal
//! invoked directly — `Switch.toggle()`, tried first, was confirmed live to
//! flip `checked` without itself emitting `toggled()` in this Qt version,
//! so it cannot stand in for a real interaction here) — never a
//! synthesized pointer gesture, mirroring `crates/ui/tests/import_wizard_qml.rs`'s
//! own "the real component's own functions … not synthetic clicks"
//! precedent.
//!
//! ## Why a synchronous fake `LayoutJobSubmitter`, and why `app.exec()` +
//! ## `Qt.quit()` with sequential timers
//!
//! Both mirror `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s own
//! identically-justified choices verbatim — see that file's own module doc.
//!
//! ## Test 1: mode-switch-doesn't-move-nodes, with a real before/after
//!
//! [`switching_the_mode_flag_alone_never_moves_a_real_populated_diagram_and_the_next_model_change_honors_it`]
//! loads a real two-table diagram, drags and commits one table (making it
//! user-owned, a real, non-degenerate arrangement — not merely `None`),
//! toggles the real `modeSwitch`, and asserts the rendered
//! positions are byte-identical immediately before and after — a real
//! before/after comparison, not merely "the flag changed". It then proves
//! the flag genuinely feeds `pg_schema_core::layout::apply_layout_mode` —
//! the actual policy function spec.md's own "the policy applies from the
//! next model change" exception names — by calling it directly, in plain
//! Rust, against the controller's own now-current `layout_snapshot` and a
//! simulated model change, and diffing the *preserve* result against the
//! *automatic* one on the identical change.
//!
//! ## Test 2: reset confirmation flow — cancel leaves the arrangement
//! ## unchanged, confirm resets and is undoable via `LayoutHistory`
//!
//! [`reset_confirmation_flow_cancel_leaves_the_arrangement_unchanged_confirm_resets_and_is_undoable`]
//! walks the full sequence: reset with nothing user-owned proceeds without
//! ever opening `resetConfirmDialog`; dragging a table makes
//! `resetNeedsConfirmation()` `true`; clicking the real `resetButton` opens
//! the real `resetConfirmDialog`; calling its real `reject()` (simulating
//! "No") leaves the rendered positions byte-identical, asserted explicitly;
//! reopening and calling the real `accept()` (simulating "Yes") performs the
//! reset, changing the positions and clearing `resetNeedsConfirmation()`;
//! `undoLayout()` then restores the exact pre-reset, user-owned positions —
//! proving the reset genuinely went through `LayoutHistory`, not merely that
//! `canUndoLayout` reports `true`. This test's own second reset happens to
//! leave `layout_snapshot` already fully populated from the first,
//! unconfirmed reset before it — see Tests 3/4 below for the two scenarios
//! that specifically avoid that masking.
//!
//! ## Test 3/4: `reset_layout`'s pre-reset history entry is COMPLETE, not
//! ## just whatever `layout_snapshot` happened to already know
//!
//! Both close the gap Test 2 cannot: that test's own first, unconfirmed
//! reset (needed to reach a state where a second reset needs confirmation at
//! all) already seeds `layout_snapshot` fully via `snapshot_after_reset`
//! before the drag in stage 2 ever runs — an ordering the real UI does not
//! enforce, and one that happens to make an incomplete pre-reset history
//! entry indistinguishable from a complete one. Tests 3/4 each reset exactly
//! *once*, with no earlier reset ever seeding `layout_snapshot`, and assert
//! every table survives an `undoLayout()` afterward — not just the one whose
//! own position happens to match, the full table *count* and every
//! individual position.
//!
//! [`resetting_immediately_after_a_fresh_load_with_no_drag_at_all_is_fully_undoable`]
//! — the total-loss scenario: `load_graph`, no drag, one reset, `undoLayout()`.
//! Before the fix (`crate::diagram_canvas_state::full_snapshot_for_reset`),
//! the pre-reset history entry committed `layout_snapshot` bare — still at
//! its fresh, empty `Default` value, since neither `load_graph` nor any
//! drag had ever written to it — so `undoLayout()` recomputed
//! [`crate::diagram_canvas_state::compute_outcome_for_snapshot`] over zero
//! stored positions and every table silently vanished.
//!
//! [`resetting_after_exactly_one_drag_and_no_prior_reset_is_fully_undoable_for_every_table`]
//! — the partial-loss scenario: `load_graph`, drag+commit exactly one table,
//! one reset, `undoLayout()`. Before the fix, the pre-reset entry carried
//! only the one dragged node's own entry (`commit_table_drag`'s own
//! in-memory bookkeeping never records the untouched node), so `undoLayout()`
//! restored the dragged table alone and silently dropped every other one.
//!
//! ## Test 5: the real `undoButton` — enablement reacts to `LayoutHistory`,
//! ## clicking it undoes a reset, and `modeSwitch` reacts to a mode change
//! ## that arrives through `undoLayout` rather than the switch itself
//!
//! [`the_real_undo_button_reacts_to_layout_history_and_undoing_a_reset_also_resyncs_a_mode_change_it_did_not_cause`]
//! proves both halves of this amendment together: `undoButton.enabled`
//! starts `false` (nothing to undo), flips to `true` the instant a reset
//! commits its first history entry — with no further interaction of any
//! kind, proving the binding is live, not a one-shot read — and clicking the
//! real button (`undoButton.clicked()`, never a synthesized pointer gesture,
//! this file's own established precedent) restores the pre-reset
//! arrangement exactly like calling `undoLayout()` directly already proved
//! in Test 2. It then drives the mode-flip sequence
//! `crate::diagram_layout_controller::qobject::DiagramLayoutController::sync_layout_properties`'s
//! own doc names as the real, reachable case: reset under `Preserve`,
//! switch to `Automatic` (touching `layout_snapshot` alone, never
//! `history`), reset again under `Automatic`, then undo twice — landing back
//! on the *first* reset's own `Preserve`-mode history entry with
//! `setAutomaticLayoutMode` never called a second time. `modeSwitch.checked`
//! is asserted to have flipped back to `false` after those two undos with no
//! further interaction — the property genuinely re-evaluated through
//! `undoLayout`'s own restore path, not merely through its own setter.
//!
//! ## Test 6: `commitTableDrag` itself commits to `LayoutHistory`
//! ## (`specs/diagram-layout/tasks.md` task 23)
//!
//! Every test above proves `LayoutHistory` mechanics through *resets* —
//! before task 23, `commit_table_drag` never called `history.commit` at
//! all, so a plain table move was never undoable, only a reset was.
//! [`committing_a_table_drag_commits_to_layout_history_and_undo_restores_the_exact_pre_drag_arrangement`]
//! is the real, direct proof this closes: a fresh load, a real
//! `commitTableDrag`, then `canUndoLayout` — asserted `true` right after the
//! commit, the one assertion that fails against the pre-task-23 code (it
//! stayed `false`, since nothing had ever committed to `history`) and
//! passes once `commit_table_drag` commits its own pre-/post-drag pair —
//! then a real `undoLayout()` restores the *exact* pre-drag rendered
//! position of *both* nodes, not just the dragged one — mirroring Tests
//! 3/4's own "every table, not just the one whose position happens to
//! match" completeness discipline, reusing the identical
//! `full_snapshot_for_reset` fix those tests already prove for resets.
//!
//! ## Test 7: two sequential committed drags each get their own real undo
//! ## step — no duplicate `LayoutHistory` entry (task 23 cascade-review
//! ## amendment)
//!
//! Test 6 above only ever commits *one* drag, so it cannot see the defect
//! this amendment fixes: from the *second* drag of a session onward,
//! `commit_table_drag`'s own pre-drag entry
//! (`crate::diagram_canvas_state::full_snapshot_for_reset`, built from
//! `self.arrangement`/`self.layout_snapshot`) reconstructs the *previous*
//! drag's own post-drag entry byte-for-byte — pushing it anyway would
//! silently double-commit, so every *second* `undoLayout()` press lands on
//! a cursor move whose restored value is byte-identical to what was
//! already rendered, roughly halving effective undo depth.
//! [`two_sequential_committed_drags_each_get_their_own_real_undo_step_not_a_duplicate_entry`]
//! is the direct, real proof: drag table `a` twice, to two different
//! positions, then call `undoLayout()` exactly twice. The first undo must
//! restore the post-first-drag position; the second must restore the
//! *original*, pre-either-drag position — with `canUndoLayout` false only
//! after that second undo, never after the first. Before the fix
//! (`pg_schema_core::layout::snapshot_history::LayoutHistory::
//! commit_if_changed`), the second undo would leave the rendered position
//! unchanged from the first (a dead click) and `canUndoLayout` would still
//! read `true` afterward, since a genuine third entry (the redundant
//! duplicate) still sat beneath it.

use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::layout::{
    LayoutGraph, LayoutMode, LayoutNode, ModelChange, NodeKind, apply_layout_mode, place_packed,
};
use pg_schema_core::model::EntityId;
use pg_schema_core::ports::CancellationHandle;

use ui::diagram_canvas_state::LayoutJobSubmitter;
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

/// See `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s own
/// identically-shaped, identically-justified fixture.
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

/// See `crates/ui/tests/workspace_model_qml.rs`'s own identically-shaped,
/// identically-justified fixture — duplicated rather than shared, this
/// crate's own established convention for its QML test fixtures.
struct NoopPersister;
impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

fn configured_translation_bridge() -> cxx::UniquePtr<TranslationBridge> {
    let registry = std::sync::Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = std::sync::Arc::new(Resolver::new());
    let persister: std::sync::Arc<dyn LanguageOverridePersister> =
        std::sync::Arc::new(NoopPersister);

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

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

/// A small, real two-table, one-edge diagram — enough for a real placement
/// and a real routed connector to exist, mirroring
/// `diagram_canvas_interaction_qml.rs`'s own `sample_graph`.
fn sample_graph() -> LayoutGraph {
    let mut graph = LayoutGraph::new();
    graph
        .add_node(LayoutNode::new(id("a"), "s.a", NodeKind::Table))
        .unwrap();
    graph
        .add_node(LayoutNode::new(id("c"), "s.c", NodeKind::Table))
        .unwrap();
    graph.add_edge(id("a"), id("c")).unwrap();
    graph
}

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

/// Shared engine/app bring-up — mirrors both
/// `diagram_canvas_interaction_qml.rs` and `workspace_model_qml.rs`'s own
/// identical boilerplate.
fn run_wrapper(
    wrapper_qml: &str,
    table_model: &mut cxx::UniquePtr<DiagramTableModel>,
    connector_model: &mut cxx::UniquePtr<DiagramConnectorModel>,
    layout_controller: &mut cxx::UniquePtr<DiagramLayoutController>,
    translation_bridge: &mut cxx::UniquePtr<TranslationBridge>,
    probe: &mut cxx::UniquePtr<QmlSmokeProbe>,
) {
    // SAFETY: `cargo-nextest` (TESTING.md's primary runner) gives every
    // `#[test]` fn its own process, so setting this once per test process
    // is race-free regardless of how many `#[test]`s live in this file —
    // every sibling QML test file in this crate carries the identical note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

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
        &QByteArray::from(wrapper_qml.as_bytes()),
        &QUrl::from("file:///diagram_canvas_layout_mode_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the full staged sequence must settle well within the 5 s backstop"
    );
}

// --- Test 1: mode-switch-doesn't-move-nodes, with a real before/after -----

const MODE_SWITCH_WRAPPER_QML: &str = r#"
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

    function recordPositions(prefix) {
        const a = root.findDelegate("a");
        const c = root.findDelegate("c");
        root.probe.record(prefix + "-a-x", a.x.toString());
        root.probe.record(prefix + "-a-y", a.y.toString());
        root.probe.record(prefix + "-c-x", c.x.toString());
        root.probe.record(prefix + "-c-y", c.y.toString());
    }

    // load_graph is called directly from Rust, before the engine even
    // starts (module doc's own "Why a synchronous fake" cross-reference) --
    // this timer's own job is to let its queued CxxQtThread completion
    // actually land, then drag+commit table "a" so a real, non-degenerate,
    // user-owned arrangement exists before the mode switch under test.
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("initial-table-count", canvas.tableRepeater.count.toString());
            root.layoutController.commitTableDrag("a", 4321, 1234);
            afterCommitTimer.running = true;
        }
    }

    Timer {
        id: afterCommitTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("before-switch");

            // The real toggle control's own real API, called directly --
            // mirrors this file's own Test 2 precedent (resetButton.clicked(),
            // resetConfirmDialog.accept()/reject()): setting checked (the
            // same state change a real interaction produces) and then
            // invoking the real toggled() signal directly, which fires
            // every connected handler exactly as a genuine interaction
            // would -- never a synthesized pointer gesture. (Switch.toggle(),
            // tried first, flips checked but does not itself emit toggled()
            // in this Qt version -- confirmed empirically, not assumed.)
            root.probe.record("mode-switch-initial-checked", canvas.modeSwitch.checked.toString());
            canvas.modeSwitch.checked = true;
            canvas.modeSwitch.toggled();
            root.probe.record("mode-switch-after-toggle-checked", canvas.modeSwitch.checked.toString());
            root.probe.record("is-automatic-after-toggle", root.layoutController.isAutomaticLayoutMode.toString());

            // A further, real event-loop turn before reading the final
            // positions and quitting -- set_automatic_layout_mode is itself
            // purely synchronous (module doc), but this extra turn is what
            // makes this test a genuine proof rather than a vacuous one: it
            // gives a *wrongly* queued side effect (e.g. a bug that also
            // resubmits a layout job on mode switch) a real chance to land
            // and be caught, exactly the scenario this test's own mutation
            // proof exercised.
            afterSwitchSettleTimer.running = true;
        }
    }

    Timer {
        id: afterSwitchSettleTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("after-switch");
            Qt.quit();
        }
    }
}
"#;

#[test]
fn switching_the_mode_flag_alone_never_moves_a_real_populated_diagram_and_the_next_model_change_honors_it()
 {
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        MODE_SWITCH_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    assert_eq!(recorded(&mut probe, "initial-table-count"), "2");

    // --- The real modeSwitch control genuinely reflects, and genuinely
    // drives, the real controller ------------------------------------------
    assert_eq!(recorded(&mut probe, "mode-switch-initial-checked"), "false");
    assert_eq!(
        recorded(&mut probe, "mode-switch-after-toggle-checked"),
        "true"
    );
    assert_eq!(recorded(&mut probe, "is-automatic-after-toggle"), "true");

    // --- (a) switching the mode flag alone never moves a real, populated,
    // user-owned diagram — a real before/after comparison -------------------
    for node in ["a", "c"] {
        for axis in ["x", "y"] {
            let key = format!("{node}-{axis}");
            assert_eq!(
                recorded(&mut probe, &format!("before-switch-{key}")),
                recorded(&mut probe, &format!("after-switch-{key}")),
                "switching the mode flag alone must never move node {node:?}'s own {axis} \
                 coordinate"
            );
        }
    }

    // --- (b) the flag genuinely feeds pg_schema_core::layout::apply_layout_mode
    // on the next model change — proven directly against the real policy
    // function, not merely re-asserted in prose ------------------------------
    let snapshot = layout_controller.layout_snapshot();
    assert_eq!(
        snapshot.layout_mode(),
        LayoutMode::Automatic,
        "the controller's own layout_snapshot must carry the switched mode through"
    );

    let after_graph = {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(LayoutNode::new(id("a"), "s.a", NodeKind::Table))
            .unwrap();
        graph
            .add_node(LayoutNode::new(id("b"), "s.b", NodeKind::Table))
            .unwrap();
        graph
            .add_node(LayoutNode::new(id("c"), "s.c", NodeKind::Table))
            .unwrap();
        graph.add_edge(id("a"), id("b")).unwrap();
        graph.add_edge(id("b"), id("c")).unwrap();
        graph.add_edge(id("a"), id("c")).unwrap();
        graph
    };

    let automatic_result =
        apply_layout_mode(&after_graph, snapshot, &[ModelChange::Added(id("b"))]);
    let full_recompute = place_packed(&after_graph);
    assert_eq!(
        automatic_result.position_of(&id("a")).unwrap().position(),
        full_recompute.position_of(&id("a")).unwrap(),
        "with the flag switched to Automatic, the next model change must fully recompute \
         positions, matching a from-scratch place_packed exactly"
    );

    let mut preserve_snapshot = snapshot.clone();
    preserve_snapshot.set_layout_mode(LayoutMode::Preserve);
    let preserve_result = apply_layout_mode(
        &after_graph,
        &preserve_snapshot,
        &[ModelChange::Added(id("b"))],
    );
    let a_before = preserve_snapshot.position_of(&id("a")).unwrap().position();
    assert_eq!(
        preserve_result.position_of(&id("a")).unwrap().position(),
        a_before,
        "with the flag at Preserve instead, the identical model change must keep a's own \
         user-dragged position untouched — the real before/after contrast between the two modes \
         on the same change"
    );
    assert_ne!(
        preserve_result.position_of(&id("a")).unwrap().position(),
        automatic_result.position_of(&id("a")).unwrap().position(),
        "the two modes must genuinely diverge on the identical model change"
    );
}

// --- Test 2: reset confirmation flow — cancel unchanged, confirm resets and
// is undoable via LayoutHistory ----------------------------------------------

const RESET_WRAPPER_QML: &str = r#"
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

    function recordPositions(prefix) {
        const a = root.findDelegate("a");
        const c = root.findDelegate("c");
        root.probe.record(prefix + "-a-x", a.x.toString());
        root.probe.record(prefix + "-a-y", a.y.toString());
        root.probe.record(prefix + "-c-x", c.x.toString());
        root.probe.record(prefix + "-c-y", c.y.toString());
    }

    // --- Stage 1: a fresh load has nothing user-owned -- reset must proceed
    // without ever opening the confirmation dialog ---------------------------
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("needs-confirmation-fresh-load", root.layoutController.resetNeedsConfirmation().toString());
            canvas.resetButton.clicked();
            root.probe.record("dialog-visible-after-unneeded-click", canvas.resetConfirmDialog.visible.toString());
            afterFirstResetTimer.running = true;
        }
    }

    // --- Stage 2: drag+commit a table, making it user-owned ------------------
    Timer {
        id: afterFirstResetTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("can-undo-after-first-reset", root.layoutController.canUndoLayout.toString());
            root.layoutController.commitTableDrag("a", 5555, 6666);
            afterDragCommitTimer.running = true;
        }
    }

    // --- Stage 3: reset now needs confirmation; click the real button, which
    // opens the real dialog -- never calls resetLayout directly -------------
    Timer {
        id: afterDragCommitTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("needs-confirmation-after-drag", root.layoutController.resetNeedsConfirmation().toString());
            canvas.resetButton.clicked();
            root.probe.record("dialog-visible-after-needed-click", canvas.resetConfirmDialog.visible.toString());
            root.recordPositions("before-cancel");
            beforeCancelTimer.running = true;
        }
    }

    // --- Stage 4: reject the real dialog (simulates "No") -- must leave the
    // arrangement byte-for-byte unchanged ------------------------------------
    Timer {
        id: beforeCancelTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            canvas.resetConfirmDialog.reject();
            root.probe.record("dialog-visible-after-reject", canvas.resetConfirmDialog.visible.toString());
            afterCancelTimer.running = true;
        }
    }

    Timer {
        id: afterCancelTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("after-cancel");

            // Reopen and this time accept (simulates "Yes") -- performs the
            // real reset through the real dialog's own accepted() handler.
            canvas.resetButton.clicked();
            canvas.resetConfirmDialog.accept();
            afterConfirmedResetTimer.running = true;
        }
    }

    // --- Stage 5: the confirmed reset must change the arrangement and clear
    // resetNeedsConfirmation ---------------------------------------------------
    Timer {
        id: afterConfirmedResetTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("after-confirmed-reset");
            root.probe.record("needs-confirmation-after-confirmed-reset", root.layoutController.resetNeedsConfirmation().toString());
            root.probe.record("can-undo-after-confirmed-reset", root.layoutController.canUndoLayout.toString());

            root.layoutController.undoLayout();
            afterUndoTimer.running = true;
        }
    }

    // --- Stage 6: undo must restore the exact pre-reset, user-owned
    // arrangement -- proving the reset genuinely went through LayoutHistory --
    Timer {
        id: afterUndoTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("after-undo");
            Qt.quit();
        }
    }
}
"#;

#[test]
fn reset_confirmation_flow_cancel_leaves_the_arrangement_unchanged_confirm_resets_and_is_undoable()
{
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        RESET_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    // --- Stage 1: nothing user-owned yet — reset proceeds without a prompt -
    assert_eq!(
        recorded(&mut probe, "needs-confirmation-fresh-load"),
        "false"
    );
    assert_eq!(
        recorded(&mut probe, "dialog-visible-after-unneeded-click"),
        "false",
        "resetButton.clicked() must never open the confirmation dialog when nothing is \
         user-owned"
    );
    assert_eq!(
        recorded(&mut probe, "can-undo-after-first-reset"),
        "true",
        "the unconditional reset above must have committed a before- and an after-reset \
         snapshot to LayoutHistory"
    );

    // --- Stage 2/3: dragging makes the next reset need confirmation, and a
    // real click genuinely opens the real dialog -----------------------------
    assert_eq!(
        recorded(&mut probe, "needs-confirmation-after-drag"),
        "true"
    );
    assert_eq!(
        recorded(&mut probe, "dialog-visible-after-needed-click"),
        "true",
        "resetButton.clicked() must open the real confirmation dialog once something is \
         user-owned"
    );

    // --- Stage 4: reject() (the real dialog's own "No") must leave the
    // arrangement byte-for-byte unchanged, asserted explicitly --------------
    assert_eq!(
        recorded(&mut probe, "dialog-visible-after-reject"),
        "false",
        "reject() must close the dialog"
    );
    for node in ["a", "c"] {
        for axis in ["x", "y"] {
            let key = format!("{node}-{axis}");
            assert_eq!(
                recorded(&mut probe, &format!("before-cancel-{key}")),
                recorded(&mut probe, &format!("after-cancel-{key}")),
                "cancelling the reset confirmation must leave node {node:?}'s own {axis} \
                 coordinate byte-for-byte unchanged"
            );
        }
    }

    // --- Stage 5: accept() (the real dialog's own "Yes") performs the reset -
    // Only node "a" is asserted to move: it is the one node the drag in
    // stage 2 actually perturbed away from `place_packed`'s own
    // deterministic placement, so the reset — a fresh, from-scratch
    // `place_packed` pass — is expected to move it back. Node "c" was never
    // dragged, so a deterministic re-placement over the identical,
    // unchanged graph legitimately reproduces its own identical position —
    // asserting it also changed would be asserting a false, engine-specific
    // expectation this test has no business making.
    let a_x_before = recorded(&mut probe, "before-cancel-a-x");
    let a_y_before = recorded(&mut probe, "before-cancel-a-y");
    let a_x_after = recorded(&mut probe, "after-confirmed-reset-a-x");
    let a_y_after = recorded(&mut probe, "after-confirmed-reset-a-y");
    assert!(
        a_x_before != a_x_after || a_y_before != a_y_after,
        "confirming the reset must move node \"a\" back from its dragged, user-owned position \
         to a freshly computed one"
    );
    assert_eq!(
        recorded(&mut probe, "needs-confirmation-after-confirmed-reset"),
        "false",
        "a fresh reset marks every position engine-owned, so a further reset needs no prompt"
    );
    assert_eq!(
        recorded(&mut probe, "can-undo-after-confirmed-reset"),
        "true"
    );

    // --- Stage 6: undo restores the exact pre-reset, user-owned arrangement -
    for node in ["a", "c"] {
        for axis in ["x", "y"] {
            let key = format!("{node}-{axis}");
            assert_eq!(
                recorded(&mut probe, &format!("before-cancel-{key}")),
                recorded(&mut probe, &format!("after-undo-{key}")),
                "undoLayout() must restore node {node:?}'s own {axis} coordinate to exactly its \
                 pre-reset value — proving the reset genuinely went through LayoutHistory, not \
                 merely that canUndoLayout reports true"
            );
        }
    }
}

// --- Test 3: reset with no prior drag at all is fully undoable -- the
// total-loss scenario module doc's own "Test 3/4" section names ------------

const RESET_NO_DRAG_WRAPPER_QML: &str = r#"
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

    function recordPositions(prefix) {
        const a = root.findDelegate("a");
        const c = root.findDelegate("c");
        root.probe.record(prefix + "-a-x", a.x.toString());
        root.probe.record(prefix + "-a-y", a.y.toString());
        root.probe.record(prefix + "-c-x", c.x.toString());
        root.probe.record(prefix + "-c-y", c.y.toString());
    }

    // load_graph is called directly from Rust, before the engine even
    // starts -- this timer's own job is to let its queued CxxQtThread
    // completion actually land. No drag happens anywhere in this test --
    // the whole point is a reset with layout_snapshot still at its fresh,
    // untouched Default value.
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("table-count-after-load", canvas.tableRepeater.count.toString());
            root.probe.record("needs-confirmation-fresh-load", root.layoutController.resetNeedsConfirmation().toString());
            root.recordPositions("before-reset");
            canvas.resetButton.clicked();
            root.probe.record("dialog-visible-after-click", canvas.resetConfirmDialog.visible.toString());
            afterResetTimer.running = true;
        }
    }

    Timer {
        id: afterResetTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("table-count-after-reset", canvas.tableRepeater.count.toString());
            root.probe.record("can-undo-after-reset", root.layoutController.canUndoLayout.toString());
            root.layoutController.undoLayout();
            afterUndoTimer.running = true;
        }
    }

    Timer {
        id: afterUndoTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("table-count-after-undo", canvas.tableRepeater.count.toString());
            root.recordPositions("after-undo");
            Qt.quit();
        }
    }
}
"#;

#[test]
fn resetting_immediately_after_a_fresh_load_with_no_drag_at_all_is_fully_undoable() {
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        RESET_NO_DRAG_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    assert_eq!(recorded(&mut probe, "table-count-after-load"), "2");
    assert_eq!(
        recorded(&mut probe, "needs-confirmation-fresh-load"),
        "false"
    );
    assert_eq!(
        recorded(&mut probe, "dialog-visible-after-click"),
        "false",
        "nothing is user-owned yet -- resetButton.clicked() must proceed unconditionally"
    );
    assert_eq!(
        recorded(&mut probe, "table-count-after-reset"),
        "2",
        "the reset itself must never drop a table"
    );
    assert_eq!(recorded(&mut probe, "can-undo-after-reset"), "true");

    assert_eq!(
        recorded(&mut probe, "table-count-after-undo"),
        "2",
        "undoLayout() after a reset with no prior drag at all must restore both tables -- \
         before the fix, the pre-reset LayoutHistory entry was built from layout_snapshot \
         cloned bare, still at its fresh, empty Default value (load_graph never writes to it), \
         so undoLayout() recomputed over zero stored positions and silently wiped the entire \
         diagram"
    );
    for node in ["a", "c"] {
        for axis in ["x", "y"] {
            let key = format!("{node}-{axis}");
            assert_eq!(
                recorded(&mut probe, &format!("before-reset-{key}")),
                recorded(&mut probe, &format!("after-undo-{key}")),
                "undoLayout() must restore node {node:?}'s own {axis} coordinate to exactly its \
                 pre-reset value"
            );
        }
    }
}

// --- Test 4: reset after exactly one drag, no prior reset, is fully
// undoable for every table -- the partial-loss scenario module doc's own
// "Test 3/4" section names --------------------------------------------------

const RESET_AFTER_ONE_DRAG_WRAPPER_QML: &str = r#"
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

    function recordPositions(prefix) {
        const a = root.findDelegate("a");
        const c = root.findDelegate("c");
        root.probe.record(prefix + "-a-x", a.x.toString());
        root.probe.record(prefix + "-a-y", a.y.toString());
        root.probe.record(prefix + "-c-x", c.x.toString());
        root.probe.record(prefix + "-c-y", c.y.toString());
    }

    // --- Stage 1: record the freshly loaded position, then drag+commit
    // exactly "a" -- "c" is deliberately left untouched, and no reset has
    // happened yet, so layout_snapshot carries only "a"'s own entry. --------
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("table-count-after-load", canvas.tableRepeater.count.toString());
            root.recordPositions("before-drag");
            root.layoutController.commitTableDrag("a", 4242, 3131);
            afterDragTimer.running = true;
        }
    }

    // --- Stage 2: the drag makes "a" user-owned -- reset now needs
    // confirmation; click the real button, which opens the real dialog ------
    Timer {
        id: afterDragTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("needs-confirmation-after-drag", root.layoutController.resetNeedsConfirmation().toString());
            root.recordPositions("before-reset");
            canvas.resetButton.clicked();
            root.probe.record("dialog-visible-after-click", canvas.resetConfirmDialog.visible.toString());
            afterAcceptTimer.running = true;
        }
    }

    // --- Stage 3: accept() (the real dialog's own "Yes") performs the reset -
    Timer {
        id: afterAcceptTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            canvas.resetConfirmDialog.accept();
            afterResetTimer.running = true;
        }
    }

    Timer {
        id: afterResetTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("table-count-after-reset", canvas.tableRepeater.count.toString());
            root.layoutController.undoLayout();
            afterUndoTimer.running = true;
        }
    }

    Timer {
        id: afterUndoTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("table-count-after-undo", canvas.tableRepeater.count.toString());
            root.recordPositions("after-undo");
            Qt.quit();
        }
    }
}
"#;

#[test]
fn resetting_after_exactly_one_drag_and_no_prior_reset_is_fully_undoable_for_every_table() {
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        RESET_AFTER_ONE_DRAG_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    assert_eq!(recorded(&mut probe, "table-count-after-load"), "2");
    assert_eq!(
        recorded(&mut probe, "needs-confirmation-after-drag"),
        "true"
    );
    assert_eq!(
        recorded(&mut probe, "dialog-visible-after-click"),
        "true",
        "\"a\" is now user-owned -- resetButton.clicked() must open the confirmation dialog"
    );
    assert_eq!(recorded(&mut probe, "table-count-after-reset"), "2");

    assert_eq!(
        recorded(&mut probe, "table-count-after-undo"),
        "2",
        "undoLayout() after a reset with exactly one prior drag must restore every table, not \
         just the dragged one -- before the fix, the pre-reset LayoutHistory entry carried only \
         the dragged node's own layout_snapshot entry (commit_table_drag never records the \
         untouched node), so the untouched node silently vanished on undo"
    );
    for node in ["a", "c"] {
        for axis in ["x", "y"] {
            let key = format!("{node}-{axis}");
            assert_eq!(
                recorded(&mut probe, &format!("before-reset-{key}")),
                recorded(&mut probe, &format!("after-undo-{key}")),
                "undoLayout() must restore node {node:?}'s own {axis} coordinate to exactly its \
                 pre-reset value"
            );
        }
    }

    // Sanity: the drag must genuinely have perturbed "a" away from its
    // freshly loaded position -- otherwise the equality assertion above
    // could not distinguish a real fix from "a" never having moved in the
    // first place.
    let a_x_before_drag = recorded(&mut probe, "before-drag-a-x");
    let a_y_before_drag = recorded(&mut probe, "before-drag-a-y");
    let a_x_before_reset = recorded(&mut probe, "before-reset-a-x");
    let a_y_before_reset = recorded(&mut probe, "before-reset-a-y");
    assert!(
        a_x_before_drag != a_x_before_reset || a_y_before_drag != a_y_before_reset,
        "the drag in this test must genuinely move node \"a\" away from its pre-drag position, \
         otherwise this test cannot distinguish a real fix from a coincidence"
    );
}

// --- Test 5: the real undoButton reacts to LayoutHistory, clicking it
// undoes a reset, and modeSwitch reacts to a mode change that arrives
// through undoLayout rather than through the switch itself -----------------

const UNDO_BUTTON_WRAPPER_QML: &str = r#"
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

    // --- Stage 1: fresh load -- nothing to undo yet -------------------------
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("undo-enabled-fresh-load", canvas.undoButton.enabled.toString());
            // R1 regression: this control now drives the same unified
            // undo the Edit menu's own Undo entry drives (whatever entry
            // -- model edit, layout move, or reset -- was committed most
            // recently), never just a layout-scoped undo, so its label
            // must read the identical, shared "Undo" text
            // `undo-menu-undo-label` already renders for that Edit-menu
            // entry (`crates/ui/qml/UndoRedoController.qml`) -- never a
            // "layout"-qualified label implying a narrower scope than
            // what a click actually undoes.
            root.probe.record("undo-button-text", canvas.undoButton.text);
            // Nothing user-owned -- resetButton.clicked() performs the reset
            // directly, no dialog. This is the first reset, under the
            // default Preserve mode.
            canvas.resetButton.clicked();
            afterFirstResetTimer.running = true;
        }
    }

    // --- Stage 2: the first reset committed two LayoutHistory entries --
    // undoButton.enabled must react with no further interaction of any kind. -
    Timer {
        id: afterFirstResetTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("undo-enabled-after-first-reset", canvas.undoButton.enabled.toString());

            // Switch to Automatic -- the real control's own real API,
            // mirroring this file's own Test 1 precedent. Touches
            // layout_snapshot alone, never history.
            canvas.modeSwitch.checked = true;
            canvas.modeSwitch.toggled();
            root.probe.record("mode-switch-checked-after-switch", canvas.modeSwitch.checked.toString());

            // A second reset, now under Automatic mode -- still nothing
            // user-owned, so this also proceeds directly, no dialog.
            canvas.resetButton.clicked();
            afterSecondResetTimer.running = true;
        }
    }

    Timer {
        id: afterSecondResetTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("undo-enabled-before-double-undo", canvas.undoButton.enabled.toString());
            // The real button's own real API -- never a synthesized pointer
            // gesture, this file's own established precedent.
            canvas.undoButton.clicked();
            afterFirstUndoTimer.running = true;
        }
    }

    // --- One undo alone must not yet flip the mode back: it lands on the
    // second reset's own pre-reset entry, which still recorded Automatic. --
    Timer {
        id: afterFirstUndoTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("mode-switch-checked-after-first-undo", canvas.modeSwitch.checked.toString());
            root.probe.record("is-automatic-after-first-undo", root.layoutController.isAutomaticLayoutMode.toString());
            canvas.undoButton.clicked();
            afterSecondUndoTimer.running = true;
        }
    }

    // --- The second undo lands on the first reset's own post-reset entry,
    // which recorded Preserve -- the switch must resync with no interaction
    // of its own. --------------------------------------------------------
    Timer {
        id: afterSecondUndoTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("mode-switch-checked-after-second-undo", canvas.modeSwitch.checked.toString());
            root.probe.record("is-automatic-after-second-undo", root.layoutController.isAutomaticLayoutMode.toString());
            root.probe.record("undo-enabled-after-second-undo", canvas.undoButton.enabled.toString());
            Qt.quit();
        }
    }
}
"#;

#[test]
fn the_real_undo_button_reacts_to_layout_history_and_undoing_a_reset_also_resyncs_a_mode_change_it_did_not_cause()
 {
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        UNDO_BUTTON_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    // --- The Undo control's own enablement is genuinely reactive, not a
    // one-shot read: it starts disabled and flips to enabled purely as a
    // consequence of the reset committing to LayoutHistory, with no
    // interaction of its own -------------------------------------------------
    assert_eq!(recorded(&mut probe, "undo-enabled-fresh-load"), "false");
    // R1: the button's own label is the shared "Undo" text
    // (`undo-menu-undo-label`) the Edit-menu's own Undo entry already
    // renders -- never the retired, layout-scoped
    // "diagram-layout-undo-button" wording, since a click here can just
    // as well undo a model edit as a layout move.
    assert_eq!(recorded(&mut probe, "undo-button-text"), "Undo");
    assert_eq!(
        recorded(&mut probe, "undo-enabled-after-first-reset"),
        "true",
        "undoButton.enabled must react live to LayoutHistory gaining an undoable entry -- a \
         stale, one-shot binding would still read false here"
    );

    // --- The mode switch genuinely drove the controller -----------------
    assert_eq!(
        recorded(&mut probe, "mode-switch-checked-after-switch"),
        "true"
    );
    assert_eq!(
        recorded(&mut probe, "undo-enabled-before-double-undo"),
        "true"
    );

    // --- One undo lands on an entry that still recorded Automatic -- the
    // switch must not have moved yet ------------------------------------
    assert_eq!(
        recorded(&mut probe, "mode-switch-checked-after-first-undo"),
        "true"
    );
    assert_eq!(
        recorded(&mut probe, "is-automatic-after-first-undo"),
        "true"
    );

    // --- The second undo lands on the first reset's own Preserve-mode
    // entry -- with setAutomaticLayoutMode never called again, both the
    // controller's own property and the real switch control must reflect
    // the restored mode, proving the reactivity fix: a stale, one-shot
    // modeSwitch.checked binding would still read "true" here. -------------
    assert_eq!(
        recorded(&mut probe, "is-automatic-after-second-undo"),
        "false",
        "undoLayout()'s own restore path must genuinely flip isAutomaticLayoutMode back"
    );
    assert_eq!(
        recorded(&mut probe, "mode-switch-checked-after-second-undo"),
        "false",
        "modeSwitch.checked must resync through undoLayout's own restore path, not just \
         through its own setter -- this is the M2 reactivity fix"
    );
    assert_eq!(
        recorded(&mut probe, "undo-enabled-after-second-undo"),
        "true",
        "the history still has an earlier entry left to undo to"
    );
}

// --- Test 6: commitTableDrag itself commits to LayoutHistory
// (specs/diagram-layout/tasks.md task 23) --------------------------------

const MOVE_UNDO_WRAPPER_QML: &str = r#"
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

    function recordPositions(prefix) {
        const a = root.findDelegate("a");
        const c = root.findDelegate("c");
        root.probe.record(prefix + "-a-x", a.x.toString());
        root.probe.record(prefix + "-a-y", a.y.toString());
        root.probe.record(prefix + "-c-x", c.x.toString());
        root.probe.record(prefix + "-c-y", c.y.toString());
    }

    // --- Stage 1: fresh load -- record the pre-drag arrangement, nothing
    // undoable yet --------------------------------------------------------
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.recordPositions("before-drag");
            root.probe.record("can-undo-before-drag", root.layoutController.canUndoLayout.toString());
            root.layoutController.commitTableDrag("a", 777, 888);
            afterCommitTimer.running = true;
        }
    }

    // --- Stage 2: the committed drag must be undoable through
    // LayoutHistory -- not just an in-memory position update --------------
    Timer {
        id: afterCommitTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("after-drag");
            root.probe.record("can-undo-after-drag", root.layoutController.canUndoLayout.toString());
            root.layoutController.undoLayout();
            afterUndoTimer.running = true;
        }
    }

    // --- Stage 3: undo must restore the exact pre-drag arrangement, for
    // EVERY node -- not just the dragged one -------------------------------
    Timer {
        id: afterUndoTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositions("after-undo");
            root.probe.record("can-undo-after-undo", root.layoutController.canUndoLayout.toString());
            Qt.quit();
        }
    }
}
"#;

#[test]
fn committing_a_table_drag_commits_to_layout_history_and_undo_restores_the_exact_pre_drag_arrangement()
 {
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        MOVE_UNDO_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    // --- Nothing undoable before any drag has ever committed ---------------
    assert_eq!(recorded(&mut probe, "can-undo-before-drag"), "false");

    // --- The drag genuinely moved "a" ---------------------------------------
    assert_eq!(recorded(&mut probe, "after-drag-a-x"), "777");
    assert_eq!(recorded(&mut probe, "after-drag-a-y"), "888");
    assert_ne!(
        recorded(&mut probe, "before-drag-a-x"),
        recorded(&mut probe, "after-drag-a-x"),
        "the drag must have actually moved node a"
    );

    // --- Task 23's own wiring: the committed drag must be undoable through
    // LayoutHistory -- the defect the wiring below fixes: before it,
    // commit_table_drag never called history.commit, so this stayed "false" -
    assert_eq!(
        recorded(&mut probe, "can-undo-after-drag"),
        "true",
        "commit_table_drag must commit both a pre- and a post-drag LayoutSnapshot to \
         LayoutHistory, exactly like reset_layout already does for a reset"
    );

    // --- undo must restore the EXACT pre-drag arrangement -- both nodes,
    // not just the dragged one, mirroring full_snapshot_for_reset's own
    // completeness guarantee for reset_layout's pre-reset entry -------------
    for node in ["a", "c"] {
        for axis in ["x", "y"] {
            let key = format!("{node}-{axis}");
            assert_eq!(
                recorded(&mut probe, &format!("before-drag-{key}")),
                recorded(&mut probe, &format!("after-undo-{key}")),
                "undoing a committed drag must restore node {node:?}'s own pre-drag {axis} \
                 coordinate exactly"
            );
        }
    }

    // --- the history is back at its own bottom entry ------------------------
    assert_eq!(recorded(&mut probe, "can-undo-after-undo"), "false");
}

// --- Test 7: two sequential committed drags each get their own real undo
// step -- no duplicate LayoutHistory entry (task 23 cascade-review
// amendment) --------------------------------------------------------------

const TWO_DRAGS_UNDO_WRAPPER_QML: &str = r#"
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

    function recordPositionA(prefix) {
        const a = root.findDelegate("a");
        root.probe.record(prefix + "-a-x", a.x.toString());
        root.probe.record(prefix + "-a-y", a.y.toString());
    }

    // --- Stage 1: fresh load -- record the original, pre-either-drag
    // position, then commit the first drag ---------------------------------
    Timer {
        id: afterLoadTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.recordPositionA("initial");
            root.layoutController.commitTableDrag("a", 100, 100);
            afterDrag1Timer.running = true;
        }
    }

    // --- Stage 2: first drag committed -- record it, then commit a SECOND,
    // different drag of the same table --------------------------------------
    Timer {
        id: afterDrag1Timer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositionA("after-drag1");
            root.probe.record("can-undo-after-drag1", root.layoutController.canUndoLayout.toString());
            root.layoutController.commitTableDrag("a", 500, 500);
            afterDrag2Timer.running = true;
        }
    }

    // --- Stage 3: second drag committed -- record it, then undo once -------
    Timer {
        id: afterDrag2Timer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositionA("after-drag2");
            root.probe.record("can-undo-after-drag2", root.layoutController.canUndoLayout.toString());
            root.layoutController.undoLayout();
            afterUndo1Timer.running = true;
        }
    }

    // --- Stage 4: first undo must restore the post-first-drag position,
    // with a real entry still left to undo -----------------------------------
    Timer {
        id: afterUndo1Timer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositionA("after-undo1");
            root.probe.record("can-undo-after-undo1", root.layoutController.canUndoLayout.toString());
            root.layoutController.undoLayout();
            afterUndo2Timer.running = true;
        }
    }

    // --- Stage 5: second undo must restore the ORIGINAL, pre-either-drag
    // position, with nothing left to undo -------------------------------------
    Timer {
        id: afterUndo2Timer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            root.recordPositionA("after-undo2");
            root.probe.record("can-undo-after-undo2", root.layoutController.canUndoLayout.toString());
            Qt.quit();
        }
    }
}
"#;

#[test]
fn two_sequential_committed_drags_each_get_their_own_real_undo_step_not_a_duplicate_entry() {
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    layout_controller.pin_mut().configure(
        synchronous_submitter(),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller.pin_mut().load_graph(sample_graph());

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    run_wrapper(
        TWO_DRAGS_UNDO_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
        &mut layout_controller,
        &mut translation_bridge,
        &mut probe,
    );

    // --- both drags genuinely moved "a", to two distinct positions ---------
    assert_eq!(recorded(&mut probe, "after-drag1-a-x"), "100");
    assert_eq!(recorded(&mut probe, "after-drag1-a-y"), "100");
    assert_eq!(recorded(&mut probe, "after-drag2-a-x"), "500");
    assert_eq!(recorded(&mut probe, "after-drag2-a-y"), "500");

    // --- both commits are undoable -- canUndoLayout must never read false
    // between the two drags ---------------------------------------------------
    assert_eq!(recorded(&mut probe, "can-undo-after-drag1"), "true");
    assert_eq!(recorded(&mut probe, "can-undo-after-drag2"), "true");

    // --- the FIRST undo restores the post-first-drag position, not the
    // original -- proving it is a real, distinct step, not a jump straight
    // to the bottom ------------------------------------------------------------
    assert_eq!(recorded(&mut probe, "after-undo1-a-x"), "100");
    assert_eq!(recorded(&mut probe, "after-undo1-a-y"), "100");
    assert_eq!(
        recorded(&mut probe, "can-undo-after-undo1"),
        "true",
        "a real entry -- the original, pre-first-drag arrangement -- must still be left to \
         undo; before the fix this stayed \"true\" for the wrong reason (a redundant \
         duplicate entry still sat beneath the cursor)"
    );

    // --- the SECOND undo restores the ORIGINAL, pre-either-drag position --
    // the key proof: a genuinely different value from the first undo, not a
    // repeat of it (the fixed defect's own symptom) ---------------------------
    assert_eq!(
        recorded(&mut probe, "after-undo2-a-x"),
        recorded(&mut probe, "initial-a-x"),
        "the second undo must restore the exact original x coordinate, from before either drag"
    );
    assert_eq!(
        recorded(&mut probe, "after-undo2-a-y"),
        recorded(&mut probe, "initial-a-y"),
        "the second undo must restore the exact original y coordinate, from before either drag"
    );
    assert_ne!(
        recorded(&mut probe, "after-undo2-a-x"),
        recorded(&mut probe, "after-undo1-a-x"),
        "the two undo steps must restore genuinely different positions -- a duplicate \
         LayoutHistory entry would make the second undo a dead click, identical to the first"
    );

    // --- exactly two real undo steps for two drags -- nothing left after the
    // second one, no phantom third entry --------------------------------------
    assert_eq!(
        recorded(&mut probe, "can-undo-after-undo2"),
        "false",
        "two committed drags must support exactly two real undo steps -- a redundant \
         duplicate pre-drag entry would leave a spurious third one still undoable here"
    );
}
