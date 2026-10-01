//! Table and column introspection (task 11,
//! `specs/reverse-engineering/tasks.md:20`): reads every ordinary,
//! partitioned, and partition table (`docs/reference/model-files.md`'s
//! Table shape, including partitioning and identity columns) across a
//! selection of schemas, in three set-based queries (ADR-008): the table
//! row itself, its columns, and the implicit backing sequence of any
//! identity column -- joined client-side by `table_oid` (and, for
//! identity sequences, `attnum` too), mirroring [`super::domain_types`]'s
//! own multi-query-then-group-in-Rust split for the same reason (a
//! `Vec`-valued nested field is simplest to build from a second flat
//! query grouped by the row-mapping step, not a single row with an
//! aggregated sub-array).
//!
//! ## Constraints, indexes, triggers, and RLS policies: an intentionally
//! incomplete `Table`, not a design gap
//!
//! `Table::new` (`crates/core/src/model/table.rs`) requires
//! `constraints`, `indexes`, `triggers`, and `rls_policies` arguments --
//! all four are explicitly **out of this task's scope**
//! (`specs/reverse-engineering/tasks.md` tasks 12 and 14 own them). This
//! module passes an empty `Vec` for each, the same documented-seam
//! pattern `reverse_engineering::orchestrator::fresh_schema_id` already
//! established for a value a later task supersedes outright ("a
//! documented seam for task 8," that function's own doc) -- there is no
//! setter to "add to" an already-built immutable `Table` later, matching
//! this codebase's established immutable-value-type style
//! (`model::reference_rewrite`'s `rewrite_table_references`, which the
//! import orchestrator drives, rebuilds a whole `Table` from scratch via
//! its public accessors whenever any one field needs to change, rather
//! than mutating in place). Task 12/14's own introspection
//! is expected to rebuild each `Table` the same way, once it has
//! constraint/index/trigger/policy rows of its own to fold in --
//! `Table::row_security` is *not* one of the four deferred fields: both
//! `relrowsecurity`/`relforcerowsecurity` live directly on `pg_class`
//! alongside every other column this task's own `TABLES_QUERY` already
//! reads, cost nothing extra to read correctly now, and are covered here
//! rather than left as a placeholder `RowSecurity::new(false, false)`
//! that would misreport a table's real RLS posture until task 14 lands
//! (`rlsPolicies`, the actual per-policy array, genuinely is task 14's
//! own `pg_policy` query and stays empty here).
//!
//! ## `TABLES_QUERY`, grounded against `psql`'s own `\d`
//!
//! `psql`'s `\d <table>` (`ECHO_HIDDEN`-captured, confirmed live against
//! a disposable PG 17 container carrying `fixtures/acme.sql`) reads a
//! table's own row via `pg_class` joined on `oid`, including
//! `c.relrowsecurity, c.relforcerowsecurity` verbatim -- reused here.
//! Partitioning reuses three more of `\d`'s own primitives, each
//! confirmed live: `pg_catalog.pg_get_partkeydef(c.oid)` for a
//! partitioned parent's key clause (`NULL`, not an empty string,
//! confirmed live on an unpartitioned table), `pg_partitioned_table.partstrat`
//! for the strategy character (`'r'`/`'l'`/`'h'`), and
//! `pg_catalog.pg_get_expr(c.relpartbound, c.oid)` plus a `pg_inherits`
//! join to the parent for a partition's own membership -- confirmed
//! live, the default partition's own bound reads back as the literal
//! text `"DEFAULT"`.
//!
//! ## Decomposing `pg_get_partkeydef`'s own key clause into an array
//!
//! Model-files.md's `partitionKey` is "array of string ... columns/
//! expressions, in order" -- a decomposition `pg_get_partkeydef` itself
//! never produces (`pg_dump` never needs it either: it re-emits the
//! clause whole into its own `CREATE TABLE ... PARTITION BY` DDL). This
//! module decomposes it itself: strip the `"RANGE ("`/`"LIST ("`/`"HASH
//! ("` wrapper (known from `partstrat`) via
//! [`super::paren_text::unwrap_after_prefix`], then split what remains
//! on every top-level comma via
//! [`super::paren_text::split_top_level_commas`] -- both live-verified
//! against a multi-column, mixed plain-column/function-call/operator-
//! expression partition key (`paren_text`'s own module doc has the full
//! evidence and both cases as regression tests).
//!
//! ## `COLUMNS_QUERY`'s `not_null` correction: `attnotnull OR typnotnull`
//!
//! `pg_attribute.attnotnull` alone is **not** sufficient to report
//! whether a column is `NOT NULL`: confirmed live against a disposable PG
//! 17 container, a column declared on a `NOT NULL` domain (`CREATE DOMAIN
//! nn_int AS integer NOT NULL; CREATE TABLE t (a nn_int);`) reads back
//! `pg_attribute.attnotnull = false` for that column -- PostgreSQL
//! enforces a domain's own `NOT NULL` at the type level, never by setting
//! the column's own catalog flag. [`COLUMNS_QUERY`] corrects for this by
//! joining the column's own type row (`t`, bound to `a.atttypid`) and
//! reading `(a.attnotnull OR t.typnotnull)`: `t.typnotnull` is `true` for
//! a `NOT NULL` domain, and always `false` for an ordinary, non-domain
//! base type, so the `OR` is a no-op for every plain column and exact for
//! a column typed directly on a `NOT NULL` domain.
//!
//! This correction leaves one narrow, documented gap: `t` is joined on
//! the column's own *immediate* type only, one hop, never the whole
//! domain chain. A column typed on `domain_b`, itself built on top of
//! `NOT NULL domain_a` (`CREATE DOMAIN domain_a AS integer NOT NULL;
//! CREATE DOMAIN domain_b AS domain_a;`, with no `NOT NULL` re-declared
//! on `domain_b` itself), reads `t.typnotnull = false` for `domain_b`'s
//! own row -- confirmed live: `pg_attribute.attnotnull` is `false`,
//! `domain_b`'s own `pg_type.typnotnull` is `false`, and yet PostgreSQL
//! still refuses a `NULL` insert into that column at runtime, enforcing
//! `domain_a`'s constraint transitively. `COLUMNS_QUERY` does not walk
//! the domain chain to discover this, so `not_null` reads `false` for
//! such a column even though the database enforces `NOT NULL` on it.
//! Pinned as a known-imperfect regression by
//! `tables_and_types_integration.rs`'s own nested-domain test rather than
//! chased down here -- walking an arbitrary-depth domain chain is out of
//! this task's scope.
//!
//! ## Extension-managed tables
//!
//! Both [`TABLES_QUERY`] and [`COLUMNS_QUERY`] carry the same
//! `pg_depend`/`deptype = 'e'` exclusion [`super::enum_types`]'s own doc
//! explains -- applied defensively here too, though no table in
//! `fixtures/acme.sql` is extension-owned (model-files.md's
//! "Extension-managed objects" rule names "any catalog object," not
//! enum/domain/composite types alone). `COLUMNS_QUERY` repeats
//! `TABLES_QUERY`'s own `c.oid`-anchored filter on its own `c.oid` (the
//! same table row both queries join through), rather than relying solely
//! on [`to_tables`]'s own client-side oid-matching to drop an
//! extension-owned table's columns after the fact: the two queries run
//! independently, and without its own copy of the filter, `COLUMNS_QUERY`
//! would still fetch (and immediately discard) an extension-owned
//! table's column rows on every import.

