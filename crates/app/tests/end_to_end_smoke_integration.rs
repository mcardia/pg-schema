//! Task 23's end-to-end smoke test (`specs/reverse-engineering/tasks.md:32`:
//! "`app`: wiring + end-to-end smoke -- import reference DB → tabs and tree
//! populated"): launches the real, fully-wired `crates/app` composition
//! ([`app::bootstrap::bootstrap`] -- every adapter `composition::assemble`
//! builds, not a fake or a mock at any point) and drives a real import of
//! `fixtures/acme.sql` against a disposable, real `postgres:17` Docker
//! container, then asserts the real `WorkspaceModel` bridge's own tabs
//! (`schemaNames`) and tree (`rowCount`) reflect it.
//!
//! ## What this proves that no other test in this repository proves
//!
//! Every prior QML test covering this same feature
//! (`crates/ui/tests/import_wizard_qml.rs` task 21,
//! `crates/ui/tests/workspace_model_qml.rs` task 22) deliberately used a
//! test-double `Introspector` at the database-I/O boundary -- proving the
//! *bridge*/QML wiring correctly reacts to whatever a port returns, never
//! that the real `adapter-pg::PgIntrospector` chain actually returns the
//! right thing against a real server.
//! `crates/adapter-pg/tests/import_orchestrator_integration.rs` (task 17)
//! is the closest sibling on the *other* side of that gap: it drives the
//! real `ImportOrchestrator`/`PgIntrospector` against a real container, but
//! entirely below the UI layer -- no `crates/app` composition, no bridge,
//! no `WorkspaceModel`. That file's own `real_orchestrator` doc names
//! exactly this gap: "exactly the composition production wiring (task 23)
//! is expected to build, never exercised together anywhere else in this
//! repository before this task." This file is that composition: the real
//! `PgIntrospector`/`TokioPostgresDbGateway` chain, reached through the
//! real `ImportWizardBridge`, landing in the real `WorkspaceModel` -- the
//! one path in this whole feature no other test drives end to end.
//!
//! ## Driving the real bridge without re-testing already-tested QML
//!
//! `ImportWizard.qml`'s own step-by-step UI flow (schema selection,
//! progress display, cancel, warnings report) is already proven, twice
//! over (a Docker-free fake-based smoke test, and every degraded-path/
//! version-matrix integration family in `crates/adapter-pg/tests/`) --
//! re-driving it here through a full `Window`/`ListView`/delegate stack
//! would add Docker-gated runtime cost for zero new coverage. This file
//! instead talks directly to the real, shipped
//! `ui::import_wizard::qobject::ImportWizardBridge` -- the exact instance
//! [`app::bootstrap::bootstrap`] itself constructs and `configure`s, no
//! second, parallel instance -- through a minimal, non-visual QML
//! controller document (`CONTROLLER_QML` below) that does only two things
//! no plain Rust call can: react to the bridge's own signals as they
//! arrive (Rust closures cannot connect to a `#[qsignal]` and keep the Qt
//! event loop dispatching queued cross-thread completions at the same
//! time -- something must actually run `QGuiApplication::exec()`) and call
//! the global `Qt.quit()` once the real outcome (or the backstop timer)
//! fires, mirroring the exact `Connections { target: ... function
//! onXxxChanged() { ... } }` idiom every sibling QML test in this
//! workspace already uses to observe an async bridge completion
//! (`crates/ui/tests/import_wizard_qml.rs`'s own module doc: "Why
//! `app.exec()` + `Qt.quit()`, not a manual event-pump" -- `cxx-qt-lib`
//! 0.9.1 exposes no `QCoreApplication::processEvents` equivalent, and no
//! Rust-callable `quit()` either, so this remains the only reliable way to
//! end a bounded `exec()` run in this codebase).
//!
//! Loaded into a **second** `QQmlApplicationEngine`, sharing the same
//! `QGuiApplication` [`app::bootstrap::bootstrap`] itself already
//! constructed and used to load the real `main.qml` -- exactly the
//! "multiple engines, one application" shape
//! `crates/ui/tests/import_wizard_qml.rs`'s own module doc already
//! verifies is safe in this exact Qt/cxx-qt-lib combination ("Only the
//! `QQmlApplicationEngine` is fresh per scenario"), and the only shape this
//! file needs: it never touches `bootstrap.engine`'s own loaded `main.qml`
//! document at all, only the real bridges underneath it.
//!
//! ## Coarse pass/fail, by design
//!
//! `ImportWizardBridge` exposes no readable `#[qproperty]` state of its own
//! (every "current step"/"result" concept lives in `ImportWizard.qml`'s own
//! local QML state, built by listening to the bridge's signals -- this
//! file's own controller document deliberately does not reproduce that
//! local state machine, since nothing here needs to report *which* signal
//! fired, only that `exec()` should stop). After `exec()` returns, this
//! file's only source of truth is the real `WorkspaceModel` bridge's own
//! `hasModel`/`schemaNames`/`rowCount` -- if the import failed, was
//! blocked, or the backstop timer fired instead, `hasModel` simply stays
//! `false` and the assertion fails with a message that does not
//! distinguish which of the three happened. That granularity already
//! exists elsewhere (`crates/adapter-pg/tests/degraded_paths_integration.rs`,
//! `pg_version_matrix_integration.rs`, and
//! `crates/ui/tests/import_wizard_qml.rs`'s own `scenario_blocked`/
//! `scenario_cancel`) -- this file's own job is only the end-to-end
//! "does the real thing actually reach the real bridge," not re-diagnosing
//! every way it could fail to.
//!
//! Gated behind the `postgres-integration-tests` feature, same as every
//! sibling containerized-PostgreSQL integration family in this workspace:
//!
//! ```sh
//! cargo nextest run -p app --features postgres-integration-tests
//! ```

