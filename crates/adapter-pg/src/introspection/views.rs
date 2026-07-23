//! View and materialized view introspection (task 13,
//! `specs/reverse-engineering/tasks.md:22`): reads every view and
//! materialized view (`docs/reference/model-files.md`'s View and
//! Materialized view shapes) across a selection of schemas -- their
//! output `columns`, raw `definition`, `dependencies`, view-only
//! `checkOption`/`securityBarrier`/`securityInvoker` flags, matview-only
//! `populated` flag and `indexes`, and an optional comment.
//!
//! ## One pair of queries builds both entity kinds
//!
//! [`VIEWS_QUERY`]/[`VIEW_COLUMNS_QUERY`] read `pg_class.relkind IN ('v',
//! 'm')` in one shot rather than two near-duplicate queries -- mirroring
//! `super::view::View`'s own module doc ("`ViewColumn` and `Definition`
//! are shared with `super::MaterializedView`"): the two entity kinds
//! share every field this pair of queries reads (`columns`, `definition`,
//! `dependencies`, `comment`), and only diverge on the view-only
//! reloption flags versus the matview-only `populated`/`indexes` --
//! [`to_views_and_materialized_views`] is what splits a fetched row into
//! a [`View`] or a [`MaterializedView`] by its own `relkind`, not two
//! separate queries.
//!
//! ## No relkind ambiguity to guard against here, unlike composite types
//!
//! Task 11's [`super::composite_types`] had to add an explicit
//! `pg_class.relkind = 'c'` join because `pg_type.typtype = 'c'` alone
//! also matches the implicit row type PostgreSQL registers for *every*
//! relation with columns -- a table's, a view's, a materialized view's.
//! This module never goes through `pg_type` at all: [`VIEWS_QUERY`] reads
//! `pg_class.relkind` directly (`IN ('v', 'm')`), which is unambiguous by
//! construction -- a table's own `relkind` is `'r'`/`'p'`, never `'v'`/
//! `'m'`, so no relation can be picked up as a spurious view or
//! materialized view the way an implicit composite row type could be
//! picked up as a spurious standalone composite. Checked and recorded
//! here, not assumed, per this task's own brief.
//!
//! ## View dependencies: `pg_depend` joined against the view's own
//! `pg_rewrite` rule, live-verified against `fixtures/acme.sql`
//!
//! `docs/reference/model-files.md`'s `dependencies` field ("every table
//! or view this view reads") has no `information_schema` source ADR-008
//! allows (`information_schema.view_table_usage` is off-limits, "pg_catalog
//! only") -- confirmed live, deriving it needs `pg_depend` joined against
//! the view's own defining rule (`pg_rewrite.rulename = '_RETURN'`, the
//! one rule `CREATE VIEW`/`CREATE MATERIALIZED VIEW` always installs).
//! Confirmed live against `fixtures/acme.sql`'s own three views, exactly
//! reproducing `docs/reference/model-files.md`'s own worked examples:
//!
//! - `sales.v_customer_revenue` (reads `sales.customers` and
//!   `sales.v_order_totals` -- the doc's own "view depending on a view"
//!   worked example) depends on exactly `{sales.customers,
//!   sales.v_order_totals}`.
//! - `sales.v_order_totals` depends on exactly `{sales.orders}` -- even
//!   though its own `SELECT` also calls `sales.order_total(...)`, a
//!   *function*, which the live `pg_depend` rows below confirm is
//!   excluded, not merely absent by luck.
//! - `inventory.mv_stock_summary` depends on exactly
//!   `{inventory.products, inventory.stock}`.
//!
//! The live query and its result set:
//!
//! ```sql
//! SELECT d.refclassid::regclass, d.refobjid::regclass, d.refobjsubid, d.deptype
//! FROM pg_depend d
//! JOIN pg_rewrite r ON r.oid = d.objid
//! WHERE d.classid = 'pg_rewrite'::regclass
//!   AND r.ev_class = 'sales.v_order_totals'::regclass AND r.rulename = '_RETURN'
//! ORDER BY d.refclassid, d.refobjid, d.refobjsubid;
//! --  refclassid | refobjid                 | refobjsubid | deptype
//! -- ------------+--------------------------+-------------+---------
//! --  pg_proc    | sales.order_total        |           0 | n   -- the function call
//! --  pg_class   | sales.orders             |           1 | n   -- one row per column read
//! --  pg_class   | sales.orders             |           2 | n
//! --  pg_class   | sales.orders             |           3 | n
//! --  pg_class   | sales.orders             |           5 | n
//! --  pg_class   | sales.v_order_totals     |           0 | i   -- the view's own self-dependency
//! ```
//!
//! [`VIEW_DEPENDENCIES_QUERY`] filters on exactly the three predicates
//! that separate the genuine table/view dependencies from the two rows
//! above that are not: `d.refclassid = 'pg_catalog.pg_class'::regclass`
//! excludes the `pg_proc` (function-call) row -- functions are not
//! "table or view" per the field's own wording, and `super::routines`
//! covers them separately; `d.deptype = 'n'` ("normal") excludes the
//! view's own `deptype = 'i'` ("internal") self-dependency row without
//! needing a separate `refobjid <> ev_class` predicate (kept anyway,
//! `d.refobjid <> vc.oid`, as defense in depth against a hypothetical
//! self-referencing view no fixture or live probe this task ran ever
//! produced); `tc.relkind IN ('r', 'p', 'v', 'm')` narrows the remaining
//! `pg_class` rows to tables/partitioned tables/views/materialized views
//! only, excluding a foreign table or sequence a view could in principle
//! read (model-files.md's own "What this shape deliberately does not
//! carry": foreign-data-wrapper objects are out of scope entirely, and a
//! sequence is not "a table or view"). `SELECT DISTINCT` collapses the
//! `orders` row's own four per-column dependency rows into the one
//! `Reference` model-files.md wants; `ORDER BY` (schema, name) gives a
//! deterministic array order matching both worked examples above
//! (alphabetical by qualified name, since PostgreSQL's own dependency
//! order carries no meaning `docs/reference/model-files.md`'s "Canonical
//! JSON and vocabulary" convention would want preserved).
//!
//! Every `Reference` this task builds carries `external: false`
//! unconditionally, per this task's own brief: task 7's
//! `CrossReferenceGraph` (already committed) resolves the real value
//! later, against the whole import selection -- not this module, which
//! only ever sees the one schema list it was asked to scope its own
//! queries to.
//!
//! ## `checkOption`/`securityBarrier`/`securityInvoker`: parsed from
//! `pg_class.reloptions`, including a live-caught "explicit false" case
//!
//! All three are `WITH (...)` storage options, stored as `"key=value"`
//! text entries in `pg_class.reloptions` (`NULL` when no option was ever
//! set -- confirmed live against every one of `fixtures/acme.sql`'s own
//! views/materialized view, none of which use any of the three).
//! [`to_check_option`]/[`reloption_flag`] parse the same
//! `"key=value"`-shaped entries [`super::constraints_and_indexes`]'s own
//! `parse_operator_class_parameters` already does for `pg_attribute.
//! attoptions`, independently re-derived here per this module's own
//! module-independence precedent (`domain_types.rs`'s `CHECK_PREFIX`
//! comment: "the two modules stay independent"). A live check this task
//! ran caught a real gap a presence-only reading would have missed:
//! `ALTER VIEW v SET (security_barrier = false)` -- setting a flag
//! explicitly *back* to its own default -- still writes a real
//! `security_barrier=false` entry into `reloptions` (confirmed live; only
//! `RESET`, not `SET ... = false`, actually removes the entry), so
//! [`reloption_flag`] reads the entry's own value text rather than
//! treating mere key presence as `true`.
//!
//! `securityInvoker` needs no [`crate::introspection::version::
//! CatalogVersion`] gate despite being PostgreSQL 15+-only grammar
//! (`docs/reference/model-files.md`'s own field doc): the
//! `security_invoker` reloption simply does not exist as valid syntax on
//! PostgreSQL 14 at all (`WITH (security_invoker = true)` is rejected at
//! `CREATE`/`ALTER VIEW` time there), so no PG14 `reloptions` array can
//! ever carry the entry in the first place -- [`reloption_flag`]'s own
//! "absent means false" default already produces the correct PG14
//! answer with no version-specific branch needed. A checked, negative
//! finding (`crate::introspection`'s own module doc precedent for task
//! 11's four query modules), not an oversight.
//!
//! ## `definition` is `pg_get_viewdef` text verbatim, embedded newlines
//! included
//!
//! `docs/reference/model-files.md` fixes `definition` as "The raw
//! defining query (`pg_get_viewdef` text)" -- literally whatever that
//! function returns, not a further-normalized string. Confirmed live,
//! `pg_get_viewdef(oid, true)` wraps a multi-column `SELECT` list across
//! several lines (`sales.v_customer_revenue`'s own defining query comes
//! back as seven lines, not one) and PostgreSQL 17 additionally renders
//! an explicit `(0)::numeric`/`0::bigint` cast the source SQL never
//! wrote (`COALESCE(sum(...), 0)` deparses back with the cast made
//! explicit) -- so neither embedded newlines nor this cast-rendering
//! divergence from `docs/reference/model-files.md`'s own single-line,
//! literal-`0` worked JSON example is a defect in this module: that
//! worked example is a documentation-readability simplification of what
//! `pg_get_viewdef` actually produces, not a byte-exact fixture this
//! module's own query output is required to match. [`discover`]'s own
//! integration tests assert on stable substrings of the definition
//! (matching `crates/core/src/model/view.rs`'s own established
//! `starts_with("SELECT")` precedent for this exact reason: real
//! deparser text is a correctness reference, not a golden string to
//! reproduce verbatim across every PostgreSQL point release), never on
//! the definition's exact byte content.
//!
//! ## Materialized view indexes: a fresh, matview-scoped query, not
//! `super::constraints_and_indexes` reused
//!
//! `docs/reference/model-files.md`'s Materialized view section: "a
//! materialized view can carry its own indexes (including a unique
//! index) but never constraints or triggers" -- confirmed by PostgreSQL
//! itself (`ALTER TABLE ... ADD CONSTRAINT` on a materialized view is
//! flatly rejected). [`super::constraints_and_indexes`]'s own
//! `INDEXES_QUERY_V15_PLUS`/`INDEXES_QUERY_V14` are scoped to `tc.relkind
//! IN ('r', 'p')` only (task 12's own scope: ordinary/partitioned tables)
//! and its row-building functions are module-private, so this module
//! defines its own [`MATVIEW_INDEXES_QUERY_V15_PLUS`]/
//! [`MATVIEW_INDEXES_QUERY_V14`]/[`MATVIEW_INDEX_COLUMNS_QUERY`] (`tc.
//! relkind = 'm'`) and its own copies of the column/operator-class/sort-
//! order decoding logic, rather than either widening task 12's own
//! `relkind` filter (task 12 is already committed, cascade-reviewed
//! scaffold: "tables/indexes" per its own task line, not "tables,
//! views, and materialized views' indexes") or exporting its private
//! helpers cross-module -- the same deliberate-duplication precedent
//! `domain_types.rs`'s `CHECK_PREFIX` comment states explicitly ("the two
//! modules stay independent") rather than an oversight. This module's
//! own version is strictly simpler than task 12's: because a
//! materialized view can never own a constraint, every `pg_index` row
//! this module fetches for one is already a standalone [`Index`] --
//! there is no constraint-backing index to exclude, unlike task 12's own
//! `assemble` step.
//!
//! ## Extension exclusion: only on the primary query, matching task 12's
//! own established precedent
//!
//! [`VIEWS_QUERY`] carries the `pg_depend`/`deptype = 'e'` extension-
//! ownership exclusion (model-files.md's "Extension-managed objects").
//! [`VIEW_COLUMNS_QUERY`], [`VIEW_DEPENDENCIES_QUERY`], and the two
//! matview index queries do not repeat it -- mirroring
//! `super::constraints_and_indexes`'s own `CONSTRAINT_LOCAL_COLUMNS_QUERY`
//! (no extension filter of its own, despite `CONSTRAINTS_QUERY` having
//! one): every one of these four is a secondary per-object detail query,
//! joined client-side onto [`VIEWS_QUERY`]'s own already-filtered oid
//! set by [`to_views_and_materialized_views`]'s own grouping step, so a
//! detail row for an excluded (extension-owned) view's oid is simply
//! never joined to anything and is silently dropped, with no need to
//! filter it out twice.

