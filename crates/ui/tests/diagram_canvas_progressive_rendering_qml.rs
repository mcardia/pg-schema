//! `DiagramCanvas.qml`'s own viewport-based progressive-rendering QML smoke
//! test (`specs/diagram-layout/tasks.md` task 21, "viewport-based
//! progressive rendering for large schemas"). Drives the real, shipped
//! `crates/ui/qml/DiagramCanvas.qml` through a real, offscreen
//! `QQmlApplicationEngine`, bound to real `DiagramTableModel`/
//! `DiagramConnectorModel` bridges — mirrors `crates/ui/tests/
//! diagram_canvas_qml.rs`'s own precedent (task 19) of loading the real,
//! shipped component directly, extended here to the two mechanisms task 21
//! adds (`crate::diagram_canvas_state`'s own "Task 21" module-doc section
//! has the full investigation and design; `crates/ui/qml/DiagramCanvas.qml`'s
//! own module doc has the QML-side half).
//!
//! ## What each test proves
//!
//! [`a_large_row_count_is_progressively_revealed_in_batches_not_instantiated_all_at_once`]
//! is the count-based witness that delegate instantiation for a large
//! schema is genuinely deferred, not immediate: right after the real models
//! are populated with a row count well beyond one
//! [`ui::diagram_canvas_state::REVEAL_BATCH_SIZE`], the real, rendered
//! `Repeater`s report only the first batch — proven *before* any
//! `revealTimer` tick could possibly have fired yet, since
//! `Component.onCompleted`'s own synchronous JavaScript always runs before
//! the event loop processes its first `Timer` event — and only reach the
//! real, full row count once enough real `revealTimer` ticks have actually
//! run. It also proves the *content* half, not just the count: a
//! late-batch row (never present in the very first batch) has real,
//! correct delegate data once revealed — not merely a bigger `count`.
//!
//! [`panning_into_a_previously_off_screen_region_reveals_it_and_hides_the_one_left_behind`]
//! is the correctness half of viewport culling: a real table delegate's own
//! `visible` genuinely tracks whether its own screen-space rect currently
//! intersects `root`'s own viewport rect, in *both* directions — a
//! previously off-screen node becomes visible once panned into view, and a
//! previously on-screen node becomes invisible once panned away — proving
//! nothing is ever permanently hidden (or spuriously always visible)
//! regardless of where the viewport currently sits.
//!
//! [`zooming_the_content_area_reveals_a_previously_off_screen_node_and_hides_a_previously_on_screen_one`]
//! (cascade-review amendment, F2) is the same correctness proof as the
//! panning test above, applied to the other half of `nodeIntersectsViewport`'s
//! own math (`crates/ui/qml/DiagramCanvas.qml`'s own "Task 21" module-doc
//! section): `contentArea.scale`, not `.x`/`.y` — previously unverified by
//! any automated test, though plausibly correct by inspection. Both
//! directions in one pass: zooming out reveals a node previously outside
//! the viewport purely because its own screen-space position shrank;
//! zooming in hides a node previously inside it purely because its own
//! screen-space position grew past the edge.
//!
//! All three tests deliberately keep their own row count comfortably inside
//! one reveal batch where progressive reveal is not what is being proven
//! (the second and third tests), so the mechanisms are each exercised in
//! isolation rather than conflated.
//!
//! ## Why `app.exec()` + `Qt.quit()`, and why `set_rows` runs before the
//! ## engine loads
//!
//! Same reasoning as every sibling QML test file in this crate (`cxx-qt-lib`
//! 0.9.1 exposes no `QCoreApplication::processEvents` equivalent,
//! `crates/ui/tests/diagram_canvas_qml.rs`'s own "why `app.exec()`..."
//! rationale applies verbatim). `set_rows` is called directly from Rust,
//! before `engine.load_data(...)` ever runs — mirroring every sibling QML
//! test's own established shape — which is exactly why
//! `DiagramCanvas.qml`'s own `Component.onCompleted: revealTimer.start()`
//! exists at all (module doc's own "Task 21" section): the very first
//! `modelReset` this test's own `set_rows` calls trigger fires *before* any
//! QML `Connections` object watching for it even exists yet, so only
//! `Component.onCompleted`'s own unconditional start reliably picks up
//! progressive reveal's own first pending batch.
//!
//! `DiagramCanvas.qml`'s own `translationBridge` property (task 22) is a
//! `required property` — [`configured_translation_bridge`] below supplies a
//! real, working one through the shared [`run_wrapper`], mirroring
//! `crates/ui/tests/workspace_model_qml.rs`'s own identically-shaped
//! fixture; this file has nothing of its own to prove about translation.

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use ui::diagram_canvas_state::{ConnectorRow, REVEAL_BATCH_SIZE, TableNodeRow};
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

