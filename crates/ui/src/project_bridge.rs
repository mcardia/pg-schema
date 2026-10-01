//! The `cxx-qt` bridge for project save/load and recent projects
//! (`specs/project-save-load/tasks.md` task 14): native-dialog outcomes,
//! dirty-state, close-project, and the recent-projects list. See
//! [`crate::project_ops`] for the crate-boundary seam — this file only
//! converts boundary types and marshals background completions onto the
//! Qt thread, exactly like
//! [`crate::import_wizard::qobject::ImportWizardBridge`].
//!
//! ## Thread marshaling
//!
//! `save` / `saveAs` / `load` are fire-and-forget. Every completion
//! closure is built around a `CxxQtThread` obtained *before* the call,
//! and does nothing off the Qt thread but `queue(...)` — no property
//! mutation, no signal emission on the worker (`docs/standards/CXX-QT.md`;
//! `crates/app/src/layout_jobs.rs` / `adapter-pg` runtime restated
//! hazard: never `block_on` from the callback).
//!
//! ## Configuring before use
//!
//! [`qobject::ProjectBridge::configure`] is a plain Rust method. An
//! unconfigured instance is safe for every invokable the workspace
//! shell's own `Component.onCompleted` may call
//! (`hasRecoveryWarning` / property reads): they return empty / false
//! rather than panicking, matching
//! [`crate::definitions_model::qobject::DefinitionsModel::has_recovery_warning`].

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, SchemaModel};
use pg_schema_core::ports::CancellationHandle;
use pg_schema_core::workspace_state::WorkspaceState;

use crate::project_ops::{
    ProjectLoadOutcome, ProjectPort, ProjectSaveOutcome, RecentEntry, RecentsPort,
};
use crate::undo_bridge::qobject::UndoHistoryBridge;
use crate::workspace_model::qobject::WorkspaceModel;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/core/qlist/qlist_QString.h");
        type QList_QString = cxx_qt_lib::QList<QString>;
    }

    extern "RustQt" {
        /// Project save/load controller. See the module doc.
        #[qobject]
        #[qml_element]
        #[qproperty(bool, dirty)]
        #[qproperty(bool, has_project, cxx_name = "hasProject")]
        #[qproperty(bool, has_directory, cxx_name = "hasDirectory")]
        #[qproperty(bool, busy)]
        #[qproperty(i32, recent_count, cxx_name = "recentCount")]
        #[qproperty(QList_QString, recent_paths, cxx_name = "recentPaths")]
        #[qproperty(QList_QString, recent_missing, cxx_name = "recentMissing")]
        type ProjectBridge = super::ProjectBridgeRust;

        #[cxx_name = "save"]
        #[qinvokable]
        fn save(self: Pin<&mut ProjectBridge>);

        #[cxx_name = "saveAs"]
        #[qinvokable]
        fn save_as(self: Pin<&mut ProjectBridge>, path: &QString, confirmed: bool);

        #[cxx_name = "load"]
        #[qinvokable]
        fn load(self: Pin<&mut ProjectBridge>, path: &QString);

        #[cxx_name = "closeProject"]
        #[qinvokable]
        fn close_project(self: Pin<&mut ProjectBridge>);

        #[cxx_name = "refreshDirty"]
        #[qinvokable]
        fn refresh_dirty(self: Pin<&mut ProjectBridge>);

        #[cxx_name = "refreshRecents"]
        #[qinvokable]
        fn refresh_recents(self: Pin<&mut ProjectBridge>);

        #[cxx_name = "removeRecent"]
        #[qinvokable]
        fn remove_recent(self: Pin<&mut ProjectBridge>, path: &QString);

        #[cxx_name = "hasRecoveryWarning"]
        #[qinvokable]
        fn has_recovery_warning(self: &ProjectBridge) -> bool;

        #[cxx_name = "takeRecoveryWarning"]
        #[qinvokable]
        fn take_recovery_warning(self: Pin<&mut ProjectBridge>) -> QString;

        #[cxx_name = "notifyImported"]
        #[qinvokable]
        fn notify_imported(self: Pin<&mut ProjectBridge>);
    }

    unsafe extern "RustQt" {
        #[qsignal]
        #[cxx_name = "saveSucceeded"]
        fn save_succeeded(self: Pin<&mut ProjectBridge>);

        #[qsignal]
        #[cxx_name = "saveAsRequired"]
        fn save_as_required(self: Pin<&mut ProjectBridge>);

        #[qsignal]
        #[cxx_name = "confirmationRequired"]
        fn confirmation_required(self: Pin<&mut ProjectBridge>, path: &QString);

        #[qsignal]
        #[cxx_name = "saveFailed"]
        fn save_failed(self: Pin<&mut ProjectBridge>, message_key: &QString, detail: &QString);

        #[qsignal]
        #[cxx_name = "loadSucceeded"]
        fn load_succeeded(self: Pin<&mut ProjectBridge>);

        #[qsignal]
        #[cxx_name = "loadFailed"]
        fn load_failed(self: Pin<&mut ProjectBridge>, message_key: &QString, detail: &QString);

        #[qsignal]
        #[cxx_name = "projectClosed"]
        fn project_closed(self: Pin<&mut ProjectBridge>);
    }

    impl cxx_qt::Threading for ProjectBridge {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn project_bridge_new() -> UniquePtr<ProjectBridge>;
    }
}

