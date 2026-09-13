//! Directory reading — `specs/project-save-load/tasks.md` task 11's
//! "partial-directory reads" third (module docs on [`super`]: "Directory
//! reading and its dedicated error-path hardening ... are task 11's").
//! spec.md's Strict validated loading exception: "Schema or semantic
//! failure: refusal with file + JSON path + reason; the currently open
//! project (if any) stays untouched." plan.md: "Load reads the
//! directory and hands the file set to the core reader."
//!
//! [`load_project`] is this crate's load-side counterpart to
//! [`super::save_project`] — disambiguated from
//! `pg_schema_core::project::load_project` by module path exactly as
//! `super::save_project` is already disambiguated from
//! `pg_schema_core::project::write_project` (both names are deliberately
//! symmetric with their `crates/core` counterparts, one layer up the
//! same I/O-vs-pure-validation boundary). It reads `manifest.json` off
//! `project_dir`, runs it through
//! [`pg_schema_core::project::validate_project_file`] (pass 1: JSON
//! Schema), then reads every schema file the manifest's own `schemas[]`
//! entries name and the layout file its own `layoutFile` field names,
//! validating each the same way, and finally hands the three
//! already-schema-valid [`serde_json::Value`]s to
//! [`pg_schema_core::project::load_project`] (pass 2: semantic
//! validation and assembly).
//!
//! ## Division of labor: this module owns I/O, `crates/core` owns content
//!
//! This module's own error surface ([`LoadProjectError`]) covers exactly
//! the I/O layer: a file missing or unreadable (permissions, or — the
//! literal "partial-directory reads" case this task names — a file the
//! manifest references that simply is not there, because an external
//! tool deleted it or a copy was interrupted), and a file whose bytes are
//! not valid UTF-8 (every file this format defines is JSON text —
//! `std::fs::read_to_string` already refuses non-UTF-8 content with a
//! distinct [`std::io::ErrorKind::InvalidData`] rather than silently
//! lossy-converting it or panicking, so no separate handling is needed
//! beyond surfacing that same `io::Error` with the exact path attached).
//! Every question about whether a file's *content* is well-formed —
//! JSON Schema conformance, cross-file identity/uniqueness invariants —
//! is delegated to `pg_schema_core::project`'s own two-pass reader
//! ([`LoadProjectError::Validate`]/[`LoadProjectError::Semantic`] simply
//! carry that crate's own typed errors through unchanged, exactly as
//! `docs/reference/model-files.md`'s Strict validated loading section
//! fixes: "file + JSON path + reason" already lives on those types).
//! This module never re-implements or bypasses that validation — it
//! only decides *which paths on disk* to read before handing their
//! contents over.
//!
//! ## Reading `layoutFile` from the manifest, not the writer's own constant
//!
//! `super::save`'s own writer always targets
//! [`pg_schema_core::project::LAYOUT_FILE_PATH`] ("layout.json"), but
//! this reader deliberately reads the manifest's own declared
//! `layoutFile` field instead of assuming that same constant — spec.md's
//! own "external edits are a supported input" acceptance criterion means
//! a manifest this app did not itself just write (hand-edited, or
//! written by another tool) is a legitimate input, and model-files.md's
//! own Manifest section defines `layoutFile` as a real, load-bearing
//! field, not a fixed literal a reader is entitled to ignore.
//!
//! ## Why raw [`serde_json::Value`] indexing, not a second deserialization
//!
//! [`schema_paths`] and [`layout_file_path`] below read `schemas[].path`
//! and `layoutFile` directly off the manifest's already-schema-valid
//! [`serde_json::Value`] by indexing, exactly as `super::save`'s own
//! test module's former `load_from_dir` helper (the test-only scaffold
//! this module supersedes, now removed in its favor) already prototyped
//! — never through a second, independent deserialization into a
//! domain/DTO type. This is not a second content-validation pass: by
//! the time this module inspects
//! these fields, [`pg_schema_core::project::validate_project_file`] has
//! already guaranteed (via `docs/reference/manifest.schema.json`) that
//! `schemas` is an array of objects each carrying a string `path`, and
//! that `layoutFile` is a string — the two `.expect()` calls below hold
//! by that guarantee alone, the same "true invariant, stated why"
//! contract `docs/standards/logging-errors.md` permits `expect` for, and
//! the identical convention `crates/core/src/project.rs`'s own
//! `canonical_json` already uses. This module only needs the *paths* to
//! know which files to open next; the values themselves (and everything
//! else in them) are handed to [`pg_schema_core::project::load_project`]
//! untouched, which does the real, full deserialization exactly once.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pg_schema_core::project::{
    FileKind, LoadedProject, MANIFEST_FILE_NAME, ProjectFileReadError, ProjectSemanticError,
    load_project as assemble_project, validate_project_file,
};
use serde_json::Value;
use thiserror::Error;