#![cfg(feature = "postgres-integration-tests")]

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString, QUrl, QVariant,
};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::ports::{DbGateway, DbSession, Secret};

/// The unmodified fixture (AGENTS.md's `fixtures/` row) -- acme.sql, not
/// the ~200-table `large.sql`: this is a smoke test proving the real chain
/// works at all, not a repeat of task 19's own dedicated performance
/// budget, so the smaller, faster fixture fits better.
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

/// `fixtures/acme.sql`'s own two non-system schemas -- mirrors
/// `crates/adapter-pg/tests/import_orchestrator_integration.rs`'s own
/// `acme_selection` exactly (same fixture, same established selection).
const ACME_SCHEMAS: [&str; 2] = ["hr", "sales"];

/// Bound for opening the real session -- mirrors
/// `import_orchestrator_integration.rs`'s own `TEST_BOUND`.
const OPEN_SESSION_BOUND: Duration = Duration::from_secs(60);

/// The controller document's own backstop -- generous for a real Docker
/// round trip against the small acme fixture (the container is already
/// warm by the time `exec()` starts; only discovery + extraction run
/// inside this window), bounded so a genuine regression fails fast instead
/// of hanging the test process forever (mirrors every sibling QML test's
/// own `timeoutTimer`, e.g. `crates/ui/tests/import_wizard_qml.rs`'s 5 s
/// one -- longer here only because this file, unlike that one, talks to a
/// real network service instead of an in-process fake).
const CONTROLLER_TIMEOUT_MS: i32 = 30_000;

fn definition(host: &str, port: u16) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("app-smoke-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        TlsMode::Disable,
    )
}

