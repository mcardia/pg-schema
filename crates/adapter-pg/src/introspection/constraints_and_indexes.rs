//! Constraint and index introspection (task 12,
//! `specs/reverse-engineering/tasks.md:21`): reads every primary key,
//! unique, foreign key, check, and exclusion constraint, plus every
//! standalone index (ordinary, partial, expression, operator-class,
//! `INCLUDE`), across a selection of schemas -- then rebuilds each
//! `(ObjectName, Table)` task 11's [`super::tables`] produced, folding
//! the results in ([`fold_constraints_and_indexes`]).
//!
//! ## Rebuilding `Table`, the established pattern
//!
//! [`super::tables`]'s own module doc names `constraints`/`indexes`/
//! `triggers`/`rls_policies` as "an intentionally incomplete `Table`, not
//! a design gap": that task passed empty `Vec`s for all four and named
//! this task (and task 14) as the ones expected to "rebuild each `Table`
//! the same way, once it has constraint/index/trigger/policy rows of its
//! own to fold in" -- citing
//! `pg_schema_core`'s shared entity rebuild (`model::reference_rewrite`'s
//! `rewrite_table_references`, which the import orchestrator of task 7
//! drives) as the established
//! precedent for rebuilding a whole immutable `Table` from its own public
//! constructor and accessors rather than mutating in place, since
//! neither `Table` nor `Constraint` exposes a setter. [`discover`] does
//! exactly that: it takes [`super::tables::discover`]'s own output by
//! value and returns a freshly rebuilt `Vec<(ObjectName, Table)>` --
//! `triggers`/`rls_policies` stay empty `Vec`s here too (task 14's own
//! scope), cloned through unchanged; only `constraints`/`indexes` are
//! replaced. Matching by `(schema name, table name)` string pairs rather
//! than by table oid: `Table`'s own `EntityId` (`tbl_<oid>`,
//! [`super::tables`]'s doc) has no public accessor back to the raw `u32`
//! oid it was minted from -- parsing it back out of the id string would
//! be fragile string-matching against another module's own internal
//! convention, whereas `(schema, name)` is already the exact pairing
//! [`super::tables::discover`]'s own return type carries and this
//! module's own queries also read directly off `pg_namespace`/`pg_class`
//! (no extra query needed to build the lookup key).
//!
//! ## Structural `pg_constraint`/`pg_index` reads over deparsed-text
//! parsing, except for `CHECK`
//!
//! ADR-008 names `pg_dump`'s own queries as the correctness reference,
//! but `pg_dump` never needs *decomposed* fields the way this crate's
//! model does (`onDelete`/`onUpdate`/`matchType`/`columns`/
//! `referencedColumns`/... as independently typed fields, not one opaque
//! DDL string) -- it just re-emits `pg_get_constraintdef(oid, true)`
//! verbatim after `ADD CONSTRAINT <name> `. Parsing that deparsed text
//! back apart into structured fields would be re-deriving grammar
//! PostgreSQL itself never promises to keep textually stable. This
//! module instead reads the *structural* `pg_constraint` columns
//! directly wherever one exists 1:1 with a model field --
//! `conkey`/`confkey`/`confrelid`/`confupdtype`/`confdeltype`/
//! `confmatchtype`/`confdelsetcols`/`condeferrable`/`condeferred`/
//! `convalidated` -- confirmed live (this task's own probe session
//! against a disposable schema, mirroring every constraint kind
//! `fixtures/acme.sql` itself exercises plus every one of the eight
//! catalog-fidelity gaps below) to carry every field `primaryKey`/
//! `unique`/`foreignKey`/`exclusion` need, with no text parsing at all.
//! `CHECK` is the one kind with no structural column carrying its own
//! predicate text (`conbin`'s tree form has no direct column-to-field
//! mapping), so it alone reuses [`super::domain_types`]'s own
//! `pg_get_constraintdef(oid, true)` +
//! [`super::paren_text::unwrap_after_prefix`] technique verbatim -- the
//! task brief's own instruction to reuse, not reinvent, the shared
//! `paren_text` helper.
//!
//! ## `PrimaryKey`/`Unique`/`Exclusion`'s own backing index, read once,
//! shared with standalone indexes
//!
//! A primary key, unique, or exclusion constraint is backed by an
//! ordinary `pg_index` row (`pg_constraint.conindid`) carrying its
//! `INCLUDE` columns, `NULLS NOT DISTINCT` flag, and (for exclusion) its
//! own key-column decomposition -- the identical machinery a standalone
//! index (`Table.indexes`, "One object, one place" -- model-files.md's
//! Modeling conventions) needs for its own `columns`/`include`. This
//! module reads every `pg_index` row for the selection exactly once
//! ([`INDEXES_QUERY_V14`]/[`INDEXES_QUERY_V15_PLUS`] plus
//! [`INDEX_COLUMNS_QUERY`]) and only *afterward* splits the results: an
//! index whose oid is some `p`/`u`/`x` constraint's own `conindid` folds
//! into that constraint ([`to_primary_key_kind`]/[`to_unique_kind`]/
//! [`to_exclusion_kind`], via [`include_columns`]/
//! [`build_exclusion_elements`]); every other index becomes a standalone
//! [`Index`] ([`to_standalone_index`], via [`build_index_columns`]).
//! [`resolve_column_entry`] is the one shared per-column resolver both
//! paths call -- an index column and an exclusion element carry the
//! identical target/operator-class/sort-order/nulls-order/collation
//! shape (`crate::model::index`'s and `crate::model::constraint`'s own
//! module docs both say so), differing only in that an exclusion element
//! also carries its own `operator` ([`build_exclusion_elements`] zips
//! that in from [`EXCLUSION_OPERATORS_QUERY`], matched by ordinal
//! position -- confirmed live, `pg_constraint.conexclop` has exactly
//! `indnkeyatts` entries, one per key column, in the same order
//! `pg_index.indkey`'s own key positions do).
//!
//! **A foreign key's own `conindid` is a different fact entirely** --
//! confirmed live: it names the *referenced* table's own supporting
//! unique/primary-key index (the one the foreign key depends on for
//! referential integrity), not a backing index of the foreign key's own.
//! [`assemble`] only ever reads `conindid` off a `p`/`u`/`x` row for this
//! reason; a foreign key's own local/referenced column lists come from
//! `conkey`/`confkey` directly, never from any index.
//!
//! ## Per-index-column resolution: what each field's own "is this
//! explicit" check actually is
//!
//! Every field on [`crate::model::IndexColumn`]/
//! [`crate::model::ExclusionElement`] beyond the bare target is "explicit
//! override, or `None`" -- confirmed live (this task's own probe) exactly
//! how `pg_get_indexdef`'s own deparser itself decides each one, so
//! [`resolve_column_entry`] mirrors that decision structurally rather
//! than guessing:
//!
//! - **Operator class**: `pg_index.indclass[i]` always resolves to
//!   *some* opclass row, even when the user gave none explicitly --
//!   PostgreSQL substitutes the type's own default class. That row's own
//!   `pg_opclass.opcdefault` flag is what tells the two apart: `true`
//!   means no explicit class was given (report `None`); `false` means
//!   one was (report `Some`). Confirmed live: `text_pattern_ops` on a
//!   `text` column reads `opcdefault = false`; the same column's own
//!   plain `text_ops` (chosen automatically when no class is named)
//!   reads `opcdefault = true`.
//! - **Collation**: compare `pg_attribute.attcollation` (read off the
//!   *index relation's own* attribute row for that position, which
//!   already equals `pg_index.indcollation[i]`) against
//!   `pg_type.typcollation` of that same position's own result type --
//!   the identical `(a.attcollation, ty.typcollation)` idiom
//!   [`super::tables`]'s `COLUMNS_QUERY`/[`super::domain_types`]'s
//!   `DOMAIN_TYPES_QUERY` already use for the same "is this an override"
//!   question, reused verbatim against the index relation instead of a
//!   table/domain. **Confirmed live, and load-bearing**: a column
//!   declared with its own non-default collation (`b text COLLATE "C"`),
//!   indexed with *no* `COLLATE` clause at all in the `CREATE INDEX`
//!   statement (`CREATE INDEX ... (b)`), still reads back
//!   `attcollation = "C"` on that index position -- `pg_get_indexdef`
//!   renders a `COLLATE "C"` clause for it regardless, and this module's
//!   query reports `Some("C")` for exactly the same reason, matching
//!   `crate::model::index`'s own module doc verbatim
//!   ("independent of the underlying column's own collation ...
//!   regardless of what the column itself is declared with").
//! - **Sort/nulls order**: `pg_index.indoption[i]`'s own two bits (`0x1`
//!   = `DESC`, `0x2` = `NULLS FIRST`) are decoded
//!   ([`decode_indoption`]) only when the index's own access method is
//!   `"btree"` -- confirmed live and matching model-files.md's Index
//!   section verbatim ("`null` for an access method that doesn't support
//!   ordering, e.g. `gin`/`gist`/`hash`"): only `btree` accepts
//!   `ASC`/`DESC`/`NULLS FIRST`/`NULLS LAST` syntax in `CREATE INDEX` at
//!   all. Unlike operator class/collation, this is reported for *every*
//!   `btree` column regardless of whether the clause was written
//!   explicitly -- model-files.md's own worked example
//!   (`employees_last_name_pattern_idx`) reports `"sortOrder": "asc"`
//!   for a column with no explicit `ASC` in its DDL, the implicit
//!   default made concrete, not omitted.
//! - **Operator-class parameters** (PG 13+): the index relation's own
//!   `pg_attribute.attoptions` at that position (`{siglen=32}`-shaped
//!   text array) -- [`parse_operator_class_parameters`] splits each
//!   `key=value` entry into the flat map
//!   [`crate::model::OperatorClass::parameters`] expects, the identical
//!   catalog fact `crate::model::index`'s/`crate::model::constraint`'s
//!   own module docs already cite.
//!
//! ## `NOT VALID`: only `ALTER TABLE ... ADD CONSTRAINT`, confirmed live
//!
//! `pg_constraint.convalidated` (`notValid = !convalidated`) is read
//! directly off the row for `foreignKey`/`check` -- no text parsing. This
//! task's own probe additionally confirmed the precondition
//! `crate::model::constraint`'s own gap-1 finding assumes: `ALTER TABLE
//! ... ADD CONSTRAINT ... NOT VALID` against an already-populated table
//! reads back `convalidated = false`, exactly as documented there; a
//! `NOT VALID` clause written inline inside `CREATE TABLE` itself (a
//! syntactically legal but practically unusual spelling, since a brand
//! new table has no rows to skip validating) is silently upgraded to
//! `convalidated = true` by PostgreSQL -- confirmed live, not assumed.
//! `fixtures/acme.sql`'s own `customers_credit_limit_cap` uses the first,
//! realistic spelling (`ALTER TABLE ... ADD CONSTRAINT ... NOT VALID`),
//! which is what this task's own integration coverage targets.
//!
//! ## Partition-clone constraint rows: filtered from `Constraint`
//! materialization, but still counted toward backing-index exclusion
//!
//! `CONSTRAINTS_QUERY` has no `relkind` restriction narrow enough to
//! exclude partitions, and deliberately so -- `pg_constraint` itself
//! carries two distinct kinds of row PostgreSQL creates around
//! partitioning, both confirmed live against `fixtures/acme.sql`'s own
//! `sales.orders` (`PARTITION BY RANGE`, partitions `orders_2024`/
//! `orders_2025`/`orders_default`):
//!
//! - **A constraint declared on a partitioned table** (e.g. `orders`'s
//!   own primary key) gets one real, top-level row
//!   (`con.conparentid = 0`) plus one internal clone row per partition
//!   (`con.conparentid` = the real row's own oid, `con.conrelid` = that
//!   *partition's own* oid) -- PostgreSQL's own mechanism for enforcing
//!   the constraint independently on each partition. Confirmed live:
//!   `orders_2024` itself carries its own `pg_constraint` rows for
//!   `orders_2024_pkey` and `orders_customer_id_fkey`, both clones
//!   (`conparentid <> 0`) of `orders`'s own real rows -- `orders_2024`
//!   declares neither constraint itself.
//! - **A foreign key that references a partitioned table** (e.g.
//!   `order_items`'s own composite foreign key to `orders`) gets the
//!   identical treatment from the other side: one real row plus one
//!   clone per partition, all sharing the *referencing* table's own
//!   `conrelid` (`order_items`) but each clone's own `confrelid` naming
//!   a different individual partition instead of the logical parent.
//!   Confirmed live: `order_items` carries five `contype = 'f'` rows for
//!   its own two real foreign keys, three of which are
//!   `orders_2024`/`orders_2025`/`orders_default`-targeting clones of the
//!   one real `orders`-targeting row.
//!
//! Neither shape is a real, independent declaration -- only
//! `conparentid = 0` is. [`assemble`] filters every other row out of
//! `constraints_by_table` entirely (never reaches [`to_constraint`] at
//! all): a partition child inherits its parent's constraints implicitly
//! (already representable via `Table.partition_membership`), so it must
//! carry no `Constraint` copies of its own.
//!
//! **The one thing that filter must not touch**: `backing_index_oids`
//! (module docs below, [`assemble`]) is still built from *every*
//! `p`/`u`/`x` row's own `conindid`, clones included. A partition's own
//! physical backing index (e.g. `orders_2024_pkey` as a `pg_index` row,
//! distinct from `orders_pkey`) is real regardless of whether its owning
//! constraint row is a clone -- excluding it from that partition's own
//! standalone `Index` list depends only on some `p`/`u`/`x` row naming it
//! as `conindid`, not on that row surviving into `constraints_by_table`.
//! Filtering constraint rows before computing `backing_index_oids` would
//! trade this task's duplicate-`Constraint` bug for a duplicate-`Index`
//! one instead; [`assemble`] computes `backing_index_oids` first, from
//! the full, unfiltered row list, then filters separately when deciding
//! which rows become `Constraint`s.
//!
//! ## Version gating: exactly two spots, both PG 15+ catalog additions
//!
//! `crate::model::constraint`'s and `crate::model::index`'s own module
//! docs already name the two PG 15+ fields ADR-008's version-
//! compatibility layer (`super::version::CatalogVersion`) must gate here:
//! `pg_index.indnullsnotdistinct` (`Index`/`Unique`'s own
//! `nullsNotDistinct`) and `pg_constraint.confdelsetcols`
//! (`onDeleteSetColumns`) -- neither catalog *column* exists at all on a
//! PG 14 server, not merely "always empty" there, so the query *text*
//! itself must differ, not just its interpretation. [`INDEXES_QUERY_V14`]
//! substitutes a literal `false` for `indnullsnotdistinct`;
//! [`CONSTRAINT_DELETE_SET_COLUMNS_QUERY`] is simply never sent to a PG
//! 14 server at all ([`discover`]'s own `catalog_version` gate) rather
//! than rewritten -- an empty result naturally means "no column-list
//! refinement" ([`to_delete_action`]'s own `None` case), which is exactly
//! what every PG 14 foreign key already is. Both decisions reduce to the
//! single [`supports_pg15_catalog_additions`] predicate -- [`discover`]
//! itself only ever branches on it, once via [`select_indexes_query`]
//! and once directly, and each is unit-tested for both a PG 14 and a PG
//! 15+ input, matching every other piece of decision logic this module
//! factors out of `discover` rather than leaving inline. Every other
//! query and field this task reads is unconditionally present across PG
//! 14-17 --
//! `conkey`/`confkey`/`confrelid`/`confupdtype`/`confdeltype`/
//! `confmatchtype`/`condeferrable`/`condeferred`/`convalidated`/
//! `connoinherit`/`conindid`/`conexclop`, and every `pg_index`/
//! `pg_attribute`/`pg_opclass`/`pg_operator`/`pg_am` column this module
//! reads, are long-stable -- checked against this task's own probe
//! session, not merely assumed.
//!
//! ## Coverage: the fixture, plus what it does not exercise
//!
//! `fixtures/acme.sql` exercises: composite/single-column primary keys
//! (incl. a partition-key-inclusive composite PK), named and
//! implicit-name unique constraints, a self-referencing and a
//! cross-schema and a composite foreign key with `ON DELETE
//! RESTRICT`/`CASCADE`/`SET NULL`, a `NOT VALID` check, an ordinary named
//! check, an exclusion constraint (`gist`, two elements, no explicit
//! operator class), an operator-class index, an expression index, and a
//! partial index. It does **not** exercise `INCLUDE` columns,
//! `NULLS NOT DISTINCT`, `onDeleteSetColumns`, or a `NOT VALID` foreign
//! key -- this task's own Docker integration family adds throwaway
//! probe-schema fixtures for exactly those four, inside the same
//! disposable container, never touching the fixture file itself
//! (mirroring [`super::tables`]'s own `a_not_null_domain_propagates_...`
//! precedent for a gap the fixture itself does not carry).

