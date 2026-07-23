//! `JsonDefinitionStore`: the `DefinitionStore` port implementation that
//! persists `connections.json` under the XDG config directory as canonical
//! JSON (docs/reference/app-config.md), written atomically via
//! temp-file-plus-rename, with strict schema validation on load.
//!
//! Corrupt-file recovery (backup, empty-list start, warning) is this
//! module's task-11 addition: a file that fails to parse, fails strict
//! validation, or declares an unrecognized `formatVersion` is backed up
//! next to the original (see [`first_available_backup_path`]) and `load`
//! returns an empty collection instead of an error, per
//! `docs/reference/app-config.md`'s Shared-conventions item 5. Only a
//! genuine I/O failure reading the file at all (permissions, the path
//! being a directory, ...) still surfaces as `DefinitionStoreError::
//! LoadFailed` — that is not one of the recovery rule's enumerated
//! triggers, and there is no parseable content to preserve anyway.

use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, DefinitionId, DefinitionsCollection, Host,
    Port, TlsMode, Username,
};
use pg_schema_core::ports::{DefinitionStore, DefinitionStoreError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

/// The file name every `JsonDefinitionStore` reads and writes, directly
/// under its configured base directory (`docs/reference/app-config.md`:
/// one JSON file per app-level concern).
const FILE_NAME: &str = "connections.json";

/// The only `formatVersion` this build understands. A file declaring any
/// other value is handled exactly like a parse failure at this task's scope
/// (task 11 owns backing it up and falling back to an empty collection).
const FORMAT_VERSION: u64 = 1;

/// The highest `id` a restored entry may declare. `DefinitionsCollection`'s
/// id mint (`mint_id`) does a plain, unchecked `+= 1` — deliberately not
/// hardened with checked/saturating arithmetic, since the collection models
/// a handful of connections and `core` should not carry `Result`-returning
/// machinery for an id space no real user ever approaches. Restoring an
/// entry with `id == u64::MAX` would saturate the mint's seed to `u64::MAX`
/// itself, so the very next `add()` overflows incrementing past it — a
/// debug-build panic, or a release-build silent wrap to `DefinitionId(0)`
/// that would violate the collection's own "ids minted from 1, never
/// reused" invariant. Rejecting exactly that value here, at the boundary
/// where untrusted persisted state enters the domain, closes the
/// concretely reachable failure cheaply, without touching `core` at all.
///
/// This does not make the id space fully overflow-proof for every
/// restorable value — an id merely close to `u64::MAX` (e.g. `u64::MAX -
/// 1`) still exhausts the mint after a small, fixed number of further
/// `add()` calls — but closing that residual, astronomically-unlikely case
/// in general would require checked arithmetic in `mint_id` itself, which
/// is a heavier change than this task's scope warrants for an id space that
/// only a hand-crafted file could ever approach.
const MAX_DEFINITION_ID: u64 = u64::MAX - 1;

/// Persists the connection-definitions collection as canonical JSON
/// (`connections.json`) under a configured base directory — the directory
/// itself, not the file path. Production code resolves that directory via
/// [`JsonDefinitionStore::xdg`]; tests inject a tempdir directly through
/// [`JsonDefinitionStore::new`], keeping this adapter fully testable
/// without touching a real home directory.
pub struct JsonDefinitionStore {
    config_dir: PathBuf,
    /// Set by `load` the moment it recovers from a corrupt file; read and
    /// cleared by [`DefinitionStore::take_recovery_warning`]. A plain
    /// `Mutex`, not an atomic or a `Cell`, because the payload is a
    /// `String`: `load`/`take_recovery_warning` both take `&self` (the
    /// trait's shape), so interior mutability is required either way, and
    /// this concern is written to at most once per `load` call, on the
    /// rare corrupt-file path — no contention to optimize away.
    recovery_warning: Mutex<Option<String>>,
}

impl JsonDefinitionStore {
    /// Builds a store rooted at `config_dir`. The directory need not exist
    /// yet: `load` treats a missing directory exactly like a missing file
    /// (an empty collection, no error), and `save` creates it on demand.
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
            recovery_warning: Mutex::new(None),
        }
    }

    /// Builds a store rooted at `$XDG_CONFIG_HOME/pg-schema`, falling back
    /// to `~/.config/pg-schema` when `$XDG_CONFIG_HOME` is unset or empty
    /// (freedesktop.org XDG Base Directory Specification, per
    /// `docs/reference/app-config.md`'s Location section).
    pub fn xdg() -> Result<Self, XdgResolutionError> {
        let xdg_config_home = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        Ok(Self::new(resolve_config_dir(xdg_config_home, home)?))
    }

    fn file_path(&self) -> PathBuf {
        self.config_dir.join(FILE_NAME)
    }
}

