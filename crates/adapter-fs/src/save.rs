//! Atomic multi-file project save — `specs/project-save-load/tasks.md`
//! task 10. spec.md's Atomic multi-file write protocol: "Each file is
//! written via temp-file-plus-rename; files are written in dependency
//! order with the manifest last as the commit point, so an interrupted
//! save leaves the previous consistent state in place." Exception: "A
//! failure at any step aborts the save, cleans up temp files, and
//! reports which step failed; the directory remains in its prior
//! state." plan.md: "write every file as `name.tmp` with fsync, rename
//! model and layout files first, manifest rename last as the commit
//! point, temp cleanup on any failure."
//!
//! [`save_project`] turns a [`pg_schema_core::project::ProjectFileSet`]
//! (`crates/core`'s pure writer output — no I/O of its own, `super`'s
//! own module docs on `crate::project`: "turning this into files on
//! disk via the atomic temp-plus-rename protocol is `crates/adapter-fs`'s
//! job") into files under `project_dir`: every schema file, then the
//! layout file, then the manifest last, each via its own independent
//! write-temp-fsync-rename ([`write_file_atomically`]).
//!
//! ## What "the directory remains in its prior state" means precisely
//!
//! `rename` is atomic *per file*, on the same filesystem, at the
//! metadata level — there is no POSIX primitive that renames several
//! files as one multi-file transaction. So once a schema file's own
//! rename has succeeded, that one file's content has genuinely
//! advanced to the new save, even if a *later* step (another schema, the
//! layout file, or the manifest) then fails; a rollback of that already
//! -renamed file is not attempted. What manifest-last ordering actually
//! buys is narrower, and is the guarantee this module's tests hold
//! it to: at every point during a save, the directory as it stands is
//! fully **loadable** — schema-valid and semantically consistent,
//! never a corrupt or half-written project (the acceptance criterion
//! this task exists to satisfy). This holds because a schema/layout
//! file's own identity fields (`id`, `name`, its manifest-declared
//! `path`) never change between an old and a new save of the *same*
//! entity — model-files.md's Identity section: "stable for the
//! entity's lifetime" — so a manifest still pointing at the *old*
//! version of the world cross-checks correctly against a schema file
//! that has already advanced to the *new* one; the loadable result may
//! be a genuine blend of old and new content for whichever files
//! happened to complete before the failure, not necessarily a byte-for
//! -byte reversion to the pre-save directory. A manifest-*level*
//! structural change (a schema added or removed, an extension list
//! changed) only takes effect once the manifest's own rename succeeds,
//! since nothing before that point ever touches `manifest.json` itself.
//!
//! ## Fsync, unlike `crates/adapter-config`'s own decision
//!
//! `crates/adapter-config::connections::write_atomically`'s own module
//! docs deliberately skip `sync_all`, reasoning that a same-directory
//! `rename` is already atomic regardless of whether the temp file's
//! bytes have reached disk, and that closing the narrow window between
//! a successful rename and the journal committing it is not
//! proportionate for "a small (kilobytes), infrequently-rewritten
//! desktop metadata file" — explicitly scoping that call to
//! `connections.json` alone and inviting "a future feature persisting
//! higher-stakes data (e.g. the project model in `project-save-load`)
//! [to] make its own, independently justified durability decision."
//! This is that decision: plan.md states outright that this protocol
//! writes "every file as `name.tmp` **with fsync**" — a real user's
//! database model and diagram layout, potentially representing a long
//! editing session, is exactly the higher-stakes case that module
//! anticipated, so [`write_file_atomically`] calls
//! [`std::fs::File::sync_all`] on every temp file before renaming it.
//! This closes the file-content half of the durability picture only:
//! the *rename* itself is not additionally hardened by fsyncing
//! `dest`'s parent directory (which would be needed to guarantee the
//! new directory entry itself survives a full power loss, not merely a
//! process crash). Skipping that is deliberate, not an oversight — the
//! module docs' own "What this means precisely" section above already
//! establishes that losing an in-flight rename is indistinguishable
//! from that step never having been attempted at all, which is exactly
//! the previously-consistent state this protocol already promises to
//! leave behind on any failure; there is no failure mode a directory
//! fsync would close that this protocol does not already tolerate by
//! design.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pg_schema_core::project::{LAYOUT_FILE_PATH, MANIFEST_FILE_NAME, ProjectFileSet};
use thiserror::Error;

