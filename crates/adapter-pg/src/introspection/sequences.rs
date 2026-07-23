//! Standalone sequence introspection (task 14,
//! `specs/reverse-engineering/tasks.md:23`): reads every standalone
//! sequence (`docs/reference/model-files.md`'s Sequence shape) across a
//! selection of schemas, in one set-based query (ADR-008) --
//! `pg_schema_core::reverse_engineering::ExtractionPhase::Sequences`'s
//! own top-level array (task 6, already committed), not nested under any
//! `Table` the way triggers/RLS policies/constraints/indexes are.
//!
//! ## "Standalone" excludes an identity column's own backing sequence,
//! confirmed live
//!
//! `super::tables`'s own `IDENTITY_SEQUENCES_QUERY` already extracts a
//! `GENERATED ... AS IDENTITY` column's implicit backing sequence,
//! folding it into that column's own [`pg_schema_core::model::IdentitySequence`]
//! sub-object -- that same sequence must never also surface as a
//! standalone [`pg_schema_core::model::Sequence`] here, or the model
//! double-counts one physical `pg_class` row as two entities (`crate::model`'s
//! own "One object, one place" convention). This task's own brief named a
//! second case that needs telling apart from that one -- a `SERIAL`/
//! `BIGSERIAL` column's own sequence -- and this task confirmed live
//! (`docker exec`, a throwaway probe schema with one identity column, one
//! `SERIAL` column, and one plain `CREATE SEQUENCE`) exactly the
//! distinction the brief predicted, via `pg_depend`:
//!
//! | Case | `pg_depend.deptype` | Surfaces here? |
//! |---|---|---|
//! | `GENERATED ... AS IDENTITY` | `'i'` (internal) | No -- `super::tables`'s own job |
//! | `SERIAL`/`BIGSERIAL` | `'a'` (auto) | Yes, with `ownedBy` set |
//! | Plain `CREATE SEQUENCE`, no `OWNED BY` | no `pg_depend` row at all | Yes, with `ownedBy` absent |
//!
//! [`SEQUENCES_QUERY`]'s own `NOT EXISTS` clause excludes exactly the
//! `'i'`-deptype case; its `LEFT JOIN ... deptype = 'a'` resolves the
//! `'a'`-deptype case's own owning column, leaving `NULL` (no `ownedBy`)
//! for the third case naturally, with no separate branch needed. Live
//! evidence for the table above: `t_ident_id_seq` (backing a `GENERATED
//! ALWAYS AS IDENTITY` column) reads `deptype = 'i'`; `t_serial_id_seq`
//! (backing a `SERIAL` column) reads `deptype = 'a'`, `refobjid` naming
//! the owning table and `refobjsubid` the owning column's own `attnum`;
//! `standalone_seq`/`owned_by_none_seq` (a `CREATE SEQUENCE` with
//! explicit options, and one with none) carry no `pg_depend` row of
//! either kind at all. Separately, against `fixtures/acme.sql` itself
//! (which carries no `SERIAL` column anywhere): all seven of its own
//! identity-backed sequences (`audit.change_log.log_id`,
//! `hr.departments.department_id`, `hr.employees.employee_id`,
//! `inventory.products.product_id`, `inventory.warehouses.warehouse_id`,
//! `sales.orders.order_id`, `sales.promotions.promotion_id`) read
//! `deptype = 'i'` and are correctly excluded; `sales.invoice_number_seq`
//! carries no dependency row at all and is the fixture's one standalone
//! sequence -- exactly the row `crate::model::sequence`'s own unit test
//! is built from.
//!
//! ## Extension-managed sequences
//!
//! [`SEQUENCES_QUERY`] carries the same `pg_depend`/`deptype = 'e'`
//! exclusion every other module in this crate applies, checked directly
//! against the sequence's own oid -- `super::enum_types`/
//! `super::composite_types`/`super::domain_types`'s own "one direct
//! object" shape, applied defensively here too (no sequence in
//! `fixtures/acme.sql` is extension-owned, same caveat those modules'
//! own docs already state for their own entity kind).