fn table_row(node_id: &str, label: &str, x: f64, y: f64) -> TableNodeRow {
    TableNodeRow {
        node_id: node_id.to_string(),
        label: label.to_string(),
        x,
        y,
        width: 200.0,
        height: 80.0,
    }
}

fn connector_row(source_id: &str, target_id: &str, points: &[(f64, f64)]) -> ConnectorRow {
    ConnectorRow {
        source_id: source_id.to_string(),
        target_id: target_id.to_string(),
        points: points.to_vec(),
        fallback: false,
    }
}

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

/// Common engine/wiring boilerplate every test below shares — mirrors
/// `crates/ui/tests/diagram_canvas_qml.rs`'s own established shape, factored
/// out since this file has two independent `#[test]`s that both need it.
fn run_wrapper(
    wrapper_qml: &str,
    table_model: &mut cxx::UniquePtr<DiagramTableModel>,
    connector_model: &mut cxx::UniquePtr<DiagramConnectorModel>,
) -> cxx::UniquePtr<QmlSmokeProbe> {
    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let mut layout_controller = DiagramLayoutController::new();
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
        &QByteArray::from(wrapper_qml.as_bytes()),
        &QUrl::from("file:///diagram_canvas_progressive_rendering_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the test's own sequence must settle well within the 5 s backstop"
    );

    probe
}

// --- Progressive reveal: a count-based witness that instantiation is
// deferred, plus a content-based witness that nothing stays permanently
// missing -------------------------------------------------------------------

const PROGRESSIVE_REVEAL_WRAPPER_QML: &str = r#"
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

    function findTableDelegate(nodeId) {
        for (let i = 0; i < canvas.tableRepeater.count; i++) {
            const item = canvas.tableRepeater.itemAt(i);
            if (item && item.model.nodeId === nodeId) {
                return item;
            }
        }
        return null;
    }

    // Generous relative to what full reveal actually needs (a handful of
    // revealTimer ticks at its own 24 ms cadence,
    // crates/ui/qml/DiagramCanvas.qml's own module doc) — bounded by
    // timeoutTimer above if something genuinely hangs.
    Timer {
        id: settleTimer
        interval: 800
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("settled-table-count", canvas.tableRepeater.count.toString());
            root.probe.record("settled-connector-count", canvas.connectorRepeater.count.toString());
            const lastDelegate = root.findTableDelegate("t-last");
            root.probe.record("settled-last-found", lastDelegate ? "true" : "false");
            if (lastDelegate) {
                root.probe.record("settled-last-label", lastDelegate.children[0].text);
            }
            Qt.quit();
        }
    }

    Component.onCompleted: {
        // Synchronous — runs before the event loop can process even a 0 ms
        // Timer event, let alone revealTimer's own 24 ms one (this file's
        // own module doc, "Why app.exec()..." section) — a deterministic,
        // non-racy snapshot of the state immediately after load, before any
        // progressive-reveal catch-up tick has had a chance to run.
        root.probe.record("immediate-table-count", canvas.tableRepeater.count.toString());
        root.probe.record("immediate-connector-count", canvas.connectorRepeater.count.toString());
        settleTimer.running = true;
    }
}
"#;

