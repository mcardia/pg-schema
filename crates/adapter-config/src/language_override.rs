//! `JsonLanguageOverrideStore`: persists the user's language override —
//! `"system"` (the default) or a specific catalog identifier — as its own
//! canonical JSON file (`language-override.json`) under the XDG config
//! directory (`docs/reference/app-config.md`'s "Language override"
//! section), following the same conventions
//! [`crate::JsonDefinitionStore`] established for `connections.json`:
//! canonical serialization, atomic writes, strict schema validation on
//! load, and corrupt-file recovery (backup, default state, a logged
//! `WARN`).
//!
//! ## Why this is not a `connections.json`-style collection
//!
//! The value here is a single scalar, not a collection, so this module has
//! no domain-level "collection" type to restore into and no id-minting
//! concern — `load`/`save` work directly on [`LanguageOverrideValue`].
//!
//! ## Why `LanguageOverrideValue` duplicates `ui`'s `LanguageOverride`
//!
//! `crates/ui/src/i18n/selector.rs` already defines the consumer-facing
//! `LanguageOverride { System, Specific(String) }` enum this file's value
//! ultimately feeds. This module does not import it: `adapter-config` is an
//! adapter crate that depends on `pg-schema-core` only (hexagonal
//! layering, ADR-003) — it must never depend on `ui`, which is the
//! composition-time consumer, not a dependency of an adapter. Task 9 (the
//! settings-picker wiring) is where the two enums meet and get mapped to
//! each other; until then, this crate's own [`LanguageOverrideValue`] is
//! the adapter-level representation task 9 will consume.
//!
//! ## Corrupt/missing-value recovery is "silent" by design
//!
//! `specs/i18n/spec.md`'s "Settings language picker" functional
//! requirement states its exception plainly: "A corrupt or missing
//! persisted value falls back to `'system'` silently." This module reads
//! that as a deliberate narrowing of `docs/reference/app-config.md`'s
//! general Shared-conventions item 5 ("a warning states why") for this one
//! concern: unlike [`crate::JsonDefinitionStore`], which exposes
//! `take_recovery_warning()` as a port-level channel a caller can surface
//! to the user, this store exposes no equivalent method at all. The
//! `tracing::warn!` event `load` still emits on a genuine recovery
//! satisfies the general convention at the log/diagnostic layer
//! (docs/standards/logging-errors.md names "corrupt-file recoveries" as
//! `WARN`-worthy on their own terms); what is deliberately absent is any
//! further API surface a caller could use to show the user something. A
//! missing file (the ordinary first-run case) is not a recovery at all —
//! `load` returns `LanguageOverrideValue::System` directly, with no
//! backup, no warning, nothing to log.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

use crate::XdgResolutionError;
use crate::connections::{first_available_backup_path, resolve_config_dir};

/// The file name every `JsonLanguageOverrideStore` reads and writes,
/// directly under its configured base directory
/// (`docs/reference/app-config.md`: one JSON file per app-level concern —
/// this concern never shares `connections.json`'s file).
const FILE_NAME: &str = "language-override.json";

/// The only `formatVersion` this build understands, mirroring
/// `connections.rs`'s `FORMAT_VERSION` convention for this file
/// independently (`docs/reference/app-config.md`'s Versioning policy: each
/// file's `formatVersion` is its own concern's number, not shared).
const FORMAT_VERSION: u64 = 1;

/// The literal `override` value that selects the detected system locale —
/// spec.md's default. Any other non-blank value is a specific catalog
/// identifier, matched by exact, case-sensitive string equality: this
/// module never treats a differently-cased spelling (e.g. `"System"`) as
/// the sentinel — it round-trips as `LanguageOverrideValue::Specific`
/// instead, exactly like any other unrecognized identifier (see the module
/// doc's "no normalization" note).
const SYSTEM_SENTINEL: &str = "system";

/// The value [`JsonLanguageOverrideStore`] persists — the adapter-level
/// mirror of `crates/ui/src/i18n/selector.rs`'s `LanguageOverride` (see the
/// module doc for why this crate defines its own copy instead of importing
/// that one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageOverrideValue {
    /// Follow the detected system locale — the default.
    System,
    /// Always use this exact, verbatim catalog identifier. Never
    /// normalized or validated against a catalog registry by this store:
    /// staleness (a specific identifier that no longer names a registered
    /// catalog) is discovered later, by the language selector at
    /// resolution time, not here.
    ///
    /// The non-blank, non-`"system"` invariant a well-formed identifier
    /// must satisfy is likewise not enforced here on `save` — it lives
    /// upstream, in the catalog registry that mints identifiers
    /// (machine-authored, never blank, never literally `"system"`; task 9
    /// only ever saves a value that already came from there). See this
    /// module's `tests` for the deliberate save/load asymmetry that
    /// results if that invariant is ever violated anyway.
    Specific(String),
}

