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

use crate::model::{Extension, SchemaModel};
use serde::Serialize;
use thiserror::Error;

use super::canonical_json;
use super::reference_dto::{ReferenceDto, reference_dto};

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
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestDto {
    format_version: u32,
    schemas: Vec<SchemaFileEntryDto>,
    layout_file: String,
    extensions: Vec<ExtensionEntryDto>,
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
/// always safe by construction.
pub(super) const LAYOUT_FILE_PATH: &str = "layout.json";

fn schema_file_entry_dto(
    schema: &SchemaModel,
) -> Result<SchemaFileEntryDto, UnsafeSchemaNameError> {
    Ok(SchemaFileEntryDto {
        id: schema.id().as_str().to_string(),
        name: schema.name().as_str().to_string(),
        path: schema_file_path(schema.name().as_str())?,
    })
}

fn extension_entry_dto(extension: &Extension) -> ExtensionEntryDto {
    ExtensionEntryDto {
        id: extension.id().as_str().to_string(),
        name: extension.name().as_str().to_string(),
        version: extension.version().as_str().to_string(),
        relocatable: extension.relocatable(),
        install_schema: reference_dto(extension.install_schema()),
        comment: extension.comment().map(str::to_string),
    }
}

/// Renders `manifest.json`'s canonical JSON — `schemas` in `schemas_in_order`
/// (already sorted by the caller, `writer`'s own module docs: "the exact
/// ordering key is the writer's own choice"; `writer::write_project` picks
/// schema name), `extensions` sorted here by this module's own tie-break,
/// each extension's own `name` (`super`'s own module docs). `Err` the first
/// time a schema's own name cannot be turned into a safe `path`
/// ([`schema_file_path`]/module docs above) — the manifest is never
/// partially rendered.
pub(super) fn manifest_json(
    schemas_in_order: &[&SchemaModel],
    extensions: &[Extension],
) -> Result<String, UnsafeSchemaNameError> {
    let mut sorted_extensions: Vec<&Extension> = extensions.iter().collect();
    sorted_extensions.sort_by_key(|extension| extension.name().as_str());

    let schemas = schemas_in_order
        .iter()
        .map(|schema| schema_file_entry_dto(schema))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(canonical_json(&ManifestDto {
        format_version: super::FORMAT_VERSION,
        schemas,
        layout_file: LAYOUT_FILE_PATH.to_string(),
        extensions: sorted_extensions
            .into_iter()
            .map(extension_entry_dto)
            .collect(),
    }))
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
        let json = manifest_json(&[&schema], &[]).unwrap();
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
        let json = manifest_json(&[], &[]).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["formatVersion"], 1);
    }

    #[test]
    fn a_schema_file_entry_uses_the_documented_path_convention() {
        let schema = empty_schema("sch_sales", "sales");
        let json = manifest_json(&[&schema], &[]).unwrap();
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
        let json = manifest_json(&[], &extensions).unwrap();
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
        let json = manifest_json(&[], &extensions).unwrap();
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
        let json = manifest_json(&[&schema], &extensions).unwrap();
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
        let json = manifest_json(&[&schema], &[]).unwrap();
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
        let error = manifest_json(&[&schema], &[]).unwrap_err();
        assert_eq!(
            error,
            UnsafeSchemaNameError {
                name: "../evil".to_string()
            }
        );
    }
}
