//! Reader pass 1 (`specs/project-save-load/tasks.md` task 6): validates a
//! single raw JSON file against its own file kind's published JSON Schema
//! (`docs/reference/{manifest,model-file,layout-file}.schema.json`),
//! embedded into this crate at build time -- never read from the
//! filesystem at runtime. `docs/reference/model-files.md`'s own
//! Versioning policy names this pass directly: "the reader's two
//! validation passes -- JSON Schema validation per file, then semantic
//! validation over the assembled project -- ... are
//! `specs/project-save-load/tasks.md` tasks 6 and 7's to implement".
//! Ahead of schema validation, this module also implements the
//! newer-`formatVersion`-refusal check Versioning policy's own "Refusal
//! of a newer formatVersion" section fixes as a *distinct*, prior
//! concern: "a file's `formatVersion` is the first thing a reader
//! inspects, before running JSON Schema validation against it ... the
//! reader does not attempt schema or semantic validation against a shape
//! it does not understand, and does not guess" -- both are pass-1
//! concerns per that section's own framing, so both live here.
//!
//! ## Scope: this is pass 1 only
//!
//! [`validate_project_file`] never resolves a cross-file reference or
//! checks identity uniqueness (Versioning policy: "the reader's two
//! validation passes -- JSON Schema validation per file, then semantic
//! validation over the assembled project"; the second pass is task 7's).
//! A file that is schema-valid in isolation is this function's entire
//! contract -- it says nothing about, say, whether a manifest's
//! `schemas[].id` actually matches the schema file it points at, or
//! whether two schemas declare the same `id`.
//!
//! ## Why this returns the parsed `serde_json::Value`, not a domain type
//!
//! Validating with the `jsonschema` crate already requires parsing
//! `contents` into a `serde_json::Value` (`jsonschema::Validator::validate`
//! takes a `&Value`); handing that same parsed value back to the caller,
//! rather than only `Ok(())`, spares task 7 a second, redundant parse of
//! the identical string to get the typed value it actually needs.
//! Deserializing into `crate::model`/manifest/layout domain types stays
//! task 7's job, deliberately not started here: unknown-field capture is
//! a byproduct of *that* deserialization, not of schema validation, and
//! the semantic pass needs the whole assembled project in hand, not one
//! file in isolation (`super`'s own module docs: "No reading. JSON Schema
//! validation, semantic validation, unknown-field capture/round-trip, and
//! version migration are tasks 6-8's" -- this task narrows that list to
//! schema validation, and schema validation alone).
//!
//! ## Embedding: `include_str!`, following this workspace's own precedent
//!
//! `crates/ui/src/i18n/catalog.rs` already embeds this workspace's Fluent
//! catalogs the identical way (`include_str!("../../resources/i18n/en.ftl")`,
//! that module's own docs: "Every shipped catalog, embedded into the
//! binary at compile time via `include_str!`"). `docs/reference/` is
//! already this corpus's one published source of truth for these three
//! schemas (`crate::project`'s own module docs; every fenced JSON example
//! in `docs/reference/model-files.md` is drawn from the same files these
//! constants embed) -- copying them into a crate-local `resources/`
//! directory first, the way the i18n catalogs do, would only add a second
//! copy that could drift out of sync with the published one, for no
//! benefit `include_str!` pointing at `docs/reference/` directly does not
//! already give. A `build.rs` copy step (this crate has none today) would
//! buy nothing either: `include_str!`'s only requirement is a path fixed
//! at compile time, which a plain relative path from this file already
//! satisfies.
//!
//! ## `formatVersion`: only the newer-than-current case is inspected here
//!
//! `docs/reference/{manifest,model-file,layout-file}.schema.json` already
//! declare `formatVersion` as `{"type": "integer", "const": 1}` -- an
//! absent, wrongly-typed, or fractional `formatVersion` is therefore
//! already a schema violation [`validate_against_embedded_schema`]
//! reports ordinarily, through the exact same path as any other known-
//! field violation (Versioning policy's "Strict on known fields"). What
//! the *schema* cannot express is a value the schema does not even
//! attempt to judge ("does not attempt schema ... validation against a
//! shape it does not understand") -- that is this section's one job:
//! read `formatVersion` off the raw parsed value before validating
//! anything, and only when it is present *and* parses as a plain
//! non-negative JSON integer *and* exceeds `super::FORMAT_VERSION`
//! (every file kind's current, and today only, defined version --
//! Versioning policy: "1 is the only value this document currently
//! defines" for all three kinds alike), refuse outright, before a
//! [`jsonschema::Validator`] is ever built. Every other malformed shape
//! `formatVersion` could take (missing, a string, a float, negative) is
//! left to schema validation, which already refuses each of them
//! correctly on its own -- duplicating that logic here would only add a
//! second, redundant path to keep in sync with the schema's own `const`.
//!
//! ## Why a fresh `jsonschema::Validator` per call
//!
//! [`validate_against_embedded_schema`] parses `kind`'s embedded schema
//! and compiles a [`jsonschema::Validator`] from it on every call, rather
//! than caching one per [`FileKind`] across calls. This task carries no
//! performance target of its own (the PRD's 200-table load-time budget is
//! `specs/project-save-load/tasks.md` task 12's, over the *whole* load
//! pipeline, not this one function) and compiling a validator from one of
//! these three modest, `$ref`-free schemas is inexpensive relative to
//! that budget's real cost centers (filesystem I/O, per-entity
//! deserialization). Caching (e.g. one `std::sync::LazyLock<Validator>`
//! per file kind) is a straightforward later optimization if task 12's
//! own benchmark ever shows this call site matters -- not added
//! pre-emptively here (YAGNI).

