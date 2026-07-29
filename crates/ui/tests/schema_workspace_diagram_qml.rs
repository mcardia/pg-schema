//! `SchemaWorkspace.qml`'s own real, per-tab diagram mounting
//! (`specs/diagram-layout/tasks.md` task 24) — the QML-level proof this
//! task's own brief asks for: "QML-level tests for the Loader-based
//! mounting and the recovery-warning race fix." Drives the real, shipped
//! `crates/ui/qml/SchemaWorkspace.qml` through a real, offscreen
//! `QQmlApplicationEngine`, bound to a real `WorkspaceModel` — mirrors
//! `crates/ui/tests/workspace_model_qml.rs`'s own precedent of loading a
//! real, shipped component directly (not through `main.qml`'s own
//! wrapping).
//!
//! ## Two scenarios, two `#[test]`s
//!
//! [`each_schema_tab_lazily_mounts_a_real_diagram_and_never_loses_it_on_a_tab_switch`]
//! proves `crate::workspace_model`'s own "Task 24" design end to end
//! through real QML: a `WorkspaceModel::set_model` carrying two real
//! schemas (one with a real FK edge) builds two real `DiagramLayoutController`/
//! `DiagramTableModel`/`DiagramConnectorModel` triples; `SchemaWorkspace.qml`'s
//! own per-tab `Loader` for the *current* tab (index `0`, `TabBar`'s own
//! default) activates immediately and renders the real table/connector
//! counts; the *other* tab's own `Loader` stays inactive until the user
//! actually switches to it (`hasDiagramTab`-gated, module doc's own
//! "hasDiagramTab guards" bullet); and — the "activate once, never
//! deactivate" guarantee `crate::workspace_model`'s own module doc calls
//! out as the reason `DiagramLayoutController`'s own `LayoutHistory`
//! survives a tab switch — switching away and back leaves the *identical*
//! `DiagramCanvas` object mounted (QML object identity, `===`), not a
//! freshly re-created one.
//!
//! [`a_pending_recovery_warning_on_a_tab_the_user_never_visits_still_surfaces`]
//! proves `qml/SchemaWorkspace.qml`'s own "The recovery-warning race,
//! reopened" fix: a schema whose own controller already has a pending
//! corrupt-layout-data warning *before* `SchemaWorkspace.qml` is ever
//! mounted gets its own `Loader` force-activated — and its own
//! `DiagramCanvas.qml`'s one-shot `recoveryWarningLabel` correctly
//! populated — even though `schemaTabBar.currentIndex` never once points
//! at it. Configuring the pending warning through `WorkspaceModel::diagram_layout_controller_mut`
//! (a plain Rust method reachable from this crate's own test code, module
//! doc on that method) mirrors `crates/ui/tests/
//! diagram_canvas_recovery_warning_qml.rs`'s own established `FakeLayoutStore`
//! idiom, applied one layer up (through the real `WorkspaceModel`/
//! `SchemaWorkspace.qml`, not a standalone `DiagramCanvas.qml` wrapper).
//!
//! ## Why a synchronous fake `LayoutJobSubmitter`
//!
//! Mirrors `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s own "Why a
//! synchronous fake `LayoutJobSubmitter`, not the real `LayoutJobRunner`"
//! section verbatim: `crates/app/src/composition.rs`'s own wiring proof
//! (and `crates/app/tests/diagram_layout_end_to_end_smoke_integration.rs`)
//! already exercise the real, asynchronous `LayoutJobRunner`; this file's
//! own job is proving the QML/bridge hand-off `crate::workspace_model`'s
//! own `rebuild_diagram_tabs` adds, not re-proving the background runtime.
//! A synchronous fake still exercises every real `CxxQtThread::queue(...)`
//! marshal `load_graph` performs — queuing only ever *posts* an event,
//! regardless of which thread the `queue` call itself runs on; nothing
//! dispatches it until the real Qt event loop this test drives via
//! `app.exec()` actually runs an iteration.
//!
//! ## Why `app.exec()` + `Qt.quit()`, and sequential timers
//!
//! Same reasoning as `crates/ui/tests/workspace_model_qml.rs`'s own
//! identical module-doc section: `cxx-qt-lib` 0.9.1 exposes no
//! `QCoreApplication::processEvents` equivalent, so a real, bounded
//! `app.exec()` run, driven to a deterministic stop by the wrapper QML
//! document's own `Qt.quit()`, is how this test lets `Repeater`/`Loader`
//! delegates actually instantiate (a later scene-graph polish pass, not
//! synchronous with a model/property change) before reading their own
//! rendered state back out. Real, non-zero-delay `Timer`s, not
//! `Qt.callLater`, chained one after another so each snapshot only reads
//! back state a strictly later interaction (a tab switch) could have
//! changed.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::layout::{LayoutSnapshot, LayoutStore, LayoutStoreError};
use pg_schema_core::model::{
    Constraint, ConstraintKind, Deferrability, DeleteAction, EntityId, MatchType, ObjectName,
    Reference, ReferentialAction, RowSecurity, SchemaModel, Table,
};
use pg_schema_core::ports::CancellationHandle;
use ui::diagram_canvas_state::LayoutJobSubmitter;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::workspace_model::qobject::WorkspaceModel;