/// Failure modes a [`JsonLanguageOverrideStore`] operation can report to
/// its caller. Deliberately carries no `std::io::Error`/`serde_json::Error`
/// payload of its own — those are adapter-internal
/// ([`LanguageOverrideFileError`]) detail folded into the `String` here via
/// `Display`, mirroring `pg_schema_core::ports::DefinitionStoreError`'s own
/// shape (though this type is not a core port: nothing outside this crate
/// currently needs `load`/`save` behind a trait object).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LanguageOverrideStoreError {
    /// The value could not be loaded (beyond a recoverable corrupt file,
    /// which this store handles internally per spec.md's "silently"
    /// exception).
    #[error("failed to load the language override: {0}")]
    LoadFailed(String),
    /// The value could not be saved.
    #[error("failed to save the language override: {0}")]
    SaveFailed(String),
}

/// Persists the language-override value as canonical JSON
/// (`language-override.json`) under a configured base directory — the
/// directory itself, not the file path, exactly like
/// [`crate::JsonDefinitionStore`]. Production code resolves that directory
/// via [`JsonLanguageOverrideStore::xdg`]; tests inject a tempdir directly
/// through [`JsonLanguageOverrideStore::new`].
pub struct JsonLanguageOverrideStore {
    config_dir: PathBuf,
}

impl JsonLanguageOverrideStore {
    /// Builds a store rooted at `config_dir`. The directory need not exist
    /// yet: `load` treats a missing directory exactly like a missing file
    /// (the system default, no error), and `save` creates it on demand.
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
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

    /// Loads the persisted override. A missing file resolves to
    /// [`LanguageOverrideValue::System`] with no recovery, no backup, and
    /// no log event — the ordinary first-run case, not a corruption (see
    /// the module doc). A file that fails to parse, fails strict
    /// validation, or declares an unrecognized `formatVersion` recovers
    /// exactly like `connections.json` does: backed up, logged at `WARN`,
    /// and this call still returns `Ok` with the system default — never an
    /// error. Only a genuine I/O failure reading the file at all
    /// (permissions, the path being a directory, ...) surfaces as
    /// [`LanguageOverrideStoreError::LoadFailed`].
    #[tracing::instrument(
        name = "config_store.load",
        skip(self),
        fields(concern = "language_override", path = %self.file_path().display()),
    )]
    pub fn load(&self) -> Result<LanguageOverrideValue, LanguageOverrideStoreError> {
        let path = self.file_path();
        if !path.exists() {
            return Ok(LanguageOverrideValue::System);
        }
        let contents = fs::read_to_string(&path)
            .map_err(|source| LanguageOverrideFileError::Read {
                path: path.clone(),
                source,
            })
            .map_err(load_failed)?;
        match parse_language_override(&path, &contents) {
            Ok(value) => Ok(value),
            Err(cause) => self.recover_from_corrupt_file(&path, cause),
        }
    }

    /// Persists `value`, replacing whatever was previously saved. See
    /// `docs/standards/logging-errors.md`'s Levels section ("save start and
    /// result... at INFO"): the span above brackets "start"/duration; the
    /// `tracing::info!` below closes the "result" half, naming the saved
    /// value.
    #[tracing::instrument(
        name = "config_store.save",
        skip(self, value),
        fields(concern = "language_override", path = %self.file_path().display()),
    )]
    pub fn save(&self, value: &LanguageOverrideValue) -> Result<(), LanguageOverrideStoreError> {
        fs::create_dir_all(&self.config_dir)
            .map_err(|source| LanguageOverrideFileError::CreateConfigDir {
                path: self.config_dir.clone(),
                source,
            })
            .map_err(save_failed)?;
        let json = serde_json::to_string_pretty(&LanguageOverrideFile::from(value))
            .map_err(|source| LanguageOverrideFileError::Serialize { source })
            .map_err(save_failed)?;
        // `to_string_pretty` never emits a trailing newline; add one so the
        // file follows the usual text-file convention, matching
        // `connections.json`'s own save behavior.
        let contents = format!("{json}\n");
        write_atomically(&self.config_dir, &self.file_path(), contents.as_bytes())
            .map_err(save_failed)?;

        tracing::info!(value = %describe(value), "language-override.json saved");

        Ok(())
    }
}

