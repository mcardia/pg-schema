//! Task 24's own end-to-end proof (`specs/diagram-layout/tasks.md` task 24,
//! "Tests" section): "extend or add an app-level integration test... that
//! imports a reference database through the real `main.qml`/`WorkspaceModel`
//! and asserts a real diagram (real table/connector rows) is reachable
//! through `SchemaWorkspace.qml`'s own real tab content — not a synthetic,
//! hand-built `LayoutGraph` fed to a standalone controller."
//!
//! Launches the same real, fully-wired `crates/app` composition
//! ([`app::bootstrap::bootstrap`] — every adapter `composition::assemble`
//! builds, no fake or mock at any point, including this task's own new
//! `WorkspaceModel::configure_diagram_layout` wiring) against a real Docker
//! `postgres:17` container, exactly like `crates/app/tests/
//! end_to_end_smoke_integration.rs` and `crates/app/tests/
//! diagram_layout_end_to_end_smoke_integration.rs` (reverse-engineering's
//! and diagram-layout's own prior task-23 smoke tests) already establish —
//! extended one layer further, closing the specific gap both of those files'
//! own module docs name explicitly:
//!
//! - `diagram_layout_end_to_end_smoke_integration.rs`'s own "The `LayoutGraph`"
//!   section: "[the real converter and] mounting `ui::qml::DiagramCanvas.qml`
//!   into `SchemaWorkspace.qml`'s own tab content... is real, undelivered
//!   future work. This test does not attempt to close that gap."
//! - `crates/ui/qml/SchemaWorkspace.qml`'s own module doc (pre-task-24):
//!   "not yet mounted inside `SchemaWorkspace.qml`'s own per-tab content
//!   area."
//!
//! This file closes both: the real import drives the real `LayoutGraph::
//! from_schema_model` conversion (`ui::workspace_model`'s own "Task 24"
//! module doc), over the real, introspected `fixtures/acme.sql` schema data
//! — not a hand-curated node/edge subset — and a real, mounted
//! `SchemaWorkspace.qml` instance (not a synthetic wrapper standing in for
//! it) renders the result.
//!
//! ## Why a *second*, separate `QQmlApplicationEngine`, not `bootstrap.engine`
//! ## itself
//!
//! `crate::bootstrap`'s own module doc states the constraint directly:
//! "`cxx-qt-lib` does not expose `rootObjects()`" — there is no way to reach
//! back into `bootstrap.engine`'s own already-loaded `main.qml` root
//! `ApplicationWindow` from Rust after `load()` returns, only the
//! `objectCreated` signal's own null-check at load time. `crates/app/tests/
//! diagram_layout_end_to_end_smoke_integration.rs`'s own `CONTROLLER_QML` +
//! `controller_engine` already establishes the precedent this file follows:
//! a second, purpose-built `QQmlApplicationEngine`, loading a small
//! controller document bound to the exact same real bridges `bootstrap()`
//! produced (`bootstrap.import_wizard_bridge`, `bootstrap.workspace_model`,
//! `bootstrap.translation_bridge`) via `qobject_to_qvariant`. Unlike that
//! file's own controller document (which drives the diagram half through a
//! *standalone* `DiagramLayoutController` it constructs itself), this one
//! mounts the *real*, shipped `SchemaWorkspace` component
//! (`import PgSchema.ConnectionManagement 1.0`, already linked into this
//! binary since `bootstrap.engine` itself loads from that same module) —
//! genuinely exercising `crates/ui/qml/SchemaWorkspace.qml`'s own per-tab
//! `Loader`/`DiagramCanvas` mounting, not re-implementing or bypassing it.
//! Two independent `SchemaWorkspace` instances (this file's own, and
//! `bootstrap.engine`'s own `main.qml`-hosted one) end up bound to the
//! *same* real `WorkspaceModel` — safe by construction, the same "multiple
//! views over one shared model" pattern Qt's own model/view architecture is
//! built for; neither instance owns the underlying `DiagramLayoutController`/
//! `DiagramTableModel`/`DiagramConnectorModel` objects (`ui::workspace_model`'s
//! own `DiagramTabResources`, `cxx::UniquePtr`-owned by `WorkspaceModelRust`
//! alone, `CppOwnership`-marked — `crates/ui/src/qobject_variant.h`'s own
//! doc — specifically so no QML-side consumer, of which there are now two,
//! ever mistakenly takes ownership).
//!
//! ## Why `hr` alone, and only a lower-bound table/connector count
//!
//! `fixtures/acme.sql`'s own `hr` schema has exactly two, non-partitioned
//! tables (`departments`, `employees`) and three real internal FK edges
//! (`employees.department_id -> departments`, `employees.manager_id ->
//! employees` self-referencing, `departments.head_id -> employees`) —
//! unambiguous to assert exactly. `sales`, by contrast, includes
//! `orders`'s own partitions and several FKs into `inventory` (not part of
//! this test's own selection, so `external: true` — correctly excluded by
//! `LayoutGraph::from_schema_model`'s own doc), whose exact node/edge count
//! in the assembled `SchemaModel` this file does not need to pin down for
//! its own purpose (proving the real mounting works, not re-verifying
//! `fixtures/acme.sql`'s own full topology, already covered by
//! `crates/core/src/layout/calibration.rs` and `end_to_end_smoke_integration.rs`).
//! `sales` is still selected (matching every sibling smoke test's own
//! `ACME_SCHEMAS`) and still asserted to have built a real diagram tab —
//! just without pinning its own exact table count.
//!
//! Gated behind the `postgres-integration-tests` feature, same as every
//! sibling containerized-PostgreSQL integration family in this workspace:
//!
//! ```sh
//! cargo nextest run -p app --features postgres-integration-tests
//! ```

