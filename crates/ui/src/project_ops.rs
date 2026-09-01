//! Crate-boundary seam for project save/load and recent-projects
//! (`specs/project-save-load/tasks.md` task 14).
//!
//! [`ProjectService`](none) and [`RecentProjects`] live in `crates/app`.
//! This crate cannot name those types (Cargo cycle: `app` already depends
//! on `ui`). The same closure/trait-object fork
//! [`crate::diagram_canvas_state::LayoutJobSubmitter`] already established
//! for `LayoutJobRunner` applies here: this module owns the *shape* the
//! `ProjectBridge` QObject calls, and `crates/app` wraps its real service
//! and recents helper into that shape at the composition root.
//!
//! Outcomes carry i18n message keys, never pre-rendered user text
//! (`docs/standards/logging-errors.md`). Mapping from `app`'s typed
//! `ProjectSaveError`/`ProjectLoadError` happens in `app`, so this crate
//! never depends on those enums.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, SchemaModel};
use pg_schema_core::ports::CancellationHandle;
use pg_schema_core::workspace_state::WorkspaceState;

/// One recent-projects row the UI can render: the persisted path plus the
/// live filesystem flag (`specs/project-save-load/spec.md`: missing/moved
/// directories stay listed and are flagged).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub missing: bool,
}

/// Result of a save / save-as the UI can act on without naming `app` types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectSaveOutcome {
    Saved,
    /// First-time save: open the save-as dialog.
    SaveAsRequired,
    /// Save-as onto a non-empty directory: show a confirm prompt and retry
    /// with `confirmed: true`.
    ConfirmationRequired {
        path: PathBuf,
    },
    Failed {
        message_key: &'static str,
        detail: String,
    },
}

/// Result of a load the UI can act on without naming `app` types.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectLoadOutcome {
    Loaded {
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        layout: LayoutSnapshot,
    },
    Failed {
        message_key: &'static str,
        detail: String,
    },
}

/// Save / save-as / load / dirty / working-state port the bridge invokes.
pub trait ProjectPort: Send + Sync {
    fn save(
        &self,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
    ) -> Box<dyn CancellationHandle>;

    fn save_as(
        &self,
        target: PathBuf,
        confirmed: bool,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
    ) -> Box<dyn CancellationHandle>;

    fn load(
        &self,
        path: PathBuf,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectLoadOutcome) + Send>,
    ) -> Box<dyn CancellationHandle>;

    fn is_dirty(&self, current: &WorkspaceState) -> bool;

    fn has_directory(&self) -> bool;

    fn directory(&self) -> Option<PathBuf>;

    fn set_working(
        &self,
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        layout: LayoutSnapshot,
    );

    fn replace_layout(&self, layout: LayoutSnapshot);

    fn mark_saved(&self, workspace: &WorkspaceState);

    fn clear(&self);
}

/// Called from [`crate::import_wizard`] after a successful import so
/// [`ProjectPort::set_working`] receives the real schemas and extensions
/// (layout starts empty — the diagram controllers compute placement
/// after `WorkspaceModel::set_model`).
pub type ImportedProjectSink = Arc<dyn Fn(Vec<SchemaModel>, Vec<Extension>) + Send + Sync>;

/// Recent-projects port the bridge invokes.
pub trait RecentsPort: Send + Sync {
    fn list(&self) -> Vec<RecentEntry>;

    fn record(&self, path: &Path) -> Result<(), &'static str>;

    fn remove(&self, path: &Path) -> Result<(), &'static str>;

    fn has_recovery_warning(&self) -> bool;

    fn take_recovery_warning(&self) -> Option<String>;
}

/// Message keys for every project-service failure the UI can show.
/// Folded into [`crate::i18n::error_mapping::all_message_keys`] so the
/// completeness gate sees keys that only ever reach `tr(...)` through a
/// variable (the same option-(a) plug-in that module already documents).
pub const PROJECT_ERROR_KEYS: &[&str] = &[
    "error-project-no-working-project",
    "error-project-inspect-target",
    "error-project-unsafe-schema-name",
    "error-project-write-create-dir",
    "error-project-write-temp",
    "error-project-write-fsync",
    "error-project-write-rename",
    "error-project-load-read",
    "error-project-load-validate",
    "error-project-load-semantic",
    "error-project-recent-update-failed",
    "error-project-missing-directory",
];

/// Shared no-op handle for in-memory / test ports: nothing is in flight.
pub struct NoopCancellationHandle;