use std::collections::{BTreeMap, HashMap};

use pg_schema_core::model::{
    AccessMethod, CheckOption, ColumnOrExpression, DataType, Definition, EntityId, Index,
    IndexColumn, MaterializedView, NullsOrder, ObjectName, OperatorClass, Reference, SortOrder,
    View, ViewColumn,
};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::paren_text::split_top_level_commas;
use super::query_retry;
use super::version::CatalogVersion;

/// See this module's own doc, "One pair of queries builds both entity
/// kinds" and "Extension exclusion", for the full derivation.
const VIEWS_QUERY: &str = "\
    SELECT n.nspname, c.oid, c.relkind::text, c.relname, c.reloptions, c.relispopulated, \
           pg_catalog.pg_get_viewdef(c.oid, true) AS definition, \
           pg_catalog.obj_description(c.oid, 'pg_class') AS comment \
    FROM pg_catalog.pg_class c \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    WHERE c.relkind IN ('v', 'm') \
      AND n.nspname = ANY($1) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = c.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname";

/// See this module's own doc, "Extension exclusion" (no filter of its
/// own; a secondary detail query joined onto [`VIEWS_QUERY`]'s own
/// already-filtered oid set).
const VIEW_COLUMNS_QUERY: &str = "\
    SELECT c.oid, a.attnum, a.attname, \
           pg_catalog.format_type(a.atttypid, a.atttypmod) AS data_type, \
           pg_catalog.col_description(c.oid, a.attnum) AS comment \
    FROM pg_catalog.pg_class c \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid \
    WHERE c.relkind IN ('v', 'm') \
      AND n.nspname = ANY($1) \
      AND a.attnum > 0 \
      AND NOT a.attisdropped \
    ORDER BY n.nspname, c.relname, a.attnum";

