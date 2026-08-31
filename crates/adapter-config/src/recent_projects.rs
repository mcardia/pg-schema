//! `JsonRecentProjectsStore`: persists the recent-projects list — project
//! directory paths only — as its own canonical JSON file
//! (`recent-projects.json`) under the XDG config directory
//! (`docs/reference/app-config.md`'s "Recent projects" section), following
//! the same conventions [`crate::JsonDefinitionStore`] established for
//! `connections.json`: canonical serialization, atomic writes, strict
//! schema validation on load, and corrupt-file recovery (backup, empty
//! list, a logged `WARN` plus [`JsonRecentProjectsStore::take_recovery_warning`]).
//!
//! ## Why this is a collection of paths, not a connections-style domain type
//!
//! The list is paths only — no title, no connection name, no host, no
//! credential (ADR-004). There is no `core` type to restore into and no
//! id-minting concern: `load`/`save` work directly on `Vec<PathBuf>`.
//! Re-opening an already-listed path, flagging a missing directory, and
//! offering remove are the app helper's job
//! (`crates/app/src/recent_projects.rs`), not this file's reader — this
//! store never stats the filesystem and never invents a list cap
//! (`docs/reference/app-config.md`: neither the owning spec nor the
//! shape names a maximum length).
//!
//! ## Corrupt-file recovery exposes a warning
//!
//! spec.md's "Recent projects" exception: "a corrupt recent-list file
//! resets to empty with a warning, never a crash." This store follows
//! Shared conventions item 5 in full, matching [`crate::JsonDefinitionStore`]
//! rather than language-override's silent narrowing: a recoverable file
//! is backed up, `load` returns `Ok` with an empty list, a `tracing::warn!`
//! event is emitted, and [`Self::take_recovery_warning`] exposes the same
//! reason. A missing file (the ordinary first-run case) is not a recovery
//! at all — `load` returns an empty list directly, with no backup, no
//! warning, nothing to log.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

use crate::XdgResolutionError;
use crate::connections::{first_available_backup_path, resolve_config_dir};

/// The file name every `JsonRecentProjectsStore` reads and writes,
/// directly under its configured base directory
/// (`docs/reference/app-config.md`: one JSON file per app-level concern —
/// this concern never shares `connections.json`'s file).
const FILE_NAME: &str = "recent-projects.json";

/// The only `formatVersion` this build understands, mirroring
/// `connections.rs`'s `FORMAT_VERSION` convention for this file
/// independently (`docs/reference/app-config.md`'s Versioning policy: each
/// file's `formatVersion` is its own concern's number, not shared).
const FORMAT_VERSION: u64 = 1;

/// Failure modes a [`JsonRecentProjectsStore`] operation can report to
/// its caller. Deliberately carries no `std::io::Error`/`serde_json::Error`
/// payload of its own — those are adapter-internal
/// ([`RecentProjectsFileError`]) detail folded into the `String` here via
/// `Display`, mirroring `pg_schema_core::ports::DefinitionStoreError`'s
/// own shape (though this type is not a core port: nothing outside this
/// crate currently needs `load`/`save` behind a trait object).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RecentProjectsStoreError {
    /// The list could not be loaded (beyond a recoverable corrupt file,
    /// which this store handles internally per spec.md's "resets to empty
    /// with a warning" exception).
    #[error("failed to load the recent-projects list: {0}")]
    LoadFailed(String),
    /// The list could not be saved.
    #[error("failed to save the recent-projects list: {0}")]
    SaveFailed(String),
}

/// Persists the recent-projects path list as canonical JSON
/// (`recent-projects.json`) under a configured base directory — the
/// directory itself, not the file path, exactly like
/// [`crate::JsonDefinitionStore`]. Production code resolves that directory
/// via [`JsonRecentProjectsStore::xdg`]; tests inject a tempdir directly
/// through [`JsonRecentProjectsStore::new`].
pub struct JsonRecentProjectsStore {
    config_dir: PathBuf,
    /// Set by `load` the moment it recovers from a corrupt file; read and
    /// cleared by [`Self::take_recovery_warning`]. Same `Mutex` rationale
    /// as `JsonDefinitionStore`: the payload is a `String`, both methods
    /// take `&self`, and this concern is written at most once per `load`.
    recovery_warning: Mutex<Option<String>>,
}

