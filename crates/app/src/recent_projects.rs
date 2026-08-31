//! App-level recent-projects helper (`specs/project-save-load/tasks.md`
//! task 13): records, flags, and removes project-directory paths persisted
//! by `adapter_config::JsonRecentProjectsStore`.
//!
//! Persistence, atomic writes, strict schema, and corrupt-list reset live
//! in the adapter. This module owns the list semantics the UI will later
//! invoke (task 14 owns the menu and the QML empty-state list — none of
//! those surfaces are built here):
//!
//! - **Record** a path after a successful save-as or load. Re-recording an
//!   already-listed path moves it to most-recent (front); the list is not
//!   capped (`docs/reference/app-config.md`: neither the spec nor the
//!   shape names a maximum).
//! - **Flag** each listed path as present or missing by `std::fs::metadata`
//!   / `is_dir` — a missing or moved directory stays in the list until
//!   the caller removes it (spec.md: "flagged in the list with a remove
//!   option").
//! - **Remove** a path and persist the result. Not a dialog.
//!
//! [`ProjectService`](crate::project_service::ProjectService) is
//! deliberately not wired to this helper: save/load I/O and the recents
//! list are separate hexagonal concerns. A successful save-as or load
//! *can* record its directory by calling [`RecentProjects::record`] with
//! the path the service just accepted — callers (task 14) invoke that;
//! this module does not reach into the service.

use std::path::{Path, PathBuf};

use adapter_config::{JsonRecentProjectsStore, RecentProjectsStoreError};

/// One entry of the recent-projects list, with a live filesystem flag.
/// `missing` is `true` when `path` is not an existing directory
/// (`!path.is_dir()`), covering deleted, moved, and non-directory paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProjectEntry {
    path: PathBuf,
    missing: bool,
}

impl RecentProjectEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `true` when the listed directory is gone or is no longer a
    /// directory — spec.md's "Missing/moved directories are flagged".
    pub fn is_missing(&self) -> bool {
        self.missing
    }

    pub fn is_present(&self) -> bool {
        !self.missing
    }
}

/// Paths-only recent-projects list over a
/// [`JsonRecentProjectsStore`]. Production code builds one via
/// [`Self::xdg`]; tests inject a tempdir-backed store through
/// [`Self::new`].
pub struct RecentProjects {
    store: JsonRecentProjectsStore,
}

impl RecentProjects {
    pub fn new(store: JsonRecentProjectsStore) -> Self {
        Self { store }
    }

    /// Roots the store at the same XDG config directory every other
    /// app-level concern uses.
    pub fn xdg() -> Result<Self, adapter_config::XdgResolutionError> {
        Ok(Self::new(JsonRecentProjectsStore::xdg()?))
    }

    /// Loads the persisted list and flags each path against the live
    /// filesystem. A missing file is an empty list with no warning; a
    /// corrupt file is an empty list plus
    /// [`Self::take_recovery_warning`].
    pub fn list(&self) -> Result<Vec<RecentProjectEntry>, RecentProjectsStoreError> {
        let paths = self.store.load()?;
        Ok(paths.into_iter().map(flag_path).collect())
    }

    /// Inserts `path` at the most-recent (front) position and persists.
    /// An already-listed path (exact `Path` equality) is moved, not
    /// duplicated.
    pub fn record(&self, path: impl AsRef<Path>) -> Result<(), RecentProjectsStoreError> {
        let path = path.as_ref().to_path_buf();
        let mut paths = self.store.load()?;
        paths.retain(|existing| existing != &path);
        paths.insert(0, path);
        self.store.save(&paths)
    }

    /// Drops `path` from the list (exact `Path` equality) and persists.
    /// A path that is not listed is a no-op and does not rewrite the
    /// file.
    pub fn remove(&self, path: impl AsRef<Path>) -> Result<(), RecentProjectsStoreError> {
        let path = path.as_ref();
        let mut paths = self.store.load()?;
        let before = paths.len();
        paths.retain(|existing| existing != path);
        if paths.len() == before {
            return Ok(());
        }
        self.store.save(&paths)
    }

    pub fn take_recovery_warning(&self) -> Option<String> {
        self.store.take_recovery_warning()
    }

    pub fn has_recovery_warning(&self) -> bool {
        self.store.has_recovery_warning()
    }
}