use serde_json::Value;
use thiserror::Error;

/// Which of the three ADR-007 project file kinds a raw JSON payload
/// claims to be (`docs/reference/model-files.md`'s "Project directory
/// overview": a manifest, a per-schema model file, a layout file) --
/// fixes which embedded schema [`validate_project_file`] validates
/// `contents` against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Manifest,
    ModelFile,
    LayoutFile,
}

impl FileKind {
    /// A short, human-readable label for this file kind, used only
    /// inside [`ProjectFileReadError`]'s own `Display` rendering for logs
    /// and debugging -- never shown to a user directly
    /// (docs/standards/logging-errors.md: "never pre-rendered user
    /// text"; the UI maps this error's structured `kind` field to an
    /// i18n key instead, exactly as `project::manifest::UnsafeSchemaNameError`'s
    /// own module docs already establish for this crate's other typed
    /// errors: "a caller ... maps this to an i18n key rather than
    /// displaying this message directly"). `pub(super)` rather than
    /// private: `crate::project::semantic`'s own
    /// `ProjectSemanticError::Malformed` (pass 2, task 7) reuses this same
    /// label for the identical reason, rather than duplicating the match.
    pub(super) fn label(self) -> &'static str {
        match self {
            FileKind::Manifest => "manifest",
            FileKind::ModelFile => "model file",
            FileKind::LayoutFile => "layout file",
        }
    }

    /// This file kind's own published JSON Schema source, embedded at
    /// build time (module docs above) -- never read from the filesystem
    /// at runtime.
    fn schema_source(self) -> &'static str {
        match self {
            FileKind::Manifest => {
                include_str!("../../../../docs/reference/manifest.schema.json")
            }
            FileKind::ModelFile => {
                include_str!("../../../../docs/reference/model-file.schema.json")
            }
            FileKind::LayoutFile => {
                include_str!("../../../../docs/reference/layout-file.schema.json")
            }
        }
    }
}