#[test]
fn a_large_row_count_is_progressively_revealed_in_batches_not_instantiated_all_at_once() {
    // SAFETY: `cargo-nextest` (TESTING.md's primary runner) gives every
    // `#[test]` fn its own process regardless of how many live in one file
    // — mirrors every sibling QML test file's own identical note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let table_total = REVEAL_BATCH_SIZE * 3 + 7;
    let connector_total = REVEAL_BATCH_SIZE * 2 + 5;

    let mut table_rows: Vec<TableNodeRow> = (0..table_total)
        .map(|i| table_row(&format!("t{i}"), &format!("s.t{i}"), i as f64 * 10.0, 0.0))
        .collect();
    // A distinctly-named last row, deliberately never in the first batch —
    // this test's own content witness (module doc's own "What each test
    // proves" section) that a late batch carries real, correct data, not
    // just a bigger count.
    table_rows.push(table_row("t-last", "s.t_last", 999_999.0, 0.0));
    let table_total = table_rows.len();

    let connector_rows: Vec<ConnectorRow> = (0..connector_total)
        .map(|i| {
            connector_row(
                &format!("s{i}"),
                &format!("t{i}"),
                &[(0.0, 0.0), (10.0, 0.0)],
            )
        })
        .collect();

    let mut table_model = DiagramTableModel::new();
    table_model.pin_mut().set_rows(table_rows);
    let mut connector_model = DiagramConnectorModel::new();
    connector_model.pin_mut().set_rows(connector_rows);

    let mut probe = run_wrapper(
        PROGRESSIVE_REVEAL_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
    );

    // --- Immediately after load: only the first batch is instantiated -----
    assert_eq!(
        recorded(&mut probe, "immediate-table-count"),
        REVEAL_BATCH_SIZE.to_string(),
        "a large table row count must not be instantiated all at once on the very frame the \
         model resets"
    );
    assert_eq!(
        recorded(&mut probe, "immediate-connector-count"),
        REVEAL_BATCH_SIZE.to_string(),
        "the same progressive-reveal deferral applies to the connector model"
    );

    // --- Once settled: every row eventually reaches the real, rendered
    // Repeaters -- nothing is permanently missing ---------------------------
    assert_eq!(
        recorded(&mut probe, "settled-table-count"),
        table_total.to_string()
    );
    assert_eq!(
        recorded(&mut probe, "settled-connector-count"),
        connector_total.to_string()
    );
    assert_eq!(
        recorded(&mut probe, "settled-last-found"),
        "true",
        "the deliberately-last row must eventually get a real delegate, not just be counted"
    );
    assert_eq!(recorded(&mut probe, "settled-last-label"), "s.t_last");
}

// --- Viewport culling: panning reveals what enters, hides what leaves ------

const PAN_VISIBILITY_WRAPPER_QML: &str = r#"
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

    // Explicit, non-zero geometry: DiagramCanvas.qml's own viewport test
    // reads root.width/root.height directly (its own module doc, "Task 21"
    // section) -- an un-anchored, un-sized instance (as every sibling QML
    // test file in this crate otherwise uses) would test against a 0x0
    // viewport, which is correct but not what this test means to exercise.
    DiagramCanvas {
        id: canvas
        width: 400
        height: 300
        tableModel: root.tableModel
        connectorModel: root.connectorModel
        layoutController: root.layoutController
        translationBridge: root.translationBridge
    }

    function findTableDelegate(nodeId) {
        for (let i = 0; i < canvas.tableRepeater.count; i++) {
            const item = canvas.tableRepeater.itemAt(i);
            if (item && item.model.nodeId === nodeId) {
                return item;
            }
        }
        return null;
    }

    Timer {
        id: initialTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const near = root.findTableDelegate("near");
            const far = root.findTableDelegate("far");
            root.probe.record("initial-near-visible", near.visible.toString());
            root.probe.record("initial-far-visible", far.visible.toString());

            // Panning set directly on contentArea, exactly like
            // crates/ui/tests/diagram_canvas_interaction_qml.rs's own
            // established precedent for testing the pan/zoom transform's
            // effect without driving a synthesized pointer gesture.
            canvas.contentArea.x = -4900;
            canvas.contentArea.y = -4900;

            afterPanTimer.running = true;
        }
    }

    Timer {
        id: afterPanTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const near = root.findTableDelegate("near");
            const far = root.findTableDelegate("far");
            root.probe.record("after-pan-near-visible", near.visible.toString());
            root.probe.record("after-pan-far-visible", far.visible.toString());
            Qt.quit();
        }
    }

    Component.onCompleted: initialTimer.running = true
}
"#;

