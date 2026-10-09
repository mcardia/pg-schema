//! Change-set types and pairwise [`diff`] of schemas, tables, columns,
//! constraints, indexes, triggers, views, materialized views, functions,
//! and procedures (`specs/ddl-generation/tasks.md` tasks 2–4).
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
//! drop+create. Pairing a renamed entity by [`EntityId`] is task 6's
//! (spec.md's ambiguous-identity exception); until then a rename is a
//! Drop of the old name plus a Create of the new.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use crate::editing::{EntityKind, EntityRef, EntityRefError, input_argument_types};
use crate::model::{
    Column, Constraint, ConstraintKind, EntityId, Extension, Function, Index, MaterializedView,
    ObjectName, Procedure, Reference, SchemaModel, Table, Trigger, View,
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
}

impl Change {
    pub fn new(identity: EntityIdentity, op: ChangeOp) -> Self {
        Self { identity, op }
    }

    pub fn identity(&self) -> &EntityIdentity {
        &self.identity
    }

    pub fn op(&self) -> ChangeOp {
        self.op
    }
}

/// Pairwise-diff result consumed later by emission and by FR-007
/// (C4 `ChangeSet`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    changes: Vec<Change>,
}

impl ChangeSet {
    pub fn new(changes: Vec<Change>) -> Self {
        Self { changes }
    }