impl DefinitionStore for JsonDefinitionStore {
    #[tracing::instrument(
        name = "config_store.load",
        skip(self),
        fields(concern = "connections", path = %self.file_path().display()),
    )]
    fn load(&self) -> Result<DefinitionsCollection, DefinitionStoreError> {
        let path = self.file_path();
        if !path.exists() {
            return Ok(DefinitionsCollection::new());
        }
        let contents = fs::read_to_string(&path)
            .map_err(|source| ConnectionsFileError::Read {
                path: path.clone(),
                source,
            })
            .map_err(load_failed)?;
        match parse_collection(&path, &contents) {
            Ok(collection) => Ok(collection),
            Err(cause) => self.recover_from_corrupt_file(&path, cause),
        }
    }

    // `docs/standards/logging-errors.md`'s Levels section names "save start
    // and result (with counts and durations)" as an INFO-level convention.
    // The span above already brackets "start" (a span's entry marks the
    // operation as underway per the standard's own Spans bullet, "every ...
    // job ... runs inside a span") and its close records duration on the
    // file layer — no separate start event adds information the span
    // doesn't already carry. What the span cannot carry is an outcome value
    // like "how many definitions were saved", since that is only known once
    // the write succeeds: the explicit `tracing::info!` below is the
    // minimal addition that closes the "result (with counts)" half.
    #[tracing::instrument(
        name = "config_store.save",
        skip(self, collection),
        fields(concern = "connections", path = %self.file_path().display()),
    )]
    fn save(&self, collection: &DefinitionsCollection) -> Result<(), DefinitionStoreError> {
        fs::create_dir_all(&self.config_dir)
            .map_err(|source| ConnectionsFileError::CreateConfigDir {
                path: self.config_dir.clone(),
                source,
            })
            .map_err(save_failed)?;
        let json = serde_json::to_string_pretty(&ConnectionsFile::from(collection))
            .map_err(|source| ConnectionsFileError::Serialize { source })
            .map_err(save_failed)?;
        // `to_string_pretty` never emits a trailing newline; add one so the
        // file follows the usual text-file convention (and matches the
        // canonical example in docs/reference/app-config.md).
        let contents = format!("{json}\n");
        write_atomically(&self.config_dir, &self.file_path(), contents.as_bytes())
            .map_err(save_failed)?;

        tracing::info!(count = collection.list().len(), "connections.json saved");

        Ok(())
    }

    fn take_recovery_warning(&self) -> Option<String> {
        self.recovery_warning.lock().unwrap().take()
    }

    /// Non-consuming peek over the exact same slot `take_recovery_warning`
    /// drains — a caller that only needs to know *whether* to react (e.g.
    /// auto-surfacing the UI that will display the warning) can check this
    /// any number of times without pre-empting whichever caller is the
    /// warning's actual, one-shot-draining first reader.
    fn has_recovery_warning(&self) -> bool {
        self.recovery_warning.lock().unwrap().is_some()
    }
}

impl JsonDefinitionStore {
    /// Handles a [`parse_collection`] failure per docs/reference/
    /// app-config.md's corrupt-file recovery rule: back the file up under a
    /// deterministic, non-clobbering name (see
    /// [`first_available_backup_path`]), emit a `WARN` event
    /// (docs/standards/logging-errors.md names "corrupt-file recoveries" as
    /// a `WARN`-level example), record the same reason for
    /// [`DefinitionStore::take_recovery_warning`], and start with an empty
    /// collection. Never itself returns the content-corruption error to the
    /// caller — the whole point is that a corrupt file recovers instead of
    /// failing `load`. The one error this *can* still return is a failure
    /// to perform the backup rename itself (e.g. the config directory
    /// became unwritable between reading and here): that is a fresh I/O
    /// failure distinct from the content corruption, so it is escalated as
    /// `LoadFailed` rather than silently dropped, since silently discarding
    /// it would leave the corrupt content backed up nowhere while still
    /// claiming a clean recovery.
    fn recover_from_corrupt_file(
        &self,
        path: &Path,
        cause: ConnectionsFileError,
    ) -> Result<DefinitionsCollection, DefinitionStoreError> {
        let backup_path = first_available_backup_path(path);
        // Rendered once, up front, as a `String`: `ConnectionsFileError`
        // itself is not `Clone` (it carries a `serde_json::Error`/
        // `std::io::Error`), but `cause` is needed on both branches below —
        // embedded in `Backup` if the rename itself fails, and folded into
        // the recorded/logged reason if it succeeds — so rendering it once
        // avoids needing to move or clone the original error value.
        let cause_text = cause.to_string();

        fs::rename(path, &backup_path)
            .map_err(|source| ConnectionsFileError::Backup {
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
            "connections.json is corrupt; recovered with an empty collection",
        );
        *self.recovery_warning.lock().unwrap() = Some(reason);

        Ok(DefinitionsCollection::new())
    }
}

fn load_failed(err: ConnectionsFileError) -> DefinitionStoreError {
    DefinitionStoreError::LoadFailed(err.to_string())
}

fn save_failed(err: ConnectionsFileError) -> DefinitionStoreError {
    DefinitionStoreError::SaveFailed(err.to_string())
}

/// Parses and strictly validates `contents` (already read from `path`) into
/// a [`DefinitionsCollection`], reconstructing each entry under its
/// persisted [`DefinitionId`] and seeding the id mint past the highest one
/// found (`DefinitionsCollection::restore`).
fn parse_collection(
    path: &Path,
    contents: &str,
) -> Result<DefinitionsCollection, ConnectionsFileError> {
    let file: ConnectionsFile =
        serde_json::from_str(contents).map_err(|source| ConnectionsFileError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
    if file.format_version != FORMAT_VERSION {
        return Err(ConnectionsFileError::UnsupportedFormatVersion {
            path: path.to_path_buf(),
            found: file.format_version,
        });
    }
    let mut entries = Vec::with_capacity(file.definitions.len());
    for (index, record) in file.definitions.into_iter().enumerate() {
        entries.push(record.into_domain(path, index)?);
    }
    DefinitionsCollection::restore(entries).map_err(|source| {
        ConnectionsFileError::InvalidCollection {
            path: path.to_path_buf(),
            source,
        }
    })
}

/// The backup-file naming scheme for a corrupt app-config file
/// (docs/reference/app-config.md: "The exact backup-file naming is an
/// adapter implementation detail (task 11 owns it)"). The first candidate
/// is `<file-name>.corrupt`; if that name is already taken by an earlier
/// recovery, `.1`, `.2`, ... are tried in order until a free one is found.
/// No timestamp or random component: given the same starting directory
/// contents, this always returns the same path, which is what keeps
/// recovery behavior reproducible in tests and in a bug report (two
/// recoveries a second apart do not need distinguishable names beyond
/// this counter). This is a single-process, single-user desktop adapter,
/// so the small window between checking `exists()` and the caller's own
/// `rename` is not hardened against a second concurrent writer — no
/// current or planned caller runs two stores against the *same file* at
/// once. `pub(crate)`: shared verbatim by every concern-specific store in
/// this crate (task 7's `language_override` module reuses it too) rather
/// than each one duplicating the same path-naming algorithm — every store
/// still calls it with its own file's path, so two different concerns
/// (e.g. `connections.json` and `language-override.json`) never contend
/// over the same backup name even though they share a directory.
pub(crate) fn first_available_backup_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .expect("a config file's path always has a file name: it is dir.join(FILE_NAME)")
        .to_string_lossy()
        .into_owned();
    let dir = path
        .parent()
        .expect("a config file's path always has a parent: it is dir.join(FILE_NAME)");

    let mut candidate = dir.join(format!("{file_name}.corrupt"));
    let mut suffix: u64 = 1;
    while candidate.exists() {
        candidate = dir.join(format!("{file_name}.corrupt.{suffix}"));
        suffix += 1;
    }
    candidate
}

/// Writes `contents` to `dest` atomically: a uniquely named temp file is
/// written first in `dir` (`dest`'s own parent), then renamed into place.
/// `rename` within the same directory is atomic on POSIX filesystems, so a
/// crash mid-write never leaves a partial `connections.json`
/// (`docs/reference/app-config.md`'s Shared-conventions item 2, "Atomic
/// writes" — grounded in ADR-007's rationale/consequences prose, not one of
/// its four numbered rules, which cover schema publication, canonical
/// serialization, strict reading, and PostgreSQL vocabulary instead). The
/// temp file is removed on both a failed write and a failed rename; nothing
/// is left behind either way.
///
/// **Fsync/crash-durability posture (task 11, settled):** this function
/// deliberately does *not* call `sync_all` on the temp file or the
/// directory before returning. ADR-007's atomicity driver, and
/// `docs/reference/app-config.md` item 2 that applies it here, are both
/// about *never observing a partial/torn file* — exactly what
/// write-temp-then-rename already guarantees on its own, since a same-
/// directory `rename` is atomic at the filesystem-metadata level regardless
/// of whether the data behind it has reached disk. Neither document asks
/// for full power-loss durability (surviving the OS's page cache being
/// discarded before it flushes), and the two risks are very different in
/// practice: the failure mode `write_atomically` exists to prevent — this
/// process crashing, panicking, or being killed mid-write — never leaves
/// the temp file half-written *and* renamed over `dest`, because the
/// rename only ever runs after the write call has already returned
/// successfully. The residual risk `sync_all` would additionally close is
/// narrower and rarer still: a full system power loss in the brief window
/// between a successful `rename` and the filesystem journal committing it.
/// For a small (kilobytes), infrequently-rewritten (only on explicit
/// connection CRUD) desktop metadata file — never the user's actual
/// database, and fully re-enterable by hand if ever lost — paying for an
/// extra `fsync` on every save to close that narrow a window is not
/// proportionate; a future feature persisting higher-stakes data (e.g. the
/// project model in `project-save-load`) can make its own, independently
/// justified durability decision against its own risk profile, per
/// AGENTS.md's "reference docs own file/data shapes; plans register
/// changes against them" — this decision is scoped to `connections.json`
/// only.
fn write_atomically(dir: &Path, dest: &Path, contents: &[u8]) -> Result<(), ConnectionsFileError> {
    let temp_path = dir.join(temp_file_name());
    fs::write(&temp_path, contents).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        ConnectionsFileError::WriteTemp {
            path: temp_path.clone(),
            source,
        }
    })?;
    fs::rename(&temp_path, dest).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        ConnectionsFileError::Rename {
            from: temp_path.clone(),
            to: dest.to_path_buf(),
            source,
        }
    })
}

