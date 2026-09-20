//! [`ProjectService`]: `crates/app`'s own composition-root plumbing for
//! `specs/project-save-load/tasks.md` task 12 — save, save-as, and load
//! of a project directory on the ADR-006 background runtime, plus the
//! service-level save-as confirmation gate (the dialog itself is task
//! 14) and the 200-table performance proof (acceptance criterion 12).
//!
//! Serialization stays in `pg_schema_core::project` (`write_project` /
//! the core reader); filesystem I/O stays in `adapter_fs` (`save_project`
//! / `load_project`); this module only orchestrates the two on a
//! background thread and owns the working-state / dirty-state session
//! those calls update (ADR-003). Recent-projects persistence lives in
//! [`crate::recent_projects`] (task 13) as a separate helper callers
//! invoke after a successful save-as or load — this service does not
//! record paths itself. Native dialogs, the dirty *indicator*, the
//! close prompt, and the recent-projects *menu* are task 14.
//!
//! ## Which background runtime this wraps, and why
//!
//! plan.md: "The app service runs save/load on the ADR-006 runtime."
//! The only runtime already living in this codebase that fits that
//! description is [`adapter_pg::BackgroundRuntime`] — the same primitive
//! [`crate::layout_jobs::LayoutJobRunner`] already wraps (see that
//! module's own "Which background runtime this reuses, and why"). This
//! module follows that precedent exactly: it imports
//! `adapter_pg::BackgroundRuntime` and wraps a **dedicated instance**,
//! never sharing the one `DbGateway`/`Introspector` already own, and
//! never sharing [`crate::composition::Composition::layout_jobs`]
//! either.
//!
//! Sharing the layout runner was considered and rejected for the same
//! reason `layout_jobs` rejected sharing the gateway's runtime: save/
//! load is blocking `std::fs` I/O (temp-file write, fsync, rename,
//! directory read) and layout is CPU-bound placement/routing — unrelated
//! workloads with unrelated failure/latency profiles. A 200-table save
//! that occupies a blocking-pool thread must not stall a live drag
//! re-route, and a full placement must not queue behind a disk-bound
//! save. A third, from-scratch runtime inside `app` is still rejected
//! (`layout_jobs`'s own argument stands: it would duplicate
//! `BackgroundRuntime`'s already-reviewed concurrency surface).
//! Relocating `BackgroundRuntime` out of `adapter-pg` is still rejected
//! for this task (`layout_jobs` already recorded why); a third generic
//! consumer does not yet force that relocation.
//!
//! ## Why `tokio::task::spawn_blocking`
//!
//! `adapter_fs::save_project` / `adapter_fs::load_project` and
//! `pg_schema_core::project::write_project` are plain, synchronous
//! functions — filesystem I/O and CPU-bound JSON serialization, not
//! futures. A bare `async move { save_project(...) }` would monopolize
//! a tokio worker thread for the whole fsync (the same hazard
//! `layout_jobs`'s own "Why `tokio::task::spawn_blocking`" section
//! names). [`tokio::task::spawn_blocking`] moves that work onto the
//! runtime's blocking-thread pool so the async worker stays free.
//!
//! ## Confirmation is a service contract, not a dialog
//!
//! spec.md: "Save-as onto an existing non-empty directory requires
//! explicit confirmation." This module refuses that write with
//! [`ProjectSaveError::ConfirmationRequired`] unless the caller passes
//! `confirmed: true`. An empty existing directory, or a path that does
//! not exist yet (`save_project` creates it), proceeds without
//! confirmation. The QML confirm prompt that turns this error into a
//! user decision is task 14.
//!
//! ## Dirty state
//!
//! [`pg_schema_core::project::DirtyState::mark_saved`] is called on
//! this service after a successful save / save-as *and* after a
//! successful load (`crates/core/src/project/dirty.rs`'s own module
//! docs name this task as the call site). A refused load, or a
//! `cancel()` that suppresses the load callback, never replaces the
//! currently-held working state and never touches [`DirtyState`].
//!
//! ## Composition
//!
//! [`crate::composition::assemble`] constructs one [`ProjectService`]
//! and carries it on [`crate::composition::Composition::project`].
//! Nothing in `crate::bootstrap::bootstrap` needs to change for this:
//! no QML bridge or menu action is wired here (task 14).

use std::fs;
use std::io;
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use adapter_fs::{LoadProjectError, SaveProjectError};
use adapter_pg::BackgroundRuntime;
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, SchemaModel};
use pg_schema_core::ports::CancellationHandle;
use pg_schema_core::project::{
    DirtyState, LoadedProject, ProjectWriteInput, UnknownFields, UnsafeSchemaNameError,
    write_project,
};
use pg_schema_core::workspace_state::WorkspaceState;
use thiserror::Error;

