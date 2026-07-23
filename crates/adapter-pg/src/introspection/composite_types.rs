//! Composite type introspection (task 11,
//! `specs/reverse-engineering/tasks.md:20`): reads every standalone
//! composite type (`docs/reference/model-files.md`'s Composite type
//! shape) across a selection of schemas, in two set-based queries
//! (ADR-008) -- the type row itself, and its attributes, joined
//! client-side by `typrelid`/`t.oid`, mirroring [`super::domain_types`]'s
//! own two-query split for the same reason (a `Vec`-valued nested field).
//!
//! ## Every relation has an implicit composite type -- the join this
//! module's own first draft got wrong
//!
//! `pg_type.typtype = 'c'` alone is **not** enough to identify a
//! user-declared `CREATE TYPE ... AS (...)`: PostgreSQL registers a
//! `typtype = 'c'` row in `pg_type` for the implicit row type of *every*
//! relation with columns -- a table, a view, a materialized view, even a
//! standalone composite type's own backing "relation" -- confirmed live
//! against `fixtures/acme.sql`: an attributes query joining only on
//! `t.typtype = 'c'` and `a.attrelid = t.typrelid` (no further filter)
//! returned 56 rows spanning `sales.customers`, `sales.orders`, both
//! views, and every other relation in the selection, not merely the
//! fixture's one genuine composite type (`sales.address`, 5 attributes).
//! The fix, applied to both queries below: join `t.typrelid` to
//! `pg_catalog.pg_class` and additionally require `relkind = 'c'` --
//! `'c'` (`RELKIND_COMPOSITE_TYPE`) is the one `pg_class.relkind` value
//! that means "this relation exists only to back a standalone composite
//! type," distinct from `'r'`/`'p'` (table), `'v'`/`'m'` (view/materialized
//! view), or any other kind. [`COMPOSITE_TYPES_QUERY`] already carried
//! this join correctly (its own `WHERE` needed it to exclude non-composite
//! relations from the type list itself); [`COMPOSITE_ATTRIBUTES_QUERY`]
//! did not, until this live check caught it -- documented here so the gap
//! reads as a caught-and-fixed defect, not a silent correction.
//!
//! [`COMPOSITE_ATTRIBUTES_QUERY`] also repeats
//! [`COMPOSITE_TYPES_QUERY`]'s own `pg_depend`/`deptype = 'e'`
//! extension-ownership exclusion, joined on the same `t.oid` -- without
//! its own copy, an extension-owned composite type's own attribute rows
//! would still be fetched (and immediately discarded client-side by
//! [`to_composite_types`]'s own oid-matching) on every import.
//!
//! ## Attribute fields, grounded against `psql`'s own `\d` on a composite
//! type
//!
//! `psql`'s `\d <composite type>` (`ECHO_HIDDEN`-captured, confirmed live
//! on `sales.address`) reuses the exact same `pg_attribute` column query
//! `\d` uses for an ordinary table's columns -- `format_type`, the same
//! collation-override subquery, `col_description(attrelid, attnum)` for
//! the attribute's own comment. `notNull`/default/identity/generated do
//! not apply to a composite attribute at all (PostgreSQL has no syntax
//! for any of them inside `CREATE TYPE ... AS (...)`, and model-files.md's
//! `CompositeAttribute` shape carries none of those fields), so
//! [`COMPOSITE_ATTRIBUTES_QUERY`] reads only `name`/`dataType`/
//! `collation`/`comment` -- the narrower column set `CompositeAttribute`
//! actually has, not the full column query [`super::tables`] runs for
//! table columns.

use pg_schema_core::model::{CompositeAttribute, CompositeType, DataType, EntityId, ObjectName};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation, including the
/// `relkind = 'c'` join every relation's own implicit row type otherwise
/// makes necessary.
const COMPOSITE_TYPES_QUERY: &str = "\
    SELECT n.nspname, t.oid, t.typname, \
           pg_catalog.obj_description(t.oid, 'pg_type') AS comment \
    FROM pg_catalog.pg_type t \
    JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
    JOIN pg_catalog.pg_class rc ON rc.oid = t.typrelid AND rc.relkind = 'c' \
    WHERE t.typtype = 'c' \
      AND n.nspname = ANY($1) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_type'::regclass \
          AND d.objid = t.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, t.typname";