/// Backing struct. `project` / `recents` are `None` until [`configure`].
/// `workspace_slot` is the same `Arc` [`crate::undo_bridge`] publishes
/// into after every commit/undo/redo, so dirty re-reads the live
/// workspace without this QObject touching the undo QObject directly.
#[derive(Default)]
pub struct ProjectBridgeRust {
    confirmed_workspace: Option<crate::confirmed_workspace::ConfirmedWorkspace>,
    project: Option<Arc<dyn ProjectPort>>,
    recents: Option<Arc<dyn RecentsPort>>,
    workspace_slot: Option<Arc<Mutex<WorkspaceState>>>,
    workspace_model_thread: Option<Box<CxxQtThread<WorkspaceModel>>>,
    undo_thread: Option<Box<CxxQtThread<UndoHistoryBridge>>>,
    layout_cell: Option<Arc<Mutex<LayoutSnapshot>>>,
    in_flight: Option<Box<dyn CancellationHandle>>,
    generation: u64,
    closed: bool,
    dirty: bool,
    has_project: bool,
    has_directory: bool,
    busy: bool,
    recent_count: i32,
    recent_paths: qobject::QList_QString,
    recent_missing: qobject::QList_QString,
}

impl qobject::ProjectBridge {
    pub fn configure_confirmed_workspace(
        mut self: Pin<&mut Self>,
        workspace: crate::confirmed_workspace::ConfirmedWorkspace,
    ) {
        self.as_mut().rust_mut().confirmed_workspace = Some(workspace);
    }
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::project_bridge_new()
    }

    /// Wires the crate-boundary ports, the shared workspace-state slot,
    /// and the sibling `WorkspaceModel` thread used to install a loaded
    /// model. Plain Rust method — QML never calls it.
    pub fn configure(
        self: Pin<&mut Self>,
        project: Arc<dyn ProjectPort>,
        recents: Arc<dyn RecentsPort>,
        workspace_slot: Arc<Mutex<WorkspaceState>>,
        workspace_model_thread: CxxQtThread<WorkspaceModel>,
    ) {
        let mut rust_mut = self.rust_mut();
        rust_mut.project = Some(project);
        rust_mut.recents = Some(recents);
        rust_mut.workspace_slot = Some(workspace_slot);
        rust_mut.workspace_model_thread = Some(Box::new(workspace_model_thread));
    }

    /// Optional undo-history thread so close/load can reset the stack.
    /// Tests that never construct an `UndoHistoryBridge` skip this.
    pub fn configure_undo(self: Pin<&mut Self>, undo_thread: CxxQtThread<UndoHistoryBridge>) {
        self.rust_mut().undo_thread = Some(Box::new(undo_thread));
    }

    /// Shared cell [`crate::workspace_model`] writes via
    /// `captureLayoutSnapshot`. Tests that never capture layout skip this.
    pub fn configure_layout_cell(self: Pin<&mut Self>, layout_cell: Arc<Mutex<LayoutSnapshot>>) {
        self.rust_mut().layout_cell = Some(layout_cell);
    }

    fn current_workspace(&self) -> WorkspaceState {
        if let Some(snapshot) = self
            .confirmed_workspace
            .as_ref()
            .and_then(|workspace| workspace.current())
        {
            return snapshot.version;
        }
        self.workspace_slot
            .as_ref()
            .and_then(|slot| slot.lock().ok().map(|guard| guard.clone()))
            .unwrap_or_default()
    }

    fn cancel_in_flight(mut self: Pin<&mut Self>) {
        if let Some(handle) = self.as_mut().rust_mut().in_flight.take() {
            handle.cancel();
        }
    }

    fn begin_io(mut self: Pin<&mut Self>) -> u64 {
        self.as_mut().cancel_in_flight();
        let mut rust = self.as_mut().rust_mut();
        rust.closed = false;
        rust.generation = rust.generation.wrapping_add(1);
        rust.generation
    }

    fn publish_live_layout(&self, project: &dyn ProjectPort) {
        if self.confirmed_workspace.is_some() {
            return;
        }
        let Some(cell) = self.layout_cell.as_ref() else {
            return;
        };
        let Ok(layout) = cell.lock() else {
            return;
        };
        project.replace_layout(layout.clone());
    }

    fn reset_undo_and_slot(self: Pin<&mut Self>, mark_saved: bool) {
        let baseline = self
            .confirmed_workspace
            .as_ref()
            .and_then(|workspace| workspace.current())
            .map_or_else(WorkspaceState::new, |snapshot| snapshot.version);
        if let Some(slot) = self.workspace_slot.clone()
            && let Ok(mut guard) = slot.lock()
        {
            *guard = baseline.clone();
        }
        if mark_saved && let Some(project) = self.project.clone() {
            project.mark_saved(&baseline);
        }
        // The shared install already established the loaded baseline, and
        // its observer notification already refreshed every bridge's
        // availability over the fresh empty history, so no queued commit
        // or reset follows.
        if self.confirmed_workspace.is_some() {
            return;
        }
        if let Some(thread) = self.undo_thread.clone() {
            let _ = thread.queue(move |mut undo: Pin<&mut UndoHistoryBridge>| {
                undo.as_mut().commit(baseline);
                undo.as_mut().reset_to_baseline();
            });
        }
    }

    pub fn save(mut self: Pin<&mut Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        self.as_ref().publish_live_layout(project.as_ref());
        let workspace = self.as_ref().current_workspace();
        let generation = self.as_mut().begin_io();
        let qt_thread = self.as_mut().qt_thread();
        self.as_mut().set_busy(true);
        let handle = project.save(
            workspace,
            Box::new(move |outcome| {
                let _ = qt_thread.queue(move |bridge: Pin<&mut qobject::ProjectBridge>| {
                    apply_save_outcome(bridge, generation, outcome);
                });
            }),
        );
        self.as_mut().rust_mut().in_flight = Some(handle);
    }

    pub fn save_as(mut self: Pin<&mut Self>, path: &QString, confirmed: bool) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let target = PathBuf::from(path.to_string());
        if target.as_os_str().is_empty() {
            return;
        }
        self.as_ref().publish_live_layout(project.as_ref());
        let workspace = self.as_ref().current_workspace();
        let generation = self.as_mut().begin_io();
        let qt_thread = self.as_mut().qt_thread();
        self.as_mut().set_busy(true);
        let handle = project.save_as(
            target,
            confirmed,
            workspace,
            Box::new(move |outcome| {
                let _ = qt_thread.queue(move |bridge: Pin<&mut qobject::ProjectBridge>| {
                    apply_save_outcome(bridge, generation, outcome);
                });
            }),
        );
        self.as_mut().rust_mut().in_flight = Some(handle);
    }

    pub fn load(mut self: Pin<&mut Self>, path: &QString) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let target = PathBuf::from(path.to_string());
        if target.as_os_str().is_empty() {
            return;
        }
        if !target.is_dir() {
            let key = QString::from("error-project-missing-directory");
            let detail = QString::from(&target.display().to_string());
            self.as_mut().load_failed(&key, &detail);
            return;
        }
        let workspace = self.as_ref().current_workspace();
        let generation = self.as_mut().begin_io();
        let qt_thread = self.as_mut().qt_thread();
        self.as_mut().set_busy(true);
        let handle = project.load(
            target,
            workspace,
            Box::new(move |outcome| {
                let _ = qt_thread.queue(move |bridge: Pin<&mut qobject::ProjectBridge>| {
                    apply_load_outcome(bridge, generation, outcome);
                });
            }),
        );
        self.as_mut().rust_mut().in_flight = Some(handle);
    }

    pub fn close_project(mut self: Pin<&mut Self>) {
        self.as_mut().cancel_in_flight();
        {
            let mut rust = self.as_mut().rust_mut();
            rust.closed = true;
            rust.generation = rust.generation.wrapping_add(1);
        }
        // Releases the shared paired snapshot and its whole history
        // before `reset_undo_and_slot`, below, reads `current()` for the
        // slot it publishes — a closed project's `workspace_slot` must
        // read back the empty default, not the last confirmed state.
        // Also invalidates every outstanding `WorkspaceGuard`, so a
        // pending background job from this project (an in-flight
        // save/load completion, a late initial placement) is stale once
        // it lands (`crate::confirmed_workspace::ConfirmedWorkspace::
        // clear`'s own doc).
        if let Some(workspace) = self.confirmed_workspace.clone() {
            workspace.clear();
        }
        if let Some(project) = self.project.clone() {
            project.clear();
        }
        if let Some(thread) = self.workspace_model_thread.clone() {
            let _ = thread.queue(|mut workspace: Pin<&mut WorkspaceModel>| {
                workspace.as_mut().clear_model();
            });
        }
        self.as_mut().reset_undo_and_slot(false);
        self.as_mut().set_has_project(false);
        self.as_mut().set_has_directory(false);
        self.as_mut().set_dirty(false);
        self.as_mut().set_busy(false);
        self.as_mut().project_closed();
        tracing::info!("project closed");
    }

    pub fn refresh_dirty(mut self: Pin<&mut Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let current = self.as_ref().current_workspace();
        let dirty = project.is_dirty(&current) && self.has_project;
        self.as_mut().set_dirty(dirty);
        self.as_mut().set_has_directory(project.has_directory());
    }

    pub fn refresh_recents(mut self: Pin<&mut Self>) {
        let Some(recents) = self.recents.clone() else {
            return;
        };
        apply_recents(self.as_mut(), &recents.list());
    }

    pub fn remove_recent(mut self: Pin<&mut Self>, path: &QString) {
        let Some(recents) = self.recents.clone() else {
            return;
        };
        let target = PathBuf::from(path.to_string());
        if let Err(key) = recents.remove(&target) {
            tracing::error!(key, path = %target.display(), "failed to remove a recent project");
            let message_key = QString::from(key);
            let detail = QString::from(&target.display().to_string());
            self.as_mut().save_failed(&message_key, &detail);
            return;
        }
        apply_recents(self.as_mut(), &recents.list());
    }

    pub fn has_recovery_warning(&self) -> bool {
        self.recents
            .as_ref()
            .is_some_and(|recents| recents.has_recovery_warning())
    }

    pub fn take_recovery_warning(self: Pin<&mut Self>) -> QString {
        match self
            .recents
            .as_ref()
            .and_then(|recents| recents.take_recovery_warning())
        {
            Some(warning) => QString::from(&warning),
            None => QString::default(),
        }
    }

    pub fn notify_imported(mut self: Pin<&mut Self>) {
        self.as_mut().cancel_in_flight();
        self.as_mut().rust_mut().generation = self.generation.wrapping_add(1);
        self.as_mut().set_busy(false);
        self.as_mut().rust_mut().closed = false;
        self.as_mut().set_has_project(true);
        self.as_mut().set_has_directory(false);
        self.as_mut().set_dirty(true);
        self.as_mut().refresh_dirty();
    }
}