/// The in-memory project [`ProjectService`] saves and that a successful
/// load replaces. Distinct from [`LoadedProject`] so a freshly imported
/// (never-yet-loaded) model can be saved without inventing a migration
/// report; a load converts via [`WorkingProject::from_loaded`].
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingProject {
    schemas: Vec<SchemaModel>,
    extensions: Vec<Extension>,
    layout: LayoutSnapshot,
    unknown_fields: UnknownFields,
}

impl WorkingProject {
    /// A working project with no captured unknown fields — the shape a
    /// fresh import (or any save that did not follow a load) hands in.
    pub fn new(
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        layout: LayoutSnapshot,
    ) -> Self {
        Self {
            schemas,
            extensions,
            layout,
            unknown_fields: UnknownFields::new(),
        }
    }

    /// Copies a just-loaded project into the working-state shape a
    /// subsequent save will serialize, including the unknown fields the
    /// load captured so they round-trip (`ProjectWriteInput::
    /// with_unknown_fields`).
    pub fn from_loaded(loaded: &LoadedProject) -> Self {
        Self {
            schemas: loaded.schemas().to_vec(),
            extensions: loaded.extensions().to_vec(),
            layout: loaded.layout().clone(),
            unknown_fields: loaded.unknown_fields().clone(),
        }
    }

    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    pub fn layout(&self) -> &LayoutSnapshot {
        &self.layout
    }

    pub fn unknown_fields(&self) -> &UnknownFields {
        &self.unknown_fields
    }
}

/// Failure modes for [`ProjectService::save`] / [`ProjectService::save_as`].
/// Typed, machine-readable parameters, never pre-rendered user text
/// (`docs/standards/logging-errors.md`); the UI maps a variant to an
/// i18n key. Wrapped adapter/core errors are carried through, not
/// stringified.
#[derive(Debug, Error)]
pub enum ProjectSaveError {
    /// spec.md: "First-time save behaves as save-as." [`ProjectService::save`]
    /// has no directory recorded yet.
    #[error("save requires a target directory (first-time save is save-as)")]
    SaveAsRequired,

    /// [`ProjectService::save`] / [`save_as`] was called with no working
    /// project set (neither an import nor a prior load).
    #[error("no working project to save")]
    NoWorkingProject,

    /// spec.md: "Save-as onto an existing non-empty directory requires
    /// explicit confirmation." The directory was not written.
    #[error("save-as onto a non-empty directory requires confirmation")]
    ConfirmationRequired { path: PathBuf },

    /// The save-as confirmation check could not inspect the target
    /// (permissions, and so on). Distinct from [`Self::Write`] so a
    /// caller can tell "we never started writing" from "the atomic
    /// protocol failed mid-write."
    #[error("cannot inspect target directory {path}: {source}", path = path.display())]
    InspectTarget { path: PathBuf, source: io::Error },

    #[error(transparent)]
    UnsafeSchemaName(#[from] UnsafeSchemaNameError),

    #[error(transparent)]
    Write(#[from] SaveProjectError),
}

/// Failure modes for [`ProjectService::load`]. The currently-held
/// working state is left untouched on every variant (spec.md: "only a
/// fully valid project becomes the working state").
#[derive(Debug, Error)]
pub enum ProjectLoadError {
    #[error(transparent)]
    Read(#[from] LoadProjectError),
}

struct ProjectInner {
    generation: u64,
    confirmed_workspace: Option<ui::confirmed_workspace::ConfirmedWorkspace>,
    directory: Option<PathBuf>,
    working: Option<WorkingProject>,
    dirty: DirtyState,
}

/// Save / save-as / load service: serializes via `write_project`, writes
/// and reads via `adapter_fs` on a dedicated ADR-006 runtime, and
/// updates [`DirtyState`] + the held working project only on success.
/// See the module doc for the runtime / confirmation / dirty-state
/// rationale.
pub struct ProjectService {
    runtime: BackgroundRuntime,
    inner: Arc<Mutex<ProjectInner>>,
}

impl ProjectService {
    pub fn configure_confirmed_workspace(
        &self,
        workspace: ui::confirmed_workspace::ConfirmedWorkspace,
    ) {
        self.lock().confirmed_workspace = Some(workspace);
    }

    fn capture_confirmed(
        &self,
        fallback: WorkspaceState,
    ) -> Option<(WorkingProject, WorkspaceState, u64, Option<PathBuf>)> {
        let inner = self.lock();
        let mut working = inner.working.clone()?;
        let snapshot = inner
            .confirmed_workspace
            .as_ref()
            .and_then(|workspace| workspace.current());
        if let Some(snapshot) = snapshot {
            working.schemas = snapshot.schemas;
            working.extensions = snapshot.extensions;
            working.layout = snapshot.layout;
            Some((
                working,
                snapshot.version,
                inner.generation,
                inner.directory.clone(),
            ))
        } else {
            Some((working, fallback, inner.generation, inner.directory.clone()))
        }
    }
    /// Builds the service, starting its own dedicated background
    /// runtime — deliberately separate from `DbGateway`/`Introspector`
    /// and from [`crate::layout_jobs::LayoutJobRunner`] (module doc:
    /// "Which background runtime this wraps, and why"). Fails only if
    /// the runtime itself cannot be built (OS resource exhaustion).
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            runtime: BackgroundRuntime::new()?,
            inner: Arc::new(Mutex::new(ProjectInner {
                directory: None,
                generation: 0,
                confirmed_workspace: None,
                working: None,
                dirty: DirtyState::new(),
            })),
        })
    }

