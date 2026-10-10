//! PostgreSQL 14+ DDL text for an ordered [`ChangeSet`]
//! (`specs/ddl-generation/tasks.md` tasks 10 to 13: the CREATE forms of
//! every entity kind; task 14: the ALTER and DROP forms of a diff script).

use super::change::{Change, ChangeOp, ChangeSet};
use crate::editing::{EntityKind, input_argument_types, is_bare_identifier};
use crate::model::{
    Argument, ArgumentMode, CheckOption, Column, ColumnGenerationRule, ColumnOrExpression,
    CompositeType, Constraint, ConstraintKind, Deferrability, DomainType, EnumType, Extension,
    Function, IdentityGeneration, Index, Language, MatchType, MaterializedView, NullsOrder,
    ObjectName, ParallelSafety, PartitionStrategy, PolicyCommand, Procedure, Reference,
    ReferentialAction, RlsPolicy, RoutineSecurity, SchemaModel, Sequence, SortOrder, SourceCode,
    Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
};
use std::collections::{BTreeMap, HashSet};

mod alter;
mod caveats;

pub(super) use caveats::caveats;

/// The script of `changes`, the [`super::order`](fn@super::order)ed
/// change set from `base_schemas` and `base_extensions` to `target_schemas`
/// and `target_extensions`: each change's statements in change order, each
/// statement ended by `;` and a newline. An empty change set is an empty
/// script.
///
/// A change carries only an identity, so what it creates or alters is read
/// from the target model, matched by name: an extension among
/// `target_extensions`; a schema by its name; a table, view, materialized
/// view, sequence, enum, domain, or composite within that schema; a column,
/// constraint, trigger, or RLS policy within that table; an index within
/// the table or materialized view holding it. A function or procedure is
/// matched by its name and the identity's id, since the overloads of one
/// name share it. What an alter was and what a drop drops are read from
/// the base model the same way, through the renames of the change set
/// (Alters, Drops). Precondition, as for [`super::order`](fn@super::order):
/// every change is one the diff of these models produced; a change whose
/// entity a model it reads does not hold emits nothing.
///
/// Rendered: the [`ChangeOp::Create`], [`ChangeOp::Alter`], and
/// [`ChangeOp::Drop`] of every kind, and the two statements of every
/// deferred change ([`ChangeSet::deferred_closings`]). What a statement
/// cannot express, what PostgreSQL refuses or may refuse in it, and what a
/// rebuild destroys are [`super::WarningKind`]s that
/// [`super::assemble`](fn@super::assemble) lists with the script; below,
/// each such limit names its kind.
///
/// A deferred change's opening is emitted at its own position, and its
/// closing right after the change at [`super::DeferredClosing::after`],
/// closings after one change in the order the change set lists them.
///
/// One change, its own statements, so that the order of the change set is
/// the order of the script. A table the change set creates is created with
/// its columns, so the create of each of its columns emits nothing; a
/// column added to a table that exists is its own `ADD COLUMN`, ordered
/// after the column before it, so that the columns keep the model's order:
/// - an extension: `CREATE EXTENSION IF NOT EXISTS name WITH SCHEMA` its
///   install schema `VERSION` its version, then its comment. `IF NOT
///   EXISTS`, as `pg_dump` writes it and as a schema is created; `VERSION`,
///   which `pg_dump` leaves out, because the model records the version and
///   the script would otherwise install the server's default one. The
///   order between extensions is not modeled: a dependent that sorts
///   before what it requires (`bool_plperl`, `hstore_plperl`, or
///   `jsonb_plperl` before `plperl`) fails on an empty database
///   ([`super::WarningKind::ExtensionOrderUnmodeled`]);
/// - a schema: `CREATE SCHEMA IF NOT EXISTS`, then its comment. `IF NOT
///   EXISTS` because a fresh PostgreSQL 14–17 database already holds
///   `public`, so a full-generation script of a model holding `public`
///   still applies to an empty database; a diff script creates only a
///   schema its base lacks, where the clause changes nothing;
/// - a sequence: `CREATE [UNLOGGED] SEQUENCE name AS type` with every
///   option, `START WITH`, `INCREMENT BY`, `MINVALUE`, `MAXVALUE`, `CACHE`,
///   and `CYCLE` or `NO CYCLE`, as an identity column states them, then its
///   comment, then `ALTER SEQUENCE … OWNED BY` its owning column, as
///   `pg_dump` writes it. `CREATE UNLOGGED SEQUENCE` is PostgreSQL 15+
///   syntax, emitted whenever the sequence is unlogged; PostgreSQL 14
///   rejects it ([`super::WarningKind::RequiresPostgres15`], as for every
///   PostgreSQL 15+ form below). Deferred, its opening is the create and the
///   comment and its closing the `OWNED BY`
///   ([`super::order`](fn@super::order), Deferral). The owning column is
///   spelled by the schema, table, and column of the target model whose
///   names, joined by dots, are the reference's qualified name, and
///   otherwise by that name split at its first and its last dot.
///   PostgreSQL rejects `OWNED BY` a column of a table in another schema
///   than the sequence's (`sequence must be in same schema as table it is
///   linked to`; [`super::WarningKind::OwnedByAcrossSchemas`]);
/// - an enum: `CREATE TYPE name AS ENUM (…)`, each label a literal, in the
///   model's order, then its comment;
/// - a domain: `CREATE DOMAIN name AS` its base type, `COLLATE`, `DEFAULT
///   (expression)`, parenthesized as a column's default is (Generation
///   rules), `NOT NULL`, and each valid check as `[CONSTRAINT name] CHECK
///   (expression)`, then each check not yet valid as `ALTER DOMAIN … ADD
///   [CONSTRAINT name] CHECK (expression) NOT VALID`, since PostgreSQL
///   14–17 reject `NOT VALID` in `CREATE DOMAIN`, then its comment;
/// - a composite: `CREATE TYPE name AS (…)`, each attribute its name, type,
///   and collation, then its comment and its attributes' comments;
/// - a table: `CREATE [UNLOGGED] TABLE name (…)` listing every column of
///   it, or, for a partition, `CREATE [UNLOGGED] TABLE name PARTITION OF`
///   its parent, the column options it holds beyond the parent's
///   (Partitions), and its bound as stored (`FOR VALUES …` or `DEFAULT`); then,
///   for a partitioned table, `PARTITION BY RANGE`, `LIST`, or `HASH` and
///   its key entries as stored, `pg_get_partkeydef`'s pieces. The key and
///   the bound are not checked: an empty key (`PARTITION BY RANGE ()`), a
///   blank entry, or an entry naming a column the table lacks, as a column
///   or inside an expression, fails at the server
///   ([`super::WarningKind::PartitionKeyInvalid`] for all but an
///   expression, which is not parsed; `docs/decisions.md`,
///   `partitionkey-empty-residue` and
///   `partition-key-expression-entry-on-column-delete`); then, for a
///   partition, each default it drops (Partitions); then its
///   comment, its columns' comments, and `ENABLE ROW LEVEL SECURITY` and
///   `FORCE ROW LEVEL SECURITY` for each flag set (they are independent,
///   [`crate::model::RowSecurity`]). The parent is spelled as a foreign
///   key's referenced table is (Constraints); what a partition takes from
///   it is not stated again (Partitions);
/// - a column added to a table that exists: `ALTER TABLE … ADD COLUMN`,
///   then its comment. A column, listed or added, is its name, its
///   `dataType` verbatim (`format_type()`'s spelling,
///   `docs/reference/model-files.md`), its collation, `NOT NULL`, and its
///   generation rule;
/// - a constraint: `ALTER TABLE … ADD CONSTRAINT name` with its definition,
///   ordered after every column of its table and, for a foreign key, after
///   every key of the table it references, unless it is a partition's
///   inherited check (Partitions);
/// - an index: `CREATE [UNIQUE] INDEX name ON relation USING method (…)`,
///   unless it is a partition's clone of its parent's (Partitions);
/// - a view: `CREATE VIEW name [WITH (…)] AS` its query, then its comment
///   and its columns' comments;
/// - a materialized view: `CREATE MATERIALIZED VIEW name AS` its query
///   `[WITH NO DATA]`, then its comment and its columns' comments; its
///   indexes are their own changes;
/// - a function or procedure: `CREATE FUNCTION` or `CREATE PROCEDURE` with
///   its arguments, attributes, settings, and body, then its comment;
/// - a trigger: `CREATE [CONSTRAINT] TRIGGER`, then `ALTER TABLE … DISABLE
///   TRIGGER` when it is disabled, then its comment, unless it is a
///   partition's clone of its parent's (Partitions);
/// - an RLS policy, as `pg_dump` writes it: `CREATE POLICY name ON table`,
///   then `AS RESTRICTIVE` for a restrictive one, `FOR` its command unless
///   it is `ALL`, `TO` its roles unless it has none (`PUBLIC`), `USING
///   (…)` and `WITH CHECK (…)` where set, each clause as stored, then its
///   comment.
///
/// Partitions: PostgreSQL gives a partition what its parent holds, when
/// either is created and when the parent gains it later, so what a
/// partition takes from its parent emits nothing, since stating it again
/// fails or doubles it. The model holds a partition's inherited checks and
/// index clones because introspection keeps them: it drops a constraint
/// row only where `conparentid` is set, which an inherited check's is not
/// (`conislocal` false, `coninhcount` 1), and an index whatever its
/// `pg_inherits` parent. That contradicts `docs/reference/model-files.md`,
/// under which a partition's arrays hold only its own; under that shape the
/// index rule below would leave out an index the partition declares on its
/// own alike one of its parent's. Introspection is not this module's to
/// change; the mismatch and its remedy are recorded in `docs/decisions.md`,
/// `partition-inherited-items-introspected`. What a partition takes:
/// - its columns: PostgreSQL rejects `ADD COLUMN` on a partition, and a
///   column added to a partitioned table reaches its partitions through
///   the parent's `ADD COLUMN`. A column added to a partition that exists
///   emits nothing, its comment included: no order edge puts a partition's
///   column after its parent's `ADD COLUMN`, and `COMMENT ON COLUMN` on a
///   column not yet added fails (`column … does not exist`);
/// - a check named as a check of its parent, which the partition inherits
///   under that name; adding it after the parent's fails (`constraint …
///   already exists`);
/// - an index defined as an index of its parent, its uniqueness, method,
///   key elements, `INCLUDE`, `NULLS NOT DISTINCT`, and predicate alike:
///   PostgreSQL clones each parent index onto each partition, or attaches
///   one the partition already holds, under a name it generates. Of the
///   partition's indexes defined alike, the first in the model's order, as
///   many as the parent holds, emit nothing; created after the parent's,
///   one fails when its name is the generated one (`relation … already
///   exists`) and is a second index otherwise. The name is not matched,
///   being generated, so a clone under another name than the generated
///   one, attached or renamed, is created under the generated name, not
///   its own ([`super::WarningKind::PartitionIndexRenamed`];
///   `docs/decisions.md`, `partition-inherited-items-introspected`, names
///   task 17's exclusion);
/// - a trigger named as a `FOR EACH ROW` trigger of its parent: PostgreSQL
///   clones every row trigger under the parent trigger's name, so a
///   partition holds no other trigger of that name, and creating it again
///   fails (`trigger … already exists`). PostgreSQL 15+ reads such a clone
///   back as a trigger of the partition.
///
/// The parent is the target model's table whose schema and table names,
/// joined by a dot, are the partition's reference, in whichever schema it
/// sits; each match is against that immediate parent, which holds what it
/// takes from its own; with no such table, nothing is matched, so the
/// partition's inherited checks, index clones, and row-trigger clones are
/// stated again and fail (`constraint … already exists`, `relation …
/// already exists`; [`super::WarningKind::PartitionParentOutsideModel`]),
/// and task 17 excludes the case (`docs/decisions.md`,
/// `partition-inherited-items-introspected`).
/// What a partition's columns hold of their own on top of the parent's
/// column of the same name is stated: `PARTITION OF parent (column NOT NULL DEFAULT
/// (…), …)` lists each column with `NOT NULL` where the parent's column is
/// nullable and `DEFAULT (…)` where its default differs from the parent's,
/// since `PARTITION OF` copies the parent's `NOT NULL` and defaults; and a
/// column holding no default where the parent's column holds one is
/// `ALTER TABLE … ALTER COLUMN … DROP DEFAULT` after the create. A
/// partition column that is nullable where the parent's is `NOT NULL` is
/// a state PostgreSQL refuses, and is not stated. A cloned trigger's own
/// comment and disabled state are lost: they would have to follow the
/// parent's trigger, an edge [`super::order`](fn@super::order) does not
/// draw ([`super::WarningKind::ClonedTriggerStateLost`]).
///
/// Views: the query is the stored definition, `pg_get_viewdef` text that
/// ends in `;`, written on the line after `AS` with that `;` and any
/// whitespace after it removed, as `pg_dump` writes it, so that the check
/// option can follow: `WITH LOCAL CHECK OPTION` or `WITH CASCADED CHECK
/// OPTION`. The options are `security_barrier=true` and
/// `security_invoker=true`, each where the model sets it. A deferred view
/// create opens as `CREATE VIEW name AS SELECT NULL::type AS column, …`,
/// each of its columns typed as the model types it and the query reading
/// nothing, and closes as `CREATE OR REPLACE VIEW` with its options, query,
/// and check option, then its comments, as `pg_dump` breaks a view cycle.
/// The options belong to the closing because `CREATE OR REPLACE VIEW`
/// replaces a view's options with the ones it states, and a check option
/// needs the real query, which a placeholder query is not. A placeholder
/// column takes its type's default collation: the model records no
/// collation for a view's column (`docs/reference/model-files.md`, View
/// `columns`), and PostgreSQL 15+ refuses to replace a view whose column
/// collation changes, so the closing of a view whose column has another
/// collation fails there. The limit is recorded and deferred
/// (`docs/decisions.md`, `deferred-view-column-collation`;
/// [`super::WarningKind::DeferredViewCollation`]).
///
/// Routines, as `pg_get_functiondef` writes them, on one line:
/// `name(arguments)`, each argument as its mode (`IN` left unstated), name,
/// type, and `DEFAULT` expression where set, a `table`-mode argument
/// becoming a column of `RETURNS TABLE (…)`; a function's `RETURNS
/// [SETOF] type` otherwise; `LANGUAGE`; then, where each differs from the
/// default, `IMMUTABLE` or `STABLE`, `PARALLEL SAFE` or `PARALLEL
/// RESTRICTED`, `STRICT`, `SECURITY DEFINER`, `LEAKPROOF`, `COST` where it
/// differs from 1 for the `c` and `internal` languages and from 100
/// otherwise, and `ROWS` only for a set-returning function and where it is
/// positive and not 1000, since PostgreSQL refuses `ROWS` on any other
/// function and the editor lets a non-set function keep one; then each
/// setting. A setting is stored as `pg_proc.proconfig` holds it,
/// `name=value`, and written `SET name TO value`: the value of a variable
/// whose value is a list of names that the server quotes (`search_path`,
/// `temp_tablespaces`, and the `*_preload_libraries` and
/// `unix_socket_directories` lists, matched without regard to case) as one
/// literal per name, each `"…"` name unquoted, as `pg_dump` writes them,
/// since one literal for the whole list would name a single schema with a
/// comma in its name; any other value as one literal. An entry with no
/// `=`, which `proconfig` never holds, is read as a name with an empty
/// value. The
/// body: a SQL-standard body, which introspection reads from
/// `pg_get_function_sqlbody` as `BEGIN ATOMIC …` or `RETURN …` and which
/// only the `sql` language has, is written bare; any other body as `AS`
/// a dollar-quoted string, the tag `$function$` or `$procedure$` with an
/// `x` added until the body does not hold it. The comment names the
/// routine by its input argument types (`IN`, `INOUT`, `VARIADIC`), its
/// signature (`crate::editing`'s pairing key). A `c` routine's body is its
/// link symbol alone, the model carrying no library
/// (`docs/reference/model-files.md`), so its statement fails
/// ([`super::WarningKind::RoutineWithoutLibrary`]).
///
/// Triggers, as `pg_get_triggerdef` writes them: `BEFORE`, `AFTER`, or
/// `INSTEAD OF`, the events in the model's order joined by `OR`, `UPDATE`
/// followed by `OF` and its columns where set, `ON` the table; for a
/// constraint trigger, `FROM` its constraint table, `[NOT] DEFERRABLE` and
/// `INITIALLY DEFERRED` or `INITIALLY IMMEDIATE`, all stated; `REFERENCING
/// OLD TABLE AS … NEW TABLE AS …` where set; `FOR EACH ROW` or `FOR EACH
/// STATEMENT`; `WHEN (condition)`; and `EXECUTE FUNCTION` with each
/// argument a literal. The trigger function and the constraint table are
/// spelled by the names the target model splits their reference into, as
/// a foreign key's referenced table is (Constraints).
///
/// Constraints: a definition reads as `pg_get_constraintdef` writes it, so
/// that the script shows what a DBA reads back: `PRIMARY KEY`, `UNIQUE
/// [NULLS NOT DISTINCT]`, `FOREIGN KEY … REFERENCES`, `CHECK (expression)
/// [NO INHERIT]`, or `EXCLUDE USING method (element WITH operator, …)`,
/// then `INCLUDE (…)`, an exclusion's `WHERE (predicate)`, `DEFERRABLE
/// [INITIALLY DEFERRED]`, and `NOT VALID` where the model states each. A
/// foreign key states `MATCH`, `ON UPDATE`, and `ON DELETE` only where
/// they differ from `MATCH SIMPLE` and `NO ACTION`, with `ON DELETE`'s
/// column list where set. `MATCH PARTIAL` is stated as stored, although
/// PostgreSQL 14–17 reject it (`not yet implemented`); introspection never
/// records it ([`super::WarningKind::MatchPartial`]). `ADD CONSTRAINT` is
/// the one form that keeps `NOT VALID`: written inline in `CREATE TABLE`,
/// PostgreSQL validates the constraint at once. PostgreSQL 14–17 reject a
/// `NOT VALID` foreign key on a partitioned table (`cannot add NOT VALID
/// foreign key on partitioned table`;
/// [`super::WarningKind::NotValidForeignKeyOnPartitionedTable`]). The
/// referenced table is the target model's table whose schema and table
/// names, joined by a dot, are the reference's qualified name, so that a
/// name holding a dot is quoted whole; a table the model does not hold is
/// split at the name's first dot, as `crate::editing` splits one.
///
/// Indexes: a statement reads as `pg_get_indexdef` writes it, with the
/// relation always qualified: `USING method`, the key elements, `INCLUDE
/// (…)`, `NULLS NOT DISTINCT`, then `WHERE predicate`. A key element, of
/// an index or an exclusion constraint alike, is its column, or its
/// expression parenthesized, which every expression accepts; then
/// `COLLATE`, the operator class with its parameters as `(name=value, …)`
/// in name order, a value bare where `quote_ident()` leaves it so and a
/// literal otherwise, then `DESC` and `NULLS FIRST` or `NULLS LAST` only
/// where the nulls order differs from the direction's default (`NULLS
/// FIRST` for `DESC`, `NULLS LAST` otherwise); `ASC` is the default and
/// never stated. An operator class and an exclusion operator are stored
/// by bare name and resolve through the session's `search_path`, as a
/// collation does.
///
/// Generation rules: a default is `DEFAULT (expression)`, parenthesized
/// because a column constraint's `DEFAULT` takes only a restricted
/// expression (`b_expr`) and the stored `pg_get_expr` text of, say, `true
/// AND false` is not one; the server keeps the parse tree, so the
/// parentheses leave no trace on re-import. A generated column is
/// `GENERATED ALWAYS AS (expression) STORED`. An identity column states
/// its sequence's start, increment, bounds, cache, and cycle flag. The
/// sequence's data type cannot be stated there (PostgreSQL 14–17 reject
/// `AS` among identity options, the type being the column's), so a
/// sequence typed unlike its column — the two compared as stored — states
/// no option at all, since its bounds may not fit the column's type
/// ([`super::WarningKind::IdentityOptionsUnstated`]). Its persistence is
/// never stated: an identity sequence takes its table's on PostgreSQL 15+
/// and is always logged on 14, which has no `UNLOGGED` or `LOGGED` identity
/// option ([`super::WarningKind::IdentityPersistenceUnstated`]).
///
/// Spelling: an identifier is bare where PostgreSQL's `quote_ident()`
/// leaves it so, else double-quoted with each `"` doubled; a comment is a
/// literal as `quote_literal()` writes one, with an `E` prefix and doubled
/// backslashes when it holds a backslash, so it reads the same whatever
/// `standard_conforming_strings` is. Expression text is
/// emitted as stored, already qualified (`docs/reference/model-files.md`,
/// `dataType` convention), so the script assumes no `search_path`; a
/// collation is stored by name alone and resolves through the session's
/// ([`super::WarningKind::ResolvedThroughSearchPath`], as for an operator
/// class and an exclusion operator).
///
/// What the `ADD COLUMN` form cannot carry: a generated column whose
/// expression reads a column after it in the table's order, which a
/// `CREATE TABLE` listing every column accepts, fails as an `ADD COLUMN`
/// before that column exists, so a diff script adding both to a table
/// that exists fails. The dependency sits only in expression text, and no
/// statement adds a column before an existing one. The limit is recorded
/// (`docs/decisions.md`, `generated-column-forward-reference`;
/// [`super::WarningKind::GeneratedColumnBeforeAddedColumn`]), and a column
/// added before an existing one, or any other order the model gives the
/// columns of a table that exists, is not the order the script leaves
/// ([`super::WarningKind::ColumnOrderDiffers`]).
///
/// Alters: one alter, its statements, each written only where the base
/// and target entities differ: first `ALTER … RENAME TO` for a rename,
/// naming the entity by its base name, then the in-place forms, then each
/// comment that changes, as `COMMENT ON … IS NULL` when it is cleared. The
/// base entity of an alter is the one [`super::order`](fn@super::order)
/// matches: its `reconciled_from` for a rename, else the one of its name,
/// and for a function or procedure the one of its `reconciled_from` id or
/// else of the target's input argument types. The in-place forms:
/// - a schema: `ALTER SCHEMA … RENAME TO`;
/// - an extension: `ALTER EXTENSION … SET SCHEMA`, then `UPDATE TO` its
///   version. Whether it is relocatable is its version's control file's,
///   which no statement sets, so a change of it alone emits nothing;
/// - a sequence: `ALTER SEQUENCE …` with each option that changed, in the
///   order a create states them, then `SET LOGGED` or `SET UNLOGGED`
///   (PostgreSQL 15+ syntax, emitted whenever the flag changes;
///   PostgreSQL 14 rejects it), then `OWNED BY` its owning column or
///   `NONE`, only where the base owner, renamed, is not the target's: an
///   unchanged owner is not stated again. Deferred, the opening is
///   everything but `OWNED BY`, the closing `OWNED BY`. PostgreSQL checks
///   `MINVALUE` and `MAXVALUE` against the sequence's current value, which
///   the model does not hold, so raising `MINVALUE` above it or lowering
///   `MAXVALUE` below it fails, even on a sequence never used, whose current
///   value is its base start; an identity's `SET MINVALUE` and `SET
///   MAXVALUE` alike (column;
///   [`super::WarningKind::SequenceBoundsAgainstCurrentValue`]);
/// - an enum: each label the target inserts among the base's, which it
///   keeps in their order, as `ADD VALUE` after the label before it, or,
///   first, before the first base label; else each label it replaces, in
///   place, with one the base does not hold, as `RENAME VALUE`. PostgreSQL
///   accepts a label added in a transaction but refuses its use there
///   before the commit ([`super::WarningKind::EnumValueAdded`]);
/// - a domain: `SET DEFAULT (…)` or `DROP DEFAULT`, `SET NOT NULL` or `DROP
///   NOT NULL`, then, its checks compared as a multiset, `DROP CONSTRAINT`
///   for each check the target lacks, `VALIDATE CONSTRAINT` for each named
///   check it holds as valid where the base held it not yet valid, and
///   `ADD [CONSTRAINT name] CHECK (…) [NOT VALID]` for each one it adds;
/// - a composite: `DROP ATTRIBUTE` for each attribute the target lacks,
///   `ALTER ATTRIBUTE … TYPE … [COLLATE …]` for each one retyped, and `ADD
///   ATTRIBUTE` for each one added, matched by name, while the target lists
///   the kept attributes in their base order and the added ones after
///   them, the one order `ADD ATTRIBUTE` can give;
/// - a table: `SET LOGGED` or `SET UNLOGGED`; for a partition whose parent,
///   bound, or default flag changes, `ALTER TABLE` its base parent
///   `DETACH PARTITION`, then `ALTER TABLE` its target parent `ATTACH
///   PARTITION` with the bound as stored; then `ENABLE` or `DISABLE ROW
///   LEVEL SECURITY` and `FORCE` or `NO FORCE ROW LEVEL SECURITY`. A
///   changed partition strategy or key has no statement, PostgreSQL making
///   no table partitioned, or otherwise partitioned, in place
///   ([`super::WarningKind::PartitioningChanged`]; `docs/decisions.md`,
///   `partitioning-change-not-rebuilt`);
/// - a column: `RENAME COLUMN`; then the removals, `DROP IDENTITY`, `DROP
///   DEFAULT`, or `DROP EXPRESSION`; `DROP NOT NULL`; `TYPE` with its
///   collation, where its type, renamed, or collation changes; `SET NOT
///   NULL`; then `SET DEFAULT (…)`, `ADD GENERATED … AS IDENTITY (…)` as a
///   create states it, or, for an identity that stays, `SET GENERATED` and
///   `SET` each sequence option that changed, the options compared only
///   where the sequence is typed as its column, as a create states them.
///   `TYPE` states no `USING`, so a type with no implicit or assignment
///   cast from the base's (`text` to `integer`) fails; and a default the
///   column holds across the alter, the same or another expression, stays
///   in place during `TYPE`, which fails where that default has no
///   assignment cast to the new type, `USING` or not
///   ([`super::WarningKind::ColumnRetyped`]). `SET NOT NULL`, and a
///   created column's `ADD COLUMN … NOT NULL` with no default, fail on a
///   table holding a row whose column is null, which the model cannot see
///   ([`super::WarningKind::NotNullOnExistingRows`]). A
///   partitioned table's `SET DEFAULT`, and its `DROP DEFAULT` to no
///   default, read `ALTER TABLE ONLY`, so that each partition keeps its
///   own. A partition's column states what it holds of its own: `DROP NOT
///   NULL` where its base parent's column is nullable, `SET NOT NULL`, and
///   `SET DEFAULT (…)` or `DROP DEFAULT` between an expression and none,
///   each where it changes; its name, type, collation, and generation come
///   from its parent's, which PostgreSQL forbids changing on the partition
///   and propagates from the parent's own alter. PostgreSQL refuses `DROP
///   NOT NULL` with `ONLY` on a partitioned table that has partitions, so a
///   parent's `DROP NOT NULL` also removes a partition's own `NOT NULL`,
///   and a partition whose `NOT NULL` is unchanged in the model diverges
///   from it, the script applying
///   ([`super::WarningKind::PartitionNotNullDropped`]);
/// - a constraint: `RENAME CONSTRAINT`, then `VALIDATE CONSTRAINT` for a
///   foreign key or check that only becomes valid, or `ALTER CONSTRAINT`
///   with its deferrability, every part stated, for a foreign key whose
///   deferrability alone changes, the one kind PostgreSQL 14–17 alter so,
///   unless it is a partition's inherited check (Partitions);
/// - an index: `ALTER INDEX … RENAME TO`, unless it is a partition's clone
///   of its parent's (Partitions);
/// - a trigger: `ALTER TRIGGER … ON … RENAME TO`, then `ALTER TABLE …
///   ENABLE` or `DISABLE TRIGGER`, unless it is a partition's clone of its
///   parent's (Partitions);
/// - an RLS policy: `ALTER POLICY … RENAME TO`, then one `ALTER POLICY`
///   with `TO` its roles, or `PUBLIC`, where they change as a multiset,
///   and `USING (…)` and `WITH CHECK (…)` where each changes;
/// - a view: `ALTER VIEW … RENAME TO`, then `CREATE OR REPLACE VIEW` with
///   its options, query, and check option where any of them, its
///   dependencies, or its number of columns changes, which replaces the
///   view's options with the ones it states;
/// - a materialized view: `ALTER MATERIALIZED VIEW … RENAME TO`, then
///   `REFRESH MATERIALIZED VIEW [WITH NO DATA]` where it is populated, or
///   no longer, by the alter;
/// - a function or procedure: `ALTER FUNCTION` or `ALTER PROCEDURE`, named
///   by its base signature, `RENAME TO`, then `CREATE OR REPLACE` with
///   every attribute where any but its name or comment changes, which
///   replaces each attribute with the one it states.
///
/// Rebuilds: an alter PostgreSQL 14–17 cannot make in place drops the base
/// entity, named as it reads at that point, and creates the target one as a
/// create does, comments included: an enum whose labels change otherwise;
/// a domain whose base type, renamed, or collation changes, or that loses
/// a check with no name; a composite whose attributes change their order;
/// a column given a generated expression, or a new one, which PostgreSQL
/// 14–16 cannot set (`DROP COLUMN` and `ADD COLUMN`, so the column moves to
/// the end of its table and loses its data and what depends on it); a
/// constraint whose definition changes otherwise, its columns and
/// referenced table and columns renamed; an index whose definition changes,
/// its columns renamed; a trigger whose definition changes beyond its name,
/// enabled state, and comment; an RLS policy whose command or permissive
/// flag changes, or that loses a clause, which `ALTER POLICY` cannot remove;
/// a view whose columns, by name and type, renamed, are not the base's
/// followed by new ones, since `CREATE OR REPLACE VIEW` can only append
/// columns; a materialized view whose query, columns, or dependencies
/// change, with each of its indexes, so that an index change of it emits
/// nothing; a function whose return type or set flag, or a function or
/// procedure whose arguments' modes, names, or types change, or that loses
/// a default, none of which `CREATE OR REPLACE` accepts. A rebuilt primary
/// key, unique constraint, or unique index of columns alone drops first
/// each foreign key that may stand on it, one referencing its table by
/// those columns as a set, that the change set neither drops nor rebuilds,
/// and adds each back after it, as the base model holds it and named as it
/// reads at that point: PostgreSQL refuses to drop a key under a foreign
/// key, and one rebuilt or dropped has gone before it
/// ([`super::order`](fn@super::order), Edges). Where the change set
/// rebuilds or drops several keys on one table's columns, each such
/// foreign key drops once and is added back once (Drops). Those foreign
/// keys may be on other tables and are added back under lock. A key the
/// change set
/// replaces by a drop and a create, under a new name or of a new kind, is
/// not an alter (Drops). A rebuild states
/// no `CASCADE`, so it fails where another object depends on what it
/// drops, and the rebuilt object's data and grants are lost
/// ([`super::WarningKind::Rebuild`]). [`super::order`](fn@super::order) puts
/// the drops of a type's
/// readers before an enum, domain, or composite rebuild, and before a
/// composite attribute retyped in place, which PostgreSQL also refuses
/// while a column uses the composite; a reader altered, not dropped, to
/// stop using the type, such as a column retyped away from it, is not put
/// before it, and the type's statement can then fail
/// ([`super::WarningKind::TypeInUse`]). Likewise, a column retyped in place
/// while a view that reads it stands, altered or rebuilt but not dropped,
/// fails (`cannot alter type of a column used by a view or rule`), since
/// [`super::order`](fn@super::order) puts only the drops of a column's
/// readers before its alter and a view's alter after it
/// ([`super::WarningKind::ColumnRetypedUnderView`]). A deferred view alter
/// opens, renamed, with `CREATE OR
/// REPLACE VIEW` yielding the target's columns as placeholders, or, for a
/// rebuild, with `DROP VIEW` and a placeholder `CREATE VIEW` of the
/// target's columns; it closes with `CREATE OR REPLACE VIEW` with its query
/// and its comments. A deferred foreign key rebuild opens with its `DROP
/// CONSTRAINT` and closes with its `ADD CONSTRAINT`.
///
/// Renames: a reference the base entity holds is compared with the
/// target's as it reads once the change set's renames have run — a
/// renamed schema; table, view, materialized view, sequence, enum, domain,
/// or composite; column of a table; or function — so that an entity whose
/// only change is a renamed entity's new name emits nothing, PostgreSQL
/// following a rename by OID: a foreign key's referenced table and
/// columns, the columns of a key, index, or trigger's `UPDATE OF` list, a
/// partition's parent, a sequence's owner, a trigger's function and
/// constraint table, a view's dependencies, an extension's install schema,
/// and every `dataType` naming a type of the base model. Text is not
/// renamed: an expression, query, or body that names a renamed entity
/// still differs, and is replaced or rebuilt. An alter's statements name
/// its owner, and what its target entity references, by their target
/// names, which [`super::order`](fn@super::order) puts after the renames
/// that give them; a statement naming a base entity names it as it reads
/// at its position in the script, each rename before it applied.
///
/// Drops: `DROP SCHEMA`, `DROP EXTENSION`, `DROP SEQUENCE`, `DROP TYPE` for
/// an enum or composite, `DROP DOMAIN`, `DROP TABLE`, `DROP VIEW`, `DROP
/// MATERIALIZED VIEW`, `DROP FUNCTION` and `DROP PROCEDURE` with their
/// input argument types, `DROP INDEX`, `ALTER TABLE … DROP CONSTRAINT` and
/// `DROP COLUMN`, `DROP TRIGGER … ON`, and `DROP POLICY … ON`, each named as
/// it reads at its position in the script and none with `CASCADE`. The
/// members of a dropped table or materialized view are dropped before it,
/// as the change set orders them, since a later drop may wait on one, such
/// as a function a trigger fires, except what PostgreSQL drops with
/// something else:
/// - a column of a dropped table, unless its type is one the change set
///   drops, whose drop waits on it, since `DROP TABLE` removes the columns
///   and a column may not be droppable alone (a partition key column, or
///   one a generated column reads);
/// - a sequence owned by a column the change set drops, which that column's
///   drop, or its table's, removes;
/// - a partition's inherited check, index clone, row-trigger clone, and
///   column, which go with its parent's (Partitions).
///
/// A dropped primary key, unique constraint, or unique index of columns
/// alone and with no predicate drops first each foreign key that may stand
/// on it, as a rebuild does (Rebuilds), named and defined as it reads
/// there, its own alter in place, which runs before the drop, applied.
/// The drops and rebuilds of keys on one table's columns, a partition's
/// index clone left out (its statements are its parent's), and the creates
/// of keys there are taken together: each foreign key standing there drops
/// once, before the first drop or rebuild, and is added back once, after
/// the last where it is a rebuild, which leaves a key standing, or no
/// create follows it, and otherwise after the first create that follows
/// it. So a key replaced under a new name, of a new kind, or
/// by a unique index leaves no foreign key standing on nothing. A target
/// that keeps no key on those columns holds a foreign key nothing backs,
/// and its add fails. The model holds no `conindid`, which key a foreign
/// key stands on, so a drop or rebuild of any key on those columns drops
/// and adds back every foreign key on them, one another key backs
/// included, and each add of a valid one scans the referencing table again
/// under lock.
/// A primary key or unique constraint replaced by a unique index of its
/// name while a foreign key standing on it is altered in place has no
/// order: that alter follows the index, the index the key's drop, which
/// needs the alter before it, and the alter is not deferred
/// ([`super::order`](fn@super::order) returns an
/// [`super::OrderingError`]).
///
/// A deferred view drop opens with `CREATE OR REPLACE VIEW` yielding its
/// base columns as placeholders, so it no longer reads what it read, and
/// closes with `DROP VIEW`; a deferred sequence drop is its closing alone.
pub fn emit(
    changes: &ChangeSet,
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> String {
    let all = changes.changes();
    let target = Target::of(all, target_schemas, target_extensions);
    let base = alter::Base::new(all, base_schemas, base_extensions, &target);
    let mut deferred = vec![false; all.len()];
    let mut closings_after = vec![Vec::new(); all.len()];
    for closing in changes.deferred_closings() {
        deferred[closing.change()] = true;
        closings_after[closing.after()].push(closing.change());
    }
    let mut script = String::new();
    let mut push = |statements: Vec<String>| {
        for statement in statements {
            script.push_str(&statement);
            script.push_str(";\n");
        }
    };
    for (position, change) in all.iter().enumerate() {
        let part = if deferred[position] {
            Part::Opening
        } else {
            Part::Whole
        };
        push(statements(change, &target, &base, part, position));
        for &closed in &closings_after[position] {
            push(statements(
                &all[closed],
                &target,
                &base,
                Part::Closing,
                position + 1,
            ));
        }
    }
    script
}

/// For each change, whether it alters an enum, domain, or composite so
/// that a column still using the type makes it fail ([`emit`], Rebuilds),
/// which [`super::order`](fn@super::order) puts after the drops of the
/// type's readers.
pub(super) fn reshaped_types(
    changes: &[Change],
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Vec<bool> {
    each_change(
        changes,
        (base_schemas, base_extensions),
        (target_schemas, target_extensions),
        alter::reshapes_type,
    )
}

/// For each change, whether it alters a constraint into a foreign key that
/// is rebuilt ([`emit`], Rebuilds), whose `DROP CONSTRAINT` and `ADD
/// CONSTRAINT` [`super::order`](fn@super::order) may part as an opening
/// and a closing.
pub(super) fn rebuilt_foreign_keys(
    changes: &[Change],
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Vec<bool> {
    each_change(
        changes,
        (base_schemas, base_extensions),
        (target_schemas, target_extensions),
        alter::rebuilds_foreign_key,
    )
}

/// For each change, whether it alters a constraint or an index into its
/// rebuild ([`emit`], Rebuilds): a key so rebuilt
/// [`super::order`](fn@super::order) puts after the `DROP CONSTRAINT` of
/// each rebuilt foreign key that stood on it.
pub(super) fn rebuilt_constraints_and_indexes(
    changes: &[Change],
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Vec<bool> {
    each_change(
        changes,
        (base_schemas, base_extensions),
        (target_schemas, target_extensions),
        alter::rebuilds_constraint_or_index,
    )
}

/// `predicate` of each change, read against the base and target models as
/// [`emit`] reads them.
fn each_change(
    changes: &[Change],
    (base_schemas, base_extensions): (&[SchemaModel], &[Extension]),
    (target_schemas, target_extensions): (&[SchemaModel], &[Extension]),
    predicate: fn(&Change, &Target, &alter::Base) -> bool,
) -> Vec<bool> {
    let target = Target::of(changes, target_schemas, target_extensions);
    let base = alter::Base::new(changes, base_schemas, base_extensions, &target);
    changes
        .iter()
        .map(|change| predicate(change, &target, &base))
        .collect()
}

/// The target model a change's statements are read from ([`emit`]).
struct Target<'m> {
    schemas: &'m [SchemaModel],
    extensions: &'m [Extension],
    /// The schema and name of each table the change set creates, whose
    /// `CREATE TABLE` lists its columns.
    created_tables: HashSet<(&'m str, &'m str)>,
}

impl<'m> Target<'m> {
    fn of(changes: &'m [Change], schemas: &'m [SchemaModel], extensions: &'m [Extension]) -> Self {
        Self {
            schemas,
            extensions,
            created_tables: changes
                .iter()
                .filter(|change| {
                    change.op() == ChangeOp::Create && change.identity().kind() == EntityKind::Table
                })
                .map(|change| {
                    let identity = change.identity();
                    (identity.schema().as_str(), identity.name().as_str())
                })
                .collect(),
        }
    }
}

/// Which statements of a change to render ([`emit`]): all of them, or the
/// opening or the closing of a deferred one. Only a view's, a sequence's,
/// and a constraint alter's changes read it:
/// [`super::order`](fn@super::order) defers views, sequences, and rebuilt
/// foreign keys alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole,
    Opening,
    Closing,
}

/// The statements of one change, or of its `part`, without their
/// terminators, written once the changes before position `at` have run
/// ([`emit`]).
fn statements(
    change: &Change,
    target: &Target,
    base: &alter::Base,
    part: Part,
    at: usize,
) -> Vec<String> {
    let statements = match change.op() {
        ChangeOp::Create if base.rebuilds_owner_of(change.identity()) => Vec::new(),
        ChangeOp::Create => create_statements(change, target, part),
        ChangeOp::Alter => alter::alter_statements(change, target, base, part, at),
        ChangeOp::Drop => alter::drop_statements(change, base, part, at),
    };
    match part {
        Part::Whole => alter::replaced_keys(target, base, at, statements),
        Part::Opening | Part::Closing => statements,
    }
}

/// The statements of a [`ChangeOp::Create`], or of its `part` ([`emit`]).
fn create_statements(change: &Change, target: &Target, part: Part) -> Vec<String> {
    let identity = change.identity();
    let named = identity.name();
    if identity.kind() == EntityKind::Extension {
        return target
            .extensions
            .iter()
            .find(|extension| extension.name() == named)
            .map(create_extension)
            .unwrap_or_default();
    }
    let target_schemas = target.schemas;
    let Some(schema) = target_schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())
    else {
        return Vec::new();
    };
    let table = |name| schema.tables().iter().find(|table| table.name() == name);
    match identity.kind() {
        EntityKind::Sequence => schema
            .sequences()
            .iter()
            .find(|sequence| sequence.name() == named)
            .map(|sequence| create_sequence(target_schemas, schema, sequence, part))
            .unwrap_or_default(),
        EntityKind::Enum => schema
            .enum_types()
            .iter()
            .find(|enum_type| enum_type.name() == named)
            .map(|enum_type| create_enum(schema, enum_type))
            .unwrap_or_default(),
        EntityKind::Domain => schema
            .domain_types()
            .iter()
            .find(|domain| domain.name() == named)
            .map(|domain| create_domain(schema, domain))
            .unwrap_or_default(),
        EntityKind::Composite => schema
            .composite_types()
            .iter()
            .find(|composite| composite.name() == named)
            .map(|composite| create_composite(schema, composite))
            .unwrap_or_default(),
        EntityKind::RlsPolicy => identity
            .parent_table()
            .and_then(table)
            .and_then(|table| {
                let policy = table.rls_policies().iter().find(|p| p.name() == named)?;
                Some(create_policy(schema, table, policy))
            })
            .unwrap_or_default(),
        EntityKind::View => schema
            .views()
            .iter()
            .find(|view| view.name() == named)
            .map(|view| create_view(schema, view, part))
            .unwrap_or_default(),
        EntityKind::MaterializedView => schema
            .materialized_views()
            .iter()
            .find(|view| view.name() == named)
            .map(|view| create_materialized_view(schema, view))
            .unwrap_or_default(),
        EntityKind::Function => schema
            .functions()
            .iter()
            .find(|function| function.name() == named && function.id() == identity.id())
            .map(|function| create_function(schema, function))
            .unwrap_or_default(),
        EntityKind::Procedure => schema
            .procedures()
            .iter()
            .find(|procedure| procedure.name() == named && procedure.id() == identity.id())
            .map(|procedure| create_procedure(schema, procedure))
            .unwrap_or_default(),
        EntityKind::Trigger => identity
            .parent_table()
            .and_then(table)
            .and_then(|table| {
                let trigger = table.triggers().iter().find(|t| t.name() == named)?;
                if cloned_trigger(target_schemas, table, trigger) {
                    return None;
                }
                Some(create_trigger(target_schemas, schema, table, trigger))
            })
            .unwrap_or_default(),
        EntityKind::Schema => create_schema(schema),
        EntityKind::Table => table(identity.name())
            .map(|table| create_table(target_schemas, schema, table))
            .unwrap_or_default(),
        EntityKind::Column => identity
            .parent_table()
            .and_then(table)
            .and_then(|table| {
                let created = (schema.name().as_str(), table.name().as_str());
                if table.partition_membership().is_some()
                    || target.created_tables.contains(&created)
                {
                    return None;
                }
                let column = table
                    .columns()
                    .iter()
                    .find(|c| c.name() == identity.name())?;
                Some(add_column(schema, table, column))
            })
            .unwrap_or_default(),
        EntityKind::Constraint => identity
            .parent_table()
            .and_then(table)
            .and_then(|table| {
                let constraint = table
                    .constraints()
                    .iter()
                    .find(|c| c.name() == identity.name())?;
                if inherited_check(target_schemas, table, constraint) {
                    return None;
                }
                Some(vec![add_constraint(
                    target_schemas,
                    schema,
                    table,
                    constraint,
                )])
            })
            .unwrap_or_default(),
        EntityKind::Index => identity
            .parent_table()
            .and_then(|owner| {
                let indexes = table(owner).map(Table::indexes).or_else(|| {
                    schema
                        .materialized_views()
                        .iter()
                        .find(|view| view.name() == owner)
                        .map(MaterializedView::indexes)
                })?;
                let index = indexes.iter().find(|i| i.name() == identity.name())?;
                if table(owner).is_some_and(|table| cloned_index(target_schemas, table, index)) {
                    return None;
                }
                Some(vec![create_index(schema, owner, index)])
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn create_schema(schema: &SchemaModel) -> Vec<String> {
    let name = quote_identifier(schema.name().as_str());
    let mut statements = vec![format!("CREATE SCHEMA IF NOT EXISTS {name}")];
    statements.extend(comment_on("SCHEMA", &name, schema.comment()));
    statements
}

/// The table with its columns, or as a partition of its parent, then its
/// comments and row security ([`emit`]).
fn create_table(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    table: &Table,
) -> Vec<String> {
    let name = qualified(schema, table.name());
    let persistence = if table.unlogged() { "UNLOGGED " } else { "" };
    let mut dropped_defaults = Vec::new();
    let mut statement = match table.partition_membership() {
        Some(membership) => {
            let (options, dropped) = partition_column_options(target_schemas, table);
            dropped_defaults = dropped
                .into_iter()
                .map(|column| {
                    format!(
                        "ALTER TABLE {name} ALTER COLUMN {} DROP DEFAULT",
                        quote_identifier(column)
                    )
                })
                .collect();
            let options = if options.is_empty() {
                String::new()
            } else {
                format!(" ({})", options.join(", "))
            };
            format!(
                "CREATE {persistence}TABLE {name} PARTITION OF {}{options} {}",
                referenced_relation(target_schemas, membership.parent()),
                membership.bound()
            )
        }
        None => {
            let columns: Vec<String> = table.columns().iter().map(column_definition).collect();
            format!("CREATE {persistence}TABLE {name} ({})", columns.join(", "))
        }
    };
    if let Some(partitioning) = table.partitioning() {
        let strategy = match partitioning.strategy() {
            PartitionStrategy::Range => "RANGE",
            PartitionStrategy::List => "LIST",
            PartitionStrategy::Hash => "HASH",
        };
        statement.push_str(&format!(
            " PARTITION BY {strategy} ({})",
            partitioning.key().join(", ")
        ));
    }
    let mut statements = vec![statement];
    statements.extend(dropped_defaults);
    statements.extend(comment_on("TABLE", &name, table.comment()));
    statements.extend(table.columns().iter().filter_map(|column| {
        let commented = format!("{name}.{}", quote_identifier(column.name().as_str()));
        comment_on("COLUMN", &commented, column.comment())
    }));
    let row_security = table.row_security();
    if row_security.enabled() {
        statements.push(format!("ALTER TABLE {name} ENABLE ROW LEVEL SECURITY"));
    }
    if row_security.forced() {
        statements.push(format!("ALTER TABLE {name} FORCE ROW LEVEL SECURITY"));
    }
    statements
}

fn add_column(schema: &SchemaModel, table: &Table, column: &Column) -> Vec<String> {
    let table_name = qualified(schema, table.name());
    let mut statements = vec![format!(
        "ALTER TABLE {table_name} ADD COLUMN {}",
        column_definition(column)
    )];
    let commented = format!("{table_name}.{}", quote_identifier(column.name().as_str()));
    statements.extend(comment_on("COLUMN", &commented, column.comment()));
    statements
}

/// A column as `CREATE TABLE` lists it and `ADD COLUMN` adds it: its name,
/// type, collation, `NOT NULL`, and generation rule ([`emit`]).
fn column_definition(column: &Column) -> String {
    let mut definition = format!(
        "{} {}",
        quote_identifier(column.name().as_str()),
        column.data_type().as_str()
    );
    if let Some(collation) = column.collation() {
        definition.push_str(&format!(" COLLATE {}", quote_identifier(collation)));
    }
    if column.not_null() {
        definition.push_str(" NOT NULL");
    }
    definition.push_str(&generation(column));
    definition
}

/// `START WITH … INCREMENT BY … MINVALUE … MAXVALUE … CACHE …` and `CYCLE`
/// or `NO CYCLE`, a sequence's options as a sequence and an identity
/// column state them ([`emit`]).
fn sequence_options(
    start: i64,
    increment: i64,
    bounds: (i64, i64),
    cache: i64,
    cycle: bool,
) -> String {
    let cycle = if cycle { "CYCLE" } else { "NO CYCLE" };
    format!(
        "START WITH {start} INCREMENT BY {increment} MINVALUE {} MAXVALUE {} CACHE {cache} {cycle}",
        bounds.0, bounds.1
    )
}

/// The sequence, or the `part` of a deferred one: its create and comment
/// open it, its `OWNED BY` closes it ([`emit`]).
fn create_sequence(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    sequence: &Sequence,
    part: Part,
) -> Vec<String> {
    let name = qualified(schema, sequence.name());
    let mut statements = Vec::new();
    if part != Part::Closing {
        let persistence = if sequence.unlogged() { "UNLOGGED " } else { "" };
        statements.push(format!(
            "CREATE {persistence}SEQUENCE {name} AS {} {}",
            sequence.data_type().as_str(),
            sequence_options(
                sequence.start_value(),
                sequence.increment_by(),
                (sequence.min_value(), sequence.max_value()),
                sequence.cache_size(),
                sequence.cycle(),
            )
        ));
        statements.extend(comment_on("SEQUENCE", &name, sequence.comment()));
    }
    if part != Part::Opening
        && let Some(owner) = sequence.owned_by()
    {
        statements.push(format!(
            "ALTER SEQUENCE {name} OWNED BY {}",
            owning_column(target_schemas, owner)
        ));
    }
    statements
}

/// The column a sequence's `ownedBy` names, spelled `schema.table.column`:
/// the schema, table, and column of the target model whose names, joined
/// by dots, are the reference's qualified name; otherwise the name split
/// at its first and its last dot ([`emit`]).
fn owning_column(target_schemas: &[SchemaModel], reference: &Reference) -> String {
    owning_parts(target_schemas, reference)
        .into_iter()
        .map(quote_identifier)
        .collect::<Vec<_>>()
        .join(".")
}

/// The schema, table, and column names a sequence's `ownedBy` splits into
/// ([`owning_column`]).
fn owning_parts<'r>(target_schemas: &[SchemaModel], reference: &'r Reference) -> Vec<&'r str> {
    let qualified_name = reference.qualified_name();
    let modeled = target_schemas.iter().find_map(|schema| {
        let in_schema = qualified_name
            .strip_prefix(schema.name().as_str())?
            .strip_prefix('.')?;
        schema.tables().iter().find_map(|table| {
            let column_name = in_schema
                .strip_prefix(table.name().as_str())?
                .strip_prefix('.')?;
            let held = table
                .columns()
                .iter()
                .any(|column| column.name().as_str() == column_name);
            let schema_name = &qualified_name[..schema.name().as_str().len()];
            let table_name = &in_schema[..table.name().as_str().len()];
            held.then_some(vec![schema_name, table_name, column_name])
        })
    });
    modeled.unwrap_or_else(|| match qualified_name.split_once('.') {
        Some((schema, rest)) => match rest.rsplit_once('.') {
            Some((table, column)) => vec![schema, table, column],
            None => vec![schema, rest],
        },
        None => vec![qualified_name],
    })
}

fn create_enum(schema: &SchemaModel, enum_type: &EnumType) -> Vec<String> {
    let name = qualified(schema, enum_type.name());
    let labels: Vec<String> = enum_type
        .values()
        .iter()
        .map(|label| quote_literal(label))
        .collect();
    let mut statements = vec![format!(
        "CREATE TYPE {name} AS ENUM ({})",
        labels.join(", ")
    )];
    statements.extend(comment_on("TYPE", &name, enum_type.comment()));
    statements
}

/// The domain with its valid checks, then each check not yet valid, then
/// its comment ([`emit`]).
fn create_domain(schema: &SchemaModel, domain: &DomainType) -> Vec<String> {
    let name = qualified(schema, domain.name());
    let mut statement = format!("CREATE DOMAIN {name} AS {}", domain.base_type().as_str());
    if let Some(collation) = domain.collation() {
        statement.push_str(&format!(" COLLATE {}", quote_identifier(collation)));
    }
    if let Some(default) = domain.default_expression() {
        statement.push_str(&format!(" DEFAULT ({default})"));
    }
    if domain.not_null() {
        statement.push_str(" NOT NULL");
    }
    let check = |check: &crate::model::DomainCheckConstraint| {
        let constraint = check
            .name()
            .map(|name| format!("CONSTRAINT {} ", quote_identifier(name.as_str())))
            .unwrap_or_default();
        format!("{constraint}CHECK ({})", check.expression())
    };
    let (pending, valid): (Vec<_>, Vec<_>) = domain
        .check_constraints()
        .iter()
        .partition(|constraint| constraint.not_valid());
    for constraint in valid {
        statement.push_str(&format!(" {}", check(constraint)));
    }
    let mut statements = vec![statement];
    for constraint in pending {
        statements.push(format!(
            "ALTER DOMAIN {name} ADD {} NOT VALID",
            check(constraint)
        ));
    }
    statements.extend(comment_on("DOMAIN", &name, domain.comment()));
    statements
}

/// The composite with its attributes, then its comment and theirs.
fn create_composite(schema: &SchemaModel, composite: &CompositeType) -> Vec<String> {
    let name = qualified(schema, composite.name());
    let attributes: Vec<String> = composite
        .attributes()
        .iter()
        .map(|attribute| {
            let mut spelled = format!(
                "{} {}",
                quote_identifier(attribute.name().as_str()),
                attribute.data_type().as_str()
            );
            if let Some(collation) = attribute.collation() {
                spelled.push_str(&format!(" COLLATE {}", quote_identifier(collation)));
            }
            spelled
        })
        .collect();
    let mut statements = vec![format!("CREATE TYPE {name} AS ({})", attributes.join(", "))];
    statements.extend(comment_on("TYPE", &name, composite.comment()));
    statements.extend(composite.attributes().iter().filter_map(|attribute| {
        let commented = format!("{name}.{}", quote_identifier(attribute.name().as_str()));
        comment_on("COLUMN", &commented, attribute.comment())
    }));
    statements
}

fn create_extension(extension: &Extension) -> Vec<String> {
    let name = quote_identifier(extension.name().as_str());
    let mut statements = vec![format!(
        "CREATE EXTENSION IF NOT EXISTS {name} WITH SCHEMA {} VERSION {}",
        quote_identifier(extension.install_schema().qualified_name()),
        quote_literal(extension.version().as_str())
    )];
    statements.extend(comment_on("EXTENSION", &name, extension.comment()));
    statements
}

/// The policy as `pg_dump` writes it, then its comment ([`emit`]).
fn create_policy(schema: &SchemaModel, table: &Table, policy: &RlsPolicy) -> Vec<String> {
    let table_name = qualified(schema, table.name());
    let name = quote_identifier(policy.name().as_str());
    let mut statement = format!("CREATE POLICY {name} ON {table_name}");
    if !policy.permissive() {
        statement.push_str(" AS RESTRICTIVE");
    }
    statement.push_str(match policy.command() {
        PolicyCommand::All => "",
        PolicyCommand::Select => " FOR SELECT",
        PolicyCommand::Insert => " FOR INSERT",
        PolicyCommand::Update => " FOR UPDATE",
        PolicyCommand::Delete => " FOR DELETE",
    });
    if !policy.roles().is_empty() {
        statement.push_str(&format!(" TO {}", identifier_list(policy.roles())));
    }
    if let Some(using) = policy.using_expression() {
        statement.push_str(&format!(" USING ({using})"));
    }
    if let Some(check) = policy.with_check_expression() {
        statement.push_str(&format!(" WITH CHECK ({check})"));
    }
    let mut statements = vec![statement];
    let commented = format!("{name} ON {table_name}");
    statements.extend(comment_on("POLICY", &commented, policy.comment()));
    statements
}

/// The target model's table `table` is a partition of, in whichever schema
/// it sits: the one whose schema and table names, joined by a dot, are the
/// parent reference's qualified name ([`emit`], Partitions).
fn partition_parent<'m>(target_schemas: &'m [SchemaModel], table: &Table) -> Option<&'m Table> {
    let parent = table.partition_of()?;
    target_schemas.iter().find_map(|schema| {
        let name = parent
            .qualified_name()
            .strip_prefix(schema.name().as_str())?
            .strip_prefix('.')?;
        schema.tables().iter().find(|t| t.name().as_str() == name)
    })
}

/// What a partition's columns hold beyond what `PARTITION OF` copies from
/// the parent's column of the same name: each column's `NOT NULL` where
/// the parent's column is nullable and its `DEFAULT (…)` where it differs
/// from the parent's, as the create lists them; and the names of the
/// columns that hold no default where the parent's column holds one,
/// which only `ALTER COLUMN … DROP DEFAULT` states ([`emit`], Partitions).
fn partition_column_options<'t>(
    target_schemas: &[SchemaModel],
    table: &'t Table,
) -> (Vec<String>, Vec<&'t str>) {
    let mut options = Vec::new();
    let mut dropped = Vec::new();
    let Some(parent) = partition_parent(target_schemas, table) else {
        return (options, dropped);
    };
    let default_of = |column: &Column| match column.generation_rule() {
        ColumnGenerationRule::DefaultExpression(expression) => Some(expression.clone()),
        _ => None,
    };
    for column in table.columns() {
        let Some(inherited) = parent.columns().iter().find(|c| c.name() == column.name()) else {
            continue;
        };
        let mut option = String::new();
        if column.not_null() && !inherited.not_null() {
            option.push_str(" NOT NULL");
        }
        match (default_of(column), default_of(inherited)) {
            (Some(own), parents) if parents.as_ref() != Some(&own) => {
                option.push_str(&format!(" DEFAULT ({own})"));
            }
            (None, Some(_)) if matches!(column.generation_rule(), ColumnGenerationRule::None) => {
                dropped.push(column.name().as_str());
            }
            _ => {}
        }
        if !option.is_empty() {
            options.push(format!(
                "{}{option}",
                quote_identifier(column.name().as_str())
            ));
        }
    }
    (options, dropped)
}