/// Reads `project_dir` back into a [`LoadedProject`]: `manifest.json`,
/// every schema file the manifest's own `schemas[]` entries name, and
/// the layout file its own `layoutFile` field names — each validated by
/// `pg_schema_core::project`'s pass-1 schema reader as it is read, then
/// the whole assembled and semantically validated by that same crate's
/// pass-2 reader (module docs above). Stops at the first failure,
/// exactly like [`super::save_project`]; no partial [`LoadedProject`] is
/// ever produced.
#[tracing::instrument(
    name = "adapter_fs.load_project",
    fields(path = %project_dir.display()),
)]
pub fn load_project(project_dir: &Path) -> Result<LoadedProject, LoadProjectError> {
    let map_recovery_error = |(path, source)| LoadProjectError::ReadFile { path, source };
    let _lock = super::save::recovery::lock(project_dir).map_err(map_recovery_error)?;
    super::save::recovery::recover(project_dir).map_err(map_recovery_error)?;
    let manifest_path = project_dir.join(MANIFEST_FILE_NAME);
    let manifest_contents = read_file(&manifest_path)?;
    let manifest_value =
        validate_project_file(MANIFEST_FILE_NAME, FileKind::Manifest, &manifest_contents)
            .map_err(|source| LoadProjectError::Validate(Box::new(source)))?;

    let mut schema_files = HashMap::new();
    for path in schema_paths(&manifest_value) {
        let contents = read_file(&project_dir.join(&path))?;
        let value = validate_project_file(&path, FileKind::ModelFile, &contents)
            .map_err(|source| LoadProjectError::Validate(Box::new(source)))?;
        schema_files.insert(path, value);
    }

    let layout_path = layout_file_path(&manifest_value);
    let layout_contents = read_file(&project_dir.join(&layout_path))?;
    let layout_value = validate_project_file(&layout_path, FileKind::LayoutFile, &layout_contents)
        .map_err(|source| LoadProjectError::Validate(Box::new(source)))?;

    let loaded = assemble_project(manifest_value, &schema_files, layout_value)
        .map_err(|source| LoadProjectError::Semantic(Box::new(source)))?;

    tracing::info!(schemas = loaded.schemas().len(), "project loaded");
    Ok(loaded)
}

/// Reads `path` as a UTF-8 string, wrapping any failure — missing file,
/// unreadable (permissions), or content that is not valid UTF-8
/// (`std::fs::read_to_string`'s own [`io::ErrorKind::InvalidData`],
/// module docs above) — into [`LoadProjectError::ReadFile`], naming the
/// exact path involved.
fn read_file(path: &Path) -> Result<String, LoadProjectError> {
    fs::read_to_string(path).map_err(|source| LoadProjectError::ReadFile {
        path: path.to_path_buf(),
        source,
    })
}

/// Every schema file's own `path` entry, in the manifest's own array
/// order — module docs above explain why indexing the already-schema-
/// valid `manifest_value` directly is safe here.
fn schema_paths(manifest_value: &Value) -> Vec<String> {
    manifest_value["schemas"]
        .as_array()
        .expect("manifest.schema.json requires schemas to be an array, already schema-validated")
        .iter()
        .map(|entry| {
            entry["path"]
                .as_str()
                .expect(
                    "manifest.schema.json requires schemas[].path to be a string, \
                     already schema-validated",
                )
                .to_string()
        })
        .collect()
}

/// The manifest's own declared `layoutFile` path (module docs above:
/// "Reading `layoutFile` from the manifest, not the writer's own
/// constant").
fn layout_file_path(manifest_value: &Value) -> String {
    manifest_value["layoutFile"]
        .as_str()
        .expect("manifest.schema.json requires layoutFile to be a string, already schema-validated")
        .to_string()
}

