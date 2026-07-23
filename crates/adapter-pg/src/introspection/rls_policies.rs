//! Row-level security policy introspection (task 14,
//! `specs/reverse-engineering/tasks.md:23`): reads every RLS policy
//! (`docs/reference/model-files.md`'s Row-level security policy shape)
//! across a selection of schemas, in one set-based query (ADR-008), then
//! rebuilds each `(ObjectName, Table)` [`super::tables::discover`]
//! (folded further by [`super::constraints_and_indexes::discover`] and
//! [`super::triggers::discover`]) produced, folding the results in
//! ([`fold_rls_policies`]) -- the same single-field "rebuild a whole
//! `Table`" pattern [`super::triggers`] applies for its own field,
//! mirroring `super::constraints_and_indexes`'s own established
//! precedent.
//!
//! ## `pg_policy`, grounded against `psql`'s own `\d+`
//!
//! `psql`'s `\d+ <table>` reads a table's own policies from `pg_policy`
//! joined on `polrelid`, decoding `polcmd` (a `"char"`) into the
//! `ALL`/`SELECT`/`INSERT`/`UPDATE`/`DELETE` keyword and `polroles` (an
//! `oid[]`) into role names -- [`RLS_POLICIES_QUERY`] reuses the same two
//! primitives, confirmed live (this task's own probe, `docker exec`)
//! against every one of the five `polcmd` codes PostgreSQL emits:
//! `'r'` = `SELECT`, `'a'` = `INSERT`, `'w'` = `UPDATE`, `'d'` = `DELETE`,
//! `'*'` = `ALL` ([`crate::model::rls_policy`]'s own doc already notes
//! the `'*'`/`All` mapping; the other four were confirmed live by this
//! task, a throwaway-schema probe with one policy per command).
//!
//! Unlike a trigger's own `WHEN` clause (`super::triggers`'s own doc:
//! `pg_get_expr` fails on a two-relation context), a policy's `USING`/
//! `WITH CHECK` expressions read structurally and cleanly:
//! `pg_get_expr(polqual, polrelid)`/`pg_get_expr(polwithcheck, polrelid)`
//! both succeed directly, confirmed live against every one of
//! `fixtures/acme.sql`'s own four policies (`sales.customers`'s
//! `customers_sales_read`/`customers_credit_guard`/`customers_admin_all`,
//! `sales.orders`'s `orders_sales_read`) -- a policy's own `USING`/`WITH
//! CHECK` clauses reference exactly one relation (the policy's own
//! table), never `OLD`/`NEW`, so no `pg_get_triggerdef`-style deparsed-text
//! fallback is needed here.
//!
//! ## `polroles`, resolved to names while preserving declared order
//!
//! `polroles` is an `oid[]`, `{0}` for the PostgreSQL-internal
//! pseudo-role meaning `PUBLIC` (`crate::model::rls_policy`'s own doc:
//! "confirmed live via `pg_policy.polroles = {0}`") -- oid `0` has no
//! `pg_roles` row to resolve a name from, so [`RLS_POLICIES_QUERY`]'s own
//! correlated `unnest(...) WITH ORDINALITY` subquery (the identical
//! technique [`super::triggers`] uses for `tgattr`) naturally yields
//! `NULL` for that case, decoded directly to
//! [`crate::model::RlsPolicy::roles`]'s own empty-`Vec`-means-`PUBLIC`
//! convention via [`Option::unwrap_or_default`]. For an explicit,
//! multi-role `TO` clause, this task's own probe confirmed the array
//! preserves the declared order, not oid order (`TO probe_role_b,
//! probe_role_a` reads back `{probe_role_b, probe_role_a}` even though
//! `probe_role_a` has the lower oid, having been created first) -- the
//! `ORDER BY ordinality` in the subquery preserves this exactly.
//!
//! ## Extension-managed policies
//!
//! [`RLS_POLICIES_QUERY`] carries the same `pg_depend`/`deptype = 'e'`
//! exclusion [`super::triggers`] applies, checked directly against the
//! policy's own oid -- see that module's own doc for why no second,
//! owning-table-level check is added alongside it ([`fold_rls_policies`]
//! already drops any policy whose table is absent from the caller's own,
//! already-filtered `tables` list).

use std::collections::HashMap;

