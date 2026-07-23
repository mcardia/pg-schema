//! Enum type introspection (task 11,
//! `specs/reverse-engineering/tasks.md:20`): reads every standalone enum
//! type (`docs/reference/model-files.md`'s Enum type shape) across a
//! selection of schemas, in one set-based query (ADR-008).
//!
//! ## The query, grounded against `psql`'s own `\dT+`
//!
//! `psql`'s `\dT+ <pattern>` (`ECHO_HIDDEN`-captured, confirmed live
//! against a disposable PG 17 container carrying `fixtures/acme.sql`)
//! reads enum labels with:
//!
//! ```text
//! pg_catalog.array_to_string(
//!     ARRAY(
//!         SELECT e.enumlabel
//!         FROM pg_catalog.pg_enum e
//!         WHERE e.enumtypid = t.oid
//!         ORDER BY e.enumsortorder
//!     ),
//!     E'\n'
//! )
//! ```
//!
//! [`ENUM_TYPES_QUERY`] reuses the same correlated `pg_enum` subquery
//! (`enumtypid = t.oid`, `ORDER BY enumsortorder` -- model-files.md:
//! "order is meaningful"), swapping `array_to_string` for a plain
//! `array_agg` so `tokio-postgres` decodes it straight into a
//! `Vec<String>` rather than a newline-joined display string; wrapped in
//! `COALESCE(..., '{}')` so a theoretically empty enum (`CREATE TYPE ...
//! AS ENUM ()`, before any `ALTER TYPE ... ADD VALUE` -- `EnumType`'s own
//! module doc already allows this structurally) reads back as an empty
//! `Vec`, not a `NULL` `array_agg` would otherwise produce over zero
//! rows.
//!
//! ## Selection, extension exclusion, and comment
//!
//! `t.typtype = 'e'` selects enum types; `n.nspname = ANY($1)` scopes to
//! the selection (ADR-008: "few set-based queries" across the whole
//! selection at once, not one query per schema). The `NOT EXISTS`
//! `pg_depend` clause excludes any enum type an extension owns
//! (model-files.md's "Extension-managed objects" deliberate exclusion) --
//! confirmed live that this exact `deptype = 'e'` edge exists for
//! `citext`'s own type (a base type, not an enum, so it would never
//! actually match `typtype = 'e'` in `fixtures/acme.sql`, but the filter
//! is applied defensively regardless, since nothing rules out an
//! extension installing an enum type in general). The comment is read via
//! `pg_catalog.obj_description(t.oid, 'pg_type')` -- confirmed live
//! against a throwaway `COMMENT ON TYPE`.

use pg_schema_core::model::{EntityId, EnumType, ObjectName};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation.
const ENUM_TYPES_QUERY: &str = "\
    SELECT n.nspname, t.oid, t.typname, \
           COALESCE( \
             (SELECT array_agg(e.enumlabel ORDER BY e.enumsortorder) \
              FROM pg_catalog.pg_enum e WHERE e.enumtypid = t.oid), \
             '{}' \
           ) AS values, \
           pg_catalog.obj_description(t.oid, 'pg_type') AS comment \
    FROM pg_catalog.pg_type t \
    JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
    WHERE t.typtype = 'e' \
      AND n.nspname = ANY($1) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_type'::regclass \
          AND d.objid = t.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, t.typname";

/// One [`ENUM_TYPES_QUERY`] row, decoded to owned values before any
/// domain-model construction -- the same separation
/// `schemas::to_schema_names` established: the async query step stays a
/// thin, untestable-without-a-server shell, and every construction
/// decision lives in a plain, hermetically unit-testable function below.
struct EnumTypeRow {
    schema_name: String,
    oid: u32,
    type_name: String,
    values: Vec<String>,
    comment: Option<String>,
}

/// Runs [`ENUM_TYPES_QUERY`] against `client`, scoped to `schemas`, and
/// maps every row to an `(owning schema, EnumType)` pair via
/// [`to_enum_types`]. Connection failures are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`], mirroring
/// `schemas::discover`'s own contract; this task does not implement the
/// single-retry-on-transient-error behavior (task 15's own scope, per
/// that module's precedent).
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<Vec<(ObjectName, EnumType)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();
    match query_retry::query_with_retry(client, ENUM_TYPES_QUERY, &[&schema_names]).await {
        Ok(rows) => {
            let rows: Vec<EnumTypeRow> = rows
                .into_iter()
                .map(|row| EnumTypeRow {
                    schema_name: row.get(0),
                    oid: row.get(1),
                    type_name: row.get(2),
                    values: row.get(3),
                    comment: row.get(4),
                })
                .collect();
            let enum_types = to_enum_types(rows);
            tracing::info!(
                enum_type_count = enum_types.len(),
                "enum type discovery succeeded"
            );
            Ok(enum_types)
        }
        Err(source) => {
            tracing::warn!(%source, "enum type discovery query failed");
            Err(IntrospectionFailure::ConnectionLost)
        }
    }
}

