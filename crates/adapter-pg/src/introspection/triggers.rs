//! Trigger introspection (task 14, `specs/reverse-engineering/tasks.md:23`):
//! reads every user-visible trigger (`docs/reference/model-files.md`'s
//! Trigger shape) across a selection of schemas, in one set-based query
//! (ADR-008), then rebuilds each `(ObjectName, Table)`
//! [`super::tables::discover`] (folded further by
//! [`super::constraints_and_indexes::discover`]) produced, folding the
//! results in ([`fold_triggers`]) -- the identical "rebuild a whole
//! `Table` via its public constructor" pattern
//! [`super::constraints_and_indexes`]'s own module doc names as this
//! crate's established precedent
//! (`pg_schema_core`'s shared entity rebuild, `model::reference_rewrite`'s
//! `rewrite_table_references`, which the import orchestrator drives),
//! applied here to a single field instead of two.
//!
//! ## `tgisinternal`, not `tgconstraint <> 0`, excludes PostgreSQL's own
//! FK-enforcement machinery
//!
//! [`crate::model::Trigger`]'s own module doc already states the rule
//! this query enforces (`WHERE NOT t.tgisinternal`) and the cascade
//! finding that grounds it: task 5's cascade review found that
//! `tgconstraint <> 0` alone -- a plausible-looking proxy for "this is
//! machinery, not a real trigger" -- misclassifies every one of
//! `fixtures/acme.sql`'s 52 internal `RI_ConstraintTrigger_*` rows
//! (foreign-key enforcement PostgreSQL creates for itself) as ordinary
//! data. Confirmed live against `fixtures/acme.sql` itself (this task's
//! own probe, `docker exec`): exactly 55 `pg_trigger` rows exist across
//! the fixture's non-system schemas, 52 of them `tgisinternal = true`
//! (all named `RI_ConstraintTrigger_*`), leaving exactly the 3 real ones
//! `crate::model::trigger`'s own unit tests already cite --
//! `inventory.stock.stock_audit`, `sales.customers.customers_audit`,
//! `sales.customers.customers_touch_updated`. A genuine, explicit `CREATE
//! CONSTRAINT TRIGGER` (this task's own throwaway-schema probe,
//! `probe14.t2.trg_constraint`) reads `tgisinternal = false` with
//! `tgconstraint <> 0`, distinguishing it from the 52 internal rows on
//! exactly the flag this query filters on, not on `tgconstraint` at all
//! -- `[to_triggers]`'s own `is_constraint_trigger` decision
//! (`row.tgconstraint != 0`) is therefore safe to apply only *after* this
//! query's own `WHERE` clause has already excluded every internal row,
//! never before.
//!
//! ## `tgtype`'s bitmask, decoded client-side, confirmed live against the
//! deparser
//!
//! `pg_trigger.tgtype` packs timing, level, and every firing event into
//! one `int2` bitmask (`TRIGGER_TYPE_ROW = 1`, `TRIGGER_TYPE_BEFORE = 2`,
//! `TRIGGER_TYPE_INSERT = 4`, `TRIGGER_TYPE_DELETE = 8`,
//! `TRIGGER_TYPE_UPDATE = 16`, `TRIGGER_TYPE_TRUNCATE = 32`,
//! `TRIGGER_TYPE_INSTEAD = 64`) -- [`decode_timing`]/[`decode_level`]/
//! [`decode_events`] below decode it the same way
//! [`super::constraints_and_indexes::decode_indoption`] decodes
//! `pg_index.indoption`'s own two bits: a small, pure, hermetically
//! unit-tested function reading raw bits, not deparsed text. Confirmed
//! live against `fixtures/acme.sql`'s own three real triggers plus this
//! task's own throwaway-schema probe (`INSTEAD OF`, `FOR EACH STATEMENT`,
//! `TRUNCATE`, a disabled trigger): `sales.customers.customers_audit`
//! (`tgtype = 29 = 1 + 4 + 8 + 16`) decodes to row-level, `AFTER`, `[Insert,
//! Delete, Update]` -- **in ascending-bit order, not the fixture's own
//! declared `INSERT OR UPDATE OR DELETE` order**. This is not a defect:
//! `pg_get_triggerdef(oid, true)` on that exact row (this task's own
//! probe) reparses back as `"AFTER INSERT OR DELETE OR UPDATE"`, proving
//! PostgreSQL itself has already lost the original declaration order by
//! the time it reaches `tgtype` -- a bitmask carries no ordering
//! information beyond which bits are set, so ascending-bit order is not
//! merely this module's own choice but the only order any reader of
//! `pg_trigger`, including PostgreSQL's own deparser, can ever recover.
//! `crate::model::trigger`'s own unit test using `[Insert, Update,
//! Delete]` for this exact row is not a counter-example: it exercises
//! only `Trigger::new`'s own accessor fidelity against a Vec supplied
//! directly, never a real `tgtype` round trip.
//!
//! ## Structural reads for everything else, deparsed text for exactly one
//! field
//!
//! Every other field reads a dedicated structural `pg_trigger` column:
//! `tgenabled::text <> 'D'` for `enabled` (`Trigger::enabled`'s own doc:
//! "`false` only when `tgenabled = 'D'`"), `tgdeferrable`/`tginitdeferred`
//! for the constraint-trigger's own [`crate::model::Deferrability`],
//! `tgconstrrelid` (`NULLIF`-guarded, joined to `pg_class`/`pg_namespace`)
//! for the legacy second constraint table, `tgoldtable`/`tgnewtable`
//! directly, and `tgargs` (a `NUL`-separated `bytea`, decoded by
//! [`decode_arguments`] -- confirmed live: three arguments including two
//! empty strings, `EXECUTE FUNCTION fn('', 'b', '')`, round-trip through
//! `tgnargs = 3` distinct segments once the one trailing terminator
//! `NUL` is dropped) for the trigger's own literal arguments. The one
//! exception is `whenExpression`: `pg_get_expr(tgqual, tgrelid)` alone
//! fails live (`ERROR: expression contains variables of more than one
//! relation`) because a trigger's `WHEN` clause references both the `OLD`
//! and `NEW` pseudo-relations, a context `pg_get_expr` cannot reconstruct
//! from a single relation oid -- confirmed live, this task's own probe.
//! [`TRIGGERS_QUERY`] therefore also reads `pg_get_triggerdef(oid, true)`
//! purely to recover this one field, and [`extract_when_expression`]
//! locates `" WHEN ("` in that full text and reuses
//! [`super::paren_text::unwrap_after_prefix`] from that point on --
//! [`super::domain_types`]'s own `CHECK (...)` technique, applied to a
//! marker that (unlike `CHECK`) never sits at the very start of the
//! deparsed string.
//!
//! `UPDATE OF col1, col2 ...`'s own column list reads structurally too,
//! not from the deparsed text: `tgattr` is an `int2vector` of attnums in
//! *declaration* order (confirmed live: `UPDATE OF val, name` -- `val`
//! declared first despite its higher attnum -- reads back `tgattr = "3
//! 2"`, not sorted), so [`TRIGGERS_QUERY`]'s own correlated `unnest(...)
//! WITH ORDINALITY` subquery resolves each attnum to its column name
//! while preserving that exact order, yielding `NULL` (not an empty
//! array) for a trigger with no `UPDATE OF` clause at all -- decoded
//! directly to model-files.md's `columns: Option<Vec<String>>`, `None`
//! meaning "not column-specific" with no extra client-side branching
//! needed.
//!
//! ## Extension-managed triggers
//!
//! [`TRIGGERS_QUERY`] carries the same `pg_depend`/`deptype = 'e'`
//! exclusion every other module in this crate applies
//! (`super::tables`'s own doc: "applied defensively here too, though no
//! table in `fixtures/acme.sql` is extension-owned") -- checked directly
//! against the trigger's own oid (`classid = 'pg_catalog.pg_trigger'`),
//! the same "one direct object" shape `super::enum_types`/
//! `super::composite_types`/`super::domain_types` each use, rather than
//! also re-checking the owning table (`super::constraints_and_indexes`'s
//! own reason for that second check -- avoiding a wasted per-table fetch
//! -- does not apply here: [`fold_triggers`] already silently drops any
//! trigger whose owning table is not present in the caller's own,
//! already-filtered `tables` list, so a second table-level predicate
//! would only save a fetch, never change correctness).