use pg_schema_core::model::{EntityId, ObjectName, PolicyCommand, RlsPolicy, Table};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation of every field.
const RLS_POLICIES_QUERY: &str = "\
    SELECT n.nspname, c.relname, p.oid, p.polname, p.polcmd::text, p.polpermissive, \
           (SELECT array_agg(r.rolname ORDER BY ord.ordinality) \
            FROM unnest(p.polroles) WITH ORDINALITY AS ord(roleoid, ordinality) \
            JOIN pg_catalog.pg_roles r ON r.oid = ord.roleoid \
           ) AS role_names, \
           pg_catalog.pg_get_expr(p.polqual, p.polrelid) AS using_expression, \
           pg_catalog.pg_get_expr(p.polwithcheck, p.polrelid) AS with_check_expression, \
           pg_catalog.obj_description(p.oid, 'pg_policy') AS comment \
    FROM pg_catalog.pg_policy p \
    JOIN pg_catalog.pg_class c ON c.oid = p.polrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    WHERE n.nspname = ANY($1) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_policy'::regclass \
          AND d.objid = p.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname, p.polname";

struct RlsPolicyRow {
    schema_name: String,
    table_name: String,
    oid: u32,
    polname: String,
    polcmd: String,
    permissive: bool,
    role_names: Option<Vec<String>>,
    using_expression: Option<String>,
    with_check_expression: Option<String>,
    comment: Option<String>,
}

/// `(schema name, table name)`-keyed policies, same rationale as
/// `super::triggers::TriggersByTable`.
type RlsPoliciesByTable = HashMap<(String, String), Vec<RlsPolicy>>;

/// Runs [`RLS_POLICIES_QUERY`] against `client`, scoped to `schemas`, and
/// rebuilds `tables` with its own `rls_policies` replaced
/// ([`fold_rls_policies`]). Connection failures are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`], mirroring every other
/// `discover` in this crate.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
    tables: Vec<(ObjectName, Table)>,
) -> Result<Vec<(ObjectName, Table)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let rows: Vec<RlsPolicyRow> =
        match query_retry::query_with_retry(client, RLS_POLICIES_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| RlsPolicyRow {
                    schema_name: row.get(0),
                    table_name: row.get(1),
                    oid: row.get(2),
                    polname: row.get(3),
                    polcmd: row.get(4),
                    permissive: row.get(5),
                    role_names: row.get(6),
                    using_expression: row.get(7),
                    with_check_expression: row.get(8),
                    comment: row.get(9),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "RLS policy discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let policies_by_table = to_rls_policies(rows);
    let folded = fold_rls_policies(tables, &policies_by_table);
    tracing::info!(table_count = folded.len(), "RLS policy discovery succeeded");
    Ok(folded)
}

/// Decodes `polcmd`'s single-character code (module doc above). An
/// unrecognized code -- never observed live, every code PostgreSQL emits
/// is confirmed above -- is reported with a warning and the row skipped,
/// the same defensive-fallback discipline `tables::to_partitioning`
/// documents for its own never-observed-live case.
fn decode_command(polcmd: &str, oid: u32) -> Option<PolicyCommand> {
    match polcmd {
        "r" => Some(PolicyCommand::Select),
        "a" => Some(PolicyCommand::Insert),
        "w" => Some(PolicyCommand::Update),
        "d" => Some(PolicyCommand::Delete),
        "*" => Some(PolicyCommand::All),
        other => {
            tracing::warn!(
                polcmd = %other,
                oid,
                "RLS policy discovery found an unrecognized polcmd code; skipping this policy"
            );
            None
        }
    }
}

/// Maps one [`RlsPolicyRow`] to an [`RlsPolicy`], or `None` with a
/// warning if its name is blank once trimmed or its command code is
/// unrecognized.
fn to_rls_policy(row: RlsPolicyRow) -> Option<RlsPolicy> {
    let name = match ObjectName::new(row.polname.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                polname = %row.polname,
                oid = row.oid,
                "RLS policy discovery skipped a row whose name is blank once trimmed"
            );
            return None;
        }
    };
    let command = decode_command(&row.polcmd, row.oid)?;
    let id = EntityId::new(format!("pol_{}", row.oid))
        .expect("a non-blank prefix plus a formatted u32 oid is never blank");

    Some(RlsPolicy::new(
        id,
        name,
        row.permissive,
        command,
        row.role_names.unwrap_or_default(),
        row.using_expression,
        row.with_check_expression,
        row.comment,
    ))
}