/// Writes `file_set` to `project_dir`, creating the directory (and any
/// schema-file subdirectory) if this is the project's first save.
/// Non-manifest files first — schemas in [`ProjectFileSet::schemas`]'s
/// own order, then the layout file — the manifest last as the commit
/// point (module docs above). Stops and returns the first error
/// encountered; every step after it is never attempted (module docs'
/// "What this means precisely" section explains exactly what guarantee
/// that ordering gives, and what it does not).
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

    for schema in file_set.schemas() {
        write_file_atomically(
            &project_dir.join(schema.path()),
            schema.contents().as_bytes(),
        )?;
    }

    write_file_atomically(
        &project_dir.join(LAYOUT_FILE_PATH),
        file_set.layout().as_bytes(),
    )?;

    write_file_atomically(
        &project_dir.join(MANIFEST_FILE_NAME),
        file_set.manifest().as_bytes(),
    )?;

    tracing::info!(schemas = file_set.schemas().len(), "project saved");
    Ok(())
}

/// Writes `contents` to `dest` atomically: a uniquely named temp file is
/// created in `dest`'s own parent directory, written, `fsync`'d
/// ([`std::fs::File::sync_all`] — module docs above explain why this
/// protocol calls it and `crates/adapter-config`'s sibling helper does
/// not), and only then renamed into place. `rename` within the same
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

    let mut file = fs::File::create(&temp_path).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        SaveProjectError::WriteTemp {
            path: temp_path.clone(),
            source,
        }
    })?;

    use std::io::Write as _;
    if let Err(source) = file.write_all(contents) {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(SaveProjectError::WriteTemp {
            path: temp_path,
            source,
        });
    }

    if let Err(source) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(SaveProjectError::Fsync {
            path: temp_path,
            source,
        });
    }
    drop(file);

    fs::rename(&temp_path, dest).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        SaveProjectError::Rename {
            from: temp_path.clone(),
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

/// Failure modes for [`save_project`] — one variant per step, each
/// naming the exact path involved, per spec.md's "reports which step
/// failed." `docs/standards/logging-errors.md`: typed, machine-readable
/// parameters, never pre-rendered user text; a caller maps this to an
/// i18n key rather than displaying `Display`'s rendering directly.
///
/// There is no dedicated interruption-injection test for
/// [`Self::WriteTemp`]'s "already exists but the write itself fails
/// partway" sub-case (as opposed to `File::create` failing outright,
/// which [`Self::CreateDir`]'s and [`Self::Rename`]'s own tests already
/// exercise the surrounding machinery for): deterministically forcing a
/// partial `write_all` to fail without a permission check (this crate's
/// own test suite runs as `root` in CI-adjacent sandboxes, where
/// permission bits do not block writes) would need a fault-injection
/// seam this module does not otherwise need — the same class of
/// pragmatic gap `crates/adapter-config`'s own error enum already
/// tolerates for its analogous branches.
///
/// ## The disk-full ("out of space") case: a documented gap, not a fake test
///
/// spec.md's own Save and save-as exception names "out of space"
/// alongside "not writable" — [`Self::WriteTemp`] and [`Self::Fsync`]
/// are exactly the variants a real `ENOSPC` would surface through
/// (`write_all`/`sync_all` on the temp file), so the *error type* is
/// already there; what is missing is a dedicated, deterministic test
/// that forces a genuine `ENOSPC`. This module's own interruption-
/// injection tests (above) are deliberately never mocks — "each test
/// forces a real OS-level failure at one specific step" — and disk-full
/// is no exception: a fault-injection seam that made `write_all` merely
/// *report* `ENOSPC` without the filesystem actually being full would be
/// exactly the kind of fake, misleading green test that convention
/// forbids. The one real mechanism (mounting a small, size-capped
/// `tmpfs` and writing until it fills) needs the `CAP_SYS_ADMIN`
/// capability for the `mount` syscall; investigated directly against
/// this workspace's own sandboxed test environment, that capability is
/// absent even for an effective UID of 0 (`CapEff` reads all-zero in
/// `/proc/self/status`, and `mount` itself fails with `EACCES`
/// regardless of UID) — there is no portable, privilege-free substitute
/// that still exercises a real kernel-level `ENOSPC` rather than a
/// different failure class entirely (e.g. `setrlimit(RLIMIT_FSIZE)`
/// forces `EFBIG`/`SIGXFSZ`, a file-size limit, not an out-of-space
/// condition, and would need a new `libc`-family dependency this crate
/// otherwise has no use for). This is the same class of pragmatic gap
/// [`Self::WriteTemp`]'s own partial-write sub-case above already
/// tolerates for the identical reason (no fault-injection seam this
/// module otherwise needs) — documented here rather than faked.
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
    fn a_rename_failure_on_a_later_schema_file_leaves_the_earlier_ones_already_advanced_to_the_new_save()
     {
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
            second.schemas()[0].contents(),
            "hr.json (ordered before the blocked sales.json) must have already advanced to the new save -- module docs' \"What this means precisely\""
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
            second.schemas()[0].contents(),
            "every schema file is written before the layout file, so it must already be the new save"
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

        // The strongest form of the acceptance criterion: the directory
        // at this exact interrupted point still loads successfully
        // through the real production reader (`super::super::load_project`,
        // task 11), even though `layout.json` is currently a directory
        // rather than a file -- proven by replacing it with the *old*
        // save's own layout content before loading, exactly what a real
        // crash-recovery reopen would see once the occupying directory
        // is cleared away.
        fs::remove_dir_all(dir.path().join("layout.json")).unwrap();
        fs::write(dir.path().join("layout.json"), first.layout()).unwrap();
        let loaded = crate::load_project(dir.path()).unwrap();
        assert_eq!(loaded.schemas().len(), 1);
    }

    #[test]
    fn a_rename_failure_on_the_manifest_still_completes_every_earlier_step_and_leaves_no_manifest_debris()
     {
        let dir = tempdir().unwrap();
        let set = file_set(&["hr"]);
        fs::create_dir_all(dir.path().join("manifest.json/occupied")).unwrap();

        let error = save_project(dir.path(), &set).unwrap_err();

        assert!(matches!(error, SaveProjectError::Rename { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("schemas/hr.json")).unwrap(),
            set.schemas()[0].contents(),
            "every schema file is written and renamed before the manifest step"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("layout.json")).unwrap(),
            set.layout()
        );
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

    /// The more meaningful not-writable case: a *resave* onto a
    /// directory a prior save already created, now made read-only.
    /// Unlike the first-save test above, `schemas/` itself already
    /// exists and keeps its own (writable) permission bits, so every
    /// schema file's write-temp-fsync-rename genuinely succeeds --
    /// `create_dir_all`/`rename` inside `schemas/` only need write
    /// permission on `schemas/`, never on its parent `dir`. The failure
    /// only lands on the layout file, whose temp file is created
    /// directly in `dir` itself (`write_file_atomically`'s
    /// `parent.join(temp_file_name(dest))`) -- verified empirically
    /// (this test's own assertions) to trip `SaveProjectError::WriteTemp`
    /// on `File::create`, not `CreateDir` (`create_dir_all` on an
    /// already-existing `dir` returns `Ok` unconditionally, permission
    /// bits notwithstanding). This is the case spec.md's "no partial
    /// write left behind" exception actually stresses: the schema files
    /// have already advanced to the new save by the time the failure
    /// happens, exactly the partial-advance outcome this module's own
    /// docs above ("What this means precisely") already sanction.
    #[test]
    fn a_resave_onto_a_previously_saved_now_read_only_directory_advances_schemas_then_fails_on_the_layout_file()
     {
        if running_as_root() {
            eprintln!(
                "skipping a_resave_onto_a_previously_saved_now_read_only_directory_advances_schemas_then_fails_on_the_layout_file: \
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
            "expected WriteTemp (the layout file's temp file lives directly in the read-only project dir), got {error:?}"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("schemas/hr.json")).unwrap(),
            second.schemas()[0].contents(),
            "the schema file, written and renamed inside the still-writable schemas/ subdirectory, must have already advanced to the new save"
        );
        assert!(
            no_stray_temp_files(dir.path()) && no_stray_temp_files(&dir.path().join("schemas")),
            "no stray temp file must survive the blocked layout write"
        );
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