use std::collections::{BTreeMap, HashMap, HashSet};

use pg_schema_core::model::{
    AccessMethod, CheckConstraintDetails, ColumnOrExpression, Constraint, ConstraintKind,
    Deferrability, DeleteAction, EntityId, ExclusionElement, Index, IndexColumn, MatchType,
    NullsOrder, ObjectName, OperatorClass, Reference, ReferentialAction, SortOrder, Table,
};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::paren_text::{split_top_level_commas, unwrap_after_prefix};
use super::query_retry;
use super::version::CatalogVersion;

/// Every table-owning constraint kind this task covers, across the whole
/// selection -- structural columns only, `check_definition` the one
/// deparsed-text exception (module docs above). The same
/// `pg_depend`/`deptype = 'e'` extension-ownership exclusion
/// [`super::tables`]'s own `TABLES_QUERY` applies, repeated here rather
/// than relied on transitively (this query does not join through
/// anything [`super::tables`] itself produces). `con.conparentid` is read
/// unconditionally (module docs above, "Partition-clone constraint
/// rows") -- deliberately *not* filtered to `= 0` here, since
/// [`assemble`] still needs every clone row's own `conindid` before it
/// can decide which standalone indexes to exclude.
const CONSTRAINTS_QUERY: &str = "\
    SELECT n.nspname, c.oid AS table_oid, c.relname AS table_name, \
           con.oid AS con_oid, con.conname, con.contype::text AS contype, \
           con.condeferrable, con.condeferred, con.convalidated, con.connoinherit, \
           con.conindid, rn.nspname AS ref_schema, rc.relname AS ref_table, \
           con.confupdtype::text AS confupdtype, con.confdeltype::text AS confdeltype, \
           con.confmatchtype::text AS confmatchtype, \
           CASE WHEN con.contype = 'c' \
                THEN pg_catalog.pg_get_constraintdef(con.oid, true) END AS check_definition, \
           con.conparentid \
    FROM pg_catalog.pg_constraint con \
    JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    LEFT JOIN pg_catalog.pg_class rc ON rc.oid = con.confrelid \
    LEFT JOIN pg_catalog.pg_namespace rn ON rn.oid = rc.relnamespace \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND con.contype IN ('p', 'u', 'f', 'c', 'x') \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = c.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, c.relname, con.oid";

/// `conkey` resolved to real column names, in constraint-declared order
/// (`primaryKey`/`unique`/`foreignKey`'s own local `columns`) --
/// `p`/`u`/`f` only; exclusion's own elements come from its backing
/// index instead (module docs above), and `check` has no `conkey` at
/// all.
const CONSTRAINT_LOCAL_COLUMNS_QUERY: &str = "\
    SELECT con.oid AS con_oid, k.ord::int4 AS position, a.attname \
    FROM pg_catalog.pg_constraint con \
    JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    CROSS JOIN LATERAL unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
    JOIN pg_catalog.pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND con.contype IN ('p', 'u', 'f') \
    ORDER BY con.oid, k.ord";