/// Maps [`RlsPolicyRow`]s (already in the query's own `ORDER BY nspname,
/// relname, polname` order) to an [`RlsPoliciesByTable`]. A row whose
/// `schema_name`/`table_name` fails [`ObjectName::new`] is skipped with a
/// warning -- `schemas::to_schema_names`'s own precedent applies
/// verbatim.
fn to_rls_policies(rows: Vec<RlsPolicyRow>) -> RlsPoliciesByTable {
    let mut grouped: RlsPoliciesByTable = HashMap::new();
    for row in rows {
        let schema_name = row.schema_name.clone();
        let table_name = row.table_name.clone();
        if ObjectName::new(schema_name.clone()).is_err() {
            tracing::warn!(
                nspname = %schema_name,
                oid = row.oid,
                "RLS policy discovery skipped a row whose schema name is blank once trimmed"
            );
            continue;
        }
        if ObjectName::new(table_name.clone()).is_err() {
            tracing::warn!(
                relname = %table_name,
                oid = row.oid,
                "RLS policy discovery skipped a row whose table name is blank once trimmed"
            );
            continue;
        }
        if let Some(policy) = to_rls_policy(row) {
            grouped
                .entry((schema_name, table_name))
                .or_default()
                .push(policy);
        }
    }
    grouped
}

