//! Task 23's own end-to-end smoke test (`specs/diagram-layout/tasks.md`
//! task 23, first half: "`app`: end-to-end smoke — import reference DB →
//! diagrams in tabs; arrange, save, reopen, exact restore"). Launches the
//! same real, fully-wired `crates/app` composition
//! ([`app::bootstrap::bootstrap`] — every adapter `composition::assemble`
//! builds, no fake or mock at any point) and real Docker `postgres:17`
//! container `crates/app/tests/end_to_end_smoke_integration.rs`
//! (reverse-engineering's own task 23) already established, extended with
//! a real [`ui::diagram_layout_controller::qobject::DiagramLayoutController`]
//! wired to the real [`app::layout_jobs::LayoutJobRunner`]
//! (`bootstrap.composition.layout_jobs`, task 18 — sitting genuinely unused
//! by any production caller until this file, exactly as that module's own
//! "Composition" section says: "constructing a real
//! `DiagramLayoutController`... is deferred to the task that wires a real
//! imported model's `LayoutGraph` into a live schema tab
//! (`specs/diagram-layout/tasks.md` task 22/23)").
//!
//! ## What this proves that no other test in this repository proves
//!
//! Every prior diagram-layout QML test
//! (`crates/ui/tests/diagram_canvas_interaction_qml.rs`,
//! `crates/ui/tests/diagram_canvas_layout_mode_qml.rs`) deliberately wires
//! `DiagramLayoutController` to a *synchronous fake* `LayoutJobSubmitter`
//! (each file's own module doc: "Why a synchronous fake") — proving the
//! controller/QML wiring reacts correctly to whatever a job returns, never
//! that the real `app::layout_jobs::LayoutJobRunner` genuinely carries a
//! real placement/routing computation across a real background-thread hop
//! and back into a real, running composition. This file is that missing
//! composition seam — the same "missing full-stack composition layer, not
//! re-proving UI mechanics already proven" role
//! `end_to_end_smoke_integration.rs` already plays for the import/
//! `WorkspaceModel` chain, extended one layer further: real
//! `LayoutJobRunner` → real `DiagramLayoutController` → real
//! `DiagramTableModel`/`DiagramConnectorModel`.
//!
//! ## Reusing two established idioms side by side, not inventing a third
//!
//! The import half reuses `end_to_end_smoke_integration.rs`'s own
//! "minimal non-visual QML controller reacting to real bridge signals,
//! then `Qt.quit()`" idiom verbatim (see that file's own module doc,
//! "Driving the real bridge without re-testing already-tested QML", for
//! the full rationale — unchanged here). The diagram half reuses
//! `diagram_canvas_layout_mode_qml.rs`'s own "call `load_graph` directly
//! from Rust ahead of `exec()`, then a chain of single-shot `Timer`s waits
//! for each queued `CxxQtThread` completion to land before driving the
//! next real invokable" idiom (that file's own module doc, "Why a
//! synchronous fake `LayoutJobSubmitter`, and why `app.exec()` +
//! `Qt.quit()` with sequential timers") — reused here with the REAL
//! `LayoutJobRunner` in place of that file's fake, since proving the real
//! composition is this file's own point. Both idioms are driven inside
//! **one** `exec()` call, from **one** controller document
//! (`CONTROLLER_QML` below): the import path quits via its own signal
//! handlers, the diagram path quits via its own timer chain, and a shared
//! two-flag `maybeQuit()` gate only actually calls `Qt.quit()` once both
//! have finished — quitting the moment either one alone finished would
//! silently truncate the other, still-in-flight one.
//!
//! `commitTableDrag`'s own target position, and the timer intervals
//! (`DRAG_STAGE_MS`), are deliberately generous, not tuned to a minimum:
//! unlike every sibling QML test's synchronous fake, a real
//! `LayoutJobRunner` job genuinely crosses `tokio::task::spawn_blocking`
//! and back (`layout_jobs.rs`'s own module doc), so a fixed, small delay
//! would be a genuine, if unlikely, source of flakiness under a loaded CI
//! runner. `DRAG_STAGE_MS` is generous enough that the tiny, four-node
//! fixture graph below completes with wide margin.
//!
//! ## The `LayoutGraph`: real acme table/FK names, not a live
//! ## `SchemaModel` → `LayoutGraph` conversion
//!
//! [`acme_hr_sales_layout_graph`] hand-builds a `LayoutGraph` over four of
//! `fixtures/acme.sql`'s own real tables (`hr.departments`,
//! `hr.employees`, `sales.customers`, `sales.orders`) and three of its own
//! real FK edges — deliberately **not** mechanically derived from the
//! `Vec<SchemaModel>` the real import below actually produces. No such
//! converter exists anywhere in this codebase: confirmed live,
//! `ui::workspace_model::WorkspaceModelRust` never exposes the
//! `Vec<SchemaModel>` its own `set_model` receives back out through any
//! plain Rust accessor (only `ui::workspace_model_state` derives
//! QML-facing *display* rows from it), and neither `pg_schema_core::layout`
//! nor any other module in this workspace builds a `LayoutGraph` from a
//! `SchemaModel`/`Table` set — `pg_schema_core::layout::LayoutGraph::
//! from_cross_references` builds *edges* from an already-built
//! `CrossReferenceGraph`, but `reverse_engineering::orchestrator::
//! ImportOutcome` never retains the `CrossReferenceGraph` its own
//! `assemble` step builds internally, so even that function is not reachable
//! from a real import's own output today. Building that converter, and
//! mounting `ui::qml::DiagramCanvas.qml` into `SchemaWorkspace.qml`'s own
//! tab content (currently a documented placeholder — that file's own
//! module doc: "no diagram/ERD canvas rendering ... all of that belongs to
//! FR-003/`specs/diagram-layout/` entirely") is real, undelivered future
//! work. This test does not attempt to close that gap — doing so would be
//! a materially larger, cross-cutting UI-composition change with no
//! `plan.md` touchpoint or ADR of its own, well beyond one task-sized
//! commit. What this test *does* prove for real: the real import genuinely
//! populates the real `WorkspaceModel`'s tabs (`hasModel`/`schemaNames`/
//! `rowCount`, identical to `end_to_end_smoke_integration.rs`'s own proof),
//! and, separately, a real diagram — built over data that genuinely
//! mirrors the same fixture's own real schema shape — flows correctly
//! through the real `LayoutJobRunner` → `DiagramLayoutController` →
//! `DiagramTableModel`/`DiagramConnectorModel` chain.
//!
//! ## The `LayoutStore` port contract — proving the seam, not disk
//! ## durability
//!
//! `specs/project-save-load/tasks.md` is 0/14 — no real, file-backed
//! `LayoutStore` adapter exists anywhere in this codebase yet (confirmed
//! live: `crates/adapter-fs/src` holds only `lib.rs`; every existing
//! `LayoutStore` implementation is a test-only fake, `pg_schema_core::
//! layout::store`'s own `#[cfg(test)]` `FakeLayoutStore` and
//! `ui::diagram_layout_controller`'s own local, identically-shaped test
//! double). `spec.md`'s own persistence acceptance criterion is explicit
//! that this split is intentional: "The `LayoutStore` types and the
//! reference-doc layout section are this feature's; the file round-trip is
//! project-save-load's." This test therefore cannot, and does not attempt
//! to, exercise a genuine file-backed round trip. [`FakeLayoutStore`]
//! below (a third, local instance of the same established shape — this
//! codebase's own "cannot be reused directly across crates ... stays
//! local" precedent, `ui::diagram_layout_controller`'s own test module
//! doc) stands in for it, in-memory. What this test proves instead: the
//! real `DiagramLayoutController::configure_layout_store` — the one real,
//! shipped consumer of the `LayoutStore` port — genuinely round-trips a
//! real, drag-produced `LayoutSnapshot` (exact position, exact `userOwned`
//! marker, exact `LayoutMode`) through *some* `LayoutStore`, end to end:
//! `store.save(...)` is called directly against the same `Arc<dyn
//! LayoutStore>` the first controller was `configure_layout_store`d with
//! (there is, as yet, no controller-level *save* invokable in production
//! code — only `configure_layout_store`'s own `load` call; a real "save
//! now" trigger is itself future, `project-save-load`-adjacent wiring),
//! and a **second**, freshly constructed `DiagramLayoutController`
//! ("reopen") is handed the exact same store instance via its own real
//! `configure_layout_store` call, restoring the snapshot the real, first
//! controller produced. This is the genuine port-contract proof the task
//! brief asks for — not disk durability, which remains
//! `project-save-load`'s own, later obligation.
//!
//! `layout_snapshot`'s own sparse recording (only nodes an actual drag has
//! touched — `commit_table_drag`'s own "in-memory-only persistence scope"
//! doc) is unchanged by this test: the "exact restore" proof below is
//! scoped to exactly what the real, shipped controller genuinely persists
//! today — the one dragged node's real position and `userOwned` marker,
//! plus the real `LayoutMode` flag — not a claim that a sparse-but-real
//! snapshot is somehow a complete arrangement.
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