impl JsonRecentProjectsStore {
    /// Builds a store rooted at `config_dir`. The directory need not exist
    /// yet: `load` treats a missing directory exactly like a missing file
    /// (an empty list, no error), and `save` creates it on demand.
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
            recovery_warning: Mutex::new(None),
        }
    }

    /// Builds a store rooted at `$XDG_CONFIG_HOME/pg-schema`, falling back
    /// to `~/.config/pg-schema` when `$XDG_CONFIG_HOME` is unset or empty —
    /// the exact same base directory [`crate::JsonDefinitionStore::xdg`]
    /// resolves, via the shared [`resolve_config_dir`].
    pub fn xdg() -> Result<Self, XdgResolutionError> {
        let xdg_config_home = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        Ok(Self::new(resolve_config_dir(xdg_config_home, home)?))
    }

    fn file_path(&self) -> PathBuf {
        self.config_dir.join(FILE_NAME)
    }

    /// Loads the persisted path list. A missing file resolves to an empty
    /// `Vec` with no recovery, no backup, and no log event — the ordinary
    /// first-run case, not a corruption. A file that fails to parse, fails
    /// strict validation, or declares an unrecognized `formatVersion`
    /// recovers exactly like `connections.json` does: backed up, logged at
    /// `WARN`, recorded for [`Self::take_recovery_warning`], and this call
    /// still returns `Ok` with an empty list — never an error. Only a
    /// genuine I/O failure reading the file at all (permissions, the path
    /// being a directory, ...) surfaces as
    /// [`RecentProjectsStoreError::LoadFailed`].
    #[tracing::instrument(
        name = "config_store.load",
        skip(self),
        fields(concern = "recent_projects", path = %self.file_path().display()),
    )]
    pub fn load(&self) -> Result<Vec<PathBuf>, RecentProjectsStoreError> {
        let path = self.file_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let contents = fs::read_to_string(&path)
            .map_err(|source| RecentProjectsFileError::Read {
                path: path.clone(),
                source,
            })
            .map_err(load_failed)?;
        match parse_paths(&path, &contents) {
            Ok(paths) => Ok(paths),
            Err(cause) => self.recover_from_corrupt_file(&path, cause),
        }
    }

    /// Persists `paths`, replacing whatever was previously saved. See
    /// `docs/standards/logging-errors.md`'s Levels section ("save start and
    /// result... at INFO"): the span above brackets "start"/duration; the
    /// `tracing::info!` below closes the "result (with counts)" half.
    #[tracing::instrument(
        name = "config_store.save",
        skip(self, paths),
        fields(concern = "recent_projects", path = %self.file_path().display()),
    )]
    pub fn save(&self, paths: &[PathBuf]) -> Result<(), RecentProjectsStoreError> {
        fs::create_dir_all(&self.config_dir)
            .map_err(|source| RecentProjectsFileError::CreateConfigDir {
                path: self.config_dir.clone(),
                source,
            })
            .map_err(save_failed)?;
        let file =
            RecentProjectsFile::try_from_paths(paths, &self.file_path()).map_err(save_failed)?;
        let json = serde_json::to_string_pretty(&file)
            .map_err(|source| RecentProjectsFileError::Serialize { source })
            .map_err(save_failed)?;
        // `to_string_pretty` never emits a trailing newline; add one so the
        // file follows the usual text-file convention, matching
        // `connections.json`'s own save behavior.
        let contents = format!("{json}\n");
        write_atomically(&self.config_dir, &self.file_path(), contents.as_bytes())
            .map_err(save_failed)?;

        tracing::info!(count = paths.len(), "recent-projects.json saved");

        Ok(())
    }

    /// One-shot drain of the warning [`Self::load`] recorded on a
    /// corrupt-file recovery. A missing file never populates this slot.
    pub fn take_recovery_warning(&self) -> Option<String> {
        self.recovery_warning.lock().unwrap().take()
    }

    /// Non-consuming peek over the exact same slot
    /// [`Self::take_recovery_warning`] drains — matching
    /// `DefinitionStore::has_recovery_warning`.
    pub fn has_recovery_warning(&self) -> bool {
        self.recovery_warning.lock().unwrap().is_some()
    }
}