/// See this module's own doc, "View dependencies", for the full
/// derivation and live-verified result set.
const VIEW_DEPENDENCIES_QUERY: &str = "\
    SELECT DISTINCT vc.oid AS view_oid, dn.nspname AS dep_schema, tc.relname AS dep_name \
    FROM pg_catalog.pg_rewrite r \
    JOIN pg_catalog.pg_class vc ON vc.oid = r.ev_class \
    JOIN pg_catalog.pg_namespace vn ON vn.oid = vc.relnamespace \
    JOIN pg_catalog.pg_depend d \
      ON d.objid = r.oid AND d.classid = 'pg_catalog.pg_rewrite'::regclass \
    JOIN pg_catalog.pg_class tc ON tc.oid = d.refobjid \
    JOIN pg_catalog.pg_namespace dn ON dn.oid = tc.relnamespace \
    WHERE r.rulename = '_RETURN' \
      AND vn.nspname = ANY($1) \
      AND vc.relkind IN ('v', 'm') \
      AND d.refclassid = 'pg_catalog.pg_class'::regclass \
      AND d.deptype = 'n' \
      AND tc.relkind IN ('r', 'p', 'v', 'm') \
      AND d.refobjid <> vc.oid \
    ORDER BY vc.oid, dn.nspname, tc.relname";