#![cfg(feature = "postgres-integration-tests")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString, QUrl,
};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::ports::{DbGateway, DbSession, Secret};

/// The unmodified fixture — mirrors `end_to_end_smoke_integration.rs`'s own
/// identical constant.
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

/// `fixtures/acme.sql`'s own two non-system schemas — mirrors
/// `end_to_end_smoke_integration.rs`'s own `ACME_SCHEMAS` exactly.
const ACME_SCHEMAS: [&str; 2] = ["hr", "sales"];

/// Bound for opening the real session — mirrors `end_to_end_smoke_integration.rs`'s
/// own `OPEN_SESSION_BOUND`.
const OPEN_SESSION_BOUND: Duration = Duration::from_secs(60);

/// The controller document's own overall backstop — mirrors
/// `diagram_layout_end_to_end_smoke_integration.rs`'s own `CONTROLLER_TIMEOUT_MS`.
const CONTROLLER_TIMEOUT_MS: i32 = 30_000;

fn definition(host: &str, port: u16) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("diagram-layout-real-workspace-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        TlsMode::Disable,
    )
}

/// Drives one real `DbGateway::open_session` call to completion — mirrors
/// `end_to_end_smoke_integration.rs`'s own identically-shaped helper
/// (duplicated, not shared: this codebase's own established "test helpers
/// stay local per file" precedent).
fn open_session(
    gateway: &dyn DbGateway,
    connection_definition: &ConnectionDefinition,
) -> Box<dyn DbSession> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _handle = gateway.open_session(
        connection_definition,
        Some(Secret::new("postgres")),
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    rx.recv_timeout(OPEN_SESSION_BOUND)
        .expect("open_session must report an outcome within the test bound")
        .expect("the control setup below always uses a real, connectable role")
}

/// The same "control connection" idiom every containerized integration file
/// in this workspace uses, here only to apply the fixture before the real
/// import runs — mirrors `end_to_end_smoke_integration.rs`'s own `Control`.
struct Control {
    runtime: tokio::runtime::Runtime,
    client: tokio_postgres::Client,
}

