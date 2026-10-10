//! Change-set types and pairwise [`diff`] of every FR-002 entity type:
//! schemas, sequences, enums, domains, composites, tables (partitions and
//! row security included), columns, constraints, indexes, triggers, RLS
//! policies, views, materialized views, functions, procedures, and
//! extensions (`specs/ddl-generation/tasks.md` tasks 2–5), with
//! rename-vs-drop+add identity handling (task 6) and order-free list
//! comparison (task 7).
//!
//! [`EntityIdentity`] is the C4 identity carriage FR-007 later reuses:
//! C4 addressing (`schema` + `kind` + `name`, as [`ObjectName`]) plus the
//! model's stable [`EntityId`] (OID-anchored survivors) and the same
//! parent-table context [`crate::editing::EntityRef`] already requires
//! for table-scoped kinds. Addressing rules are reused from
//! [`EntityRef`] — this type does not mint a second `EntityKind`.
//!
//! [`diff`] pairs entities by qualified name — plus the input argument
//! types for an overloadable routine — never by [`EntityId`]: a fresh
//! introspection mints OID-derived ids while the model holds
//! editor-minted ones, so an id key would turn an identical database into
//! drop+create. Only after pairing does an [`EntityId`] take part: an
//! entity left unpaired on both sides of one owner under one id is
//! reconciled into one Alter with a [`WarningKind::IdentityReconciled`]
//! warning, whatever still looks like a rename stays a Drop plus a Create
//! with a [`WarningKind::DropAddAmbiguity`] warning, and an id dropped
//! under one owner and created under another warns
//! [`WarningKind::IdentityMoved`] (spec.md's ambiguous-identity exception;
//! [`diff`], Renames and Moves).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::order::DeferredClosing;
use crate::editing::{EntityKind, EntityRef, EntityRefError, input_argument_types};
use crate::model::{
    Column, CompositeType, Constraint, ConstraintKind, DeleteAction, DomainType, EntityId,
    EnumType, Extension, Function, Index, MaterializedView, ObjectName, PartitionMembership,
    Partitioning, Procedure, Reference, RlsPolicy, SchemaModel, Sequence, Table, Trigger, View,
};

/// One create / alter / drop in a [`ChangeSet`] (C4 `ChangeOp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeOp {
    Create,
    Alter,
    Drop,
}

/// Addressing plus stable merge identity for one change (C4 `EntityIdentity`).
///
/// Field-level shape is the C4 inference-log refinement: schema + kind +
/// name from PostgreSQL addressing, [`EntityId`] so live-sync can match
/// OID-anchored survivors, and `parent_table` so a table-scoped kind
/// cannot look schema-scoped (`orders.id`). [`EntityKind::Schema`] uses
/// the same identifier for schema and name
/// ([`EntityIdentity::for_schema`]). [`EntityKind::Extension`] takes the
/// install schema as its addressing schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityIdentity {
    id: EntityId,
    addressing: EntityRef,
}

impl EntityIdentity {
    /// Schema-scoped or database-scoped identity. Rejects a table-scoped
    /// [`EntityKind`] — use [`EntityIdentity::with_parent_table`]. Rejects
    /// [`EntityKind::Schema`] — use [`EntityIdentity::for_schema`].
    pub fn new(
        id: EntityId,
        schema: ObjectName,
        name: ObjectName,
        kind: EntityKind,
    ) -> Result<Self, EntityRefError> {
        Ok(Self {
            id,
            addressing: EntityRef::new(schema, name, kind)?,
        })
    }

    /// Table-scoped identity. Rejects a kind that is not table-scoped —
    /// use [`EntityIdentity::new`].
    pub fn with_parent_table(
        id: EntityId,
        schema: ObjectName,
        parent_table: ObjectName,
        name: ObjectName,
        kind: EntityKind,
    ) -> Result<Self, EntityRefError> {
        Ok(Self {
            id,
            addressing: EntityRef::with_parent_table(schema, parent_table, name, kind)?,
        })
    }

    /// A schema as its own identity — `schema` and `name` are the same
    /// identifier because the entity *is* the schema.
    pub fn for_schema(id: EntityId, name: ObjectName) -> Self {
        Self {
            id,
            addressing: EntityRef::for_schema(name),
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn schema(&self) -> &ObjectName {
        self.addressing.schema()
    }

    pub fn name(&self) -> &ObjectName {
        self.addressing.name()
    }

    pub fn kind(&self) -> EntityKind {
        self.addressing.kind()
    }

    pub fn parent_table(&self) -> Option<&ObjectName> {
        self.addressing.parent_table()
    }
}

/// One typed operation against a named entity (C4 `Change`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    identity: EntityIdentity,
    op: ChangeOp,
    reconciled_from: Option<EntityIdentity>,
}

impl Change {
    pub fn new(identity: EntityIdentity, op: ChangeOp) -> Self {
        Self {
            identity,
            op,
            reconciled_from: None,
        }
    }

    /// The [`ChangeOp::Alter`] of an entity reconciled by [`EntityId`]
    /// ([`diff`], Renames).
    fn reconciled(identity: EntityIdentity, base: EntityIdentity) -> Self {
        Self {
            identity,
            op: ChangeOp::Alter,
            reconciled_from: Some(base),
        }
    }

    pub fn identity(&self) -> &EntityIdentity {
        &self.identity
    }

    pub fn op(&self) -> ChangeOp {
        self.op
    }

    /// The base identity of an entity whose pairing key changed while its
    /// [`EntityId`] stayed — a rename, or an overloadable routine's new
    /// input argument types — so that one Alter both addresses the target
    /// ([`Change::identity`]) and names what it was ([`diff`], Renames).
    /// `None` for every other change.
    pub fn reconciled_from(&self) -> Option<&EntityIdentity> {
        self.reconciled_from.as_ref()
    }
}

/// What a [`Warning`] reports (C4 `WarningKind`): the diff's identity
/// caveats, a scope's notices, and the script's own caveats, which
/// [`super::assemble`](fn@super::assemble) adds — a state the script cannot
/// express, a statement PostgreSQL 14–17 refuse or may refuse, and what a
/// statement destroys. Each subject is the identity of the change whose
/// statements the caveat is about, unless its variant names another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningKind {
    /// The subject is a prerequisite of a change a generation scope keeps,
    /// left out by that scope: not emitted, and assumed to exist as the
    /// model holds it (spec.md, Generation scopes and entry points;
    /// [`super::filter_selection`](fn@super::filter_selection)).
    AssumedToExist,
    /// The subject is dropped while its owner gains an entity of the same
    /// kind whose identity the diff could not establish as the subject's:
    /// possibly a rename, emitted as a drop plus an add (spec.md, Diff
    /// computation and DDL emission).
    DropAddAmbiguity,
    /// The subject — a reconciled Alter's target identity — was paired
    /// with a differently keyed base entity only because both carry one
    /// [`EntityId`]. An id match is a rename candidate, not proof: the
    /// model names no source database, so two databases' ids may coincide
    /// ([`diff`], Renames).
    IdentityReconciled,
    /// The subject is dropped while an entity carrying its [`EntityId`] is
    /// created under another owner: possibly the same object moved (such
    /// as `ALTER TABLE … SET SCHEMA`, which keeps its OID), emitted as a
    /// drop plus a create and never reconciled ([`diff`], Moves).
    IdentityMoved,
    /// The subject's statement uses a form PostgreSQL 15 introduced, which
    /// PostgreSQL 14 rejects: an unlogged sequence, a sequence's `SET
    /// LOGGED` or `SET UNLOGGED`, `NULLS NOT DISTINCT` on a unique key or
    /// index, a foreign key's `ON DELETE SET NULL` or `SET DEFAULT` column
    /// list, or a view's `security_invoker`.
    RequiresPostgres15,
    /// The subject, a foreign key, states `MATCH PARTIAL`, which
    /// PostgreSQL 14–17 reject as not yet implemented.
    MatchPartial,
    /// The subject, a `NOT VALID` foreign key, is added to a partitioned
    /// table, which PostgreSQL 14–17 refuse.
    NotValidForeignKeyOnPartitionedTable,
    /// The subject, a sequence, is owned by a column of a table in another
    /// schema than its own, which PostgreSQL refuses.
    OwnedByAcrossSchemas,
    /// The subject, a `c` function or procedure, is stated with its link
    /// symbol alone: the model holds no library, so the statement fails.
    RoutineWithoutLibrary,
    /// The subject, a procedure, holds a `table`-mode argument, which no
    /// procedure statement can state, so it is left out.
    ProcedureTableArgumentDropped,
    /// The subject, a trigger, lists `UPDATE OF` columns while its events
    /// hold no `UPDATE`, so the columns are left out, or lists none, which
    /// PostgreSQL rejects.
    TriggerColumnsWithoutUpdate,
    /// The subject, a trigger of a table, fires `INSTEAD OF`, which
    /// PostgreSQL allows only on a view.
    InsteadOfTriggerOnTable,
    /// The subject, a `sql` function or procedure, holds a SQL-standard
    /// body not spelled as introspection reads one (`BEGIN ATOMIC …` or
    /// `RETURN …`), so it is quoted as a string body, which PostgreSQL
    /// rejects.
    SqlBodySpelling,
    /// The subject's statement writes an expression, query, or body whose
    /// last line holds `--`: a line comment there would swallow the rest of
    /// the statement.
    TextEndsInLineComment,
    /// The subject, a function, holds an estimated cost that is not a
    /// positive finite number, which PostgreSQL rejects.
    InvalidRoutineCost,
    /// The subject's alter has no in-place form and drops the entity, then
    /// creates it again, without `CASCADE`: it fails where another object
    /// depends on the entity, and the entity's data and grants are lost. A
    /// rebuilt primary key, unique constraint, or unique index also drops
    /// and adds back the foreign keys standing on it, which may be on other
    /// tables and are added back under lock.
    Rebuild,
    /// The subject, a column, changes its type in place without `USING`:
    /// it fails where the old type has no implicit or assignment cast to
    /// the new one, or where a default it keeps has no assignment cast.
    ColumnRetyped,
    /// The subject, a column, changes its type in place while a view or
    /// materialized view that reads its table stands, which PostgreSQL
    /// refuses.
    ColumnRetypedUnderView,
    /// The subject, a column of a table that exists, becomes `NOT NULL`, or
    /// is added `NOT NULL` with no default: it fails where a row holds or
    /// would hold a null, which the model cannot see.
    NotNullOnExistingRows,
    /// The subject, a sequence or an identity column, raises its minimum or
    /// lowers its maximum: it fails where the sequence's current value,
    /// which the model does not hold, falls outside.
    SequenceBoundsAgainstCurrentValue,
    /// The subject, an enum, gains labels by `ADD VALUE`: within one
    /// transaction PostgreSQL refuses to use a label before it commits.
    EnumValueAdded,
    /// The subject, an enum, domain, or composite, is rebuilt or has an
    /// attribute retyped while a column of a table the change set keeps
    /// uses it, which PostgreSQL refuses.
    TypeInUse,
    /// The subject, a column of a partitioned table, drops `NOT NULL`,
    /// which also drops it from a partition whose column the model keeps
    /// `NOT NULL`. Only the table's own partitions are read: where an
    /// intermediate partitioned child drops `NOT NULL` with the root and a
    /// partition of that child keeps it, the warning lands on the
    /// intermediate child's column, not the root's.
    PartitionNotNullDropped,
    /// The subject, a table, changes its partition strategy or key, or
    /// becomes or stops being partitioned, which has no statement: the
    /// table stays as it was (`docs/decisions.md`,
    /// `partitioning-change-not-rebuilt`). A key entry that is a lone
    /// identifier is compared as the column it names, renamed, PostgreSQL
    /// carrying the key across `RENAME COLUMN`; an expression entry cannot
    /// be mapped, the core holding no SQL parser, so renaming a column an
    /// expression entry reads is warned as a change.
    PartitioningChanged,
    /// The subject, a table that exists, ends with its columns in another
    /// order than the model's: a column is added only at the end, and none
    /// moves.
    ColumnOrderDiffers,
    /// The subject, a generated column added to a table that exists, comes
    /// before another column added with it: if its expression reads that
    /// column, no form adds both (`docs/decisions.md`,
    /// `generated-column-forward-reference`).
    GeneratedColumnBeforeAddedColumn,
    /// The subject, an identity column, has a sequence typed unlike the
    /// column, so its start, increment, bounds, cache, and cycle flag are
    /// not stated.
    IdentityOptionsUnstated,
    /// The subject, an identity column, has a sequence whose persistence
    /// differs from its table's, which no statement states.
    IdentityPersistenceUnstated,
    /// The subject's statement names a collation, operator class, or
    /// exclusion operator by bare name, which resolves through the
    /// session's `search_path`.
    ResolvedThroughSearchPath,
    /// The subject, an extension, is created with others in an order the
    /// model does not hold, so one that requires another may come first.
    ExtensionOrderUnmodeled,
    /// The subject, a view in a cycle, opens with placeholder columns typed
    /// without collation, so PostgreSQL 15+ refuse its next statement
    /// where a real column has another collation (`docs/decisions.md`,
    /// `deferred-view-column-collation`).
    DeferredViewCollation,
    /// The subject, a check, index, or row trigger of a partition whose
    /// parent the model does not hold, is stated although the partition
    /// may take it from its parent, and then fails (`docs/decisions.md`,
    /// `partition-inherited-items-introspected`).
    PartitionParentOutsideModel,
    /// The subject, a partition's index alike one of its parent's, emits
    /// nothing, and PostgreSQL clones the parent's under a generated name
    /// other than the subject's (`docs/decisions.md`,
    /// `partition-inherited-items-introspected`). The generated name is
    /// known by its shape only, `<partition>_<anything>_idx` or
    /// `<partition>_<anything>_idx<N>`: its middle comes from the parent
    /// index's own attribute names, which the model does not hold, so a
    /// subject of that shape is not warned.
    PartitionIndexRenamed,
    /// The subject, a partition's clone of its parent's row trigger, emits
    /// nothing, so its own comment and disabled state are lost.
    ClonedTriggerStateLost,
    /// The subject, a partitioned table, has an empty key, a blank key
    /// entry, or a key entry naming a column it lacks, which PostgreSQL
    /// rejects.
    PartitionKeyInvalid,
}

/// One caveat about one entity (C4 `Warning`). It carries no text: the
/// domain core emits typed codes and the UI maps each to a message
/// (`specs/i18n/spec.md`, Core error mapping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    kind: WarningKind,
    subject: EntityIdentity,
}

impl Warning {
    pub fn new(kind: WarningKind, subject: EntityIdentity) -> Self {
        Self { kind, subject }
    }

    pub fn kind(&self) -> WarningKind {
        self.kind
    }

    pub fn subject(&self) -> &EntityIdentity {
        &self.subject
    }
}

/// Pairwise-diff result consumed later by emission and by FR-007
/// (C4 `ChangeSet`), with the warnings the diff itself raises and, once
/// [`super::order`](fn@super::order) has run, its deferred closing
/// statements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    changes: Vec<Change>,
    warnings: Vec<Warning>,
    deferred_closings: Vec<DeferredClosing>,
}

impl ChangeSet {
    pub fn new(changes: Vec<Change>) -> Self {
        Self {
            changes,
            warnings: Vec::new(),
            deferred_closings: Vec::new(),
        }
    }

    pub fn empty() -> Self {
        Self::new(Vec::new())
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Reconciliation and drop+add warnings in [`diff`]'s change order of
    /// their subjects, then the [`WarningKind::IdentityMoved`] ones in that
    /// change order ([`diff`], Renames and Moves). [`super::order`](fn@super::order) keeps
    /// them as they are.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// The changes [`super::order`](fn@super::order) emits as two
    /// statements, in the order their closings run; empty for a [`diff`]
    /// result and wherever no cycle needed breaking.
    pub fn deferred_closings(&self) -> &[DeferredClosing] {
        &self.deferred_closings
    }

    /// No change. Every [`diff`] warning accompanies a change, so a change
    /// set with no change has none.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// The same changes and warnings, the changes taken in `positions`, a
    /// permutation of their indexes, with `deferred_closings` indexing the
    /// reordered changes ([`super::order`](fn@super::order)).
    pub(super) fn reordered(
        self,
        positions: &[usize],
        deferred_closings: Vec<DeferredClosing>,
    ) -> Self {
        let mut slots: Vec<Option<Change>> = self.changes.into_iter().map(Some).collect();
        let changes = positions
            .iter()
            .map(|&position| {
                slots[position]
                    .take()
                    .expect("positions is a permutation, so each change is taken once")
            })
            .collect();
        Self {
            changes,
            warnings: self.warnings,
            deferred_closings,
        }
    }

    /// The changes whose `keep` entry is set, in their order, with the
    /// warnings whose subject one of them carries as its identity
    /// ([`super::filter_selection`](fn@super::filter_selection)). It holds
    /// no deferred closing: it is taken before [`super::order`](fn@super::order).
    pub(super) fn retained(self, keep: &[bool]) -> Self {
        let changes: Vec<Change> = self
            .changes
            .into_iter()
            .zip(keep)
            .filter_map(|(change, &kept)| kept.then_some(change))
            .collect();
        let warnings = self
            .warnings
            .into_iter()
            .filter(|warning| {
                changes
                    .iter()
                    .any(|change| change.identity == warning.subject)
            })
            .collect();
        Self {
            changes,
            warnings,
            deferred_closings: Vec::new(),
        }
    }

    fn push(&mut self, change: Change) {
        self.changes.push(change);
    }

    /// A reconciled Alter, never silent: its
    /// [`WarningKind::IdentityReconciled`] warning names the target.
    fn push_reconciled(&mut self, target: EntityIdentity, base: EntityIdentity) {
        self.warnings.push(Warning::new(
            WarningKind::IdentityReconciled,
            target.clone(),
        ));
        self.changes.push(Change::reconciled(target, base));
    }

    fn push_drop_add_ambiguity(&mut self, subject: EntityIdentity) {
        self.warnings
            .push(Warning::new(WarningKind::DropAddAmbiguity, subject));
    }

    /// One [`WarningKind::IdentityMoved`] warning per Drop whose
    /// [`EntityId`] a Create under another owner carries, in change order.
    fn push_identity_moves(&mut self) {
        let mut created: HashMap<&EntityId, Vec<Owner<'_>>> = HashMap::new();
        for change in self.changes.iter().filter(|c| c.op == ChangeOp::Create) {
            created
                .entry(change.identity.id())
                .or_default()
                .push(owner(&change.identity));
        }
        let moved: Vec<EntityIdentity> = self
            .changes
            .iter()
            .filter(|change| change.op == ChangeOp::Drop)
            .filter(|change| {
                let dropped_owner = owner(&change.identity);
                created
                    .get(change.identity.id())
                    .is_some_and(|owners| owners.iter().any(|o| *o != dropped_owner))
            })
            .map(|change| change.identity.clone())
            .collect();
        self.warnings.extend(
            moved
                .into_iter()
                .map(|subject| Warning::new(WarningKind::IdentityMoved, subject)),
        );
    }
}

/// The owner an identity addresses: the database for a schema or an
/// extension, else its schema and, for a table-scoped kind, its table or
/// materialized view.
type Owner<'a> = Option<(&'a ObjectName, Option<&'a ObjectName>)>;

fn owner(identity: &EntityIdentity) -> Owner<'_> {
    match identity.kind() {
        EntityKind::Schema | EntityKind::Extension => None,
        _ => Some((identity.schema(), identity.parent_table())),
    }
}

/// Pairwise comparison of two models. Full generation is
/// `diff(empty, model)`; a diff script is `diff(introspected, model)`.
///
/// Input contract for expression text: introspected and imported models
/// hold each field exactly as the catalog read records it — the
/// `pg_get_*` deparse for the expressions read that way, a domain
/// default's stored `typdefault` text, and `format_type` for `dataType`
/// (ADR-008; `docs/reference/model-files.md`, `dataType` convention), so
/// two states the server records alike compare equal. Expression text a user
/// edited is stored as typed and compared as stored: a spelling the server
/// would deparse differently is an Alter. That is a documented limit, not
/// a normalization this function performs (`docs/decisions.md`,
/// `edited-expression-text-compared-as-stored`).
///
/// Schemas pair by name, and extensions by name across the database
/// (`pg_extension_name_index` on `extname`: an extension is
/// database-scoped, `docs/reference/model-files.md`, Extension);
/// sequences, enums, domains, composites, tables, views, and materialized
/// views by name within the paired schema; functions and procedures by
/// name plus input argument types within the paired schema; columns,
/// constraints, indexes, triggers, and RLS policies by name within the
/// paired table, and a materialized view's indexes by name within the
/// paired materialized view. [`EntityId`] never takes part in pairing or in attribute
/// comparison; it only reconciles what pairing leaves unpaired (Renames
/// below). An Alter carries the target's identity, a Drop the base's; for
/// an overloaded routine, the id is what resolves the identity to one
/// family member in that side's model.
///
/// Renames: an owner — the database for schemas, a paired schema for one
/// kind of its members, a paired table or materialized view for one kind
/// of its members — may hold a base entity and a target entity that
/// pairing left unpaired yet that carry the same [`EntityId`], one that
/// names exactly one of the owner's base siblings of that kind and exactly
/// one of its target siblings. That id match is treated as a rename
/// candidate, never as proof: introspection mints OID-anchored ids
/// (`tbl_<oid>`, `col_<table oid>_<attnum>`, …) and an OID survives
/// `ALTER … RENAME`, and editing keeps an entity's id across a rename, so
/// a renamed entity usually keeps the id the other side holds — yet the
/// model names no source database (`docs/reference/model-files.md`, No
/// connection reference), so a model diffed against another database may
/// share ids with unrelated objects. The pair is one [`ChangeOp::Alter`]
/// at the target's place, carrying the target identity and the base one
/// as [`Change::reconciled_from`], and always a
/// [`WarningKind::IdentityReconciled`] warning on the target identity
/// (spec.md: nothing silently); its members pair as a matched entity's
/// do: a rename with changed attributes is that one Alter. A
/// function or procedure whose input argument types change under a kept
/// id reconciles the same way; that PostgreSQL cannot change a signature
/// in place is the statement form's concern (task 14). Within a
/// reconciled owner every member change addresses the owner by its target
/// name, a member's Drop and `reconciled_from` included: the owner's
/// rename is its own change. Each kind reconciles only within its own
/// kind, so a kind change stays a Drop plus a Create. A schema's id is
/// minted from its name (`sch_<name>`), so a schema renamed in the
/// database is never reconciled, while one renamed in the model keeps its
/// id and is. An editor-created entity carries a draft id
/// (`tbl_draft_<n>`, …) that no OID-derived id equals, but a draft schema
/// id `sch_draft_<n>` equals the name-derived id of a database schema
/// named `draft_<n>`, and is then reconciled — with its warning — like
/// any id match. Extensions are never reconciled: PostgreSQL has no
/// rename for an extension (`ALTER EXTENSION` offers no `RENAME TO`), so
/// another name is another extension.
///
/// Moves: reconciliation stays within one owner. A Drop and a Create
/// anywhere in the change set that carry one [`EntityId`] under different
/// owners — a table moved to another schema keeps its OID — stay a Drop
/// plus a Create, and each such Drop's identity becomes a
/// [`WarningKind::IdentityMoved`] warning, after every other warning, in
/// change order. The owner is the database for a schema or an extension,
/// else the schema and, for a table-scoped kind, the table or
/// materialized view, each by the name the change addresses; a moved
/// owner's members therefore warn too.
///
/// Drop+add ambiguity: what reconciliation leaves stays a Drop plus a
/// Create. When an owner both loses and gains an entity of one kind, each
/// such Drop's base identity becomes a [`WarningKind::DropAddAmbiguity`]
/// warning (spec.md: "emitted as drop+add with an explicit warning"),
/// in change order; the dropped side is the subject, the one whose state
/// a drop+add destroys. A member of a created or dropped owner is never a
/// subject, its owner having no counterpart, and neither is an extension.
///
/// Routine key: PostgreSQL 14–17 identify a function or procedure by
/// `(proname, proargtypes, pronamespace)` (`pg_proc_proname_args_nsp_index`),
/// and `proargtypes` holds the input arguments only — IN, INOUT, and
/// VARIADIC, never OUT or `RETURNS TABLE` columns. The key is the name
/// plus those input types in order, the same projection model validation
/// checks routine uniqueness with (`editing::validation::uniqueness`). So an overload
/// family's members pair one-to-one, a member whose input types change is
/// a Drop plus a Create and never an Alter of a sibling, and a change to
/// an OUT argument, an argument name or default, or IN to INOUT over the
/// same type is an Alter of the one member.
///
/// Kind changes: functions and procedures share that one `pg_proc` key.
/// Each schema also holds two overlapping name spaces: `pg_class`'s
/// `(relname, relnamespace)` (`pg_class_relname_nsp_index`) holds tables
/// (partitioned included), views, materialized views, sequences,
/// composites, and indexes; `pg_type`'s `(typname, typnamespace)`
/// (`pg_type_typname_nsp_index`) holds the row types of tables, views,
/// materialized views, and composites, plus enums and domains. A sequence
/// has no `pg_type` row on PostgreSQL 14+ (`reltype = 0`). So a sequence
/// collides with a table, view, materialized view, or composite but not
/// with an enum or domain, and a table, view, materialized view, or
/// composite collides with every one of those kinds. Each kind still
/// pairs only against its own kind: a function that becomes a procedure,
/// a table that becomes a view or a sequence, or an enum that becomes a
/// domain, is a Drop of the old kind plus a Create of the new, the
/// name-key ruling applied per kind. [`super::order`](fn@super::order) puts that Drop
/// before the Create wherever the two kinds share a name space; a
/// sequence becoming an enum or domain or the reverse shares none, and
/// either order is harmless.
///
/// Partitions: a partition is a [`Table`] in its schema's `tables`
/// (`docs/reference/model-files.md`, Table), so it pairs and is created
/// or dropped as a table, with [`EntityKind::Table`] in its identity; the
/// diff never emits [`EntityKind::Partition`], the editing vocabulary's
/// parent-table address for a partition draft. Its partitioning
/// declaration (strategy, key) and membership (parent, bound, default)
/// are table attributes, as are the row-security flags: attaching,
/// detaching, or re-bounding a partition is an Alter of that table, not
/// a kind change that would drop its data, and a partition whose parent
/// lies in another schema stays addressable.
///
/// Triggers pair within their table. PostgreSQL also accepts triggers on
/// views (`pg_trigger_tgrelid_tgname_index` keys any relation), but the
/// model nests a trigger only under its table
/// (`docs/reference/model-files.md`, Trigger) and a view carries none, so
/// a trigger's `parent_table` is always a table here.
///
/// Name scope: PostgreSQL 14–17 keep constraint names unique per table
/// (the unique catalog index `pg_constraint_conrelid_contypid_conname_index`
/// on `(conrelid, contypid, conname)`, declared in each major's
/// `postgres.bki`) and index names unique per schema (an index is a
/// `pg_class` relation, unique on `(relname, relnamespace)` through
/// `pg_class_relname_nsp_index`); a primary key,
/// unique, or exclusion constraint's name is also its backing index's,
/// so it is schema-unique too. Pairing still keys an index by name within
/// its table: an index cannot change table, so a name found on two
/// different tables is a Drop on the old one plus a Create on the new one
/// whichever scope pairs it, and the table key yields that with no
/// second pass.
///
/// A paired entity whose attributes differ is one [`ChangeOp::Alter`],
/// whatever statement form emission later renders it as (most constraint,
/// index, trigger, view, and routine changes have no in-place `ALTER` in
/// PostgreSQL and are rendered as a replace or a drop plus re-add — task
/// 14's). Definition text (check expressions, predicates, index
/// expressions, view and materialized-view queries, routine bodies,
/// trigger `WHEN` conditions) is compared as stored: the diff never
/// parses or rewrites it (`docs/reference/model-files.md`, `dataType`
/// convention), so its normalization is the input contract above. A
/// view's or materialized view's derived `columns`, a domain's checks,
/// and a composite's attributes carry no identity of their own and
/// compare whole as the owner's attribute; a view's `dependencies`
/// compare by qualified name.
///
/// Order-free lists: a list whose order PostgreSQL gives no meaning
/// compares as a multiset — the same elements, each as many times, in any
/// order — so a database holding it in another order than the model is
/// still identical (spec.md, idempotence). These are a trigger's events
/// (one `tgtype` bitmask) and `UPDATE OF` columns (the trigger fires when
/// any of them is an `UPDATE` target; `tgattr` keeps declaration order), a
/// view's or materialized view's `dependencies` (derived from
/// `pg_depend`), an RLS policy's roles (`polroles` keeps the `TO` order),
/// a domain's checks (one `pg_constraint` row each, tested in
/// alphabetical order by name), a function's or procedure's `SET`
/// clauses (`proconfig` holds one entry per setting), and a foreign key's
/// `ON DELETE SET NULL`/`SET DEFAULT` column list (the columns the action
/// sets; `confdelsetcols` keeps declaration order). Every other list
/// compares in order: columns of a key or an index, `INCLUDE` columns,
/// arguments, trigger arguments, partition keys, view columns, and
/// composite attributes.
/// An enum's labels compare as the stored ordered list: PostgreSQL can
/// only add or rename a label in place, and choosing that form or a
/// replace is task 14's. Every reference — a foreign key's target, a
/// view's dependency, a trigger's function or constraint table, a
/// sequence's `owned_by`, a partition's parent, an extension's install
/// schema — ignores [`Reference::external`], which records the import
/// selection, not database state.
///
/// An extension's identity addresses its install schema
/// ([`EntityIdentity`]); a moved extension's Alter carries the target's.
/// Extension changes follow every schema's changes in the set.
///
/// A created entity emits a [`ChangeOp::Create`] for itself, then one for
/// each member: a table's columns, constraints, indexes, triggers, and
/// RLS policies, a materialized view's indexes. A dropped entity emits an
/// explicit [`ChangeOp::Drop`] for each member, member kinds in the
/// reverse of that kind order (RLS policies first, columns last), then
/// the entity. A created schema creates its sequences, enums, domains,
/// composites, tables, views, materialized views, functions, and
/// procedures in that kind order; a dropped schema drops them kind by
/// kind in the reverse kind order, then itself. Within one kind, items
/// keep their model order on both sides; reversal applies to kinds, not
/// to items. Cross-entity ordering is [`super::order`](fn@super::order)'s.
///
/// Precondition: sibling keys are unique within their parent. Should two
/// siblings share a key, only the last one is compared. Model validation
/// enforces uniqueness on the edit path and PostgreSQL on the introspected
/// side; a loaded project file passes no semantic gate.
pub fn diff(
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> ChangeSet {
    let mut changes = ChangeSet::empty();
    let schemas = reconciled_pairings(
        base_schemas,
        target_schemas,
        SchemaModel::name,
        SchemaModel::id,
    );
    let ambiguous = drop_add_ambiguous(&schemas);
    for pairing in schemas {
        match pairing {
            Pairing::Created(target) => push_schema_create(&mut changes, target),
            Pairing::Matched {
                base,
                target,
                reconciled,
            } => {
                if reconciled {
                    changes.push_reconciled(schema_identity(target), schema_identity(base));
                } else if schema_attrs_differ(base, target) {
                    changes.push(Change::new(schema_identity(target), ChangeOp::Alter));
                }
                diff_schema_contents(&mut changes, base, target);
            }
            Pairing::Dropped(base) => {
                push_schema_drop(&mut changes, base);
                if ambiguous {
                    changes.push_drop_add_ambiguity(schema_identity(base));
                }
            }
        }
    }
    for pairing in pairings(base_extensions, target_extensions, Extension::name) {
        let (extension, op) = match pairing {
            Pairing::Created(target) => (target, ChangeOp::Create),
            Pairing::Matched { base, target, .. } if extension_attrs_differ(base, target) => {
                (target, ChangeOp::Alter)
            }
            Pairing::Matched { .. } => continue,
            Pairing::Dropped(base) => (base, ChangeOp::Drop),
        };
        changes.push(Change::new(extension_identity(extension), op));
    }
    changes.push_identity_moves();
    changes
}

/// Addressed by its install schema ([`EntityIdentity`]), the one
/// [`Reference`] that names a schema itself (`docs/reference/model-files.md`,
/// Extension).
fn extension_identity(extension: &Extension) -> EntityIdentity {
    let install_schema = ObjectName::new(extension.install_schema().qualified_name())
        .expect("a Reference's qualified name is non-blank, so it is a valid ObjectName");
    EntityIdentity::new(
        extension.id().clone(),
        install_schema,
        extension.name().clone(),
        EntityKind::Extension,
    )
    .expect("EntityKind::Extension is database-scoped, so EntityIdentity::new accepts it")
}

/// Every field; the install schema compares by qualified name only, as
/// [`same_targets`] does.
fn extension_attrs_differ(base: &Extension, target: &Extension) -> bool {
    base.version() != target.version()
        || base.relocatable() != target.relocatable()
        || base.install_schema().qualified_name() != target.install_schema().qualified_name()
        || base.comment() != target.comment()
}

/// One outcome of pairing a base sibling list with a target one.
enum Pairing<'a, T> {
    /// A target entity no base entity shares a key with.
    Created(&'a T),
    /// A base entity and the target entity sharing its key — or, when
    /// `reconciled`, its [`EntityId`] ([`reconciled_pairings`]).
    Matched {
        base: &'a T,
        target: &'a T,
        reconciled: bool,
    },
    /// A base entity no target entity shares a key with.
    Dropped(&'a T),
}

/// Pairs `base` with `target` by `key` within an already-paired parent,
/// never by [`EntityId`] or position: every target entity in target
/// order, created or matched, then every unmatched base entity in base
/// order, dropped. Of two base siblings sharing a key, the last is
/// matched ([`diff`]'s precondition).
fn pairings<'a, T, K: Eq + Hash>(
    base: &'a [T],
    target: &'a [T],
    key: impl Fn(&'a T) -> K,
) -> Vec<Pairing<'a, T>> {
    let base_by_key: HashMap<K, &T> = base.iter().map(|item| (key(item), item)).collect();
    let target_keys: HashSet<K> = target.iter().map(&key).collect();
    let mut outcomes: Vec<Pairing<'a, T>> = target
        .iter()
        .map(|item| match base_by_key.get(&key(item)) {
            None => Pairing::Created(item),
            Some(&matched) => Pairing::Matched {
                base: matched,
                target: item,
                reconciled: false,
            },
        })
        .collect();
    outcomes.extend(
        base.iter()
            .filter(|&item| !target_keys.contains(&key(item)))
            .map(Pairing::Dropped),
    );
    outcomes
}

/// [`pairings`], then reconciliation by [`EntityId`] ([`diff`], Renames):
/// a Created entity whose id names exactly one target sibling, and a
/// Dropped entity carrying that id, which names exactly one base sibling,
/// become one reconciled Matched at the Created's place; the Dropped
/// leaves the list. The key stays the pairing; the id only joins what the
/// key left unpaired.
fn reconciled_pairings<'a, T, K: Eq + Hash>(
    base: &'a [T],
    target: &'a [T],
    key: impl Fn(&'a T) -> K,
    id: impl Fn(&'a T) -> &'a EntityId,
) -> Vec<Pairing<'a, T>> {
    let unique_ids = |side: &'a [T]| -> HashSet<&'a EntityId> {
        let mut counts: HashMap<&EntityId, usize> = HashMap::new();
        for item in side {
            *counts.entry(id(item)).or_default() += 1;
        }
        counts
            .into_iter()
            .filter_map(|(entity_id, count)| (count == 1).then_some(entity_id))
            .collect()
    };
    let (base_unique, target_unique) = (unique_ids(base), unique_ids(target));
    let outcomes = pairings(base, target, key);
    let dropped: HashMap<&EntityId, &T> = outcomes
        .iter()
        .filter_map(|outcome| match *outcome {
            Pairing::Dropped(item) if base_unique.contains(id(item)) => Some((id(item), item)),
            _ => None,
        })
        .collect();
    let reconciled: HashMap<&EntityId, &T> = outcomes
        .iter()
        .filter_map(|outcome| match *outcome {
            Pairing::Created(item) if target_unique.contains(id(item)) => dropped
                .get(id(item))
                .map(|&base_item| (id(item), base_item)),
            _ => None,
        })
        .collect();
    outcomes
        .into_iter()
        .filter_map(|outcome| match outcome {
            Pairing::Created(item) => Some(match reconciled.get(id(item)) {
                Some(&base_item) => Pairing::Matched {
                    base: base_item,
                    target: item,
                    reconciled: true,
                },
                None => Pairing::Created(item),
            }),
            Pairing::Dropped(item) if reconciled.contains_key(id(item)) => None,
            matched => Some(matched),
        })
        .collect()
}

/// Whether one reconciled sibling list creates: each of its Drops is then
/// a possible rename whose identity was not established ([`diff`],
/// Drop+add ambiguity).
fn drop_add_ambiguous<T>(outcomes: &[Pairing<'_, T>]) -> bool {
    outcomes
        .iter()
        .any(|outcome| matches!(outcome, Pairing::Created(_)))
}

/// Qualified names only, as a multiset ([`same_members`]): the one
/// reference list, a view's `dependencies`, is order-free, and
/// [`Reference::external`] records whether the import selection held the
/// target (`docs/reference/model-files.md`, References between entities),
/// not database state.
fn same_targets(base: &[Reference], target: &[Reference]) -> bool {
    let base: Vec<&str> = base.iter().map(Reference::qualified_name).collect();
    let target: Vec<&str> = target.iter().map(Reference::qualified_name).collect();
    same_members(&base, &target)
}

/// Equal as multisets: the same elements, each as many times, in any
/// order — for a list whose order PostgreSQL gives no meaning ([`diff`],
/// Order-free lists).
pub(super) fn same_members<T: PartialEq>(base: &[T], target: &[T]) -> bool {
    let count = |list: &[T], item: &T| list.iter().filter(|other| *other == item).count();
    base.len() == target.len()
        && base
            .iter()
            .all(|item| count(base, item) == count(target, item))
}

fn schema_identity(schema: &SchemaModel) -> EntityIdentity {
    EntityIdentity::for_schema(schema.id().clone(), schema.name().clone())
}

/// A member of a table or materialized view — column, constraint, index,
/// trigger, or RLS policy — as the diff pairs and compares it: by name within its
/// owning relation, never by [`EntityId`]. The owner is the identity's
/// `parent_table`; a materialized view's index takes the materialized
/// view there, as [`crate::editing::EntityDraft::Index`] does.
trait TableMember {
    const KIND: EntityKind;

    fn id(&self) -> &EntityId;

    fn name(&self) -> &ObjectName;

    /// Attributes only: the name is the pairing key and the id never
    /// takes part.
    fn attrs_differ(&self, target: &Self) -> bool;
}

impl TableMember for Column {
    const KIND: EntityKind = EntityKind::Column;

    fn id(&self) -> &EntityId {
        Column::id(self)
    }

    fn name(&self) -> &ObjectName {
        Column::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.data_type() != target.data_type()
            || self.collation() != target.collation()
            || self.not_null() != target.not_null()
            || self.generation_rule() != target.generation_rule()
            || self.comment() != target.comment()
    }
}

impl TableMember for Constraint {
    const KIND: EntityKind = EntityKind::Constraint;

    fn id(&self) -> &EntityId {
        Constraint::id(self)
    }

    fn name(&self) -> &ObjectName {
        Constraint::name(self)
    }

    /// The whole [`ConstraintKind`], a kind change included, except a
    /// foreign key's [`Reference::external`]: that flag records whether
    /// the import selection held the referenced table
    /// (`docs/reference/model-files.md`, References between entities),
    /// not database state, so only the qualified name is compared. A
    /// foreign key's `ON DELETE SET NULL`/`SET DEFAULT` column list is
    /// order-free ([`diff`], Order-free lists).
    fn attrs_differ(&self, target: &Self) -> bool {
        comparable_kind(self.kind()) != comparable_kind(target.kind())
    }
}

impl TableMember for Index {
    const KIND: EntityKind = EntityKind::Index;

    fn id(&self) -> &EntityId {
        Index::id(self)
    }

    fn name(&self) -> &ObjectName {
        Index::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.unique() != target.unique()
            || self.method() != target.method()
            || self.columns() != target.columns()
            || self.include() != target.include()
            || self.nulls_not_distinct() != target.nulls_not_distinct()
            || self.predicate() != target.predicate()
    }
}

impl TableMember for Trigger {
    const KIND: EntityKind = EntityKind::Trigger;

    fn id(&self) -> &EntityId {
        Trigger::id(self)
    }

    fn name(&self) -> &ObjectName {
        Trigger::name(self)
    }

    /// Every field; the trigger function and a constraint trigger's
    /// constraint table compare by qualified name only, as
    /// [`same_targets`] does. The events and the `UPDATE OF` columns are
    /// order-free ([`diff`], Order-free lists); the arguments are not.
    fn attrs_differ(&self, target: &Self) -> bool {
        let same_columns = match (self.columns(), target.columns()) {
            (Some(base), Some(target)) => same_members(base, target),
            (base, target) => base == target,
        };
        self.timing() != target.timing()
            || !same_members(self.events(), target.events())
            || self.level() != target.level()
            || self.function().qualified_name() != target.function().qualified_name()
            || self.arguments() != target.arguments()
            || !same_columns
            || self.when_expression() != target.when_expression()
            || self.old_transition_table_name() != target.old_transition_table_name()
            || self.new_transition_table_name() != target.new_transition_table_name()
            || self.enabled() != target.enabled()
            || self.is_constraint_trigger() != target.is_constraint_trigger()
            || self.deferrable() != target.deferrable()
            || self.initially_deferred() != target.initially_deferred()
            || self.constraint_table().map(Reference::qualified_name)
                != target.constraint_table().map(Reference::qualified_name)
            || self.comment() != target.comment()
    }
}

/// Paired by name within its table, PostgreSQL's own scope
/// (`pg_policy_polrelid_polname_index` on `(polrelid, polname)`). `roles`
/// is order-free ([`diff`], Order-free lists).
impl TableMember for RlsPolicy {
    const KIND: EntityKind = EntityKind::RlsPolicy;

    fn id(&self) -> &EntityId {
        RlsPolicy::id(self)
    }

    fn name(&self) -> &ObjectName {
        RlsPolicy::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.permissive() != target.permissive()
            || self.command() != target.command()
            || !same_members(self.roles(), target.roles())
            || self.using_expression() != target.using_expression()
            || self.with_check_expression() != target.with_check_expression()
            || self.comment() != target.comment()
    }
}

/// The key a schema-scoped entity pairs on within its schema: its name
/// and, for a function or procedure, its input argument types — empty
/// for every other kind.
type PairingKey<'a> = (&'a ObjectName, Vec<&'a str>);

/// A schema-scoped entity — sequence, enum, domain, composite, table,
/// view, materialized view, function, or procedure — as the diff pairs
/// and compares it within its paired schema. Each kind pairs only against
/// its own kind ([`diff`]: a kind change is a Drop plus a Create).
trait SchemaMember {
    /// Never table-scoped and never [`EntityKind::Schema`].
    const KIND: EntityKind;

    fn id(&self) -> &EntityId;

    fn name(&self) -> &ObjectName;

    fn key(&self) -> PairingKey<'_> {
        (self.name(), Vec::new())
    }

    /// Attributes only: the key pairs, the id never takes part, and
    /// nested members belong to [`SchemaMember::diff_members`].
    fn attrs_differ(&self, target: &Self) -> bool;

    /// Pushes `op` (Create or Drop) for every nested member, member kinds
    /// in create order for a Create and in the reverse kind order for a
    /// Drop; items within one kind keep their model order either way.
    fn push_members(&self, _changes: &mut ChangeSet, _schema_name: &ObjectName, _op: ChangeOp) {}

    /// Diffs the nested members of a paired entity.
    fn diff_members(
        _base: &Self,
        _target: &Self,
        _changes: &mut ChangeSet,
        _schema_name: &ObjectName,
    ) {
    }
}

/// A standalone sequence (`docs/reference/model-files.md`, Sequence).
/// A sequence shares `pg_class`'s `(relname, relnamespace)` name space
/// with tables, views, materialized views, and composites, but has no
/// `pg_type` row on PostgreSQL 14+ ([`diff`], kind changes); it pairs
/// only within its own kind. `owned_by` compares by qualified name only, as
/// [`same_targets`] does.
impl SchemaMember for Sequence {
    const KIND: EntityKind = EntityKind::Sequence;

    fn id(&self) -> &EntityId {
        Sequence::id(self)
    }

    fn name(&self) -> &ObjectName {
        Sequence::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.data_type() != target.data_type()
            || self.unlogged() != target.unlogged()
            || self.start_value() != target.start_value()
            || self.increment_by() != target.increment_by()
            || self.min_value() != target.min_value()
            || self.max_value() != target.max_value()
            || self.cache_size() != target.cache_size()
            || self.cycle() != target.cycle()
            || self.owned_by().map(Reference::qualified_name)
                != target.owned_by().map(Reference::qualified_name)
            || self.comment() != target.comment()
    }
}

/// Enums and domains live in `pg_type`'s `(typname, typnamespace)` name
/// space (`pg_type_typname_nsp_index`), which also holds the row types of
/// tables, views, materialized views, and composites ([`diff`], kind
/// changes); like every kind, they pair only within their own kind.
/// The labels compare as the stored ordered list (`enumsortorder`): a
/// reorder, an added label, and a renamed label are each an Alter.
impl SchemaMember for EnumType {
    const KIND: EntityKind = EntityKind::Enum;

    fn id(&self) -> &EntityId {
        EnumType::id(self)
    }

    fn name(&self) -> &ObjectName {
        EnumType::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.values() != target.values() || self.comment() != target.comment()
    }
}

/// A domain's checks carry no identity of their own
/// (`docs/reference/model-files.md`, Domain type: a check's name may be
/// absent), so they compare whole as the domain's attribute, order-free
/// ([`diff`], Order-free lists).
impl SchemaMember for DomainType {
    const KIND: EntityKind = EntityKind::Domain;

    fn id(&self) -> &EntityId {
        DomainType::id(self)
    }

    fn name(&self) -> &ObjectName {
        DomainType::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.base_type() != target.base_type()
            || self.collation() != target.collation()
            || self.not_null() != target.not_null()
            || self.default_expression() != target.default_expression()
            || !same_members(self.check_constraints(), target.check_constraints())
            || self.comment() != target.comment()
    }
}

/// A composite's attributes carry no identity of their own, so they
/// compare whole, in declaration order, as the composite's attribute.
impl SchemaMember for CompositeType {
    const KIND: EntityKind = EntityKind::Composite;

    fn id(&self) -> &EntityId {
        CompositeType::id(self)
    }

    fn name(&self) -> &ObjectName {
        CompositeType::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.attributes() != target.attributes() || self.comment() != target.comment()
    }
}

/// Row security and the partition facets are the table's own attributes
/// (`docs/reference/model-files.md`, Table): a partition is a [`Table`],
/// so attaching, detaching, or re-bounding one is an Alter of that table,
/// never a Drop plus a Create of its data. The partition parent compares
/// by qualified name only, as [`same_targets`] does.
impl SchemaMember for Table {
    const KIND: EntityKind = EntityKind::Table;

    fn id(&self) -> &EntityId {
        Table::id(self)
    }

    fn name(&self) -> &ObjectName {
        Table::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        let (partitioning, target_partitioning) = (self.partitioning(), target.partitioning());
        let (membership, target_membership) =
            (self.partition_membership(), target.partition_membership());
        self.comment() != target.comment()
            || self.unlogged() != target.unlogged()
            || self.row_security().enabled() != target.row_security().enabled()
            || self.row_security().forced() != target.row_security().forced()
            || partitioning.map(Partitioning::strategy)
                != target_partitioning.map(Partitioning::strategy)
            || partitioning.map(Partitioning::key) != target_partitioning.map(Partitioning::key)
            || membership.map(|facet| facet.parent().qualified_name())
                != target_membership.map(|facet| facet.parent().qualified_name())
            || membership.map(PartitionMembership::bound)
                != target_membership.map(PartitionMembership::bound)
            || membership.map(PartitionMembership::is_default)
                != target_membership.map(PartitionMembership::is_default)
    }

    /// Columns, constraints, indexes, triggers, then RLS policies.
    fn push_members(&self, changes: &mut ChangeSet, schema_name: &ObjectName, op: ChangeOp) {
        let parent = self.name();
        if op == ChangeOp::Drop {
            push_table_members(changes, schema_name, parent, self.rls_policies(), op);
            push_table_members(changes, schema_name, parent, self.triggers(), op);
            push_table_members(changes, schema_name, parent, self.indexes(), op);
            push_table_members(changes, schema_name, parent, self.constraints(), op);
            push_table_members(changes, schema_name, parent, self.columns(), op);
        } else {
            push_table_members(changes, schema_name, parent, self.columns(), op);
            push_table_members(changes, schema_name, parent, self.constraints(), op);
            push_table_members(changes, schema_name, parent, self.indexes(), op);
            push_table_members(changes, schema_name, parent, self.triggers(), op);
            push_table_members(changes, schema_name, parent, self.rls_policies(), op);
        }
    }

    fn diff_members(base: &Self, target: &Self, changes: &mut ChangeSet, schema_name: &ObjectName) {
        let parent = target.name();
        diff_table_members(
            changes,
            schema_name,
            parent,
            base.columns(),
            target.columns(),
        );
        diff_table_members(
            changes,
            schema_name,
            parent,
            base.constraints(),
            target.constraints(),
        );
        diff_table_members(
            changes,
            schema_name,
            parent,
            base.indexes(),
            target.indexes(),
        );
        diff_table_members(
            changes,
            schema_name,
            parent,
            base.triggers(),
            target.triggers(),
        );
        diff_table_members(
            changes,
            schema_name,
            parent,
            base.rls_policies(),
            target.rls_policies(),
        );
    }
}

/// A view's derived output `columns` (`docs/reference/model-files.md`,
/// View) carry no identity of their own, so they compare whole — a
/// column comment included — as the view's own attribute, as do its
/// `dependencies` by qualified name ([`same_targets`]).
impl SchemaMember for View {
    const KIND: EntityKind = EntityKind::View;

    fn id(&self) -> &EntityId {
        View::id(self)
    }

    fn name(&self) -> &ObjectName {
        View::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.columns() != target.columns()
            || self.definition() != target.definition()
            || !same_targets(self.dependencies(), target.dependencies())
            || self.check_option() != target.check_option()
            || self.security_barrier() != target.security_barrier()
            || self.security_invoker() != target.security_invoker()
            || self.comment() != target.comment()
    }
}

/// Columns and dependencies compare as a view's do; indexes are nested
/// members with the materialized view as their `parent_table`.
impl SchemaMember for MaterializedView {
    const KIND: EntityKind = EntityKind::MaterializedView;

    fn id(&self) -> &EntityId {
        MaterializedView::id(self)
    }

    fn name(&self) -> &ObjectName {
        MaterializedView::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.columns() != target.columns()
            || self.definition() != target.definition()
            || !same_targets(self.dependencies(), target.dependencies())
            || self.populated() != target.populated()
            || self.comment() != target.comment()
    }

    fn push_members(&self, changes: &mut ChangeSet, schema_name: &ObjectName, op: ChangeOp) {
        push_table_members(changes, schema_name, self.name(), self.indexes(), op);
    }

    fn diff_members(base: &Self, target: &Self, changes: &mut ChangeSet, schema_name: &ObjectName) {
        diff_table_members(
            changes,
            schema_name,
            target.name(),
            base.indexes(),
            target.indexes(),
        );
    }
}

/// Keyed on name plus input argument types: an overload family's members
/// share a name and differ only there. The whole argument list — names,
/// modes, defaults, OUT arguments — is still compared as an attribute, in
/// order; the `SET` clauses are order-free ([`diff`], Order-free lists).
impl SchemaMember for Function {
    const KIND: EntityKind = EntityKind::Function;

    fn id(&self) -> &EntityId {
        Function::id(self)
    }

    fn name(&self) -> &ObjectName {
        Function::name(self)
    }

    fn key(&self) -> PairingKey<'_> {
        (self.name(), input_argument_types(self.arguments()))
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.arguments() != target.arguments()
            || self.return_type() != target.return_type()
            || self.returns_set() != target.returns_set()
            || self.language() != target.language()
            || self.volatility() != target.volatility()
            || self.security() != target.security()
            || !same_members(self.config_parameters(), target.config_parameters())
            || self.strict() != target.strict()
            || self.parallel_safety() != target.parallel_safety()
            || self.leakproof() != target.leakproof()
            || self.estimated_cost() != target.estimated_cost()
            || self.estimated_rows() != target.estimated_rows()
            || self.source_code() != target.source_code()
            || self.comment() != target.comment()
    }
}

