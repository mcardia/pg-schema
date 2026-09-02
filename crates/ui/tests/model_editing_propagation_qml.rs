//! Model-editing QML smoke (`specs/model-editing/tasks.md` task 24,
//! plan.md's `ui` QML-smoke row): drives the real, shipped
//! `crates/ui/qml/SchemaWorkspace.qml` (and through it `EntityEditorHost.qml`
//! / `DiagramCanvas.qml`) against a real `EditSessionBridge` whose
//! confirm path queues `WorkspaceModel::apply_model` — the production
//! hand-off task 23 wired. Proves:
//!
//! - Criterion 7: create a schema → a new diagram tab and a new
//!   collapsible entity-tree section.
//! - Criterion 8: a table created from the diagram is placed under the
//!   active layout mode; *preserve* (the default) keeps user-owned
//!   positions of existing tables.
//! - Criterion 9: confirming those edits never contacts a database —
//!   counting fakes on `DbGateway` / `Introspector` / `SecretStore` stay
//!   at zero, no live session is open, and neither `ConnectionManagerBridge`
//!   nor `ImportWizardBridge` emit a result signal.
//!
//! Tree/tab/diagram *entry* (open editor / cancel / delete impact) is
//! `crates/ui/tests/model_editing_entry_points_qml.rs` (task 22) — this
//! file does not re-prove those surfaces. FR-003 placement mechanics
//! themselves are unit-tested on `snapshot_after_model_edit`; this file
//! is the QML-level proof that confirm actually reaches
//! `apply_model` / `apply_incremental_placement` on the live canvas.
//!
//! ## Why `app.exec()` + `Qt.quit()`, not a manual event-pump
//!
//! Same reasoning as `crates/ui/tests/workspace_model_qml.rs`: `cxx-qt-lib`
//! 0.9.1 exposes no `QCoreApplication::processEvents` equivalent. Confirm
//! queues `apply_model` onto the workspace `CxxQtThread`; incremental
//! placement then queues table-model `set_rows`. A real `Timer` chain
//! gives each of those posted events a loop iteration before the next
//! snapshot. One `#[test]` constructs one `QGuiApplication` (plain
//! `cargo test` cannot construct a second offscreen app in the same
//! process — `crates/ui/tests/import_wizard_qml.rs`'s own module doc).
//!
//! ## Why a synchronous fake `LayoutJobSubmitter`
//!
//! Mirrors `crates/ui/tests/schema_workspace_diagram_qml.rs`: this file
//! proves the QML/bridge hand-off, not the background `LayoutJobRunner`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::connection::DefinitionsCollection;
use pg_schema_core::editing::EditOperationService;
use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
use pg_schema_core::ports::{
    CancellationHandle, DbGateway, DbSession, Secret, SecretStore, SecretStoreError,
    SessionOutcomeCallback, TestOutcomeCallback,
};
use pg_schema_core::reverse_engineering::{
    ExtractionCallbacks, Introspector, SchemaDiscoveryCallback,
};
use ui::connection_manager::qobject::ConnectionManagerBridge;
use ui::diagram_canvas_state::LayoutJobSubmitter;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::import_wizard::qobject::ImportWizardBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::workspace_model::qobject::WorkspaceModel;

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

fn hr_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_hr"),
        name("hr"),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![table("employees")],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

/// Counts every `DbGateway` operation the connection manager could reach
/// during an edit — criterion 9's no-DB assertion.
#[derive(Default)]
struct CountingDbGateway {
    test_calls: AtomicU32,
    open_calls: AtomicU32,
    disconnect_calls: AtomicU32,
}

impl CountingDbGateway {
    fn total(&self) -> u32 {
        self.test_calls.load(Ordering::SeqCst)
            + self.open_calls.load(Ordering::SeqCst)
            + self.disconnect_calls.load(Ordering::SeqCst)
    }
}

impl DbGateway for CountingDbGateway {
    fn test_connection(
        &self,
        _definition: &pg_schema_core::connection::ConnectionDefinition,
        _credential: Option<Secret>,
        _on_complete: TestOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        self.test_calls.fetch_add(1, Ordering::SeqCst);
        Box::new(NoopHandle)
    }

    fn open_session(
        &self,
        _definition: &pg_schema_core::connection::ConnectionDefinition,
        _credential: Option<Secret>,
        _on_complete: SessionOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        self.open_calls.fetch_add(1, Ordering::SeqCst);
        Box::new(NoopHandle)
    }

    fn disconnect(&self, _session: Box<dyn DbSession>) {
        self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
    }
}

/// Counts every `Introspector` call the import wizard could reach.
#[derive(Default)]
struct CountingIntrospector {
    discover_calls: AtomicU32,
    extract_calls: AtomicU32,
}