impl JsonLanguageOverrideStore {
    /// Handles a [`parse_language_override`] failure. See the module doc's
    /// "Corrupt/missing-value recovery is silent by design" section for why
    /// this deliberately has no port-level notice channel analogous to
    /// `DefinitionStore::take_recovery_warning`. The one error this *can*
    /// still return is a failure to perform the backup rename itself,
    /// mirroring `JsonDefinitionStore::recover_from_corrupt_file` exactly.
    fn recover_from_corrupt_file(
        &self,
        path: &Path,
        cause: LanguageOverrideFileError,
    ) -> Result<LanguageOverrideValue, LanguageOverrideStoreError> {
        let backup_path = first_available_backup_path(path);
        let cause_text = cause.to_string();

        fs::rename(path, &backup_path)
            .map_err(|source| LanguageOverrideFileError::Backup {
                from: path.to_path_buf(),
                to: backup_path.clone(),
                cause: cause_text.clone(),
                source,
            })
            .map_err(load_failed)?;

        tracing::warn!(
            path = %path.display(),
            backup = %backup_path.display(),
            reason = %cause_text,
            "language-override.json is corrupt; recovered with the system default",
        );

        Ok(LanguageOverrideValue::System)
    }
}

fn load_failed(err: LanguageOverrideFileError) -> LanguageOverrideStoreError {
    LanguageOverrideStoreError::LoadFailed(err.to_string())
}

fn save_failed(err: LanguageOverrideFileError) -> LanguageOverrideStoreError {
    LanguageOverrideStoreError::SaveFailed(err.to_string())
}

/// The string form [`LanguageOverrideValue`] persists and logs as —
/// `SYSTEM_SENTINEL` for `System`, the identifier itself for `Specific`.
fn describe(value: &LanguageOverrideValue) -> &str {
    match value {
        LanguageOverrideValue::System => SYSTEM_SENTINEL,
        LanguageOverrideValue::Specific(identifier) => identifier,
    }
}

/// Parses and strictly validates `contents` (already read from `path`) into
/// a [`LanguageOverrideValue`].
fn parse_language_override(
    path: &Path,
    contents: &str,
) -> Result<LanguageOverrideValue, LanguageOverrideFileError> {
    let file: LanguageOverrideFile =
        serde_json::from_str(contents).map_err(|source| LanguageOverrideFileError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
    if file.format_version != FORMAT_VERSION {
        return Err(LanguageOverrideFileError::UnsupportedFormatVersion {
            path: path.to_path_buf(),
            found: file.format_version,
        });
    }
    if file.override_.trim().is_empty() {
        return Err(LanguageOverrideFileError::BlankOverride {
            path: path.to_path_buf(),
        });
    }
    Ok(if file.override_ == SYSTEM_SENTINEL {
        LanguageOverrideValue::System
    } else {
        LanguageOverrideValue::Specific(file.override_)
    })
}

/// Writes `contents` to `dest` atomically: a uniquely named temp file is
/// written first in `dir`, then renamed into place, exactly like
/// `connections.rs`'s own `write_atomically` (docs/reference/app-config.md
/// Shared-conventions item 2). Not shared with `connections.rs`'s
/// implementation: that one returns `ConnectionsFileError`, a type specific
/// to the connections concern, and generalizing it into a
/// concern-agnostic error type is a larger refactor than this task's scope
/// warrants (AGENTS.md: one task, one commit-sized change) — the ~15 lines
/// of write-then-rename mechanics below are simple enough that independent,
/// per-concern copies carry little drift risk, consistent with
/// `connections.rs`'s own "backup-file naming is an adapter implementation
/// detail" framing for the sibling piece of this same mechanism.
fn write_atomically(
    dir: &Path,
    dest: &Path,
    contents: &[u8],
) -> Result<(), LanguageOverrideFileError> {
    let temp_path = dir.join(temp_file_name());
    fs::write(&temp_path, contents).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        LanguageOverrideFileError::WriteTemp {
            path: temp_path.clone(),
            source,
        }
    })?;
    fs::rename(&temp_path, dest).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        LanguageOverrideFileError::Rename {
            from: temp_path.clone(),
            to: dest.to_path_buf(),
            source,
        }
    })
}