use cxx_qt::Threading;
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
use pg_schema_core::layout::{
    LayoutGraph, LayoutMode, LayoutNode, LayoutSnapshot, LayoutStore, LayoutStoreError, NodeKind,
    Position,
};
use pg_schema_core::model::EntityId;
use pg_schema_core::ports::{DbGateway, DbSession, Secret};

use ui::diagram_canvas_state::LayoutJobSubmitter;
use ui::diagram_connector_model::qobject::DiagramConnectorModel;
use ui::diagram_layout_controller::qobject::DiagramLayoutController;
use ui::diagram_table_model::qobject::DiagramTableModel;

/// The unmodified fixture — mirrors `end_to_end_smoke_integration.rs`'s
/// own identical constant.
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

/// `fixtures/acme.sql`'s own two non-system schemas — mirrors
/// `end_to_end_smoke_integration.rs`'s own `ACME_SCHEMAS` exactly.
const ACME_SCHEMAS: [&str; 2] = ["hr", "sales"];

/// Bound for opening the real session — mirrors
/// `end_to_end_smoke_integration.rs`'s own `OPEN_SESSION_BOUND`.
const OPEN_SESSION_BOUND: Duration = Duration::from_secs(60);

/// The controller document's own overall backstop — mirrors
/// `end_to_end_smoke_integration.rs`'s own `CONTROLLER_TIMEOUT_MS`
/// identically (same real Docker round trip, plus this file's own real
/// `LayoutJobRunner` work on top, which is fast but genuinely
/// asynchronous — see the module doc's "Reusing two established idioms"
/// section).
const CONTROLLER_TIMEOUT_MS: i32 = 30_000;

