//! Wraps [`crate::project_service::ProjectService`] and
//! [`crate::recent_projects::RecentProjects`] into the `ui` crate-boundary
//! ports (`ui::project_ops`) so [`ui::project_bridge`] never names this
//! crate (Cargo cycle). Error variants are mapped to catalog keys here —
//! typed parameters stay on the `thiserror` enums; the UI only ever sees
//! a key plus a detail the UI interpolates into the catalog
//! (`docs/standards/logging-errors.md`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use adapter_fs::{LoadProjectError, SaveProjectError};
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, SchemaModel};
use pg_schema_core::ports::CancellationHandle;
use pg_schema_core::workspace_state::WorkspaceState;
use ui::project_ops::{
    ProjectLoadOutcome, ProjectPort, ProjectSaveOutcome, RecentEntry, RecentsPort,
};

use crate::project_service::{ProjectLoadError, ProjectSaveError, ProjectService, WorkingProject};
use crate::recent_projects::RecentProjects;

/// Wires the authoritative snapshot to the real editor, workspace and save service.
pub fn wire_confirmed_workspace(
    service: &ProjectService,
    mut editor: std::pin::Pin<&mut ui::edit_session_bridge::qobject::EditSessionBridge>,
    mut workspace: std::pin::Pin<&mut ui::workspace_model::qobject::WorkspaceModel>,
    mut project: std::pin::Pin<&mut ui::project_bridge::qobject::ProjectBridge>,
    mut undo: std::pin::Pin<&mut ui::undo_bridge::qobject::UndoHistoryBridge>,
) -> ui::confirmed_workspace::ConfirmedWorkspace {
    use cxx_qt::Threading;
    let state = ui::confirmed_workspace::ConfirmedWorkspace::default();
    service.configure_confirmed_workspace(state.clone());
    editor.as_mut().configure_confirmed_workspace(state.clone());
    workspace
        .as_mut()
        .configure_confirmed_workspace(state.clone());
    project
        .as_mut()
        .configure_confirmed_workspace(state.clone());
    undo.as_mut().configure_confirmed_workspace(state.clone());
    let binder_thread = editor.as_mut().qt_thread();
    workspace
        .as_mut()
        .configure_edit_session_binder(Arc::new(move |_, _| {
            let _ = binder_thread.queue(move |session| session.refresh_confirmed_workspace(true));
        }));
    editor
        .as_mut()
        .configure_workspace(workspace.as_mut().qt_thread());
    let editor_thread = editor.qt_thread();
    let workspace_thread = workspace.qt_thread();
    let project_thread = project.qt_thread();
    let undo_thread = undo.qt_thread();
    state.observe(Arc::new(move |restore| {
        let _ = editor_thread.queue(move |editor| editor.refresh_confirmed_workspace(restore));
        if restore {
            let _ = workspace_thread.queue(|workspace| workspace.restore_confirmed_workspace());
        }
        let _ = project_thread.queue(|project| project.refresh_dirty());
        let _ = undo_thread.queue(|undo| undo.refresh_confirmed_workspace());
    }));
    state
}

/// [`ProjectPort`] over a real [`ProjectService`].
pub struct ProjectServicePort {
    service: Arc<ProjectService>,
}

impl ProjectServicePort {
    pub fn new(service: Arc<ProjectService>) -> Self {
        Self { service }
    }
}

impl ProjectPort for ProjectServicePort {
    fn save(
        &self,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
    ) -> Box<dyn CancellationHandle> {
        self.service.save(
            workspace,
            Box::new(move |result| on_complete(map_save_result(result))),
        )
    }

    fn save_as(
        &self,
        target: PathBuf,
        confirmed: bool,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
    ) -> Box<dyn CancellationHandle> {
        self.service.save_as(
            target,
            confirmed,
            workspace,
            Box::new(move |result| on_complete(map_save_result(result))),
        )
    }

