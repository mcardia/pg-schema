//! Atomic project save with durable undo recovery (ADR-007; project-save-load task 10).
//!
//! The adapter locks the project directory, recovers any pending transaction,
//! and stages the complete new file set alongside a journal of original bytes.
//! Publication of that journal precedes every public replacement. Schemas and
//! layout are renamed first; the staged manifest is renamed last as commit.
//! Recovery identifies the committed manifest by inode, including saves whose
//! manifest bytes do not change. Otherwise it restores every original file.
//!
//! Recovery retains its source bytes until every restoration completes, so an
//! interrupted recovery can be retried. File and parent-directory fsync order
//! journal publication, replacements, and retirement. Public paths and JSON
//! shapes remain unchanged; private artifacts are documented in
//! docs/reference/model-files.md. Storage paths are checked for symlinks before
//! mutations, and temporary files are created exclusively.
//!
//! A save failure returns its original typed error. If rollback also fails,
//! its path and source are logged and the journal remains for the next attempt.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pg_schema_core::project::ProjectFileSet;
#[cfg(test)]
use pg_schema_core::project::{LAYOUT_FILE_PATH, MANIFEST_FILE_NAME};
use thiserror::Error;

#[path = "recovery.rs"]
pub(crate) mod recovery;

#[cfg(test)]
use recovery::{interrupt_after_replacement, interrupt_during_recovery_after_restoring};

/// Writes `file_set` to `project_dir`, creating the directory (and any
/// schema-file subdirectory) if this is the project's first save.
/// Non-manifest files first — schemas in [`ProjectFileSet::schemas`]'s
/// own order, then the layout file — the manifest last as the commit
/// point. A failed operation restores originals where possible, retaining
/// the recovery journal if restoration fails.
#[tracing::instrument(
    name = "adapter_fs.save_project",
    skip(file_set),
    fields(path = %project_dir.display()),
)]
pub fn save_project(project_dir: &Path, file_set: &ProjectFileSet) -> Result<(), SaveProjectError> {
    fs::create_dir_all(project_dir).map_err(|source| SaveProjectError::CreateDir {
        path: project_dir.to_path_buf(),
        source,
    })?;

    let _lock = recovery::lock(project_dir).map_err(recovery::save_error)?;
    recovery::recover(project_dir).map_err(recovery::save_error)?;
    recovery::save(project_dir, file_set)?;

    tracing::info!(schemas = file_set.schemas().len(), "project saved");
    Ok(())
}

/// Writes `contents` to `dest` atomically: a uniquely named temp file is
/// created in `dest`'s own parent directory, written, `fsync`'d
/// ([`std::fs::File::sync_all`]), and only then renamed into place.
/// Exclusive creation rejects pre-existing entries, including symlinks.
/// `rename` within the same
/// directory is atomic on POSIX filesystems, so a crash mid-write never
/// leaves a partial file at `dest` — the temp file is removed on every
/// failing step (write, fsync, or rename), so nothing is left behind
/// either way.
fn write_file_atomically(dest: &Path, contents: &[u8]) -> Result<(), SaveProjectError> {
    let parent = dest.parent().expect(
        "every destination this module builds is project_dir.join(a relative path), which always has a parent",
    );
    fs::create_dir_all(parent).map_err(|source| SaveProjectError::CreateDir {
        path: parent.to_path_buf(),
        source,
    })?;

    let temp_path = parent.join(temp_file_name(dest));
    write_file_using_temp(dest, contents, &temp_path)
}

fn write_file_using_temp(
    dest: &Path,
    contents: &[u8],
    temp_path: &Path,
) -> Result<(), SaveProjectError> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp_path)
        .map_err(|source| SaveProjectError::WriteTemp {
            path: temp_path.to_path_buf(),
            source,
        })?;

    use std::io::Write as _;
    if let Err(source) = file.write_all(contents) {
        drop(file);
        let _ = fs::remove_file(temp_path);
        return Err(SaveProjectError::WriteTemp {
            path: temp_path.to_path_buf(),
            source,
        });
    }

    if let Err(source) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(temp_path);
        return Err(SaveProjectError::Fsync {
            path: temp_path.to_path_buf(),
            source,
        });
    }
    drop(file);

    fs::rename(temp_path, dest).map_err(|source| {
        let _ = fs::remove_file(temp_path);
        SaveProjectError::Rename {
            from: temp_path.to_path_buf(),
            to: dest.to_path_buf(),
            source,
        }
    })
}

