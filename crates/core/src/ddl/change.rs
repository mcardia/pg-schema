//! Change-set types and pairwise [`diff`] of schemas, tables, and columns
//! (`specs/ddl-generation/tasks.md` task 2).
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

use std::collections::HashMap;

use crate::editing::{EntityKind, EntityRef, EntityRefError};
use crate::model::{Column, EntityId, Extension, ObjectName, SchemaModel, Table};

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
/// columns by name within the paired table; [`EntityId`] never takes part
/// in pairing or in attribute comparison. A renamed entity is therefore a
/// Drop plus a Create — pairing it by [`EntityId`] is task 6's. An Alter
/// carries the target's identity, a Drop the base's. Nested
/// collections later tasks own (constraints, indexes, triggers, RLS,
/// partitions-as-kind) and other schema-level arrays (views, functions,
/// sequences, …) are ignored. Extensions are ignored until the
/// sequences/enums/extensions task. A dropped table emits an explicit
/// [`ChangeOp::Drop`] for the table and for each of its columns.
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

fn column_identity(
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    column: &Column,
) -> EntityIdentity {
    EntityIdentity::with_parent_table(
        column.id().clone(),
        schema_name.clone(),
        parent_table.clone(),
        column.name().clone(),
        EntityKind::Column,
    )
    .expect(
        "EntityKind::Column is table-scoped, so EntityIdentity::with_parent_table cannot reject it",
    )
}

// The `*_attrs_differ` helpers compare attributes only: names are the
// pairing key, ids never take part, and nested collections belong to
// their own tasks.

fn schema_attrs_differ(base: &SchemaModel, target: &SchemaModel) -> bool {
    base.comment() != target.comment()
}

fn table_attrs_differ(base: &Table, target: &Table) -> bool {
    base.comment() != target.comment() || base.unlogged() != target.unlogged()
}

fn column_attrs_differ(base: &Column, target: &Column) -> bool {
    base.data_type() != target.data_type()
        || base.collation() != target.collation()
        || base.not_null() != target.not_null()
        || base.generation_rule() != target.generation_rule()
        || base.comment() != target.comment()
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
    for column in table.columns() {
        changes.push(Change::new(
            column_identity(schema_name, table.name(), column),
            ChangeOp::Create,
        ));
    }
}

fn push_table_drop(changes: &mut Vec<Change>, schema_name: &ObjectName, table: &Table) {
    for column in table.columns() {
        changes.push(Change::new(
            column_identity(schema_name, table.name(), column),
            ChangeOp::Drop,
        ));
    }
    changes.push(Change::new(
        table_identity(schema_name, table),
        ChangeOp::Drop,
    ));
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
    diff_columns(
        changes,
        schema_name,
        target.name(),
        base.columns(),
        target.columns(),
    );
}