/// Failure modes for [`load_project`] — module docs above spell out the
/// division of labor between this crate's own I/O layer
/// ([`Self::ReadFile`]) and `crates/core`'s content validation
/// ([`Self::Validate`]/[`Self::Semantic`], carried through unchanged).
/// Every field is machine-readable, never pre-rendered user text
/// (`docs/standards/logging-errors.md`), matching
/// [`super::save::SaveProjectError`]'s own convention. `io::Error` does
/// not implement `Clone`/`PartialEq`, so — exactly like
/// `SaveProjectError` — this enum derives only `Debug` and `Error`.
#[derive(Debug, Error)]
pub enum LoadProjectError {
    /// The manifest, a schema file the manifest references, or the
    /// layout file could not be read as a UTF-8 string — missing
    /// (including the literal "partial directory" case: a file the
    /// manifest names that simply is not there), unreadable, or not
    /// valid UTF-8 (module docs above).
    #[error("cannot read {path}: {source}", path = path.display())]
    ReadFile { path: PathBuf, source: io::Error },

    /// A file's content failed `pg_schema_core::project`'s pass-1 JSON
    /// Schema validation (or declares an unsupported newer
    /// `formatVersion`) — that error's own `file_identity` already names
    /// which file. Boxed: `clippy::result_large_err` flags
    /// `ProjectFileReadError`'s own several-`String`-field variants
    /// (`SchemaViolation` alone carries five) as too large to return by
    /// value; boxing keeps `LoadProjectError` itself small regardless of
    /// how large the wrapped core error grows.
    #[error(transparent)]
    Validate(Box<ProjectFileReadError>),

    /// The assembled project failed `pg_schema_core::project`'s pass-2
    /// semantic validation (cross-references, identity uniqueness) —
    /// that error's own variants already name the files/entries
    /// involved. Boxed for the identical `clippy::result_large_err`
    /// reason as [`Self::Validate`].
    #[error(transparent)]
    Semantic(Box<ProjectSemanticError>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_project;
    use pg_schema_core::layout::LayoutSnapshot;
    use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
    use pg_schema_core::project::{ProjectWriteInput, write_project};
    use tempfile::{TempDir, tempdir};

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn schema(schema_id: &str, schema_name: &str) -> SchemaModel {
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

    /// A real, freshly saved project directory with `schema_names.len()`
    /// schemas — built through the real writer and [`save_project`],
    /// never a hand-rolled directory, so every test exercises exactly
    /// the shape a real load will see.
    fn saved_project_dir(schema_names: &[&str]) -> TempDir {
        let dir = tempdir().unwrap();
        let schemas: Vec<SchemaModel> = schema_names
            .iter()
            .map(|n| schema(&format!("sch_{n}"), n))
            .collect();
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);
        let set = write_project(&input).unwrap();
        save_project(dir.path(), &set).unwrap();
        dir
    }

    // -- Happy path -------------------------------------------------------

    #[test]
    fn a_saved_project_loads_back_with_every_schema() {
        let dir = saved_project_dir(&["hr", "sales"]);

        let loaded = load_project(dir.path()).unwrap();

        assert_eq!(loaded.schemas().len(), 2);
    }

    #[test]
    fn a_project_with_no_schemas_still_loads_the_manifest_and_layout() {
        let dir = saved_project_dir(&[]);

        let loaded = load_project(dir.path()).unwrap();

        assert!(loaded.schemas().is_empty());
    }

    // -- Partial-directory reads: files the manifest references but that
    // are simply absent (an external tool deleted one, or a copy was
    // interrupted) -- the literal case this task names.

    #[test]
    fn a_missing_manifest_reports_its_own_exact_path() {
        let dir = tempdir().unwrap();

        let error = load_project(dir.path()).unwrap_err();

        match error {
            LoadProjectError::ReadFile { path, .. } => {
                assert_eq!(path, dir.path().join(MANIFEST_FILE_NAME));
            }
            other => panic!("expected ReadFile naming the missing manifest, got {other:?}"),
        }
    }

    #[test]
    fn a_schema_file_the_manifest_references_but_that_is_missing_reports_its_own_exact_path() {
        let dir = saved_project_dir(&["hr", "sales"]);
        let missing = dir.path().join("schemas/sales.json");
        fs::remove_file(&missing).unwrap();

        let error = load_project(dir.path()).unwrap_err();

        match error {
            LoadProjectError::ReadFile { path, .. } => {
                assert_eq!(path, missing);
            }
            other => panic!("expected ReadFile naming the missing schema file, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_layout_file_reports_its_own_exact_path() {
        let dir = saved_project_dir(&["hr"]);
        let missing = dir.path().join("layout.json");
        fs::remove_file(&missing).unwrap();

        let error = load_project(dir.path()).unwrap_err();

        match error {
            LoadProjectError::ReadFile { path, .. } => {
                assert_eq!(path, missing);
            }
            other => panic!("expected ReadFile naming the missing layout file, got {other:?}"),
        }
    }

    // -- Non-UTF-8 content: must fail cleanly, never panic or silently
    // lossy-convert.

    #[test]
    fn a_manifest_that_is_not_valid_utf_8_fails_cleanly_instead_of_a_panic_or_lossy_conversion() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(MANIFEST_FILE_NAME), [0xFF, 0xFE, 0xFD]).unwrap();

        let error = load_project(dir.path()).unwrap_err();

        match error {
            LoadProjectError::ReadFile { path, source } => {
                assert_eq!(path, dir.path().join(MANIFEST_FILE_NAME));
                assert_eq!(source.kind(), io::ErrorKind::InvalidData);
            }
            other => panic!("expected ReadFile reporting invalid UTF-8, got {other:?}"),
        }
    }

    // -- Delegated content validation: this module never duplicates it,
    // only carries the core reader's own typed errors through.

    #[test]
    fn a_manifest_schema_violation_is_refused_via_the_core_readers_own_error() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(MANIFEST_FILE_NAME),
            r#"{ "formatVersion": 1 }"#,
        )
        .unwrap();