/// Whether `trigger` of `table` is the clone PostgreSQL makes of a `FOR
/// EACH ROW` trigger of the same name of the partition's parent ([`emit`],
/// Partitions).
fn cloned_trigger(target_schemas: &[SchemaModel], table: &Table, trigger: &Trigger) -> bool {
    partition_parent(target_schemas, table).is_some_and(|parent| {
        parent
            .triggers()
            .iter()
            .any(|t| t.name() == trigger.name() && t.level() == TriggerLevel::Row)
    })
}

/// Whether `constraint` of `table` is the check the partition inherits
/// from a check of the same name of its parent, which a partition holds
/// no other constraint of that name beside ([`emit`], Partitions).
fn inherited_check(target_schemas: &[SchemaModel], table: &Table, constraint: &Constraint) -> bool {
    partition_parent(target_schemas, table).is_some_and(|parent| {
        parent
            .constraints()
            .iter()
            .any(|c| c.name() == constraint.name() && matches!(c.kind(), ConstraintKind::Check(_)))
    })
}

/// Whether `index` of `table` is one of the clones PostgreSQL makes of the
/// partition's parent's indexes: among the partition's indexes defined as
/// it is, in the model's order, one of the first as many as the parent
/// holds ([`emit`], Partitions).
fn cloned_index(target_schemas: &[SchemaModel], table: &Table, index: &Index) -> bool {
    let Some(parent) = partition_parent(target_schemas, table) else {
        return false;
    };
    let alike = |other: &&Index| {
        other.unique() == index.unique()
            && other.method() == index.method()
            && other.columns() == index.columns()
            && other.include() == index.include()
            && other.nulls_not_distinct() == index.nulls_not_distinct()
            && other.predicate() == index.predicate()
    };
    let clones = parent.indexes().iter().filter(alike).count();
    let before = table
        .indexes()
        .iter()
        .take_while(|other| other.name() != index.name())
        .filter(alike)
        .count();
    before < clones
}

/// The column's generation clause with its leading space, or nothing
/// ([`emit`], Generation rules).
fn generation(column: &Column) -> String {
    match column.generation_rule() {
        ColumnGenerationRule::None => String::new(),
        ColumnGenerationRule::DefaultExpression(expression) => format!(" DEFAULT ({expression})"),
        ColumnGenerationRule::GeneratedExpression(expression) => {
            format!(" GENERATED ALWAYS AS ({expression}) STORED")
        }
        ColumnGenerationRule::Identity(mode, sequence) => {
            let mode = match mode {
                IdentityGeneration::Always => "ALWAYS",
                IdentityGeneration::ByDefault => "BY DEFAULT",
            };
            let options = if sequence.data_type() == column.data_type() {
                let options = sequence_options(
                    sequence.start_value(),
                    sequence.increment_by(),
                    (sequence.min_value(), sequence.max_value()),
                    sequence.cache_size(),
                    sequence.cycle(),
                );
                format!(" ({options})")
            } else {
                String::new()
            };
            format!(" GENERATED {mode} AS IDENTITY{options}")
        }
    }
}

fn add_constraint(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    table: &Table,
    constraint: &Constraint,
) -> String {
    format!(
        "ALTER TABLE {} ADD CONSTRAINT {} {}",
        qualified(schema, table.name()),
        quote_identifier(constraint.name().as_str()),
        constraint_definition(target_schemas, constraint.kind())
    )
}

/// The constraint as `pg_get_constraintdef` writes it ([`emit`],
/// Constraints).
fn constraint_definition(target_schemas: &[SchemaModel], kind: &ConstraintKind) -> String {
    match kind {
        ConstraintKind::PrimaryKey {
            columns,
            include,
            deferrability,
        } => format!(
            "PRIMARY KEY ({}){}{}",
            identifier_list(columns),
            include_clause(include),
            deferrable(*deferrability)
        ),
        ConstraintKind::Unique {
            columns,
            include,
            nulls_not_distinct,
            deferrability,
        } => format!(
            "UNIQUE {}({}){}{}",
            if *nulls_not_distinct {
                "NULLS NOT DISTINCT "
            } else {
                ""
            },
            identifier_list(columns),
            include_clause(include),
            deferrable(*deferrability)
        ),
        ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            on_update,
            match_type,
            deferrability,
            not_valid,
        } => {
            let mut definition = format!(
                "FOREIGN KEY ({}) REFERENCES {}({})",
                identifier_list(columns),
                referenced_relation(target_schemas, referenced_table),
                identifier_list(referenced_columns)
            );
            definition.push_str(match match_type {
                MatchType::Simple => "",
                MatchType::Full => " MATCH FULL",
                MatchType::Partial => " MATCH PARTIAL",
            });
            if *on_update != ReferentialAction::NoAction {
                definition.push_str(&format!(" ON UPDATE {}", action(*on_update)));
            }
            if on_delete.action() != ReferentialAction::NoAction {
                definition.push_str(&format!(" ON DELETE {}", action(on_delete.action())));
                if let Some(set_columns) = on_delete.set_columns() {
                    definition.push_str(&format!(" ({})", identifier_list(set_columns)));
                }
            }
            definition.push_str(deferrable(*deferrability));
            definition.push_str(not_valid_clause(*not_valid));
            definition
        }
        ConstraintKind::Check(details) => format!(
            "CHECK ({}){}{}",
            details.expression(),
            if details.no_inherit() {
                " NO INHERIT"
            } else {
                ""
            },
            not_valid_clause(details.not_valid())
        ),
        ConstraintKind::Exclusion {
            using,
            elements,
            predicate,
            include,
            deferrability,
        } => {
            let elements: Vec<String> = elements
                .iter()
                .map(|element| {
                    format!(
                        "{} WITH {}",
                        index_element(
                            element.target(),
                            element.collation(),
                            element.operator_class(),
                            element.operator_class_parameters(),
                            element.sort_order(),
                            element.nulls_order(),
                        ),
                        element.operator()
                    )
                })
                .collect();
            let predicate = predicate
                .as_deref()
                .map(|predicate| format!(" WHERE ({predicate})"))
                .unwrap_or_default();
            format!(
                "EXCLUDE USING {} ({}){}{predicate}{}",
                quote_identifier(using.as_str()),
                elements.join(", "),
                include_clause(include),
                deferrable(*deferrability)
            )
        }
    }
}

/// The referenced table of a foreign key: the schema and table of the
/// target model whose names, joined by a dot, are the reference's
/// qualified name; for a table the model does not hold, the name split at
/// its first dot, as `crate::editing` splits one ([`emit`], Constraints).
fn referenced_relation(target_schemas: &[SchemaModel], reference: &Reference) -> String {
    referenced(target_schemas, reference, |schema, name| {
        schema
            .tables()
            .iter()
            .any(|table| table.name().as_str() == name)
    })
}

/// The object `reference` names, spelled `schema.object`: the schema of
/// the target model and the object name after it for which `holds`, so
/// that a name holding a dot is quoted whole; otherwise the name split at
/// its first dot, as `crate::editing` splits one ([`emit`], Constraints).
fn referenced(
    target_schemas: &[SchemaModel],
    reference: &Reference,
    holds: impl Fn(&SchemaModel, &str) -> bool,
) -> String {
    let qualified_name = reference.qualified_name();
    let modeled = target_schemas.iter().find_map(|schema| {
        let object_name = qualified_name
            .strip_prefix(schema.name().as_str())?
            .strip_prefix('.')?;
        holds(schema, object_name).then(|| {
            format!(
                "{}.{}",
                quote_identifier(schema.name().as_str()),
                quote_identifier(object_name)
            )
        })
    });
    modeled.unwrap_or_else(|| match qualified_name.split_once('.') {
        Some((schema, table)) => {
            format!("{}.{}", quote_identifier(schema), quote_identifier(table))
        }
        None => quote_identifier(qualified_name),
    })
}

fn action(action: ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::NoAction => "NO ACTION",
        ReferentialAction::Restrict => "RESTRICT",
        ReferentialAction::Cascade => "CASCADE",
        ReferentialAction::SetNull => "SET NULL",
        ReferentialAction::SetDefault => "SET DEFAULT",
    }
}

fn deferrable(deferrability: Deferrability) -> &'static str {
    match deferrability {
        Deferrability::NotDeferrable => "",
        Deferrability::Deferrable {
            initially_deferred: false,
        } => " DEFERRABLE",
        Deferrability::Deferrable {
            initially_deferred: true,
        } => " DEFERRABLE INITIALLY DEFERRED",
    }
}

fn not_valid_clause(not_valid: bool) -> &'static str {
    if not_valid { " NOT VALID" } else { "" }
}

/// The index as `pg_get_indexdef` writes it, on the table or materialized
/// view `owner` ([`emit`], Indexes).
fn create_index(schema: &SchemaModel, owner: &ObjectName, index: &Index) -> String {
    let columns: Vec<String> = index
        .columns()
        .iter()
        .map(|column| {
            index_element(
                column.target(),
                column.collation(),
                column.operator_class(),
                column.operator_class_parameters(),
                column.sort_order(),
                column.nulls_order(),
            )
        })
        .collect();
    let mut statement = format!(
        "CREATE {}INDEX {} ON {} USING {} ({})",
        if index.unique() { "UNIQUE " } else { "" },
        quote_identifier(index.name().as_str()),
        qualified(schema, owner),
        quote_identifier(index.method().as_str()),
        columns.join(", ")
    );
    statement.push_str(&include_clause(index.include()));
    if index.nulls_not_distinct() {
        statement.push_str(" NULLS NOT DISTINCT");
    }
    if let Some(predicate) = index.predicate() {
        statement.push_str(&format!(" WHERE {predicate}"));
    }
    statement
}

