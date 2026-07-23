//! `SchemaWorkspace.qml` + `WorkspaceModel`'s QML smoke test
//! (`specs/reverse-engineering/tasks.md` task 22, plan.md's own "`ui`
//! bridge + QML" test-strategy row: "Bridge unit tests for view-model
//! state (tabs list, tree structure, warnings); smoke test for wizard
//! flow" — this file is the tabs/tree half's own smoke test). Drives the
//! real, shipped `crates/ui/qml/SchemaWorkspace.qml` through a real,
//! offscreen `QQmlApplicationEngine`, bound to a real `WorkspaceModel`
//! bridge — mirrors `crates/ui/tests/workspace_empty_state_qml.rs`'s own
//! precedent of loading a real, shipped component directly (not through
//! `main.qml`'s own wrapping, whose own switch — `WorkspaceEmptyState`
//! versus `SchemaWorkspace`, toggled by `workspaceModel.hasModel` — is
//! separately proven by `crates/ui/tests/workspace_shell_qml.rs`).
//!
//! ## What this proves that `crate::workspace_model_state`'s own unit
//! tests cannot
//!
//! `crates/ui/src/workspace_model_state.rs`'s own test suite already
//! proves the flattening/collapse logic exhaustively in isolation, against
//! plain Rust values. What only a real Qt event loop can prove: that
//! `WorkspaceModel`'s role names actually reach `SchemaWorkspace.qml`'s
//! real delegates (`model.rowKind`/`model.displayText`/...), that its
//! group labels actually resolve through a real `TranslationBridge`
//! (`root.tr(model.groupKey)`), that `schemaNames` actually drives a real
//! `TabBar`'s `Repeater` and the tab-content placeholder's own
//! `schemaNames[schemaTabBar.currentIndex]` expression (`tabPlaceholderLabel`
//! below — the one place this codebase indexes a `QList_QString` qproperty
//! with `[]` in QML, confirmed via `grep -rn "schemaNames\[" crates/ui/qml/
//! *.qml`), and that `toggleSchema` — invoked here exactly
//! as a real click on a schema-kind delegate's own `onClicked` handler
//! would invoke it (`SchemaWorkspace.qml`'s own body) — actually reaches
//! the rendered `ListView` after a live `beginResetModel`/`endResetModel`
//! pair, not merely the underlying Rust state.
//!
//! `WorkspaceModel::set_model` stands in here for `crate::import_wizard`'s
//! real hand-off (a plain Rust method, directly callable, since this test
//! has no need to drive a real `ImportWizardBridge`/`Introspector` to
//! reach it) — that hand-off itself is proven separately, end to end,
//! by `crates/ui/tests/import_wizard_qml.rs`'s own `scenario_success`.
//!
//! ## Why `app.exec()` + `Qt.quit()`, not a manual event-pump
//!
//! Same reasoning as `crates/ui/tests/import_wizard_qml.rs`'s own
//! identical module-doc section: `cxx-qt-lib` 0.9.1 exposes no
//! `QCoreApplication::processEvents` equivalent, so a real, bounded
//! `app.exec()` run, driven to a deterministic stop by the wrapper QML
//! document's own `Qt.quit()`, is how this test lets `ListView`/`TabBar`
//! actually process a live model-reset before reading their own rendered
//! state back out. Two real, short (50 ms) `Timer`s, not `Qt.callLater`:
//! confirmed live, `ListView.count` updates immediately off the model (a
//! plain property read), but delegate *instantiation* — what
//! `itemAtIndex(...)` needs to return a real item rather than `null` — runs
//! on a later scene-graph polish pass that a single `Qt.callLater` hop does
//! not reliably wait out (an earlier revision of this file, using
//! `Qt.callLater`, reliably read a correct `count` but an un-instantiated,
//! `null` delegate at index 0). A real `Timer` interval instead gives the
//! event loop an actual window of wall-clock time to run that pass — the
//! same "give it a real window to settle" rationale
//! `crates/ui/tests/import_wizard_qml.rs`'s own `quitDelayTimer` already
//! establishes, for an unrelated reason. The first timer's snapshot proves
//! the initial render; its own `onTriggered` then calls `toggleSchema(0)`
//! and starts the second timer, whose snapshot proves the live collapse.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl, QVariant,
};