/// A process-wide counter combined with the process id, so concurrent
/// `save` calls within one process (or across processes) never collide on
/// the same temp file name.
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_file_name() -> String {
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".{FILE_NAME}.tmp-{}-{counter}", std::process::id())
}

/// Failure resolving the XDG config directory: neither `$XDG_CONFIG_HOME`
/// nor `$HOME` is set (or non-empty) in the environment. Not a
/// `DefinitionStoreError`: resolving *where* the store lives is a
/// precondition of building one at all, not a load/save operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("cannot resolve the XDG config directory: neither $XDG_CONFIG_HOME nor $HOME is set")]
pub struct XdgResolutionError;

/// Resolves the `pg-schema` subdirectory of the XDG config directory from
/// explicit `xdg_config_home`/`home` values, rather than reading the
/// process environment directly — a pure function so tests can exercise
/// the fallback logic deterministically, without mutating real environment
/// variables (unsafe to do under a parallel test runner). `JsonDefinitionStore::xdg`
/// is the thin wrapper that reads the real environment and calls this.
///
/// An empty `xdg_config_home` is treated the same as an unset one, per the
/// freedesktop.org XDG Base Directory Specification ("If $XDG_CONFIG_HOME
/// is either not set or empty, a default equal to $HOME/.config should be
/// used").
///
/// `pub(crate)`: every store in this crate resolves the exact same base
/// directory (`docs/reference/app-config.md`'s Location section — one
/// `configdir` for every concern), so this is shared rather than
/// re-implemented per store; diverging copies of this logic would risk two
/// stores silently disagreeing about where `configdir` lives.
pub(crate) fn resolve_config_dir(
    xdg_config_home: Option<String>,
    home: Option<String>,
) -> Result<PathBuf, XdgResolutionError> {
    let base = match xdg_config_home.filter(|value| !value.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = home
                .filter(|value| !value.is_empty())
                .ok_or(XdgResolutionError)?;
            PathBuf::from(home).join(".config")
        }
    };
    Ok(base.join("pg-schema"))
}