    pub fn empty() -> Self {
        Self {
            changes: Vec::new(),
        }
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Pairwise comparison of two already-normalized models (ADR-008
/// `pg_get_*` forms on both sides). Full generation is `diff(empty, model)`;
/// a diff script is `diff(introspected, model)`.
///
/// Schemas pair by name; tables, views, and materialized views by name
/// within the paired schema; functions and procedures by name plus input
/// argument types within the paired schema; columns, constraints,
/// indexes, and triggers by name within the paired table, and a
/// materialized view's indexes by name within the paired materialized
/// view. [`EntityId`] never takes part in pairing or in attribute
/// comparison. A renamed entity is therefore a Drop plus a Create —
/// pairing it by [`EntityId`] is task 6's. An Alter carries the target's
/// identity, a Drop the base's; for an overloaded routine, the id is what
/// resolves the identity to one family member in that side's model.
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
/// Kind changes: functions and procedures share that one `pg_proc` key,
/// and tables, views, and materialized views share `pg_class`'s
/// `(relname, relnamespace)` key (`pg_class_relname_nsp_index`), so no two
/// of those kinds coexist under one key. Each kind still pairs only
/// against its own kind: a function that becomes a procedure, or a table
/// that becomes a view, is a Drop of the old kind plus a Create of the
/// new, the name-key ruling applied per kind. Ordering the Drop before
/// the Create is task 8's.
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
/// trigger `WHEN` conditions) is compared as stored; equating
/// server-rewritten forms is task 7's. A view's or materialized view's
/// derived `columns` carry no identity of their own and compare whole as
/// its attribute; its `dependencies` compare by qualified name. Every
/// reference — a foreign key's target, a view's dependency, a trigger's
/// function or constraint table — ignores [`Reference::external`], which
/// records the import selection, not database state. Sequences, enums,
/// domains, composites, partitions, RLS policies, row-security flags, and
/// extensions are ignored here (task 5).
///
/// A created entity emits a [`ChangeOp::Create`] for itself, then one for
/// each member: a table's columns, constraints, indexes, and triggers, a
/// materialized view's indexes. A dropped entity emits the reverse — an
/// explicit [`ChangeOp::Drop`] for each member, then the entity. A
/// created schema creates its tables, views, materialized views,
/// functions, and procedures in that order; a dropped schema drops them
/// in the reverse order, then itself. Cross-entity ordering is task 8's.
///
/// Precondition: sibling keys are unique within their parent. Should two
/// siblings share a key, only the last one is compared. Model validation
/// enforces uniqueness on the edit path and PostgreSQL on the introspected
/// side; a loaded project file passes no semantic gate.
pub fn diff(
    base_schemas: &[SchemaModel],
    _base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    _target_extensions: &[Extension],
) -> ChangeSet {
    let mut changes = Vec::new();
    for pairing in pairings(base_schemas, target_schemas, SchemaModel::name) {
        match pairing {
            Pairing::Created(target) => push_schema_create(&mut changes, target),
            Pairing::Matched(base, target) => diff_matching_schema(&mut changes, base, target),
            Pairing::Dropped(base) => push_schema_drop(&mut changes, base),
        }
    }
    ChangeSet::new(changes)
}

/// One outcome of pairing a base sibling list with a target one.
enum Pairing<'a, T> {
    /// A target entity no base entity shares a key with.
    Created(&'a T),
    /// A base entity and the target entity sharing its key.
    Matched(&'a T, &'a T),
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
            Some(&matched) => Pairing::Matched(matched, item),
        })
        .collect();
    outcomes.extend(
        base.iter()
            .filter(|&item| !target_keys.contains(&key(item)))
            .map(Pairing::Dropped),
    );
    outcomes
}

/// Qualified names only, in order: [`Reference::external`] records
/// whether the import selection held the target
/// (`docs/reference/model-files.md`, References between entities), not
/// database state.
fn same_targets(base: &[Reference], target: &[Reference]) -> bool {
    base.iter()
        .map(Reference::qualified_name)
        .eq(target.iter().map(Reference::qualified_name))
}

fn schema_identity(schema: &SchemaModel) -> EntityIdentity {
    EntityIdentity::for_schema(schema.id().clone(), schema.name().clone())
}

/// A member of a table or materialized view — column, constraint, index,
/// or trigger — as the diff pairs and compares it: by name within its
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
    /// not database state, so only the qualified name is compared.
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
    /// [`same_targets`] does.
    fn attrs_differ(&self, target: &Self) -> bool {
        self.timing() != target.timing()
            || self.events() != target.events()
            || self.level() != target.level()
            || self.function().qualified_name() != target.function().qualified_name()
            || self.arguments() != target.arguments()
            || self.columns() != target.columns()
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

/// The key a schema-scoped entity pairs on within its schema: its name
/// and, for a function or procedure, its input argument types — empty
/// for every other kind.
type PairingKey<'a> = (&'a ObjectName, Vec<&'a str>);

/// A schema-scoped entity — table, view, materialized view, function, or
/// procedure — as the diff pairs and compares it within its paired
/// schema. Each kind pairs only against its own kind ([`diff`]: a kind
/// change is a Drop plus a Create).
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

    /// Pushes `op` (Create or Drop) for every nested member, in create
    /// order for a Create and in reverse for a Drop.
    fn push_members(&self, _changes: &mut Vec<Change>, _schema_name: &ObjectName, _op: ChangeOp) {}

    /// Diffs the nested members of a paired entity.
    fn diff_members(
        _base: &Self,
        _target: &Self,
        _changes: &mut Vec<Change>,
        _schema_name: &ObjectName,
    ) {
    }
}

impl SchemaMember for Table {
    const KIND: EntityKind = EntityKind::Table;

    fn id(&self) -> &EntityId {
        Table::id(self)
    }

    fn name(&self) -> &ObjectName {
        Table::name(self)
    }

    fn attrs_differ(&self, target: &Self) -> bool {
        self.comment() != target.comment() || self.unlogged() != target.unlogged()
    }

    /// Columns, constraints, indexes, then triggers.
    fn push_members(&self, changes: &mut Vec<Change>, schema_name: &ObjectName, op: ChangeOp) {
        let parent = self.name();
        if op == ChangeOp::Drop {
            push_table_members(changes, schema_name, parent, self.triggers(), op);
            push_table_members(changes, schema_name, parent, self.indexes(), op);
            push_table_members(changes, schema_name, parent, self.constraints(), op);
            push_table_members(changes, schema_name, parent, self.columns(), op);
        } else {
            push_table_members(changes, schema_name, parent, self.columns(), op);
            push_table_members(changes, schema_name, parent, self.constraints(), op);
            push_table_members(changes, schema_name, parent, self.indexes(), op);
            push_table_members(changes, schema_name, parent, self.triggers(), op);
        }
    }