use std::collections::HashMap;

use pg_schema_core::model::{
    ConstraintTriggerDetails, Deferrability, EntityId, ObjectName, Reference, Table, Trigger,
    TriggerEvent, TriggerLevel, TriggerTiming,
};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::paren_text::unwrap_after_prefix;
use super::query_retry;

/// See this module's own doc for the full derivation of every field.
const TRIGGERS_QUERY: &str = "\
    SELECT n.nspname, c.relname, t.oid, t.tgname, t.tgtype, t.tgenabled::text, \
           t.tgconstraint, crn.nspname AS constraint_schema, crc.relname AS constraint_table, \
           t.tgdeferrable, t.tginitdeferred, t.tgargs, \
           fn.nspname AS func_schema, f.proname AS func_name, \
           t.tgoldtable, t.tgnewtable, \
           (SELECT array_agg(a.attname ORDER BY ord.ordinality) \
            FROM unnest(t.tgattr::int2[]) WITH ORDINALITY AS ord(attnum, ordinality) \
            JOIN pg_catalog.pg_attribute a \
              ON a.attrelid = t.tgrelid AND a.attnum = ord.attnum \
           ) AS update_of_columns, \
           pg_catalog.pg_get_triggerdef(t.oid, true) AS full_definition, \
           pg_catalog.obj_description(t.oid, 'pg_trigger') AS comment \
    FROM pg_catalog.pg_trigger t \
    JOIN pg_catalog.pg_class c ON c.oid = t.tgrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    JOIN pg_catalog.pg_proc f ON f.oid = t.tgfoid \
    JOIN pg_catalog.pg_namespace fn ON fn.oid = f.pronamespace \
    LEFT JOIN pg_catalog.pg_class crc ON crc.oid = NULLIF(t.tgconstrrelid, 0) \
    LEFT JOIN pg_catalog.pg_namespace crn ON crn.oid = crc.relnamespace \
    WHERE n.nspname = ANY($1) \
      AND NOT t.tgisinternal \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_trigger'::regclass \
          AND d.objid = t.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname, t.tgname";

