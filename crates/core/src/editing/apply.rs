//! Apply functions for schema lifecycle (`specs/model-editing/tasks.md`
//! task 5), tables / columns (task 6), and constraints (task 7).
//!
//! Pure functions over the existing [`SchemaModel`] list. This is the
//! apply *function* layer, not the C4 `EditOperationService.apply`
//! pipeline (validate → apply → commit), which task 15 owns.
//!
//! Schema create appends an empty schema from a [`SchemaDraft`]; schema
//! update replaces that schema's `name` / `comment` by
//! [`crate::model::EntityId`], reconstructing via [`SchemaModel::new`] so
//! every entity array already on the aggregate is preserved. Table create
//! appends [`EntityDraft::Table`]'s table to the owning schema (looked
//! up by draft schema name). Table update replaces the table whose
//! [`crate::model::EntityId`] matches the draft table, preserving sibling
//! tables. Column create appends to the parent table (`draft.schema` +
//! `draft.table` name). Column update replaces the column whose
//! [`crate::model::EntityId`] matches the draft column. Constraint
//! create appends [`EntityDraft::Constraint`]'s constraint to the parent
//! table (same schema + table name lookup). Constraint update replaces
//! the constraint whose [`crate::model::EntityId`] matches the draft
//! constraint. All five [`crate::model::ConstraintKind`] variants share
//! one [`crate::model::Constraint`] type, so they share one apply path.
//! Table, column, and constraint reconstruction goes through
//! [`SchemaModel::new`] and [`crate::model::Table::new`].
//!
//! ## Rename does not rewrite references
//!
//! A schema or table rename changes only that record.
//! [`crate::model::Reference`] `qualifiedName` values inside tables,
//! foreign keys, and other entities are left as they are. Constraint
//! apply does not rename tables; a foreign-key draft is copied as-is,
//! including its `referenced_table` qualified name. Rewriting those
//! strings would be a separate engine this module does not own.
//!
//! ## Delete is not this function
//!
//! [`EditOperation::Delete`] of a schema, table, column, or constraint
//! is owned by the cascade task (task 14: dangling FKs / views, schema
//! delete as full-content impact). These entry points return a typed
//! `*DeleteNotApplied` error rather than succeeding as a silent no-op
//! or cascading.
//!
//! ## Partitions are not this function
//!
//! [`EntityDraft::Partition`] is owned by task 12. Arriving here is
//! rejected as not a table, column, or constraint operation.

use thiserror::Error;

use crate::model::{Column, Constraint, ObjectName, SchemaModel, Table};

use super::{EditOperation, EntityDraft, EntityKind, SchemaDraft};

/// Failures from [`apply_schema`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplySchemaError {
    /// [`EditOperation::Update`] named a schema [`crate::model::EntityId`]
    /// that is not in the list.
    #[error("schema {id} is not in the model")]
    SchemaNotFound { id: String },
    /// Schema delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("schema delete is not applied by this function")]
    SchemaDeleteNotApplied { name: String },
    /// The operation is not a schema create or rename.
    #[error("operation is not a schema create or rename")]
    NotSchemaLifecycle { kind: EntityKind },
}

/// Failures from [`apply_table`] and [`apply_column`]. Display is for
/// logs only — the UI maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyTableColumnError {
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a table [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("table {id} is not in the model")]
    TableNotFound { id: String },
    /// A column create or update named a parent table that is not in
    /// that schema.
    #[error("table {name} is not in schema {schema}")]
    ParentTableNotFound { schema: String, name: String },
    /// [`EditOperation::Update`] named a column [`crate::model::EntityId`]
    /// that is not on the parent table.
    #[error("column {id} is not in the model")]
    ColumnNotFound { id: String },
    /// Table delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("table delete is not applied by this function")]
    TableDeleteNotApplied { name: String },
    /// Column delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("column delete is not applied by this function")]
    ColumnDeleteNotApplied { name: String },
    /// The operation is not a table create or update.
    #[error("operation is not a table create or update")]
    NotTable { kind: EntityKind },
    /// The operation is not a column create or update.
    #[error("operation is not a column create or update")]
    NotColumn { kind: EntityKind },
}

/// Failures from [`apply_constraint`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyConstraintError {
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// A constraint create or update named a parent table that is not in
    /// that schema.
    #[error("table {name} is not in schema {schema}")]
    ParentTableNotFound { schema: String, name: String },
    /// [`EditOperation::Update`] named a constraint [`crate::model::EntityId`]
    /// that is not on the parent table.
    #[error("constraint {id} is not in the model")]
    ConstraintNotFound { id: String },
    /// Constraint delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("constraint delete is not applied by this function")]
    ConstraintDeleteNotApplied { name: String },
    /// The operation is not a constraint create or update.
    #[error("operation is not a constraint create or update")]
    NotConstraint { kind: EntityKind },
}