impl CancellationHandle for NoopCancellationHandle {
    fn cancel(&self) {}

    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Completes `on_complete` immediately with `outcome`. Used by
/// [`InMemoryProject`] and by `app`'s own synchronous-refusal wrapper
/// so a caller never has to special-case a sync `Result`.
pub fn complete_save_now(
    outcome: ProjectSaveOutcome,
    on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
) -> Box<dyn CancellationHandle> {
    on_complete(outcome);
    Box::new(NoopCancellationHandle)
}

/// See [`complete_save_now`].
pub fn complete_load_now(
    outcome: ProjectLoadOutcome,
    on_complete: Box<dyn FnOnce(ProjectLoadOutcome) + Send>,
) -> Box<dyn CancellationHandle> {
    on_complete(outcome);
    Box::new(NoopCancellationHandle)
}

/// Controllable in-memory double of both ports — the QML tests and this
/// module's own unit tests drive the bridge through this, never through
/// `crates/app`. Production wiring lives in `app::project_wiring`.
#[derive(Clone, Default)]
pub struct InMemoryProject {
    inner: Arc<std::sync::Mutex<InMemoryProjectInner>>,
}

#[derive(Default)]
struct InMemoryProjectInner {
    dirty: bool,
    has_directory: bool,
    has_working: bool,
    save_outcome: Option<ProjectSaveOutcome>,
    load_outcome: Option<ProjectLoadOutcome>,
    last_save_as_path: Option<PathBuf>,
    last_save_as_confirmed: Option<bool>,
    last_load_path: Option<PathBuf>,
    directory: Option<PathBuf>,
    recents: Vec<RecentEntry>,
    recovery_warning: Option<String>,
    recorded: Vec<PathBuf>,
    layout: LayoutSnapshot,
}

impl InMemoryProject {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn project_port(&self) -> Arc<dyn ProjectPort> {
        Arc::new(self.clone())
    }

    pub fn recents_port(&self) -> Arc<dyn RecentsPort> {
        Arc::new(self.clone())
    }

    pub fn set_dirty(&self, dirty: bool) {
        self.lock().dirty = dirty;
    }

    pub fn set_has_directory(&self, has_directory: bool) {
        self.lock().has_directory = has_directory;
    }

    pub fn set_has_working(&self, has_working: bool) {
        self.lock().has_working = has_working;
    }

    pub fn set_save_outcome(&self, outcome: ProjectSaveOutcome) {
        self.lock().save_outcome = Some(outcome);
    }

    pub fn set_load_outcome(&self, outcome: ProjectLoadOutcome) {
        self.lock().load_outcome = Some(outcome);
    }

    pub fn set_recents(&self, recents: Vec<RecentEntry>) {
        self.lock().recents = recents;
    }

    pub fn set_recovery_warning(&self, warning: Option<String>) {
        self.lock().recovery_warning = warning;
    }

    pub fn last_save_as_path(&self) -> Option<PathBuf> {
        self.lock().last_save_as_path.clone()
    }

    pub fn last_save_as_confirmed(&self) -> Option<bool> {
        self.lock().last_save_as_confirmed
    }

    pub fn last_load_path(&self) -> Option<PathBuf> {
        self.lock().last_load_path.clone()
    }

    pub fn recorded_paths(&self) -> Vec<PathBuf> {
        self.lock().recorded.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, InMemoryProjectInner> {
        self.inner.lock().expect("in-memory project mutex poisoned")
    }
}

impl ProjectPort for InMemoryProject {
    fn save(
        &self,
        _workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
    ) -> Box<dyn CancellationHandle> {
        let outcome = {
            let inner = self.lock();
            if !inner.has_working {
                ProjectSaveOutcome::Failed {
                    message_key: "error-project-no-working-project",
                    detail: "no working project".to_string(),
                }
            } else if !inner.has_directory {
                ProjectSaveOutcome::SaveAsRequired
            } else {
                inner
                    .save_outcome
                    .clone()
                    .unwrap_or(ProjectSaveOutcome::Saved)
            }
        };
        if matches!(outcome, ProjectSaveOutcome::Saved) {
            self.lock().dirty = false;
        }
        complete_save_now(outcome, on_complete)
    }

    fn save_as(
        &self,
        target: PathBuf,
        confirmed: bool,
        _workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectSaveOutcome) + Send>,
    ) -> Box<dyn CancellationHandle> {
        {
            let mut inner = self.lock();
            inner.last_save_as_path = Some(target.clone());
            inner.last_save_as_confirmed = Some(confirmed);
        }
        let outcome = {
            let inner = self.lock();
            if !inner.has_working {
                ProjectSaveOutcome::Failed {
                    message_key: "error-project-no-working-project",
                    detail: "no working project".to_string(),
                }
            } else {
                inner
                    .save_outcome
                    .clone()
                    .unwrap_or(ProjectSaveOutcome::Saved)
            }
        };
        if matches!(outcome, ProjectSaveOutcome::Saved) {
            let mut inner = self.lock();
            inner.dirty = false;
            inner.has_directory = true;
            inner.directory = Some(target);
        }
        complete_save_now(outcome, on_complete)
    }

    fn load(
        &self,
        path: PathBuf,
        _workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(ProjectLoadOutcome) + Send>,
    ) -> Box<dyn CancellationHandle> {
        self.lock().last_load_path = Some(path);
        let outcome =
            self.lock()
                .load_outcome
                .clone()
                .unwrap_or_else(|| ProjectLoadOutcome::Loaded {
                    schemas: Vec::new(),
                    extensions: Vec::new(),
                    layout: LayoutSnapshot::new(),
                });
        if matches!(outcome, ProjectLoadOutcome::Loaded { .. }) {
            let mut inner = self.lock();
            inner.dirty = false;
            inner.has_directory = true;
            inner.has_working = true;
            inner.directory = inner.last_load_path.clone();
        }
        complete_load_now(outcome, on_complete)
    }