/// A process-wide counter combined with the process id, so concurrent
/// `save` calls within one process never collide on the same temp file
/// name — mirrors `connections.rs`'s own `TEMP_FILE_COUNTER`, kept as an
/// independent counter since the two files' temp names are already
/// disambiguated by `FILE_NAME` and never collide with each other.
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_file_name() -> String {
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".{FILE_NAME}.tmp-{}-{counter}", std::process::id())
}

/// Failure modes specific to reading or writing `language-override.json`.
/// Carries `io`/`serde_json` payloads that must not leak into
/// `LanguageOverrideStoreError` (docs/standards/TESTING.md pure-core guard,
/// applied at this crate's own public boundary) — [`load_failed`]/
/// [`save_failed`] stringify one of these via `Display`.
#[derive(Debug, Error)]
enum LanguageOverrideFileError {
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

    #[error("{path}: override must not be blank", path = path.display())]
    BlankOverride { path: PathBuf },

    #[error("cannot serialize the language override file: {source}")]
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
    /// mirrors `ConnectionsFileError::Backup` exactly, including preserving
    /// the original corruption cause alongside the backup failure.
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

/// The canonical on-disk shape of `language-override.json` at
/// `formatVersion: 1` (`docs/reference/app-config.md`,
/// `docs/reference/language-override.schema.json`). Field order matches the
/// schema's `required` order and is also the order `serde_json` writes
/// struct fields in — this is what gives `save` its stable key order.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LanguageOverrideFile {
    #[serde(rename = "formatVersion")]
    format_version: u64,
    /// JSON key `override`: `override` is a reserved word in Rust, so the
    /// field itself is named `override_` (RUST.md: "use a trailing
    /// underscore") and explicitly renamed on the wire.
    #[serde(rename = "override")]
    override_: String,
}

impl From<&LanguageOverrideValue> for LanguageOverrideFile {
    fn from(value: &LanguageOverrideValue) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            override_: describe(value).to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn write_raw(dir: &std::path::Path, contents: &str) {
        fs::write(dir.join("language-override.json"), contents).unwrap();
    }

    /// Asserts the corrupt-file recovery contract for a
    /// `language-override.json` already written into `dir` by the caller:
    /// `load` must succeed with the system default (never an error), and
    /// the corrupt file must be moved to its backup path (never left at the
    /// canonical path). Mirrors `connections.rs`'s own
    /// `assert_load_recovers`, minus the port-level warning assertion this
    /// store deliberately does not expose (see the module doc).
    fn assert_load_recovers(dir: &std::path::Path) {
        let store = JsonLanguageOverrideStore::new(dir);

        let loaded = store
            .load()
            .expect("a corrupt file must recover, never fail load");

        assert_eq!(
            loaded,
            LanguageOverrideValue::System,
            "recovery must fall back to the system default"
        );
        assert!(
            !dir.join("language-override.json").exists(),
            "the corrupt file must be moved out of the canonical path"
        );
        assert!(
            dir.join("language-override.json.corrupt").exists(),
            "the corrupt file must be backed up next to the original"
        );
    }