fn diff_columns(
    changes: &mut Vec<Change>,
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    base_columns: &[Column],
    target_columns: &[Column],
) {
    let base_by_name = index_by_name(base_columns, Column::name);
    let target_by_name = index_by_name(target_columns, Column::name);

    for target in target_columns {
        match base_by_name.get(target.name()) {
            None => changes.push(Change::new(
                column_identity(schema_name, parent_table, target),
                ChangeOp::Create,
            )),
            Some(base) if column_attrs_differ(base, target) => changes.push(Change::new(
                column_identity(schema_name, parent_table, target),
                ChangeOp::Alter,
            )),
            Some(_) => {}
        }
    }
    for base in base_columns {
        if !target_by_name.contains_key(base.name()) {
            changes.push(Change::new(
                column_identity(schema_name, parent_table, base),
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
        CheckConstraintDetails, Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType,
        Deferrability, RowSecurity, Table,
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
        Table::new(
            id(id_value),
            name(name_value),
            comment.map(str::to_string),
            false,
            columns,
            constraints,
            vec![],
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
        assert!(
            change_set.is_empty(),
            "nested constraint comparison is task 3; table-level Alter must not fire"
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

    /// Generated models diffed against (a) a copy with every id re-minted
    /// and (b) a re-minted copy carrying one attribute change. The oracle
    /// is the generator itself: it knows by construction that (a) has
    /// equal names and attributes, and which qualified name (b) changed,
    /// so it never consults the comparison under test.
    mod driven_range {
        use super::*;
        use crate::model::{IdentityGeneration, IdentitySequence};
        use proptest::prelude::*;
        use proptest::sample::Index;
        use proptest::strategy::ValueTree;
        use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

        const CASES: usize = 2000;
        const DATA_TYPES: [&str; 4] = ["integer", "text", "numeric", "bigint"];
        const COLLATIONS: [Option<&str>; 3] = [None, Some("C"), Some("POSIX")];
        const RULES: usize = 4;

        #[derive(Debug, Clone)]
        struct ColumnSpec {
            data_type: usize,
            collation: usize,
            not_null: bool,
            rule: usize,
            comment: Option<u8>,
        }

        #[derive(Debug, Clone)]
        struct TableSpec {
            comment: Option<u8>,
            unlogged: bool,
            columns: Vec<ColumnSpec>,
        }

        #[derive(Debug, Clone)]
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
        }

        const MUTATIONS: [Mutation; 8] = [
            Mutation::SchemaComment,
            Mutation::TableComment,
            Mutation::TableUnlogged,
            Mutation::ColumnDataType,
            Mutation::ColumnCollation,
            Mutation::ColumnNotNull,
            Mutation::ColumnRule,
            Mutation::ColumnComment,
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

        fn table_spec() -> impl Strategy<Value = TableSpec> {
            (
                proptest::option::of(0u8..3),
                any::<bool>(),
                proptest::collection::vec(column_spec(), 0..4),
            )
                .prop_map(|(comment, unlogged, columns)| TableSpec {
                    comment,
                    unlogged,
                    columns,
                })
        }

        fn world() -> impl Strategy<Value = (Vec<SchemaSpec>, usize, Index, u64)> {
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
                any::<Index>(),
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

        /// Permutes sibling order from a seed the deterministic runner drew;
        /// the identity shuffler leaves every order as generated.
        struct Shuffler {
            state: u64,
            moved: usize,
        }

        impl Shuffler {
            fn identity() -> Self {
                Self { state: 0, moved: 0 }
            }

            fn seeded(seed: u64) -> Self {
                Self {
                    state: seed | 1,
                    moved: 0,
                }
            }

            fn shuffle<T>(&mut self, items: &mut [T]) {
                if self.state == 0 {
                    return;
                }
                for i in (1..items.len()).rev() {
                    self.state ^= self.state << 13;
                    self.state ^= self.state >> 7;
                    self.state ^= self.state << 17;
                    let j = (self.state % (i as u64 + 1)) as usize;
                    if j != i {
                        items.swap(i, j);
                        self.moved += 1;
                    }
                }
            }
        }

        /// Builds the model; `prefix` mints every id, names never depend on
        /// it, and `shuffler` permutes each sibling list after naming.
        fn build(specs: &[SchemaSpec], prefix: &str, shuffler: &mut Shuffler) -> Vec<SchemaModel> {
            let mut schemas: Vec<SchemaModel> = specs
                .iter()
                .enumerate()
                .map(|(s, schema_spec)| {
                    let mut tables: Vec<Table> = schema_spec
                        .tables
                        .iter()
                        .enumerate()
                        .map(|(t, table_spec)| {
                            let mut columns: Vec<Column> = table_spec
                                .columns
                                .iter()
                                .enumerate()
                                .map(|(c, spec)| {
                                    Column::new(
                                        id(&format!("{prefix}_s{s}_t{t}_c{c}")),
                                        name(&format!("c{c}")),
                                        data_type(DATA_TYPES[spec.data_type]),
                                        COLLATIONS[spec.collation].map(str::to_string),
                                        spec.not_null,
                                        rule(spec.rule),
                                        comment_text(spec.comment),
                                    )
                                })
                                .collect();
                            shuffler.shuffle(&mut columns);
                            Table::new(
                                id(&format!("{prefix}_s{s}_t{t}")),
                                name(&format!("t{t}")),
                                comment_text(table_spec.comment),
                                table_spec.unlogged,
                                columns,
                                vec![],
                                vec![],
                                vec![],
                                RowSecurity::new(false, false),
                                vec![],
                                None,
                                None,
                            )
                        })
                        .collect();
                    shuffler.shuffle(&mut tables);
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
                .collect();
            shuffler.shuffle(&mut schemas);
            schemas
        }

        /// The Alter the oracle expects: kind, schema, parent table, name, id.
        type Expected = (EntityKind, String, Option<String>, String, String);

        /// Applies `mutation` to the entity `pick` selects at its level, or
        /// returns `None` when that level holds no entity.
        fn mutate(
            specs: &mut [SchemaSpec],
            mutation: Mutation,
            pick: &Index,
            prefix: &str,
        ) -> Option<Expected> {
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
                    let paths: Vec<(usize, usize)> = specs
                        .iter()
                        .enumerate()
                        .flat_map(|(s, schema)| (0..schema.tables.len()).map(move |t| (s, t)))
                        .collect();
                    if paths.is_empty() {
                        return None;
                    }
                    let (s, t) = paths[pick.index(paths.len())];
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
                _ => {
                    let paths: Vec<(usize, usize, usize)> = specs
                        .iter()
                        .enumerate()
                        .flat_map(|(s, schema)| {
                            schema
                                .tables
                                .iter()
                                .enumerate()
                                .flat_map(move |(t, table)| {
                                    (0..table.columns.len()).map(move |c| (s, t, c))
                                })
                        })
                        .collect();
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
            let mut moved = 0usize;
            for _ in 0..CASES {
                let (specs, mutation_index, pick, seed) =
                    strategy.new_tree(&mut runner).unwrap().current();
                let base = build(&specs, "base", &mut Shuffler::identity());
                entities += base
                    .iter()
                    .map(|schema| {
                        1 + schema
                            .tables()
                            .iter()
                            .map(|table| 1 + table.columns().len())
                            .sum::<usize>()
                    })
                    .sum::<usize>();

                let mut shuffler = Shuffler::seeded(seed);
                let reminted = build(&specs, "target", &mut shuffler);
                moved += shuffler.moved;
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
                let mutated = build(&mutated_specs, "target", &mut Shuffler::seeded(seed));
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
                "cases {CASES}, entities {entities}, sibling swaps {moved}, mutations applied {applied:?}"
            );
            assert!(moved > CASES / 2, "the target side must reorder siblings");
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