impl Control {
    fn connect(host: &str, port: u16) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build the control connection's own throwaway runtime");
        let client = runtime.block_on(async {
            let (client, connection) = tokio_postgres::Config::new()
                .host(host)
                .port(port)
                .user("postgres")
                .password("postgres")
                .dbname("postgres")
                .connect(tokio_postgres::NoTls)
                .await
                .expect("connect the control connection");
            tokio::spawn(connection);
            client
        });
        Self { runtime, client }
    }

    fn batch_execute(&self, sql: &str) {
        self.runtime
            .block_on(self.client.batch_execute(sql))
            .expect("apply setup SQL over the control connection");
    }
}

fn start_acme_container() -> (String, u16, testcontainers::Container<Postgres>) {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    Control::connect(&host, port).batch_execute(ACME_FIXTURE);
    (host, port, container)
}

/// The minimal, non-visual QML controller: drives the real import
/// (`ImportWizardBridge`) exactly like `end_to_end_smoke_integration.rs`'s
/// own controller does, then — once the real `WorkspaceModel::set_model`
/// hand-off has landed — mounts the *real*, shipped `SchemaWorkspace`
/// component over the exact same real `workspaceModel`/`translationBridge`
/// and reads its own real, rendered per-tab diagram state back through the
/// probe. Module doc's own "Why a second, separate `QQmlApplicationEngine`"
/// section explains why this mounts `SchemaWorkspace` directly rather than
/// reaching into `bootstrap.engine`'s own already-loaded `main.qml`.
const CONTROLLER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Item {
    id: root

    required property ImportWizardBridge importWizardBridge
    required property WorkspaceModel workspaceModel
    required property TranslationBridge translationBridge
    required property double connectionId
    required property QmlSmokeProbe probe

    Timer {
        interval: __TIMEOUT_MS__
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    Connections {
        target: root.importWizardBridge
        function onSchemasDiscovered(schemas) {
            var wanted = ["hr", "sales"];
            var selected = schemas.filter(function (name) {
                return wanted.indexOf(name) !== -1;
            });
            root.importWizardBridge.startImport(root.connectionId, selected);
        }
        function onSchemasBlocked() {
            root.probe.record("import-outcome", "blocked");
            Qt.quit();
        }
        function onSchemaDiscoveryFailed(messageKey, detail) {
            root.probe.record("import-outcome", "discovery-failed:" + messageKey);
            Qt.quit();
        }
        function onImportFailed(messageKey, detail) {
            root.probe.record("import-outcome", "import-failed:" + messageKey);
            Qt.quit();
        }
        function onImportSucceeded(schemaCount, noticeCount, warningCount) {
            root.probe.record("import-outcome", "succeeded");
            // A real event-loop turn before mounting the real diagram surface
            // -- `crates/ui/tests/workspace_model_qml.rs`'s own module doc
            // ("Why app.exec() + Qt.quit(), not a manual event-pump")
            // explains why delegate *instantiation* (not just the model
            // reset itself) needs a real, later polish pass.
            mountTimer.running = true;
        }
    }

    Loader {
        id: workspaceLoader
        anchors.fill: parent
        active: false
        sourceComponent: SchemaWorkspace {
            workspaceModel: root.workspaceModel
            translationBridge: root.translationBridge
        }
    }

    Timer {
        id: mountTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            workspaceLoader.active = true;
            settleTimer.running = true;
        }
    }

    Timer {
        id: settleTimer
        interval: 150
        running: false
        repeat: false
        onTriggered: {
            const workspace = workspaceLoader.item;
            root.probe.record("diagram-tab-count", workspace.diagramTabRepeater.count.toString());
            const hrLoader = workspace.diagramTabRepeater.itemAt(0);
            root.probe.record("hr-active", hrLoader.active ? "true" : "false");
            root.probe.record("hr-item-null", hrLoader.item === null ? "true" : "false");
            if (hrLoader.item !== null) {
                root.probe.record("hr-tables", hrLoader.item.tableRepeater.count.toString());
                root.probe.record("hr-connectors", hrLoader.item.connectorRepeater.count.toString());
            }

            // A real tab switch to "sales" (index 1) -- the same real
            // TabBar.currentIndex mechanism a real click would drive.
            workspace.schemaTabBar.currentIndex = 1;
            afterSwitchTimer.running = true;
        }
    }

    Timer {
        id: afterSwitchTimer
        interval: 150
        running: false
        repeat: false
        onTriggered: {
            const salesLoader = workspaceLoader.item.diagramTabRepeater.itemAt(1);
            root.probe.record("sales-active", salesLoader.active ? "true" : "false");
            root.probe.record("sales-item-null", salesLoader.item === null ? "true" : "false");
            if (salesLoader.item !== null) {
                root.probe.record("sales-tables", salesLoader.item.tableRepeater.count.toString());
            }
            Qt.quit();
        }
    }

    Component.onCompleted: Qt.callLater(function () {
        root.importWizardBridge.discoverSchemas(root.connectionId);
    });
}
"#;