/// Drives one real `DbGateway::open_session` call to completion -- mirrors
/// `import_orchestrator_integration.rs`'s own helper of the same shape,
/// reused here against `bootstrap.composition.gateway` (the exact same
/// `TokioPostgresDbGateway` instance every bridge in the real composition
/// was itself `configure`d with -- no second, parallel gateway).
fn open_session(
    gateway: &dyn DbGateway,
    connection_definition: &ConnectionDefinition,
) -> Box<dyn DbSession> {
    let (tx, rx) = mpsc::channel();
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

/// The same "control connection" idiom every containerized integration
/// file in this workspace uses, here only to apply the fixture before the
/// real import runs -- mirrors `import_orchestrator_integration.rs`'s own
/// `Control`.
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

/// The minimal, non-visual QML controller driving the real
/// `ImportWizardBridge` -- see the module doc's own "Driving the real
/// bridge without re-testing already-tested QML" section for the full
/// rationale. `Item`, not `QtObject`, as root: `Item`'s own default
/// `data` property is what lets `Timer`/`Connections` be declared as plain
/// children below with no visual layout ever required (this document is
/// never shown, only loaded).
const CONTROLLER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Item {
    id: root

    required property ImportWizardBridge importWizardBridge
    required property double connectionId

    Timer {
        interval: __TIMEOUT_MS__
        running: true
        onTriggered: Qt.quit()
    }

    Connections {
        target: root.importWizardBridge
        function onSchemasDiscovered(schemas) {
            // Real discovery over acme.sql finds every non-system schema
            // (`hr`/`sales`, plus `inventory`/`audit`/the builtin `public`
            // -- spec.md's "list all non-system schemas ... all
            // pre-selected"), unlike a scripted fake that only ever returns
            // exactly what a test told it to. This controller deliberately
            // deselects down to the fixture's own established acme
            // selection (`ACME_SCHEMAS` on the Rust side) before starting
            // the import, mirroring the real wizard's own "pre-selected,
            // user can deselect before running" flow -- confirmed live: an
            // earlier revision of this controller passed the full
            // discovered set straight through and the assertion below
            // caught it immediately (`["audit", "hr", "inventory",
            // "public", "sales"]` instead of `["hr", "sales"]`).
            var wanted = ["hr", "sales"];
            var selected = schemas.filter(function (name) {
                return wanted.indexOf(name) !== -1;
            });
            root.importWizardBridge.startImport(root.connectionId, selected);
        }
        function onSchemasBlocked() {
            Qt.quit();
        }
        function onSchemaDiscoveryFailed(messageKey, detail) {
            Qt.quit();
        }
        function onImportSucceeded(schemaCount, noticeCount, warningCount) {
            Qt.quit();
        }
        function onImportFailed(messageKey, detail) {
            Qt.quit();
        }
    }

    Component.onCompleted: Qt.callLater(function () {
        root.importWizardBridge.discoverSchemas(root.connectionId);
    });
}
"#;

#[test]
fn importing_acme_through_the_real_composition_populates_the_real_workspace_model() {
    // SAFETY: this is the only `#[test]` in this file, so exactly one
    // process runs it under `cargo-nextest` (TESTING.md's primary runner)
    // regardless -- mirrors every sibling QML test file's own identical
    // `QT_QPA_PLATFORM` note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let (host, port, _container) = start_acme_container();

    // The real, fully-wired composition -- every adapter, no fakes (module
    // doc's own "What this proves" section). `main.qml` itself is already
    // loaded and confirmed by the time this returns
    // (`app::bootstrap::bootstrap`'s own module doc).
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
        QString::from("connectionId"),
        QVariant::from(&(definition_id.value() as i64)),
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
            &QUrl::from("file:///app_smoke_controller.qml"),
        );
    }
    assert!(
        *loaded.lock().unwrap(),
        "the controller QML document failed to load -- see stderr above for the QML engine's \
         own diagnostic"
    );

    // Drives the real import: the controller's own `Component.onCompleted`
    // calls `discoverSchemas`, its `Connections` chain into `startImport`,
    // and either the real outcome or the backstop timer calls `Qt.quit()`.
    bootstrap.app.pin_mut().exec();

    assert!(
        bootstrap.workspace_model.has_model(),
        "the real import must have reached WorkspaceModel::set_model -- either it failed, was \
         blocked, or the {CONTROLLER_TIMEOUT_MS} ms backstop fired instead of a real outcome"
    );

    let schema_names: Vec<String> = bootstrap
        .workspace_model
        .schema_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        schema_names,
        ACME_SCHEMAS.to_vec(),
        "the real WorkspaceModel's own tabs must carry exactly acme.sql's two schemas, in \
         selection order"
    );

    let row_count = bootstrap.workspace_model.row_count(&Default::default());
    assert!(
        row_count > 5,
        "the real WorkspaceModel's own flattened tree must carry more than a trivial number of \
         rows for two schemas' worth of real acme.sql tables/views/sequences -- got {row_count}"
    );
}