    fn diff_members(
        base: &Self,
        target: &Self,
        changes: &mut Vec<Change>,
        schema_name: &ObjectName,
    ) {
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

    fn push_members(&self, changes: &mut Vec<Change>, schema_name: &ObjectName, op: ChangeOp) {
        push_table_members(changes, schema_name, self.name(), self.indexes(), op);
    }

    fn diff_members(
        base: &Self,
        target: &Self,
        changes: &mut Vec<Change>,
        schema_name: &ObjectName,
    ) {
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
/// modes, defaults, OUT arguments — is still compared as an attribute.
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
            || self.config_parameters() != target.config_parameters()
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
            || self.config_parameters() != target.config_parameters()
            || self.source_code() != target.source_code()
            || self.comment() != target.comment()
    }
}

/// `kind` with a foreign key's selection flag cleared ([`Constraint`]'s
/// `attrs_differ`); every other field compares as stored.
fn comparable_kind(kind: &ConstraintKind) -> Cow<'_, ConstraintKind> {
    match kind {
        ConstraintKind::ForeignKey {
            referenced_table, ..
        } if referenced_table.external() => {
            let mut internal = kind.clone();
            if let ConstraintKind::ForeignKey {
                referenced_table, ..
            } = &mut internal
            {
                *referenced_table = referenced_table.with_external(false);
            }
            Cow::Owned(internal)
        }
        _ => Cow::Borrowed(kind),
    }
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

/// The schema, then its tables, views, materialized views, functions,
/// and procedures, each followed by its own members.
fn push_schema_create(changes: &mut Vec<Change>, schema: &SchemaModel) {
    changes.push(Change::new(schema_identity(schema), ChangeOp::Create));
    let name = schema.name();
    push_all_created(changes, name, schema.tables());
    push_all_created(changes, name, schema.views());
    push_all_created(changes, name, schema.materialized_views());
    push_all_created(changes, name, schema.functions());
    push_all_created(changes, name, schema.procedures());
}

/// The reverse of [`push_schema_create`].
fn push_schema_drop(changes: &mut Vec<Change>, schema: &SchemaModel) {
    let name = schema.name();
    push_all_dropped(changes, name, schema.procedures());
    push_all_dropped(changes, name, schema.functions());
    push_all_dropped(changes, name, schema.materialized_views());
    push_all_dropped(changes, name, schema.views());
    push_all_dropped(changes, name, schema.tables());
    changes.push(Change::new(schema_identity(schema), ChangeOp::Drop));
}

fn diff_matching_schema(changes: &mut Vec<Change>, base: &SchemaModel, target: &SchemaModel) {
    if schema_attrs_differ(base, target) {
        changes.push(Change::new(schema_identity(target), ChangeOp::Alter));
    }
    let name = target.name();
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
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    members: &[M],
) {
    for member in members {
        push_created(changes, schema_name, member);
    }
}

fn push_all_dropped<M: SchemaMember>(
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    members: &[M],
) {
    for member in members {
        push_dropped(changes, schema_name, member);
    }
}

/// The entity, then its own members.
fn push_created<M: SchemaMember>(changes: &mut Vec<Change>, schema_name: &ObjectName, member: &M) {
    changes.push(Change::new(
        schema_member_identity(schema_name, member),
        ChangeOp::Create,
    ));
    member.push_members(changes, schema_name, ChangeOp::Create);
}

/// The entity's own members, then the entity.
fn push_dropped<M: SchemaMember>(changes: &mut Vec<Change>, schema_name: &ObjectName, member: &M) {
    member.push_members(changes, schema_name, ChangeOp::Drop);
    changes.push(Change::new(
        schema_member_identity(schema_name, member),
        ChangeOp::Drop,
    ));
}

fn diff_schema_members<M: SchemaMember>(
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    base_members: &[M],
    target_members: &[M],
) {
    for pairing in pairings(base_members, target_members, M::key) {
        match pairing {
            Pairing::Created(target) => push_created(changes, schema_name, target),
            Pairing::Matched(base, target) => {
                if base.attrs_differ(target) {
                    changes.push(Change::new(
                        schema_member_identity(schema_name, target),
                        ChangeOp::Alter,
                    ));
                }
                M::diff_members(base, target, changes, schema_name);
            }
            Pairing::Dropped(base) => push_dropped(changes, schema_name, base),
        }
    }
}

fn push_table_members<M: TableMember>(
    changes: &mut Vec<Change>,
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
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    base_members: &[M],
    target_members: &[M],
) {
    for pairing in pairings(base_members, target_members, M::name) {
        let (member, op) = match pairing {
            Pairing::Created(target) => (target, ChangeOp::Create),
            Pairing::Matched(base, target) if base.attrs_differ(target) => {
                (target, ChangeOp::Alter)
            }
            Pairing::Matched(..) => continue,
            Pairing::Dropped(base) => (base, ChangeOp::Drop),
        };
        changes.push(Change::new(
            member_identity(schema_name, parent_table, member),
            op,
        ));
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
        ColumnOrExpression, Constraint, ConstraintKind, ConstraintTriggerDetails, DataType,
        Deferrability, Definition, DeleteAction, Function, Index, IndexColumn, Language, MatchType,
        MaterializedView, ParallelSafety, Procedure, Reference, ReferentialAction, RoutineSecurity,
        RowSecurity, SourceCode, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View,
        ViewColumn, Volatility,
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

    // Matching is by qualified name, so a rename at any level is a Drop
    // of the old name plus a Create of the new one even when the
    // EntityId is unchanged. Pairing the two into a rename is task 6's
    // (spec.md: ambiguous identity is drop+add unless identity is
    // established).
    #[test]
    fn matching_is_by_qualified_name_so_a_rename_is_drop_and_create() {
        let schema_renamed = schema(
            "sch_sales",
            "billing",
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
        );
        let change_set = diff(&[sales_orders()], &[], &[schema_renamed], &[]);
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
        let schemas: Vec<&str> = change_set
            .changes()
            .iter()
            .map(|change| change.identity().schema().as_str())
            .collect();
        assert_eq!(
            schemas,
            vec![
                "billing", "billing", "billing", "billing", "sales", "sales", "sales", "sales"
            ]
        );

        let table_renamed = schema(
            "sch_sales",
            "sales",
            None,
            vec![table(
                "tbl_orders",
                "purchases",
                None,
                vec![
                    column("col_id", "id", "integer", true, None),
                    column("col_amount", "amount", "numeric", false, None),
                ],
                vec![],
            )],
        );
        let change_set = diff(&[sales_orders()], &[], &[table_renamed], &[]);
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

        let column_renamed = schema(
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
        let change_set = diff(&[sales_orders()], &[], &[column_renamed], &[]);
        assert_eq!(
            summaries(&change_set),
            vec![
                (EntityKind::Column, ChangeOp::Create, "order_id".to_string()),
                (EntityKind::Column, ChangeOp::Drop, "id".to_string()),
            ]
        );
        assert!(change_set.changes().iter().all(|change| {
            change.identity().parent_table().map(ObjectName::as_str) == Some("orders")
                && change.identity().id().as_str() == "col_id"
        }));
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

    /// Generated models diffed against (a) a copy with every id re-minted,
    /// every sibling list shuffled (overload families included), and
    /// every reference's selection flag flipped, and (b) such a copy
    /// carrying one mutation. The oracle is the generator itself: it knows
    /// by construction that (a) has equal keys and attributes, and which
    /// entity (b) changed and whether the change kept its key (one Alter)
    /// or moved a routine to a fresh signature (a Create plus a Drop), so
    /// it never consults the comparison under test.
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
        }

        #[derive(Debug, Clone, PartialEq)]
        struct TableSpec {
            comment: Option<u8>,
            unlogged: bool,
            columns: Vec<ColumnSpec>,
            constraints: Vec<ConstraintSpec>,
            indexes: Vec<IndexSpec>,
            triggers: Vec<TriggerSpec>,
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
            Columns,
            When,
            Enabled,
            Constraint,
            ConstraintTable,
            OldTransitionTable,
            NewTransitionTable,
            Comment,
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
        }

        const MUTATIONS: [Mutation; 70] = [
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
            Mutation::Trigger(TriggerChange::Columns),
            Mutation::Trigger(TriggerChange::When),
            Mutation::Trigger(TriggerChange::Enabled),
            Mutation::Trigger(TriggerChange::Constraint),
            Mutation::Trigger(TriggerChange::ConstraintTable),
            Mutation::Trigger(TriggerChange::OldTransitionTable),
            Mutation::Trigger(TriggerChange::NewTransitionTable),
            Mutation::Trigger(TriggerChange::Comment),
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
            )
                .prop_map(
                    |(comment, unlogged, columns, constraints, indexes, triggers)| TableSpec {
                        comment,
                        unlogged,
                        columns,
                        constraints,
                        indexes,
                        triggers,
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
                proptest::collection::vec(table_spec(), 0..4),
                proptest::collection::vec(view_spec(), 0..3),
                proptest::collection::vec(matview_spec(), 0..3),
                families(),
                families(),
            )
                .prop_map(
                    |(comment, tables, views, materialized_views, functions, procedures)| {
                        SchemaSpec {
                            comment,
                            tables,
                            views,
                            materialized_views,
                            functions,
                            procedures,
                        }
                    },
                )
        }

        fn world() -> impl Strategy<Value = (Vec<SchemaSpec>, usize, Pick, u64)> {
            (
                proptest::collection::vec(schema_spec(), 0..4),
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
        /// `external` only sets a foreign key's selection flag.
        fn constraint_kind(spec: &ConstraintSpec, external: bool) -> ConstraintKind {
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
                2 => ConstraintKind::ForeignKey {
                    columns: key,
                    referenced_table: Reference::new(format!("s0.t{}", spec.variant), external)
                        .unwrap(),
                    referenced_columns: vec!["c0".to_string()],
                    on_delete: DeleteAction::NoAction,
                    on_update: ReferentialAction::NoAction,
                    match_type: MatchType::Simple,
                    deferrability,
                    not_valid: spec.flag,
                },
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
        /// the identity shuffler leaves every order as generated.
        struct Shuffler {
            state: u64,
            moved: usize,
            discriminating: usize,
        }

        impl Shuffler {
            fn identity() -> Self {
                Self {
                    state: 0,
                    moved: 0,
                    discriminating: 0,
                }
            }

            fn seeded(seed: u64) -> Self {
                Self {
                    state: seed | 1,
                    moved: 0,
                    discriminating: 0,
                }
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
                    self.state ^= self.state << 13;
                    self.state ^= self.state >> 7;
                    self.state ^= self.state << 17;
                    let j = (self.state % (i as u64 + 1)) as usize;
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

        /// Builds the model; `prefix` mints every id, names never depend on
        /// it, `shuffler` permutes each sibling list (an overload family's
        /// members included), and `external` sets every reference's
        /// selection flag.
        fn build(
            specs: &[SchemaSpec],
            prefix: &str,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> Vec<SchemaModel> {
            shuffler
                .order(specs)
                .into_iter()
                .map(|s| build_schema(&specs[s], prefix, s, shuffler, external))
                .collect()
        }

        fn build_schema(
            spec: &SchemaSpec,
            prefix: &str,
            s: usize,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> SchemaModel {
            let tables = shuffler
                .order(&spec.tables)
                .into_iter()
                .map(|t| build_table(&spec.tables[t], prefix, s, t, shuffler, external))
                .collect();
            let views = shuffler
                .order(&spec.views)
                .into_iter()
                .map(|v| {
                    build_view(
                        &spec.views[v],
                        &format!("{prefix}_s{s}_v{v}"),
                        &format!("v{v}"),
                        external,
                    )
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
                            build_index(
                                &matview.indexes[i],
                                &format!("{prefix}_s{s}_m{m}_i{i}"),
                                &format!("m{m}_i{i}"),
                            )
                        })
                        .collect();
                    MaterializedView::new(
                        id(&format!("{prefix}_s{s}_m{m}")),
                        name(&format!("m{m}")),
                        view_columns(matview.column_type, None),
                        definition(&format!("SELECT {}", matview.definition)),
                        dependencies(matview.dependency, external),
                        matview.populated,
                        indexes,
                        comment_text(matview.comment),
                    )
                })
                .collect();
            let functions = routines(spec, RoutineKind::Function, prefix, s, shuffler)
                .into_iter()
                .map(|(routine, id_value, name_value)| {
                    build_function(routine, &id_value, &name_value)
                })
                .collect();
            let procedures = routines(spec, RoutineKind::Procedure, prefix, s, shuffler)
                .into_iter()
                .map(|(routine, id_value, name_value)| {
                    build_procedure(routine, &id_value, &name_value)
                })
                .collect();
            SchemaModel::new(
                id(&format!("{prefix}_s{s}")),
                name(&format!("s{s}")),
                comment_text(spec.comment),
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

        fn view_columns(column_type: usize, comment: Option<u8>) -> Vec<ViewColumn> {
            vec![ViewColumn::new(
                name("c0"),
                data_type(DATA_TYPES[column_type]),
                comment_text(comment),
            )]
        }

        fn dependencies(dependency: u8, external: bool) -> Vec<Reference> {
            vec![Reference::new(format!("s0.t{dependency}"), external).unwrap()]
        }

        fn build_view(spec: &ViewSpec, id_value: &str, name_value: &str, external: bool) -> View {
            View::new(
                id(id_value),
                name(name_value),
                view_columns(spec.column_type, spec.column_comment),
                definition(&format!("SELECT {}", spec.definition)),
                dependencies(spec.dependency, external),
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
            prefix: &str,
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
                    (
                        member,
                        format!("{prefix}_s{s}_{letter}{k}_{j}"),
                        format!("{letter}{k}"),
                    )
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

        fn build_function(spec: &RoutineSpec, id_value: &str, name_value: &str) -> Function {
            Function::new(
                id(id_value),
                name(name_value),
                routine_arguments(spec),
                data_type(DATA_TYPES[spec.return_type]),
                spec.returns_set,
                Language::new(LANGUAGES[spec.language]).unwrap(),
                VOLATILITIES[spec.volatility],
                routine_security(spec.security),
                config_parameters(spec.config),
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

        fn build_procedure(spec: &RoutineSpec, id_value: &str, name_value: &str) -> Procedure {
            Procedure::new(
                id(id_value),
                name(name_value),
                routine_arguments(spec),
                Language::new(LANGUAGES[spec.language]).unwrap(),
                routine_security(spec.security),
                config_parameters(spec.config),
                SourceCode::new(format!("SELECT {}", spec.body)).unwrap(),
                comment_text(spec.comment),
            )
        }

        fn build_trigger(
            spec: &TriggerSpec,
            id_value: &str,
            name_value: &str,
            external: bool,
        ) -> Trigger {
            Trigger::new(
                id(id_value),
                name(name_value),
                TIMINGS[spec.timing],
                EVENT_SETS[spec.events].to_vec(),
                if spec.statement {
                    TriggerLevel::Statement
                } else {
                    TriggerLevel::Row
                },
                Reference::new(format!("s0.f{}", spec.function), external).unwrap(),
                if spec.arguments {
                    vec!["x".to_string()]
                } else {
                    vec![]
                },
                spec.columns.then(|| vec!["c0".to_string()]),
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
            prefix: &str,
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
                    Column::new(
                        id(&format!("{prefix}_s{s}_t{t}_c{c}")),
                        name(&format!("c{c}")),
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
                    Constraint::new(
                        id(&format!("{prefix}_s{s}_t{t}_k{k}")),
                        name(&format!("t{t}_k{k}")),
                        constraint_kind(&spec.constraints[k], external),
                    )
                })
                .collect();
            let indexes = shuffler
                .order(&spec.indexes)
                .into_iter()
                .map(|i| {
                    build_index(
                        &spec.indexes[i],
                        &format!("{prefix}_s{s}_t{t}_i{i}"),
                        &format!("t{t}_i{i}"),
                    )
                })
                .collect();
            let triggers = shuffler
                .order(&spec.triggers)
                .into_iter()
                .map(|g| {
                    build_trigger(
                        &spec.triggers[g],
                        &format!("{prefix}_s{s}_t{t}_g{g}"),
                        &format!("t{t}_g{g}"),
                        external,
                    )
                })
                .collect();
            Table::new(
                id(&format!("{prefix}_s{s}_t{t}")),
                name(&format!("t{t}")),
                comment_text(spec.comment),
                spec.unlogged,
                columns,
                constraints,
                indexes,
                triggers,
                RowSecurity::new(false, false),
                vec![],
                None,
                None,
            )
        }

        /// The identity the oracle expects: kind, schema, parent table,
        /// name, id.
        type Expected = (EntityKind, String, Option<String>, String, String);

        /// Applies `mutation` to the entity `pick` selects at its level and
        /// returns the changes the oracle expects, or `None` when that
        /// level holds no entity.
        fn mutate(
            specs: &mut [SchemaSpec],
            mutation: Mutation,
            pick: &Pick,
        ) -> Option<Vec<(ChangeOp, Expected)>> {
            match mutation {
                Mutation::View(change) => mutate_view(specs, change, pick),
                Mutation::Matview(change) => mutate_matview(specs, change, pick),
                Mutation::Routine(kind, change) => mutate_routine(specs, kind, change, pick),
                Mutation::Trigger(change) => mutate_trigger(specs, change, pick),
                _ => mutate_table_level(specs, mutation, pick, TARGET)
                    .map(|expected| vec![(ChangeOp::Alter, expected)]),
            }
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
                                    change != TriggerChange::ConstraintTable
                                        || trigger.constraint > 0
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

        fn observed(change: &Change) -> Expected {
            let identity = change.identity();
            (
                identity.kind(),
                identity.schema().as_str().to_string(),
                identity.parent_table().map(|t| t.as_str().to_string()),
                identity.name().as_str().to_string(),
                identity.id().as_str().to_string(),
            )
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
        }

        impl Counts {
            fn add(&mut self, specs: &[SchemaSpec], models: &[SchemaModel]) {
                for schema in models {
                    self.entities += 1;
                    for table in schema.tables() {
                        self.entities += 1
                            + table.columns().len()
                            + table.constraints().len()
                            + table.indexes().len()
                            + table.triggers().len();
                        self.constraints += table.constraints().len();
                        self.indexes += table.indexes().len();
                        self.triggers += table.triggers().len();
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
            let mut drop_create_pairs = 0usize;
            for _ in 0..CASES {
                let (specs, mutation_index, pick, seed) =
                    strategy.new_tree(&mut runner).unwrap().current();
                let base = build(&specs, BASE, &mut Shuffler::identity(), false);
                counts.add(&specs, &base);

                let mut shuffler = Shuffler::seeded(seed);
                let reminted = build(&specs, TARGET, &mut shuffler, true);
                moved += shuffler.moved;
                discriminating += shuffler.discriminating;
                let change_set = diff(&base, &[], &reminted, &[]);
                assert!(
                    change_set.is_empty(),
                    "re-minted ids must diff empty: {specs:?} -> {change_set:?}"
                );

                let mut mutated_specs = specs.clone();
                let mutation = MUTATIONS[mutation_index];
                let Some(expected) = mutate(&mut mutated_specs, mutation, &pick) else {
                    continue;
                };
                applied[mutation_index] += 1;
                if expected.len() == 2 {
                    drop_create_pairs += 1;
                }
                let mutated = build(&mutated_specs, TARGET, &mut Shuffler::seeded(seed), true);
                let change_set = diff(&base, &[], &mutated, &[]);
                assert_eq!(
                    change_set
                        .changes()
                        .iter()
                        .map(|change| (change.op(), observed(change)))
                        .collect::<Vec<_>>(),
                    expected,
                    "{mutation:?} on {specs:?}"
                );
            }
            eprintln!(
                "cases {CASES}, {counts:?}, sibling swaps {moved}, \
                 discriminating permutations {discriminating}, \
                 signature drop+create pairs {drop_create_pairs}, mutations applied {applied:?}"
            );
            assert!(moved > CASES / 2, "the target side must reorder siblings");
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