/// Rebuilds every `(schema, Table)` pair with its own `rls_policies`
/// replaced from `policies_by_table` -- every other field is cloned
/// unchanged. Mirrors `super::triggers::fold_triggers` exactly, for the
/// one field this module owns.
pub fn fold_rls_policies(
    tables: Vec<(ObjectName, Table)>,
    policies_by_table: &RlsPoliciesByTable,
) -> Vec<(ObjectName, Table)> {
    tables
        .into_iter()
        .map(|(schema, table)| {
            let key = (
                schema.as_str().to_string(),
                table.name().as_str().to_string(),
            );
            let rls_policies = policies_by_table.get(&key).cloned().unwrap_or_default();
            let rebuilt = Table::new(
                table.id().clone(),
                table.name().clone(),
                table.comment().map(str::to_string),
                table.unlogged(),
                table.columns().to_vec(),
                table.constraints().to_vec(),
                table.indexes().to_vec(),
                table.triggers().to_vec(),
                table.row_security(),
                rls_policies,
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

    /// Every field beyond the five that identify a row defaults to the
    /// ordinary case (permissive, `TO PUBLIC`, no `USING`/`WITH CHECK`) --
    /// tests that need something else override the specific field via
    /// struct-update syntax (`tables.rs`'s own `table_row`/`column_row`
    /// establish the minimal-args-plus-defaults shape this follows).
    fn row(schema: &str, table: &str, oid: u32, polname: &str, polcmd: &str) -> RlsPolicyRow {
        RlsPolicyRow {
            schema_name: schema.to_string(),
            table_name: table.to_string(),
            oid,
            polname: polname.to_string(),
            polcmd: polcmd.to_string(),
            permissive: true,
            role_names: None,
            using_expression: None,
            with_check_expression: None,
            comment: None,
        }
    }

    // -- decode_command --

    #[test]
    fn decode_command_maps_every_known_polcmd_code() {
        assert_eq!(decode_command("r", 1), Some(PolicyCommand::Select));
        assert_eq!(decode_command("a", 1), Some(PolicyCommand::Insert));
        assert_eq!(decode_command("w", 1), Some(PolicyCommand::Update));
        assert_eq!(decode_command("d", 1), Some(PolicyCommand::Delete));
        assert_eq!(decode_command("*", 1), Some(PolicyCommand::All));
    }

    #[test]
    fn decode_command_reports_none_for_an_unrecognized_code() {
        assert_eq!(decode_command("z", 1), None);
    }

    // -- to_rls_policy / to_rls_policies --

    #[test]
    fn maps_a_well_formed_permissive_select_policy() {
        // fixtures/acme.sql's own sales.customers.customers_sales_read.
        let mapped = to_rls_policies(vec![RlsPolicyRow {
            role_names: Some(vec!["acme_sales".to_string()]),
            using_expression: Some("account_manager IS NOT NULL".to_string()),
            ..row("sales", "customers", 20770, "customers_sales_read", "r")
        }]);
        let policies = &mapped[&("sales".to_string(), "customers".to_string())];
        assert_eq!(policies.len(), 1);
        let policy = &policies[0];
        assert_eq!(policy.id().as_str(), "pol_20770");
        assert_eq!(policy.name().as_str(), "customers_sales_read");
        assert!(policy.permissive());
        assert_eq!(policy.command(), PolicyCommand::Select);
        assert_eq!(policy.roles(), &["acme_sales".to_string()]);
        assert_eq!(
            policy.using_expression(),
            Some("account_manager IS NOT NULL")
        );
        assert_eq!(policy.with_check_expression(), None);
    }

    #[test]
    fn a_null_role_names_array_means_to_public() {
        // pg_policy.polroles = {0} -- no pg_roles row to resolve, so the
        // correlated subquery yields NULL (module doc above).
        let mapped = to_rls_policies(vec![RlsPolicyRow {
            using_expression: Some("true".to_string()),
            ..row("probe14", "t1", 1, "pol_public", "r")
        }]);
        let policy = &mapped[&("probe14".to_string(), "t1".to_string())][0];
        assert!(policy.roles().is_empty());
    }

    #[test]
    fn a_restrictive_all_policy_carries_both_using_and_with_check() {
        let mapped = to_rls_policies(vec![RlsPolicyRow {
            role_names: Some(vec!["acme_admin".to_string()]),
            using_expression: Some("true".to_string()),
            with_check_expression: Some("true".to_string()),
            ..row("sales", "customers", 1, "customers_admin_all", "*")
        }]);
        let policy = &mapped[&("sales".to_string(), "customers".to_string())][0];
        assert_eq!(policy.command(), PolicyCommand::All);
        assert_eq!(policy.using_expression(), Some("true"));
        assert_eq!(policy.with_check_expression(), Some("true"));
    }

    #[test]
    fn a_restrictive_policy_is_reported_as_not_permissive() {
        let mapped = to_rls_policies(vec![RlsPolicyRow {
            permissive: false,
            role_names: Some(vec!["acme_sales".to_string()]),
            using_expression: Some("credit_limit <= 100000".to_string()),
            ..row("sales", "customers", 1, "customers_credit_guard", "w")
        }]);
        let policy = &mapped[&("sales".to_string(), "customers".to_string())][0];
        assert!(!policy.permissive());
        assert_eq!(policy.command(), PolicyCommand::Update);
    }

    #[test]
    fn preserves_multiple_roles_in_declared_order() {
        // TO probe_role_b, probe_role_a -- confirmed live: preserved as
        // declared, not oid-sorted (module doc above).
        let mapped = to_rls_policies(vec![RlsPolicyRow {
            role_names: Some(vec!["probe_role_b".to_string(), "probe_role_a".to_string()]),
            using_expression: Some("true".to_string()),
            ..row("probe14", "t1", 1, "pol_multi", "r")
        }]);
        let policy = &mapped[&("probe14".to_string(), "t1".to_string())][0];
        assert_eq!(
            policy.roles(),
            &["probe_role_b".to_string(), "probe_role_a".to_string()]
        );
    }

    #[test]
    fn skips_a_row_with_an_unrecognized_command_code() {
        let mapped = to_rls_policies(vec![row("probe14", "t1", 1, "bogus", "z")]);
        assert!(mapped.is_empty());
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_rls_policies(vec![
            row("   ", "t", 1, "bogus", "r"),
            row("sales", "customers", 2, "customers_sales_read", "r"),
        ]);
        assert_eq!(mapped.len(), 1);
    }

    #[test]
    fn skips_a_row_whose_table_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_rls_policies(vec![
            row("sales", "   ", 1, "bogus", "r"),
            row("sales", "customers", 2, "customers_sales_read", "r"),
        ]);
        assert_eq!(mapped.len(), 1);
    }

    #[test]
    fn skips_a_row_whose_policy_name_is_blank_once_trimmed() {
        let mapped = to_rls_policies(vec![row("sales", "customers", 1, "   ", "r")]);
        assert!(mapped.is_empty());
    }

    #[test]
    fn multiple_policies_on_the_same_table_are_grouped_together() {
        let mapped = to_rls_policies(vec![
            row("sales", "customers", 1, "pol_a", "r"),
            row("sales", "customers", 2, "pol_b", "w"),
        ]);
        assert_eq!(
            mapped[&("sales".to_string(), "customers".to_string())].len(),
            2
        );
    }

    // -- fold_rls_policies --

    fn a_table(name: &str) -> (ObjectName, Table) {
        let schema = ObjectName::new("sales").unwrap();
        (
            schema,
            Table::new(
                EntityId::new(format!("tbl_{name}")).unwrap(),
                ObjectName::new(name).unwrap(),
                None,
                false,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                pg_schema_core::model::RowSecurity::new(true, false),
                Vec::new(),
                None,
                None,
            ),
        )
    }

    #[test]
    fn fold_rls_policies_replaces_only_rls_policies() {
        let tables = vec![a_table("customers")];
        let mapped = to_rls_policies(vec![row("sales", "customers", 1, "pol_x", "r")]);

        let folded = fold_rls_policies(tables, &mapped);
        assert_eq!(folded[0].1.rls_policies().len(), 1);
        assert_eq!(folded[0].1.rls_policies()[0].name().as_str(), "pol_x");
        assert!(folded[0].1.triggers().is_empty());
        assert!(folded[0].1.row_security().enabled());
    }

    #[test]
    fn fold_rls_policies_leaves_a_table_with_no_matching_key_untouched() {
        let tables = vec![a_table("customers")];
        let folded = fold_rls_policies(tables, &HashMap::new());
        assert!(folded[0].1.rls_policies().is_empty());
    }
}