use pg_schema_core::model::{DataType, EntityId, ObjectName, Reference, Sequence};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation.
const SEQUENCES_QUERY: &str = "\
    SELECT n.nspname, c.oid, c.relname, \
           pg_catalog.format_type(seq.seqtypid, NULL) AS data_type, \
           (c.relpersistence = 'u') AS unlogged, \
           seq.seqstart, seq.seqincrement, seq.seqmin, seq.seqmax, seq.seqcache, seq.seqcycle, \
           pg_catalog.obj_description(c.oid, 'pg_class') AS comment, \
           own_ns.nspname AS owner_schema, own_tab.relname AS owner_table, \
           own_col.attname AS owner_column \
    FROM pg_catalog.pg_class c \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    JOIN pg_catalog.pg_sequence seq ON seq.seqrelid = c.oid \
    LEFT JOIN pg_catalog.pg_depend d \
      ON d.objid = c.oid AND d.classid = 'pg_catalog.pg_class'::regclass AND d.deptype = 'a' \
    LEFT JOIN pg_catalog.pg_class own_tab ON own_tab.oid = d.refobjid \
    LEFT JOIN pg_catalog.pg_namespace own_ns ON own_ns.oid = own_tab.relnamespace \
    LEFT JOIN pg_catalog.pg_attribute own_col \
      ON own_col.attrelid = d.refobjid AND own_col.attnum = d.refobjsubid \
    WHERE n.nspname = ANY($1) \
      AND c.relkind = 'S' \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend di \
        WHERE di.classid = 'pg_catalog.pg_class'::regclass \
          AND di.objid = c.oid AND di.deptype = 'i' \
      ) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend de \
        WHERE de.classid = 'pg_catalog.pg_class'::regclass \
          AND de.objid = c.oid AND de.objsubid = 0 AND de.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname";

struct SequenceRow {
    schema_name: String,
    oid: u32,
    name: String,
    data_type: String,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
    comment: Option<String>,
    owner_schema: Option<String>,
    owner_table: Option<String>,
    owner_column: Option<String>,
}

/// Runs [`SEQUENCES_QUERY`] against `client`, scoped to `schemas`, and
/// maps every row to an `(owning schema, Sequence)` pair via
/// [`to_sequences`]. Connection failures are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`], mirroring every other
/// `discover` in this crate.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<Vec<(ObjectName, Sequence)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();
    match query_retry::query_with_retry(client, SEQUENCES_QUERY, &[&schema_names]).await {
        Ok(rows) => {
            let rows: Vec<SequenceRow> = rows
                .into_iter()
                .map(|row| SequenceRow {
                    schema_name: row.get(0),
                    oid: row.get(1),
                    name: row.get(2),
                    data_type: row.get(3),
                    unlogged: row.get(4),
                    start_value: row.get(5),
                    increment_by: row.get(6),
                    min_value: row.get(7),
                    max_value: row.get(8),
                    cache_size: row.get(9),
                    cycle: row.get(10),
                    comment: row.get(11),
                    owner_schema: row.get(12),
                    owner_table: row.get(13),
                    owner_column: row.get(14),
                })
                .collect();
            let sequences = to_sequences(rows);
            tracing::info!(
                sequence_count = sequences.len(),
                "sequence discovery succeeded"
            );
            Ok(sequences)
        }
        Err(source) => {
            tracing::warn!(%source, "sequence discovery query failed");
            Err(IntrospectionFailure::ConnectionLost)
        }
    }
}

/// Resolves `row`'s own `OWNED BY` reference (module doc above): `Some`
/// only when every one of `owner_schema`/`owner_table`/`owner_column` is
/// present (the `'a'`-deptype case) and the resulting qualified name is
/// non-blank; `None` for `OWNED BY NONE` (module doc: no `pg_depend` row
/// at all) or, defensively, if the reference somehow fails to build.
fn to_owned_by(row: &SequenceRow) -> Option<Reference> {
    let schema = row.owner_schema.as_deref()?;
    let table = row.owner_table.as_deref()?;
    let column = row.owner_column.as_deref()?;
    match Reference::new(format!("{schema}.{table}.{column}"), false) {
        Ok(reference) => Some(reference),
        Err(_) => {
            tracing::warn!(
                oid = row.oid,
                "sequence discovery found an OWNED BY reference that is blank once trimmed; \
                 reporting no ownership"
            );
            None
        }
    }
}