impl JsonRecentProjectsStore {
    /// Handles a [`parse_paths`] failure per docs/reference/app-config.md's
    /// corrupt-file recovery rule. Mirrors
    /// `JsonDefinitionStore::recover_from_corrupt_file` exactly, including
    /// escalating a failed backup rename as `LoadFailed` rather than
    /// claiming a clean recovery with the corrupt content still in place.
    fn recover_from_corrupt_file(
        &self,
        path: &Path,
        cause: RecentProjectsFileError,
    ) -> Result<Vec<PathBuf>, RecentProjectsStoreError> {
        let backup_path = first_available_backup_path(path);
        let cause_text = cause.to_string();

        fs::rename(path, &backup_path)
            .map_err(|source| RecentProjectsFileError::Backup {
                from: path.to_path_buf(),
                to: backup_path.clone(),
                cause: cause_text.clone(),
                source,
            })
            .map_err(load_failed)?;

        let reason = format!("{cause_text} (backed up to {})", backup_path.display());
        tracing::warn!(
            path = %path.display(),
            backup = %backup_path.display(),
            reason = %cause_text,
            "recent-projects.json is corrupt; recovered with an empty list",
        );
        *self.recovery_warning.lock().unwrap() = Some(reason);

        Ok(Vec::new())
    }
}

fn load_failed(err: RecentProjectsFileError) -> RecentProjectsStoreError {
    RecentProjectsStoreError::LoadFailed(err.to_string())
}

fn save_failed(err: RecentProjectsFileError) -> RecentProjectsStoreError {
    RecentProjectsStoreError::SaveFailed(err.to_string())
}

/// Parses and strictly validates `contents` (already read from `path`)
/// into a `Vec<PathBuf>`. Unknown fields, a missing required field, a
/// blank path, a duplicate path, or an unrecognized `formatVersion` all
/// surface as [`RecentProjectsFileError`] so the caller can recover.
fn parse_paths(path: &Path, contents: &str) -> Result<Vec<PathBuf>, RecentProjectsFileError> {
    let file: RecentProjectsFile =
        serde_json::from_str(contents).map_err(|source| RecentProjectsFileError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
    if file.format_version != FORMAT_VERSION {
        return Err(RecentProjectsFileError::UnsupportedFormatVersion {
            path: path.to_path_buf(),
            found: file.format_version,
        });
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut paths = Vec::with_capacity(file.paths.len());
    for (index, raw) in file.paths.into_iter().enumerate() {
        if raw.trim().is_empty() {
            return Err(RecentProjectsFileError::BlankPath {
                path: path.to_path_buf(),
                index,
            });
        }
        if !seen.insert(raw.clone()) {
            return Err(RecentProjectsFileError::DuplicatePath {
                path: path.to_path_buf(),
                index,
                entry: raw,
            });
        }
        paths.push(PathBuf::from(raw));
    }
    Ok(paths)
}

/// Writes `contents` to `dest` atomically: a uniquely named temp file is
/// written first in `dir`, then renamed into place, exactly like
/// `connections.rs`'s own `write_atomically` (docs/reference/app-config.md
/// Shared-conventions item 2). Not shared with `connections.rs`'s
/// implementation: that one returns `ConnectionsFileError`, a type
/// specific to the connections concern — same rationale as
/// `language_override.rs`'s own copy.
fn write_atomically(
    dir: &Path,
    dest: &Path,
    contents: &[u8],
) -> Result<(), RecentProjectsFileError> {
    let temp_path = dir.join(temp_file_name());
    fs::write(&temp_path, contents).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        RecentProjectsFileError::WriteTemp {
            path: temp_path.clone(),
            source,
        }
    })?;
    fs::rename(&temp_path, dest).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        RecentProjectsFileError::Rename {
            from: temp_path.clone(),
            to: dest.to_path_buf(),
            source,
        }
    })
}

/// A process-wide counter combined with the process id, so concurrent
/// `save` calls within one process never collide on the same temp file
/// name — mirrors `connections.rs`'s own `TEMP_FILE_COUNTER`, kept as an
/// independent counter since the files' temp names are already
/// disambiguated by `FILE_NAME`.
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_file_name() -> String {
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".{FILE_NAME}.tmp-{}-{counter}", std::process::id())
}