    /// Replaces the held working project (an import, or an in-session
    /// edit). Does not record a directory and does not call
    /// [`DirtyState::mark_saved`] — the workspace stays dirty until a
    /// successful save or load.
    pub fn set_working(&self, project: WorkingProject) {
        let mut inner = self.lock();
        inner.generation += 1;
        if let Some(workspace) = &inner.confirmed_workspace {
            workspace.install(
                project.schemas.clone(),
                project.extensions.clone(),
                project.layout.clone(),
            );
        }
        inner.working = Some(project);
    }

    /// The currently-held working project, if any. A refused load
    /// leaves this value unchanged.
    pub fn working(&self) -> Option<WorkingProject> {
        self.lock().working.clone()
    }

    /// The project's already-known directory, if a save-as or load has
    /// recorded one. [`Self::save`] targets this path; a first-time
    /// save (this is `None`) is save-as.
    pub fn directory(&self) -> Option<PathBuf> {
        self.lock().directory.clone()
    }

    /// [`DirtyState::is_dirty`] against the last-saved version this
    /// service recorded — `true` until the first successful save or
    /// load, then `true` again once `current` diverges.
    pub fn is_dirty(&self, current: &WorkspaceState) -> bool {
        self.lock().dirty.is_dirty(current)
    }

    /// Close project: drops the working state and directory so the next
    /// save is a first-time save-as. Dirty baseline resets to "never
    /// saved" — there is no open project to be dirty against.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.directory = None;
        inner.working = None;
        inner.dirty = DirtyState::new();
    }

    /// Replaces the working project's live layout without touching
    /// schemas, extensions, or the dirty baseline. The UI gathers
    /// `DiagramLayoutController::layout_snapshot` immediately before
    /// save so the write serializes the canvas, not the last import
    /// or load snapshot.
    pub fn replace_layout(&self, layout: LayoutSnapshot) {
        if let Some(working) = self.lock().working.as_mut() {
            working.layout = layout;
        }
    }

    /// Records `workspace` as the last-saved version
    /// ([`DirtyState::mark_saved`]). Used after load once the UI has
    /// published the loaded baseline into the shared slot.
    pub fn mark_saved(&self, workspace: &WorkspaceState) {
        self.lock().dirty.mark_saved(workspace);
    }

    /// Subsequent save to the already-known directory. First-time save
    /// (no directory yet) completes with
    /// [`ProjectSaveError::SaveAsRequired`]. On success,
    /// [`DirtyState::mark_saved`] records `workspace`.
    #[tracing::instrument(name = "project_service.save", skip(self, workspace, on_complete))]
    pub fn save(
        &self,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(Result<(), ProjectSaveError>) + Send>,
    ) -> Box<dyn CancellationHandle> {
        match self.capture_confirmed(workspace) {
            None => self.complete_save_now(Err(ProjectSaveError::NoWorkingProject), on_complete),
            Some((_, _, _, None)) => {
                self.complete_save_now(Err(ProjectSaveError::SaveAsRequired), on_complete)
            }
            Some((working, workspace, generation, Some(directory))) => self.submit_save(
                directory,
                working,
                workspace,
                generation,
                false,
                on_complete,
            ),
        }
    }

    /// Save-as onto `target`, then repoints the project's directory to
    /// it. If `target` exists and is non-empty and `confirmed` is
    /// false, completes with
    /// [`ProjectSaveError::ConfirmationRequired`] and writes nothing.
    /// An empty existing directory, or a path that does not exist yet,
    /// proceeds without confirmation.
    #[tracing::instrument(
        name = "project_service.save_as",
        skip(self, workspace, on_complete),
        fields(path = %target.display(), confirmed)
    )]
    pub fn save_as(
        &self,
        target: PathBuf,
        confirmed: bool,
        workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(Result<(), ProjectSaveError>) + Send>,
    ) -> Box<dyn CancellationHandle> {
        match self.capture_confirmed(workspace) {
            None => self.complete_save_now(Err(ProjectSaveError::NoWorkingProject), on_complete),
            Some((working, workspace, generation, _)) => self.submit_save(
                target,
                working,
                workspace,
                generation,
                !confirmed,
                on_complete,
            ),
        }
    }

    /// Loads `path` on the background runtime. I/O runs inside the
    /// blocking job; installing the result as the working state (repoint
    /// directory, [`DirtyState::mark_saved`]) runs only if the runtime
    /// still delivers `on_complete` — a `cancel()` that suppresses the
    /// callback therefore also leaves the currently-held working state,
    /// directory, and dirty baseline untouched. A validation or I/O
    /// refusal does the same (spec.md's Strict validated loading).
    #[tracing::instrument(
        name = "project_service.load",
        skip(self, _workspace, on_complete),
        fields(path = %path.display())
    )]
    pub fn load(
        &self,
        path: PathBuf,
        _workspace: WorkspaceState,
        on_complete: Box<dyn FnOnce(Result<LoadedProject, ProjectLoadError>) + Send>,
    ) -> Box<dyn CancellationHandle> {
        let inner = Arc::clone(&self.inner);
        let path_for_io = path.clone();
        let generation = self.lock().generation;
        self.submit(
            move || adapter_fs::load_project(&path_for_io).map_err(ProjectLoadError::from),
            Box::new(move |result: Result<LoadedProject, ProjectLoadError>| {
                let result = result.inspect(|loaded| {
                    let mut guard = inner.lock().expect(
                        "project service mutex poisoned — a prior job panicked while holding it",
                    );
                    if guard.generation != generation {
                        return;
                    }
                    guard.working = Some(WorkingProject::from_loaded(loaded));
                    guard.generation += 1;
                    guard.directory = Some(path);
                    // The caller’s pre-load `workspace` is the previous
                    // project (or empty). ADR-011 dirty derivation must
                    // key off the *loaded* baseline; `WorkspaceState` is
                    // still the placeholder type, so that baseline is
                    // `WorkspaceState::new()`. The UI then publishes the
                    // same value into the shared slot.
                    let version = if let Some(workspace) = &guard.confirmed_workspace {
                        workspace.install(
                            loaded.schemas().to_vec(),
                            loaded.extensions().to_vec(),
                            loaded.layout().clone(),
                        );
                        let installed = workspace.current().expect(
                            "install() just set baseline unconditionally, so current() \
                             (history.current().or(baseline.as_ref())) is Some",
                        );
                        installed.version
                    } else {
                        WorkspaceState::new()
                    };
                    guard.dirty.mark_saved(&version);
                    tracing::info!(schemas = loaded.schemas().len(), "project loaded");
                });
                on_complete(result);
            }),
        )
    }

    /// Submits `compute` on this service's dedicated runtime's
    /// blocking-thread pool (module doc: "Why `tokio::task::spawn_blocking`")
    /// and returns immediately. Same shape as
    /// [`crate::layout_jobs::LayoutJobRunner::submit`] — the
    /// UI-responsiveness proof below parks a closure on a channel to
    /// show `submit` itself does not wait for I/O.
    fn submit<T, F>(
        &self,
        compute: F,
        on_complete: Box<dyn FnOnce(T) + Send>,
    ) -> Box<dyn CancellationHandle>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        self.runtime.submit(
            async move {
                match tokio::task::spawn_blocking(compute).await {
                    Ok(value) => value,
                    Err(join_error) => match join_error.try_into_panic() {
                        Ok(panic_payload) => panic::resume_unwind(panic_payload),
                        Err(not_a_panic) => unreachable!(
                            "a project-service spawn_blocking task can only ever fail via a panic \
                             in this design -- ProjectService never aborts the specific JoinHandle \
                             spawn_blocking returns: {not_a_panic}"
                        ),
                    },
                }
            },
            on_complete,
        )
    }

    fn submit_save(
        &self,
        target: PathBuf,
        working: WorkingProject,
        workspace: WorkspaceState,
        generation: u64,
        require_empty_or_confirmed: bool,
        on_complete: Box<dyn FnOnce(Result<(), ProjectSaveError>) + Send>,
    ) -> Box<dyn CancellationHandle> {
        let inner = Arc::clone(&self.inner);
        self.submit(
            move || {
                save_blocking(
                    &target,
                    &working,
                    require_empty_or_confirmed,
                    &workspace,
                    &inner,
                    generation,
                )
            },
            on_complete,
        )
    }

    /// Precondition failures (`SaveAsRequired`, `NoWorkingProject`) are
    /// known before any I/O; they still complete through the same
    /// callback contract as a real job so a caller never has to special-
    /// case a synchronous `Result`. Delivered via a submitted job so
    /// the callback thread matches every other completion (never the
    /// caller).
    fn complete_save_now(
        &self,
        result: Result<(), ProjectSaveError>,
        on_complete: Box<dyn FnOnce(Result<(), ProjectSaveError>) + Send>,
    ) -> Box<dyn CancellationHandle> {
        self.submit(move || result, on_complete)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ProjectInner> {
        self.inner
            .lock()
            .expect("project service mutex poisoned — a prior job panicked while holding it")
    }
}

