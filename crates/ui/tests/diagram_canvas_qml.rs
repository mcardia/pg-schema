//! `DiagramCanvas.qml`'s own QML smoke test (`specs/diagram-layout/tasks.md`
//! task 19, plan.md's "`ui` bridge + QML" test-strategy row). Drives the
//! real, shipped `crates/ui/qml/DiagramCanvas.qml` through a real, offscreen
//! `QQmlApplicationEngine`, bound to real `DiagramTableModel`/
//! `DiagramConnectorModel` bridges — mirrors
//! `crates/ui/tests/workspace_model_qml.rs`'s own precedent of loading a
//! real, shipped component directly, and its own "why `app.exec()` +
//! `Qt.quit()`, not a manual event-pump" rationale (`cxx-qt-lib` 0.9.1 has
//! no `QCoreApplication::processEvents` equivalent) verbatim.
//!
//! ## What this proves that `crate::diagram_canvas_state`'s own unit tests
//! cannot
//!
//! `crates/ui/src/diagram_canvas_state.rs`'s own test suite already proves
//! `compute_layout`'s placement/routing correctness exhaustively, in
//! isolation, against plain Rust values. What only a real Qt event loop can
//! prove: that `DiagramTableModel`'s `x`/`y`/`width`/`height`/`label` roles
//! actually reach `DiagramCanvas.qml`'s real `Rectangle` delegate (a
//! delegate's own `x`/`y`/`width` genuinely equal the row's own values, not
//! merely the model holding the right numbers), and that
//! `DiagramConnectorModel`'s `points` role actually reaches a real
//! `Shape`/`ShapePath`/`PathPolyline` — proven here by reading the
//! delegate's own rendered geometry back out via `QmlSmokeProbe`, exactly
//! `workspace_model_qml.rs`'s own "what only a real Qt event loop can prove"
//! section states for its own sibling model.
//!
//! `DiagramTableModel::set_rows`/`DiagramConnectorModel::set_rows` stand in
//! here for `crate::diagram_layout_controller`'s real `load_graph` hand-off
//! (a plain Rust method, directly callable, since this test has no need to
//! drive a real `LayoutJobSubmitter`/off-thread computation to reach it) —
//! that hand-off's own wiring is proven separately, without any Qt
//! involvement, by `crate::diagram_canvas_state::submit_layout_job`'s own
//! unit tests and `crates/app/src/composition.rs`'s own
//! `layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`.
//!
//! `DiagramCanvas.qml`'s own `translationBridge` property (task 22, added
//! alongside its new layout-mode toggle/reset/warning toolbar) is a
//! `required property` — [`configured_translation_bridge`] below supplies a
//! real, working one, mirroring `crates/ui/tests/workspace_model_qml.rs`'s
//! own identically-shaped fixture; this file has nothing of its own to
//! prove about translation, so the toolbar's own labels are never asserted
//! here (`crates/ui/tests/diagram_canvas_layout_mode_qml.rs` owns that).

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use ui::diagram_canvas_state::{ConnectorRow, TableNodeRow};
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

    // A real, non-zero-delay Timer rather than Qt.callLater — mirrors
    // crates/ui/tests/workspace_model_qml.rs's own identical rationale:
    // Repeater.count updates immediately off the model, but delegate
    // *instantiation* (what itemAt needs) runs on a later scene-graph
    // polish pass this test must give a real event-loop window to complete.
    Timer {
        id: snapshotTimer
        interval: 50
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("table-count", canvas.tableRepeater.count.toString());
            for (let i = 0; i < canvas.tableRepeater.count; i++) {
                const item = canvas.tableRepeater.itemAt(i);
                root.probe.record("table-" + i + "-x", item ? item.x.toString() : "MISSING");
                root.probe.record("table-" + i + "-y", item ? item.y.toString() : "MISSING");
                root.probe.record("table-" + i + "-width", item ? item.width.toString() : "MISSING");
                root.probe.record("table-" + i + "-height", item ? item.height.toString() : "MISSING");
                root.probe.record("table-" + i + "-label", item ? item.children[0].text : "MISSING");
            }
            root.probe.record("connector-count", canvas.connectorRepeater.count.toString());
            for (let i = 0; i < canvas.connectorRepeater.count; i++) {
                const shape = canvas.connectorRepeater.itemAt(i);
                const polyline = shape ? shape.data[0].pathElements[0] : null;
                root.probe.record("connector-" + i + "-point-count", polyline ? polyline.path.length.toString() : "MISSING");
            }
            Qt.quit();
        }
    }

    Component.onCompleted: snapshotTimer.running = true
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn the_real_diagram_canvas_renders_table_boxes_and_connector_shapes_from_real_models() {
    // SAFETY: this is the only `#[test]` in this file, so exactly one
    // process runs it under `cargo-nextest` (TESTING.md's primary runner)
    // regardless — mirrors every sibling QML test file's own identical
    // `QT_QPA_PLATFORM` note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut table_model = DiagramTableModel::new();
    table_model.pin_mut().set_rows(vec![
        table_row("tbl_orders", "sales.orders", 0.0, 0.0),
        table_row("tbl_customers", "sales.customers", 320.0, 160.0),
    ]);

    let mut connector_model = DiagramConnectorModel::new();
    connector_model.pin_mut().set_rows(vec![connector_row(
        "tbl_orders",
        "tbl_customers",
        &[(100.0, 80.0), (100.0, 200.0), (320.0, 200.0)],
    )]);

    // Required by DiagramCanvas.qml's own `layoutController` property
    // (task 20) — never `configure`d or driven in this test's own flow,
    // since this file proves rendering, not interaction (task 20's own
    // interaction round trip is proven separately,
    // `crates/ui/tests/diagram_canvas_interaction_qml.rs`).
    let mut layout_controller = DiagramLayoutController::new();

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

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
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///diagram_canvas_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the snapshot must be recorded well within the 5 s backstop"
    );

    // --- Table boxes: real Rectangle delegates at the real computed position
    assert_eq!(recorded(&mut probe, "table-count"), "2");
    assert_eq!(recorded(&mut probe, "table-0-x"), "0");
    assert_eq!(recorded(&mut probe, "table-0-y"), "0");
    assert_eq!(recorded(&mut probe, "table-0-width"), "200");
    assert_eq!(recorded(&mut probe, "table-0-height"), "80");
    assert_eq!(recorded(&mut probe, "table-0-label"), "sales.orders");
    assert_eq!(recorded(&mut probe, "table-1-x"), "320");
    assert_eq!(recorded(&mut probe, "table-1-y"), "160");
    assert_eq!(recorded(&mut probe, "table-1-label"), "sales.customers");

    // --- Connectors: a real Shape/ShapePath/PathPolyline carrying the same
    // point count this test's own fixture supplied — proving the QVariant
    // list of QPointF (crate::diagram_connector_model's own encoding)
    // genuinely reaches a live PathPolyline.path binding.
    assert_eq!(recorded(&mut probe, "connector-count"), "1");
    assert_eq!(recorded(&mut probe, "connector-0-point-count"), "3");
}