use pg_schema_core::model::{
    DataType, Definition, EntityId, ObjectName, RowSecurity, SchemaModel, Table, View, ViewColumn,
};
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::workspace_model::qobject::WorkspaceModel;

/// A no-op sink — mirrors `crates/ui/tests/i18n_qml_smoke.rs`'s own
/// identically-named/identically-justified fixture.
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs — mirrors `crates/ui/tests/import_wizard_qml.rs`'s own
/// identically-shaped, identically-justified `configured_translation_bridge`
/// (duplicated rather than shared across files, this crate's own
/// established convention for its QML test fixtures).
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

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn table(value: &str) -> Table {
    Table::new(
        id(&format!("tbl_{value}")),
        name(value),
        None,
        false,
        vec![],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        None,
    )
}

fn view(value: &str) -> View {
    View::new(
        id(&format!("vw_{value}")),
        name(value),
        vec![ViewColumn::new(
            name("x"),
            DataType::new("integer").unwrap(),
            None,
        )],
        Definition::new("SELECT 1").unwrap(),
        vec![],
        None,
        false,
        false,
        None,
    )
}

/// Two tables, so its own `Tables` group carries a count > 1 — proving the
/// group label's own `" (N)"` suffix, not just its bare key.
fn hr_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_hr"),
        name("hr"),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![table("employees"), table("departments")],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

/// A different entity kind (`views`, not `tables`) than [`hr_schema`] — so
/// this test also proves more than one group key/entity kind resolves
/// correctly, not just the same one twice.
fn sales_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_sales"),
        name("sales"),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![view("v1")],
        vec![],
        vec![],
        vec![],
    )
}

const WRAPPER_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property WorkspaceModel workspaceModel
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

    SchemaWorkspace {
        id: workspace
        anchors.fill: parent
        workspaceModel: root.workspaceModel
        translationBridge: root.translationBridge
    }

    function recordSnapshot(prefix) {
        root.probe.record(prefix + "-tab-count", workspace.schemaTabBar.count.toString());
        for (let i = 0; i < workspace.schemaTabBar.count; i++) {
            root.probe.record(prefix + "-tab-" + i, workspace.schemaTabBar.itemAt(i).text);
        }
        root.probe.record(prefix + "-tab-placeholder", workspace.tabPlaceholderLabel.text);
        root.probe.record(prefix + "-tree-count", workspace.entityTreeView.count.toString());
        for (let i = 0; i < workspace.entityTreeView.count; i++) {
            const item = workspace.entityTreeView.itemAtIndex(i);
            root.probe.record(prefix + "-tree-" + i, item ? item.text : "MISSING");
        }
    }

    // A real, non-zero-delay `Timer` rather than `Qt.callLater`: `ListView`'s
    // own `count` property updates immediately off the model (proven live —
    // an earlier revision using only `Qt.callLater` already read a correct
    // `count`), but delegate *instantiation* (what `itemAtIndex` needs) runs
    // on a later scene-graph polish pass this test must give a real event
    // loop window to complete — the same "give it a real window to settle"
    // rationale `crates/ui/tests/import_wizard_qml.rs`'s own `quitDelayTimer`
    // already establishes for an unrelated reason.
    Timer {
        id: initialSnapshotTimer
        interval: 50
        running: false
        repeat: false
        onTriggered: {
            root.recordSnapshot("initial");
            root.workspaceModel.toggleSchema(0);
            afterCollapseSnapshotTimer.running = true;
        }
    }

    Timer {
        id: afterCollapseSnapshotTimer
        interval: 50
        running: false
        repeat: false
        onTriggered: {
            root.recordSnapshot("after-collapse");
            Qt.quit();
        }
    }

    Component.onCompleted: initialSnapshotTimer.running = true
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