fn recorded(
    probe: &mut cxx::UniquePtr<ui::qml_smoke_probe::qobject::QmlSmokeProbe>,
    key: &str,
) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn importing_acme_through_the_real_bootstrap_composition_reaches_a_real_diagram_in_a_real_schema_workspace()
 {
    // SAFETY: mirrors every sibling containerized-Docker integration file's
    // own identical note -- exactly one `#[test]` in this file, one process
    // under `cargo-nextest` (TESTING.md's primary runner) regardless.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let (host, port, _container) = start_acme_container();

    // The real, fully-wired composition -- every adapter, no fakes, this
    // task's own new `configure_diagram_layout` wiring included (module
    // doc's own opening section).
    let mut bootstrap = app::bootstrap::bootstrap().expect(
        "the real production composition must bootstrap cleanly under the offscreen platform",
    );

    let definition_id = bootstrap
        .composition
        .definitions
        .lock()
        .unwrap()
        .add(definition(&host, port))
        .expect(
            "adding the one connection this test needs must succeed against a fresh collection",
        );

    let session = open_session(
        bootstrap.composition.gateway.as_ref(),
        &definition(&host, port),
    );
    bootstrap
        .connection_manager_bridge
        .session_registry()
        .connect(definition_id, session, Box::new(|| {}))
        .expect("a freshly assembled registry always accepts this test's own one connect");

    let mut probe = ui::qml_smoke_probe::qobject::QmlSmokeProbe::new();

    let mut controller_engine = QQmlApplicationEngine::new();
    let Some(mut controller_engine_pin) = controller_engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("importWizardBridge"),
        app::qobject_variant::qobject_to_qvariant(
            bootstrap.import_wizard_bridge.pin_mut().upcast_pin(),
        ),
    );
    initial_properties.insert(
        QString::from("workspaceModel"),
        app::qobject_variant::qobject_to_qvariant(bootstrap.workspace_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        app::qobject_variant::qobject_to_qvariant(
            bootstrap.translation_bridge.pin_mut().upcast_pin(),
        ),
    );
    initial_properties.insert(
        QString::from("connectionId"),
        cxx_qt_lib::QVariant::from(&(definition_id.value() as i64)),
    );
    initial_properties.insert(
        QString::from("probe"),
        app::qobject_variant::qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    controller_engine_pin
        .as_mut()
        .set_initial_properties(&initial_properties);

    let controller_qml =
        CONTROLLER_QML.replace("__TIMEOUT_MS__", &CONTROLLER_TIMEOUT_MS.to_string());
    let loaded = Arc::new(Mutex::new(false));
    {
        let loaded_flag = Arc::clone(&loaded);
        let _guard =
            controller_engine_pin
                .as_mut()
                .on_object_created(move |_engine, qobject, _url| {
                    *loaded_flag.lock().unwrap() = !qobject.is_null();
                });
        controller_engine_pin.as_mut().load_data(
            &QByteArray::from(controller_qml.as_bytes()),
            &QUrl::from("file:///diagram_layout_real_workspace_controller.qml"),
        );
    }
    assert!(
        *loaded.lock().unwrap(),
        "the controller QML document failed to load -- see stderr above for the QML engine's \
         own diagnostic"
    );

    bootstrap.app.pin_mut().exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the real import + real diagram mount must settle well within the {CONTROLLER_TIMEOUT_MS} \
         ms backstop"
    );
    assert_eq!(
        recorded(&mut probe, "import-outcome"),
        "succeeded",
        "the real import against the real acme.sql fixture must succeed"
    );

    // --- "import reference DB -> WorkspaceModel": the real tabs half,
    // mirroring end_to_end_smoke_integration.rs's own identical proof -----
    assert!(bootstrap.workspace_model.has_model());
    let schema_names: Vec<String> = bootstrap
        .workspace_model
        .schema_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(schema_names, ACME_SCHEMAS.to_vec());

    // --- "-> real diagrams in SchemaWorkspace.qml's own real tab content":
    // the genuine gap this task closes ---------------------------------
    assert_eq!(
        recorded(&mut probe, "diagram-tab-count"),
        "2",
        "the real, mounted SchemaWorkspace must build one diagram tab Loader per real schema"
    );
    assert_eq!(
        recorded(&mut probe, "hr-active"),
        "true",
        "the current tab (index 0, hr) must be active immediately"
    );
    assert_eq!(recorded(&mut probe, "hr-item-null"), "false");
    assert_eq!(
        recorded(&mut probe, "hr-tables"),
        "2",
        "fixtures/acme.sql's own hr schema has exactly two real tables (departments, employees) \
         -- this is the real LayoutGraph::from_schema_model conversion over real, introspected \
         data, not a hand-built graph"
    );
    // hr genuinely has *three* real FK constraints (`crates/adapter-pg/tests/
    // constraints_and_indexes_integration.rs` proves both
    // `employees.manager_id -> employees` and `departments.head_id ->
    // employees` are correctly discovered at the introspection level, on
    // top of the third, `employees.department_id -> departments`) -- and
    // `LayoutGraph::from_schema_model` (`crates/core/src/layout/graph.rs`)
    // correctly carries all three into the graph's own edge set (proven
    // directly by that file's own `from_schema_model_builds_a_self_referencing_edge`
    // test). Only *two* reach this rendered `connectorRepeater`, though:
    // confirmed live against this real import, `ui::diagram_canvas_state::
    // outcome_from`'s own doc already documents why precisely --
    // "Self-referencing FK connectors (source == target) never appear:
    // pg_schema_core::layout's own routing has no self-loop path ... an
    // accepted, upstream gap this module does not paper over" -- so
    // `employees -> employees` (the self-referencing `manager_id` FK) is
    // silently absent from the *rendered* connector set even though it is
    // a real edge in the underlying `LayoutGraph`. This is pre-existing,
    // documented, accepted behavior from an earlier task, not something
    // task 24's own mounting work introduces or needs to fix.
    assert_eq!(
        recorded(&mut probe, "hr-connectors"),
        "2",
        "hr's own two real, self-loop-excluded FK edges: employees->departments and \
         departments->employees (the third, employees->employees self-referencing FK, is a real \
         LayoutGraph edge that never renders as a connector -- see this assertion's own comment)"
    );

    // A real tab switch to "sales" (index 1) must lazily activate its own
    // Loader and render its own real, non-empty table set -- proving the
    // per-tab Loader mounting genuinely works for more than just the
    // default current tab.
    assert_eq!(recorded(&mut probe, "sales-active"), "true");
    assert_eq!(recorded(&mut probe, "sales-item-null"), "false");
    let sales_tables: u32 = recorded(&mut probe, "sales-tables").parse().unwrap();
    assert!(
        sales_tables > 0,
        "sales' own real diagram tab must render a real, non-empty table set"
    );
}