/// `require_empty_or_confirmed` is `true` for an unconfirmed save-as
/// (the confirmation gate runs) and `false` for a subsequent save or a
/// confirmed save-as.
fn save_blocking(
    target: &Path,
    working: &WorkingProject,
    require_empty_or_confirmed: bool,
    workspace: &WorkspaceState,
    inner: &Mutex<ProjectInner>,
    generation: u64,
) -> Result<(), ProjectSaveError> {
    if require_empty_or_confirmed && target_is_non_empty(target)? {
        return Err(ProjectSaveError::ConfirmationRequired {
            path: target.to_path_buf(),
        });
    }

    let input = ProjectWriteInput::new(&working.schemas, &working.extensions, &working.layout)
        .with_unknown_fields(&working.unknown_fields);
    let file_set = write_project(&input)?;
    adapter_fs::save_project(target, &file_set)?;

    let mut guard = inner
        .lock()
        .expect("project service mutex poisoned — a prior job panicked while holding it");
    if guard.generation == generation {
        guard.directory = Some(target.to_path_buf());
        guard.dirty.mark_saved(workspace);
    }
    tracing::info!(schemas = working.schemas.len(), "project saved");
    Ok(())
}

/// `true` when `target` exists and contains at least one entry. A path
/// that does not exist yet is empty for this purpose (`save_project`
/// will create it). A path that exists but is not a directory is
/// treated as non-empty so we never silently overwrite a file.
fn target_is_non_empty(target: &Path) -> Result<bool, ProjectSaveError> {
    match fs::metadata(target) {
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(ProjectSaveError::InspectTarget {
            path: target.to_path_buf(),
            source,
        }),
        Ok(meta) if !meta.is_dir() => Ok(true),
        Ok(_) => {
            let mut entries =
                fs::read_dir(target).map_err(|source| ProjectSaveError::InspectTarget {
                    path: target.to_path_buf(),
                    source,
                })?;
            Ok(entries.next().is_some())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use pg_schema_core::layout::{LayoutSnapshot, NodePosition, Position};
    use pg_schema_core::model::{
        Column, ColumnGenerationRule, DataType, EntityId, ObjectName, RowSecurity, SchemaModel,
        Table,
    };
    use pg_schema_core::project::MANIFEST_FILE_NAME;
    use pg_schema_core::workspace_state::{AggregateId, ModelVersion, Stamp, WorkspaceState};
    use tempfile::tempdir;

    use super::{
        ProjectLoadError, ProjectSaveError, ProjectService, WorkingProject, target_is_non_empty,
    };

    /// Generous but bounded wait, matching `layout_jobs`'s own
    /// `TEST_BOUND` (`adapter-pg`'s `runtime.rs` convention): long
    /// enough that a non-flaky run never times out spuriously, short
    /// enough that a genuine hang fails the test with a diagnostic
    /// (TESTING.md determinism: no test hang).
    const TEST_BOUND: Duration = Duration::from_secs(5);

    /// PRD / acceptance-criterion 12 scale — the same ~200-table count
    /// `crates/core/benches/clone_vs_im.rs` and
    /// `layout::calibration::large_graph` (207 nodes) already use.
    const LARGE_TABLE_COUNT: usize = 200;

    const SAVE_TARGET: Duration = Duration::from_secs(1);
    const LOAD_TARGET: Duration = Duration::from_secs(2);

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn empty_schema(schema_id: &str, schema_name: &str) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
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
        )
    }

    fn small_project() -> WorkingProject {
        WorkingProject::new(
            vec![empty_schema("sch_hr", "hr")],
            vec![],
            LayoutSnapshot::new(),
        )
    }

    fn large_project() -> WorkingProject {
        let integer = DataType::new("integer").unwrap();
        let text = DataType::new("text").unwrap();
        let mut layout = LayoutSnapshot::new();
        let tables: Vec<Table> = (0..LARGE_TABLE_COUNT)
            .map(|i| {
                let table_id = EntityId::new(format!("tbl_{i:04}")).unwrap();
                layout.set_position(NodePosition::new(
                    table_id.clone(),
                    Position::new((i as f64) * 40.0, (i as f64) * 24.0),
                    false,
                ));
                Table::new(
                    table_id,
                    ObjectName::new(format!("table_{i:04}")).unwrap(),
                    None,
                    false,
                    vec![
                        Column::new(
                            EntityId::new(format!("col_{i:04}_id")).unwrap(),
                            name("id"),
                            integer.clone(),
                            None,
                            true,
                            ColumnGenerationRule::None,
                            None,
                        ),
                        Column::new(
                            EntityId::new(format!("col_{i:04}_name")).unwrap(),
                            name("name"),
                            text.clone(),
                            None,
                            false,
                            ColumnGenerationRule::None,
                            None,
                        ),
                    ],
                    vec![],
                    vec![],
                    vec![],
                    RowSecurity::new(false, false),
                    vec![],
                    None,
                    None,
                )
            })
            .collect();
        let schema = SchemaModel::new(
            id("sch_public"),
            name("public"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            vec![],
            vec![],
            vec![],
            vec![],
        );
        WorkingProject::new(vec![schema], vec![], layout)
    }

    fn workspace(stamp: u64) -> WorkspaceState {
        let model = ModelVersion::new().set(AggregateId::new("model"), Stamp::new(stamp));
        WorkspaceState {
            model,
            layout: Default::default(),
        }
    }

    fn recv<T: Send + 'static>(rx: mpsc::Receiver<T>) -> T {
        rx.recv_timeout(TEST_BOUND)
            .expect("the background job must complete within TEST_BOUND")
    }

    fn save_as_ok(service: &ProjectService, target: &Path, confirmed: bool, ws: WorkspaceState) {
        let (tx, rx) = mpsc::channel();
        let _handle = service.save_as(
            target.to_path_buf(),
            confirmed,
            ws,
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );
        recv(rx).expect("save-as must succeed");
    }

    fn load_ok(service: &ProjectService, path: &Path, ws: WorkspaceState) -> super::LoadedProject {
        let (tx, rx) = mpsc::channel();
        let _handle = service.load(
            path.to_path_buf(),
            ws,
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );
        recv(rx).expect("load must succeed")
    }

    // --- save / save-as / load ------------------------------------------

    #[test]
    fn first_time_save_without_a_directory_is_save_as() {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let (tx, rx) = mpsc::channel();

        let _handle = service.save(
            workspace(1),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );

        let error = recv(rx).expect_err("a first-time save must refuse and ask for save-as");
        assert!(
            matches!(error, ProjectSaveError::SaveAsRequired),
            "expected SaveAsRequired, got {error:?}"
        );
        assert!(service.directory().is_none());
    }

    #[test]
    fn an_old_save_completion_does_not_repoint_a_replacement_project() {
        let service = ProjectService::new().unwrap();
        let old = small_project();
        service.set_working(old.clone());
        let generation = service.lock().generation;
        service.set_working(WorkingProject::new(
            Vec::new(),
            Vec::new(),
            LayoutSnapshot::new(),
        ));
        let target = tempdir().unwrap();
        super::save_blocking(
            target.path(),
            &old,
            false,
            &workspace(1),
            &service.inner,
            generation,
        )
        .unwrap();
        assert!(
            service.directory().is_none(),
            "an old save must not install its path onto the replacement project"
        );
    }

    #[test]
    fn save_without_a_working_project_is_refused() {
        let service = ProjectService::new().unwrap();
        let (tx, rx) = mpsc::channel();

        let _handle = service.save(
            workspace(1),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );

        let error = recv(rx).expect_err("save with no working project must refuse");
        assert!(
            matches!(error, ProjectSaveError::NoWorkingProject),
            "expected NoWorkingProject, got {error:?}"
        );
    }

    #[test]
    fn save_as_onto_an_empty_directory_proceeds_without_confirmation() {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let dir = tempdir().unwrap();
        assert!(
            !target_is_non_empty(dir.path()).unwrap(),
            "precondition: tempfile::tempdir is empty"
        );
        let ws = workspace(1);

        save_as_ok(&service, dir.path(), false, ws.clone());

        assert_eq!(service.directory().as_deref(), Some(dir.path()));
        assert!(dir.path().join(MANIFEST_FILE_NAME).is_file());
        assert!(
            !service.is_dirty(&ws),
            "DirtyState::mark_saved must run on a successful save-as"
        );
    }

    #[test]
    fn save_as_onto_a_missing_path_proceeds_without_confirmation() {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let parent = tempdir().unwrap();
        let target = parent.path().join("new-project");
        assert!(
            !target.exists(),
            "precondition: the save-as target must not exist yet"
        );
        let ws = workspace(1);

        save_as_ok(&service, &target, false, ws.clone());

        assert_eq!(service.directory().as_deref(), Some(target.as_path()));
        assert!(target.join(MANIFEST_FILE_NAME).is_file());
        assert!(
            !service.is_dirty(&ws),
            "DirtyState::mark_saved must run on a successful save-as"
        );
    }

    #[test]
    fn save_as_onto_a_non_empty_directory_without_confirmation_is_refused_and_leaves_it_unchanged()
    {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let dir = tempdir().unwrap();
        let stray = dir.path().join("already-there.txt");
        std::fs::write(&stray, "keep me").unwrap();
        let (tx, rx) = mpsc::channel();

        let _handle = service.save_as(
            dir.path().to_path_buf(),
            false,
            workspace(1),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );

        let error = recv(rx).expect_err("unconfirmed save-as onto a non-empty dir must refuse");
        match error {
            ProjectSaveError::ConfirmationRequired { path } => assert_eq!(path, dir.path()),
            other => panic!("expected ConfirmationRequired, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(&stray).unwrap(),
            "keep me",
            "the existing file must be left untouched"
        );
        assert!(
            !dir.path().join(MANIFEST_FILE_NAME).exists(),
            "no project file must be written when confirmation is required"
        );
        assert!(service.directory().is_none());
        assert!(
            service.is_dirty(&workspace(1)),
            "a refused save-as must not mark the workspace saved"
        );
    }

    #[test]
    fn save_as_onto_a_non_empty_directory_with_confirmation_overwrites_via_the_atomic_protocol() {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("already-there.txt"), "old").unwrap();
        let ws = workspace(1);

        save_as_ok(&service, dir.path(), true, ws.clone());

        assert!(dir.path().join(MANIFEST_FILE_NAME).is_file());
        assert_eq!(service.directory().as_deref(), Some(dir.path()));
        assert!(!service.is_dirty(&ws));
    }

    #[test]
    fn subsequent_save_writes_the_already_known_directory_and_clears_dirty() {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let dir = tempdir().unwrap();
        save_as_ok(&service, dir.path(), false, workspace(1));

        service.set_working(WorkingProject::new(
            vec![
                empty_schema("sch_hr", "hr"),
                empty_schema("sch_sales", "sales"),
            ],
            vec![],
            LayoutSnapshot::new(),
        ));
        let edited = workspace(2);
        assert!(service.is_dirty(&edited));
        let (tx, rx) = mpsc::channel();

        let _handle = service.save(
            edited.clone(),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );
        recv(rx).expect("subsequent save must succeed");

        assert_eq!(service.directory().as_deref(), Some(dir.path()));
        assert!(!service.is_dirty(&edited));
        let loaded = adapter_fs::load_project(dir.path()).unwrap();
        assert_eq!(loaded.schemas().len(), 2);
    }

    #[test]
    fn load_replaces_the_working_state_and_marks_it_saved() {
        let writer = ProjectService::new().unwrap();
        writer.set_working(small_project());
        let dir = tempdir().unwrap();
        save_as_ok(&writer, dir.path(), false, workspace(1));

        let service = ProjectService::new().unwrap();
        service.set_working(WorkingProject::new(
            vec![empty_schema("sch_other", "other")],
            vec![],
            LayoutSnapshot::new(),
        ));
        let ws = workspace(9);
        assert!(service.is_dirty(&ws));

        let loaded = load_ok(&service, dir.path(), ws.clone());

        assert_eq!(loaded.schemas().len(), 1);
        assert_eq!(loaded.schemas()[0].name().as_str(), "hr");
        let working = service.working().expect("load must install working state");
        assert_eq!(working.schemas()[0].name().as_str(), "hr");
        assert_eq!(service.directory().as_deref(), Some(dir.path()));
        assert!(
            !service.is_dirty(&WorkspaceState::new()),
            "DirtyState::mark_saved must record the loaded baseline, not the caller's pre-load workspace"
        );
        assert!(
            service.is_dirty(&ws),
            "the pre-load workspace must not be the post-load dirty baseline"
        );
    }

    #[test]
    fn a_refused_load_leaves_the_currently_held_working_state_untouched() {
        let service = ProjectService::new().unwrap();
        let original = WorkingProject::new(
            vec![empty_schema("sch_keep", "keep")],
            vec![],
            LayoutSnapshot::new(),
        );
        service.set_working(original.clone());
        let empty = tempdir().unwrap();
        let (tx, rx) = mpsc::channel();

        let _handle = service.load(
            empty.path().to_path_buf(),
            workspace(1),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );

        let error = recv(rx).expect_err("a directory with no manifest must be refused");
        assert!(
            matches!(error, ProjectLoadError::Read(_)),
            "expected a wrapped adapter-fs load error, got {error:?}"
        );
        let held = service
            .working()
            .expect("working state must still be there");
        assert_eq!(
            held.schemas()[0].name().as_str(),
            "keep",
            "a refused load must not replace the currently-held working state"
        );
        assert!(service.directory().is_none());
        assert!(service.is_dirty(&workspace(1)));
    }

    // --- background runtime / UI responsiveness -------------------------

    #[test]
    fn a_save_job_runs_on_a_different_thread_than_the_caller() {
        let service = ProjectService::new().unwrap();
        service.set_working(small_project());
        let dir = tempdir().unwrap();
        let calling_thread = std::thread::current().id();
        let (tx, rx) = mpsc::channel();

        let _handle = service.save_as(
            dir.path().to_path_buf(),
            false,
            workspace(1),
            Box::new(move |result| {
                let _ = tx.send((std::thread::current().id(), result));
            }),
        );

        let (job_thread, result) = recv(rx);
        result.expect("save-as must succeed");
        assert_ne!(
            job_thread, calling_thread,
            "the save-as callback must run off the calling thread"
        );
    }

    #[test]
    fn save_submission_does_not_block_the_calling_thread_while_the_job_is_still_running() {
        // Same deterministic gate as
        // `layout_jobs::submission_does_not_block_the_calling_thread_
        // while_the_job_is_still_running`: park the job on a channel so
        // `submit` returning cannot possibly have waited for completion.
        // `save`/`save_as`/`load` all go through the same `submit` +
        // `spawn_blocking` path this test parks.
        let service = ProjectService::new().unwrap();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<u32>();

        let _handle = service.submit(
            move || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                99
            },
            Box::new(move |value| {
                let _ = done_tx.send(value);
            }),
        );

        started_rx
            .recv_timeout(TEST_BOUND)
            .expect("the job must have started running off-thread");
        assert!(
            done_rx.try_recv().is_err(),
            "the result must not be available yet -- the job is still deliberately parked, \
             proving submit() returned without waiting for completion (spec.md: UI responsive \
             throughout, background I/O)"
        );

        release_tx
            .send(())
            .expect("the job is still blocked on this channel's receiver");
        assert_eq!(
            done_rx.recv_timeout(TEST_BOUND).unwrap(),
            99,
            "once released, the real result must still arrive via the callback"
        );
    }

    #[test]
    fn a_real_save_as_returns_from_submit_before_the_io_completes() {
        // Complements the parked-closure test above with a real save-as
        // of the 200-table model: `save_as` itself must return in a
        // small bound, well before the fsync-bound write finishes. A
        // blocking (on-thread) save of this fixture would make
        // `submit_elapsed` ≈ `complete_elapsed`.
        let service = ProjectService::new().unwrap();
        service.set_working(large_project());
        let dir = tempdir().unwrap();
        let (tx, rx) = mpsc::channel();

        let started = Instant::now();
        let _handle = service.save_as(
            dir.path().to_path_buf(),
            false,
            workspace(1),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );
        let submit_elapsed = started.elapsed();

        recv(rx).expect("200-table save-as must succeed");
        let complete_elapsed = started.elapsed();

        eprintln!(
            "project_service: 200-table save-as submit returned in {submit_elapsed:?}; \
             I/O completed in {complete_elapsed:?}"
        );
        assert!(
            submit_elapsed < Duration::from_millis(50),
            "save_as() must return without waiting for I/O (submit took {submit_elapsed:?})"
        );
        assert!(
            complete_elapsed >= submit_elapsed,
            "completion is after submit by construction"
        );
    }

    // --- 200-table performance (TESTING.md gated Instant check) ---------

    #[test]
    fn save_and_load_of_a_200_table_model_stay_under_target() {
        let service = ProjectService::new().unwrap();
        let project = large_project();
        assert_eq!(
            project.schemas()[0].tables().len(),
            LARGE_TABLE_COUNT,
            "the fixture must actually be a ~200-table model, not an empty stand-in"
        );
        service.set_working(project);
        let dir = tempdir().unwrap();
        let ws = workspace(1);
        let (save_tx, save_rx) = mpsc::channel();

        let save_started = Instant::now();
        let _save_handle = service.save_as(
            dir.path().to_path_buf(),
            false,
            ws.clone(),
            Box::new(move |result| {
                let _ = save_tx.send(result);
            }),
        );
        recv(save_rx).expect("200-table save must succeed");
        let save_elapsed = save_started.elapsed();

        let loader = ProjectService::new().unwrap();
        let (load_tx, load_rx) = mpsc::channel();
        let load_started = Instant::now();
        let _load_handle = loader.load(
            dir.path().to_path_buf(),
            ws,
            Box::new(move |result| {
                let _ = load_tx.send(result);
            }),
        );
        let loaded = recv(load_rx).expect("200-table load must succeed");
        let load_elapsed = load_started.elapsed();

        assert_eq!(
            loaded.schemas()[0].tables().len(),
            LARGE_TABLE_COUNT,
            "a pathologically fast-but-wrong load (dropping tables) must not pass the timing gate"
        );

        eprintln!(
            "project_service: 200-table fixture ({LARGE_TABLE_COUNT} tables, local storage) — \
             save: {save_elapsed:?} (target {SAVE_TARGET:?}), \
             load: {load_elapsed:?} (target {LOAD_TARGET:?})"
        );
        assert!(
            save_elapsed < SAVE_TARGET,
            "save of a 200-table model took {save_elapsed:?}, exceeding the {SAVE_TARGET:?} target"
        );
        assert!(
            load_elapsed < LOAD_TARGET,
            "load of a 200-table model took {load_elapsed:?}, exceeding the {LOAD_TARGET:?} target"
        );
    }
}