/// Generous per-stage delay for the diagram flow's own sequential timers —
/// module doc's "Reusing two established idioms" section explains why this
/// is deliberately not tuned to a minimum.
const DRAG_STAGE_MS: i32 = 500;

fn definition(host: &str, port: u16) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("diagram-layout-smoke-integration-test").unwrap(),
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
/// stay local per file" precedent, restated once more here).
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
/// real import runs — mirrors `end_to_end_smoke_integration.rs`'s own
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

/// A `LayoutGraph` mirroring four of `fixtures/acme.sql`'s own real tables
/// and FK edges — module doc's own "The `LayoutGraph`" section has the
/// full rationale for why this is hand-built rather than derived from a
/// live `SchemaModel`.
fn acme_hr_sales_layout_graph() -> LayoutGraph {
    let node = |qualified_name: &str| EntityId::new(qualified_name).unwrap();
    let mut graph = LayoutGraph::new();
    for qualified_name in [
        "hr.departments",
        "hr.employees",
        "sales.customers",
        "sales.orders",
    ] {
        graph
            .add_node(LayoutNode::new(
                node(qualified_name),
                qualified_name,
                NodeKind::Table,
            ))
            .unwrap();
    }
    // fixtures/acme.sql's own real FK edges among these four tables:
    // hr.employees.department_id -> hr.departments,
    // sales.customers.account_manager -> hr.employees (cross-schema),
    // sales.orders.customer_id -> sales.customers.
    graph
        .add_edge(node("hr.employees"), node("hr.departments"))
        .unwrap();
    graph
        .add_edge(node("sales.customers"), node("hr.employees"))
        .unwrap();
    graph
        .add_edge(node("sales.orders"), node("sales.customers"))
        .unwrap();
    graph
}