/// Failure modes specific to reading or writing `connections.json`. Carries
/// `io`/`serde_json` payloads that must not leak into `core`'s
/// `DefinitionStoreError` (docs/standards/TESTING.md pure-core guard) — the
/// boundary functions [`load_failed`]/[`save_failed`] stringify one of
/// these into that port-level type via `Display`.
#[derive(Debug, Error)]
enum ConnectionsFileError {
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

    #[error("{path}, definition #{index}: {source}", path = path.display())]
    InvalidDefinition {
        path: PathBuf,
        index: usize,
        source: pg_schema_core::connection::ConnectionDefinitionError,
    },

    #[error(
        "{path}, definition #{index}: id must be between 1 and {MAX_DEFINITION_ID}, got {found}",
        path = path.display()
    )]
    InvalidId {
        path: PathBuf,
        index: usize,
        found: u64,
    },

    #[error("{path}: {source}", path = path.display())]
    InvalidCollection {
        path: PathBuf,
        source: pg_schema_core::connection::DefinitionsError,
    },

    #[error("cannot serialize the connections file: {source}")]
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

    /// The corrupt-file recovery itself (task 11) failed to back the file
    /// up. Distinct from [`Self::Rename`], which is `write_atomically`'s
    /// own temp-to-destination rename on the write path — this is the
    /// read-path rename that moves a corrupt file out of the way. Carries
    /// `cause` — a rendering of *why* the file was judged corrupt in the
    /// first place — alongside the rename's own `source`, so this compound
    /// failure (corrupt content, and the backup attempt itself failing)
    /// never drops the more actionable half of the story: an operator
    /// reading this message learns both that the backup failed and why the
    /// file was flagged as corrupt to begin with.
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

/// The canonical on-disk shape of `connections.json` at `formatVersion: 1`
/// (`docs/reference/app-config.md`, `docs/reference/app-config.schema.json`).
/// Field order matches the schema's `required` order exactly, which is also
/// the order `serde_json` writes struct fields in — this is what gives
/// `save` its stable key order.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConnectionsFile {
    format_version: u64,
    definitions: Vec<DefinitionRecord>,
}

impl From<&DefinitionsCollection> for ConnectionsFile {
    fn from(collection: &DefinitionsCollection) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            definitions: collection
                .list()
                .into_iter()
                .map(|(id, definition)| DefinitionRecord::from_domain(id, definition))
                .collect(),
        }
    }
}

/// One `definitions` array entry. `#[serde(deny_unknown_fields)]` rejects
/// any property beyond the seven this shape defines (`additionalProperties:
/// false` in the published schema) — including, deliberately, a
/// hypothetical `password` field: this shape has no such field to accept
/// one even if a hand-edited file tried to add it.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DefinitionRecord {
    id: u64,
    name: String,
    host: String,
    port: u16,
    database: String,
    user: String,
    tls_mode: TlsModeJson,
}

impl DefinitionRecord {
    fn from_domain(id: DefinitionId, definition: &ConnectionDefinition) -> Self {
        Self {
            id: id.value(),
            name: definition.name().as_str().to_string(),
            host: definition.host().as_str().to_string(),
            port: definition.port().value(),
            database: definition.database().as_str().to_string(),
            user: definition.user().as_str().to_string(),
            tls_mode: definition.tls_mode().into(),
        }
    }

    /// Converts this JSON record into a domain `(DefinitionId,
    /// ConnectionDefinition)` pair, reusing the domain newtypes' own
    /// constructors (`ConnectionName::new`, `Host::new`, ...) as the
    /// strictness mechanism for every string field: each already rejects
    /// blank values exactly like the published schema's `pattern: "\\S"`
    /// constraint requires.
    fn into_domain(
        self,
        path: &Path,
        index: usize,
    ) -> Result<(DefinitionId, ConnectionDefinition), ConnectionsFileError> {
        if self.id == 0 || self.id > MAX_DEFINITION_ID {
            return Err(ConnectionsFileError::InvalidId {
                path: path.to_path_buf(),
                index,
                found: self.id,
            });
        }
        let invalid = |source| ConnectionsFileError::InvalidDefinition {
            path: path.to_path_buf(),
            index,
            source,
        };
        let name = ConnectionName::new(&self.name).map_err(invalid)?;
        let host = Host::new(&self.host).map_err(invalid)?;
        let port = Port::new(self.port).map_err(invalid)?;
        let database = DatabaseName::new(&self.database).map_err(invalid)?;
        let user = Username::new(&self.user).map_err(invalid)?;
        let definition =
            ConnectionDefinition::new(name, host, port, database, user, self.tls_mode.into());
        Ok((DefinitionId::new(self.id), definition))
    }
}

/// JSON-facing mirror of `pg_schema_core::connection::TlsMode`: a
/// fieldless enum whose derived `Deserialize` already rejects any string
/// other than the three the schema enumerates ("unknown variant" error),
/// giving strict `tlsMode` validation for free.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
enum TlsModeJson {
    #[serde(rename = "disable")]
    Disable,
    #[serde(rename = "require")]
    Require,
    #[serde(rename = "verifyFull")]
    VerifyFull,
}

impl From<TlsMode> for TlsModeJson {
    fn from(value: TlsMode) -> Self {
        match value {
            TlsMode::Disable => TlsModeJson::Disable,
            TlsMode::Require => TlsModeJson::Require,
            TlsMode::VerifyFull => TlsModeJson::VerifyFull,
        }
    }
}