/// Apply a schema create or rename to `schemas`.
///
/// Create: [`EntityDraft::Schema`] becomes a new empty [`SchemaModel`]
/// (same id / name / comment, empty entity arrays) appended to the
/// list, including when the list is empty. Update: the schema whose
/// [`crate::model::EntityId`] matches the draft is reconstructed with the draft's
/// name and comment; every entity array is copied unchanged.
pub fn apply_schema(
    schemas: &mut Vec<SchemaModel>,
    op: &EditOperation,
) -> Result<(), ApplySchemaError> {
    match op {
        EditOperation::Create(EntityDraft::Schema(draft)) => {
            schemas.push(empty_schema(draft));
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Schema(draft),
        } if target.kind() == EntityKind::Schema => {
            let position = schemas
                .iter()
                .position(|schema| schema.id() == draft.id())
                .ok_or_else(|| ApplySchemaError::SchemaNotFound {
                    id: draft.id().as_str().to_string(),
                })?;
            let updated = with_name_and_comment(
                &schemas[position],
                draft.name().clone(),
                draft.comment().map(str::to_string),
            );
            schemas[position] = updated;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Schema => {
            Err(ApplySchemaError::SchemaDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplySchemaError::NotSchemaLifecycle { kind: other.kind() }),
    }
}

/// Apply a table create or update to `schemas`.
///
/// Create: [`EntityDraft::Table`] is appended to the schema named by
/// `draft.schema`. An absent schema is [`ApplyTableColumnError::SchemaNotFound`],
/// not an implicit schema create. Update: the table whose
/// [`crate::model::EntityId`] matches the draft table is replaced;
/// sibling tables and every other entity array on the schema are copied
/// unchanged. Lookup uses the draft [`crate::model::EntityId`], not the
/// [`super::EntityRef`] name. Delete is
/// [`ApplyTableColumnError::TableDeleteNotApplied`].
pub fn apply_table(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyTableColumnError> {
    match op {
        EditOperation::Create(EntityDraft::Table { schema, table }) => {
            let position = schema_position_by_name(schemas, schema)?;
            let mut tables = schemas[position].tables().to_vec();
            tables.push(table.clone());
            schemas[position] = with_tables(&schemas[position], tables);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Table { schema, table },
        } if target.kind() == EntityKind::Table => {
            let position = schema_position_by_name(schemas, schema)?;
            let mut tables = schemas[position].tables().to_vec();
            let table_position = tables
                .iter()
                .position(|existing| existing.id() == table.id())
                .ok_or_else(|| ApplyTableColumnError::TableNotFound {
                    id: table.id().as_str().to_string(),
                })?;
            tables[table_position] = table.clone();
            schemas[position] = with_tables(&schemas[position], tables);
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Table => {
            Err(ApplyTableColumnError::TableDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyTableColumnError::NotTable { kind: other.kind() }),
    }
}

/// Apply a column create or update to `schemas`.
///
/// Create: [`EntityDraft::Column`] is appended to the parent table
/// (`draft.schema` + `draft.table` name). Update: the column whose
/// [`crate::model::EntityId`] matches the draft column is replaced on
/// that parent table; sibling columns and every other table field are
/// copied unchanged. Delete is
/// [`ApplyTableColumnError::ColumnDeleteNotApplied`].
pub fn apply_column(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyTableColumnError> {
    match op {
        EditOperation::Create(EntityDraft::Column {
            schema,
            table,
            column,
        }) => replace_column_on_parent(schemas, schema, table, ColumnApply::Append(column)),
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Column {
                    schema,
                    table,
                    column,
                },
        } if target.kind() == EntityKind::Column => {
            replace_column_on_parent(schemas, schema, table, ColumnApply::Replace(column))
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Column => {
            Err(ApplyTableColumnError::ColumnDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyTableColumnError::NotColumn { kind: other.kind() }),
    }
}

/// Apply a constraint create or update to `schemas`.
///
/// Create: [`EntityDraft::Constraint`] is appended to the parent table
/// (`draft.schema` + `draft.table` name). Update: the constraint whose
/// [`crate::model::EntityId`] matches the draft constraint is replaced
/// on that parent table; sibling constraints and every other table field
/// are copied unchanged. All five [`crate::model::ConstraintKind`]
/// variants travel as one [`Constraint`], so this function does not
/// branch on kind. Delete is
/// [`ApplyConstraintError::ConstraintDeleteNotApplied`].
pub fn apply_constraint(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyConstraintError> {
    match op {
        EditOperation::Create(EntityDraft::Constraint {
            schema,
            table,
            constraint,
        }) => replace_constraint_on_parent(
            schemas,
            schema,
            table,
            ConstraintApply::Append(constraint),
        ),
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Constraint {
                    schema,
                    table,
                    constraint,
                },
        } if target.kind() == EntityKind::Constraint => replace_constraint_on_parent(
            schemas,
            schema,
            table,
            ConstraintApply::Replace(constraint),
        ),
        EditOperation::Delete(target) if target.kind() == EntityKind::Constraint => {
            Err(ApplyConstraintError::ConstraintDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyConstraintError::NotConstraint { kind: other.kind() }),
    }
}

enum ColumnApply<'a> {
    Append(&'a Column),
    Replace(&'a Column),
}

fn replace_column_on_parent(
    schemas: &mut [SchemaModel],
    schema_name: &ObjectName,
    table_name: &ObjectName,
    apply: ColumnApply<'_>,
) -> Result<(), ApplyTableColumnError> {
    let schema_position = schema_position_by_name(schemas, schema_name)?;
    let mut tables = schemas[schema_position].tables().to_vec();
    let table_position = tables
        .iter()
        .position(|existing| existing.name() == table_name)
        .ok_or_else(|| ApplyTableColumnError::ParentTableNotFound {
            schema: schema_name.as_str().to_string(),
            name: table_name.as_str().to_string(),
        })?;
    let mut columns = tables[table_position].columns().to_vec();
    match apply {
        ColumnApply::Append(column) => columns.push(column.clone()),
        ColumnApply::Replace(column) => {
            let column_position = columns
                .iter()
                .position(|existing| existing.id() == column.id())
                .ok_or_else(|| ApplyTableColumnError::ColumnNotFound {
                    id: column.id().as_str().to_string(),
                })?;
            columns[column_position] = column.clone();
        }
    }
    tables[table_position] = with_columns(&tables[table_position], columns);
    schemas[schema_position] = with_tables(&schemas[schema_position], tables);
    Ok(())
}

enum ConstraintApply<'a> {
    Append(&'a Constraint),
    Replace(&'a Constraint),
}

fn replace_constraint_on_parent(
    schemas: &mut [SchemaModel],
    schema_name: &ObjectName,
    table_name: &ObjectName,
    apply: ConstraintApply<'_>,
) -> Result<(), ApplyConstraintError> {
    let schema_position = schemas
        .iter()
        .position(|schema| schema.name() == schema_name)
        .ok_or_else(|| ApplyConstraintError::SchemaNotFound {
            name: schema_name.as_str().to_string(),
        })?;
    let mut tables = schemas[schema_position].tables().to_vec();
    let table_position = tables
        .iter()
        .position(|existing| existing.name() == table_name)
        .ok_or_else(|| ApplyConstraintError::ParentTableNotFound {
            schema: schema_name.as_str().to_string(),
            name: table_name.as_str().to_string(),
        })?;
    let mut constraints = tables[table_position].constraints().to_vec();
    match apply {
        ConstraintApply::Append(constraint) => constraints.push(constraint.clone()),
        ConstraintApply::Replace(constraint) => {
            let constraint_position = constraints
                .iter()
                .position(|existing| existing.id() == constraint.id())
                .ok_or_else(|| ApplyConstraintError::ConstraintNotFound {
                    id: constraint.id().as_str().to_string(),
                })?;
            constraints[constraint_position] = constraint.clone();
        }
    }
    tables[table_position] = with_constraints(&tables[table_position], constraints);
    schemas[schema_position] = with_tables(&schemas[schema_position], tables);
    Ok(())
}

fn schema_position_by_name(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyTableColumnError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyTableColumnError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn empty_schema(draft: &SchemaDraft) -> SchemaModel {
    SchemaModel::new(
        draft.id().clone(),
        draft.name().clone(),
        draft.comment().map(str::to_string),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
}

fn with_name_and_comment(
    schema: &SchemaModel,
    name: ObjectName,
    comment: Option<String>,
) -> SchemaModel {
    reconstruct_schema(schema, name, comment, schema.tables().to_vec())
}

fn with_tables(schema: &SchemaModel, tables: Vec<Table>) -> SchemaModel {
    reconstruct_schema(
        schema,
        schema.name().clone(),
        schema.comment().map(str::to_string),
        tables,
    )
}

fn reconstruct_schema(
    schema: &SchemaModel,
    name: ObjectName,
    comment: Option<String>,
    tables: Vec<Table>,
) -> SchemaModel {
    SchemaModel::new(
        schema.id().clone(),
        name,
        comment,
        schema.sequences().to_vec(),
        schema.enum_types().to_vec(),
        schema.domain_types().to_vec(),
        schema.composite_types().to_vec(),
        tables,
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_columns(table: &Table, columns: Vec<Column>) -> Table {
    reconstruct_table(table, columns, table.constraints().to_vec())
}

fn with_constraints(table: &Table, constraints: Vec<Constraint>) -> Table {
    reconstruct_table(table, table.columns().to_vec(), constraints)
}

fn reconstruct_table(table: &Table, columns: Vec<Column>, constraints: Vec<Constraint>) -> Table {
    Table::new(
        table.id().clone(),
        table.name().clone(),
        table.comment().map(str::to_string),
        table.unlogged(),
        columns,
        constraints,
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        table.row_security(),
        table.rls_policies().to_vec(),
        table.partitioning().cloned(),
        table.partition_membership().cloned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::EntityRef;
    use crate::model::{
        AccessMethod, CheckConstraintDetails, Column, ColumnGenerationRule, ColumnOrExpression,
        Constraint, ConstraintKind, DataType, Deferrability, DeleteAction, EntityId, EnumType,
        ExclusionElement, MatchType, Reference, ReferentialAction, RowSecurity, Table,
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

    fn empty_schema_model(
        schema_id: &str,
        schema_name: &str,
        comment: Option<&str>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            comment.map(str::to_string),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn table_with_fk_to(qualified: &str) -> Table {
        let column = Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        let fk = Constraint::new(
            id("con_fk"),
            name("orders_other_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(qualified, false).unwrap(),
                referenced_columns: vec!["id".into()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![column],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn schema_with_table(schema_id: &str, schema_name: &str, table: Table) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            Some("stock".into()),
            Vec::new(),
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            Vec::new(),
            Vec::new(),
            vec![table],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn fk_qualified_name(schema: &SchemaModel) -> &str {
        match schema.tables()[0].constraints()[0].kind() {
            ConstraintKind::ForeignKey {
                referenced_table, ..
            } => referenced_table.qualified_name(),
            other => panic!("expected foreign key, got {other:?}"),
        }
    }

    #[test]
    fn create_appends_an_empty_schema_from_the_draft() {
        let mut schemas = vec![empty_schema_model("sch_hr", "hr", None)];
        let draft = SchemaDraft::new(id("sch_sales"), name("sales"), Some("orders".into()));
        apply_schema(
            &mut schemas,
            &EditOperation::Create(EntityDraft::Schema(draft.clone())),
        )
        .unwrap();

        assert_eq!(schemas.len(), 2);
        assert_eq!(schemas[0].id().as_str(), "sch_hr");
        assert_eq!(schemas[1].id(), draft.id());
        assert_eq!(schemas[1].name(), draft.name());
        assert_eq!(schemas[1].comment(), draft.comment());
        assert!(schemas[1].sequences().is_empty());
        assert!(schemas[1].enum_types().is_empty());
        assert!(schemas[1].domain_types().is_empty());
        assert!(schemas[1].composite_types().is_empty());
        assert!(schemas[1].tables().is_empty());
        assert!(schemas[1].views().is_empty());
        assert!(schemas[1].materialized_views().is_empty());
        assert!(schemas[1].functions().is_empty());
        assert!(schemas[1].procedures().is_empty());
    }

    #[test]
    fn create_into_an_empty_list_is_valid() {
        let mut schemas = Vec::new();
        apply_schema(
            &mut schemas,
            &EditOperation::Create(EntityDraft::Schema(SchemaDraft::new(
                id("sch_sales"),
                name("sales"),
                None,
            ))),
        )
        .unwrap();

        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].id().as_str(), "sch_sales");
        assert_eq!(schemas[0].name().as_str(), "sales");
        assert!(schemas[0].comment().is_none());
        assert!(schemas[0].tables().is_empty());
    }

    #[test]
    fn update_replaces_name_and_comment_by_entity_id() {
        let mut schemas = vec![
            empty_schema_model("sch_hr", "hr", None),
            empty_schema_model("sch_sales", "sales", Some("old")),
        ];
        apply_schema(
            &mut schemas,
            &EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(
                    id("sch_sales"),
                    name("warehouse"),
                    Some("stock".into()),
                )),
            },
        )
        .unwrap();

        assert_eq!(schemas.len(), 2);
        assert_eq!(schemas[0].name().as_str(), "hr");
        assert_eq!(schemas[1].id().as_str(), "sch_sales");
        assert_eq!(schemas[1].name().as_str(), "warehouse");
        assert_eq!(schemas[1].comment(), Some("stock"));
    }

    #[test]
    fn update_preserves_entity_arrays_and_does_not_rewrite_qualified_names() {
        let table = table_with_fk_to("sales.other");
        let mut schemas = vec![schema_with_table("sch_sales", "sales", table.clone())];
        apply_schema(
            &mut schemas,
            &EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(
                    id("sch_sales"),
                    name("warehouse"),
                    Some("stock".into()),
                )),
            },
        )
        .unwrap();

        assert_eq!(schemas[0].name().as_str(), "warehouse");
        assert_eq!(schemas[0].tables(), std::slice::from_ref(&table));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(fk_qualified_name(&schemas[0]), "sales.other");
    }

    #[test]
    fn update_looks_up_the_schema_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![
            empty_schema_model("sch_hr", "hr", None),
            empty_schema_model("sch_sales", "sales", None),
        ];
        apply_schema(
            &mut schemas,
            &EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sch_hr"), name("people"), None)),
            },
        )
        .unwrap();

        assert_eq!(schemas[0].id().as_str(), "sch_hr");
        assert_eq!(schemas[0].name().as_str(), "people");
        assert_eq!(schemas[1].id().as_str(), "sch_sales");
        assert_eq!(schemas[1].name().as_str(), "sales");
    }

    #[test]
    fn update_of_an_unknown_entity_id_returns_a_typed_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_schema(
            &mut schemas,
            &EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sch_sales"), name("sales"), None)),
            },
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplySchemaError::SchemaNotFound {
                id: "sch_sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn schema_delete_is_not_applied() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_schema(
            &mut schemas,
            &EditOperation::Delete(EntityRef::for_schema(name("sales"))),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplySchemaError::SchemaDeleteNotApplied {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn non_schema_operations_are_rejected() {
        let mut schemas = Vec::new();
        let table_target =
            EntityRef::new(name("sales"), name("orders"), EntityKind::Table).unwrap();
        let create_err = apply_schema(
            &mut schemas,
            &EditOperation::Create(EntityDraft::Table {
                schema: name("sales"),
                table: table_with_fk_to("sales.other"),
            }),
        )
        .unwrap_err();
        assert_eq!(
            create_err,
            ApplySchemaError::NotSchemaLifecycle {
                kind: EntityKind::Table,
            }
        );
        assert!(schemas.is_empty());

        let delete_err =
            apply_schema(&mut schemas, &EditOperation::Delete(table_target.clone())).unwrap_err();
        assert_eq!(
            delete_err,
            ApplySchemaError::NotSchemaLifecycle {
                kind: EntityKind::Table,
            }
        );

        let update_err = apply_schema(
            &mut schemas,
            &EditOperation::Update {
                target: table_target,
                draft: EntityDraft::Table {
                    schema: name("sales"),
                    table: table_with_fk_to("sales.other"),
                },
            },
        )
        .unwrap_err();
        assert_eq!(
            update_err,
            ApplySchemaError::NotSchemaLifecycle {
                kind: EntityKind::Table,
            }
        );
    }

    fn simple_column(column_id: &str, column_name: &str) -> Column {
        Column::new(
            id(column_id),
            name(column_name),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn simple_table(table_id: &str, table_name: &str, columns: Vec<Column>) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            columns,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_named_with_fk(table_id: &str, table_name: &str, qualified: &str) -> Table {
        let fk = Constraint::new(
            id(&format!("con_fk_{table_name}")),
            name(&format!("{table_name}_other_fk")),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(qualified, false).unwrap(),
                referenced_columns: vec!["id".into()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn partition_draft() -> EntityDraft {
        EntityDraft::Partition {
            schema: name("sales"),
            parent_table: name("orders"),
            partition: Table::new(
                id("tbl_orders_p0"),
                name("orders_p0"),
                None,
                false,
                vec![simple_column("col_id", "id")],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                RowSecurity::new(false, false),
                Vec::new(),
                None,
                Some(crate::model::PartitionMembership::new(
                    Reference::new("sales.orders", false).unwrap(),
                    "FOR VALUES FROM (0) TO (100)",
                    false,
                )),
            ),
        }
    }

    fn table_create(schema: &str, table: Table) -> EditOperation {
        EditOperation::Create(EntityDraft::Table {
            schema: name(schema),
            table,
        })
    }

    fn table_update(target_name: &str, schema: &str, table: Table) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: name(schema),
                table,
            },
        }
    }

    fn column_create(schema: &str, table: &str, column: Column) -> EditOperation {
        EditOperation::Create(EntityDraft::Column {
            schema: name(schema),
            table: name(table),
            column,
        })
    }

    fn column_update(
        target_name: &str,
        schema: &str,
        table: &str,
        column: Column,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::with_parent_table(
                name(schema),
                name(table),
                name(target_name),
                EntityKind::Column,
            )
            .unwrap(),
            draft: EntityDraft::Column {
                schema: name(schema),
                table: name(table),
                column,
            },
        }
    }

    #[test]
    fn create_appends_a_table_to_the_owning_schema() {
        let sibling = simple_table(
            "tbl_invoices",
            "invoices",
            vec![simple_column("col_id", "id")],
        );
        let mut schemas = vec![schema_with_table("sch_sales", "sales", sibling.clone())];
        let created = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        apply_table(&mut schemas, &table_create("sales", created.clone())).unwrap();

        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].tables(), &[sibling, created]);
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_table_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_table("tbl_orders", "orders", Vec::new());
        apply_table(&mut schemas, &table_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].tables(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_table_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_table(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_table_by_entity_id_and_preserves_siblings() {
        let invoices = simple_table(
            "tbl_invoices",
            "invoices",
            vec![simple_column("col_id", "id")],
        );
        let orders = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            Some("stock".into()),
            Vec::new(),
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            Vec::new(),
            Vec::new(),
            vec![orders, invoices.clone()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = Table::new(
            id("tbl_orders"),
            name("purchases"),
            Some("renamed".into()),
            true,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        apply_table(
            &mut schemas,
            &table_update("orders", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables(), &[renamed, invoices]);
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].name().as_str(), "sales");
    }

    #[test]
    fn update_table_does_not_rewrite_qualified_names_on_sibling_tables() {
        let orders = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let invoices = table_named_with_fk("tbl_invoices", "invoices", "sales.orders");
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![orders, invoices.clone()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_table(
            &mut schemas,
            &table_update(
                "orders",
                "sales",
                simple_table(
                    "tbl_orders",
                    "purchases",
                    vec![simple_column("col_id", "id")],
                ),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].name().as_str(), "purchases");
        assert_eq!(schemas[0].tables()[1], invoices);
        match schemas[0].tables()[1].constraints()[0].kind() {
            ConstraintKind::ForeignKey {
                referenced_table, ..
            } => assert_eq!(referenced_table.qualified_name(), "sales.orders"),
            other => panic!("expected foreign key, got {other:?}"),
        }
    }

    #[test]
    fn update_looks_up_the_table_by_draft_entity_id_not_target_name() {
        let orders = simple_table("tbl_orders", "orders", Vec::new());
        let invoices = simple_table("tbl_invoices", "invoices", Vec::new());
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![orders, invoices],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_table(
            &mut schemas,
            &table_update(
                "orders",
                "sales",
                simple_table("tbl_invoices", "bills", Vec::new()),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].id().as_str(), "tbl_orders");
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].tables()[1].id().as_str(), "tbl_invoices");
        assert_eq!(schemas[0].tables()[1].name().as_str(), "bills");
    }

    #[test]
    fn update_of_an_unknown_table_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_table(
            &mut schemas,
            &table_update(
                "customers",
                "sales",
                simple_table("tbl_customers", "customers", Vec::new()),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::TableNotFound {
                id: "tbl_customers".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn table_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_table(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("orders"), EntityKind::Table).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::TableDeleteNotApplied {
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_table() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err = apply_table(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::NotTable {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    #[test]
    fn non_table_operations_are_rejected_by_apply_table() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let create_err = apply_table(
            &mut schemas,
            &EditOperation::Create(EntityDraft::Schema(SchemaDraft::new(
                id("sch_hr"),
                name("hr"),
                None,
            ))),
        )
        .unwrap_err();
        assert_eq!(
            create_err,
            ApplyTableColumnError::NotTable {
                kind: EntityKind::Schema,
            }
        );

        let column_err = apply_table(
            &mut schemas,
            &column_create("sales", "orders", simple_column("col_id", "id")),
        )
        .unwrap_err();
        assert_eq!(
            column_err,
            ApplyTableColumnError::NotTable {
                kind: EntityKind::Column,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    #[test]
    fn create_appends_a_column_to_the_parent_table() {
        let existing = simple_column("col_id", "id");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![existing.clone()]),
        )];
        let added = Column::new(
            id("col_total"),
            name("total"),
            data_type("numeric"),
            None,
            false,
            ColumnGenerationRule::None,
            Some("sum".into()),
        );
        apply_column(
            &mut schemas,
            &column_create("sales", "orders", added.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].columns(), &[existing, added]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn create_first_column_on_an_existing_table_is_valid() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", Vec::new()),
        )];
        let created = simple_column("col_id", "id");
        apply_column(
            &mut schemas,
            &column_create("sales", "orders", created.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].columns(),
            std::slice::from_ref(&created)
        );
    }

    #[test]
    fn create_column_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_column(
            &mut schemas,
            &column_create("sales", "orders", simple_column("col_id", "id")),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn create_column_with_an_absent_parent_table_is_an_error() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_column(
            &mut schemas,
            &column_create("sales", "orders", simple_column("col_id", "id")),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::ParentTableNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_column_by_entity_id_and_preserves_siblings() {
        let id_col = simple_column("col_id", "id");
        let name_col = simple_column("col_name", "name");
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            Some("kept".into()),
            false,
            vec![id_col.clone(), name_col],
            vec![Constraint::new(
                id("con_pk"),
                name("orders_pkey"),
                ConstraintKind::PrimaryKey {
                    columns: vec!["id".into()],
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let mut schemas = vec![schema_with_table("sch_sales", "sales", table)];
        let renamed = Column::new(
            id("col_name"),
            name("label"),
            data_type("text"),
            None,
            false,
            ColumnGenerationRule::None,
            Some("display".into()),
        );
        apply_column(
            &mut schemas,
            &column_update("name", "sales", "orders", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].columns(), &[id_col, renamed]);
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(
            schemas[0].tables()[0].constraints()[0].name().as_str(),
            "orders_pkey"
        );
    }

    #[test]
    fn update_looks_up_the_column_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table(
                "tbl_orders",
                "orders",
                vec![
                    simple_column("col_id", "id"),
                    simple_column("col_name", "name"),
                ],
            ),
        )];
        apply_column(
            &mut schemas,
            &column_update("id", "sales", "orders", simple_column("col_name", "label")),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].columns()[0].id().as_str(), "col_id");
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(
            schemas[0].tables()[0].columns()[1].id().as_str(),
            "col_name"
        );
        assert_eq!(schemas[0].tables()[0].columns()[1].name().as_str(), "label");
    }

    #[test]
    fn update_of_an_unknown_column_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        )];
        let mut schemas = original.clone();
        let err = apply_column(
            &mut schemas,
            &column_update(
                "total",
                "sales",
                "orders",
                simple_column("col_total", "total"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::ColumnNotFound {
                id: "col_total".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn column_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        )];
        let mut schemas = original.clone();
        let err = apply_column(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::with_parent_table(
                    name("sales"),
                    name("orders"),
                    name("id"),
                    EntityKind::Column,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::ColumnDeleteNotApplied { name: "id".into() }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_column() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_column(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyTableColumnError::NotColumn {
                kind: EntityKind::Partition,
            }
        );
    }

    #[test]
    fn non_column_operations_are_rejected_by_apply_column() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_column(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyTableColumnError::NotColumn {
                kind: EntityKind::Table,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    fn primary_key(constraint_id: &str, constraint_name: &str, columns: &[&str]) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::PrimaryKey {
                columns: columns.iter().map(|column| (*column).to_string()).collect(),
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn unique_key(constraint_id: &str, constraint_name: &str, columns: &[&str]) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::Unique {
                columns: columns.iter().map(|column| (*column).to_string()).collect(),
                include: vec![],
                nulls_not_distinct: false,
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn foreign_key(
        constraint_id: &str,
        constraint_name: &str,
        columns: &[&str],
        qualified: &str,
        referenced_columns: &[&str],
    ) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::ForeignKey {
                columns: columns.iter().map(|column| (*column).to_string()).collect(),
                referenced_table: Reference::new(qualified, false).unwrap(),
                referenced_columns: referenced_columns
                    .iter()
                    .map(|column| (*column).to_string())
                    .collect(),
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        )
    }

    fn check_constraint(
        constraint_id: &str,
        constraint_name: &str,
        expression: &str,
    ) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::Check(CheckConstraintDetails::new(expression, false, false).unwrap()),
        )
    }

    fn exclusion_constraint(
        constraint_id: &str,
        constraint_name: &str,
        column: &str,
        operator: &str,
    ) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column(column.to_string()),
                    None,
                    None,
                    None,
                    None,
                    operator,
                )],
                predicate: None,
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn table_with_constraints(
        table_id: &str,
        table_name: &str,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
    ) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            Some("kept".into()),
            false,
            columns,
            constraints,
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn constraint_create(schema: &str, table: &str, constraint: Constraint) -> EditOperation {
        EditOperation::Create(EntityDraft::Constraint {
            schema: name(schema),
            table: name(table),
            constraint,
        })
    }

    fn constraint_update(
        target_name: &str,
        schema: &str,
        table: &str,
        constraint: Constraint,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::with_parent_table(
                name(schema),
                name(table),
                name(target_name),
                EntityKind::Constraint,
            )
            .unwrap(),
            draft: EntityDraft::Constraint {
                schema: name(schema),
                table: name(table),
                constraint,
            },
        }
    }

    fn all_constraint_kinds() -> [Constraint; 5] {
        [
            primary_key("con_pk", "orders_pkey", &["id"]),
            unique_key("con_unique", "orders_email_key", &["email"]),
            foreign_key(
                "con_fk",
                "orders_customer_fk",
                &["customer_id"],
                "sales.customers",
                &["id"],
            ),
            check_constraint("con_check", "orders_total_chk", "total >= 0"),
            exclusion_constraint("con_excl", "orders_during_excl", "during", "&&"),
        ]
    }

    #[test]
    fn create_appends_a_constraint_to_the_parent_table() {
        let existing = unique_key("con_unique", "orders_email_key", &["email"]);
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![existing.clone()],
            ),
        )];
        let added = primary_key("con_pk", "orders_pkey", &["id"]);
        apply_constraint(
            &mut schemas,
            &constraint_create("sales", "orders", added.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].constraints(), &[existing, added]);
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn create_appends_each_constraint_kind() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                Vec::new(),
            ),
        )];
        let kinds = all_constraint_kinds();
        for constraint in &kinds {
            apply_constraint(
                &mut schemas,
                &constraint_create("sales", "orders", constraint.clone()),
            )
            .unwrap();
        }

        assert_eq!(schemas[0].tables()[0].constraints(), &kinds);
    }

    #[test]
    fn create_first_constraint_on_an_existing_table_is_valid() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        )];
        let created = primary_key("con_pk", "orders_pkey", &["id"]);
        apply_constraint(
            &mut schemas,
            &constraint_create("sales", "orders", created.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].constraints(),
            std::slice::from_ref(&created)
        );
    }

    #[test]
    fn create_constraint_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_constraint(
            &mut schemas,
            &constraint_create(
                "sales",
                "orders",
                primary_key("con_pk", "orders_pkey", &["id"]),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyConstraintError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn create_constraint_with_an_absent_parent_table_is_an_error() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_constraint(
            &mut schemas,
            &constraint_create(
                "sales",
                "orders",
                primary_key("con_pk", "orders_pkey", &["id"]),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyConstraintError::ParentTableNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_constraint_by_entity_id_and_preserves_siblings() {
        let pk = primary_key("con_pk", "orders_pkey", &["id"]);
        let unique = unique_key("con_unique", "orders_email_key", &["email"]);
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![pk.clone(), unique],
            ),
        )];
        let renamed = unique_key("con_unique", "orders_email_uniq", &["email"]);
        apply_constraint(
            &mut schemas,
            &constraint_update("orders_email_key", "sales", "orders", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].constraints(), &[pk, renamed]);
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
    }

    #[test]
    fn update_replaces_each_constraint_kind() {
        let original = all_constraint_kinds();
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                original.to_vec(),
            ),
        )];
        let updated = [
            primary_key("con_pk", "orders_pk", &["id", "code"]),
            Constraint::new(
                id("con_unique"),
                name("orders_email_uniq"),
                ConstraintKind::Unique {
                    columns: vec!["email".into()],
                    include: vec![],
                    nulls_not_distinct: true,
                    deferrability: Deferrability::NotDeferrable,
                },
            ),
            Constraint::new(
                id("con_fk"),
                name("orders_customer_fkey"),
                ConstraintKind::ForeignKey {
                    columns: vec!["customer_id".into()],
                    referenced_table: Reference::new("sales.customers", false).unwrap(),
                    referenced_columns: vec!["id".into()],
                    on_delete: DeleteAction::Cascade,
                    on_update: ReferentialAction::NoAction,
                    match_type: MatchType::Simple,
                    deferrability: Deferrability::NotDeferrable,
                    not_valid: false,
                },
            ),
            check_constraint("con_check", "orders_total_pos", "total > 0"),
            exclusion_constraint("con_excl", "orders_slot_excl", "during", "="),
        ];
        let names = [
            "orders_pkey",
            "orders_email_key",
            "orders_customer_fk",
            "orders_total_chk",
            "orders_during_excl",
        ];
        for (target_name, constraint) in names.iter().zip(updated.iter()) {
            apply_constraint(
                &mut schemas,
                &constraint_update(target_name, "sales", "orders", constraint.clone()),
            )
            .unwrap();
        }

        assert_eq!(schemas[0].tables()[0].constraints(), &updated);
        match schemas[0].tables()[0].constraints()[2].kind() {
            ConstraintKind::ForeignKey {
                referenced_table, ..
            } => assert_eq!(referenced_table.qualified_name(), "sales.customers"),
            other => panic!("expected foreign key, got {other:?}"),
        }
    }

    #[test]
    fn update_looks_up_the_constraint_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![
                    primary_key("con_pk", "orders_pkey", &["id"]),
                    unique_key("con_unique", "orders_email_key", &["email"]),
                ],
            ),
        )];
        apply_constraint(
            &mut schemas,
            &constraint_update(
                "orders_pkey",
                "sales",
                "orders",
                unique_key("con_unique", "orders_email_uniq", &["email"]),
            ),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].constraints()[0].id().as_str(),
            "con_pk"
        );
        assert_eq!(
            schemas[0].tables()[0].constraints()[0].name().as_str(),
            "orders_pkey"
        );
        assert_eq!(
            schemas[0].tables()[0].constraints()[1].id().as_str(),
            "con_unique"
        );
        assert_eq!(
            schemas[0].tables()[0].constraints()[1].name().as_str(),
            "orders_email_uniq"
        );
    }

    #[test]
    fn update_of_an_unknown_constraint_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![primary_key("con_pk", "orders_pkey", &["id"])],
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_constraint(
            &mut schemas,
            &constraint_update(
                "orders_email_key",
                "sales",
                "orders",
                unique_key("con_unique", "orders_email_key", &["email"]),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyConstraintError::ConstraintNotFound {
                id: "con_unique".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn constraint_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_constraints(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![primary_key("con_pk", "orders_pkey", &["id"])],
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_constraint(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::with_parent_table(
                    name("sales"),
                    name("orders"),
                    name("orders_pkey"),
                    EntityKind::Constraint,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyConstraintError::ConstraintDeleteNotApplied {
                name: "orders_pkey".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_constraint() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_constraint(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyConstraintError::NotConstraint {
                kind: EntityKind::Partition,
            }
        );
    }

    #[test]
    fn non_constraint_operations_are_rejected_by_apply_constraint() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_constraint(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyConstraintError::NotConstraint {
                kind: EntityKind::Table,
            }
        );

        let column_err = apply_constraint(
            &mut schemas,
            &column_create("sales", "orders", simple_column("col_id", "id")),
        )
        .unwrap_err();
        assert_eq!(
            column_err,
            ApplyConstraintError::NotConstraint {
                kind: EntityKind::Column,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }
}