/// `confkey` resolved to real column names on the referenced table, same
/// order as `columns` (`foreignKey.referencedColumns`) -- `f` only.
const CONSTRAINT_REFERENCED_COLUMNS_QUERY: &str = "\
    SELECT con.oid AS con_oid, k.ord::int4 AS position, a.attname \
    FROM pg_catalog.pg_constraint con \
    JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    CROSS JOIN LATERAL unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord) \
    JOIN pg_catalog.pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND con.contype = 'f' \
    ORDER BY con.oid, k.ord";

/// PostgreSQL 15+'s `ON DELETE SET NULL/DEFAULT (col, ...)` column-list
/// refinement (`foreignKey.onDeleteSetColumns`), resolved to real column
/// names -- never sent to a PG 14 server at all ([`discover`]'s own
/// version gate; module docs above), since `pg_constraint.confdelsetcols`
/// does not exist as a catalog column there.
const CONSTRAINT_DELETE_SET_COLUMNS_QUERY: &str = "\
    SELECT con.oid AS con_oid, k.ord::int4 AS position, a.attname \
    FROM pg_catalog.pg_constraint con \
    JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    CROSS JOIN LATERAL unnest(con.confdelsetcols) WITH ORDINALITY AS k(attnum, ord) \
    JOIN pg_catalog.pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND con.contype = 'f' \
    ORDER BY con.oid, k.ord";

/// `conexclop` resolved to bare operator symbols, one per exclusion
/// key column, in the same ordinal position its backing index's own key
/// columns occupy (module docs above) -- `x` only.
const EXCLUSION_OPERATORS_QUERY: &str = "\
    SELECT con.oid AS con_oid, eo.ord::int4 AS position, op.oprname \
    FROM pg_catalog.pg_constraint con \
    JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    CROSS JOIN LATERAL unnest(con.conexclop) WITH ORDINALITY AS eo(op_oid, ord) \
    JOIN pg_catalog.pg_operator op ON op.oid = eo.op_oid \
    WHERE n.nspname = ANY($1) \
      AND c.relkind IN ('r', 'p') \
      AND con.contype = 'x' \
    ORDER BY con.oid, eo.ord";

/// Every `pg_index` row for the selection -- both standalone
/// (`Table.indexes`) and constraint-backing (folded into `primaryKey`/
/// `unique`/`exclusion` instead, module docs above); [`assemble`] is what
/// splits the two apart, not this query. PostgreSQL 15+ variant: reads
/// `indnullsnotdistinct` directly.
const INDEXES_QUERY_V15_PLUS: &str = "\
    SELECT n.nspname, tc.oid AS table_oid, tc.relname AS table_name, \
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
      AND tc.relkind IN ('r', 'p') \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = tc.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, tc.relname, i.indexrelid";

/// Same as [`INDEXES_QUERY_V15_PLUS`], for a PG 14 server: substitutes a
/// literal `false` for `indnullsnotdistinct`, which does not exist as a
/// catalog column there (module docs above) -- every PG 14 index is,
/// correctly, `NULLS DISTINCT` (the only behavior that syntax could ever
/// have on that major).
const INDEXES_QUERY_V14: &str = "\
    SELECT n.nspname, tc.oid AS table_oid, tc.relname AS table_name, \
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
      AND tc.relkind IN ('r', 'p') \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = tc.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, tc.relname, i.indexrelid";

/// One row per index column *position* (both key and `INCLUDE`, 1-based,
/// matching the index relation's own `attnum` -- confirmed live to align
/// exactly with `unnest(indkey) WITH ORDINALITY`'s own ordinality,
/// module docs above), across every index the selection's own tables
/// carry. `is_key_column` is computed server-side
/// (`indnkeyatts >= position`) rather than re-derived client-side.
/// `index_attname` is only meaningful when `base_attnum <> 0` (a plain
/// column) -- an expression position's own synthesized name (confirmed
/// live: e.g. `"lower"` for a `lower(name)` key) is never used as a
/// column name (module docs above); `INDEX_COLUMNS_QUERY`'s own caller
/// resolves the real expression text from [`INDEXES_QUERY_V15_PLUS`]/
/// [`INDEXES_QUERY_V14`]'s own `expressions` column instead. `opcname`/
/// `opcdefault`/`indoption_bits` are `NULL` past the key-column bound
/// (`INCLUDE` columns carry none of the three) -- confirmed live, an
/// out-of-bounds `oidvector`/`int2vector` subscript reads `NULL`, not an
/// error.
const INDEX_COLUMNS_QUERY: &str = "\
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
      AND tc.relkind IN ('r', 'p') \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_class'::regclass \
          AND d.objid = tc.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY i.indexrelid, k.ord";

/// The prefix every `pg_get_constraintdef(oid, true)` result for a
/// `contype = 'c'` row begins with -- [`super::domain_types`]'s own
/// `CHECK_PREFIX` constant, repeated here (module docs above: the same
/// deparser shape, reused via [`unwrap_after_prefix`], not the constant
/// itself, since the two modules stay independent).
const CHECK_PREFIX: &str = "CHECK (";

/// `(schema name, table name)`-keyed constraints, [`assemble`]'s and
/// [`fold_constraints_and_indexes`]'s shared return/parameter shape --
/// factored out per clippy's `type_complexity`, mirroring
/// `pg_schema_core`'s own `reverse_engineering::orchestrator`'s
/// `CapturedImportOutcome` alias for the same reason.
type ConstraintsByTable = HashMap<(String, String), Vec<Constraint>>;

/// Same rationale as [`ConstraintsByTable`], for standalone indexes.
type IndexesByTable = HashMap<(String, String), Vec<Index>>;

struct ConstraintRow {
    schema_name: String,
    table_name: String,
    con_oid: u32,
    /// `0` for a real, top-level declaration; a real constraint's own
    /// oid for one of its own per-partition clone rows (module docs
    /// above, "Partition-clone constraint rows"). [`assemble`] is the
    /// only reader: it excludes every non-zero row from
    /// `constraints_by_table` while still folding its `conindid` into
    /// `backing_index_oids`.
    conparentid: u32,
    conname: String,
    contype: String,
    condeferrable: bool,
    condeferred: bool,
    convalidated: bool,
    connoinherit: bool,
    conindid: u32,
    ref_schema: Option<String>,
    ref_table: Option<String>,
    confupdtype: String,
    confdeltype: String,
    confmatchtype: String,
    check_definition: Option<String>,
}

/// The shared row shape [`CONSTRAINT_LOCAL_COLUMNS_QUERY`],
/// [`CONSTRAINT_REFERENCED_COLUMNS_QUERY`], and
/// [`CONSTRAINT_DELETE_SET_COLUMNS_QUERY`] all return.
struct OrderedColumnRow {
    con_oid: u32,
    column_name: String,
}

struct ExclusionOperatorRow {
    con_oid: u32,
    operator: String,
}