/// The statements of a view, or of the `part` of a deferred one ([`emit`],
/// Views).
fn create_view(schema: &SchemaModel, view: &View, part: Part) -> Vec<String> {
    let name = qualified(schema, view.name());
    if part == Part::Opening {
        let columns = view.columns().iter().map(|column| {
            (
                column.name().as_str(),
                column.data_type().as_str().to_owned(),
            )
        });
        return vec![placeholder_view("CREATE VIEW", &name, columns)];
    }
    let verb = if part == Part::Closing {
        "CREATE OR REPLACE VIEW"
    } else {
        "CREATE VIEW"
    };
    let mut statements = vec![view_statement(verb, &name, view)];
    statements.extend(comment_on("VIEW", &name, view.comment()));
    statements.extend(column_comments(&name, view.columns()));
    statements
}

/// `verb name AS SELECT NULL::type AS column, …`: a view whose query reads
/// nothing and yields `columns`, each a name and a type spelling ([`emit`],
/// Views).
fn placeholder_view<'c>(
    verb: &str,
    name: &str,
    columns: impl Iterator<Item = (&'c str, String)>,
) -> String {
    let placeholders: Vec<String> = columns
        .map(|(column, data_type)| format!(" NULL::{data_type} AS {}", quote_identifier(column)))
        .collect();
    format!("{verb} {name} AS SELECT{}", placeholders.join(","))
}

/// `verb name [WITH (…)] AS` the view's query and check option ([`emit`],
/// Views).
fn view_statement(verb: &str, name: &str, view: &View) -> String {
    let options: Vec<&str> = [
        (view.security_barrier(), "security_barrier=true"),
        (view.security_invoker(), "security_invoker=true"),
    ]
    .into_iter()
    .filter_map(|(set, option)| set.then_some(option))
    .collect();
    let options = if options.is_empty() {
        String::new()
    } else {
        format!(" WITH ({})", options.join(", "))
    };
    let check_option = match view.check_option() {
        None => "",
        Some(CheckOption::Local) => " WITH LOCAL CHECK OPTION",
        Some(CheckOption::Cascaded) => " WITH CASCADED CHECK OPTION",
    };
    format!(
        "{verb} {name}{options} AS\n{}{check_option}",
        query(view.definition().as_str())
    )
}

fn create_materialized_view(schema: &SchemaModel, view: &MaterializedView) -> Vec<String> {
    let name = qualified(schema, view.name());
    let data = if view.populated() {
        ""
    } else {
        " WITH NO DATA"
    };
    let mut statements = vec![format!(
        "CREATE MATERIALIZED VIEW {name} AS\n{}{data}",
        query(view.definition().as_str())
    )];
    statements.extend(comment_on("MATERIALIZED VIEW", &name, view.comment()));
    statements.extend(column_comments(&name, view.columns()));
    statements
}

/// A stored view definition without the `;` that ends it and any
/// whitespace after it ([`emit`], Views).
fn query(definition: &str) -> &str {
    let trimmed = definition.trim_end();
    trimmed.strip_suffix(';').unwrap_or(trimmed)
}

/// `COMMENT ON COLUMN` each commented column of the view `relation`.
fn column_comments(relation: &str, columns: &[ViewColumn]) -> Vec<String> {
    columns
        .iter()
        .filter_map(|column| {
            let commented = format!("{relation}.{}", quote_identifier(column.name().as_str()));
            comment_on("COLUMN", &commented, column.comment())
        })
        .collect()
}

/// The function as `pg_get_functiondef` writes it, then its comment
/// ([`emit`], Routines).
fn create_function(schema: &SchemaModel, function: &Function) -> Vec<String> {
    let name = qualified(schema, function.name());
    let mut statements = vec![function_statement("CREATE FUNCTION", schema, function)];
    statements.extend(comment_on(
        "FUNCTION",
        &signature(&name, function.arguments()),
        function.comment(),
    ));
    statements
}

/// `verb name(arguments) RETURNS …` with every attribute, setting, and the
/// body, as `pg_get_functiondef` writes it ([`emit`], Routines).
fn function_statement(verb: &str, schema: &SchemaModel, function: &Function) -> String {
    let name = qualified(schema, function.name());
    let arguments = function.arguments();
    let columns: Vec<String> = arguments
        .iter()
        .filter(|argument| argument.mode() == ArgumentMode::Table)
        .map(routine_argument)
        .collect();
    let returns = if !columns.is_empty() {
        format!("TABLE({})", columns.join(", "))
    } else if function.returns_set() {
        format!("SETOF {}", function.return_type().as_str())
    } else {
        function.return_type().as_str().to_owned()
    };
    let mut statement = format!(
        "{verb} {name}({}) RETURNS {returns} LANGUAGE {}",
        argument_list(arguments),
        quote_identifier(function.language().as_str())
    );
    statement.push_str(match function.volatility() {
        Volatility::Immutable => " IMMUTABLE",
        Volatility::Stable => " STABLE",
        Volatility::Volatile => "",
    });
    statement.push_str(match function.parallel_safety() {
        ParallelSafety::Safe => " PARALLEL SAFE",
        ParallelSafety::Restricted => " PARALLEL RESTRICTED",
        ParallelSafety::Unsafe => "",
    });
    if function.strict() {
        statement.push_str(" STRICT");
    }
    statement.push_str(security(function.security()));
    if function.leakproof() {
        statement.push_str(" LEAKPROOF");
    }
    let default_cost = if matches!(function.language().as_str(), "c" | "internal") {
        1.0
    } else {
        100.0
    };
    if function.estimated_cost() != default_cost {
        statement.push_str(&format!(" COST {}", function.estimated_cost()));
    }
    let rows = function.estimated_rows();
    if function.returns_set() && rows > 0.0 && rows != 1000.0 {
        statement.push_str(&format!(" ROWS {rows}"));
    }
    statement.push_str(&settings(function.config_parameters()));
    statement.push_str(&routine_body(
        function.language(),
        function.source_code(),
        "function",
    ));
    statement
}

/// The procedure as `pg_get_functiondef` writes it, then its comment
/// ([`emit`], Routines).
fn create_procedure(schema: &SchemaModel, procedure: &Procedure) -> Vec<String> {
    let name = qualified(schema, procedure.name());
    let mut statements = vec![procedure_statement("CREATE PROCEDURE", schema, procedure)];
    statements.extend(comment_on(
        "PROCEDURE",
        &signature(&name, procedure.arguments()),
        procedure.comment(),
    ));
    statements
}

/// `verb name(arguments)` with its attributes, settings, and body
/// ([`emit`], Routines).
fn procedure_statement(verb: &str, schema: &SchemaModel, procedure: &Procedure) -> String {
    let name = qualified(schema, procedure.name());
    let mut statement = format!(
        "{verb} {name}({}) LANGUAGE {}",
        argument_list(procedure.arguments()),
        quote_identifier(procedure.language().as_str())
    );
    statement.push_str(security(procedure.security()));
    statement.push_str(&settings(procedure.config_parameters()));
    statement.push_str(&routine_body(
        procedure.language(),
        procedure.source_code(),
        "procedure",
    ));
    statement
}

/// Every argument but the `table`-mode ones, separated by `, `.
fn argument_list(arguments: &[Argument]) -> String {
    arguments
        .iter()
        .filter(|argument| argument.mode() != ArgumentMode::Table)
        .map(routine_argument)
        .collect::<Vec<_>>()
        .join(", ")
}

/// One argument: its mode where not `IN` (nor `table`, whose argument is a
/// column of `RETURNS TABLE`), its name where set, its type, and its
/// default where set.
fn routine_argument(argument: &Argument) -> String {
    let mut spelled = String::from(match argument.mode() {
        ArgumentMode::In | ArgumentMode::Table => "",
        ArgumentMode::Out => "OUT ",
        ArgumentMode::InOut => "INOUT ",
        ArgumentMode::Variadic => "VARIADIC ",
    });
    if let Some(name) = argument.name() {
        spelled.push_str(&quote_identifier(name.as_str()));
        spelled.push(' ');
    }
    spelled.push_str(argument.data_type().as_str());
    if let Some(default) = argument.default_expression() {
        spelled.push_str(&format!(" DEFAULT {default}"));
    }
    spelled
}

/// `name(input argument types)`, the routine as `COMMENT ON` names it.
fn signature(name: &str, arguments: &[Argument]) -> String {
    format!("{name}({})", input_argument_types(arguments).join(", "))
}

fn security(security: RoutineSecurity) -> &'static str {
    match security {
        RoutineSecurity::Invoker => "",
        RoutineSecurity::Definer => " SECURITY DEFINER",
    }
}

/// The variables whose value is a list of names the server quotes
/// (`GUC_LIST_QUOTE`), as `pg_dump`'s `variable_is_guc_list_quote` lists
/// them ([`emit`], Routines).
const LIST_QUOTED_VARIABLES: [&str; 6] = [
    "local_preload_libraries",
    "search_path",
    "session_preload_libraries",
    "shared_preload_libraries",
    "temp_tablespaces",
    "unix_socket_directories",
];

/// Each setting as ` SET name TO value` ([`emit`], Routines).
fn settings(config_parameters: &[String]) -> String {
    config_parameters
        .iter()
        .map(|setting| {
            let (variable, value) = setting.split_once('=').unwrap_or((setting, ""));
            let listed = LIST_QUOTED_VARIABLES
                .iter()
                .any(|listed| listed.eq_ignore_ascii_case(variable));
            let value = if listed {
                list_names(value)
                    .iter()
                    .map(|name| quote_literal(name))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                quote_literal(value)
            };
            format!(" SET {} TO {value}", quote_identifier(variable))
        })
        .collect()
}

/// The names of a stored list value: separated by commas, each one either
/// `"…"` with each `""` in it a `"`, or bare with the whitespace around it
/// removed, as `pg_dump`'s `SplitGUCList` reads one.
fn list_names(value: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = value.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut name = String::new();
        if chars.next_if_eq(&'"').is_some() {
            while let Some(c) = chars.next() {
                if c == '"' && chars.next_if_eq(&'"').is_none() {
                    break;
                }
                name.push(c);
            }
            while chars.next_if(|&c| c != ',').is_some() {}
        } else {
            while let Some(c) = chars.next_if(|&c| c != ',') {
                name.push(c);
            }
            name.truncate(name.trim_end().len());
        }
        names.push(name);
        if chars.next().is_none() {
            return names;
        }
    }
}

/// A routine's body with its leading space: a SQL-standard body bare, any
/// other one dollar-quoted with a tag built from `kind` that the body
/// does not hold ([`emit`], Routines).
fn routine_body(language: &Language, source: &SourceCode, kind: &str) -> String {
    let source = source.as_str();
    if standard_body(language, source) {
        return format!(" {source}");
    }
    let mut tag = format!("${kind}");
    while source.contains(&tag) {
        tag.push('x');
    }
    tag.push('$');
    format!(" AS {tag}{source}{tag}")
}

/// Whether a routine's body is written bare, as a SQL-standard body
/// spelled as introspection reads one ([`emit`], Routines).
fn standard_body(language: &Language, source: &str) -> bool {
    language.as_str() == "sql"
        && (source.starts_with("BEGIN ATOMIC") || source.starts_with("RETURN "))
}

/// The trigger as `pg_get_triggerdef` writes it, then its disabling and
/// its comment ([`emit`], Triggers).
fn create_trigger(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    table: &Table,
    trigger: &Trigger,
) -> Vec<String> {
    let table_name = qualified(schema, table.name());
    let name = quote_identifier(trigger.name().as_str());
    let events: Vec<String> = trigger
        .events()
        .iter()
        .map(|event| match event {
            TriggerEvent::Insert => "INSERT".to_owned(),
            TriggerEvent::Delete => "DELETE".to_owned(),
            TriggerEvent::Truncate => "TRUNCATE".to_owned(),
            TriggerEvent::Update => match trigger.columns() {
                Some(columns) => format!("UPDATE OF {}", identifier_list(columns)),
                None => "UPDATE".to_owned(),
            },
        })
        .collect();
    let timing = match trigger.timing() {
        TriggerTiming::Before => "BEFORE",
        TriggerTiming::After => "AFTER",
        TriggerTiming::InsteadOf => "INSTEAD OF",
    };
    let constraint = trigger.is_constraint_trigger();
    let mut statement = format!(
        "CREATE {}TRIGGER {name} {timing} {} ON {table_name}",
        if constraint { "CONSTRAINT " } else { "" },
        events.join(" OR ")
    );
    if constraint {
        if let Some(from) = trigger.constraint_table() {
            let from = referenced(target_schemas, from, |schema, name| {
                let named = |relation: &ObjectName| relation.as_str() == name;
                schema.tables().iter().any(|table| named(table.name()))
                    || schema.views().iter().any(|view| named(view.name()))
                    || schema
                        .materialized_views()
                        .iter()
                        .any(|view| named(view.name()))
                    || schema
                        .sequences()
                        .iter()
                        .any(|sequence| named(sequence.name()))
            });
            statement.push_str(&format!(" FROM {from}"));
        }
        statement.push_str(if trigger.deferrable() {
            " DEFERRABLE"
        } else {
            " NOT DEFERRABLE"
        });
        statement.push_str(if trigger.initially_deferred() {
            " INITIALLY DEFERRED"
        } else {
            " INITIALLY IMMEDIATE"
        });
    }
    let old_table = trigger.old_transition_table_name();
    let new_table = trigger.new_transition_table_name();
    if old_table.is_some() || new_table.is_some() {
        statement.push_str(" REFERENCING");
        if let Some(old_table) = old_table {
            statement.push_str(&format!(
                " OLD TABLE AS {}",
                quote_identifier(old_table.as_str())
            ));
        }
        if let Some(new_table) = new_table {
            statement.push_str(&format!(
                " NEW TABLE AS {}",
                quote_identifier(new_table.as_str())
            ));
        }
    }
    statement.push_str(match trigger.level() {
        TriggerLevel::Row => " FOR EACH ROW",
        TriggerLevel::Statement => " FOR EACH STATEMENT",
    });
    if let Some(condition) = trigger.when_expression() {
        statement.push_str(&format!(" WHEN ({condition})"));
    }
    let function = referenced(target_schemas, trigger.function(), |schema, name| {
        schema
            .functions()
            .iter()
            .any(|function| function.name().as_str() == name)
    });
    let arguments: Vec<String> = trigger
        .arguments()
        .iter()
        .map(|argument| quote_literal(argument))
        .collect();
    statement.push_str(&format!(
        " EXECUTE FUNCTION {function}({})",
        arguments.join(", ")
    ));
    let mut statements = vec![statement];
    if !trigger.enabled() {
        statements.push(format!("ALTER TABLE {table_name} DISABLE TRIGGER {name}"));
    }
    let commented = format!("{name} ON {table_name}");
    statements.extend(comment_on("TRIGGER", &commented, trigger.comment()));
    statements
}

/// One key element of an index or an exclusion constraint ([`emit`],
/// Indexes).
fn index_element(
    target: &ColumnOrExpression,
    collation: Option<&str>,
    operator_class: Option<&str>,
    parameters: Option<&BTreeMap<String, String>>,
    sort_order: Option<SortOrder>,
    nulls_order: Option<NullsOrder>,
) -> String {
    let mut element = match target {
        ColumnOrExpression::Column(column) => quote_identifier(column),
        ColumnOrExpression::Expression(expression) => format!("({expression})"),
    };
    if let Some(collation) = collation {
        element.push_str(&format!(" COLLATE {}", quote_identifier(collation)));
    }
    if let Some(operator_class) = operator_class {
        element.push_str(&format!(" {}", quote_identifier(operator_class)));
    }
    if let Some(parameters) = parameters {
        let parameters: Vec<String> = parameters
            .iter()
            .map(|(key, value)| {
                let value = if is_bare_identifier(value) {
                    value.clone()
                } else {
                    quote_literal(value)
                };
                format!("{}={value}", quote_identifier(key))
            })
            .collect();
        element.push_str(&format!(" ({})", parameters.join(", ")));
    }
    let descending = sort_order == Some(SortOrder::Desc);
    if descending {
        element.push_str(" DESC");
    }
    let default_nulls = if descending {
        NullsOrder::First
    } else {
        NullsOrder::Last
    };
    match nulls_order {
        Some(nulls) if nulls == default_nulls => {}
        Some(NullsOrder::First) => element.push_str(" NULLS FIRST"),
        Some(NullsOrder::Last) => element.push_str(" NULLS LAST"),
        None => {}
    }
    element
}

/// `INCLUDE (…)` with its leading space, or nothing for no column.
fn include_clause(include: &[String]) -> String {
    if include.is_empty() {
        String::new()
    } else {
        format!(" INCLUDE ({})", identifier_list(include))
    }
}