/// See this module's own doc, "Materialized view indexes", for why this
/// is a fresh query rather than a reuse of
/// `super::constraints_and_indexes`'s own. PostgreSQL 15+ variant: reads
/// `indnullsnotdistinct` directly -- same version split
/// `super::constraints_and_indexes::INDEXES_QUERY_V15_PLUS` needs, for
/// the identical reason (the catalog column does not exist on PG14).
const MATVIEW_INDEXES_QUERY_V15_PLUS: &str = "\
    SELECT n.nspname, tc.oid AS matview_oid, tc.relname AS matview_name, \
           i.indexrelid AS index_oid, ic.relname AS index_name, \
           i.indisunique, i.indnullsnotdistinct, am.amname AS method, \
           pg_catalog.pg_get_expr(i.indpred, i.indrelid, true) AS predicate, \
           pg_catalog.pg_get_expr(i.indexprs, i.indrelid) AS expressions \
    FROM pg_catalog.pg_index i \
    JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
    JOIN pg_catalog.pg_class tc ON tc.oid = i.indrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = tc.relnamespace \
    JOIN pg_catalog.pg_am am ON am.oid = ic.relam \
    WHERE n.nspname = ANY($1) \
      AND tc.relkind = 'm' \
    ORDER BY n.nspname, tc.relname, i.indexrelid";

/// Same as [`MATVIEW_INDEXES_QUERY_V15_PLUS`], for a PG14 server:
/// substitutes a literal `false` for `indnullsnotdistinct`, matching
/// `super::constraints_and_indexes::INDEXES_QUERY_V14`'s own reasoning.
const MATVIEW_INDEXES_QUERY_V14: &str = "\
    SELECT n.nspname, tc.oid AS matview_oid, tc.relname AS matview_name, \
           i.indexrelid AS index_oid, ic.relname AS index_name, \
           i.indisunique, false AS indnullsnotdistinct, am.amname AS method, \
           pg_catalog.pg_get_expr(i.indpred, i.indrelid, true) AS predicate, \
           pg_catalog.pg_get_expr(i.indexprs, i.indrelid) AS expressions \
    FROM pg_catalog.pg_index i \
    JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
    JOIN pg_catalog.pg_class tc ON tc.oid = i.indrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = tc.relnamespace \
    JOIN pg_catalog.pg_am am ON am.oid = ic.relam \
    WHERE n.nspname = ANY($1) \
      AND tc.relkind = 'm' \
    ORDER BY n.nspname, tc.relname, i.indexrelid";

/// Same shape and derivation as
/// `super::constraints_and_indexes::INDEX_COLUMNS_QUERY`, scoped to
/// `tc.relkind = 'm'` (module doc above).
const MATVIEW_INDEX_COLUMNS_QUERY: &str = "\
    SELECT i.indexrelid AS index_oid, k.ord::int4 AS position, k.attnum::int4 AS base_attnum, \
           (i.indnkeyatts >= k.ord) AS is_key_column, ia.attname AS index_attname, \
           oc.opcname, oc.opcdefault, \
           (SELECT co.collname FROM pg_catalog.pg_collation co, pg_catalog.pg_type ty \
            WHERE co.oid = ia.attcollation AND ty.oid = ia.atttypid \
              AND ia.attcollation <> ty.typcollation) AS collation, \
           ia.attoptions, i.indoption[k.ord - 1]::int4 AS indoption_bits \
    FROM pg_catalog.pg_index i \
    JOIN pg_catalog.pg_class tc ON tc.oid = i.indrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = tc.relnamespace \
    CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY AS k(attnum, ord) \
    JOIN pg_catalog.pg_attribute ia ON ia.attrelid = i.indexrelid AND ia.attnum = k.ord \
    LEFT JOIN pg_catalog.pg_opclass oc ON oc.oid = i.indclass[k.ord - 1] \
    WHERE n.nspname = ANY($1) \
      AND tc.relkind = 'm' \
    ORDER BY i.indexrelid, k.ord";

struct ViewRow {
    schema_name: String,
    oid: u32,
    relkind: String,
    name: String,
    reloptions: Option<Vec<String>>,
    populated: bool,
    definition: String,
    comment: Option<String>,
}

struct ViewColumnRow {
    oid: u32,
    name: String,
    data_type: String,
    comment: Option<String>,
}

struct DependencyRow {
    view_oid: u32,
    dep_schema: String,
    dep_name: String,
}

struct IndexRow {
    matview_oid: u32,
    index_oid: u32,
    index_name: String,
    is_unique: bool,
    nulls_not_distinct: bool,
    method: String,
    predicate: Option<String>,
    expressions: Option<String>,
}

struct IndexColumnRow {
    index_oid: u32,
    base_attnum: i32,
    is_key_column: bool,
    index_attname: String,
    opclass_name: Option<String>,
    opclass_is_default: Option<bool>,
    collation: Option<String>,
    attoptions: Option<Vec<String>>,
    indoption_bits: Option<i32>,
}