        let error = load_project(dir.path()).unwrap_err();

        assert!(
            matches!(error, LoadProjectError::Validate(_)),
            "expected Validate, got {error:?}"
        );
    }

    #[test]
    fn a_semantic_mismatch_between_the_manifest_and_a_schema_file_is_refused() {
        let dir = saved_project_dir(&["hr"]);
        // Corrupt the schema file's own id so it no longer matches the
        // manifest's declared id for it -- Manifest: Invariants ("once
        // the file at `path` is opened, equals that file's own top-level
        // `id`"), a cross-file check only the semantic pass performs.
        let path = dir.path().join("schemas/hr.json");
        let mut value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        value["id"] = serde_json::json!("sch_other");
        fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();

        let error = load_project(dir.path()).unwrap_err();

        assert!(
            matches!(error, LoadProjectError::Semantic(_)),
            "expected Semantic, got {error:?}"
        );
    }

    // -- Round-trip: save -> load equals the original input.

    #[test]
    fn a_save_then_load_round_trip_preserves_the_schema_names() {
        let dir = saved_project_dir(&["hr", "sales"]);

        let loaded = load_project(dir.path()).unwrap();

        let mut names: Vec<&str> = loaded
            .schemas()
            .iter()
            .map(|schema| schema.name().as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["hr", "sales"]);
    }

    // -- Tracing -- mirrors `save.rs`'s own span/event tests.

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
    fn load_project_emits_a_span_named_adapter_fs_load_project() {
        let dir = saved_project_dir(&["hr"]);
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            load_project(dir.path()).unwrap();
        });

        assert!(
            buf.contents().contains("adapter_fs.load_project"),
            "expected an adapter_fs.load_project span in: {}",
            buf.contents()
        );
    }

    #[test]
    fn load_project_emits_an_info_result_event_carrying_the_schema_count() {
        let dir = saved_project_dir(&["hr", "sales"]);
        let buf = SharedBuffer::default();
        let subscriber = capturing_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            load_project(dir.path()).unwrap();
        });

        let contents = buf.contents();
        assert!(
            contents.contains("project loaded"),
            "expected a load-result event in: {contents}"
        );
        assert!(
            contents.contains("schemas=2"),
            "expected the result event to carry the loaded schema count in: {contents}"
        );
    }
}