/// Keyed as [`Function`] is.
impl SchemaMember for Procedure {
    const KIND: EntityKind = EntityKind::Procedure;

    fn id(&self) -> &EntityId {
        Procedure::id(self)
    }

    fn name(&self) -> &ObjectName {
        Procedure::name(self)
    }

    fn key(&self) -> PairingKey<'_> {
        (self.name(), input_argument_types(self.arguments()))
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.arguments() != target.arguments()
            || self.language() != target.language()
            || self.security() != target.security()
            || !same_members(self.config_parameters(), target.config_parameters())
            || self.source_code() != target.source_code()
            || self.comment() != target.comment()
    }
}

/// `kind` with a foreign key's selection flag cleared and its
/// `ON DELETE SET NULL`/`SET DEFAULT` column list sorted, so that list
/// compares as a multiset ([`Constraint`]'s `attrs_differ`); every other
/// field compares as stored.
pub(super) fn comparable_kind(kind: &ConstraintKind) -> Cow<'_, ConstraintKind> {
    if !matches!(kind, ConstraintKind::ForeignKey { .. }) {
        return Cow::Borrowed(kind);
    }
    let mut comparable = kind.clone();
    if let ConstraintKind::ForeignKey {
        referenced_table,
        on_delete,
        ..
    } = &mut comparable
    {
        *referenced_table = referenced_table.with_external(false);
        if let DeleteAction::SetNull {
            columns: Some(columns),
        }
        | DeleteAction::SetDefault {
            columns: Some(columns),
        } = on_delete
        {
            columns.sort();
        }
    }
    Cow::Owned(comparable)
}

fn member_identity<M: TableMember>(
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    member: &M,
) -> EntityIdentity {
    EntityIdentity::with_parent_table(
        member.id().clone(),
        schema_name.clone(),
        parent_table.clone(),
        member.name().clone(),
        M::KIND,
    )
    .expect("every TableMember kind is table-scoped, so with_parent_table cannot reject it")
}

fn schema_member_identity<M: SchemaMember>(schema_name: &ObjectName, member: &M) -> EntityIdentity {
    EntityIdentity::new(
        member.id().clone(),
        schema_name.clone(),
        member.name().clone(),
        M::KIND,
    )
    .expect("no SchemaMember kind is table-scoped or Schema, so EntityIdentity::new accepts it")
}

/// Compares attributes only: the name is the pairing key, the id never
/// takes part, and nested collections belong to their own diff step.
fn schema_attrs_differ(base: &SchemaModel, target: &SchemaModel) -> bool {
    base.comment() != target.comment()
}

/// The schema, then its sequences, enums, domains, composites, tables,
/// views, materialized views, functions, and procedures, each followed by
/// its own members.
fn push_schema_create(changes: &mut ChangeSet, schema: &SchemaModel) {
    changes.push(Change::new(schema_identity(schema), ChangeOp::Create));
    let name = schema.name();
    push_all_created(changes, name, schema.sequences());
    push_all_created(changes, name, schema.enum_types());
    push_all_created(changes, name, schema.domain_types());
    push_all_created(changes, name, schema.composite_types());
    push_all_created(changes, name, schema.tables());
    push_all_created(changes, name, schema.views());
    push_all_created(changes, name, schema.materialized_views());
    push_all_created(changes, name, schema.functions());
    push_all_created(changes, name, schema.procedures());
}

/// [`push_schema_create`]'s kinds in reverse kind order, each kind's
/// items in model order, then the schema.
fn push_schema_drop(changes: &mut ChangeSet, schema: &SchemaModel) {
    let name = schema.name();
    push_all_dropped(changes, name, schema.procedures());
    push_all_dropped(changes, name, schema.functions());
    push_all_dropped(changes, name, schema.materialized_views());
    push_all_dropped(changes, name, schema.views());
    push_all_dropped(changes, name, schema.tables());
    push_all_dropped(changes, name, schema.composite_types());
    push_all_dropped(changes, name, schema.domain_types());
    push_all_dropped(changes, name, schema.enum_types());
    push_all_dropped(changes, name, schema.sequences());
    changes.push(Change::new(schema_identity(schema), ChangeOp::Drop));
}

/// The members of a paired schema, addressed by the target's name.
fn diff_schema_contents(changes: &mut ChangeSet, base: &SchemaModel, target: &SchemaModel) {
    let name = target.name();
    diff_schema_members(changes, name, base.sequences(), target.sequences());
    diff_schema_members(changes, name, base.enum_types(), target.enum_types());
    diff_schema_members(changes, name, base.domain_types(), target.domain_types());
    diff_schema_members(
        changes,
        name,
        base.composite_types(),
        target.composite_types(),
    );
    diff_schema_members(changes, name, base.tables(), target.tables());
    diff_schema_members(changes, name, base.views(), target.views());
    diff_schema_members(
        changes,
        name,
        base.materialized_views(),
        target.materialized_views(),
    );
    diff_schema_members(changes, name, base.functions(), target.functions());
    diff_schema_members(changes, name, base.procedures(), target.procedures());
}

fn push_all_created<M: SchemaMember>(
    changes: &mut ChangeSet,
    schema_name: &ObjectName,
    members: &[M],
) {
    for member in members {
        push_created(changes, schema_name, member);
    }
}

fn push_all_dropped<M: SchemaMember>(
    changes: &mut ChangeSet,
    schema_name: &ObjectName,
    members: &[M],
) {
    for member in members {
        push_dropped(changes, schema_name, member);
    }
}

/// The entity, then its own members.
fn push_created<M: SchemaMember>(changes: &mut ChangeSet, schema_name: &ObjectName, member: &M) {
    changes.push(Change::new(
        schema_member_identity(schema_name, member),
        ChangeOp::Create,
    ));
    member.push_members(changes, schema_name, ChangeOp::Create);
}

/// The entity's own members, then the entity.
fn push_dropped<M: SchemaMember>(changes: &mut ChangeSet, schema_name: &ObjectName, member: &M) {
    member.push_members(changes, schema_name, ChangeOp::Drop);
    changes.push(Change::new(
        schema_member_identity(schema_name, member),
        ChangeOp::Drop,
    ));
}

fn diff_schema_members<M: SchemaMember>(
    changes: &mut ChangeSet,
    schema_name: &ObjectName,
    base_members: &[M],
    target_members: &[M],
) {
    let pairings = reconciled_pairings(base_members, target_members, M::key, M::id);
    let ambiguous = drop_add_ambiguous(&pairings);
    for pairing in pairings {
        match pairing {
            Pairing::Created(target) => push_created(changes, schema_name, target),
            Pairing::Matched {
                base,
                target,
                reconciled,
            } => {
                if reconciled {
                    changes.push_reconciled(
                        schema_member_identity(schema_name, target),
                        schema_member_identity(schema_name, base),
                    );
                } else if base.attrs_differ(target) {
                    changes.push(Change::new(
                        schema_member_identity(schema_name, target),
                        ChangeOp::Alter,
                    ));
                }
                M::diff_members(base, target, changes, schema_name);
            }
            Pairing::Dropped(base) => {
                push_dropped(changes, schema_name, base);
                if ambiguous {
                    changes.push_drop_add_ambiguity(schema_member_identity(schema_name, base));
                }
            }
        }
    }
}

fn push_table_members<M: TableMember>(
    changes: &mut ChangeSet,
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    members: &[M],
    op: ChangeOp,
) {
    for member in members {
        changes.push(Change::new(
            member_identity(schema_name, parent_table, member),
            op,
        ));
    }
}

fn diff_table_members<M: TableMember>(
    changes: &mut ChangeSet,
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    base_members: &[M],
    target_members: &[M],
) {
    let identity = |member: &M| member_identity(schema_name, parent_table, member);
    let pairings = reconciled_pairings(base_members, target_members, M::name, M::id);
    let ambiguous = drop_add_ambiguous(&pairings);
    for pairing in pairings {
        match pairing {
            Pairing::Created(target) => {
                changes.push(Change::new(identity(target), ChangeOp::Create));
            }
            Pairing::Matched {
                base,
                target,
                reconciled: true,
            } => changes.push_reconciled(identity(target), identity(base)),
            Pairing::Matched { base, target, .. } => {
                if base.attrs_differ(target) {
                    changes.push(Change::new(identity(target), ChangeOp::Alter));
                }
            }
            Pairing::Dropped(base) => {
                changes.push(Change::new(identity(base), ChangeOp::Drop));
                if ambiguous {
                    changes.push_drop_add_ambiguity(identity(base));
                }
            }
        }
    }
}

/// Stateless namespace around [`diff`] (C4 `DdlEngine`). Not a stateful
/// object — ADR-003: the engine is pure functions over domain types.
pub struct DdlEngine;