/// A process-wide counter combined with the process id, so concurrent
/// [`save_project`] calls within one process (or across processes)
/// never collide on the same temp file name — mirrors
/// `crates/adapter-config::connections::temp_file_name`'s own
/// convention, extended with the destination's own file name since one
/// [`save_project`] call writes several temp files at once, each
/// needing a distinct name.
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_file_name(dest: &Path) -> String {
    let file_name = dest
        .file_name()
        .expect("every destination this module builds has a file name")
        .to_string_lossy();
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".{file_name}.tmp-{}-{counter}", std::process::id())
}

/// Save I/O errors carry the exact failing path for the UI's existing mapping.
/// Preparation/recovery I/O uses `WriteTemp`; public replacement uses `Rename`.
/// The initial save error is retained if rollback fails; the secondary failure
/// is logged and the pending journal remains available for recovery.
///
/// A genuine disk-full test still requires a constrained filesystem unavailable
/// in the test environment. Write/fsync errors retain their typed variants;
/// interruption and real filesystem-error tests cover transaction recovery.
#[derive(Debug, Error)]
pub enum SaveProjectError {
    #[error("cannot create directory {path}: {source}", path = path.display())]
    CreateDir { path: PathBuf, source: io::Error },

    #[error("cannot write temp file {path}: {source}", path = path.display())]
    WriteTemp { path: PathBuf, source: io::Error },

    #[error("cannot fsync temp file {path}: {source}", path = path.display())]
    Fsync { path: PathBuf, source: io::Error },