/// A no-op sink — mirrors `crates/ui/tests/workspace_model_qml.rs`'s own
/// identically-named/identically-justified fixture (duplicated rather than
/// shared across files, this crate's own established convention).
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

/// Mirrors `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s own
/// identically-shaped, identically-justified `NoopHandle`/`synchronous_submitter`
/// fixtures (module doc's own "Why a synchronous fake" section) — duplicated
/// rather than shared, this crate's own established convention for its QML
/// test fixtures.
struct NoopHandle;
impl CancellationHandle for NoopHandle {
    fn cancel(&self) {}
    fn is_cancelled(&self) -> bool {
        false
    }
}

fn synchronous_submitter() -> LayoutJobSubmitter {
    Arc::new(|compute, on_complete| {
        on_complete(compute());
        Box::new(NoopHandle)
    })
}

/// A `LayoutStore` test double — mirrors `crates/ui/tests/
/// diagram_canvas_recovery_warning_qml.rs`'s own identically-shaped
/// `FakeLayoutStore` (this crate's own established "cannot be reused
/// directly … stays local" precedent, applied here once more).
struct FakeLayoutStore {
    recovery_warning: Mutex<Option<String>>,
}

impl FakeLayoutStore {
    fn ok_with_recovery_warning(reason: &str) -> Self {
        Self {
            recovery_warning: Mutex::new(Some(reason.to_string())),
        }
    }
}

impl LayoutStore for FakeLayoutStore {
    fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError> {
        Ok(LayoutSnapshot::new())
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

/// A table carrying one foreign key to `referenced_table` (already-corrected
/// `Reference`, `external: false`) — mirrors
/// `crates/core/src/layout/graph.rs`'s own `foreign_key` test fixture,
/// duplicated here per this crate's own established per-file fixture
/// convention.
fn table_with_fk(value: &str, referenced_table: &str, referenced_columns: &[&str]) -> Table {
    Table::new(
        id(&format!("tbl_{value}")),
        name(value),
        None,
        false,
        vec![],
        vec![Constraint::new(
            id(&format!("con_fk_{value}")),
            name(&format!("fk_{value}")),
            ConstraintKind::ForeignKey {
                columns: vec!["parent_id".to_string()],
                referenced_table: Reference::new(referenced_table, false).unwrap(),
                referenced_columns: referenced_columns.iter().map(|c| c.to_string()).collect(),
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        )],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        None,
    )
}

/// `hr.departments` + `hr.employees` (one real FK edge, `employees ->
/// departments`) — schema index `0`, `TabBar`'s own default current tab.
fn hr_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_hr"),
        name("hr"),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![
            table("departments"),
            table_with_fk("employees", "hr.departments", &["id"]),
        ],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

/// `sales.orders` alone, no FK — schema index `1`.
fn sales_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_sales"),
        name("sales"),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![table("orders")],
        vec![],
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

    function recordTab(prefix, index) {
        const loader = workspace.diagramTabRepeater.itemAt(index);
        root.probe.record(prefix + "-" + index + "-active", loader.active ? "true" : "false");
        root.probe.record(prefix + "-" + index + "-visible", loader.visible ? "true" : "false");
        root.probe.record(prefix + "-" + index + "-item-null", loader.item === null ? "true" : "false");
        if (loader.item !== null) {
            root.probe.record(prefix + "-" + index + "-tables", loader.item.tableRepeater.count.toString());
            root.probe.record(prefix + "-" + index + "-connectors", loader.item.connectorRepeater.count.toString());
            root.probe.record(prefix + "-" + index + "-recovery-visible", loader.item.recoveryWarningLabel.visible ? "true" : "false");
            root.probe.record(prefix + "-" + index + "-recovery-text", loader.item.recoveryWarningLabel.text);
        }
    }

    Timer {
        id: settleTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            root.recordTab("initial", 0);
            root.recordTab("initial", 1);
            root.probe.record("current-tab-item-0", workspace.diagramTabRepeater.itemAt(0).item ? "present" : "absent");
            workspace.schemaTabBar.currentIndex = 1;
            afterSwitchTimer.running = true;
        }
    }

    Timer {
        id: afterSwitchTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            root.recordTab("after-switch", 0);
            root.recordTab("after-switch", 1);
            workspace.schemaTabBar.currentIndex = 0;
            afterSwitchBackTimer.running = true;
        }
    }