/// Each identifier quoted as needed, separated by `, `.
fn identifier_list(identifiers: &[String]) -> String {
    identifiers
        .iter()
        .map(|identifier| quote_identifier(identifier))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `COMMENT ON` an object for a set comment; nothing for none.
fn comment_on(object_kind: &str, object: &str, comment: Option<&str>) -> Option<String> {
    comment.map(|text| {
        format!(
            "COMMENT ON {object_kind} {object} IS {}",
            quote_literal(text)
        )
    })
}

/// `schema.relation`, each identifier quoted as needed.
fn qualified(schema: &SchemaModel, relation: &ObjectName) -> String {
    format!(
        "{}.{}",
        quote_identifier(schema.name().as_str()),
        quote_identifier(relation.as_str())
    )
}

/// `identifier` as PostgreSQL's `quote_ident()` writes it: bare when
/// [`is_bare_identifier`], else double-quoted with each `"` doubled.
pub(super) fn quote_identifier(identifier: &str) -> String {
    if is_bare_identifier(identifier) {
        identifier.to_owned()
    } else {
        format!("\"{}\"", identifier.replace('"', "\"\""))
    }
}

/// `text` as PostgreSQL's `quote_literal()` writes it: single-quoted with
/// each `'` doubled, and, when it holds a backslash, each backslash doubled
/// behind an `E` prefix, so it reads the same whatever
/// `standard_conforming_strings` is.
fn quote_literal(text: &str) -> String {
    let quoted = text.replace('\'', "''");
    if text.contains('\\') {
        format!("E'{}'", quoted.replace('\\', "\\\\"))
    } else {
        format!("'{quoted}'")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::{EntityIdentity, diff, order};
    use crate::model::{
        AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, CheckOption, Column,
        ColumnGenerationRule, ColumnOrExpression, CompositeAttribute, CompositeType, Constraint,
        ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition,
        DeleteAction, DomainCheckConstraint, DomainType, EntityId, EnumType, ExclusionElement,
        ExtensionVersion, Function, IdentityGeneration, IdentitySequence, Index, IndexColumn,
        Language, MatchType, MaterializedView, NullsOrder, ObjectName, OperatorClass,
        ParallelSafety, PartitionMembership, PartitionStrategy, Partitioning, PolicyCommand,
        Procedure, Reference, ReferentialAction, RlsPolicy, RoutineSecurity, RowSecurity, Sequence,
        SortOrder, SourceCode, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View,
        ViewColumn, Volatility,
    };

    mod alter_and_drop;
    mod selection;
    mod warnings;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn schema(schema_name: &str, comment: Option<&str>, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{schema_name}")),
            name(schema_name),
            comment.map(str::to_owned),
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    fn table(table_name: &str, columns: Vec<Column>) -> Table {
        secured_table(
            table_name,
            None,
            false,
            RowSecurity::new(false, false),
            columns,
        )
    }

    fn secured_table(
        table_name: &str,
        comment: Option<&str>,
        unlogged: bool,
        row_security: RowSecurity,
        columns: Vec<Column>,
    ) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            comment.map(str::to_owned),
            unlogged,
            columns,
            vec![],
            vec![],
            vec![],
            row_security,
            vec![],
            None,
            None,
        )
    }

    fn column(column_name: &str, type_name: &str) -> Column {
        ruled_column(column_name, type_name, ColumnGenerationRule::None)
    }

    fn ruled_column(column_name: &str, type_name: &str, rule: ColumnGenerationRule) -> Column {
        Column::new(
            id(&format!("col_{column_name}")),
            name(column_name),
            data_type(type_name),
            None,
            false,
            rule,
            None,
        )
    }

    fn sequence(
        type_name: &str,
        start: i64,
        increment: i64,
        bounds: (i64, i64),
    ) -> IdentitySequence {
        IdentitySequence::new(
            data_type(type_name),
            false,
            start,
            increment,
            bounds.0,
            bounds.1,
            1,
            false,
        )
    }

    /// A table with its columns, constraints, and indexes, none of the
    /// rest.
    fn keyed_table(
        table_name: &str,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
    ) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            columns,
            constraints,
            indexes,
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn constraint(constraint_name: &str, kind: ConstraintKind) -> Constraint {
        Constraint::new(
            id(&format!("con_{constraint_name}")),
            name(constraint_name),
            kind,
        )
    }

    fn reference(qualified_name: &str) -> Reference {
        Reference::new(qualified_name, false).unwrap()
    }

    fn foreign_key(
        columns: &[&str],
        referenced: &str,
        referenced_columns: &[&str],
        on_delete: DeleteAction,
        on_update: ReferentialAction,
        match_type: MatchType,
    ) -> ConstraintKind {
        ConstraintKind::ForeignKey {
            columns: strings(columns),
            referenced_table: reference(referenced),
            referenced_columns: strings(referenced_columns),
            on_delete,
            on_update,
            match_type,
            deferrability: Deferrability::NotDeferrable,
            not_valid: false,
        }
    }

    fn check(expression: &str, not_valid: bool, no_inherit: bool) -> ConstraintKind {
        ConstraintKind::Check(
            CheckConstraintDetails::new(expression, not_valid, no_inherit).unwrap(),
        )
    }

    fn method(value: &str) -> AccessMethod {
        AccessMethod::new(value).unwrap()
    }

    fn operator_class(class_name: &str, parameters: &[(&str, &str)]) -> Option<OperatorClass> {
        let parameters = parameters
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        Some(OperatorClass::new(class_name, parameters))
    }

    fn on(column_name: &str) -> IndexColumn {
        IndexColumn::new(
            ColumnOrExpression::Column(column_name.to_owned()),
            None,
            None,
            None,
            None,
        )
    }

    fn index(
        index_name: &str,
        unique: bool,
        access_method: &str,
        columns: Vec<IndexColumn>,
    ) -> Index {
        Index::new(
            id(&format!("idx_{index_name}")),
            name(index_name),
            unique,
            method(access_method),
            columns,
            vec![],
            false,
            None,
        )
    }

    /// A schema holding only the given relations and routines.
    fn holding(
        schema_name: &str,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
        functions: Vec<Function>,
        procedures: Vec<Procedure>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{schema_name}")),
            name(schema_name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            views,
            materialized_views,
            functions,
            procedures,
        )
    }

    fn definition(text: &str) -> Definition {
        Definition::new(text).unwrap()
    }

    fn view_column(column_name: &str, type_name: &str, comment: Option<&str>) -> ViewColumn {
        ViewColumn::new(
            name(column_name),
            data_type(type_name),
            comment.map(str::to_owned),
        )
    }

    /// A view reading `reads`, with the given options and comment.
    fn view(
        view_name: &str,
        columns: Vec<ViewColumn>,
        query: &str,
        reads: &[&str],
        options: (Option<CheckOption>, bool, bool),
        comment: Option<&str>,
    ) -> View {
        View::new(
            id(&format!("vw_{view_name}")),
            name(view_name),
            columns,
            definition(query),
            reads.iter().map(|read| reference(read)).collect(),
            options.0,
            options.1,
            options.2,
            comment.map(str::to_owned),
        )
    }

    fn argument(
        argument_name: Option<&str>,
        type_name: &str,
        mode: ArgumentMode,
        default: Option<&str>,
    ) -> Argument {
        Argument::new(
            argument_name.map(name),
            data_type(type_name),
            mode,
            default.map(str::to_owned),
        )
    }

    fn language(value: &str) -> Language {
        Language::new(value).unwrap()
    }

    fn body(value: &str) -> SourceCode {
        SourceCode::new(value).unwrap()
    }

    /// A function with PostgreSQL's defaults for every attribute but its
    /// arguments, return type, language, and body.
    fn function(
        function_id: &str,
        function_name: &str,
        arguments: Vec<Argument>,
        returns: &str,
        language_name: &str,
        source: &str,
    ) -> Function {
        Function::new(
            id(function_id),
            name(function_name),
            arguments,
            data_type(returns),
            false,
            language(language_name),
            Volatility::Volatile,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            body(source),
            None,
        )
    }

    /// An enabled, ordinary trigger with no argument, `UPDATE OF` list,
    /// condition, transition table, or comment.
    fn trigger(
        trigger_name: &str,
        timing: TriggerTiming,
        events: Vec<TriggerEvent>,
        level: TriggerLevel,
        function_name: &str,
    ) -> Trigger {
        Trigger::new(
            id(&format!("trg_{trigger_name}")),
            name(trigger_name),
            timing,
            events,
            level,
            reference(function_name),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        )
    }

    fn triggered_table(table_name: &str, columns: Vec<Column>, triggers: Vec<Trigger>) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            columns,
            vec![],
            vec![],
            triggers,
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    /// The script of the ordered change set from `base` to `target`.
    fn script_between(base: &[SchemaModel], target: &[SchemaModel]) -> String {
        let ordered = order(diff(base, &[], target, &[]), base, &[], target, &[]).unwrap();
        emit(&ordered, base, &[], target, &[])
    }

    /// The full-generation script of `target`.
    fn script(target: &[SchemaModel]) -> String {
        script_between(&[], target)
    }

    /// The full-generation script of `target` and its extensions.
    fn script_with(target: &[SchemaModel], extensions: &[Extension]) -> String {
        let ordered = order(
            diff(&[], &[], target, extensions),
            &[],
            &[],
            target,
            extensions,
        );
        emit(&ordered.unwrap(), &[], &[], target, extensions)
    }

    /// A schema holding the given sequences, types, and tables.
    fn typed_schema(
        schema_name: &str,
        sequences: Vec<Sequence>,
        enum_types: Vec<EnumType>,
        domain_types: Vec<DomainType>,
        composite_types: Vec<CompositeType>,
        tables: Vec<Table>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{schema_name}")),
            name(schema_name),
            None,
            sequences,
            enum_types,
            domain_types,
            composite_types,
            tables,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    /// A `bigint` sequence with PostgreSQL's default options.
    fn standalone_sequence(
        sequence_name: &str,
        owned_by: Option<&str>,
        comment: Option<&str>,
    ) -> Sequence {
        Sequence::new(
            id(&format!("seq_{sequence_name}")),
            name(sequence_name),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            owned_by.map(reference),
            comment.map(str::to_owned),
        )
    }

    /// A table's columns, triggers, policies, partitioning facets, and
    /// comment, none of the rest.
    struct Facets {
        columns: Vec<Column>,
        triggers: Vec<Trigger>,
        policies: Vec<RlsPolicy>,
        partitioning: Option<Partitioning>,
        membership: Option<PartitionMembership>,
        comment: Option<&'static str>,
    }

    impl Facets {
        fn of(columns: Vec<Column>) -> Self {
            Self {
                columns,
                triggers: vec![],
                policies: vec![],
                partitioning: None,
                membership: None,
                comment: None,
            }
        }
    }

    fn faceted_table(table_name: &str, facets: Facets) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            facets.comment.map(str::to_owned),
            false,
            facets.columns,
            vec![],
            vec![],
            facets.triggers,
            RowSecurity::new(false, false),
            facets.policies,
            facets.partitioning,
            facets.membership,
        )
    }

    fn commented_column(column_name: &str, type_name: &str, comment: &str) -> Column {
        Column::new(
            id(&format!("col_{column_name}")),
            name(column_name),
            data_type(type_name),
            None,
            false,
            ColumnGenerationRule::None,
            Some(comment.to_owned()),
        )
    }

    #[test]
    fn a_created_table_lists_its_columns_then_comments_them() {
        let columns = vec![
            column("id", "integer"),
            Column::new(
                id("col_code"),
                name("code"),
                data_type("character varying(20)"),
                Some("C".to_owned()),
                true,
                ColumnGenerationRule::DefaultExpression("'x'::character varying".to_owned()),
                Some("Natural key".to_owned()),
            ),
            commented_column("Label", "text", "it's shown"),
            Column::new(
                id("col_label"),
                name("label"),
                data_type("text"),
                Some("ucs_basic".to_owned()),
                false,
                ColumnGenerationRule::None,
                None,
            ),
            column("tags", "public.\"Tag\"[]"),
            column("at", "timestamp(3) with time zone"),
        ];
        let item = secured_table(
            "item",
            Some("Items"),
            true,
            RowSecurity::new(true, true),
            columns,
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![item])]), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE UNLOGGED TABLE app.item (id integer, code character varying(20) COLLATE "C" NOT NULL DEFAULT ('x'::character varying), "Label" text, label text COLLATE ucs_basic, tags public."Tag"[], at timestamp(3) with time zone);
        COMMENT ON TABLE app.item IS 'Items';
        COMMENT ON COLUMN app.item.code IS 'Natural key';
        COMMENT ON COLUMN app.item."Label" IS 'it''s shown';
        ALTER TABLE app.item ENABLE ROW LEVEL SECURITY;
        ALTER TABLE app.item FORCE ROW LEVEL SECURITY;
        "#);
    }

    #[test]
    fn columns_added_to_an_existing_table_state_their_definition_then_comment() {
        let base = [schema(
            "app",
            None,
            vec![table("item", vec![column("id", "integer")])],
        )];
        let added = vec![
            column("id", "integer"),
            Column::new(
                id("col_code"),
                name("code"),
                data_type("text"),
                Some("C".to_owned()),
                true,
                ColumnGenerationRule::DefaultExpression("''::text".to_owned()),
                Some("Natural key".to_owned()),
            ),
            ruled_column(
                "n",
                "integer",
                ColumnGenerationRule::Identity(
                    IdentityGeneration::ByDefault,
                    sequence("integer", 1, 1, (1, 2_147_483_647)),
                ),
            ),
        ];
        // The table's comment changes too: an altered table lists no column.
        let item = secured_table(
            "item",
            Some("now commented"),
            false,
            RowSecurity::new(false, false),
            added,
        );
        let target = [schema("app", None, vec![item])];
        let changes = diff(&base, &[], &target, &[]);
        assert!(changes.changes().iter().any(|change| {
            change.op() == ChangeOp::Alter && change.identity().kind() == EntityKind::Table
        }));
        insta::assert_snapshot!(script_between(&base, &target), @r#"
        COMMENT ON TABLE app.item IS 'now commented';
        ALTER TABLE app.item ADD COLUMN code text COLLATE "C" NOT NULL DEFAULT (''::text);
        COMMENT ON COLUMN app.item.code IS 'Natural key';
        ALTER TABLE app.item ADD COLUMN n integer GENERATED BY DEFAULT AS IDENTITY (START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 2147483647 CACHE 1 NO CYCLE);
        "#);
    }

    #[test]
    fn a_generated_column_reading_a_later_column_is_listed_with_it() {
        let columns = vec![
            column("id", "integer"),
            ruled_column(
                "gross",
                "numeric",
                ColumnGenerationRule::GeneratedExpression("net * 1.2".to_owned()),
            ),
            column("net", "numeric"),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (id integer, gross numeric GENERATED ALWAYS AS (net * 1.2) STORED, net numeric);
        ");
    }

    /// Pins a recorded limit, not a wanted script: the `ADD COLUMN` of
    /// `gross` reads `net` before `net` exists, so PostgreSQL 14–17 reject
    /// it, and no statement adds a column before an existing one
    /// (`docs/decisions.md`, `generated-column-forward-reference`).
    #[test]
    fn a_generated_column_reading_a_later_column_added_beside_it_is_added_first() {
        let base = [schema(
            "app",
            None,
            vec![table("item", vec![column("id", "integer")])],
        )];
        let columns = vec![
            column("id", "integer"),
            ruled_column(
                "gross",
                "numeric",
                ColumnGenerationRule::GeneratedExpression("net * 1.2".to_owned()),
            ),
            column("net", "numeric"),
        ];
        let target = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script_between(&base, &target), @r"
        ALTER TABLE app.item ADD COLUMN gross numeric GENERATED ALWAYS AS (net * 1.2) STORED;
        ALTER TABLE app.item ADD COLUMN net numeric;
        ");
    }

    #[test]
    fn a_sequence_states_every_option_then_its_comment_and_its_owner() {
        let dotted = || schema("s.x", None, vec![table("t", vec![column("c", "bigint")])]);
        let base = [
            schema(
                "app",
                None,
                vec![
                    table("item", vec![column("id", "bigint")]),
                    table("x.y", vec![column("id", "bigint")]),
                ],
            ),
            dotted(),
        ];
        let counter = Sequence::new(
            id("seq_counter"),
            name("counter"),
            data_type("integer"),
            false,
            5,
            2,
            1,
            100,
            3,
            false,
            None,
            Some("Ticks".to_owned()),
        );
        let countdown = Sequence::new(
            id("seq_countdown"),
            name("Count Down"),
            data_type("smallint"),
            true,
            -1,
            -1,
            -32_768,
            -1,
            10,
            true,
            None,
            None,
        );
        let target = [
            typed_schema(
                "app",
                vec![
                    counter,
                    countdown,
                    standalone_sequence("item_id_seq", Some("app.item.id"), Some("Ids")),
                    standalone_sequence("dotted_seq", Some("app.x.y.id"), None),
                    // `schema_seq` and `far_seq` pin the spelling only:
                    // PostgreSQL rejects `OWNED BY` a column in another
                    // schema ([`emit`], the sequence bullet).
                    standalone_sequence("schema_seq", Some("s.x.t.c"), None),
                    standalone_sequence("far_seq", Some("ext.some.table.col"), None),
                ],
                vec![],
                vec![],
                vec![],
                vec![
                    table("item", vec![column("id", "bigint")]),
                    table("x.y", vec![column("id", "bigint")]),
                ],
            ),
            dotted(),
        ];
        insta::assert_snapshot!(script_between(&base, &target), @r#"
        CREATE SEQUENCE app.counter AS integer START WITH 5 INCREMENT BY 2 MINVALUE 1 MAXVALUE 100 CACHE 3 NO CYCLE;
        COMMENT ON SEQUENCE app.counter IS 'Ticks';
        CREATE UNLOGGED SEQUENCE app."Count Down" AS smallint START WITH -1 INCREMENT BY -1 MINVALUE -32768 MAXVALUE -1 CACHE 10 CYCLE;
        CREATE SEQUENCE app.item_id_seq AS bigint START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 CACHE 1 NO CYCLE;
        COMMENT ON SEQUENCE app.item_id_seq IS 'Ids';
        ALTER SEQUENCE app.item_id_seq OWNED BY app.item.id;
        CREATE SEQUENCE app.dotted_seq AS bigint START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 CACHE 1 NO CYCLE;
        ALTER SEQUENCE app.dotted_seq OWNED BY app."x.y".id;
        CREATE SEQUENCE app.schema_seq AS bigint START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 CACHE 1 NO CYCLE;
        ALTER SEQUENCE app.schema_seq OWNED BY "s.x".t.c;
        CREATE SEQUENCE app.far_seq AS bigint START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 CACHE 1 NO CYCLE;
        ALTER SEQUENCE app.far_seq OWNED BY ext."some.table".col;
        "#);
    }

    #[test]
    fn a_sequence_created_with_its_owning_column_is_owned_once_the_column_exists() {
        let item = table(
            "item",
            vec![ruled_column(
                "id",
                "bigint",
                ColumnGenerationRule::DefaultExpression(
                    "nextval('app.item_id_seq'::regclass)".to_owned(),
                ),
            )],
        );
        let schemas = [typed_schema(
            "app",
            vec![standalone_sequence(
                "item_id_seq",
                Some("app.item.id"),
                Some("Ids"),
            )],
            vec![],
            vec![],
            vec![],
            vec![item],
        )];
        let ordered = order(diff(&[], &[], &schemas, &[]), &[], &[], &schemas, &[]).unwrap();
        assert_eq!(ordered.deferred_closings().len(), 1);
        insta::assert_snapshot!(emit(&ordered, &[], &[], &schemas, &[]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE SEQUENCE app.item_id_seq AS bigint START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 CACHE 1 NO CYCLE;
        COMMENT ON SEQUENCE app.item_id_seq IS 'Ids';
        CREATE TABLE app.item (id bigint DEFAULT (nextval('app.item_id_seq'::regclass)));
        ALTER SEQUENCE app.item_id_seq OWNED BY app.item.id;
        ");
    }

    #[test]
    fn an_enum_is_created_with_its_labels_in_order_then_commented() {
        let enums = vec![
            EnumType::new(
                id("enm_mood"),
                name("mood"),
                strings(&["sad", "it's", "", r"C:\x"]),
                Some("Feelings".to_owned()),
            ),
            EnumType::new(id("enm_empty"), name("Empty"), vec![], None),
        ];
        let schemas = [typed_schema("app", vec![], enums, vec![], vec![], vec![])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TYPE app.mood AS ENUM ('sad', 'it''s', '', E'C:\\x');
        COMMENT ON TYPE app.mood IS 'Feelings';
        CREATE TYPE app."Empty" AS ENUM ();
        "#);
    }

    #[test]
    fn a_domain_states_its_base_collation_default_not_null_and_checks() {
        let check = |check_name: Option<&str>, expression: &str, not_valid: bool| {
            DomainCheckConstraint::new(check_name.map(name), expression, not_valid)
        };
        let domains = vec![
            DomainType::new(
                id("dom_positive"),
                name("positive"),
                data_type("numeric(12,2)"),
                None,
                false,
                None,
                vec![check(Some("positive_check"), "VALUE > (0)::numeric", false)],
                Some("Money".to_owned()),
            ),
            DomainType::new(
                id("dom_code"),
                name("Code"),
                data_type("text"),
                Some("C".to_owned()),
                true,
                Some("'x'::text".to_owned()),
                vec![
                    check(Some("c_len"), "length(VALUE) < 9", false),
                    check(None, "VALUE <> ''::text", false),
                    check(Some("Late"), "VALUE <> 'y'::text", true),
                    check(None, "VALUE <> 'z'::text", true),
                ],
                Some("Codes".to_owned()),
            ),
            DomainType::new(
                id("dom_plain"),
                name("plain"),
                data_type("integer[]"),
                None,
                false,
                None,
                vec![],
                None,
            ),
        ];
        let schemas = [typed_schema("app", vec![], vec![], domains, vec![], vec![])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE DOMAIN app.positive AS numeric(12,2) CONSTRAINT positive_check CHECK (VALUE > (0)::numeric);
        COMMENT ON DOMAIN app.positive IS 'Money';
        CREATE DOMAIN app."Code" AS text COLLATE "C" DEFAULT ('x'::text) NOT NULL CONSTRAINT c_len CHECK (length(VALUE) < 9) CHECK (VALUE <> ''::text);
        ALTER DOMAIN app."Code" ADD CONSTRAINT "Late" CHECK (VALUE <> 'y'::text) NOT VALID;
        ALTER DOMAIN app."Code" ADD CHECK (VALUE <> 'z'::text) NOT VALID;
        COMMENT ON DOMAIN app."Code" IS 'Codes';
        CREATE DOMAIN app.plain AS integer[];
        "#);
    }

    #[test]
    fn a_composite_lists_its_attributes_then_comments_them() {
        let composites = vec![
            CompositeType::new(
                id("cmp_address"),
                name("address"),
                vec![
                    CompositeAttribute::new(name("street"), data_type("text"), None, None),
                    CompositeAttribute::new(
                        name("Zip"),
                        data_type("character varying(10)"),
                        Some("C".to_owned()),
                        Some("Postal code".to_owned()),
                    ),
                    CompositeAttribute::new(name("tags"), data_type("text[]"), None, None),
                ],
                Some("Postal address".to_owned()),
            ),
            CompositeType::new(id("cmp_nothing"), name("nothing"), vec![], None),
        ];
        let schemas = [typed_schema(
            "app",
            vec![],
            vec![],
            vec![],
            composites,
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TYPE app.address AS (street text, "Zip" character varying(10) COLLATE "C", tags text[]);
        COMMENT ON TYPE app.address IS 'Postal address';
        COMMENT ON COLUMN app.address."Zip" IS 'Postal code';
        CREATE TYPE app.nothing AS ();
        "#);
    }

    #[test]
    fn an_extension_is_created_if_not_exists_with_its_schema_and_version_then_commented() {
        let extension = |extension_name: &str, version: &str, schema_name: &str, comment| {
            Extension::new(
                id(&format!("ext_{extension_name}")),
                name(extension_name),
                ExtensionVersion::new(version).unwrap(),
                true,
                reference(schema_name),
                comment,
            )
        };
        let extensions = [
            extension("citext", "1.6", "public", Some("it's text".to_owned())),
            extension("uuid-ossp", "1.1 beta", "My Ext", None),
        ];
        let schemas = [schema("My Ext", None, vec![table("t", vec![])])];
        insta::assert_snapshot!(script_with(&schemas, &extensions), @r#"
        CREATE SCHEMA IF NOT EXISTS "My Ext";
        CREATE EXTENSION IF NOT EXISTS citext WITH SCHEMA public VERSION '1.6';
        COMMENT ON EXTENSION citext IS 'it''s text';
        CREATE EXTENSION IF NOT EXISTS "uuid-ossp" WITH SCHEMA "My Ext" VERSION '1.1 beta';
        CREATE TABLE "My Ext".t ();
        "#);
    }

    #[test]
    fn a_policy_states_only_what_differs_from_the_defaults() {
        let policy = |policy_name: &str,
                      permissive: bool,
                      command: PolicyCommand,
                      roles: &[&str],
                      clauses: (Option<&str>, Option<&str>),
                      comment: Option<&str>| {
            RlsPolicy::new(
                id(&format!("pol_{policy_name}")),
                name(policy_name),
                permissive,
                command,
                strings(roles),
                clauses.0.map(str::to_owned),
                clauses.1.map(str::to_owned),
                comment.map(str::to_owned),
            )
        };
        let mut facets = Facets::of(vec![column("id", "integer")]);
        facets.policies = vec![
            policy(
                "read_all",
                true,
                PolicyCommand::Select,
                &[],
                (Some("true"), None),
                Some("Everyone reads"),
            ),
            policy(
                "Guard",
                false,
                PolicyCommand::Update,
                &["app_user", "Mixed R"],
                (Some("(id > 0)"), Some("(id < 9)")),
                None,
            ),
            policy(
                "ins",
                true,
                PolicyCommand::Insert,
                &["writer"],
                (None, Some("(id > 0)")),
                None,
            ),
            policy(
                "everything",
                true,
                PolicyCommand::All,
                &[],
                (None, None),
                None,
            ),
            policy(
                "del",
                false,
                PolicyCommand::Delete,
                &["select"],
                (Some("false"), None),
                None,
            ),
        ];
        let schemas = [schema("app", None, vec![faceted_table("doc", facets)])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.doc (id integer);
        CREATE POLICY read_all ON app.doc FOR SELECT USING (true);
        COMMENT ON POLICY read_all ON app.doc IS 'Everyone reads';
        CREATE POLICY "Guard" ON app.doc AS RESTRICTIVE FOR UPDATE TO app_user, "Mixed R" USING ((id > 0)) WITH CHECK ((id < 9));
        CREATE POLICY ins ON app.doc FOR INSERT TO writer WITH CHECK ((id > 0));
        CREATE POLICY everything ON app.doc;
        CREATE POLICY del ON app.doc AS RESTRICTIVE FOR DELETE TO "select" USING (false);
        "#);
    }

    fn order_columns() -> Vec<Column> {
        vec![
            Column::new(
                id("col_order_id"),
                name("order_id"),
                data_type("bigint"),
                None,
                true,
                ColumnGenerationRule::None,
                None,
            ),
            Column::new(
                id("col_order_date"),
                name("order_date"),
                data_type("date"),
                None,
                true,
                ColumnGenerationRule::None,
                None,
            ),
        ]
    }

    fn member_of(parent: &str, bound: &str) -> Option<PartitionMembership> {
        Some(PartitionMembership::new(
            reference(parent),
            bound,
            bound == "DEFAULT",
        ))
    }

    #[test]
    fn a_partitioned_table_lists_its_key_and_a_partition_is_created_of_its_parent() {
        let audit = trigger(
            "audit",
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            "audit.log_change",
        );
        let statement = trigger(
            "stmt",
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Statement,
            "audit.log_change",
        );
        let mut parent = Facets::of(order_columns());
        parent.partitioning = Some(Partitioning::new(
            PartitionStrategy::Range,
            strings(&["order_date"]),
        ));
        parent.triggers = vec![audit.clone(), statement.clone()];
        let mut year = Facets::of(vec![
            column("order_id", "bigint"),
            commented_column("order_date", "date", "Booked on"),
        ]);
        year.membership = member_of(
            "app.orders",
            "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
        );
        year.partitioning = Some(Partitioning::new(
            PartitionStrategy::List,
            strings(&["order_id"]),
        ));
        year.triggers = vec![audit.clone(), statement];
        year.comment = Some("Year 2024");
        let mut fallback = Facets::of(order_columns());
        fallback.membership = member_of("app.orders", "DEFAULT");
        let mut hashed = Facets::of(vec![column("id", "integer"), column("code", "text")]);
        hashed.partitioning = Some(Partitioning::new(
            PartitionStrategy::Hash,
            strings(&["id", "lower(code)"]),
        ));
        // In another schema than its parent, holding the clone of its
        // parent's row trigger.
        let mut old = Facets::of(order_columns());
        old.triggers = vec![audit];
        old.membership = member_of(
            "app.orders",
            "FOR VALUES FROM ('2000-01-01') TO ('2024-01-01')",
        );
        let schemas = [
            schema(
                "app",
                None,
                vec![
                    faceted_table("orders", parent),
                    faceted_table("orders_2024", year),
                    faceted_table("orders_default", fallback),
                    faceted_table("h", hashed),
                ],
            ),
            schema("Arch", None, vec![faceted_table("orders_old", old)]),
        ];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.orders (order_id bigint NOT NULL, order_date date NOT NULL) PARTITION BY RANGE (order_date);
        CREATE TRIGGER audit AFTER INSERT ON app.orders FOR EACH ROW EXECUTE FUNCTION audit.log_change();
        CREATE TRIGGER stmt AFTER INSERT ON app.orders FOR EACH STATEMENT EXECUTE FUNCTION audit.log_change();
        CREATE TABLE app.orders_2024 PARTITION OF app.orders FOR VALUES FROM ('2024-01-01') TO ('2025-01-01') PARTITION BY LIST (order_id);
        COMMENT ON TABLE app.orders_2024 IS 'Year 2024';
        COMMENT ON COLUMN app.orders_2024.order_date IS 'Booked on';
        CREATE TRIGGER stmt AFTER INSERT ON app.orders_2024 FOR EACH STATEMENT EXECUTE FUNCTION audit.log_change();
        CREATE TABLE app.orders_default PARTITION OF app.orders DEFAULT;
        CREATE TABLE app.h (id integer, code text) PARTITION BY HASH (id, lower(code));
        CREATE SCHEMA IF NOT EXISTS "Arch";
        CREATE TABLE "Arch".orders_old PARTITION OF app.orders FOR VALUES FROM ('2000-01-01') TO ('2024-01-01');
        "#);
    }

    #[test]
    fn a_column_added_to_a_partitioned_table_is_added_to_it_alone() {
        let models = |noted: bool, partitions: &[(&str, &str)]| {
            let with_note = |mut columns: Vec<Column>| {
                if noted {
                    columns.push(column("note", "text"));
                }
                columns
            };
            let mut parent = Facets::of(with_note(order_columns()));
            parent.partitioning = Some(Partitioning::new(
                PartitionStrategy::Range,
                strings(&["order_date"]),
            ));
            let mut tables = vec![faceted_table("orders", parent)];
            for (partition, bound) in partitions {
                let mut facets = Facets::of(with_note(order_columns()));
                facets.membership = member_of("app.orders", bound);
                tables.push(faceted_table(partition, facets));
            }
            [schema("app", None, tables)]
        };
        let year_2024 = (
            "orders_2024",
            "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
        );
        let year_2025 = (
            "orders_2025",
            "FOR VALUES FROM ('2025-01-01') TO ('2026-01-01')",
        );
        let base = models(false, &[year_2024]);
        let target = models(true, &[year_2024, year_2025]);
        insta::assert_snapshot!(script_between(&base, &target), @r"
        ALTER TABLE app.orders ADD COLUMN note text;
        CREATE TABLE app.orders_2025 PARTITION OF app.orders FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
        ");
    }

    #[test]
    fn a_check_and_indexes_a_partition_takes_from_its_parent_are_not_stated_again() {
        let ranged = |table_name: &str,
                      constraints: Vec<Constraint>,
                      indexes: Vec<Index>,
                      membership: Option<PartitionMembership>| {
            Table::new(
                id(&format!("tbl_{table_name}")),
                name(table_name),
                None,
                false,
                order_columns(),
                constraints,
                indexes,
                vec![],
                RowSecurity::new(false, false),
                vec![],
                membership
                    .is_none()
                    .then(|| Partitioning::new(PartitionStrategy::Range, strings(&["order_date"]))),
                membership,
            )
        };
        let positive = || constraint("positive", check("(order_id > 0)", false, false));
        let by_id = |index_name: &str| index(index_name, false, "btree", vec![on("order_id")]);
        let unique = ConstraintKind::Unique {
            columns: strings(&["order_id", "order_date"]),
            include: vec![],
            nulls_not_distinct: false,
            deferrability: Deferrability::NotDeferrable,
        };
        let parent = ranged(
            "orders",
            vec![positive(), constraint("keyed", unique)],
            vec![by_id("orders_order_id_idx"), by_id("orders_order_id_idx1")],
            None,
        );
        // An index unlike the parent's in one part of its definition.
        let unlike = |index_name: &str,
                      unique: bool,
                      access_method: &str,
                      key: &str,
                      include: &[&str],
                      nulls_not_distinct: bool,
                      predicate: Option<&str>| {
            Index::new(
                id(&format!("idx_{index_name}")),
                name(index_name),
                unique,
                method(access_method),
                vec![on(key)],
                strings(include),
                nulls_not_distinct,
                predicate.map(str::to_owned),
            )
        };
        // The parent's check under its name; a check named as the parent's
        // unique key, whose clone PostgreSQL names otherwise; an index
        // unlike the parent's in each part of its definition, ahead of the
        // two clones of the parent's alike indexes (one renamed); and a
        // third index alike.
        let partition = ranged(
            "orders_2024",
            vec![
                positive(),
                constraint("keyed", check("(order_id < 9)", false, false)),
            ],
            vec![
                unlike("uniquely", true, "btree", "order_id", &[], false, None),
                unlike("hashed", false, "hash", "order_id", &[], false, None),
                unlike("by_date", false, "btree", "order_date", &[], false, None),
                unlike(
                    "covering",
                    false,
                    "btree",
                    "order_id",
                    &["order_date"],
                    false,
                    None,
                ),
                unlike("nulls_alike", false, "btree", "order_id", &[], true, None),
                unlike(
                    "partial",
                    false,
                    "btree",
                    "order_id",
                    &[],
                    false,
                    Some("order_id > 0"),
                ),
                by_id("orders_2024_order_id_idx"),
                by_id("renamed"),
                by_id("orders_2024_order_id_idx2"),
            ],
            member_of(
                "app.orders",
                "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
            ),
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![parent, partition])]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.orders (order_id bigint NOT NULL, order_date date NOT NULL) PARTITION BY RANGE (order_date);
        ALTER TABLE app.orders ADD CONSTRAINT positive CHECK ((order_id > 0));
        ALTER TABLE app.orders ADD CONSTRAINT keyed UNIQUE (order_id, order_date);
        CREATE INDEX orders_order_id_idx ON app.orders USING btree (order_id);
        CREATE INDEX orders_order_id_idx1 ON app.orders USING btree (order_id);
        CREATE TABLE app.orders_2024 PARTITION OF app.orders FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
        ALTER TABLE app.orders_2024 ADD CONSTRAINT keyed CHECK ((order_id < 9));
        CREATE UNIQUE INDEX uniquely ON app.orders_2024 USING btree (order_id);
        CREATE INDEX hashed ON app.orders_2024 USING hash (order_id);
        CREATE INDEX by_date ON app.orders_2024 USING btree (order_date);
        CREATE INDEX covering ON app.orders_2024 USING btree (order_id) INCLUDE (order_date);
        CREATE INDEX nulls_alike ON app.orders_2024 USING btree (order_id) NULLS NOT DISTINCT;
        CREATE INDEX partial ON app.orders_2024 USING btree (order_id) WHERE order_id > 0;
        CREATE INDEX orders_2024_order_id_idx2 ON app.orders_2024 USING btree (order_id);
        ");
    }

    #[test]
    fn an_empty_partition_key_is_emitted_as_stored() {
        let mut keyless = Facets::of(order_columns());
        keyless.partitioning = Some(Partitioning::new(PartitionStrategy::Range, vec![]));
        insta::assert_snapshot!(script(&[schema("app", None, vec![faceted_table("orders", keyless)])]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.orders (order_id bigint NOT NULL, order_date date NOT NULL) PARTITION BY RANGE ();
        ");
    }

    #[test]
    fn a_partition_states_the_not_null_and_defaults_its_columns_hold_beyond_its_parents() {
        let shaped = |column_name: &str, not_null: bool, default: Option<&str>| {
            Column::new(
                id(&format!("col_{column_name}")),
                name(column_name),
                data_type("integer"),
                None,
                not_null,
                default.map_or(ColumnGenerationRule::None, |expression| {
                    ColumnGenerationRule::DefaultExpression(expression.to_owned())
                }),
                None,
            )
        };
        let generated = || {
            ruled_column(
                "g",
                "integer",
                ColumnGenerationRule::GeneratedExpression("id * 2".to_owned()),
            )
        };
        let mut parent = Facets::of(vec![
            shaped("id", true, None),
            shaped("a", false, Some("1")),
            shaped("b", false, None),
            shaped("c", true, None),
            shaped("Mixed", false, Some("1")),
            shaped("k", false, Some("1")),
            generated(),
        ]);
        parent.partitioning = Some(Partitioning::new(
            PartitionStrategy::Range,
            strings(&["id"]),
        ));
        // Alike the parent's: `id`, `c`, `k`, `g`; its own beyond them: a
        // default for `a`, NOT NULL and a default for `b`, no default for
        // `Mixed`; and `own`, which the parent does not hold.
        let mut low = Facets::of(vec![
            shaped("id", true, None),
            shaped("a", false, Some("7")),
            shaped("b", true, Some("3")),
            shaped("c", true, None),
            shaped("Mixed", false, None),
            shaped("k", false, Some("1")),
            generated(),
            shaped("own", true, Some("5")),
        ]);
        low.membership = member_of("app.p", "FOR VALUES FROM (0) TO (10)");
        low.partitioning = Some(Partitioning::new(PartitionStrategy::List, strings(&["id"])));
        // A partition of a table the model does not hold.
        let mut far = Facets::of(vec![shaped("id", true, Some("2"))]);
        far.membership = member_of("ext.p", "DEFAULT");
        let schemas = [schema(
            "app",
            None,
            vec![
                faceted_table("p", parent),
                faceted_table("low", low),
                faceted_table("far", far),
            ],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.p (id integer NOT NULL, a integer DEFAULT (1), b integer, c integer NOT NULL, "Mixed" integer DEFAULT (1), k integer DEFAULT (1), g integer GENERATED ALWAYS AS (id * 2) STORED) PARTITION BY RANGE (id);
        CREATE TABLE app.low PARTITION OF app.p (a DEFAULT (7), b NOT NULL DEFAULT (3)) FOR VALUES FROM (0) TO (10) PARTITION BY LIST (id);
        ALTER TABLE app.low ALTER COLUMN "Mixed" DROP DEFAULT;
        CREATE TABLE app.far PARTITION OF ext.p DEFAULT;
        "#);
    }

    #[test]
    fn a_grandchild_partition_is_matched_against_its_immediate_parent() {
        let row_trigger = |trigger_name: &str| {
            trigger(
                trigger_name,
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                TriggerLevel::Row,
                "audit.log_change",
            )
        };
        let tier = |table_name: &str,
                    checks: &[(&str, &str)],
                    indexes: &[(&str, &str)],
                    triggers: &[&str],
                    partitioning: Option<Partitioning>,
                    membership: Option<PartitionMembership>| {
            Table::new(
                id(&format!("tbl_{table_name}")),
                name(table_name),
                None,
                false,
                order_columns(),
                checks
                    .iter()
                    .map(|(check_name, expression)| {
                        constraint(check_name, check(expression, false, false))
                    })
                    .collect(),
                indexes
                    .iter()
                    .map(|(index_name, key)| index(index_name, false, "btree", vec![on(key)]))
                    .collect(),
                triggers.iter().map(|t| row_trigger(t)).collect(),
                RowSecurity::new(false, false),
                vec![],
                partitioning,
                membership,
            )
        };
        // The root holds `positive`, an index on `order_id`, and `audit`;
        // the middle partition holds their clones and, of its own, `small`,
        // an index on `order_date`, and `mid_audit`; the leaf holds the
        // clones of all six, which its immediate parent, the middle, holds.
        let root = tier(
            "orders",
            &[("positive", "(order_id > 0)")],
            &[("orders_order_id_idx", "order_id")],
            &["audit"],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                strings(&["order_date"]),
            )),
            None,
        );
        let middle = tier(
            "orders_2024",
            &[
                ("positive", "(order_id > 0)"),
                ("small", "(order_id < 100)"),
            ],
            &[
                ("orders_2024_order_id_idx", "order_id"),
                ("orders_2024_order_date_idx", "order_date"),
            ],
            &["audit", "mid_audit"],
            Some(Partitioning::new(
                PartitionStrategy::List,
                strings(&["order_id"]),
            )),
            member_of(
                "app.orders",
                "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
            ),
        );
        let leaf = tier(
            "orders_2024_low",
            &[
                ("positive", "(order_id > 0)"),
                ("small", "(order_id < 100)"),
            ],
            &[
                ("orders_2024_low_order_id_idx", "order_id"),
                ("orders_2024_low_order_date_idx", "order_date"),
            ],
            &["audit", "mid_audit"],
            None,
            member_of("app.orders_2024", "FOR VALUES IN (1, 2)"),
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![root, middle, leaf])]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.orders (order_id bigint NOT NULL, order_date date NOT NULL) PARTITION BY RANGE (order_date);
        ALTER TABLE app.orders ADD CONSTRAINT positive CHECK ((order_id > 0));
        CREATE INDEX orders_order_id_idx ON app.orders USING btree (order_id);
        CREATE TRIGGER audit AFTER INSERT ON app.orders FOR EACH ROW EXECUTE FUNCTION audit.log_change();
        CREATE TABLE app.orders_2024 PARTITION OF app.orders FOR VALUES FROM ('2024-01-01') TO ('2025-01-01') PARTITION BY LIST (order_id);
        ALTER TABLE app.orders_2024 ADD CONSTRAINT small CHECK ((order_id < 100));
        CREATE INDEX orders_2024_order_date_idx ON app.orders_2024 USING btree (order_date);
        CREATE TRIGGER mid_audit AFTER INSERT ON app.orders_2024 FOR EACH ROW EXECUTE FUNCTION audit.log_change();
        CREATE TABLE app.orders_2024_low PARTITION OF app.orders_2024 FOR VALUES IN (1, 2);
        ");
    }

    #[test]
    fn an_empty_change_set_emits_nothing() {
        assert_eq!(script(&[]), "");
    }

    #[test]
    fn a_schema_is_created_unless_it_exists_then_commented() {
        let schemas = [
            schema("hr", Some("Human resources"), vec![]),
            schema("Sales", None, vec![]),
        ];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS hr;
        COMMENT ON SCHEMA hr IS 'Human resources';
        CREATE SCHEMA IF NOT EXISTS "Sales";
        "#);
    }

    #[test]
    fn a_table_is_created_without_columns_then_commented_and_secured() {
        let tables = vec![
            table("plain", vec![]),
            secured_table(
                "scratch",
                Some("Rebuilt nightly"),
                true,
                RowSecurity::new(false, false),
                vec![],
            ),
            secured_table("guarded", None, false, RowSecurity::new(true, true), vec![]),
            secured_table(
                "forced_only",
                None,
                false,
                RowSecurity::new(false, true),
                vec![],
            ),
            secured_table(
                "enabled_only",
                None,
                false,
                RowSecurity::new(true, false),
                vec![],
            ),
        ];
        insta::assert_snapshot!(script(&[schema("app", None, tables)]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.plain ();
        CREATE UNLOGGED TABLE app.scratch ();
        COMMENT ON TABLE app.scratch IS 'Rebuilt nightly';
        CREATE TABLE app.guarded ();
        ALTER TABLE app.guarded ENABLE ROW LEVEL SECURITY;
        ALTER TABLE app.guarded FORCE ROW LEVEL SECURITY;
        CREATE TABLE app.forced_only ();
        ALTER TABLE app.forced_only FORCE ROW LEVEL SECURITY;
        CREATE TABLE app.enabled_only ();
        ALTER TABLE app.enabled_only ENABLE ROW LEVEL SECURITY;
        ");
    }

    #[test]
    fn a_default_is_parenthesized_and_a_generated_column_stored() {
        let columns = vec![
            ruled_column(
                "flag",
                "boolean",
                ColumnGenerationRule::DefaultExpression("true AND false".to_owned()),
            ),
            ruled_column(
                "created",
                "timestamp with time zone",
                ColumnGenerationRule::DefaultExpression("now()".to_owned()),
            ),
            column("price", "numeric(12,2)"),
            ruled_column(
                "gross",
                "numeric(14,2)",
                ColumnGenerationRule::GeneratedExpression("price * 1.2".to_owned()),
            ),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (flag boolean DEFAULT (true AND false), created timestamp with time zone DEFAULT (now()), price numeric(12,2), gross numeric(14,2) GENERATED ALWAYS AS (price * 1.2) STORED);
        ");
    }

    #[test]
    fn an_identity_column_states_every_sequence_option() {
        let cycling =
            IdentitySequence::new(data_type("bigint"), false, -5, -1, i64::MIN, -1, 20, true);
        let columns = vec![
            ruled_column(
                "id",
                "integer",
                ColumnGenerationRule::Identity(
                    IdentityGeneration::Always,
                    sequence("integer", 1, 1, (1, 2_147_483_647)),
                ),
            ),
            ruled_column(
                "countdown",
                "bigint",
                ColumnGenerationRule::Identity(IdentityGeneration::ByDefault, cycling),
            ),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (id integer GENERATED ALWAYS AS IDENTITY (START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 2147483647 CACHE 1 NO CYCLE), countdown bigint GENERATED BY DEFAULT AS IDENTITY (START WITH -5 INCREMENT BY -1 MINVALUE -9223372036854775808 MAXVALUE -1 CACHE 20 CYCLE));
        ");
    }

    #[test]
    fn an_identity_sequence_typed_unlike_its_column_states_no_option() {
        let columns = vec![ruled_column(
            "id",
            "integer",
            ColumnGenerationRule::Identity(
                IdentityGeneration::Always,
                sequence("bigint", 1, 1, (1, i64::MAX)),
            ),
        )];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (id integer GENERATED ALWAYS AS IDENTITY);
        ");
    }

    #[test]
    fn identifiers_are_quoted_as_quote_ident_quotes_them() {
        let columns = vec![
            column("select", "integer"),
            column("Mixed", "integer"),
            column("a\"b", "integer"),
            column("cost$", "integer"),
            column("_ok1", "integer"),
            column("1st", "integer"),
        ];
        let schemas = [schema("Ord ers", None, vec![table("user", columns)])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS "Ord ers";
        CREATE TABLE "Ord ers"."user" ("select" integer, "Mixed" integer, "a""b" integer, "cost$" integer, _ok1 integer, "1st" integer);
        "#);
    }

    #[test]
    fn comments_are_quoted_as_quote_literal_quotes_them() {
        let schemas = [
            schema("a", Some("it's"), vec![]),
            schema("b", Some(r"C:\temp"), vec![]),
            schema("c", Some(r"it's C:\temp"), vec![]),
            schema("d", Some("two\nlines"), vec![]),
        ];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS a;
        COMMENT ON SCHEMA a IS 'it''s';
        CREATE SCHEMA IF NOT EXISTS b;
        COMMENT ON SCHEMA b IS E'C:\\temp';
        CREATE SCHEMA IF NOT EXISTS c;
        COMMENT ON SCHEMA c IS E'it''s C:\\temp';
        CREATE SCHEMA IF NOT EXISTS d;
        COMMENT ON SCHEMA d IS 'two
        lines';
        ");
    }

    #[test]
    fn a_member_created_under_an_existing_owner_is_created_alone() {
        let base = [schema(
            "app",
            None,
            vec![table("item", vec![column("id", "integer")])],
        )];
        let target = [schema(
            "app",
            None,
            vec![
                table(
                    "item",
                    vec![column("id", "integer"), column("note", "text")],
                ),
                table("extra", vec![]),
            ],
        )];
        insta::assert_snapshot!(script_between(&base, &target), @r"
        ALTER TABLE app.item ADD COLUMN note text;
        CREATE TABLE app.extra ();
        ");
    }

    #[test]
    fn keys_are_added_with_include_nulls_not_distinct_and_deferrability() {
        let item = keyed_table(
            "item",
            vec![
                column("id", "integer"),
                column("code", "text"),
                column("note", "text"),
            ],
            vec![
                constraint(
                    "item_pkey",
                    ConstraintKind::PrimaryKey {
                        columns: strings(&["id"]),
                        include: vec![],
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "item_code_key",
                    ConstraintKind::Unique {
                        columns: strings(&["code"]),
                        include: strings(&["note"]),
                        nulls_not_distinct: true,
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: false,
                        },
                    },
                ),
                constraint(
                    "item_pair_key",
                    ConstraintKind::Unique {
                        columns: strings(&["code", "note"]),
                        include: vec![],
                        nulls_not_distinct: false,
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: true,
                        },
                    },
                ),
            ],
            vec![],
        );
        let order = keyed_table(
            "Order",
            vec![column("Key", "integer"), column("select", "text")],
            vec![constraint(
                "Order_pkey",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["Key"]),
                    include: strings(&["select"]),
                    deferrability: Deferrability::Deferrable {
                        initially_deferred: true,
                    },
                },
            )],
            vec![],
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![item, order])]), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (id integer, code text, note text);
        ALTER TABLE app.item ADD CONSTRAINT item_pkey PRIMARY KEY (id);
        ALTER TABLE app.item ADD CONSTRAINT item_code_key UNIQUE NULLS NOT DISTINCT (code) INCLUDE (note) DEFERRABLE;
        ALTER TABLE app.item ADD CONSTRAINT item_pair_key UNIQUE (code, note) DEFERRABLE INITIALLY DEFERRED;
        CREATE TABLE app."Order" ("Key" integer, "select" text);
        ALTER TABLE app."Order" ADD CONSTRAINT "Order_pkey" PRIMARY KEY ("Key") INCLUDE ("select") DEFERRABLE INITIALLY DEFERRED;
        "#);
    }

    #[test]
    fn a_foreign_key_states_only_what_differs_from_the_defaults() {
        let parent = keyed_table(
            "parent",
            vec![column("id", "integer"), column("code", "text")],
            vec![
                constraint(
                    "parent_pkey",
                    ConstraintKind::PrimaryKey {
                        columns: strings(&["id"]),
                        include: vec![],
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "parent_pair_key",
                    ConstraintKind::Unique {
                        columns: strings(&["id", "code"]),
                        include: vec![],
                        nulls_not_distinct: false,
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
            ],
            vec![],
        );
        let deferred = ConstraintKind::ForeignKey {
            columns: strings(&["parent_id", "code"]),
            referenced_table: reference("app.parent"),
            referenced_columns: strings(&["id", "code"]),
            on_delete: DeleteAction::Restrict,
            on_update: ReferentialAction::Cascade,
            match_type: MatchType::Full,
            deferrability: Deferrability::Deferrable {
                initially_deferred: true,
            },
            not_valid: true,
        };
        let child = keyed_table(
            "child",
            vec![
                column("parent_id", "integer"),
                column("code", "text"),
                column("Other", "text"),
            ],
            vec![
                constraint(
                    "child_plain_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::NoAction,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                ),
                constraint("child_deferred_fk", deferred),
                constraint(
                    "child_set_null_fk",
                    foreign_key(
                        &["parent_id", "Other"],
                        "app.parent",
                        &["id", "code"],
                        DeleteAction::SetNull {
                            columns: Some(strings(&["Other"])),
                        },
                        ReferentialAction::SetDefault,
                        MatchType::Simple,
                    ),
                ),
                constraint(
                    "child_set_default_fk",
                    foreign_key(
                        &["parent_id", "code"],
                        "app.parent",
                        &["id", "code"],
                        DeleteAction::SetDefault {
                            columns: Some(strings(&["parent_id", "code"])),
                        },
                        ReferentialAction::SetNull,
                        MatchType::Simple,
                    ),
                ),
                constraint(
                    "child_whole_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::SetNull { columns: None },
                        ReferentialAction::Restrict,
                        MatchType::Partial,
                    ),
                ),
                constraint(
                    "child_cascade_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::Cascade,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                ),
                constraint(
                    "child_default_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::SetDefault { columns: None },
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                ),
            ],
            vec![],
        );
        let script = script(&[schema("app", None, vec![parent, child])]);
        let foreign_keys: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("FOREIGN KEY"))
            .collect();
        insta::assert_snapshot!(foreign_keys.join("\n"), @r#"
        ALTER TABLE app.child ADD CONSTRAINT child_plain_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id);
        ALTER TABLE app.child ADD CONSTRAINT child_deferred_fk FOREIGN KEY (parent_id, code) REFERENCES app.parent(id, code) MATCH FULL ON UPDATE CASCADE ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED NOT VALID;
        ALTER TABLE app.child ADD CONSTRAINT child_set_null_fk FOREIGN KEY (parent_id, "Other") REFERENCES app.parent(id, code) ON UPDATE SET DEFAULT ON DELETE SET NULL ("Other");
        ALTER TABLE app.child ADD CONSTRAINT child_set_default_fk FOREIGN KEY (parent_id, code) REFERENCES app.parent(id, code) ON UPDATE SET NULL ON DELETE SET DEFAULT (parent_id, code);
        ALTER TABLE app.child ADD CONSTRAINT child_whole_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id) MATCH PARTIAL ON UPDATE RESTRICT ON DELETE SET NULL;
        ALTER TABLE app.child ADD CONSTRAINT child_cascade_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id) ON DELETE CASCADE;
        ALTER TABLE app.child ADD CONSTRAINT child_default_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id) ON DELETE SET DEFAULT;
        "#);
    }

    #[test]
    fn a_referenced_table_is_spelled_by_the_names_the_model_splits_it_into() {
        let target_table = keyed_table(
            "c.d",
            vec![column("id", "integer")],
            vec![constraint(
                "cd_pkey",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["id"]),
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
        );
        let referencing = |constraint_name: &str, referenced: &str| {
            constraint(
                constraint_name,
                foreign_key(
                    &["id"],
                    referenced,
                    &["id"],
                    DeleteAction::NoAction,
                    ReferentialAction::NoAction,
                    MatchType::Simple,
                ),
            )
        };
        let user = keyed_table(
            "user",
            vec![column("id", "integer")],
            vec![
                referencing("to_dotted", "a.b.c.d"),
                referencing("to_external", "Ext.Some Table"),
                referencing("to_external_dotted", "ext.x.y"),
                referencing("to_unqualified", "Lonely"),
            ],
            vec![],
        );
        let schemas = [
            schema("a.b", None, vec![target_table]),
            schema("app", None, vec![user]),
        ];
        let script = script(&schemas);
        let foreign_keys: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("FOREIGN KEY"))
            .collect();
        insta::assert_snapshot!(foreign_keys.join("\n"), @r#"
        ALTER TABLE app."user" ADD CONSTRAINT to_dotted FOREIGN KEY (id) REFERENCES "a.b"."c.d"(id);
        ALTER TABLE app."user" ADD CONSTRAINT to_external FOREIGN KEY (id) REFERENCES "Ext"."Some Table"(id);
        ALTER TABLE app."user" ADD CONSTRAINT to_external_dotted FOREIGN KEY (id) REFERENCES ext."x.y"(id);
        ALTER TABLE app."user" ADD CONSTRAINT to_unqualified FOREIGN KEY (id) REFERENCES "Lonely"(id);
        "#);
    }

    #[test]
    fn a_check_states_no_inherit_then_not_valid() {
        let item = keyed_table(
            "item",
            vec![column("qty", "integer")],
            vec![
                constraint("qty_positive", check("qty > 0", false, false)),
                constraint("qty_local", check("qty < 100", false, true)),
                constraint("qty_later", check("(qty <> 13)", true, false)),
                constraint("qty_both", check("qty <> 7 AND qty <> 9", true, true)),
            ],
            vec![],
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![item])]), @"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (qty integer);
        ALTER TABLE app.item ADD CONSTRAINT qty_positive CHECK (qty > 0);
        ALTER TABLE app.item ADD CONSTRAINT qty_local CHECK (qty < 100) NO INHERIT;
        ALTER TABLE app.item ADD CONSTRAINT qty_later CHECK ((qty <> 13)) NOT VALID;
        ALTER TABLE app.item ADD CONSTRAINT qty_both CHECK (qty <> 7 AND qty <> 9) NO INHERIT NOT VALID;
        ");
    }

    #[test]
    fn an_exclusion_states_each_element_its_operator_include_and_predicate() {
        let element = |target, class, sort, nulls, collation: Option<&str>, operator| {
            ExclusionElement::new(
                target,
                class,
                sort,
                nulls,
                collation.map(str::to_owned),
                operator,
            )
        };
        let column_target = |value: &str| ColumnOrExpression::Column(value.to_owned());
        let booking = keyed_table(
            "booking",
            vec![
                column("room", "integer"),
                column("during", "tstzrange"),
                column("code", "text"),
                column("note", "text"),
            ],
            vec![
                constraint(
                    "booking_overlap",
                    ConstraintKind::Exclusion {
                        using: method("gist"),
                        elements: vec![
                            element(column_target("room"), None, None, None, None, "="),
                            element(column_target("during"), None, None, None, None, "&&"),
                        ],
                        predicate: None,
                        include: vec![],
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "booking_code",
                    ConstraintKind::Exclusion {
                        using: method("btree"),
                        elements: vec![
                            element(
                                column_target("code"),
                                operator_class("text_pattern_ops", &[]),
                                Some(SortOrder::Desc),
                                Some(NullsOrder::Last),
                                Some("C"),
                                "=",
                            ),
                            element(
                                ColumnOrExpression::Expression("lower(note)".to_owned()),
                                None,
                                Some(SortOrder::Asc),
                                Some(NullsOrder::Last),
                                None,
                                "=",
                            ),
                        ],
                        predicate: Some("note IS NOT NULL".to_owned()),
                        include: strings(&["room"]),
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: true,
                        },
                    },
                ),
                constraint(
                    "booking_trgm",
                    ConstraintKind::Exclusion {
                        using: method("gist"),
                        elements: vec![element(
                            column_target("note"),
                            operator_class("gist_trgm_ops", &[("siglen", "32")]),
                            None,
                            None,
                            None,
                            "=",
                        )],
                        predicate: None,
                        include: vec![],
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: false,
                        },
                    },
                ),
            ],
            vec![],
        );
        let script = script(&[schema("app", None, vec![booking])]);
        let exclusions: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("EXCLUDE"))
            .collect();
        insta::assert_snapshot!(exclusions.join("\n"), @r#"
        ALTER TABLE app.booking ADD CONSTRAINT booking_overlap EXCLUDE USING gist (room WITH =, during WITH &&);
        ALTER TABLE app.booking ADD CONSTRAINT booking_code EXCLUDE USING btree (code COLLATE "C" text_pattern_ops DESC NULLS LAST WITH =, (lower(note)) WITH =) INCLUDE (room) WHERE (note IS NOT NULL) DEFERRABLE INITIALLY DEFERRED;
        ALTER TABLE app.booking ADD CONSTRAINT booking_trgm EXCLUDE USING gist (note gist_trgm_ops (siglen='32') WITH =) DEFERRABLE;
        "#);
    }

    #[test]
    fn an_index_is_created_with_its_method_columns_include_and_predicate() {
        let index_column = |target, class, sort, nulls, collation: Option<&str>| {
            IndexColumn::new(target, class, sort, nulls, collation.map(str::to_owned))
        };
        let covering = Index::new(
            id("idx_item_code"),
            name("item_code_idx"),
            true,
            method("btree"),
            vec![index_column(
                ColumnOrExpression::Column("code".to_owned()),
                operator_class("text_pattern_ops", &[]),
                Some(SortOrder::Desc),
                Some(NullsOrder::First),
                Some("C"),
            )],
            strings(&["note", "Extra"]),
            true,
            Some("note IS NOT NULL AND code <> ''::text".to_owned()),
        );
        let trigram = index(
            "Item Trgm",
            false,
            "gist",
            vec![index_column(
                ColumnOrExpression::Column("note".to_owned()),
                operator_class(
                    "gist_trgm_ops",
                    &[("siglen", "32"), ("Mode", "a b"), ("kind", "fast")],
                ),
                None,
                None,
                None,
            )],
        );
        let item = keyed_table(
            "item",
            vec![
                column("code", "text"),
                column("note", "text"),
                column("Extra", "text"),
            ],
            vec![],
            vec![
                index("item_note_idx", false, "btree", vec![on("note")]),
                covering,
                index(
                    "item_lower_idx",
                    false,
                    "btree",
                    vec![
                        index_column(
                            ColumnOrExpression::Expression("lower(code)".to_owned()),
                            None,
                            Some(SortOrder::Asc),
                            Some(NullsOrder::Last),
                            None,
                        ),
                        index_column(
                            ColumnOrExpression::Expression("(note || code)".to_owned()),
                            None,
                            None,
                            None,
                            None,
                        ),
                    ],
                ),
                trigram,
                index("item_hash_idx", false, "hash", vec![on("Extra")]),
            ],
        );
        let script = script(&[schema("app", None, vec![item])]);
        let indexes: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("INDEX"))
            .collect();
        insta::assert_snapshot!(indexes.join("\n"), @r#"
        CREATE INDEX item_note_idx ON app.item USING btree (note);
        CREATE UNIQUE INDEX item_code_idx ON app.item USING btree (code COLLATE "C" text_pattern_ops DESC) INCLUDE (note, "Extra") NULLS NOT DISTINCT WHERE note IS NOT NULL AND code <> ''::text;
        CREATE INDEX item_lower_idx ON app.item USING btree ((lower(code)), ((note || code)));
        CREATE INDEX "Item Trgm" ON app.item USING gist (note gist_trgm_ops ("Mode"='a b', kind=fast, siglen='32'));
        CREATE INDEX item_hash_idx ON app.item USING hash ("Extra");
        "#);
    }

    /// `DESC` exactly when descending; `NULLS FIRST` or `NULLS LAST` only
    /// where it differs from the direction's default, `NULLS FIRST` for
    /// `DESC` and `NULLS LAST` otherwise, as `pg_get_indexdef` writes it.
    #[test]
    fn an_index_column_states_its_direction_and_only_a_non_default_nulls_order() {
        let orders = [
            (None, None),
            (None, Some(NullsOrder::First)),
            (None, Some(NullsOrder::Last)),
            (Some(SortOrder::Asc), None),
            (Some(SortOrder::Asc), Some(NullsOrder::First)),
            (Some(SortOrder::Asc), Some(NullsOrder::Last)),
            (Some(SortOrder::Desc), None),
            (Some(SortOrder::Desc), Some(NullsOrder::First)),
            (Some(SortOrder::Desc), Some(NullsOrder::Last)),
        ];
        let columns = orders
            .into_iter()
            .map(|(sort, nulls)| {
                IndexColumn::new(
                    ColumnOrExpression::Column("v".to_owned()),
                    None,
                    sort,
                    nulls,
                    None,
                )
            })
            .collect();
        let item = keyed_table(
            "item",
            vec![column("v", "integer")],
            vec![],
            vec![index("item_v_idx", false, "btree", columns)],
        );
        let script = script(&[schema("app", None, vec![item])]);
        let indexes: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("INDEX"))
            .collect();
        insta::assert_snapshot!(indexes.join("\n"), @"CREATE INDEX item_v_idx ON app.item USING btree (v, v NULLS FIRST, v, v, v NULLS FIRST, v, v DESC, v DESC, v DESC NULLS LAST);");
    }

    #[test]
    fn an_index_of_a_materialized_view_is_created_on_it() {
        let totals = MaterializedView::new(
            id("mv_totals"),
            name("Totals"),
            vec![],
            Definition::new("SELECT 1 AS id").unwrap(),
            vec![],
            true,
            vec![index("totals_id_idx", true, "btree", vec![on("id")])],
            None,
        );
        let schemas = [SchemaModel::new(
            id("sch_app"),
            name("app"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![totals],
            vec![],
            vec![],
        )];
        let script = script(&schemas);
        let indexes: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("INDEX"))
            .collect();
        insta::assert_snapshot!(indexes.join("\n"), @r#"CREATE UNIQUE INDEX totals_id_idx ON app."Totals" USING btree (id);"#);
    }

    #[test]
    fn a_key_and_an_index_added_to_an_existing_table_are_created_alone() {
        let columns = || vec![column("id", "integer"), column("code", "text")];
        let base = [schema(
            "app",
            None,
            vec![keyed_table("item", columns(), vec![], vec![])],
        )];
        let target = [schema(
            "app",
            None,
            vec![keyed_table(
                "item",
                columns(),
                vec![constraint(
                    "item_code_check",
                    check("code <> ''", false, false),
                )],
                vec![index("item_code_idx", false, "btree", vec![on("code")])],
            )],
        )];
        insta::assert_snapshot!(script_between(&base, &target), @r"
        ALTER TABLE app.item ADD CONSTRAINT item_code_check CHECK (code <> '');
        CREATE INDEX item_code_idx ON app.item USING btree (code);
        ");
    }

    #[test]
    fn a_view_is_created_from_its_query_with_its_options_then_commented() {
        let views = vec![
            view(
                "Item List",
                vec![
                    view_column("id", "integer", None),
                    view_column("Label", "text", Some("Shown label")),
                ],
                " SELECT item.id,\n    item.label AS \"Label\"\n   FROM app.item;",
                &["app.item"],
                (None, false, false),
                Some("All items"),
            ),
            view(
                "guarded",
                vec![view_column("id", "integer", None)],
                " SELECT item.id\n   FROM app.item\n  WHERE item.id > 0;",
                &["app.item"],
                (Some(CheckOption::Cascaded), true, true),
                None,
            ),
            view(
                "barrier",
                vec![view_column("id", "integer", None)],
                "SELECT id FROM app.item WHERE id > 0",
                &["app.item"],
                (Some(CheckOption::Local), true, false),
                None,
            ),
            view(
                "invoker",
                vec![view_column("one", "integer", None)],
                " SELECT 1 AS one;  \n",
                &[],
                (None, false, true),
                None,
            ),
            view(
                "nothing",
                vec![],
                " SELECT;",
                &[],
                (None, false, false),
                None,
            ),
        ];
        let item = table(
            "item",
            vec![column("id", "integer"), column("label", "text")],
        );
        let schemas = [holding("app", vec![item], views, vec![], vec![], vec![])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item (id integer, label text);
        CREATE VIEW app."Item List" AS
         SELECT item.id,
            item.label AS "Label"
           FROM app.item;
        COMMENT ON VIEW app."Item List" IS 'All items';
        COMMENT ON COLUMN app."Item List"."Label" IS 'Shown label';
        CREATE VIEW app.guarded WITH (security_barrier=true, security_invoker=true) AS
         SELECT item.id
           FROM app.item
          WHERE item.id > 0 WITH CASCADED CHECK OPTION;
        CREATE VIEW app.barrier WITH (security_barrier=true) AS
        SELECT id FROM app.item WHERE id > 0 WITH LOCAL CHECK OPTION;
        CREATE VIEW app.invoker WITH (security_invoker=true) AS
         SELECT 1 AS one;
        CREATE VIEW app.nothing AS
         SELECT;
        "#);
    }

    /// A view in a cycle, here one reading a table a column of which is
    /// typed by the view's row type, is created with typed placeholder
    /// columns and given its query, options, and comments once what it
    /// reads exists, as `pg_dump` breaks such a cycle.
    #[test]
    fn a_deferred_view_is_opened_with_placeholders_and_closed_with_its_query() {
        let item = table(
            "item",
            vec![
                column("id", "integer"),
                column("price", "numeric(12,2)"),
                column("Snapshot", "app.\"Item View\""),
            ],
        );
        let item_view = view(
            "Item View",
            vec![
                view_column("id", "integer", Some("Key")),
                view_column("Price", "numeric(12,2)", None),
            ],
            " SELECT item.id,\n    item.price AS \"Price\"\n   FROM app.item\n  WHERE item.id > 0;",
            &["app.item"],
            (Some(CheckOption::Local), true, false),
            Some("Visible items"),
        );
        let schemas = [holding(
            "app",
            vec![item],
            vec![item_view],
            vec![],
            vec![],
            vec![],
        )];
        let ordered = order(diff(&[], &[], &schemas, &[]), &[], &[], &schemas, &[]).unwrap();
        assert_eq!(ordered.deferred_closings().len(), 1);
        insta::assert_snapshot!(emit(&ordered, &[], &[], &schemas, &[]), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE VIEW app."Item View" AS SELECT NULL::integer AS id, NULL::numeric(12,2) AS "Price";
        CREATE TABLE app.item (id integer, price numeric(12,2), "Snapshot" app."Item View");
        CREATE OR REPLACE VIEW app."Item View" WITH (security_barrier=true) AS
         SELECT item.id,
            item.price AS "Price"
           FROM app.item
          WHERE item.id > 0 WITH LOCAL CHECK OPTION;
        COMMENT ON VIEW app."Item View" IS 'Visible items';
        COMMENT ON COLUMN app."Item View".id IS 'Key';
        "#);
    }

    #[test]
    fn a_deferred_view_without_columns_opens_with_an_empty_select() {
        let item = table("item", vec![column("Snapshot", "app.v")]);
        let empty = view(
            "v",
            vec![],
            " SELECT\n   FROM app.item;",
            &["app.item"],
            (None, false, false),
            None,
        );
        let schemas = [holding(
            "app",
            vec![item],
            vec![empty],
            vec![],
            vec![],
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE VIEW app.v AS SELECT;
        CREATE TABLE app.item ("Snapshot" app.v);
        CREATE OR REPLACE VIEW app.v AS
         SELECT
           FROM app.item;
        "#);
    }

    /// Two deferred views closing after the same change close in the order
    /// the change set lists their closings.
    #[test]
    fn deferred_views_closing_after_one_change_close_in_the_listed_order() {
        let item = table(
            "item",
            vec![
                column("id", "integer"),
                column("first", "app.a"),
                column("second", "app.b"),
            ],
        );
        let reader = |view_name: &str| {
            view(
                view_name,
                vec![view_column("id", "integer", None)],
                " SELECT item.id\n   FROM app.item;",
                &["app.item"],
                (None, false, false),
                None,
            )
        };
        let schemas = [holding(
            "app",
            vec![item],
            vec![reader("a"), reader("b")],
            vec![],
            vec![],
            vec![],
        )];
        let ordered = order(diff(&[], &[], &schemas, &[]), &[], &[], &schemas, &[]).unwrap();
        let closings = ordered.deferred_closings();
        assert_eq!(closings.len(), 2);
        assert_eq!(closings[0].after(), closings[1].after());
        assert!(closings[0].change() < closings[1].change());
        insta::assert_snapshot!(emit(&ordered, &[], &[], &schemas, &[]), @"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE VIEW app.a AS SELECT NULL::integer AS id;
        CREATE VIEW app.b AS SELECT NULL::integer AS id;
        CREATE TABLE app.item (id integer, first app.a, second app.b);
        CREATE OR REPLACE VIEW app.a AS
         SELECT item.id
           FROM app.item;
        CREATE OR REPLACE VIEW app.b AS
         SELECT item.id
           FROM app.item;
        ");
    }

    #[test]
    fn a_materialized_view_is_created_with_or_without_data_then_commented() {
        let totals = MaterializedView::new(
            id("mv_totals"),
            name("totals"),
            vec![
                view_column("id", "integer", Some("Key")),
                view_column("Sum", "bigint", None),
            ],
            definition(" SELECT 1 AS id,\n    2::bigint AS \"Sum\";"),
            vec![],
            false,
            vec![],
            Some("Nightly".to_owned()),
        );
        let live = MaterializedView::new(
            id("mv_live"),
            name("Live"),
            vec![view_column("id", "integer", None)],
            definition("SELECT 2 AS id"),
            vec![],
            true,
            vec![],
            None,
        );
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![totals, live],
            vec![],
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE MATERIALIZED VIEW app.totals AS
         SELECT 1 AS id,
            2::bigint AS "Sum" WITH NO DATA;
        COMMENT ON MATERIALIZED VIEW app.totals IS 'Nightly';
        COMMENT ON COLUMN app.totals.id IS 'Key';
        CREATE MATERIALIZED VIEW app."Live" AS
        SELECT 2 AS id;
        "#);
    }

    #[test]
    fn a_function_states_its_arguments_return_type_and_non_default_attributes() {
        let plain = function(
            "fn_total",
            "order_total",
            vec![
                argument(Some("p_order_id"), "bigint", ArgumentMode::In, None),
                argument(Some("p_order_date"), "date", ArgumentMode::In, None),
            ],
            "numeric",
            "sql",
            "SELECT 1::numeric",
        );
        let everything = Function::new(
            id("fn_everything"),
            name("Everything"),
            vec![
                argument(Some("a"), "integer", ArgumentMode::In, None),
                argument(None, "integer", ArgumentMode::Out, None),
                argument(Some("C"), "text", ArgumentMode::InOut, None),
                argument(
                    Some("d"),
                    "integer[]",
                    ArgumentMode::Variadic,
                    Some("ARRAY[]::integer[]"),
                ),
            ],
            data_type("record"),
            false,
            language("plpgsql"),
            Volatility::Immutable,
            RoutineSecurity::Definer,
            vec![],
            true,
            ParallelSafety::Restricted,
            true,
            5.0,
            0.0,
            body("BEGIN\n  \"C\" := a::text;\nEND"),
            Some("Does it all".to_owned()),
        );
        let stable = Function::new(
            id("fn_stable"),
            name("stable_one"),
            vec![argument(None, "text", ArgumentMode::In, Some("'x'::text"))],
            data_type("text"),
            false,
            language("sql"),
            Volatility::Stable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Safe,
            false,
            0.25,
            0.0,
            body("SELECT $1"),
            None,
        );
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![plain, everything, stable],
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE FUNCTION app.order_total(p_order_id bigint, p_order_date date) RETURNS numeric LANGUAGE sql AS $function$SELECT 1::numeric$function$;
        CREATE FUNCTION app."Everything"(a integer, OUT integer, INOUT "C" text, VARIADIC d integer[] DEFAULT ARRAY[]::integer[]) RETURNS record LANGUAGE plpgsql IMMUTABLE PARALLEL RESTRICTED STRICT SECURITY DEFINER LEAKPROOF COST 5 AS $function$BEGIN
          "C" := a::text;
        END$function$;
        COMMENT ON FUNCTION app."Everything"(integer, text, integer[]) IS 'Does it all';
        CREATE FUNCTION app.stable_one(text DEFAULT 'x'::text) RETURNS text LANGUAGE sql STABLE PARALLEL SAFE COST 0.25 AS $function$SELECT $1$function$;
        "#);
    }

    /// `COST` only where it differs from the language's default, 1 for `c`
    /// and `internal` and 100 otherwise; `ROWS` only for a set-returning
    /// function and where it is positive and not 1000, as
    /// `pg_get_functiondef` writes them. A non-set function keeping a
    /// positive `ROWS`, which the editor allows, is written without it,
    /// since PostgreSQL refuses `ROWS` there.
    #[test]
    fn a_function_states_cost_and_rows_only_where_they_differ_from_the_defaults() {
        let with = |function_id: &str, lang: &str, set: bool, returns: &str, cost, rows| {
            Function::new(
                id(function_id),
                name(function_id),
                vec![],
                data_type(returns),
                set,
                language(lang),
                Volatility::Volatile,
                RoutineSecurity::Invoker,
                vec![],
                false,
                ParallelSafety::Unsafe,
                false,
                cost,
                rows,
                body("int4abs"),
                None,
            )
        };
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![
                with("internal_default", "internal", false, "integer", 1.0, 0.0),
                with("internal_costly", "internal", false, "integer", 100.0, 0.0),
                with("c_default", "c", false, "integer", 1.0, 0.0),
                with("sql_cheap", "sql", false, "integer", 1.0, 0.0),
                with("set_default", "sql", true, "integer", 100.0, 1000.0),
                with("set_few", "sql", true, "integer", 100.0, 7.0),
                with("single_rows", "sql", false, "integer", 100.0, 7.0),
            ],
            vec![],
        )];
        let script = script(&schemas);
        let functions: Vec<&str> = script
            .lines()
            .filter(|line| line.starts_with("CREATE FUNCTION"))
            .collect();
        insta::assert_snapshot!(functions.join("\n"), @r"
        CREATE FUNCTION app.internal_default() RETURNS integer LANGUAGE internal AS $function$int4abs$function$;
        CREATE FUNCTION app.internal_costly() RETURNS integer LANGUAGE internal COST 100 AS $function$int4abs$function$;
        CREATE FUNCTION app.c_default() RETURNS integer LANGUAGE c AS $function$int4abs$function$;
        CREATE FUNCTION app.sql_cheap() RETURNS integer LANGUAGE sql COST 1 AS $function$int4abs$function$;
        CREATE FUNCTION app.set_default() RETURNS SETOF integer LANGUAGE sql AS $function$int4abs$function$;
        CREATE FUNCTION app.set_few() RETURNS SETOF integer LANGUAGE sql ROWS 7 AS $function$int4abs$function$;
        CREATE FUNCTION app.single_rows() RETURNS integer LANGUAGE sql AS $function$int4abs$function$;
        ");
    }

    #[test]
    fn a_table_function_returns_its_table_columns() {
        let rows_of = Function::new(
            id("fn_rows"),
            name("rows_of"),
            vec![
                argument(Some("n"), "integer", ArgumentMode::In, None),
                argument(Some("x"), "integer", ArgumentMode::Table, None),
                argument(Some("Y"), "text", ArgumentMode::Table, None),
            ],
            data_type("record"),
            true,
            language("sql"),
            Volatility::Volatile,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            1000.0,
            body("SELECT n, 'y'::text"),
            None,
        );
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![rows_of],
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE FUNCTION app.rows_of(n integer) RETURNS TABLE(x integer, "Y" text) LANGUAGE sql AS $function$SELECT n, 'y'::text$function$;
        "#);
    }

    /// Each entry is `name=value` as `pg_proc.proconfig` stores it. A
    /// variable whose value is a list of quoted names, as `search_path`'s
    /// is, states each name as a literal, which the server quotes back as
    /// an identifier where needed, as `pg_dump` and `pg_get_functiondef`
    /// write them; any other value is one literal. An entry with no `=`,
    /// which `proconfig` never holds, is a name with an empty value.
    #[test]
    fn a_routine_sets_its_configuration_parameters_as_pg_get_functiondef_writes_them() {
        let configured = |function_id: &str, settings: &[&str]| {
            Function::new(
                id(function_id),
                name(function_id),
                vec![],
                data_type("void"),
                false,
                language("sql"),
                Volatility::Volatile,
                RoutineSecurity::Definer,
                settings.iter().map(|s| (*s).to_owned()).collect(),
                false,
                ParallelSafety::Unsafe,
                false,
                100.0,
                0.0,
                body("SELECT"),
                None,
            )
        };
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![
                configured("pinned", &["search_path=pg_catalog, pg_temp"]),
                configured(
                    "quoted",
                    &[r#"search_path="$user", "My ""Schema""", public"#],
                ),
                configured("empty", &[r#"search_path="""#]),
                configured(
                    "tuned",
                    &["work_mem=64MB", "Search_Path=app", "app.note=it's"],
                ),
                configured(
                    "spaces",
                    &[
                        "temp_tablespaces=fast, \"Slow One\"",
                        "Local_Preload_Libraries= x ,\"Y\" , z",
                    ],
                ),
                configured("unvalued", &["lock_timeout"]),
            ],
            vec![],
        )];
        let script = script(&schemas);
        let functions: Vec<&str> = script
            .lines()
            .filter(|line| line.starts_with("CREATE FUNCTION"))
            .collect();
        insta::assert_snapshot!(functions.join("\n"), @r#"
        CREATE FUNCTION app.pinned() RETURNS void LANGUAGE sql SECURITY DEFINER SET search_path TO 'pg_catalog', 'pg_temp' AS $function$SELECT$function$;
        CREATE FUNCTION app.quoted() RETURNS void LANGUAGE sql SECURITY DEFINER SET search_path TO '$user', 'My "Schema"', 'public' AS $function$SELECT$function$;
        CREATE FUNCTION app.empty() RETURNS void LANGUAGE sql SECURITY DEFINER SET search_path TO '' AS $function$SELECT$function$;
        CREATE FUNCTION app.tuned() RETURNS void LANGUAGE sql SECURITY DEFINER SET work_mem TO '64MB' SET "Search_Path" TO 'app' SET "app.note" TO 'it''s' AS $function$SELECT$function$;
        CREATE FUNCTION app.spaces() RETURNS void LANGUAGE sql SECURITY DEFINER SET temp_tablespaces TO 'fast', 'Slow One' SET "Local_Preload_Libraries" TO 'x', 'Y', 'z' AS $function$SELECT$function$;
        CREATE FUNCTION app.unvalued() RETURNS void LANGUAGE sql SECURITY DEFINER SET lock_timeout TO '' AS $function$SELECT$function$;
        "#);
    }

    /// A SQL-standard body, which introspection reads from
    /// `pg_get_function_sqlbody` as `BEGIN ATOMIC … END` or `RETURN …`, is
    /// written bare; any other body is dollar-quoted with a tag the body
    /// does not hold, as `pg_get_functiondef` quotes one.
    #[test]
    fn a_sql_standard_body_is_written_bare_and_any_other_dollar_quoted() {
        let sql = |function_id: &str, lang: &str, source: &str| {
            function(
                function_id,
                function_id,
                vec![argument(Some("x"), "integer", ArgumentMode::In, None)],
                "integer",
                lang,
                source,
            )
        };
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![
                sql("returned", "sql", "RETURN (x + 1)"),
                sql("atomic", "sql", "BEGIN ATOMIC\n SELECT (x + 1);\nEND"),
                sql("perl", "plperl", "RETURN 1"),
                sql(
                    "quoted",
                    "sql",
                    "SELECT $function$a$function$::text::integer",
                ),
                sql(
                    "quoted_twice",
                    "sql",
                    "SELECT length($function$a$function$ || $functionx$b$functionx$)",
                ),
            ],
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE FUNCTION app.returned(x integer) RETURNS integer LANGUAGE sql RETURN (x + 1);
        CREATE FUNCTION app.atomic(x integer) RETURNS integer LANGUAGE sql BEGIN ATOMIC
         SELECT (x + 1);
        END;
        CREATE FUNCTION app.perl(x integer) RETURNS integer LANGUAGE plperl AS $function$RETURN 1$function$;
        CREATE FUNCTION app.quoted(x integer) RETURNS integer LANGUAGE sql AS $functionx$SELECT $function$a$function$::text::integer$functionx$;
        CREATE FUNCTION app.quoted_twice(x integer) RETURNS integer LANGUAGE sql AS $functionxx$SELECT length($function$a$function$ || $functionx$b$functionx$)$functionxx$;
        ");
    }

    /// Overloads share a name; each change is matched to its routine by
    /// the identity's id, so each overload is created once.
    #[test]
    fn each_overload_of_a_function_is_created_once() {
        let calc = |function_id: &str, type_name: &str| {
            function(
                function_id,
                "calc",
                vec![argument(Some("v"), type_name, ArgumentMode::In, None)],
                type_name,
                "sql",
                "SELECT v",
            )
        };
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![calc("fn_calc_int", "integer"), calc("fn_calc_text", "text")],
            vec![],
        )];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE FUNCTION app.calc(v integer) RETURNS integer LANGUAGE sql AS $function$SELECT v$function$;
        CREATE FUNCTION app.calc(v text) RETURNS text LANGUAGE sql AS $function$SELECT v$function$;
        ");
    }

    #[test]
    fn a_procedure_states_its_arguments_security_and_settings() {
        let archive = Procedure::new(
            id("prc_archive"),
            name("archive"),
            vec![
                argument(Some("p_before"), "date", ArgumentMode::In, None),
                argument(Some("n"), "integer", ArgumentMode::InOut, None),
                argument(Some("done"), "boolean", ArgumentMode::Out, None),
            ],
            language("plpgsql"),
            RoutineSecurity::Definer,
            vec!["search_path=app, pg_temp".to_owned()],
            body("BEGIN\n  done := true;\nEND"),
            Some("Archives old rows".to_owned()),
        );
        let atomic = Procedure::new(
            id("prc_touch"),
            name("Touch"),
            vec![],
            language("sql"),
            RoutineSecurity::Invoker,
            vec![],
            body("BEGIN ATOMIC\n SELECT 1;\nEND"),
            None,
        );
        let quoted = Procedure::new(
            id("prc_quoted"),
            name("quoted"),
            vec![],
            language("sql"),
            RoutineSecurity::Invoker,
            vec![],
            body("SELECT $procedure$x$procedure$"),
            None,
        );
        let schemas = [holding(
            "app",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![archive, atomic, quoted],
        )];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE PROCEDURE app.archive(p_before date, INOUT n integer, OUT done boolean) LANGUAGE plpgsql SECURITY DEFINER SET search_path TO 'app', 'pg_temp' AS $procedure$BEGIN
          done := true;
        END$procedure$;
        COMMENT ON PROCEDURE app.archive(date, integer) IS 'Archives old rows';
        CREATE PROCEDURE app."Touch"() LANGUAGE sql BEGIN ATOMIC
         SELECT 1;
        END;
        CREATE PROCEDURE app.quoted() LANGUAGE sql AS $procedurex$SELECT $procedure$x$procedure$$procedurex$;
        "#);
    }

    #[test]
    fn a_trigger_is_created_as_pg_get_triggerdef_writes_it() {
        let touch = function(
            "fn_touch",
            "touch",
            vec![],
            "trigger",
            "plpgsql",
            "BEGIN RETURN NEW; END",
        );
        let fresh = Trigger::new(
            id("trg_fresh"),
            name("Fresh"),
            TriggerTiming::Before,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            reference("app.touch"),
            strings(&["it's", r"C:\x", ""]),
            Some(strings(&["note", "Id"])),
            Some("old.note IS DISTINCT FROM new.note".to_owned()),
            None,
            None,
            false,
            None,
            Some("Keeps notes fresh".to_owned()),
        );
        let moved = Trigger::new(
            id("trg_moved"),
            name("moved"),
            TriggerTiming::After,
            vec![TriggerEvent::Update],
            TriggerLevel::Statement,
            reference("app.touch"),
            vec![],
            None,
            None,
            Some(name("before_rows")),
            Some(name("After Rows")),
            true,
            None,
            None,
        );
        let inserted = Trigger::new(
            id("trg_inserted"),
            name("inserted"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Statement,
            reference("app.touch"),
            vec![],
            None,
            None,
            None,
            Some(name("new_rows")),
            true,
            None,
            None,
        );
        let constrained = |trigger_name: &str, deferrability, from: Option<&str>| {
            Trigger::new(
                id(&format!("trg_{trigger_name}")),
                name(trigger_name),
                TriggerTiming::After,
                vec![TriggerEvent::Insert, TriggerEvent::Update],
                TriggerLevel::Row,
                reference("app.touch"),
                vec![],
                None,
                None,
                None,
                None,
                true,
                Some(ConstraintTriggerDetails::new(
                    deferrability,
                    from.map(reference),
                )),
                None,
            )
        };
        let item = triggered_table(
            "item",
            vec![column("Id", "integer"), column("note", "text")],
            vec![
                trigger(
                    "audit",
                    TriggerTiming::After,
                    vec![
                        TriggerEvent::Insert,
                        TriggerEvent::Update,
                        TriggerEvent::Delete,
                    ],
                    TriggerLevel::Row,
                    "audit.log_change",
                ),
                trigger(
                    "wiped",
                    TriggerTiming::Before,
                    vec![TriggerEvent::Truncate],
                    TriggerLevel::Statement,
                    "Ext.Wipe Log",
                ),
                fresh,
                moved,
                inserted,
                constrained(
                    "checked",
                    Deferrability::Deferrable {
                        initially_deferred: true,
                    },
                    Some("app.other"),
                ),
                constrained("immediate", Deferrability::NotDeferrable, None),
                constrained(
                    "deferrable",
                    Deferrability::Deferrable {
                        initially_deferred: false,
                    },
                    Some("ext.elsewhere"),
                ),
            ],
        );
        let schemas = [holding(
            "app",
            vec![item, table("other", vec![])],
            vec![],
            vec![],
            vec![touch],
            vec![],
        )];
        let script = script(&schemas);
        let triggers: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("TRIGGER"))
            .collect();
        insta::assert_snapshot!(triggers.join("\n"), @r#"
        CREATE TRIGGER audit AFTER INSERT OR UPDATE OR DELETE ON app.item FOR EACH ROW EXECUTE FUNCTION audit.log_change();
        CREATE TRIGGER wiped BEFORE TRUNCATE ON app.item FOR EACH STATEMENT EXECUTE FUNCTION "Ext"."Wipe Log"();
        CREATE TRIGGER "Fresh" BEFORE UPDATE OF note, "Id" ON app.item FOR EACH ROW WHEN (old.note IS DISTINCT FROM new.note) EXECUTE FUNCTION app.touch('it''s', E'C:\\x', '');
        ALTER TABLE app.item DISABLE TRIGGER "Fresh";
        COMMENT ON TRIGGER "Fresh" ON app.item IS 'Keeps notes fresh';
        CREATE TRIGGER moved AFTER UPDATE ON app.item REFERENCING OLD TABLE AS before_rows NEW TABLE AS "After Rows" FOR EACH STATEMENT EXECUTE FUNCTION app.touch();
        CREATE TRIGGER inserted AFTER INSERT ON app.item REFERENCING NEW TABLE AS new_rows FOR EACH STATEMENT EXECUTE FUNCTION app.touch();
        CREATE CONSTRAINT TRIGGER checked AFTER INSERT OR UPDATE ON app.item FROM app.other DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION app.touch();
        CREATE CONSTRAINT TRIGGER immediate AFTER INSERT OR UPDATE ON app.item NOT DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION app.touch();
        CREATE CONSTRAINT TRIGGER "deferrable" AFTER INSERT OR UPDATE ON app.item FROM ext.elsewhere DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION app.touch();
        "#);
    }

    #[test]
    fn a_referenced_function_or_relation_is_spelled_by_the_names_the_model_splits_it_into() {
        let dotted = function(
            "fn_dotted",
            "c.d",
            vec![],
            "trigger",
            "plpgsql",
            "BEGIN RETURN NULL; END",
        );
        let item = triggered_table(
            "item",
            vec![],
            vec![trigger(
                "to_dotted",
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                TriggerLevel::Statement,
                "a.b.c.d",
            )]
            .into_iter()
            .chain(
                ["a.b.e.f", "a.b.t.u", "a.b.m.v", "a.b.s.q", "a.b.x.y"]
                    .into_iter()
                    .enumerate()
                    .map(|(position, from)| {
                        Trigger::new(
                            id(&format!("trg_from_{position}")),
                            name(&format!("from_{position}")),
                            TriggerTiming::After,
                            vec![TriggerEvent::Insert],
                            TriggerLevel::Row,
                            reference("a.b.c.d"),
                            vec![],
                            None,
                            None,
                            None,
                            None,
                            true,
                            Some(ConstraintTriggerDetails::new(
                                Deferrability::NotDeferrable,
                                Some(reference(from)),
                            )),
                            None,
                        )
                    }),
            )
            .collect(),
        );
        let dotted_sequence = Sequence::new(
            id("seq_dotted"),
            name("s.q"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            None,
            None,
        );
        let dotted_view = MaterializedView::new(
            id("mv_dotted"),
            name("m.v"),
            vec![],
            definition("SELECT"),
            vec![],
            true,
            vec![],
            None,
        );
        let schemas = [
            SchemaModel::new(
                id("sch_ab"),
                name("a.b"),
                None,
                vec![dotted_sequence],
                vec![],
                vec![],
                vec![],
                vec![table("t.u", vec![])],
                vec![view(
                    "e.f",
                    vec![],
                    " SELECT;",
                    &[],
                    (None, false, false),
                    None,
                )],
                vec![dotted_view],
                vec![dotted],
                vec![],
            ),
            holding("app", vec![item], vec![], vec![], vec![], vec![]),
        ];
        let script = script(&schemas);
        let triggers: Vec<&str> = script
            .lines()
            .filter(|line| {
                line.contains("CREATE CONSTRAINT TRIGGER") || line.contains("CREATE TRIGGER")
            })
            .collect();
        insta::assert_snapshot!(triggers.join("\n"), @r#"
        CREATE TRIGGER to_dotted AFTER INSERT ON app.item FOR EACH STATEMENT EXECUTE FUNCTION "a.b"."c.d"();
        CREATE CONSTRAINT TRIGGER from_0 AFTER INSERT ON app.item FROM "a.b"."e.f" NOT DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION "a.b"."c.d"();
        CREATE CONSTRAINT TRIGGER from_1 AFTER INSERT ON app.item FROM "a.b"."t.u" NOT DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION "a.b"."c.d"();
        CREATE CONSTRAINT TRIGGER from_2 AFTER INSERT ON app.item FROM "a.b"."m.v" NOT DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION "a.b"."c.d"();
        CREATE CONSTRAINT TRIGGER from_3 AFTER INSERT ON app.item FROM "a.b"."s.q" NOT DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION "a.b"."c.d"();
        CREATE CONSTRAINT TRIGGER from_4 AFTER INSERT ON app.item FROM a."b.x.y" NOT DEFERRABLE INITIALLY IMMEDIATE FOR EACH ROW EXECUTE FUNCTION "a.b"."c.d"();
        "#);
    }

    #[test]
    fn routines_views_and_triggers_added_to_an_existing_model_are_created_alone() {
        let base = [holding(
            "app",
            vec![triggered_table(
                "item",
                vec![column("id", "integer")],
                vec![],
            )],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let target = [holding(
            "app",
            vec![triggered_table(
                "item",
                vec![column("id", "integer")],
                vec![trigger(
                    "audit",
                    TriggerTiming::After,
                    vec![TriggerEvent::Delete],
                    TriggerLevel::Row,
                    "audit.log_change",
                )],
            )],
            vec![view(
                "v",
                vec![view_column("id", "integer", None)],
                " SELECT item.id\n   FROM app.item;",
                &["app.item"],
                (None, false, false),
                None,
            )],
            vec![],
            vec![function("fn_f", "f", vec![], "integer", "sql", "SELECT 1")],
            vec![],
        )];
        insta::assert_snapshot!(script_between(&base, &target), @r"
        CREATE TRIGGER audit AFTER DELETE ON app.item FOR EACH ROW EXECUTE FUNCTION audit.log_change();
        CREATE VIEW app.v AS
         SELECT item.id
           FROM app.item;
        CREATE FUNCTION app.f() RETURNS integer LANGUAGE sql AS $function$SELECT 1$function$;
        ");
    }

    #[test]
    fn a_change_the_target_does_not_hold_emits_nothing() {
        let item = keyed_table(
            "item",
            vec![],
            vec![constraint("item_pkey", check("true", false, false))],
            vec![index("item_idx", false, "btree", vec![on("x")])],
        );
        let target = [SchemaModel::new(
            id("sch_app"),
            name("app"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![item],
            vec![view("v", vec![], "SELECT", &[], (None, false, false), None)],
            vec![],
            vec![function("fn_f", "f", vec![], "integer", "sql", "SELECT 1")],
            vec![Procedure::new(
                id("prc_p"),
                name("p"),
                vec![],
                language("sql"),
                RoutineSecurity::Invoker,
                vec![],
                body("SELECT 1"),
                None,
            )],
        )];
        let missing = |identity| Change::new(identity, ChangeOp::Create);
        let member = |member_id: &str, member_name: &str, kind| {
            missing(
                EntityIdentity::new(id(member_id), name("app"), name(member_name), kind).unwrap(),
            )
        };
        let table_member = |member_id: &str, table_name: &str, member_name: &str, kind| {
            missing(
                EntityIdentity::with_parent_table(
                    id(member_id),
                    name("app"),
                    name(table_name),
                    name(member_name),
                    kind,
                )
                .unwrap(),
            )
        };
        let routines_and_relations = ChangeSet::new(vec![
            member("vw_absent", "absent", EntityKind::View),
            member("vw_v", "v", EntityKind::MaterializedView),
            member("mv_absent", "absent", EntityKind::MaterializedView),
            member("fn_other", "f", EntityKind::Function),
            member("fn_absent", "absent", EntityKind::Function),
            member("fn_f", "f", EntityKind::Procedure),
            member("prc_other", "p", EntityKind::Procedure),
            member("prc_absent", "absent", EntityKind::Procedure),
            table_member("trg_absent", "item", "absent", EntityKind::Trigger),
            table_member("trg_lost", "absent", "absent", EntityKind::Trigger),
        ]);
        assert_eq!(emit(&routines_and_relations, &[], &[], &target, &[]), "");
        let types_and_policies = ChangeSet::new(vec![
            member("seq_absent", "absent", EntityKind::Sequence),
            member("seq_v", "v", EntityKind::Sequence),
            member("enm_absent", "absent", EntityKind::Enum),
            member("dom_absent", "absent", EntityKind::Domain),
            member("cmp_absent", "absent", EntityKind::Composite),
            member("ext_absent", "absent", EntityKind::Extension),
            table_member("pol_absent", "item", "absent", EntityKind::RlsPolicy),
            table_member("pol_lost", "absent", "absent", EntityKind::RlsPolicy),
        ]);
        assert_eq!(emit(&types_and_policies, &[], &[], &target, &[]), "");
        let changes = ChangeSet::new(vec![
            missing(EntityIdentity::for_schema(id("sch_other"), name("other"))),
            missing(
                EntityIdentity::new(id("tbl_x"), name("app"), name("absent"), EntityKind::Table)
                    .unwrap(),
            ),
            missing(
                EntityIdentity::new(id("tbl_y"), name("other"), name("item"), EntityKind::Table)
                    .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("col_z"),
                    name("app"),
                    name("item"),
                    name("absent"),
                    EntityKind::Column,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("col_w"),
                    name("app"),
                    name("absent"),
                    name("id"),
                    EntityKind::Column,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("con_a"),
                    name("app"),
                    name("item"),
                    name("absent"),
                    EntityKind::Constraint,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("con_b"),
                    name("app"),
                    name("absent"),
                    name("item_pkey"),
                    EntityKind::Constraint,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("idx_a"),
                    name("app"),
                    name("item"),
                    name("absent"),
                    EntityKind::Index,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("idx_b"),
                    name("app"),
                    name("absent"),
                    name("item_idx"),
                    EntityKind::Index,
                )
                .unwrap(),
            ),
        ]);
        assert_eq!(emit(&changes, &[], &[], &target, &[]), "");
    }

    /// Deterministic worlds of schemas, tables, and columns whose every
    /// spelling the generator draws from hand-written tables: each script
    /// must equal the statements the generator assembles from them.
    mod driven_range {
        use super::*;
        use proptest::prelude::RngCore;
        use proptest::test_runner::{RngAlgorithm, TestRng};

        const CASES: usize = 2000;

        /// (stored name, spelling in DDL).
        const NAMES: [(&str, &str); 10] = [
            ("hr", "hr"),
            ("sales_2", "sales_2"),
            ("_x", "_x"),
            ("Sales", "\"Sales\""),
            ("user", "\"user\""),
            ("between", "\"between\""),
            ("a\"b", "\"a\"\"b\""),
            ("two words", "\"two words\""),
            ("cost$", "\"cost$\""),
            ("9lives", "\"9lives\""),
        ];
        /// (stored comment, literal in DDL).
        const COMMENTS: [Option<(&str, &str)>; 5] = [
            None,
            Some(("plain", "'plain'")),
            Some(("it's", "'it''s'")),
            Some((r"C:\dir", r"E'C:\\dir'")),
            Some((r"it's \n", r"E'it''s \\n'")),
        ];
        const TYPES: [&str; 6] = [
            "integer",
            "text",
            "character varying(20)",
            "numeric(12,2)",
            "text[]",
            "timestamp with time zone",
        ];
        /// (stored collation, clause in DDL).
        const COLLATIONS: [Option<(&str, &str)>; 4] = [
            None,
            Some(("C", " COLLATE \"C\"")),
            Some(("ucs_basic", " COLLATE ucs_basic")),
            Some(("en_US.utf8", " COLLATE \"en_US.utf8\"")),
        ];
        const EXPRESSIONS: [&str; 3] = ["0", "true AND false", "'a'::text"];
        /// Identity column types, each with its sequence's default bounds.
        const IDENTITY_TYPES: [(&str, i64); 3] = [
            ("smallint", 32_767),
            ("integer", 2_147_483_647),
            ("bigint", i64::MAX),
        ];
        /// (stored name, spelling in DDL) of constraints and indexes,
        /// drawn distinct within a schema, where indexes and keys share
        /// `pg_class` with each other but never with [`NAMES`].
        const MEMBER_NAMES: [(&str, &str); 16] = [
            ("k_a", "k_a"),
            ("K b", "\"K b\""),
            ("primary", "\"primary\""),
            ("idx$", "\"idx$\""),
            ("_i1", "_i1"),
            ("2nd", "\"2nd\""),
            ("q\"t", "\"q\"\"t\""),
            ("ck", "ck"),
            ("fk_x", "fk_x"),
            ("Ux", "\"Ux\""),
            ("check", "\"check\""),
            ("ix_y", "ix_y"),
            ("uq", "uq"),
            ("ex", "ex"),
            ("only", "\"only\""),
            ("m.n", "\"m.n\""),
        ];
        const DEFERRABILITIES: [(Deferrability, &str); 3] = [
            (Deferrability::NotDeferrable, ""),
            (
                Deferrability::Deferrable {
                    initially_deferred: false,
                },
                " DEFERRABLE",
            ),
            (
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
                " DEFERRABLE INITIALLY DEFERRED",
            ),
        ];
        const MATCH_TYPES: [(MatchType, &str); 3] = [
            (MatchType::Simple, ""),
            (MatchType::Full, " MATCH FULL"),
            (MatchType::Partial, " MATCH PARTIAL"),
        ];
        /// (action, its spelling after `ON UPDATE` or `ON DELETE`; empty
        /// for the default).
        const ACTIONS: [(ReferentialAction, &str); 5] = [
            (ReferentialAction::NoAction, ""),
            (ReferentialAction::Restrict, "RESTRICT"),
            (ReferentialAction::Cascade, "CASCADE"),
            (ReferentialAction::SetNull, "SET NULL"),
            (ReferentialAction::SetDefault, "SET DEFAULT"),
        ];
        /// (stored qualified name, spelling in DDL) of tables the model
        /// does not hold.
        const EXTERNAL_TABLES: [(&str, &str); 3] = [
            ("ext.t", "ext.t"),
            ("Ext.Some Table", "\"Ext\".\"Some Table\""),
            ("x.y.z", "x.\"y.z\""),
        ];
        const CHECKS: [&str; 3] = ["qty > 0", "(a <> b)", "x IS NOT NULL AND y"];
        const PREDICATES: [&str; 2] = ["note IS NOT NULL", "(a > 0)"];
        const METHODS: [&str; 4] = ["btree", "hash", "gist", "gin"];
        const OPERATORS: [&str; 3] = ["=", "&&", "<>"];
        /// (stored expression, spelling as a key element).
        const EXPRESSION_TARGETS: [(&str, &str); 2] =
            [("lower(code)", "(lower(code))"), ("(a + b)", "((a + b))")];
        /// (operator class and its parameters, spelling after the target
        /// and collation).
        type ClassSpelling = (
            Option<(&'static str, &'static [(&'static str, &'static str)])>,
            &'static str,
        );
        const CLASSES: [ClassSpelling; 6] = [
            (None, ""),
            (Some(("text_pattern_ops", &[])), " text_pattern_ops"),
            (
                Some(("gist_trgm_ops", &[("siglen", "32")])),
                " gist_trgm_ops (siglen='32')",
            ),
            (
                Some(("My Ops", &[("kind", "fast"), ("Mode", "a b")])),
                " \"My Ops\" (\"Mode\"='a b', kind=fast)",
            ),
            (Some(("ops", &[("x", "it's")])), " ops (x='it''s')"),
            (Some(("ops", &[("p", r"C:\d")])), r" ops (p=E'C:\\d')"),
        ];
        /// (direction, nulls order, their spelling).
        const ORDERS: [(Option<SortOrder>, Option<NullsOrder>, &str); 9] = [
            (None, None, ""),
            (None, Some(NullsOrder::First), " NULLS FIRST"),
            (None, Some(NullsOrder::Last), ""),
            (Some(SortOrder::Asc), None, ""),
            (
                Some(SortOrder::Asc),
                Some(NullsOrder::First),
                " NULLS FIRST",
            ),
            (Some(SortOrder::Asc), Some(NullsOrder::Last), ""),
            (Some(SortOrder::Desc), None, " DESC"),
            (Some(SortOrder::Desc), Some(NullsOrder::First), " DESC"),
            (
                Some(SortOrder::Desc),
                Some(NullsOrder::Last),
                " DESC NULLS LAST",
            ),
        ];
        /// (stored view or materialized view definition, its spelling
        /// after `AS` and a newline).
        const QUERIES: [(&str, &str); 5] = [
            (" SELECT 1 AS a;", " SELECT 1 AS a"),
            ("SELECT 2", "SELECT 2"),
            (" SELECT t.x\n   FROM t;  \n", " SELECT t.x\n   FROM t"),
            (" SELECT;", " SELECT"),
            ("SELECT ';' AS s;;", "SELECT ';' AS s;"),
        ];
        /// (security barrier, security invoker, their `WITH` clause).
        const VIEW_OPTIONS: [(bool, bool, &str); 4] = [
            (false, false, ""),
            (true, false, " WITH (security_barrier=true)"),
            (false, true, " WITH (security_invoker=true)"),
            (
                true,
                true,
                " WITH (security_barrier=true, security_invoker=true)",
            ),
        ];
        const CHECK_OPTIONS: [(Option<CheckOption>, &str); 3] = [
            (None, ""),
            (Some(CheckOption::Local), " WITH LOCAL CHECK OPTION"),
            (Some(CheckOption::Cascaded), " WITH CASCADED CHECK OPTION"),
        ];
        /// (stored routine name, spelling), drawn with repeats so that
        /// overloads share a name.
        const ROUTINE_NAMES: [(&str, &str); 4] = [
            ("f", "f"),
            ("Calc", "\"Calc\""),
            ("select", "\"select\""),
            ("x.y", "\"x.y\""),
        ];
        const PROCEDURE_NAMES: [(&str, &str); 3] =
            [("p", "p"), ("Run It", "\"Run It\""), ("do", "\"do\"")];
        /// (mode, its spelling before the argument); `table` is drawn
        /// apart, as a column of `RETURNS TABLE`.
        const MODES: [(ArgumentMode, &str); 4] = [
            (ArgumentMode::In, ""),
            (ArgumentMode::Out, "OUT "),
            (ArgumentMode::InOut, "INOUT "),
            (ArgumentMode::Variadic, "VARIADIC "),
        ];
        const ARGUMENT_NAMES: [Option<(&str, &str)>; 4] = [
            None,
            Some(("a", "a")),
            Some(("Big", "\"Big\"")),
            Some(("order", "\"order\"")),
        ];
        const ARGUMENT_DEFAULTS: [Option<&str>; 3] = [None, Some("0"), Some("'a'::text")];
        /// (stored language, spelling, its default cost, whether a
        /// SQL-standard body is its own).
        const LANGUAGES: [(&str, &str, f64, bool); 5] = [
            ("sql", "sql", 100.0, true),
            ("plpgsql", "plpgsql", 100.0, false),
            ("internal", "internal", 1.0, false),
            ("c", "c", 1.0, false),
            ("My Lang", "\"My Lang\"", 100.0, false),
        ];
        const VOLATILITIES: [(Volatility, &str); 3] = [
            (Volatility::Volatile, ""),
            (Volatility::Stable, " STABLE"),
            (Volatility::Immutable, " IMMUTABLE"),
        ];
        const PARALLEL_SAFETIES: [(ParallelSafety, &str); 3] = [
            (ParallelSafety::Unsafe, ""),
            (ParallelSafety::Safe, " PARALLEL SAFE"),
            (ParallelSafety::Restricted, " PARALLEL RESTRICTED"),
        ];
        /// (cost, its spelling).
        const COSTS: [(f64, &str); 4] = [(1.0, "1"), (100.0, "100"), (5.0, "5"), (0.25, "0.25")];
        /// (estimated rows, the clause they take).
        const ROWS: [(f64, &str); 4] = [
            (0.0, ""),
            (1000.0, ""),
            (7.0, " ROWS 7"),
            (12.5, " ROWS 12.5"),
        ];
        /// (stored `proconfig` entry, its `SET` clause).
        const SETTINGS: [(&str, &str); 6] = [
            (
                "search_path=pg_catalog, pg_temp",
                " SET search_path TO 'pg_catalog', 'pg_temp'",
            ),
            (
                r#"search_path="$user", "My ""S""", public"#,
                r#" SET search_path TO '$user', 'My "S"', 'public'"#,
            ),
            (r#"search_path="""#, " SET search_path TO ''"),
            ("work_mem=64MB", " SET work_mem TO '64MB'"),
            ("app.x=it's", " SET \"app.x\" TO 'it''s'"),
            (
                r#"Temp_Tablespaces=a, "B c""#,
                " SET \"Temp_Tablespaces\" TO 'a', 'B c'",
            ),
        ];
        /// (stored body, whether it is SQL-standard, the dollar-quote
        /// tag of a function and of a procedure).
        const BODIES: [(&str, bool, &str, &str); 7] = [
            ("SELECT 1", false, "$function$", "$procedure$"),
            ("RETURN (x + 1)", true, "$function$", "$procedure$"),
            (
                "BEGIN ATOMIC\n SELECT 1;\nEND",
                true,
                "$function$",
                "$procedure$",
            ),
            ("BEGIN\n  NULL;\nEND", false, "$function$", "$procedure$"),
            (
                "SELECT $function$a$function$",
                false,
                "$functionx$",
                "$procedure$",
            ),
            (
                "SELECT $procedure$a$procedure$ || $procedurex",
                false,
                "$function$",
                "$procedurexx$",
            ),
            ("RETURNING", false, "$function$", "$procedure$"),
        ];
        /// (stored trigger name, spelling), drawn distinct within a
        /// table.
        const TRIGGER_NAMES: [(&str, &str); 4] = [
            ("trg", "trg"),
            ("Audit", "\"Audit\""),
            ("when", "\"when\""),
            ("t$", "\"t$\""),
        ];
        const TIMINGS: [(TriggerTiming, &str); 3] = [
            (TriggerTiming::Before, "BEFORE"),
            (TriggerTiming::After, "AFTER"),
            (TriggerTiming::InsteadOf, "INSTEAD OF"),
        ];
        const EVENTS: [(TriggerEvent, &str); 4] = [
            (TriggerEvent::Insert, "INSERT"),
            (TriggerEvent::Update, "UPDATE"),
            (TriggerEvent::Delete, "DELETE"),
            (TriggerEvent::Truncate, "TRUNCATE"),
        ];
        const LEVELS: [(TriggerLevel, &str); 2] = [
            (TriggerLevel::Row, " FOR EACH ROW"),
            (TriggerLevel::Statement, " FOR EACH STATEMENT"),
        ];
        const CONDITIONS: [Option<&str>; 3] = [
            None,
            Some("new.x > 0"),
            Some("(old.* IS DISTINCT FROM new.*)"),
        ];
        /// (stored transition table name, spelling).
        const TRANSITION_TABLES: [Option<(&str, &str)>; 3] = [
            None,
            Some(("rows", "rows")),
            Some(("Moved Rows", "\"Moved Rows\"")),
        ];
        /// (trigger argument, its literal).
        const TRIGGER_ARGUMENTS: [(&str, &str); 4] = [
            ("a", "'a'"),
            ("it's", "'it''s'"),
            (r"C:\d", r"E'C:\\d'"),
            ("", "''"),
        ];
        const TRIGGER_DEFERRABILITIES: [(Deferrability, &str); 3] = [
            (
                Deferrability::NotDeferrable,
                " NOT DEFERRABLE INITIALLY IMMEDIATE",
            ),
            (
                Deferrability::Deferrable {
                    initially_deferred: false,
                },
                " DEFERRABLE INITIALLY IMMEDIATE",
            ),
            (
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
                " DEFERRABLE INITIALLY DEFERRED",
            ),
        ];
        /// (stored qualified name, spelling) of trigger functions the
        /// model does not hold.
        const EXTERNAL_FUNCTIONS: [(&str, &str); 3] = [
            ("audit.log_change", "audit.log_change"),
            ("Ext.Some Fn", "\"Ext\".\"Some Fn\""),
            ("x.y.z", "x.\"y.z\""),
        ];

        /// (stored enum label, its literal).
        const LABELS: [(&str, &str); 4] = [
            ("a", "'a'"),
            ("it's", "'it''s'"),
            ("", "''"),
            (r"C:\d", r"E'C:\\d'"),
        ];
        const DOMAIN_BASES: [&str; 3] = ["integer", "text", "numeric(12,2)[]"];
        const DOMAIN_DEFAULTS: [Option<&str>; 3] = [None, Some("0"), Some("'a'::text")];
        const DOMAIN_CHECKS: [&str; 3] = ["VALUE > 0", "(VALUE <> '')", "length(VALUE) < 9"];
        /// (stored domain check name, its `CONSTRAINT` clause).
        const CHECK_NAMES: [Option<(&str, &str)>; 3] = [
            None,
            Some(("c1", "CONSTRAINT c1 ")),
            Some(("Big C", "CONSTRAINT \"Big C\" ")),
        ];
        /// (stored policy name, spelling), drawn distinct within a table.
        const POLICY_NAMES: [(&str, &str); 3] = [
            ("pol", "pol"),
            ("Read All", "\"Read All\""),
            ("all", "\"all\""),
        ];
        const COMMANDS: [(PolicyCommand, &str); 5] = [
            (PolicyCommand::All, ""),
            (PolicyCommand::Select, " FOR SELECT"),
            (PolicyCommand::Insert, " FOR INSERT"),
            (PolicyCommand::Update, " FOR UPDATE"),
            (PolicyCommand::Delete, " FOR DELETE"),
        ];
        /// (stored role, spelling).
        const ROLES: [(&str, &str); 3] = [
            ("app", "app"),
            ("Mixed R", "\"Mixed R\""),
            ("user", "\"user\""),
        ];
        const POLICY_CLAUSES: [Option<&str>; 3] = [None, Some("true"), Some("(a > 0)")];
        /// (stored extension name, spelling), drawn distinct in a world.
        const EXTENSIONS: [(&str, &str); 3] = [
            ("citext", "citext"),
            ("uuid-ossp", "\"uuid-ossp\""),
            ("btree_gist", "btree_gist"),
        ];
        /// (stored version, its literal).
        const VERSIONS: [(&str, &str); 2] = [("1.6", "'1.6'"), ("it's 2", "'it''s 2'")];
        /// (stored install schema, spelling) of schemas no world holds.
        const EXTERNAL_SCHEMAS: [(&str, &str); 2] =
            [("public", "public"), ("Ext Home", "\"Ext Home\"")];
        const STRATEGIES: [(PartitionStrategy, &str); 3] = [
            (PartitionStrategy::Range, "RANGE"),
            (PartitionStrategy::List, "LIST"),
            (PartitionStrategy::Hash, "HASH"),
        ];
        /// (stored partition key, its spelling inside the parentheses).
        const PARTITION_KEYS: [(&[&str], &str); 3] = [
            (&["a"], "a"),
            (&["a", "lower(b)"], "a, lower(b)"),
            (&["\"Mixed\""], "\"Mixed\""),
        ];
        const BOUNDS: [&str; 4] = [
            "FOR VALUES FROM (1) TO (10)",
            "FOR VALUES IN (1, 2)",
            "DEFAULT",
            "FOR VALUES WITH (modulus 2, remainder 0)",
        ];

        struct Rng(TestRng);

        impl Rng {
            fn below(&mut self, bound: usize) -> usize {
                (self.0.next_u64() % bound as u64) as usize
            }

            fn chance(&mut self, percent: u64) -> bool {
                self.0.next_u64() % 100 < percent
            }

            fn pick<T: Copy>(&mut self, from: &[T]) -> T {
                from[self.below(from.len())]
            }

            /// `count` distinct indexes into [`NAMES`], in drawn order.
            fn names(&mut self, count: usize) -> Vec<usize> {
                let indexes: Vec<usize> = (0..NAMES.len()).collect();
                self.subset(&indexes, count)
            }

            /// Up to `count` distinct items of `from`, in drawn order.
            fn subset<T: Copy>(&mut self, from: &[T], count: usize) -> Vec<T> {
                let mut drawn = from.to_vec();
                for last in (1..drawn.len()).rev() {
                    drawn.swap(last, self.below(last + 1));
                }
                drawn.truncate(count);
                drawn
            }

            /// At least `least` and fewer than `least + spread` distinct
            /// items of `from`, as many as it holds.
            fn draw<T: Copy>(&mut self, from: &[T], least: usize, spread: usize) -> Vec<T> {
                let count = least + self.below(spread);
                self.subset(from, count)
            }
        }

        /// (stored name, spelling in DDL).
        type Named = (&'static str, &'static str);

        /// A table a foreign key may reference: its stored qualified
        /// name, its spelling, and its primary key's columns.
        struct KeyTarget {
            qualified_name: String,
            spelled: String,
            key: Vec<Named>,
        }

        fn spelled_list(names: &[Named]) -> String {
            names
                .iter()
                .map(|(_, spelled)| *spelled)
                .collect::<Vec<_>>()
                .join(", ")
        }

        fn stored_list(names: &[Named]) -> Vec<String> {
            names
                .iter()
                .map(|(stored, _)| (*stored).to_owned())
                .collect()
        }

        fn include_spelled(include: &[Named]) -> String {
            if include.is_empty() {
                String::new()
            } else {
                format!(" INCLUDE ({})", spelled_list(include))
            }
        }

        /// One key element of an index or exclusion: its parts and its
        /// spelling.
        struct GeneratedElement {
            target: ColumnOrExpression,
            class: Option<OperatorClass>,
            sort: Option<SortOrder>,
            nulls: Option<NullsOrder>,
            collation: Option<String>,
            spelled: String,
        }

        fn generate_element(
            rng: &mut Rng,
            columns: &[Named],
            counts: &mut Counts,
        ) -> GeneratedElement {
            let (target, target_spelled) = if columns.is_empty() || rng.chance(30) {
                let (stored, spelled) = rng.pick(&EXPRESSION_TARGETS);
                (ColumnOrExpression::Expression(stored.to_owned()), spelled)
            } else {
                let (stored, spelled) = rng.pick(columns);
                (ColumnOrExpression::Column(stored.to_owned()), spelled)
            };
            let collation = rng.pick(&COLLATIONS);
            let (class, class_spelled) = rng.pick(&CLASSES);
            let (sort, nulls, order_spelled) = rng.pick(&ORDERS);
            counts.elements += 1;
            GeneratedElement {
                target,
                class: class.map(|(class_name, parameters)| {
                    OperatorClass::new(
                        class_name,
                        parameters
                            .iter()
                            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                            .collect(),
                    )
                }),
                sort,
                nulls,
                collation: collation.map(|(stored, _)| stored.to_owned()),
                spelled: format!(
                    "{target_spelled}{}{class_spelled}{order_spelled}",
                    collation.map_or("", |(_, clause)| clause)
                ),
            }
        }

        /// The constraints of a table whose columns are `columns`, named
        /// from `pool`, referencing the tables of `keys`.
        fn generate_constraints(
            rng: &mut Rng,
            table: &str,
            columns: &[Named],
            pool: &mut Vec<Named>,
            keys: &[KeyTarget],
            counts: &mut Counts,
        ) -> (Vec<Generated<Constraint>>, Vec<Named>) {
            let mut constraints = Vec::new();
            let mut primary_key = Vec::new();
            // Adds the constraint while `pool` lasts, counting it in
            // `count`; whether it was added.
            let mut add =
                |rng: &mut Rng, kind: ConstraintKind, definition: String, count: &mut usize| {
                    let Some((stored, spelled)) = pool.pop() else {
                        return false;
                    };
                    *count += 1;
                    constraints.push(Generated {
                        entity: Constraint::new(
                            id(&format!("con_{table}_{stored}")),
                            name(stored),
                            kind,
                        ),
                        statements: vec![format!(
                            "ALTER TABLE {table} ADD CONSTRAINT {spelled} {definition};\n"
                        )],
                        in_base: rng.chance(30),
                    });
                    true
                };
            if !columns.is_empty() && rng.chance(50) {
                let key = rng.draw(columns, 1, 2);
                let include = rng.draw(columns, 0, 2);
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let definition = format!(
                    "PRIMARY KEY ({}){}{deferrable}",
                    spelled_list(&key),
                    include_spelled(&include)
                );
                let kind = ConstraintKind::PrimaryKey {
                    columns: stored_list(&key),
                    include: stored_list(&include),
                    deferrability,
                };
                if add(rng, kind, definition, &mut counts.primary_keys) {
                    primary_key = key;
                }
            }
            if !columns.is_empty() && rng.chance(40) {
                let key = rng.draw(columns, 1, 2);
                let include = rng.draw(columns, 0, 2);
                let nulls_not_distinct = rng.chance(40);
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let definition = format!(
                    "UNIQUE {}({}){}{deferrable}",
                    if nulls_not_distinct {
                        "NULLS NOT DISTINCT "
                    } else {
                        ""
                    },
                    spelled_list(&key),
                    include_spelled(&include)
                );
                let kind = ConstraintKind::Unique {
                    columns: stored_list(&key),
                    include: stored_list(&include),
                    nulls_not_distinct,
                    deferrability,
                };
                add(rng, kind, definition, &mut counts.uniques);
            }
            for _ in 0..rng.below(3) {
                let modeled = !keys.is_empty() && rng.chance(70);
                let (referenced_name, referenced_spelled, key) = if modeled {
                    let target = &keys[rng.below(keys.len())];
                    (
                        target.qualified_name.clone(),
                        target.spelled.clone(),
                        target.key.clone(),
                    )
                } else {
                    let (stored, spelled) = rng.pick(&EXTERNAL_TABLES);
                    (stored.to_owned(), spelled.to_owned(), vec![("id", "id")])
                };
                if columns.len() < key.len() {
                    continue;
                }
                let local = rng.subset(columns, key.len());
                let (on_update, update_spelled) = rng.pick(&ACTIONS);
                let (deleting, delete_spelled) = rng.pick(&ACTIONS);
                let set = (matches!(
                    deleting,
                    ReferentialAction::SetNull | ReferentialAction::SetDefault
                ) && rng.chance(50))
                .then(|| rng.draw(&local, 1, local.len()));
                let on_delete = match deleting {
                    ReferentialAction::NoAction => DeleteAction::NoAction,
                    ReferentialAction::Restrict => DeleteAction::Restrict,
                    ReferentialAction::Cascade => DeleteAction::Cascade,
                    ReferentialAction::SetNull => DeleteAction::SetNull {
                        columns: set.as_deref().map(stored_list),
                    },
                    ReferentialAction::SetDefault => DeleteAction::SetDefault {
                        columns: set.as_deref().map(stored_list),
                    },
                };
                let (match_type, match_spelled) = rng.pick(&MATCH_TYPES);
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let not_valid = rng.chance(30);
                let mut definition = format!(
                    "FOREIGN KEY ({}) REFERENCES {referenced_spelled}({}){match_spelled}",
                    spelled_list(&local),
                    spelled_list(&key)
                );
                if !update_spelled.is_empty() {
                    definition.push_str(&format!(" ON UPDATE {update_spelled}"));
                }
                if !delete_spelled.is_empty() {
                    definition.push_str(&format!(" ON DELETE {delete_spelled}"));
                }
                if let Some(set) = &set {
                    definition.push_str(&format!(" ({})", spelled_list(set)));
                }
                definition.push_str(deferrable);
                if not_valid {
                    definition.push_str(" NOT VALID");
                }
                let kind = ConstraintKind::ForeignKey {
                    columns: stored_list(&local),
                    referenced_table: Reference::new(referenced_name, rng.chance(50)).unwrap(),
                    referenced_columns: stored_list(&key),
                    on_delete,
                    on_update,
                    match_type,
                    deferrability,
                    not_valid,
                };
                let has_set = set.is_some();
                if add(rng, kind, definition, &mut counts.foreign_keys) {
                    if modeled {
                        counts.modeled_references += 1;
                    } else {
                        counts.external_references += 1;
                    }
                    counts.set_columns += usize::from(has_set);
                }
            }
            for _ in 0..rng.below(3) {
                let expression = rng.pick(&CHECKS);
                let not_valid = rng.chance(40);
                let no_inherit = rng.chance(40);
                let definition = format!(
                    "CHECK ({expression}){}{}",
                    if no_inherit { " NO INHERIT" } else { "" },
                    if not_valid { " NOT VALID" } else { "" }
                );
                let kind = ConstraintKind::Check(
                    CheckConstraintDetails::new(expression, not_valid, no_inherit).unwrap(),
                );
                add(rng, kind, definition, &mut counts.checks);
            }
            if rng.chance(30) {
                let using = rng.pick(&["gist", "btree"]);
                let mut parts = Vec::new();
                let mut elements = Vec::new();
                for _ in 0..1 + rng.below(2) {
                    let element = generate_element(rng, columns, counts);
                    let operator = rng.pick(&OPERATORS);
                    parts.push(format!("{} WITH {operator}", element.spelled));
                    elements.push(ExclusionElement::new(
                        element.target,
                        element.class,
                        element.sort,
                        element.nulls,
                        element.collation,
                        operator,
                    ));
                }
                let include = rng.draw(columns, 0, 2);
                let predicate = rng.chance(50).then(|| rng.pick(&PREDICATES));
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let definition = format!(
                    "EXCLUDE USING {using} ({}){}{}{deferrable}",
                    parts.join(", "),
                    include_spelled(&include),
                    predicate.map_or(String::new(), |p| format!(" WHERE ({p})"))
                );
                let kind = ConstraintKind::Exclusion {
                    using: AccessMethod::new(using).unwrap(),
                    elements,
                    predicate: predicate.map(str::to_owned),
                    include: stored_list(&include),
                    deferrability,
                };
                add(rng, kind, definition, &mut counts.exclusions);
            }
            (constraints, primary_key)
        }

        /// The indexes of a table whose columns are `columns`, named from
        /// `pool`.
        fn generate_indexes(
            rng: &mut Rng,
            table: &str,
            columns: &[Named],
            pool: &mut Vec<Named>,
            counts: &mut Counts,
        ) -> Vec<Generated<Index>> {
            let mut indexes = Vec::new();
            for _ in 0..rng.below(3) {
                let Some((stored, spelled)) = pool.pop() else {
                    break;
                };
                let unique = rng.chance(40);
                let method = rng.pick(&METHODS);
                let elements: Vec<GeneratedElement> = (0..1 + rng.below(3))
                    .map(|_| generate_element(rng, columns, counts))
                    .collect();
                let include = rng.draw(columns, 0, 3);
                let nulls_not_distinct = rng.chance(30);
                let predicate = rng.chance(40).then(|| rng.pick(&PREDICATES));
                let spelled_elements: Vec<&str> =
                    elements.iter().map(|e| e.spelled.as_str()).collect();
                let statement = format!(
                    "CREATE {}INDEX {spelled} ON {table} USING {method} ({}){}{}{};\n",
                    if unique { "UNIQUE " } else { "" },
                    spelled_elements.join(", "),
                    include_spelled(&include),
                    if nulls_not_distinct {
                        " NULLS NOT DISTINCT"
                    } else {
                        ""
                    },
                    predicate.map_or(String::new(), |p| format!(" WHERE {p}"))
                );
                let columns = elements
                    .into_iter()
                    .map(|e| IndexColumn::new(e.target, e.class, e.sort, e.nulls, e.collation))
                    .collect();
                counts.indexes += 1;
                indexes.push(Generated {
                    entity: Index::new(
                        id(&format!("idx_{table}_{stored}")),
                        name(stored),
                        unique,
                        AccessMethod::new(method).unwrap(),
                        columns,
                        stored_list(&include),
                        nulls_not_distinct,
                        predicate.map(str::to_owned),
                    ),
                    statements: vec![statement],
                    in_base: rng.chance(30),
                });
            }
            indexes
        }

        /// One generated entity: what the model holds, the statements its
        /// create emits, and whether the base model holds it already.
        struct Generated<T> {
            entity: T,
            statements: Vec<String>,
            in_base: bool,
        }

        /// A table: its create lists its columns, so a column's own
        /// statements, its `ADD COLUMN`, are emitted only into a table the
        /// base holds; a partition's columns never emit.
        struct GeneratedTable {
            table: Generated<Table>,
            columns: Vec<Generated<Column>>,
            constraints: Vec<Generated<Constraint>>,
            indexes: Vec<Generated<Index>>,
            triggers: Vec<Generated<Trigger>>,
            policies: Vec<Generated<RlsPolicy>>,
        }

        /// A sequence: `statements` open it, and `closing`, its `OWNED
        /// BY`, follows them when the base holds the owning column, else
        /// right after that column's change, at `owner` (table, column).
        struct GeneratedSequence {
            sequence: Generated<Sequence>,
            owner: Option<(usize, usize)>,
            closing: Vec<String>,
        }

        struct GeneratedSchema {
            schema: Generated<SchemaModel>,
            sequences: Vec<GeneratedSequence>,
            enums: Vec<Generated<EnumType>>,
            domains: Vec<Generated<DomainType>>,
            composites: Vec<Generated<CompositeType>>,
            tables: Vec<GeneratedTable>,
            views: Vec<Generated<View>>,
            materialized_views: Vec<Generated<MaterializedView>>,
            functions: Vec<Generated<Function>>,
            procedures: Vec<Generated<Procedure>>,
        }

        /// A partitioned table later tables of its schema may be
        /// partitions of: its stored qualified name, its spelling, and the
        /// names of its `FOR EACH ROW` triggers, which PostgreSQL clones
        /// onto each partition, and its columns, against which a
        /// partition's own `NOT NULL` and defaults are stated.
        struct PartitionParent {
            qualified_name: String,
            spelled: String,
            row_triggers: Vec<String>,
            columns: Vec<Column>,
        }

        #[derive(Default)]
        struct Counts {
            schemas: usize,
            tables: usize,
            columns: usize,
            statements: usize,
            in_base: usize,
            identities_with_options: usize,
            identities_without_options: usize,
            primary_keys: usize,
            uniques: usize,
            foreign_keys: usize,
            modeled_references: usize,
            external_references: usize,
            set_columns: usize,
            checks: usize,
            exclusions: usize,
            indexes: usize,
            elements: usize,
            views: usize,
            materialized_views: usize,
            functions: usize,
            overloads: usize,
            table_functions: usize,
            procedures: usize,
            standard_bodies: usize,
            settings: usize,
            triggers: usize,
            constraint_triggers: usize,
            modeled_trigger_functions: usize,
            listed_columns: usize,
            sequences: usize,
            owned_sequences: usize,
            deferred_owners: usize,
            enums: usize,
            domains: usize,
            pending_checks: usize,
            composites: usize,
            policies: usize,
            extensions: usize,
            partitioned: usize,
            partitions: usize,
            cloned_triggers: usize,
            partition_column_options: usize,
            dropped_defaults: usize,
        }

        fn comment(rng: &mut Rng) -> Option<(&'static str, &'static str)> {
            rng.pick(&COMMENTS)
        }

        fn comment_statement(
            object: &str,
            comment: Option<(&str, &str)>,
            statements: &mut Vec<String>,
        ) {
            if let Some((_, literal)) = comment {
                statements.push(format!("COMMENT ON {object} IS {literal};\n"));
            }
        }

        fn generate_column(
            rng: &mut Rng,
            index: usize,
            table: &str,
            position: usize,
            counts: &mut Counts,
        ) -> Generated<Column> {
            let (stored, spelled) = NAMES[index];
            let collation = rng.pick(&COLLATIONS);
            let not_null = rng.chance(40);
            let comment = comment(rng);
            let mut type_name = rng.pick(&TYPES);
            let (rule, clause) = match rng.below(4) {
                0 => (ColumnGenerationRule::None, String::new()),
                1 => {
                    let expression = rng.pick(&EXPRESSIONS);
                    (
                        ColumnGenerationRule::DefaultExpression(expression.to_owned()),
                        format!(" DEFAULT ({expression})"),
                    )
                }
                2 => {
                    let expression = rng.pick(&EXPRESSIONS);
                    (
                        ColumnGenerationRule::GeneratedExpression(expression.to_owned()),
                        format!(" GENERATED ALWAYS AS ({expression}) STORED"),
                    )
                }
                _ => {
                    let (column_type, max) = rng.pick(&IDENTITY_TYPES);
                    type_name = column_type;
                    let same_type = rng.chance(80);
                    let (sequence_type, max) = if same_type {
                        (column_type, max)
                    } else {
                        ("bigint", i64::MAX)
                    };
                    let start = 1 + rng.below(100) as i64;
                    let increment = 1 + rng.below(5) as i64;
                    let cache = 1 + rng.below(20) as i64;
                    let cycle = rng.chance(30);
                    let always = rng.chance(50);
                    let sequence = IdentitySequence::new(
                        data_type(sequence_type),
                        rng.chance(20),
                        start,
                        increment,
                        1,
                        max,
                        cache,
                        cycle,
                    );
                    let mode = if always {
                        IdentityGeneration::Always
                    } else {
                        IdentityGeneration::ByDefault
                    };
                    let options = if sequence_type == column_type {
                        counts.identities_with_options += 1;
                        format!(
                            " (START WITH {start} INCREMENT BY {increment} MINVALUE 1 MAXVALUE {max} CACHE {cache} {})",
                            if cycle { "CYCLE" } else { "NO CYCLE" }
                        )
                    } else {
                        counts.identities_without_options += 1;
                        String::new()
                    };
                    let mode_text = if always { "ALWAYS" } else { "BY DEFAULT" };
                    (
                        ColumnGenerationRule::Identity(mode, sequence),
                        format!(" GENERATED {mode_text} AS IDENTITY{options}"),
                    )
                }
            };
            let column = Column::new(
                id(&format!("col_{table}_{position}")),
                name(stored),
                data_type(type_name),
                collation.map(|(stored, _)| stored.to_owned()),
                not_null,
                rule,
                comment.map(|(stored, _)| stored.to_owned()),
            );
            let collate = collation.map_or("", |(_, clause)| clause);
            let null = if not_null { " NOT NULL" } else { "" };
            let mut statements = vec![format!(
                "ALTER TABLE {table} ADD COLUMN {spelled} {type_name}{collate}{null}{clause};\n"
            )];
            comment_statement(
                &format!("COLUMN {table}.{spelled}"),
                comment,
                &mut statements,
            );
            Generated {
                entity: column,
                statements,
                in_base: rng.chance(30),
            }
        }

        /// The triggers of a table whose columns are `columns`, each
        /// firing a function of `functions`, the modeled functions of
        /// earlier schemas, or one the model does not hold, and a
        /// constraint trigger's constraint table one of `keys` or one the
        /// model does not hold: what each needs is created before its
        /// table, so no trigger moves.
        fn generate_triggers(
            rng: &mut Rng,
            table: &str,
            columns: &[Named],
            functions: &[(String, String)],
            keys: &[KeyTarget],
            counts: &mut Counts,
        ) -> Vec<Generated<Trigger>> {
            let count = rng.below(3);
            rng.subset(&TRIGGER_NAMES, count)
                .into_iter()
                .map(|(stored, spelled)| {
                    let (timing, timing_spelled) = rng.pick(&TIMINGS);
                    let events = rng.draw(&EVENTS, 1, EVENTS.len());
                    let updating = events.iter().any(|(e, _)| *e == TriggerEvent::Update);
                    let update_of = (updating && !columns.is_empty() && rng.chance(40))
                        .then(|| rng.draw(columns, 1, 2));
                    let events_spelled: Vec<String> = events
                        .iter()
                        .map(|&(event, spelled)| match (&update_of, event) {
                            (Some(of), TriggerEvent::Update) => {
                                format!("UPDATE OF {}", spelled_list(of))
                            }
                            _ => spelled.to_owned(),
                        })
                        .collect();
                    let (level, level_spelled) = rng.pick(&LEVELS);
                    let condition = rng.pick(&CONDITIONS);
                    let old_table = rng.pick(&TRANSITION_TABLES);
                    let new_table = rng.pick(&TRANSITION_TABLES);
                    let arguments = rng.draw(&TRIGGER_ARGUMENTS, 0, 3);
                    let enabled = rng.chance(70);
                    let comment = comment(rng);
                    let (function_name, function_spelled) =
                        if !functions.is_empty() && rng.chance(50) {
                            counts.modeled_trigger_functions += 1;
                            functions[rng.below(functions.len())].clone()
                        } else {
                            let (stored, spelled) = rng.pick(&EXTERNAL_FUNCTIONS);
                            (stored.to_owned(), spelled.to_owned())
                        };
                    let mut from_spelled = String::new();
                    let constraint = rng.chance(30).then(|| {
                        counts.constraint_triggers += 1;
                        let (deferrability, deferrable) = rng.pick(&TRIGGER_DEFERRABILITIES);
                        let from = rng.chance(50).then(|| {
                            let (stored, spelled) = if !keys.is_empty() && rng.chance(50) {
                                let target = &keys[rng.below(keys.len())];
                                (target.qualified_name.clone(), target.spelled.clone())
                            } else {
                                let (stored, spelled) = rng.pick(&EXTERNAL_TABLES);
                                (stored.to_owned(), spelled.to_owned())
                            };
                            from_spelled = format!(" FROM {spelled}");
                            Reference::new(stored, rng.chance(50)).unwrap()
                        });
                        from_spelled.push_str(deferrable);
                        ConstraintTriggerDetails::new(deferrability, from)
                    });
                    let mut referencing = String::new();
                    if old_table.is_some() || new_table.is_some() {
                        referencing.push_str(" REFERENCING");
                    }
                    if let Some((_, spelled)) = old_table {
                        referencing.push_str(&format!(" OLD TABLE AS {spelled}"));
                    }
                    if let Some((_, spelled)) = new_table {
                        referencing.push_str(&format!(" NEW TABLE AS {spelled}"));
                    }
                    let literals: Vec<&str> = arguments.iter().map(|(_, l)| *l).collect();
                    let mut statements = vec![format!(
                        "CREATE {}TRIGGER {spelled} {timing_spelled} {} ON {table}{from_spelled}{referencing}{level_spelled}{} EXECUTE FUNCTION {function_spelled}({});\n",
                        if constraint.is_some() { "CONSTRAINT " } else { "" },
                        events_spelled.join(" OR "),
                        condition.map_or(String::new(), |c| format!(" WHEN ({c})")),
                        literals.join(", ")
                    )];
                    if !enabled {
                        statements.push(format!(
                            "ALTER TABLE {table} DISABLE TRIGGER {spelled};\n"
                        ));
                    }
                    comment_statement(
                        &format!("TRIGGER {spelled} ON {table}"),
                        comment,
                        &mut statements,
                    );
                    counts.triggers += 1;
                    Generated {
                        entity: Trigger::new(
                            id(&format!("trg_{table}_{stored}")),
                            name(stored),
                            timing,
                            events.iter().map(|&(event, _)| event).collect(),
                            level,
                            Reference::new(function_name, rng.chance(50)).unwrap(),
                            arguments.iter().map(|(a, _)| (*a).to_owned()).collect(),
                            update_of.as_deref().map(stored_list),
                            condition.map(str::to_owned),
                            old_table.map(|(stored, _)| name(stored)),
                            new_table.map(|(stored, _)| name(stored)),
                            enabled,
                            constraint,
                            comment.map(|(stored, _)| stored.to_owned()),
                        ),
                        statements,
                        in_base: rng.chance(30),
                    }
                })
                .collect()
        }

        /// The view columns: distinct names, each typed and maybe
        /// commented, and the `COMMENT ON COLUMN` statements of
        /// `relation`'s.
        fn generate_view_columns(rng: &mut Rng, relation: &str) -> (Vec<ViewColumn>, Vec<String>) {
            let count = rng.below(4);
            let mut statements = Vec::new();
            let columns = rng
                .names(count)
                .into_iter()
                .map(|index| {
                    let (stored, spelled) = NAMES[index];
                    let comment = comment(rng);
                    comment_statement(
                        &format!("COLUMN {relation}.{spelled}"),
                        comment,
                        &mut statements,
                    );
                    view_column(stored, rng.pick(&TYPES), comment.map(|(stored, _)| stored))
                })
                .collect();
            (columns, statements)
        }

        fn generate_view(rng: &mut Rng, schema: Named, view_name: Named) -> Generated<View> {
            let relation = format!("{}.{}", schema.1, view_name.1);
            let (columns, column_comments) = generate_view_columns(rng, &relation);
            let (query, query_spelled) = rng.pick(&QUERIES);
            let (barrier, invoker, options) = rng.pick(&VIEW_OPTIONS);
            let (check_option, check_spelled) = rng.pick(&CHECK_OPTIONS);
            let comment = comment(rng);
            let mut statements = vec![format!(
                "CREATE VIEW {relation}{options} AS\n{query_spelled}{check_spelled};\n"
            )];
            comment_statement(&format!("VIEW {relation}"), comment, &mut statements);
            statements.extend(column_comments);
            Generated {
                entity: View::new(
                    id(&format!("vw_{relation}")),
                    name(view_name.0),
                    columns,
                    definition(query),
                    vec![],
                    check_option,
                    barrier,
                    invoker,
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(30),
            }
        }

        fn generate_materialized_view(
            rng: &mut Rng,
            schema: Named,
            view_name: Named,
        ) -> Generated<MaterializedView> {
            let relation = format!("{}.{}", schema.1, view_name.1);
            let (columns, column_comments) = generate_view_columns(rng, &relation);
            let (query, query_spelled) = rng.pick(&QUERIES);
            let populated = rng.chance(50);
            let comment = comment(rng);
            let data = if populated { "" } else { " WITH NO DATA" };
            let mut statements = vec![format!(
                "CREATE MATERIALIZED VIEW {relation} AS\n{query_spelled}{data};\n"
            )];
            comment_statement(
                &format!("MATERIALIZED VIEW {relation}"),
                comment,
                &mut statements,
            );
            statements.extend(column_comments);
            Generated {
                entity: MaterializedView::new(
                    id(&format!("mv_{relation}")),
                    name(view_name.0),
                    columns,
                    definition(query),
                    vec![],
                    populated,
                    vec![],
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(30),
            }
        }

        /// A routine's arguments, `table` ones among them only when
        /// `table_columns`: the arguments, their spelling inside the
        /// parentheses, the `RETURNS TABLE` columns, and the input
        /// argument types `COMMENT ON` names it by.
        struct GeneratedArguments {
            arguments: Vec<Argument>,
            spelled: String,
            table_columns: Vec<String>,
            input_types: Vec<&'static str>,
        }

        fn generate_arguments(rng: &mut Rng, table_columns: bool) -> GeneratedArguments {
            let mut generated = GeneratedArguments {
                arguments: Vec::new(),
                spelled: String::new(),
                table_columns: Vec::new(),
                input_types: Vec::new(),
            };
            let mut spelled = Vec::new();
            for _ in 0..rng.below(4) {
                let argument_name = rng.pick(&ARGUMENT_NAMES);
                let type_name = rng.pick(&TYPES);
                let named = argument_name.map_or(String::new(), |(_, s)| format!("{s} "));
                if table_columns && rng.chance(25) {
                    generated.table_columns.push(format!("{named}{type_name}"));
                    generated.arguments.push(argument(
                        argument_name.map(|(stored, _)| stored),
                        type_name,
                        ArgumentMode::Table,
                        None,
                    ));
                    continue;
                }
                let (mode, mode_spelled) = rng.pick(&MODES);
                let default = if mode == ArgumentMode::Out {
                    None
                } else {
                    generated.input_types.push(type_name);
                    rng.pick(&ARGUMENT_DEFAULTS)
                };
                spelled.push(format!(
                    "{mode_spelled}{named}{type_name}{}",
                    default.map_or(String::new(), |d| format!(" DEFAULT {d}"))
                ));
                generated.arguments.push(argument(
                    argument_name.map(|(stored, _)| stored),
                    type_name,
                    mode,
                    default,
                ));
            }
            generated.spelled = spelled.join(", ");
            generated
        }

        /// The language, settings, and body of a routine: the stored
        /// language and settings, the body, the clauses they take, and the
        /// language's default cost.
        struct GeneratedRoutine {
            language: &'static str,
            settings: Vec<String>,
            body: &'static str,
            language_spelled: &'static str,
            settings_spelled: String,
            body_spelled: String,
            default_cost: f64,
        }

        fn generate_routine(
            rng: &mut Rng,
            procedure: bool,
            counts: &mut Counts,
        ) -> GeneratedRoutine {
            let (language, language_spelled, default_cost, standard_language) =
                rng.pick(&LANGUAGES);
            let settings = rng.draw(&SETTINGS, 0, 3);
            counts.settings += settings.len();
            let (body, standard, function_tag, procedure_tag) = rng.pick(&BODIES);
            let body_spelled = if standard && standard_language {
                counts.standard_bodies += 1;
                format!(" {body}")
            } else {
                let tag = if procedure {
                    procedure_tag
                } else {
                    function_tag
                };
                format!(" AS {tag}{body}{tag}")
            };
            GeneratedRoutine {
                language,
                settings: settings.iter().map(|(s, _)| (*s).to_owned()).collect(),
                body,
                language_spelled,
                settings_spelled: settings.iter().map(|(_, s)| *s).collect(),
                body_spelled,
                default_cost,
            }
        }

        /// A function of `schema` named `function_name`, unless its input
        /// argument types repeat an overload's of `keys`.
        fn generate_function(
            rng: &mut Rng,
            schema: Named,
            position: usize,
            function_name: Named,
            keys: &mut Vec<(&'static str, Vec<&'static str>)>,
            counts: &mut Counts,
        ) -> Option<Generated<Function>> {
            let arguments = generate_arguments(rng, true);
            let key = (function_name.0, arguments.input_types.clone());
            if keys.contains(&key) {
                return None;
            }
            if keys.iter().any(|(named, _)| *named == function_name.0) {
                counts.overloads += 1;
            }
            keys.push(key);
            let routine = generate_routine(rng, false, counts);
            let (volatility, volatility_spelled) = rng.pick(&VOLATILITIES);
            let (parallel_safety, parallel_spelled) = rng.pick(&PARALLEL_SAFETIES);
            let strict = rng.chance(30);
            let definer = rng.chance(30);
            let leakproof = rng.chance(20);
            let (cost, cost_spelled) = rng.pick(&COSTS);
            let type_name = rng.pick(&TYPES);
            let (returns_set, returns) = if !arguments.table_columns.is_empty() {
                counts.table_functions += 1;
                (
                    true,
                    format!("TABLE({})", arguments.table_columns.join(", ")),
                )
            } else if rng.chance(30) {
                (true, format!("SETOF {type_name}"))
            } else {
                (false, type_name.to_owned())
            };
            let (rows, rows_spelled) = rng.pick(&ROWS);
            let rows_spelled = if returns_set { rows_spelled } else { "" };
            let comment = comment(rng);
            let relation = format!("{}.{}", schema.1, function_name.1);
            let mut statements = vec![format!(
                "CREATE FUNCTION {relation}({}) RETURNS {returns} LANGUAGE {}{volatility_spelled}{parallel_spelled}{}{}{}{}{rows_spelled}{}{};\n",
                arguments.spelled,
                routine.language_spelled,
                if strict { " STRICT" } else { "" },
                if definer { " SECURITY DEFINER" } else { "" },
                if leakproof { " LEAKPROOF" } else { "" },
                if cost == routine.default_cost {
                    String::new()
                } else {
                    format!(" COST {cost_spelled}")
                },
                routine.settings_spelled,
                routine.body_spelled
            )];
            comment_statement(
                &format!("FUNCTION {relation}({})", arguments.input_types.join(", ")),
                comment,
                &mut statements,
            );
            counts.functions += 1;
            Some(Generated {
                entity: Function::new(
                    id(&format!("fn_{}_{position}", schema.0)),
                    name(function_name.0),
                    arguments.arguments,
                    data_type(if arguments.table_columns.is_empty() {
                        type_name
                    } else {
                        "record"
                    }),
                    returns_set,
                    language(routine.language),
                    volatility,
                    if definer {
                        RoutineSecurity::Definer
                    } else {
                        RoutineSecurity::Invoker
                    },
                    routine.settings,
                    strict,
                    parallel_safety,
                    leakproof,
                    cost,
                    rows,
                    body(routine.body),
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(30),
            })
        }

        fn generate_procedure(
            rng: &mut Rng,
            schema: Named,
            procedure_name: Named,
            counts: &mut Counts,
        ) -> Generated<Procedure> {
            let arguments = generate_arguments(rng, false);
            let routine = generate_routine(rng, true, counts);
            let definer = rng.chance(30);
            let comment = comment(rng);
            let relation = format!("{}.{}", schema.1, procedure_name.1);
            let mut statements = vec![format!(
                "CREATE PROCEDURE {relation}({}) LANGUAGE {}{}{}{};\n",
                arguments.spelled,
                routine.language_spelled,
                if definer { " SECURITY DEFINER" } else { "" },
                routine.settings_spelled,
                routine.body_spelled
            )];
            comment_statement(
                &format!("PROCEDURE {relation}({})", arguments.input_types.join(", ")),
                comment,
                &mut statements,
            );
            counts.procedures += 1;
            Generated {
                entity: Procedure::new(
                    id(&format!("prc_{relation}")),
                    name(procedure_name.0),
                    arguments.arguments,
                    language(routine.language),
                    if definer {
                        RoutineSecurity::Definer
                    } else {
                        RoutineSecurity::Invoker
                    },
                    routine.settings,
                    body(routine.body),
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(30),
            }
        }

        /// The RLS policies of the table `table`.
        fn generate_policies(
            rng: &mut Rng,
            table: &str,
            counts: &mut Counts,
        ) -> Vec<Generated<RlsPolicy>> {
            let count = rng.below(3);
            rng.subset(&POLICY_NAMES, count)
                .into_iter()
                .map(|(stored, spelled)| {
                    let permissive = rng.chance(60);
                    let (command, command_spelled) = rng.pick(&COMMANDS);
                    let roles = rng.draw(&ROLES, 0, 3);
                    let using = rng.pick(&POLICY_CLAUSES);
                    let check = rng.pick(&POLICY_CLAUSES);
                    let comment = comment(rng);
                    let mut statement = format!("CREATE POLICY {spelled} ON {table}");
                    if !permissive {
                        statement.push_str(" AS RESTRICTIVE");
                    }
                    statement.push_str(command_spelled);
                    if !roles.is_empty() {
                        statement.push_str(&format!(" TO {}", spelled_list(&roles)));
                    }
                    if let Some(using) = using {
                        statement.push_str(&format!(" USING ({using})"));
                    }
                    if let Some(check) = check {
                        statement.push_str(&format!(" WITH CHECK ({check})"));
                    }
                    let mut statements = vec![format!("{statement};\n")];
                    comment_statement(
                        &format!("POLICY {spelled} ON {table}"),
                        comment,
                        &mut statements,
                    );
                    counts.policies += 1;
                    Generated {
                        entity: RlsPolicy::new(
                            id(&format!("pol_{table}_{stored}")),
                            name(stored),
                            permissive,
                            command,
                            stored_list(&roles),
                            using.map(str::to_owned),
                            check.map(str::to_owned),
                            comment.map(|(stored, _)| stored.to_owned()),
                        ),
                        statements,
                        in_base: rng.chance(30),
                    }
                })
                .collect()
        }

        /// A table of `schema`, its constraints and indexes named from
        /// `pool`; a table given a primary key joins `keys`, the tables
        /// later foreign keys may reference. Its triggers fire functions
        /// of `functions` or ones the model does not hold. With `parent`,
        /// it is a partition of it, its triggers named as the parent's row
        /// triggers clones of them, which emit nothing; partitioned with
        /// `partitioning`, its key clause.
        #[allow(clippy::too_many_arguments)]
        fn generate_table(
            rng: &mut Rng,
            index: usize,
            schema: Named,
            pool: &mut Vec<Named>,
            keys: &mut Vec<KeyTarget>,
            functions: &[(String, String)],
            parent: Option<&PartitionParent>,
            partitioning: Option<(Partitioning, String)>,
            counts: &mut Counts,
        ) -> GeneratedTable {
            let (stored, spelled) = NAMES[index];
            let qualified = format!("{}.{spelled}", schema.1);
            let unlogged = rng.chance(20);
            let enabled = rng.chance(30);
            let forced = rng.chance(20);
            let comment = comment(rng);
            let column_count = rng.below(5);
            let column_names = rng.names(column_count);
            let mut columns: Vec<Generated<Column>> = column_names
                .iter()
                .enumerate()
                .map(|(position, &column)| {
                    generate_column(rng, column, &qualified, position, counts)
                })
                .collect();
            let column_names: Vec<Named> = column_names.iter().map(|&i| NAMES[i]).collect();
            let (constraints, primary_key) =
                generate_constraints(rng, &qualified, &column_names, pool, keys, counts);
            let indexes = generate_indexes(rng, &qualified, &column_names, pool, counts);
            let mut triggers =
                generate_triggers(rng, &qualified, &column_names, functions, keys, counts);
            let policies = generate_policies(rng, &qualified, counts);
            if !primary_key.is_empty() {
                keys.push(KeyTarget {
                    qualified_name: format!("{}.{stored}", schema.0),
                    spelled: qualified.clone(),
                    key: primary_key,
                });
            }
            let bound = rng.pick(&BOUNDS);
            let membership = parent.map(|parent| {
                PartitionMembership::new(
                    Reference::new(parent.qualified_name.clone(), rng.chance(50)).unwrap(),
                    bound,
                    bound == "DEFAULT",
                )
            });
            if let Some(parent) = parent {
                counts.partitions += 1;
                for trigger in &mut triggers {
                    let name = trigger.entity.name().as_str();
                    if parent.row_triggers.iter().any(|row| row == name) {
                        counts.cloned_triggers += 1;
                        trigger.statements.clear();
                    }
                }
            }
            let partition_by = partitioning
                .as_ref()
                .map(|(_, clause)| clause.clone())
                .unwrap_or_default();
            counts.partitioned += usize::from(partitioning.is_some());
            let table = Table::new(
                id(&format!("tbl_{qualified}")),
                name(stored),
                comment.map(|(stored, _)| stored.to_owned()),
                unlogged,
                columns.iter().map(|c| c.entity.clone()).collect(),
                constraints.iter().map(|c| c.entity.clone()).collect(),
                indexes.iter().map(|i| i.entity.clone()).collect(),
                triggers.iter().map(|t| t.entity.clone()).collect(),
                RowSecurity::new(enabled, forced),
                policies.iter().map(|p| p.entity.clone()).collect(),
                partitioning.map(|(partitioning, _)| partitioning),
                membership,
            );
            let persistence = if unlogged { "UNLOGGED " } else { "" };
            // A column's own statements are its `ADD COLUMN` and its
            // comment; the create lists the definition the first spells.
            let added = format!("ALTER TABLE {qualified} ADD COLUMN ");
            let definitions: Vec<&str> = columns
                .iter()
                .map(|column| {
                    let statement = &column.statements[0];
                    statement
                        .strip_prefix(&added)
                        .unwrap()
                        .strip_suffix(";\n")
                        .unwrap()
                })
                .collect();
            // A partition lists what its columns hold beyond the parent's
            // column of the same name, and drops a default it lacks.
            let mut options: Vec<String> = Vec::new();
            let mut dropped: Vec<String> = Vec::new();
            for (column, named) in columns.iter().zip(&column_names) {
                let Some(inherited) = parent.and_then(|parent| {
                    parent.columns.iter().find(|c| c.name().as_str() == named.0)
                }) else {
                    continue;
                };
                let own = &column.entity;
                let mut option = String::new();
                if own.not_null() && !inherited.not_null() {
                    option.push_str(" NOT NULL");
                }
                match (own.generation_rule(), inherited.generation_rule()) {
                    (ColumnGenerationRule::DefaultExpression(own), inherited)
                        if *inherited != ColumnGenerationRule::DefaultExpression(own.clone()) =>
                    {
                        option.push_str(&format!(" DEFAULT ({own})"));
                    }
                    (ColumnGenerationRule::None, ColumnGenerationRule::DefaultExpression(_)) => {
                        counts.dropped_defaults += 1;
                        dropped.push(format!(
                            "ALTER TABLE {qualified} ALTER COLUMN {} DROP DEFAULT;\n",
                            named.1
                        ));
                    }
                    _ => {}
                }
                if !option.is_empty() {
                    counts.partition_column_options += 1;
                    options.push(format!("{}{option}", named.1));
                }
            }
            let options = if options.is_empty() {
                String::new()
            } else {
                format!(" ({})", options.join(", "))
            };
            let create = match parent {
                Some(parent) => format!(
                    "CREATE {persistence}TABLE {qualified} PARTITION OF {}{options} {bound}",
                    parent.spelled
                ),
                None => {
                    counts.listed_columns += columns.len();
                    format!(
                        "CREATE {persistence}TABLE {qualified} ({})",
                        definitions.join(", ")
                    )
                }
            };
            let mut statements = vec![format!("{create}{partition_by};\n")];
            statements.extend(dropped);
            comment_statement(&format!("TABLE {qualified}"), comment, &mut statements);
            for column in &columns {
                statements.extend(column.statements[1..].iter().cloned());
            }
            if parent.is_some() {
                for column in &mut columns {
                    column.statements.clear();
                }
            }
            if enabled {
                statements.push(format!(
                    "ALTER TABLE {qualified} ENABLE ROW LEVEL SECURITY;\n"
                ));
            }
            if forced {
                statements.push(format!(
                    "ALTER TABLE {qualified} FORCE ROW LEVEL SECURITY;\n"
                ));
            }
            GeneratedTable {
                table: Generated {
                    entity: table,
                    statements,
                    in_base: rng.chance(50),
                },
                columns,
                constraints,
                indexes,
                triggers,
                policies,
            }
        }

        /// A sequence of `schema`, named `sequence_name`, owned by one of
        /// `owners` (table, column, the column's stored qualified name and
        /// spelling) or by none.
        fn generate_sequence(
            rng: &mut Rng,
            schema: Named,
            sequence_name: Named,
            owners: &[(usize, usize, String, String)],
            counts: &mut Counts,
        ) -> GeneratedSequence {
            let qualified = format!("{}.{}", schema.1, sequence_name.1);
            let (data_type_name, max) = rng.pick(&IDENTITY_TYPES);
            let unlogged = rng.chance(20);
            let start = 1 + rng.below(100) as i64;
            let increment = 1 + rng.below(5) as i64;
            let cache = 1 + rng.below(20) as i64;
            let cycle = rng.chance(30);
            let comment = comment(rng);
            let owner = (!owners.is_empty() && rng.chance(60))
                .then(|| owners[rng.below(owners.len())].clone());
            let persistence = if unlogged { "UNLOGGED " } else { "" };
            let mut statements = vec![format!(
                "CREATE {persistence}SEQUENCE {qualified} AS {data_type_name} START WITH {start} INCREMENT BY {increment} MINVALUE 1 MAXVALUE {max} CACHE {cache} {};\n",
                if cycle { "CYCLE" } else { "NO CYCLE" }
            )];
            comment_statement(&format!("SEQUENCE {qualified}"), comment, &mut statements);
            let closing = owner
                .iter()
                .map(|(_, _, _, spelled)| {
                    format!("ALTER SEQUENCE {qualified} OWNED BY {spelled};\n")
                })
                .collect();
            counts.sequences += 1;
            counts.owned_sequences += usize::from(owner.is_some());
            GeneratedSequence {
                sequence: Generated {
                    entity: Sequence::new(
                        id(&format!("seq_{qualified}")),
                        name(sequence_name.0),
                        data_type(data_type_name),
                        unlogged,
                        start,
                        increment,
                        1,
                        max,
                        cache,
                        cycle,
                        owner
                            .as_ref()
                            .map(|(_, _, stored, _)| Reference::new(stored, false).unwrap()),
                        comment.map(|(stored, _)| stored.to_owned()),
                    ),
                    statements,
                    in_base: rng.chance(40),
                },
                owner: owner.map(|(table, column, _, _)| (table, column)),
                closing,
            }
        }

        fn generate_enum(
            rng: &mut Rng,
            schema: Named,
            enum_name: Named,
            counts: &mut Counts,
        ) -> Generated<EnumType> {
            let qualified = format!("{}.{}", schema.1, enum_name.1);
            let labels = rng.draw(&LABELS, 0, LABELS.len() + 1);
            let comment = comment(rng);
            let literals: Vec<&str> = labels.iter().map(|(_, literal)| *literal).collect();
            let mut statements = vec![format!(
                "CREATE TYPE {qualified} AS ENUM ({});\n",
                literals.join(", ")
            )];
            comment_statement(&format!("TYPE {qualified}"), comment, &mut statements);
            counts.enums += 1;
            Generated {
                entity: EnumType::new(
                    id(&format!("enm_{qualified}")),
                    name(enum_name.0),
                    stored_list(&labels),
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(40),
            }
        }

        fn generate_domain(
            rng: &mut Rng,
            schema: Named,
            domain_name: Named,
            counts: &mut Counts,
        ) -> Generated<DomainType> {
            let qualified = format!("{}.{}", schema.1, domain_name.1);
            let base = rng.pick(&DOMAIN_BASES);
            let collation = rng.pick(&COLLATIONS);
            let default = rng.pick(&DOMAIN_DEFAULTS);
            let not_null = rng.chance(40);
            let comment = comment(rng);
            let mut create = format!("CREATE DOMAIN {qualified} AS {base}");
            create.push_str(collation.map_or("", |(_, clause)| clause));
            if let Some(default) = default {
                create.push_str(&format!(" DEFAULT ({default})"));
            }
            if not_null {
                create.push_str(" NOT NULL");
            }
            let mut pending = Vec::new();
            let checks: Vec<DomainCheckConstraint> = (0..rng.below(4))
                .map(|_| {
                    let expression = rng.pick(&DOMAIN_CHECKS);
                    let check_name = rng.pick(&CHECK_NAMES);
                    let not_valid = rng.chance(30);
                    let clause = format!(
                        "{}CHECK ({expression})",
                        check_name.map_or("", |(_, clause)| clause)
                    );
                    if not_valid {
                        counts.pending_checks += 1;
                        pending.push(format!(
                            "ALTER DOMAIN {qualified} ADD {clause} NOT VALID;\n"
                        ));
                    } else {
                        create.push_str(&format!(" {clause}"));
                    }
                    DomainCheckConstraint::new(
                        check_name.map(|(stored, _)| name(stored)),
                        expression,
                        not_valid,
                    )
                })
                .collect();
            let mut statements = vec![format!("{create};\n")];
            statements.extend(pending);
            comment_statement(&format!("DOMAIN {qualified}"), comment, &mut statements);
            counts.domains += 1;
            Generated {
                entity: DomainType::new(
                    id(&format!("dom_{qualified}")),
                    name(domain_name.0),
                    data_type(base),
                    collation.map(|(stored, _)| stored.to_owned()),
                    not_null,
                    default.map(str::to_owned),
                    checks,
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(40),
            }
        }

        fn generate_composite(
            rng: &mut Rng,
            schema: Named,
            composite_name: Named,
            counts: &mut Counts,
        ) -> Generated<CompositeType> {
            let qualified = format!("{}.{}", schema.1, composite_name.1);
            let comment = comment(rng);
            let mut comments = Vec::new();
            let count = rng.below(4);
            let attributes: Vec<(CompositeAttribute, String)> = rng
                .names(count)
                .into_iter()
                .map(|attribute| {
                    let (stored, spelled) = NAMES[attribute];
                    let type_name = rng.pick(&TYPES);
                    let collation = rng.pick(&COLLATIONS);
                    let attribute_comment = rng.pick(&COMMENTS);
                    comment_statement(
                        &format!("COLUMN {qualified}.{spelled}"),
                        attribute_comment,
                        &mut comments,
                    );
                    let spelling = format!(
                        "{spelled} {type_name}{}",
                        collation.map_or("", |(_, clause)| clause)
                    );
                    let attribute = CompositeAttribute::new(
                        name(stored),
                        data_type(type_name),
                        collation.map(|(stored, _)| stored.to_owned()),
                        attribute_comment.map(|(stored, _)| stored.to_owned()),
                    );
                    (attribute, spelling)
                })
                .collect();
            let spellings: Vec<&str> = attributes.iter().map(|(_, s)| s.as_str()).collect();
            let mut statements = vec![format!(
                "CREATE TYPE {qualified} AS ({});\n",
                spellings.join(", ")
            )];
            comment_statement(&format!("TYPE {qualified}"), comment, &mut statements);
            statements.extend(comments);
            counts.composites += 1;
            Generated {
                entity: CompositeType::new(
                    id(&format!("cmp_{qualified}")),
                    name(composite_name.0),
                    attributes.into_iter().map(|(a, _)| a).collect(),
                    comment.map(|(stored, _)| stored.to_owned()),
                ),
                statements,
                in_base: rng.chance(40),
            }
        }

        /// The extensions of a world whose schemas are `schemas`, each
        /// installed into one of them or into a schema no world holds.
        fn generate_extensions(
            rng: &mut Rng,
            schemas: &[Named],
            counts: &mut Counts,
        ) -> Vec<Generated<Extension>> {
            let count = rng.below(3);
            rng.subset(&EXTENSIONS, count)
                .into_iter()
                .map(|(stored, spelled)| {
                    let home = if rng.chance(50) {
                        rng.pick(schemas)
                    } else {
                        rng.pick(&EXTERNAL_SCHEMAS)
                    };
                    let (version, literal) = rng.pick(&VERSIONS);
                    let comment = comment(rng);
                    let mut statements = vec![format!(
                        "CREATE EXTENSION IF NOT EXISTS {spelled} WITH SCHEMA {} VERSION {literal};\n",
                        home.1
                    )];
                    comment_statement(&format!("EXTENSION {spelled}"), comment, &mut statements);
                    counts.extensions += 1;
                    Generated {
                        entity: Extension::new(
                            id(&format!("ext_{stored}")),
                            name(stored),
                            ExtensionVersion::new(version).unwrap(),
                            rng.chance(50),
                            Reference::new(home.0, false).unwrap(),
                            comment.map(|(stored, _)| stored.to_owned()),
                        ),
                        statements,
                        in_base: rng.chance(40),
                    }
                })
                .collect()
        }

        /// The partitioning a table is given, or none: its strategy and
        /// key, and the `PARTITION BY` clause they take.
        fn generate_partitioning(rng: &mut Rng, percent: u64) -> Option<(Partitioning, String)> {
            rng.chance(percent).then(|| {
                let (strategy, strategy_spelled) = rng.pick(&STRATEGIES);
                let (key, key_spelled) = rng.pick(&PARTITION_KEYS);
                let key: Vec<&str> = key.to_vec();
                (
                    Partitioning::new(strategy, strings(&key)),
                    format!(" PARTITION BY {strategy_spelled} ({key_spelled})"),
                )
            })
        }

        /// A generated world: its schemas and its extensions.
        struct World {
            schemas: Vec<GeneratedSchema>,
            extensions: Vec<Generated<Extension>>,
        }

        fn generate(rng: &mut Rng, counts: &mut Counts) -> World {
            let schema_count = 1 + rng.below(3);
            let mut keys = Vec::new();
            // The functions of the schemas generated so far, (stored
            // qualified name, spelling), which later triggers may fire.
            let mut functions: Vec<(String, String)> = Vec::new();
            let schema_indexes = rng.names(schema_count);
            let schemas = schema_indexes
                .iter()
                .map(|&index| {
                    let (stored, spelled) = NAMES[index];
                    let comment = comment(rng);
                    let table_count = rng.below(4);
                    let view_count = rng.below(3);
                    let materialized_count = rng.below(2);
                    // (sequences, enums, domains, composites), at most one
                    // of each.
                    let kinds = [rng.below(2), rng.below(2), rng.below(2), rng.below(2)];
                    // Tables, views, materialized views, sequences, and
                    // composites share pg_class; tables, views,
                    // materialized views, enums, domains, and composites
                    // share pg_type: every name is drawn distinct.
                    let relations = rng.names(
                        table_count + view_count + materialized_count + kinds.iter().sum::<usize>(),
                    );
                    let mut pool = rng.subset(&MEMBER_NAMES, MEMBER_NAMES.len());
                    let mut parent: Option<PartitionParent> = None;
                    let mut tables: Vec<GeneratedTable> = Vec::new();
                    for (position, &table) in relations[..table_count].iter().enumerate() {
                        let partition_of = parent.as_ref().filter(|_| rng.chance(60));
                        let partitioning =
                            generate_partitioning(rng, if position == 0 { 50 } else { 15 });
                        let generated = generate_table(
                            rng,
                            table,
                            NAMES[index],
                            &mut pool,
                            &mut keys,
                            &functions,
                            partition_of,
                            partitioning,
                            counts,
                        );
                        if position == 0 && generated.table.entity.partitioning().is_some() {
                            parent = Some(PartitionParent {
                                qualified_name: format!("{stored}.{}", NAMES[table].0),
                                spelled: format!("{spelled}.{}", NAMES[table].1),
                                row_triggers: generated
                                    .triggers
                                    .iter()
                                    .filter(|t| t.entity.level() == TriggerLevel::Row)
                                    .map(|t| t.entity.name().as_str().to_owned())
                                    .collect(),
                                columns: generated.table.entity.columns().to_vec(),
                            });
                        }
                        tables.push(generated);
                    }
                    let views: Vec<Generated<View>> = relations
                        [table_count..table_count + view_count]
                        .iter()
                        .map(|&view| generate_view(rng, NAMES[index], NAMES[view]))
                        .collect();
                    let mut typed = relations[table_count + view_count..].iter().copied();
                    let materialized_views: Vec<Generated<MaterializedView>> = typed
                        .by_ref()
                        .take(materialized_count)
                        .map(|view| generate_materialized_view(rng, NAMES[index], NAMES[view]))
                        .collect();
                    let owners: Vec<(usize, usize, String, String)> = tables
                        .iter()
                        .enumerate()
                        .flat_map(|(table_at, table)| {
                            let table_name = &table.table.entity;
                            let (_, table_spelled) = NAMES
                                .into_iter()
                                .find(|(named, _)| *named == table_name.name().as_str())
                                .unwrap();
                            table_name.columns().iter().enumerate().map(
                                move |(column_at, column)| {
                                    let (_, column_spelled) = NAMES
                                        .into_iter()
                                        .find(|(named, _)| *named == column.name().as_str())
                                        .unwrap();
                                    (
                                        table_at,
                                        column_at,
                                        format!(
                                            "{stored}.{}.{}",
                                            table_name.name().as_str(),
                                            column.name().as_str()
                                        ),
                                        format!("{spelled}.{table_spelled}.{column_spelled}"),
                                    )
                                },
                            )
                        })
                        .collect();
                    let sequences: Vec<GeneratedSequence> = typed
                        .by_ref()
                        .take(kinds[0])
                        .map(|sequence| {
                            generate_sequence(rng, NAMES[index], NAMES[sequence], &owners, counts)
                        })
                        .collect();
                    let enums: Vec<Generated<EnumType>> = typed
                        .by_ref()
                        .take(kinds[1])
                        .map(|enum_name| generate_enum(rng, NAMES[index], NAMES[enum_name], counts))
                        .collect();
                    let domains: Vec<Generated<DomainType>> = typed
                        .by_ref()
                        .take(kinds[2])
                        .map(|domain| generate_domain(rng, NAMES[index], NAMES[domain], counts))
                        .collect();
                    let composites: Vec<Generated<CompositeType>> = typed
                        .map(|composite| {
                            generate_composite(rng, NAMES[index], NAMES[composite], counts)
                        })
                        .collect();
                    counts.views += views.len();
                    counts.materialized_views += materialized_views.len();
                    let mut routine_keys = Vec::new();
                    let schema_functions: Vec<Generated<Function>> = (0..rng.below(4))
                        .filter_map(|position| {
                            let function_name = rng.pick(&ROUTINE_NAMES);
                            generate_function(
                                rng,
                                NAMES[index],
                                position,
                                function_name,
                                &mut routine_keys,
                                counts,
                            )
                        })
                        .collect();
                    for function in &schema_functions {
                        let function_name = function.entity.name().as_str();
                        let (_, function_spelled) = ROUTINE_NAMES
                            .into_iter()
                            .find(|(named, _)| *named == function_name)
                            .unwrap();
                        functions.push((
                            format!("{stored}.{function_name}"),
                            format!("{spelled}.{function_spelled}"),
                        ));
                    }
                    let procedure_count = rng.below(3);
                    let procedures: Vec<Generated<Procedure>> = rng
                        .subset(&PROCEDURE_NAMES, procedure_count)
                        .into_iter()
                        .map(|procedure_name| {
                            generate_procedure(rng, NAMES[index], procedure_name, counts)
                        })
                        .collect();
                    let schema = SchemaModel::new(
                        id(&format!("sch_{index}")),
                        name(stored),
                        comment.map(|(stored, _)| stored.to_owned()),
                        sequences
                            .iter()
                            .map(|s| s.sequence.entity.clone())
                            .collect(),
                        enums.iter().map(|e| e.entity.clone()).collect(),
                        domains.iter().map(|d| d.entity.clone()).collect(),
                        composites.iter().map(|c| c.entity.clone()).collect(),
                        tables.iter().map(|t| t.table.entity.clone()).collect(),
                        views.iter().map(|v| v.entity.clone()).collect(),
                        materialized_views
                            .iter()
                            .map(|v| v.entity.clone())
                            .collect(),
                        schema_functions.iter().map(|f| f.entity.clone()).collect(),
                        procedures.iter().map(|p| p.entity.clone()).collect(),
                    );
                    let mut statements = vec![format!("CREATE SCHEMA IF NOT EXISTS {spelled};\n")];
                    comment_statement(&format!("SCHEMA {spelled}"), comment, &mut statements);
                    GeneratedSchema {
                        schema: Generated {
                            entity: schema,
                            statements,
                            in_base: rng.chance(50),
                        },
                        sequences,
                        enums,
                        domains,
                        composites,
                        tables,
                        views,
                        materialized_views,
                        functions: schema_functions,
                        procedures,
                    }
                })
                .collect();
            let schema_names: Vec<Named> = schema_indexes.iter().map(|&i| NAMES[i]).collect();
            let extensions = generate_extensions(rng, &schema_names, counts);
            World {
                schemas,
                extensions,
            }
        }

        /// The members the base model holds.
        fn held<T: Clone>(members: &[Generated<T>]) -> Vec<T> {
            members
                .iter()
                .filter(|member| member.in_base)
                .map(|member| member.entity.clone())
                .collect()
        }

        /// The base model: every schema, sequence, enum, domain,
        /// composite, table, column, constraint, index, trigger, policy,
        /// view, materialized view, function, and procedure it holds, each
        /// only inside a held owner, and the extensions it holds; a held
        /// table keeps the target's attributes, so it differs only by the
        /// members it lacks.
        fn base_model(world: &World) -> (Vec<SchemaModel>, Vec<Extension>) {
            let schemas = world
                .schemas
                .iter()
                .filter(|schema| schema.schema.in_base)
                .map(|schema| {
                    let target = &schema.schema.entity;
                    let tables = schema
                        .tables
                        .iter()
                        .filter(|table| table.table.in_base)
                        .map(|table| {
                            let t = &table.table.entity;
                            Table::new(
                                t.id().clone(),
                                t.name().clone(),
                                t.comment().map(str::to_owned),
                                t.unlogged(),
                                held(&table.columns),
                                held(&table.constraints),
                                held(&table.indexes),
                                held(&table.triggers),
                                t.row_security(),
                                held(&table.policies),
                                t.partitioning().cloned(),
                                t.partition_membership().cloned(),
                            )
                        })
                        .collect();
                    let sequences: Vec<Generated<Sequence>> = schema
                        .sequences
                        .iter()
                        .map(|s| Generated {
                            entity: s.sequence.entity.clone(),
                            statements: vec![],
                            in_base: s.sequence.in_base,
                        })
                        .collect();
                    SchemaModel::new(
                        target.id().clone(),
                        target.name().clone(),
                        target.comment().map(str::to_owned),
                        held(&sequences),
                        held(&schema.enums),
                        held(&schema.domains),
                        held(&schema.composites),
                        tables,
                        held(&schema.views),
                        held(&schema.materialized_views),
                        held(&schema.functions),
                        held(&schema.procedures),
                    )
                })
                .collect();
            (schemas, held(&world.extensions))
        }

        /// Appends `statements` to `script` unless the base `held` them.
        fn take(script: &mut String, counts: &mut Counts, statements: &[String], held: bool) {
            if !held {
                counts.statements += statements.len();
                script.extend(statements.iter().cloned());
            }
        }

        /// The generator's script: every entity's statements in model
        /// order, an owner's before its members'; with `from_base`, only
        /// those of the entities [`base_model`] lacks. A sequence's `OWNED
        /// BY` follows its create when the base holds the owning column,
        /// and otherwise the change of that column, which a sequence it
        /// owns cannot precede. When an extension is created, every
        /// object of every schema waits for it, and it waits for its
        /// schema: every schema's statements come first, then the
        /// extensions', then the members'.
        fn expected(world: &World, from_base: bool, counts: &mut Counts) -> String {
            let mut heads = String::new();
            let mut bodies = Vec::new();
            for schema in &world.schemas {
                let mut head = String::new();
                let mut body = String::new();
                let schema_held = from_base && schema.schema.in_base;
                take(&mut head, counts, &schema.schema.statements, schema_held);
                let column_held = |table: usize, column: usize| {
                    let table = &schema.tables[table];
                    schema_held && table.table.in_base && table.columns[column].in_base
                };
                for sequence in &schema.sequences {
                    let held = schema_held && sequence.sequence.in_base;
                    take(&mut body, counts, &sequence.sequence.statements, held);
                    if let Some((table, column)) = sequence.owner
                        && column_held(table, column)
                    {
                        take(&mut body, counts, &sequence.closing, held);
                    }
                }
                for enum_type in &schema.enums {
                    take(
                        &mut body,
                        counts,
                        &enum_type.statements,
                        schema_held && enum_type.in_base,
                    );
                }
                for domain in &schema.domains {
                    take(
                        &mut body,
                        counts,
                        &domain.statements,
                        schema_held && domain.in_base,
                    );
                }
                for composite in &schema.composites {
                    take(
                        &mut body,
                        counts,
                        &composite.statements,
                        schema_held && composite.in_base,
                    );
                }
                for (table_at, table) in schema.tables.iter().enumerate() {
                    let table_held = schema_held && table.table.in_base;
                    take(&mut body, counts, &table.table.statements, table_held);
                    for (column_at, column) in table.columns.iter().enumerate() {
                        // Added only to a table the base holds; a created
                        // table lists it.
                        let added = table_held && !column.in_base;
                        take(&mut body, counts, &column.statements, !added);
                        for sequence in &schema.sequences {
                            let held = schema_held && sequence.sequence.in_base;
                            if sequence.owner == Some((table_at, column_at))
                                && !column_held(table_at, column_at)
                                && !held
                            {
                                counts.deferred_owners += 1;
                                take(&mut body, counts, &sequence.closing, false);
                            }
                        }
                    }
                    for constraint in &table.constraints {
                        take(
                            &mut body,
                            counts,
                            &constraint.statements,
                            table_held && constraint.in_base,
                        );
                    }
                    for index in &table.indexes {
                        take(
                            &mut body,
                            counts,
                            &index.statements,
                            table_held && index.in_base,
                        );
                    }
                    for trigger in &table.triggers {
                        take(
                            &mut body,
                            counts,
                            &trigger.statements,
                            table_held && trigger.in_base,
                        );
                    }
                    for policy in &table.policies {
                        take(
                            &mut body,
                            counts,
                            &policy.statements,
                            table_held && policy.in_base,
                        );
                    }
                }
                for view in &schema.views {
                    take(
                        &mut body,
                        counts,
                        &view.statements,
                        schema_held && view.in_base,
                    );
                }
                for view in &schema.materialized_views {
                    take(
                        &mut body,
                        counts,
                        &view.statements,
                        schema_held && view.in_base,
                    );
                }
                for function in &schema.functions {
                    take(
                        &mut body,
                        counts,
                        &function.statements,
                        schema_held && function.in_base,
                    );
                }
                for procedure in &schema.procedures {
                    take(
                        &mut body,
                        counts,
                        &procedure.statements,
                        schema_held && procedure.in_base,
                    );
                }
                heads.push_str(&head);
                bodies.push((head, body));
            }
            let mut extensions = String::new();
            for extension in &world.extensions {
                let held = from_base && extension.in_base;
                take(&mut extensions, counts, &extension.statements, held);
            }
            if extensions.is_empty() {
                bodies
                    .into_iter()
                    .map(|(head, body)| head + &body)
                    .collect()
            } else {
                let members: String = bodies.into_iter().map(|(_, body)| body).collect();
                heads + &extensions + &members
            }
        }

        /// The script of the ordered change set from `base` to `target`,
        /// extensions included.
        fn script_of(
            base: &[SchemaModel],
            base_extensions: &[Extension],
            target: &[SchemaModel],
            target_extensions: &[Extension],
        ) -> String {
            let changes = diff(base, base_extensions, target, target_extensions);
            let ordered = order(changes, base, base_extensions, target, target_extensions);
            emit(
                &ordered.unwrap(),
                base,
                base_extensions,
                target,
                target_extensions,
            )
        }

        #[test]
        fn every_script_is_the_statements_the_generator_spelled() {
            let mut rng = Rng(TestRng::deterministic_rng(RngAlgorithm::ChaCha));
            let mut counts = Counts::default();
            for _ in 0..CASES {
                let world = generate(&mut rng, &mut counts);
                let target: Vec<SchemaModel> = world
                    .schemas
                    .iter()
                    .map(|s| s.schema.entity.clone())
                    .collect();
                let target_extensions: Vec<Extension> =
                    world.extensions.iter().map(|e| e.entity.clone()).collect();
                for schema in &world.schemas {
                    counts.schemas += 1;
                    counts.in_base += usize::from(schema.schema.in_base);
                    for table in &schema.tables {
                        counts.tables += 1;
                        counts.columns += table.columns.len();
                    }
                }
                let full = expected(&world, false, &mut counts);
                assert_eq!(script_of(&[], &[], &target, &target_extensions), full);
                let (base, base_extensions) = base_model(&world);
                let partial = expected(&world, true, &mut counts);
                assert_eq!(
                    script_of(&base, &base_extensions, &target, &target_extensions),
                    partial
                );
            }
            println!(
                "cases {CASES}: {} views, {} materialized views, {} functions ({} overloads, \
                 {} returning a table), {} procedures, {} SQL-standard bodies, {} settings, \
                 {} triggers ({} constraint triggers, {} firing modeled functions)",
                counts.views,
                counts.materialized_views,
                counts.functions,
                counts.overloads,
                counts.table_functions,
                counts.procedures,
                counts.standard_bodies,
                counts.settings,
                counts.triggers,
                counts.constraint_triggers,
                counts.modeled_trigger_functions,
            );
            println!(
                "cases {CASES}: {} schemas ({} held by the base), {} tables, {} columns, \
                 {} identities with options and {} without; {} primary keys, {} unique, \
                 {} foreign keys ({} to modeled tables, {} to external ones, {} with SET \
                 columns), {} checks, {} exclusions, {} indexes, {} key elements drawn; \
                 {} statements checked",
                counts.schemas,
                counts.in_base,
                counts.tables,
                counts.columns,
                counts.identities_with_options,
                counts.identities_without_options,
                counts.primary_keys,
                counts.uniques,
                counts.foreign_keys,
                counts.modeled_references,
                counts.external_references,
                counts.set_columns,
                counts.checks,
                counts.exclusions,
                counts.indexes,
                counts.elements,
                counts.statements,
            );
            println!(
                "cases {CASES}: {} columns listed by a table create; {} sequences ({} owned, \
                 {} owned past their column), {} enums, {} domains ({} checks not yet valid), \
                 {} composites, {} policies, {} extensions, {} partitioned tables, {} partitions, \
                 {} cloned triggers left out, {} partition columns listed with their own \
                 options, {} partition defaults dropped",
                counts.listed_columns,
                counts.sequences,
                counts.owned_sequences,
                counts.deferred_owners,
                counts.enums,
                counts.domains,
                counts.pending_checks,
                counts.composites,
                counts.policies,
                counts.extensions,
                counts.partitioned,
                counts.partitions,
                counts.cloned_triggers,
                counts.partition_column_options,
                counts.dropped_defaults,
            );
            assert!(counts.identities_with_options > 0 && counts.identities_without_options > 0);
            for count in [
                counts.listed_columns,
                counts.sequences,
                counts.owned_sequences,
                counts.deferred_owners,
                counts.enums,
                counts.domains,
                counts.pending_checks,
                counts.composites,
                counts.policies,
                counts.extensions,
                counts.partitioned,
                counts.partitions,
                counts.cloned_triggers,
                counts.partition_column_options,
                counts.dropped_defaults,
                counts.primary_keys,
                counts.uniques,
                counts.modeled_references,
                counts.external_references,
                counts.set_columns,
                counts.checks,
                counts.exclusions,
                counts.indexes,
                counts.views,
                counts.materialized_views,
                counts.functions,
                counts.overloads,
                counts.table_functions,
                counts.procedures,
                counts.standard_bodies,
                counts.settings,
                counts.triggers,
                counts.constraint_triggers,
                counts.modeled_trigger_functions,
            ] {
                assert!(count > 0);
            }
        }
    }
}