use std::collections::HashMap;

use pg_schema_core::model::{
    Column, ColumnGenerationRule, DataType, EntityId, IdentityGeneration, IdentitySequence,
    ObjectName, PartitionMembership, PartitionStrategy, Partitioning, Reference, RowSecurity,
    Table,
};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::paren_text::{split_top_level_commas, unwrap_after_prefix};
use super::query_retry;

/// See this module's own doc for the full derivation.
const TABLES_QUERY: &str = "\
    SELECT n.nspname, c.oid, c.relname, \
           (c.relpersistence = 'u') AS unlogged, \
           c.relrowsecurity, c.relforcerowsecurity, \
           pg_catalog.obj_description(c.oid, 'pg_class') AS comment, \
           pt.partstrat::text AS partition_strategy, \
           pg_catalog.pg_get_partkeydef(c.oid) AS partition_key_def, \
           parent_ns.nspname AS parent_schema, parent_c.relname AS parent_name, \
           pg_catalog.pg_get_expr(c.relpartbound, c.oid) AS partition_bound \
    FROM pg_catalog.pg_class c \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    LEFT JOIN pg_catalog.pg_partitioned_table pt ON pt.partrelid = c.oid \
    LEFT JOIN pg_catalog.pg_inherits i ON i.inhrelid = c.oid AND c.relispartition \
    LEFT JOIN pg_catalog.pg_class parent_c ON parent_c.oid = i.inhparent \
    LEFT JOIN pg_catalog.pg_namespace parent_ns ON parent_ns.oid = parent_c.relnamespace \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = c.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname";

/// See this module's own doc ("`COLUMNS_QUERY`'s `not_null` correction")
/// for the full derivation of the `attnotnull OR (domain's own
/// typnotnull)` correction, and the extension-ownership exclusion this
/// query repeats from [`TABLES_QUERY`].
const COLUMNS_QUERY: &str = "\
    SELECT c.oid AS table_oid, a.attnum::int4 AS attnum, a.attname, \
           pg_catalog.format_type(a.atttypid, a.atttypmod) AS data_type, \
           (SELECT co.collname FROM pg_catalog.pg_collation co, pg_catalog.pg_type ty \
            WHERE co.oid = a.attcollation AND ty.oid = a.atttypid \
              AND a.attcollation <> ty.typcollation) AS collation, \
           (a.attnotnull OR t.typnotnull) AS not_null, \
           a.attidentity::text AS attidentity, \
           a.attgenerated::text AS attgenerated, \
           (SELECT pg_catalog.pg_get_expr(d.adbin, d.adrelid, true) \
            FROM pg_catalog.pg_attrdef d \
            WHERE d.adrelid = a.attrelid AND d.adnum = a.attnum AND a.atthasdef) AS default_or_gen_expr, \
           pg_catalog.col_description(a.attrelid, a.attnum) AS comment \
    FROM pg_catalog.pg_class c \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid \
    JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND a.attnum > 0 \
      AND NOT a.attisdropped \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = c.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname, a.attnum";