impl From<TlsModeJson> for TlsMode {
    fn from(value: TlsModeJson) -> Self {
        match value {
            TlsModeJson::Disable => TlsMode::Disable,
            TlsModeJson::Require => TlsMode::Require,
            TlsModeJson::VerifyFull => TlsMode::VerifyFull,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };
    use pg_schema_core::connection::{DefinitionId, DefinitionsCollection};
    use pg_schema_core::ports::{DefinitionStore, DefinitionStoreError};
    use std::fs;
    use tempfile::tempdir;

    fn sample_definition(name: &str) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new(name).unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5432).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            TlsMode::VerifyFull,
        )
    }

    fn write_raw(dir: &std::path::Path, contents: &str) {
        fs::write(dir.join("connections.json"), contents).unwrap();
    }

    /// Asserts the task-11 corrupt-file recovery contract for a
    /// `connections.json` already written into `dir` by the caller: `load`
    /// must succeed with an empty collection (never an error), the corrupt
    /// file must be moved to its backup path (never left at the canonical
    /// path), and the recovery must be surfaced both through the port
    /// (`take_recovery_warning`) and as a `tracing` `WARN` event (asserted
    /// separately by the `tracing` tests below, which need their own
    /// subscriber scope).
    /// Returns the taken warning (never empty per the assertion below) so
    /// callers that care about cause-specific content (docs/reference/
    /// app-config.md: "a warning states why") can inspect it further; most
    /// call sites only care that recovery happened at all and ignore the
    /// return value.
    fn assert_load_recovers(dir: &std::path::Path) -> String {
        let store = JsonDefinitionStore::new(dir);

        let loaded = store
            .load()
            .expect("a corrupt file must recover, never fail load");

        assert!(
            loaded.list().is_empty(),
            "recovery must start with an empty collection"
        );
        assert!(
            !dir.join("connections.json").exists(),
            "the corrupt file must be moved out of the canonical path"
        );
        assert!(
            dir.join("connections.json.corrupt").exists(),
            "the corrupt file must be backed up next to the original"
        );
        store
            .take_recovery_warning()
            .expect("a recovery must surface a warning through the port")
    }

    #[test]
    fn a_fresh_store_with_no_file_loads_an_empty_collection() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert!(loaded.list().is_empty());
    }

    #[test]
    fn load_does_not_create_any_file_or_directory() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("pg-schema");
        let store = JsonDefinitionStore::new(&config_dir);

        store.load().unwrap();

        assert!(!config_dir.exists());
    }

    #[test]
    fn save_then_load_round_trips_multiple_definitions_in_insertion_order() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());
        let mut collection = DefinitionsCollection::new();
        collection.add(sample_definition("prod")).unwrap();
        collection.add(sample_definition("staging")).unwrap();

        store.save(&collection).unwrap();
        let loaded = store.load().unwrap();

        let names: Vec<&str> = loaded
            .list()
            .iter()
            .map(|(_, def)| def.name().as_str())
            .collect();
        assert_eq!(names, vec!["prod", "staging"]);
    }

    #[test]
    fn save_creates_the_config_directory_if_missing() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("pg-schema");
        let store = JsonDefinitionStore::new(&config_dir);
        let mut collection = DefinitionsCollection::new();
        collection.add(sample_definition("prod")).unwrap();

        store.save(&collection).unwrap();

        assert!(config_dir.join("connections.json").exists());
    }

    #[test]
    fn save_writes_canonical_pretty_printed_json_with_stable_key_order() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());
        let mut collection = DefinitionsCollection::new();
        collection.add(sample_definition("prod")).unwrap();

        store.save(&collection).unwrap();

        let contents = fs::read_to_string(dir.path().join("connections.json")).unwrap();
        let expected = "{\n\
             \x20\x20\"formatVersion\": 1,\n\
             \x20\x20\"definitions\": [\n\
             \x20\x20\x20\x20{\n\
             \x20\x20\x20\x20\x20\x20\"id\": 1,\n\
             \x20\x20\x20\x20\x20\x20\"name\": \"prod\",\n\
             \x20\x20\x20\x20\x20\x20\"host\": \"db.example.com\",\n\
             \x20\x20\x20\x20\x20\x20\"port\": 5432,\n\
             \x20\x20\x20\x20\x20\x20\"database\": \"app\",\n\
             \x20\x20\x20\x20\x20\x20\"user\": \"alice\",\n\
             \x20\x20\x20\x20\x20\x20\"tlsMode\": \"verifyFull\"\n\
             \x20\x20\x20\x20}\n\
             \x20\x20]\n\
             }\n";
        assert_eq!(contents, expected);
    }

    /// F7 (cascade task 10 review): every other test's fixture hard-codes
    /// `TlsMode::VerifyFull`, so a swapped `#[serde(rename = "...")]` on
    /// `TlsModeJson::Disable`/`::Require` would go uncaught. Positively
    /// round-trips all three variants, asserting both the on-disk JSON
    /// string and the value read back.
    #[test]
    fn save_then_load_round_trips_every_tls_mode_variant() {
        let cases = [
            (TlsMode::Disable, "\"disable\""),
            (TlsMode::Require, "\"require\""),
            (TlsMode::VerifyFull, "\"verifyFull\""),
        ];
        for (mode, json_value) in cases {
            let dir = tempdir().unwrap();
            let store = JsonDefinitionStore::new(dir.path());
            let mut collection = DefinitionsCollection::new();
            collection
                .add(ConnectionDefinition::new(
                    ConnectionName::new("prod").unwrap(),
                    Host::new("db.example.com").unwrap(),
                    Port::new(5432).unwrap(),
                    DatabaseName::new("app").unwrap(),
                    Username::new("alice").unwrap(),
                    mode,
                ))
                .unwrap();

            store.save(&collection).unwrap();

            let contents = fs::read_to_string(dir.path().join("connections.json")).unwrap();
            assert!(
                contents.contains(&format!("\"tlsMode\": {json_value}")),
                "expected {json_value} in on-disk JSON, got: {contents}"
            );

            let loaded = store.load().unwrap();
            assert_eq!(loaded.list()[0].1.tls_mode(), mode);
        }
    }

    #[test]
    fn save_of_an_empty_collection_writes_an_empty_definitions_array() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());

        store.save(&DefinitionsCollection::new()).unwrap();

        let contents = fs::read_to_string(dir.path().join("connections.json")).unwrap();
        assert_eq!(
            contents,
            "{\n  \"formatVersion\": 1,\n  \"definitions\": []\n}\n"
        );
    }

    #[test]
    fn save_leaves_no_stray_temporary_file_behind() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());
        let mut collection = DefinitionsCollection::new();
        collection.add(sample_definition("prod")).unwrap();

        store.save(&collection).unwrap();

        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("connections.json")]);
    }

    #[test]
    fn save_overwrites_a_previously_saved_file() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());
        let mut first = DefinitionsCollection::new();
        first.add(sample_definition("prod")).unwrap();
        store.save(&first).unwrap();

        let mut second = DefinitionsCollection::new();
        second.add(sample_definition("staging")).unwrap();
        store.save(&second).unwrap();

        let loaded = store.load().unwrap();
        assert_eq!(loaded.list().len(), 1);
        assert_eq!(loaded.list()[0].1.name().as_str(), "staging");
    }

    /// F6 (cascade task 10 review): exercises `write_atomically`'s
    /// rename-failure branch. Pre-occupying the destination path with a
    /// non-empty directory makes `fs::rename` fail (a regular-file source
    /// can never be renamed onto an existing directory), which must both
    /// report `SaveFailed` and leave no stray temp file behind — the
    /// property `write_atomically`'s own doc comment promises. (The
    /// sibling `WriteTemp` failure branch has no portable, non-flaky way to
    /// force it — it would need a full/quota'd filesystem or an
    /// unwritable-after-creation trick — so it is not separately tested
    /// here; F3's fix covers it by the same cleanup code path.)
    #[test]
    fn save_cleans_up_the_temp_file_when_the_final_rename_fails() {
        let dir = tempdir().unwrap();
        let dest = dir.path().join("connections.json");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("keep.txt"), b"occupied").unwrap();
        let store = JsonDefinitionStore::new(dir.path());
        let mut collection = DefinitionsCollection::new();
        collection.add(sample_definition("prod")).unwrap();

        let result = store.save(&collection);

        assert!(
            matches!(result, Err(DefinitionStoreError::SaveFailed(_))),
            "expected a SaveFailed error, got {result:?}"
        );
        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            vec![std::ffi::OsString::from("connections.json")],
            "no stray temp file should remain after a failed rename"
        );
    }

    #[test]
    fn load_recovers_from_a_file_that_is_not_valid_json() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");

        let warning = assert_load_recovers(dir.path());

        // docs/reference/app-config.md item 5: "a warning states why" — not
        // just that something went wrong. Guards against the warning
        // collapsing to a generic, non-diagnostic constant string.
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
            r#"{"formatVersion": 1, "definitions": [], "extra": true}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_an_unknown_field_on_a_definition() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable",
                 "password": "s3cret"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_missing_required_top_level_field() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1}"#);

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_missing_required_definition_field() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_an_unsupported_format_version() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 2, "definitions": []}"#);

        let warning = assert_load_recovers(dir.path());

        // Same diagnostic-content guard as the not-valid-JSON case above,
        // for the other recovery trigger: the declared, unrecognized
        // formatVersion must actually appear in the warning.
        assert!(
            warning.contains("formatVersion 2"),
            "the warning must mention the unrecognized formatVersion, got: {warning}"
        );
    }

    #[test]
    fn load_recovers_from_an_invalid_tls_mode() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "verify-ca"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_port_of_zero() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 0,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_port_above_65535() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 70000,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_blank_name() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "   ", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_an_id_of_zero() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 0, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    /// F1 (cascade task 10 review): a persisted `id` of `u64::MAX` would
    /// saturate `DefinitionsCollection::restore`'s id-mint seed to
    /// `u64::MAX`, and the very next `add()` overflows incrementing past it
    /// (a debug-build panic, a release-build silent wrap to `DefinitionId(0)`
    /// — either way a violation of the "no panic on a production path" rule
    /// and the collection's own ids-from-1 invariant). Rejecting the exact
    /// overflow-causing value here, symmetric with the `id == 0` rejection
    /// above, closes the concretely demonstrated repro without touching
    /// `core`'s mint at all.
    #[test]
    fn load_recovers_from_an_id_that_would_overflow_the_id_mint() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            &format!(
                r#"{{"formatVersion": 1, "definitions": [
                {{"id": {}, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}}
            ]}}"#,
                u64::MAX
            ),
        );

        assert_load_recovers(dir.path());
    }

    /// The companion boundary case to the test above: an id one below the
    /// rejected value must still load normally — the new upper-bound check
    /// must not over-reject an ordinarily large, legitimate id.
    #[test]
    fn load_accepts_the_highest_id_just_below_the_overflow_boundary() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            &format!(
                r#"{{"formatVersion": 1, "definitions": [
                {{"id": {}, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}}
            ]}}"#,
                u64::MAX - 1
            ),
        );
        let store = JsonDefinitionStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert_eq!(loaded.list()[0].0, DefinitionId::new(u64::MAX - 1));
    }

    #[test]
    fn load_recovers_from_a_duplicate_id() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"},
                {"id": 1, "name": "staging", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_recovers_from_a_duplicate_name() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"},
                {"id": 2, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_recovers(dir.path());
    }

    #[test]
    fn load_seeds_the_id_mint_past_the_highest_persisted_id_including_gaps() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "a", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"},
                {"id": 5, "name": "b", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );
        let store = JsonDefinitionStore::new(dir.path());

        let mut loaded = store.load().unwrap();
        let new_id = loaded.add(sample_definition("c")).unwrap();

        assert_eq!(new_id, DefinitionId::new(6));
    }

    #[test]
    fn load_preserves_the_files_definition_order() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 5, "name": "staging", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"},
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );
        let store = JsonDefinitionStore::new(dir.path());

        let loaded = store.load().unwrap();

        let names: Vec<&str> = loaded
            .list()
            .iter()
            .map(|(_, def)| def.name().as_str())
            .collect();
        assert_eq!(names, vec!["staging", "prod"]);
    }

    #[test]
    fn a_missing_file_never_triggers_recovery_or_a_warning() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());

        let loaded = store.load().unwrap();

        assert!(loaded.list().is_empty());
        assert!(
            !dir.path().join("connections.json.corrupt").exists(),
            "a missing file must never produce a backup"
        );
        assert_eq!(
            store.take_recovery_warning(),
            None,
            "a missing file is not corrupt, so it must not surface a warning"
        );
    }

    /// The recovery rule (docs/reference/app-config.md item 5) only covers
    /// content that fails to parse, fails schema validation, or declares an
    /// unrecognized `formatVersion` — not an I/O-level read failure. A
    /// directory in place of the file forces `fs::read_to_string` to fail
    /// (a portable way to trigger a real `Read` error without needing
    /// filesystem permission tricks), which must still surface as a hard
    /// `LoadFailed` and must never attempt a backup, since there is no
    /// parseable (or even readable) content to preserve.
    #[test]
    fn an_unreadable_path_hard_fails_without_attempting_recovery() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("connections.json")).unwrap();
        let store = JsonDefinitionStore::new(dir.path());

        let result = store.load();

        assert!(
            matches!(result, Err(DefinitionStoreError::LoadFailed(_))),
            "expected a LoadFailed error, got {result:?}"
        );
        assert!(!dir.path().join("connections.json.corrupt").exists());
        assert_eq!(store.take_recovery_warning(), None);
    }

    /// The backup-naming scheme (task 11's own choice, docs/reference/
    /// app-config.md: "an adapter implementation detail") must never
    /// overwrite an earlier backup: `connections.json.corrupt` is only the
    /// first candidate, `.1`, `.2`, ... follow for later corruptions found
    /// in the same directory.
    #[test]
    fn a_second_corrupt_load_does_not_clobber_an_existing_backup() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "first corrupt contents");
        let store = JsonDefinitionStore::new(dir.path());
        store.load().unwrap();
        assert!(dir.path().join("connections.json.corrupt").exists());

        write_raw(dir.path(), "second corrupt contents");
        let loaded = store.load().unwrap();

        assert!(loaded.list().is_empty());
        assert!(dir.path().join("connections.json.corrupt.1").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("connections.json.corrupt")).unwrap(),
            "first corrupt contents",
            "the first backup must survive untouched"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("connections.json.corrupt.1")).unwrap(),
            "second corrupt contents"
        );
    }

    /// The representative post-recovery path: after `load` recovers from a
    /// corrupt file, the natural next real action is the user re-adding a
    /// definition and the app calling `save`. Proves the fresh
    /// `connections.json` this writes round-trips normally afterward,
    /// alongside the untouched `.corrupt` backup, and that a clean
    /// save/reload — once the original warning has already been taken —
    /// does not resurface it.
    #[test]
    fn after_recovering_from_a_corrupt_file_a_fresh_save_and_reload_round_trips_normally() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonDefinitionStore::new(dir.path());

        let mut collection = store.load().unwrap();
        assert!(collection.list().is_empty());
        assert!(
            store.take_recovery_warning().is_some(),
            "the initial corrupt load must report a recovery warning"
        );

        collection.add(sample_definition("prod")).unwrap();
        store.save(&collection).unwrap();
        let reloaded = store.load().unwrap();

        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0].1.name().as_str(), "prod");
        assert_eq!(
            store.take_recovery_warning(),
            None,
            "a clean save/reload after the recovery was already handled must not repeat it"
        );
        assert!(
            dir.path().join("connections.json.corrupt").exists(),
            "the original corrupt backup must remain untouched by the later save"
        );
    }

    /// The real `JsonDefinitionStore`'s own `Mutex`-backed warning slot —
    /// not `FakeDefinitionStore`'s independent implementation — must uphold
    /// the same one-shot "take" contract: a second, un-preceded-by-a-new-
    /// recovery call returns `None`, and a later, independent recovery
    /// repopulates it with a fresh, distinguishable reason.
    #[test]
    fn take_recovery_warning_on_the_real_store_is_one_shot_and_a_later_recovery_repopulates_it() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonDefinitionStore::new(dir.path());
        store.load().unwrap();

        let first = store.take_recovery_warning();
        assert!(first.is_some());
        assert_eq!(
            store.take_recovery_warning(),
            None,
            "a taken warning must not be reported again"
        );

        // A second, independent corruption — the app being re-run against a
        // fresh bad file after the first was already backed up away.
        write_raw(dir.path(), "still not json");
        store.load().unwrap();

        let second = store.take_recovery_warning();
        assert!(
            second.is_some(),
            "a later recovery must repopulate the warning"
        );
        assert_ne!(
            first, second,
            "the two backups land at different paths, so their reasons must differ"
        );
    }

    /// `has_recovery_warning` must never drain the same slot
    /// `take_recovery_warning` does: a corrupt-file recovery must stay
    /// peekable across any number of `has_recovery_warning` calls, and only
    /// `take_recovery_warning` actually clears it.
    #[test]
    fn has_recovery_warning_peeks_the_real_store_without_draining_it() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());

        assert!(
            !store.has_recovery_warning(),
            "a fresh store with no file has nothing pending"
        );

        write_raw(dir.path(), "not json at all");
        store.load().unwrap();

        assert!(store.has_recovery_warning());
        assert!(
            store.has_recovery_warning(),
            "peeking is repeatable -- it must never drain the warning"
        );

        let taken = store.take_recovery_warning();
        assert!(
            taken.is_some(),
            "the real, one-shot reader must still see the warning after any number of peeks"
        );
        assert!(
            !store.has_recovery_warning(),
            "once take_recovery_warning drains it, the peek must reflect that too"
        );
    }

    /// Detects an effective UID of 0 by reading `/proc/self/status` — no
    /// `libc` dependency needed for a single check, and this project is
    /// Linux-only (AGENTS.md), so `/proc` is always available. Root bypasses
    /// Unix permission checks entirely, which would silently defeat the
    /// permission-based failure the test below relies on.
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

    /// F7 (cascade task 11 review): a compound failure — content corruption
    /// *and* the backup rename itself failing — must not drop the original
    /// corruption cause from the propagated error. Revoking write
    /// permission on the containing directory (read/execute only) forces
    /// the backup `fs::rename` to fail with `EACCES` deterministically.
    /// Pre-occupying the backup *path* itself (as task 10's cascade review
    /// did for `write_atomically`'s fixed-destination rename) does not work
    /// here: `first_available_backup_path` would simply scan past an
    /// occupied name and pick the next free one instead of failing.
    #[test]
    fn a_failed_backup_rename_still_reports_the_original_corruption_cause() {
        if running_as_root() {
            eprintln!(
                "skipping a_failed_backup_rename_still_reports_the_original_corruption_cause: \
                 running as root bypasses the permission check this test relies on"
            );
            return;
        }

        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let store = JsonDefinitionStore::new(dir.path());

        let result = store.load();

        // Restore write permission immediately, before any assertion can
        // panic, so the tempdir's own `Drop` cleanup (which needs to remove
        // entries from this directory) never fails regardless of outcome.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

        let Err(DefinitionStoreError::LoadFailed(message)) = result else {
            panic!("expected a LoadFailed error, got {result:?}");
        };
        assert!(
            message.contains("not valid JSON"),
            "the original corruption cause must survive into the error, got: {message}"
        );
    }

    /// A minimal in-process `Write`r so a test can assert against captured
    /// `tracing` output without touching stdio or the filesystem — the same
    /// pattern `crates/app/src/telemetry.rs` uses for its own subscriber
    /// tests. `tracing::subscriber::with_default` scopes the subscriber to
    /// the current thread for the duration of the closure, so, unlike a
    /// global `try_init`, any number of tests may use this concurrently
    /// without colliding (TESTING.md: `cargo-nextest` isolates tests into
    /// separate processes anyway, but this stays safe under the `cargo
    /// test` fallback too).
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

    /// Builds a `tracing_subscriber` that renders every span (including
    /// close events, so a span's own name is captured even for a
    /// zero-work, instantaneous operation) and event into `buf`.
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
        let store = JsonDefinitionStore::new(dir.path());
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
        let store = JsonDefinitionStore::new(dir.path());
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.save(&DefinitionsCollection::new()).unwrap();
        });

        assert!(
            buf.contents().contains("config_store.save"),
            "expected a config_store.save span in: {}",
            buf.contents()
        );
    }

    /// docs/standards/logging-errors.md's Levels section: "save start and
    /// result (with counts and durations)" at INFO. The span above already
    /// covers "start"/duration; this is the minimal adapter-side addition
    /// that closes the "result (with counts)" half — one INFO event naming
    /// the outcome and carrying the saved definition count.
    #[test]
    fn save_emits_an_info_result_event_carrying_the_definition_count() {
        let dir = tempdir().unwrap();
        let store = JsonDefinitionStore::new(dir.path());
        let mut collection = DefinitionsCollection::new();
        collection.add(sample_definition("prod")).unwrap();
        collection.add(sample_definition("staging")).unwrap();
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            store.save(&collection).unwrap();
        });

        let contents = buf.contents();
        assert!(
            contents.contains("connections.json saved"),
            "expected a save-result event in: {contents}"
        );
        assert!(
            contents.contains("count=2"),
            "expected the result event to carry the saved definition count in: {contents}"
        );
    }

    /// docs/standards/logging-errors.md names "corrupt-file recoveries"
    /// explicitly as a `WARN`-level example; this asserts the adapter
    /// actually emits one at the moment of recovery, alongside the
    /// port-level `take_recovery_warning` signal `assert_load_recovers`
    /// already covers.
    #[test]
    fn load_of_a_corrupt_file_emits_a_warn_event() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");
        let store = JsonDefinitionStore::new(dir.path());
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

    mod xdg {
        use super::*;

        #[test]
        fn prefers_xdg_config_home_when_set() {
            let dir = resolve_config_dir(Some("/custom/config".to_string()), None).unwrap();

            assert_eq!(dir, std::path::PathBuf::from("/custom/config/pg-schema"));
        }

        #[test]
        fn falls_back_to_home_config_when_xdg_config_home_is_unset() {
            let dir = resolve_config_dir(None, Some("/home/alice".to_string())).unwrap();

            assert_eq!(
                dir,
                std::path::PathBuf::from("/home/alice/.config/pg-schema")
            );
        }

        #[test]
        fn treats_an_empty_xdg_config_home_as_unset() {
            let dir =
                resolve_config_dir(Some(String::new()), Some("/home/alice".to_string())).unwrap();

            assert_eq!(
                dir,
                std::path::PathBuf::from("/home/alice/.config/pg-schema")
            );
        }

        #[test]
        fn errs_when_neither_is_set() {
            let result = resolve_config_dir(None, None);

            assert!(result.is_err());
        }
    }
}
