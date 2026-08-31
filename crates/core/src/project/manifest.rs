//! The manifest's canonical JSON shape (`docs/reference/model-files.md`'s
//! Manifest section): `formatVersion`, `schemas` (one entry per per-schema
//! model file), `layoutFile`, and `extensions` (database-scoped, Extension
//! section) — `super`'s own module docs explain the DTO-per-shape
//! convention this follows.
//!
//! ## Why a schema's own `path` can fail to build
//!
//! [`schema_file_path`] builds `schemas[].path` from a schema's own
//! unqualified [`ObjectName`] (File layout convention below:
//! `schemas/<name>.json`). `ObjectName::new` only rejects a blank value
//! (`crate::model::name`'s own module docs) — nothing stops a PostgreSQL
//! schema literally named `../evil` (confirmed live: `CREATE SCHEMA
//! "../evil"` succeeds against a real server, and nothing in the import
//! pipeline's own schema-listing query restricts characters beyond the
//! non-system-schema/privilege filters it already applies,
//! `crates/adapter-pg/src/introspection/schemas.rs`). Anchoring the path
//! on the schema's [`crate::model::EntityId`] instead would not help:
//! `crate::reverse_engineering::orchestrator`'s own `fresh_schema_id`
//! mints a schema's id as `sch_` plus its own name verbatim, so an
//! `EntityId` for a schema named `../evil` is `sch_../evil` — the
//! identical gap, one prefix later.
//!
//! Every path this manifest carries (`schemas[].path`, `layoutFile`) must
//! satisfy `docs/reference/manifest.schema.json`'s own `relativePath`
//! `$def` — never absolute, never containing a `\`, never containing a
//! `..` path segment (Manifest: "Every path this shape carries ... is
//! relative to the project directory's own root ... never absolute, and
//! never containing a `..` segment"). [`schema_file_path`] builds
//! `schemas/<name>.json` — a fixed `schemas/` prefix, the name, then a
//! literal `.json` suffix glued directly on (no separator) — so the
//! resulting path can violate that pattern only if `name` itself embeds a
//! `/` or a `\`: a `/` can split `name` into extra path segments (e.g.
//! `../evil` yields `schemas/../evil.json`, which decomposes into the
//! segments `schemas`, `..`, `evil.json` — a live `..` segment); a `\` is
//! forbidden outright, unconditionally, by the pattern. A `name` with
//! neither character can never produce a `..` segment on its own: the only
//! `/` in the resulting path is the one already in the `schemas/` prefix,
//! and the segment that follows it is always `<name>.json`, which can
//! never equal `..` exactly because of the trailing `.json`. Rejecting
//! `/` and `\` in `name` is therefore both necessary (it is the only way
//! the pattern can be violated through this template) and sufficient
//! (nothing else about a non-blank [`ObjectName`] can violate it) —
//! [`UnsafeSchemaNameError`] is the typed, machine-readable refusal
//! (docs/standards/logging-errors.md: "never pre-rendered user text") a
//! caller sees for the narrow, real (if it requires DDL privilege on the
//! source database) case where a name fails this check.

use crate::model::{EntityId, Extension, ExtensionVersion, ObjectName, SchemaModel};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use super::canonical_json;
use super::reference_dto::{ReferenceDto, ReferenceRead, reference_dto, reference_from_read};
use super::unknown_fields::{EntityKind, UnknownFields};