/// Every identity column's own implicit backing sequence, across the
/// whole selection -- grounded against the internal dependency
/// (`pg_depend.deptype = 'i'`) PostgreSQL itself records between an
/// identity column and its sequence, confirmed live against
/// `fixtures/acme.sql`'s own four identity columns
/// (`hr.departments.department_id`, `hr.employees.employee_id`,
/// `sales.orders.order_id`, `sales.promotions.promotion_id`) and,
/// separately, against a throwaway identity column declared with every
/// non-default option (`START WITH 100 INCREMENT BY 5 MINVALUE 10
/// MAXVALUE 999 CACHE 7 CYCLE`) plus `ALTER SEQUENCE ... SET UNLOGGED` --
/// both round-tripped through this exact query shape correctly.
const IDENTITY_SEQUENCES_QUERY: &str = "\
    SELECT d.refobjid AS table_oid, d.refobjsubid::int4 AS attnum, \
           pg_catalog.format_type(seq.seqtypid, NULL) AS data_type, \
           (s.relpersistence = 'u') AS unlogged, \
           seq.seqstart, seq.seqincrement, seq.seqmin, seq.seqmax, seq.seqcache, seq.seqcycle \
    FROM pg_catalog.pg_depend d \
    JOIN pg_catalog.pg_class s ON s.oid = d.objid AND s.relkind = 'S' \
    JOIN pg_catalog.pg_sequence seq ON seq.seqrelid = s.oid \
    JOIN pg_catalog.pg_class rc ON rc.oid = d.refobjid \
    JOIN pg_catalog.pg_namespace rn ON rn.oid = rc.relnamespace \
    WHERE d.deptype = 'i' AND rn.nspname = ANY($1)";

struct TableRow {
    schema_name: String,
    oid: u32,
    table_name: String,
    unlogged: bool,
    row_security_enabled: bool,
    row_security_forced: bool,
    comment: Option<String>,
    partition_strategy: Option<String>,
    partition_key_def: Option<String>,
    parent_schema: Option<String>,
    parent_name: Option<String>,
    partition_bound: Option<String>,
}

struct ColumnRow {
    table_oid: u32,
    attnum: i32,
    attname: String,
    data_type: String,
    collation: Option<String>,
    not_null: bool,
    attidentity: String,
    attgenerated: String,
    default_or_gen_expr: Option<String>,
    comment: Option<String>,
}

struct IdentitySequenceRow {
    data_type: String,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
}