    fn load(
        &self,
        path: PathBuf,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectLoadOutcome) + Send>,
    ) -> Box<dyn CancellationHandle> {
        self.service.load(
            path,
            workspace,
            Box::new(move |result| on_complete(map_load_result(result))),
        )
    }

    fn is_dirty(&self, current: &WorkspaceState) -> bool {
        self.service.is_dirty(current)
    }

    fn has_directory(&self) -> bool {
        self.service.directory().is_some()
    }

    fn directory(&self) -> Option<PathBuf> {
        self.service.directory()
    }

    fn set_working(
        &self,
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        layout: LayoutSnapshot,
    ) {
        self.service
            .set_working(WorkingProject::new(schemas, extensions, layout));
    }

    fn replace_layout(&self, layout: LayoutSnapshot) {
        self.service.replace_layout(layout);
    }

    fn mark_saved(&self, workspace: &WorkspaceState) {
        self.service.mark_saved(workspace);
    }

    fn clear(&self) {
        self.service.clear();
    }
}

/// [`RecentsPort`] over a real [`RecentProjects`].
pub struct RecentProjectsPort {
    recents: Arc<RecentProjects>,
}

impl RecentProjectsPort {
    pub fn new(recents: Arc<RecentProjects>) -> Self {
        Self { recents }
    }
}

impl RecentsPort for RecentProjectsPort {
    fn list(&self) -> Vec<RecentEntry> {
        match self.recents.list() {
            Ok(entries) => entries
                .into_iter()
                .map(|entry| RecentEntry {
                    path: entry.path().to_path_buf(),
                    missing: entry.is_missing(),
                })
                .collect(),
            Err(error) => {
                tracing::error!(%error, "failed to list recent projects");
                Vec::new()
            }
        }
    }

    fn record(&self, path: &Path) -> Result<(), &'static str> {
        self.recents.record(path).map_err(|error| {
            tracing::error!(%error, path = %path.display(), "failed to record a recent project");
            "error-project-recent-update-failed"
        })
    }

    fn remove(&self, path: &Path) -> Result<(), &'static str> {
        self.recents.remove(path).map_err(|error| {
            tracing::error!(%error, path = %path.display(), "failed to remove a recent project");
            "error-project-recent-update-failed"
        })
    }

    fn has_recovery_warning(&self) -> bool {
        self.recents.has_recovery_warning()
    }

    fn take_recovery_warning(&self) -> Option<String> {
        self.recents.take_recovery_warning()
    }
}

fn map_save_result(result: Result<(), ProjectSaveError>) -> ProjectSaveOutcome {
    match result {
        Ok(()) => ProjectSaveOutcome::Saved,
        Err(ProjectSaveError::SaveAsRequired) => ProjectSaveOutcome::SaveAsRequired,
        Err(ProjectSaveError::ConfirmationRequired { path }) => {
            ProjectSaveOutcome::ConfirmationRequired { path }
        }
        Err(ProjectSaveError::NoWorkingProject) => ProjectSaveOutcome::Failed {
            message_key: "error-project-no-working-project",
            detail: "no working project".to_string(),
        },
        Err(ProjectSaveError::InspectTarget { path, source }) => ProjectSaveOutcome::Failed {
            message_key: "error-project-inspect-target",
            detail: format!("{}: {source}", path.display()),
        },
        Err(ProjectSaveError::UnsafeSchemaName(error)) => ProjectSaveOutcome::Failed {
            message_key: "error-project-unsafe-schema-name",
            detail: error.to_string(),
        },
        Err(ProjectSaveError::Write(error)) => map_write_error(error),
    }
}