/// A schema name that cannot be represented as a safe project-relative
/// file path (module docs above spell out exactly which names this
/// rejects and why). Carries the offending name verbatim as a
/// machine-readable parameter, not pre-rendered text
/// (docs/standards/logging-errors.md) — a caller (eventually the save
/// flow's UI) maps this to an i18n key rather than displaying this
/// message directly.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "schema name {name:?} cannot be written as a safe project file path (must not contain '/' or '\\')"
)]
pub struct UnsafeSchemaNameError {
    /// The offending schema's own catalog name, verbatim.
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SchemaFileEntryDto {
    id: String,
    name: String,
    path: String,
    /// Unrecognized fields this entry's own `id` had captured on a prior
    /// load (`super::unknown_fields`'s own module docs: "canonical
    /// placement falls out of `#[serde(flatten)]`'s own streaming
    /// behavior"). Always last among this struct's own fields, matching
    /// Versioning policy's "after every field this document defines …
    /// ordered by key name".
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExtensionEntryDto {
    id: String,
    name: String,
    version: String,
    relocatable: bool,
    install_schema: ReferenceDto,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestDto {
    format_version: u32,
    schemas: Vec<SchemaFileEntryDto>,
    layout_file: String,
    extensions: Vec<ExtensionEntryDto>,
    /// This manifest's own top-level unrecognized fields — a singleton
    /// capture, since `manifest.json` carries no `id` of its own
    /// (`super::unknown_fields`'s own module docs).
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// The per-schema model file's own path convention, relative to the
/// project directory's own root (Manifest: "File layout convention" —
/// `schemas/<name>.json`, one file per schema, named after the schema's
/// own unqualified name) — `Err(UnsafeSchemaNameError)` when `schema_name`
/// cannot be represented this way (module docs above spell out exactly
/// which names this rejects and why).
pub(super) fn schema_file_path(schema_name: &str) -> Result<String, UnsafeSchemaNameError> {
    if schema_name.contains('/') || schema_name.contains('\\') {
        return Err(UnsafeSchemaNameError {
            name: schema_name.to_string(),
        });
    }
    Ok(format!("schemas/{schema_name}.json"))
}

/// The project's one layout file's path, relative to the project
/// directory's own root (Manifest: "File layout convention" —
/// `layout.json`, alongside `manifest.json`). A fixed literal, never
/// built from untrusted input, so unlike [`schema_file_path`] it is
/// always safe by construction. `pub` (re-exported at `crate::project`)
/// rather than `pub(super)`, so `crates/adapter-fs` (task 10) targets
/// this one constant when turning a [`super::ProjectFileSet`] into a
/// file on disk, instead of duplicating the literal `"layout.json"` a
/// second time in a different crate.
pub const LAYOUT_FILE_PATH: &str = "layout.json";

fn schema_file_entry_dto(
    schema: &SchemaModel,
    unknown: &UnknownFields,
) -> Result<SchemaFileEntryDto, UnsafeSchemaNameError> {
    Ok(SchemaFileEntryDto {
        id: schema.id().as_str().to_string(),
        name: schema.name().as_str().to_string(),
        path: schema_file_path(schema.name().as_str())?,
        extra: unknown.entity_fields(EntityKind::ManifestSchemaEntry, schema.id().as_str()),
    })
}

fn extension_entry_dto(extension: &Extension, unknown: &UnknownFields) -> ExtensionEntryDto {
    ExtensionEntryDto {
        id: extension.id().as_str().to_string(),
        name: extension.name().as_str().to_string(),
        version: extension.version().as_str().to_string(),
        relocatable: extension.relocatable(),
        install_schema: reference_dto(extension.install_schema()),
        comment: extension.comment().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::ManifestExtensionEntry, extension.id().as_str()),
    }
}

/// Renders `manifest.json`'s canonical JSON — `schemas` in `schemas_in_order`
/// (already sorted by the caller, `writer`'s own module docs: "the exact
/// ordering key is the writer's own choice"; `writer::write_project` picks
/// schema name), `extensions` sorted here by this module's own tie-break,
/// each extension's own `name` (`super`'s own module docs). `unknown` merges
/// back every unrecognized field a prior load captured on this manifest's
/// own top-level object, a `schemas[]` entry, or an `extensions[]` entry
/// (`super::unknown_fields`'s own module docs) — an object no longer
/// present in `schemas_in_order`/`extensions` (deleted since it was loaded)
/// simply never has its captured fields looked up here, so they are not
/// re-emitted (Versioning policy: "the object it is attached to still
/// exists ... an object the user deletes takes every field attached to it
/// along with it"). `Err` the first time a schema's own name cannot be
/// turned into a safe `path` ([`schema_file_path`]/module docs above) — the
/// manifest is never partially rendered.
pub(super) fn manifest_json(
    schemas_in_order: &[&SchemaModel],
    extensions: &[Extension],
    unknown: &UnknownFields,
) -> Result<String, UnsafeSchemaNameError> {
    let mut sorted_extensions: Vec<&Extension> = extensions.iter().collect();
    sorted_extensions.sort_by_key(|extension| extension.name().as_str());

    let schemas = schemas_in_order
        .iter()
        .map(|schema| schema_file_entry_dto(schema, unknown))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(canonical_json(&ManifestDto {
        format_version: super::FORMAT_VERSION,
        schemas,
        layout_file: LAYOUT_FILE_PATH.to_string(),
        extensions: sorted_extensions
            .into_iter()
            .map(|extension| extension_entry_dto(extension, unknown))
            .collect(),
        extra: unknown.manifest_fields(),
    }))
}

// ---------------------------------------------------------------------
// Reader pass 2 (`specs/project-save-load/tasks.md` task 7): the inverse
// of everything above -- a `#[derive(Deserialize)]` DTO per shape
// (`super`'s own module docs: "the writer's own established
// per-entity-DTO convention"), each an owned counterpart of its `*Dto`
// sibling, plus a pure `*_from_read` conversion function back to
// `crate::model` domain types. `formatVersion` is deliberately not a
// field on [`ManifestRead`]: pass 1 (`super::reader::validate_project_file`)
// already refuses a `formatVersion` this build does not understand before
// this module ever runs, and `super::migration` (not this module) owns
// migrating an older supported version, before this module's own
// `manifest_from_value` ever sees the value -- there is currently only
// one shape for this module to read.
//
// Every fallible step here (a blank `EntityId`/`ObjectName`/
// `ExtensionVersion`, a blank `Reference` qualified name) is a defensive
// `Result`, not an `expect`: `docs/reference/manifest.schema.json`
// already constrains every one of these fields to its `nonBlankString`
// pattern, so none of them should ever actually fail against a file that
// already passed pass-1 schema validation -- but trusting that alignment
// unconditionally is exactly the "version-skewed schema at runtime"
// caveat `docs/standards/logging-errors.md`'s narrow true-invariant
// permission names, not a genuine invariant this module can lean on with
// an `expect`. Cross-file invariants (`schemas[].id`/`.name` matching the
// referenced file's own top-level `id`/`name`, `schemas[].path`/
// `layoutFile` uniqueness, `extensions[].id` uniqueness -- Manifest:
// Invariants) are deliberately *not* checked here: this module only turns
// already-schema-valid JSON into already-schema-valid domain values one
// file at a time, exactly like `manifest_json` only turns domain values
// into JSON one file at a time. The semantic pass that needs the *whole*
// assembled project in hand to check them is `crate::project::semantic`'s
// job (`super`'s own module docs).

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchemaFileEntryRead {
    id: String,
    name: String,
    path: String,
    /// Every field this struct's own named fields above did not claim
    /// (`super::unknown_fields`'s own module docs) — captured verbatim,
    /// never validated or interpreted.
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtensionEntryRead {
    id: String,
    name: String,
    version: String,
    relocatable: bool,
    install_schema: ReferenceRead,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestRead {
    schemas: Vec<SchemaFileEntryRead>,
    layout_file: String,
    extensions: Vec<ExtensionEntryRead>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// One `manifest.json` `schemas[]` entry, deserialized -- `id`/`name` kept
/// as the same validated [`EntityId`]/[`ObjectName`] types a schema file's
/// own top-level `id`/`name` deserialize into
/// ([`super::model_file::schema_model_from_value`]), so
/// `crate::project::semantic`'s cross-file identity check can compare them
/// directly with `==` rather than re-parsing strings at comparison time.
#[derive(Debug, Clone)]
pub(super) struct ManifestSchemaEntry {
    pub(super) id: EntityId,
    pub(super) name: ObjectName,
    pub(super) path: String,
}

/// `manifest.json`, deserialized and turned into domain values -- the
/// inverse of [`manifest_json`]'s own input shape, except `extensions` are
/// already the real [`Extension`] domain type (there is no intermediate
/// shape task 7 needs beyond it, unlike `schemas[]`, whose entries this
/// module keeps as [`ManifestSchemaEntry`] rather than eagerly resolving
/// each one's own model file here -- that resolution is
/// `crate::project::semantic`'s job, since it needs a caller-supplied file
/// set this module has no access to).
#[derive(Debug, Clone)]
pub(super) struct ParsedManifest {
    pub(super) schemas: Vec<ManifestSchemaEntry>,
    pub(super) layout_file: String,
    pub(super) extensions: Vec<Extension>,
}

fn extension_from_read(
    read: ExtensionEntryRead,
    unknown: &mut UnknownFields,
) -> Result<Extension, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::ManifestExtensionEntry, id.as_str(), read.extra);
    Ok(Extension::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        ExtensionVersion::new(read.version).map_err(|error| error.to_string())?,
        read.relocatable,
        reference_from_read(read.install_schema).map_err(|error| error.to_string())?,
        read.comment,
    ))
}

/// Parses `value` (already validated against `manifest.schema.json` by
/// pass 1) into a [`ParsedManifest`] -- `Err(reason)` only in the
/// defensive cases module docs above spell out; `reason` is a
/// human-readable, log-only detail (`crate::layout::LayoutStoreError`'s
/// own established shape for adapter-facing detail this crate does not
/// need a dedicated typed enum for), turned into a structured
/// [`super::semantic::ProjectSemanticError::Malformed`] by the caller,
/// which alone knows this file's own identity. `unknown` accumulates every
/// unrecognized field this manifest's own top-level object, its
/// `schemas[]` entries, and its `extensions[]` entries carried
/// (`super::unknown_fields`'s own module docs) -- the manifest's own
/// counterpart of [`manifest_json`]'s `unknown` parameter.
pub(super) fn manifest_from_value(
    value: serde_json::Value,
    unknown: &mut UnknownFields,
) -> Result<ParsedManifest, String> {
    let read: ManifestRead = serde_json::from_value(value).map_err(|error| error.to_string())?;
    // `formatVersion` is not a named field on `ManifestRead` (module docs
    // above), so it lands in `extra` alongside any genuinely unrecognized
    // field -- strip it before capturing, or a later `manifest_json`
    // would re-emit it a second time: once as its own always-stamped
    // `formatVersion` field, once again from the merged-back `extra` map.
    let mut extra = read.extra;
    extra.remove("formatVersion");
    unknown.capture_manifest(extra);

    let schemas = read
        .schemas
        .into_iter()
        .map(|entry| {
            let id = EntityId::new(entry.id).map_err(|error| error.to_string())?;
            unknown.capture_entity(EntityKind::ManifestSchemaEntry, id.as_str(), entry.extra);
            Ok(ManifestSchemaEntry {
                id,
                name: ObjectName::new(entry.name).map_err(|error| error.to_string())?,
                path: entry.path,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let extensions = read
        .extensions
        .into_iter()
        .map(|entry| extension_from_read(entry, unknown))
        .collect::<Result<Vec<_>, String>>()?;

    Ok(ParsedManifest {
        schemas,
        layout_file: read.layout_file,
        extensions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntityId, ExtensionVersion, ObjectName, Reference, RowSecurity, Table};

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

    fn an_extension(extension_name: &str, install_schema_qn: &str, external: bool) -> Extension {
        Extension::new(
            id(&format!("ext_{extension_name}")),
            name(extension_name),
            ExtensionVersion::new("1.0").unwrap(),
            true,
            Reference::new(install_schema_qn, external).unwrap(),
            None,
        )
    }

    #[test]
    fn top_level_key_order_matches_the_manifest_shape_table() {
        let schema = empty_schema("sch_hr", "hr");
        let json = manifest_json(&[&schema], &[], &UnknownFields::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["formatVersion", "schemas", "layoutFile", "extensions"]
        );
    }

    #[test]
    fn stamps_format_version_1() {
        let json = manifest_json(&[], &[], &UnknownFields::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["formatVersion"], 1);
    }

    #[test]
    fn a_schema_file_entry_uses_the_documented_path_convention() {
        let schema = empty_schema("sch_sales", "sales");
        let json = manifest_json(&[&schema], &[], &UnknownFields::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schemas"][0]["path"], "schemas/sales.json");
        assert_eq!(value["schemas"][0]["id"], "sch_sales");
        assert_eq!(value["schemas"][0]["name"], "sales");
        assert_eq!(value["layoutFile"], "layout.json");
    }

    #[test]
    fn extensions_are_sorted_by_name_regardless_of_input_order() {
        let extensions = vec![
            an_extension("pgcrypto", "public", true),
            an_extension("btree_gist", "public", true),
            an_extension("citext", "public", true),
        ];
        let json = manifest_json(&[], &extensions, &UnknownFields::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let names: Vec<&str> = value["extensions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["btree_gist", "citext", "pgcrypto"]);
    }

    #[test]
    fn an_extension_entry_carries_the_documented_key_order() {
        let extensions = vec![an_extension("citext", "public", true)];
        let json = manifest_json(&[], &extensions, &UnknownFields::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value["extensions"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "version",
                "relocatable",
                "installSchema",
                "comment"
            ]
        );
        assert_eq!(
            value["extensions"][0]["installSchema"]["qualifiedName"],
            "public"
        );
        assert_eq!(value["extensions"][0]["installSchema"]["external"], true);
    }

    #[test]
    fn never_names_a_database_connection_anywhere_in_its_output() {
        // Manifest: "No field anywhere in this shape names a database
        // connection" (spec.md's acceptance-criterion invariant).
        let schema = empty_schema("sch_sales", "sales");
        let extensions = vec![an_extension("citext", "public", true)];
        let json = manifest_json(&[&schema], &extensions, &UnknownFields::new()).unwrap();
        for forbidden in ["host", "port", "password", "tlsMode", "connection"] {
            assert!(
                !json.to_lowercase().contains(&forbidden.to_lowercase()),
                "manifest output must never mention {forbidden}: {json}"
            );
        }
    }

    #[test]
    fn a_schema_with_a_table_is_a_valid_input_alongside_extensions() {
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let schema = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let json = manifest_json(&[&schema], &[], &UnknownFields::new()).unwrap();
        assert!(json.contains("\"sales\""));
    }

    // ---------------------------------------------------------------
    // Path safety (module docs above): adversarial schema names
    // mirroring the live-verified `CREATE SCHEMA "../evil"` case.
    // ---------------------------------------------------------------

    #[test]
    fn schema_file_path_rejects_a_name_that_would_escape_the_schemas_directory() {
        // The exact live-verified reproducer: `CREATE SCHEMA "../evil"`
        // succeeds against a real PostgreSQL server, and naive
        // interpolation would have produced `schemas/../evil.json` — a
        // path containing a live `..` segment, violating
        // `docs/reference/manifest.schema.json`'s own `relativePath`
        // pattern.
        let error = schema_file_path("../evil").unwrap_err();
        assert_eq!(
            error,
            UnsafeSchemaNameError {
                name: "../evil".to_string()
            }
        );
    }

    #[test]
    fn schema_file_path_rejects_a_name_containing_a_forward_slash() {
        let error = schema_file_path("a/b").unwrap_err();
        assert_eq!(
            error,
            UnsafeSchemaNameError {
                name: "a/b".to_string()
            }
        );
    }

    #[test]
    fn schema_file_path_rejects_a_name_containing_a_backslash() {
        let error = schema_file_path("a\\b").unwrap_err();
        assert_eq!(
            error,
            UnsafeSchemaNameError {
                name: "a\\b".to_string()
            }
        );
    }

    #[test]
    fn schema_file_path_accepts_an_ordinary_name() {
        assert_eq!(schema_file_path("sales").unwrap(), "schemas/sales.json");
    }

    #[test]
    fn manifest_json_surfaces_the_typed_error_instead_of_ever_emitting_an_unsafe_path() {
        // Proves the writer's real output either never contains an unsafe
        // path, or refuses outright — this codebase's chosen answer is
        // refusal: no manifest JSON is ever produced for a schema whose
        // name cannot be turned into a safe `path`.
        let schema = empty_schema("sch_evil", "../evil");
        let error = manifest_json(&[&schema], &[], &UnknownFields::new()).unwrap_err();
        assert_eq!(
            error,
            UnsafeSchemaNameError {
                name: "../evil".to_string()
            }
        );
    }

    // ---------------------------------------------------------------
    // Reader pass 2: `manifest_from_value` (task 7).
    // ---------------------------------------------------------------

    #[test]
    fn manifest_from_value_round_trips_real_writer_output() {
        let schema = empty_schema("sch_sales", "sales");
        let extensions = vec![an_extension("citext", "public", true)];
        let json = manifest_json(&[&schema], &extensions, &UnknownFields::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let parsed = manifest_from_value(value, &mut UnknownFields::new()).unwrap();

        assert_eq!(parsed.schemas.len(), 1);
        assert_eq!(parsed.schemas[0].id.as_str(), "sch_sales");
        assert_eq!(parsed.schemas[0].name.as_str(), "sales");
        assert_eq!(parsed.schemas[0].path, "schemas/sales.json");
        assert_eq!(parsed.layout_file, "layout.json");
        assert_eq!(parsed.extensions.len(), 1);
        assert_eq!(parsed.extensions[0].name().as_str(), "citext");
    }

    #[test]
    fn manifest_from_value_reports_a_malformed_shape_defensively() {
        let value = serde_json::json!({
            "schemas": [],
            "layoutFile": "layout.json",
            "extensions": "not an array",
        });

        assert!(manifest_from_value(value, &mut UnknownFields::new()).is_err());
    }

    // ---------------------------------------------------------------
    // Unknown-field capture and merge-back (task 8): manifest.json's own
    // top-level object and its schemas[]/extensions[] entries.
    // ---------------------------------------------------------------

    #[test]
    fn manifest_from_value_captures_an_unrecognized_top_level_field() {
        let value = serde_json::json!({
            "formatVersion": 1,
            "schemas": [],
            "layoutFile": "layout.json",
            "extensions": [],
            "aFieldFromTheFuture": true,
        });
        let mut unknown = UnknownFields::new();

        manifest_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.manifest_fields()["aFieldFromTheFuture"],
            serde_json::json!(true)
        );
    }

    #[test]
    fn manifest_from_value_never_captures_the_files_own_format_version_as_unrecognized() {
        // formatVersion is not a named field on ManifestRead (module docs
        // above) -- without stripping it, it would land in `extra` and a
        // later manifest_json would emit it twice: once as its own
        // always-stamped field, once again from the merged-back `extra`
        // map.
        let value = serde_json::json!({
            "formatVersion": 1,
            "schemas": [],
            "layoutFile": "layout.json",
            "extensions": [],
        });
        let mut unknown = UnknownFields::new();

        manifest_from_value(value, &mut unknown).unwrap();

        assert!(unknown.is_empty());
        let json = manifest_json(&[], &[], &unknown).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            value
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| *k == "formatVersion")
                .count(),
            1
        );
    }

    #[test]
    fn manifest_from_value_captures_an_unrecognized_field_on_a_schemas_entry() {
        let value = serde_json::json!({
            "formatVersion": 1,
            "schemas": [
                { "id": "sch_hr", "name": "hr", "path": "schemas/hr.json", "fromAnExternalEditor": "kept" }
            ],
            "layoutFile": "layout.json",
            "extensions": [],
        });
        let mut unknown = UnknownFields::new();

        manifest_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::ManifestSchemaEntry, "sch_hr")["fromAnExternalEditor"],
            serde_json::json!("kept")
        );
    }

    #[test]
    fn manifest_from_value_captures_an_unrecognized_field_on_an_extensions_entry() {
        let value = serde_json::json!({
            "formatVersion": 1,
            "schemas": [],
            "layoutFile": "layout.json",
            "extensions": [
                {
                    "id": "ext_citext",
                    "name": "citext",
                    "version": "1.6",
                    "relocatable": true,
                    "installSchema": { "qualifiedName": "public", "external": true },
                    "comment": null,
                    "fromAnExternalEditor": "kept",
                }
            ],
        });
        let mut unknown = UnknownFields::new();

        manifest_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::ManifestExtensionEntry, "ext_citext")["fromAnExternalEditor"],
            serde_json::json!("kept")
        );
    }

    #[test]
    fn manifest_json_merges_a_captured_top_level_field_after_every_documented_field() {
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert("aFieldFromTheFuture".to_string(), serde_json::json!(true));
        unknown.capture_manifest(extra);

        let json = manifest_json(&[], &[], &unknown).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(
            keys,
            [
                "formatVersion",
                "schemas",
                "layoutFile",
                "extensions",
                "aFieldFromTheFuture"
            ]
        );
    }

    #[test]
    fn manifest_json_merges_captured_fields_after_documented_fields_sorted_by_key_among_themselves()
    {
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert("zField".to_string(), serde_json::json!(1));
        extra.insert("aField".to_string(), serde_json::json!(2));
        unknown.capture_manifest(extra);

        let json = manifest_json(&[], &[], &unknown).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(
            keys,
            [
                "formatVersion",
                "schemas",
                "layoutFile",
                "extensions",
                "aField",
                "zField"
            ]
        );
    }

    #[test]
    fn manifest_json_merges_a_captured_field_back_onto_its_own_schemas_entry() {
        let schema = empty_schema("sch_hr", "hr");
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert(
            "fromAnExternalEditor".to_string(),
            serde_json::json!("kept"),
        );
        unknown.capture_entity(EntityKind::ManifestSchemaEntry, "sch_hr", extra);

        let json = manifest_json(&[&schema], &[], &unknown).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        assert_eq!(value["schemas"][0]["fromAnExternalEditor"], "kept");
        let keys: Vec<&str> = value["schemas"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "name", "path", "fromAnExternalEditor"]);
    }

    #[test]
    fn manifest_json_never_reattaches_a_captured_field_for_a_schema_no_longer_in_the_input() {
        // The exact "deleted object" case Versioning policy names: a
        // schemas[] entry captured on a prior load, but the schema it
        // belonged to is gone from this save's own input.
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert(
            "fromAnExternalEditor".to_string(),
            serde_json::json!("kept"),
        );
        unknown.capture_entity(EntityKind::ManifestSchemaEntry, "sch_deleted", extra);

        let json = manifest_json(&[], &[], &unknown).unwrap();
        assert!(!json.contains("fromAnExternalEditor"));
    }
}