/// Runs [`TABLES_QUERY`], [`COLUMNS_QUERY`], and
/// [`IDENTITY_SEQUENCES_QUERY`] against `client`, scoped to `schemas`,
/// and assembles the result via [`to_tables`]. Connection failures on any
/// of the three are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`], mirroring
/// `schemas::discover`'s own contract.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<Vec<(ObjectName, Table)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let table_rows =
        match query_retry::query_with_retry(client, TABLES_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| TableRow {
                    schema_name: row.get(0),
                    oid: row.get(1),
                    table_name: row.get(2),
                    unlogged: row.get(3),
                    row_security_enabled: row.get(4),
                    row_security_forced: row.get(5),
                    comment: row.get(6),
                    partition_strategy: row.get(7),
                    partition_key_def: row.get(8),
                    parent_schema: row.get(9),
                    parent_name: row.get(10),
                    partition_bound: row.get(11),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "table discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let column_rows =
        match query_retry::query_with_retry(client, COLUMNS_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| ColumnRow {
                    table_oid: row.get(0),
                    attnum: row.get(1),
                    attname: row.get(2),
                    data_type: row.get(3),
                    collation: row.get(4),
                    not_null: row.get(5),
                    attidentity: row.get(6),
                    attgenerated: row.get(7),
                    default_or_gen_expr: row.get(8),
                    comment: row.get(9),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "column discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let identity_sequence_rows: HashMap<(u32, i32), IdentitySequenceRow> =
        match query_retry::query_with_retry(client, IDENTITY_SEQUENCES_QUERY, &[&schema_names])
            .await
        {
            Ok(rows) => rows
                .into_iter()
                .map(|row| {
                    let table_oid: u32 = row.get(0);
                    let attnum: i32 = row.get(1);
                    (
                        (table_oid, attnum),
                        IdentitySequenceRow {
                            data_type: row.get(2),
                            unlogged: row.get(3),
                            start_value: row.get(4),
                            increment_by: row.get(5),
                            min_value: row.get(6),
                            max_value: row.get(7),
                            cache_size: row.get(8),
                            cycle: row.get(9),
                        },
                    )
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "identity sequence discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let tables = to_tables(table_rows, column_rows, identity_sequence_rows);
    tracing::info!(table_count = tables.len(), "table discovery succeeded");
    Ok(tables)
}

/// Groups `column_rows` by `table_oid`, preserving each table's own
/// `attnum` order (already guaranteed by [`COLUMNS_QUERY`]'s own `ORDER
/// BY`).
fn group_columns_by_table(column_rows: Vec<ColumnRow>) -> HashMap<u32, Vec<ColumnRow>> {
    let mut grouped: HashMap<u32, Vec<ColumnRow>> = HashMap::new();
    for row in column_rows {
        grouped.entry(row.table_oid).or_default().push(row);
    }
    grouped
}

/// Maps one [`ColumnRow`] to a [`Column`], resolving its generation rule
/// from `attidentity`/`attgenerated`/`default_or_gen_expr` -- confirmed
/// live these three are mutually exclusive at the catalog level, matching
/// [`ColumnGenerationRule`]'s own "illegal states unrepresentable" design
/// exactly: an identity column's `atthasdef` is always `false` (no
/// `pg_attrdef` row at all -- identity state lives purely in
/// `attidentity`), while a generated column's expression *is* stored via
/// the same `pg_attrdef` mechanism an ordinary `DEFAULT` uses, only
/// distinguished by `attgenerated = 's'` (this module's own doc has the
/// live evidence from `hr.employees`, whose `full_name` and `role`
/// columns exercise the generated and default cases side by side).
/// `identity_sequences` is keyed by `(table_oid, attnum)`; a column whose
/// `attidentity` is set but has no matching entry -- never observed live,
/// module doc above -- falls back to [`ColumnGenerationRule::None`] with
/// a warning rather than fabricating sequence values, the same
/// defensive-fallback discipline `domain_types::to_check_constraint`
/// documents for its own never-observed-live case.
fn to_column(
    row: ColumnRow,
    identity_sequences: &HashMap<(u32, i32), IdentitySequenceRow>,
) -> Option<Column> {
    let id = EntityId::new(format!("col_{}_{}", row.table_oid, row.attnum))
        .expect("a non-blank prefix plus formatted u32/i32 values is never blank");
    let name = match ObjectName::new(row.attname.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                attname = %row.attname,
                table_oid = row.table_oid,
                "table discovery skipped a column whose name is blank once trimmed"
            );
            return None;
        }
    };
    let data_type = match DataType::new(row.data_type.clone()) {
        Ok(data_type) => data_type,
        Err(_) => {
            tracing::warn!(
                data_type = %row.data_type,
                table_oid = row.table_oid,
                attname = %row.attname,
                "table discovery skipped a column whose data type is blank once trimmed"
            );
            return None;
        }
    };

    let generation_rule = if row.attidentity == "a" || row.attidentity == "d" {
        let mode = if row.attidentity == "a" {
            IdentityGeneration::Always
        } else {
            IdentityGeneration::ByDefault
        };
        match identity_sequences.get(&(row.table_oid, row.attnum)) {
            Some(sequence_row) => match DataType::new(sequence_row.data_type.clone()) {
                Ok(sequence_data_type) => ColumnGenerationRule::Identity(
                    mode,
                    IdentitySequence::new(
                        sequence_data_type,
                        sequence_row.unlogged,
                        sequence_row.start_value,
                        sequence_row.increment_by,
                        sequence_row.min_value,
                        sequence_row.max_value,
                        sequence_row.cache_size,
                        sequence_row.cycle,
                    ),
                ),
                Err(_) => {
                    tracing::warn!(
                        table_oid = row.table_oid,
                        attnum = row.attnum,
                        "table discovery found an identity column whose backing sequence's own \
                         data type is blank once trimmed; reporting no generation rule"
                    );
                    ColumnGenerationRule::None
                }
            },
            None => {
                tracing::warn!(
                    table_oid = row.table_oid,
                    attnum = row.attnum,
                    "table discovery found an identity column with no matching backing \
                     sequence row; reporting no generation rule"
                );
                ColumnGenerationRule::None
            }
        }
    } else if row.attgenerated == "s" {
        match row.default_or_gen_expr {
            Some(expr) => ColumnGenerationRule::GeneratedExpression(expr),
            None => {
                tracing::warn!(
                    table_oid = row.table_oid,
                    attnum = row.attnum,
                    "table discovery found a generated column with no expression text; \
                     reporting no generation rule"
                );
                ColumnGenerationRule::None
            }
        }
    } else {
        match row.default_or_gen_expr {
            Some(expr) => ColumnGenerationRule::DefaultExpression(expr),
            None => ColumnGenerationRule::None,
        }
    };

    Some(Column::new(
        id,
        name,
        data_type,
        row.collation,
        row.not_null,
        generation_rule,
        row.comment,
    ))
}

/// Resolves `row`'s partitioning facets -- both independent, both
/// possibly present at once for a sub-partitioned partition
/// (`table.rs`'s own module doc: "two independent optional facets, not
/// one enum").
fn to_partitioning(row: &TableRow) -> Option<Partitioning> {
    let strategy_code = row.partition_strategy.as_deref()?;
    let strategy = match strategy_code {
        "r" => PartitionStrategy::Range,
        "l" => PartitionStrategy::List,
        "h" => PartitionStrategy::Hash,
        other => {
            tracing::warn!(
                partstrat = %other,
                table_oid = row.oid,
                "table discovery found an unrecognized partition strategy code; treating this \
                 table as unpartitioned"
            );
            return None;
        }
    };
    let prefix = match strategy_code {
        "r" => "RANGE (",
        "l" => "LIST (",
        _ => "HASH (",
    };
    let key_def = row.partition_key_def.as_deref().unwrap_or_default();
    let key = match unwrap_after_prefix(key_def, prefix) {
        Some(inner) => split_top_level_commas(&inner),
        None => {
            tracing::warn!(
                partition_key_def = %key_def,
                table_oid = row.oid,
                "table discovery could not parse this table's own partition key clause; \
                 reporting an empty key"
            );
            Vec::new()
        }
    };
    Some(Partitioning::new(strategy, key))
}

/// Resolves `row`'s membership in a parent table, if it is itself a
/// partition -- `isDefaultPartition` is derived from the bound text
/// being the literal `"DEFAULT"` (confirmed live: `pg_get_expr` on the
/// partition created with `PARTITION OF ... DEFAULT` reads back exactly
/// that literal, this module's own doc).
fn to_partition_membership(row: &TableRow) -> Option<PartitionMembership> {
    let parent_schema = row.parent_schema.as_deref()?;
    let parent_name = row.parent_name.as_deref()?;
    let bound = row.partition_bound.clone().unwrap_or_default();
    let qualified_name = format!("{parent_schema}.{parent_name}");
    match Reference::new(qualified_name, false) {
        Ok(parent) => {
            let is_default = bound == "DEFAULT";
            Some(PartitionMembership::new(parent, bound, is_default))
        }
        Err(_) => {
            tracing::warn!(
                table_oid = row.oid,
                "table discovery found a partition whose parent's qualified name is blank once \
                 trimmed; reporting no partition membership"
            );
            None
        }
    }
}

/// Maps [`TableRow`]s (query order) plus their grouped [`ColumnRow`]s and
/// `identity_sequences` to `(schema, Table)` pairs, minting each
/// [`EntityId`] as `tbl_<oid>` -- the exact convention
/// `reverse_engineering::merge`'s own module doc names as the expected
/// shape once a real introspector can supply a raw OID ("`tbl_<oid>`
/// -shaped instead of today's name-derived `tbl_<name>`"). `constraints`,
/// `indexes`, `triggers`, and `rls_policies` are always empty -- module
/// docs above, tasks 12/14's own scope. A row whose `schema_name`/
/// `table_name` fails validation is skipped with a warning, not a
/// whole-operation failure -- `schemas::to_schema_names`'s own precedent
/// applies verbatim.
fn to_tables(
    table_rows: Vec<TableRow>,
    column_rows: Vec<ColumnRow>,
    identity_sequences: HashMap<(u32, i32), IdentitySequenceRow>,
) -> Vec<(ObjectName, Table)> {
    let mut columns_by_table = group_columns_by_table(column_rows);

    table_rows
        .into_iter()
        .filter_map(|row| {
            let schema = match ObjectName::new(row.schema_name.clone()) {
                Ok(schema) => schema,
                Err(_) => {
                    tracing::warn!(
                        nspname = %row.schema_name,
                        oid = row.oid,
                        "table discovery skipped a row whose schema name is blank once trimmed"
                    );
                    return None;
                }
            };
            let name = match ObjectName::new(row.table_name.clone()) {
                Ok(name) => name,
                Err(_) => {
                    tracing::warn!(
                        relname = %row.table_name,
                        oid = row.oid,
                        "table discovery skipped a row whose table name is blank once trimmed"
                    );
                    return None;
                }
            };

            let id = EntityId::new(format!("tbl_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            let columns: Vec<Column> = columns_by_table
                .remove(&row.oid)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|column_row| to_column(column_row, &identity_sequences))
                .collect();
            let row_security = RowSecurity::new(row.row_security_enabled, row.row_security_forced);
            let partitioning = to_partitioning(&row);
            let partition_membership = to_partition_membership(&row);

            Some((
                schema,
                Table::new(
                    id,
                    name,
                    row.comment,
                    row.unlogged,
                    columns,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    row_security,
                    Vec::new(),
                    partitioning,
                    partition_membership,
                ),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_row(schema: &str, oid: u32, name: &str) -> TableRow {
        TableRow {
            schema_name: schema.to_string(),
            oid,
            table_name: name.to_string(),
            unlogged: false,
            row_security_enabled: false,
            row_security_forced: false,
            comment: None,
            partition_strategy: None,
            partition_key_def: None,
            parent_schema: None,
            parent_name: None,
            partition_bound: None,
        }
    }

    fn column_row(table_oid: u32, attnum: i32, name: &str, data_type: &str) -> ColumnRow {
        ColumnRow {
            table_oid,
            attnum,
            attname: name.to_string(),
            data_type: data_type.to_string(),
            collation: None,
            not_null: false,
            attidentity: String::new(),
            attgenerated: String::new(),
            default_or_gen_expr: None,
            comment: None,
        }
    }

    fn no_identity_sequences() -> HashMap<(u32, i32), IdentitySequenceRow> {
        HashMap::new()
    }

    #[test]
    fn maps_an_ordinary_table_and_preserves_column_order() {
        let mapped = to_tables(
            vec![table_row("sales", 100, "customers")],
            vec![
                column_row(100, 1, "customer_id", "uuid"),
                column_row(100, 2, "name", "text"),
            ],
            no_identity_sequences(),
        );

        assert_eq!(mapped.len(), 1);
        let (schema, table) = &mapped[0];
        assert_eq!(schema.as_str(), "sales");
        assert_eq!(table.id().as_str(), "tbl_100");
        assert_eq!(table.name().as_str(), "customers");
        let names: Vec<&str> = table.columns().iter().map(|c| c.name().as_str()).collect();
        assert_eq!(names, ["customer_id", "name"]);
        assert!(table.constraints().is_empty());
        assert!(table.indexes().is_empty());
        assert!(table.triggers().is_empty());
        assert!(table.rls_policies().is_empty());
    }

    #[test]
    fn reflects_row_security_flags() {
        let mut row = table_row("sales", 1, "customers");
        row.row_security_enabled = true;
        row.row_security_forced = true;
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        assert!(mapped[0].1.row_security().enabled());
        assert!(mapped[0].1.row_security().forced());
    }

    #[test]
    fn reflects_unlogged() {
        let mut row = table_row("sales", 1, "x");
        row.unlogged = true;
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        assert!(mapped[0].1.unlogged());
    }

    #[test]
    fn maps_a_partitioned_parent_with_a_single_column_key() {
        let mut row = table_row("sales", 1, "orders");
        row.partition_strategy = Some("r".to_string());
        row.partition_key_def = Some("RANGE (order_date)".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        let table = &mapped[0].1;
        assert_eq!(table.partition_strategy(), Some(PartitionStrategy::Range));
        assert_eq!(table.partition_key(), Some(&["order_date".to_string()][..]));
        assert!(table.partition_membership().is_none());
    }

    #[test]
    fn maps_standard_conforming_deparser_partition_keys_exactly() {
        // Captured from disposable postgres:14 and postgres:17 containers
        // under the default `standard_conforming_strings = on`:
        // `SELECT pg_get_partkeydef(oid) FROM pg_class WHERE relkind = 'p'`.
        for (code, definition, key) in [
            (
                "r",
                r"RANGE (replace(a, '\'::text, '/'::text), ((b || '--'::text)))",
                vec![r"replace(a, '\'::text, '/'::text)", "((b || '--'::text))"],
            ),
            (
                "r",
                r"RANGE (((a || '\'::text)), b, ((b || '-- x'::text)))",
                vec![r"((a || '\'::text))", "b", "((b || '-- x'::text))"],
            ),
            (
                "h",
                r"HASH (((a <> '\'::text)), ((b <> '--'::text)))",
                vec![r"((a <> '\'::text))", "((b <> '--'::text))"],
            ),
            (
                "r",
                r"RANGE (((a || '\'::text)), ((b || '--'::text)), a)",
                vec![r"((a || '\'::text))", "((b || '--'::text))", "a"],
            ),
        ] {
            let mut row = table_row("rv", 1, "p");
            row.partition_strategy = Some(code.to_string());
            row.partition_key_def = Some(definition.to_string());
            let partitioning = to_partitioning(&row).expect("a partitioned parent");
            assert_eq!(partitioning.key(), key, "definition: {definition}");
        }
    }

    #[test]
    fn maps_a_partitioned_parent_with_a_multi_part_expression_key() {
        // Confirmed live: RANGE (a, EXTRACT(year FROM c), b) -- tables.rs's
        // own module doc has the derivation.
        let mut row = table_row("probe", 1, "multi_range");
        row.partition_strategy = Some("r".to_string());
        row.partition_key_def = Some("RANGE (a, EXTRACT(year FROM c), b)".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        assert_eq!(
            mapped[0].1.partition_key(),
            Some(
                &[
                    "a".to_string(),
                    "EXTRACT(year FROM c)".to_string(),
                    "b".to_string()
                ][..]
            )
        );
    }

    #[test]
    fn maps_a_hash_partitioned_parent() {
        let mut row = table_row("probe", 1, "hash_expr");
        row.partition_strategy = Some("h".to_string());
        row.partition_key_def = Some("HASH (x, md5(y))".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        assert_eq!(
            mapped[0].1.partition_strategy(),
            Some(PartitionStrategy::Hash)
        );
        assert_eq!(
            mapped[0].1.partition_key(),
            Some(&["x".to_string(), "md5(y)".to_string()][..])
        );
    }

    #[test]
    fn maps_an_ordinary_partition_with_its_bound_and_parent() {
        let mut row = table_row("sales", 2, "orders_2024");
        row.parent_schema = Some("sales".to_string());
        row.parent_name = Some("orders".to_string());
        row.partition_bound = Some("FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        let table = &mapped[0].1;
        assert_eq!(
            table.partition_of().map(Reference::qualified_name),
            Some("sales.orders")
        );
        assert_eq!(
            table.partition_bound(),
            Some("FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')")
        );
        assert!(!table.is_default_partition());
        assert!(table.partitioning().is_none());
    }

    #[test]
    fn maps_the_default_partition() {
        let mut row = table_row("sales", 3, "orders_default");
        row.parent_schema = Some("sales".to_string());
        row.parent_name = Some("orders".to_string());
        row.partition_bound = Some("DEFAULT".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        assert!(mapped[0].1.is_default_partition());
    }

    #[test]
    fn maps_a_sub_partitioned_partition_with_both_facets_set() {
        let mut row = table_row("sales", 4, "orders_2024");
        row.partition_strategy = Some("l".to_string());
        row.partition_key_def = Some("LIST (region)".to_string());
        row.parent_schema = Some("sales".to_string());
        row.parent_name = Some("orders".to_string());
        row.partition_bound = Some("FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        let table = &mapped[0].1;
        assert!(table.partitioning().is_some());
        assert!(table.partition_membership().is_some());
    }

    #[test]
    fn maps_a_column_with_a_default_expression() {
        let mut col = column_row(1, 1, "active", "boolean");
        col.default_or_gen_expr = Some("true".to_string());
        col.not_null = true;
        let mapped = to_tables(
            vec![table_row("sales", 1, "x")],
            vec![col],
            no_identity_sequences(),
        );
        let column = &mapped[0].1.columns()[0];
        assert_eq!(column.default_expression(), Some("true"));
        assert!(column.not_null());
    }

    #[test]
    fn maps_a_generated_column() {
        let mut col = column_row(1, 1, "full_name", "text");
        col.attgenerated = "s".to_string();
        col.default_or_gen_expr = Some("(first_name || ' '::text) || last_name".to_string());
        let mapped = to_tables(
            vec![table_row("hr", 1, "employees")],
            vec![col],
            no_identity_sequences(),
        );
        let column = &mapped[0].1.columns()[0];
        assert_eq!(
            column.generated_expression(),
            Some("(first_name || ' '::text) || last_name")
        );
        assert_eq!(column.default_expression(), None);
    }

    #[test]
    fn maps_an_identity_column_with_its_backing_sequence() {
        let mut col = column_row(1, 1, "employee_id", "integer");
        col.attidentity = "a".to_string();
        col.not_null = true;
        let mut sequences = HashMap::new();
        sequences.insert(
            (1, 1),
            IdentitySequenceRow {
                data_type: "integer".to_string(),
                unlogged: false,
                start_value: 1,
                increment_by: 1,
                min_value: 1,
                max_value: 2_147_483_647,
                cache_size: 1,
                cycle: false,
            },
        );
        let mapped = to_tables(vec![table_row("hr", 1, "employees")], vec![col], sequences);
        let column = &mapped[0].1.columns()[0];
        assert_eq!(
            column.identity_generation(),
            Some(IdentityGeneration::Always)
        );
        let sequence = column.identity_sequence().unwrap();
        assert_eq!(sequence.data_type().as_str(), "integer");
        assert_eq!(sequence.max_value(), 2_147_483_647);
    }

    #[test]
    fn maps_a_by_default_identity_column() {
        let mut col = column_row(1, 1, "id", "integer");
        col.attidentity = "d".to_string();
        let mut sequences = HashMap::new();
        sequences.insert(
            (1, 1),
            IdentitySequenceRow {
                data_type: "integer".to_string(),
                unlogged: false,
                start_value: 1,
                increment_by: 1,
                min_value: 1,
                max_value: 2_147_483_647,
                cache_size: 1,
                cycle: false,
            },
        );
        let mapped = to_tables(vec![table_row("hr", 1, "x")], vec![col], sequences);
        assert_eq!(
            mapped[0].1.columns()[0].identity_generation(),
            Some(IdentityGeneration::ByDefault)
        );
    }

    #[test]
    fn an_identity_sequences_own_data_type_and_unlogged_flag_can_diverge_from_defaults() {
        // Confirmed live: ALTER SEQUENCE ... AS bigint / SET UNLOGGED are
        // both accepted independently -- this module's own doc.
        let mut col = column_row(1, 1, "id", "integer");
        col.attidentity = "a".to_string();
        let mut sequences = HashMap::new();
        sequences.insert(
            (1, 1),
            IdentitySequenceRow {
                data_type: "bigint".to_string(),
                unlogged: true,
                start_value: 100,
                increment_by: 5,
                min_value: 10,
                max_value: 999,
                cache_size: 7,
                cycle: true,
            },
        );
        let mapped = to_tables(vec![table_row("hr", 1, "x")], vec![col], sequences);
        let sequence = mapped[0].1.columns()[0].identity_sequence().unwrap();
        assert_eq!(sequence.data_type().as_str(), "bigint");
        assert!(sequence.unlogged());
        assert_eq!(sequence.start_value(), 100);
        assert_eq!(sequence.increment_by(), 5);
        assert_eq!(sequence.min_value(), 10);
        assert_eq!(sequence.max_value(), 999);
        assert_eq!(sequence.cache_size(), 7);
        assert!(sequence.cycle());
    }

    #[test]
    fn an_identity_column_with_no_matching_sequence_falls_back_to_no_generation_rule() {
        let mut col = column_row(1, 1, "id", "integer");
        col.attidentity = "a".to_string();
        let mapped = to_tables(
            vec![table_row("hr", 1, "x")],
            vec![col],
            no_identity_sequences(),
        );
        assert_eq!(mapped[0].1.columns()[0].identity_generation(), None);
    }

    #[test]
    fn a_plain_column_with_no_default_has_no_generation_rule() {
        let col = column_row(1, 1, "notes", "text");
        let mapped = to_tables(
            vec![table_row("sales", 1, "x")],
            vec![col],
            no_identity_sequences(),
        );
        assert_eq!(
            *mapped[0].1.columns()[0].generation_rule(),
            ColumnGenerationRule::None
        );
    }

    #[test]
    fn preserves_a_column_collation_override() {
        let mut col = column_row(1, 1, "name", "text");
        col.collation = Some("en_US.utf8".to_string());
        let mapped = to_tables(
            vec![table_row("sales", 1, "x")],
            vec![col],
            no_identity_sequences(),
        );
        assert_eq!(mapped[0].1.columns()[0].collation(), Some("en_US.utf8"));
    }

    #[test]
    fn preserves_a_column_comment() {
        let mut col = column_row(1, 1, "full_name", "text");
        col.comment = Some("Stored generated column".to_string());
        let mapped = to_tables(
            vec![table_row("hr", 1, "x")],
            vec![col],
            no_identity_sequences(),
        );
        assert_eq!(
            mapped[0].1.columns()[0].comment(),
            Some("Stored generated column")
        );
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_tables(
            vec![
                table_row("   ", 1, "bogus"),
                table_row("sales", 2, "customers"),
            ],
            vec![],
            no_identity_sequences(),
        );
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].1.name().as_str(), "customers");
    }

    #[test]
    fn skips_a_column_whose_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let columns = vec![
            column_row(1, 1, "   ", "text"),
            column_row(1, 2, "name", "text"),
        ];
        let mapped = to_tables(
            vec![table_row("sales", 1, "x")],
            columns,
            no_identity_sequences(),
        );
        let names: Vec<&str> = mapped[0]
            .1
            .columns()
            .iter()
            .map(|c| c.name().as_str())
            .collect();
        assert_eq!(names, ["name"]);
    }

    #[test]
    fn a_table_with_no_matching_column_rows_has_no_columns() {
        let mapped = to_tables(
            vec![table_row("sales", 1, "x")],
            vec![],
            no_identity_sequences(),
        );
        assert!(mapped[0].1.columns().is_empty());
    }

    #[test]
    fn distinct_tables_mint_distinct_ids_and_distinct_column_ids() {
        let mapped = to_tables(
            vec![table_row("sales", 10, "a"), table_row("sales", 20, "b")],
            vec![column_row(10, 1, "x", "int"), column_row(20, 1, "x", "int")],
            no_identity_sequences(),
        );
        assert_ne!(mapped[0].1.id().as_str(), mapped[1].1.id().as_str());
        assert_ne!(
            mapped[0].1.columns()[0].id().as_str(),
            mapped[1].1.columns()[0].id().as_str()
        );
    }

    #[test]
    fn preserves_a_table_comment() {
        let mut row = table_row("sales", 1, "x");
        row.comment = Some("a table comment".to_string());
        let mapped = to_tables(vec![row], vec![], no_identity_sequences());
        assert_eq!(mapped[0].1.comment(), Some("a table comment"));
    }
}
