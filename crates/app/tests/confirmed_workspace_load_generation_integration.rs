//! Regression of the production composition seam, including real Qt queues,
//! layout jobs, editing, dirty state and disk persistence.
//!
//! Split from `confirmed_workspace_integration.rs` (R3, the code-quality
//! repair cycle's own regression): each of this crate's own integration
//! test files already owns exactly one `#[test]` constructing exactly one
//! `QGuiApplication` (`closed_workspace_integration.rs`,
//! `cold_start_integration.rs`, `end_to_end_smoke_integration.rs`, …) —
//! `confirmed_workspace_integration.rs` briefly carried two, which is
//! harmless under `cargo nextest run` (its own per-test process isolation)
//! but crashes under plain `cargo test`, whose default in-process test
//! runner can run this file's two `#[test]`s concurrently on separate
//! threads, and `QGuiApplication` tolerates neither two live instances nor
//! use off the thread that constructed it. One test per file — Rust's own
//! `tests/*.rs` convention, already how every sibling file here behaves —
//! restores that guarantee for both runners with no new mechanism: each
//! file is already its own separate test binary and its own separate
//! process under `cargo test` too, so a single `#[test]` per file can never
//! race a `QGuiApplication` against a sibling in the same process again.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::layout_jobs::LayoutJobRunner;
use app::project_service::{ProjectService, WorkingProject};
use app::project_wiring::{ProjectServicePort, wire_confirmed_workspace};
use cxx_qt::Threading;
use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
use pg_schema_core::workspace_state::WorkspaceState;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::project_ops::InMemoryProject;
use ui::workspace_model::qobject::WorkspaceModel;

fn pump(app: &mut cxx::UniquePtr<QGuiApplication>, predicate: impl Fn() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "Qt operation timed out"
        );
        app.pin_mut().exec();
    }
}

/// A project load must install into the shared `ConfirmedWorkspace` from
/// exactly one site. `ProjectService::load`'s own background-job
/// completion already installs the freshly loaded baseline (under the
/// service's own generation gate) before handing the result to
/// `ProjectBridge`'s Qt-thread completion closure — that closure must not
/// install a second time. `ConfirmedWorkspace::install` is the only site
/// that bumps `generation()`, so a load that installs twice is visible as
/// two generation bumps instead of one.
#[test]
fn a_project_load_installs_into_the_confirmed_workspace_exactly_once() {
    // This integration binary owns one Qt application and one test (this
    // file's own module doc: R3).
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }
    let mut app = QGuiApplication::new();
    let mut timer = QQmlApplicationEngine::new();
    timer.pin_mut().load_data(&QByteArray::from("import QtQuick\nTimer { interval: 20; running: true; repeat: true; onTriggered: Qt.quit() }"), &QUrl::from("file:///confirmed_double_install_timer.qml"));
    let service = Arc::new(ProjectService::new().unwrap());
    let mut workspace = WorkspaceModel::new();
    let jobs = Arc::new(LayoutJobRunner::new().unwrap());
    workspace
        .pin_mut()
        .configure_diagram_layout(Arc::new(move |compute, done| jobs.submit(compute, done)));
    let mut editor = EditSessionBridge::new();
    let mut project = ProjectBridge::new();
    project.pin_mut().configure(
        Arc::new(ProjectServicePort::new(service.clone())),
        InMemoryProject::new().recents_port(),
        Arc::new(Mutex::new(WorkspaceState::new())),
        workspace.pin_mut().qt_thread(),
    );
    let mut undo = ui::undo_bridge::qobject::UndoHistoryBridge::new();
    let state = wire_confirmed_workspace(
        &service,
        editor.pin_mut(),
        workspace.pin_mut(),
        project.pin_mut(),
        undo.pin_mut(),
    );
    let schema = SchemaModel::new(
        EntityId::new("schema_hr").unwrap(),
        ObjectName::new("hr").unwrap(),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    service.set_working(WorkingProject::new(
        vec![schema.clone()],
        vec![],
        LayoutSnapshot::new(),
    ));
    workspace.pin_mut().set_model(vec![schema]);
    project.pin_mut().notify_imported();
    let directory = tempfile::tempdir().unwrap();
    project
        .pin_mut()
        .save_as(&QString::from(directory.path().to_str().unwrap()), true);
    pump(&mut app, || !*project.busy());

    let before = state.generation();
    project
        .pin_mut()
        .load(&QString::from(directory.path().to_str().unwrap()));
    pump(&mut app, || !*project.busy());
    app.pin_mut().exec();

    assert_eq!(
        state.generation(),
        before + 1,
        "a single load must install into the confirmed workspace exactly once, not twice"
    );
}
