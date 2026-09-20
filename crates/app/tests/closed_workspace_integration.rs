//! Closing a real composed workspace invalidates its model and both undo entry points.

use std::sync::{Arc, Mutex};

use app::project_service::{ProjectService, WorkingProject};
use app::project_wiring::{ProjectServicePort, wire_confirmed_workspace};
use cxx_qt::Threading;
use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use pg_schema_core::editing::EditOperationService;
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
use pg_schema_core::workspace_state::WorkspaceState;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::project_ops::InMemoryProject;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

#[test]
fn closing_clears_confirmed_state_and_cannot_be_undone_into_a_phantom_project() {
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }
    let mut app = QGuiApplication::new();
    let mut timer = QQmlApplicationEngine::new();
    timer.pin_mut().load_data(
        &QByteArray::from("import QtQuick\nTimer { interval: 20; running: true; repeat: true; onTriggered: Qt.quit() }"),
        &QUrl::from("file:///closed_workspace_timer.qml"),
    );
    let service = Arc::new(ProjectService::new().unwrap());
    let mut workspace = WorkspaceModel::new();
    let mut editor = EditSessionBridge::new();
    let mut project = ProjectBridge::new();
    let mut undo = UndoHistoryBridge::new();
    project.pin_mut().configure(
        Arc::new(ProjectServicePort::new(service.clone())),
        InMemoryProject::new().recents_port(),
        Arc::new(Mutex::new(WorkspaceState::new())),
        workspace.pin_mut().qt_thread(),
    );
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
    workspace.pin_mut().set_model(vec![schema.clone()]);
    editor
        .pin_mut()
        .bind_service(EditOperationService::new(vec![schema], vec![]));
    project.pin_mut().notify_imported();
    app.pin_mut().exec();
    assert!(editor.pin_mut().load_schema(&QString::from("hr")));
    editor.pin_mut().set_name(QString::from("staff"));
    assert!(editor.pin_mut().confirm());
    app.pin_mut().exec();
    assert!(state.can_undo());
    let pending = state.guard();

    project.pin_mut().close_project();
    app.pin_mut().exec();
    assert!(
        state.current().is_none(),
        "close must release the confirmed snapshot"
    );
    assert!(
        !pending.is_current(),
        "queued work from the closed project must be stale"
    );
    assert!(!editor.pin_mut().undo());
    undo.pin_mut().undo();
    app.pin_mut().exec();
    assert!(!state.can_undo());
    assert!(!state.can_redo());
    assert!(!editor.can_undo());
    assert!(!undo.can_undo());
    assert!(!workspace.has_model());
    assert!(
        workspace.schema_names().is_empty(),
        "no schema tabs may survive project close"
    );
    assert!(!project.has_project());
    assert!(!project.dirty());
    assert!(service.working().is_none());
    assert!(!editor.pin_mut().load_schema(&QString::from("staff")));
}