/// Maps [`EnumTypeRow`]s (already in the query's own `ORDER BY nspname,
/// typname` order) to `(schema, EnumType)` pairs, minting each
/// [`EntityId`] as `enm_<oid>` -- the live `pg_type.oid`-anchored shape
/// `reverse_engineering::merge`'s own module doc names as the expected
/// convention once a real introspector can supply one ("`tbl_<oid>`
/// -shaped instead of today's name-derived `tbl_<name>`"), applied here
/// to the `enm_` mnemonic prefix every existing `EnumType` unit test in
/// `crates/core` already uses. A row whose `schema_name`/`type_name`
/// fails [`ObjectName::new`] is skipped with a warning rather than
/// failing the whole operation -- `schemas::to_schema_names`'s own
/// precedent and reasoning apply verbatim (a blank-once-trimmed name is
/// standard, valid PostgreSQL, and excluding one pathological row must
/// not make every other, well-formed type unimportable).
fn to_enum_types(rows: Vec<EnumTypeRow>) -> Vec<(ObjectName, EnumType)> {
    rows.into_iter()
        .filter_map(|row| {
            let schema = match ObjectName::new(row.schema_name.clone()) {
                Ok(schema) => schema,
                Err(_) => {
                    tracing::warn!(
                        nspname = %row.schema_name,
                        oid = row.oid,
                        "enum type discovery skipped a row whose schema name is blank once \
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
                        "enum type discovery skipped a row whose type name is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let id = EntityId::new(format!("enm_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            Some((schema, EnumType::new(id, name, row.values, row.comment)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        schema: &str,
        oid: u32,
        name: &str,
        values: &[&str],
        comment: Option<&str>,
    ) -> EnumTypeRow {
        EnumTypeRow {
            schema_name: schema.to_string(),
            oid,
            type_name: name.to_string(),
            values: values.iter().map(|v| v.to_string()).collect(),
            comment: comment.map(str::to_string),
        }
    }

    #[test]
    fn maps_a_well_formed_row_preserving_value_order() {
        let mapped = to_enum_types(vec![row(
            "hr",
            20760,
            "employee_role",
            &["staff", "manager", "director", "executive"],
            None,
        )]);

        assert_eq!(mapped.len(), 1);
        let (schema, enum_type) = &mapped[0];
        assert_eq!(schema.as_str(), "hr");
        assert_eq!(enum_type.id().as_str(), "enm_20760");
        assert_eq!(enum_type.name().as_str(), "employee_role");
        assert_eq!(
            enum_type.values(),
            ["staff", "manager", "director", "executive"]
        );
        assert_eq!(enum_type.comment(), None);
    }

    #[test]
    fn preserves_a_comment_when_present() {
        let mapped = to_enum_types(vec![row(
            "sales",
            1,
            "order_status",
            &["draft"],
            Some("note"),
        )]);
        assert_eq!(mapped[0].1.comment(), Some("note"));
    }

    #[test]
    fn mints_a_distinct_id_per_oid() {
        let mapped = to_enum_types(vec![
            row("hr", 10, "a", &["x"], None),
            row("hr", 20, "b", &["x"], None),
        ]);
        assert_ne!(mapped[0].1.id().as_str(), mapped[1].1.id().as_str());
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_enum_types(vec![
            row("   ", 1, "bogus", &["x"], None),
            row("hr", 2, "employee_role", &["staff"], None),
        ]);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].1.name().as_str(), "employee_role");
    }

    #[test]
    fn skips_a_row_whose_type_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_enum_types(vec![
            row("hr", 1, "   ", &["x"], None),
            row("hr", 2, "employee_role", &["staff"], None),
        ]);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].1.name().as_str(), "employee_role");
    }

    #[test]
    fn allows_an_empty_values_array() {
        let mapped = to_enum_types(vec![row("hr", 1, "empty_enum", &[], None)]);
        assert!(mapped[0].1.values().is_empty());
    }
}