impl CountingIntrospector {
    fn total(&self) -> u32 {
        self.discover_calls.load(Ordering::SeqCst) + self.extract_calls.load(Ordering::SeqCst)
    }
}

impl Introspector for CountingIntrospector {
    fn discover_schemas(
        &self,
        _session: &dyn DbSession,
        _on_complete: SchemaDiscoveryCallback,
    ) -> Box<dyn CancellationHandle> {
        self.discover_calls.fetch_add(1, Ordering::SeqCst);
        Box::new(NoopHandle)
    }

    fn extract(
        &self,
        _session: &dyn DbSession,
        _schemas: &[ObjectName],
        _callbacks: ExtractionCallbacks,
    ) -> Box<dyn CancellationHandle> {
        self.extract_calls.fetch_add(1, Ordering::SeqCst);
        Box::new(NoopHandle)
    }
}

/// Counts secret-store hits a `connectSession` without a typed password
/// would make before ever reaching `DbGateway`.
#[derive(Default)]
struct CountingSecretStore {
    retrieve_calls: AtomicU32,
    store_calls: AtomicU32,
    delete_calls: AtomicU32,
}

impl CountingSecretStore {
    fn total(&self) -> u32 {
        self.retrieve_calls.load(Ordering::SeqCst)
            + self.store_calls.load(Ordering::SeqCst)
            + self.delete_calls.load(Ordering::SeqCst)
    }
}

impl SecretStore for CountingSecretStore {
    fn is_available(&self) -> bool {
        false
    }

    fn store(
        &self,
        _id: pg_schema_core::connection::DefinitionId,
        _password: Secret,
    ) -> Result<(), SecretStoreError> {
        self.store_calls.fetch_add(1, Ordering::SeqCst);
        Err(SecretStoreError::Unavailable)
    }

    fn retrieve(
        &self,
        _id: pg_schema_core::connection::DefinitionId,
    ) -> Result<Option<Secret>, SecretStoreError> {
        self.retrieve_calls.fetch_add(1, Ordering::SeqCst);
        Err(SecretStoreError::Unavailable)
    }

    fn delete(
        &self,
        _id: pg_schema_core::connection::DefinitionId,
    ) -> Result<(), SecretStoreError> {
        self.delete_calls.fetch_add(1, Ordering::SeqCst);
        Err(SecretStoreError::Unavailable)
    }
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
    required property EditSessionBridge editSession
    required property ConnectionManagerBridge connectionManager
    required property ImportWizardBridge importWizard
    required property QmlSmokeProbe probe

    property int dbSignalCount: 0

    function noteDbSignal(name) {
        root.dbSignalCount += 1;
        root.probe.record("db-signal", name);
    }

    Connections {
        target: root.connectionManager
        function onTestSucceeded(id, serverVersion) { root.noteDbSignal("testSucceeded"); }
        function onTestFailed(id, messageKey, detail) { root.noteDbSignal("testFailed"); }
        function onSessionConnected(id) { root.noteDbSignal("sessionConnected"); }
        function onSessionConnectFailed(id, messageKey, detail) { root.noteDbSignal("sessionConnectFailed"); }
        function onSessionAlreadyConnected(id) { root.noteDbSignal("sessionAlreadyConnected"); }
        function onSessionDisconnected(id, unsolicited) { root.noteDbSignal("sessionDisconnected"); }
        function onConnectPasswordRequired(id) { root.noteDbSignal("connectPasswordRequired"); }
    }