    fn is_dirty(&self, _current: &WorkspaceState) -> bool {
        self.lock().dirty
    }

    fn has_directory(&self) -> bool {
        self.lock().has_directory
    }

    fn directory(&self) -> Option<PathBuf> {
        self.lock().directory.clone()
    }

    fn set_working(
        &self,
        _schemas: Vec<SchemaModel>,
        _extensions: Vec<Extension>,
        layout: LayoutSnapshot,
    ) {
        let mut inner = self.lock();
        inner.has_working = true;
        inner.dirty = true;
        inner.layout = layout;
    }

    fn replace_layout(&self, layout: LayoutSnapshot) {
        self.lock().layout = layout;
    }

    fn mark_saved(&self, _workspace: &WorkspaceState) {
        self.lock().dirty = false;
    }

    fn clear(&self) {
        let mut inner = self.lock();
        inner.has_working = false;
        inner.has_directory = false;
        inner.directory = None;
        inner.dirty = false;
    }
}

impl RecentsPort for InMemoryProject {
    fn list(&self) -> Vec<RecentEntry> {
        self.lock().recents.clone()
    }

    fn record(&self, path: &Path) -> Result<(), &'static str> {
        let mut inner = self.lock();
        inner.recorded.push(path.to_path_buf());
        inner.recents.retain(|entry| entry.path != path);
        inner.recents.insert(
            0,
            RecentEntry {
                path: path.to_path_buf(),
                missing: !path.is_dir(),
            },
        );
        Ok(())
    }

    fn remove(&self, path: &Path) -> Result<(), &'static str> {
        self.lock().recents.retain(|entry| entry.path != path);
        Ok(())
    }

    fn has_recovery_warning(&self) -> bool {
        self.lock().recovery_warning.is_some()
    }

    fn take_recovery_warning(&self) -> Option<String> {
        self.lock().recovery_warning.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_time_save_is_save_as_required() {
        let project = InMemoryProject::new();
        project.set_has_working(true);
        let (tx, rx) = std::sync::mpsc::channel();

        let _handle = project.save(
            WorkspaceState::new(),
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(rx.recv().unwrap(), ProjectSaveOutcome::SaveAsRequired);
    }

    #[test]
    fn save_as_confirmation_required_is_surfaced_without_marking_clean() {
        let project = InMemoryProject::new();
        project.set_has_working(true);
        project.set_dirty(true);
        project.set_save_outcome(ProjectSaveOutcome::ConfirmationRequired {
            path: PathBuf::from("/tmp/existing"),
        });
        let (tx, rx) = std::sync::mpsc::channel();

        let _handle = project.save_as(
            PathBuf::from("/tmp/existing"),
            false,
            WorkspaceState::new(),
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert!(matches!(
            rx.recv().unwrap(),
            ProjectSaveOutcome::ConfirmationRequired { .. }
        ));
        assert!(
            project.is_dirty(&WorkspaceState::new()),
            "a refused save-as must leave the workspace dirty"
        );
        assert_eq!(project.last_save_as_confirmed(), Some(false));
    }

    #[test]
    fn a_successful_save_as_clears_dirty_and_records_the_directory() {
        let project = InMemoryProject::new();
        project.set_has_working(true);
        project.set_dirty(true);
        let (tx, rx) = std::sync::mpsc::channel();

        let _handle = project.save_as(
            PathBuf::from("/tmp/new-project"),
            false,
            WorkspaceState::new(),
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        assert_eq!(rx.recv().unwrap(), ProjectSaveOutcome::Saved);
        assert!(!project.is_dirty(&WorkspaceState::new()));
        assert!(project.has_directory());
    }

    #[test]
    fn recording_a_path_moves_it_to_the_front_of_recents() {
        let project = InMemoryProject::new();
        project.set_recents(vec![RecentEntry {
            path: PathBuf::from("/old"),
            missing: false,
        }]);

        project.record(Path::new("/new")).unwrap();

        let listed = project.list();
        assert_eq!(listed[0].path, PathBuf::from("/new"));
        assert_eq!(listed[1].path, PathBuf::from("/old"));
    }

    #[test]
    fn take_recovery_warning_is_one_shot() {
        let project = InMemoryProject::new();
        project.set_recovery_warning(Some("corrupt".to_string()));

        assert!(project.has_recovery_warning());
        assert_eq!(project.take_recovery_warning().as_deref(), Some("corrupt"));
        assert!(!project.has_recovery_warning());
        assert_eq!(project.take_recovery_warning(), None);
    }

    #[test]
    fn project_error_keys_are_the_stable_catalog_set() {
        assert_eq!(PROJECT_ERROR_KEYS.len(), 12);
        assert!(PROJECT_ERROR_KEYS.contains(&"error-project-no-working-project"));
        assert!(PROJECT_ERROR_KEYS.contains(&"error-project-load-validate"));
    }
}
