//! Regression of the production composition seam, including real Qt queues,
//! layout jobs, editing, dirty state and disk persistence.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::layout_jobs::LayoutJobRunner;
use app::project_service::{ProjectService, WorkingProject};
use app::project_wiring::{ProjectServicePort, wire_confirmed_workspace};
use cxx_qt::Threading;
use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use pg_schema_core::editing::EditOperationService;
use pg_schema_core::layout::{LayoutSnapshot, NodePosition, Position};
use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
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

#[test]
fn production_edit_drag_undo_save_observe_one_paired_history() {
    // This integration binary owns one Qt application and one test.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }
    let mut app = QGuiApplication::new();
    let mut timer = QQmlApplicationEngine::new();
    timer.pin_mut().load_data(&QByteArray::from("import QtQuick\nTimer { interval: 20; running: true; repeat: true; onTriggered: Qt.quit() }"), &QUrl::from("file:///confirmed_timer.qml"));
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
    let table_id = EntityId::new("table_people").unwrap();
    let table = Table::new(
        table_id.clone(),
        ObjectName::new("people").unwrap(),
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
    );
    let schema = SchemaModel::new(
        EntityId::new("schema_hr").unwrap(),
        ObjectName::new("hr").unwrap(),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![table],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    let mut layout = LayoutSnapshot::new();
    layout.set_position(NodePosition::new(
        table_id.clone(),
        Position::new(50.0, 60.0),
        false,
    ));
    service.set_working(WorkingProject::new(
        vec![schema.clone()],
        vec![],
        layout.clone(),
    ));
    workspace
        .pin_mut()
        .set_model_with_layout(vec![schema.clone()], layout.clone());
    editor
        .pin_mut()
        .bind_service(EditOperationService::new(vec![schema], vec![]));
    project.pin_mut().notify_imported();
    let directory = tempfile::tempdir().unwrap();
    project
        .pin_mut()
        .save_as(&QString::from(directory.path().to_str().unwrap()), true);
    pump(&mut app, || !*project.busy());
    assert!(!project.dirty());
    // Exercise the real load path and its saved baseline.
    project
        .pin_mut()
        .load(&QString::from(directory.path().to_str().unwrap()));
    pump(&mut app, || !*project.busy());
    app.pin_mut().exec();
    assert!(!project.dirty());
    let baseline = state.current().unwrap();

    // A layout move alone -- with no model edit at all -- must already
    // make a freshly loaded project dirty, and undoing it back to the
    // loaded baseline must clear that dirty state again.
    workspace
        .pin_mut()
        .diagram_layout_controller_mut(0)
        .unwrap()
        .commit_table_drag(&QString::from(table_id.as_str()), 900.0, 900.0);
    app.pin_mut().exec();
    project.pin_mut().refresh_dirty();
    assert!(
        *project.dirty(),
        "a move alone, with no model edit, must mark the project dirty"
    );
    assert!(editor.pin_mut().undo());
    app.pin_mut().exec();
    project.pin_mut().refresh_dirty();
    assert!(
        !project.dirty(),
        "undoing the only pending change (the move) back to the saved baseline must clear dirty"
    );

    assert!(editor.pin_mut().load_schema(&QString::from("hr")));
    editor.pin_mut().set_name(QString::from("staff"));
    assert!(editor.pin_mut().confirm());
    app.pin_mut().exec();
    assert!(*project.dirty());
    let edited = state.current().unwrap();
    assert_eq!(edited.schemas[0].name().as_str(), "staff");
    workspace
        .pin_mut()
        .diagram_layout_controller_mut(0)
        .unwrap()
        .commit_table_drag(&QString::from(table_id.as_str()), 300.0, 400.0);
    app.pin_mut().exec();
    assert_ne!(state.current().unwrap().layout, edited.layout);
    assert!(editor.pin_mut().undo());
    assert_eq!(state.current().unwrap().layout, edited.layout);
    assert_eq!(state.current().unwrap().schemas, edited.schemas);
    assert!(editor.pin_mut().undo());
    assert_eq!(state.current().unwrap().layout, baseline.layout);
    assert_eq!(state.current().unwrap().schemas, baseline.schemas);
    app.pin_mut().exec();
    project.pin_mut().refresh_dirty();
    assert!(!project.dirty());
    assert!(editor.pin_mut().redo());
    // `redo()`'s own confirmed_workspace branch fires-and-lets-the-observer-
    // propagate (`crates/ui/src/edit_session_bridge.rs`'s own doc on
    // `undo()`/`redo()` — a stage-2 cascade finding on step 1: a stray
    // synchronous local refresh used to make one logical redo drive two
    // editor refreshes), so the editor's own retained model only reflects
    // this redo after the queued `refresh_confirmed_workspace` lands.
    app.pin_mut().exec();
    project.pin_mut().save();
    // A later confirmed edit must not become clean when this save completes.
    assert!(editor.pin_mut().load_schema(&QString::from("staff")));
    editor.pin_mut().set_name(QString::from("latest"));
    assert!(editor.pin_mut().confirm());
    pump(&mut app, || !*project.busy());
    assert!(*project.dirty());
    let disk = adapter_fs::load_project(directory.path()).unwrap();
    assert_eq!(disk.schemas()[0].name().as_str(), "staff");
    assert!(editor.pin_mut().undo());
    project.pin_mut().refresh_dirty();
    assert!(!project.dirty());

    // A confirmed deletion removes the layout entry from the save snapshot.
    app.pin_mut().exec();
    assert!(editor.pin_mut().analyze_delete(
        &QString::from("table"),
        &QString::from("staff"),
        &QString::from("people"),
        &QString::default()
    ));
    assert!(editor.pin_mut().confirm_delete());
    assert!(
        state
            .current()
            .unwrap()
            .layout
            .position_of(&table_id)
            .is_none()
    );
    assert!(editor.pin_mut().undo());
    app.pin_mut().exec();
    assert!(
        state
            .current()
            .unwrap()
            .layout
            .position_of(&table_id)
            .is_some()
    );

    // Reset is another chronological paired snapshot, including global undo.
    workspace
        .pin_mut()
        .diagram_layout_controller_mut(0)
        .unwrap()
        .commit_table_drag(&QString::from(table_id.as_str()), 700.0, 800.0);
    app.pin_mut().exec();
    let moved = state.current().unwrap();
    workspace
        .pin_mut()
        .diagram_layout_controller_mut(0)
        .unwrap()
        .reset_layout();
    pump(&mut app, || {
        state.current().unwrap().version != moved.version
    });
    assert_ne!(state.current().unwrap().layout, moved.layout);
    undo.pin_mut().undo();
    assert_eq!(state.current().unwrap().layout, moved.layout);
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