impl DdlEngine {
    pub fn diff(
        base_schemas: &[SchemaModel],
        base_extensions: &[Extension],
        target_schemas: &[SchemaModel],
        target_extensions: &[Extension],
    ) -> ChangeSet {
        diff(
            base_schemas,
            base_extensions,
            target_schemas,
            target_extensions,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, Column, ColumnGenerationRule,
        ColumnOrExpression, CompositeAttribute, CompositeType, Constraint, ConstraintKind,
        ConstraintTriggerDetails, DataType, Deferrability, Definition, DeleteAction,
        DomainCheckConstraint, DomainType, EnumType, ExtensionVersion, Function, Index,
        IndexColumn, Language, MatchType, MaterializedView, ParallelSafety, PartitionMembership,
        PartitionStrategy, Partitioning, PolicyCommand, Procedure, Reference, ReferentialAction,
        RlsPolicy, RoutineSecurity, RowSecurity, Sequence, SourceCode, Table, Trigger,
        TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
    };

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn column(
        id_value: &str,
        name_value: &str,
        type_value: &str,
        not_null: bool,
        comment: Option<&str>,
    ) -> Column {
        Column::new(
            id(id_value),
            name(name_value),
            data_type(type_value),
            None,
            not_null,
            ColumnGenerationRule::None,
            comment.map(str::to_string),
        )
    }

    fn table(
        id_value: &str,
        name_value: &str,
        comment: Option<&str>,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
    ) -> Table {
        table_with_indexes(id_value, name_value, comment, columns, constraints, vec![])
    }

    fn table_with_indexes(
        id_value: &str,
        name_value: &str,
        comment: Option<&str>,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
    ) -> Table {
        Table::new(
            id(id_value),
            name(name_value),
            comment.map(str::to_string),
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

    fn schema(
        id_value: &str,
        name_value: &str,
        comment: Option<&str>,
        tables: Vec<Table>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(id_value),
            name(name_value),
            comment.map(str::to_string),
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

    fn sales_orders() -> SchemaModel {
        schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "orders",
                None,
                vec![
                    column("col_id", "id", "integer", true, None),
                    column("col_amount", "amount", "numeric", false, None),
                ],
                vec![],
            )],
        )
    }

    fn summaries(change_set: &ChangeSet) -> Vec<(EntityKind, ChangeOp, String)> {
        change_set
            .changes()
            .iter()
            .map(|change| {
                (
                    change.identity().kind(),
                    change.op(),
                    change.identity().name().as_str().to_string(),
                )
            })
            .collect()
    }

    fn identity_for(kind: EntityKind) -> EntityIdentity {
        let entity_id = id(&format!("eid_{kind:?}"));
        if kind == EntityKind::Schema {
            EntityIdentity::for_schema(entity_id, name("sales"))
        } else if kind.is_table_scoped() {
            EntityIdentity::with_parent_table(
                entity_id,
                name("sales"),
                name("orders"),
                name("item"),
                kind,
            )
            .unwrap()
        } else {
            EntityIdentity::new(entity_id, name("sales"), name("item"), kind).unwrap()
        }
    }

    #[test]
    fn change_set_holds_create_alter_and_drop() {
        let changes = ChangeSet::new(vec![
            Change::new(identity_for(EntityKind::Table), ChangeOp::Create),
            Change::new(identity_for(EntityKind::View), ChangeOp::Alter),
            Change::new(identity_for(EntityKind::Sequence), ChangeOp::Drop),
        ]);
        let ops: Vec<ChangeOp> = changes.changes().iter().map(Change::op).collect();
        assert_eq!(ops, vec![ChangeOp::Create, ChangeOp::Alter, ChangeOp::Drop]);
    }

    #[test]
    fn every_entity_kind_can_be_the_identity_of_a_change() {
        for &kind in EntityKind::ALL {
            let identity = identity_for(kind);
            assert_eq!(identity.kind(), kind);
            for op in [ChangeOp::Create, ChangeOp::Alter, ChangeOp::Drop] {
                let change = Change::new(identity.clone(), op);
                assert_eq!(change.identity().kind(), kind);
                assert_eq!(change.op(), op);
            }
        }
    }

    #[test]
    fn change_preserves_identity_fields() {
        for &kind in EntityKind::ALL {
            let identity = identity_for(kind);
            let change = Change::new(identity.clone(), ChangeOp::Alter);
            let carried = change.identity();
            assert_eq!(carried.id(), identity.id());
            assert_eq!(carried.schema(), identity.schema());
            assert_eq!(carried.name(), identity.name());
            assert_eq!(carried.kind(), kind);
            assert_eq!(carried.parent_table(), identity.parent_table());
            if kind.is_table_scoped() {
                assert_eq!(
                    carried.parent_table().map(ObjectName::as_str),
                    Some("orders"),
                    "{kind:?} must carry the parent table"
                );
            } else {
                assert!(
                    carried.parent_table().is_none(),
                    "{kind:?} must not invent a parent table"
                );
            }
        }
    }

    #[test]
    fn diff_of_two_empty_models_is_empty() {
        let via_fn = diff(&[], &[], &[], &[]);
        assert!(via_fn.is_empty());
        assert!(via_fn.changes().is_empty());

        let via_engine = DdlEngine::diff(&[], &[], &[], &[]);
        assert!(via_engine.is_empty());
        assert_eq!(via_fn, via_engine);
    }

    #[test]
    fn table_scoped_identity_requires_a_parent_table() {
        for &kind in EntityKind::ALL {
            if !kind.is_table_scoped() {
                continue;
            }
            assert_eq!(
                EntityIdentity::new(id("eid"), name("sales"), name("id"), kind),
                Err(EntityRefError::ParentTableRequired { kind })
            );
            let identity = EntityIdentity::with_parent_table(
                id("eid"),
                name("sales"),
                name("orders"),
                name("id"),
                kind,
            )
            .unwrap();
            assert_eq!(identity.id().as_str(), "eid");
            assert_eq!(identity.schema().as_str(), "sales");
            assert_eq!(identity.name().as_str(), "id");
            assert_eq!(identity.kind(), kind);
            assert_eq!(
                identity.parent_table().map(ObjectName::as_str),
                Some("orders")
            );
        }
    }

    #[test]
    fn schema_scoped_identity_rejects_a_parent_table() {
        for &kind in EntityKind::ALL {
            if kind.is_table_scoped() {
                continue;
            }
            assert_eq!(
                EntityIdentity::with_parent_table(
                    id("eid"),
                    name("sales"),
                    name("orders"),
                    name("target"),
                    kind,
                ),
                Err(EntityRefError::ParentTableNotApplicable { kind })
            );
            if kind == EntityKind::Schema {
                assert_eq!(
                    EntityIdentity::new(id("eid"), name("sales"), name("target"), kind),
                    Err(EntityRefError::SchemaIdentityMismatch)
                );
            } else {
                let identity =
                    EntityIdentity::new(id("eid"), name("sales"), name("target"), kind).unwrap();
                assert!(identity.parent_table().is_none());
            }
        }
    }

    #[test]
    fn schema_identity_uses_the_schema_name_for_both_fields() {
        let identity = EntityIdentity::for_schema(id("sch_hr"), name("hr"));
        assert_eq!(identity.id().as_str(), "sch_hr");
        assert_eq!(identity.kind(), EntityKind::Schema);
        assert_eq!(identity.schema().as_str(), "hr");
        assert_eq!(identity.name().as_str(), "hr");
        assert!(identity.parent_table().is_none());
    }

    #[test]
    fn extension_identity_uses_install_schema_as_addressing_schema() {
        let identity = EntityIdentity::new(
            id("ext_citext"),
            name("public"),
            name("citext"),
            EntityKind::Extension,
        )
        .unwrap();
        assert_eq!(identity.schema().as_str(), "public");
        assert_eq!(identity.name().as_str(), "citext");
        assert_eq!(identity.kind(), EntityKind::Extension);
        assert!(identity.parent_table().is_none());
    }

    #[test]
    fn diff_empty_to_model_creates_schema_tables_and_columns() {
        let target = sales_orders();
        let change_set = diff(&[], &[], &[target], &[]);

        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Schema, ChangeOp::Create, "sales".to_string()),
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::Column, ChangeOp::Create, "amount".to_string()),
            ]
        );

        let column_creates: Vec<&Change> = change_set
            .changes()
            .iter()
            .filter(|change| {
                change.identity().kind() == EntityKind::Column && change.op() == ChangeOp::Create
            })
            .collect();
        assert!(
            column_creates.iter().all(|change| {
                change.identity().parent_table().map(ObjectName::as_str) == Some("orders")
                    && change.identity().schema().as_str() == "sales"
            }),
            "column Creates are table-scoped under the parent table"
        );
        assert!(change_set.changes().iter().all(|change| matches!(
            change.identity().kind(),
            EntityKind::Schema | EntityKind::Table | EntityKind::Column
        )));
    }

    #[test]
    fn identical_schema_table_column_pair_is_empty() {
        let base = sales_orders();
        let target = sales_orders();
        let change_set = diff(&[base], &[], &[target], &[]);
        assert!(change_set.is_empty());
        assert!(change_set.changes().is_empty());
    }

    #[test]
    fn column_attribute_change_alters_only_the_column() {
        let base = sales_orders();
        let target = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "orders",
                None,
                vec![
                    column("col_id", "id", "integer", true, None),
                    column(
                        "col_amount",
                        "amount",
                        "text",
                        true,
                        Some("monetary amount as text"),
                    ),
                ],
                vec![],
            )],
        );

        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![(EntityKind::Column, ChangeOp::Alter, "amount".to_string())]
        );
        let change = &change_set.changes()[0];
        assert_eq!(
            change.identity().parent_table().map(ObjectName::as_str),
            Some("orders")
        );
        assert!(
            change_set
                .changes()
                .iter()
                .all(|c| c.identity().kind() != EntityKind::Table),
            "a column change must not Alter the parent table"
        );
    }

    #[test]
    fn dropped_table_emits_table_drop_and_explicit_column_drops() {
        let base = sales_orders();
        let target = schema("sch_sales", "sales", None, vec![]);

        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "amount".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
            ]
        );
        assert!(
            change_set
                .changes()
                .iter()
                .all(|change| change.identity().kind() != EntityKind::Schema)
        );
        let column_drops: Vec<&Change> = change_set
            .changes()
            .iter()
            .filter(|change| change.identity().kind() == EntityKind::Column)
            .collect();
        assert!(column_drops.iter().all(|change| {
            change.identity().parent_table().map(ObjectName::as_str) == Some("orders")
        }));
    }

    #[test]
    fn new_table_on_existing_schema_creates_table_and_columns_not_schema() {
        let base = schema("sch_sales", "sales", None, vec![]);
        let target = sales_orders();

        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::Column, ChangeOp::Create, "amount".to_string()),
            ]
        );
        assert!(
            change_set
                .changes()
                .iter()
                .all(|change| change.identity().kind() != EntityKind::Schema)
        );
    }

    #[test]
    fn schema_comment_change_alters_only_the_schema() {
        let base = schema("sch_sales", "sales", None, vec![]);
        let target = schema("sch_sales", "sales", Some("sales orders live here"), vec![]);

        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![(EntityKind::Schema, ChangeOp::Alter, "sales".to_string())]
        );
    }

    // A fresh introspection mints OID-derived ids while the model holds
    // editor-minted ones: equal names and attributes must diff empty
    // whatever the ids are (spec.md: identical database, empty script).
    #[test]
    fn same_names_with_different_ids_is_empty() {
        let reminted = schema(
            "sch_other",
            "sales",
            None,
            vec![table(
                "tbl_other",
                "orders",
                None,
                vec![
                    column("col_other_id", "id", "integer", true, None),
                    column("col_other_amount", "amount", "numeric", false, None),
                ],
                vec![],
            )],
        );
        assert!(diff(&[sales_orders()], &[], &[reminted], &[]).is_empty());

        let schema_id_only = schema("sch_other", "sales", None, sales_orders().tables().to_vec());
        assert!(diff(&[sales_orders()], &[], &[schema_id_only], &[]).is_empty());

        let table_id_only = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_other",
                "orders",
                None,
                sales_orders().tables()[0].columns().to_vec(),
                vec![],
            )],
        );
        assert!(diff(&[sales_orders()], &[], &[table_id_only], &[]).is_empty());

        let column_id_only = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "orders",
                None,
                vec![
                    column("col_id", "id", "integer", true, None),
                    column("col_other_amount", "amount", "numeric", false, None),
                ],
                vec![],
            )],
        );
        assert!(diff(&[sales_orders()], &[], &[column_id_only], &[]).is_empty());
    }

    #[test]
    fn nested_constraint_change_does_not_alter_the_table() {
        let check = Constraint::new(
            id("con_amount"),
            name("amount_non_negative"),
            ConstraintKind::Check(
                CheckConstraintDetails::new("amount >= 0", false, false).unwrap(),
            ),
        );
        let pkey = Constraint::new(
            id("con_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let columns = vec![
            column("col_id", "id", "integer", true, None),
            column("col_amount", "amount", "numeric", false, None),
        ];
        let base = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "orders",
                None,
                columns.clone(),
                vec![check],
            )],
        );
        let target = schema(
            "sch_sales",
            "sales",
            None,
            vec![table("tbl_orders", "orders", None, columns, vec![pkey])],
        );

        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (
                    EntityKind::Constraint,
                    ChangeOp::Create,
                    "orders_pkey".to_string()
                ),
                (
                    EntityKind::Constraint,
                    ChangeOp::Drop,
                    "amount_non_negative".to_string()
                ),
            ]
        );
        assert!(
            change_set.changes().iter().all(|change| {
                change.identity().kind() != EntityKind::Table
                    && change.identity().parent_table().map(ObjectName::as_str) == Some("orders")
            }),
            "a constraint change is its own op under the parent table, never a table Alter"
        );
    }

    fn check(id_value: &str, name_value: &str, expression: &str) -> Constraint {
        Constraint::new(
            id(id_value),
            name(name_value),
            ConstraintKind::Check(CheckConstraintDetails::new(expression, false, false).unwrap()),
        )
    }

    fn primary_key(id_value: &str, name_value: &str, column_name: &str) -> Constraint {
        Constraint::new(
            id(id_value),
            name(name_value),
            ConstraintKind::PrimaryKey {
                columns: vec![column_name.to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn foreign_key(
        id_value: &str,
        name_value: &str,
        referenced_table: &str,
        external: bool,
    ) -> Constraint {
        Constraint::new(
            id(id_value),
            name(name_value),
            ConstraintKind::ForeignKey {
                columns: vec!["customer_id".to_string()],
                referenced_table: Reference::new(referenced_table, external).unwrap(),
                referenced_columns: vec!["id".to_string()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        )
    }

    fn index(
        id_value: &str,
        name_value: &str,
        column_name: &str,
        predicate: Option<&str>,
    ) -> Index {
        Index::new(
            id(id_value),
            name(name_value),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column(column_name.to_string()),
                None,
                None,
                None,
                None,
            )],
            vec![],
            false,
            predicate.map(str::to_string),
        )
    }

    /// `sales.orders` with a primary key, a check, and one standalone
    /// index; `prefix` mints every id so a caller can re-mint them all.
    fn sales_orders_with_members(prefix: &str) -> SchemaModel {
        schema(
            &format!("{prefix}_sales"),
            "sales",
            None,
            vec![table_with_indexes(
                &format!("{prefix}_orders"),
                "orders",
                None,
                vec![
                    column(&format!("{prefix}_col_id"), "id", "integer", true, None),
                    column(
                        &format!("{prefix}_col_amount"),
                        "amount",
                        "numeric",
                        false,
                        None,
                    ),
                ],
                vec![
                    primary_key(&format!("{prefix}_pkey"), "orders_pkey", "id"),
                    check(
                        &format!("{prefix}_check"),
                        "amount_non_negative",
                        "amount >= 0",
                    ),
                ],
                vec![index(
                    &format!("{prefix}_idx"),
                    "orders_amount_idx",
                    "amount",
                    None,
                )],
            )],
        )
    }

    fn orders_with(constraints: Vec<Constraint>, indexes: Vec<Index>) -> SchemaModel {
        schema(
            "sch_sales",
            "sales",
            None,
            vec![table_with_indexes(
                "tbl_orders",
                "orders",
                None,
                vec![column("col_id", "id", "integer", true, None)],
                constraints,
                indexes,
            )],
        )
    }

    #[test]
    fn created_table_creates_its_constraints_and_indexes_after_its_columns() {
        let change_set = diff(&[], &[], &[sales_orders_with_members("m")], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Schema, ChangeOp::Create, "sales".to_string()),
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::Column, ChangeOp::Create, "amount".to_string()),
                (
                    EntityKind::Constraint,
                    ChangeOp::Create,
                    "orders_pkey".to_string()
                ),
                (
                    EntityKind::Constraint,
                    ChangeOp::Create,
                    "amount_non_negative".to_string()
                ),
                (
                    EntityKind::Index,
                    ChangeOp::Create,
                    "orders_amount_idx".to_string()
                ),
            ]
        );
        assert!(
            change_set
                .changes()
                .iter()
                .filter(|change| matches!(
                    change.identity().kind(),
                    EntityKind::Constraint | EntityKind::Index
                ))
                .all(|change| {
                    change.identity().parent_table().map(ObjectName::as_str) == Some("orders")
                        && change.identity().schema().as_str() == "sales"
                }),
            "constraints and indexes are table-scoped under their owning table"
        );
    }

    #[test]
    fn dropped_table_drops_its_indexes_constraints_and_columns_before_the_table() {
        let base = sales_orders_with_members("m");
        let target = schema("m_sales", "sales", None, vec![]);

        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (
                    EntityKind::Index,
                    ChangeOp::Drop,
                    "orders_amount_idx".to_string()
                ),
                (
                    EntityKind::Constraint,
                    ChangeOp::Drop,
                    "orders_pkey".to_string()
                ),
                (
                    EntityKind::Constraint,
                    ChangeOp::Drop,
                    "amount_non_negative".to_string()
                ),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "amount".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
            ]
        );
    }

    #[test]
    fn reminted_constraint_and_index_ids_diff_empty() {
        let change_set = diff(
            &[sales_orders_with_members("base")],
            &[],
            &[sales_orders_with_members("target")],
            &[],
        );
        assert!(change_set.is_empty(), "{change_set:?}");
    }

    #[test]
    fn constraint_attribute_change_alters_only_that_constraint() {
        let base = orders_with(vec![check("con_base", "amount_cap", "id >= 0")], vec![]);
        let expression_changed =
            orders_with(vec![check("con_target", "amount_cap", "id > 0")], vec![]);
        let change_set = diff(std::slice::from_ref(&base), &[], &[expression_changed], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![(
                EntityKind::Constraint,
                ChangeOp::Alter,
                "amount_cap".to_string()
            )]
        );
        let identity = change_set.changes()[0].identity();
        assert_eq!(
            identity.id().as_str(),
            "con_target",
            "an Alter carries the target"
        );
        assert_eq!(
            identity.parent_table().map(ObjectName::as_str),
            Some("orders")
        );

        // A kind change under the same name is an attribute change too.
        let kind_changed = orders_with(vec![primary_key("con_target", "amount_cap", "id")], vec![]);
        assert_eq!(
            summaries(&diff(&[base], &[], &[kind_changed], &[])),
            vec![(
                EntityKind::Constraint,
                ChangeOp::Alter,
                "amount_cap".to_string()
            )]
        );
    }

    #[test]
    fn index_attribute_change_alters_only_that_index() {
        let base = orders_with(vec![], vec![index("idx_base", "orders_id_idx", "id", None)]);
        let target = orders_with(
            vec![],
            vec![index("idx_target", "orders_id_idx", "id", Some("id > 0"))],
        );
        let change_set = diff(&[base], &[], &[target], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![(
                EntityKind::Index,
                ChangeOp::Alter,
                "orders_id_idx".to_string()
            )]
        );
        let identity = change_set.changes()[0].identity();
        assert_eq!(identity.id().as_str(), "idx_target");
        assert_eq!(
            identity.parent_table().map(ObjectName::as_str),
            Some("orders")
        );
    }

    // `Reference::external` records the import selection, not database
    // state (model-files.md: References between entities), so it never
    // makes two foreign keys differ; the qualified name does.
    #[test]
    fn foreign_key_compares_the_referenced_name_not_its_selection_flag() {
        let internal = orders_with(
            vec![foreign_key(
                "fk_a",
                "orders_customer_fk",
                "crm.customers",
                false,
            )],
            vec![],
        );
        let external = orders_with(
            vec![foreign_key(
                "fk_b",
                "orders_customer_fk",
                "crm.customers",
                true,
            )],
            vec![],
        );
        let internal = std::slice::from_ref(&internal);
        let external = std::slice::from_ref(&external);
        assert!(diff(internal, &[], external, &[]).is_empty());
        assert!(diff(external, &[], internal, &[]).is_empty());

        let retargeted = orders_with(
            vec![foreign_key(
                "fk_b",
                "orders_customer_fk",
                "crm.clients",
                false,
            )],
            vec![],
        );
        assert_eq!(
            summaries(&diff(internal, &[], &[retargeted], &[])),
            vec![(
                EntityKind::Constraint,
                ChangeOp::Alter,
                "orders_customer_fk".to_string()
            )]
        );
    }

    // PostgreSQL index names are unique per schema, yet an index can never
    // change its table: a name that moves between tables is a Drop on the
    // old owner plus a Create on the new one.
    #[test]
    fn index_name_moving_between_tables_is_drop_and_create() {
        let build = |owner: &str| -> SchemaModel {
            let tables = ["alpha", "beta"]
                .iter()
                .map(|table_name| {
                    let indexes = if *table_name == owner {
                        vec![index("idx_shared", "shared_idx", "id", None)]
                    } else {
                        vec![]
                    };
                    table_with_indexes(
                        &format!("tbl_{table_name}"),
                        table_name,
                        None,
                        vec![column(
                            &format!("col_{table_name}"),
                            "id",
                            "integer",
                            true,
                            None,
                        )],
                        vec![],
                        indexes,
                    )
                })
                .collect();
            schema("sch_sales", "sales", None, tables)
        };
        let change_set = diff(&[build("alpha")], &[], &[build("beta")], &[]);
        let observed: Vec<(ChangeOp, String, Option<String>)> = change_set
            .changes()
            .iter()
            .map(|change| {
                (
                    change.op(),
                    change.identity().name().as_str().to_string(),
                    change
                        .identity()
                        .parent_table()
                        .map(|table| table.as_str().to_string()),
                )
            })
            .collect();
        assert_eq!(
            observed,
            vec![
                (
                    ChangeOp::Drop,
                    "shared_idx".to_string(),
                    Some("alpha".to_string())
                ),
                (
                    ChangeOp::Create,
                    "shared_idx".to_string(),
                    Some("beta".to_string())
                ),
            ]
        );
    }

    // Base [a, b, c] against target [c, a, d]: siblings permuted, `b`
    // removed from the middle, `d` appended. Each sibling carries a
    // distinct attribute, so pairing by position instead of by name would
    // surface as Alters.
    const PERMUTATION_BASE: [&str; 3] = ["a", "b", "c"];
    const PERMUTATION_TARGET: [&str; 3] = ["c", "a", "d"];

    #[test]
    fn permuted_schemas_pair_by_name_not_position() {
        let build = |names: [&str; 3]| -> Vec<SchemaModel> {
            names
                .iter()
                .map(|n| schema(&format!("sch_{n}"), n, Some(&format!("about {n}")), vec![]))
                .collect()
        };
        let change_set = diff(
            &build(PERMUTATION_BASE),
            &[],
            &build(PERMUTATION_TARGET),
            &[],
        );
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Schema, ChangeOp::Create, "d".to_string()),
                (EntityKind::Schema, ChangeOp::Drop, "b".to_string()),
            ]
        );
    }

    #[test]
    fn permuted_tables_pair_by_name_not_position() {
        let build = |names: [&str; 3]| -> SchemaModel {
            let tables = names
                .iter()
                .map(|n| {
                    table(
                        &format!("tbl_{n}"),
                        n,
                        Some(&format!("about {n}")),
                        vec![],
                        vec![],
                    )
                })
                .collect();
            schema("sch_sales", "sales", None, tables)
        };
        let change_set = diff(
            &[build(PERMUTATION_BASE)],
            &[],
            &[build(PERMUTATION_TARGET)],
            &[],
        );
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Table, ChangeOp::Create, "d".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "b".to_string()),
            ]
        );
    }

    #[test]
    fn permuted_columns_pair_by_name_not_position() {
        let type_of = |n: &str| match n {
            "a" => "integer",
            "b" => "text",
            "c" => "numeric",
            _ => "bigint",
        };
        let build = |names: [&str; 3]| -> SchemaModel {
            let columns = names
                .iter()
                .map(|n| column(&format!("col_{n}"), n, type_of(n), false, None))
                .collect();
            schema(
                "sch_sales",
                "sales",
                None,
                vec![table("tbl_orders", "orders", None, columns, vec![])],
            )
        };
        let change_set = diff(
            &[build(PERMUTATION_BASE)],
            &[],
            &[build(PERMUTATION_TARGET)],
            &[],
        );
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Column, ChangeOp::Create, "d".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "b".to_string()),
            ]
        );
    }

    #[test]
    fn permuted_constraints_pair_by_name_not_position() {
        let build = |names: [&str; 3]| -> SchemaModel {
            let constraints = names
                .iter()
                .map(|n| check(&format!("con_{n}"), n, &format!("id <> '{n}'")))
                .collect();
            orders_with(constraints, vec![])
        };
        let change_set = diff(
            &[build(PERMUTATION_BASE)],
            &[],
            &[build(PERMUTATION_TARGET)],
            &[],
        );
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Constraint, ChangeOp::Create, "d".to_string()),
                (EntityKind::Constraint, ChangeOp::Drop, "b".to_string()),
            ]
        );
    }

    #[test]
    fn permuted_indexes_pair_by_name_not_position() {
        let build = |names: [&str; 3]| -> SchemaModel {
            let indexes = names
                .iter()
                .map(|n| index(&format!("idx_{n}"), n, "id", Some(&format!("id <> '{n}'"))))
                .collect();
            orders_with(vec![], indexes)
        };
        let change_set = diff(
            &[build(PERMUTATION_BASE)],
            &[],
            &[build(PERMUTATION_TARGET)],
            &[],
        );
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Index, ChangeOp::Create, "d".to_string()),
                (EntityKind::Index, ChangeOp::Drop, "b".to_string()),
            ]
        );
    }

    fn definition(value: &str) -> Definition {
        Definition::new(value).unwrap()
    }

    fn view(id_value: &str, name_value: &str, query: &str) -> View {
        View::new(
            id(id_value),
            name(name_value),
            vec![ViewColumn::new(name("id"), data_type("integer"), None)],
            definition(query),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn materialized_view(
        id_value: &str,
        name_value: &str,
        query: &str,
        indexes: Vec<Index>,
    ) -> MaterializedView {
        MaterializedView::new(
            id(id_value),
            name(name_value),
            vec![ViewColumn::new(name("id"), data_type("integer"), None)],
            definition(query),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            indexes,
            None,
        )
    }

    fn arguments(modes_and_types: &[(ArgumentMode, &str)]) -> Vec<Argument> {
        modes_and_types
            .iter()
            .map(|&(mode, type_value)| Argument::new(None, data_type(type_value), mode, None))
            .collect()
    }

    fn input_arguments(types: &[&str]) -> Vec<Argument> {
        types
            .iter()
            .map(|type_value| Argument::new(None, data_type(type_value), ArgumentMode::In, None))
            .collect()
    }

    fn function_with(
        id_value: &str,
        name_value: &str,
        arguments: Vec<Argument>,
        body: &str,
    ) -> Function {
        Function::new(
            id(id_value),
            name(name_value),
            arguments,
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new(body).unwrap(),
            None,
        )
    }

    fn function(id_value: &str, name_value: &str, arg_types: &[&str], body: &str) -> Function {
        function_with(id_value, name_value, input_arguments(arg_types), body)
    }

    fn procedure(id_value: &str, name_value: &str, arg_types: &[&str], body: &str) -> Procedure {
        Procedure::new(
            id(id_value),
            name(name_value),
            input_arguments(arg_types),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new(body).unwrap(),
            None,
        )
    }

    fn trigger(id_value: &str, name_value: &str, function_name: &str, enabled: bool) -> Trigger {
        trigger_calling(id_value, name_value, function_name, false, enabled)
    }

    fn trigger_calling(
        id_value: &str,
        name_value: &str,
        function_name: &str,
        external: bool,
        enabled: bool,
    ) -> Trigger {
        Trigger::new(
            id(id_value),
            name(name_value),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function_name, external).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            enabled,
            None,
            None,
        )
    }

    fn table_with_triggers(id_value: &str, name_value: &str, triggers: Vec<Trigger>) -> Table {
        Table::new(
            id(id_value),
            name(name_value),
            None,
            false,
            vec![column(
                &format!("{id_value}_col"),
                "id",
                "integer",
                true,
                None,
            )],
            vec![],
            vec![],
            triggers,
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn schema_of(
        id_value: &str,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
        functions: Vec<Function>,
        procedures: Vec<Procedure>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(id_value),
            name("sales"),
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

    /// `sales` holding one of each task-4 kind; `prefix` mints every id.
    fn sales_with_every_kind(prefix: &str) -> SchemaModel {
        schema_of(
            &format!("{prefix}_sales"),
            vec![table_with_triggers(
                &format!("{prefix}_orders"),
                "orders",
                vec![trigger(
                    &format!("{prefix}_trg"),
                    "orders_audit",
                    "audit.log_change",
                    true,
                )],
            )],
            vec![view(&format!("{prefix}_v"), "v", "SELECT 1")],
            vec![materialized_view(
                &format!("{prefix}_m"),
                "m",
                "SELECT 2",
                vec![index(&format!("{prefix}_m_idx"), "m_idx", "id", None)],
            )],
            vec![function(
                &format!("{prefix}_f"),
                "f",
                &["integer"],
                "SELECT 3",
            )],
            vec![procedure(&format!("{prefix}_p"), "p", &[], "SELECT 4")],
        )
    }

    fn parent_of(change_set: &ChangeSet, kind: EntityKind) -> Vec<Option<String>> {
        change_set
            .changes()
            .iter()
            .filter(|change| change.identity().kind() == kind)
            .map(|change| {
                change
                    .identity()
                    .parent_table()
                    .map(|parent| parent.as_str().to_string())
            })
            .collect()
    }

    #[test]
    fn created_schema_creates_every_task_4_kind_after_its_tables() {
        let change_set = diff(&[], &[], &[sales_with_every_kind("x")], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Schema, ChangeOp::Create, "sales".to_string()),
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (
                    EntityKind::Trigger,
                    ChangeOp::Create,
                    "orders_audit".to_string()
                ),
                (EntityKind::View, ChangeOp::Create, "v".to_string()),
                (
                    EntityKind::MaterializedView,
                    ChangeOp::Create,
                    "m".to_string()
                ),
                (EntityKind::Index, ChangeOp::Create, "m_idx".to_string()),
                (EntityKind::Function, ChangeOp::Create, "f".to_string()),
                (EntityKind::Procedure, ChangeOp::Create, "p".to_string()),
            ]
        );
        assert_eq!(
            parent_of(&change_set, EntityKind::Trigger),
            vec![Some("orders".to_string())]
        );
        assert_eq!(
            parent_of(&change_set, EntityKind::Index),
            vec![Some("m".to_string())],
            "a materialized-view index carries its materialized view as parent"
        );
        for kind in [
            EntityKind::View,
            EntityKind::MaterializedView,
            EntityKind::Function,
            EntityKind::Procedure,
        ] {
            assert_eq!(parent_of(&change_set, kind), vec![None]);
        }
    }

    #[test]
    fn dropped_schema_drops_every_task_4_kind_in_reverse() {
        let change_set = diff(&[sales_with_every_kind("x")], &[], &[], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Procedure, ChangeOp::Drop, "p".to_string()),
                (EntityKind::Function, ChangeOp::Drop, "f".to_string()),
                (EntityKind::Index, ChangeOp::Drop, "m_idx".to_string()),
                (
                    EntityKind::MaterializedView,
                    ChangeOp::Drop,
                    "m".to_string()
                ),
                (EntityKind::View, ChangeOp::Drop, "v".to_string()),
                (
                    EntityKind::Trigger,
                    ChangeOp::Drop,
                    "orders_audit".to_string()
                ),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
                (EntityKind::Schema, ChangeOp::Drop, "sales".to_string()),
            ]
        );
    }

    #[test]
    fn materialized_view_on_a_paired_schema_creates_and_drops_its_indexes() {
        let with_matview = |prefix: &str| {
            schema_of(
                "sch_sales",
                vec![],
                vec![],
                vec![materialized_view(
                    &format!("{prefix}_m"),
                    "m",
                    "SELECT 1",
                    vec![
                        index(&format!("{prefix}_a"), "m_a", "id", None),
                        index(&format!("{prefix}_b"), "m_b", "id", Some("id > 0")),
                    ],
                )],
                vec![],
                vec![],
            )
        };
        let empty = schema_of("sch_sales", vec![], vec![], vec![], vec![], vec![]);

        let created = diff(std::slice::from_ref(&empty), &[], &[with_matview("t")], &[]);
        assert_eq!(
            summaries(&created),
            vec![
                (
                    EntityKind::MaterializedView,
                    ChangeOp::Create,
                    "m".to_string()
                ),
                (EntityKind::Index, ChangeOp::Create, "m_a".to_string()),
                (EntityKind::Index, ChangeOp::Create, "m_b".to_string()),
            ]
        );

        let dropped = diff(&[with_matview("b")], &[], &[empty], &[]);
        assert_eq!(
            summaries(&dropped),
            vec![
                (EntityKind::Index, ChangeOp::Drop, "m_a".to_string()),
                (EntityKind::Index, ChangeOp::Drop, "m_b".to_string()),
                (
                    EntityKind::MaterializedView,
                    ChangeOp::Drop,
                    "m".to_string()
                ),
            ]
        );
        assert!(
            dropped.changes().iter().all(|change| change
                .identity()
                .id()
                .as_str()
                .starts_with("b_")),
            "a Drop carries the base identity"
        );
        assert_eq!(
            parent_of(&dropped, EntityKind::Index),
            vec![Some("m".to_string()), Some("m".to_string())]
        );
    }

    #[test]
    fn reminted_task_4_ids_diff_empty() {
        let change_set = diff(
            &[sales_with_every_kind("base")],
            &[],
            &[sales_with_every_kind("target")],
            &[],
        );
        assert!(change_set.is_empty(), "{change_set:?}");
    }

    /// The one change `diff(base, [], [target], [])` yields, as
    /// (kind, op, name, id, parent).
    fn only_change(
        base: &SchemaModel,
        target: SchemaModel,
    ) -> (EntityKind, ChangeOp, String, String, Option<String>) {
        let change_set = diff(std::slice::from_ref(base), &[], &[target], &[]);
        assert_eq!(change_set.changes().len(), 1, "{change_set:?}");
        let change = &change_set.changes()[0];
        let identity = change.identity();
        (
            identity.kind(),
            change.op(),
            identity.name().as_str().to_string(),
            identity.id().as_str().to_string(),
            identity.parent_table().map(|t| t.as_str().to_string()),
        )
    }

    #[test]
    fn view_attribute_change_alters_only_the_view() {
        let one_view = |v: View| schema_of("sch_sales", vec![], vec![v], vec![], vec![], vec![]);
        let base = one_view(view("vw_base", "v", "SELECT 1"));

        assert_eq!(
            only_change(&base, one_view(view("vw_target", "v", "SELECT 2"))),
            (
                EntityKind::View,
                ChangeOp::Alter,
                "v".to_string(),
                "vw_target".to_string(),
                None
            )
        );

        let commented_column = View::new(
            id("vw_target"),
            name("v"),
            vec![ViewColumn::new(
                name("id"),
                data_type("integer"),
                Some("order id".to_string()),
            )],
            definition("SELECT 1"),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        assert_eq!(
            only_change(&base, one_view(commented_column)).1,
            ChangeOp::Alter,
            "a view column comment is the view's attribute"
        );
    }

    // A view's dependency, like a foreign key's target, compares by
    // qualified name; its selection flag never makes two views differ.
    #[test]
    fn view_dependency_compares_the_name_not_its_selection_flag() {
        let with_dependency = |qualified_name: &str, external: bool| {
            let v = View::new(
                id("vw_v"),
                name("v"),
                vec![],
                definition("SELECT 1"),
                vec![Reference::new(qualified_name, external).unwrap()],
                None,
                false,
                false,
                None,
            );
            schema_of("sch_sales", vec![], vec![v], vec![], vec![], vec![])
        };
        let internal = with_dependency("sales.orders", false);
        assert!(
            diff(
                std::slice::from_ref(&internal),
                &[],
                &[with_dependency("sales.orders", true)],
                &[]
            )
            .is_empty()
        );
        assert_eq!(
            only_change(&internal, with_dependency("sales.invoices", false)).1,
            ChangeOp::Alter
        );
    }

    #[test]
    fn materialized_view_and_its_index_change_independently() {
        let one_matview = |populated: bool, predicate: Option<&str>, prefix: &str| {
            let m = MaterializedView::new(
                id(&format!("{prefix}_m")),
                name("m"),
                vec![],
                definition("SELECT 1"),
                vec![],
                populated,
                vec![index(&format!("{prefix}_idx"), "m_idx", "id", predicate)],
                None,
            );
            schema_of("sch_sales", vec![], vec![], vec![m], vec![], vec![])
        };
        let base = one_matview(true, None, "base");
        assert_eq!(
            only_change(&base, one_matview(false, None, "target")),
            (
                EntityKind::MaterializedView,
                ChangeOp::Alter,
                "m".to_string(),
                "target_m".to_string(),
                None
            )
        );
        assert_eq!(
            only_change(&base, one_matview(true, Some("id > 0"), "target")),
            (
                EntityKind::Index,
                ChangeOp::Alter,
                "m_idx".to_string(),
                "target_idx".to_string(),
                Some("m".to_string())
            ),
            "an index change is its own Alter under the materialized view"
        );
    }

    #[test]
    fn routine_attribute_change_alters_only_that_routine() {
        let routines = |f: Function, p: Procedure| {
            schema_of("sch_sales", vec![], vec![], vec![], vec![f], vec![p])
        };
        let base = routines(
            function("fn_base", "f", &["integer"], "SELECT 1"),
            procedure("pr_base", "p", &["text"], "SELECT 1"),
        );
        assert_eq!(
            only_change(
                &base,
                routines(
                    function("fn_target", "f", &["integer"], "SELECT 2"),
                    procedure("pr_target", "p", &["text"], "SELECT 1"),
                )
            ),
            (
                EntityKind::Function,
                ChangeOp::Alter,
                "f".to_string(),
                "fn_target".to_string(),
                None
            )
        );
        assert_eq!(
            only_change(
                &base,
                routines(
                    function("fn_target", "f", &["integer"], "SELECT 1"),
                    procedure("pr_target", "p", &["text"], "SELECT 2"),
                )
            ),
            (
                EntityKind::Procedure,
                ChangeOp::Alter,
                "p".to_string(),
                "pr_target".to_string(),
                None
            )
        );

        // One field at a time, every other field as in `base`.
        let function_varying = |returns_set: bool,
                                language: &str,
                                config: &[&str],
                                strict: bool,
                                parallel_safety: ParallelSafety,
                                leakproof: bool,
                                estimated_rows: f64| {
            Function::new(
                id("fn_target"),
                name("f"),
                input_arguments(&["integer"]),
                data_type("integer"),
                returns_set,
                Language::new(language).unwrap(),
                Volatility::Immutable,
                RoutineSecurity::Invoker,
                config.iter().map(|entry| entry.to_string()).collect(),
                strict,
                parallel_safety,
                leakproof,
                100.0,
                estimated_rows,
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )
        };
        let unchanged_procedure = || procedure("pr_target", "p", &["text"], "SELECT 1");
        let pinned = ["search_path=pg_catalog, pg_temp"];
        let unsafe_ = ParallelSafety::Unsafe;
        for (field, changed) in [
            (
                "returns_set",
                function_varying(true, "sql", &[], false, unsafe_, false, 0.0),
            ),
            (
                "language",
                function_varying(false, "plpgsql", &[], false, unsafe_, false, 0.0),
            ),
            (
                "config_parameters",
                function_varying(false, "sql", &pinned, false, unsafe_, false, 0.0),
            ),
            (
                "strict",
                function_varying(false, "sql", &[], true, unsafe_, false, 0.0),
            ),
            (
                "parallel_safety",
                function_varying(false, "sql", &[], false, ParallelSafety::Safe, false, 0.0),
            ),
            (
                "leakproof",
                function_varying(false, "sql", &[], false, unsafe_, true, 0.0),
            ),
            (
                "estimated_rows",
                function_varying(false, "sql", &[], false, unsafe_, false, 10.0),
            ),
        ] {
            assert_eq!(
                only_change(&base, routines(changed, unchanged_procedure())),
                (
                    EntityKind::Function,
                    ChangeOp::Alter,
                    "f".to_string(),
                    "fn_target".to_string(),
                    None
                ),
                "function {field}"
            );
        }

        let procedure_varying = |language: &str, config: &[&str]| {
            Procedure::new(
                id("pr_target"),
                name("p"),
                input_arguments(&["text"]),
                Language::new(language).unwrap(),
                RoutineSecurity::Invoker,
                config.iter().map(|entry| entry.to_string()).collect(),
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )
        };
        let unchanged_function = || function("fn_target", "f", &["integer"], "SELECT 1");
        for (field, changed) in [
            ("language", procedure_varying("plpgsql", &[])),
            ("config_parameters", procedure_varying("sql", &pinned)),
        ] {
            assert_eq!(
                only_change(&base, routines(unchanged_function(), changed)),
                (
                    EntityKind::Procedure,
                    ChangeOp::Alter,
                    "p".to_string(),
                    "pr_target".to_string(),
                    None
                ),
                "procedure {field}"
            );
        }
    }

    #[test]
    fn trigger_attribute_change_alters_only_that_trigger() {
        let orders = |t: Trigger| {
            schema_of(
                "sch_sales",
                vec![table_with_triggers("tbl_orders", "orders", vec![t])],
                vec![],
                vec![],
                vec![],
                vec![],
            )
        };
        let base = orders(trigger(
            "trg_base",
            "orders_audit",
            "audit.log_change",
            true,
        ));
        assert_eq!(
            only_change(
                &base,
                orders(trigger(
                    "trg_target",
                    "orders_audit",
                    "audit.log_change",
                    false
                ))
            ),
            (
                EntityKind::Trigger,
                ChangeOp::Alter,
                "orders_audit".to_string(),
                "trg_target".to_string(),
                Some("orders".to_string())
            )
        );
        // The trigger function compares by qualified name, never by its
        // selection flag.
        let external = orders(trigger_calling(
            "trg_target",
            "orders_audit",
            "audit.log_change",
            true,
            true,
        ));
        assert!(diff(std::slice::from_ref(&base), &[], &[external], &[]).is_empty());
        assert_eq!(
            only_change(
                &base,
                orders(trigger("trg_target", "orders_audit", "audit.other", true))
            )
            .1,
            ChangeOp::Alter
        );

        // One field at a time, every other field as in `base`.
        let trigger_varying =
            |old_table: Option<&str>,
             new_table: Option<&str>,
             constraint_table: Option<(&str, bool)>| {
                Trigger::new(
                    id("trg_target"),
                    name("orders_audit"),
                    TriggerTiming::After,
                    vec![TriggerEvent::Insert],
                    TriggerLevel::Row,
                    Reference::new("audit.log_change", false).unwrap(),
                    vec![],
                    None,
                    None,
                    old_table.map(name),
                    new_table.map(name),
                    true,
                    constraint_table.map(|(table, external)| {
                        ConstraintTriggerDetails::new(
                            Deferrability::NotDeferrable,
                            Some(Reference::new(table, external).unwrap()),
                        )
                    }),
                    None,
                )
            };
        let expected_alter = (
            EntityKind::Trigger,
            ChangeOp::Alter,
            "orders_audit".to_string(),
            "trg_target".to_string(),
            Some("orders".to_string()),
        );
        for (field, changed) in [
            (
                "old_transition_table_name",
                trigger_varying(Some("old_rows"), None, None),
            ),
            (
                "new_transition_table_name",
                trigger_varying(None, Some("new_rows"), None),
            ),
        ] {
            assert_eq!(
                only_change(&base, orders(changed)),
                expected_alter.clone(),
                "trigger {field}"
            );
        }

        // A constraint trigger's constraint table compares by qualified
        // name; its selection flag never makes two triggers differ.
        let constraint_base = orders(trigger_varying(None, None, Some(("sales.a", false))));
        assert!(
            diff(
                std::slice::from_ref(&constraint_base),
                &[],
                &[orders(trigger_varying(None, None, Some(("sales.a", true))))],
                &[]
            )
            .is_empty()
        );
        assert_eq!(
            only_change(
                &constraint_base,
                orders(trigger_varying(None, None, Some(("sales.b", false))))
            ),
            expected_alter,
            "trigger constraint_table"
        );
    }

    fn routines_schema(functions: Vec<Function>, procedures: Vec<Procedure>) -> SchemaModel {
        schema_of("sch_sales", vec![], vec![], vec![], functions, procedures)
    }

    // An overload family shares one name; each member pairs by its input
    // argument types, so permuting the family and re-minting every id
    // diffs empty, and a body change alters exactly the member it belongs
    // to.
    #[test]
    fn overload_family_pairs_by_signature_not_position() {
        let base = routines_schema(
            vec![
                function("base_fi", "f", &["integer"], "SELECT 1"),
                function("base_ft", "f", &["text"], "SELECT 2"),
                function("base_f0", "f", &[], "SELECT 3"),
            ],
            vec![],
        );
        let permuted = routines_schema(
            vec![
                function("target_f0", "f", &[], "SELECT 3"),
                function("target_ft", "f", &["text"], "SELECT 2"),
                function("target_fi", "f", &["integer"], "SELECT 1"),
            ],
            vec![],
        );
        assert!(diff(std::slice::from_ref(&base), &[], &[permuted], &[]).is_empty());

        let text_body_changed = routines_schema(
            vec![
                function("target_ft", "f", &["text"], "SELECT 20"),
                function("target_fi", "f", &["integer"], "SELECT 1"),
                function("target_f0", "f", &[], "SELECT 3"),
            ],
            vec![],
        );
        assert_eq!(
            only_change(&base, text_body_changed),
            (
                EntityKind::Function,
                ChangeOp::Alter,
                "f".to_string(),
                "target_ft".to_string(),
                None
            )
        );
    }

    #[test]
    fn overload_member_signature_change_is_drop_and_create() {
        let base = routines_schema(
            vec![
                function("base_fi", "f", &["integer"], "SELECT 1"),
                function("base_ft", "f", &["text"], "SELECT 2"),
            ],
            vec![procedure("base_p", "p", &["integer"], "SELECT 3")],
        );
        let retyped = routines_schema(
            vec![
                function("target_ft", "f", &["text"], "SELECT 2"),
                function("target_fi", "f", &["bigint"], "SELECT 1"),
            ],
            vec![procedure("target_p", "p", &["bigint"], "SELECT 3")],
        );
        let change_set = diff(&[base], &[], &[retyped], &[]);
        let observed: Vec<(EntityKind, ChangeOp, String)> = change_set
            .changes()
            .iter()
            .map(|change| {
                (
                    change.identity().kind(),
                    change.op(),
                    change.identity().id().as_str().to_string(),
                )
            })
            .collect();
        assert_eq!(
            observed,
            vec![
                (
                    EntityKind::Function,
                    ChangeOp::Create,
                    "target_fi".to_string()
                ),
                (EntityKind::Function, ChangeOp::Drop, "base_fi".to_string()),
                (
                    EntityKind::Procedure,
                    ChangeOp::Create,
                    "target_p".to_string()
                ),
                (EntityKind::Procedure, ChangeOp::Drop, "base_p".to_string()),
            ],
            "a signature change never Alters a sibling of the family"
        );
    }

    // PostgreSQL's routine identity is `pg_proc.proargtypes`: input
    // arguments only (IN, INOUT, VARIADIC). An OUT argument, an argument
    // name, or IN becoming INOUT over the same type keeps the pairing and
    // is an attribute change.
    #[test]
    fn non_input_argument_changes_keep_the_routine_paired() {
        let base = routines_schema(
            vec![function_with(
                "base_f",
                "f",
                arguments(&[(ArgumentMode::In, "integer")]),
                "SELECT 1",
            )],
            vec![],
        );
        for changed in [
            arguments(&[(ArgumentMode::In, "integer"), (ArgumentMode::Out, "text")]),
            arguments(&[(ArgumentMode::InOut, "integer")]),
            vec![Argument::new(
                Some(name("p_id")),
                data_type("integer"),
                ArgumentMode::In,
                None,
            )],
        ] {
            let target = routines_schema(
                vec![function_with("target_f", "f", changed, "SELECT 1")],
                vec![],
            );
            assert_eq!(
                only_change(&base, target),
                (
                    EntityKind::Function,
                    ChangeOp::Alter,
                    "f".to_string(),
                    "target_f".to_string(),
                    None
                )
            );
        }
    }

    // Functions and procedures share `pg_proc`'s
    // (proname, proargtypes, pronamespace) key, so a function and a
    // procedure of one signature cannot coexist: turning one into the
    // other is a Drop of one kind and a Create of the other.
    #[test]
    fn function_becoming_a_procedure_is_drop_and_create() {
        let base = routines_schema(
            vec![function("fn_f", "f", &["integer"], "SELECT 1")],
            vec![],
        );
        let target = routines_schema(
            vec![],
            vec![procedure("pr_f", "f", &["integer"], "SELECT 1")],
        );
        assert_eq!(
            summaries(&diff(&[base], &[], &[target], &[])),
            vec![
                (EntityKind::Function, ChangeOp::Drop, "f".to_string()),
                (EntityKind::Procedure, ChangeOp::Create, "f".to_string()),
            ]
        );
    }

    // Tables, views, and materialized views share `pg_class`'s
    // (relname, relnamespace) key: a relation that changes kind under one
    // name is a Drop of the old kind plus a Create of the new.
    #[test]
    fn relation_changing_kind_is_drop_and_create() {
        let as_table = schema_of(
            "sch_sales",
            vec![table_with_triggers("tbl_orders", "orders", vec![])],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let as_view = schema_of(
            "sch_sales",
            vec![],
            vec![view("vw_orders", "orders", "SELECT 1")],
            vec![],
            vec![],
            vec![],
        );
        let as_matview = schema_of(
            "sch_sales",
            vec![],
            vec![],
            vec![materialized_view("mv_orders", "orders", "SELECT 1", vec![])],
            vec![],
            vec![],
        );
        assert_eq!(
            summaries(&diff(
                std::slice::from_ref(&as_table),
                &[],
                std::slice::from_ref(&as_view),
                &[]
            )),
            vec![
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
                (EntityKind::View, ChangeOp::Create, "orders".to_string()),
            ]
        );
        assert_eq!(
            summaries(&diff(&[as_view], &[], &[as_matview], &[])),
            vec![
                (EntityKind::View, ChangeOp::Drop, "orders".to_string()),
                (
                    EntityKind::MaterializedView,
                    ChangeOp::Create,
                    "orders".to_string()
                ),
            ]
        );
    }

    #[test]
    fn permuted_task_4_kinds_pair_by_key_not_position() {
        let build = |names: [&str; 3]| -> SchemaModel {
            let triggers = names
                .iter()
                .map(|n| trigger(&format!("trg_{n}"), n, &format!("audit.{n}"), true))
                .collect();
            let views = names
                .iter()
                .map(|n| {
                    view(
                        &format!("vw_{n}"),
                        &format!("v{n}"),
                        &format!("SELECT '{n}'"),
                    )
                })
                .collect();
            let matview_indexes = names
                .iter()
                .map(|n| {
                    index(
                        &format!("mi_{n}"),
                        &format!("m_{n}"),
                        "id",
                        Some(&format!("id <> '{n}'")),
                    )
                })
                .collect();
            let functions = names
                .iter()
                .map(|n| {
                    function(
                        &format!("fn_{n}"),
                        &format!("f{n}"),
                        &[],
                        &format!("SELECT '{n}'"),
                    )
                })
                .collect();
            let procedures = names
                .iter()
                .map(|n| {
                    procedure(
                        &format!("pr_{n}"),
                        &format!("p{n}"),
                        &[],
                        &format!("SELECT '{n}'"),
                    )
                })
                .collect();
            schema_of(
                "sch_sales",
                vec![table_with_triggers("tbl_orders", "orders", triggers)],
                views,
                vec![materialized_view("mv_m", "m", "SELECT 1", matview_indexes)],
                functions,
                procedures,
            )
        };
        let change_set = diff(
            &[build(PERMUTATION_BASE)],
            &[],
            &[build(PERMUTATION_TARGET)],
            &[],
        );
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Trigger, ChangeOp::Create, "d".to_string()),
                (EntityKind::Trigger, ChangeOp::Drop, "b".to_string()),
                (EntityKind::View, ChangeOp::Create, "vd".to_string()),
                (EntityKind::View, ChangeOp::Drop, "vb".to_string()),
                (EntityKind::Index, ChangeOp::Create, "m_d".to_string()),
                (EntityKind::Index, ChangeOp::Drop, "m_b".to_string()),
                (EntityKind::Function, ChangeOp::Create, "fd".to_string()),
                (EntityKind::Function, ChangeOp::Drop, "fb".to_string()),
                (EntityKind::Procedure, ChangeOp::Create, "pd".to_string()),
                (EntityKind::Procedure, ChangeOp::Drop, "pb".to_string()),
            ]
        );
    }

    /// A standalone sequence's compared fields, varied one at a time from
    /// [`SEQUENCE_BASE`] by struct update.
    #[derive(Clone)]
    struct SequenceFields {
        data_type: &'static str,
        unlogged: bool,
        start: i64,
        increment: i64,
        min: i64,
        max: i64,
        cache: i64,
        cycle: bool,
        owned_by: Option<(&'static str, bool)>,
        comment: Option<&'static str>,
    }

    const SEQUENCE_BASE: SequenceFields = SequenceFields {
        data_type: "bigint",
        unlogged: false,
        start: 1,
        increment: 1,
        min: 1,
        max: i64::MAX,
        cache: 1,
        cycle: false,
        owned_by: Some(("sales.orders.id", false)),
        comment: None,
    };

    impl SequenceFields {
        fn build(&self, id_value: &str, name_value: &str) -> Sequence {
            Sequence::new(
                id(id_value),
                name(name_value),
                data_type(self.data_type),
                self.unlogged,
                self.start,
                self.increment,
                self.min,
                self.max,
                self.cache,
                self.cycle,
                self.owned_by
                    .map(|(target, external)| Reference::new(target, external).unwrap()),
                self.comment.map(str::to_string),
            )
        }
    }

    #[derive(Clone)]
    struct DomainFields {
        base_type: &'static str,
        collation: Option<&'static str>,
        not_null: bool,
        default: Option<&'static str>,
        checks: &'static [(Option<&'static str>, &'static str, bool)],
        comment: Option<&'static str>,
    }

    const DOMAIN_BASE: DomainFields = DomainFields {
        base_type: "text",
        collation: None,
        not_null: false,
        default: None,
        checks: &[(Some("email_shape"), "VALUE ~ '@'", false)],
        comment: None,
    };

    impl DomainFields {
        fn build(&self, id_value: &str, name_value: &str) -> DomainType {
            DomainType::new(
                id(id_value),
                name(name_value),
                data_type(self.base_type),
                self.collation.map(str::to_string),
                self.not_null,
                self.default.map(str::to_string),
                self.checks
                    .iter()
                    .map(|&(check_name, expression, not_valid)| {
                        DomainCheckConstraint::new(check_name.map(name), expression, not_valid)
                    })
                    .collect(),
                self.comment.map(str::to_string),
            )
        }
    }

    #[derive(Clone)]
    struct PolicyFields {
        permissive: bool,
        command: PolicyCommand,
        roles: &'static [&'static str],
        using: Option<&'static str>,
        with_check: Option<&'static str>,
        comment: Option<&'static str>,
    }

    const POLICY_BASE: PolicyFields = PolicyFields {
        permissive: true,
        command: PolicyCommand::All,
        roles: &["app"],
        using: Some("owner = current_user"),
        with_check: None,
        comment: None,
    };

    impl PolicyFields {
        fn build(&self, id_value: &str, name_value: &str) -> RlsPolicy {
            RlsPolicy::new(
                id(id_value),
                name(name_value),
                self.permissive,
                self.command,
                self.roles.iter().map(|role| role.to_string()).collect(),
                self.using.map(str::to_string),
                self.with_check.map(str::to_string),
                self.comment.map(str::to_string),
            )
        }
    }

    /// A table's row-security flags and partition facets; every other
    /// table field is fixed.
    #[derive(Clone)]
    struct TableFacets {
        row_security: (bool, bool),
        partitioning: Option<(PartitionStrategy, &'static [&'static str])>,
        membership: Option<(&'static str, bool, &'static str, bool)>,
        policies: Vec<RlsPolicy>,
    }

    fn plain_facets() -> TableFacets {
        TableFacets {
            row_security: (false, false),
            partitioning: None,
            membership: None,
            policies: vec![],
        }
    }

    impl TableFacets {
        fn build(&self, id_value: &str, name_value: &str) -> Table {
            Table::new(
                id(id_value),
                name(name_value),
                None,
                false,
                vec![column(
                    &format!("{id_value}_col"),
                    "id",
                    "integer",
                    true,
                    None,
                )],
                vec![],
                vec![],
                vec![],
                RowSecurity::new(self.row_security.0, self.row_security.1),
                self.policies.clone(),
                self.partitioning.map(|(strategy, key)| {
                    Partitioning::new(strategy, key.iter().map(|k| k.to_string()).collect())
                }),
                self.membership
                    .map(|(parent, external, bound, is_default)| {
                        PartitionMembership::new(
                            Reference::new(parent, external).unwrap(),
                            bound,
                            is_default,
                        )
                    }),
            )
        }
    }

    #[derive(Clone)]
    struct ExtensionFields {
        version: &'static str,
        relocatable: bool,
        install_schema: (&'static str, bool),
        comment: Option<&'static str>,
    }

    const EXTENSION_BASE: ExtensionFields = ExtensionFields {
        version: "1.6",
        relocatable: true,
        install_schema: ("public", false),
        comment: None,
    };

    impl ExtensionFields {
        fn build(&self, id_value: &str, name_value: &str) -> Extension {
            Extension::new(
                id(id_value),
                name(name_value),
                ExtensionVersion::new(self.version).unwrap(),
                self.relocatable,
                Reference::new(self.install_schema.0, self.install_schema.1).unwrap(),
                self.comment.map(str::to_string),
            )
        }
    }

    fn enum_type(id_value: &str, name_value: &str, labels: &[&str]) -> EnumType {
        EnumType::new(
            id(id_value),
            name(name_value),
            labels.iter().map(|label| label.to_string()).collect(),
            None,
        )
    }

    /// `attributes` as (name, type, collation, comment).
    fn composite(
        id_value: &str,
        name_value: &str,
        attributes: &[(&str, &str, Option<&str>, Option<&str>)],
        comment: Option<&str>,
    ) -> CompositeType {
        CompositeType::new(
            id(id_value),
            name(name_value),
            attributes
                .iter()
                .map(|&(attribute, type_value, collation, attribute_comment)| {
                    CompositeAttribute::new(
                        name(attribute),
                        data_type(type_value),
                        collation.map(str::to_string),
                        attribute_comment.map(str::to_string),
                    )
                })
                .collect(),
            comment.map(str::to_string),
        )
    }

    fn schema_with_types(
        id_value: &str,
        sequences: Vec<Sequence>,
        enum_types: Vec<EnumType>,
        domain_types: Vec<DomainType>,
        composite_types: Vec<CompositeType>,
        tables: Vec<Table>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(id_value),
            name("sales"),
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

    /// `sales` holding one of each task-5 schema-scoped kind and a table
    /// with one RLS policy; `prefix` mints every id, `external` sets every
    /// reference's selection flag.
    fn sales_with_task_5_kinds(prefix: &str, external: bool) -> SchemaModel {
        let mut facets = plain_facets();
        facets.row_security = (true, false);
        facets.policies = vec![POLICY_BASE.build(&format!("{prefix}_pol"), "pol")];
        facets.membership = Some(("sales.parent", external, "DEFAULT", true));
        schema_with_types(
            &format!("{prefix}_sales"),
            vec![
                SequenceFields {
                    owned_by: Some(("sales.orders.id", external)),
                    ..SEQUENCE_BASE
                }
                .build(&format!("{prefix}_q"), "q"),
            ],
            vec![enum_type(&format!("{prefix}_e"), "e", &["a", "b"])],
            vec![DOMAIN_BASE.build(&format!("{prefix}_d"), "d")],
            vec![composite(
                &format!("{prefix}_c"),
                "c",
                &[("street", "text", None, None)],
                None,
            )],
            vec![facets.build(&format!("{prefix}_orders"), "orders")],
        )
    }

    fn citext(prefix: &str, external: bool) -> Extension {
        ExtensionFields {
            install_schema: ("public", external),
            ..EXTENSION_BASE
        }
        .build(&format!("{prefix}_citext"), "citext")
    }

    #[test]
    fn created_schema_creates_task_5_kinds_before_its_tables() {
        let change_set = diff(&[], &[], &[sales_with_task_5_kinds("x", false)], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Schema, ChangeOp::Create, "sales".to_string()),
                (EntityKind::Sequence, ChangeOp::Create, "q".to_string()),
                (EntityKind::Enum, ChangeOp::Create, "e".to_string()),
                (EntityKind::Domain, ChangeOp::Create, "d".to_string()),
                (EntityKind::Composite, ChangeOp::Create, "c".to_string()),
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::RlsPolicy, ChangeOp::Create, "pol".to_string()),
            ]
        );
        assert_eq!(
            parent_of(&change_set, EntityKind::RlsPolicy),
            vec![Some("orders".to_string())]
        );
        for kind in [
            EntityKind::Sequence,
            EntityKind::Enum,
            EntityKind::Domain,
            EntityKind::Composite,
        ] {
            assert_eq!(parent_of(&change_set, kind), vec![None]);
        }
    }

    #[test]
    fn dropped_schema_drops_task_5_kinds_in_reverse() {
        let change_set = diff(&[sales_with_task_5_kinds("x", false)], &[], &[], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::RlsPolicy, ChangeOp::Drop, "pol".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
                (EntityKind::Composite, ChangeOp::Drop, "c".to_string()),
                (EntityKind::Domain, ChangeOp::Drop, "d".to_string()),
                (EntityKind::Enum, ChangeOp::Drop, "e".to_string()),
                (EntityKind::Sequence, ChangeOp::Drop, "q".to_string()),
                (EntityKind::Schema, ChangeOp::Drop, "sales".to_string()),
            ]
        );
    }

    // Re-minted ids and flipped selection flags (sequence `owned_by`,
    // partition parent, extension install schema) diff empty.
    #[test]
    fn reminted_task_5_ids_and_flipped_selection_flags_diff_empty() {
        let change_set = diff(
            &[sales_with_task_5_kinds("base", false)],
            &[citext("base", false)],
            &[sales_with_task_5_kinds("target", true)],
            &[citext("target", true)],
        );
        assert!(change_set.is_empty(), "{change_set:?}");
    }

    #[test]
    fn extensions_are_created_altered_and_dropped_by_name() {
        let created = diff(&[], &[], &[], &[citext("t", false)]);
        assert_eq!(created.changes().len(), 1);
        let change = &created.changes()[0];
        assert_eq!(change.op(), ChangeOp::Create);
        assert_eq!(change.identity().kind(), EntityKind::Extension);
        assert_eq!(change.identity().name().as_str(), "citext");
        assert_eq!(
            change.identity().schema().as_str(),
            "public",
            "an extension addresses its install schema"
        );
        assert!(change.identity().parent_table().is_none());

        let dropped = diff(&[], &[citext("b", false)], &[], &[]);
        assert_eq!(dropped.changes().len(), 1);
        assert_eq!(dropped.changes()[0].op(), ChangeOp::Drop);
        assert_eq!(dropped.changes()[0].identity().id().as_str(), "b_citext");

        let moved = ExtensionFields {
            install_schema: ("ext", false),
            ..EXTENSION_BASE
        }
        .build("t_citext", "citext");
        let altered = diff(&[], &[citext("b", false)], &[], &[moved]);
        assert_eq!(altered.changes().len(), 1);
        let identity = altered.changes()[0].identity();
        assert_eq!(altered.changes()[0].op(), ChangeOp::Alter);
        assert_eq!(
            identity.id().as_str(),
            "t_citext",
            "an Alter carries the target"
        );
        assert_eq!(identity.schema().as_str(), "ext");
    }

    /// The one change `diff([], base, [], [target])` yields, as
    /// (op, name, id, schema).
    fn only_extension_change(
        base: Extension,
        target: Extension,
    ) -> (ChangeOp, String, String, String) {
        let change_set = diff(&[], &[base], &[], &[target]);
        assert_eq!(change_set.changes().len(), 1, "{change_set:?}");
        let change = &change_set.changes()[0];
        let identity = change.identity();
        assert_eq!(identity.kind(), EntityKind::Extension);
        (
            change.op(),
            identity.name().as_str().to_string(),
            identity.id().as_str().to_string(),
            identity.schema().as_str().to_string(),
        )
    }

    #[test]
    fn extension_attribute_change_alters_only_that_extension() {
        let base = || EXTENSION_BASE.build("b_x", "x");
        for (field, changed, schema_name) in [
            (
                "version",
                ExtensionFields {
                    version: "1.7",
                    ..EXTENSION_BASE
                },
                "public",
            ),
            (
                "relocatable",
                ExtensionFields {
                    relocatable: false,
                    ..EXTENSION_BASE
                },
                "public",
            ),
            (
                "install_schema",
                ExtensionFields {
                    install_schema: ("ext", false),
                    ..EXTENSION_BASE
                },
                "ext",
            ),
            (
                "comment",
                ExtensionFields {
                    comment: Some("case-insensitive text"),
                    ..EXTENSION_BASE
                },
                "public",
            ),
        ] {
            assert_eq!(
                only_extension_change(base(), changed.build("t_x", "x")),
                (
                    ChangeOp::Alter,
                    "x".to_string(),
                    "t_x".to_string(),
                    schema_name.to_string()
                ),
                "extension {field}"
            );
        }
    }

    /// Asserts that `changed`, built with every field of `base` but one,
    /// yields exactly one Alter of `kind` named `name_value` carrying
    /// `target_id` and `parent`.
    fn assert_one_alter(
        field: &str,
        base: &SchemaModel,
        changed: SchemaModel,
        kind: EntityKind,
        name_value: &str,
        target_id: &str,
        parent: Option<&str>,
    ) {
        assert_eq!(
            only_change(base, changed),
            (
                kind,
                ChangeOp::Alter,
                name_value.to_string(),
                target_id.to_string(),
                parent.map(str::to_string)
            ),
            "{kind:?} {field}"
        );
    }

    #[test]
    fn sequence_attribute_change_alters_only_that_sequence() {
        let one = |fields: SequenceFields, id_value: &str| {
            schema_with_types(
                "sch_sales",
                vec![fields.build(id_value, "q")],
                vec![],
                vec![],
                vec![],
                vec![],
            )
        };
        let base = one(SEQUENCE_BASE, "b_q");
        for (field, changed) in [
            (
                "data_type",
                SequenceFields {
                    data_type: "integer",
                    ..SEQUENCE_BASE
                },
            ),
            (
                "unlogged",
                SequenceFields {
                    unlogged: true,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "start_value",
                SequenceFields {
                    start: 100,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "increment_by",
                SequenceFields {
                    increment: 5,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "min_value",
                SequenceFields {
                    min: 0,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "max_value",
                SequenceFields {
                    max: 999,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "cache_size",
                SequenceFields {
                    cache: 20,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "cycle",
                SequenceFields {
                    cycle: true,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "owned_by",
                SequenceFields {
                    owned_by: Some(("sales.orders.code", false)),
                    ..SEQUENCE_BASE
                },
            ),
            (
                "owned_by presence",
                SequenceFields {
                    owned_by: None,
                    ..SEQUENCE_BASE
                },
            ),
            (
                "comment",
                SequenceFields {
                    comment: Some("invoice numbers"),
                    ..SEQUENCE_BASE
                },
            ),
        ] {
            assert_one_alter(
                field,
                &base,
                one(changed, "t_q"),
                EntityKind::Sequence,
                "q",
                "t_q",
                None,
            );
        }
        // `owned_by` compares by qualified name, never by its selection flag.
        let flipped = SequenceFields {
            owned_by: Some(("sales.orders.id", true)),
            ..SEQUENCE_BASE
        };
        assert!(
            diff(
                std::slice::from_ref(&base),
                &[],
                &[one(flipped, "t_q")],
                &[]
            )
            .is_empty()
        );
    }

    // Enum labels are ordered (`enumsortorder`): a reorder, an added
    // label, and a renamed label are each an Alter of the enum, compared
    // on the list as stored.
    #[test]
    fn enum_attribute_change_alters_only_that_enum() {
        let one =
            |e: EnumType| schema_with_types("sch_sales", vec![], vec![e], vec![], vec![], vec![]);
        let base = one(enum_type("b_e", "status", &["new", "paid", "shipped"]));
        assert!(
            diff(
                std::slice::from_ref(&base),
                &[],
                &[one(enum_type("t_e", "status", &["new", "paid", "shipped"]))],
                &[]
            )
            .is_empty()
        );
        for (field, labels) in [
            ("values reordered", &["paid", "new", "shipped"][..]),
            ("value added", &["new", "paid", "shipped", "returned"][..]),
            ("value renamed", &["new", "settled", "shipped"][..]),
        ] {
            assert_one_alter(
                field,
                &base,
                one(enum_type("t_e", "status", labels)),
                EntityKind::Enum,
                "status",
                "t_e",
                None,
            );
        }
        let commented = EnumType::new(
            id("t_e"),
            name("status"),
            vec!["new".to_string(), "paid".to_string(), "shipped".to_string()],
            Some("order lifecycle".to_string()),
        );
        assert_one_alter(
            "comment",
            &base,
            one(commented),
            EntityKind::Enum,
            "status",
            "t_e",
            None,
        );
    }

    #[test]
    fn domain_attribute_change_alters_only_that_domain() {
        let one = |fields: DomainFields, id_value: &str| {
            schema_with_types(
                "sch_sales",
                vec![],
                vec![],
                vec![fields.build(id_value, "email")],
                vec![],
                vec![],
            )
        };
        let base = one(DOMAIN_BASE, "b_d");
        for (field, changed) in [
            (
                "base_type",
                DomainFields {
                    base_type: "varchar(320)",
                    ..DOMAIN_BASE
                },
            ),
            (
                "collation",
                DomainFields {
                    collation: Some("C"),
                    ..DOMAIN_BASE
                },
            ),
            (
                "not_null",
                DomainFields {
                    not_null: true,
                    ..DOMAIN_BASE
                },
            ),
            (
                "default_expression",
                DomainFields {
                    default: Some("'nobody@example.com'"),
                    ..DOMAIN_BASE
                },
            ),
            (
                "check name",
                DomainFields {
                    checks: &[(None, "VALUE ~ '@'", false)],
                    ..DOMAIN_BASE
                },
            ),
            (
                "check expression",
                DomainFields {
                    checks: &[(Some("email_shape"), "VALUE ~ '@.'", false)],
                    ..DOMAIN_BASE
                },
            ),
            (
                "check not_valid",
                DomainFields {
                    checks: &[(Some("email_shape"), "VALUE ~ '@'", true)],
                    ..DOMAIN_BASE
                },
            ),
            (
                "check added",
                DomainFields {
                    checks: &[
                        (Some("email_shape"), "VALUE ~ '@'", false),
                        (None, "length(VALUE) < 320", false),
                    ],
                    ..DOMAIN_BASE
                },
            ),
            (
                "comment",
                DomainFields {
                    comment: Some("an e-mail address"),
                    ..DOMAIN_BASE
                },
            ),
        ] {
            assert_one_alter(
                field,
                &base,
                one(changed, "t_d"),
                EntityKind::Domain,
                "email",
                "t_d",
                None,
            );
        }
    }

    #[test]
    fn composite_attribute_change_alters_only_that_composite() {
        let one = |c: CompositeType| {
            schema_with_types("sch_sales", vec![], vec![], vec![], vec![c], vec![])
        };
        let street = ("street", "text", None, None);
        let base = one(composite("b_c", "address", &[street], None));
        for (field, attributes, comment) in [
            ("attribute name", vec![("road", "text", None, None)], None),
            (
                "attribute type",
                vec![("street", "varchar", None, None)],
                None,
            ),
            (
                "attribute collation",
                vec![("street", "text", Some("C"), None)],
                None,
            ),
            (
                "attribute comment",
                vec![("street", "text", None, Some("line one"))],
                None,
            ),
            (
                "attribute added",
                vec![street, ("city", "text", None, None)],
                None,
            ),
            ("comment", vec![street], Some("postal address")),
        ] {
            assert_one_alter(
                field,
                &base,
                one(composite("t_c", "address", &attributes, comment)),
                EntityKind::Composite,
                "address",
                "t_c",
                None,
            );
        }
    }

    #[test]
    fn rls_policy_attribute_change_alters_only_that_policy() {
        let orders = |policy: RlsPolicy| {
            let mut facets = plain_facets();
            facets.policies = vec![policy];
            schema_with_types(
                "sch_sales",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![facets.build("tbl_orders", "orders")],
            )
        };
        let base = orders(POLICY_BASE.build("b_pol", "owner_only"));
        for (field, changed) in [
            (
                "permissive",
                PolicyFields {
                    permissive: false,
                    ..POLICY_BASE
                },
            ),
            (
                "command",
                PolicyFields {
                    command: PolicyCommand::Select,
                    ..POLICY_BASE
                },
            ),
            (
                "roles",
                PolicyFields {
                    roles: &["app", "audit"],
                    ..POLICY_BASE
                },
            ),
            (
                "using_expression",
                PolicyFields {
                    using: Some("owner = session_user"),
                    ..POLICY_BASE
                },
            ),
            (
                "with_check_expression",
                PolicyFields {
                    with_check: Some("owner = current_user"),
                    ..POLICY_BASE
                },
            ),
            (
                "comment",
                PolicyFields {
                    comment: Some("tenants see their own rows"),
                    ..POLICY_BASE
                },
            ),
        ] {
            assert_one_alter(
                field,
                &base,
                orders(changed.build("t_pol", "owner_only")),
                EntityKind::RlsPolicy,
                "owner_only",
                "t_pol",
                Some("orders"),
            );
        }
    }

    /// A trigger on `orders` firing on `events`, `UPDATE OF columns`, and
    /// passing `arguments`; every other field fixed.
    fn trigger_firing(
        id_value: &str,
        events: &[TriggerEvent],
        columns: &[&str],
        arguments: &[&str],
    ) -> Trigger {
        Trigger::new(
            id(id_value),
            name("orders_audit"),
            TriggerTiming::After,
            events.to_vec(),
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            arguments.iter().map(|a| a.to_string()).collect(),
            Some(columns.iter().map(|c| c.to_string()).collect()),
            None,
            None,
            None,
            true,
            None,
            None,
        )
    }

    fn view_reading(id_value: &str, dependencies: &[&str]) -> View {
        View::new(
            id(id_value),
            name("v"),
            vec![ViewColumn::new(name("id"), data_type("integer"), None)],
            definition("SELECT 1"),
            dependencies
                .iter()
                .map(|d| Reference::new(*d, false).unwrap())
                .collect(),
            None,
            false,
            false,
            None,
        )
    }

    fn matview_reading(id_value: &str, dependencies: &[&str]) -> MaterializedView {
        MaterializedView::new(
            id(id_value),
            name("m"),
            vec![ViewColumn::new(name("id"), data_type("integer"), None)],
            definition("SELECT 2"),
            dependencies
                .iter()
                .map(|d| Reference::new(*d, false).unwrap())
                .collect(),
            true,
            vec![],
            None,
        )
    }

    fn function_configured(id_value: &str, config: &[&str]) -> Function {
        Function::new(
            id(id_value),
            name("f"),
            vec![],
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Definer,
            config.iter().map(|c| c.to_string()).collect(),
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 3").unwrap(),
            None,
        )
    }

    fn procedure_configured(id_value: &str, config: &[&str]) -> Procedure {
        Procedure::new(
            id(id_value),
            name("p"),
            vec![],
            Language::new("sql").unwrap(),
            RoutineSecurity::Definer,
            config.iter().map(|c| c.to_string()).collect(),
            SourceCode::new("SELECT 4").unwrap(),
            None,
        )
    }

    /// One `sales` schema holding exactly the given entities.
    fn sales_holding(
        prefix: &str,
        trigger: Trigger,
        policy: RlsPolicy,
        domain: DomainType,
        composite_type: CompositeType,
        routines: (Function, Procedure),
        views: (View, MaterializedView),
    ) -> SchemaModel {
        let table = Table::new(
            id(&format!("{prefix}_orders")),
            name("orders"),
            None,
            false,
            vec![column(
                &format!("{prefix}_col"),
                "id",
                "integer",
                true,
                None,
            )],
            vec![],
            vec![],
            vec![trigger],
            RowSecurity::new(true, false),
            vec![policy],
            None,
            None,
        );
        SchemaModel::new(
            id(&format!("{prefix}_sales")),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![domain],
            vec![composite_type],
            vec![table],
            vec![views.0],
            vec![views.1],
            vec![routines.0],
            vec![routines.1],
        )
    }

    /// Normalization interplay (task 7): a list whose order PostgreSQL
    /// gives no meaning compares as a multiset, so a model and a database
    /// holding it in another order diff empty (spec.md: an identical
    /// database yields an empty script). Trigger events (`OR`-combined,
    /// one `tgtype` bitmask), `UPDATE OF` columns (fires when any listed
    /// column is a target), view and materialized-view dependencies
    /// (derived from `pg_depend`), RLS policy roles (`TO` list), domain
    /// checks (tested in alphabetical order by name, whatever order they
    /// were declared in), routine `SET` clauses (one setting per name), and
    /// a foreign key's `ON DELETE SET DEFAULT` column list (the columns to
    /// reset). Duplicates still count.
    #[test]
    fn set_meaning_lists_compare_in_any_order() {
        use TriggerEvent::{Delete, Insert, Update};
        let checks = [
            (Some("email_shape"), "VALUE ~ '@'", false),
            (Some("email_length"), "length(VALUE) < 320", true),
        ];
        let config = ["search_path=pg_catalog, pg_temp", "work_mem=64MB"];
        let build = |prefix: &str, reversed: bool| {
            let order = |items: &[&'static str]| -> Vec<&'static str> {
                let mut items = items.to_vec();
                if reversed {
                    items.reverse();
                }
                items
            };
            let events = if reversed {
                vec![Delete, Update, Insert]
            } else {
                vec![Insert, Update, Delete]
            };
            let mut domain_checks = checks.to_vec();
            if reversed {
                domain_checks.reverse();
            }
            let domain = DomainType::new(
                id(&format!("{prefix}_d")),
                name("email"),
                data_type("text"),
                None,
                false,
                None,
                domain_checks
                    .iter()
                    .map(|&(n, e, v)| DomainCheckConstraint::new(n.map(name), e, v))
                    .collect(),
                None,
            );
            let policy = RlsPolicy::new(
                id(&format!("{prefix}_pol")),
                name("owner_only"),
                true,
                PolicyCommand::All,
                order(&["app", "audit", "report"])
                    .iter()
                    .map(|role| role.to_string())
                    .collect(),
                Some("owner = current_user".to_string()),
                None,
                None,
            );
            sales_holding(
                prefix,
                trigger_firing(
                    &format!("{prefix}_trg"),
                    &events,
                    &order(&["id", "status", "total"]),
                    &["a", "b"],
                ),
                policy,
                domain,
                composite(
                    &format!("{prefix}_c"),
                    "address",
                    &[("street", "text", None, None), ("city", "text", None, None)],
                    None,
                ),
                (
                    function_configured(&format!("{prefix}_f"), &order(&config)),
                    procedure_configured(&format!("{prefix}_p"), &order(&config)),
                ),
                (
                    view_reading(
                        &format!("{prefix}_v"),
                        &order(&["sales.customers", "sales.orders"]),
                    ),
                    matview_reading(
                        &format!("{prefix}_m"),
                        &order(&["sales.customers", "sales.orders"]),
                    ),
                ),
            )
        };
        let base = build("b", false);
        let change_set = diff(std::slice::from_ref(&base), &[], &[build("t", true)], &[]);
        assert!(
            change_set.is_empty() && change_set.warnings().is_empty(),
            "{:?}",
            summaries(&change_set)
        );

        // Multiplicity still counts: a duplicated element is a change.
        let duplicated = |prefix: &str, roles: &'static [&'static str]| {
            let mut facets = plain_facets();
            facets.policies = vec![
                PolicyFields {
                    roles,
                    ..POLICY_BASE
                }
                .build(&format!("{prefix}_pol"), "owner_only"),
            ];
            schema_with_types(
                &format!("{prefix}_sales"),
                vec![],
                vec![],
                vec![],
                vec![],
                vec![facets.build(&format!("{prefix}_orders"), "orders")],
            )
        };
        assert_one_alter(
            "roles duplicated",
            &duplicated("b", &["app", "audit"]),
            duplicated("t", &["app", "app", "audit"]),
            EntityKind::RlsPolicy,
            "owner_only",
            "t_pol",
            Some("orders"),
        );
        // A target holding every base element plus more is a change too.
        assert_one_alter(
            "roles extended",
            &duplicated("b", &["app"]),
            duplicated("t", &["app", "audit"]),
            EntityKind::RlsPolicy,
            "owner_only",
            "t_pol",
            Some("orders"),
        );

        // A foreign key's `ON DELETE SET DEFAULT (..)` column list, like its
        // `SET NULL` twin, names the columns to reset, not a sequence.
        let set_default = |id_value: &str, reset: &[&str]| {
            orders_with(
                vec![Constraint::new(
                    id(id_value),
                    name("orders_customer_fk"),
                    ConstraintKind::ForeignKey {
                        columns: vec!["customer_id".to_string(), "region_id".to_string()],
                        referenced_table: Reference::new("crm.customers", false).unwrap(),
                        referenced_columns: vec!["id".to_string(), "region_id".to_string()],
                        on_delete: DeleteAction::SetDefault {
                            columns: Some(reset.iter().map(|c| c.to_string()).collect()),
                        },
                        on_update: ReferentialAction::NoAction,
                        match_type: MatchType::Simple,
                        deferrability: Deferrability::NotDeferrable,
                        not_valid: false,
                    },
                )],
                vec![],
            )
        };
        let set_default_change = diff(
            &[set_default("fk_b", &["customer_id", "region_id"])],
            &[],
            &[set_default("fk_t", &["region_id", "customer_id"])],
            &[],
        );
        assert!(
            set_default_change.is_empty() && set_default_change.warnings().is_empty(),
            "{:?}",
            summaries(&set_default_change)
        );
    }

    /// The boundary of [`set_meaning_lists_compare_in_any_order`]: a list
    /// whose order PostgreSQL keeps meaningful still alters on a reorder —
    /// trigger arguments (`TG_ARGV` positions), composite attributes
    /// (declaration order is the row layout), and enum labels
    /// (`enum_attribute_change_alters_only_that_enum`).
    #[test]
    fn ordered_lists_still_alter_on_a_reorder() {
        let on_orders = |prefix: &str, arguments: &[&str]| {
            schema_of(
                &format!("{prefix}_sales"),
                vec![table_with_triggers(
                    &format!("{prefix}_orders"),
                    "orders",
                    vec![trigger_firing(
                        &format!("{prefix}_trg"),
                        &[TriggerEvent::Insert],
                        &["id"],
                        arguments,
                    )],
                )],
                vec![],
                vec![],
                vec![],
                vec![],
            )
        };
        assert_one_alter(
            "trigger arguments reordered",
            &on_orders("b", &["a", "b"]),
            on_orders("t", &["b", "a"]),
            EntityKind::Trigger,
            "orders_audit",
            "t_trg",
            Some("orders"),
        );
        let address = |prefix: &str, attributes: &[(&str, &str, Option<&str>, Option<&str>)]| {
            schema_with_types(
                &format!("{prefix}_sales"),
                vec![],
                vec![],
                vec![],
                vec![composite(
                    &format!("{prefix}_c"),
                    "address",
                    attributes,
                    None,
                )],
                vec![],
            )
        };
        let (street, city) = (("street", "text", None, None), ("city", "text", None, None));
        assert_one_alter(
            "composite attributes reordered",
            &address("b", &[street, city]),
            address("t", &[city, street]),
            EntityKind::Composite,
            "address",
            "t_c",
            None,
        );
    }

    /// `sales` as introspection records it from PostgreSQL 17: every
    /// expression field holds the text the adapter's own deparse call
    /// returns — `pg_get_constraintdef(oid, true)` with its `CHECK (..)`
    /// unwrapped, pretty `pg_get_expr` for the column default, the
    /// `WHEN (..)` body of `pg_get_triggerdef(oid, true)`, pretty
    /// `pg_get_viewdef`, and non-pretty `pg_get_expr` for the policy, which
    /// keeps its outer parentheses — except the check, which is
    /// `amount_check`; `prefix` mints every id and `permuted` reverses
    /// every order-free list.
    fn deparsed_sales(prefix: &str, permuted: bool, amount_check: &str) -> SchemaModel {
        let order = |items: &[&str]| -> Vec<String> {
            let mut items: Vec<String> = items.iter().map(|item| item.to_string()).collect();
            if permuted {
                items.reverse();
            }
            items
        };
        let events = if permuted {
            vec![TriggerEvent::Update, TriggerEvent::Insert]
        } else {
            vec![TriggerEvent::Insert, TriggerEvent::Update]
        };
        let trigger = Trigger::new(
            id(&format!("{prefix}_trg")),
            name("orders_audit"),
            TriggerTiming::After,
            events,
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            vec!["orders".to_string()],
            None,
            Some("new.amount > 0::numeric".to_string()),
            None,
            None,
            true,
            None,
            None,
        );
        let policy = RlsPolicy::new(
            id(&format!("{prefix}_pol")),
            name("owner_only"),
            true,
            PolicyCommand::All,
            order(&["app", "report"]),
            Some("(owner = CURRENT_USER)".to_string()),
            None,
            None,
        );
        let orders = Table::new(
            id(&format!("{prefix}_orders")),
            name("orders"),
            None,
            false,
            vec![
                column(&format!("{prefix}_id"), "id", "integer", true, None),
                column(
                    &format!("{prefix}_amount"),
                    "amount",
                    "numeric",
                    false,
                    None,
                ),
                Column::new(
                    id(&format!("{prefix}_status")),
                    name("status"),
                    data_type("text"),
                    None,
                    true,
                    ColumnGenerationRule::DefaultExpression("'pending'::text".to_string()),
                    None,
                ),
            ],
            vec![check(
                &format!("{prefix}_chk"),
                "orders_amount_check",
                amount_check,
            )],
            vec![],
            vec![trigger],
            RowSecurity::new(true, false),
            vec![policy],
            None,
            None,
        );
        let email = DomainType::new(
            id(&format!("{prefix}_d")),
            name("email"),
            data_type("text"),
            None,
            false,
            None,
            vec![DomainCheckConstraint::new(
                Some(name("email_shape")),
                "VALUE ~ '@'::text",
                false,
            )],
            None,
        );
        let paid = View::new(
            id(&format!("{prefix}_v")),
            name("paid_orders"),
            vec![ViewColumn::new(name("id"), data_type("integer"), None)],
            definition(" SELECT id\n   FROM sales.orders\n  WHERE amount > 0::numeric;"),
            order(&["sales.orders", "sales.customers"])
                .iter()
                .map(|dependency| Reference::new(dependency.as_str(), false).unwrap())
                .collect(),
            None,
            false,
            false,
            None,
        );
        SchemaModel::new(
            id(&format!("{prefix}_sales")),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![email],
            vec![],
            vec![orders],
            vec![paid],
            vec![],
            vec![],
            vec![],
        )
    }

    /// Normalization interplay (task 7), the literal criterion: a model
    /// and its re-imported copy — every expression field from the same
    /// `pg_get_*` rendering, ids re-minted, order-free lists permuted —
    /// diff empty (spec.md: an identical database yields an empty script).
    /// The documented limit (`docs/decisions.md`,
    /// `edited-expression-text-compared-as-stored`): text compares as
    /// stored, so a user's own spelling of one expression the server
    /// deparses differently is one Alter of its entity.
    #[test]
    fn server_form_states_diff_empty_and_an_edited_spelling_alters() {
        let server_form = "amount >= 0::numeric";
        let model = deparsed_sales("b", false, server_form);
        let change_set = diff(
            std::slice::from_ref(&model),
            &[],
            &[deparsed_sales("t", true, server_form)],
            &[],
        );
        assert!(
            change_set.is_empty() && change_set.warnings().is_empty(),
            "{:?}",
            summaries(&change_set)
        );

        assert_one_alter(
            "check expression as the user typed it",
            &model,
            deparsed_sales("t", true, "amount >= 0"),
            EntityKind::Constraint,
            "orders_amount_check",
            "t_chk",
            Some("orders"),
        );
    }

    // Row-security flags and partition facets live on the Table shape
    // (model-files.md, Table): each is a Table Alter, so attaching or
    // detaching a partition never drops and recreates the table.
    #[test]
    fn table_row_security_and_partition_change_alters_only_the_table() {
        let one = |facets: TableFacets, id_value: &str| {
            schema_with_types(
                "sch_sales",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![facets.build(id_value, "orders")],
            )
        };
        let mut partitioned = plain_facets();
        partitioned.partitioning = Some((PartitionStrategy::Range, &["order_date"]));
        let mut member = plain_facets();
        member.membership = Some(("sales.all_orders", false, "FOR VALUES IN (1)", false));
        let with = |facets: &TableFacets, edit: &dyn Fn(&mut TableFacets)| {
            let mut changed = facets.clone();
            edit(&mut changed);
            changed
        };
        for (field, base, changed) in [
            (
                "row_security enabled",
                plain_facets(),
                with(&plain_facets(), &|f| f.row_security.0 = true),
            ),
            (
                "row_security forced",
                plain_facets(),
                with(&plain_facets(), &|f| f.row_security.1 = true),
            ),
            ("partitioning presence", plain_facets(), partitioned.clone()),
            (
                "partition strategy",
                partitioned.clone(),
                with(&partitioned, &|f| {
                    f.partitioning = Some((PartitionStrategy::List, &["order_date"]));
                }),
            ),
            (
                "partition key",
                partitioned.clone(),
                with(&partitioned, &|f| {
                    f.partitioning = Some((PartitionStrategy::Range, &["region", "order_date"]));
                }),
            ),
            ("membership presence", plain_facets(), member.clone()),
            (
                "membership parent",
                member.clone(),
                with(&member, &|f| {
                    f.membership = Some(("sales.old_orders", false, "FOR VALUES IN (1)", false));
                }),
            ),
            (
                "membership bound",
                member.clone(),
                with(&member, &|f| {
                    f.membership = Some(("sales.all_orders", false, "FOR VALUES IN (2)", false));
                }),
            ),
            (
                "membership default",
                member.clone(),
                with(&member, &|f| {
                    f.membership = Some(("sales.all_orders", false, "FOR VALUES IN (1)", true));
                }),
            ),
        ] {
            assert_one_alter(
                field,
                &one(base, "b_orders"),
                one(changed, "t_orders"),
                EntityKind::Table,
                "orders",
                "t_orders",
                None,
            );
        }
        // The partition parent compares by qualified name, never by its
        // selection flag.
        let flipped = with(&member, &|f| {
            f.membership = Some(("sales.all_orders", true, "FOR VALUES IN (1)", false));
        });
        assert!(
            diff(
                &[one(member.clone(), "b_orders")],
                &[],
                &[one(flipped, "t_orders")],
                &[]
            )
            .is_empty()
        );
    }

    // PostgreSQL accepts a partition whose parent lies in another schema;
    // the parent is a qualified reference, so moving it to a third schema
    // is one Alter of the partition, and a re-minted copy diffs empty.
    #[test]
    fn partition_with_a_parent_in_another_schema_alters_on_a_parent_move() {
        let partition = |parent: &'static str, external: bool, id_value: &str| {
            let mut facets = plain_facets();
            facets.membership = Some((parent, external, "FOR VALUES IN (2024)", false));
            schema_with_types(
                &format!("{id_value}_sales"),
                vec![],
                vec![],
                vec![],
                vec![],
                vec![facets.build(id_value, "orders_2024")],
            )
        };
        let base = partition("archive.orders", false, "b_p");
        assert!(
            diff(
                std::slice::from_ref(&base),
                &[],
                &[partition("archive.orders", true, "t_p")],
                &[]
            )
            .is_empty()
        );
        assert_one_alter(
            "parent schema",
            &base,
            partition("history.orders", false, "t_p"),
            EntityKind::Table,
            "orders_2024",
            "t_p",
            None,
        );
    }

    // An enum and a domain collide in `pg_type`'s (typname, typnamespace)
    // name space, and a table and a sequence in `pg_class`'s (relname,
    // relnamespace); each kind still pairs only within itself, so a kind
    // change under one name is a Drop of the old kind plus a Create of the
    // new.
    #[test]
    fn type_or_sequence_changing_kind_is_drop_and_create() {
        let as_enum = schema_with_types(
            "sch_sales",
            vec![],
            vec![enum_type("e_status", "status", &["new"])],
            vec![],
            vec![],
            vec![],
        );
        let as_domain = schema_with_types(
            "sch_sales",
            vec![],
            vec![],
            vec![DOMAIN_BASE.build("d_status", "status")],
            vec![],
            vec![],
        );
        assert_eq!(
            summaries(&diff(&[as_enum], &[], &[as_domain], &[])),
            vec![
                (EntityKind::Enum, ChangeOp::Drop, "status".to_string()),
                (EntityKind::Domain, ChangeOp::Create, "status".to_string()),
            ]
        );
        let as_table = schema_with_types(
            "sch_sales",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![plain_facets().build("tbl_counter", "counter")],
        );
        let as_sequence = schema_with_types(
            "sch_sales",
            vec![SEQUENCE_BASE.build("seq_counter", "counter")],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        assert_eq!(
            summaries(&diff(&[as_table], &[], &[as_sequence], &[])),
            vec![
                (
                    EntityKind::Sequence,
                    ChangeOp::Create,
                    "counter".to_string()
                ),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "counter".to_string()),
            ]
        );
    }

    #[test]
    fn permuted_task_5_kinds_pair_by_key_not_position() {
        let build = |names: [&'static str; 3]| -> (SchemaModel, Vec<Extension>) {
            let policies = names
                .iter()
                .map(|&n| {
                    PolicyFields {
                        using: Some(n),
                        ..POLICY_BASE
                    }
                    .build(&format!("pol_{n}"), n)
                })
                .collect();
            let mut facets = plain_facets();
            facets.policies = policies;
            let schema = schema_with_types(
                "sch_sales",
                names
                    .iter()
                    .map(|n| {
                        SequenceFields {
                            start: i64::from(n.as_bytes()[0]),
                            ..SEQUENCE_BASE
                        }
                        .build(&format!("seq_{n}"), &format!("q{n}"))
                    })
                    .collect(),
                names
                    .iter()
                    .map(|&n| enum_type(&format!("enm_{n}"), &format!("e{n}"), &[n]))
                    .collect(),
                names
                    .iter()
                    .map(|&n| {
                        DomainFields {
                            default: Some(n),
                            ..DOMAIN_BASE
                        }
                        .build(&format!("dom_{n}"), &format!("d{n}"))
                    })
                    .collect(),
                names
                    .iter()
                    .map(|n| {
                        composite(
                            &format!("cmp_{n}"),
                            &format!("c{n}"),
                            &[(*n, "text", None, None)],
                            None,
                        )
                    })
                    .collect(),
                vec![facets.build("tbl_orders", "orders")],
            );
            let extensions = names
                .iter()
                .map(|&n| {
                    ExtensionFields {
                        version: n,
                        ..EXTENSION_BASE
                    }
                    .build(&format!("ext_{n}"), &format!("x{n}"))
                })
                .collect();
            (schema, extensions)
        };
        let (base, base_extensions) = build(PERMUTATION_BASE);
        let (target, target_extensions) = build(PERMUTATION_TARGET);
        assert_eq!(
            summaries(&diff(
                &[base],
                &base_extensions,
                &[target],
                &target_extensions
            )),
            vec![
                (EntityKind::Sequence, ChangeOp::Create, "qd".to_string()),
                (EntityKind::Sequence, ChangeOp::Drop, "qb".to_string()),
                (EntityKind::Enum, ChangeOp::Create, "ed".to_string()),
                (EntityKind::Enum, ChangeOp::Drop, "eb".to_string()),
                (EntityKind::Domain, ChangeOp::Create, "dd".to_string()),
                (EntityKind::Domain, ChangeOp::Drop, "db".to_string()),
                (EntityKind::Composite, ChangeOp::Create, "cd".to_string()),
                (EntityKind::Composite, ChangeOp::Drop, "cb".to_string()),
                (EntityKind::RlsPolicy, ChangeOp::Create, "d".to_string()),
                (EntityKind::RlsPolicy, ChangeOp::Drop, "b".to_string()),
                (EntityKind::Extension, ChangeOp::Create, "xd".to_string()),
                (EntityKind::Extension, ChangeOp::Drop, "xb".to_string()),
            ]
        );
    }

    /// (kind, schema, parent table, name, id) of one identity.
    type Address = (EntityKind, String, Option<String>, String, String);

    fn address(identity: &EntityIdentity) -> Address {
        (
            identity.kind(),
            identity.schema().as_str().to_string(),
            identity.parent_table().map(|t| t.as_str().to_string()),
            identity.name().as_str().to_string(),
            identity.id().as_str().to_string(),
        )
    }

    fn addressed(
        kind: EntityKind,
        schema_value: &str,
        parent: Option<&str>,
        name_value: &str,
        id_value: &str,
    ) -> Address {
        (
            kind,
            schema_value.to_string(),
            parent.map(str::to_string),
            name_value.to_string(),
            id_value.to_string(),
        )
    }

    /// Every change as (op, identity, reconciled_from).
    fn reconciliations(change_set: &ChangeSet) -> Vec<(ChangeOp, Address, Option<Address>)> {
        change_set
            .changes()
            .iter()
            .map(|change| {
                (
                    change.op(),
                    address(change.identity()),
                    change.reconciled_from().map(address),
                )
            })
            .collect()
    }

    fn warning_subjects(change_set: &ChangeSet) -> Vec<(WarningKind, Address)> {
        change_set
            .warnings()
            .iter()
            .map(|warning| (warning.kind(), address(warning.subject())))
            .collect()
    }

    fn orders_columns() -> Vec<Column> {
        sales_orders().tables()[0].columns().to_vec()
    }

    // spec.md: ambiguous identity is drop+add "unless identity is
    // established". A rename keeping its EntityId — an OID-anchored id
    // from introspection, or an id the editor kept — is one Alter
    // carrying the target identity and, as reconciled_from, the base one.
    #[test]
    fn a_rename_keeping_its_id_is_one_alter_carrying_the_base_identity() {
        let billing = schema(
            "sch_sales",
            "billing",
            None,
            sales_orders().tables().to_vec(),
        );
        let change_set = diff(&[sales_orders()], &[], &[billing], &[]);
        assert_eq!(
            reconciliations(&change_set),
            vec![(
                ChangeOp::Alter,
                addressed(EntityKind::Schema, "billing", None, "billing", "sch_sales"),
                Some(addressed(
                    EntityKind::Schema,
                    "sales",
                    None,
                    "sales",
                    "sch_sales"
                )),
            )]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![(
                WarningKind::IdentityReconciled,
                addressed(EntityKind::Schema, "billing", None, "billing", "sch_sales")
            )]
        );

        let purchases = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "purchases",
                None,
                orders_columns(),
                vec![],
            )],
        );
        let change_set = diff(&[sales_orders()], &[], &[purchases], &[]);
        assert_eq!(
            reconciliations(&change_set),
            vec![(
                ChangeOp::Alter,
                addressed(EntityKind::Table, "sales", None, "purchases", "tbl_orders"),
                Some(addressed(
                    EntityKind::Table,
                    "sales",
                    None,
                    "orders",
                    "tbl_orders"
                )),
            )]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![(
                WarningKind::IdentityReconciled,
                addressed(EntityKind::Table, "sales", None, "purchases", "tbl_orders")
            )]
        );

        let order_id = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "orders",
                None,
                vec![
                    column("col_id", "order_id", "integer", true, None),
                    column("col_amount", "amount", "numeric", false, None),
                ],
                vec![],
            )],
        );
        let change_set = diff(&[sales_orders()], &[], &[order_id], &[]);
        assert_eq!(
            reconciliations(&change_set),
            vec![(
                ChangeOp::Alter,
                addressed(
                    EntityKind::Column,
                    "sales",
                    Some("orders"),
                    "order_id",
                    "col_id"
                ),
                Some(addressed(
                    EntityKind::Column,
                    "sales",
                    Some("orders"),
                    "id",
                    "col_id"
                )),
            )]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![(
                WarningKind::IdentityReconciled,
                addressed(
                    EntityKind::Column,
                    "sales",
                    Some("orders"),
                    "order_id",
                    "col_id"
                )
            )]
        );
    }

    // A reconciled owner pairs its members as a matched one does, and
    // every member change addresses the owner by its target name.
    #[test]
    fn a_reconciled_owner_pairs_its_members_under_its_target_name() {
        let purchases = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "purchases",
                None,
                vec![
                    column("col_amount", "amount", "bigint", false, None),
                    column("col_note", "note", "text", false, None),
                ],
                vec![],
            )],
        );
        let change_set = diff(&[sales_orders()], &[], &[purchases], &[]);
        let member = |name_value: &str, id_value: &str| {
            addressed(
                EntityKind::Column,
                "sales",
                Some("purchases"),
                name_value,
                id_value,
            )
        };
        assert_eq!(
            reconciliations(&change_set),
            vec![
                (
                    ChangeOp::Alter,
                    addressed(EntityKind::Table, "sales", None, "purchases", "tbl_orders"),
                    Some(addressed(
                        EntityKind::Table,
                        "sales",
                        None,
                        "orders",
                        "tbl_orders"
                    )),
                ),
                (ChangeOp::Alter, member("amount", "col_amount"), None),
                (ChangeOp::Create, member("note", "col_note"), None),
                (ChangeOp::Drop, member("id", "col_id"), None),
            ]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![
                (
                    WarningKind::IdentityReconciled,
                    addressed(EntityKind::Table, "sales", None, "purchases", "tbl_orders")
                ),
                (WarningKind::DropAddAmbiguity, member("id", "col_id")),
            ]
        );
    }

    // A rename with changed attributes stays one Alter: the rename and
    // the attribute change ride on the same op.
    #[test]
    fn a_rename_with_changed_attributes_is_one_alter() {
        let purchases = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "purchases",
                Some("renamed"),
                orders_columns(),
                vec![],
            )],
        );
        let one_view = |v: View| schema_of("sch_sales", vec![], vec![v], vec![], vec![], vec![]);
        let with_index = |index_value: Index| {
            schema(
                "sch_sales",
                "sales",
                None,
                vec![table_with_indexes(
                    "tbl_orders",
                    "orders",
                    None,
                    orders_columns(),
                    vec![],
                    vec![index_value],
                )],
            )
        };
        for (base, target) in [
            (sales_orders(), purchases),
            (
                one_view(view("vw", "v", "SELECT 1")),
                one_view(view("vw", "w", "SELECT 2")),
            ),
            (
                with_index(index("idx", "orders_a", "id", None)),
                with_index(index("idx", "orders_b", "id", Some("id > 0"))),
            ),
        ] {
            let change_set = diff(&[base], &[], &[target], &[]);
            let observed = reconciliations(&change_set);
            assert_eq!(observed.len(), 1, "{change_set:?}");
            assert_eq!(observed[0].0, ChangeOp::Alter);
            assert!(observed[0].2.is_some(), "{change_set:?}");
            assert_eq!(
                warning_subjects(&change_set),
                vec![(WarningKind::IdentityReconciled, observed[0].1.clone())]
            );
        }
    }

    /// One owner holding a single entity of one kind named `name_value`.
    type OneEntity = fn(&str) -> SchemaModel;

    // Every renamable kind of tasks 2–5 reconciles within its own kind,
    // through the schema-member and the table-member paths, a
    // materialized view's index included.
    #[test]
    fn every_renamable_kind_keeping_its_id_reconciles() {
        let cases: [(EntityKind, OneEntity); 15] = [
            (EntityKind::Sequence, |n| {
                schema_with_types(
                    "sch",
                    vec![SEQUENCE_BASE.build("q_id", n)],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                )
            }),
            (EntityKind::Enum, |n| {
                schema_with_types(
                    "sch",
                    vec![],
                    vec![enum_type("e_id", n, &["a"])],
                    vec![],
                    vec![],
                    vec![],
                )
            }),
            (EntityKind::Domain, |n| {
                schema_with_types(
                    "sch",
                    vec![],
                    vec![],
                    vec![DOMAIN_BASE.build("d_id", n)],
                    vec![],
                    vec![],
                )
            }),
            (EntityKind::Composite, |n| {
                schema_with_types(
                    "sch",
                    vec![],
                    vec![],
                    vec![],
                    vec![composite(
                        "c_id",
                        n,
                        &[("street", "text", None, None)],
                        None,
                    )],
                    vec![],
                )
            }),
            (EntityKind::Table, |n| {
                schema_with_types(
                    "sch",
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![plain_facets().build("t_id", n)],
                )
            }),
            (EntityKind::View, |n| {
                schema_of(
                    "sch",
                    vec![],
                    vec![view("v_id", n, "SELECT 1")],
                    vec![],
                    vec![],
                    vec![],
                )
            }),
            (EntityKind::MaterializedView, |n| {
                schema_of(
                    "sch",
                    vec![],
                    vec![],
                    vec![materialized_view("m_id", n, "SELECT 1", vec![])],
                    vec![],
                    vec![],
                )
            }),
            (EntityKind::Function, |n| {
                routines_schema(vec![function("f_id", n, &["integer"], "SELECT 1")], vec![])
            }),
            (EntityKind::Procedure, |n| {
                routines_schema(vec![], vec![procedure("p_id", n, &["integer"], "SELECT 1")])
            }),
            (EntityKind::Column, |n| {
                schema(
                    "sch",
                    "sales",
                    None,
                    vec![table(
                        "t",
                        "orders",
                        None,
                        vec![column("c_id", n, "integer", true, None)],
                        vec![],
                    )],
                )
            }),
            (EntityKind::Constraint, |n| {
                schema(
                    "sch",
                    "sales",
                    None,
                    vec![table(
                        "t",
                        "orders",
                        None,
                        orders_columns(),
                        vec![check("k_id", n, "id > 0")],
                    )],
                )
            }),
            (EntityKind::Index, |n| {
                schema(
                    "sch",
                    "sales",
                    None,
                    vec![table_with_indexes(
                        "t",
                        "orders",
                        None,
                        orders_columns(),
                        vec![],
                        vec![index("i_id", n, "id", None)],
                    )],
                )
            }),
            (EntityKind::Trigger, |n| {
                schema_of(
                    "sch",
                    vec![table_with_triggers(
                        "t",
                        "orders",
                        vec![trigger("g_id", n, "audit.log_change", true)],
                    )],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                )
            }),
            (EntityKind::RlsPolicy, |n| {
                let mut facets = plain_facets();
                facets.policies = vec![POLICY_BASE.build("r_id", n)];
                schema_with_types(
                    "sch",
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![facets.build("t", "orders")],
                )
            }),
            (EntityKind::Index, |n| {
                schema_of(
                    "sch",
                    vec![],
                    vec![],
                    vec![materialized_view(
                        "m",
                        "m",
                        "SELECT 1",
                        vec![index("mi_id", n, "id", None)],
                    )],
                    vec![],
                    vec![],
                )
            }),
        ];
        for (kind, one_entity) in cases {
            let change_set = diff(&[one_entity("old")], &[], &[one_entity("new")], &[]);
            let observed = reconciliations(&change_set);
            assert_eq!(observed.len(), 1, "{kind:?}: {change_set:?}");
            let (op, target, base) = &observed[0];
            let base = base
                .as_ref()
                .expect("a reconciled Alter carries the base identity");
            assert_eq!(
                (*op, target.0, target.3.as_str(), base.0, base.3.as_str()),
                (ChangeOp::Alter, kind, "new", kind, "old"),
                "{change_set:?}"
            );
            assert_eq!(target.4, base.4, "one id on both sides");
            assert_eq!(target.2, base.2, "one owner on both sides");
            assert_eq!(
                warning_subjects(&change_set),
                vec![(WarningKind::IdentityReconciled, target.clone())],
                "{kind:?}"
            );
        }
    }

    // An overload family's member keeping its id reconciles whether its
    // name or its input argument types changed; re-minted, the new
    // signature is a Drop plus a Create with a warning on the Drop.
    #[test]
    fn an_overloaded_routine_renamed_or_resigned_keeping_its_id_is_one_alter() {
        let family = |member: Function| {
            routines_schema(
                vec![member, function("fn_text", "f", &["text"], "SELECT 2")],
                vec![],
            )
        };
        let base = family(function("fn_int", "f", &["integer"], "SELECT 1"));
        let routine = |name_value: &str, id_value: &str| {
            addressed(EntityKind::Function, "sales", None, name_value, id_value)
        };

        let renamed = diff(
            std::slice::from_ref(&base),
            &[],
            &[family(function("fn_int", "g", &["integer"], "SELECT 1"))],
            &[],
        );
        assert_eq!(
            reconciliations(&renamed),
            vec![(
                ChangeOp::Alter,
                routine("g", "fn_int"),
                Some(routine("f", "fn_int"))
            )]
        );
        assert_eq!(
            warning_subjects(&renamed),
            vec![(WarningKind::IdentityReconciled, routine("g", "fn_int"))]
        );

        let resigned = diff(
            std::slice::from_ref(&base),
            &[],
            &[family(function("fn_int", "f", &["bigint"], "SELECT 1"))],
            &[],
        );
        assert_eq!(
            reconciliations(&resigned),
            vec![(
                ChangeOp::Alter,
                routine("f", "fn_int"),
                Some(routine("f", "fn_int"))
            )]
        );
        assert_eq!(
            warning_subjects(&resigned),
            vec![(WarningKind::IdentityReconciled, routine("f", "fn_int"))]
        );

        let reminted = diff(
            std::slice::from_ref(&base),
            &[],
            &[family(function("fn_bigint", "f", &["bigint"], "SELECT 1"))],
            &[],
        );
        assert_eq!(
            reconciliations(&reminted),
            vec![
                (ChangeOp::Create, routine("f", "fn_bigint"), None),
                (ChangeOp::Drop, routine("f", "fn_int"), None),
            ]
        );
        assert_eq!(
            warning_subjects(&reminted),
            vec![(WarningKind::DropAddAmbiguity, routine("f", "fn_int"))]
        );

        let procedures = |member: Procedure| routines_schema(vec![], vec![member]);
        let renamed_procedure = diff(
            &[procedures(procedure("prc", "p", &["integer"], "SELECT 1"))],
            &[],
            &[procedures(procedure("prc", "q", &["integer"], "SELECT 1"))],
            &[],
        );
        assert_eq!(
            reconciliations(&renamed_procedure),
            vec![(
                ChangeOp::Alter,
                addressed(EntityKind::Procedure, "sales", None, "q", "prc"),
                Some(addressed(EntityKind::Procedure, "sales", None, "p", "prc")),
            )]
        );
    }

    // A rename whose id was re-minted cannot establish identity: it stays
    // a Drop plus a Create, and the Drop carries a drop+add ambiguity
    // warning at every level. The schema's members keep their ids under
    // the new schema, so their Drops also warn as moved.
    #[test]
    fn a_reminted_rename_is_drop_and_create_with_a_warning_on_the_drop() {
        let billing = schema(
            "sch_billing",
            "billing",
            None,
            sales_orders().tables().to_vec(),
        );
        let change_set = diff(&[sales_orders()], &[], &[billing], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Schema, ChangeOp::Create, "billing".to_string()),
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::Column, ChangeOp::Create, "amount".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "amount".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
                (EntityKind::Schema, ChangeOp::Drop, "sales".to_string()),
            ]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![
                (
                    WarningKind::DropAddAmbiguity,
                    addressed(EntityKind::Schema, "sales", None, "sales", "sch_sales")
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(EntityKind::Column, "sales", Some("orders"), "id", "col_id")
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(
                        EntityKind::Column,
                        "sales",
                        Some("orders"),
                        "amount",
                        "col_amount"
                    )
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(EntityKind::Table, "sales", None, "orders", "tbl_orders")
                ),
            ]
        );

        let purchases = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_purchases",
                "purchases",
                None,
                orders_columns(),
                vec![],
            )],
        );
        let change_set = diff(&[sales_orders()], &[], &[purchases], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Table, ChangeOp::Create, "purchases".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::Column, ChangeOp::Create, "amount".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "amount".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
            ]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![
                (
                    WarningKind::DropAddAmbiguity,
                    addressed(EntityKind::Table, "sales", None, "orders", "tbl_orders")
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(EntityKind::Column, "sales", Some("orders"), "id", "col_id")
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(
                        EntityKind::Column,
                        "sales",
                        Some("orders"),
                        "amount",
                        "col_amount"
                    )
                ),
            ]
        );

        let order_id = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "orders",
                None,
                vec![
                    column("col_order_id", "order_id", "integer", true, None),
                    column("col_amount", "amount", "numeric", false, None),
                ],
                vec![],
            )],
        );
        let change_set = diff(&[sales_orders()], &[], &[order_id], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Column, ChangeOp::Create, "order_id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
            ]
        );
        assert_eq!(
            warning_subjects(&change_set),
            vec![(
                WarningKind::DropAddAmbiguity,
                addressed(EntityKind::Column, "sales", Some("orders"), "id", "col_id")
            )]
        );
        assert!(
            change_set
                .changes()
                .iter()
                .all(|change| change.reconciled_from().is_none())
        );
    }

    // A Drop is ambiguous only when its own owner gains an entity of the
    // same kind: a lone Drop, a lone Create, a kind change, members of an
    // owner that changed kind, and a member moving between owners carry
    // no warning.
    #[test]
    fn a_drop_without_a_created_sibling_of_its_kind_carries_no_warning() {
        let no_tables = schema("sch_sales", "sales", None, vec![]);
        let dropped = diff(
            &[sales_orders()],
            &[],
            std::slice::from_ref(&no_tables),
            &[],
        );
        assert!(!dropped.is_empty());
        assert!(dropped.warnings().is_empty(), "{dropped:?}");

        let created = diff(&[no_tables], &[], &[sales_orders()], &[]);
        assert!(!created.is_empty());
        assert!(created.warnings().is_empty(), "{created:?}");

        let became_view = schema_of(
            "sch_sales",
            vec![],
            vec![view("vw_orders", "orders_v", "SELECT 1")],
            vec![],
            vec![],
            vec![],
        );
        let kind_change = diff(&[sales_orders()], &[], &[became_view], &[]);
        assert!(kind_change.warnings().is_empty(), "{kind_change:?}");

        let matview_m = schema_of(
            "sch_sales",
            vec![],
            vec![],
            vec![materialized_view(
                "mv",
                "m",
                "SELECT 1",
                vec![index("mv_idx", "m_idx", "id", None)],
            )],
            vec![],
            vec![],
        );
        let table_m = schema_of(
            "sch_sales",
            vec![table_with_indexes(
                "tbl_m",
                "m",
                None,
                orders_columns(),
                vec![],
                vec![index("tbl_m_idx", "m_idx", "id", None)],
            )],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let owner_changed_kind = diff(&[matview_m], &[], &[table_m], &[]);
        assert!(
            owner_changed_kind.warnings().is_empty(),
            "{owner_changed_kind:?}"
        );

        let two_tables = |a_columns: Vec<Column>, b_columns: Vec<Column>| {
            schema(
                "sch_sales",
                "sales",
                None,
                vec![
                    table("tbl_a", "a", None, a_columns, vec![]),
                    table("tbl_b", "b", None, b_columns, vec![]),
                ],
            )
        };
        let moved = diff(
            &[two_tables(
                vec![column("col_x", "x", "integer", false, None)],
                vec![],
            )],
            &[],
            &[two_tables(
                vec![],
                vec![column("col_y", "y", "integer", false, None)],
            )],
            &[],
        );
        assert_eq!(moved.changes().len(), 2, "{moved:?}");
        assert!(moved.warnings().is_empty(), "{moved:?}");
    }

    // Identity is established only by an id that names one sibling on
    // each side; a shared id leaves the Drop and the Creates unreconciled.
    #[test]
    fn an_id_shared_by_two_siblings_on_one_side_is_not_reconciled() {
        let tables = |entries: &[(&str, &str)]| {
            schema(
                "sch_sales",
                "sales",
                None,
                entries
                    .iter()
                    .map(|&(id_value, name_value)| {
                        table(id_value, name_value, None, vec![], vec![])
                    })
                    .collect(),
            )
        };
        let table_address =
            |name_value: &str| addressed(EntityKind::Table, "sales", None, name_value, "tbl_x");

        let two_targets = diff(
            &[tables(&[("tbl_x", "a")])],
            &[],
            &[tables(&[("tbl_x", "b"), ("tbl_x", "c")])],
            &[],
        );
        assert_eq!(
            reconciliations(&two_targets),
            vec![
                (ChangeOp::Create, table_address("b"), None),
                (ChangeOp::Create, table_address("c"), None),
                (ChangeOp::Drop, table_address("a"), None),
            ]
        );
        assert_eq!(
            warning_subjects(&two_targets),
            vec![(WarningKind::DropAddAmbiguity, table_address("a"))]
        );

        // The id is unique among the unpaired entities but shared with a
        // sibling paired by name.
        let shared_with_a_paired_sibling = diff(
            &[tables(&[("tbl_x", "a"), ("tbl_x", "b")])],
            &[],
            &[tables(&[("tbl_y", "b"), ("tbl_x", "c")])],
            &[],
        );
        assert_eq!(
            reconciliations(&shared_with_a_paired_sibling),
            vec![
                (ChangeOp::Create, table_address("c"), None),
                (ChangeOp::Drop, table_address("a"), None),
            ]
        );
        assert_eq!(
            warning_subjects(&shared_with_a_paired_sibling),
            vec![(WarningKind::DropAddAmbiguity, table_address("a"))]
        );
    }

    // PostgreSQL has no rename for an extension (ALTER EXTENSION offers
    // no RENAME TO): a new name is another extension, never a rename, so
    // it is neither reconciled nor ambiguous.
    #[test]
    fn an_extension_name_change_is_drop_and_create_without_a_warning() {
        let hstore = EXTENSION_BASE.build("x_citext", "hstore");
        let change_set = diff(&[], &[citext("x", false)], &[], &[hstore]);
        let extension = |name_value: &str| {
            addressed(
                EntityKind::Extension,
                "public",
                None,
                name_value,
                "x_citext",
            )
        };
        assert_eq!(
            reconciliations(&change_set),
            vec![
                (ChangeOp::Create, extension("hstore"), None),
                (ChangeOp::Drop, extension("citext"), None),
            ]
        );
        assert!(change_set.warnings().is_empty(), "{change_set:?}");
    }

    // A kind change is a Drop plus a Create even under one id: each kind
    // reconciles only within itself.
    #[test]
    fn a_kind_change_keeping_its_id_is_not_reconciled() {
        let as_table = schema_of(
            "sch_sales",
            vec![table("rel", "orders", None, vec![], vec![])],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let as_view = schema_of(
            "sch_sales",
            vec![],
            vec![view("rel", "orders_v", "SELECT 1")],
            vec![],
            vec![],
            vec![],
        );
        let change_set = diff(&[as_table], &[], &[as_view], &[]);
        assert_eq!(
            reconciliations(&change_set),
            vec![
                (
                    ChangeOp::Drop,
                    addressed(EntityKind::Table, "sales", None, "orders", "rel"),
                    None
                ),
                (
                    ChangeOp::Create,
                    addressed(EntityKind::View, "sales", None, "orders_v", "rel"),
                    None
                ),
            ]
        );
        assert!(change_set.warnings().is_empty(), "{change_set:?}");
    }

    // A table moved to another schema keeps its OID (`ALTER TABLE … SET
    // SCHEMA`): reconciliation stays within one owner, so it is a Drop
    // plus a Create, and every Drop whose id reappears under another owner
    // — the table and its columns — warns as moved. Re-minted ids, or a
    // Drop and a Create under one owner, never do.
    #[test]
    fn an_id_dropped_under_one_owner_and_created_under_another_warns_as_moved() {
        let two_schemas = |sales_tables: Vec<Table>, billing_tables: Vec<Table>| {
            vec![
                schema("sch_sales", "sales", None, sales_tables),
                schema("sch_billing", "billing", None, billing_tables),
            ]
        };
        let orders = |id_value: &str| table(id_value, "orders", None, orders_columns(), vec![]);
        let moved = diff(
            &two_schemas(vec![orders("tbl_orders")], vec![]),
            &[],
            &two_schemas(vec![], vec![orders("tbl_orders")]),
            &[],
        );
        assert_eq!(
            summaries(&moved),
            vec![
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "amount".to_string()),
                (EntityKind::Table, ChangeOp::Drop, "orders".to_string()),
                (EntityKind::Table, ChangeOp::Create, "orders".to_string()),
                (EntityKind::Column, ChangeOp::Create, "id".to_string()),
                (EntityKind::Column, ChangeOp::Create, "amount".to_string()),
            ]
        );
        assert!(
            moved
                .changes()
                .iter()
                .all(|c| c.reconciled_from().is_none())
        );
        assert_eq!(
            warning_subjects(&moved),
            vec![
                (
                    WarningKind::IdentityMoved,
                    addressed(EntityKind::Column, "sales", Some("orders"), "id", "col_id")
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(
                        EntityKind::Column,
                        "sales",
                        Some("orders"),
                        "amount",
                        "col_amount"
                    )
                ),
                (
                    WarningKind::IdentityMoved,
                    addressed(EntityKind::Table, "sales", None, "orders", "tbl_orders")
                ),
            ]
        );

        let reminted_table = table(
            "tbl_billing_orders",
            "orders",
            None,
            vec![
                column("col_billing_id", "id", "integer", true, None),
                column("col_billing_amount", "amount", "numeric", false, None),
            ],
            vec![],
        );
        let reminted = diff(
            &two_schemas(vec![orders("tbl_orders")], vec![]),
            &[],
            &two_schemas(vec![], vec![reminted_table]),
            &[],
        );
        assert_eq!(reminted.changes().len(), 6, "{reminted:?}");
        assert!(reminted.warnings().is_empty(), "{reminted:?}");

        let two_tables = |a_columns: Vec<Column>, b_columns: Vec<Column>| {
            vec![schema(
                "sch_sales",
                "sales",
                None,
                vec![
                    table("tbl_a", "a", None, a_columns, vec![]),
                    table("tbl_b", "b", None, b_columns, vec![]),
                ],
            )]
        };
        let column_moved = diff(
            &two_tables(vec![column("col_x", "x", "integer", false, None)], vec![]),
            &[],
            &two_tables(vec![], vec![column("col_x", "x", "integer", false, None)]),
            &[],
        );
        assert_eq!(
            warning_subjects(&column_moved),
            vec![(
                WarningKind::IdentityMoved,
                addressed(EntityKind::Column, "sales", Some("a"), "x", "col_x")
            )]
        );
    }

    /// Generated models and extension lists diffed against (a) a copy
    /// with every id re-minted, every sibling list shuffled (overload
    /// families and extensions included), every order-free list permuted
    /// ([`diff`], Order-free lists), and every reference's selection flag
    /// flipped, and (b) such a copy carrying one mutation: one kind per
    /// compared field, an ordered list's reorder, or a rename of one entity of one kind (a
    /// routine's move to a fresh signature included) with its id kept or
    /// re-minted, or (c) the unmutated copy diffed against a base holding
    /// one extra entity (a lone Drop). The oracle is the generator itself:
    /// it knows by construction that (a) has equal keys and attributes,
    /// which entity (b) changed, whether the change kept its key (one
    /// Alter) or not, and whether a changed key kept the base id (one
    /// reconciled Alter and its identity-reconciled warning) or not (a
    /// Create and a Drop, the cascade of an owner's members, and a
    /// drop+add ambiguity warning), and that (c) warns nothing; every
    /// warning is compared, so a spurious one fails. It never consults the
    /// comparison under test.
    mod driven_range {
        use super::*;
        use crate::model::{
            CheckOption, ConstraintTriggerDetails, ExclusionElement, IdentityGeneration,
            IdentitySequence, NullsOrder, OperatorClass, SortOrder,
        };
        use proptest::prelude::*;
        use proptest::sample::Index as Pick;
        use proptest::strategy::ValueTree;
        use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
        use std::collections::BTreeMap;

        const CASES: usize = 4000;
        const BASE: &str = "base";
        const TARGET: &str = "target";
        /// Input-argument type lists. Member `j` of an overload family
        /// takes signature `j`, so a family's members never collide.
        const SIGNATURES: [&[&str]; 5] = [
            &[],
            &["integer"],
            &["text"],
            &["integer", "text"],
            &["bigint"],
        ];
        /// Never generated: a family holds at most `FAMILY_MAX` members,
        /// which take signatures `0..FAMILY_MAX`. A signature mutation
        /// moves one member onto it.
        const FRESH_SIGNATURE: usize = SIGNATURES.len() - 1;
        const FAMILY_MAX: usize = FRESH_SIGNATURE;
        const CHECK_OPTIONS: [Option<CheckOption>; 3] =
            [None, Some(CheckOption::Local), Some(CheckOption::Cascaded)];
        const VOLATILITIES: [Volatility; 3] = [
            Volatility::Immutable,
            Volatility::Stable,
            Volatility::Volatile,
        ];
        const LANGUAGES: [&str; 2] = ["sql", "plpgsql"];
        const CONFIGS: [&[&str]; 3] = [
            &[],
            &["search_path=pg_catalog, pg_temp"],
            &["search_path=public", "work_mem=64MB"],
        ];
        const PARALLEL_SAFETIES: [ParallelSafety; 3] = [
            ParallelSafety::Unsafe,
            ParallelSafety::Restricted,
            ParallelSafety::Safe,
        ];
        const TIMINGS: [TriggerTiming; 3] = [
            TriggerTiming::Before,
            TriggerTiming::After,
            TriggerTiming::InsteadOf,
        ];
        const EVENT_SETS: [&[TriggerEvent]; 3] = [
            &[TriggerEvent::Insert],
            &[TriggerEvent::Update, TriggerEvent::Delete],
            &[
                TriggerEvent::Insert,
                TriggerEvent::Update,
                TriggerEvent::Delete,
                TriggerEvent::Truncate,
            ],
        ];
        /// No constraint-trigger facet, or one of the three
        /// deferrabilities.
        const TRIGGER_CONSTRAINTS: usize = 1 + DEFERRABILITIES;
        const DATA_TYPES: [&str; 4] = ["integer", "text", "numeric", "bigint"];
        const COLLATIONS: [Option<&str>; 3] = [None, Some("C"), Some("POSIX")];
        const RULES: usize = 4;
        const CONSTRAINT_KINDS: usize = 5;
        const VARIANTS: u8 = 3;
        const DEFERRABILITIES: usize = 3;
        const METHODS: [&str; 3] = ["btree", "hash", "gist"];
        const COLUMN_SHAPES: usize = 4;
        const ORDERS: usize = 3;
        const PARTITION_STRATEGIES: [PartitionStrategy; 3] = [
            PartitionStrategy::Range,
            PartitionStrategy::List,
            PartitionStrategy::Hash,
        ];
        const POLICY_COMMANDS: [PolicyCommand; 5] = [
            PolicyCommand::All,
            PolicyCommand::Select,
            PolicyCommand::Insert,
            PolicyCommand::Update,
            PolicyCommand::Delete,
        ];
        const ROLE_SETS: [&[&str]; 3] = [&[], &["app"], &["app", "audit"]];
        const SEQUENCE_TYPES: [&str; 3] = ["smallint", "integer", "bigint"];
        /// An enum holds `1..=ENUM_LABELS_MAX` labels when generated.
        const ENUM_LABELS_MAX: usize = 3;

        #[derive(Debug, Clone, PartialEq)]
        struct ColumnSpec {
            data_type: usize,
            collation: usize,
            not_null: bool,
            rule: usize,
            comment: Option<u8>,
        }

        /// `kind` picks the [`ConstraintKind`] variant; `variant`, `flag`,
        /// and `deferrability` each land in a field every kind carries
        /// ([`constraint_kind`]), so each mutation changes every kind.
        #[derive(Debug, Clone, PartialEq)]
        struct ConstraintSpec {
            kind: usize,
            variant: u8,
            flag: bool,
            deferrability: usize,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct IndexSpec {
            unique: bool,
            method: usize,
            column_shape: usize,
            order: usize,
            include: bool,
            nulls_not_distinct: bool,
            predicate: Option<u8>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct TriggerSpec {
            timing: usize,
            events: usize,
            statement: bool,
            function: u8,
            arguments: bool,
            columns: bool,
            when: Option<u8>,
            enabled: bool,
            constraint: usize,
            /// The constraint table's name; reaches the model only when
            /// `constraint` sets a constraint-trigger facet.
            constraint_table: u8,
            old_table: Option<u8>,
            new_table: Option<u8>,
            comment: Option<u8>,
            /// Emits the arguments last to first; never generated, only
            /// mutated ([`TriggerChange::ArgumentsReordered`]).
            arguments_reversed: bool,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct PolicySpec {
            permissive: bool,
            command: usize,
            roles: usize,
            using: Option<u8>,
            with_check: Option<u8>,
            comment: Option<u8>,
        }

        /// `partitioning` is (strategy, key column); `membership` is
        /// (parent table, bound, default).
        #[derive(Debug, Clone, PartialEq)]
        struct TableSpec {
            comment: Option<u8>,
            unlogged: bool,
            columns: Vec<ColumnSpec>,
            constraints: Vec<ConstraintSpec>,
            indexes: Vec<IndexSpec>,
            triggers: Vec<TriggerSpec>,
            row_security_enabled: bool,
            row_security_forced: bool,
            partitioning: Option<(usize, u8)>,
            membership: Option<(u8, u8, bool)>,
            policies: Vec<PolicySpec>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct SequenceSpec {
            data_type: usize,
            unlogged: bool,
            start: u8,
            increment: u8,
            min: u8,
            max: u8,
            cache: u8,
            cycle: bool,
            owned_by: Option<u8>,
            comment: Option<u8>,
        }

        /// `labels` labels; the first carries `renamed` in its text, and
        /// `reversed` emits them last to first.
        #[derive(Debug, Clone, PartialEq)]
        struct EnumSpec {
            labels: usize,
            reversed: bool,
            renamed: u8,
            comment: Option<u8>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct DomainCheckSpec {
            named: Option<u8>,
            expression: u8,
            not_valid: bool,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct DomainSpec {
            base_type: usize,
            collation: usize,
            not_null: bool,
            default: Option<u8>,
            checks: Vec<DomainCheckSpec>,
            comment: Option<u8>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct AttributeSpec {
            name: u8,
            data_type: usize,
            collation: usize,
            comment: Option<u8>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct CompositeSpec {
            attributes: Vec<AttributeSpec>,
            comment: Option<u8>,
        }

        /// Database-scoped: `install_schema` names schema `s{n}`.
        #[derive(Debug, Clone, PartialEq)]
        struct ExtensionSpec {
            version: u8,
            relocatable: bool,
            install_schema: u8,
            comment: Option<u8>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct ViewSpec {
            definition: u8,
            column_type: usize,
            column_comment: Option<u8>,
            dependency: u8,
            check_option: usize,
            security_barrier: bool,
            security_invoker: bool,
            comment: Option<u8>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct MatviewSpec {
            definition: u8,
            column_type: usize,
            dependency: u8,
            populated: bool,
            comment: Option<u8>,
            indexes: Vec<IndexSpec>,
        }

        /// A function or procedure. `signature` indexes [`SIGNATURES`];
        /// the family generator sets it to the member's position.
        /// `return_type`, `returns_set`, `volatility`, `strict`,
        /// `parallel_safety`, `leakproof`, `cost`, and `rows` only reach a
        /// function.
        #[derive(Debug, Clone, PartialEq)]
        struct RoutineSpec {
            signature: usize,
            inout: bool,
            out_argument: bool,
            return_type: usize,
            returns_set: bool,
            language: usize,
            volatility: usize,
            security: bool,
            config: usize,
            strict: bool,
            parallel_safety: usize,
            leakproof: bool,
            cost: u8,
            rows: u8,
            body: u8,
            comment: Option<u8>,
        }

        /// `functions` and `procedures` are overload families: every
        /// member of family `k` is named `f{k}` (or `p{k}`).
        #[derive(Debug, Clone, PartialEq)]
        struct SchemaSpec {
            comment: Option<u8>,
            sequences: Vec<SequenceSpec>,
            enums: Vec<EnumSpec>,
            domains: Vec<DomainSpec>,
            composites: Vec<CompositeSpec>,
            tables: Vec<TableSpec>,
            views: Vec<ViewSpec>,
            materialized_views: Vec<MatviewSpec>,
            functions: Vec<Vec<RoutineSpec>>,
            procedures: Vec<Vec<RoutineSpec>>,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum ViewChange {
            Definition,
            ColumnType,
            ColumnComment,
            Dependency,
            CheckOption,
            SecurityBarrier,
            SecurityInvoker,
            Comment,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum MatviewChange {
            Definition,
            ColumnType,
            Dependency,
            Populated,
            Comment,
            IndexPredicate,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum RoutineKind {
            Function,
            Procedure,
        }

        impl RoutineKind {
            fn families(self, schema: &SchemaSpec) -> &[Vec<RoutineSpec>] {
                match self {
                    Self::Function => &schema.functions,
                    Self::Procedure => &schema.procedures,
                }
            }

            fn families_mut(self, schema: &mut SchemaSpec) -> &mut [Vec<RoutineSpec>] {
                match self {
                    Self::Function => &mut schema.functions,
                    Self::Procedure => &mut schema.procedures,
                }
            }

            fn entity_kind(self) -> EntityKind {
                match self {
                    Self::Function => EntityKind::Function,
                    Self::Procedure => EntityKind::Procedure,
                }
            }

            fn letter(self) -> char {
                match self {
                    Self::Function => 'f',
                    Self::Procedure => 'p',
                }
            }
        }

        /// `Signature` changes the pairing key; every other change keeps
        /// it.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum RoutineChange {
            Signature,
            InOut,
            OutArgument,
            ReturnType,
            ReturnsSet,
            Language,
            Volatility,
            Security,
            ConfigParameters,
            Strict,
            ParallelSafety,
            Leakproof,
            Cost,
            EstimatedRows,
            Body,
            Comment,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum TriggerChange {
            Timing,
            Events,
            Level,
            Function,
            Arguments,
            /// An ordered list's reorder: applies only to a trigger
            /// passing arguments, and is an Alter ([`diff`], Order-free
            /// lists names the lists that are not).
            ArgumentsReordered,
            Columns,
            When,
            Enabled,
            Constraint,
            ConstraintTable,
            OldTransitionTable,
            NewTransitionTable,
            Comment,
        }

        /// Task 5's table fields. The `Partition*` and `Membership*`
        /// field changes apply only to a table carrying that facet;
        /// `Partitioning` and `Membership` toggle the facet's presence.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum TableChange {
            RowSecurityEnabled,
            RowSecurityForced,
            Partitioning,
            PartitionStrategy,
            PartitionKey,
            Membership,
            MembershipParent,
            MembershipBound,
            MembershipDefault,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum PolicyChange {
            Permissive,
            Command,
            Roles,
            Using,
            WithCheck,
            Comment,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum SequenceChange {
            DataType,
            Unlogged,
            Start,
            Increment,
            Min,
            Max,
            Cache,
            Cycle,
            OwnedBy,
            Comment,
        }

        /// `LabelsReordered` applies only to an enum of two labels or
        /// more.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum EnumChange {
            LabelAdded,
            LabelsReordered,
            LabelRenamed,
            Comment,
        }

        /// The `Check*` field changes apply only to a domain holding a
        /// check.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum DomainChange {
            BaseType,
            Collation,
            NotNull,
            Default,
            CheckAdded,
            CheckName,
            CheckExpression,
            CheckNotValid,
            Comment,
        }

        /// The `Attribute*` field changes apply only to a composite
        /// holding an attribute.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum CompositeChange {
            AttributeAdded,
            AttributeName,
            AttributeType,
            AttributeCollation,
            AttributeComment,
            Comment,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum ExtensionChange {
            Version,
            Relocatable,
            InstallSchema,
            Comment,
        }

        /// The entity a rename mutation targets: one per renamable kind
        /// and owner path (a materialized view's index apart from a
        /// table's), plus a routine's input-argument change.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum RenameTarget {
            Schema,
            Table,
            Column,
            Constraint,
            Index,
            Trigger,
            Policy,
            Sequence,
            Enum,
            Domain,
            Composite,
            View,
            Matview,
            MatviewIndex,
            /// `true` moves the member onto [`FRESH_SIGNATURE`] instead of
            /// renaming it.
            Routine(RoutineKind, bool),
            Extension,
        }

        /// Whether the renamed entity keeps its base id (identity
        /// established) or carries a re-minted one (drop+add ambiguity).
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum IdFate {
            Kept,
            Reminted,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Mutation {
            SchemaComment,
            TableComment,
            TableUnlogged,
            ColumnDataType,
            ColumnCollation,
            ColumnNotNull,
            ColumnRule,
            ColumnComment,
            ConstraintKind,
            ConstraintVariant,
            ConstraintFlag,
            ConstraintDeferrability,
            IndexUnique,
            IndexMethod,
            IndexColumnShape,
            IndexOrder,
            IndexInclude,
            IndexNullsNotDistinct,
            IndexPredicate,
            View(ViewChange),
            Matview(MatviewChange),
            Routine(RoutineKind, RoutineChange),
            Trigger(TriggerChange),
            Table(TableChange),
            Policy(PolicyChange),
            Sequence(SequenceChange),
            Enum(EnumChange),
            Domain(DomainChange),
            Composite(CompositeChange),
            Extension(ExtensionChange),
            Rename(RenameTarget, IdFate),
            /// An entity only the base holds — a lone Drop — at each
            /// pairing level.
            Extra(ExtraTarget),
        }

        /// Where a base-only entity is appended: the last sibling, so no
        /// generated name or id shifts.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum ExtraTarget {
            Schema,
            Sequence,
            Column,
        }

        const MUTATIONS: [Mutation; 160] = [
            Mutation::SchemaComment,
            Mutation::TableComment,
            Mutation::TableUnlogged,
            Mutation::ColumnDataType,
            Mutation::ColumnCollation,
            Mutation::ColumnNotNull,
            Mutation::ColumnRule,
            Mutation::ColumnComment,
            Mutation::ConstraintKind,
            Mutation::ConstraintVariant,
            Mutation::ConstraintFlag,
            Mutation::ConstraintDeferrability,
            Mutation::IndexUnique,
            Mutation::IndexMethod,
            Mutation::IndexColumnShape,
            Mutation::IndexOrder,
            Mutation::IndexInclude,
            Mutation::IndexNullsNotDistinct,
            Mutation::IndexPredicate,
            Mutation::View(ViewChange::Definition),
            Mutation::View(ViewChange::ColumnType),
            Mutation::View(ViewChange::ColumnComment),
            Mutation::View(ViewChange::Dependency),
            Mutation::View(ViewChange::CheckOption),
            Mutation::View(ViewChange::SecurityBarrier),
            Mutation::View(ViewChange::SecurityInvoker),
            Mutation::View(ViewChange::Comment),
            Mutation::Matview(MatviewChange::Definition),
            Mutation::Matview(MatviewChange::ColumnType),
            Mutation::Matview(MatviewChange::Dependency),
            Mutation::Matview(MatviewChange::Populated),
            Mutation::Matview(MatviewChange::Comment),
            Mutation::Matview(MatviewChange::IndexPredicate),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Signature),
            Mutation::Routine(RoutineKind::Function, RoutineChange::InOut),
            Mutation::Routine(RoutineKind::Function, RoutineChange::OutArgument),
            Mutation::Routine(RoutineKind::Function, RoutineChange::ReturnType),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Volatility),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Security),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Cost),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Body),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Comment),
            Mutation::Routine(RoutineKind::Function, RoutineChange::ReturnsSet),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Language),
            Mutation::Routine(RoutineKind::Function, RoutineChange::ConfigParameters),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Strict),
            Mutation::Routine(RoutineKind::Function, RoutineChange::ParallelSafety),
            Mutation::Routine(RoutineKind::Function, RoutineChange::Leakproof),
            Mutation::Routine(RoutineKind::Function, RoutineChange::EstimatedRows),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::Signature),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::InOut),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::OutArgument),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::Security),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::Body),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::Comment),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::Language),
            Mutation::Routine(RoutineKind::Procedure, RoutineChange::ConfigParameters),
            Mutation::Trigger(TriggerChange::Timing),
            Mutation::Trigger(TriggerChange::Events),
            Mutation::Trigger(TriggerChange::Level),
            Mutation::Trigger(TriggerChange::Function),
            Mutation::Trigger(TriggerChange::Arguments),
            Mutation::Trigger(TriggerChange::ArgumentsReordered),
            Mutation::Trigger(TriggerChange::Columns),
            Mutation::Trigger(TriggerChange::When),
            Mutation::Trigger(TriggerChange::Enabled),
            Mutation::Trigger(TriggerChange::Constraint),
            Mutation::Trigger(TriggerChange::ConstraintTable),
            Mutation::Trigger(TriggerChange::OldTransitionTable),
            Mutation::Trigger(TriggerChange::NewTransitionTable),
            Mutation::Trigger(TriggerChange::Comment),
            Mutation::Table(TableChange::RowSecurityEnabled),
            Mutation::Table(TableChange::RowSecurityForced),
            Mutation::Table(TableChange::Partitioning),
            Mutation::Table(TableChange::PartitionStrategy),
            Mutation::Table(TableChange::PartitionKey),
            Mutation::Table(TableChange::Membership),
            Mutation::Table(TableChange::MembershipParent),
            Mutation::Table(TableChange::MembershipBound),
            Mutation::Table(TableChange::MembershipDefault),
            Mutation::Policy(PolicyChange::Permissive),
            Mutation::Policy(PolicyChange::Command),
            Mutation::Policy(PolicyChange::Roles),
            Mutation::Policy(PolicyChange::Using),
            Mutation::Policy(PolicyChange::WithCheck),
            Mutation::Policy(PolicyChange::Comment),
            Mutation::Sequence(SequenceChange::DataType),
            Mutation::Sequence(SequenceChange::Unlogged),
            Mutation::Sequence(SequenceChange::Start),
            Mutation::Sequence(SequenceChange::Increment),
            Mutation::Sequence(SequenceChange::Min),
            Mutation::Sequence(SequenceChange::Max),
            Mutation::Sequence(SequenceChange::Cache),
            Mutation::Sequence(SequenceChange::Cycle),
            Mutation::Sequence(SequenceChange::OwnedBy),
            Mutation::Sequence(SequenceChange::Comment),
            Mutation::Enum(EnumChange::LabelAdded),
            Mutation::Enum(EnumChange::LabelsReordered),
            Mutation::Enum(EnumChange::LabelRenamed),
            Mutation::Enum(EnumChange::Comment),
            Mutation::Domain(DomainChange::BaseType),
            Mutation::Domain(DomainChange::Collation),
            Mutation::Domain(DomainChange::NotNull),
            Mutation::Domain(DomainChange::Default),
            Mutation::Domain(DomainChange::CheckAdded),
            Mutation::Domain(DomainChange::CheckName),
            Mutation::Domain(DomainChange::CheckExpression),
            Mutation::Domain(DomainChange::CheckNotValid),
            Mutation::Domain(DomainChange::Comment),
            Mutation::Composite(CompositeChange::AttributeAdded),
            Mutation::Composite(CompositeChange::AttributeName),
            Mutation::Composite(CompositeChange::AttributeType),
            Mutation::Composite(CompositeChange::AttributeCollation),
            Mutation::Composite(CompositeChange::AttributeComment),
            Mutation::Composite(CompositeChange::Comment),
            Mutation::Extension(ExtensionChange::Version),
            Mutation::Extension(ExtensionChange::Relocatable),
            Mutation::Extension(ExtensionChange::InstallSchema),
            Mutation::Extension(ExtensionChange::Comment),
            Mutation::Rename(RenameTarget::Schema, IdFate::Kept),
            Mutation::Rename(RenameTarget::Schema, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Table, IdFate::Kept),
            Mutation::Rename(RenameTarget::Table, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Column, IdFate::Kept),
            Mutation::Rename(RenameTarget::Column, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Constraint, IdFate::Kept),
            Mutation::Rename(RenameTarget::Constraint, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Index, IdFate::Kept),
            Mutation::Rename(RenameTarget::Index, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Trigger, IdFate::Kept),
            Mutation::Rename(RenameTarget::Trigger, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Policy, IdFate::Kept),
            Mutation::Rename(RenameTarget::Policy, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Sequence, IdFate::Kept),
            Mutation::Rename(RenameTarget::Sequence, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Enum, IdFate::Kept),
            Mutation::Rename(RenameTarget::Enum, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Domain, IdFate::Kept),
            Mutation::Rename(RenameTarget::Domain, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Composite, IdFate::Kept),
            Mutation::Rename(RenameTarget::Composite, IdFate::Reminted),
            Mutation::Rename(RenameTarget::View, IdFate::Kept),
            Mutation::Rename(RenameTarget::View, IdFate::Reminted),
            Mutation::Rename(RenameTarget::Matview, IdFate::Kept),
            Mutation::Rename(RenameTarget::Matview, IdFate::Reminted),
            Mutation::Rename(RenameTarget::MatviewIndex, IdFate::Kept),
            Mutation::Rename(RenameTarget::MatviewIndex, IdFate::Reminted),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Function, false),
                IdFate::Kept,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Function, false),
                IdFate::Reminted,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Function, true),
                IdFate::Kept,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Function, true),
                IdFate::Reminted,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Procedure, false),
                IdFate::Kept,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Procedure, false),
                IdFate::Reminted,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Procedure, true),
                IdFate::Kept,
            ),
            Mutation::Rename(
                RenameTarget::Routine(RoutineKind::Procedure, true),
                IdFate::Reminted,
            ),
            Mutation::Rename(RenameTarget::Extension, IdFate::Kept),
            Mutation::Rename(RenameTarget::Extension, IdFate::Reminted),
            Mutation::Extra(ExtraTarget::Schema),
            Mutation::Extra(ExtraTarget::Sequence),
            Mutation::Extra(ExtraTarget::Column),
        ];

        fn column_spec() -> impl Strategy<Value = ColumnSpec> {
            (
                0..DATA_TYPES.len(),
                0..COLLATIONS.len(),
                any::<bool>(),
                0..RULES,
                proptest::option::of(0u8..3),
            )
                .prop_map(|(data_type, collation, not_null, rule, comment)| {
                    ColumnSpec {
                        data_type,
                        collation,
                        not_null,
                        rule,
                        comment,
                    }
                })
        }

        fn constraint_spec() -> impl Strategy<Value = ConstraintSpec> {
            (
                0..CONSTRAINT_KINDS,
                0..VARIANTS,
                any::<bool>(),
                0..DEFERRABILITIES,
            )
                .prop_map(|(kind, variant, flag, deferrability)| ConstraintSpec {
                    kind,
                    variant,
                    flag,
                    deferrability,
                })
        }

        fn index_spec() -> impl Strategy<Value = IndexSpec> {
            (
                any::<bool>(),
                0..METHODS.len(),
                0..COLUMN_SHAPES,
                0..ORDERS,
                any::<bool>(),
                any::<bool>(),
                proptest::option::of(0u8..3),
            )
                .prop_map(
                    |(
                        unique,
                        method,
                        column_shape,
                        order,
                        include,
                        nulls_not_distinct,
                        predicate,
                    )| {
                        IndexSpec {
                            unique,
                            method,
                            column_shape,
                            order,
                            include,
                            nulls_not_distinct,
                            predicate,
                        }
                    },
                )
        }

        fn trigger_spec() -> impl Strategy<Value = TriggerSpec> {
            (
                0..TIMINGS.len(),
                0..EVENT_SETS.len(),
                any::<bool>(),
                0u8..3,
                any::<bool>(),
                any::<bool>(),
                proptest::option::of(0u8..3),
                any::<bool>(),
                (
                    0..TRIGGER_CONSTRAINTS,
                    0u8..3,
                    proptest::option::of(0u8..3),
                    proptest::option::of(0u8..3),
                ),
                proptest::option::of(0u8..3),
            )
                .prop_map(
                    |(
                        timing,
                        events,
                        statement,
                        function,
                        arguments,
                        columns,
                        when,
                        enabled,
                        (constraint, constraint_table, old_table, new_table),
                        comment,
                    )| TriggerSpec {
                        timing,
                        events,
                        statement,
                        function,
                        arguments,
                        columns,
                        when,
                        enabled,
                        constraint,
                        constraint_table,
                        old_table,
                        new_table,
                        comment,
                        arguments_reversed: false,
                    },
                )
        }

        fn policy_spec() -> impl Strategy<Value = PolicySpec> {
            (
                any::<bool>(),
                0..POLICY_COMMANDS.len(),
                0..ROLE_SETS.len(),
                proptest::option::of(0u8..3),
                proptest::option::of(0u8..3),
                proptest::option::of(0u8..3),
            )
                .prop_map(
                    |(permissive, command, roles, using, with_check, comment)| PolicySpec {
                        permissive,
                        command,
                        roles,
                        using,
                        with_check,
                        comment,
                    },
                )
        }

        fn table_spec() -> impl Strategy<Value = TableSpec> {
            (
                proptest::option::of(0u8..3),
                any::<bool>(),
                proptest::collection::vec(column_spec(), 0..4),
                proptest::collection::vec(constraint_spec(), 0..4),
                proptest::collection::vec(index_spec(), 0..4),
                proptest::collection::vec(trigger_spec(), 0..3),
                any::<bool>(),
                any::<bool>(),
                proptest::option::of((0..PARTITION_STRATEGIES.len(), 0u8..3)),
                proptest::option::of((0u8..3, 0u8..3, any::<bool>())),
                proptest::collection::vec(policy_spec(), 0..3),
            )
                .prop_map(
                    |(
                        comment,
                        unlogged,
                        columns,
                        constraints,
                        indexes,
                        triggers,
                        row_security_enabled,
                        row_security_forced,
                        partitioning,
                        membership,
                        policies,
                    )| TableSpec {
                        comment,
                        unlogged,
                        columns,
                        constraints,
                        indexes,
                        triggers,
                        row_security_enabled,
                        row_security_forced,
                        partitioning,
                        membership,
                        policies,
                    },
                )
        }

        fn sequence_spec() -> impl Strategy<Value = SequenceSpec> {
            (
                0..SEQUENCE_TYPES.len(),
                any::<bool>(),
                0u8..3,
                0u8..3,
                0u8..3,
                0u8..3,
                0u8..3,
                any::<bool>(),
                proptest::option::of(0u8..3),
                proptest::option::of(0u8..3),
            )
                .prop_map(
                    |(
                        data_type,
                        unlogged,
                        start,
                        increment,
                        min,
                        max,
                        cache,
                        cycle,
                        owned_by,
                        comment,
                    )| SequenceSpec {
                        data_type,
                        unlogged,
                        start,
                        increment,
                        min,
                        max,
                        cache,
                        cycle,
                        owned_by,
                        comment,
                    },
                )
        }

        fn enum_spec() -> impl Strategy<Value = EnumSpec> {
            (
                1..=ENUM_LABELS_MAX,
                any::<bool>(),
                0u8..3,
                proptest::option::of(0u8..3),
            )
                .prop_map(|(labels, reversed, renamed, comment)| EnumSpec {
                    labels,
                    reversed,
                    renamed,
                    comment,
                })
        }

        fn domain_spec() -> impl Strategy<Value = DomainSpec> {
            let check = (proptest::option::of(0u8..3), 0u8..3, any::<bool>()).prop_map(
                |(named, expression, not_valid)| DomainCheckSpec {
                    named,
                    expression,
                    not_valid,
                },
            );
            (
                0..DATA_TYPES.len(),
                0..COLLATIONS.len(),
                any::<bool>(),
                proptest::option::of(0u8..3),
                proptest::collection::vec(check, 0..3),
                proptest::option::of(0u8..3),
            )
                .prop_map(
                    |(base_type, collation, not_null, default, checks, comment)| DomainSpec {
                        base_type,
                        collation,
                        not_null,
                        default,
                        checks,
                        comment,
                    },
                )
        }

        fn composite_spec() -> impl Strategy<Value = CompositeSpec> {
            let attribute = (
                0u8..3,
                0..DATA_TYPES.len(),
                0..COLLATIONS.len(),
                proptest::option::of(0u8..3),
            )
                .prop_map(|(name, data_type, collation, comment)| AttributeSpec {
                    name,
                    data_type,
                    collation,
                    comment,
                });
            (
                proptest::collection::vec(attribute, 0..4),
                proptest::option::of(0u8..3),
            )
                .prop_map(|(attributes, comment)| CompositeSpec {
                    attributes,
                    comment,
                })
        }

        fn extension_spec() -> impl Strategy<Value = ExtensionSpec> {
            (0u8..3, any::<bool>(), 0u8..3, proptest::option::of(0u8..3)).prop_map(
                |(version, relocatable, install_schema, comment)| ExtensionSpec {
                    version,
                    relocatable,
                    install_schema,
                    comment,
                },
            )
        }

        fn view_spec() -> impl Strategy<Value = ViewSpec> {
            (
                0u8..3,
                0..DATA_TYPES.len(),
                proptest::option::of(0u8..3),
                0u8..3,
                0..CHECK_OPTIONS.len(),
                any::<bool>(),
                any::<bool>(),
                proptest::option::of(0u8..3),
            )
                .prop_map(
                    |(
                        definition,
                        column_type,
                        column_comment,
                        dependency,
                        check_option,
                        security_barrier,
                        security_invoker,
                        comment,
                    )| ViewSpec {
                        definition,
                        column_type,
                        column_comment,
                        dependency,
                        check_option,
                        security_barrier,
                        security_invoker,
                        comment,
                    },
                )
        }

        fn matview_spec() -> impl Strategy<Value = MatviewSpec> {
            (
                0u8..3,
                0..DATA_TYPES.len(),
                0u8..3,
                any::<bool>(),
                proptest::option::of(0u8..3),
                proptest::collection::vec(index_spec(), 0..4),
            )
                .prop_map(
                    |(definition, column_type, dependency, populated, comment, indexes)| {
                        MatviewSpec {
                            definition,
                            column_type,
                            dependency,
                            populated,
                            comment,
                            indexes,
                        }
                    },
                )
        }

        fn routine_spec() -> impl Strategy<Value = RoutineSpec> {
            (
                any::<bool>(),
                any::<bool>(),
                0..DATA_TYPES.len(),
                0..VOLATILITIES.len(),
                any::<bool>(),
                0u8..3,
                0u8..3,
                proptest::option::of(0u8..3),
                (
                    any::<bool>(),
                    0..LANGUAGES.len(),
                    0..CONFIGS.len(),
                    any::<bool>(),
                    0..PARALLEL_SAFETIES.len(),
                    any::<bool>(),
                    0u8..3,
                ),
            )
                .prop_map(
                    |(
                        inout,
                        out_argument,
                        return_type,
                        volatility,
                        security,
                        cost,
                        body,
                        comment,
                        (returns_set, language, config, strict, parallel_safety, leakproof, rows),
                    )| {
                        RoutineSpec {
                            signature: 0,
                            inout,
                            out_argument,
                            return_type,
                            returns_set,
                            language,
                            volatility,
                            security,
                            config,
                            strict,
                            parallel_safety,
                            leakproof,
                            cost,
                            rows,
                            body,
                            comment,
                        }
                    },
                )
        }

        /// Overload families: member `j` takes signature `j`.
        fn families() -> impl Strategy<Value = Vec<Vec<RoutineSpec>>> {
            proptest::collection::vec(
                proptest::collection::vec(routine_spec(), 0..=FAMILY_MAX),
                0..3,
            )
            .prop_map(|families| {
                families
                    .into_iter()
                    .map(|members| {
                        members
                            .into_iter()
                            .enumerate()
                            .map(|(j, member)| RoutineSpec {
                                signature: j,
                                ..member
                            })
                            .collect()
                    })
                    .collect()
            })
        }

        fn schema_spec() -> impl Strategy<Value = SchemaSpec> {
            (
                proptest::option::of(0u8..3),
                proptest::collection::vec(sequence_spec(), 0..3),
                proptest::collection::vec(enum_spec(), 0..3),
                proptest::collection::vec(domain_spec(), 0..3),
                proptest::collection::vec(composite_spec(), 0..3),
                proptest::collection::vec(table_spec(), 0..4),
                proptest::collection::vec(view_spec(), 0..3),
                proptest::collection::vec(matview_spec(), 0..3),
                families(),
                families(),
            )
                .prop_map(
                    |(
                        comment,
                        sequences,
                        enums,
                        domains,
                        composites,
                        tables,
                        views,
                        materialized_views,
                        functions,
                        procedures,
                    )| {
                        SchemaSpec {
                            comment,
                            sequences,
                            enums,
                            domains,
                            composites,
                            tables,
                            views,
                            materialized_views,
                            functions,
                            procedures,
                        }
                    },
                )
        }

        type World = (Vec<SchemaSpec>, Vec<ExtensionSpec>, usize, Pick, u64);

        fn world() -> impl Strategy<Value = World> {
            (
                proptest::collection::vec(schema_spec(), 0..4),
                proptest::collection::vec(extension_spec(), 0..4),
                0..MUTATIONS.len(),
                any::<Pick>(),
                any::<u64>(),
            )
        }

        fn comment_text(comment: Option<u8>) -> Option<String> {
            comment.map(|n| format!("comment {n}"))
        }

        fn toggled(comment: Option<u8>) -> Option<u8> {
            match comment {
                None => Some(0),
                Some(_) => None,
            }
        }

        fn rule(index: usize) -> ColumnGenerationRule {
            match index {
                0 => ColumnGenerationRule::None,
                1 => ColumnGenerationRule::DefaultExpression("0".to_string()),
                2 => ColumnGenerationRule::Identity(
                    IdentityGeneration::ByDefault,
                    IdentitySequence::new(data_type("bigint"), false, 1, 1, 1, i64::MAX, 1, false),
                ),
                _ => ColumnGenerationRule::GeneratedExpression("1".to_string()),
            }
        }

        fn deferrability(index: usize) -> Deferrability {
            match index {
                0 => Deferrability::NotDeferrable,
                1 => Deferrability::Deferrable {
                    initially_deferred: false,
                },
                _ => Deferrability::Deferrable {
                    initially_deferred: true,
                },
            }
        }

        /// Every kind maps `variant` to its key column (and a foreign key
        /// also to its referenced table), `flag` to one boolean-like field,
        /// and `deferrability` to its deferrability — a check, which
        /// PostgreSQL forbids to defer, to its expression instead.
        /// `external` only sets a foreign key's selection flag. A foreign
        /// key's second column `c9` exists only for its order-free
        /// `ON DELETE SET NULL` column list.
        fn constraint_kind(
            spec: &ConstraintSpec,
            external: bool,
            shuffler: &mut Shuffler,
        ) -> ConstraintKind {
            let key = vec![format!("c{}", spec.variant)];
            let deferrability = deferrability(spec.deferrability);
            match spec.kind {
                0 => ConstraintKind::PrimaryKey {
                    columns: key,
                    include: if spec.flag {
                        vec!["c9".to_string()]
                    } else {
                        vec![]
                    },
                    deferrability,
                },
                1 => ConstraintKind::Unique {
                    columns: key,
                    include: vec![],
                    nulls_not_distinct: spec.flag,
                    deferrability,
                },
                2 => {
                    let columns = vec![key[0].clone(), "c9".to_string()];
                    ConstraintKind::ForeignKey {
                        on_delete: DeleteAction::SetNull {
                            columns: Some(
                                shuffler.order_free("foreign-key SET NULL columns", &columns),
                            ),
                        },
                        columns,
                        referenced_table: Reference::new(format!("s0.t{}", spec.variant), external)
                            .unwrap(),
                        referenced_columns: vec!["c0".to_string(), "c1".to_string()],
                        on_update: ReferentialAction::NoAction,
                        match_type: MatchType::Simple,
                        deferrability,
                        not_valid: spec.flag,
                    }
                }
                3 => ConstraintKind::Check(
                    CheckConstraintDetails::new(
                        format!("c{} >= {}", spec.variant, spec.deferrability),
                        spec.flag,
                        false,
                    )
                    .unwrap(),
                ),
                _ => ConstraintKind::Exclusion {
                    using: AccessMethod::new("gist").unwrap(),
                    elements: vec![ExclusionElement::new(
                        ColumnOrExpression::Column(format!("c{}", spec.variant)),
                        None,
                        None,
                        None,
                        None,
                        "&&",
                    )],
                    predicate: spec.flag.then(|| "c0 > 0".to_string()),
                    include: vec![],
                    deferrability,
                },
            }
        }

        fn index_column(spec: &IndexSpec) -> IndexColumn {
            let (sort_order, nulls_order) = match spec.order {
                0 => (None, None),
                1 => (Some(SortOrder::Asc), Some(NullsOrder::Last)),
                _ => (Some(SortOrder::Desc), Some(NullsOrder::First)),
            };
            let plain = ColumnOrExpression::Column("c0".to_string());
            let (target, operator_class, collation) = match spec.column_shape {
                0 => (plain, None, None),
                1 => (
                    ColumnOrExpression::Expression("lower(c0)".to_string()),
                    None,
                    None,
                ),
                2 => (plain, None, Some("C".to_string())),
                _ => (
                    plain,
                    Some(OperatorClass::new(
                        "gist_trgm_ops",
                        BTreeMap::from([("siglen".to_string(), "32".to_string())]),
                    )),
                    None,
                ),
            };
            IndexColumn::new(target, operator_class, sort_order, nulls_order, collation)
        }

        fn build_index(spec: &IndexSpec, id_value: &str, name_value: &str) -> Index {
            Index::new(
                id(id_value),
                name(name_value),
                spec.unique,
                AccessMethod::new(METHODS[spec.method]).unwrap(),
                vec![index_column(spec)],
                if spec.include {
                    vec!["c1".to_string()]
                } else {
                    vec![]
                },
                spec.nulls_not_distinct,
                spec.predicate.map(|n| format!("c0 > {n}")),
            )
        }

        /// Permutes sibling order from a seed the deterministic runner drew;
        /// the identity shuffler leaves every order as generated. Order-free
        /// lists ([`diff`], Order-free lists) draw from a second stream, so
        /// a mutation that changes such a list's length never shifts a
        /// sibling permutation.
        struct Shuffler {
            state: u64,
            set_state: u64,
            moved: usize,
            discriminating: usize,
            /// Per order-free list: (lists of two elements or more, lists
            /// whose order the permutation changed).
            order_free: BTreeMap<&'static str, (usize, usize)>,
        }

        /// One xorshift64 step.
        fn next_state(state: &mut u64) -> u64 {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            *state
        }

        impl Shuffler {
            fn identity() -> Self {
                Self {
                    state: 0,
                    set_state: 0,
                    moved: 0,
                    discriminating: 0,
                    order_free: BTreeMap::new(),
                }
            }

            fn seeded(seed: u64) -> Self {
                Self {
                    state: seed | 1,
                    set_state: seed.rotate_left(32) | 1,
                    moved: 0,
                    discriminating: 0,
                    order_free: BTreeMap::new(),
                }
            }

            /// `items` in a permuted order: the generator knows `list` is
            /// order-free, so the permuted model is the same database
            /// state and must diff empty.
            fn order_free<T: Clone + PartialEq>(
                &mut self,
                list: &'static str,
                items: &[T],
            ) -> Vec<T> {
                let mut permuted = items.to_vec();
                if self.set_state == 0 || items.len() < 2 {
                    return permuted;
                }
                for i in (1..permuted.len()).rev() {
                    let j = (next_state(&mut self.set_state) % (i as u64 + 1)) as usize;
                    permuted.swap(i, j);
                }
                let entry = self.order_free.entry(list).or_default();
                entry.0 += 1;
                entry.1 += usize::from(permuted != items);
                permuted
            }

            /// The order to emit `specs`' siblings in. A permutation is
            /// discriminating when some position now holds a sibling whose
            /// spec differs from the one generated there — pairing by
            /// position would then compare unequal attributes.
            fn order<T: PartialEq>(&mut self, specs: &[T]) -> Vec<usize> {
                let mut order: Vec<usize> = (0..specs.len()).collect();
                if self.state == 0 {
                    return order;
                }
                for i in (1..order.len()).rev() {
                    let j = (next_state(&mut self.state) % (i as u64 + 1)) as usize;
                    if j != i {
                        order.swap(i, j);
                        self.moved += 1;
                    }
                }
                if order
                    .iter()
                    .enumerate()
                    .any(|(position, &original)| specs[original] != specs[position])
                {
                    self.discriminating += 1;
                }
                order
            }
        }

        /// Appended to the renamed entity's generated name; no generated
        /// name ends with it, so the new name collides with no sibling.
        const RENAMED_SUFFIX: &str = "_r";

        /// The one entity a rename mutation targets, by its id path.
        /// `name` appends [`RENAMED_SUFFIX`] to its name; `keep_id` mints
        /// its id under [`BASE`] whatever the build's prefix, so both sides
        /// carry one id.
        #[derive(Debug, Clone)]
        struct Renamed {
            path: String,
            name: bool,
            keep_id: bool,
        }

        /// Mints every id as `{prefix}_{path}` and keeps every generated
        /// name, except the [`Renamed`] entity's.
        #[derive(Clone, Copy)]
        struct Ids<'a> {
            prefix: &'a str,
            renamed: Option<&'a Renamed>,
        }

        impl<'a> Ids<'a> {
            fn plain(prefix: &'a str) -> Self {
                Self {
                    prefix,
                    renamed: None,
                }
            }

            /// (id, name) of the entity at `path` generated as `name_value`.
            fn of(&self, path: &str, name_value: String) -> (String, String) {
                match self.renamed.filter(|renamed| renamed.path == path) {
                    None => (format!("{}_{path}", self.prefix), name_value),
                    Some(renamed) => (
                        format!(
                            "{}_{path}",
                            if renamed.keep_id { BASE } else { self.prefix }
                        ),
                        if renamed.name {
                            format!("{name_value}{RENAMED_SUFFIX}")
                        } else {
                            name_value
                        },
                    ),
                }
            }
        }

        /// Builds the model; `ids` mints every id and name (names never
        /// depend on its prefix), `shuffler` permutes each sibling list (an
        /// overload family's members included), and `external` sets every
        /// reference's selection flag.
        fn build(
            specs: &[SchemaSpec],
            ids: Ids<'_>,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> Vec<SchemaModel> {
            shuffler
                .order(specs)
                .into_iter()
                .map(|s| build_schema(&specs[s], ids, s, shuffler, external))
                .collect()
        }

        fn build_schema(
            spec: &SchemaSpec,
            ids: Ids<'_>,
            s: usize,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> SchemaModel {
            let sequences = shuffler
                .order(&spec.sequences)
                .into_iter()
                .map(|q| {
                    let (id_value, name_value) = ids.of(&format!("s{s}_q{q}"), format!("q{q}"));
                    build_sequence(&spec.sequences[q], &id_value, &name_value, external)
                })
                .collect();
            let enums = shuffler
                .order(&spec.enums)
                .into_iter()
                .map(|e| {
                    let (id_value, name_value) = ids.of(&format!("s{s}_en{e}"), format!("en{e}"));
                    build_enum(&spec.enums[e], &id_value, &name_value)
                })
                .collect();
            let domains = shuffler
                .order(&spec.domains)
                .into_iter()
                .map(|d| {
                    let (id_value, name_value) = ids.of(&format!("s{s}_d{d}"), format!("d{d}"));
                    build_domain(&spec.domains[d], &id_value, &name_value, shuffler)
                })
                .collect();
            let composites = shuffler
                .order(&spec.composites)
                .into_iter()
                .map(|c| {
                    let (id_value, name_value) = ids.of(&format!("s{s}_ct{c}"), format!("ct{c}"));
                    build_composite(&spec.composites[c], &id_value, &name_value)
                })
                .collect();
            let tables = shuffler
                .order(&spec.tables)
                .into_iter()
                .map(|t| build_table(&spec.tables[t], ids, s, t, shuffler, external))
                .collect();
            let views = shuffler
                .order(&spec.views)
                .into_iter()
                .map(|v| {
                    let (id_value, name_value) = ids.of(&format!("s{s}_v{v}"), format!("v{v}"));
                    build_view(&spec.views[v], &id_value, &name_value, external, shuffler)
                })
                .collect();
            let materialized_views = shuffler
                .order(&spec.materialized_views)
                .into_iter()
                .map(|m| {
                    let matview = &spec.materialized_views[m];
                    let indexes = shuffler
                        .order(&matview.indexes)
                        .into_iter()
                        .map(|i| {
                            let (id_value, name_value) =
                                ids.of(&format!("s{s}_m{m}_i{i}"), format!("m{m}_i{i}"));
                            build_index(&matview.indexes[i], &id_value, &name_value)
                        })
                        .collect();
                    let (id_value, name_value) = ids.of(&format!("s{s}_m{m}"), format!("m{m}"));
                    MaterializedView::new(
                        id(&id_value),
                        name(&name_value),
                        view_columns(matview.column_type, None),
                        definition(&format!("SELECT {}", matview.definition)),
                        dependencies(
                            "materialized-view dependencies",
                            matview.dependency,
                            external,
                            shuffler,
                        ),
                        matview.populated,
                        indexes,
                        comment_text(matview.comment),
                    )
                })
                .collect();
            let functions = routines(spec, RoutineKind::Function, ids, s, shuffler)
                .into_iter()
                .map(|(routine, id_value, name_value)| {
                    build_function(routine, &id_value, &name_value, shuffler)
                })
                .collect();
            let procedures = routines(spec, RoutineKind::Procedure, ids, s, shuffler)
                .into_iter()
                .map(|(routine, id_value, name_value)| {
                    build_procedure(routine, &id_value, &name_value, shuffler)
                })
                .collect();
            let (id_value, name_value) = ids.of(&format!("s{s}"), format!("s{s}"));
            SchemaModel::new(
                id(&id_value),
                name(&name_value),
                comment_text(spec.comment),
                sequences,
                enums,
                domains,
                composites,
                tables,
                views,
                materialized_views,
                functions,
                procedures,
            )
        }

        fn build_sequence(
            spec: &SequenceSpec,
            id_value: &str,
            name_value: &str,
            external: bool,
        ) -> Sequence {
            Sequence::new(
                id(id_value),
                name(name_value),
                data_type(SEQUENCE_TYPES[spec.data_type]),
                spec.unlogged,
                1 + i64::from(spec.start),
                1 + i64::from(spec.increment),
                i64::from(spec.min),
                1000 + i64::from(spec.max),
                1 + i64::from(spec.cache),
                spec.cycle,
                spec.owned_by
                    .map(|n| Reference::new(format!("s0.t{n}.c0"), external).unwrap()),
                comment_text(spec.comment),
            )
        }

        fn build_enum(spec: &EnumSpec, id_value: &str, name_value: &str) -> EnumType {
            let mut labels: Vec<String> = (0..spec.labels)
                .map(|i| {
                    if i == 0 {
                        format!("l0_{}", spec.renamed)
                    } else {
                        format!("l{i}")
                    }
                })
                .collect();
            if spec.reversed {
                labels.reverse();
            }
            EnumType::new(
                id(id_value),
                name(name_value),
                labels,
                comment_text(spec.comment),
            )
        }

        fn build_domain(
            spec: &DomainSpec,
            id_value: &str,
            name_value: &str,
            shuffler: &mut Shuffler,
        ) -> DomainType {
            let checks: Vec<DomainCheckConstraint> = spec
                .checks
                .iter()
                .map(|check| {
                    DomainCheckConstraint::new(
                        check.named.map(|n| name(&format!("chk{n}"))),
                        format!("VALUE > {}", check.expression),
                        check.not_valid,
                    )
                })
                .collect();
            DomainType::new(
                id(id_value),
                name(name_value),
                data_type(DATA_TYPES[spec.base_type]),
                COLLATIONS[spec.collation].map(str::to_string),
                spec.not_null,
                spec.default.map(|n| n.to_string()),
                shuffler.order_free("domain checks", &checks),
                comment_text(spec.comment),
            )
        }

        fn build_composite(
            spec: &CompositeSpec,
            id_value: &str,
            name_value: &str,
        ) -> CompositeType {
            CompositeType::new(
                id(id_value),
                name(name_value),
                spec.attributes
                    .iter()
                    .enumerate()
                    .map(|(a, attribute)| {
                        CompositeAttribute::new(
                            name(&format!("a{a}_{}", attribute.name)),
                            data_type(DATA_TYPES[attribute.data_type]),
                            COLLATIONS[attribute.collation].map(str::to_string),
                            comment_text(attribute.comment),
                        )
                    })
                    .collect(),
                comment_text(spec.comment),
            )
        }

        fn build_policy(
            spec: &PolicySpec,
            id_value: &str,
            name_value: &str,
            shuffler: &mut Shuffler,
        ) -> RlsPolicy {
            let roles: Vec<String> = ROLE_SETS[spec.roles]
                .iter()
                .map(|role| role.to_string())
                .collect();
            RlsPolicy::new(
                id(id_value),
                name(name_value),
                spec.permissive,
                POLICY_COMMANDS[spec.command],
                shuffler.order_free("policy roles", &roles),
                spec.using.map(|n| format!("c0 = {n}")),
                spec.with_check.map(|n| format!("c0 <> {n}")),
                comment_text(spec.comment),
            )
        }

        /// Database-scoped, so ids and names carry no schema; `external`
        /// sets every install schema's selection flag.
        fn build_extensions(
            specs: &[ExtensionSpec],
            ids: Ids<'_>,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> Vec<Extension> {
            shuffler
                .order(specs)
                .into_iter()
                .map(|x| {
                    let spec = &specs[x];
                    let (id_value, name_value) = ids.of(&format!("x{x}"), format!("x{x}"));
                    Extension::new(
                        id(&id_value),
                        name(&name_value),
                        ExtensionVersion::new(format!("1.{}", spec.version)).unwrap(),
                        spec.relocatable,
                        Reference::new(format!("s{}", spec.install_schema), external).unwrap(),
                        comment_text(spec.comment),
                    )
                })
                .collect()
        }

        fn view_columns(column_type: usize, comment: Option<u8>) -> Vec<ViewColumn> {
            vec![ViewColumn::new(
                name("c0"),
                data_type(DATA_TYPES[column_type]),
                comment_text(comment),
            )]
        }

        /// Two tables named by `dependency`, so a dependency mutation
        /// changes both and the list is long enough to permute.
        fn dependencies(
            list: &'static str,
            dependency: u8,
            external: bool,
            shuffler: &mut Shuffler,
        ) -> Vec<Reference> {
            let references = [
                Reference::new(format!("s0.t{dependency}"), external).unwrap(),
                Reference::new(format!("s1.t{dependency}"), external).unwrap(),
            ];
            shuffler.order_free(list, &references)
        }

        fn build_view(
            spec: &ViewSpec,
            id_value: &str,
            name_value: &str,
            external: bool,
            shuffler: &mut Shuffler,
        ) -> View {
            View::new(
                id(id_value),
                name(name_value),
                view_columns(spec.column_type, spec.column_comment),
                definition(&format!("SELECT {}", spec.definition)),
                dependencies("view dependencies", spec.dependency, external, shuffler),
                CHECK_OPTIONS[spec.check_option],
                spec.security_barrier,
                spec.security_invoker,
                comment_text(spec.comment),
            )
        }

        /// Every member of every `kind` family, flattened and shuffled
        /// as one sibling list, with its id and name.
        fn routines<'a>(
            spec: &'a SchemaSpec,
            kind: RoutineKind,
            ids: Ids<'_>,
            s: usize,
            shuffler: &mut Shuffler,
        ) -> Vec<(&'a RoutineSpec, String, String)> {
            let letter = kind.letter();
            let members: Vec<(usize, usize, &RoutineSpec)> = kind
                .families(spec)
                .iter()
                .enumerate()
                .flat_map(|(k, family)| {
                    family
                        .iter()
                        .enumerate()
                        .map(move |(j, member)| (k, j, member))
                })
                .collect();
            let specs: Vec<&RoutineSpec> = members.iter().map(|&(_, _, member)| member).collect();
            shuffler
                .order(&specs)
                .into_iter()
                .map(|position| {
                    let (k, j, member) = members[position];
                    let (id_value, name_value) =
                        ids.of(&format!("s{s}_{letter}{k}_{j}"), format!("{letter}{k}"));
                    (member, id_value, name_value)
                })
                .collect()
        }

        /// Input arguments from the signature (IN, or INOUT when `inout`),
        /// then an OUT argument when `out_argument`.
        fn routine_arguments(spec: &RoutineSpec) -> Vec<Argument> {
            let mode = if spec.inout {
                ArgumentMode::InOut
            } else {
                ArgumentMode::In
            };
            let mut arguments: Vec<Argument> = SIGNATURES[spec.signature]
                .iter()
                .map(|type_value| Argument::new(None, data_type(type_value), mode, None))
                .collect();
            if spec.out_argument {
                arguments.push(Argument::new(
                    None,
                    data_type("text"),
                    ArgumentMode::Out,
                    None,
                ));
            }
            arguments
        }

        fn routine_security(definer: bool) -> RoutineSecurity {
            if definer {
                RoutineSecurity::Definer
            } else {
                RoutineSecurity::Invoker
            }
        }

        fn build_function(
            spec: &RoutineSpec,
            id_value: &str,
            name_value: &str,
            shuffler: &mut Shuffler,
        ) -> Function {
            Function::new(
                id(id_value),
                name(name_value),
                routine_arguments(spec),
                data_type(DATA_TYPES[spec.return_type]),
                spec.returns_set,
                Language::new(LANGUAGES[spec.language]).unwrap(),
                VOLATILITIES[spec.volatility],
                routine_security(spec.security),
                shuffler.order_free("function SET clauses", &config_parameters(spec.config)),
                spec.strict,
                PARALLEL_SAFETIES[spec.parallel_safety],
                spec.leakproof,
                100.0 + f64::from(spec.cost),
                f64::from(spec.rows),
                SourceCode::new(format!("SELECT {}", spec.body)).unwrap(),
                comment_text(spec.comment),
            )
        }

        fn config_parameters(config: usize) -> Vec<String> {
            CONFIGS[config]
                .iter()
                .map(|entry| entry.to_string())
                .collect()
        }

        fn build_procedure(
            spec: &RoutineSpec,
            id_value: &str,
            name_value: &str,
            shuffler: &mut Shuffler,
        ) -> Procedure {
            Procedure::new(
                id(id_value),
                name(name_value),
                routine_arguments(spec),
                Language::new(LANGUAGES[spec.language]).unwrap(),
                routine_security(spec.security),
                shuffler.order_free("procedure SET clauses", &config_parameters(spec.config)),
                SourceCode::new(format!("SELECT {}", spec.body)).unwrap(),
                comment_text(spec.comment),
            )
        }

        fn build_trigger(
            spec: &TriggerSpec,
            id_value: &str,
            name_value: &str,
            external: bool,
            shuffler: &mut Shuffler,
        ) -> Trigger {
            let columns = ["c0".to_string(), "c1".to_string()];
            Trigger::new(
                id(id_value),
                name(name_value),
                TIMINGS[spec.timing],
                shuffler.order_free("trigger events", EVENT_SETS[spec.events]),
                if spec.statement {
                    TriggerLevel::Statement
                } else {
                    TriggerLevel::Row
                },
                Reference::new(format!("s0.f{}", spec.function), external).unwrap(),
                match (spec.arguments, spec.arguments_reversed) {
                    (false, _) => vec![],
                    (true, false) => vec!["x".to_string(), "y".to_string()],
                    (true, true) => vec!["y".to_string(), "x".to_string()],
                },
                spec.columns
                    .then(|| shuffler.order_free("trigger UPDATE OF columns", &columns)),
                spec.when.map(|n| format!("new.c0 > {n}")),
                spec.old_table.map(|n| name(&format!("old_rows{n}"))),
                spec.new_table.map(|n| name(&format!("new_rows{n}"))),
                spec.enabled,
                (spec.constraint > 0).then(|| {
                    ConstraintTriggerDetails::new(
                        deferrability(spec.constraint - 1),
                        Some(
                            Reference::new(format!("s0.t{}", spec.constraint_table), external)
                                .unwrap(),
                        ),
                    )
                }),
                comment_text(spec.comment),
            )
        }

        fn build_table(
            spec: &TableSpec,
            ids: Ids<'_>,
            s: usize,
            t: usize,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> Table {
            let columns = shuffler
                .order(&spec.columns)
                .into_iter()
                .map(|c| {
                    let column = &spec.columns[c];
                    let (id_value, name_value) =
                        ids.of(&format!("s{s}_t{t}_c{c}"), format!("c{c}"));
                    Column::new(
                        id(&id_value),
                        name(&name_value),
                        data_type(DATA_TYPES[column.data_type]),
                        COLLATIONS[column.collation].map(str::to_string),
                        column.not_null,
                        rule(column.rule),
                        comment_text(column.comment),
                    )
                })
                .collect();
            // Constraint and index names stay unique per schema, as
            // PostgreSQL requires of index names and index-backed
            // constraint names.
            let constraints = shuffler
                .order(&spec.constraints)
                .into_iter()
                .map(|k| {
                    let (id_value, name_value) =
                        ids.of(&format!("s{s}_t{t}_k{k}"), format!("t{t}_k{k}"));
                    Constraint::new(
                        id(&id_value),
                        name(&name_value),
                        constraint_kind(&spec.constraints[k], external, shuffler),
                    )
                })
                .collect();
            let indexes = shuffler
                .order(&spec.indexes)
                .into_iter()
                .map(|i| {
                    let (id_value, name_value) =
                        ids.of(&format!("s{s}_t{t}_i{i}"), format!("t{t}_i{i}"));
                    build_index(&spec.indexes[i], &id_value, &name_value)
                })
                .collect();
            let triggers = shuffler
                .order(&spec.triggers)
                .into_iter()
                .map(|g| {
                    let (id_value, name_value) =
                        ids.of(&format!("s{s}_t{t}_g{g}"), format!("t{t}_g{g}"));
                    build_trigger(
                        &spec.triggers[g],
                        &id_value,
                        &name_value,
                        external,
                        shuffler,
                    )
                })
                .collect();
            let policies = shuffler
                .order(&spec.policies)
                .into_iter()
                .map(|r| {
                    let (id_value, name_value) =
                        ids.of(&format!("s{s}_t{t}_r{r}"), format!("t{t}_r{r}"));
                    build_policy(&spec.policies[r], &id_value, &name_value, shuffler)
                })
                .collect();
            let (id_value, name_value) = ids.of(&format!("s{s}_t{t}"), format!("t{t}"));
            Table::new(
                id(&id_value),
                name(&name_value),
                comment_text(spec.comment),
                spec.unlogged,
                columns,
                constraints,
                indexes,
                triggers,
                RowSecurity::new(spec.row_security_enabled, spec.row_security_forced),
                policies,
                spec.partitioning.map(|(strategy, key)| {
                    Partitioning::new(PARTITION_STRATEGIES[strategy], vec![format!("c{key}")])
                }),
                spec.membership.map(|(parent, bound, is_default)| {
                    PartitionMembership::new(
                        Reference::new(format!("s0.t{parent}"), external).unwrap(),
                        format!("FOR VALUES IN ({bound})"),
                        is_default,
                    )
                }),
            )
        }

        /// The identity the oracle expects: kind, schema, parent table,
        /// name, id.
        type Expected = (EntityKind, String, Option<String>, String, String);

        /// One change the oracle expects: (op, identity, reconciled_from).
        type ExpectedChange = (ChangeOp, Expected, Option<Expected>);

        /// What the oracle expects of one mutated case.
        struct Outcome {
            /// In change order — except, when `cascade`, the changes
            /// between the first and the last, which a created and a
            /// dropped owner's members yield in the shuffled member order
            /// and are compared as a multiset.
            changes: Vec<ExpectedChange>,
            /// Every warning, (kind, subject), in order: any other warning,
            /// a spurious ambiguity included, fails the case.
            warnings: Vec<(WarningKind, Expected)>,
            /// The rename the mutated target build applies.
            renamed: Option<Renamed>,
            cascade: bool,
            /// The mutated specs build the base side, diffed against the
            /// unmutated target ([`Mutation::Extra`]).
            extra_base: bool,
        }

        /// Applies `mutation` to the entity `pick` selects at its level and
        /// returns what the oracle expects, or `None` when that level holds
        /// no entity.
        fn mutate(
            specs: &mut Vec<SchemaSpec>,
            extensions: &mut [ExtensionSpec],
            mutation: Mutation,
            pick: &Pick,
        ) -> Option<Outcome> {
            let alter = match mutation {
                Mutation::Rename(target, fate) => {
                    return mutate_rename(specs, extensions, target, fate, pick);
                }
                Mutation::Extra(target) => return add_extra(specs, target, pick),
                Mutation::View(change) => return field_outcome(mutate_view(specs, change, pick)),
                Mutation::Matview(change) => {
                    return field_outcome(mutate_matview(specs, change, pick));
                }
                Mutation::Routine(kind, change) => {
                    return field_outcome(mutate_routine(specs, kind, change, pick));
                }
                Mutation::Trigger(change) => {
                    return field_outcome(mutate_trigger(specs, change, pick));
                }
                Mutation::Table(change) => mutate_table_facet(specs, change, pick),
                Mutation::Policy(change) => mutate_policy(specs, change, pick),
                Mutation::Sequence(change) => mutate_sequence(specs, change, pick),
                Mutation::Enum(change) => mutate_enum(specs, change, pick),
                Mutation::Domain(change) => mutate_domain(specs, change, pick),
                Mutation::Composite(change) => mutate_composite(specs, change, pick),
                Mutation::Extension(change) => mutate_extension(extensions, change, pick),
                _ => mutate_table_level(specs, mutation, pick, TARGET),
            };
            field_outcome(alter.map(|expected| vec![(ChangeOp::Alter, expected)]))
        }

        /// A field mutation's changes. Its only Drop is a routine moved
        /// onto a fresh signature under a re-minted id, beside the Create
        /// of that routine: a drop+add whose identity is not established.
        fn field_outcome(changes: Option<Vec<(ChangeOp, Expected)>>) -> Option<Outcome> {
            let changes = changes?;
            let warnings = changes
                .iter()
                .filter(|(op, _)| *op == ChangeOp::Drop)
                .map(|(_, expected)| (WarningKind::DropAddAmbiguity, expected.clone()))
                .collect();
            Some(Outcome {
                changes: changes
                    .into_iter()
                    .map(|(op, expected)| (op, expected, None))
                    .collect(),
                warnings,
                renamed: None,
                cascade: false,
                extra_base: false,
            })
        }

        /// Appends one entity at `target`'s level, in the schema or table
        /// `pick` selects, for the base side only: the diff against the
        /// unmutated target is that entity's lone Drop, and nothing is
        /// created beside it, so no warning may accompany it.
        fn add_extra(
            specs: &mut Vec<SchemaSpec>,
            target: ExtraTarget,
            pick: &Pick,
        ) -> Option<Outcome> {
            let dropped = match target {
                ExtraTarget::Schema => {
                    let s = specs.len();
                    specs.push(SchemaSpec {
                        comment: None,
                        sequences: vec![],
                        enums: vec![],
                        domains: vec![],
                        composites: vec![],
                        tables: vec![],
                        views: vec![],
                        materialized_views: vec![],
                        functions: vec![],
                        procedures: vec![],
                    });
                    expected(
                        EntityKind::Schema,
                        s,
                        None,
                        format!("s{s}"),
                        BASE,
                        &format!("s{s}"),
                    )
                }
                ExtraTarget::Sequence => {
                    if specs.is_empty() {
                        return None;
                    }
                    let s = pick.index(specs.len());
                    let q = specs[s].sequences.len();
                    specs[s].sequences.push(SequenceSpec {
                        data_type: 0,
                        unlogged: false,
                        start: 1,
                        increment: 1,
                        min: 1,
                        max: 9,
                        cache: 1,
                        cycle: false,
                        owned_by: None,
                        comment: None,
                    });
                    expected(
                        EntityKind::Sequence,
                        s,
                        None,
                        format!("q{q}"),
                        BASE,
                        &format!("s{s}_q{q}"),
                    )
                }
                ExtraTarget::Column => {
                    let tables: Vec<(usize, usize)> = specs
                        .iter()
                        .enumerate()
                        .flat_map(|(s, schema)| (0..schema.tables.len()).map(move |t| (s, t)))
                        .collect();
                    if tables.is_empty() {
                        return None;
                    }
                    let (s, t) = tables[pick.index(tables.len())];
                    let c = specs[s].tables[t].columns.len();
                    specs[s].tables[t].columns.push(ColumnSpec {
                        data_type: 0,
                        collation: 0,
                        not_null: false,
                        rule: 0,
                        comment: None,
                    });
                    expected(
                        EntityKind::Column,
                        s,
                        Some(format!("t{t}")),
                        format!("c{c}"),
                        BASE,
                        &format!("s{s}_t{t}_c{c}"),
                    )
                }
            };
            Some(Outcome {
                changes: vec![(ChangeOp::Drop, dropped, None)],
                warnings: vec![],
                renamed: None,
                cascade: false,
                extra_base: true,
            })
        }

        /// An owner whose created or dropped copy carries members.
        #[derive(Debug, Clone, Copy)]
        enum Owner {
            Schema(usize),
            Table(usize, usize),
            Matview(usize, usize),
        }

        /// One entity a rename mutation may target.
        #[derive(Debug, Clone)]
        struct Candidate {
            kind: EntityKind,
            /// The addressing schema: its own name for a schema, the
            /// install schema for an extension.
            schema: String,
            parent: Option<String>,
            name: String,
            path: String,
            owner: Option<Owner>,
            /// (schema, family, member) of a routine.
            routine: Option<(usize, usize, usize)>,
        }

        impl Candidate {
            fn new(
                kind: EntityKind,
                schema: String,
                parent: Option<String>,
                name: String,
                path: String,
            ) -> Self {
                Self {
                    kind,
                    schema,
                    parent,
                    name,
                    path,
                    owner: None,
                    routine: None,
                }
            }
        }

        /// Every entity of `target`'s level.
        fn rename_candidates(
            specs: &[SchemaSpec],
            extensions: &[ExtensionSpec],
            target: RenameTarget,
        ) -> Vec<Candidate> {
            if target == RenameTarget::Extension {
                return extensions
                    .iter()
                    .enumerate()
                    .map(|(x, extension)| {
                        Candidate::new(
                            EntityKind::Extension,
                            format!("s{}", extension.install_schema),
                            None,
                            format!("x{x}"),
                            format!("x{x}"),
                        )
                    })
                    .collect();
            }
            let mut found = Vec::new();
            for (s, schema) in specs.iter().enumerate() {
                let schema_name = format!("s{s}");
                let in_schema = |kind: EntityKind, name_value: String| {
                    let path = format!("s{s}_{name_value}");
                    Candidate::new(kind, schema_name.clone(), None, name_value, path)
                };
                let in_owner =
                    |kind: EntityKind, owner: String, name_value: String, path: String| {
                        Candidate::new(kind, schema_name.clone(), Some(owner), name_value, path)
                    };
                match target {
                    RenameTarget::Schema => found.push(Candidate {
                        owner: Some(Owner::Schema(s)),
                        ..Candidate::new(
                            EntityKind::Schema,
                            schema_name.clone(),
                            None,
                            schema_name.clone(),
                            schema_name.clone(),
                        )
                    }),
                    RenameTarget::Sequence => found.extend(
                        (0..schema.sequences.len())
                            .map(|q| in_schema(EntityKind::Sequence, format!("q{q}"))),
                    ),
                    RenameTarget::Enum => found.extend(
                        (0..schema.enums.len())
                            .map(|e| in_schema(EntityKind::Enum, format!("en{e}"))),
                    ),
                    RenameTarget::Domain => found.extend(
                        (0..schema.domains.len())
                            .map(|d| in_schema(EntityKind::Domain, format!("d{d}"))),
                    ),
                    RenameTarget::Composite => found.extend(
                        (0..schema.composites.len())
                            .map(|c| in_schema(EntityKind::Composite, format!("ct{c}"))),
                    ),
                    RenameTarget::View => found.extend(
                        (0..schema.views.len())
                            .map(|v| in_schema(EntityKind::View, format!("v{v}"))),
                    ),
                    RenameTarget::Table => {
                        found.extend((0..schema.tables.len()).map(|t| Candidate {
                            owner: Some(Owner::Table(s, t)),
                            ..in_schema(EntityKind::Table, format!("t{t}"))
                        }))
                    }
                    RenameTarget::Matview => {
                        found.extend((0..schema.materialized_views.len()).map(|m| Candidate {
                            owner: Some(Owner::Matview(s, m)),
                            ..in_schema(EntityKind::MaterializedView, format!("m{m}"))
                        }));
                    }
                    RenameTarget::MatviewIndex => {
                        for (m, matview) in schema.materialized_views.iter().enumerate() {
                            found.extend((0..matview.indexes.len()).map(|i| {
                                in_owner(
                                    EntityKind::Index,
                                    format!("m{m}"),
                                    format!("m{m}_i{i}"),
                                    format!("s{s}_m{m}_i{i}"),
                                )
                            }));
                        }
                    }
                    RenameTarget::Column
                    | RenameTarget::Constraint
                    | RenameTarget::Index
                    | RenameTarget::Trigger
                    | RenameTarget::Policy => {
                        for (t, table) in schema.tables.iter().enumerate() {
                            let (kind, count, name_of): (
                                EntityKind,
                                usize,
                                fn(usize, usize) -> String,
                            ) = match target {
                                RenameTarget::Column => {
                                    (EntityKind::Column, table.columns.len(), |_, c| {
                                        format!("c{c}")
                                    })
                                }
                                RenameTarget::Constraint => {
                                    (EntityKind::Constraint, table.constraints.len(), |t, k| {
                                        format!("t{t}_k{k}")
                                    })
                                }
                                RenameTarget::Index => {
                                    (EntityKind::Index, table.indexes.len(), |t, i| {
                                        format!("t{t}_i{i}")
                                    })
                                }
                                RenameTarget::Trigger => {
                                    (EntityKind::Trigger, table.triggers.len(), |t, g| {
                                        format!("t{t}_g{g}")
                                    })
                                }
                                _ => (EntityKind::RlsPolicy, table.policies.len(), |t, r| {
                                    format!("t{t}_r{r}")
                                }),
                            };
                            let tag = match kind {
                                EntityKind::Column => "c",
                                EntityKind::Constraint => "k",
                                EntityKind::Index => "i",
                                EntityKind::Trigger => "g",
                                _ => "r",
                            };
                            found.extend((0..count).map(|member| {
                                in_owner(
                                    kind,
                                    format!("t{t}"),
                                    name_of(t, member),
                                    format!("s{s}_t{t}_{tag}{member}"),
                                )
                            }));
                        }
                    }
                    RenameTarget::Routine(kind, _) => {
                        let letter = kind.letter();
                        for (k, family) in kind.families(schema).iter().enumerate() {
                            found.extend((0..family.len()).map(|j| Candidate {
                                routine: Some((s, k, j)),
                                ..Candidate::new(
                                    kind.entity_kind(),
                                    schema_name.clone(),
                                    None,
                                    format!("{letter}{k}"),
                                    format!("s{s}_{letter}{k}_{j}"),
                                )
                            }));
                        }
                    }
                    RenameTarget::Extension => unreachable!("handled above"),
                }
            }
            found
        }

        /// Every member a created or dropped copy of `owner` carries, the
        /// owner named `owner_name` (a schema's own name for a schema), ids
        /// minted under `prefix`.
        fn cascade(
            specs: &[SchemaSpec],
            owner: Owner,
            owner_name: &str,
            prefix: &str,
        ) -> Vec<Expected> {
            let member = |kind: EntityKind,
                          schema_name: &str,
                          parent: Option<&str>,
                          name_value: String,
                          path: String| {
                (
                    kind,
                    schema_name.to_string(),
                    parent.map(str::to_string),
                    name_value,
                    format!("{prefix}_{path}"),
                )
            };
            let table_members = |s: usize, t: usize, schema_name: &str, table_name: &str| {
                let table = &specs[s].tables[t];
                let mut found = Vec::new();
                for (kind, count, tag, named_by_table) in [
                    (EntityKind::Column, table.columns.len(), "c", false),
                    (EntityKind::Constraint, table.constraints.len(), "k", true),
                    (EntityKind::Index, table.indexes.len(), "i", true),
                    (EntityKind::Trigger, table.triggers.len(), "g", true),
                    (EntityKind::RlsPolicy, table.policies.len(), "r", true),
                ] {
                    found.extend((0..count).map(|n| {
                        let name_value = if named_by_table {
                            format!("t{t}_{tag}{n}")
                        } else {
                            format!("{tag}{n}")
                        };
                        member(
                            kind,
                            schema_name,
                            Some(table_name),
                            name_value,
                            format!("s{s}_t{t}_{tag}{n}"),
                        )
                    }));
                }
                found
            };
            let matview_members = |s: usize, m: usize, schema_name: &str, matview_name: &str| {
                (0..specs[s].materialized_views[m].indexes.len())
                    .map(|i| {
                        member(
                            EntityKind::Index,
                            schema_name,
                            Some(matview_name),
                            format!("m{m}_i{i}"),
                            format!("s{s}_m{m}_i{i}"),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            match owner {
                Owner::Table(s, t) => table_members(s, t, &format!("s{s}"), owner_name),
                Owner::Matview(s, m) => matview_members(s, m, &format!("s{s}"), owner_name),
                Owner::Schema(s) => {
                    let spec = &specs[s];
                    let mut found = Vec::new();
                    let mut plain = |kind: EntityKind, count: usize, tag: &str| {
                        found.extend((0..count).map(|n| {
                            member(
                                kind,
                                owner_name,
                                None,
                                format!("{tag}{n}"),
                                format!("s{s}_{tag}{n}"),
                            )
                        }));
                    };
                    plain(EntityKind::Sequence, spec.sequences.len(), "q");
                    plain(EntityKind::Enum, spec.enums.len(), "en");
                    plain(EntityKind::Domain, spec.domains.len(), "d");
                    plain(EntityKind::Composite, spec.composites.len(), "ct");
                    plain(EntityKind::Table, spec.tables.len(), "t");
                    plain(EntityKind::View, spec.views.len(), "v");
                    plain(
                        EntityKind::MaterializedView,
                        spec.materialized_views.len(),
                        "m",
                    );
                    for t in 0..spec.tables.len() {
                        found.extend(table_members(s, t, owner_name, &format!("t{t}")));
                    }
                    for m in 0..spec.materialized_views.len() {
                        found.extend(matview_members(s, m, owner_name, &format!("m{m}")));
                    }
                    for kind in [RoutineKind::Function, RoutineKind::Procedure] {
                        let letter = kind.letter();
                        for (k, family) in kind.families(spec).iter().enumerate() {
                            found.extend((0..family.len()).map(|j| {
                                member(
                                    kind.entity_kind(),
                                    owner_name,
                                    None,
                                    format!("{letter}{k}"),
                                    format!("s{s}_{letter}{k}_{j}"),
                                )
                            }));
                        }
                    }
                    found
                }
            }
        }

        /// Renames the entity `pick` selects at `target`'s level — or
        /// moves a routine onto [`FRESH_SIGNATURE`] — keeping or
        /// re-minting its id per `fate`. Kept, identity is established:
        /// one Alter carrying the base identity as `reconciled_from`, its
        /// members untouched — except an extension, which PostgreSQL cannot
        /// rename, so a Create plus a Drop. Re-minted: the Create of the
        /// renamed entity with its members, their Drops, the Drop of the
        /// base entity, and a drop+add ambiguity warning on that Drop —
        /// except an extension, which carries none.
        fn mutate_rename(
            specs: &mut [SchemaSpec],
            extensions: &[ExtensionSpec],
            target: RenameTarget,
            fate: IdFate,
            pick: &Pick,
        ) -> Option<Outcome> {
            let candidates = rename_candidates(specs, extensions, target);
            if candidates.is_empty() {
                return None;
            }
            let candidate = candidates[pick.index(candidates.len())].clone();
            let resigned = matches!(target, RenameTarget::Routine(_, true));
            if let (Some((s, k, j)), RenameTarget::Routine(kind, true)) =
                (candidate.routine, target)
            {
                kind.families_mut(&mut specs[s])[k][j].signature = FRESH_SIGNATURE;
            }
            let new_name = if resigned {
                candidate.name.clone()
            } else {
                format!("{}{RENAMED_SUFFIX}", candidate.name)
            };
            let identity = |name_value: &str, prefix: &str| -> Expected {
                let schema_name = if candidate.kind == EntityKind::Schema {
                    name_value.to_string()
                } else {
                    candidate.schema.clone()
                };
                (
                    candidate.kind,
                    schema_name,
                    candidate.parent.clone(),
                    name_value.to_string(),
                    format!("{prefix}_{}", candidate.path),
                )
            };
            let extension = candidate.kind == EntityKind::Extension;
            let renamed = Some(Renamed {
                path: candidate.path.clone(),
                name: !resigned,
                keep_id: fate == IdFate::Kept,
            });
            let base = identity(&candidate.name, BASE);
            if fate == IdFate::Kept {
                let target_identity = identity(&new_name, BASE);
                let (changes, warnings) = if extension {
                    (
                        vec![
                            (ChangeOp::Create, target_identity, None),
                            (ChangeOp::Drop, base, None),
                        ],
                        vec![],
                    )
                } else {
                    (
                        vec![(ChangeOp::Alter, target_identity.clone(), Some(base))],
                        vec![(WarningKind::IdentityReconciled, target_identity)],
                    )
                };
                return Some(Outcome {
                    changes,
                    warnings,
                    renamed,
                    cascade: false,
                    extra_base: false,
                });
            }
            let mut changes = vec![(ChangeOp::Create, identity(&new_name, TARGET), None)];
            if let Some(owner) = candidate.owner {
                changes.extend(
                    cascade(specs, owner, &new_name, TARGET)
                        .into_iter()
                        .map(|expected| (ChangeOp::Create, expected, None)),
                );
                changes.extend(
                    cascade(specs, owner, &candidate.name, BASE)
                        .into_iter()
                        .map(|expected| (ChangeOp::Drop, expected, None)),
                );
            }
            changes.push((ChangeOp::Drop, base.clone(), None));
            Some(Outcome {
                changes,
                warnings: if extension {
                    vec![]
                } else {
                    vec![(WarningKind::DropAddAmbiguity, base)]
                },
                renamed,
                cascade: candidate.owner.is_some(),
                extra_base: false,
            })
        }

        /// Every `(schema, member)` path of a schema-scoped list `list`
        /// selects whose member passes `applies`.
        fn schema_paths<T>(
            specs: &[SchemaSpec],
            list: fn(&SchemaSpec) -> &[T],
            applies: impl Fn(&T) -> bool,
        ) -> Vec<(usize, usize)> {
            specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| {
                    list(schema)
                        .iter()
                        .enumerate()
                        .filter(|(_, member)| applies(member))
                        .map(move |(i, _)| (s, i))
                        .collect::<Vec<_>>()
                })
                .collect()
        }

        /// The schema-scoped Alter the oracle expects for member `name_value`
        /// of schema `s`, whose id path is `s{s}_{name_value}`.
        fn schema_scoped(kind: EntityKind, s: usize, name_value: String) -> Expected {
            let path = format!("s{s}_{name_value}");
            expected(kind, s, None, name_value, TARGET, &path)
        }

        fn mutate_table_facet(
            specs: &mut [SchemaSpec],
            change: TableChange,
            pick: &Pick,
        ) -> Option<Expected> {
            let applies = |table: &TableSpec| match change {
                TableChange::PartitionStrategy | TableChange::PartitionKey => {
                    table.partitioning.is_some()
                }
                TableChange::MembershipParent
                | TableChange::MembershipBound
                | TableChange::MembershipDefault => table.membership.is_some(),
                _ => true,
            };
            let paths = schema_paths(specs, |schema| &schema.tables, applies);
            if paths.is_empty() {
                return None;
            }
            let (s, t) = paths[pick.index(paths.len())];
            let table = &mut specs[s].tables[t];
            match change {
                TableChange::RowSecurityEnabled => {
                    table.row_security_enabled = !table.row_security_enabled;
                }
                TableChange::RowSecurityForced => {
                    table.row_security_forced = !table.row_security_forced;
                }
                TableChange::Partitioning => {
                    table.partitioning = match table.partitioning {
                        None => Some((0, 0)),
                        Some(_) => None,
                    };
                }
                TableChange::Membership => {
                    table.membership = match table.membership {
                        None => Some((0, 0, false)),
                        Some(_) => None,
                    };
                }
                _ => {
                    if let Some((strategy, key)) = &mut table.partitioning {
                        match change {
                            TableChange::PartitionStrategy => {
                                *strategy = (*strategy + 1) % PARTITION_STRATEGIES.len();
                            }
                            TableChange::PartitionKey => *key += 1,
                            _ => {}
                        }
                    }
                    if let Some((parent, bound, is_default)) = &mut table.membership {
                        match change {
                            TableChange::MembershipParent => *parent += 1,
                            TableChange::MembershipBound => *bound += 1,
                            TableChange::MembershipDefault => *is_default = !*is_default,
                            _ => {}
                        }
                    }
                }
            }
            Some(expected(
                EntityKind::Table,
                s,
                None,
                format!("t{t}"),
                TARGET,
                &format!("s{s}_t{t}"),
            ))
        }

        fn mutate_policy(
            specs: &mut [SchemaSpec],
            change: PolicyChange,
            pick: &Pick,
        ) -> Option<Expected> {
            let paths: Vec<(usize, usize, usize)> = specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| {
                    schema
                        .tables
                        .iter()
                        .enumerate()
                        .flat_map(move |(t, table)| {
                            (0..table.policies.len()).map(move |r| (s, t, r))
                        })
                })
                .collect();
            if paths.is_empty() {
                return None;
            }
            let (s, t, r) = paths[pick.index(paths.len())];
            let policy = &mut specs[s].tables[t].policies[r];
            match change {
                PolicyChange::Permissive => policy.permissive = !policy.permissive,
                PolicyChange::Command => {
                    policy.command = (policy.command + 1) % POLICY_COMMANDS.len();
                }
                PolicyChange::Roles => policy.roles = (policy.roles + 1) % ROLE_SETS.len(),
                PolicyChange::Using => policy.using = toggled(policy.using),
                PolicyChange::WithCheck => policy.with_check = toggled(policy.with_check),
                PolicyChange::Comment => policy.comment = toggled(policy.comment),
            }
            Some(expected(
                EntityKind::RlsPolicy,
                s,
                Some(format!("t{t}")),
                format!("t{t}_r{r}"),
                TARGET,
                &format!("s{s}_t{t}_r{r}"),
            ))
        }

        fn mutate_sequence(
            specs: &mut [SchemaSpec],
            change: SequenceChange,
            pick: &Pick,
        ) -> Option<Expected> {
            let paths = schema_paths(specs, |schema| &schema.sequences, |_| true);
            if paths.is_empty() {
                return None;
            }
            let (s, q) = paths[pick.index(paths.len())];
            let sequence = &mut specs[s].sequences[q];
            match change {
                SequenceChange::DataType => {
                    sequence.data_type = (sequence.data_type + 1) % SEQUENCE_TYPES.len();
                }
                SequenceChange::Unlogged => sequence.unlogged = !sequence.unlogged,
                SequenceChange::Start => sequence.start += 1,
                SequenceChange::Increment => sequence.increment += 1,
                SequenceChange::Min => sequence.min += 1,
                SequenceChange::Max => sequence.max += 1,
                SequenceChange::Cache => sequence.cache += 1,
                SequenceChange::Cycle => sequence.cycle = !sequence.cycle,
                SequenceChange::OwnedBy => sequence.owned_by = toggled(sequence.owned_by),
                SequenceChange::Comment => sequence.comment = toggled(sequence.comment),
            }
            Some(schema_scoped(EntityKind::Sequence, s, format!("q{q}")))
        }

        fn mutate_enum(
            specs: &mut [SchemaSpec],
            change: EnumChange,
            pick: &Pick,
        ) -> Option<Expected> {
            let paths = schema_paths(
                specs,
                |schema| &schema.enums,
                |spec| change != EnumChange::LabelsReordered || spec.labels > 1,
            );
            if paths.is_empty() {
                return None;
            }
            let (s, e) = paths[pick.index(paths.len())];
            let enum_spec = &mut specs[s].enums[e];
            match change {
                EnumChange::LabelAdded => enum_spec.labels += 1,
                EnumChange::LabelsReordered => enum_spec.reversed = !enum_spec.reversed,
                EnumChange::LabelRenamed => enum_spec.renamed += 1,
                EnumChange::Comment => enum_spec.comment = toggled(enum_spec.comment),
            }
            Some(schema_scoped(EntityKind::Enum, s, format!("en{e}")))
        }

        fn mutate_domain(
            specs: &mut [SchemaSpec],
            change: DomainChange,
            pick: &Pick,
        ) -> Option<Expected> {
            let needs_check = matches!(
                change,
                DomainChange::CheckName
                    | DomainChange::CheckExpression
                    | DomainChange::CheckNotValid
            );
            let paths = schema_paths(
                specs,
                |schema| &schema.domains,
                |spec| !needs_check || !spec.checks.is_empty(),
            );
            if paths.is_empty() {
                return None;
            }
            let (s, d) = paths[pick.index(paths.len())];
            let domain = &mut specs[s].domains[d];
            match change {
                DomainChange::BaseType => {
                    domain.base_type = (domain.base_type + 1) % DATA_TYPES.len();
                }
                DomainChange::Collation => {
                    domain.collation = (domain.collation + 1) % COLLATIONS.len();
                }
                DomainChange::NotNull => domain.not_null = !domain.not_null,
                DomainChange::Default => domain.default = toggled(domain.default),
                DomainChange::CheckAdded => domain.checks.push(DomainCheckSpec {
                    named: None,
                    expression: 0,
                    not_valid: false,
                }),
                DomainChange::Comment => domain.comment = toggled(domain.comment),
                _ => {
                    let last = domain.checks.len() - 1;
                    let check = &mut domain.checks[last];
                    match change {
                        DomainChange::CheckName => check.named = toggled(check.named),
                        DomainChange::CheckExpression => check.expression += 1,
                        _ => check.not_valid = !check.not_valid,
                    }
                }
            }
            Some(schema_scoped(EntityKind::Domain, s, format!("d{d}")))
        }

        fn mutate_composite(
            specs: &mut [SchemaSpec],
            change: CompositeChange,
            pick: &Pick,
        ) -> Option<Expected> {
            let needs_attribute = !matches!(
                change,
                CompositeChange::AttributeAdded | CompositeChange::Comment
            );
            let paths = schema_paths(
                specs,
                |schema| &schema.composites,
                |spec| !needs_attribute || !spec.attributes.is_empty(),
            );
            if paths.is_empty() {
                return None;
            }
            let (s, c) = paths[pick.index(paths.len())];
            let composite = &mut specs[s].composites[c];
            match change {
                CompositeChange::AttributeAdded => composite.attributes.push(AttributeSpec {
                    name: 0,
                    data_type: 0,
                    collation: 0,
                    comment: None,
                }),
                CompositeChange::Comment => composite.comment = toggled(composite.comment),
                _ => {
                    let attribute = &mut composite.attributes[0];
                    match change {
                        CompositeChange::AttributeName => attribute.name += 1,
                        CompositeChange::AttributeType => {
                            attribute.data_type = (attribute.data_type + 1) % DATA_TYPES.len();
                        }
                        CompositeChange::AttributeCollation => {
                            attribute.collation = (attribute.collation + 1) % COLLATIONS.len();
                        }
                        _ => attribute.comment = toggled(attribute.comment),
                    }
                }
            }
            Some(schema_scoped(EntityKind::Composite, s, format!("ct{c}")))
        }

        /// An extension's identity addresses its target install schema.
        fn mutate_extension(
            extensions: &mut [ExtensionSpec],
            change: ExtensionChange,
            pick: &Pick,
        ) -> Option<Expected> {
            if extensions.is_empty() {
                return None;
            }
            let x = pick.index(extensions.len());
            let extension = &mut extensions[x];
            match change {
                ExtensionChange::Version => extension.version += 1,
                ExtensionChange::Relocatable => extension.relocatable = !extension.relocatable,
                ExtensionChange::InstallSchema => extension.install_schema += 1,
                ExtensionChange::Comment => extension.comment = toggled(extension.comment),
            }
            Some((
                EntityKind::Extension,
                format!("s{}", extension.install_schema),
                None,
                format!("x{x}"),
                format!("{TARGET}_x{x}"),
            ))
        }

        fn expected(
            kind: EntityKind,
            s: usize,
            parent: Option<String>,
            name_value: String,
            prefix: &str,
            path: &str,
        ) -> Expected {
            (
                kind,
                format!("s{s}"),
                parent,
                name_value,
                format!("{prefix}_{path}"),
            )
        }

        fn mutate_view(
            specs: &mut [SchemaSpec],
            change: ViewChange,
            pick: &Pick,
        ) -> Option<Vec<(ChangeOp, Expected)>> {
            let paths: Vec<(usize, usize)> = specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| (0..schema.views.len()).map(move |v| (s, v)))
                .collect();
            if paths.is_empty() {
                return None;
            }
            let (s, v) = paths[pick.index(paths.len())];
            let view = &mut specs[s].views[v];
            match change {
                ViewChange::Definition => view.definition += 1,
                ViewChange::ColumnType => {
                    view.column_type = (view.column_type + 1) % DATA_TYPES.len();
                }
                ViewChange::ColumnComment => view.column_comment = toggled(view.column_comment),
                ViewChange::Dependency => view.dependency += 1,
                ViewChange::CheckOption => {
                    view.check_option = (view.check_option + 1) % CHECK_OPTIONS.len();
                }
                ViewChange::SecurityBarrier => view.security_barrier = !view.security_barrier,
                ViewChange::SecurityInvoker => view.security_invoker = !view.security_invoker,
                ViewChange::Comment => view.comment = toggled(view.comment),
            }
            Some(vec![(
                ChangeOp::Alter,
                expected(
                    EntityKind::View,
                    s,
                    None,
                    format!("v{v}"),
                    TARGET,
                    &format!("s{s}_v{v}"),
                ),
            )])
        }

        fn mutate_matview(
            specs: &mut [SchemaSpec],
            change: MatviewChange,
            pick: &Pick,
        ) -> Option<Vec<(ChangeOp, Expected)>> {
            if change == MatviewChange::IndexPredicate {
                let paths: Vec<(usize, usize, usize)> = specs
                    .iter()
                    .enumerate()
                    .flat_map(|(s, schema)| {
                        schema.materialized_views.iter().enumerate().flat_map(
                            move |(m, matview)| (0..matview.indexes.len()).map(move |i| (s, m, i)),
                        )
                    })
                    .collect();
                if paths.is_empty() {
                    return None;
                }
                let (s, m, i) = paths[pick.index(paths.len())];
                let index = &mut specs[s].materialized_views[m].indexes[i];
                index.predicate = toggled(index.predicate);
                return Some(vec![(
                    ChangeOp::Alter,
                    expected(
                        EntityKind::Index,
                        s,
                        Some(format!("m{m}")),
                        format!("m{m}_i{i}"),
                        TARGET,
                        &format!("s{s}_m{m}_i{i}"),
                    ),
                )]);
            }
            let paths: Vec<(usize, usize)> = specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| (0..schema.materialized_views.len()).map(move |m| (s, m)))
                .collect();
            if paths.is_empty() {
                return None;
            }
            let (s, m) = paths[pick.index(paths.len())];
            let matview = &mut specs[s].materialized_views[m];
            match change {
                MatviewChange::Definition => matview.definition += 1,
                MatviewChange::ColumnType => {
                    matview.column_type = (matview.column_type + 1) % DATA_TYPES.len();
                }
                MatviewChange::Dependency => matview.dependency += 1,
                MatviewChange::Populated => matview.populated = !matview.populated,
                MatviewChange::Comment => matview.comment = toggled(matview.comment),
                MatviewChange::IndexPredicate => unreachable!("handled above"),
            }
            Some(vec![(
                ChangeOp::Alter,
                expected(
                    EntityKind::MaterializedView,
                    s,
                    None,
                    format!("m{m}"),
                    TARGET,
                    &format!("s{s}_m{m}"),
                ),
            )])
        }

        /// A signature change moves the member onto [`FRESH_SIGNATURE`]:
        /// its key changes, so the oracle expects a Create of the target
        /// member and a Drop of the base member, never an Alter of a
        /// sibling. Every other change keeps the key and is one Alter.
        fn mutate_routine(
            specs: &mut [SchemaSpec],
            kind: RoutineKind,
            change: RoutineChange,
            pick: &Pick,
        ) -> Option<Vec<(ChangeOp, Expected)>> {
            let paths: Vec<(usize, usize, usize)> = specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| {
                    kind.families(schema)
                        .iter()
                        .enumerate()
                        .flat_map(move |(k, family)| {
                            family
                                .iter()
                                .enumerate()
                                // INOUT over no input argument changes nothing.
                                .filter(move |(_, member)| {
                                    change != RoutineChange::InOut
                                        || !SIGNATURES[member.signature].is_empty()
                                })
                                .map(move |(j, _)| (s, k, j))
                        })
                })
                .collect();
            if paths.is_empty() {
                return None;
            }
            let (s, k, j) = paths[pick.index(paths.len())];
            let routine = &mut kind.families_mut(&mut specs[s])[k][j];
            let letter = kind.letter();
            let path = format!("s{s}_{letter}{k}_{j}");
            let identity = |prefix: &str| {
                expected(
                    kind.entity_kind(),
                    s,
                    None,
                    format!("{letter}{k}"),
                    prefix,
                    &path,
                )
            };
            match change {
                RoutineChange::Signature => {
                    routine.signature = FRESH_SIGNATURE;
                    return Some(vec![
                        (ChangeOp::Create, identity(TARGET)),
                        (ChangeOp::Drop, identity(BASE)),
                    ]);
                }
                RoutineChange::InOut => routine.inout = !routine.inout,
                RoutineChange::OutArgument => routine.out_argument = !routine.out_argument,
                RoutineChange::ReturnType => {
                    routine.return_type = (routine.return_type + 1) % DATA_TYPES.len();
                }
                RoutineChange::Volatility => {
                    routine.volatility = (routine.volatility + 1) % VOLATILITIES.len();
                }
                RoutineChange::Security => routine.security = !routine.security,
                RoutineChange::ReturnsSet => routine.returns_set = !routine.returns_set,
                RoutineChange::Language => {
                    routine.language = (routine.language + 1) % LANGUAGES.len();
                }
                RoutineChange::ConfigParameters => {
                    routine.config = (routine.config + 1) % CONFIGS.len();
                }
                RoutineChange::Strict => routine.strict = !routine.strict,
                RoutineChange::ParallelSafety => {
                    routine.parallel_safety =
                        (routine.parallel_safety + 1) % PARALLEL_SAFETIES.len();
                }
                RoutineChange::Leakproof => routine.leakproof = !routine.leakproof,
                RoutineChange::EstimatedRows => routine.rows += 1,
                RoutineChange::Cost => routine.cost += 1,
                RoutineChange::Body => routine.body += 1,
                RoutineChange::Comment => routine.comment = toggled(routine.comment),
            }
            Some(vec![(ChangeOp::Alter, identity(TARGET))])
        }

        fn mutate_trigger(
            specs: &mut [SchemaSpec],
            change: TriggerChange,
            pick: &Pick,
        ) -> Option<Vec<(ChangeOp, Expected)>> {
            let paths: Vec<(usize, usize, usize)> = specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| {
                    schema
                        .tables
                        .iter()
                        .enumerate()
                        .flat_map(move |(t, table)| {
                            table
                                .triggers
                                .iter()
                                .enumerate()
                                // Only a constraint trigger carries a
                                // constraint table.
                                .filter(move |(_, trigger)| {
                                    (change != TriggerChange::ConstraintTable
                                        || trigger.constraint > 0)
                                        && (change != TriggerChange::ArgumentsReordered
                                            || trigger.arguments)
                                })
                                .map(move |(g, _)| (s, t, g))
                        })
                })
                .collect();
            if paths.is_empty() {
                return None;
            }
            let (s, t, g) = paths[pick.index(paths.len())];
            let trigger = &mut specs[s].tables[t].triggers[g];
            match change {
                TriggerChange::Timing => trigger.timing = (trigger.timing + 1) % TIMINGS.len(),
                TriggerChange::Events => trigger.events = (trigger.events + 1) % EVENT_SETS.len(),
                TriggerChange::Level => trigger.statement = !trigger.statement,
                TriggerChange::Function => trigger.function += 1,
                TriggerChange::Arguments => trigger.arguments = !trigger.arguments,
                TriggerChange::ArgumentsReordered => {
                    trigger.arguments_reversed = !trigger.arguments_reversed;
                }
                TriggerChange::Columns => trigger.columns = !trigger.columns,
                TriggerChange::When => trigger.when = toggled(trigger.when),
                TriggerChange::Enabled => trigger.enabled = !trigger.enabled,
                TriggerChange::Constraint => {
                    trigger.constraint = (trigger.constraint + 1) % TRIGGER_CONSTRAINTS;
                }
                TriggerChange::ConstraintTable => trigger.constraint_table += 1,
                TriggerChange::OldTransitionTable => trigger.old_table = toggled(trigger.old_table),
                TriggerChange::NewTransitionTable => trigger.new_table = toggled(trigger.new_table),
                TriggerChange::Comment => trigger.comment = toggled(trigger.comment),
            }
            Some(vec![(
                ChangeOp::Alter,
                expected(
                    EntityKind::Trigger,
                    s,
                    Some(format!("t{t}")),
                    format!("t{t}_g{g}"),
                    TARGET,
                    &format!("s{s}_t{t}_g{g}"),
                ),
            )])
        }

        /// Schema, table, column, constraint, and index mutations (tasks
        /// 2–3): each is one Alter.
        fn mutate_table_level(
            specs: &mut [SchemaSpec],
            mutation: Mutation,
            pick: &Pick,
            prefix: &str,
        ) -> Option<Expected> {
            let table_paths: Vec<(usize, usize)> = specs
                .iter()
                .enumerate()
                .flat_map(|(s, schema)| (0..schema.tables.len()).map(move |t| (s, t)))
                .collect();
            let member_paths = |count: fn(&TableSpec) -> usize| -> Vec<(usize, usize, usize)> {
                table_paths
                    .iter()
                    .flat_map(|&(s, t)| {
                        (0..count(&specs[s].tables[t])).map(move |member| (s, t, member))
                    })
                    .collect()
            };
            match mutation {
                Mutation::SchemaComment => {
                    if specs.is_empty() {
                        return None;
                    }
                    let s = pick.index(specs.len());
                    specs[s].comment = toggled(specs[s].comment);
                    Some((
                        EntityKind::Schema,
                        format!("s{s}"),
                        None,
                        format!("s{s}"),
                        format!("{prefix}_s{s}"),
                    ))
                }
                Mutation::TableComment | Mutation::TableUnlogged => {
                    if table_paths.is_empty() {
                        return None;
                    }
                    let (s, t) = table_paths[pick.index(table_paths.len())];
                    let table = &mut specs[s].tables[t];
                    if mutation == Mutation::TableComment {
                        table.comment = toggled(table.comment);
                    } else {
                        table.unlogged = !table.unlogged;
                    }
                    Some((
                        EntityKind::Table,
                        format!("s{s}"),
                        None,
                        format!("t{t}"),
                        format!("{prefix}_s{s}_t{t}"),
                    ))
                }
                Mutation::ColumnDataType
                | Mutation::ColumnCollation
                | Mutation::ColumnNotNull
                | Mutation::ColumnRule
                | Mutation::ColumnComment => {
                    let paths = member_paths(|table| table.columns.len());
                    if paths.is_empty() {
                        return None;
                    }
                    let (s, t, c) = paths[pick.index(paths.len())];
                    let column = &mut specs[s].tables[t].columns[c];
                    match mutation {
                        Mutation::ColumnDataType => {
                            column.data_type = (column.data_type + 1) % DATA_TYPES.len();
                        }
                        Mutation::ColumnCollation => {
                            column.collation = (column.collation + 1) % COLLATIONS.len();
                        }
                        Mutation::ColumnNotNull => column.not_null = !column.not_null,
                        Mutation::ColumnRule => column.rule = (column.rule + 1) % RULES,
                        _ => column.comment = toggled(column.comment),
                    }
                    Some((
                        EntityKind::Column,
                        format!("s{s}"),
                        Some(format!("t{t}")),
                        format!("c{c}"),
                        format!("{prefix}_s{s}_t{t}_c{c}"),
                    ))
                }
                Mutation::ConstraintKind
                | Mutation::ConstraintVariant
                | Mutation::ConstraintFlag
                | Mutation::ConstraintDeferrability => {
                    let paths = member_paths(|table| table.constraints.len());
                    if paths.is_empty() {
                        return None;
                    }
                    let (s, t, k) = paths[pick.index(paths.len())];
                    let constraint = &mut specs[s].tables[t].constraints[k];
                    match mutation {
                        Mutation::ConstraintKind => {
                            constraint.kind = (constraint.kind + 1) % CONSTRAINT_KINDS;
                        }
                        Mutation::ConstraintVariant => {
                            constraint.variant = (constraint.variant + 1) % VARIANTS;
                        }
                        Mutation::ConstraintFlag => constraint.flag = !constraint.flag,
                        _ => {
                            constraint.deferrability =
                                (constraint.deferrability + 1) % DEFERRABILITIES;
                        }
                    }
                    Some((
                        EntityKind::Constraint,
                        format!("s{s}"),
                        Some(format!("t{t}")),
                        format!("t{t}_k{k}"),
                        format!("{prefix}_s{s}_t{t}_k{k}"),
                    ))
                }
                _ => {
                    let paths = member_paths(|table| table.indexes.len());
                    if paths.is_empty() {
                        return None;
                    }
                    let (s, t, i) = paths[pick.index(paths.len())];
                    let index = &mut specs[s].tables[t].indexes[i];
                    match mutation {
                        Mutation::IndexUnique => index.unique = !index.unique,
                        Mutation::IndexMethod => index.method = (index.method + 1) % METHODS.len(),
                        Mutation::IndexColumnShape => {
                            index.column_shape = (index.column_shape + 1) % COLUMN_SHAPES;
                        }
                        Mutation::IndexOrder => index.order = (index.order + 1) % ORDERS,
                        Mutation::IndexInclude => index.include = !index.include,
                        Mutation::IndexNullsNotDistinct => {
                            index.nulls_not_distinct = !index.nulls_not_distinct;
                        }
                        _ => index.predicate = toggled(index.predicate),
                    }
                    Some((
                        EntityKind::Index,
                        format!("s{s}"),
                        Some(format!("t{t}")),
                        format!("t{t}_i{i}"),
                        format!("{prefix}_s{s}_t{t}_i{i}"),
                    ))
                }
            }
        }

        /// Every change, and every warning as (kind, subject).
        fn observed(change_set: &ChangeSet) -> (Vec<ExpectedChange>, Vec<(WarningKind, Expected)>) {
            let changes = change_set
                .changes()
                .iter()
                .map(|change| {
                    (
                        change.op(),
                        address(change.identity()),
                        change.reconciled_from().map(address),
                    )
                })
                .collect();
            (changes, warning_subjects(change_set))
        }

        /// `changes` with the run between the first and the last change
        /// sorted, for an [`Outcome`] whose cascade follows the shuffled
        /// member order.
        fn cascade_sorted(mut changes: Vec<ExpectedChange>) -> Vec<ExpectedChange> {
            if changes.len() > 2 {
                let last = changes.len() - 1;
                changes[1..last].sort_by_key(|change| format!("{change:?}"));
            }
            changes
        }

        /// Entity counts over the range.
        #[derive(Debug, Default)]
        struct Counts {
            entities: usize,
            constraints: usize,
            indexes: usize,
            triggers: usize,
            views: usize,
            materialized_views: usize,
            matview_indexes: usize,
            functions: usize,
            procedures: usize,
            overload_families: usize,
            sequences: usize,
            enums: usize,
            domains: usize,
            composites: usize,
            policies: usize,
            partitioned: usize,
            partitions: usize,
            row_security: usize,
            extensions: usize,
        }

        impl Counts {
            fn add(&mut self, specs: &[SchemaSpec], models: &[SchemaModel]) {
                for schema in models {
                    self.entities += 1;
                    self.sequences += schema.sequences().len();
                    self.enums += schema.enum_types().len();
                    self.domains += schema.domain_types().len();
                    self.composites += schema.composite_types().len();
                    self.entities += schema.sequences().len()
                        + schema.enum_types().len()
                        + schema.domain_types().len()
                        + schema.composite_types().len();
                    for table in schema.tables() {
                        self.entities += 1
                            + table.columns().len()
                            + table.constraints().len()
                            + table.indexes().len()
                            + table.triggers().len()
                            + table.rls_policies().len();
                        self.constraints += table.constraints().len();
                        self.indexes += table.indexes().len();
                        self.triggers += table.triggers().len();
                        self.policies += table.rls_policies().len();
                        self.partitioned += usize::from(table.partitioning().is_some());
                        self.partitions += usize::from(table.partition_membership().is_some());
                        let row_security = table.row_security();
                        self.row_security +=
                            usize::from(row_security.enabled() || row_security.forced());
                    }
                    let matview_indexes: usize = schema
                        .materialized_views()
                        .iter()
                        .map(|matview| matview.indexes().len())
                        .sum();
                    self.views += schema.views().len();
                    self.materialized_views += schema.materialized_views().len();
                    self.matview_indexes += matview_indexes;
                    self.functions += schema.functions().len();
                    self.procedures += schema.procedures().len();
                    self.entities += schema.views().len()
                        + schema.materialized_views().len()
                        + matview_indexes
                        + schema.functions().len()
                        + schema.procedures().len();
                }
                self.overload_families += specs
                    .iter()
                    .flat_map(|schema| schema.functions.iter().chain(&schema.procedures))
                    .filter(|family| family.len() > 1)
                    .count();
            }
        }

        #[test]
        fn reminted_ids_diff_empty_and_one_mutation_yields_exactly_the_expected_changes() {
            let mut runner = TestRunner::new_with_rng(
                Config::default(),
                TestRng::deterministic_rng(RngAlgorithm::ChaCha),
            );
            let strategy = world();
            let mut applied = [0usize; MUTATIONS.len()];
            let mut counts = Counts::default();
            let mut moved = 0usize;
            let mut discriminating = 0usize;
            let mut order_free: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
            let mut drop_create_pairs = 0usize;
            let mut reconciled_alters = 0usize;
            let mut ambiguity_warnings = 0usize;
            let mut reconciled_warnings = 0usize;
            let mut moved_warnings = 0usize;
            let mut lone_drops = 0usize;
            let mut cascades = 0usize;
            let mut kept_renames = 0usize;
            let mut reminted_renames = 0usize;
            for _ in 0..CASES {
                let (specs, extensions, mutation_index, pick, seed) =
                    strategy.new_tree(&mut runner).unwrap().current();
                let mut identity = Shuffler::identity();
                let base = build(&specs, Ids::plain(BASE), &mut identity, false);
                let base_extensions =
                    build_extensions(&extensions, Ids::plain(BASE), &mut identity, false);
                counts.add(&specs, &base);
                counts.extensions += base_extensions.len();

                let mut shuffler = Shuffler::seeded(seed);
                let reminted = build(&specs, Ids::plain(TARGET), &mut shuffler, true);
                let reminted_extensions =
                    build_extensions(&extensions, Ids::plain(TARGET), &mut shuffler, true);
                moved += shuffler.moved;
                discriminating += shuffler.discriminating;
                for (list, (permuted, reordered)) in &shuffler.order_free {
                    let entry = order_free.entry(*list).or_insert((0, 0));
                    entry.0 += permuted;
                    entry.1 += reordered;
                }
                let change_set = diff(&base, &base_extensions, &reminted, &reminted_extensions);
                assert!(
                    change_set.is_empty() && change_set.warnings().is_empty(),
                    "re-minted ids must diff empty: {specs:?} {extensions:?} -> {change_set:?}"
                );

                let mut mutated_specs = specs.clone();
                let mut mutated_extensions = extensions.clone();
                let mutation = MUTATIONS[mutation_index];
                let Some(expected) =
                    mutate(&mut mutated_specs, &mut mutated_extensions, mutation, &pick)
                else {
                    continue;
                };
                applied[mutation_index] += 1;
                match mutation {
                    Mutation::Rename(_, IdFate::Kept) => kept_renames += 1,
                    Mutation::Rename(_, IdFate::Reminted) => reminted_renames += 1,
                    Mutation::Extra(_) => lone_drops += 1,
                    _ if expected.changes.len() == 2 => drop_create_pairs += 1,
                    _ => {}
                }
                reconciled_alters += expected
                    .changes
                    .iter()
                    .filter(|(_, _, from)| from.is_some())
                    .count();
                for (kind, _) in &expected.warnings {
                    match kind {
                        WarningKind::DropAddAmbiguity => ambiguity_warnings += 1,
                        WarningKind::IdentityReconciled => reconciled_warnings += 1,
                        WarningKind::IdentityMoved => moved_warnings += 1,
                        other => {
                            unreachable!("the diff raises no {other:?} warning")
                        }
                    }
                }
                cascades += usize::from(expected.cascade);
                let change_set = if expected.extra_base {
                    let mut identity = Shuffler::identity();
                    let extra_base = build(&mutated_specs, Ids::plain(BASE), &mut identity, false);
                    diff(
                        &extra_base,
                        &base_extensions,
                        &reminted,
                        &reminted_extensions,
                    )
                } else {
                    let ids = Ids {
                        prefix: TARGET,
                        renamed: expected.renamed.as_ref(),
                    };
                    let mut shuffler = Shuffler::seeded(seed);
                    let mutated = build(&mutated_specs, ids, &mut shuffler, true);
                    let mutated_extensions =
                        build_extensions(&mutated_extensions, ids, &mut shuffler, true);
                    diff(&base, &base_extensions, &mutated, &mutated_extensions)
                };
                let (changes, warnings) = observed(&change_set);
                let (changes, expected_changes) = if expected.cascade {
                    (cascade_sorted(changes), cascade_sorted(expected.changes))
                } else {
                    (changes, expected.changes)
                };
                assert_eq!(
                    changes, expected_changes,
                    "{mutation:?} on {specs:?} {extensions:?}"
                );
                assert_eq!(
                    warnings, expected.warnings,
                    "{mutation:?} on {specs:?} {extensions:?}"
                );
            }
            eprintln!(
                "cases {CASES}, {counts:?}, sibling swaps {moved}, \
                 discriminating permutations {discriminating}, \
                 order-free lists (permuted, reordered) {order_free:?}, \
                 signature drop+create pairs {drop_create_pairs}, \
                 renames kept {kept_renames} re-minted {reminted_renames}, \
                 reconciled alters {reconciled_alters}, \
                 warnings: drop+add ambiguity {ambiguity_warnings}, \
                 identity reconciled {reconciled_warnings}, \
                 identity moved {moved_warnings}, \
                 lone drops {lone_drops}, \
                 owner cascades {cascades}, mutations applied {applied:?}"
            );
            assert!(
                lone_drops > 0 && reconciled_warnings == reconciled_alters,
                "the range must drop alone, and warn on every reconciliation"
            );
            assert!(
                reconciled_alters > 0 && ambiguity_warnings > 0 && cascades > 0,
                "the range must reconcile, warn, and cascade"
            );
            assert!(moved > CASES / 2, "the target side must reorder siblings");
            for list in [
                "trigger events",
                "trigger UPDATE OF columns",
                "view dependencies",
                "materialized-view dependencies",
                "policy roles",
                "domain checks",
                "function SET clauses",
                "procedure SET clauses",
                "foreign-key SET NULL columns",
            ] {
                let reordered = order_free.get(list).map_or(0, |&(_, reordered)| reordered);
                assert!(
                    reordered > CASES / 10,
                    "the target side must reorder {list}: {order_free:?}"
                );
            }
            assert!(
                discriminating > CASES / 2,
                "position pairing must be refuted by unequal siblings: {discriminating}"
            );
            assert!(
                counts.constraints > CASES && counts.indexes > CASES,
                "the range must hold constraints and indexes"
            );
            for (kind, count) in [
                ("triggers", counts.triggers),
                ("views", counts.views),
                ("materialized views", counts.materialized_views),
                ("materialized-view indexes", counts.matview_indexes),
                ("functions", counts.functions),
                ("procedures", counts.procedures),
                ("overload families", counts.overload_families),
                ("sequences", counts.sequences),
                ("enums", counts.enums),
                ("domains", counts.domains),
                ("composites", counts.composites),
                ("RLS policies", counts.policies),
                ("partitioned tables", counts.partitioned),
                ("partitions", counts.partitions),
                ("row-security tables", counts.row_security),
                ("extensions", counts.extensions),
            ] {
                assert!(count > CASES / 2, "the range must hold {kind}: {count}");
            }
            assert!(
                applied.iter().all(|&count| count > 0),
                "every mutation kind must be exercised: {applied:?}"
            );
            assert!(
                applied.iter().sum::<usize>() >= CASES / 2,
                "too few cases carried a mutation: {applied:?}"
            );
            assert!(counts.entities > CASES, "the range must hold real models");
        }
    }
}