/// A `NoopHandle`-backed `LayoutJobSubmitter` is not used here — this file
/// wraps the real `app::layout_jobs::LayoutJobRunner` instead, mirroring
/// `crates/app/src/composition.rs`'s own established wrapping idiom
/// (`composition.rs`'s own
/// `layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`
/// test) verbatim: `Arc::clone(&composition.layout_jobs)` moved into a
/// plain closure over `LayoutJobRunner::submit`.
fn real_submitter(layout_jobs: Arc<app::layout_jobs::LayoutJobRunner>) -> LayoutJobSubmitter {
    Arc::new(move |compute, on_complete| layout_jobs.submit(compute, on_complete))
}

/// In-memory `LayoutStore` test double — module doc's own "The
/// `LayoutStore` port contract" section. Minimal: `take_recovery_warning`/
/// `has_recovery_warning` are left at the trait's own defaults (`None`/
/// `false`) since this scenario never exercises a corrupt-data recovery.
#[derive(Default)]
struct FakeLayoutStore {
    saved: Mutex<LayoutSnapshot>,
}

impl LayoutStore for FakeLayoutStore {
    fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError> {
        Ok(self.saved.lock().unwrap().clone())
    }

    fn save(&self, snapshot: &LayoutSnapshot) -> Result<(), LayoutStoreError> {
        *self.saved.lock().unwrap() = snapshot.clone();
        Ok(())
    }
}

/// The minimal, non-visual QML controller driving both real bridges at
/// once — module doc's "Reusing two established idioms side by side"
/// section has the full rationale for the shared `maybeQuit()` gate.
const CONTROLLER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Item {
    id: root

    required property ImportWizardBridge importWizardBridge
    required property double connectionId
    required property DiagramLayoutController layoutController

    property bool importDone: false
    property bool diagramDone: false

    function maybeQuit() {
        if (root.importDone && root.diagramDone) {
            Qt.quit();
        }
    }

    Timer {
        interval: __TIMEOUT_MS__
        running: true
        onTriggered: Qt.quit()
    }

    Connections {
        target: root.importWizardBridge
        function onSchemasDiscovered(schemas) {
            // Mirrors end_to_end_smoke_integration.rs's own controller
            // exactly: deselects the real discovered set down to the
            // fixture's own established acme selection before starting
            // the import.
            var wanted = ["hr", "sales"];
            var selected = schemas.filter(function (name) {
                return wanted.indexOf(name) !== -1;
            });
            root.importWizardBridge.startImport(root.connectionId, selected);
        }
        function onSchemasBlocked() {
            root.importDone = true;
            root.maybeQuit();
        }
        function onSchemaDiscoveryFailed(messageKey, detail) {
            root.importDone = true;
            root.maybeQuit();
        }
        function onImportSucceeded(schemaCount, noticeCount, warningCount) {
            root.importDone = true;
            root.maybeQuit();
        }
        function onImportFailed(messageKey, detail) {
            root.importDone = true;
            root.maybeQuit();
        }
    }

    // The diagram flow: load_graph() already ran directly from Rust,
    // before exec() started. This timer waits for its queued
    // CxxQtThread completion to land, then commits a real table drag
    // through the real invokable, then waits for ITS own completion —
    // module doc's own "Reusing two established idioms" section.
    Timer {
        id: afterLoadTimer
        interval: __DRAG_STAGE_MS__
        running: true
        repeat: false
        onTriggered: {
            root.layoutController.commitTableDrag("hr.employees", 4321, 1234);
            afterCommitTimer.running = true;
        }
    }

    Timer {
        id: afterCommitTimer
        interval: __DRAG_STAGE_MS__
        running: false
        repeat: false
        onTriggered: {
            root.diagramDone = true;
            root.maybeQuit();
        }
    }

    Component.onCompleted: Qt.callLater(function () {
        root.importWizardBridge.discoverSchemas(root.connectionId);
    });
}
"#;

