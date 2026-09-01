//! Schema-lifecycle apply (`specs/model-editing/tasks.md` task 5).
//!
//! A pure function over the existing [`SchemaModel`] list: create
//! appends an empty schema from a [`SchemaDraft`]; update replaces that
//! schema's `name` / `comment` by [`crate::model::EntityId`],
//! reconstructing via [`SchemaModel::new`] so every entity array already
//! on the aggregate is preserved. This is the apply *function*, not the
//! C4 `EditOperationService.apply` pipeline (validate → apply → commit),
//! which task 15 owns.
//!
//! ## Rename does not rewrite references
//!
//! A schema rename changes only the schema record.
//! [`crate::model::Reference`] `qualifiedName` values inside tables,
//! foreign keys, and other entities are left as they are. Rewriting
//! those strings would be a separate engine this task does not own.
//!
//! ## Delete is not this function
//!
//! [`EditOperation::Delete`] of a schema is owned by the cascade task
//! (task 14: schema delete is full-content impact). This entry point
//! returns [`ApplySchemaError::SchemaDeleteNotApplied`] rather than
//! succeeding as a silent no-op or cascading.

use thiserror::Error;

use crate::model::{ObjectName, SchemaModel};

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
    SchemaModel::new(
        schema.id().clone(),
        name,
        comment,
        schema.sequences().to_vec(),
        schema.enum_types().to_vec(),
        schema.domain_types().to_vec(),
        schema.composite_types().to_vec(),
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::EntityRef;
    use crate::model::{
        Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType, Deferrability,
        DeleteAction, EntityId, EnumType, MatchType, Reference, ReferentialAction, RowSecurity,
        Table,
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
}
