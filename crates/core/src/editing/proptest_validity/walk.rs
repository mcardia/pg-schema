//! The independent oracle of the validity property: a reference walk over
//! the written project files, read with `serde_json` and written from
//! `docs/reference/model-files.md` (Identity; References between entities;
//! the field tables naming each reference). It shares no code with
//! `crate::project::semantic`, the reader the editor's commit-time gate
//! reuses, so a rule both of them got wrong the same way cannot hide here.
//!
//! The walk checks that ids are unique across every file, that every
//! `external: false` reference resolves in the namespace the reference
//! document assigns its field, and that every `external: true` reference
//! satisfies [`super::external_reference_accepted`]. It stops at the first
//! failure and names it.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::project::ProjectFileSet;

use super::external_reference_accepted;

const MANIFEST: &str = "manifest.json";

/// The names each reference field resolves in, read off the written files.
#[derive(Default)]
struct Namespaces {
    /// Schema names: `manifest.json`'s `schemas[].name`.
    schemas: BTreeSet<String>,
    /// `schema.table` -> that table's column names.
    tables: BTreeMap<String, BTreeSet<String>>,
    /// Relations: tables, views, materialized views and sequences, as
    /// `schema.object`.
    relations: BTreeSet<String>,
    /// Functions only, as `schema.name`; a procedure never binds a trigger.
    functions: BTreeSet<String>,
    /// `schema.table.column`.
    columns: BTreeSet<String>,
}

fn field<'a>(value: &'a Value, key: &str, location: &str) -> Result<&'a Value, String> {
    value
        .get(key)
        .ok_or_else(|| format!("{location}: missing field `{key}`"))
}

fn text<'a>(value: &'a Value, key: &str, location: &str) -> Result<&'a str, String> {
    field(value, key, location)?
        .as_str()
        .ok_or_else(|| format!("{location}: `{key}` is not a string"))
}

fn items<'a>(value: &'a Value, key: &str, location: &str) -> Result<&'a [Value], String> {
    field(value, key, location)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{location}: `{key}` is not an array"))
}

fn build_namespaces(manifest: &Value, files: &[(String, Value)]) -> Result<Namespaces, String> {
    let mut namespaces = Namespaces::default();
    for entry in items(manifest, "schemas", MANIFEST)? {
        namespaces
            .schemas
            .insert(text(entry, "name", MANIFEST)?.to_string());
    }
    for (path, file) in files {
        let schema = text(file, "name", path)?;
        for table in items(file, "tables", path)? {
            let table_name = format!("{schema}.{}", text(table, "name", path)?);
            let mut column_names = BTreeSet::new();
            for column in items(table, "columns", path)? {
                let column_name = text(column, "name", path)?;
                namespaces
                    .columns
                    .insert(format!("{table_name}.{column_name}"));
                column_names.insert(column_name.to_string());
            }
            namespaces.relations.insert(table_name.clone());
            namespaces.tables.insert(table_name, column_names);
        }
        for family in ["views", "materializedViews", "sequences"] {
            for entry in items(file, family, path)? {
                namespaces
                    .relations
                    .insert(format!("{schema}.{}", text(entry, "name", path)?));
            }
        }
        for function in items(file, "functions", path)? {
            namespaces
                .functions
                .insert(format!("{schema}.{}", text(function, "name", path)?));
        }
    }
    Ok(namespaces)
}

fn record_id(
    seen: &mut BTreeMap<String, String>,
    holder: &Value,
    location: String,
) -> Result<(), String> {
    let id = text(holder, "id", &location)?.to_string();
    if id.trim().is_empty() {
        return Err(format!("{location}: blank id"));
    }
    if let Some(first) = seen.insert(id.clone(), location.clone()) {
        return Err(format!("duplicate id `{id}`: {first} and {location}"));
    }
    Ok(())
}

fn record_family(
    seen: &mut BTreeMap<String, String>,
    parent: &Value,
    family: &str,
    location: &str,
) -> Result<(), String> {
    for (index, entry) in items(parent, family, location)?.iter().enumerate() {
        record_id(seen, entry, format!("{location}/{family}/{index}/id"))?;
    }
    Ok(())
}

/// Every id of every entity across the manifest's extensions and every
/// schema file, unique project-wide (`docs/reference/model-files.md`,
/// Identity).
fn check_identities(manifest: &Value, files: &[(String, Value)]) -> Result<(), String> {
    let mut seen = BTreeMap::new();
    record_family(&mut seen, manifest, "extensions", MANIFEST)?;
    for (path, file) in files {
        record_id(&mut seen, file, format!("{path}/id"))?;
        for family in [
            "sequences",
            "enumTypes",
            "domainTypes",
            "compositeTypes",
            "views",
            "functions",
            "procedures",
        ] {
            record_family(&mut seen, file, family, path)?;
        }
        for (table_index, table) in items(file, "tables", path)?.iter().enumerate() {
            let table_location = format!("{path}/tables/{table_index}");
            record_id(&mut seen, table, format!("{table_location}/id"))?;
            for family in [
                "columns",
                "constraints",
                "indexes",
                "triggers",
                "rlsPolicies",
            ] {
                record_family(&mut seen, table, family, &table_location)?;
            }
        }
        for (view_index, view) in items(file, "materializedViews", path)?.iter().enumerate() {
            let view_location = format!("{path}/materializedViews/{view_index}");
            record_id(&mut seen, view, format!("{view_location}/id"))?;
            record_family(&mut seen, view, "indexes", &view_location)?;
        }
    }
    Ok(())
}