/// Reader pass 1's own failure modes (module docs above): a payload that
/// is not valid JSON at all, a `formatVersion` newer than this build
/// supports for that file kind (refused before schema validation ever
/// runs), or an ordinary JSON Schema violation. Every field but one is
/// machine-readable data carried verbatim, not pre-rendered user text
/// (docs/standards/logging-errors.md's binding clause: "typed errors
/// carrying machine-readable parameters"); `reason` is that one field --
/// itself a rendered message, kept as the underlying crate's own
/// `Display` output rather than hand-re-derived. Unlike `adapter-config`'s
/// own `ConnectionsFileError::Parse`, which embeds its `serde_json::Error`
/// directly as a `source` field (and derives only `Debug, Error`, not
/// `Clone`/`PartialEq`/`Eq`, since `serde_json::Error` implements
/// neither), this enum flattens both `serde_json::Error` and
/// `jsonschema::ValidationError` to an owned `String` so the whole enum
/// can stay `Clone + PartialEq + Eq` -- a real, deliberate trade-off, not
/// the identical shape: `std::error::Error::source()` on this type
/// returns `None`, and `SchemaViolation`'s `jsonschema::ValidationError`
/// is lifetime-bound to the instance it validated, so it could not have
/// been embedded directly here even without the derive constraint.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProjectFileReadError {
    /// `contents` could not even be parsed as JSON -- the file kind's own
    /// schema was never consulted, because there was no JSON instance to
    /// consult it against.
    #[error("{file_identity}: not valid JSON ({reason})")]
    MalformedJson {
        /// Whatever the caller already had in hand to name this file
        /// (module docs on [`validate_project_file`]).
        file_identity: String,
        /// `serde_json::Error`'s own rendered message.
        reason: String,
    },

    /// `formatVersion` names a value greater than `super::FORMAT_VERSION`
    /// -- this file kind's own current, only-defined version (module docs
    /// above) -- refused before schema validation ever ran.
    #[error(
        "{file_identity}: declares formatVersion {declared} for a {kind}, newer than the highest formatVersion this build supports ({supported})",
        kind = kind.label()
    )]
    UnsupportedFormatVersion {
        file_identity: String,
        kind: FileKind,
        /// The `formatVersion` the file itself declares.
        declared: u64,
        /// The highest `formatVersion` this build understands for `kind`
        /// -- always `super::FORMAT_VERSION` today (module docs above).
        supported: u32,
    },

    /// `contents` parses as JSON but violates its file kind's own
    /// published schema at `json_path` -- a JSON Pointer (RFC 6901) into
    /// the *instance* (`jsonschema::ValidationError::instance_path`).
    /// `violated_keyword` is the JSON Schema keyword that rejected it
    /// (`"type"`, `"required"`, `"enum"`, `"const"`, ... --
    /// `jsonschema::ValidationErrorKind::keyword`'s own stable,
    /// machine-readable keyword name), `schema_path` the matching
    /// location inside the *schema* itself
    /// (`jsonschema::ValidationError::schema_path`, "which constraint"),
    /// and `reason` the crate's own rendered message (module docs above).
    #[error("{file_identity} ({kind}) at {json_path}: {reason}", kind = kind.label())]
    SchemaViolation {
        file_identity: String,
        kind: FileKind,
        /// JSON Pointer into the instance that failed (Strict on known
        /// fields: "the exact path notation" this variant reports).
        json_path: String,
        /// JSON Pointer into the schema itself, naming which constraint
        /// was violated.
        schema_path: String,
        /// The JSON Schema keyword that rejected the instance (e.g.
        /// `"type"`, `"required"`, `"enum"`).
        violated_keyword: String,
        /// `jsonschema::ValidationError`'s own rendered message.
        reason: String,
    },
}