    Connections {
        target: root.importWizard
        function onSchemasDiscovered(schemas) { root.noteDbSignal("schemasDiscovered"); }
        function onSchemasBlocked() { root.noteDbSignal("schemasBlocked"); }
        function onSchemaDiscoveryFailed(messageKey, detail) { root.noteDbSignal("schemaDiscoveryFailed"); }
        function onImportPhaseStarted(phaseKey) { root.noteDbSignal("importPhaseStarted"); }
        function onImportPhaseCompleted(phaseKey, objectCount) { root.noteDbSignal("importPhaseCompleted"); }
        function onImportSucceeded(schemaCount, noticeCount, warningCount) { root.noteDbSignal("importSucceeded"); }
        function onImportFailed(messageKey, detail) { root.noteDbSignal("importFailed"); }
    }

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
        editSession: root.editSession
    }

    function canvasAt(index) {
        const loader = workspace.diagramTabRepeater.itemAt(index);
        return loader && loader.item ? loader.item : null;
    }

    function recordTree(prefix) {
        root.probe.record(prefix + "-tab-count", workspace.schemaTabBar.count.toString());
        for (let i = 0; i < workspace.schemaTabBar.count; i++) {
            const item = workspace.schemaTabBar.itemAt(i);
            root.probe.record(prefix + "-tab-" + i, item ? item.text : "MISSING");
        }
        root.probe.record(prefix + "-tree-count", workspace.entityTreeView.count.toString());
        for (let i = 0; i < workspace.entityTreeView.count; i++) {
            const item = workspace.entityTreeView.itemAtIndex(i);
            root.probe.record(prefix + "-tree-" + i, item ? item.text : "MISSING");
        }
    }

    function recordTables(prefix) {
        const canvas = root.canvasAt(0);
        root.probe.record(prefix + "-canvas", canvas ? "present" : "absent");
        if (!canvas)
            return;
        root.probe.record(prefix + "-table-count", canvas.tableRepeater.count.toString());
        root.probe.record(prefix + "-automatic", canvas.layoutController.isAutomaticLayoutMode ? "true" : "false");
        for (let i = 0; i < canvas.tableRepeater.count; i++) {
            const item = canvas.tableRepeater.itemAt(i);
            if (!item)
                continue;
            const label = item.model.label;
            root.probe.record(prefix + "-" + label + "-x", item.model.x.toString());
            root.probe.record(prefix + "-" + label + "-y", item.model.y.toString());
        }
    }

    function recordNoDb(prefix) {
        root.probe.record(prefix + "-db-signals", root.dbSignalCount.toString());
        root.probe.record(prefix + "-connected-count", root.connectionManager.connectedDefinitionCount().toString());
        root.probe.record(prefix + "-connected-id-1", root.connectionManager.isConnected(1) ? "true" : "false");
    }

    Timer {
        id: afterLoadTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("host-ready", workspace.editorHost ? "true" : "false");
            root.recordTree("initial");
            root.recordTables("initial");

            const canvas = root.canvasAt(0);
            root.probe.record("hr-canvas", canvas ? "present" : "absent");
            if (canvas)
                canvas.layoutController.commitTableDrag("tbl_employees", 4321, 1234);
            afterDragTimer.running = true;
        }
    }

    Timer {
        id: afterDragTimer
        interval: 80
        running: false
        repeat: false
        onTriggered: {
            root.recordTables("owned");

            const canvas = root.canvasAt(0);
            if (canvas)
                canvas.createTableRequested();
            const host = workspace.editorHost;
            root.probe.record("table-editor-visible", host && host.tableEditor.visible ? "true" : "false");
            root.probe.record("table-create-name", root.editSession.name);

            const confirmed = root.editSession.confirm();
            root.probe.record("table-confirm-ok", confirmed ? "true" : "false");
            afterTableTimer.running = true;
        }
    }

    Timer {
        id: afterTableTimer
        interval: 150
        running: false
        repeat: false
        onTriggered: {
            root.recordTables("after-table");
            root.recordTree("after-table");

            workspace.openCreate("schema", "", "");
            const host = workspace.editorHost;
            root.probe.record("schema-editor-visible", host && host.schemaEditor.visible ? "true" : "false");
            root.probe.record("schema-create-name", root.editSession.name);

            const confirmed = root.editSession.confirm();
            root.probe.record("schema-confirm-ok", confirmed ? "true" : "false");
            afterSchemaTimer.running = true;
        }
    }

    Timer {
        id: afterSchemaTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            root.recordTree("after-schema");
            root.recordNoDb("final");
            Qt.quit();
        }
    }

    Component.onCompleted: afterLoadTimer.running = true
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn creating_a_schema_and_a_diagram_table_propagates_without_touching_the_database() {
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

    let schema = hr_schema();
    let mut workspace_model = WorkspaceModel::new();
    workspace_model
        .pin_mut()
        .configure_diagram_layout(synchronous_submitter());

    let mut edit_session = EditSessionBridge::new();
    {
        let session_thread = edit_session.pin_mut().qt_thread();
        workspace_model
            .pin_mut()
            .configure_edit_session_binder(Arc::new(move |schemas, extensions| {
                let _ = session_thread.queue(move |mut session| {
                    session
                        .as_mut()
                        .bind_service(EditOperationService::new(schemas, extensions));
                });
            }));
    }
    edit_session
        .pin_mut()
        .configure_workspace(workspace_model.pin_mut().qt_thread());

    let gateway = Arc::new(CountingDbGateway::default());
    let introspector = Arc::new(CountingIntrospector::default());
    let secrets = Arc::new(CountingSecretStore::default());
    let definitions = Arc::new(Mutex::new(DefinitionsCollection::new()));

    let mut connection_manager = ConnectionManagerBridge::new();
    connection_manager.pin_mut().configure(
        Arc::clone(&gateway) as Arc<dyn DbGateway>,
        Arc::clone(&definitions),
        Arc::clone(&secrets) as Arc<dyn SecretStore>,
    );

    let mut import_wizard = ImportWizardBridge::new();
    import_wizard.pin_mut().configure(
        Arc::clone(&introspector) as Arc<dyn Introspector>,
        connection_manager.session_registry(),
        workspace_model.pin_mut().qt_thread(),
    );

    workspace_model.pin_mut().set_model(vec![schema.clone()]);
    edit_session
        .pin_mut()
        .bind_service(EditOperationService::new(vec![schema], Vec::new()));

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
        QString::from("editSession"),
        qobject_to_qvariant(edit_session.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectionManager"),
        qobject_to_qvariant(connection_manager.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("importWizard"),
        qobject_to_qvariant(import_wizard.pin_mut().upcast_pin()),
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
        &QUrl::from("file:///model_editing_propagation_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the create-table / create-schema sequence must finish well within the 5 s backstop"
    );

    assert_eq!(recorded(&mut probe, "host-ready"), "true");
    assert_eq!(recorded(&mut probe, "hr-canvas"), "present");
    assert_eq!(recorded(&mut probe, "initial-tab-count"), "1");
    assert_eq!(recorded(&mut probe, "initial-tab-0"), "hr");
    assert_eq!(recorded(&mut probe, "initial-tree-0"), "▾ hr");
    assert_eq!(recorded(&mut probe, "initial-automatic"), "false");
    assert_eq!(recorded(&mut probe, "initial-table-count"), "1");

    assert_eq!(recorded(&mut probe, "owned-hr.employees-x"), "4321");
    assert_eq!(recorded(&mut probe, "owned-hr.employees-y"), "1234");

    assert_eq!(recorded(&mut probe, "table-editor-visible"), "true");
    assert_eq!(recorded(&mut probe, "table-create-name"), "table");
    assert_eq!(recorded(&mut probe, "table-confirm-ok"), "true");
    assert_eq!(recorded(&mut probe, "after-table-table-count"), "2");
    assert_eq!(recorded(&mut probe, "after-table-hr.employees-x"), "4321");
    assert_eq!(recorded(&mut probe, "after-table-hr.employees-y"), "1234");
    let new_table_x = recorded(&mut probe, "after-table-hr.table-x");
    let new_table_y = recorded(&mut probe, "after-table-hr.table-y");
    let parsed_x: f64 = new_table_x
        .parse()
        .unwrap_or_else(|_| panic!("new table x must be numeric, got {new_table_x:?}"));
    let parsed_y: f64 = new_table_y
        .parse()
        .unwrap_or_else(|_| panic!("new table y must be numeric, got {new_table_y:?}"));
    assert!(
        parsed_x.is_finite() && parsed_y.is_finite(),
        "the new table must have a finite placed position, got ({new_table_x}, {new_table_y})"
    );
    assert_eq!(recorded(&mut probe, "after-table-tree-0"), "▾ hr");
    assert!(
        recorded(&mut probe, "after-table-tree-count")
            .parse::<i32>()
            .unwrap()
            >= 4,
        "hr must still be expanded with a Tables group covering employees and the new table"
    );

    assert_eq!(recorded(&mut probe, "schema-editor-visible"), "true");
    assert_eq!(recorded(&mut probe, "schema-create-name"), "schema");
    assert_eq!(recorded(&mut probe, "schema-confirm-ok"), "true");
    assert_eq!(recorded(&mut probe, "after-schema-tab-count"), "2");
    assert_eq!(recorded(&mut probe, "after-schema-tab-0"), "hr");
    assert_eq!(recorded(&mut probe, "after-schema-tab-1"), "schema");
    assert_eq!(recorded(&mut probe, "after-schema-tree-0"), "▾ hr");
    let tree_count: i32 = recorded(&mut probe, "after-schema-tree-count")
        .parse()
        .expect("tree-count is an integer");
    let last = recorded(&mut probe, &format!("after-schema-tree-{}", tree_count - 1));
    assert_eq!(
        last, "▾ schema",
        "the new schema must appear as a collapsible entity-tree section, last row was {last:?}"
    );

    assert_eq!(recorded(&mut probe, "final-db-signals"), "0");
    assert_eq!(recorded(&mut probe, "final-connected-count"), "0");
    assert_eq!(recorded(&mut probe, "final-connected-id-1"), "false");
    assert_eq!(
        gateway.total(),
        0,
        "confirm must not call DbGateway (test/open/disconnect)"
    );
    assert_eq!(
        introspector.total(),
        0,
        "confirm must not call Introspector (discover/extract)"
    );
    assert_eq!(
        secrets.total(),
        0,
        "confirm must not touch the secret store"
    );
}