fn apply_save_outcome(
    mut bridge: Pin<&mut qobject::ProjectBridge>,
    generation: u64,
    outcome: ProjectSaveOutcome,
) {
    if bridge.closed || bridge.generation != generation {
        bridge.as_mut().set_busy(false);
        return;
    }
    bridge.as_mut().rust_mut().in_flight = None;
    bridge.as_mut().set_busy(false);
    match outcome {
        ProjectSaveOutcome::Saved => {
            if let Some(project) = bridge.project.clone() {
                bridge.as_mut().set_has_directory(project.has_directory());
            }
            bridge.as_mut().set_has_project(true);
            bridge.as_mut().refresh_dirty();
            record_current_directory(bridge.as_mut());
            bridge.as_mut().refresh_recents();
            tracing::info!("project saved");
            bridge.as_mut().save_succeeded();
        }
        ProjectSaveOutcome::SaveAsRequired => {
            bridge.as_mut().save_as_required();
        }
        ProjectSaveOutcome::ConfirmationRequired { path } => {
            let path = QString::from(&path.display().to_string());
            bridge.as_mut().confirmation_required(&path);
        }
        ProjectSaveOutcome::Failed {
            message_key,
            detail,
        } => {
            tracing::error!(message_key, detail = %detail, "project save failed");
            let key = QString::from(message_key);
            let detail = QString::from(&detail);
            bridge.as_mut().save_failed(&key, &detail);
        }
    }
}