/// Failure modes specific to reading or writing `recent-projects.json`.
/// Carries `io`/`serde_json` payloads that must not leak into
/// [`RecentProjectsStoreError`] — [`load_failed`]/[`save_failed`]
/// stringify one of these via `Display`.
#[derive(Debug, Error)]
enum RecentProjectsFileError {
    #[error("cannot read {path}: {source}", path = path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("cannot create config directory {path}: {source}", path = path.display())]
    CreateConfigDir {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("{path} is not valid JSON: {source}", path = path.display())]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },

    #[error(
        "{path} declares formatVersion {found}, but this build only supports {FORMAT_VERSION}",
        path = path.display()
    )]
    UnsupportedFormatVersion { path: PathBuf, found: u64 },

    #[error("{path}, path #{index}: path must not be blank", path = path.display())]
    BlankPath { path: PathBuf, index: usize },

    #[error(
        "{path}, path #{index}: path is not valid UTF-8",
        path = path.display()
    )]
    NonUtf8Path { path: PathBuf, index: usize },

    #[error(
        "{path}, path #{index}: duplicate path {entry}",
        path = path.display()
    )]
    DuplicatePath {
        path: PathBuf,
        index: usize,
        entry: String,
    },

    #[error("cannot serialize the recent-projects file: {source}")]
    Serialize { source: serde_json::Error },

    #[error("cannot write temp file {path}: {source}", path = path.display())]
    WriteTemp {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error(
        "cannot rename {from} to {to}: {source}",
        from = from.display(),
        to = to.display()
    )]
    Rename {
        from: PathBuf,
        to: PathBuf,
        source: std::io::Error,
    },

    /// The corrupt-file recovery itself failed to back the file up —
    /// mirrors `ConnectionsFileError::Backup` exactly, including
    /// preserving the original corruption cause alongside the backup
    /// failure.
    #[error(
        "cannot back up corrupt file {from} to {to} (file was corrupt because: {cause}): {source}",
        from = from.display(),
        to = to.display()
    )]
    Backup {
        from: PathBuf,
        to: PathBuf,
        cause: String,
        source: std::io::Error,
    },
}

/// The canonical on-disk shape of `recent-projects.json` at
/// `formatVersion: 1` (`docs/reference/app-config.md`,
/// `docs/reference/recent-projects.schema.json`). Field order matches the
/// schema's `required` order and is also the order `serde_json` writes
/// struct fields in — this is what gives `save` its stable key order.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecentProjectsFile {
    format_version: u64,
    paths: Vec<String>,
}

impl RecentProjectsFile {
    /// Builds the on-disk shape from `paths` using the same uniqueness
    /// and non-blank rules [`parse_paths`] applies on load, so `save`
    /// cannot emit a file the next `load` would treat as corrupt.
    /// Non-UTF-8 `PathBuf`s are refused rather than rewritten via
    /// `to_string_lossy` (the on-disk items are JSON strings).
    fn try_from_paths(
        paths: &[PathBuf],
        file_path: &Path,
    ) -> Result<Self, RecentProjectsFileError> {
        let mut seen = std::collections::BTreeSet::new();
        let mut entries = Vec::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            let raw = path.to_str().ok_or(RecentProjectsFileError::NonUtf8Path {
                path: file_path.to_path_buf(),
                index,
            })?;
            if raw.trim().is_empty() {
                return Err(RecentProjectsFileError::BlankPath {
                    path: file_path.to_path_buf(),
                    index,
                });
            }
            if !seen.insert(raw.to_owned()) {
                return Err(RecentProjectsFileError::DuplicatePath {
                    path: file_path.to_path_buf(),
                    index,
                    entry: raw.to_owned(),
                });
            }
            entries.push(raw.to_owned());
        }
        Ok(Self {
            format_version: FORMAT_VERSION,
            paths: entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn write_raw(dir: &std::path::Path, contents: &str) {
        fs::write(dir.join("recent-projects.json"), contents).unwrap();
    }

    /// Asserts the corrupt-file recovery contract for a
    /// `recent-projects.json` already written into `dir` by the caller:
    /// `load` must succeed with an empty list (never an error), the
    /// corrupt file must be moved to its backup path, and the recovery
    /// must be surfaced through `take_recovery_warning`.
    fn assert_load_recovers(dir: &std::path::Path) -> String {
        let store = JsonRecentProjectsStore::new(dir);

        let loaded = store
            .load()
            .expect("a corrupt file must recover, never fail load");

        assert!(loaded.is_empty(), "recovery must start with an empty list");
        assert!(
            !dir.join("recent-projects.json").exists(),
            "the corrupt file must be moved out of the canonical path"
        );
        assert!(
            dir.join("recent-projects.json.corrupt").exists(),
            "the corrupt file must be backed up next to the original"
        );
        store
            .take_recovery_warning()
            .expect("a recovery must surface a warning through the store")
    }

    #[test]
    fn a_fresh_store_with_no_file_loads_an_empty_list() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert!(loaded.is_empty());
        assert_eq!(store.take_recovery_warning(), None);
    }

    #[test]
    fn load_does_not_create_any_file_or_directory() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("pg-schema");
        let store = JsonRecentProjectsStore::new(&config_dir);

        store.load().unwrap();

        assert!(!config_dir.exists());
    }