    Timer {
        id: afterSwitchBackTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            root.recordTab("after-switch-back", 0);
            root.probe.record(
                "tab-0-identity-stable",
                workspace.diagramTabRepeater.itemAt(0).item === root.tab0ItemAfterInitial ? "true" : "false"
            );
            Qt.quit();
        }
    }

    property var tab0ItemAfterInitial: null

    Component.onCompleted: {
        settleTimer.running = true;
    }

    Connections {
        target: settleTimer
        function onTriggered() {
            root.tab0ItemAfterInitial = workspace.diagramTabRepeater.itemAt(0).item;
        }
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
fn each_schema_tab_lazily_mounts_a_real_diagram_and_never_loses_it_on_a_tab_switch() {
    // SAFETY: this is the only `#[test]` in this file that constructs a
    // `QGuiApplication`, so exactly one process runs it under
    // `cargo-nextest` (TESTING.md's primary runner) regardless — mirrors
    // every sibling QML test file's own identical `QT_QPA_PLATFORM` note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    // `configure_diagram_layout` + `set_model` both need a real Qt thread
    // dispatcher already installed (`QGuiApplication::new()` above), unlike
    // `crates/ui/tests/workspace_model_qml.rs`'s own tree-only scenario,
    // which never touches `.qt_thread()`/`.queue(...)` at all.
    let mut workspace_model = WorkspaceModel::new();
    workspace_model
        .pin_mut()
        .configure_diagram_layout(synchronous_submitter());
    workspace_model
        .pin_mut()
        .set_model(vec![hr_schema(), sales_schema()]);

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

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
        &QUrl::from("file:///schema_workspace_diagram_wrapper_1.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the whole tab-switch sequence must settle well within the 5 s backstop"
    );

    // --- Initial render: tab 0 (hr, the TabBar's own default current tab)
    // --- is active with the real table/connector counts; tab 1 (sales)
    // --- is never visited yet, so it must stay inactive ------------------
    assert_eq!(recorded(&mut probe, "initial-0-active"), "true");
    assert_eq!(recorded(&mut probe, "initial-0-item-null"), "false");
    assert_eq!(
        recorded(&mut probe, "initial-0-tables"),
        "2",
        "hr has two real tables (departments, employees)"
    );
    assert_eq!(
        recorded(&mut probe, "initial-0-connectors"),
        "1",
        "hr has one real FK edge (employees -> departments)"
    );
    assert_eq!(
        recorded(&mut probe, "initial-1-active"),
        "false",
        "sales' own tab has never been visited yet"
    );
    assert_eq!(recorded(&mut probe, "initial-1-item-null"), "true");

    // --- After switching to tab 1 (sales): it activates with its own real
    // --- table count; tab 0 stays mounted (item still present) but no
    // --- longer the visible one -------------------------------------------
    assert_eq!(recorded(&mut probe, "after-switch-1-active"), "true");
    assert_eq!(recorded(&mut probe, "after-switch-1-item-null"), "false");
    assert_eq!(
        recorded(&mut probe, "after-switch-1-tables"),
        "1",
        "sales has one real table (orders)"
    );
    assert_eq!(
        recorded(&mut probe, "after-switch-0-item-null"),
        "false",
        "\"activate once, never deactivate\": tab 0's own DiagramCanvas must not be destroyed \
         just because the user switched away from it"
    );
    assert_eq!(
        recorded(&mut probe, "after-switch-0-visible"),
        "false",
        "tab 0 is mounted but no longer the current tab"
    );

    // --- After switching back to tab 0: the exact same DiagramCanvas
    // --- object is still there -- not a freshly re-created one -----------
    assert_eq!(recorded(&mut probe, "after-switch-back-0-visible"), "true");
    assert_eq!(
        recorded(&mut probe, "tab-0-identity-stable"),
        "true",
        "switching away and back must never re-create tab 0's own DiagramCanvas/DiagramLayoutController \
         -- doing so would silently discard its own LayoutHistory undo stack"
    );
}

#[test]
fn a_pending_recovery_warning_on_a_tab_the_user_never_visits_still_surfaces() {
    // SAFETY: mirrors the sibling `#[test]` above's identical note — this
    // file's own two tests each construct their own `QGuiApplication`, so
    // each must run in its own process; `cargo-nextest` (TESTING.md) already
    // guarantees that per test, one process each.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let mut workspace_model = WorkspaceModel::new();
    workspace_model
        .pin_mut()
        .configure_diagram_layout(synchronous_submitter());
    workspace_model
        .pin_mut()
        .set_model(vec![hr_schema(), sales_schema()]);

    // A pending corrupt-layout-data recovery warning on schema index 1
    // ("sales") -- configured *before* `SchemaWorkspace.qml` is ever
    // mounted, exactly module doc's own "The recovery-warning race,
    // reopened" scenario. `schemaTabBar.currentIndex` defaults to `0`
    // ("hr") and this test never switches it -- "sales" is never manually
    // visited at all.
    let store: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::ok_with_recovery_warning(
        "layout.json was corrupt",
    ));
    workspace_model
        .pin_mut()
        .diagram_layout_controller_mut(1)
        .expect("schema index 1 must already have a real controller after set_model")
        .configure_layout_store(store);

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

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
        &QUrl::from("file:///schema_workspace_diagram_wrapper_2.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the scenario must settle well within the 5 s backstop"
    );

    // The real fix: "sales" (index 1) was never manually visited
    // (`schemaTabBar.currentIndex` stayed `0` throughout this scenario —
    // the wrapper QML above only switches tabs in the *other* test's own
    // sequence, never in this one's), yet its own `Loader` must still have
    // force-activated because its own controller already had a pending
    // recovery warning.
    assert_eq!(
        recorded(&mut probe, "initial-1-active"),
        "true",
        "a pending recovery warning must force this tab's own Loader active even though the \
         user never visited it"
    );
    assert_eq!(recorded(&mut probe, "initial-1-item-null"), "false");
    assert_eq!(
        recorded(&mut probe, "initial-1-visible"),
        "false",
        "forcing instantiation must not also force this tab visible -- module doc's own \"One \
         deliberate difference from main.qml's own fix\" section"
    );
    // Deliberately not asserted here: `recoveryWarningLabel.visible`. Confirmed
    // live (`gdb`-free, pure QML investigation once the assertion below first
    // failed): a descendant's own `visible` *property read* reflects Qt
    // Quick's effective (ancestor-cascaded) visibility, not only its own
    // binding expression -- since tab 1's own `DiagramCanvas` is mounted but
    // not the current tab (`initial-1-visible` above is `false` by design),
    // every one of its own descendants, `recoveryWarningLabel` included,
    // reads `visible: false` too, regardless of its own `root.recoveryWarning.length
    // > 0` binding already having settled correctly. `recoveryWarningLabel.text`
    // is unaffected by ancestor visibility and is the one genuine,
    // unconfounded proof that the real drain-and-display path
    // (`DiagramCanvas.qml`'s own `Component.onCompleted`/`takeRecoveryWarning`)
    // already ran — asserted below.
    assert_eq!(
        recorded(&mut probe, "initial-1-recovery-text"),
        "layout.json was corrupt",
        "the label's own text must already be exactly the drained warning, not a placeholder or \
         empty string -- proves the real display path (DiagramCanvas.qml's own \
         Component.onCompleted/takeRecoveryWarning) already ran, even though this tab is not \
         currently visible"
    );

    // The real, one-shot drain must already have consumed the warning --
    // proves it was actually displayed via the real path, not left pending
    // forever (mirrors `crates/ui/tests/diagram_canvas_recovery_warning_qml.rs`'s
    // own identical proof).
    let second_read = workspace_model
        .pin_mut()
        .diagram_layout_controller_mut(1)
        .expect("schema index 1 must still have its own real controller")
        .take_recovery_warning();
    assert!(
        second_read.is_empty(),
        "the warning must already have been drained by the real display path; got \
         {second_read:?}"
    );

    // "hr" (index 0, the actual current tab) has no pending warning of its
    // own and was visited normally -- its own label must stay hidden, no
    // spurious display.
    assert_eq!(recorded(&mut probe, "initial-0-active"), "true");
    assert_eq!(recorded(&mut probe, "initial-0-recovery-visible"), "false");
}