/// Decides one reference: an internal one must resolve; an external one
/// must satisfy [`external_reference_accepted`].
fn decide_reference(
    reference: &Value,
    location: &str,
    resolves: impl FnOnce(&str) -> bool,
) -> Result<(), String> {
    let qualified_name = text(reference, "qualifiedName", location)?;
    let external = field(reference, "external", location)?
        .as_bool()
        .ok_or_else(|| format!("{location}: `external` is not a boolean"))?;
    let present = resolves(qualified_name);
    if external {
        if !external_reference_accepted(present) {
            return Err(format!(
                "{location}: external reference `{qualified_name}` targets an entry of the project"
            ));
        }
    } else if !present {
        return Err(format!(
            "{location}: internal reference `{qualified_name}` resolves to nothing in its namespace"
        ));
    }
    Ok(())
}

fn check_references(
    manifest: &Value,
    files: &[(String, Value)],
    namespaces: &Namespaces,
) -> Result<(), String> {
    for (index, extension) in items(manifest, "extensions", MANIFEST)?.iter().enumerate() {
        decide_reference(
            field(extension, "installSchema", MANIFEST)?,
            &format!("{MANIFEST}/extensions/{index}/installSchema"),
            |name| namespaces.schemas.contains(name),
        )?;
    }
    for (path, file) in files {
        for (index, sequence) in items(file, "sequences", path)?.iter().enumerate() {
            let owned_by = field(sequence, "ownedBy", path)?;
            if !owned_by.is_null() {
                decide_reference(
                    owned_by,
                    &format!("{path}/sequences/{index}/ownedBy"),
                    |name| namespaces.columns.contains(name),
                )?;
            }
        }
        for (table_index, table) in items(file, "tables", path)?.iter().enumerate() {
            let table_location = format!("{path}/tables/{table_index}");
            let partition_of = field(table, "partitionOf", path)?;
            if !partition_of.is_null() {
                decide_reference(
                    partition_of,
                    &format!("{table_location}/partitionOf"),
                    |name| namespaces.tables.contains_key(name),
                )?;
            }
            for (index, constraint) in items(table, "constraints", path)?.iter().enumerate() {
                if text(constraint, "kind", path)? != "foreignKey" {
                    continue;
                }
                let location = format!("{table_location}/constraints/{index}");
                let referenced_table = field(constraint, "referencedTable", &location)?;
                decide_reference(
                    referenced_table,
                    &format!("{location}/referencedTable"),
                    |name| namespaces.tables.contains_key(name),
                )?;
                if field(referenced_table, "external", &location)?.as_bool() == Some(false) {
                    let target = text(referenced_table, "qualifiedName", &location)?;
                    let columns = &namespaces.tables[target];
                    for (column_index, column) in items(constraint, "referencedColumns", &location)?
                        .iter()
                        .enumerate()
                    {
                        let column = column.as_str().ok_or_else(|| {
                            format!("{location}: referenced column is not a string")
                        })?;
                        if !columns.contains(column) {
                            return Err(format!(
                                "{location}/referencedColumns/{column_index}: `{column}` is not a column of `{target}`"
                            ));
                        }
                    }
                }
            }
            for (index, trigger) in items(table, "triggers", path)?.iter().enumerate() {
                let location = format!("{table_location}/triggers/{index}");
                decide_reference(
                    field(trigger, "function", &location)?,
                    &format!("{location}/function"),
                    |name| namespaces.functions.contains(name),
                )?;
                let constraint_table = field(trigger, "constraintTable", &location)?;
                if !constraint_table.is_null() {
                    decide_reference(
                        constraint_table,
                        &format!("{location}/constraintTable"),
                        |name| namespaces.relations.contains(name),
                    )?;
                }
            }
        }
        for family in ["views", "materializedViews"] {
            for (index, view) in items(file, family, path)?.iter().enumerate() {
                let location = format!("{path}/{family}/{index}");
                for (dependency_index, dependency) in
                    items(view, "dependencies", &location)?.iter().enumerate()
                {
                    decide_reference(
                        dependency,
                        &format!("{location}/dependencies/{dependency_index}"),
                        |name| namespaces.relations.contains(name),
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Walks one written file set: ids unique across every file, every internal
/// reference resolved in its field's namespace, every external reference
/// accepted by [`external_reference_accepted`].
pub(super) fn walk_file_set(file_set: &ProjectFileSet) -> Result<(), String> {
    let manifest = serde_json::from_str::<Value>(file_set.manifest())
        .map_err(|e| format!("{MANIFEST}: {e}"))?;
    let files = file_set
        .schemas()
        .iter()
        .map(|file| {
            serde_json::from_str::<Value>(file.contents())
                .map(|json| (file.path().to_string(), json))
                .map_err(|e| format!("{}: {e}", file.path()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    check_identities(&manifest, &files)?;
    let namespaces = build_namespaces(&manifest, &files)?;
    check_references(&manifest, &files, &namespaces)
}
