//! `JsonDefinitionStore`: the `DefinitionStore` port implementation that
//! persists `connections.json` under the XDG config directory as canonical
//! JSON (docs/reference/app-config.md), written atomically via
//! temp-file-plus-rename, with strict schema validation on load.
//!
//! Corrupt-file recovery (backup, empty-list start, warning) is task 11's
//! scope, not this module's: a file that fails to parse or fails strict
//! validation here simply surfaces as `DefinitionStoreError::LoadFailed`.

use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, DefinitionId, DefinitionsCollection, Host,
    Port, TlsMode, Username,
};
use pg_schema_core::ports::{DefinitionStore, DefinitionStoreError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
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
}

impl JsonDefinitionStore {
    /// Builds a store rooted at `config_dir`. The directory need not exist
    /// yet: `load` treats a missing directory exactly like a missing file
    /// (an empty collection, no error), and `save` creates it on demand.
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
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
        parse_collection(&path, &contents).map_err(load_failed)
    }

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
            .map_err(save_failed)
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
fn resolve_config_dir(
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

    fn assert_load_fails(dir: &std::path::Path) {
        let store = JsonDefinitionStore::new(dir);
        let result = store.load();
        assert!(
            matches!(result, Err(DefinitionStoreError::LoadFailed(_))),
            "expected a LoadFailed error, got {result:?}"
        );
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
    fn load_rejects_a_file_that_is_not_valid_json() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), "not json at all");

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_an_unknown_top_level_field() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [], "extra": true}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_an_unknown_field_on_a_definition() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable",
                 "password": "s3cret"}
            ]}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_a_missing_required_top_level_field() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 1}"#);

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_a_missing_required_definition_field() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_an_unsupported_format_version() {
        let dir = tempdir().unwrap();
        write_raw(dir.path(), r#"{"formatVersion": 2, "definitions": []}"#);

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_an_invalid_tls_mode() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "verify-ca"}
            ]}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_a_port_of_zero() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 0,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_a_port_above_65535() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "prod", "host": "h", "port": 70000,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_a_blank_name() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 1, "name": "   ", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_an_id_of_zero() {
        let dir = tempdir().unwrap();
        write_raw(
            dir.path(),
            r#"{"formatVersion": 1, "definitions": [
                {"id": 0, "name": "prod", "host": "h", "port": 5432,
                 "database": "app", "user": "alice", "tlsMode": "disable"}
            ]}"#,
        );

        assert_load_fails(dir.path());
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
    fn load_rejects_an_id_that_would_overflow_the_id_mint() {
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

        assert_load_fails(dir.path());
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
    fn load_rejects_a_duplicate_id() {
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

        assert_load_fails(dir.path());
    }

    #[test]
    fn load_rejects_a_duplicate_name() {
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

        assert_load_fails(dir.path());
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