fn map_write_error(error: SaveProjectError) -> ProjectSaveOutcome {
    let (message_key, detail) = match &error {
        SaveProjectError::CreateDir { path, source } => (
            "error-project-write-create-dir",
            format!("{}: {source}", path.display()),
        ),
        SaveProjectError::WriteTemp { path, source } => (
            "error-project-write-temp",
            format!("{}: {source}", path.display()),
        ),
        SaveProjectError::Fsync { path, source } => (
            "error-project-write-fsync",
            format!("{}: {source}", path.display()),
        ),
        SaveProjectError::Rename { from, to, source } => (
            "error-project-write-rename",
            format!("{} -> {}: {source}", from.display(), to.display()),
        ),
    };
    ProjectSaveOutcome::Failed {
        message_key,
        detail,
    }
}

fn map_load_result(
    result: Result<pg_schema_core::project::LoadedProject, ProjectLoadError>,
) -> ProjectLoadOutcome {
    match result {
        Ok(loaded) => ProjectLoadOutcome::Loaded {
            schemas: loaded.schemas().to_vec(),
            extensions: loaded.extensions().to_vec(),
            layout: loaded.layout().clone(),
        },
        Err(ProjectLoadError::Read(error)) => map_read_error(error),
    }
}

fn map_read_error(error: LoadProjectError) -> ProjectLoadOutcome {
    let (message_key, detail) = match &error {
        LoadProjectError::ReadFile { path, source } => (
            "error-project-load-read",
            format!("{}: {source}", path.display()),
        ),
        LoadProjectError::Validate(inner) => ("error-project-load-validate", inner.to_string()),
        LoadProjectError::Semantic(inner) => ("error-project-load-semantic", inner.to_string()),
    };
    ProjectLoadOutcome::Failed {
        message_key,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::layout::LayoutSnapshot;
    use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};

    fn small_working() -> WorkingProject {
        WorkingProject::new(
            vec![SchemaModel::new(
                EntityId::new("sch_hr").unwrap(),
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
            )],
            vec![],
            LayoutSnapshot::new(),
        )
    }

    #[test]
    fn first_time_save_maps_to_save_as_required() {
        let service = Arc::new(ProjectService::new().unwrap());
        service.set_working(small_working());
        let port = ProjectServicePort::new(service);
        let (tx, rx) = std::sync::mpsc::channel();

        let _handle = port.save(
            WorkspaceState::new(),
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
            ProjectSaveOutcome::SaveAsRequired
        );
    }

    #[test]
    fn confirmed_edit_is_saved_by_the_real_project_service() {
        use cxx_qt_lib::QString;
        use pg_schema_core::editing::EditOperationService;
        use ui::edit_session_bridge::qobject::EditSessionBridge;

        let service = Arc::new(ProjectService::new().unwrap());
        let original = small_working();
        service.set_working(original.clone());
        let mut editor = EditSessionBridge::new();
        let mut workspace = ui::workspace_model::qobject::WorkspaceModel::new();
        let mut project = ui::project_bridge::qobject::ProjectBridge::new();
        let mut undo = ui::undo_bridge::qobject::UndoHistoryBridge::new();
        let state = wire_confirmed_workspace(
            &service,
            editor.pin_mut(),
            workspace.pin_mut(),
            project.pin_mut(),
            undo.pin_mut(),
        );
        state.install(
            original.schemas().to_vec(),
            original.extensions().to_vec(),
            original.layout().clone(),
        );
        editor.pin_mut().bind_service(EditOperationService::new(
            original.schemas().to_vec(),
            original.extensions().to_vec(),
        ));
        assert!(editor.pin_mut().load_schema(&QString::from("hr")));
        editor.pin_mut().set_name(QString::from("people"));
        assert!(editor.pin_mut().confirm());
        let target = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _handle = service.save_as(
            target.path().to_path_buf(),
            true,
            WorkspaceState::new(),
            Box::new(move |result| tx.send(result).unwrap()),
        );
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _handle = service.load(
            target.path().to_path_buf(),
            WorkspaceState::new(),
            Box::new(move |result| tx.send(result).unwrap()),
        );
        let reopened = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(reopened.schemas()[0].name().as_str(), "people");
    }
}
