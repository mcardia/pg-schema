//! Change-set types and pairwise [`diff`] of schemas, tables, columns,
//! constraints, and indexes (`specs/ddl-generation/tasks.md` tasks 2–3).
//!
//! [`EntityIdentity`] is the C4 identity carriage FR-007 later reuses:
//! C4 addressing (`schema` + `kind` + `name`, as [`ObjectName`]) plus the
//! model's stable [`EntityId`] (OID-anchored survivors) and the same
//! parent-table context [`crate::editing::EntityRef`] already requires
//! for table-scoped kinds. Addressing rules are reused from
//! [`EntityRef`] — this type does not mint a second `EntityKind`.
//!
//! [`diff`] pairs entities by qualified name, never by [`EntityId`]: a
//! fresh introspection mints OID-derived ids while the model holds
//! editor-minted ones, so an id key would turn an identical database into
//! drop+create. Pairing a renamed entity by [`EntityId`] is task 6's
//! (spec.md's ambiguous-identity exception); until then a rename is a
//! Drop of the old name plus a Create of the new.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::editing::{EntityKind, EntityRef, EntityRefError};
use crate::model::{
    Column, Constraint, ConstraintKind, EntityId, Extension, Index, ObjectName, SchemaModel, Table,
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
/// Schemas pair by name, tables by name within the paired schema, and
/// columns, constraints, and indexes by name within the paired table;
/// [`EntityId`] never takes part in pairing or in attribute comparison. A
/// renamed entity is therefore a Drop plus a Create — pairing it by
/// [`EntityId`] is task 6's. An Alter carries the target's identity, a
/// Drop the base's.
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
/// A paired constraint or index whose attributes differ is one
/// [`ChangeOp::Alter`], whatever statement form emission later renders
/// it as (most constraint and index changes have no in-place `ALTER` in
/// PostgreSQL and are rendered as drop plus re-add — task 14's).
/// Definition text (check expressions, predicates, index expressions) is
/// compared as stored; equating server-rewritten forms is task 7's.
/// Materialized-view indexes belong to the materialized-view diff
/// (task 4); triggers, RLS policies, row-security flags, partitioning,
/// and the other schema-level arrays (views, functions, sequences, …) are
/// ignored here, and extensions until the sequences/enums/extensions
/// task.
///
/// A created table emits a [`ChangeOp::Create`] for itself, then each
/// column, constraint, and index; a dropped table emits the reverse —
/// an explicit [`ChangeOp::Drop`] for each index, constraint, and column,
/// then the table.
///
/// Precondition: sibling names are unique within their parent. Should two
/// siblings share a name, only the last one is compared. Model validation
/// enforces uniqueness on the edit path and PostgreSQL on the introspected
/// side; a loaded project file passes no semantic gate.
pub fn diff(
    base_schemas: &[SchemaModel],
    _base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    _target_extensions: &[Extension],
) -> ChangeSet {
    let mut changes = Vec::new();
    let base_by_name = index_by_name(base_schemas, SchemaModel::name);
    let target_by_name = index_by_name(target_schemas, SchemaModel::name);

    for target in target_schemas {
        match base_by_name.get(target.name()) {
            None => push_schema_create(&mut changes, target),
            Some(base) => diff_matching_schema(&mut changes, base, target),
        }
    }
    for base in base_schemas {
        if !target_by_name.contains_key(base.name()) {
            push_schema_drop(&mut changes, base);
        }
    }

    ChangeSet::new(changes)
}

/// The pairing key: an entity's name within its already-paired parent.
fn index_by_name<T>(items: &[T], name_of: impl Fn(&T) -> &ObjectName) -> HashMap<&ObjectName, &T> {
    items.iter().map(|item| (name_of(item), item)).collect()
}

fn schema_identity(schema: &SchemaModel) -> EntityIdentity {
    EntityIdentity::for_schema(schema.id().clone(), schema.name().clone())
}

fn table_identity(schema_name: &ObjectName, table: &Table) -> EntityIdentity {
    EntityIdentity::new(
        table.id().clone(),
        schema_name.clone(),
        table.name().clone(),
        EntityKind::Table,
    )
    .expect("EntityKind::Table is not table-scoped, so EntityIdentity::new cannot reject it")
}

/// A table member — column, constraint, or index — as the diff pairs and
/// compares it: by name within its owning table, never by [`EntityId`].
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

// The `*_attrs_differ` helpers compare attributes only: names are the
// pairing key, ids never take part, and nested collections belong to
// their own diff step.

fn schema_attrs_differ(base: &SchemaModel, target: &SchemaModel) -> bool {
    base.comment() != target.comment()
}

fn table_attrs_differ(base: &Table, target: &Table) -> bool {
    base.comment() != target.comment() || base.unlogged() != target.unlogged()
}

fn push_schema_create(changes: &mut Vec<Change>, schema: &SchemaModel) {
    changes.push(Change::new(schema_identity(schema), ChangeOp::Create));
    for table in schema.tables() {
        push_table_create(changes, schema.name(), table);
    }
}

fn push_schema_drop(changes: &mut Vec<Change>, schema: &SchemaModel) {
    for table in schema.tables() {
        push_table_drop(changes, schema.name(), table);
    }
    changes.push(Change::new(schema_identity(schema), ChangeOp::Drop));
}

fn diff_matching_schema(changes: &mut Vec<Change>, base: &SchemaModel, target: &SchemaModel) {
    if schema_attrs_differ(base, target) {
        changes.push(Change::new(schema_identity(target), ChangeOp::Alter));
    }
    diff_tables(changes, target.name(), base.tables(), target.tables());
}

fn diff_tables(
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    base_tables: &[Table],
    target_tables: &[Table],
) {
    let base_by_name = index_by_name(base_tables, Table::name);
    let target_by_name = index_by_name(target_tables, Table::name);

    for target in target_tables {
        match base_by_name.get(target.name()) {
            None => push_table_create(changes, schema_name, target),
            Some(base) => diff_matching_table(changes, schema_name, base, target),
        }
    }
    for base in base_tables {
        if !target_by_name.contains_key(base.name()) {
            push_table_drop(changes, schema_name, base);
        }
    }
}

fn push_table_create(changes: &mut Vec<Change>, schema_name: &ObjectName, table: &Table) {
    changes.push(Change::new(
        table_identity(schema_name, table),
        ChangeOp::Create,
    ));
    push_members(
        changes,
        schema_name,
        table.name(),
        table.columns(),
        ChangeOp::Create,
    );
    push_members(
        changes,
        schema_name,
        table.name(),
        table.constraints(),
        ChangeOp::Create,
    );
    push_members(
        changes,
        schema_name,
        table.name(),
        table.indexes(),
        ChangeOp::Create,
    );
}

/// The reverse of [`push_table_create`]: indexes, constraints, columns,
/// then the table.
fn push_table_drop(changes: &mut Vec<Change>, schema_name: &ObjectName, table: &Table) {
    push_members(
        changes,
        schema_name,
        table.name(),
        table.indexes(),
        ChangeOp::Drop,
    );
    push_members(
        changes,
        schema_name,
        table.name(),
        table.constraints(),
        ChangeOp::Drop,
    );
    push_members(
        changes,
        schema_name,
        table.name(),
        table.columns(),
        ChangeOp::Drop,
    );
    changes.push(Change::new(
        table_identity(schema_name, table),
        ChangeOp::Drop,
    ));
}

fn push_members<M: TableMember>(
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

fn diff_matching_table(
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    base: &Table,
    target: &Table,
) {
    if table_attrs_differ(base, target) {
        changes.push(Change::new(
            table_identity(schema_name, target),
            ChangeOp::Alter,
        ));
    }
    let parent_table = target.name();
    diff_members(
        changes,
        schema_name,
        parent_table,
        base.columns(),
        target.columns(),
    );
    diff_members(
        changes,
        schema_name,
        parent_table,
        base.constraints(),
        target.constraints(),
    );
    diff_members(
        changes,
        schema_name,
        parent_table,
        base.indexes(),
        target.indexes(),
    );
}

fn diff_members<M: TableMember>(
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    base_members: &[M],
    target_members: &[M],
) {
    let base_by_name = index_by_name(base_members, M::name);
    let target_by_name = index_by_name(target_members, M::name);

    for target in target_members {
        match base_by_name.get(target.name()) {
            None => changes.push(Change::new(
                member_identity(schema_name, parent_table, target),
                ChangeOp::Create,
            )),
            Some(base) if base.attrs_differ(target) => changes.push(Change::new(
                member_identity(schema_name, parent_table, target),
                ChangeOp::Alter,
            )),
            Some(_) => {}
        }
    }
    for base in base_members {
        if !target_by_name.contains_key(base.name()) {
            changes.push(Change::new(
                member_identity(schema_name, parent_table, base),
                ChangeOp::Drop,
            ));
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
        AccessMethod, CheckConstraintDetails, Column, ColumnGenerationRule, ColumnOrExpression,
        Constraint, ConstraintKind, DataType, Deferrability, DeleteAction, Index, IndexColumn,
        MatchType, Reference, ReferentialAction, RowSecurity, Table,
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

    /// Generated models diffed against (a) a copy with every id re-minted,
    /// every sibling list shuffled, and every foreign key's selection flag
    /// flipped, and (b) such a copy carrying one attribute change. The
    /// oracle is the generator itself: it knows by construction that (a)
    /// has equal names and attributes, and which qualified name (b)
    /// changed, so it never consults the comparison under test.
    mod driven_range {
        use super::*;
        use crate::model::{
            ExclusionElement, IdentityGeneration, IdentitySequence, NullsOrder, OperatorClass,
            SortOrder,
        };
        use proptest::prelude::*;
        use proptest::sample::Index as Pick;
        use proptest::strategy::ValueTree;
        use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
        use std::collections::BTreeMap;

        const CASES: usize = 4000;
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
        struct TableSpec {
            comment: Option<u8>,
            unlogged: bool,
            columns: Vec<ColumnSpec>,
            constraints: Vec<ConstraintSpec>,
            indexes: Vec<IndexSpec>,
        }

        #[derive(Debug, Clone, PartialEq)]
        struct SchemaSpec {
            comment: Option<u8>,
            tables: Vec<TableSpec>,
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
        }

        const MUTATIONS: [Mutation; 19] = [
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

        fn table_spec() -> impl Strategy<Value = TableSpec> {
            (
                proptest::option::of(0u8..3),
                any::<bool>(),
                proptest::collection::vec(column_spec(), 0..4),
                proptest::collection::vec(constraint_spec(), 0..4),
                proptest::collection::vec(index_spec(), 0..4),
            )
                .prop_map(|(comment, unlogged, columns, constraints, indexes)| {
                    TableSpec {
                        comment,
                        unlogged,
                        columns,
                        constraints,
                        indexes,
                    }
                })
        }

        fn world() -> impl Strategy<Value = (Vec<SchemaSpec>, usize, Pick, u64)> {
            (
                proptest::collection::vec(
                    (
                        proptest::option::of(0u8..3),
                        proptest::collection::vec(table_spec(), 0..4),
                    )
                        .prop_map(|(comment, tables)| SchemaSpec { comment, tables }),
                    0..4,
                ),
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
        /// it, `shuffler` permutes each sibling list, and `external` sets
        /// every foreign key's selection flag.
        fn build(
            specs: &[SchemaSpec],
            prefix: &str,
            shuffler: &mut Shuffler,
            external: bool,
        ) -> Vec<SchemaModel> {
            shuffler
                .order(specs)
                .into_iter()
                .map(|s| {
                    let schema_spec = &specs[s];
                    let tables: Vec<Table> = shuffler
                        .order(&schema_spec.tables)
                        .into_iter()
                        .map(|t| {
                            build_table(&schema_spec.tables[t], prefix, s, t, shuffler, external)
                        })
                        .collect();
                    SchemaModel::new(
                        id(&format!("{prefix}_s{s}")),
                        name(&format!("s{s}")),
                        comment_text(schema_spec.comment),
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
                })
                .collect()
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
            Table::new(
                id(&format!("{prefix}_s{s}_t{t}")),
                name(&format!("t{t}")),
                comment_text(spec.comment),
                spec.unlogged,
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

        /// The Alter the oracle expects: kind, schema, parent table, name, id.
        type Expected = (EntityKind, String, Option<String>, String, String);

        /// Applies `mutation` to the entity `pick` selects at its level, or
        /// returns `None` when that level holds no entity.
        fn mutate(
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

        #[test]
        fn reminted_ids_diff_empty_and_one_attribute_change_is_exactly_one_alter() {
            let mut runner = TestRunner::new_with_rng(
                Config::default(),
                TestRng::deterministic_rng(RngAlgorithm::ChaCha),
            );
            let strategy = world();
            let mut applied = [0usize; MUTATIONS.len()];
            let mut entities = 0usize;
            let mut constraints = 0usize;
            let mut indexes = 0usize;
            let mut moved = 0usize;
            let mut discriminating = 0usize;
            for _ in 0..CASES {
                let (specs, mutation_index, pick, seed) =
                    strategy.new_tree(&mut runner).unwrap().current();
                let base = build(&specs, "base", &mut Shuffler::identity(), false);
                for schema in &base {
                    entities += 1;
                    for table in schema.tables() {
                        entities += 1
                            + table.columns().len()
                            + table.constraints().len()
                            + table.indexes().len();
                        constraints += table.constraints().len();
                        indexes += table.indexes().len();
                    }
                }

                let mut shuffler = Shuffler::seeded(seed);
                let reminted = build(&specs, "target", &mut shuffler, true);
                moved += shuffler.moved;
                discriminating += shuffler.discriminating;
                let change_set = diff(&base, &[], &reminted, &[]);
                assert!(
                    change_set.is_empty(),
                    "re-minted ids must diff empty: {specs:?} -> {change_set:?}"
                );

                let mut mutated_specs = specs.clone();
                let mutation = MUTATIONS[mutation_index];
                let Some(expected) = mutate(&mut mutated_specs, mutation, &pick, "target") else {
                    continue;
                };
                applied[mutation_index] += 1;
                let mutated = build(&mutated_specs, "target", &mut Shuffler::seeded(seed), true);
                let change_set = diff(&base, &[], &mutated, &[]);
                assert_eq!(
                    change_set
                        .changes()
                        .iter()
                        .map(|change| (change.op(), observed(change)))
                        .collect::<Vec<_>>(),
                    vec![(ChangeOp::Alter, expected)],
                    "{mutation:?} on {specs:?}"
                );
            }
            eprintln!(
                "cases {CASES}, entities {entities} (constraints {constraints}, indexes {indexes}), \
                 sibling swaps {moved}, discriminating permutations {discriminating}, \
                 mutations applied {applied:?}"
            );
            assert!(moved > CASES / 2, "the target side must reorder siblings");
            assert!(
                discriminating > CASES / 2,
                "position pairing must be refuted by unequal siblings: {discriminating}"
            );
            assert!(
                constraints > CASES && indexes > CASES,
                "the range must hold constraints and indexes"
            );
            assert!(
                applied.iter().all(|&count| count > 0),
                "every mutation kind must be exercised: {applied:?}"
            );
            assert!(
                applied.iter().sum::<usize>() >= CASES / 2,
                "too few cases carried a mutation: {applied:?}"
            );
            assert!(entities > CASES, "the range must hold real models");
        }
    }
}