/// See this module's own doc -- the `relkind = 'c'` join this query needs
/// exactly as much as [`COMPOSITE_TYPES_QUERY`] does, the live check that
/// caught its absence in this task's own first draft, and the same
/// extension-ownership exclusion [`COMPOSITE_TYPES_QUERY`] applies to its
/// own row.
const COMPOSITE_ATTRIBUTES_QUERY: &str = "\
    SELECT t.oid AS composite_oid, a.attnum, a.attname, \
           pg_catalog.format_type(a.atttypid, a.atttypmod) AS data_type, \
           (SELECT co.collname FROM pg_catalog.pg_collation co, pg_catalog.pg_type ty \
            WHERE co.oid = a.attcollation AND ty.oid = a.atttypid \
              AND a.attcollation <> ty.typcollation) AS collation, \
           pg_catalog.col_description(a.attrelid, a.attnum) AS comment \
    FROM pg_catalog.pg_type t \
    JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
    JOIN pg_catalog.pg_class rc ON rc.oid = t.typrelid AND rc.relkind = 'c' \
    JOIN pg_catalog.pg_attribute a ON a.attrelid = t.typrelid \
    WHERE t.typtype = 'c' \
      AND n.nspname = ANY($1) \
      AND a.attnum > 0 \
      AND NOT a.attisdropped \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_type'::regclass \
          AND d.objid = t.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, t.typname, a.attnum";

struct CompositeTypeRow {
    schema_name: String,
    oid: u32,
    type_name: String,
    comment: Option<String>,
}

struct CompositeAttributeRow {
    composite_oid: u32,
    attribute_name: String,
    data_type: String,
    collation: Option<String>,
    comment: Option<String>,
}