#[test]
fn panning_into_a_previously_off_screen_region_reveals_it_and_hides_the_one_left_behind() {
    // SAFETY: see the sibling test's own identical note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut table_model = DiagramTableModel::new();
    table_model.pin_mut().set_rows(vec![
        table_row("near", "sales.near", 0.0, 0.0),
        table_row("far", "sales.far", 5000.0, 5000.0),
    ]);
    let mut connector_model = DiagramConnectorModel::new();
    // No connectors needed for this test's own concern; an empty model is a
    // legitimate, already-proven-empty-safe input
    // (`crate::diagram_canvas_state`'s own `an_empty_graph_yields_an_empty_outcome`
    // and this model's own `starts_empty` test).

    let mut probe = run_wrapper(
        PAN_VISIBILITY_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
    );

    // --- Before panning: "near" (0,0) is inside the 400x300 viewport at the
    // default identity transform, "far" (5000,5000) is not --------------
    assert_eq!(
        recorded(&mut probe, "initial-near-visible"),
        "true",
        "a table placed within the default, un-panned viewport must be visible"
    );
    assert_eq!(
        recorded(&mut probe, "initial-far-visible"),
        "false",
        "a table placed far outside the default viewport must not be visible"
    );

    // --- After panning contentArea by (-4900, -4900): "far" is now inside
    // the viewport, "near" is now outside it -- both directions of the
    // correctness half of viewport culling, in one pan -----------------
    assert_eq!(
        recorded(&mut probe, "after-pan-far-visible"),
        "true",
        "panning a previously off-screen table into the viewport must make it visible -- \
         nothing may stay permanently hidden"
    );
    assert_eq!(
        recorded(&mut probe, "after-pan-near-visible"),
        "false",
        "panning a previously on-screen table out of the viewport must hide it -- viewport \
         culling must track both directions, not just reveal"
    );
}

// --- F2 (cascade-review amendment, optional): viewport culling under zoom
// -- the only prior culling test (above) only ever varies contentArea.x/.y
// (pan); this one varies contentArea.scale instead, the branch of
// nodeIntersectsViewport's own math (crates/ui/qml/DiagramCanvas.qml's own
// "Task 21" module-doc section) `screenX = contentArea.x + nodeX *
// contentArea.scale` that was otherwise unverified by any automated test ---