struct TriggerRow {
    schema_name: String,
    table_name: String,
    oid: u32,
    tgname: String,
    tgtype: i16,
    tgenabled: String,
    tgconstraint: u32,
    constraint_schema: Option<String>,
    constraint_table: Option<String>,
    tgdeferrable: bool,
    tginitdeferred: bool,
    tgargs: Vec<u8>,
    func_schema: String,
    func_name: String,
    old_transition_table: Option<String>,
    new_transition_table: Option<String>,
    update_of_columns: Option<Vec<String>>,
    full_definition: String,
    comment: Option<String>,
}

/// `(schema name, table name)`-keyed triggers, [`to_triggers`]'s and
/// [`fold_triggers`]'s shared return/parameter shape -- same rationale as
/// `super::constraints_and_indexes::ConstraintsByTable`.
type TriggersByTable = HashMap<(String, String), Vec<Trigger>>;

/// Runs [`TRIGGERS_QUERY`] against `client`, scoped to `schemas`, and
/// rebuilds `tables` ([`super::tables::discover`]'s own output, already
/// folded with constraints/indexes) with its own `triggers` replaced
/// ([`fold_triggers`]). Connection failures are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`], mirroring every other
/// `discover` in this crate.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
    tables: Vec<(ObjectName, Table)>,
) -> Result<Vec<(ObjectName, Table)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let rows: Vec<TriggerRow> =
        match query_retry::query_with_retry(client, TRIGGERS_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| TriggerRow {
                    schema_name: row.get(0),
                    table_name: row.get(1),
                    oid: row.get(2),
                    tgname: row.get(3),
                    tgtype: row.get(4),
                    tgenabled: row.get(5),
                    tgconstraint: row.get(6),
                    constraint_schema: row.get(7),
                    constraint_table: row.get(8),
                    tgdeferrable: row.get(9),
                    tginitdeferred: row.get(10),
                    tgargs: row.get(11),
                    func_schema: row.get(12),
                    func_name: row.get(13),
                    old_transition_table: row.get(14),
                    new_transition_table: row.get(15),
                    update_of_columns: row.get(16),
                    full_definition: row.get(17),
                    comment: row.get(18),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "trigger discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let triggers_by_table = to_triggers(rows);
    let folded = fold_triggers(tables, &triggers_by_table);
    tracing::info!(table_count = folded.len(), "trigger discovery succeeded");
    Ok(folded)
}

/// Decodes `tgtype`'s timing bits (module doc above): `TRIGGER_TYPE_INSTEAD`
/// (64) wins over `TRIGGER_TYPE_BEFORE` (2) -- PostgreSQL never sets both
/// -- with neither bit set meaning `AFTER`.
fn decode_timing(tgtype: i16) -> TriggerTiming {
    if tgtype & 64 != 0 {
        TriggerTiming::InsteadOf
    } else if tgtype & 2 != 0 {
        TriggerTiming::Before
    } else {
        TriggerTiming::After
    }
}

/// Decodes `tgtype`'s level bit (module doc above): `TRIGGER_TYPE_ROW` (1).
fn decode_level(tgtype: i16) -> TriggerLevel {
    if tgtype & 1 != 0 {
        TriggerLevel::Row
    } else {
        TriggerLevel::Statement
    }
}

/// Decodes `tgtype`'s event bits, in ascending-bit order (module doc
/// above: the only order recoverable from a bitmask, confirmed to match
/// PostgreSQL's own deparser).
fn decode_events(tgtype: i16) -> Vec<TriggerEvent> {
    let mut events = Vec::new();
    if tgtype & 4 != 0 {
        events.push(TriggerEvent::Insert);
    }
    if tgtype & 8 != 0 {
        events.push(TriggerEvent::Delete);
    }
    if tgtype & 16 != 0 {
        events.push(TriggerEvent::Update);
    }
    if tgtype & 32 != 0 {
        events.push(TriggerEvent::Truncate);
    }
    events
}

/// Decodes `tgargs`' `NUL`-separated literal arguments (module doc
/// above): an empty `bytea` (no arguments) is `[]` directly; otherwise
/// every segment up to the one trailing empty segment the final
/// terminator always produces.
fn decode_arguments(tgargs: &[u8]) -> Vec<String> {
    if tgargs.is_empty() {
        return Vec::new();
    }
    let mut parts: Vec<String> = tgargs
        .split(|&byte| byte == 0)
        .map(|segment| String::from_utf8_lossy(segment).into_owned())
        .collect();
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    parts
}

/// Locates `" WHEN ("` in `full_definition` and extracts the balanced
/// clause after it (module doc above) -- `None` when the trigger carries
/// no `WHEN` clause at all, the ordinary case.
fn extract_when_expression(full_definition: &str) -> Option<String> {
    let start = full_definition.find(" WHEN (")?;
    unwrap_after_prefix(&full_definition[start + 1..], "WHEN (")
}

/// Maps one [`TriggerRow`] to a [`Trigger`], or `None` with a warning if
/// its function reference cannot be built (`schemas::to_schema_names`'s
/// own skip-with-warning precedent -- never observed live, `tgfoid`
/// always resolves to a real `pg_proc` row with a non-blank
/// schema-qualified name).
fn to_trigger(row: TriggerRow) -> Option<Trigger> {
    let name = ObjectName::new(row.tgname.clone()).ok().or_else(|| {
        tracing::warn!(
            tgname = %row.tgname,
            oid = row.oid,
            "trigger discovery skipped a row whose name is blank once trimmed"
        );
        None
    })?;

    let function = match Reference::new(format!("{}.{}", row.func_schema, row.func_name), false) {
        Ok(function) => function,
        Err(_) => {
            tracing::warn!(
                oid = row.oid,
                tgname = %row.tgname,
                "trigger discovery skipped a row whose function reference is blank once trimmed"
            );
            return None;
        }
    };

    let id = EntityId::new(format!("trg_{}", row.oid))
        .expect("a non-blank prefix plus a formatted u32 oid is never blank");

    let constraint_trigger = (row.tgconstraint != 0).then(|| {
        let deferrability = if row.tgdeferrable {
            Deferrability::Deferrable {
                initially_deferred: row.tginitdeferred,
            }
        } else {
            Deferrability::NotDeferrable
        };
        let constraint_table = match (row.constraint_schema, row.constraint_table) {
            (Some(schema), Some(table)) => Reference::new(format!("{schema}.{table}"), false).ok(),
            _ => None,
        };
        ConstraintTriggerDetails::new(deferrability, constraint_table)
    });

    let old_transition_table_name = row
        .old_transition_table
        .and_then(|name| ObjectName::new(name).ok());
    let new_transition_table_name = row
        .new_transition_table
        .and_then(|name| ObjectName::new(name).ok());

    Some(Trigger::new(
        id,
        name,
        decode_timing(row.tgtype),
        decode_events(row.tgtype),
        decode_level(row.tgtype),
        function,
        decode_arguments(&row.tgargs),
        row.update_of_columns,
        extract_when_expression(&row.full_definition),
        old_transition_table_name,
        new_transition_table_name,
        row.tgenabled != "D",
        constraint_trigger,
        row.comment,
    ))
}

/// Maps [`TriggerRow`]s (already in the query's own `ORDER BY nspname,
/// relname, tgname` order) to a [`TriggersByTable`], keyed by `(schema
/// name, table name)` -- the same string-pair key
/// [`super::constraints_and_indexes`] already established, since `Table`
/// exposes no public accessor back to its own minting oid (that module's
/// own doc). A row whose `schema_name`/`table_name` fails
/// [`ObjectName::new`] is skipped with a warning -- `schemas::to_schema_names`'s
/// own precedent applies verbatim.
fn to_triggers(rows: Vec<TriggerRow>) -> TriggersByTable {
    let mut grouped: TriggersByTable = HashMap::new();
    for row in rows {
        let schema_name = row.schema_name.clone();
        let table_name = row.table_name.clone();
        if ObjectName::new(schema_name.clone()).is_err() {
            tracing::warn!(
                nspname = %schema_name,
                oid = row.oid,
                "trigger discovery skipped a row whose schema name is blank once trimmed"
            );
            continue;
        }
        if ObjectName::new(table_name.clone()).is_err() {
            tracing::warn!(
                relname = %table_name,
                oid = row.oid,
                "trigger discovery skipped a row whose table name is blank once trimmed"
            );
            continue;
        }
        if let Some(trigger) = to_trigger(row) {
            grouped
                .entry((schema_name, table_name))
                .or_default()
                .push(trigger);
        }
    }
    grouped
}

/// Rebuilds every `(schema, Table)` pair with its own `triggers` replaced
/// from `triggers_by_table` -- every other field, including
/// `rls_policies` (still an empty `Vec`, `super::rls_policies`'s own
/// scope), is cloned unchanged. Mirrors
/// `super::constraints_and_indexes::fold_constraints_and_indexes` exactly
/// (module doc above), for the one field this module owns.
pub fn fold_triggers(
    tables: Vec<(ObjectName, Table)>,
    triggers_by_table: &TriggersByTable,
) -> Vec<(ObjectName, Table)> {
    tables
        .into_iter()
        .map(|(schema, table)| {
            let key = (
                schema.as_str().to_string(),
                table.name().as_str().to_string(),
            );
            let triggers = triggers_by_table.get(&key).cloned().unwrap_or_default();
            let rebuilt = Table::new(
                table.id().clone(),
                table.name().clone(),
                table.comment().map(str::to_string),
                table.unlogged(),
                table.columns().to_vec(),
                table.constraints().to_vec(),
                table.indexes().to_vec(),
                triggers,
                table.row_security(),
                table.rls_policies().to_vec(),
                table.partitioning().cloned(),
                table.partition_membership().cloned(),
            );
            (schema, rebuilt)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field beyond the four that identify a row defaults to the
    /// ordinary case (enabled, no constraint-trigger facet, no arguments,
    /// not column-specific) -- tests that need something else override
    /// the specific field via struct-update syntax (`tables.rs`'s own
    /// `table_row`/`column_row` establish this minimal-args-plus-defaults
    /// shape; struct-update is this module's own refinement, since a
    /// trigger row has more independently-overridable fields than either
    /// of those two).
    fn row(schema: &str, table: &str, oid: u32, tgname: &str, tgtype: i16) -> TriggerRow {
        TriggerRow {
            schema_name: schema.to_string(),
            table_name: table.to_string(),
            oid,
            tgname: tgname.to_string(),
            tgtype,
            tgenabled: "O".to_string(),
            tgconstraint: 0,
            constraint_schema: None,
            constraint_table: None,
            tgdeferrable: false,
            tginitdeferred: false,
            tgargs: Vec::new(),
            func_schema: "audit".to_string(),
            func_name: "log_change".to_string(),
            old_transition_table: None,
            new_transition_table: None,
            update_of_columns: None,
            full_definition: String::new(),
            comment: None,
        }
    }

    // -- decode_timing / decode_level / decode_events --

    #[test]
    fn decode_timing_reports_after_when_neither_special_bit_is_set() {
        assert_eq!(decode_timing(16), TriggerTiming::After); // UPDATE only
    }

    #[test]
    fn decode_timing_reports_before_when_the_before_bit_is_set() {
        assert_eq!(decode_timing(19), TriggerTiming::Before); // ROW+BEFORE+UPDATE
    }

    #[test]
    fn decode_timing_reports_instead_of_when_the_instead_bit_is_set() {
        assert_eq!(decode_timing(69), TriggerTiming::InsteadOf); // ROW+INSTEAD+INSERT
    }

    #[test]
    fn decode_level_reports_row_when_the_row_bit_is_set() {
        assert_eq!(decode_level(17), TriggerLevel::Row); // ROW+UPDATE
    }

    #[test]
    fn decode_level_reports_statement_when_the_row_bit_is_absent() {
        assert_eq!(decode_level(32), TriggerLevel::Statement); // TRUNCATE only
    }

    #[test]
    fn decode_events_confirmed_live_against_customers_audit() {
        // fixtures/acme.sql's own sales.customers.customers_audit, tgtype
        // = 29 (this module's own doc: pg_get_triggerdef reorders to
        // ascending-bit order, "AFTER INSERT OR DELETE OR UPDATE").
        assert_eq!(
            decode_events(29),
            vec![
                TriggerEvent::Insert,
                TriggerEvent::Delete,
                TriggerEvent::Update
            ]
        );
    }

    #[test]
    fn decode_events_reports_a_single_event() {
        assert_eq!(decode_events(32 | 1), vec![TriggerEvent::Truncate]);
    }

    #[test]
    fn decode_events_reports_every_event_when_every_bit_is_set() {
        assert_eq!(
            decode_events(4 | 8 | 16 | 32),
            vec![
                TriggerEvent::Insert,
                TriggerEvent::Delete,
                TriggerEvent::Update,
                TriggerEvent::Truncate,
            ]
        );
    }

    // -- decode_arguments --

    #[test]
    fn decode_arguments_of_an_empty_bytea_is_empty() {
        assert!(decode_arguments(&[]).is_empty());
    }

    #[test]
    fn decode_arguments_decodes_two_plain_arguments() {
        // EXECUTE FUNCTION audit_fn('arg_one', 'arg two') -- confirmed
        // live (this module's own doc).
        let tgargs = b"arg_one\0arg two\0";
        assert_eq!(
            decode_arguments(tgargs),
            vec!["arg_one".to_string(), "arg two".to_string()]
        );
    }

    #[test]
    fn decode_arguments_preserves_empty_string_arguments() {
        // EXECUTE FUNCTION fn('', 'b', '') -- confirmed live: tgnargs = 3,
        // tgargs = \x00620000 (this module's own doc).
        let tgargs = [0u8, b'b', 0u8, 0u8];
        assert_eq!(
            decode_arguments(&tgargs),
            vec!["".to_string(), "b".to_string(), "".to_string()]
        );
    }

    // -- extract_when_expression --

    #[test]
    fn extract_when_expression_finds_a_when_clause_mid_definition() {
        // Confirmed live (this module's own doc).
        let def = "CREATE TRIGGER trg_update_of AFTER UPDATE OF name, val ON t1 FOR EACH ROW \
                    WHEN (new.val IS DISTINCT FROM old.val) EXECUTE FUNCTION \
                    audit_fn('arg_one', 'arg two')";
        assert_eq!(
            extract_when_expression(def),
            Some("new.val IS DISTINCT FROM old.val".to_string())
        );
    }

    #[test]
    fn extract_when_expression_reads_standard_conforming_deparser_output() {
        // Captured from disposable postgres:14 and postgres:17 containers
        // under the default `standard_conforming_strings = on`:
        // `SELECT pg_get_triggerdef(oid, true) FROM pg_trigger WHERE ...`.
        let with_arguments = "CREATE TRIGGER t4 BEFORE INSERT ON rv.t FOR EACH ROW WHEN \
                    (POSITION(('\\'::text) IN (new.name)) > 0) EXECUTE FUNCTION \
                    rv.audit('--strict')";
        assert_eq!(
            extract_when_expression(with_arguments),
            Some("POSITION(('\\'::text) IN (new.name)) > 0".to_string())
        );
        let without_arguments = "CREATE TRIGGER t5 BEFORE UPDATE ON rv.t FOR EACH ROW WHEN \
                    (new.name <> '\\'::text AND new.name !~ '--'::text) EXECUTE FUNCTION \
                    rv.audit()";
        assert_eq!(
            extract_when_expression(without_arguments),
            Some("new.name <> '\\'::text AND new.name !~ '--'::text".to_string())
        );
    }

    #[test]
    fn when_extraction_ignores_text_after_the_balancing_paren() {
        let def = "CREATE TRIGGER t AFTER INSERT ON rv.t FOR EACH ROW WHEN (new.a > 0) \
                    EXECUTE FUNCTION rv.audit('unterminated)";
        assert_eq!(extract_when_expression(def), Some("new.a > 0".to_string()));
    }

    #[test]
    fn extract_when_expression_is_none_when_no_when_clause_is_present() {
        let def = "CREATE TRIGGER trg_plain AFTER UPDATE ON t1 FOR EACH ROW EXECUTE FUNCTION \
                    audit_fn()";
        assert_eq!(extract_when_expression(def), None);
    }

    // -- to_trigger / to_triggers --

    #[test]
    fn maps_a_well_formed_row_to_a_trigger() {
        let mapped = to_triggers(vec![row(
            "sales",
            "customers",
            20874,
            "customers_audit",
            29,
        )]);

        let triggers = mapped
            .get(&("sales".to_string(), "customers".to_string()))
            .expect("sales.customers must have a trigger entry");
        assert_eq!(triggers.len(), 1);
        let trigger = &triggers[0];
        assert_eq!(trigger.id().as_str(), "trg_20874");
        assert_eq!(trigger.name().as_str(), "customers_audit");
        assert_eq!(trigger.timing(), TriggerTiming::After);
        assert_eq!(trigger.level(), TriggerLevel::Row);
        assert_eq!(trigger.function().qualified_name(), "audit.log_change");
        assert!(!trigger.function().external());
        assert!(trigger.enabled());
        assert!(!trigger.is_constraint_trigger());
    }

    #[test]
    fn a_disabled_trigger_maps_to_enabled_false() {
        let mapped = to_triggers(vec![TriggerRow {
            tgenabled: "D".to_string(),
            ..row("sales", "customers", 1, "trg_disabled", 5)
        }]);
        let trigger = &mapped[&("sales".to_string(), "customers".to_string())][0];
        assert!(!trigger.enabled());
    }

    #[test]
    fn a_constraint_trigger_carries_its_deferrability() {
        let mapped = to_triggers(vec![TriggerRow {
            tgconstraint: 24647,
            tgdeferrable: true,
            tginitdeferred: true,
            ..row("probe14", "t2", 24646, "trg_constraint", 5)
        }]);
        let trigger = &mapped[&("probe14".to_string(), "t2".to_string())][0];
        assert!(trigger.is_constraint_trigger());
        assert!(trigger.deferrable());
        assert!(trigger.initially_deferred());
        assert_eq!(trigger.constraint_table(), None);
    }

    #[test]
    fn a_constraint_trigger_carries_its_legacy_constraint_table() {
        let mapped = to_triggers(vec![TriggerRow {
            tgconstraint: 99,
            constraint_schema: Some("hr".to_string()),
            constraint_table: Some("employees".to_string()),
            ..row("sales", "orders", 1, "trg_legacy", 5)
        }]);
        let trigger = &mapped[&("sales".to_string(), "orders".to_string())][0];
        assert_eq!(
            trigger.constraint_table().map(Reference::qualified_name),
            Some("hr.employees")
        );
    }

    #[test]
    fn an_ordinary_trigger_carries_no_constraint_trigger_details() {
        let mapped = to_triggers(vec![row("sales", "customers", 1, "trg_x", 17)]);
        let trigger = &mapped[&("sales".to_string(), "customers".to_string())][0];
        assert!(!trigger.is_constraint_trigger());
        assert!(!trigger.deferrable());
        assert!(!trigger.initially_deferred());
    }

    #[test]
    fn a_column_specific_trigger_carries_its_update_of_columns_in_order() {
        let mapped = to_triggers(vec![TriggerRow {
            update_of_columns: Some(vec!["val".to_string(), "name".to_string()]),
            ..row("probe14", "t1", 1, "trg_update_of", 17)
        }]);
        let trigger = &mapped[&("probe14".to_string(), "t1".to_string())][0];
        assert_eq!(
            trigger.columns(),
            Some(&["val".to_string(), "name".to_string()][..])
        );
    }

    #[test]
    fn a_plain_trigger_carries_no_update_of_columns() {
        let mapped = to_triggers(vec![row("probe14", "t1", 1, "trg_plain", 17)]);
        let trigger = &mapped[&("probe14".to_string(), "t1".to_string())][0];
        assert_eq!(trigger.columns(), None);
    }

    #[test]
    fn preserves_arguments_in_declaration_order() {
        let mapped = to_triggers(vec![TriggerRow {
            tgargs: b"arg_one\0arg two\0".to_vec(),
            ..row("probe14", "t1", 1, "trg_args", 17)
        }]);
        let trigger = &mapped[&("probe14".to_string(), "t1".to_string())][0];
        assert_eq!(
            trigger.arguments(),
            &["arg_one".to_string(), "arg two".to_string()]
        );
    }

    #[test]
    fn multiple_triggers_on_the_same_table_are_grouped_together() {
        let mapped = to_triggers(vec![
            row("sales", "customers", 1, "trg_a", 17),
            row("sales", "customers", 2, "trg_b", 5),
        ]);
        assert_eq!(
            mapped[&("sales".to_string(), "customers".to_string())].len(),
            2
        );
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_triggers(vec![
            row("   ", "t", 1, "bogus", 17),
            row("sales", "customers", 2, "customers_audit", 29),
        ]);
        assert_eq!(mapped.len(), 1);
        assert!(mapped.contains_key(&("sales".to_string(), "customers".to_string())));
    }

    #[test]
    fn skips_a_row_whose_table_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_triggers(vec![
            row("sales", "   ", 1, "bogus", 17),
            row("sales", "customers", 2, "customers_audit", 29),
        ]);
        assert_eq!(mapped.len(), 1);
    }

    #[test]
    fn skips_a_row_whose_trigger_name_is_blank_once_trimmed() {
        let mapped = to_triggers(vec![row("sales", "customers", 1, "   ", 17)]);
        assert!(mapped.is_empty());
    }

    // -- fold_triggers --

    fn a_table(schema_and_name: &str) -> (ObjectName, Table) {
        let schema = ObjectName::new("sales").unwrap();
        (
            schema,
            Table::new(
                EntityId::new(format!("tbl_{schema_and_name}")).unwrap(),
                ObjectName::new(schema_and_name).unwrap(),
                None,
                false,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                pg_schema_core::model::RowSecurity::new(false, false),
                Vec::new(),
                None,
                None,
            ),
        )
    }

    #[test]
    fn fold_triggers_replaces_only_triggers() {
        let tables = vec![a_table("customers")];
        let mapped = to_triggers(vec![row("sales", "customers", 1, "trg_x", 17)]);

        let folded = fold_triggers(tables, &mapped);
        assert_eq!(folded[0].1.triggers().len(), 1);
        assert_eq!(folded[0].1.triggers()[0].name().as_str(), "trg_x");
        assert!(folded[0].1.rls_policies().is_empty());
    }

    #[test]
    fn fold_triggers_leaves_a_table_with_no_matching_key_untouched() {
        let tables = vec![a_table("customers")];
        let folded = fold_triggers(tables, &HashMap::new());
        assert!(folded[0].1.triggers().is_empty());
    }
}