    #[error(
        "cannot rename {from} to {to}: {source}",
        from = from.display(),
        to = to.display()
    )]
    Rename {
        from: PathBuf,
        to: PathBuf,
        source: io::Error,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::layout::LayoutSnapshot;
    use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
    use pg_schema_core::project::{ProjectWriteInput, write_project};
    use tempfile::tempdir;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn schema_with_comment(
        schema_id: &str,
        schema_name: &str,
        comment: Option<&str>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            comment.map(str::to_string),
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

    /// A real [`ProjectFileSet`] with `schema_names.len()` schemas, built
    /// through the real `pg_schema_core::project` writer — never a
    /// hand-rolled JSON string — so every test here exercises the exact
    /// shape `save_project`'s real callers will pass.
    fn file_set(schema_names: &[&str]) -> ProjectFileSet {
        file_set_with_comment(schema_names, None)
    }

    /// Like [`file_set`], but every schema carries `comment` — the
    /// before/after variation the resave-interruption tests below need:
    /// a *second* [`file_set`] call with the same `schema_names` alone
    /// would be byte-identical to the first (`write_project` and every
    /// domain constructor it feeds are pure functions of their
    /// arguments, `crates/core/src/project/writer.rs`'s own
    /// `a_resave_of_the_same_input_is_byte_identical` test proves this
    /// directly) and so could never actually distinguish "already
    /// advanced to this later save" from "never touched since an
    /// earlier one" — this is what lets those tests tell the two apart.
    fn file_set_with_comment(schema_names: &[&str], comment: Option<&str>) -> ProjectFileSet {
        let schemas: Vec<SchemaModel> = schema_names
            .iter()
            .map(|n| schema_with_comment(&format!("sch_{n}"), n, comment))
            .collect();
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);
        write_project(&input).unwrap()
    }

    /// Every regular file directly under `dir`, sorted, by file name —
    /// test shorthand for asserting exactly which files a save left
    /// behind (and, by absence, that no stray temp file survived).
    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// True when no entry directly under `dir` has `.tmp` in its name —
    /// every interruption test's "no debris left behind" assertion,
    /// shared in one place.
    fn no_stray_temp_files(dir: &Path) -> bool {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .all(|entry| !entry.file_name().to_string_lossy().contains(".tmp"))
    }

    // -- Happy path -------------------------------------------------------

    #[test]
    fn atomic_temp_creation_never_follows_or_removes_an_existing_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let target = outside.path().join("valuable");
        fs::write(&target, "original external bytes").unwrap();
        let dest = dir.path().join("result");
        let temp = dir.path().join("hostile-temp");
        symlink(&target, &temp).unwrap();

        let result = write_file_using_temp(&dest, b"replacement", &temp);

        assert!(matches!(result, Err(SaveProjectError::WriteTemp { .. })));
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "original external bytes"
        );
        assert!(temp.is_symlink(), "a colliding entry is not ours to remove");
        assert!(!dest.exists());
    }

    #[test]
    fn a_failed_rollback_logs_its_path_and_source_and_preserves_the_original_error() {
        let dir = tempdir().unwrap();
        save_project(dir.path(), &file_set(&["hr"])).unwrap();
        let blocked = dir.path().join("schemas/hr.json");
        recovery::block_after_journal(blocked.clone());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        let error = tracing::subscriber::with_default(subscriber, || {
            save_project(dir.path(), &file_set_with_comment(&["hr"], Some("new"))).unwrap_err()
        });

        assert!(matches!(error, SaveProjectError::Rename { ref to, .. } if to == &blocked));
        assert!(
            dir.path()
                .join(".pg-schema-save-pending/journal.json")
                .is_file()
        );
        let log = buf.contents();
        assert!(
            log.contains("project rollback failed"),
            "missing secondary failure: {log}"
        );
        assert!(
            log.contains(&blocked.display().to_string()),
            "missing recovery path: {log}"
        );
        assert!(log.contains("source="), "missing recovery source: {log}");
    }

    #[test]
    fn first_save_creates_the_manifest_schemas_dir_and_layout_file_with_exact_contents() {
        let dir = tempdir().unwrap();
        let set = file_set(&["hr", "sales"]);

        save_project(dir.path(), &set).unwrap();

        assert_eq!(
            file_names(dir.path()),
            ["layout.json", "manifest.json", "schemas"],
            "the root must contain exactly these three entries -- model-files.md's own File layout convention"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("manifest.json")).unwrap(),
            set.manifest()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("layout.json")).unwrap(),
            set.layout()
        );
        for schema in set.schemas() {
            assert_eq!(
                fs::read_to_string(dir.path().join(schema.path())).unwrap(),
                schema.contents(),
                "schema file {} must match the writer's own contents exactly",
                schema.path()
            );
        }
    }

    #[test]
    fn a_resave_with_different_content_overwrites_every_file_and_leaves_no_debris() {
        let dir = tempdir().unwrap();
        save_project(dir.path(), &file_set(&["hr"])).unwrap();

        let second = file_set(&["hr", "sales"]);
        save_project(dir.path(), &second).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join("manifest.json")).unwrap(),
            second.manifest()
        );
        assert_eq!(
            file_names(&dir.path().join("schemas")),
            ["hr.json", "sales.json"]
        );
        assert!(
            no_stray_temp_files(dir.path()) && no_stray_temp_files(&dir.path().join("schemas")),
            "no stray temp file must survive a successful save"
        );
    }

    #[test]
    fn a_project_with_no_schemas_still_writes_a_manifest_and_layout_file() {
        let dir = tempdir().unwrap();

        save_project(dir.path(), &file_set(&[])).unwrap();

        assert!(dir.path().join("manifest.json").is_file());
        assert!(dir.path().join("layout.json").is_file());
    }

    fn replacement_file_set(
        schemas: &[(&str, &str, Option<&str>)],
        automatic_layout: bool,
    ) -> ProjectFileSet {
        let schemas: Vec<SchemaModel> = schemas
            .iter()
            .map(|(schema_id, schema_name, comment)| {
                schema_with_comment(schema_id, schema_name, *comment)
            })
            .collect();
        let mut layout = LayoutSnapshot::new();
        if automatic_layout {
            layout.set_layout_mode(pg_schema_core::layout::LayoutMode::Automatic);
        }
        write_project(&ProjectWriteInput::new(&schemas, &[], &layout)).unwrap()
    }

    fn assert_public_files_match(dir: &Path, expected: &ProjectFileSet) {
        assert_eq!(
            fs::read_to_string(dir.join(MANIFEST_FILE_NAME)).unwrap(),
            expected.manifest(),
            "the manifest must identify one complete committed file set"
        );
        assert_eq!(
            fs::read_to_string(dir.join(LAYOUT_FILE_PATH)).unwrap(),
            expected.layout(),
            "the layout must come from the same committed file set as the manifest"
        );
        for schema in expected.schemas() {
            assert_eq!(
                fs::read_to_string(dir.join(schema.path())).unwrap(),
                schema.contents(),
                "schema file {} must come from the same committed file set",
                schema.path()
            );
        }
        assert!(
            !file_names(dir)
                .iter()
                .any(|name| name.starts_with(".pg-schema-save-")),
            "successful recovery must remove private transaction artifacts"
        );
    }

    #[test]
    fn interrupted_resaves_recover_a_complete_old_or_new_project_at_every_replacement_boundary() {
        let first = replacement_file_set(
            &[
                ("sch_hr_before", "hr", Some("before hr")),
                ("sch_sales_before", "sales", Some("before sales")),
            ],
            false,
        );
        // `hr` deliberately keeps its public file name while receiving a
        // fresh identity, exactly the delete/recreate case F02 found. Both
        // schemas and the layout also change, so a mixed recovery cannot
        // accidentally satisfy this assertion.
        let second = replacement_file_set(
            &[
                ("sch_hr_after", "hr", Some("after hr")),
                ("sch_sales_after", "sales", Some("after sales")),
            ],
            true,
        );
        assert_ne!(first.manifest(), second.manifest());
        assert_ne!(first.layout(), second.layout());

        for boundary in [
            "journal",
            "schemas/hr.json",
            "schemas/sales.json",
            LAYOUT_FILE_PATH,
            MANIFEST_FILE_NAME,
        ] {
            let dir = tempdir().unwrap();
            save_project(dir.path(), &first).unwrap();

            let _interruption = interrupt_after_replacement(boundary);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                save_project(dir.path(), &second).unwrap();
            }));
            assert!(
                result.is_err(),
                "the test hook must interrupt after {boundary}"
            );
            drop(_interruption);

            let loaded = crate::load_project(dir.path()).unwrap();
            let expected = if boundary == MANIFEST_FILE_NAME {
                &second
            } else {
                &first
            };
            assert_public_files_match(dir.path(), expected);
            assert_eq!(
                loaded.schemas().len(),
                expected.schemas().len(),
                "the production loader must consume the recovered committed set"
            );
        }
    }

    #[test]
    fn identical_manifest_bytes_still_distinguish_commit_from_rollback() {
        let first = file_set(&["hr"]);
        let second = file_set_with_comment(&["hr"], Some("new contents"));
        assert_eq!(first.manifest(), second.manifest());
        for boundary in [
            "journal",
            "schemas/hr.json",
            LAYOUT_FILE_PATH,
            MANIFEST_FILE_NAME,
        ] {
            let dir = tempdir().unwrap();
            save_project(dir.path(), &first).unwrap();
            let interruption = interrupt_after_replacement(boundary);
            assert!(std::panic::catch_unwind(|| save_project(dir.path(), &second)).is_err());
            drop(interruption);
            crate::load_project(dir.path()).unwrap();
            assert_public_files_match(
                dir.path(),
                if boundary == MANIFEST_FILE_NAME {
                    &second
                } else {
                    &first
                },
            );
        }
    }

    #[test]
    fn a_new_save_recovers_an_interrupted_first_save_before_starting() {
        let first = file_set(&["hr", "sales"]);
        let second = file_set(&["hr"]);
        for boundary in [
            "journal",
            "schemas/hr.json",
            "schemas/sales.json",
            LAYOUT_FILE_PATH,
        ] {
            let dir = tempdir().unwrap();
            let interruption = interrupt_after_replacement(boundary);
            assert!(std::panic::catch_unwind(|| save_project(dir.path(), &first)).is_err());
            drop(interruption);
            save_project(dir.path(), &second).unwrap();
            assert_public_files_match(dir.path(), &second);
            assert!(!dir.path().join("schemas/sales.json").exists());
            crate::load_project(dir.path()).unwrap();
        }
    }

    #[test]
    fn an_interrupted_recovery_remains_recoverable_on_the_next_load() {
        let first = replacement_file_set(
            &[
                ("sch_hr_before", "hr", Some("before hr")),
                ("sch_sales_before", "sales", Some("before sales")),
            ],
            false,
        );
        let second = replacement_file_set(
            &[
                ("sch_hr_after", "hr", Some("after hr")),
                ("sch_sales_after", "sales", Some("after sales")),
            ],
            true,
        );
        let dir = tempdir().unwrap();
        save_project(dir.path(), &first).unwrap();

        let _save_interruption = interrupt_after_replacement("schemas/hr.json");
        let interrupted_save = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            save_project(dir.path(), &second).unwrap();
        }));
        assert!(interrupted_save.is_err());
        drop(_save_interruption);

        let _recovery_interruption = interrupt_during_recovery_after_restoring("schemas/hr.json");
        let interrupted_recovery = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::load_project(dir.path()).unwrap();
        }));
        assert!(
            interrupted_recovery.is_err(),
            "the recovery hook must interrupt a real restore operation"
        );
        drop(_recovery_interruption);

        let loaded = crate::load_project(dir.path()).unwrap();
        assert_public_files_match(dir.path(), &first);
        assert_eq!(loaded.schemas().len(), first.schemas().len());
    }

    // -- Interruption injection -------------------------------------------
    // Each test forces a real OS-level failure at one specific step —
    // never a mock — matching this workspace's own established
    // convention (`crates/adapter-config::connections`'s
    // `save_cleans_up_the_temp_file_when_the_final_rename_fails`), and
    // deliberately root-proof (a permission-bit test would pass
    // spuriously under this crate's own `root` test-runner sandbox):
    // renaming a regular file onto a non-empty directory, or creating a
    // directory where a plain file already sits, both fail at the VFS
    // level unconditionally, never as a permission check.

    #[test]
    fn a_rename_failure_on_the_first_schema_file_leaves_everything_else_untouched() {
        let dir = tempdir().unwrap();
        let set = file_set(&["hr", "sales"]);
        fs::create_dir_all(dir.path().join("schemas")).unwrap();
        // Pre-occupy hr.json's destination with a non-empty directory --
        // `fs::rename` of a regular file can never land on it.
        let blocked = dir.path().join("schemas/hr.json");
        fs::create_dir_all(blocked.join("occupied")).unwrap();

        let error = save_project(dir.path(), &set).unwrap_err();

        assert!(matches!(error, SaveProjectError::Rename { .. }));
        assert!(
            !dir.path().join("manifest.json").exists(),
            "the manifest -- the commit point -- must never be written when an earlier step fails"
        );
        assert!(!dir.path().join("layout.json").exists());
        assert!(
            !dir.path().join("schemas/sales.json").exists(),
            "sales.json comes after hr.json in schema order and must never be attempted"
        );
        assert_eq!(
            file_names(&dir.path().join("schemas")),
            ["hr.json"],
            "hr.json's pre-existing occupied directory must remain -- and no stray temp file beside it"
        );
    }

    #[test]
    fn a_blocked_later_schema_preserves_earlier_schema_contents() {
        let dir = tempdir().unwrap();
        save_project(dir.path(), &file_set(&["hr", "sales"])).unwrap();
        // Same schemas, but genuinely different contents this time (module
        // docs on `file_set_with_comment`) -- so the assertion below can
        // tell "hr.json was rewritten" apart from "hr.json was left as it
        // stood after the first save."
        let second = file_set_with_comment(&["hr", "sales"], Some("v2"));
        let blocked = dir.path().join("schemas/sales.json");
        fs::remove_file(&blocked).unwrap();
        fs::create_dir_all(blocked.join("occupied")).unwrap();

        let error = save_project(dir.path(), &second).unwrap_err();

        assert!(matches!(error, SaveProjectError::Rename { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("schemas/hr.json")).unwrap(),
            file_set(&["hr", "sales"]).schemas()[0].contents(),
            "preflight failure must preserve the earlier schema"
        );
        assert_eq!(
            file_names(&dir.path().join("schemas")),
            ["hr.json", "sales.json"],
            "no stray temp file left beside the blocked sales.json"
        );
    }

    #[test]
    fn a_rename_failure_on_the_layout_file_leaves_a_still_loadable_directory_on_the_old_manifest() {
        let dir = tempdir().unwrap();
        let first = file_set(&["hr"]);
        save_project(dir.path(), &first).unwrap();
        // A later save that both changes an existing schema's contents
        // and adds a new one -- genuinely different from `first` in both
        // its schema file *and* its manifest (a second schema changes
        // `manifest.json`'s own `schemas` array; module docs on
        // `file_set_with_comment` explain why a same-shaped resave alone
        // would not distinguish "already advanced" from "untouched").
        let second = file_set_with_comment(&["hr", "sales"], Some("v2"));
        assert_ne!(
            first.schemas()[0].contents(),
            second.schemas()[0].contents(),
            "the schema fixture must actually differ for this test to prove anything"
        );
        assert_ne!(
            first.manifest(),
            second.manifest(),
            "the manifest fixture must actually differ, or the assertion below could pass even if the manifest step ran"
        );
        fs::remove_file(dir.path().join("layout.json")).unwrap();
        fs::create_dir_all(dir.path().join("layout.json/occupied")).unwrap();

        let error = save_project(dir.path(), &second).unwrap_err();

        assert!(matches!(error, SaveProjectError::Rename { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("schemas/hr.json")).unwrap(),
            first.schemas()[0].contents(),
            "a blocked layout must preserve the prior schema"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("manifest.json")).unwrap(),
            first.manifest(),
            "the manifest step, after the blocked layout step, must never be attempted -- the old manifest survives untouched"
        );
        assert!(
            no_stray_temp_files(dir.path()),
            "no stray layout or manifest temp file must survive the blocked rename"
        );

        // Repair the deliberately damaged destination before reopening;
        // the failed save must have left all other prior files intact.
        fs::remove_dir_all(dir.path().join("layout.json")).unwrap();
        fs::write(dir.path().join("layout.json"), first.layout()).unwrap();
        let loaded = crate::load_project(dir.path()).unwrap();
        assert_eq!(loaded.schemas().len(), 1);
    }

    #[test]
    fn a_blocked_manifest_prevents_all_public_file_replacements() {
        let dir = tempdir().unwrap();
        let set = file_set(&["hr"]);
        fs::create_dir_all(dir.path().join("manifest.json/occupied")).unwrap();

        let error = save_project(dir.path(), &set).unwrap_err();

        assert!(matches!(error, SaveProjectError::Rename { .. }));
        assert!(!dir.path().join("schemas/hr.json").exists());
        assert!(!dir.path().join("layout.json").exists());
        assert!(
            no_stray_temp_files(dir.path()),
            "no stray manifest temp file must survive the blocked rename"
        );
    }

    #[test]
    fn a_create_dir_failure_reports_create_dir_and_touches_nothing() {
        let dir = tempdir().unwrap();
        // Occupy the schemas/ directory's own path with a plain file, so
        // `create_dir_all` fails deterministically (a directory can never
        // be created where a regular file already exists) -- root-proof,
        // unlike a permission-bit test.
        fs::write(dir.path().join("schemas"), "not a directory").unwrap();

        let error = save_project(dir.path(), &file_set(&["hr"])).unwrap_err();

        assert!(matches!(error, SaveProjectError::CreateDir { .. }));
        assert!(
            !dir.path().join("manifest.json").exists(),
            "nothing after the failed schemas/ dir creation must ever run"
        );
        assert!(!dir.path().join("layout.json").exists());
    }

    #[test]
    fn every_rename_failure_reports_the_exact_destination_path() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("schemas")).unwrap();
        let blocked = dir.path().join("schemas/hr.json");
        fs::create_dir_all(blocked.join("occupied")).unwrap();

        let error = save_project(dir.path(), &file_set(&["hr"])).unwrap_err();

        match error {
            SaveProjectError::Rename { to, .. } => assert_eq!(to, blocked),
            other => panic!("expected a Rename error, got {other:?}"),
        }
    }

    // -- Not-writable -----------------------------------------------------
    // spec.md's Save and save-as exception: "Target directory not
    // writable or out of space: specific error, no partial write left
    // behind." Unlike the interruption-injection tests above (VFS-level
    // failures that trip unconditionally, root or not), a not-writable
    // target is inherently a permission check -- root bypasses Unix
    // permission checks entirely, so this test must detect and skip
    // gracefully when running as root, exactly the precedent
    // `crates/adapter-config::connections`'s own
    // `a_failed_backup_rename_still_reports_the_original_corruption_cause`
    // establishes (`running_as_root` below mirrors that helper verbatim).

    /// Detects an effective UID of 0 by reading `/proc/self/status` --
    /// mirrors `crates/adapter-config::connections::running_as_root`
    /// verbatim (module docs there: this project is Linux-only, so
    /// `/proc` is always available). Root bypasses Unix permission
    /// checks entirely, which would silently defeat the permission-based
    /// failure the test below relies on.
    fn running_as_root() -> bool {
        fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find(|line| line.starts_with("Uid:"))
                    .map(|line| line.split_whitespace().nth(1) == Some("0"))
            })
            .unwrap_or(false)
    }

    #[test]
    fn a_not_writable_project_directory_reports_create_dir_and_leaves_no_partial_write() {
        if running_as_root() {
            eprintln!(
                "skipping a_not_writable_project_directory_reports_create_dir_and_leaves_no_partial_write: \
                 running as root bypasses the permission check this test relies on"
            );
            return;
        }

        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        // A fresh, empty, read-only directory -- this is a *first* save,
        // not a resave (the sibling test below,
        // `a_resave_onto_a_previously_saved_now_read_only_directory_...`,
        // covers the resave case, which trips a different variant). The
        // first step `save_project` attempts here is creating the
        // `schemas/` subdirectory, which needs write permission on `dir`
        // itself -- verified empirically (this test's own assertion
        // below) to be the step that actually trips, ahead of any
        // `write_temp`/`rename` step ever being attempted.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let result = save_project(dir.path(), &file_set(&["hr"]));

        // Restore write permission immediately, before any assertion
        // that could panic, so the tempdir's own `Drop` cleanup never
        // fails regardless of outcome -- the identical ordering
        // `connections.rs`'s own precedent uses.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

        let error = result.unwrap_err();
        assert!(
            matches!(error, SaveProjectError::CreateDir { .. }),
            "expected CreateDir (the schemas/ subdirectory creation is the first step that needs write permission on the project directory itself), got {error:?}"
        );
        assert!(
            !dir.path().join("manifest.json").exists(),
            "no partial write must be left behind"
        );
        assert!(!dir.path().join("schemas").exists());
    }

    /// A read-only project root prevents journal preparation even when
    /// the schemas subdirectory itself remains writable.
    #[test]
    fn a_read_only_project_directory_preserves_all_prior_files() {
        if running_as_root() {
            eprintln!(
                "skipping a_read_only_project_directory_preserves_all_prior_files: \
                 running as root bypasses the permission check this test relies on"
            );
            return;
        }

        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        save_project(dir.path(), &file_set(&["hr"])).unwrap();

        let second = file_set_with_comment(&["hr"], Some("v2"));
        assert_ne!(
            file_set(&["hr"]).schemas()[0].contents(),
            second.schemas()[0].contents(),
            "the schema fixture must actually differ for this test to prove anything"
        );
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let result = save_project(dir.path(), &second);

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

        let error = result.unwrap_err();
        assert!(
            matches!(error, SaveProjectError::WriteTemp { .. }),
            "expected WriteTemp for journal preparation in the read-only project dir, got {error:?}"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("schemas/hr.json")).unwrap(),
            file_set(&["hr"]).schemas()[0].contents(),
            "failure to prepare a journal must leave prior schemas intact"
        );
        assert!(
            no_stray_temp_files(dir.path()) && no_stray_temp_files(&dir.path().join("schemas")),
            "no stray temp file must survive the blocked layout write"
        );
    }

    // -- Read-only directory holding a recovery artifact --------------
    // Recovery runs before the first read and mutates the directory: it
    // discards an unpublished preparing directory and retires a committed
    // journal. A non-writable directory that still holds either artifact is
    // therefore refused with `ReadFile` naming the artifact, and loads once
    // the directory is writable again
    // (docs/decisions.md `readonly-recovery-artifact`).

    /// Loads `dir` while it is non-writable and returns the refusal's path.
    /// Write permission is restored before the caller asserts anything, so
    /// the tempdir's `Drop` cleanup never fails.
    fn load_refused_while_read_only(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        let result = crate::load_project(dir);
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        match result {
            Err(crate::LoadProjectError::ReadFile { path, .. }) => path,
            Err(other) => panic!("expected ReadFile naming the artifact, got {other:?}"),
            Ok(_) => panic!("a read-only directory holding a recovery artifact must be refused"),
        }
    }

    #[test]
    fn a_read_only_directory_with_a_stale_preparing_dir_is_refused_naming_it_and_loads_once_writable()
     {
        if running_as_root() {
            eprintln!(
                "skipping a_read_only_directory_with_a_stale_preparing_dir_is_refused_naming_it_and_loads_once_writable: \
                 running as root bypasses the permission check this test relies on"
            );
            return;
        }
        let first = replacement_file_set(&[("sch_hr", "hr", Some("original"))], false);
        let dir = tempdir().unwrap();
        save_project(dir.path(), &first).unwrap();
        // The `interrupt_after_replacement` checkpoints fire only after the
        // journal rename and never leave a preparing directory, so the stale
        // artifact is created by hand.
        let preparing = dir.path().join(".pg-schema-save-preparing");
        fs::create_dir(&preparing).unwrap();

        let refused = load_refused_while_read_only(dir.path());

        assert_eq!(refused, preparing, "the refusal must name the artifact");
        crate::load_project(dir.path()).unwrap();
        assert_public_files_match(dir.path(), &first);
    }

    #[test]
    fn a_read_only_directory_with_a_committed_unretired_journal_is_refused_naming_it_and_loads_once_writable()
     {
        if running_as_root() {
            eprintln!(
                "skipping a_read_only_directory_with_a_committed_unretired_journal_is_refused_naming_it_and_loads_once_writable: \
                 running as root bypasses the permission check this test relies on"
            );
            return;
        }
        let first = replacement_file_set(&[("sch_hr_before", "hr", Some("before"))], false);
        let second = replacement_file_set(&[("sch_hr_after", "hr", Some("after"))], false);
        let dir = tempdir().unwrap();
        save_project(dir.path(), &first).unwrap();
        // Interrupted right after the manifest rename: the new set is
        // committed and the journal is not yet retired.
        let interruption = interrupt_after_replacement(MANIFEST_FILE_NAME);
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            save_project(dir.path(), &second).unwrap();
        }));
        drop(interruption);
        assert!(
            interrupted.is_err(),
            "the test hook must interrupt the save"
        );
        let pending = dir.path().join(".pg-schema-save-pending");
        assert!(pending.is_dir(), "the committed journal must be unretired");

        let refused = load_refused_while_read_only(dir.path());

        assert_eq!(refused, pending, "the refusal must name the artifact");
        crate::load_project(dir.path()).unwrap();
        assert_public_files_match(dir.path(), &second);
    }

    #[test]
    fn a_writable_directory_discards_a_stale_preparing_dir_and_loads() {
        let first = replacement_file_set(&[("sch_hr", "hr", Some("original"))], false);
        let dir = tempdir().unwrap();
        save_project(dir.path(), &first).unwrap();
        let preparing = dir.path().join(".pg-schema-save-preparing");
        fs::create_dir(&preparing).unwrap();

        crate::load_project(dir.path()).unwrap();

        // `load_project` never reads the preparing directory, so a bare
        // loads-Ok assertion would survive recovery skipping the discard.
        assert!(
            !preparing.exists(),
            "recovery must discard the stale preparing directory"
        );
        assert_public_files_match(dir.path(), &first);
    }

    // -- Disk-full ----------------------------------------------------
    // spec.md's Save and save-as exception also names "out of space" --
    // module docs on `SaveProjectError` below explain why this crate's
    // own test suite has no dedicated deterministic test for it, the
    // same documented-gap posture already established for
    // `SaveProjectError::WriteTemp`'s partial-write sub-case.

    // -- Tracing --------------------------------------------------------
    // Mirrors `crates/adapter-config::connections`'s own
    // `load_emits_a_span_named_config_store_load`/
    // `save_emits_an_info_result_event_carrying_the_definition_count`
    // tests -- the identical `docs/standards/logging-errors.md`
    // convention (a span bracketing the operation, an INFO event
    // carrying the result count) applied here to `save_project`.

    /// Mirrors `connections.rs`'s own `SharedBuffer` test helper of the
    /// same shape.
    #[derive(Clone, Default)]
    struct SharedBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn contents(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl std::io::Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn capturing_subscriber(buf: SharedBuffer) -> impl tracing::Subscriber + Send + Sync {
        use tracing_subscriber::fmt::format::FmtSpan;
        use tracing_subscriber::prelude::*;

        let layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_span_events(FmtSpan::CLOSE)
            .with_writer(move || buf.clone());
        tracing_subscriber::registry().with(layer)
    }

    #[test]
    fn save_project_emits_a_span_named_adapter_fs_save_project() {
        let dir = tempdir().unwrap();
        let set = file_set(&["hr"]);
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            save_project(dir.path(), &set).unwrap();
        });

        assert!(
            buf.contents().contains("adapter_fs.save_project"),
            "expected an adapter_fs.save_project span in: {}",
            buf.contents()
        );
    }

    #[test]
    fn save_project_emits_an_info_result_event_carrying_the_schema_count() {
        let dir = tempdir().unwrap();
        let set = file_set(&["hr", "sales"]);
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            save_project(dir.path(), &set).unwrap();
        });

        let contents = buf.contents();
        assert!(
            contents.contains("project saved"),
            "expected a save-result event in: {contents}"
        );
        assert!(
            contents.contains("schemas=2"),
            "expected the result event to carry the saved schema count in: {contents}"
        );
    }
}