/// Maps [`SequenceRow`]s (already in the query's own `ORDER BY nspname,
/// relname` order) to `(schema, Sequence)` pairs, minting each
/// [`EntityId`] as `seq_<oid>` -- the same live `pg_class.oid`-anchored
/// convention every other entity kind in this crate uses. A row whose
/// `schema_name`/`name`/`data_type` fails validation is skipped with a
/// warning, not a whole-operation failure -- `schemas::to_schema_names`'s
/// own precedent applies verbatim.
fn to_sequences(rows: Vec<SequenceRow>) -> Vec<(ObjectName, Sequence)> {
    rows.into_iter()
        .filter_map(|row| {
            let schema = match ObjectName::new(row.schema_name.clone()) {
                Ok(schema) => schema,
                Err(_) => {
                    tracing::warn!(
                        nspname = %row.schema_name,
                        oid = row.oid,
                        "sequence discovery skipped a row whose schema name is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let name = match ObjectName::new(row.name.clone()) {
                Ok(name) => name,
                Err(_) => {
                    tracing::warn!(
                        relname = %row.name,
                        oid = row.oid,
                        "sequence discovery skipped a row whose name is blank once trimmed"
                    );
                    return None;
                }
            };
            let data_type = match DataType::new(row.data_type.clone()) {
                Ok(data_type) => data_type,
                Err(_) => {
                    tracing::warn!(
                        data_type = %row.data_type,
                        oid = row.oid,
                        "sequence discovery skipped a row whose data type is blank once trimmed"
                    );
                    return None;
                }
            };
            let owned_by = to_owned_by(&row);
            let id = EntityId::new(format!("seq_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");

            Some((
                schema,
                Sequence::new(
                    id,
                    name,
                    data_type,
                    row.unlogged,
                    row.start_value,
                    row.increment_by,
                    row.min_value,
                    row.max_value,
                    row.cache_size,
                    row.cycle,
                    owned_by,
                    row.comment,
                ),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field beyond the four that identify a row defaults to a
    /// plain `1..2_147_483_647` sequence, unlogged, non-cycling, with no
    /// owner -- tests that need something else override the specific
    /// field via struct-update syntax (`tables.rs`'s own `table_row`/
    /// `column_row` establish the minimal-args-plus-defaults shape this
    /// follows).
    fn row(schema: &str, oid: u32, name: &str, data_type: &str) -> SequenceRow {
        SequenceRow {
            schema_name: schema.to_string(),
            oid,
            name: name.to_string(),
            data_type: data_type.to_string(),
            unlogged: false,
            start_value: 1,
            increment_by: 1,
            min_value: 1,
            max_value: 2_147_483_647,
            cache_size: 1,
            cycle: false,
            comment: None,
            owner_schema: None,
            owner_table: None,
            owner_column: None,
        }
    }

    #[test]
    fn maps_the_standalone_invoice_number_sequence() {
        // fixtures/acme.sql's own sales.invoice_number_seq -- no
        // pg_depend row at all (module doc above).
        let mapped = to_sequences(vec![SequenceRow {
            start_value: 10_000,
            max_value: 9_223_372_036_854_775_807,
            cache_size: 20,
            ..row("sales", 20720, "invoice_number_seq", "bigint")
        }]);

        assert_eq!(mapped.len(), 1);
        let (schema, sequence) = &mapped[0];
        assert_eq!(schema.as_str(), "sales");
        assert_eq!(sequence.id().as_str(), "seq_20720");
        assert_eq!(sequence.name().as_str(), "invoice_number_seq");
        assert_eq!(sequence.data_type().as_str(), "bigint");
        assert!(!sequence.unlogged());
        assert_eq!(sequence.start_value(), 10_000);
        assert_eq!(sequence.cache_size(), 20);
        assert_eq!(sequence.owned_by(), None);
    }

    #[test]
    fn a_serial_backed_sequence_carries_its_owned_by_reference() {
        // deptype = 'a' -- confirmed live (module doc above).
        let mapped = to_sequences(vec![SequenceRow {
            owner_schema: Some("probe14".to_string()),
            owner_table: Some("t_serial".to_string()),
            owner_column: Some("id".to_string()),
            ..row("probe14", 24611, "t_serial_id_seq", "integer")
        }]);
        let (_, sequence) = &mapped[0];
        assert_eq!(
            sequence.owned_by().map(Reference::qualified_name),
            Some("probe14.t_serial.id")
        );
    }

    #[test]
    fn an_unlogged_cycling_sequence_round_trips() {
        let mapped = to_sequences(vec![SequenceRow {
            unlogged: true,
            max_value: 32_767,
            cycle: true,
            ..row("probe14", 1, "x", "smallint")
        }]);
        let (_, sequence) = &mapped[0];
        assert!(sequence.unlogged());
        assert!(sequence.cycle());
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_sequences(vec![
            row("   ", 1, "bogus", "bigint"),
            row("sales", 2, "invoice_number_seq", "bigint"),
        ]);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].1.name().as_str(), "invoice_number_seq");
    }

    #[test]
    fn skips_a_row_whose_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_sequences(vec![
            row("sales", 1, "   ", "bigint"),
            row("sales", 2, "invoice_number_seq", "bigint"),
        ]);
        assert_eq!(mapped.len(), 1);
    }

    #[test]
    fn skips_a_row_whose_data_type_is_blank_once_trimmed() {
        let mapped = to_sequences(vec![row("sales", 1, "x", "   ")]);
        assert!(mapped.is_empty());
    }

    #[test]
    fn mints_a_distinct_id_per_oid() {
        let mapped = to_sequences(vec![
            row("hr", 10, "a", "integer"),
            row("hr", 20, "b", "integer"),
        ]);
        assert_ne!(mapped[0].1.id().as_str(), mapped[1].1.id().as_str());
    }
}