fn apply_load_outcome(
    mut bridge: Pin<&mut qobject::ProjectBridge>,
    generation: u64,
    outcome: ProjectLoadOutcome,
) {
    if bridge.closed || bridge.generation != generation {
        bridge.as_mut().set_busy(false);
        return;
    }
    bridge.as_mut().rust_mut().in_flight = None;
    bridge.as_mut().set_busy(false);
    match outcome {
        ProjectLoadOutcome::Loaded {
            schemas,
            extensions,
            layout,
        } => {
            // `ProjectService::load`'s own background-job completion has
            // already installed this exact loaded baseline into the shared
            // `ConfirmedWorkspace`, under the service's own generation gate
            // (`crates/app/src/project_service.rs`) -- a second install
            // here, on the Qt thread, would be redundant: two installs for
            // one load, each bumping `generation()` and re-stamping every
            // aggregate's version, racing under two independent gates.
            // `reset_undo_and_slot`, below, already documents the
            // resulting invariant: "the shared install already established
            // the loaded baseline."
            if let Some(cell) = bridge.layout_cell.clone()
                && let Ok(mut guard) = cell.lock()
            {
                *guard = layout.clone();
            }
            if let Some(thread) = bridge.workspace_model_thread.clone() {
                let _ = thread.queue(move |mut workspace: Pin<&mut WorkspaceModel>| {
                    workspace.as_mut().set_extensions(extensions);
                    workspace.as_mut().set_model_with_layout(schemas, layout);
                });
            }
            bridge.as_mut().reset_undo_and_slot(true);
            if let Some(project) = bridge.project.clone() {
                bridge.as_mut().set_has_directory(project.has_directory());
            }
            bridge.as_mut().set_has_project(true);
            bridge.as_mut().set_dirty(false);
            record_current_directory(bridge.as_mut());
            bridge.as_mut().refresh_recents();
            tracing::info!("project loaded");
            bridge.as_mut().load_succeeded();
        }
        ProjectLoadOutcome::Failed {
            message_key,
            detail,
        } => {
            tracing::error!(message_key, detail = %detail, "project load failed");
            let key = QString::from(message_key);
            let detail = QString::from(&detail);
            bridge.as_mut().load_failed(&key, &detail);
        }
    }
}