/// Runs both [`COMPOSITE_TYPES_QUERY`] and [`COMPOSITE_ATTRIBUTES_QUERY`]
/// against `client`, scoped to `schemas`, and assembles the result via
/// [`to_composite_types`]. Connection failures on either query are
/// reported uniformly as [`IntrospectionFailure::ConnectionLost`],
/// mirroring `schemas::discover`'s own contract.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<Vec<(ObjectName, CompositeType)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let type_rows = match query_retry::query_with_retry(
        client,
        COMPOSITE_TYPES_QUERY,
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => rows
            .into_iter()
            .map(|row| CompositeTypeRow {
                schema_name: row.get(0),
                oid: row.get(1),
                type_name: row.get(2),
                comment: row.get(3),
            })
            .collect(),
        Err(source) => {
            tracing::warn!(%source, "composite type discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let attribute_rows =
        match query_retry::query_with_retry(client, COMPOSITE_ATTRIBUTES_QUERY, &[&schema_names])
            .await
        {
            Ok(rows) => rows
                .into_iter()
                .map(|row| CompositeAttributeRow {
                    composite_oid: row.get(0),
                    attribute_name: row.get(2),
                    data_type: row.get(3),
                    collation: row.get(4),
                    comment: row.get(5),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "composite attribute discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let composite_types = to_composite_types(type_rows, attribute_rows);
    tracing::info!(
        composite_type_count = composite_types.len(),
        "composite type discovery succeeded"
    );
    Ok(composite_types)
}

/// Maps [`CompositeTypeRow`]s (query order) plus their
/// [`CompositeAttributeRow`]s (grouped by `composite_oid`, already in
/// `attnum` order from the query's own `ORDER BY`) to `(schema,
/// CompositeType)` pairs, minting each [`EntityId`] as `cmp_<oid>` (the
/// same `pg_type.oid`-anchored convention [`super::enum_types`]'s own doc
/// explains). A row whose `schema_name`/`type_name` fails validation is
/// skipped with a warning, not a whole-operation failure --
/// `schemas::to_schema_names`'s own precedent applies verbatim. An
/// attribute whose own `attribute_name`/`data_type` fails validation is
/// likewise skipped (its own warning), rather than losing the whole
/// composite type over one malformed attribute.
fn to_composite_types(
    type_rows: Vec<CompositeTypeRow>,
    attribute_rows: Vec<CompositeAttributeRow>,
) -> Vec<(ObjectName, CompositeType)> {
    type_rows
        .into_iter()
        .filter_map(|row| {
            let schema = match ObjectName::new(row.schema_name.clone()) {
                Ok(schema) => schema,
                Err(_) => {
                    tracing::warn!(
                        nspname = %row.schema_name,
                        oid = row.oid,
                        "composite type discovery skipped a row whose schema name is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let name = match ObjectName::new(row.type_name.clone()) {
                Ok(name) => name,
                Err(_) => {
                    tracing::warn!(
                        typname = %row.type_name,
                        oid = row.oid,
                        "composite type discovery skipped a row whose type name is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let id = EntityId::new(format!("cmp_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            let attributes: Vec<CompositeAttribute> = attribute_rows
                .iter()
                .filter(|attribute| attribute.composite_oid == row.oid)
                .filter_map(|attribute| to_attribute(attribute, row.oid))
                .collect();
            Some((
                schema,
                CompositeType::new(id, name, attributes, row.comment),
            ))
        })
        .collect()
}

fn to_attribute(row: &CompositeAttributeRow, composite_oid: u32) -> Option<CompositeAttribute> {
    let name = match ObjectName::new(row.attribute_name.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                attname = %row.attribute_name,
                composite_oid,
                "composite type discovery skipped an attribute whose name is blank once trimmed"
            );
            return None;
        }
    };
    let data_type = match DataType::new(row.data_type.clone()) {
        Ok(data_type) => data_type,
        Err(_) => {
            tracing::warn!(
                data_type = %row.data_type,
                composite_oid,
                "composite type discovery skipped an attribute whose data type is blank once \
                 trimmed"
            );
            return None;
        }
    };
    Some(CompositeAttribute::new(
        name,
        data_type,
        row.collation.clone(),
        row.comment.clone(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_row(schema: &str, oid: u32, name: &str) -> CompositeTypeRow {
        CompositeTypeRow {
            schema_name: schema.to_string(),
            oid,
            type_name: name.to_string(),
            comment: None,
        }
    }

    fn attr_row(composite_oid: u32, name: &str, data_type: &str) -> CompositeAttributeRow {
        CompositeAttributeRow {
            composite_oid,
            attribute_name: name.to_string(),
            data_type: data_type.to_string(),
            collation: None,
            comment: None,
        }
    }

    #[test]
    fn maps_a_composite_type_and_preserves_attribute_order() {
        let mapped = to_composite_types(
            vec![type_row("sales", 20771, "address")],
            vec![
                attr_row(20771, "street", "text"),
                attr_row(20771, "city", "text"),
            ],
        );
        assert_eq!(mapped.len(), 1);
        let (schema, composite) = &mapped[0];
        assert_eq!(schema.as_str(), "sales");
        assert_eq!(composite.id().as_str(), "cmp_20771");
        assert_eq!(composite.name().as_str(), "address");
        let names: Vec<&str> = composite
            .attributes()
            .iter()
            .map(|a| a.name().as_str())
            .collect();
        assert_eq!(names, ["street", "city"]);
    }

    #[test]
    fn only_attaches_attributes_belonging_to_the_matching_composite_oid() {
        let mapped = to_composite_types(
            vec![type_row("sales", 1, "a"), type_row("sales", 2, "b")],
            vec![attr_row(1, "x", "int"), attr_row(2, "y", "int")],
        );
        assert_eq!(mapped[0].1.attributes()[0].name().as_str(), "x");
        assert_eq!(mapped[1].1.attributes()[0].name().as_str(), "y");
    }

    #[test]
    fn preserves_a_collation_and_comment_override_on_an_attribute() {
        let mut attribute = attr_row(1, "label", "text");
        attribute.collation = Some("en_US.utf8".to_string());
        attribute.comment = Some("Display label".to_string());
        let mapped = to_composite_types(vec![type_row("sales", 1, "x")], vec![attribute]);
        let attr = &mapped[0].1.attributes()[0];
        assert_eq!(attr.collation(), Some("en_US.utf8"));
        assert_eq!(attr.comment(), Some("Display label"));
    }

    #[test]
    fn allows_a_composite_type_with_no_attributes() {
        let mapped = to_composite_types(vec![type_row("sales", 1, "x")], vec![]);
        assert!(mapped[0].1.attributes().is_empty());
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_composite_types(
            vec![type_row("   ", 1, "bogus"), type_row("sales", 2, "address")],
            vec![],
        );
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].1.name().as_str(), "address");
    }

    #[test]
    fn skips_an_attribute_whose_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_composite_types(
            vec![type_row("sales", 1, "x")],
            vec![attr_row(1, "   ", "text"), attr_row(1, "city", "text")],
        );
        assert_eq!(mapped[0].1.attributes().len(), 1);
        assert_eq!(mapped[0].1.attributes()[0].name().as_str(), "city");
    }
}