    #[test]
    fn save_then_load_round_trips_paths_in_most_recent_first_order() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let paths = vec![
            PathBuf::from("/home/alice/projects/acme"),
            PathBuf::from("/home/alice/projects/inventory"),
        ];

        store.save(&paths).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded, paths);
    }

    #[test]
    fn save_creates_the_config_directory_if_missing() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("pg-schema");
        let store = JsonRecentProjectsStore::new(&config_dir);

        store
            .save(&[PathBuf::from("/home/alice/projects/acme")])
            .unwrap();

        assert!(config_dir.join("recent-projects.json").exists());
    }

    #[test]
    fn save_writes_canonical_pretty_printed_json_with_stable_key_order() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        store
            .save(&[
                PathBuf::from("/home/alice/projects/acme"),
                PathBuf::from("/home/alice/projects/inventory"),
            ])
            .unwrap();

        let contents = fs::read_to_string(dir.path().join("recent-projects.json")).unwrap();
        let expected = "{\n\
             \x20\x20\"formatVersion\": 1,\n\
             \x20\x20\"paths\": [\n\
             \x20\x20\x20\x20\"/home/alice/projects/acme\",\n\
             \x20\x20\x20\x20\"/home/alice/projects/inventory\"\n\
             \x20\x20]\n\
             }\n";
        assert_eq!(contents, expected);
    }

    #[test]
    fn save_of_an_empty_list_writes_an_empty_paths_array() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        store.save(&[]).unwrap();

        let contents = fs::read_to_string(dir.path().join("recent-projects.json")).unwrap();
        assert_eq!(contents, "{\n  \"formatVersion\": 1,\n  \"paths\": []\n}\n");
    }

    #[test]
    fn save_overwrites_a_previously_saved_file() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        store
            .save(&[PathBuf::from("/home/alice/projects/acme")])
            .unwrap();

        store
            .save(&[PathBuf::from("/home/alice/projects/inventory")])
            .unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(
            loaded,
            vec![PathBuf::from("/home/alice/projects/inventory")]
        );
    }

    #[test]
    fn save_refuses_a_blank_path_and_leaves_the_previous_file_untouched() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let previous = vec![PathBuf::from("/home/alice/projects/acme")];
        store.save(&previous).unwrap();

        let error = store
            .save(&[
                PathBuf::from("/home/alice/projects/acme"),
                PathBuf::from(""),
            ])
            .unwrap_err();
        assert!(
            matches!(error, RecentProjectsStoreError::SaveFailed(ref message) if message.contains("must not be blank")),
            "expected SaveFailed naming a blank path, got {error:?}"
        );
        assert_eq!(store.load().unwrap(), previous);
    }

    #[test]
    fn save_refuses_a_whitespace_only_path_and_leaves_the_previous_file_untouched() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let previous = vec![PathBuf::from("/home/alice/projects/acme")];
        store.save(&previous).unwrap();

        let error = store.save(&[PathBuf::from("   ")]).unwrap_err();
        assert!(
            matches!(error, RecentProjectsStoreError::SaveFailed(ref message) if message.contains("must not be blank")),
            "expected SaveFailed naming a blank path, got {error:?}"
        );
        assert_eq!(store.load().unwrap(), previous);
    }

    #[test]
    fn save_refuses_duplicate_paths_and_leaves_the_previous_file_untouched() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let previous = vec![PathBuf::from("/home/alice/projects/acme")];
        store.save(&previous).unwrap();

        let error = store
            .save(&[
                PathBuf::from("/home/alice/projects/acme"),
                PathBuf::from("/home/alice/projects/acme"),
            ])
            .unwrap_err();
        assert!(
            matches!(error, RecentProjectsStoreError::SaveFailed(ref message) if message.contains("duplicate path")),
            "expected SaveFailed naming a duplicate, got {error:?}"
        );
        assert_eq!(store.load().unwrap(), previous);
    }

    #[cfg(unix)]
    #[test]
    fn save_refuses_a_non_utf8_path_and_leaves_the_previous_file_untouched() {
        use std::os::unix::ffi::OsStrExt;

        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let previous = vec![PathBuf::from("/home/alice/projects/acme")];
        store.save(&previous).unwrap();

        let non_utf8 = PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/\x80"));
        let error = store.save(&[non_utf8]).unwrap_err();
        assert!(
            matches!(error, RecentProjectsStoreError::SaveFailed(ref message) if message.contains("not valid UTF-8")),
            "expected SaveFailed naming a non-UTF-8 path, got {error:?}"
        );
        assert_eq!(store.load().unwrap(), previous);
    }

    #[test]
    fn save_leaves_no_stray_temporary_file_behind() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        store
            .save(&[PathBuf::from("/home/alice/projects/acme")])
            .unwrap();

        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            vec![std::ffi::OsString::from("recent-projects.json")]
        );
    }

    #[test]
    fn save_never_writes_a_host_or_credential_field() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        store
            .save(&[PathBuf::from("/home/alice/projects/acme")])
            .unwrap();

        let contents = fs::read_to_string(dir.path().join("recent-projects.json")).unwrap();
        for forbidden in ["host", "password", "user", "credential", "title"] {
            assert!(
                !contents.contains(forbidden),
                "recent-projects.json must never store {forbidden}, got: {contents}"
            );
        }
    }

    #[test]
    fn save_cleans_up_the_temp_file_when_the_final_rename_fails() {
        let dir = tempdir().unwrap();
        let dest = dir.path().join("recent-projects.json");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("keep.txt"), b"occupied").unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        let result = store.save(&[PathBuf::from("/home/alice/projects/acme")]);

        assert!(
            matches!(result, Err(RecentProjectsStoreError::SaveFailed(_))),
            "expected a SaveFailed error, got {result:?}"
        );
        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            vec![std::ffi::OsString::from("recent-projects.json")],
            "no stray temp file should remain after a failed rename"
        );
    }

    #[test]
    fn load_recovers_from_a_file_that_is_not_valid_json() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");

        let warning = assert_load_recovers(dir.path());

        assert!(
            warning.contains("not valid JSON"),
            "the warning must state why the file was judged corrupt, got: {warning}"
        );
    }

    #[test]
    fn load_recovers_from_an_unknown_top_level_field() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "paths": [], "extra": true}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_missing_required_field() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1}"#);

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_an_unsupported_format_version() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 2, "paths": []}"#);

        let warning = assert_load_recovers(dir.path());

        assert!(
            warning.contains("formatVersion 2"),
            "the warning must mention the unrecognized formatVersion, got: {warning}"
        );
    }

    #[test]
    fn load_recovers_from_a_blank_path() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1, "paths": ["   "]}"#);

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_duplicate_path() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1, "paths": ["/a", "/a"]}"#);

        let warning = assert_load_recovers(dir.path());

        assert!(
            warning.contains("duplicate"),
            "the warning must mention the duplicate path, got: {warning}"
        );
    }

    #[test]
    fn load_recovers_from_a_title_or_host_object_instead_of_a_path_string() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "paths": [{"path": "/a", "title": "Acme", "host": "db"}]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn a_missing_file_never_triggers_recovery_or_a_warning() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert!(loaded.is_empty());
        assert!(
            !dir.path().join("recent-projects.json.corrupt").exists(),
            "a missing file must never produce a backup"
        );
        assert_eq!(store.take_recovery_warning(), None);
    }

    #[test]
    fn an_unreadable_path_hard_fails_without_attempting_recovery() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("recent-projects.json")).unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        let result = store.load();

        assert!(
            matches!(result, Err(RecentProjectsStoreError::LoadFailed(_))),
            "expected a LoadFailed error, got {result:?}"
        );
        assert!(!dir.path().join("recent-projects.json.corrupt").exists());
        assert_eq!(store.take_recovery_warning(), None);
    }

    #[test]
    fn a_second_corrupt_load_does_not_clobber_an_existing_backup() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "first corrupt contents");
        let store = JsonRecentProjectsStore::new(dir.path());
        store.load().unwrap();
        assert!(dir.path().join("recent-projects.json.corrupt").exists());

        write_raw(dir.path(), "second corrupt contents");
        let loaded = store.load().unwrap();

        assert!(loaded.is_empty());
        assert!(dir.path().join("recent-projects.json.corrupt.1").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("recent-projects.json.corrupt")).unwrap(),
            "first corrupt contents",
            "the first backup must survive untouched"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("recent-projects.json.corrupt.1")).unwrap(),
            "second corrupt contents"
        );
    }

    #[test]
    fn after_recovering_from_a_corrupt_file_a_fresh_save_and_reload_round_trips_normally() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonRecentProjectsStore::new(dir.path());

        let loaded = store.load().unwrap();
        assert!(loaded.is_empty());
        assert!(store.take_recovery_warning().is_some());

        let paths = vec![PathBuf::from("/home/alice/projects/acme")];
        store.save(&paths).unwrap();
        let reloaded = store.load().unwrap();

        assert_eq!(reloaded, paths);
        assert_eq!(store.take_recovery_warning(), None);
        assert!(
            dir.path().join("recent-projects.json.corrupt").exists(),
            "the original corrupt backup must remain untouched by the later save"
        );
    }

    #[test]
    fn take_recovery_warning_is_one_shot_and_a_later_recovery_repopulates_it() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonRecentProjectsStore::new(dir.path());
        store.load().unwrap();

        let first = store.take_recovery_warning();
        assert!(first.is_some());
        assert_eq!(store.take_recovery_warning(), None);

        write_raw(dir.path(), "still not json");
        store.load().unwrap();

        let second = store.take_recovery_warning();
        assert!(second.is_some());
        assert_ne!(first, second);
    }

    #[test]
    fn has_recovery_warning_peeks_without_draining() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());

        assert!(!store.has_recovery_warning());

        write_raw(dir.path(), "not json at all");
        store.load().unwrap();

        assert!(store.has_recovery_warning());
        assert!(store.has_recovery_warning());

        let taken = store.take_recovery_warning();
        assert!(taken.is_some());
        assert!(!store.has_recovery_warning());
    }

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
    fn load_emits_a_span_named_config_store_load() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.load().unwrap();
        });

        assert!(
            buf.contents().contains("config_store.load"),
            "expected a config_store.load span in: {}",
            buf.contents()
        );
    }

    #[test]
    fn save_emits_a_span_named_config_store_save() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.save(&[]).unwrap();
        });

        assert!(
            buf.contents().contains("config_store.save"),
            "expected a config_store.save span in: {}",
            buf.contents()
        );
    }

    #[test]
    fn save_emits_an_info_result_event_carrying_the_path_count() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store
                .save(&[PathBuf::from("/a"), PathBuf::from("/b")])
                .unwrap();
        });

        let contents = buf.contents();
        assert!(
            contents.contains("recent-projects.json saved"),
            "expected a save-result event in: {contents}"
        );
        assert!(
            contents.contains("count=2"),
            "expected the result event to carry the saved path count in: {contents}"
        );
    }

    #[test]
    fn load_of_a_corrupt_file_emits_a_warn_event() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonRecentProjectsStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.load().unwrap();
        });

        let contents = buf.contents();
        assert!(
            contents.contains("WARN"),
            "expected a WARN event in: {contents}"
        );
        assert!(
            contents.to_lowercase().contains("corrupt"),
            "expected the warning to mention corruption in: {contents}"
        );
    }

    #[test]
    fn load_of_a_missing_file_emits_no_warn_event() {
        let dir = tempdir().unwrap();
        let store = JsonRecentProjectsStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.load().unwrap();
        });

        assert!(
            !buf.contents().contains("WARN"),
            "a missing file is not corrupt and must not warn, got: {}",
            buf.contents()
        );
    }
}