#[test]
fn importing_acme_arranging_a_real_diagram_and_reopening_through_the_layout_store_restores_the_exact_arrangement()
 {
    // SAFETY: mirrors `end_to_end_smoke_integration.rs`'s own identical
    // note — exactly one `#[test]` in this file, so exactly one process
    // runs it under `cargo-nextest`.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let (host, port, _container) = start_acme_container();

    // The real, fully-wired composition — every adapter, no fakes (module
    // doc's own "What this proves" section).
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

    // The real DiagramLayoutController triple, wired to the real
    // LayoutJobRunner already sitting on `bootstrap.composition` (task 18)
    // and a fake LayoutStore (module doc's own "LayoutStore port contract"
    // section) — the one real, shipped consumer of that store port.
    let mut table_model = DiagramTableModel::new();
    let mut connector_model = DiagramConnectorModel::new();
    let mut layout_controller = DiagramLayoutController::new();
    let store: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::default());

    layout_controller.pin_mut().configure(
        real_submitter(Arc::clone(&bootstrap.composition.layout_jobs)),
        table_model.pin_mut().qt_thread(),
        connector_model.pin_mut().qt_thread(),
    );
    layout_controller
        .pin_mut()
        .configure_layout_store(Arc::clone(&store));
    layout_controller
        .pin_mut()
        .load_graph(acme_hr_sales_layout_graph());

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
    initial_properties.insert(
        QString::from("layoutController"),
        app::qobject_variant::qobject_to_qvariant(layout_controller.pin_mut().upcast_pin()),
    );
    controller_engine_pin
        .as_mut()
        .set_initial_properties(&initial_properties);

    let controller_qml = CONTROLLER_QML
        .replace("__TIMEOUT_MS__", &CONTROLLER_TIMEOUT_MS.to_string())
        .replace("__DRAG_STAGE_MS__", &DRAG_STAGE_MS.to_string());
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
            &QUrl::from("file:///diagram_layout_app_smoke_controller.qml"),
        );
    }
    assert!(
        *loaded.lock().unwrap(),
        "the controller QML document failed to load -- see stderr above for the QML engine's \
         own diagnostic"
    );

    // Drives both real flows at once: the real import (discoverSchemas ->
    // startImport -> WorkspaceModel::set_model) and the real diagram
    // arrange (commitTableDrag over the real LayoutJobRunner) -- either
    // the real outcomes or the backstop timer call Qt.quit().
    bootstrap.app.pin_mut().exec();

    // --- "import reference DB -> diagrams in tabs": the real tabs half --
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

    // --- "arrange": the real drag genuinely reached LayoutHistory and the
    // --- retained arrangement, through the real LayoutJobRunner ---------
    let dragged_id = EntityId::new("hr.employees").unwrap();
    let after_drag = layout_controller.layout_snapshot().clone();
    let dragged_position = after_drag
        .position_of(&dragged_id)
        .expect("commitTableDrag must have recorded hr.employees in layout_snapshot")
        .clone();
    assert_eq!(
        dragged_position.position(),
        Position::new(4321.0, 1234.0),
        "the real drag's own final position must reach layout_snapshot exactly"
    );
    assert!(
        dragged_position.user_owned(),
        "a committed drag must mark its own node user-owned (spec.md: 'those positions become \
         user-owned')"
    );
    assert!(
        layout_controller.can_undo_layout(),
        "task 23's own wiring: a table move must be undoable through LayoutHistory, not just a \
         reset"
    );

    // --- "save": the real controller's own drag-produced snapshot,
    // --- flipped to Automatic mode too, reaches the real LayoutStore port
    // --- (module doc's own "LayoutStore port contract" section) ---------
    layout_controller.pin_mut().set_automatic_layout_mode(true);
    let saved_snapshot = layout_controller.layout_snapshot().clone();
    assert_eq!(saved_snapshot.layout_mode(), LayoutMode::Automatic);
    store
        .save(&saved_snapshot)
        .expect("saving through the real LayoutStore port must succeed");

    // --- "reopen, exact restore": a SECOND, freshly constructed
    // --- DiagramLayoutController, wired to the exact same store instance,
    // --- restores the saved snapshot through its own real
    // --- configure_layout_store call -- byte-identical, not merely
    // --- "some" positions ------------------------------------------------
    let mut reopened_controller = DiagramLayoutController::new();
    reopened_controller
        .pin_mut()
        .configure_layout_store(Arc::clone(&store));

    assert_eq!(
        reopened_controller.layout_snapshot(),
        &saved_snapshot,
        "reopening through the same LayoutStore must restore the exact position, userOwned \
         marker, and LayoutMode a real drag produced -- byte-identical, not merely present"
    );
    assert!(
        reopened_controller.is_automatic_layout_mode(),
        "the reopened controller's own isAutomaticLayoutMode qproperty must reflect the \
         restored LayoutMode, not just the raw snapshot"
    );
}