    #[test]
    fn a_fresh_store_with_no_file_loads_the_system_default() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert_eq!(loaded, LanguageOverrideValue::System);
    }

    #[test]
    fn load_does_not_create_any_file_or_directory() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("pg-schema");
        let store = JsonLanguageOverrideStore::new(&config_dir);

        store.load().unwrap();

        assert!(!config_dir.exists());
    }

    #[test]
    fn save_then_load_round_trips_the_system_override() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        store.save(&LanguageOverrideValue::System).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded, LanguageOverrideValue::System);
    }

    #[test]
    fn save_then_load_round_trips_a_specific_override_verbatim() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());
        let value = LanguageOverrideValue::Specific("pt-BR".to_string());

        store.save(&value).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded, value);
    }

    #[test]
    fn save_creates_the_config_directory_if_missing() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("pg-schema");
        let store = JsonLanguageOverrideStore::new(&config_dir);

        store.save(&LanguageOverrideValue::System).unwrap();

        assert!(config_dir.join("language-override.json").exists());
    }

    #[test]
    fn save_writes_canonical_pretty_printed_json_with_stable_key_order() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        store
            .save(&LanguageOverrideValue::Specific("pt-BR".to_string()))
            .unwrap();

        let contents = fs::read_to_string(dir.path().join("language-override.json")).unwrap();
        let expected = "{\n\
             \x20\x20\"formatVersion\": 1,\n\
             \x20\x20\"override\": \"pt-BR\"\n\
             }\n";
        assert_eq!(contents, expected);
    }

    #[test]
    fn save_of_the_system_default_writes_the_sentinel_string() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        store.save(&LanguageOverrideValue::System).unwrap();

        let contents = fs::read_to_string(dir.path().join("language-override.json")).unwrap();
        assert_eq!(
            contents,
            "{\n  \"formatVersion\": 1,\n  \"override\": \"system\"\n}\n"
        );
    }

    #[test]
    fn save_overwrites_a_previously_saved_value() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());
        store
            .save(&LanguageOverrideValue::Specific("pt-BR".to_string()))
            .unwrap();

        store.save(&LanguageOverrideValue::System).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded, LanguageOverrideValue::System);
    }

    #[test]
    fn save_leaves_no_stray_temporary_file_behind() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        store.save(&LanguageOverrideValue::System).unwrap();

        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            vec![std::ffi::OsString::from("language-override.json")]
        );
    }

    /// Mirrors `connections.rs`'s own rename-failure-cleanup test:
    /// pre-occupying the destination path with a non-empty directory forces
    /// `fs::rename` to fail, which must both report `SaveFailed` and leave
    /// no stray temp file behind.
    #[test]
    fn save_cleans_up_the_temp_file_when_the_final_rename_fails() {
        let dir = tempdir().unwrap();
        let dest = dir.path().join("language-override.json");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("keep.txt"), b"occupied").unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        let result = store.save(&LanguageOverrideValue::System);

        assert!(
            matches!(result, Err(LanguageOverrideStoreError::SaveFailed(_))),
            "expected a SaveFailed error, got {result:?}"
        );
        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            vec![std::ffi::OsString::from("language-override.json")],
            "no stray temp file should remain after a failed rename"
        );
    }

    #[test]
    fn an_override_of_system_with_different_casing_is_a_specific_identifier_not_the_sentinel() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1, "override": "System"}"#);
        let store = JsonLanguageOverrideStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert_eq!(
            loaded,
            LanguageOverrideValue::Specific("System".to_string())
        );
    }

    /// F1+M1 (cascade task-7 review): `save` deliberately performs no
    /// blank/sentinel-collision guard on a `Specific` value — the
    /// non-blank, non-`"system"` invariant lives upstream, in the catalog
    /// registry that mints identifiers (machine-authored, never blank,
    /// never literally `"system"`; see `LanguageOverrideValue::Specific`'s
    /// own doc comment), not in this store. Pins, as deliberate rather than
    /// defective, the complete set of `Specific` values that consequently
    /// do not round-trip through save-then-load — both are unreachable
    /// through the real flow (task 9 only ever saves a registry-minted
    /// identifier), so this documents current behavior rather than
    /// guarding a reachable defect:
    /// - blank/whitespace-only: `save` succeeds and writes a file that
    ///   violates the published schema, but the next `load` treats it
    ///   exactly like any other corrupt file (backup + `WARN` +
    ///   `System`) — it never fabricates a blank identifier back.
    /// - exactly `"system"`: `save` succeeds and writes a perfectly valid
    ///   file, but the next `load` collides with the sentinel and returns
    ///   `System`, never `Specific("system")` — indistinguishable on disk
    ///   from an actual `System` save.
    #[test]
    fn specific_values_that_are_blank_or_collide_with_the_sentinel_do_not_round_trip() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        store
            .save(&LanguageOverrideValue::Specific("   ".to_string()))
            .unwrap();
        assert_eq!(
            store.load().unwrap(),
            LanguageOverrideValue::System,
            "a blank Specific value recovers as corrupt on reload, not as itself"
        );
        assert!(
            dir.path().join("language-override.json.corrupt").exists(),
            "the blank-Specific save must recover exactly like any other corrupt file"
        );

        store
            .save(&LanguageOverrideValue::Specific(
                SYSTEM_SENTINEL.to_string(),
            ))
            .unwrap();
        assert_eq!(
            store.load().unwrap(),
            LanguageOverrideValue::System,
            "Specific(\"system\") collides with the sentinel on reload; it is \
             never distinguishable from an actual System save"
        );
    }

    /// F3 (cascade task-7 review): every other `Specific` round-trip test
    /// uses `"pt-BR"`; this exercises a longer, multi-subtag BCP-47-shaped
    /// identifier to confirm nothing about the persistence path (JSON
    /// encoding, the `serde` round-trip) is coincidentally tied to a
    /// two-component tag.
    #[test]
    fn save_then_load_round_trips_an_exotic_specific_identifier_verbatim() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());
        let value = LanguageOverrideValue::Specific("zh-Hans-CN".to_string());

        store.save(&value).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded, value);
    }

    #[test]
    fn load_recovers_from_a_file_that_is_not_valid_json() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_an_unknown_top_level_field() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "override": "system", "extra": true}"#,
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
        write_raw(dir.path(), r#"{"formatVersion": 2, "override": "system"}"#);

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_blank_override_value() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1, "override": "   "}"#);

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_an_empty_string_override_value() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1, "override": ""}"#);

        assert_load_recovers(dir.path());
    }

    #[test]
    fn a_second_corrupt_load_does_not_clobber_an_existing_backup() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "first corrupt contents");
        let store = JsonLanguageOverrideStore::new(dir.path());
        store.load().unwrap();
        assert!(dir.path().join("language-override.json.corrupt").exists());

        write_raw(dir.path(), "second corrupt contents");
        let loaded = store.load().unwrap();

        assert_eq!(loaded, LanguageOverrideValue::System);
        assert!(dir.path().join("language-override.json.corrupt.1").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("language-override.json.corrupt")).unwrap(),
            "first corrupt contents",
            "the first backup must survive untouched"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("language-override.json.corrupt.1")).unwrap(),
            "second corrupt contents"
        );
    }

    #[test]
    fn an_unreadable_path_hard_fails_without_attempting_recovery() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("language-override.json")).unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        let result = store.load();

        assert!(
            matches!(result, Err(LanguageOverrideStoreError::LoadFailed(_))),
            "expected a LoadFailed error, got {result:?}"
        );
        assert!(!dir.path().join("language-override.json.corrupt").exists());
    }

    #[test]
    fn a_missing_file_never_creates_a_backup() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert_eq!(loaded, LanguageOverrideValue::System);
        assert!(
            !dir.path().join("language-override.json.corrupt").exists(),
            "a missing file must never produce a backup"
        );
    }

    #[test]
    fn after_recovering_from_a_corrupt_file_a_fresh_save_and_reload_round_trips_normally() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonLanguageOverrideStore::new(dir.path());

        let loaded = store.load().unwrap();
        assert_eq!(loaded, LanguageOverrideValue::System);

        let value = LanguageOverrideValue::Specific("pt-BR".to_string());
        store.save(&value).unwrap();
        let reloaded = store.load().unwrap();

        assert_eq!(reloaded, value);
        assert!(
            dir.path().join("language-override.json.corrupt").exists(),
            "the original corrupt backup must remain untouched by the later save"
        );
    }

    /// A minimal in-process `Write`r so a test can assert against captured
    /// `tracing` output — the same pattern `connections.rs`'s own tests use.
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
        let store = JsonLanguageOverrideStore::new(dir.path());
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
        let store = JsonLanguageOverrideStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.save(&LanguageOverrideValue::System).unwrap();
        });

        assert!(
            buf.contents().contains("config_store.save"),
            "expected a config_store.save span in: {}",
            buf.contents()
        );
    }

    #[test]
    fn save_emits_an_info_result_event_carrying_the_saved_value() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store
                .save(&LanguageOverrideValue::Specific("pt-BR".to_string()))
                .unwrap();
        });

        let contents = buf.contents();
        assert!(
            contents.contains("language-override.json saved"),
            "expected a save-result event in: {contents}"
        );
        assert!(
            contents.contains("pt-BR"),
            "expected the result event to carry the saved value in: {contents}"
        );
    }

    #[test]
    fn load_of_a_corrupt_file_emits_a_warn_event() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonLanguageOverrideStore::new(dir.path());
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

    /// The complement of the test above: loading a merely *missing* file
    /// (the ordinary first-run case, not a corruption) must stay quiet —
    /// no `WARN`, nothing to log — reinforcing spec.md's "silently" at the
    /// log layer too, not just at the absence of a port-level notice API.
    #[test]
    fn load_of_a_missing_file_emits_no_warn_event() {
        let dir = tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(dir.path());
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