/// Reader pass 1 (module docs above): validates `contents` -- claimed to
/// be a `kind` file -- against that file kind's own embedded JSON Schema,
/// after first refusing a `formatVersion` newer than this build
/// understands. `file_identity` is whatever the caller already has in
/// hand to name the file inside a resulting error -- a filesystem path
/// once `crates/adapter-fs` exists (`specs/project-save-load/tasks.md`
/// task 10), or, until then, a plain label such as `"manifest.json"` or a
/// manifest's own `schemas[].path` value; this function never touches a
/// filesystem itself, so it neither validates nor interprets
/// `file_identity` beyond carrying it through verbatim into whichever
/// [`ProjectFileReadError`] variant applies.
///
/// `Ok(value)` is the parsed instance itself (module docs above: "Why
/// this returns the parsed `serde_json::Value`"), ready for task 7 to
/// deserialize into a domain type without a second parse of `contents`.
pub fn validate_project_file(
    file_identity: &str,
    kind: FileKind,
    contents: &str,
) -> Result<Value, ProjectFileReadError> {
    let instance: Value =
        serde_json::from_str(contents).map_err(|source| ProjectFileReadError::MalformedJson {
            file_identity: file_identity.to_string(),
            reason: source.to_string(),
        })?;

    if let Some(declared) = declared_format_version(&instance) {
        let supported = u64::from(super::FORMAT_VERSION);
        if declared > supported {
            return Err(ProjectFileReadError::UnsupportedFormatVersion {
                file_identity: file_identity.to_string(),
                kind,
                declared,
                supported: super::FORMAT_VERSION,
            });
        }
    }

    validate_against_embedded_schema(file_identity, kind, &instance)?;

    Ok(instance)
}

/// A plain, non-negative JSON integer read off `instance`'s own top-level
/// `formatVersion` field, or `None` for every other shape that field
/// could take (missing, a string, a float, negative) -- module docs
/// above explain why those shapes are deliberately left to schema
/// validation instead of being judged here.
fn declared_format_version(instance: &Value) -> Option<u64> {
    instance.get("formatVersion")?.as_u64()
}