struct IndexRow {
    schema_name: String,
    table_name: String,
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

/// Runs every constraint/index query against `client`, scoped to
/// `schemas` and version-gated by `catalog_version` (module docs above),
/// and rebuilds `tables` ([`super::tables::discover`]'s own output) with
/// its `constraints`/`indexes` folded in
/// ([`fold_constraints_and_indexes`]). Connection failures on any query
/// are reported uniformly as [`IntrospectionFailure::ConnectionLost`],
/// mirroring every other `discover` in this crate.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
    catalog_version: CatalogVersion,
    tables: Vec<(ObjectName, Table)>,
) -> Result<Vec<(ObjectName, Table)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let constraint_rows =
        match query_retry::query_with_retry(client, CONSTRAINTS_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| ConstraintRow {
                    schema_name: row.get(0),
                    table_name: row.get(2),
                    con_oid: row.get(3),
                    conname: row.get(4),
                    contype: row.get(5),
                    condeferrable: row.get(6),
                    condeferred: row.get(7),
                    convalidated: row.get(8),
                    connoinherit: row.get(9),
                    conindid: row.get(10),
                    ref_schema: row.get(11),
                    ref_table: row.get(12),
                    confupdtype: row.get(13),
                    confdeltype: row.get(14),
                    confmatchtype: row.get(15),
                    check_definition: row.get(16),
                    conparentid: row.get(17),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "constraint discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let local_columns = match query_retry::query_with_retry(
        client,
        CONSTRAINT_LOCAL_COLUMNS_QUERY,
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => group_ordered_columns(map_ordered_column_rows(rows)),
        Err(source) => {
            tracing::warn!(%source, "constraint local column discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let referenced_columns = match query_retry::query_with_retry(
        client,
        CONSTRAINT_REFERENCED_COLUMNS_QUERY,
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => group_ordered_columns(map_ordered_column_rows(rows)),
        Err(source) => {
            tracing::warn!(%source, "constraint referenced column discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let delete_set_columns = if supports_pg15_catalog_additions(catalog_version) {
        match query_retry::query_with_retry(
            client,
            CONSTRAINT_DELETE_SET_COLUMNS_QUERY,
            &[&schema_names],
        )
        .await
        {
            Ok(rows) => group_ordered_columns(map_ordered_column_rows(rows)),
            Err(source) => {
                tracing::warn!(%source, "constraint delete-set column discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        }
    } else {
        HashMap::new()
    };

    let exclusion_operators =
        match query_retry::query_with_retry(client, EXCLUSION_OPERATORS_QUERY, &[&schema_names])
            .await
        {
            Ok(rows) => {
                let rows: Vec<ExclusionOperatorRow> = rows
                    .into_iter()
                    .map(|row| ExclusionOperatorRow {
                        con_oid: row.get(0),
                        operator: row.get(2),
                    })
                    .collect();
                let mut grouped: HashMap<u32, Vec<String>> = HashMap::new();
                for row in rows {
                    grouped.entry(row.con_oid).or_default().push(row.operator);
                }
                grouped
            }
            Err(source) => {
                tracing::warn!(%source, "exclusion operator discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let index_rows: Vec<IndexRow> = match query_retry::query_with_retry(
        client,
        select_indexes_query(catalog_version),
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => rows
            .into_iter()
            .map(|row| IndexRow {
                schema_name: row.get(0),
                table_name: row.get(2),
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
            tracing::warn!(%source, "index discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let index_columns_by_oid =
        match query_retry::query_with_retry(client, INDEX_COLUMNS_QUERY, &[&schema_names]).await {
            Ok(rows) => {
                let rows: Vec<IndexColumnRow> = rows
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
                    .collect();
                group_index_columns(rows)
            }
            Err(source) => {
                tracing::warn!(%source, "index column discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let (constraints_by_table, indexes_by_table) = assemble(
        constraint_rows,
        local_columns,
        referenced_columns,
        delete_set_columns,
        exclusion_operators,
        index_rows,
        index_columns_by_oid,
    );

    let folded = fold_constraints_and_indexes(tables, &constraints_by_table, &indexes_by_table);
    tracing::info!(
        table_count = folded.len(),
        "constraint and index discovery succeeded"
    );
    Ok(folded)
}

/// Whether `catalog_version` supports the two PG 15+ catalog additions
/// this module gates on (module docs above, "Version gating"):
/// `pg_index.indnullsnotdistinct` and `pg_constraint.confdelsetcols`
/// share the identical version floor, so both
/// [`select_indexes_query`]'s own query selection and [`discover`]'s own
/// decision whether to send [`CONSTRAINT_DELETE_SET_COLUMNS_QUERY`] at
/// all reduce to this one predicate -- factored out as its own pure
/// function and unit-tested directly for both a PG 14 and a PG 15+
/// input, matching every other piece of decision logic in this module,
/// rather than left inline inside `discover` the way it was before this
/// fix.
fn supports_pg15_catalog_additions(catalog_version: CatalogVersion) -> bool {
    catalog_version >= CatalogVersion::V15
}

/// Selects [`INDEXES_QUERY_V15_PLUS`] or [`INDEXES_QUERY_V14`] for
/// `catalog_version` (module docs above, "Version gating") -- factored
/// out of [`discover`] as its own pure function so the PG14/PG15+ branch
/// itself is unit-tested directly rather than only reachable through a
/// live query.
fn select_indexes_query(catalog_version: CatalogVersion) -> &'static str {
    if supports_pg15_catalog_additions(catalog_version) {
        INDEXES_QUERY_V15_PLUS
    } else {
        INDEXES_QUERY_V14
    }
}

fn map_ordered_column_rows(rows: Vec<tokio_postgres::Row>) -> Vec<OrderedColumnRow> {
    rows.into_iter()
        .map(|row| OrderedColumnRow {
            con_oid: row.get(0),
            column_name: row.get(2),
        })
        .collect()
}

/// Groups `rows` by `con_oid`, preserving each constraint's own
/// `position` order (already guaranteed by the owning query's own
/// `ORDER BY`) -- mirrors [`super::tables`]'s own
/// `group_columns_by_table`.
fn group_ordered_columns(rows: Vec<OrderedColumnRow>) -> HashMap<u32, Vec<String>> {
    let mut grouped: HashMap<u32, Vec<String>> = HashMap::new();
    for row in rows {
        grouped
            .entry(row.con_oid)
            .or_default()
            .push(row.column_name);
    }
    grouped
}

/// Groups [`IndexColumnRow`]s by `index_oid`, preserving each index's
/// own `position` order.
fn group_index_columns(rows: Vec<IndexColumnRow>) -> HashMap<u32, Vec<IndexColumnRow>> {
    let mut grouped: HashMap<u32, Vec<IndexColumnRow>> = HashMap::new();
    for row in rows {
        grouped.entry(row.index_oid).or_default().push(row);
    }
    grouped
}

/// One resolved index column/exclusion element's shared facets (module
/// docs above: "the identical target/operator-class/sort-order/
/// nulls-order/collation shape") -- [`to_index_column`] and
/// [`to_exclusion_element`] each wrap this with their own remaining
/// field ([`IndexColumn`] adds none; [`ExclusionElement`] adds
/// `operator`).
struct ResolvedColumnEntry {
    target: ColumnOrExpression,
    operator_class: Option<OperatorClass>,
    sort_order: Option<SortOrder>,
    nulls_order: Option<NullsOrder>,
    collation: Option<String>,
}

/// Decodes `pg_index.indoption[i]`'s two bits (module docs above) --
/// `None` when the position carries none at all (an `INCLUDE` column, or
/// an access method [`resolve_column_entry`]'s own caller has already
/// gated out).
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

/// Parses `pg_attribute.attoptions`' own `"key=value"`-shaped entries
/// (module docs above) into the flat map
/// [`crate::model::OperatorClass::parameters`] expects. An entry with no
/// `=` (never observed live) is silently dropped rather than
/// panicking -- defensive, matching this crate's established discipline.
fn parse_operator_class_parameters(raw: Option<&[String]>) -> BTreeMap<String, String> {
    raw.unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// Resolves one [`IndexColumnRow`]'s shared facets (module docs above).
/// `expression` is `Some` only when `row.base_attnum == 0` and the
/// caller had one left to hand it (module docs on [`INDEX_COLUMNS_QUERY`]:
/// the base table never carries a name for that position).
fn resolve_column_entry(
    row: &IndexColumnRow,
    method: &str,
    expression: Option<String>,
) -> ResolvedColumnEntry {
    let target = if row.base_attnum == 0 {
        match expression {
            Some(expression) => ColumnOrExpression::Expression(expression),
            None => {
                tracing::warn!(
                    index_oid = row.index_oid,
                    "index column discovery found an expression position with no matching \
                     expression text; reporting an empty expression"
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
    ResolvedColumnEntry {
        target,
        operator_class,
        sort_order,
        nulls_order,
        collation: row.collation.clone(),
    }
}

fn to_index_column(entry: ResolvedColumnEntry) -> IndexColumn {
    IndexColumn::new(
        entry.target,
        entry.operator_class,
        entry.sort_order,
        entry.nulls_order,
        entry.collation,
    )
}

fn to_exclusion_element(entry: ResolvedColumnEntry, operator: String) -> ExclusionElement {
    ExclusionElement::new(
        entry.target,
        entry.operator_class,
        entry.sort_order,
        entry.nulls_order,
        entry.collation,
        operator,
    )
}

fn key_column_rows(rows: &[IndexColumnRow]) -> impl Iterator<Item = &IndexColumnRow> {
    rows.iter().filter(|row| row.is_key_column)
}

/// The `INCLUDE` payload columns among `rows` (positions beyond the key
/// bound) -- shared by [`to_standalone_index`], [`to_primary_key_kind`],
/// [`to_unique_kind`], and [`to_exclusion_kind`] (model-files.md: every
/// one of the four carries an `include` field with the identical
/// rationale).
fn include_columns(rows: &[IndexColumnRow]) -> Vec<String> {
    rows.iter()
        .filter(|row| !row.is_key_column)
        .map(|row| row.index_attname.clone())
        .collect()
}

/// Builds an index's own `columns` array (key positions only,
/// declaration order) -- shared by [`to_standalone_index`] and (via
/// `primaryKey`/`unique` needing no per-column decomposition at all,
/// module docs above) nothing else; only a standalone [`Index`] carries
/// a plain [`IndexColumn`] list of its own.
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
            to_index_column(resolve_column_entry(row, method, expression))
        })
        .collect()
}

/// Builds an exclusion constraint's own `elements` array, zipping each
/// key column against `operators` by ordinal position (module docs
/// above).
fn build_exclusion_elements(
    rows: &[IndexColumnRow],
    method: &str,
    expressions_text: Option<&str>,
    operators: &[String],
) -> Vec<ExclusionElement> {
    let mut expressions = expressions_text
        .map(split_top_level_commas)
        .unwrap_or_default()
        .into_iter();
    key_column_rows(rows)
        .zip(operators.iter())
        .map(|(row, operator)| {
            let expression = if row.base_attnum == 0 {
                expressions.next()
            } else {
                None
            };
            to_exclusion_element(
                resolve_column_entry(row, method, expression),
                operator.clone(),
            )
        })
        .collect()
}

fn to_deferrability(deferrable: bool, deferred: bool) -> Deferrability {
    if deferrable {
        Deferrability::Deferrable {
            initially_deferred: deferred,
        }
    } else {
        Deferrability::NotDeferrable
    }
}

/// Decodes `confupdtype`/`confdeltype`'s own single-character code into
/// [`ReferentialAction`] -- the closed set every `onUpdate` value and
/// (via [`to_delete_action`]) `onDelete`'s own bare action come from.
fn to_referential_action(code: &str) -> ReferentialAction {
    match code {
        "a" => ReferentialAction::NoAction,
        "r" => ReferentialAction::Restrict,
        "c" => ReferentialAction::Cascade,
        "n" => ReferentialAction::SetNull,
        "d" => ReferentialAction::SetDefault,
        other => {
            tracing::warn!(
                code = %other,
                "constraint discovery found an unrecognized referential action code; \
                 defaulting to noAction"
            );
            ReferentialAction::NoAction
        }
    }
}

/// Decodes `confdeltype` into [`DeleteAction`], folding in
/// `set_columns` (module docs on [`CONSTRAINT_DELETE_SET_COLUMNS_QUERY`])
/// for exactly the two variants that accept a column-list refinement.
fn to_delete_action(confdeltype: &str, set_columns: Option<Vec<String>>) -> DeleteAction {
    match confdeltype {
        "a" => DeleteAction::NoAction,
        "r" => DeleteAction::Restrict,
        "c" => DeleteAction::Cascade,
        "n" => DeleteAction::SetNull {
            columns: set_columns,
        },
        "d" => DeleteAction::SetDefault {
            columns: set_columns,
        },
        other => {
            tracing::warn!(
                code = %other,
                "constraint discovery found an unrecognized ON DELETE action code; defaulting \
                 to noAction"
            );
            DeleteAction::NoAction
        }
    }
}

fn to_match_type(code: &str) -> MatchType {
    match code {
        "f" => MatchType::Full,
        "p" => MatchType::Partial,
        "s" => MatchType::Simple,
        other => {
            tracing::warn!(
                code = %other,
                "constraint discovery found an unrecognized MATCH type code; defaulting to simple"
            );
            MatchType::Simple
        }
    }
}

/// Unwraps a `CHECK (...)` clause's own expression, exactly
/// [`super::domain_types::to_check_constraint`]'s own technique (module
/// docs above): falls back to the full, unwrapped definition text on the
/// never-observed-live case the wrapper cannot be located, rather than
/// dropping the constraint.
fn to_check_kind(row: &ConstraintRow) -> Option<ConstraintKind> {
    let definition = match &row.check_definition {
        Some(definition) => definition.clone(),
        None => {
            tracing::warn!(
                con_oid = row.con_oid,
                "constraint discovery found a check constraint with no definition text; skipping"
            );
            return None;
        }
    };
    let expression = unwrap_after_prefix(&definition, CHECK_PREFIX).unwrap_or_else(|| {
        tracing::warn!(
            definition = %definition,
            con_oid = row.con_oid,
            "constraint discovery could not find the expected CHECK (...) wrapper; keeping the \
             full definition text unstripped"
        );
        definition.clone()
    });
    match CheckConstraintDetails::new(expression, !row.convalidated, row.connoinherit) {
        Ok(details) => Some(ConstraintKind::Check(details)),
        Err(_) => {
            tracing::warn!(
                con_oid = row.con_oid,
                "constraint discovery found a check constraint whose expression is blank once \
                 trimmed; skipping"
            );
            None
        }
    }
}

fn to_primary_key_kind(ctx: &ConstraintContext, deferrability: Deferrability) -> ConstraintKind {
    ConstraintKind::PrimaryKey {
        columns: ctx.local_columns.clone(),
        include: include_columns(ctx.backing_index_columns),
        deferrability,
    }
}

fn to_unique_kind(ctx: &ConstraintContext, deferrability: Deferrability) -> ConstraintKind {
    ConstraintKind::Unique {
        columns: ctx.local_columns.clone(),
        include: include_columns(ctx.backing_index_columns),
        nulls_not_distinct: ctx
            .backing_index
            .map(|index| index.nulls_not_distinct)
            .unwrap_or(false),
        deferrability,
    }
}

fn to_foreign_key_kind(
    row: &ConstraintRow,
    ctx: &ConstraintContext,
    deferrability: Deferrability,
) -> Option<ConstraintKind> {
    let (ref_schema, ref_table) = match (&row.ref_schema, &row.ref_table) {
        (Some(schema), Some(table)) => (schema, table),
        _ => {
            tracing::warn!(
                con_oid = row.con_oid,
                "constraint discovery found a foreign key with no resolved referenced table; \
                 skipping"
            );
            return None;
        }
    };
    let referenced_table = match Reference::new(format!("{ref_schema}.{ref_table}"), false) {
        Ok(reference) => reference,
        Err(_) => {
            tracing::warn!(
                con_oid = row.con_oid,
                "constraint discovery found a foreign key whose referenced table's qualified \
                 name is blank once trimmed; skipping"
            );
            return None;
        }
    };

    Some(ConstraintKind::ForeignKey {
        columns: ctx.local_columns.clone(),
        referenced_table,
        referenced_columns: ctx.referenced_columns.clone(),
        on_delete: to_delete_action(&row.confdeltype, ctx.delete_set_columns.clone()),
        on_update: to_referential_action(&row.confupdtype),
        match_type: to_match_type(&row.confmatchtype),
        deferrability,
        not_valid: !row.convalidated,
    })
}

fn to_exclusion_kind(
    row: &ConstraintRow,
    ctx: &ConstraintContext,
    deferrability: Deferrability,
) -> Option<ConstraintKind> {
    let index = match ctx.backing_index {
        Some(index) => index,
        None => {
            tracing::warn!(
                con_oid = row.con_oid,
                "constraint discovery found an exclusion constraint with no matching backing \
                 index row; skipping"
            );
            return None;
        }
    };
    let using = match AccessMethod::new(index.method.clone()) {
        Ok(using) => using,
        Err(_) => {
            tracing::warn!(
                con_oid = row.con_oid,
                "constraint discovery found an exclusion constraint whose backing index's own \
                 access method is blank once trimmed; skipping"
            );
            return None;
        }
    };
    let elements = build_exclusion_elements(
        ctx.backing_index_columns,
        &index.method,
        index.expressions.as_deref(),
        &ctx.exclusion_operators,
    );

    Some(ConstraintKind::Exclusion {
        using,
        elements,
        predicate: index.predicate.clone(),
        include: include_columns(ctx.backing_index_columns),
        deferrability,
    })
}

/// Everything [`to_constraint`] needs beyond `row` itself, pre-resolved
/// by [`assemble`] from every side query's own oid-keyed grouping --
/// `backing_index`/`backing_index_columns` are `None`/empty for `check`
/// (which has neither) and for a `foreignKey` (whose own `conindid`
/// names something else entirely, module docs above).
struct ConstraintContext<'a> {
    local_columns: Vec<String>,
    referenced_columns: Vec<String>,
    delete_set_columns: Option<Vec<String>>,
    exclusion_operators: Vec<String>,
    backing_index: Option<&'a IndexRow>,
    backing_index_columns: &'a [IndexColumnRow],
}

/// Maps one [`ConstraintRow`] plus its [`ConstraintContext`] to a
/// [`Constraint`], minting its id as `con_<oid>` (the same
/// oid-anchored convention [`super::tables`]/[`super::domain_types`]
/// already establish for `tbl_<oid>`/`dom_<oid>`). Skips with a warning,
/// not a whole-operation failure, on a blank name, an unrecognized
/// `contype` code, or any per-kind failure already logged by its own
/// `to_*_kind` helper.
fn to_constraint(row: ConstraintRow, ctx: &ConstraintContext) -> Option<Constraint> {
    let name = match ObjectName::new(row.conname.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                conname = %row.conname,
                con_oid = row.con_oid,
                "constraint discovery skipped a row whose name is blank once trimmed"
            );
            return None;
        }
    };
    let id = EntityId::new(format!("con_{}", row.con_oid))
        .expect("a non-blank prefix plus a formatted u32 oid is never blank");
    let deferrability = to_deferrability(row.condeferrable, row.condeferred);

    let kind = match row.contype.as_str() {
        "p" => to_primary_key_kind(ctx, deferrability),
        "u" => to_unique_kind(ctx, deferrability),
        "f" => to_foreign_key_kind(&row, ctx, deferrability)?,
        "c" => to_check_kind(&row)?,
        "x" => to_exclusion_kind(&row, ctx, deferrability)?,
        other => {
            tracing::warn!(
                contype = %other,
                con_oid = row.con_oid,
                "constraint discovery found an unrecognized constraint type code; skipping"
            );
            return None;
        }
    };

    Some(Constraint::new(id, name, kind))
}

/// Maps one [`IndexRow`] plus its own [`IndexColumnRow`]s to a
/// standalone [`Index`], minting its id as `idx_<oid>`. Skips with a
/// warning on a blank name or access method.
fn to_standalone_index(row: &IndexRow, columns: &[IndexColumnRow]) -> Option<Index> {
    let name = match ObjectName::new(row.index_name.clone()) {
        Ok(name) => name,
        Err(_) => {
            tracing::warn!(
                index_oid = row.index_oid,
                "index discovery skipped a row whose name is blank once trimmed"
            );
            return None;
        }
    };
    let method = match AccessMethod::new(row.method.clone()) {
        Ok(method) => method,
        Err(_) => {
            tracing::warn!(
                index_oid = row.index_oid,
                "index discovery skipped a row whose access method is blank once trimmed"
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

/// Splits every constraint/index row into two `(schema name, table
/// name)`-keyed groupings -- module docs above: a `p`/`u`/`x`
/// constraint's own backing index (its own `conindid`, collected here
/// into `backing_index_oids`) never becomes a standalone [`Index`] of
/// its own. `backing_index_oids` is deliberately computed from *every*
/// `p`/`u`/`x` row, partition-clone rows included, before
/// `constraint_rows` is filtered down to real, top-level declarations
/// (`conparentid = 0`) for `constraints_by_table` (module docs above,
/// "Partition-clone constraint rows": the fix-coupling caveat between
/// the two).
fn assemble(
    constraint_rows: Vec<ConstraintRow>,
    local_columns: HashMap<u32, Vec<String>>,
    referenced_columns: HashMap<u32, Vec<String>>,
    delete_set_columns: HashMap<u32, Vec<String>>,
    exclusion_operators: HashMap<u32, Vec<String>>,
    index_rows: Vec<IndexRow>,
    index_columns_by_oid: HashMap<u32, Vec<IndexColumnRow>>,
) -> (ConstraintsByTable, IndexesByTable) {
    let backing_index_oids: HashSet<u32> = constraint_rows
        .iter()
        .filter(|row| matches!(row.contype.as_str(), "p" | "u" | "x"))
        .map(|row| row.conindid)
        .filter(|oid| *oid != 0)
        .collect();
    let indexes_by_oid: HashMap<u32, &IndexRow> =
        index_rows.iter().map(|row| (row.index_oid, row)).collect();
    let empty_index_columns: Vec<IndexColumnRow> = Vec::new();

    let mut constraints_by_table: ConstraintsByTable = HashMap::new();
    for row in constraint_rows {
        if row.conparentid != 0 {
            // A per-partition clone of a constraint really declared
            // elsewhere (module docs above, "Partition-clone constraint
            // rows") -- its own conindid already contributed to
            // backing_index_oids above; it must not also become its
            // own independent Constraint.
            continue;
        }
        let key = (row.schema_name.clone(), row.table_name.clone());
        let ctx = ConstraintContext {
            local_columns: local_columns.get(&row.con_oid).cloned().unwrap_or_default(),
            referenced_columns: referenced_columns
                .get(&row.con_oid)
                .cloned()
                .unwrap_or_default(),
            delete_set_columns: delete_set_columns.get(&row.con_oid).cloned(),
            exclusion_operators: exclusion_operators
                .get(&row.con_oid)
                .cloned()
                .unwrap_or_default(),
            backing_index: indexes_by_oid.get(&row.conindid).copied(),
            backing_index_columns: index_columns_by_oid
                .get(&row.conindid)
                .unwrap_or(&empty_index_columns),
        };
        if let Some(constraint) = to_constraint(row, &ctx) {
            constraints_by_table
                .entry(key)
                .or_default()
                .push(constraint);
        }
    }

    let mut indexes_by_table: IndexesByTable = HashMap::new();
    for row in &index_rows {
        if backing_index_oids.contains(&row.index_oid) {
            continue;
        }
        let key = (row.schema_name.clone(), row.table_name.clone());
        let columns = index_columns_by_oid
            .get(&row.index_oid)
            .unwrap_or(&empty_index_columns);
        if let Some(index) = to_standalone_index(row, columns) {
            indexes_by_table.entry(key).or_default().push(index);
        }
    }

    (constraints_by_table, indexes_by_table)
}

/// Rebuilds every `(schema, Table)` pair with its own `constraints`/
/// `indexes` replaced from `constraints_by_table`/`indexes_by_table`
/// (keyed by `(schema name, table name)`, module docs above) -- every
/// other field, including `triggers`/`rls_policies` (still empty `Vec`s,
/// task 14's own scope), is cloned unchanged. Mirrors
/// `model::reference_rewrite`'s `rewrite_table_references`, the shared
/// whole-value rebuild via `Table`'s public constructor and accessors
/// (module docs above): `Table` exposes no setter, so this is the only
/// way to change two of its twelve fields.
pub fn fold_constraints_and_indexes(
    tables: Vec<(ObjectName, Table)>,
    constraints_by_table: &ConstraintsByTable,
    indexes_by_table: &IndexesByTable,
) -> Vec<(ObjectName, Table)> {
    tables
        .into_iter()
        .map(|(schema, table)| {
            let key = (
                schema.as_str().to_string(),
                table.name().as_str().to_string(),
            );
            let constraints = constraints_by_table.get(&key).cloned().unwrap_or_default();
            let indexes = indexes_by_table.get(&key).cloned().unwrap_or_default();
            let rebuilt = Table::new(
                table.id().clone(),
                table.name().clone(),
                table.comment().map(str::to_string),
                table.unlogged(),
                table.columns().to_vec(),
                constraints,
                indexes,
                table.triggers().to_vec(),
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
    use pg_schema_core::model::RowSecurity;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn index_column_row(index_oid: u32, base_attnum: i32, attname: &str) -> IndexColumnRow {
        IndexColumnRow {
            index_oid,
            base_attnum,
            is_key_column: true,
            index_attname: attname.to_string(),
            opclass_name: None,
            opclass_is_default: Some(true),
            collation: None,
            attoptions: None,
            indoption_bits: Some(0),
        }
    }

    fn include_column_row(index_oid: u32, attnum: i32, attname: &str) -> IndexColumnRow {
        IndexColumnRow {
            index_oid,
            base_attnum: attnum,
            is_key_column: false,
            index_attname: attname.to_string(),
            opclass_name: None,
            opclass_is_default: None,
            collation: None,
            attoptions: None,
            indoption_bits: None,
        }
    }

    fn index_row(index_oid: u32, name: &str, method: &str) -> IndexRow {
        IndexRow {
            schema_name: "sales".to_string(),
            table_name: "x".to_string(),
            index_oid,
            index_name: name.to_string(),
            is_unique: false,
            nulls_not_distinct: false,
            method: method.to_string(),
            predicate: None,
            expressions: None,
        }
    }

    fn constraint_row(
        con_oid: u32,
        table_name: &str,
        conname: &str,
        contype: &str,
    ) -> ConstraintRow {
        ConstraintRow {
            schema_name: "sales".to_string(),
            table_name: table_name.to_string(),
            con_oid,
            conparentid: 0,
            conname: conname.to_string(),
            contype: contype.to_string(),
            condeferrable: false,
            condeferred: false,
            convalidated: true,
            connoinherit: false,
            conindid: 0,
            ref_schema: None,
            ref_table: None,
            confupdtype: "a".to_string(),
            confdeltype: "a".to_string(),
            confmatchtype: "s".to_string(),
            check_definition: None,
        }
    }

    // -- supports_pg15_catalog_additions / select_indexes_query --

    #[test]
    fn supports_pg15_catalog_additions_is_false_on_pg14() {
        assert!(!supports_pg15_catalog_additions(CatalogVersion::V14));
    }

    #[test]
    fn supports_pg15_catalog_additions_is_true_from_pg15_onward() {
        assert!(supports_pg15_catalog_additions(CatalogVersion::V15));
        assert!(supports_pg15_catalog_additions(CatalogVersion::V16));
        assert!(supports_pg15_catalog_additions(CatalogVersion::V17));
    }

    #[test]
    fn select_indexes_query_chooses_the_v14_variant_on_pg14() {
        assert_eq!(select_indexes_query(CatalogVersion::V14), INDEXES_QUERY_V14);
    }

    #[test]
    fn select_indexes_query_chooses_the_v15_plus_variant_from_pg15_onward() {
        assert_eq!(
            select_indexes_query(CatalogVersion::V15),
            INDEXES_QUERY_V15_PLUS
        );
        assert_eq!(
            select_indexes_query(CatalogVersion::V17),
            INDEXES_QUERY_V15_PLUS
        );
    }

    // -- decode_indoption --

    #[test]
    fn decode_indoption_reports_none_when_the_bits_are_absent() {
        assert_eq!(decode_indoption(None), (None, None));
    }

    #[test]
    fn decode_indoption_decodes_plain_ascending_nulls_last_from_zero() {
        assert_eq!(
            decode_indoption(Some(0)),
            (Some(SortOrder::Asc), Some(NullsOrder::Last))
        );
    }

    #[test]
    fn decode_indoption_decodes_desc_nulls_last() {
        // Confirmed live: "c DESC NULLS LAST" reads indoption = 1.
        assert_eq!(
            decode_indoption(Some(1)),
            (Some(SortOrder::Desc), Some(NullsOrder::Last))
        );
    }

    #[test]
    fn decode_indoption_decodes_asc_nulls_first() {
        // Confirmed live: "d ASC NULLS FIRST" reads indoption = 2.
        assert_eq!(
            decode_indoption(Some(2)),
            (Some(SortOrder::Asc), Some(NullsOrder::First))
        );
    }

    #[test]
    fn decode_indoption_decodes_desc_nulls_first() {
        assert_eq!(
            decode_indoption(Some(3)),
            (Some(SortOrder::Desc), Some(NullsOrder::First))
        );
    }

    // -- parse_operator_class_parameters --

    #[test]
    fn parse_operator_class_parameters_of_none_is_empty() {
        assert!(parse_operator_class_parameters(None).is_empty());
    }

    #[test]
    fn parse_operator_class_parameters_parses_a_single_entry() {
        let raw = vec!["siglen=32".to_string()];
        let parsed = parse_operator_class_parameters(Some(&raw));
        assert_eq!(parsed.get("siglen"), Some(&"32".to_string()));
    }

    #[test]
    fn parse_operator_class_parameters_drops_an_entry_with_no_equals_sign() {
        let raw = vec!["malformed".to_string()];
        assert!(parse_operator_class_parameters(Some(&raw)).is_empty());
    }

    // -- resolve_column_entry / build_index_columns --

    #[test]
    fn resolve_column_entry_targets_a_plain_column() {
        let row = index_column_row(1, 5, "last_name");
        let entry = resolve_column_entry(&row, "btree", None);
        assert_eq!(entry.target.column(), Some("last_name"));
        assert_eq!(entry.target.expression(), None);
    }

    #[test]
    fn resolve_column_entry_targets_an_expression_when_base_attnum_is_zero() {
        let row = index_column_row(1, 0, "lower");
        let entry = resolve_column_entry(&row, "btree", Some("lower(name)".to_string()));
        assert_eq!(entry.target.expression(), Some("lower(name)"));
    }

    #[test]
    fn resolve_column_entry_falls_back_to_an_empty_expression_when_none_was_supplied() {
        let row = index_column_row(1, 0, "lower");
        let entry = resolve_column_entry(&row, "btree", None);
        assert_eq!(entry.target.expression(), Some(""));
    }

    #[test]
    fn resolve_column_entry_reports_no_operator_class_when_the_class_is_default() {
        let mut row = index_column_row(1, 5, "name");
        row.opclass_name = Some("text_ops".to_string());
        row.opclass_is_default = Some(true);
        let entry = resolve_column_entry(&row, "btree", None);
        assert_eq!(entry.operator_class, None);
    }

    #[test]
    fn resolve_column_entry_reports_an_explicit_operator_class() {
        let mut row = index_column_row(1, 5, "name");
        row.opclass_name = Some("text_pattern_ops".to_string());
        row.opclass_is_default = Some(false);
        let entry = resolve_column_entry(&row, "btree", None);
        assert_eq!(
            entry.operator_class.as_ref().map(OperatorClass::name),
            Some("text_pattern_ops")
        );
    }

    #[test]
    fn resolve_column_entry_reports_operator_class_parameters() {
        let mut row = index_column_row(1, 5, "title");
        row.opclass_name = Some("gist_trgm_ops".to_string());
        row.opclass_is_default = Some(false);
        row.attoptions = Some(vec!["siglen=32".to_string()]);
        let entry = resolve_column_entry(&row, "gist", None);
        let params = entry.operator_class.unwrap();
        assert_eq!(params.parameters().get("siglen"), Some(&"32".to_string()));
    }

    #[test]
    fn resolve_column_entry_decodes_sort_order_only_for_btree() {
        let mut row = index_column_row(1, 5, "val");
        row.indoption_bits = Some(1); // DESC NULLS LAST
        let btree_entry = resolve_column_entry(&row, "btree", None);
        assert_eq!(btree_entry.sort_order, Some(SortOrder::Desc));
        let gist_entry = resolve_column_entry(&row, "gist", None);
        assert_eq!(gist_entry.sort_order, None);
        assert_eq!(gist_entry.nulls_order, None);
    }

    #[test]
    fn resolve_column_entry_reports_a_collation_override() {
        let mut row = index_column_row(1, 5, "b");
        row.collation = Some("C".to_string());
        let entry = resolve_column_entry(&row, "btree", None);
        assert_eq!(entry.collation.as_deref(), Some("C"));
    }

    #[test]
    fn build_index_columns_preserves_key_column_order_and_excludes_include_columns() {
        let rows = vec![
            index_column_row(1, 5, "last_name"),
            index_column_row(1, 6, "first_name"),
            include_column_row(1, 7, "extra"),
        ];
        let columns = build_index_columns(&rows, "btree", None);
        let names: Vec<Option<&str>> = columns.iter().map(|c| c.target().column()).collect();
        assert_eq!(names, [Some("last_name"), Some("first_name")]);
    }

    #[test]
    fn build_index_columns_consumes_expression_text_in_order_for_expression_positions() {
        let rows = vec![index_column_row(1, 0, "lower"), index_column_row(1, 3, "c")];
        let columns = build_index_columns(&rows, "btree", Some("lower(a)"));
        assert_eq!(columns[0].target().expression(), Some("lower(a)"));
        assert_eq!(columns[1].target().column(), Some("c"));
    }

    #[test]
    fn include_columns_collects_only_non_key_positions_in_order() {
        let rows = vec![
            index_column_row(1, 5, "c"),
            include_column_row(1, 6, "d"),
            include_column_row(1, 7, "e"),
        ];
        assert_eq!(include_columns(&rows), ["d".to_string(), "e".to_string()]);
    }

    // -- build_exclusion_elements --

    #[test]
    fn build_exclusion_elements_zips_operators_by_position() {
        let rows = vec![index_column_row(1, 5, "a"), index_column_row(1, 6, "b")];
        let operators = vec!["=".to_string(), "&&".to_string()];
        let elements = build_exclusion_elements(&rows, "gist", None, &operators);
        assert_eq!(elements[0].operator(), "=");
        assert_eq!(elements[0].target().column(), Some("a"));
        assert_eq!(elements[1].operator(), "&&");
        assert_eq!(elements[1].target().column(), Some("b"));
    }

    // -- to_deferrability / to_referential_action / to_delete_action / to_match_type --

    #[test]
    fn to_deferrability_builds_not_deferrable() {
        assert_eq!(to_deferrability(false, false), Deferrability::NotDeferrable);
    }

    #[test]
    fn to_deferrability_builds_deferrable_initially_deferred() {
        assert_eq!(
            to_deferrability(true, true),
            Deferrability::Deferrable {
                initially_deferred: true
            }
        );
    }

    #[test]
    fn to_referential_action_decodes_every_known_code() {
        assert_eq!(to_referential_action("a"), ReferentialAction::NoAction);
        assert_eq!(to_referential_action("r"), ReferentialAction::Restrict);
        assert_eq!(to_referential_action("c"), ReferentialAction::Cascade);
        assert_eq!(to_referential_action("n"), ReferentialAction::SetNull);
        assert_eq!(to_referential_action("d"), ReferentialAction::SetDefault);
    }

    #[test]
    fn to_referential_action_falls_back_to_no_action_on_an_unrecognized_code() {
        assert_eq!(to_referential_action("?"), ReferentialAction::NoAction);
    }

    #[test]
    fn to_delete_action_folds_in_set_columns_for_set_null() {
        let action = to_delete_action("n", Some(vec!["y".to_string()]));
        assert_eq!(action.action(), ReferentialAction::SetNull);
        assert_eq!(action.set_columns(), Some(&["y".to_string()][..]));
    }

    #[test]
    fn to_delete_action_folds_in_set_columns_for_set_default() {
        let action = to_delete_action("d", Some(vec!["y".to_string()]));
        assert_eq!(action.action(), ReferentialAction::SetDefault);
        assert_eq!(action.set_columns(), Some(&["y".to_string()][..]));
    }

    #[test]
    fn to_delete_action_a_bare_set_null_carries_no_column_list() {
        let action = to_delete_action("n", None);
        assert_eq!(action.set_columns(), None);
    }

    #[test]
    fn to_delete_action_ignores_set_columns_for_non_set_actions() {
        let action = to_delete_action("c", Some(vec!["y".to_string()]));
        assert_eq!(action.action(), ReferentialAction::Cascade);
        assert_eq!(action.set_columns(), None);
    }

    #[test]
    fn to_match_type_decodes_every_known_code() {
        assert_eq!(to_match_type("f"), MatchType::Full);
        assert_eq!(to_match_type("p"), MatchType::Partial);
        assert_eq!(to_match_type("s"), MatchType::Simple);
    }

    // -- to_check_kind --

    #[test]
    fn to_check_kind_unwraps_a_valid_check_expression() {
        let mut row = constraint_row(1, "customers", "chk", "c");
        row.check_definition = Some("CHECK (credit_limit <= 1000000)".to_string());
        match to_check_kind(&row).unwrap() {
            ConstraintKind::Check(details) => {
                assert_eq!(details.expression(), "credit_limit <= 1000000");
                assert!(!details.not_valid());
                assert!(!details.no_inherit());
            }
            _ => panic!("expected Check"),
        }
    }

    #[test]
    fn to_check_kind_reads_standard_conforming_deparser_output_exactly() {
        // Captured from disposable postgres:14 and postgres:17 containers
        // under the default `standard_conforming_strings = on`:
        // `SELECT pg_get_constraintdef(oid, true) FROM pg_constraint ...`.
        let expression = r"POSITION(('\'::text) IN (name)) = 0 AND name !~~ '%--%'::text";
        for (suffix, not_valid, no_inherit) in [
            ("", false, false),
            (" NOT VALID", true, false),
            (" NO INHERIT", false, true),
        ] {
            let mut row = constraint_row(1, "t", "chk", "c");
            row.check_definition = Some(format!("CHECK ({expression}){suffix}"));
            row.convalidated = !not_valid;
            row.connoinherit = no_inherit;
            match to_check_kind(&row).unwrap() {
                ConstraintKind::Check(details) => {
                    assert_eq!(details.expression(), expression, "suffix: {suffix:?}");
                    assert_eq!(details.not_valid(), not_valid);
                    assert_eq!(details.no_inherit(), no_inherit);
                }
                _ => panic!("expected Check"),
            }
        }
    }

    #[test]
    fn to_check_kind_reports_not_valid_and_no_inherit() {
        let mut row = constraint_row(1, "customers", "chk", "c");
        row.check_definition = Some("CHECK (x > 0) NO INHERIT".to_string());
        row.convalidated = false;
        row.connoinherit = true;
        match to_check_kind(&row).unwrap() {
            ConstraintKind::Check(details) => {
                assert!(details.not_valid());
                assert!(details.no_inherit());
            }
            _ => panic!("expected Check"),
        }
    }

    #[test]
    fn to_check_kind_returns_none_when_the_definition_text_is_missing() {
        let row = constraint_row(1, "customers", "chk", "c");
        assert_eq!(to_check_kind(&row), None);
    }

    // -- to_constraint (end to end per kind) --

    fn empty_context() -> ConstraintContext<'static> {
        ConstraintContext {
            local_columns: vec![],
            referenced_columns: vec![],
            delete_set_columns: None,
            exclusion_operators: vec![],
            backing_index: None,
            backing_index_columns: &[],
        }
    }

    #[test]
    fn to_constraint_builds_a_primary_key_with_include_columns_from_its_backing_index() {
        let row = constraint_row(1, "customers", "customers_pkey", "p");
        let index = index_row(10, "customers_pkey", "btree");
        let columns = vec![include_column_row(10, 2, "extra")];
        let ctx = ConstraintContext {
            local_columns: vec!["id".to_string()],
            backing_index: Some(&index),
            backing_index_columns: &columns,
            ..empty_context()
        };
        let constraint = to_constraint(row, &ctx).unwrap();
        match constraint.kind() {
            ConstraintKind::PrimaryKey {
                columns, include, ..
            } => {
                assert_eq!(columns, &["id".to_string()]);
                assert_eq!(include, &["extra".to_string()]);
            }
            _ => panic!("expected PrimaryKey"),
        }
    }

    #[test]
    fn to_constraint_builds_a_unique_constraint_with_nulls_not_distinct() {
        let row = constraint_row(2, "customers", "customers_email_key", "u");
        let mut index = index_row(11, "customers_email_key", "btree");
        index.nulls_not_distinct = true;
        let ctx = ConstraintContext {
            local_columns: vec!["email".to_string()],
            backing_index: Some(&index),
            ..empty_context()
        };
        let constraint = to_constraint(row, &ctx).unwrap();
        match constraint.kind() {
            ConstraintKind::Unique {
                nulls_not_distinct, ..
            } => assert!(nulls_not_distinct),
            _ => panic!("expected Unique"),
        }
    }

    #[test]
    fn to_constraint_builds_a_foreign_key_with_a_set_null_column_list() {
        let mut row = constraint_row(3, "orders", "orders_customer_fk", "f");
        row.ref_schema = Some("sales".to_string());
        row.ref_table = Some("customers".to_string());
        row.confdeltype = "n".to_string();
        let ctx = ConstraintContext {
            local_columns: vec!["customer_id".to_string()],
            referenced_columns: vec!["customer_id".to_string()],
            delete_set_columns: Some(vec!["customer_id".to_string()]),
            ..empty_context()
        };
        let constraint = to_constraint(row, &ctx).unwrap();
        match constraint.kind() {
            ConstraintKind::ForeignKey {
                referenced_table,
                on_delete,
                ..
            } => {
                assert_eq!(referenced_table.qualified_name(), "sales.customers");
                assert!(!referenced_table.external());
                assert_eq!(on_delete.action(), ReferentialAction::SetNull);
                assert_eq!(
                    on_delete.set_columns(),
                    Some(&["customer_id".to_string()][..])
                );
            }
            _ => panic!("expected ForeignKey"),
        }
    }

    #[test]
    fn to_constraint_builds_a_not_valid_foreign_key() {
        let mut row = constraint_row(4, "child", "child_fk", "f");
        row.ref_schema = Some("public".to_string());
        row.ref_table = Some("parent".to_string());
        row.convalidated = false;
        let constraint = to_constraint(row, &empty_context()).unwrap();
        match constraint.kind() {
            ConstraintKind::ForeignKey { not_valid, .. } => assert!(not_valid),
            _ => panic!("expected ForeignKey"),
        }
    }

    #[test]
    fn to_constraint_skips_a_foreign_key_with_no_resolved_referenced_table() {
        let row = constraint_row(5, "orders", "orders_fk", "f");
        assert_eq!(to_constraint(row, &empty_context()), None);
    }

    #[test]
    fn to_constraint_builds_an_exclusion_constraint_from_its_backing_index() {
        let row = constraint_row(6, "promotions", "promotions_excl", "x");
        let index = index_row(12, "promotions_excl", "gist");
        let columns = vec![
            index_column_row(12, 3, "product_id"),
            index_column_row(12, 4, "during"),
        ];
        let ctx = ConstraintContext {
            backing_index: Some(&index),
            backing_index_columns: &columns,
            exclusion_operators: vec!["=".to_string(), "&&".to_string()],
            ..empty_context()
        };
        let constraint = to_constraint(row, &ctx).unwrap();
        match constraint.kind() {
            ConstraintKind::Exclusion {
                using, elements, ..
            } => {
                assert_eq!(using.as_str(), "gist");
                assert_eq!(elements.len(), 2);
                assert_eq!(elements[0].operator(), "=");
                assert_eq!(elements[1].operator(), "&&");
            }
            _ => panic!("expected Exclusion"),
        }
    }

    #[test]
    fn to_constraint_skips_an_exclusion_constraint_with_no_backing_index() {
        let row = constraint_row(7, "promotions", "promotions_excl", "x");
        assert_eq!(to_constraint(row, &empty_context()), None);
    }

    #[test]
    fn to_constraint_skips_a_row_with_an_unrecognized_contype() {
        let row = constraint_row(8, "customers", "mystery", "?");
        assert_eq!(to_constraint(row, &empty_context()), None);
    }

    #[test]
    fn to_constraint_skips_a_row_whose_name_is_blank_once_trimmed() {
        let row = constraint_row(9, "customers", "   ", "p");
        assert_eq!(to_constraint(row, &empty_context()), None);
    }

    #[test]
    fn to_constraint_mints_an_oid_anchored_id() {
        let row = constraint_row(42, "customers", "customers_pkey", "p");
        let constraint = to_constraint(row, &empty_context()).unwrap();
        assert_eq!(constraint.id().as_str(), "con_42");
    }

    // -- to_standalone_index --

    #[test]
    fn to_standalone_index_builds_a_partial_expression_index() {
        let mut row = index_row(20, "products_active_idx", "btree");
        row.predicate = Some("active".to_string());
        let columns = vec![index_column_row(20, 5, "sku")];
        let index = to_standalone_index(&row, &columns).unwrap();
        assert_eq!(index.predicate(), Some("active"));
        assert_eq!(index.columns()[0].target().column(), Some("sku"));
    }

    #[test]
    fn to_standalone_index_mints_an_oid_anchored_id() {
        let row = index_row(99, "idx", "btree");
        let index = to_standalone_index(&row, &[]).unwrap();
        assert_eq!(index.id().as_str(), "idx_99");
    }

    #[test]
    fn to_standalone_index_skips_a_row_whose_name_is_blank_once_trimmed() {
        let row = index_row(21, "   ", "btree");
        assert_eq!(to_standalone_index(&row, &[]), None);
    }

    // -- assemble --

    #[test]
    fn assemble_folds_a_primary_keys_backing_index_and_excludes_it_from_standalone_indexes() {
        let mut pk_row = constraint_row(1, "customers", "customers_pkey", "p");
        pk_row.conindid = 100;
        let mut standalone_row = index_row(200, "customers_name_idx", "btree");
        standalone_row.schema_name = "sales".to_string();
        standalone_row.table_name = "customers".to_string();
        let mut backing_row = index_row(100, "customers_pkey", "btree");
        backing_row.schema_name = "sales".to_string();
        backing_row.table_name = "customers".to_string();

        let (constraints, indexes) = assemble(
            vec![pk_row],
            HashMap::from([(1, vec!["id".to_string()])]),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            vec![backing_row, standalone_row],
            HashMap::new(),
        );

        let key = ("sales".to_string(), "customers".to_string());
        assert_eq!(constraints.get(&key).unwrap().len(), 1);
        let index_names: Vec<&str> = indexes
            .get(&key)
            .unwrap()
            .iter()
            .map(|i| i.name().as_str())
            .collect();
        assert_eq!(
            index_names,
            ["customers_name_idx"],
            "the primary key's own backing index must not also appear as a standalone Index"
        );
    }

    #[test]
    fn assemble_never_folds_a_foreign_keys_own_conindid_as_a_backing_index() {
        // Module docs above: a foreign key's own conindid names the
        // *referenced* table's supporting index, not one of its own --
        // that index must still surface as a standalone Index if nothing
        // else claims it.
        let mut fk_row = constraint_row(1, "child", "child_fk", "f");
        fk_row.ref_schema = Some("public".to_string());
        fk_row.ref_table = Some("parent".to_string());
        fk_row.conindid = 100; // parent's own PK index -- not this FK's.
        let mut parent_pk_index = index_row(100, "parent_pkey", "btree");
        parent_pk_index.schema_name = "public".to_string();
        parent_pk_index.table_name = "parent".to_string();

        let (_, indexes) = assemble(
            vec![fk_row],
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            vec![parent_pk_index],
            HashMap::new(),
        );

        let key = ("public".to_string(), "parent".to_string());
        assert_eq!(
            indexes.get(&key).unwrap().len(),
            1,
            "parent_pkey must still surface as parent's own standalone/backing index, not be \
             silently dropped as if it belonged to the foreign key"
        );
    }

    #[test]
    fn assemble_excludes_partition_clone_rows_from_constraints_but_still_uses_their_own_conindid_for_backing_index_exclusion()
     {
        // Mirrors the live sales.orders / sales.orders_2024 shape
        // (module docs above): a real, top-level PK (conparentid = 0)
        // plus its own per-partition clone (conparentid = the real
        // row's own oid), each backed by its own distinct physical
        // index.
        let mut parent_pk = constraint_row(1, "orders", "orders_pkey", "p");
        parent_pk.conindid = 100;
        let mut clone_pk = constraint_row(2, "orders_2024", "orders_2024_pkey", "p");
        clone_pk.conparentid = 1;
        clone_pk.conindid = 200;

        let mut parent_index = index_row(100, "orders_pkey", "btree");
        parent_index.table_name = "orders".to_string();
        let mut clone_index = index_row(200, "orders_2024_pkey", "btree");
        clone_index.table_name = "orders_2024".to_string();

        let (constraints, indexes) = assemble(
            vec![parent_pk, clone_pk],
            HashMap::from([(1, vec!["order_id".to_string()])]),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            vec![parent_index, clone_index],
            HashMap::new(),
        );

        let orders_key = ("sales".to_string(), "orders".to_string());
        let orders_2024_key = ("sales".to_string(), "orders_2024".to_string());

        assert_eq!(
            constraints.get(&orders_key).unwrap().len(),
            1,
            "only the real, top-level PK declaration becomes a Constraint"
        );
        assert!(
            !constraints.contains_key(&orders_2024_key),
            "the partition-clone PK row must not be materialized as its own Constraint at all"
        );
        assert!(
            indexes
                .get(&orders_2024_key)
                .is_none_or(|indexes| indexes.is_empty()),
            "orders_2024's own physical backing index must still be excluded from its \
             standalone indexes, even though its owning constraint row was filtered out of \
             Constraint materialization"
        );
    }

    // -- fold_constraints_and_indexes --

    fn empty_table(table_name: &str) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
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
        )
    }

    #[test]
    fn fold_constraints_and_indexes_replaces_only_constraints_and_indexes() {
        let tables = vec![(name("sales"), empty_table("customers"))];
        let key = ("sales".to_string(), "customers".to_string());
        let constraint = Constraint::new(
            id("con_1"),
            name("customers_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let constraints_by_table = HashMap::from([(key.clone(), vec![constraint])]);
        let indexes_by_table: IndexesByTable = HashMap::new();

        let folded = fold_constraints_and_indexes(tables, &constraints_by_table, &indexes_by_table);

        assert_eq!(folded.len(), 1);
        let (schema, table) = &folded[0];
        assert_eq!(schema.as_str(), "sales");
        assert_eq!(table.name().as_str(), "customers");
        assert_eq!(table.constraints().len(), 1);
        assert!(table.indexes().is_empty());
        assert!(table.triggers().is_empty());
        assert!(table.rls_policies().is_empty());
    }

    #[test]
    fn fold_constraints_and_indexes_leaves_a_table_with_no_matching_key_untouched() {
        let tables = vec![(name("sales"), empty_table("orphan"))];
        let folded = fold_constraints_and_indexes(tables, &HashMap::new(), &HashMap::new());
        assert!(folded[0].1.constraints().is_empty());
        assert!(folded[0].1.indexes().is_empty());
    }

    #[test]
    fn fold_constraints_and_indexes_preserves_partitioning_and_row_security() {
        use pg_schema_core::model::{PartitionStrategy, Partitioning};

        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            Some("a comment".to_string()),
            true,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(true, true),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                vec!["order_date".to_string()],
            )),
            None,
        );
        let folded = fold_constraints_and_indexes(
            vec![(name("sales"), table)],
            &HashMap::new(),
            &HashMap::new(),
        );
        let (_, rebuilt) = &folded[0];
        assert_eq!(rebuilt.comment(), Some("a comment"));
        assert!(rebuilt.unlogged());
        assert!(rebuilt.row_security().enabled());
        assert!(rebuilt.row_security().forced());
        assert_eq!(rebuilt.partition_strategy(), Some(PartitionStrategy::Range));
    }
}