/// [`discover`]'s success payload: `views`/`materialized_views`, matching
/// `pg_schema_core::reverse_engineering::ExtractedSchema`'s own field
/// names for the two arrays this task feeds -- named fields over a bare
/// tuple, per clippy's `type_complexity` guard
/// (`super::constraints_and_indexes`'s own `ConstraintsByTable`/
/// `IndexesByTable` comment states the same rationale).
pub struct ViewsAndMaterializedViews {
    pub views: Vec<(ObjectName, View)>,
    pub materialized_views: Vec<(ObjectName, MaterializedView)>,
}

fn select_matview_indexes_query(catalog_version: CatalogVersion) -> &'static str {
    if catalog_version >= CatalogVersion::V15 {
        MATVIEW_INDEXES_QUERY_V15_PLUS
    } else {
        MATVIEW_INDEXES_QUERY_V14
    }
}

/// Runs every query this module owns against `client`, scoped to
/// `schemas` and version-gated by `catalog_version` (matview indexes
/// only, module doc above), and assembles the result via
/// [`to_views_and_materialized_views`]. Connection failures on any query
/// are reported uniformly as [`IntrospectionFailure::ConnectionLost`],
/// mirroring every other `discover` in this crate.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
    catalog_version: CatalogVersion,
) -> Result<ViewsAndMaterializedViews, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let view_rows: Vec<ViewRow> =
        match query_retry::query_with_retry(client, VIEWS_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| ViewRow {
                    schema_name: row.get(0),
                    oid: row.get(1),
                    relkind: row.get(2),
                    name: row.get(3),
                    reloptions: row.get(4),
                    populated: row.get(5),
                    definition: row.get(6),
                    comment: row.get(7),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "view discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let column_rows: Vec<ViewColumnRow> =
        match query_retry::query_with_retry(client, VIEW_COLUMNS_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| ViewColumnRow {
                    oid: row.get(0),
                    name: row.get(2),
                    data_type: row.get(3),
                    comment: row.get(4),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "view column discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let dependency_rows: Vec<DependencyRow> = match query_retry::query_with_retry(
        client,
        VIEW_DEPENDENCIES_QUERY,
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => rows
            .into_iter()
            .map(|row| DependencyRow {
                view_oid: row.get(0),
                dep_schema: row.get(1),
                dep_name: row.get(2),
            })
            .collect(),
        Err(source) => {
            tracing::warn!(%source, "view dependency discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let index_rows: Vec<IndexRow> = match query_retry::query_with_retry(
        client,
        select_matview_indexes_query(catalog_version),
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => rows
            .into_iter()
            .map(|row| IndexRow {
                matview_oid: row.get(1),
                index_oid: row.get(3),
                index_name: row.get(4),
                is_unique: row.get(5),
                nulls_not_distinct: row.get(6),
                method: row.get(7),
                predicate: row.get(8),
                expressions: row.get(9),
            })
            .collect(),
        Err(source) => {
            tracing::warn!(%source, "materialized view index discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let index_column_rows: Vec<IndexColumnRow> =
        match query_retry::query_with_retry(client, MATVIEW_INDEX_COLUMNS_QUERY, &[&schema_names])
            .await
        {
            Ok(rows) => rows
                .into_iter()
                .map(|row| IndexColumnRow {
                    index_oid: row.get(0),
                    base_attnum: row.get(2),
                    is_key_column: row.get(3),
                    index_attname: row.get(4),
                    opclass_name: row.get(5),
                    opclass_is_default: row.get(6),
                    collation: row.get(7),
                    attoptions: row.get(8),
                    indoption_bits: row.get(9),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "materialized view index column discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let result = to_views_and_materialized_views(
        view_rows,
        column_rows,
        dependency_rows,
        index_rows,
        index_column_rows,
    );
    tracing::info!(
        view_count = result.views.len(),
        materialized_view_count = result.materialized_views.len(),
        "view discovery succeeded"
    );
    Ok(result)
}

/// Reads a `"key=value"`-shaped `reloptions` entry's own boolean value
/// text for `key` -- `false` when the key is absent (PostgreSQL's own
/// default for both `security_barrier`/`security_invoker`), but *also*
/// correctly `false` when the key is present with an explicit
/// `"...=false"` value (module doc above, the live-caught "explicit
/// false" case) rather than treating mere presence as `true`.
fn reloption_flag(entries: &[String], key: &str) -> bool {
    entries
        .iter()
        .filter_map(|entry| entry.split_once('='))
        .find(|(entry_key, _)| *entry_key == key)
        .map(|(_, value)| value == "true")
        .unwrap_or(false)
}

/// Reads `reloptions`' own `check_option` entry, if any (module doc
/// above). An unrecognized value (never observed live -- PostgreSQL's
/// grammar only ever writes `local`/`cascaded`) is treated as absent,
/// with a warning, rather than panicking.
fn to_check_option(entries: &[String]) -> Option<CheckOption> {
    let value = entries
        .iter()
        .filter_map(|entry| entry.split_once('='))
        .find(|(key, _)| *key == "check_option")
        .map(|(_, value)| value)?;
    match value {
        "local" => Some(CheckOption::Local),
        "cascaded" => Some(CheckOption::Cascaded),
        other => {
            tracing::warn!(
                value = %other,
                "view discovery found an unrecognized check_option reloption value; reporting \
                 no check option"
            );
            None
        }
    }
}

fn group_by_oid<T>(rows: Vec<T>, oid_of: impl Fn(&T) -> u32) -> HashMap<u32, Vec<T>> {
    let mut grouped: HashMap<u32, Vec<T>> = HashMap::new();
    for row in rows {
        grouped.entry(oid_of(&row)).or_default().push(row);
    }
    grouped
}

fn to_view_column(row: &ViewColumnRow) -> Option<ViewColumn> {
    let name = match ObjectName::new(row.name.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                attname = %row.name,
                oid = row.oid,
                "view discovery skipped a column whose name is blank once trimmed"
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
                "view discovery skipped a column whose data type is blank once trimmed"
            );
            return None;
        }
    };
    Some(ViewColumn::new(name, data_type, row.comment.clone()))
}

fn to_dependency(row: &DependencyRow) -> Option<Reference> {
    let qualified_name = format!("{}.{}", row.dep_schema, row.dep_name);
    match Reference::new(qualified_name, false) {
        Ok(reference) => Some(reference),
        Err(_) => {
            tracing::warn!(
                view_oid = row.view_oid,
                dep_schema = %row.dep_schema,
                dep_name = %row.dep_name,
                "view discovery skipped a dependency whose qualified name is blank once trimmed"
            );
            None
        }
    }
}

/// Decodes `pg_index.indoption[i]`'s two bits -- same derivation as
/// `super::constraints_and_indexes::decode_indoption`, independently
/// re-derived here (module doc above, "Materialized view indexes").
fn decode_indoption(bits: Option<i32>) -> (Option<SortOrder>, Option<NullsOrder>) {
    match bits {
        None => (None, None),
        Some(bits) => {
            let desc = bits & 1 != 0;
            let nulls_first = bits & 2 != 0;
            (
                Some(if desc {
                    SortOrder::Desc
                } else {
                    SortOrder::Asc
                }),
                Some(if nulls_first {
                    NullsOrder::First
                } else {
                    NullsOrder::Last
                }),
            )
        }
    }
}

/// Same derivation as
/// `super::constraints_and_indexes::parse_operator_class_parameters`.
fn parse_operator_class_parameters(raw: Option<&[String]>) -> BTreeMap<String, String> {
    raw.unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn key_column_rows(rows: &[IndexColumnRow]) -> impl Iterator<Item = &IndexColumnRow> {
    rows.iter().filter(|row| row.is_key_column)
}

fn include_columns(rows: &[IndexColumnRow]) -> Vec<String> {
    rows.iter()
        .filter(|row| !row.is_key_column)
        .map(|row| row.index_attname.clone())
        .collect()
}

fn to_index_column(row: &IndexColumnRow, method: &str, expression: Option<String>) -> IndexColumn {
    let target = if row.base_attnum == 0 {
        match expression {
            Some(expression) => ColumnOrExpression::Expression(expression),
            None => {
                tracing::warn!(
                    index_oid = row.index_oid,
                    "materialized view index column discovery found an expression position \
                     with no matching expression text; reporting an empty expression"
                );
                ColumnOrExpression::Expression(String::new())
            }
        }
    } else {
        ColumnOrExpression::Column(row.index_attname.clone())
    };
    let operator_class = match row.opclass_is_default {
        Some(false) => row.opclass_name.clone().map(|name| {
            OperatorClass::new(
                name,
                parse_operator_class_parameters(row.attoptions.as_deref()),
            )
        }),
        _ => None,
    };
    let (sort_order, nulls_order) = if method == "btree" {
        decode_indoption(row.indoption_bits)
    } else {
        (None, None)
    };
    IndexColumn::new(
        target,
        operator_class,
        sort_order,
        nulls_order,
        row.collation.clone(),
    )
}

fn build_index_columns(
    rows: &[IndexColumnRow],
    method: &str,
    expressions_text: Option<&str>,
) -> Vec<IndexColumn> {
    let mut expressions = expressions_text
        .map(split_top_level_commas)
        .unwrap_or_default()
        .into_iter();
    key_column_rows(rows)
        .map(|row| {
            let expression = if row.base_attnum == 0 {
                expressions.next()
            } else {
                None
            };
            to_index_column(row, method, expression)
        })
        .collect()
}

fn to_matview_index(row: &IndexRow, columns: &[IndexColumnRow]) -> Option<Index> {
    let name = match ObjectName::new(row.index_name.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                index_oid = row.index_oid,
                "materialized view index discovery skipped a row whose name is blank once \
                 trimmed"
            );
            return None;
        }
    };
    let method = match AccessMethod::new(row.method.clone()) {
        Ok(method) => method,
        Err(_) => {
            tracing::warn!(
                index_oid = row.index_oid,
                "materialized view index discovery skipped a row whose access method is blank \
                 once trimmed"
            );
            return None;
        }
    };
    let id = EntityId::new(format!("idx_{}", row.index_oid))
        .expect("a non-blank prefix plus a formatted u32 oid is never blank");
    Some(Index::new(
        id,
        name,
        row.is_unique,
        method,
        build_index_columns(columns, &row.method, row.expressions.as_deref()),
        include_columns(columns),
        row.nulls_not_distinct,
        row.predicate.clone(),
    ))
}

/// Assembles every fetched row into `(schema, View)`/`(schema,
/// MaterializedView)` pairs, splitting each [`ViewRow`] by its own
/// `relkind` (module doc above, "One pair of queries builds both entity
/// kinds"). A row whose `schema_name`/`name` fails validation is skipped
/// with a warning, matching every other `to_*` function in this crate
/// (`schemas::to_schema_names`'s own precedent) rather than failing the
/// whole operation over one malformed row.
fn to_views_and_materialized_views(
    view_rows: Vec<ViewRow>,
    column_rows: Vec<ViewColumnRow>,
    dependency_rows: Vec<DependencyRow>,
    index_rows: Vec<IndexRow>,
    index_column_rows: Vec<IndexColumnRow>,
) -> ViewsAndMaterializedViews {
    let columns_by_oid = group_by_oid(column_rows, |row| row.oid);
    let dependencies_by_oid = group_by_oid(dependency_rows, |row| row.view_oid);
    let index_columns_by_index_oid = group_by_oid(index_column_rows, |row| row.index_oid);
    let index_rows_by_matview_oid = group_by_oid(index_rows, |row| row.matview_oid);

    let mut views = Vec::new();
    let mut materialized_views = Vec::new();

    for row in view_rows {
        let schema = match ObjectName::new(row.schema_name.clone()) {
            Ok(schema) => schema,
            Err(_) => {
                tracing::warn!(
                    nspname = %row.schema_name,
                    oid = row.oid,
                    "view discovery skipped a row whose schema name is blank once trimmed"
                );
                continue;
            }
        };
        let name = match ObjectName::new(row.name.clone()) {
            Ok(name) => name,
            Err(_) => {
                tracing::warn!(
                    relname = %row.name,
                    oid = row.oid,
                    "view discovery skipped a row whose name is blank once trimmed"
                );
                continue;
            }
        };
        let definition = match Definition::new(row.definition.clone()) {
            Ok(definition) => definition,
            Err(_) => {
                tracing::warn!(
                    oid = row.oid,
                    "view discovery skipped a row whose definition is blank once trimmed"
                );
                continue;
            }
        };
        let columns: Vec<ViewColumn> = columns_by_oid
            .get(&row.oid)
            .map(|rows| rows.iter().filter_map(to_view_column).collect())
            .unwrap_or_default();
        let dependencies: Vec<Reference> = dependencies_by_oid
            .get(&row.oid)
            .map(|rows| rows.iter().filter_map(to_dependency).collect())
            .unwrap_or_default();
        let reloptions = row.reloptions.clone().unwrap_or_default();

        if row.relkind == "m" {
            let id = EntityId::new(format!("mvw_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            let indexes: Vec<Index> = index_rows_by_matview_oid
                .get(&row.oid)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|index_row| {
                            let columns = index_columns_by_index_oid
                                .get(&index_row.index_oid)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            to_matview_index(index_row, columns)
                        })
                        .collect()
                })
                .unwrap_or_default();
            materialized_views.push((
                schema,
                MaterializedView::new(
                    id,
                    name,
                    columns,
                    definition,
                    dependencies,
                    row.populated,
                    indexes,
                    row.comment.clone(),
                ),
            ));
        } else {
            let id = EntityId::new(format!("vw_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            views.push((
                schema,
                View::new(
                    id,
                    name,
                    columns,
                    definition,
                    dependencies,
                    to_check_option(&reloptions),
                    reloption_flag(&reloptions, "security_barrier"),
                    reloption_flag(&reloptions, "security_invoker"),
                    row.comment.clone(),
                ),
            ));
        }
    }

    ViewsAndMaterializedViews {
        views,
        materialized_views,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view_row(schema: &str, oid: u32, relkind: &str, name: &str) -> ViewRow {
        ViewRow {
            schema_name: schema.to_string(),
            oid,
            relkind: relkind.to_string(),
            name: name.to_string(),
            reloptions: None,
            populated: true,
            definition: "SELECT 1".to_string(),
            comment: None,
        }
    }

    #[test]
    fn splits_a_view_row_from_a_materialized_view_row_by_relkind() {
        let result = to_views_and_materialized_views(
            vec![
                view_row("sales", 1, "v", "v1"),
                view_row("inventory", 2, "m", "mv1"),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        assert_eq!(result.views.len(), 1);
        assert_eq!(result.views[0].1.name().as_str(), "v1");
        assert_eq!(result.materialized_views.len(), 1);
        assert_eq!(result.materialized_views[0].1.name().as_str(), "mv1");
    }

    #[test]
    fn mints_the_documented_id_prefix_for_each_entity_kind() {
        let result = to_views_and_materialized_views(
            vec![
                view_row("sales", 42, "v", "v1"),
                view_row("sales", 43, "m", "mv1"),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        assert_eq!(result.views[0].1.id().as_str(), "vw_42");
        assert_eq!(result.materialized_views[0].1.id().as_str(), "mvw_43");
    }

    #[test]
    fn attaches_columns_in_query_order_and_only_to_the_matching_oid() {
        let columns = vec![
            ViewColumnRow {
                oid: 1,
                name: "a".to_string(),
                data_type: "int".to_string(),
                comment: None,
            },
            ViewColumnRow {
                oid: 1,
                name: "b".to_string(),
                data_type: "text".to_string(),
                comment: None,
            },
            ViewColumnRow {
                oid: 2,
                name: "z".to_string(),
                data_type: "int".to_string(),
                comment: None,
            },
        ];
        let result = to_views_and_materialized_views(
            vec![view_row("sales", 1, "v", "v1")],
            columns,
            vec![],
            vec![],
            vec![],
        );
        let names: Vec<&str> = result.views[0]
            .1
            .columns()
            .iter()
            .map(|c| c.name().as_str())
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn attaches_dependencies_as_internal_references() {
        let dependencies = vec![DependencyRow {
            view_oid: 1,
            dep_schema: "sales".to_string(),
            dep_name: "customers".to_string(),
        }];
        let result = to_views_and_materialized_views(
            vec![view_row("sales", 1, "v", "v1")],
            vec![],
            dependencies,
            vec![],
            vec![],
        );
        let reference = &result.views[0].1.dependencies()[0];
        assert_eq!(reference.qualified_name(), "sales.customers");
        assert!(!reference.external());
    }

    #[test]
    fn a_matview_carries_its_own_index_but_never_a_view_does() {
        let index_rows = vec![IndexRow {
            matview_oid: 2,
            index_oid: 99,
            index_name: "mv1_pk".to_string(),
            is_unique: true,
            nulls_not_distinct: false,
            method: "btree".to_string(),
            predicate: None,
            expressions: None,
        }];
        let index_columns = vec![IndexColumnRow {
            index_oid: 99,
            base_attnum: 1,
            is_key_column: true,
            index_attname: "id".to_string(),
            opclass_name: None,
            opclass_is_default: Some(true),
            collation: None,
            attoptions: None,
            indoption_bits: Some(0),
        }];
        let result = to_views_and_materialized_views(
            vec![view_row("sales", 2, "m", "mv1")],
            vec![],
            vec![],
            index_rows,
            index_columns,
        );
        assert_eq!(result.materialized_views[0].1.indexes().len(), 1);
        assert_eq!(
            result.materialized_views[0].1.indexes()[0].name().as_str(),
            "mv1_pk"
        );
    }

    #[test]
    fn skips_a_row_whose_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let result = to_views_and_materialized_views(
            vec![
                view_row("sales", 1, "v", "   "),
                view_row("sales", 2, "v", "v2"),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        assert_eq!(result.views.len(), 1);
        assert_eq!(result.views[0].1.name().as_str(), "v2");
    }

    // -- reloption_flag / to_check_option --

    #[test]
    fn reloption_flag_is_false_when_the_key_is_absent() {
        assert!(!reloption_flag(&[], "security_barrier"));
    }

    #[test]
    fn reloption_flag_is_true_when_explicitly_set() {
        let entries = vec!["security_barrier=true".to_string()];
        assert!(reloption_flag(&entries, "security_barrier"));
    }

    #[test]
    fn reloption_flag_is_false_when_explicitly_reset_to_false() {
        // Live-caught case (module doc above): ALTER VIEW ... SET
        // (security_barrier = false) still writes a real entry, distinct
        // from mere absence -- both must read false, but only one of them
        // is because the key genuinely is not present.
        let entries = vec!["security_barrier=false".to_string()];
        assert!(!reloption_flag(&entries, "security_barrier"));
    }

    #[test]
    fn reloption_flag_reads_the_correct_key_among_several() {
        let entries = vec![
            "security_barrier=false".to_string(),
            "security_invoker=true".to_string(),
        ];
        assert!(!reloption_flag(&entries, "security_barrier"));
        assert!(reloption_flag(&entries, "security_invoker"));
    }

    #[test]
    fn to_check_option_reads_local() {
        let entries = vec!["check_option=local".to_string()];
        assert_eq!(to_check_option(&entries), Some(CheckOption::Local));
    }

    #[test]
    fn to_check_option_reads_cascaded() {
        let entries = vec!["check_option=cascaded".to_string()];
        assert_eq!(to_check_option(&entries), Some(CheckOption::Cascaded));
    }

    #[test]
    fn to_check_option_is_none_when_absent() {
        assert_eq!(to_check_option(&[]), None);
    }

    // -- decode_indoption --

    #[test]
    fn decode_indoption_of_none_is_no_ordering() {
        assert_eq!(decode_indoption(None), (None, None));
    }

    #[test]
    fn decode_indoption_decodes_ascending_nulls_last_the_btree_default() {
        assert_eq!(
            decode_indoption(Some(0)),
            (Some(SortOrder::Asc), Some(NullsOrder::Last))
        );
    }

    #[test]
    fn decode_indoption_decodes_descending_nulls_first() {
        assert_eq!(
            decode_indoption(Some(0b11)),
            (Some(SortOrder::Desc), Some(NullsOrder::First))
        );
    }
}