/// Compiles `kind`'s own embedded schema (module docs above: "Why a
/// fresh `jsonschema::Validator` per call") and validates `instance`
/// against it, translating the first violation `jsonschema` reports --
/// `jsonschema::Validator::validate` already stops at the first one, the
/// same "a violation refuses the whole load" posture Versioning policy's
/// own "Strict on known fields" section states -- into
/// [`ProjectFileReadError::SchemaViolation`].
fn validate_against_embedded_schema(
    file_identity: &str,
    kind: FileKind,
    instance: &Value,
) -> Result<(), ProjectFileReadError> {
    let schema: Value = serde_json::from_str(kind.schema_source()).expect(
        "this crate's own embedded docs/reference/*.schema.json is valid JSON -- a build-time \
         constant, never user input, already re-verified live by \
         crates/core/tests/project_writer_schema_validation.rs's identical files",
    );
    let validator = jsonschema::validator_for(&schema).expect(
        "this crate's own embedded docs/reference/*.schema.json is a valid Draft 2020-12 \
         schema -- the exact published file docs/reference/model-files.md's own JSON Schema \
         subsections cite, and the one crates/core/tests/project_writer_schema_validation.rs \
         already validates real writer output against",
    );

    if let Err(error) = validator.validate(instance) {
        return Err(ProjectFileReadError::SchemaViolation {
            file_identity: file_identity.to_string(),
            kind,
            json_path: error.instance_path().to_string(),
            schema_path: error.schema_path().to_string(),
            violated_keyword: error.kind().keyword().to_string(),
            reason: error.to_string(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_manifest_json() -> &'static str {
        r#"{
            "formatVersion": 1,
            "schemas": [
                { "id": "sch_hr", "name": "hr", "path": "schemas/hr.json" }
            ],
            "layoutFile": "layout.json",
            "extensions": []
        }"#
    }

    fn valid_model_file_json() -> &'static str {
        r#"{
            "formatVersion": 1,
            "id": "sch_hr",
            "name": "hr",
            "comment": "Employees and departments",
            "sequences": [],
            "enumTypes": [],
            "domainTypes": [],
            "compositeTypes": [],
            "tables": [],
            "views": [],
            "materializedViews": [],
            "functions": [],
            "procedures": []
        }"#
    }

    fn valid_layout_file_json() -> &'static str {
        r#"{
            "formatVersion": 1,
            "layoutMode": "preserve",
            "schemas": []
        }"#
    }

    #[test]
    fn a_valid_manifest_is_accepted_and_handed_back_as_the_parsed_instance() {
        let value =
            validate_project_file("manifest.json", FileKind::Manifest, valid_manifest_json())
                .unwrap();
        assert_eq!(value["layoutFile"], "layout.json");
    }

    #[test]
    fn a_valid_model_file_is_accepted() {
        assert!(
            validate_project_file(
                "schemas/hr.json",
                FileKind::ModelFile,
                valid_model_file_json(),
            )
            .is_ok()
        );
    }

    #[test]
    fn a_valid_layout_file_is_accepted() {
        assert!(
            validate_project_file(
                "layout.json",
                FileKind::LayoutFile,
                valid_layout_file_json(),
            )
            .is_ok()
        );
    }

    #[test]
    fn malformed_json_is_refused_without_ever_consulting_the_schema() {
        let error =
            validate_project_file("manifest.json", FileKind::Manifest, "{ not json").unwrap_err();
        match error {
            ProjectFileReadError::MalformedJson { file_identity, .. } => {
                assert_eq!(file_identity, "manifest.json");
            }
            other => panic!("expected MalformedJson, got {other:?}"),
        }
    }

    #[test]
    fn a_wrong_type_on_a_known_field_is_refused_naming_the_file_and_the_json_path() {
        let mut value: Value = serde_json::from_str(valid_model_file_json()).unwrap();
        value["comment"] = serde_json::json!(42);
        let contents = serde_json::to_string(&value).unwrap();

        let error =
            validate_project_file("schemas/hr.json", FileKind::ModelFile, &contents).unwrap_err();

        match error {
            ProjectFileReadError::SchemaViolation {
                file_identity,
                json_path,
                violated_keyword,
                ..
            } => {
                assert_eq!(file_identity, "schemas/hr.json");
                assert_eq!(json_path, "/comment");
                assert_eq!(violated_keyword, "type");
            }
            other => panic!("expected SchemaViolation, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_required_field_is_refused_naming_the_file_and_the_missing_field() {
        let mut value: Value = serde_json::from_str(valid_model_file_json()).unwrap();
        value.as_object_mut().unwrap().remove("name");
        let contents = serde_json::to_string(&value).unwrap();

        let error =
            validate_project_file("schemas/hr.json", FileKind::ModelFile, &contents).unwrap_err();

        match error {
            ProjectFileReadError::SchemaViolation {
                file_identity,
                violated_keyword,
                reason,
                ..
            } => {
                assert_eq!(file_identity, "schemas/hr.json");
                assert_eq!(violated_keyword, "required");
                assert!(
                    reason.contains("name"),
                    "expected the reason to name the missing field, got: {reason}"
                );
            }
            other => panic!("expected SchemaViolation, got {other:?}"),
        }
    }

    #[test]
    fn a_bad_enum_value_is_refused_naming_the_file_and_the_json_path() {
        let mut value: Value = serde_json::from_str(valid_layout_file_json()).unwrap();
        value["layoutMode"] = serde_json::json!("bogus");
        let contents = serde_json::to_string(&value).unwrap();

        let error =
            validate_project_file("layout.json", FileKind::LayoutFile, &contents).unwrap_err();

        match error {
            ProjectFileReadError::SchemaViolation {
                file_identity,
                json_path,
                violated_keyword,
                ..
            } => {
                assert_eq!(file_identity, "layout.json");
                assert_eq!(json_path, "/layoutMode");
                assert_eq!(violated_keyword, "enum");
            }
            other => panic!("expected SchemaViolation, got {other:?}"),
        }
    }

    #[test]
    fn a_newer_format_version_is_refused_before_schema_validation_even_runs() {
        // The file also fails schema validation for an unrelated reason
        // (its own `name` is missing) -- proving the version check really
        // does run first, not merely that it runs at all.
        let mut value: Value = serde_json::from_str(valid_model_file_json()).unwrap();
        value["formatVersion"] = serde_json::json!(2);
        value.as_object_mut().unwrap().remove("name");
        let contents = serde_json::to_string(&value).unwrap();

        let error =
            validate_project_file("schemas/hr.json", FileKind::ModelFile, &contents).unwrap_err();

        match error {
            ProjectFileReadError::UnsupportedFormatVersion {
                file_identity,
                declared,
                supported,
                ..
            } => {
                assert_eq!(file_identity, "schemas/hr.json");
                assert_eq!(declared, 2);
                assert_eq!(supported, 1);
            }
            other => panic!("expected UnsupportedFormatVersion, got {other:?}"),
        }
    }

    #[test]
    fn a_newer_format_version_on_a_manifest_is_refused_before_schema_validation_even_runs() {
        // Same proof as the ModelFile case above, for Manifest: the version
        // check is kind-agnostic (never branches on FileKind), but that is
        // only test-proven for ModelFile unless every kind gets its own
        // co-occurring-violation case.
        let mut value: Value = serde_json::from_str(valid_manifest_json()).unwrap();
        value["formatVersion"] = serde_json::json!(2);
        value.as_object_mut().unwrap().remove("layoutFile");
        let contents = serde_json::to_string(&value).unwrap();

        let error =
            validate_project_file("manifest.json", FileKind::Manifest, &contents).unwrap_err();

        match error {
            ProjectFileReadError::UnsupportedFormatVersion {
                declared,
                supported,
                ..
            } => {
                assert_eq!(declared, 2);
                assert_eq!(supported, 1);
            }
            other => panic!("expected UnsupportedFormatVersion, got {other:?}"),
        }
    }

    #[test]
    fn a_newer_format_version_on_a_layout_file_is_refused_before_schema_validation_even_runs() {
        let mut value: Value = serde_json::from_str(valid_layout_file_json()).unwrap();
        value["formatVersion"] = serde_json::json!(2);
        value.as_object_mut().unwrap().remove("layoutMode");
        let contents = serde_json::to_string(&value).unwrap();

        let error =
            validate_project_file("layout.json", FileKind::LayoutFile, &contents).unwrap_err();

        match error {
            ProjectFileReadError::UnsupportedFormatVersion {
                declared,
                supported,
                ..
            } => {
                assert_eq!(declared, 2);
                assert_eq!(supported, 1);
            }
            other => panic!("expected UnsupportedFormatVersion, got {other:?}"),
        }
    }

    #[test]
    fn an_unrecognized_field_survives_validation_without_the_reader_adding_extra_strictness() {
        let mut value: Value = serde_json::from_str(valid_manifest_json()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("aFieldFromTheFuture".to_string(), serde_json::json!(true));
        let contents = serde_json::to_string(&value).unwrap();

        let result = validate_project_file("manifest.json", FileKind::Manifest, &contents);

        assert!(
            result.is_ok(),
            "an unknown top-level field must not be refused: {result:?}"
        );
    }

    #[test]
    fn an_unrecognized_nested_field_survives_validation_too() {
        let mut value: Value = serde_json::from_str(valid_manifest_json()).unwrap();
        value["schemas"][0]["fromAnExternalEditor"] = serde_json::json!("kept as-is");
        let contents = serde_json::to_string(&value).unwrap();

        let result = validate_project_file("manifest.json", FileKind::Manifest, &contents);

        assert!(
            result.is_ok(),
            "an unknown nested field must not be refused: {result:?}"
        );
    }
}