const ZOOM_VISIBILITY_WRAPPER_QML: &str = r#"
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

    // Same explicit, non-zero 400x300 geometry as the sibling pan-visibility
    // test above, for the identical reason (this file's own module doc's
    // "explicit, non-zero geometry" note on the pan wrapper).
    DiagramCanvas {
        id: canvas
        width: 400
        height: 300
        tableModel: root.tableModel
        connectorModel: root.connectorModel
        layoutController: root.layoutController
        translationBridge: root.translationBridge
    }

    function findTableDelegate(nodeId) {
        for (let i = 0; i < canvas.tableRepeater.count; i++) {
            const item = canvas.tableRepeater.itemAt(i);
            if (item && item.model.nodeId === nodeId) {
                return item;
            }
        }
        return null;
    }

    // "far" (x: 1000) sits well outside the 400-wide viewport at the
    // default, un-zoomed scale (1.0): screenX = 0 + 1000 * 1.0 = 1000 > 400.
    // "edge" (x: 350) sits just inside it at scale 1.0 (screenX = 350 <=
    // 400), but is pushed outside once zoomed *in* far enough that its own
    // screen-space x alone exceeds the viewport width (screenX = 350 * 2.0
    // = 700 > 400) -- zoom moves a node's own screen position, not merely
    // its rendered size, exactly the branch of nodeIntersectsViewport's own
    // math this test means to exercise.
    Timer {
        id: initialTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const far = root.findTableDelegate("far");
            const edge = root.findTableDelegate("edge");
            root.probe.record("initial-far-visible", far.visible.toString());
            root.probe.record("initial-edge-visible", edge.visible.toString());

            // Zoom out: a node previously outside the viewport comes into
            // view purely because contentArea.scale shrank its own
            // screen-space position (screenX = 1000 * 0.3 = 300 <= 400).
            canvas.contentArea.scale = 0.3;
            afterZoomOutTimer.running = true;
        }
    }

    Timer {
        id: afterZoomOutTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const far = root.findTableDelegate("far");
            root.probe.record("after-zoom-out-far-visible", far.visible.toString());

            // Zoom in: a node previously inside the viewport is pushed
            // outside it purely because contentArea.scale grew its own
            // screen-space position (screenX = 350 * 2.0 = 700 > 400).
            canvas.contentArea.scale = 2.0;
            afterZoomInTimer.running = true;
        }
    }

    Timer {
        id: afterZoomInTimer
        interval: 60
        running: false
        repeat: false
        onTriggered: {
            const edge = root.findTableDelegate("edge");
            root.probe.record("after-zoom-in-edge-visible", edge.visible.toString());
            Qt.quit();
        }
    }

    Component.onCompleted: initialTimer.running = true
}
"#;

#[test]
fn zooming_the_content_area_reveals_a_previously_off_screen_node_and_hides_a_previously_on_screen_one()
 {
    // SAFETY: see the sibling tests' own identical note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut table_model = DiagramTableModel::new();
    table_model.pin_mut().set_rows(vec![
        table_row("far", "sales.far", 1000.0, 0.0),
        table_row("edge", "sales.edge", 350.0, 0.0),
    ]);
    let mut connector_model = DiagramConnectorModel::new();
    // No connectors needed -- see the sibling pan-visibility test's own
    // identical note on an empty connector model being a legitimate,
    // already-proven-empty-safe input.

    let mut probe = run_wrapper(
        ZOOM_VISIBILITY_WRAPPER_QML,
        &mut table_model,
        &mut connector_model,
    );

    // --- Before zooming: "far" is outside the default, un-zoomed 400x300
    // viewport; "edge" is inside it -----------------------------------------
    assert_eq!(
        recorded(&mut probe, "initial-far-visible"),
        "false",
        "a table placed far outside the default, un-zoomed viewport must not be visible"
    );
    assert_eq!(
        recorded(&mut probe, "initial-edge-visible"),
        "true",
        "a table placed just inside the default, un-zoomed viewport must be visible"
    );

    // --- Zooming out reveals a previously off-screen node; zooming in hides
    // a previously on-screen one -- both directions of the zoom branch of
    // nodeIntersectsViewport's own math, in one pass -------------------------
    assert_eq!(
        recorded(&mut probe, "after-zoom-out-far-visible"),
        "true",
        "zooming out must reveal a node that was previously off-screen purely because its own \
         screen-space position shrank toward the viewport"
    );
    assert_eq!(
        recorded(&mut probe, "after-zoom-in-edge-visible"),
        "false",
        "zooming in must hide a node that was previously on-screen purely because its own \
         screen-space position grew past the viewport edge"
    );
}