/// The `workspace-schema-tab-placeholder` catalog message resolved for
/// `schema_name`, computed through the same `TranslationBridge` the wrapper
/// QML uses — rather than a hard-coded literal in this file — so the
/// assertion stays correct regardless of Fluent's own interpolation
/// formatting (e.g. the bidi-isolation marks it wraps `{ $schemaName }`
/// with) while still proving `SchemaWorkspace.qml`'s own
/// `schemaNames[schemaTabBar.currentIndex]` expression picked the right
/// name.
fn expected_tab_placeholder(
    bridge: &mut cxx::UniquePtr<TranslationBridge>,
    schema_name: &str,
) -> String {
    let mut args = QMap::<QMapPair_QString_QVariant>::default();
    args.insert(
        QString::from("schemaName"),
        QVariant::from(&QString::from(schema_name)),
    );
    bridge
        .pin_mut()
        .tr_with_args(&QString::from("workspace-schema-tab-placeholder"), &args)
        .to_string()
}

#[test]
fn the_real_schema_workspace_renders_tabs_and_a_collapsible_entity_tree() {
    // SAFETY: this is the only `#[test]` in this file, so exactly one
    // process runs it under `cargo-nextest` (TESTING.md's primary runner)
    // regardless — mirrors every sibling QML test file's own identical
    // `QT_QPA_PLATFORM` note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut workspace_model = WorkspaceModel::new();
    workspace_model
        .pin_mut()
        .set_model(vec![hr_schema(), sales_schema()]);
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
        QString::from("workspaceModel"),
        qobject_to_qvariant(workspace_model.pin_mut().upcast_pin()),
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

    let loaded = Arc::new(Mutex::new(false));
    let loaded_flag = Arc::clone(&loaded);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine.as_mut().load_data(
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///schema_workspace_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "both snapshots must be recorded well within the 5 s backstop"
    );

    // --- Initial render: both schemas expanded ----------------------------
    assert_eq!(recorded(&mut probe, "initial-tab-count"), "2");
    assert_eq!(recorded(&mut probe, "initial-tab-0"), "hr");
    assert_eq!(recorded(&mut probe, "initial-tab-1"), "sales");
    // `schemaTabBar.currentIndex` defaults to `0` ("hr") — proves the
    // placeholder's own `schemaNames[schemaTabBar.currentIndex]` marshaling
    // resolved the right name, not an off-by-one or an empty/undefined
    // value.
    assert_eq!(
        recorded(&mut probe, "initial-tab-placeholder"),
        expected_tab_placeholder(&mut translation_bridge, "hr")
    );

    assert_eq!(recorded(&mut probe, "initial-tree-count"), "7");
    assert_eq!(recorded(&mut probe, "initial-tree-0"), "▾ hr");
    assert_eq!(recorded(&mut probe, "initial-tree-1"), "Tables (2)");
    assert_eq!(recorded(&mut probe, "initial-tree-2"), "employees");
    assert_eq!(recorded(&mut probe, "initial-tree-3"), "departments");
    assert_eq!(recorded(&mut probe, "initial-tree-4"), "▾ sales");
    assert_eq!(recorded(&mut probe, "initial-tree-5"), "Views (1)");
    assert_eq!(recorded(&mut probe, "initial-tree-6"), "v1");

    // --- After collapsing schema index 0 (hr) ------------------------------
    // hr contributes only its own (now collapsed) schema row; sales is
    // fully unaffected — proving `toggleSchema` reaches the real, rendered
    // `ListView` live, and that one schema's own collapse never touches a
    // sibling's rows (`crate::workspace_model_state`'s own unit test of
    // the identical property, proven here end to end through real QML).
    assert_eq!(recorded(&mut probe, "after-collapse-tree-count"), "4");
    assert_eq!(recorded(&mut probe, "after-collapse-tree-0"), "▸ hr");
    assert_eq!(recorded(&mut probe, "after-collapse-tree-1"), "▾ sales");
    assert_eq!(recorded(&mut probe, "after-collapse-tree-2"), "Views (1)");
    assert_eq!(recorded(&mut probe, "after-collapse-tree-3"), "v1");
    // Collapsing a schema in the entity tree never touches the tab bar's
    // own `currentIndex` — the placeholder must still name "hr".
    assert_eq!(
        recorded(&mut probe, "after-collapse-tab-placeholder"),
        expected_tab_placeholder(&mut translation_bridge, "hr")
    );
}