fn flag_path(path: PathBuf) -> RecentProjectEntry {
    RecentProjectEntry {
        missing: !path.is_dir(),
        path,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc;
    use std::time::Duration;

    use adapter_config::{JsonRecentProjectsStore, RecentProjectsStoreError};
    use pg_schema_core::layout::LayoutSnapshot;
    use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
    use pg_schema_core::workspace_state::WorkspaceState;
    use tempfile::tempdir;

    use crate::project_service::{ProjectService, WorkingProject};

    use super::RecentProjects;

    const TEST_BOUND: Duration = Duration::from_secs(5);

    fn recents_in(dir: &std::path::Path) -> RecentProjects {
        RecentProjects::new(JsonRecentProjectsStore::new(dir))
    }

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

    fn save_as_ok(service: &ProjectService, target: &std::path::Path) {
        let (tx, rx) = mpsc::channel();
        let _handle = service.save_as(
            target.to_path_buf(),
            false,
            WorkspaceState::new(),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );
        rx.recv_timeout(TEST_BOUND)
            .expect("save-as must complete")
            .expect("save-as must succeed");
    }

    fn load_ok(service: &ProjectService, path: &std::path::Path) {
        let (tx, rx) = mpsc::channel();
        let _handle = service.load(
            path.to_path_buf(),
            WorkspaceState::new(),
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        );
        rx.recv_timeout(TEST_BOUND)
            .expect("load must complete")
            .expect("load must succeed");
    }

    #[test]
    fn an_existing_directory_is_flagged_present() {
        let config = tempdir().unwrap();
        let project = tempdir().unwrap();
        let recents = recents_in(config.path());

        recents.record(project.path()).unwrap();
        let listed = recents.list().unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), project.path());
        assert!(
            listed[0].is_present(),
            "an existing directory must be flagged present"
        );
        assert!(!listed[0].is_missing());
    }

    #[test]
    fn a_deleted_directory_is_flagged_missing() {
        let config = tempdir().unwrap();
        let project = tempdir().unwrap();
        let path = project.path().to_path_buf();
        let recents = recents_in(config.path());
        recents.record(&path).unwrap();

        drop(project);

        let listed = recents.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), path.as_path());
        assert!(
            listed[0].is_missing(),
            "a deleted directory must be flagged missing"
        );
        assert!(!listed[0].is_present());
    }

    #[test]
    fn a_moved_directory_is_flagged_missing() {
        let config = tempdir().unwrap();
        let parent = tempdir().unwrap();
        let original = parent.path().join("original");
        fs::create_dir(&original).unwrap();
        let recents = recents_in(config.path());
        recents.record(&original).unwrap();

        fs::rename(&original, parent.path().join("moved")).unwrap();

        let listed = recents.list().unwrap();
        assert_eq!(listed[0].path(), original.as_path());
        assert!(
            listed[0].is_missing(),
            "a moved directory must be flagged missing at the listed path"
        );
    }

    #[test]
    fn remove_drops_the_entry_and_persists() {
        let config = tempdir().unwrap();
        let keep = tempdir().unwrap();
        let drop_me = tempdir().unwrap();
        let recents = recents_in(config.path());
        recents.record(keep.path()).unwrap();
        recents.record(drop_me.path()).unwrap();

        recents.remove(drop_me.path()).unwrap();

        let listed = recents.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), keep.path());

        let reloaded = recents_in(config.path()).list().unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].path(), keep.path());
    }

    #[test]
    fn recording_an_already_listed_path_moves_it_to_most_recent() {
        let config = tempdir().unwrap();
        let first = tempdir().unwrap();
        let second = tempdir().unwrap();
        let recents = recents_in(config.path());
        recents.record(first.path()).unwrap();
        recents.record(second.path()).unwrap();

        recents.record(first.path()).unwrap();

        let paths: Vec<_> = recents
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| entry.path().to_path_buf())
            .collect();
        assert_eq!(
            paths,
            vec![first.path().to_path_buf(), second.path().to_path_buf()],
            "re-recording first must move it to the front without duplicating"
        );
    }

    #[test]
    fn recording_a_blank_path_is_refused_and_leaves_the_list_untouched() {
        let config = tempdir().unwrap();
        let existing = tempdir().unwrap();
        let recents = recents_in(config.path());
        recents.record(existing.path()).unwrap();

        let error = recents.record("").unwrap_err();
        assert!(
            matches!(error, RecentProjectsStoreError::SaveFailed(ref message) if message.contains("must not be blank")),
            "expected SaveFailed naming a blank path, got {error:?}"
        );

        let listed = recents.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), existing.path());
        assert!(listed[0].is_present());
    }

    #[test]
    fn a_corrupt_list_resets_to_empty_with_a_warning() {
        let config = tempdir().unwrap();
        fs::write(
            config.path().join("recent-projects.json"),
            "not json at all",
        )
        .unwrap();
        let recents = recents_in(config.path());

        let listed = recents.list().unwrap();

        assert!(listed.is_empty());
        assert!(recents.has_recovery_warning());
        let warning = recents
            .take_recovery_warning()
            .expect("a corrupt list must surface a warning");
        assert!(
            warning.contains("not valid JSON"),
            "the warning must state why, got: {warning}"
        );
        assert_eq!(recents.take_recovery_warning(), None);
    }

    #[test]
    fn a_missing_list_file_is_empty_with_no_warning() {
        let config = tempdir().unwrap();
        let recents = recents_in(config.path());

        let listed = recents.list().unwrap();

        assert!(listed.is_empty());
        assert!(!recents.has_recovery_warning());
        assert_eq!(recents.take_recovery_warning(), None);
    }

    #[test]
    fn a_successful_save_as_can_record_its_directory() {
        let config = tempdir().unwrap();
        let recents = recents_in(config.path());
        let service = ProjectService::new().unwrap();
        service.set_working(small_working());
        let project = tempdir().unwrap();

        save_as_ok(&service, project.path());
        recents
            .record(service.directory().expect("save-as records the directory"))
            .unwrap();

        let listed = recents.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), project.path());
        assert!(listed[0].is_present());
    }

    #[test]
    fn a_successful_load_can_record_its_path() {
        let writer = ProjectService::new().unwrap();
        writer.set_working(small_working());
        let project = tempdir().unwrap();
        save_as_ok(&writer, project.path());

        let config = tempdir().unwrap();
        let recents = recents_in(config.path());
        let service = ProjectService::new().unwrap();
        load_ok(&service, project.path());
        recents
            .record(service.directory().expect("load records the directory"))
            .unwrap();

        let listed = recents.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), project.path());
        assert!(listed[0].is_present());
    }

    #[test]
    fn remove_of_an_unlisted_path_is_a_noop() {
        let config = tempdir().unwrap();
        let keep = tempdir().unwrap();
        let other = tempdir().unwrap();
        let recents = recents_in(config.path());
        recents.record(keep.path()).unwrap();

        recents.remove(other.path()).unwrap();

        let listed = recents.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path(), keep.path());
    }
}