fn record_current_directory(bridge: Pin<&mut qobject::ProjectBridge>) {
    let Some(recents) = bridge.recents.clone() else {
        return;
    };
    let Some(project) = bridge.project.clone() else {
        return;
    };
    let Some(directory) = project.directory() else {
        return;
    };
    if let Err(key) = recents.record(&directory) {
        tracing::error!(
            key,
            path = %directory.display(),
            "failed to record a recent project"
        );
    }
}

fn apply_recents(mut bridge: Pin<&mut qobject::ProjectBridge>, entries: &[RecentEntry]) {
    let paths: qobject::QList_QString = entries
        .iter()
        .map(|entry| QString::from(&entry.path.display().to_string()))
        .collect();
    let missing: qobject::QList_QString = entries
        .iter()
        .map(|entry| QString::from(if entry.missing { "true" } else { "false" }))
        .collect();
    let count = i32::try_from(entries.len()).unwrap_or(i32::MAX);
    bridge.as_mut().set_recent_count(count);
    bridge.as_mut().set_recent_paths(paths);
    bridge.as_mut().set_recent_missing(missing);
}

/// Called from `app` after a successful save-as or load so the path is
/// recorded even when this bridge did not itself know the directory.
pub fn record_path(recents: &dyn RecentsPort, path: &std::path::Path) {
    if let Err(key) = recents.record(path) {
        tracing::error!(key, path = %path.display(), "failed to record a recent project");
    }
}

/// Lets the import wizard (or a test) install a working project on the
/// port without going through load.
pub fn adopt_imported(
    project: &dyn ProjectPort,
    schemas: Vec<SchemaModel>,
    extensions: Vec<Extension>,
    layout: LayoutSnapshot,
) {
    project.set_working(schemas, extensions, layout);
}
